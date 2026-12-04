"""Drawing ownership, revision freezing, placement scope and capture parity."""
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace
from time import perf_counter

import numpy as np
import pytest


def fixture():
    from built_core.camera import OrbitCamera
    from built_core.composition import Composicion, MarcoVista
    from built_core.group import Group
    from built_core.scene import Scene
    from scripts.sheets_fixture import _box
    scene = Scene()
    inside, outside = Group(name="Near"), Group(name="Remote")
    _box(inside.mesh, 0, 0, 0, 2, 2, 2)
    _box(outside.mesh, 100, 100, 0, 102, 102, 2)
    scene.groups.extend([inside, outside])
    sheet = Composicion(name="Plan")
    frame = MarcoVista(view_key="std:top", cam_target=(1., 1., 0.), w_mm=100, h_mm=100,
                       scale_n=100, style="vectorial")
    sheet.frames.append(frame)
    scene.compositions.append(sheet)
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=scene, camera=OrbitCamera()),
                           window=lambda: None)
    return view, sheet, frame, inside, outside


def test_snapshot_survives_an_edit_and_scope_includes_both_ends_of_a_move():
    from built_render import sheet_frames
    from built_core import Matrix4
    view, _, frame, inside, outside = fixture()
    source = view.source_viewport
    task = sheet_frames.prepare_drawing(source, frame)
    while not task.advance():
        pass
    with ThreadPoolExecutor(1) as pool:
        old = pool.submit(task.draw).result()
    assert len(old["segs"]) > 0
    assert task.touches(inside.uid, False)
    assert not task.touches(outside.uid, False)
    move = Matrix4()
    move.translate(-100., -100., 0.)
    outside.xform = move
    assert task.touches(outside.uid, False)
    assert not task.touches(outside.uid, True)


def test_exports_share_a_drawing_and_an_issue_holds_until_the_next_revision(monkeypatch):
    from built_render import sheet_frames
    view, sheet, frame, _, _ = fixture()
    calls = []
    prepare = sheet_frames.prepare_drawing

    def counted(*args):
        calls.append(frame.uid)
        return prepare(*args)

    monkeypatch.setattr(sheet_frames, "prepare_drawing", counted)

    def exported():
        contents, _, _, errors = sheet_frames.frame_contents(view, [sheet])
        assert errors == []
        return contents[frame._doc_key]["segs"].copy()

    first = exported()
    np.testing.assert_array_equal(exported(), first)
    receipt = sheet_frames.set_sheet_issued(view, sheet, True)
    source = view.source_viewport
    source.scene.version += 1
    frame.scale_n *= 2
    np.testing.assert_array_equal(exported(), first)
    reopened = SimpleNamespace(source_viewport=source)
    sheet_frames.set_sheet_issued(reopened, sheet, True, snapshot=receipt)
    restored, _, _, errors = sheet_frames.frame_contents(reopened, [sheet])
    assert not errors
    np.testing.assert_array_equal(restored[frame._doc_key]["segs"], first)
    assert len(calls) == 1
    sheet_frames.set_sheet_issued(view, sheet, False)
    assert not np.array_equal(exported(), first)
    assert len(calls) == 2


def test_inputs_are_immutable_before_the_worker_starts():
    from built_render import sheet_frames
    from built_core import Vec3
    view, _, frame, inside, _ = fixture()
    source = view.source_viewport
    def capture():
        task = sheet_frames.prepare_drawing(source, frame)
        while not task.advance():
            pass
        return task
    before, held = capture().draw(), capture()
    inside.mesh.add_edge(Vec3(0, 3, 0), Vec3(4, 3, 0))
    with ThreadPoolExecutor(1) as pool:
        got = pool.submit(held.draw).result()
    np.testing.assert_array_equal(got["segs"], before["segs"])
    assert len(capture().draw()["segs"]) > len(got["segs"])


@pytest.mark.perf
def test_marking_a_model_edit_outside_two_hundred_plans():
    from built_core import Matrix4, Vec3
    from built_core.composition import MarcoVista
    from built_core.history import History, MoveGroupCommand
    from built_render import sheet_frames
    view, sheet, frame, _, outside = fixture()
    source = view.source_viewport
    history = source.history = History(source.scene)
    outside.xform = Matrix4()
    for _ in range(199):
        sheet.frames.append(MarcoVista(view_key=frame.view_key, cam_target=frame.cam_target,
                                      scale_n=frame.scale_n, style="vectorial"))
    assert not sheet_frames.frame_contents(view, [sheet])[-1]
    assert not sheet_frames._redraw_tick(view)
    samples = []
    for _ in range(25):
        history.execute(MoveGroupCommand(outside, Vec3(1, 0, 0)))
        start = perf_counter()
        assert not sheet_frames._redraw_tick(view)
        samples.append((perf_counter() - start) * 1000)
    # The first edit constructs the shared spatial index.
    print(f"marking 200 plans, first {samples[0]:.3f} ms, "
          f"median {np.median(samples[1:]):.3f} ms, max {max(samples[1:]):.3f} ms")
    assert np.median(samples[1:]) < .2


def test_edit_outside_every_crop_reuses_export_then_move_inside_redraws(monkeypatch):
    from built_render import sheet_frames
    from built_core.history import History, MoveGroupCommand
    from built_core import Vec3
    view, sheet, frame, inside, outside = fixture()
    source = view.source_viewport
    history = source.history = History(source.scene)
    calls = []
    original = sheet_frames.prepare_drawing
    def capture(*args):
        calls.append(True)
        return original(*args)
    monkeypatch.setattr(sheet_frames, "prepare_drawing", capture)
    def export():
        data, _, _, errors = sheet_frames.frame_contents(view, [sheet])
        assert not errors
        return data[frame._doc_key]["segs"].copy()
    baseline = export()
    history.execute(MoveGroupCommand(outside, Vec3(1, 0, 0)))
    np.testing.assert_array_equal(export(), baseline)
    assert len(calls) == 1
    history.execute(MoveGroupCommand(inside, Vec3(1, 0, 0)))
    assert not np.array_equal(export(), baseline)
    assert len(calls) == 2


def test_paper_crop_preserves_geometry_inside_the_frame():
    from built_render import sheet_frames
    view, _, frame, _, _ = fixture()
    source = view.source_viewport
    full = sheet_frames.drawing(source, frame)
    task = sheet_frames.prepare_drawing(source, frame)
    while not task.advance():
        pass
    cached = task.draw()
    lines = full["segs"].reshape(-1, 2, 2)
    inside = ((lines >= 0) & (lines <= [frame.w_mm, frame.h_mm])).all(axis=(1, 2))
    np.testing.assert_array_equal(cached["segs"], full["segs"][inside])
    np.testing.assert_array_equal(cached["kinds"], full["kinds"][inside])
    np.testing.assert_array_equal(cached["world"], full["world"][inside])


def test_loose_geometry_and_undo_cover_the_edited_edge():
    from built_core import Vec3
    from built_core.history import AddEdgeCommand, History
    from built_render import sheet_frames
    view, _, frame, _, _ = fixture()
    scene = view.source_viewport.scene
    history = History(scene)
    task = sheet_frames.prepare_drawing(view.source_viewport, frame)
    while not task.advance():
        pass
    task.draw()
    history.execute(AddEdgeCommand(Vec3(-15, 0, 0), Vec3(15, 0, 0)))
    mesh, = history.feed.since(0)["steps"][0].meshes
    boxes = np.asarray(task.mesh_boxes(mesh))
    assert boxes.shape == (1, 2, 3)
    np.testing.assert_array_equal(boxes[0], [[-15, 0, 0], [15, 0, 0]])
    history.undo()
    mesh, = history.feed.since(1)["steps"][0].meshes
    np.testing.assert_array_equal(task.mesh_boxes(mesh), boxes)


def test_full_view_svg_and_dxf_share_their_model_extent_pass(tmp_path, monkeypatch):
    from built_core import hlr
    from built_render import sheet_frames
    view, _, frame, _, _ = fixture()
    calls = []
    original = hlr.hlr_drawing
    def counted(*args, **kwargs):
        calls.append(True)
        return original(*args, **kwargs)
    monkeypatch.setattr(hlr, "hlr_drawing", counted)
    source = view.source_viewport
    assert sheet_frames.export_svg(source, frame, tmp_path / "view.svg")
    assert sheet_frames.export_dxf(source, frame, tmp_path / "view.dxf")
    assert len(calls) == 1


def test_a_document_with_only_shaded_plans_uses_the_same_edit_scope(monkeypatch):
    from time import monotonic, sleep
    from built_core import Matrix4, Vec3
    from built_core.history import History, MoveGroupCommand
    from built_render import sheet_frames
    view, sheet, frame, inside, outside = fixture()
    frame.style = "shaded"
    outside.xform = Matrix4()
    history = view.source_viewport.history = History(view.source_viewport.scene)
    renders = []
    monkeypatch.setattr(sheet_frames, "render", lambda v, f, k: renders.append(k) or True)
    def settle():
        end = monotonic() + 5
        while sheet_frames._redraw_tick(view, sheet):
            assert monotonic() < end
            sleep(.002)
    settle()
    assert renders == [frame._doc_key]
    history.execute(MoveGroupCommand(outside, Vec3(1, 0, 0)))
    assert not sheet_frames._redraw_tick(view, sheet)
    assert renders == [frame._doc_key]
    history.execute(MoveGroupCommand(inside, Vec3(1, 0, 0)))
    settle()
    assert renders == [frame._doc_key] * 2


@pytest.fixture(scope="module", params=["painted", "survey"])
def large_sheet_scene(request, tmp_path_factory):
    from built_core import links
    from built_core.scene import Scene
    from formats import igz
    from tests.test_big_model_budgets import painted_model
    from tests.test_library_huge_perf import large_document
    folder = tmp_path_factory.mktemp("sheet-capture")
    path = folder / "storey.built"
    if request.param == "painted":
        painted_model(path)
    else:
        host = Scene()
        host.groups.append(links.make_link(host, large_document(folder, survey=True), host_path=path))
        igz.save_scene(host, path)
    scene = Scene()
    igz.load_into(scene, path)
    return scene


@pytest.mark.perf
@pytest.mark.parametrize("direction", ["top", "front"])
def test_storey_capture_slices_and_worker_budget(large_sheet_scene, direction):
    from time import thread_time
    from built_core import Vec3
    from built_core.camera import OrbitCamera
    from built_core.composition import MarcoVista
    from built_core.section import SectionPlane
    from built_render import sheet_frames
    scene = large_sheet_scene
    if direction == "front":
        plane = SectionPlane(Vec3(0, 51.25, 0), Vec3(0, 1, 0))
        scene.section_planes.append(plane)
        scene.set_active_section(plane)
    frame = MarcoVista(view_key="std:" + direction, scale_n=100, w_mm=200, h_mm=150,
                       cam_target=(52, 52, 0), style="vectorial")
    source = SimpleNamespace(scene=scene, camera=OrbitCamera())
    cpu, wall = [], []
    def measured(call, *args):
        start, own = perf_counter(), thread_time()
        value = call(*args)
        cpu.append((thread_time() - own) * 1000)
        wall.append((perf_counter() - start) * 1000)
        return value
    task = measured(sheet_frames.prepare_drawing, source, frame)
    while not measured(task.advance):
        pass
    with ThreadPoolExecutor(1) as pool:
        start = perf_counter()
        data = pool.submit(task.draw).result()
        elapsed = perf_counter() - start
    assert len(data["segs"]) > 0
    print(f"{direction}: {len(cpu)} slices, max {max(cpu):.3f} ms CPU / "
          f"{max(wall):.3f} ms wall, worker {elapsed:.3f} s")
    # Other application windows and suite workers can deschedule this thread.
    assert max(cpu) <= 4
    assert elapsed < 2

def test_an_issued_legacy_sheet_keeps_each_frame_without_a_uid():
    from built_core.composition import MarcoVista
    from built_render import sheet_frames
    view, sheet, first, _, _ = fixture()
    second = MarcoVista(view_key=first.view_key, cam_target=first.cam_target,
                        scale_n=first.scale_n * 2, style="vectorial")
    sheet.frames.append(second)
    first.uid = second.uid = ""
    receipt = sheet_frames.set_sheet_issued(view, sheet, True)
    assert len(receipt) == 2 and first.uid == second.uid == ""
    reopened = SimpleNamespace(source_viewport=view.source_viewport)
    sheet_frames.set_sheet_issued(reopened, sheet, True, snapshot=receipt)
    data, _, _, errors = sheet_frames.frame_contents(reopened, [sheet])
    assert not errors
    assert not np.array_equal(data[first._doc_key]["segs"], data[second._doc_key]["segs"])
