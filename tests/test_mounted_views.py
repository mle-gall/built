# SPDX-License-Identifier: GPL-3.0-or-later
"""A host owns its draw rows, pick handles, precision frame and journal cursor."""
from unittest.mock import patch

import numpy as np
import pytest

import built_core
from built_core import Vec3
from built_core.group import Group
from built_core.history import History
from built_core.layers import Layer
from built_core.scene import Scene
from formats import igz
from tests.test_incremental_rebased_edits import moved
from tests.test_mount_changes import edge
from tests.test_mount_projections import mount
from tests.test_persistent_ids import ids


def model(tmp_path):
    path = tmp_path / "panel.built"
    scene = Scene()
    scene.layers.append(Layer("Inside"))
    scene.mesh.add_face([Vec3(), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    scene.mesh.add_face([Vec3(2, 0, 0), Vec3(3, 0, 0), Vec3(2, 1, 0)]).attrs["layer"] = "Inside"
    g = Group(name="Unrelated")
    g.mesh.add_edge(Vec3(), Vec3(0, 0, 2))
    scene.groups.append(g)
    igz.save_scene(scene, path)
    editor = Scene()
    igz.load_into(editor, path)
    return path, editor


@pytest.mark.parametrize("far", [False, True])
def test_two_hosts_update_one_prototype_and_resume(tmp_path, far):
    path, editor = model(tmp_path)
    history = History(editor)
    hosts = []
    for i in range(2):
        host = Scene()
        wrapper = mount(host, path)
        wrapper.xform = moved((5000 if far else 0) + i * 5, 0)
        host.selection.add(wrapper)
        if i:
            built_core.tag_edits.set_visible(host, ["panel / Inside"], False)
        packed = built_core.pack_scene(host)
        updates = built_core.InstanceUpdates(host, packed)
        updates.observe(History(host))
        assert not built_core.poll_mounted_sources(host)
        hosts.append((host, wrapper, updates, wrapper.children[0].mesh, list(packed.uids)))

    def frame(i):
        host, wrapper, updates, unrelated, picks = hosts[i]
        packed = updates.packed
        n = len(packed.commands)
        clean = host.content_version
        assert built_core.poll_mounted_sources(host)
        assert host.content_version == clean
        delta = updates.diff(host)
        assert delta is not None
        with patch.object(host, "repeated_uids", side_effect=AssertionError("walked host for a replacement")):
            updates.apply(*delta)
        assert len(updates.changed) == 1
        assert list(packed.uids) == picks and len(packed.commands) == n
        assert wrapper in host.selection and wrapper.children[0].mesh is unrelated
        assert ids(wrapper.mesh, "edge") == ids(editor.mesh, "edge")
        assert ids(wrapper.mesh) == ids(editor.mesh)
        fresh = built_core.pack_scene(host)
        for label in ("commands", "edge_commands"):
            for field in ("count", "start"):
                np.testing.assert_array_equal(getattr(packed, label)[field], getattr(fresh, label)[field])
        assert not built_core.poll_mounted_sources(host)

    edge(history, 4)
    frame(0)
    edge(history, 6)
    frame(0)
    frame(1)


def test_selected_mount_outline_grows_and_shrinks(tmp_path, native_host):
    from built_core.group import oriented_box_corners

    path, editor = model(tmp_path)
    history = History(editor)
    host = native_host.viewport.scene
    host.clear()
    wrapper = mount(host, path)
    wrapper.xform = moved(123, 42)
    wrapper.xform.rotate(37, 0, 0, 1)
    host.select([wrapper])
    view = native_host.view

    def outline():
        view.set_scene(host)
        view._selection_box_vertices()
        cached = [p.toTuple() for p in view._selection_boxes[wrapper]]
        expected = oriented_box_corners(*native_host.viewport._compute_obb(wrapper))
        np.testing.assert_allclose(cached, [p.toTuple() for p in expected])
        return np.array(cached)

    original = outline()
    edge(history, 12)
    assert built_core.poll_mounted_sources(host)
    assert not np.allclose(outline(), original)
    assert history.undo() and built_core.poll_mounted_sources(host)
    np.testing.assert_allclose(outline(), original)


def test_nested_geometry_uses_leaf_keys(tmp_path):
    path, editor = model(tmp_path)
    middle = Scene()
    mounted = mount(middle, path)
    middle_path = tmp_path / "assembly.built"
    igz.save_scene(middle, middle_path)
    host = Scene()
    wrapper = mount(host, middle_path)
    leaf = wrapper.children[0]
    assert not built_core.poll_mounted_sources(host)
    edge(History(editor), 6)
    assert built_core.poll_mounted_sources(host)
    assert ids(leaf.mesh, "edge") == ids(editor.mesh, "edge")
    face = leaf.mesh.faces[0]
    address = built_core.mounted_element(host, leaf, "face", face.key)
    assert address["document_id"] == editor._document_lease.document_id
    assert address["mount_path"] == [wrapper.uid, mounted.uid]
    assert address["element"] == ids(editor.mesh)[0]


def test_wide_replacement_uses_each_occurrence_frame(tmp_path):
    path = tmp_path / "sites.built"
    source = Scene()
    for x in [0, 1000000]:
        source.mesh.add_face([Vec3(x, 0, 0), Vec3(x + 1, 0, 0), Vec3(x, 1, 0)])
    igz.save_scene(source, path)
    editor = Scene()
    igz.load_into(editor, path)
    host = Scene()
    for x in [0, -1000000]:
        mount(host, path).xform = moved(x, 0)
    focus = [0., 0., 0.]
    packed = built_core.pack_scene(host, focus=focus)
    assert len(packed._wide_frames) == 2
    updates = built_core.InstanceUpdates(host, packed)
    updates.observe(History(host))
    edge(History(editor))
    assert built_core.poll_mounted_sources(host)
    delta = updates.diff(host)
    assert delta is not None
    updates.apply(*delta)
    fresh = built_core.pack_scene(host, focus=focus)
    np.testing.assert_array_equal(packed.prototype_origins, fresh.prototype_origins)
    for code, mesh, matrix, *_ in packed._wide_frames:
        assert mesh is packed.groups[next(iter(updates.resident.members(code)))].mesh
    np.testing.assert_allclose(packed.model_translations, fresh.model_translations)


def test_pick_one_source_face_through_two_hosts(tmp_path, native_host):
    from tests.test_inference_and_face_cutting import _pick
    from tests.test_wgpu_inference_parity import _look
    from tools.rust_tools import LineTool

    path, editor = model(tmp_path)
    view = native_host.view
    source = native_host.viewport
    view.source_viewport = source
    native_host.resize(800, 600, 1.)
    view.pick_row = lambda x, y: _pick(view, x, y)
    addresses = []
    for offset in (0., 8.):
        host = Scene()
        wrapper = mount(host, path)
        wrapper.xform = moved(offset, 0)
        source.scene = host
        source.history = History(host)
        source.active_tool = LineTool()
        view.camera = source.camera
        target = Vec3(offset + .25, .25, 0)
        _look(view, target, distance=5)
        view.set_scene(host)
        view.inference_index = built_core.resident_prepare(view.packed, host)
        view.tools.sync()
        face, place = view.tools.pick_face_placement(*view._world_to_pixel(target))
        assert face is not None and place.source_occurrence is wrapper
        addresses.append(place.mounted_element)
    first, second = addresses
    for key in ["document_id", "placement_path", "definition", "element"]:
        assert first[key] == second[key]
    assert first["kind"] == second["kind"] == "face"
    assert first["host_id"] != second["host_id"]
    assert first["mount_path"] != second["mount_path"]
    assert first["element"] == ids(editor.mesh)[0]


@pytest.mark.perf
def test_two_hosts_large_source_latency(tmp_path, monkeypatch):
    import os
    from time import perf_counter

    if not os.getenv("BUILT_PERF"):
        pytest.skip("release measurement")
    from tests.test_library_huge_perf import large_document

    path = large_document(tmp_path)
    editor = Scene()
    igz.load_into(editor, path)
    history = History(editor)
    hosts = []
    for _ in range(2):
        host = Scene()
        mount(host, path)
        tracker = built_core.InstanceUpdates(host, built_core.pack_scene(host))
        tracker.observe(History(host))
        assert not built_core.poll_mounted_sources(host)
        hosts.append((host, tracker))
    def trace(*args, **kwargs):
        pytest.fail("a mounted loose-edge edit called pack_scene")

    monkeypatch.setattr(built_core, "pack_scene", trace)
    edge(history, 4)
    for host, tracker in hosts:
        start = perf_counter()
        assert built_core.poll_mounted_sources(host)
        projected = perf_counter()
        delta = tracker.diff(host)
        assert delta is not None
        tracker.apply(*delta)
        assert len(tracker.changed) == 1
        elapsed = perf_counter() - start
        print(f"Host projection {(projected-start)*1000:.2f} ms, resident update {elapsed*1000:.2f} ms total")


def test_host_opened_from_disk_before_source_editor(tmp_path):
    import gc
    path, editor = model(tmp_path)
    host = Scene()
    mount(host, path)
    file = tmp_path / "host.built"
    igz.save_scene(host, file)
    del editor, host
    gc.collect()
    host = Scene()
    igz.load_into(host, file)
    assert not built_core.poll_mounted_sources(host)
    editor = Scene()
    igz.load_into(editor, path)
    edge(History(editor), 4)
    assert built_core.poll_mounted_sources(host)
    assert ids(host.groups[0].mesh, "edge") == ids(editor.mesh, "edge")


def test_navigation_job_cannot_restore_previous_source_revision(tmp_path, native_host):
    from concurrent.futures import Future
    from time import monotonic, sleep
    from tests.test_camera_view_origin import settle_precision

    path = tmp_path / "wide.built"
    scene = Scene()
    for x in (0., 1e6):
        scene.mesh.add_face([Vec3(x, 0, 0), Vec3(x + 1, 0, 0), Vec3(x, 1, 0)])
    igz.save_scene(scene, path)
    editor = Scene()
    igz.load_into(editor, path)
    view = native_host.view
    host = native_host.viewport.scene
    host.clear()
    wrapper = mount(host, path)
    view.set_scene(host, focus=(0., 0., 0.))
    packed = view.packed
    jobs = []

    class HeldWorker:
        def submit(self, fn, *args, **kwargs):
            result = Future()
            jobs.append((result, fn, args, kwargs))
            return result

    # Start a precision bake of the old source, then commit a new edge
    # before its result reaches the event loop.
    view._inference_worker = HeldWorker()
    native_host.viewport.camera.target = Vec3(1e6, 0, 0)
    view._sync_scene_camera()
    deadline = monotonic() + 5
    while not jobs:
        native_host.timers.run_due()
        assert monotonic() < deadline
        sleep(.005)
    future, fn, args, kwargs = jobs[0]
    old = fn(*args, **kwargs)
    edge(History(editor), 4.)
    assert built_core.poll_mounted_sources(host)
    view.set_scene(host)
    assert view.packed is packed
    future.set_result(old)
    # Switch back before the stale result can publish.
    native_host.viewport.camera.target = Vec3()
    view._sync_scene_camera()
    native_host.timers.run_due()
    settle_precision(view)
    assert len(wrapper.mesh.edges) == len(editor.mesh.edges)
    fresh = built_core.pack_scene(host, focus=(0., 0., 0.))
    np.testing.assert_array_equal(packed.edge_commands["count"], fresh.edge_commands["count"])


def test_edit_of_placed_component_updates_both_host_instances(tmp_path):
    path = tmp_path / "members.built"
    scene = Scene()
    part = Group(name="Member")
    part.xform = moved(4, 0)
    part.mesh.add_face([Vec3(), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    second = Group(part.mesh, name="Second")
    second.xform = moved(8, 0)
    scene.groups.extend([part, second])
    igz.save_scene(scene, path)
    editor = Scene()
    igz.load_into(editor, path)
    host = Scene()
    wrapper = mount(host, path)
    first, second = wrapper.children
    tracker = built_core.InstanceUpdates(host, built_core.pack_scene(host))
    tracker.observe(History(host))
    before = len(first.mesh.edges)
    history = History(editor)
    editor.begin_group_edit(editor.groups[0])
    edge(history, 10)
    assert built_core.poll_mounted_sources(host)
    delta = tracker.diff(host)
    assert delta is not None
    tracker.apply(*delta)
    assert len(tracker.changed) == 1
    assert tracker.mounted_replacement
    assert first.mesh is second.mesh and len(first.mesh.edges) == before + 1
    assert history.undo()
    assert built_core.poll_mounted_sources(host)
    assert len(first.mesh.edges) == before


def test_gap_retries_if_source_advances_during_reconciliation(tmp_path, monkeypatch):
    from built_core import link_meshes

    path, editor = model(tmp_path)
    history = History(editor)
    host = Scene()
    wrapper = mount(host, path)
    assert not built_core.poll_mounted_sources(host)
    original = wrapper.mesh
    clean = host.content_version
    edge(history, 4)
    for _ in range(129):
        assert history.undo() and history.redo()

    read = link_meshes.LinkMeshes

    def source_changed(*args, **kwargs):
        edge(history, 6)
        return read(*args, **kwargs)

    with monkeypatch.context() as patch:
        patch.setattr(link_meshes, "LinkMeshes", source_changed)
        assert not built_core.poll_mounted_sources(host)
    assert wrapper.mesh is original
    assert built_core.poll_mounted_sources(host)
    assert ids(wrapper.mesh, "edge") == ids(editor.mesh, "edge")
    assert host.content_version == clean
    assert not built_core.poll_mounted_sources(host)


def test_changed_source_face_reaches_resident_pick_index(tmp_path, native_host):
    from built_core.history import AddFaceCommand
    from tests.test_inference_and_face_cutting import _pick
    from tests.test_wgpu_inference_parity import _look
    from tools.rust_tools import LineTool

    path, editor = model(tmp_path)
    host = native_host.viewport.scene
    host.clear()
    wrapper = mount(host, path)
    view = native_host.view
    view.source_viewport = native_host.viewport
    native_host.resize(800, 600, 1.)
    native_host.viewport.active_tool = LineTool()
    view.camera = native_host.viewport.camera
    target = Vec3(4.25, .25, 0)
    _look(view, target, distance=5)
    view.set_scene(host)
    resident = view.packed
    view.inference_index = built_core.resident_prepare(resident, host)
    view.pick_row = lambda x, y: _pick(view, x, y)
    view.tools.sync()
    pixel = view._world_to_pixel(target)
    assert view.pick_row(*pixel) is None
    History(editor).execute(AddFaceCommand([Vec3(4, 0, 0), Vec3(5, 0, 0), Vec3(4, 1, 0)]))
    assert built_core.poll_mounted_sources(host)
    view.set_scene(host)
    assert view.packed is resident
    face, occurrence = view.tools.pick_face_placement(*pixel)
    assert face is not None and occurrence.source_occurrence is wrapper
    assert occurrence.mounted_element["element"] == ids(editor.mesh)[-1]


def test_placement_only_edit_keeps_resident_geometry(tmp_path):
    from built_core.history import MoveGroupCommand

    path = tmp_path / "instances.built"
    scene = Scene()
    part = Group(name="Member")
    part.xform = moved(4, 0)
    part.mesh.add_face([Vec3(), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    scene.groups.append(part)
    igz.save_scene(scene, path)
    editor = Scene()
    igz.load_into(editor, path)
    host = Scene()
    wrapper = mount(host, path)
    tracker = built_core.InstanceUpdates(host, built_core.pack_scene(host))
    tracker.observe(History(host))
    assert not built_core.poll_mounted_sources(host)
    original = wrapper.children[0].mesh
    History(editor).execute(MoveGroupCommand(editor.groups[0], Vec3(3, 0, 0)))
    assert built_core.poll_mounted_sources(host)
    delta = tracker.diff(host)
    assert delta is not None
    tracker.apply(*delta)
    assert wrapper.children[0].mesh is original
    assert not tracker.changed
    fresh = built_core.pack_scene(host)
    np.testing.assert_array_equal(tracker.packed.instances["world"], fresh.instances["world"])


def test_draw_block_writes_are_private_to_each_consumer(tmp_path):
    path, editor = model(tmp_path)
    source = built_core.pack_scene(editor)
    host = Scene()
    mount(host, path)
    west = built_core.pack_scene(host)
    east = built_core.pack_scene(host)
    assert east._reused_draw_bytes >= west.vertices.nbytes + west.indices.nbytes
    before = [(p.vertices.copy(), p.indices.copy()) for p in (source, east)]
    if hasattr(west, "suspend_draw_pages"):
        west.suspend_draw_pages()
    changed = west._range_plan.apply(west, {"panel / Untagged"})
    assert changed.tolist() == [0]
    assert west.indices[:3].tolist() == [3, 4, 5]
    assert east.indices[:3].tolist() == [0, 1, 2]
    west.vertices["pos"][0, 0] += 42
    west.indices[0] += 1
    for p, (vertices, indices) in zip((source, east), before):
        np.testing.assert_array_equal(p.vertices, vertices)
        np.testing.assert_array_equal(p.indices, indices)


def test_host_prefix_and_subset_share_a_grid_block(tmp_path):
    from tests.test_big_model_budgets import _grid

    path = tmp_path / "grids.built"
    seed = Scene()
    for name, size in (("Excluded", 3), ("Included", 42)):
        group = Group(name=name)
        _grid(group.mesh, size)
        seed.groups.append(group)
    igz.save_scene(seed, path)
    editor = Scene()
    igz.load_into(editor, path)
    source = built_core.pack_scene(editor)

    host = Scene()
    host.mesh.add_edge(Vec3(), Vec3(1, 0, 0))
    mount(host, path, select={"uids": [editor.groups[1].uid]})
    packed = built_core.pack_scene(host)
    # Check the data as well as sharing: commands may address the same
    # prototype at a different absolute offset in this shorter array.
    def largest(pack):
        row = pack.commands[np.argmax(pack.commands["count"])]
        indices = pack.indices[int(row["first"]):int(row["first"]) + int(row["count"])]
        return pack.vertices[int(row["base"]) + indices]
    np.testing.assert_array_equal(largest(source), largest(packed))
    assert packed._reused_draw_bytes > largest(source).nbytes * .85
