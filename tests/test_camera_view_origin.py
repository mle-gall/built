# SPDX-License-Identifier: GPL-3.0-or-later
"""Document camera and Metal rows for a detail millions of metres from the scale figure."""
import math

import pytest
import numpy as np
from built_core import Vec3 as V

from built_core import scale_figure
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from tests.test_inference_and_face_cutting import _pick, use, refresh
from tests.test_wgpu_soft_shadows import native
from built_core import Input as Qt

BASE = np.array([650000., 6860000., 0.])
CORNERS = np.array([[.01,.02,0.],[.03,.02,0.],[.03,.04,0.],[.01,.04,0.]])


@pytest.fixture
def view(native_host):
    v = native_host.view
    native_host.resize(800, 600, 1.)
    native_host.viewport.scene.clear()
    v.set_scene(native_host.viewport.scene)
    v.camera.target = V(1, 1, 0)
    v.camera.pitch = math.pi / 2 - .001
    v.camera.distance = 8.
    v.pick_row = lambda x, y: _pick(v, x, y)
    yield v
    v.renderer = None


def move(view, point):
    view._host.pointer("move", *view._world_to_pixel(point))
    return view.last_snap


def click(view, point):
    x, y = view._world_to_pixel(point)
    view._host.pointer("press", x, y, button=1, held=1)
    view._host.pointer("release", x, y, button=1)
    refresh(view)


def _document(view):
    window = view._host.window
    window._insert_scale_figure()
    assert scale_figure.is_marked(view.scene.groups[0])
    return window


def _frame(window, view):
    window._on_zoom_extents()
    view._sync_scene_camera()
    assert view.packed.origin == tuple(BASE)
    lo, hi = view.scene.bounds()
    expected = (np.array(lo.toTuple()) + hi.toTuple()) * .5
    np.testing.assert_allclose(window.viewport.camera.target.toTuple(), expected, atol=.003, rtol=0)


def test_draw_and_orbit_beside_distant_scale_figure(view):
    from tools.rust_tools import LineTool
    from tools.rust_tools import RectangleTool
    from tools.pushpull import PushPullTool
    window = _document(view)
    mesh = view.scene.mesh
    mesh.add_edge(BASE + [0,.02,0], BASE + CORNERS[0])
    refresh(view)
    assert view.packed.origin == (0.,0.,0.)
    _frame(window, view)
    view.camera.target = CORNERS.mean(axis=0)
    view.camera.distance = .12
    use(view, RectangleTool())
    for i in (0, 2):
        move(view, V(*CORNERS[i]))
        click(view, V(*CORNERS[i]))
    face, = mesh.faces
    use(view, PushPullTool())
    click(view, V(*CORNERS.mean(axis=0)))
    assert view.tools.tool.dragging
    view._host.text('0.012345m')
    view._host.key(True, Qt.Key_Return)
    view._host.key(False, Qt.Key_Return)
    refresh(view)
    assert mesh._store.counts() == (9, 13, 6)
    _frame(window, view)
    use(view, LineTool())
    top = max(mesh.faces, key=lambda f: min(v.position_tuple()[2] for v in f.loop))
    local = np.array([v.position_tuple() for v in top.loop]) - BASE
    for p in local:
        snap = move(view, V(*p))
        assert snap.kind == 'endpoint'
        np.testing.assert_allclose(snap.point.toTuple(), p, atol=2e-8, rtol=0)
    pivot = V(*local.mean(axis=0))
    pixel = view._world_to_pixel(pivot)
    assert view.tools.pick_face_placement(*pixel)[0].key == top.key
    for _ in range(8):
        view.camera.orbit_about(pivot, 4., 2., view.height())
        view._sync_scene_camera()
    np.testing.assert_allclose(view._world_to_pixel(pivot), pixel, atol=.02)
    view.scene.selection.add(top)
    window._on_zoom_selection()
    np.testing.assert_allclose(window.viewport.camera.target.toTuple(), BASE + local.mean(axis=0),
                               atol=.004, rtol=0)


def test_mixed_scene_metal_frame_and_id_buffer(native, view, tmp_path):
    from built_core.protocol import commands
    window = _document(view)
    face = view.scene.mesh.add_face(BASE + CORNERS)
    assert commands.push_pull(view.source_viewport.history, face.key, .012345)["ok"]
    refresh(view)
    # Upload the near-camera rows first. Framing the prism must update
    # the resident GPU transforms, as well as the software pick/snap rows.
    view.packed.upload(native)
    view.renderer = native
    view._scene_dirty = False
    view.source_viewport.camera.aspect = 1.
    view.source_viewport.camera.pitch = .58
    window._on_zoom_extents()
    image = view.render_image(256, 256)
    np.testing.assert_array_equal(view.packed.origin, BASE)
    view.camera.aspect = 1.
    native.set_camera(list(view.camera.view_matrix().data()), list(view.camera.projection_matrix().data()))
    assert native.pick(128, 128) == view.packed.groups.index(None)
    assert all(native.pick(x, y) == -1 for x, y in ((0, 128), (255, 128), (128, 0), (128, 255)))
    assert image.save(str(tmp_path / 'lambert-prism.png'))


def settle_precision(view):
    import time
    until = time.monotonic() + 5
    while getattr(view, "_precision_request", None) is not None:
        view._host.timers.run_due()
        assert time.monotonic() < until, "the settled precision bake did not land"
        time.sleep(.005)


def test_zoom_selection_across_one_wide_mesh(view, tmp_path):
    from formats import igz
    mesh = view.scene.mesh
    near = mesh.add_face(CORNERS)
    far = mesh.add_face(BASE + CORNERS)
    refresh(view)
    window = view._host.window
    full_packs = view.full_packs
    original = [v.position_tuple() for v in far.loop]
    for face, origin in ((far, BASE), (near, np.zeros(3)), (far, BASE)):
        view.scene.selection.clear()
        view.scene.selection.add(face)
        window._on_zoom_selection()
        view._sync_scene_camera()
        np.testing.assert_array_equal(view.packed.origin, origin)
        settle_precision(view)
        assert view.full_packs == full_packs
        positions = view.packed.vertices['pos']
        for corner in CORNERS:
            assert np.min(np.linalg.norm(positions - corner, axis=1)) < 2e-8
    np.testing.assert_array_equal([v.position_tuple() for v in far.loop], original)
    vertex = far.loop[0]
    mesh.move_vertex(vertex, V(0., 0., .012345))
    wanted = vertex.position_tuple()
    assert wanted[2] == pytest.approx(.012345)
    path = tmp_path / "remote-edit.built"
    igz.save_scene(view.scene, path)
    from built_core.scene import Scene
    loaded = Scene()
    igz.load_into(loaded, path)
    assert min(np.linalg.norm(np.asarray(v.position_tuple()) - wanted)
               for v in loaded.mesh.vertices) < 2e-8


def test_nested_built_placement_framed_in_model_coordinates(view):
    from built_core.group import Group
    from formats.built import placement
    from built_core.mesh import Mesh
    group = Group(Mesh())
    group.mesh.add_face(CORNERS)
    parent = Group(Mesh())
    parent.children = [group]
    world = BASE + [.12345678, .23456789, 0.]
    for obj, delta in ((parent, world), (group, [.01,.02,0.])):
        matrix = np.eye(4)
        matrix[3, :3] = delta
        obj.xform = placement(matrix.ravel())
    view.scene.groups.append(parent)
    view.scene.selection.add(parent)
    for bounds in (view.scene.bounds(), view.scene.selection_bounds()):
        doc = np.array([v.toTuple() for v in bounds])
        expected = world + [.01,.02,0.] + np.stack((CORNERS.min(axis=0), CORNERS.max(axis=0)))
        np.testing.assert_allclose(doc, expected, atol=2e-9, rtol=0)
    refresh(view)
    packed = view.packed
    np.testing.assert_allclose(packed.instances['world'][0,3,:3],
                               world + [.01,.02,0.] - packed.origin, atol=2e-8, rtol=0)


def test_settled_wide_placement_preserves_rotated_anchor(view):
    from built_core.group import Group
    from built_core.mesh import Mesh
    from formats.built import placement

    group = Group(Mesh())
    group.mesh.add_face(CORNERS)
    group.mesh.add_face(BASE + CORNERS)
    world = np.eye(4)
    angle = .347
    world[:2,:2] = [[math.cos(angle), math.sin(angle)], [-math.sin(angle), math.cos(angle)]]
    world[3,:3] = [108.25, 197.75, 0.]
    group.xform = placement(world.ravel())
    view.scene.groups.append(group)
    refresh(view)
    expected = BASE @ world[:3,:3] + world[3,:3]
    view.source_viewport.camera.target = V(*expected)
    view._sync_scene_camera()
    settle_precision(view)
    packed = view.packed
    row = packed.groups.index(group)
    anchor = np.asarray(packed.prototype_origins[packed.instances['info'][row, 0]])
    np.testing.assert_allclose(anchor, BASE, atol=1., rtol=0.)
    np.testing.assert_allclose(packed.model_translations[row], anchor @ world[:3,:3] + world[3,:3],
                               atol=2e-8, rtol=0.)


def test_hide_wide_subtree_keeps_geometry_and_snap_index(view):
    from built_core.group import Group
    from built_core.history import HideCommand
    from built_core.mesh import Mesh

    mesh = Mesh()
    mesh.add_face(CORNERS)
    mesh.add_face(BASE + CORNERS)
    child = Group(mesh)
    parent = Group(Mesh())
    parent.children = [child]
    view.scene.groups.append(parent)
    refresh(view)
    packed = view.packed
    row = packed.groups.index(child)
    proto = packed.instances['info'][row, 0]
    index = view.inference_index
    packs = view.full_packs
    history = view.source_viewport.history
    for hidden in (True, False):
        history.execute(HideCommand([parent], hidden))
        view.set_scene(view.scene)
        assert view.full_packs == packs and view.packed is packed
        assert view.packed.instances['info'][row, 0] == proto
        assert bool(view.packed.instances['info'][row, 2] & 1) == hidden
        assert view.inference_index is index


def test_navigating_an_imported_wide_mesh_leaves_it_deferred(view, tmp_path, monkeypatch):
    from built_core import Matrix4
    from built_core.group import Group
    from built_core.mesh import Mesh, DeferredMesh
    from built_core.scene import Scene
    from core import _native
    from formats import igz

    monkeypatch.setattr(_native, "wanted", lambda: True)
    monkeypatch.setattr(igz, "_LARGE_DOCUMENT", 0)
    monkeypatch.setattr(igz, "_BULK_MIN", 1)
    source = Scene()
    mesh = Mesh()
    corners = np.array([[0, 0, 0], [1, 0, 0], [0, 1, 0]])
    mesh.add_face(corners)
    mesh.add_face(BASE + corners)
    instance = Group(mesh)
    instance.xform = Matrix4()
    source.groups.append(instance)
    path = tmp_path / "wide.built"
    igz.save_scene(source, path)
    loaded = Scene()
    igz.load_into(loaded, path)
    group = loaded.groups.pop()
    assert type(group.mesh) is DeferredMesh
    view.scene.groups.append(group)
    refresh(view)
    assert type(group.mesh) is DeferredMesh
    view.source_viewport.camera.target = V(*BASE)
    view._sync_scene_camera()
    settle_precision(view)
    assert type(group.mesh) is DeferredMesh
    np.testing.assert_allclose(view.packed.prototype_origins[0], BASE, atol=1., rtol=0.)
