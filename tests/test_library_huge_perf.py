# SPDX-License-Identifier: GPL-3.0-or-later
"""Measure from dispatch through the first rendered frame in a release launcher."""
import inspect
import json
import os
from pathlib import Path
import zipfile

import pytest

from scripts.isolated_launch import run

ROOT = Path(__file__).resolve().parents[1]
BUDGET_MS = {"open": 200, "components": 100, "materials": 100, "close": 50,
             "first_press": 50, "line_commit": 150, "erase_commit": 150}


def large_document(folder, *, survey=False, face_tags=0, nested_links=True):
    """3,000 distinct, painted 26x26 grids in four-deep assemblies, plus two links."""
    from built_core import Matrix4, Vec3 as V, links
    from built_core.group import Group
    from built_core.scene import Scene
    from built_core.materials import Material
    from formats import igz
    from tests.raster_samples import solid_raster

    folder.mkdir(exist_ok=True)
    result = folder / "assembly.built"
    seed = Scene()
    seed.mesh.add_face([V(-6,-6,0), V(-4,-6,0), V(-4,-4,0), V(-6,-4,0)])
    if survey:
        seed.mesh.add_face([V(1e6+x, y, 0) for x, y in ((0, 0), (1, 0), (0, 1))])
    texture = folder / "grid.png"
    solid_raster(4, 4, (45, 55, 65)).save(str(texture))
    for i in range(3000):
        name = f"Finish {i:04}"
        mat = Material(name, color=(.3, .4, .5))
        if survey and i < 200:
            texture = folder / f"grid-{i}.png"
            solid_raster(8, 8, (i, 55, 65)).save(str(texture))
            mat.texture = {"path": str(texture), "sw": 1., "sh": 1.}
        elif not survey and i % 150 == 0:
            mat.texture = {"path": str(texture), "sw": 1., "sh": 1.}
        seed.materials[name] = mat
    if face_tags:
        from built_core.layers import Layer
        for i in range(face_tags):
            seed.layers.append(Layer(f"Surface {i:02}"))
    grid = Group(name="Grid")
    grid.xform = Matrix4()
    for y in range(26):
        for x in range(26):
            f = grid.mesh.add_face([V(x,y,0), V(x+1,y,0), V(x+1,y+1,0), V(x,y+1,0)])
            f.attrs["mat"] = "Finish 0000"
            if face_tags:
                f.attrs["layer"] = f"Surface {(26*y + x) % face_tags:02}"
    seed.groups.append(grid)
    for i in range(2 if nested_links else 0):
        linked = Scene()
        linked.groups.append(Group(name=f"Linked part {i}"))
        name = f"Linked finish {i}"
        linked.materials[name] = Material(name, color=(.7, .3, .2))
        linked.groups[0].mesh.add_face([V(0,0,0), V(1,0,0), V(0,1,0)]).attrs["mat"] = name
        source = folder / f"source-{i}.built"
        igz.save_scene(linked, source)
        placement = links.make_link(seed, source, host_path=result)
        if survey:
            world = Matrix4()
            world.translate((i + 1) * 500000., 0., 0.)
            placement.xform = world
        seed.groups.append(placement)
    path = folder / "seed.built"
    igz.save_scene(seed, path)
    with zipfile.ZipFile(path) as src, zipfile.ZipFile(result, "w", zipfile.ZIP_DEFLATED, compresslevel=1) as dst:
        doc = json.loads(src.read("document.json"))
        scene = doc["scene"]
        base = scene["groups"].pop(0)
        template = scene["protos"][base["proto"]]
        block = src.read(template["geom"]["member"])
        for member in src.namelist():
            if member != "document.json":
                dst.writestr(member, src.read(member))
        # Reuse the encoded array layout. Each definition loads its own mesh.
        for i in range(3000):
            proto = json.loads(json.dumps(template).replace("Finish 0000", f"Finish {i:04}"))
            if survey and i < 200:
                for attrs in proto["geom"]["face_attrs"]:
                    attrs["texture"] = scene["materials"][i]["texture"]
            member = f"geom/grid-{i}.bin"
            proto["geom"]["member"] = member
            dst.writestr(member, block)
            placement = dict(base, proto=len(scene["protos"]), uid=f"{i+1:016x}", name=f"Part {i:04}")
            scene["protos"].append(proto)
            if i % 4:
                parent["children"] = [placement]
            else:
                scene["groups"].append(placement)
                placement["xform"] = list(placement["xform"])
                placement["xform"][12:15] = [40 + 28*(i//4%30), 40 + 28*(i//120), 0]
                if survey:
                    placement["xform"][12] += (i // 4 % 3) * 500000.
            parent = placement
        dst.writestr("document.json", json.dumps(doc))
    return result


def setup(app):
    """Temporary test plugin, executed by the release binary's script runner."""
    import json
    from pathlib import Path
    from time import perf_counter
    from built_render import chrome_sheet as sheet, wgpu_library as library

    from built_core import Vec3 as V
    win = app.window
    values = {}

    def frame():
        win._host.frame()

    def timed(key, action):
        start = perf_counter()
        action()
        frame()
        values[key] = (perf_counter() - start) * 1000

    def tab(name):
        sheet.action(win, sheet.SEP.join(("library", "tab", name)))
        assert library._state(win._host.view)["type"] == name

    def click(x):
        win._host.pointer("press", x, 480, 1, 1)
        win._host.pointer("release", x, 480, 1)

    def start():
        assert win._host.state()["instances"] >= 3000 and len(app.scene.materials) >= 3000
        app.viewport.camera.set_view("top")
        app.viewport.camera.fit_to(V(-8,-8,0), V(8,8,0))
        frame()

    def open_sheet():
        timed("open", lambda: library.open_library(win, "materials"))
        assert sheet.shown(win) and len(library._state(win._host.view)["items"]) >= 3000

    def components():
        timed("components", lambda: tab("components"))
        assert sum(k.startswith("cm:") for k in library._state(win._host.view)["items"]) >= 3000

    def close_sheet():
        timed("close", lambda: sheet.close(win))
        assert not sheet.shown(win)

    def finish():
        assert len(app.scene.mesh.edges) == 4 and win._host.state()["errors"] == 0, values
        Path(__file__).with_suffix(".json").write_text(json.dumps(values))

    def line():
        timed("line_commit", lambda: click(560))
        assert len(app.scene.mesh.edges) == 5, values

    for name, action in [
        ("Prepare view", start), ("Open", open_sheet),
        ("Components", components),
        ("Materials", lambda: timed("materials", lambda: tab("materials"))),
        ("Close", close_sheet),
        ("First press", lambda: timed("first_press", lambda: win._host.pointer("press", 400, 480, 1, 1))),
        ("Commit line", line), ("Erase", lambda: timed("erase_commit", lambda: click(480))),
        ("Record", finish),
    ]:
        app.add_menu_action(name, action)


def measurement_script():
    steps = ["wait 700"]
    for i in range(9):
        if i == 5:
            steps.extend(["tool line", "move 400 480", "wait 150"])
        elif i == 6:
            steps.extend(["release 400 480", "move 560 480", "wait 150"])
        elif i == 7:
            steps.extend(["key escape", "tool eraser", "move 480 480", "wait 150"])
        steps.extend([f"menu extension:library_budget:{i}", "wait 100"])
    return "\n".join([*steps, "state", "quit", ""])


@pytest.mark.perf
@pytest.mark.window
@pytest.mark.skipif(os.environ.get("BUILT_WINDOW_TESTS") != "1", reason="requires a native window")
def test_large_document_interaction_budgets(tmp_path):
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    source = large_document(tmp_path)
    script = tmp_path / "measure.txt"
    script.write_text(measurement_script())
    trials = []
    for attempt in range(3):
        profile = tmp_path / f"profile-{attempt}"
        plugin = profile / "data/built/plugins/library_budget.py"
        plugin.parent.mkdir(parents=True)
        plugin.write_text(inspect.getsource(setup))
        result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv",
                      "--size", "1280x800", "--script", script, source],
                     settings=profile, capture_output=True, text=True, timeout=180)
        report = plugin.with_suffix(".json")
        assert result.returncode == 0 and report.exists(), result.stderr
        trials.append(json.loads(report.read_text()))
        print(trials[-1])
        best = {key: min(trial[key] for trial in trials) for key in BUDGET_MS}
        overruns = [f"{key}: best {best[key]:.1f} ms (budget {limit} ms)"
                    for key, limit in BUDGET_MS.items() if best[key] >= limit]
        if not overruns:
            return
    pytest.fail("\n".join(overruns))


def navigation_setup(app):
    import json
    from pathlib import Path
    from time import perf_counter, sleep
    from built_core import Input, Vec3

    host = app.window._host
    report = Path(__file__).with_suffix(".json")
    frames = []

    def frame(action, *args):
        start = perf_counter()
        action(*args)
        host.frame()
        frames.append((perf_counter() - start) * 1000)

    def travel():
        view = host.view
        start = view.full_packs
        for site in (0., 500000., 1000000.):
            # Visit each linked site and navigate within it using host input.
            frame(setattr, app.viewport.camera, "target", Vec3(site, 30., 0.))
            for modifiers in (Input.ShiftModifier, 0):
                frame(host.pointer, "press", 310, 285, 4, 4, modifiers)
                for x in range(330, 571, 20):
                    frame(host.pointer, "move", x, 285, 0, 4, modifiers)
                frame(host.pointer, "release", 570, 285, 4, 0, modifiers)
            for notch in (-120, 120):
                frame(host.wheel, 430, 290, 0, 0, 0, notch)
        # Include the handoff after the last gesture releases the camera.
        until = perf_counter() + 5
        while getattr(view, "_precision_request", None) is not None:
            sleep(.008)
            frame(host.timers.run_due)
            assert perf_counter() < until, "the settled frame never landed"
        report.write_text(json.dumps(dict(frames=frames, packs=view.full_packs-start,
                                          rows=len(view.packed.uids), textures=len(view.packed.texture_paths),
                                          wide=view.packed.bake_focus is not None)))

    app.add_menu_action("Navigate survey sites", travel)


@pytest.mark.perf
@pytest.mark.window
@pytest.mark.skipif(os.environ.get("BUILT_WINDOW_TESTS") != "1", reason="requires a native window")
def test_survey_navigation_budget(tmp_path):
    import math
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    source = large_document(tmp_path, survey=True)
    profile = tmp_path / "profile"
    plugin = profile / "data/built/plugins/navigation_budget.py"
    plugin.parent.mkdir(parents=True)
    plugin.write_text(inspect.getsource(navigation_setup).replace("def navigation_setup(", "def setup("))
    settings = profile / "Built/Built.ini"
    settings.parent.mkdir()
    recents = []
    for i in range(24):
        path = tmp_path / f"recent-{i}.built"
        if i % 3:
            os.link(tmp_path / "source-0.built", path)
        recents.append({"path": str(path), "pinned": i < 4})
    settings.write_text("[home]\nrecent_files=" + json.dumps(json.dumps(recents)) + "\n")
    script = tmp_path / "navigation.txt"
    script.write_text("wait-open\nwait 800\nmenu extension:navigation_budget:0\nwait 300\nstate\nquit\n")
    result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv",
                  "--size", "900x650", "--script", script, source],
                 settings=profile, capture_output=True, text=True, timeout=300)
    report = plugin.with_suffix(".json")
    assert result.returncode == 0 and report.exists(), result.stderr
    data = json.loads(report.read_text())
    assert data["wide"] and data["rows"] >= 3000 and data["textures"] >= 200
    assert data["packs"] == 0, data["packs"]
    frames = sorted(data["frames"])
    p95 = frames[math.ceil(.95 * len(frames)) - 1]
    print(f"survey navigation p95 {p95:.2f} ms, max {max(frames):.2f} ms")
    assert p95 < 33 and max(frames) < 100, (p95, max(frames), data["frames"])


def visibility_setup(app):
    import json
    from pathlib import Path
    from time import perf_counter, sleep
    from built_core import Input, autosave
    import views.wgpu_ui as ui

    host = app.window._host
    view = host.view

    report = Path(__file__).with_suffix(".json")

    def toggle(filename):
        win = app.window
        ui._tree(view, win)
        node = next(key for key, row in view._ui_tree["nodes"].items()
                    if row["kind"] == "link" and filename in row["name"])
        packs = view.full_packs
        toggles = []
        hidden = []
        for _ in range(2):
            start = perf_counter()
            ui._tree_action(win, view, ui.SEP.join(("eye", "n:" + node)))
            host.frame()
            toggles.append((perf_counter() - start) * 1000)
            hidden.append(int((view.packed.instances["info"][:, 2] & 1).sum()))
        return dict(toggles=toggles, hidden=hidden, packs=view.full_packs - packs)

    def toggle_assembly():
        report.write_text(json.dumps(toggle("assembly")))

    def measure():
        win = app.window
        data = toggle("source-0")
        frames = []
        slowest = {}
        doc = win.active_document()
        host.pointer("press", 310, 285, 4, 4, Input.ShiftModifier)
        start = perf_counter()
        win._on_autosave_tick()
        host.frame()
        frames.append((perf_counter() - start) * 1000)
        save = win._background_autosave
        writing = False
        deadline = perf_counter() + 150
        while save.busy and perf_counter() < deadline:
            start = perf_counter()
            host.pointer("move", 315 + len(frames) % 40, 285, 0, 4, Input.ShiftModifier)
            moved = perf_counter()
            host.timers.run_due()
            advanced = perf_counter()
            host.frame()
            done = perf_counter()
            frames.append((done - start) * 1000)
            if frames[-1] > slowest.get("total", 0):
                slowest = dict(total=frames[-1], input=(moved - start) * 1000,
                               timers=(advanced - moved) * 1000, render=(done - advanced) * 1000,
                               writing=save.writing)
            writing |= save.writing
            sleep(.002)
        host.pointer("release", 330, 285, 4, 0, Input.ShiftModifier)
        data.update(frames=frames, slowest=slowest, saved=bool(autosave.pending(doc.path, doc.untitled_no)),
                    writing=writing, error=save.last_error, slice_ms=save.max_slice_seconds * 1000)
        report.write_text(json.dumps(data))

    app.add_menu_action("Measure link visibility and recovery", measure)
    app.add_menu_action("Measure linked assembly", toggle_assembly)


@pytest.mark.perf
@pytest.mark.window
@pytest.mark.skipif(os.environ.get("BUILT_WINDOW_TESTS") != "1", reason="requires a native window")
def test_survey_link_visibility_and_recovery_budget(tmp_path):
    from built_core import links
    from built_core.scene import Scene
    from formats import igz

    source = large_document(tmp_path, survey=True)
    composite = tmp_path / "linked-survey.built"
    scene = Scene()
    scene.groups.append(links.make_link(scene, source, host_path=composite))
    igz.save_scene(scene, composite)
    del scene
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))

    def run_document(path, action, minimum_hidden):
        profile = tmp_path / f"profile-{action}"
        plugin = profile / "data/built/plugins/visibility_budget.py"
        plugin.parent.mkdir(parents=True)
        plugin.write_text(inspect.getsource(visibility_setup).replace("def visibility_setup(", "def setup("))
        script = profile / "visibility.txt"
        script.write_text(f"wait-open\nwait 800\nmenu extension:visibility_budget:{action}\nstate\nquit\n")
        result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv",
                      "--size", "900x650", "--script", script, path],
                     settings=profile, capture_output=True, text=True, timeout=220)
        report = plugin.with_suffix(".json")
        assert result.returncode == 0 and report.exists(), result.stderr
        data = json.loads(report.read_text())
        assert data["packs"] == 0, data["packs"]
        assert data["hidden"][0] - data["hidden"][1] >= minimum_hidden, data["hidden"]
        print(f"{path.name} hide/show ms {data['toggles']}")
        assert max(data["toggles"]) < 50, data["toggles"]
        return data

    # Toggle a mounted file containing the entire survey, then capture the
    # actual two-million-face document (links save as external references).
    run_document(composite, 1, 3000)
    data = run_document(source, 0, 1)
    assert data["saved"] and data["writing"] and data["error"] is None, data["error"]
    assert data["frames"] and max(data["frames"]) < 33, (max(data["frames"]), data["slowest"], data["slice_ms"])


@pytest.mark.perf
def test_visibility_masks_for_large_placement_sets(native_host):
    from time import perf_counter
    from built_core import Vec3
    from built_core.group import Group
    from built_core.layers import Layer
    from built_core.mesh import Mesh
    from built_core.protocol import commands

    scene = native_host.viewport.scene
    scene.clear()
    scene.layer_folders = ["Assembly"]
    scene.layers.extend([Layer("Brackets", folder="Assembly"), Layer("Panels", folder="Assembly")])
    mesh = Mesh()
    mesh.add_face([Vec3(0, 0, 0), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    groups = []
    for i in range(110_000):
        group = Group(mesh)
        group.layer = "Brackets" if i < 10_000 else "Panels"
        groups.append(group)
    scene.groups = groups
    view = native_host.view
    view.set_scene(scene)
    packed = view.packed
    for target, count in [({"tags": ["Brackets"]}, 10_000), ({"tags": ["Panels"]}, 100_000),
                          ({"folders": ["Assembly"]}, 110_000)]:
        for visible in (False, True):
            start = perf_counter()
            commands.set_tag_state(native_host.viewport.history, visible=visible, **target)
            view.set_scene(scene)
            elapsed = (perf_counter() - start) * 1000
            assert view.packed is packed
            assert (packed.instances["info"][:, 2] & 1).sum() == (0 if visible else count)
            print(f"{count:,} placements, visible={visible}, {elapsed:.2f} ms")


@pytest.mark.perf
def test_tag_on_faces_of_ten_thousand_prototypes(native_host):
    from time import perf_counter
    from built_core import Vec3
    from built_core.group import Group
    from built_core.layers import Layer
    from built_core.protocol import commands
    from tests.shell_isolation import attach_test_renderer

    attach_test_renderer(native_host)
    scene = native_host.viewport.scene
    scene.clear()
    scene.layers.append(Layer("Panels"))
    groups = []
    for i in range(10_000):
        group = Group()
        for x in (0, 3):
            face = group.mesh.add_face([Vec3(x, 0, 0), Vec3(x + 1, 0, 0), Vec3(x, 1 + i * .0001, 0)])
            if x == 0:
                face.attrs["layer"] = "Panels"
        groups.append(group)
    scene.groups = groups
    view = native_host.view
    view.set_scene(scene, focus=(0., 0., 0.))
    packed, packs = view.packed, view.full_packs
    assert len(packed.commands) == 10_000
    assert view.renderer.tag_topology_bytes > 0
    initial_reader = view._inference_worker.lease
    for visible in (False, True) * 3:
        start = perf_counter()
        commands.set_tag_state(native_host.viewport.history, tags=["Panels"], visible=visible)
        view.set_scene(scene)
        elapsed = (perf_counter() - start) * 1000
        assert view.full_packs == packs and view.packed is packed
        assert (packed.commands["count"] == (6 if visible else 3)).all()
        print(f"10,000 mixed prototypes, visible={visible}, {elapsed:.2f} ms")
        assert elapsed < 50
    assert initial_reader.released


def process_memory():
    import ctypes

    # Darwin's stable rusage_info_v4 ABI (sys/resource.h). Values are bytes.
    class Usage(ctypes.Structure):
        _fields_ = [("uuid", ctypes.c_uint8 * 16), ("before_rss", ctypes.c_uint64 * 6),
                    ("rss", ctypes.c_uint64), ("footprint", ctypes.c_uint64),
                    ("before_peak", ctypes.c_uint64 * 20), ("peak", ctypes.c_uint64),
                    ("tail", ctypes.c_uint64 * 6)]

    usage = Usage()
    lib = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    if lib.proc_pid_rusage(os.getpid(), 4, ctypes.byref(usage)):
        raise OSError(ctypes.get_errno(), "proc_pid_rusage")
    assert usage.peak >= usage.footprint > 0
    return dict(rss=usage.rss, footprint=usage.footprint, peak=usage.peak)



def metal_allocated_bytes():
    """Live resources allocated on the process's default Metal device."""
    import ctypes

    metal = ctypes.CDLL("/System/Library/Frameworks/Metal.framework/Metal")
    objc = ctypes.CDLL("/usr/lib/libobjc.A.dylib")
    metal.MTLCreateSystemDefaultDevice.restype = ctypes.c_void_p
    objc.sel_registerName.argtypes = [ctypes.c_char_p]
    objc.sel_registerName.restype = ctypes.c_void_p
    objc.objc_msgSend.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    objc.objc_msgSend.restype = ctypes.c_uint64
    objc.objc_release.argtypes = [ctypes.c_void_p]
    objc.objc_release.restype = None
    device = metal.MTLCreateSystemDefaultDevice()
    if not device:
        return None
    try:
        return objc.objc_msgSend(device, objc.sel_registerName(b"currentAllocatedSize"))
    finally:
        objc.objc_release(device)

def replay(path, mode):
    """Run each ownership case in a fresh process for independent high-water marks."""
    from collections import Counter
    import gc
    from time import perf_counter
    from unittest.mock import patch

    import built_core
    from built_core.history import History
    from built_core.scene import Scene
    from formats import igz
    from tests.test_mount_changes import edge
    from tests.test_mount_projections import mount

    reads = Counter()
    read = igz._read_geometry_native

    def counted(reader, archive, file, payload, names, out):
        reads.update((str(file), name) for name in names)
        return read(reader, archive, file, payload, names, out)

    phases = {}
    packs = {}
    pack_times = {}
    lifetime_ms = {}
    mounts = []
    updates = []
    with zipfile.ZipFile(path) as archive:
        members = [n for n in archive.namelist() if n.startswith("geom/")]

    def phase(name):
        phases[name] = dict(**process_memory(), member_reads=reads.total(), packs=len(packs))

    def pack(key, scene):
        start = perf_counter()
        packed = built_core.pack_scene(scene)
        packs[key] = {field: getattr(packed, field).nbytes for field in
                      ("vertices", "indices", "materials", "instances", "commands")}
        packs[key]["reused_draw_bytes"] = getattr(packed, "_reused_draw_bytes", 0)
        pack_times[key] = (perf_counter() - start) * 1000
        return packed

    def lease(host):
        return built_core.link_definition(host.groups[0])[0]._document_lease

    with patch.object(igz, "_read_geometry_native", counted):
        phase("start")
        if mode == "partial":
            subset = Scene()
            mount(subset, path, select={"uids": ["0000000000000001"]})
            partial = lease(subset).member_count
            phase("partial")
        editor = Scene()
        start = perf_counter()
        igz.load_into(editor, path)
        lifetime_ms["open_editor"] = (perf_counter() - start) * 1000
        identity = editor._document_lease.document_id
        if mode == "partial":
            assert lease(subset).document_id == identity
            assert 0 < partial < lease(subset).member_count
            del subset
        phase("source")
        source_pack = pack("source", editor)
        phase("source_resident")
        source_reads = reads.total()
        hosts = []
        for i in range(2):
            host = Scene()
            source = path if mode != "independent" else path.with_name(f"copy-{i}.built")
            gc.collect()
            start = perf_counter()
            wrapper = mount(host, source)
            assert len(wrapper.children) == len(editor.groups)
            transform = built_core.Matrix4()
            transform.translate(i * 500000., 0., 0.)
            wrapper.xform = transform
            # The first poll installs host cursors and occurrence indexes. This
            # and the first traversal must be inside the warm-mount budget.
            assert not built_core.poll_mounted_sources(host)
            mounts.append((perf_counter() - start) * 1000)
            tracker = built_core.InstanceUpdates(host, pack(f"host{i+1}", host))
            tracker.observe(History(host))
            assert not built_core.poll_mounted_sources(host)
            hosts.append((host, tracker))
            phase(f"host{i+1}")
        del host, wrapper, tracker
        stores = {id(s): s for s in [editor._document_lease.source, *(lease(h).source for h, _ in hosts)]}
        source_bytes = sum(len(data) for s in stores.values() for m in members
                           if (data := s.member(m)) is not None)
        store_count = len(stores)
        del stores, data
        assert store_count == (3 if mode == "independent" else 1)
        if mode != "independent":
            # Count extents pinned by an earlier live pack, excluding duplicate
            # geometry discovered inside the current bake.
            for host_pack in (packs["host1"], packs["host2"]):
                assert host_pack["reused_draw_bytes"] >= .95 * (
                    host_pack["vertices"] + host_pack["indices"]
                ), host_pack
            # Both host projections, including their draw and picking state,
            # must fit inside the cost of two independent geometry buffers.
            geometry = packs["source"]["vertices"] + packs["source"]["indices"]
            growth = phases["host2"]["footprint"] - phases["source_resident"]["footprint"]
            assert growth <= 2 * geometry, (growth, geometry)
            assert reads.total() == source_reads
            assert max(reads.values()) == 1
            history = History(editor)
            for i in range(8):
                if i % 2:
                    assert history.undo()
                else:
                    edge(history, 4)
                committed = perf_counter()
                for host, tracker in hosts[::1 if i % 2 else -1]:
                    start = perf_counter()
                    assert built_core.poll_mounted_sources(host)
                    projected = perf_counter()
                    delta = tracker.diff(host)
                    assert delta is not None
                    tracker.apply(*delta)
                    done = perf_counter()
                    changed_rows = sum(len(rows) for rows in tracker.changed_code_rows.values())
                    assert len(tracker.changed) == changed_rows == 1
                    assert len(host.groups[0].mesh.edges) == len(editor.mesh.edges)
                    range_changes = len(getattr(tracker.packed, "_range_changes", ()))
                    assert range_changes == 0
                    updates.append(dict(queue_ms=(start-committed)*1000,
                                        projection_ms=(projected-start)*1000,
                                        resident_ms=(done-projected)*1000,
                                        changed=len(tracker.changed), changed_rows=changed_rows,
                                        range_changes=range_changes))
            del history, host, tracker, delta
        else:
            assert reads.total() == source_reads + 2 * len(members)
        start = perf_counter()
        del editor, source_pack
        gc.collect()
        lifetime_ms["close_editor"] = (perf_counter() - start) * 1000
        phase("close_editor")
        start = perf_counter()
        hosts.pop()
        gc.collect()
        lifetime_ms["close_host"] = (perf_counter() - start) * 1000
        phase("one_host")
        if mode != "independent":
            assert lease(hosts[0][0]).document_id == identity
        start = perf_counter()
        hosts.clear()
        gc.collect()
        lifetime_ms["last_release"] = (perf_counter() - start) * 1000
        phase("last_release")
        reopened = Scene()
        igz.load_into(reopened, path)
        assert reopened._document_lease.document_id != identity
    return dict(mode=mode, phases=phases, lifetime_ms=lifetime_ms, pack_ms=pack_times, mounts_ms=mounts, edits=updates,
                unique_stores=store_count, source_member_bytes=source_bytes, packed_bytes=packs)


def record_link_measurement(name, data):
    print(json.dumps(data), flush=True)
    destination = os.environ.get("BUILT_LINK_RESULTS")
    if destination:
        folder = Path(destination)
        folder.mkdir(parents=True, exist_ok=True)
        (folder / f"{name}.json").write_text(json.dumps(data, indent=2) + "\n")


@pytest.mark.perf
@pytest.mark.skipif(os.environ.get("BUILT_PERF") != "1", reason="release measurement")
def test_shared_link_release_matrix(tmp_path):
    import shutil
    import sys

    if sys.platform != "darwin":
        pytest.skip("physical footprint measurement uses Darwin libproc")
    source = large_document(tmp_path, survey=True, face_tags=2)
    # Independent filesystem identities force three actual source stores. The
    # small nested links still resolve relative to the same parent directory.
    for i in range(2):
        shutil.copyfile(source, tmp_path / f"copy-{i}.built")
    warm = []
    for mode in ("shared", "independent", "partial"):
        if mode == "partial":
            # Nested descriptors require full dependency coverage. Use the
            # same grid payload as a leaf to exercise actual partial hydration.
            source = large_document(tmp_path / "leaf", survey=True, face_tags=2, nested_links=False)
        report = tmp_path / f"{mode}.json"
        result = run([sys.executable, "-m", "tests.test_library_huge_perf", source, mode, report],
                     cwd=ROOT, capture_output=True, text=True, timeout=600)
        assert result.returncode == 0, result.stderr
        data = json.loads(report.read_text())
        record_link_measurement(f"model-{mode}", data)
        if mode != "independent":
            warm.extend(data["mounts_ms"])
    assert max(warm) < 50, warm


def shared_window_setup(app, independent=False):
    import json
    import weakref
    import zipfile
    from pathlib import Path
    from time import perf_counter, sleep
    from contextlib import ExitStack
    from unittest.mock import patch

    import built_core
    from formats import igz
    from tests.test_mount_changes import accept, edge
    from tests.test_library_huge_perf import process_memory, metal_allocated_bytes

    win = app.window
    scenes = []
    hosts = []
    first_draw = []
    samples = []
    window_memory = {}
    observed = set()
    pending = {}
    editor = None

    def resident_memory(view):
        packed = view.packed
        return dict(**process_memory(), metal=metal_allocated_bytes(),
                    vertex_bytes=packed.vertices.nbytes, index_bytes=packed.indices.nbytes,
                    reused_draw_bytes=getattr(packed, "_reused_draw_bytes", 0))

    def prepare():
        nonlocal editor
        editor = win._doc
        scenes.append(weakref.ref(editor.viewport.scene))
        window_memory["editor"] = resident_memory(win._host.view)
        for i in range(2):
            host = win.new_document()
            start = perf_counter()
            source = Path(editor.path)
            if independent:
                source = source.with_name(f"copy-{i}.built")
            win.link_igz_path(source, at=(i * 500000., 0., 0.))
            assert win._host.frame() is not None
            first_draw.append((perf_counter() - start) * 1000)
            hosts.append(host)
            scenes.append(weakref.ref(host.viewport.scene))
            window_memory[f"host{i+1}"] = resident_memory(win._host.view)

    def observe(host):
        view = host.stand_in
        win.activate_document(host)
        assert list(host.viewport.scene.selection) == [host.viewport.scene.groups[0]]
        site = hosts.index(host)
        camera = host.viewport.camera
        camera.set_view("iso" if site else "top")
        offset = site * 500000.
        camera.fit_to(built_core.Vec3(offset-8, -8, 0), built_core.Vec3(offset+8, 8, 0))
        assert win._host.frame() is not None
        if site in observed:
            return
        observed.add(site)
        draw, set_scene = view.draw_frame, view.set_scene

        def update(*args, **kwargs):
            start = perf_counter()
            result = set_scene(*args, **kwargs)
            if pending.get("view") is view:
                pending["update_ms"] += (perf_counter()-start)*1000
            return result

        def frame():
            result = draw()
            submitted = perf_counter()
            if result is not None and pending.get("view") is view:
                assert pending.get("polled"), "frame returned without consuming the edit"
                assert view.full_packs == pending["packs"]
                assert len(host.viewport.scene.groups[0].mesh.edges) == len(editor.viewport.scene.mesh.edges)
                samples.append(dict(queue_ms=pending["queue_ms"], projection_ms=pending["projection_ms"],
                                    update_ms=pending["update_ms"], present_ms=(submitted-pending["commit"])*1000))
                pending.clear()
            return result

        view.draw_frame = frame
        view.set_scene = update

    original = built_core.poll_mounted_sources
    def poll(scene):
        start = perf_counter()
        changed = original(scene)
        if changed and pending and pending["scene"] is scene:
            pending.update(polled=True, queue_ms=(start-pending["commit"])*1000,
                           projection_ms=(perf_counter()-start)*1000)
        return changed

    def edit():
        assert not pending, "previous edit did not reach a frame"
        if len(samples) % 2:
            assert editor.viewport.history.undo()
        else:
            edge(editor.viewport.history, 4)
        pending.update(commit=perf_counter(), view=win._host.view, scene=win._doc.viewport.scene,
                       packs=win._host.view.full_packs, update_ms=0.)
        # Return to winit. The history feed requests the next normal redraw.

    def finish():
        assert not pending and len(samples) == 40
        window_memory["edits"] = dict(**process_memory(), metal=metal_allocated_bytes())
        win.activate_document(editor)
        edge(editor.viewport.history, 8)
        for host in hosts:
            built_core.poll_mounted_sources(host.viewport.scene)
        cursors = [c for doc in hosts for c in built_core.DocumentHistory.mount_changes(doc.viewport.scene.groups[0])]
        for c in cursors:
            accept(c)
        before = [doc.stand_in.full_packs for doc in hosts]
        window_memory["before_save"] = dict(**process_memory(), metal=metal_allocated_bytes())
        with ExitStack() as checks:
            observed_work = []
            for target, names in [(igz, ("load_into", "_load_into_inner", "_read_geometry_members", "_read_geometry_native")),
                                  *((doc.stand_in, ("_upload", "set_scene")) for doc in hosts)]:
                for name in names:
                    guard = patch.object(target, name, wraps=getattr(target, name))
                    observed_work.append(checks.enter_context(guard))
            editor_packs = editor.stand_in.full_packs
            assert win._on_save()
            assert editor.stand_in.full_packs == editor_packs
            with zipfile.ZipFile(editor.path) as archive:
                assert archive.read("thumbnail.png").startswith(b"\x89PNG\r\n\x1a\n")
            watcher = win._link_watcher()
            for delay in (1.05, .45):
                sleep(delay)
                watcher.poll()
            assert all(c.poll() is None for c in cursors)
            assert not any(built_core.poll_mounted_sources(doc.viewport.scene) for doc in hosts)
            for work in observed_work:
                work.assert_not_called()
        assert before == [doc.stand_in.full_packs for doc in hosts]
        window_memory["save"] = dict(**process_memory(), metal=metal_allocated_bytes())

        # Replace the saved source with its earlier synthetic revision while
        # only mounts remain. Both hosts must see the replacement.
        from collections import Counter
        import os
        source = Path(editor.path)
        assert win.close_document(editor)
        window_memory["before_replace"] = dict(**process_memory(), metal=metal_allocated_bytes())
        old_edges = len(hosts[0].viewport.scene.groups[0].mesh.edges)
        reads = Counter()
        read = igz._read_geometry_native
        def count(reader, archive, path, payload, names, out):
            if Path(path).resolve() == source.resolve():
                reads.update(names)
            return read(reader, archive, path, payload, names, out)

        with patch.object(igz, "_read_geometry_native", count):
            os.replace(source.with_suffix(".before"), source)
            for delay in (1.05, .45, 1.05):
                sleep(delay)
                watcher.poll()
            assert all(len(doc.viewport.scene.groups[0].mesh.edges) == old_edges-1 for doc in hosts)
            assert reads and max(reads.values()) == 1, reads
        window_memory["replace"] = dict(**process_memory(), metal=metal_allocated_bytes())
        report = dict(first_draw_ms=first_draw, samples=samples, replacement_members=reads.total(),
                      window_memory=window_memory)
        Path(__file__).with_suffix(".json").write_text(json.dumps(report))

    def close_editor():
        nonlocal editor
        if editor in win.documents():
            assert win.close_document(editor)
        editor = None

    def close_host():
        from built_render import chrome_dialogs
        doc = hosts.pop()
        view = doc.stand_in
        # Drop our bound callbacks along with the view they measured.
        for method in ("draw_frame", "set_scene"):
            if method in vars(view):
                delattr(view, method)
        with patch.object(chrome_dialogs, "ask", return_value="discard"):
            assert win.close_document(doc)

    def record_release():
        import gc
        gc.collect()
        name = ("last_release", "one_host", "close_editor")[len(hosts)]
        if not hosts and name in window_memory:
            name = "settled"
        window_memory[name] = dict(**process_memory(), metal=metal_allocated_bytes())
        if name == "settled":
            window_memory[name]["surviving_scenes"] = sum(ref() is not None for ref in scenes)
        report = Path(__file__).with_suffix(".json")
        data = json.loads(report.read_text()) if report.exists() else dict(first_draw_ms=first_draw)
        data["window_memory"] = window_memory
        report.write_text(json.dumps(data))

    built_core.poll_mounted_sources = poll
    app.add_menu_action("Prepare mounted documents", prepare)
    app.add_menu_action("Observe first host", lambda: observe(hosts[0]))
    app.add_menu_action("Observe second host", lambda: observe(hosts[1]))
    app.add_menu_action("Edit source", edit)
    app.add_menu_action("Record shared edit frames", finish)
    app.add_menu_action("Close source tab", close_editor)
    app.add_menu_action("Close mounted host", close_host)
    app.add_menu_action("Measure released resources", record_release)


def shared_window_measurement(tmp_path, mode):
    import re
    import shutil
    import sys
    if sys.platform != "darwin":
        pytest.skip("window memory measurements use Metal and Darwin libproc")
    source = large_document(tmp_path, survey=True, face_tags=2)
    independent = mode == "independent"
    if independent:
        for i in range(2):
            shutil.copyfile(source, source.with_name(f"copy-{i}.built"))
    elif mode == "shared":
        shutil.copyfile(source, source.with_suffix(".before"))
    profile = tmp_path / "profile"
    plugin = profile / "data/built/plugins/shared_window.py"
    plugin.parent.mkdir(parents=True)
    plugin.write_text(inspect.getsource(shared_window_setup).replace(
        "def shared_window_setup(app, independent=False):", f"def setup(app, independent={independent}):"))
    script = profile / "measure.txt"
    actions = [0]
    if mode == "shared":
        for host in (1, 2, 1, 2):
            actions.extend([host, *([3] * 10)])
        actions.append(4)
    actions.extend([5, 7, 6, 7, 6, 7])
    steps = ["wait-open", "wait 800"]
    for action in actions:
        steps.extend([f"menu extension:shared_window:{action}", "wait 150"])
    steps.extend(["wait 2000", "menu extension:shared_window:7"])
    script.write_text("\n".join([*steps, "state", "quit", ""]))
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv",
                  "--size", "900x650", "--script", script, source],
                 settings=profile, capture_output=True, text=True, timeout=600)
    assert result.returncode == 0 and plugin.with_suffix(".json").exists(), result.stderr
    report = plugin.with_suffix(".json")
    data = json.loads(report.read_text())
    rate = re.search(r"\[built\] display refresh millihertz (\d+)", result.stderr)
    data["display_hz"] = int(rate[1]) / 1000 if rate else None
    report.write_text(json.dumps(data, indent=2))
    record_link_measurement(f"window-{mode}", data)
    return data


@pytest.fixture(scope="module")
def edited_link_replay(tmp_path_factory):
    if os.environ.get("BUILT_PERF") != "1" or os.environ.get("BUILT_WINDOW_TESTS") != "1":
        pytest.skip("release measurement with a native window")
    return shared_window_measurement(tmp_path_factory.mktemp("edited-link"), "shared")


@pytest.mark.perf
@pytest.mark.window
def test_shared_link_save_peak(edited_link_replay):
    memory = edited_link_replay["window_memory"]
    # Allow temporary save allocations up to 15% of the current footprint.
    assert memory["save"]["peak"] <= max(memory["before_save"]["peak"],
                                         memory["before_save"]["footprint"] * 1.15)


@pytest.mark.perf
@pytest.mark.window
def test_shared_link_presented_edits(edited_link_replay):
    import math
    data = edited_link_replay
    samples = sorted(sample["present_ms"] for sample in data["samples"])
    assert samples[math.ceil(.95 * len(samples)) - 1] <= 1000 / 120
    if data["display_hz"]:
        frame_ms = 1000 / data["display_hz"]
        assert all(s["present_ms"] < frame_ms + s["projection_ms"] + s["update_ms"]
                   for s in data["samples"])


@pytest.mark.perf
@pytest.mark.window
@pytest.mark.skipif(os.environ.get("BUILT_PERF") != "1" or os.environ.get("BUILT_WINDOW_TESTS") != "1",
                    reason="release measurement with a native window")
def test_shared_link_last_close(tmp_path):
    shared = shared_window_measurement(tmp_path / "shared", "shared-lifetime")
    control = shared_window_measurement(tmp_path / "control", "independent")
    active = shared["window_memory"]["host2"]
    editor = shared["window_memory"]["editor"]
    geometry = active["vertex_bytes"] + active["index_bytes"]
    assert active["reused_draw_bytes"] >= .95 * geometry
    # The independent copies can still share their two tiny nested sources.
    assert control["window_memory"]["host2"]["reused_draw_bytes"] < .01 * geometry
    # The second host has an active renderer while the two inactive views
    # retain private edit state. Include actual CPU reads during upload.
    assert active["footprint"] - editor["footprint"] <= 1.4 * geometry
    assert active["rss"] - editor["rss"] <= 3 * geometry
    assert shared["window_memory"]["settled"]["surviving_scenes"] == 0
    assert control["window_memory"]["settled"]["surviving_scenes"] == 0
    for field in ("rss", "footprint"):
        # Allow variation in the blank window, heap pages and pending GPU releases.
        assert shared["window_memory"]["settled"][field] <= (
            control["window_memory"]["settled"][field] + 256 * 1024**2
        )


if __name__ == "__main__":
    import sys
    file, mode, report = sys.argv[1:]
    Path(report).write_text(json.dumps(replay(Path(file), mode), indent=2))
