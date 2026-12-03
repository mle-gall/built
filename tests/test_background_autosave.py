from tests.raster_samples import solid_raster
import threading
import time
import pytest
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from built_core import Vec3 as V
from built_core import autosave
from built_core.scene import Scene
from formats import igz
from built_core import snapshot_steps
from tests.test_project_tabs import win, _edit


def drain(steps):
    while True:
        try: next(steps)
        except StopIteration as done: return done.value


def until(win, predicate, timeout=10):
    deadline = time.monotonic()+timeout
    while not predicate() and time.monotonic()<deadline:
        win._host.idle()
        time.sleep(.005)
    assert predicate()


@pytest.fixture(autouse=True)
def slots(tmp_path, monkeypatch):
    d=tmp_path/'autosaves';d.mkdir()
    monkeypatch.setattr(autosave,'autosave_dir',lambda:d)


def test_recovery_keeps_order_and_repairs_duplicate_material_ids_across_chunks():
    from built_core.materials import Material

    scene = Scene()
    names = [f"Finish {i:02}" for i in range(40)]
    for name in names:
        scene.materials[name] = Material(name, color=(.2, .4, .6))
    scene.materials[names[-1]].uid = scene.materials[names[0]].uid
    records = drain(snapshot_steps(scene))[0]["materials"]
    assert [row["name"] for row in records] == names
    ids = [row["uid"] for row in records]
    assert len(set(ids)) == len(names)
    assert ids == [scene.materials[name].uid for name in names]


def test_snapshot_roundtrip_and_detachment(tmp_path):
    from tests.test_igz_format3 import _scene
    scene=_scene(tmp_path)
    snapshot=drain(snapshot_steps(scene))
    # Mutating metadata and geometry after capture cannot change the worker input.
    scene.mesh.vertices[0].position=V(999,999,999)
    scene.groups[0].name='changed after snapshot'
    path=tmp_path/'snapshot.igz'
    igz.write_prepared(snapshot,path,background=True)
    loaded=Scene();igz.load_into(loaded,path)
    assert loaded.groups[0].name=='Silla 0'
    assert max(v.position.x() for v in loaded.mesh.vertices)<100
    assert loaded.groups[0].mesh is loaded.groups[1].mesh
    assert any(e.soft for e in loaded.mesh.edges)
    assert any(e.hidden for e in loaded.mesh.edges)
    assert any(f.attrs.get('texture') for f in loaded.mesh.faces)


def test_worker_does_not_block_ui_or_publish_after_clear(win, monkeypatch):
    _edit(win)
    release=threading.Event();started=threading.Event()
    original=igz.write_prepared
    ui=threading.get_ident();worker=[]
    def slow(*args,**kwargs):
        worker.append(threading.get_ident());started.set()
        assert release.wait(10)
        return original(*args,**kwargs)
    monkeypatch.setattr(igz,'write_prepared',slow)
    class Probe:
        ticks = 0
        def tick(self):
            self.ticks += 1
    probe = Probe()
    heartbeat = win._host.timers.timer(probe.tick, interval=5, repeat=True)
    heartbeat.start()
    try:
        win._on_autosave_tick()
        manager=win._background_autosave
        until(win, started.is_set)
        until(win, lambda: probe.ticks >= 2)
        assert probe.ticks >= 2 and worker==[worker[0]] and worker[0]!=ui
        doc=win.active_document()
        autosave.clear(doc.path,untitled=doc.untitled_no)
        release.set()
        until(win, lambda:not manager.busy)
        assert autosave.pending(doc.path,untitled=doc.untitled_no) is None
        assert doc.autosaved_version is None
    finally:
        release.set();heartbeat.stop()


def test_edit_during_capture_restarts_and_saves_latest(win):
    _edit(win,z=1)
    win._on_autosave_tick();manager=win._background_autosave
    manager.timer.stop()
    manager.SLICE_SECONDS=0  # leave capture pending, then edit the live model
    manager.advance()
    old=manager.job['version']
    _edit(win,z=3)
    manager.advance()
    assert manager.job is None
    manager.SLICE_SECONDS=.006;manager.timer.start()
    until(win, lambda:not manager.busy)
    doc=win.active_document()
    assert doc.autosaved_version>old
    loaded=Scene();igz.load_into(loaded,autosave.pending(doc.path,doc.untitled_no))
    assert any(e.a.z()==3 for e in loaded.mesh.edges)


def test_edit_during_write_stays_dirty_for_next_autosave(win, monkeypatch):
    _edit(win,z=1)
    release=threading.Event();started=threading.Event()
    original=igz.write_prepared
    def slow(*args,**kwargs):
        started.set();assert release.wait(10)
        return original(*args,**kwargs)
    monkeypatch.setattr(igz,'write_prepared',slow)
    try:
        win._on_autosave_tick();manager=win._background_autosave
        until(win, started.is_set)
        _edit(win,z=4);release.set()
        until(win, lambda:not manager.busy)
        doc=win.active_document()
        assert doc.autosaved_version<doc.viewport.scene.content_version
        win._on_autosave_tick()
        until(win, lambda:not manager.busy)
        assert doc.autosaved_version==doc.viewport.scene.content_version
    finally:
        release.set()


def test_failed_write_keeps_previous_recovery(win, monkeypatch):
    _edit(win,z=1)
    win._on_autosave_tick();manager=win._background_autosave
    until(win, lambda:not manager.busy)
    doc=win.active_document();slot=autosave.pending(doc.path,doc.untitled_no)
    old=slot.read_bytes();version=doc.autosaved_version
    _edit(win,z=7)
    notices = []
    manager.finished.connect(lambda name, message: notices.append(message))
    def fail(*args,**kwargs): raise OSError('disk full')
    monkeypatch.setattr(igz,'write_prepared',fail)
    win._on_autosave_tick()
    until(win, lambda:not manager.busy)
    assert slot.read_bytes()==old
    assert doc.autosaved_version==version
    assert manager.last_error=='disk full'
    assert notices[-1] == 'Could not write the recovery file. disk full'


def test_deferred_mesh_snapshot_does_not_materialize_source(tmp_path, monkeypatch):
    from tests.test_igz_format3 import _scene
    from built_core.mesh import DeferredMesh
    monkeypatch.setattr(igz,'_LARGE_DOCUMENT',0)
    monkeypatch.setattr(igz,'_BULK_MIN',1)
    scene=_scene(tmp_path)
    path=tmp_path/'source.igz';igz.save_scene(scene,path)
    loaded=Scene();igz.load_into(loaded,path)
    # Depending on the configured engine, load may already materialize it;
    # both forms must round-trip, and deferred sources must stay deferred.
    kind=type(loaded.groups[0].mesh)
    snap=drain(snapshot_steps(loaded))
    assert type(loaded.groups[0].mesh) is kind
    out=tmp_path/'copy.igz';igz.write_prepared(snap,out,background=True)
    copy=Scene();igz.load_into(copy,out)
    assert len(copy.groups)==len(loaded.groups)
    assert len(copy.groups[0].mesh.faces)==len(loaded.groups[0].mesh.faces)


def test_snapshot_while_editing_preserves_root_and_group(tmp_path):
    from built_core.group import Group
    from built_core.mesh import Mesh
    scene=Scene()
    scene.mesh.add_edge(V(0,0,9),V(1,0,9))
    g=Group(Mesh(),'edited')
    g.mesh.add_edge(V(0,0,2),V(1,0,2))
    scene.groups.append(g)
    scene.begin_group_edit(g)
    snap=drain(snapshot_steps(scene))
    path=tmp_path/'editing.igz';igz.write_prepared(snap,path,background=True)
    recovered=Scene();igz.load_into(recovered,path)
    assert len(recovered.mesh.edges)==1
    assert recovered.mesh.edges[0].a.z()==9
    assert recovered.groups[0].mesh.edges[0].a.z()==2
    assert scene.edit_group is g  # saving never closes the user's group


def test_survey_arrays_and_images_are_detached(tmp_path):
    from tests.test_photomesh import _write_odm_tree, _datum_at_anchor
    from georef.photomesh import load_odm_obj
    import numpy as np
    scene=Scene()
    scene.photo_mesh=load_odm_obj(_write_odm_tree(tmp_path),_datum_at_anchor())
    image = solid_raster(8, 8, (51, 102, 170))
    scene.photo_mesh.images={0:image}
    expected=scene.photo_mesh.vertices.copy()
    snap=drain(snapshot_steps(scene))
    scene.photo_mesh.vertices[:]=999
    scene.photo_mesh.images[0] = solid_raster(8, 8, (255, 0, 0))
    path=tmp_path/'survey-snapshot.igz'
    igz.write_prepared(snap,path,background=True)
    recovered=Scene();igz.load_into(recovered,path)
    np.testing.assert_array_equal(recovered.photo_mesh.vertices,expected)
    assert recovered.photo_mesh.images[0].rgba()[2]>100


def test_autosave_finishes_during_continuous_camera_motion(win):
    _edit(win)
    win._on_autosave_tick()
    manager = win._background_autosave
    manager.timer.stop()
    deadline = time.monotonic() + 10
    ticks = 0
    while manager.busy and time.monotonic() < deadline:
        win.viewport.camera.distance *= 1.001
        manager.advance()
        ticks += 1
        time.sleep(.002)
    assert ticks > 1
    assert not manager.busy and manager.last_error is None
    doc = win.active_document()
    assert autosave.pending(doc.path, doc.untitled_no)


@pytest.mark.skipif(__import__("sys").platform != "darwin", reason="APFS recovery clone")
def test_recovery_keeps_unchanged_member_extents(tmp_path):
    import zipfile
    from tests.test_igz_format3 import _scene

    scene = _scene(tmp_path)
    base = tmp_path / "old.built"
    stage = tmp_path / "new.built"
    igz.write_prepared(drain(snapshot_steps(scene)), base, background=True)
    scene.groups[0].name = "Updated name"
    igz.write_prepared(drain(snapshot_steps(scene)), stage, background=True, recovery_base=base)
    with zipfile.ZipFile(base) as old, zipfile.ZipFile(stage) as new:
        assert new.testzip() is None
        assert set(old.namelist()) == set(new.namelist())
        assert len(new.infolist()) == len(set(new.namelist()))
        assert new.getinfo("document.json").header_offset > 0
        blocks = [k for k in old.namelist() if k.startswith("geom/")]
        assert blocks
        for key in blocks:
            assert new.getinfo(key).header_offset == old.getinfo(key).header_offset
    recovered = Scene()
    igz.load_into(recovered, stage)
    assert recovered.groups[0].name == "Updated name"


def test_untitled_catalogue_members_with_cut_and_repeat_survive_autosave(win, tmp_path):
    from built_core import command_protocol
    from built_core.solids import solid_volume
    from tests.test_live_repeat import repeat
    from tests.test_sketch_rows import apply, member
    doc = win.active_document()
    history = doc.viewport.history
    scene = doc.viewport.scene
    assert doc.path is None
    apply(history, "create_sweeps", sweeps=[
        member({"library": "en/he200a"}, [[0, 0, 0], [0, 0, 3]]),
        member({"library": "en/ipe200"}, [[4, 0, 1], [0, 0, 1]])])
    post, beam = scene.groups
    apply(history, "live_set", row=dict(kind="cut", owner=beam.uid, uid="c07000000000aa17",
          cutter={"body":post.uid}, name="Cope", operation="subtract", clearance=2))
    apply(history, "live_set", row=repeat(beam))
    win._on_autosave_tick()
    worker = win._background_autosave
    until(win, lambda: not worker.busy)
    recovered = autosave.pending(doc.path, doc.untitled_no)
    assert recovered and doc.autosaved_version is not None, worker.last_error
    manual = tmp_path / "Members.built"
    igz.save_scene(scene, manual)
    for path in (recovered, manual):
        back = Scene()
        igz.load_into(back, path)
        assert command_protocol.live_rows(back) == command_protocol.live_rows(scene)
        assert {g.uid: solid_volume(g) for g in back.groups} == pytest.approx(
            {g.uid: solid_volume(g) for g in scene.groups})
        assert all(solid_volume(g) > 0 for g in back.groups if g.uid in (post.uid, beam.uid))
