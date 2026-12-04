# SPDX-License-Identifier: GPL-3.0-or-later
"""A big mesh whose faces carry tags, one of them hidden, edits in place:
no scene pack and no prototype rebake. The edit rewrites the prototype's
tag runs, so hiding and showing a tag afterwards still draws exactly the
faces a fresh pack draws."""
import numpy as np
import pytest

from built_core import layers as L
from built_core.protocol import commands

N = 182                          # 33,124 faces: above the in-place edit floor
TABLES = ("commands", "edge_commands", "hidden_commands", "hidden_edge_commands")


def _grid(scene):
    from built_core import Vec3 as V
    mesh = scene.mesh
    for i in range(N):
        for j in range(N):
            mesh.add_face([V(i, j, 0), V(i + 1, j, 0), V(i + 1, j + 1, 0), V(i, j + 1, 0)])
    panels, concealed = dict(layer="Panels"), dict(layer="Concealed")
    mesh._attr_table.extend([panels, concealed])
    base = len(mesh._attr_table) - 2
    for k, face in enumerate(mesh._store.keys("face")):
        i, j = divmod(k, N)
        mesh._store.set_face_attr(face, base + (1 if j % 7 == 3 else 0))


def _counts(packed, code):
    return [int(getattr(packed, t)["count"][code]) for t in TABLES]


def _fresh_counts(scene):
    from built_core import pack_scene
    fresh = pack_scene(scene)
    return _counts(fresh, int(fresh.instances["info"][0, 0]))


@pytest.fixture
def tagged(native_host):
    from tests.shell_isolation import attach_test_renderer
    attach_test_renderer(native_host)
    scene = native_host.viewport.scene
    scene.clear()
    scene.layers.extend([L.Layer("Panels"), L.Layer("Concealed", visible=False)])
    _grid(scene)
    view = native_host.view
    view.set_scene(scene, focus=(0., 0., 0.))
    from built_core import resident_prepare
    view.inference_index = resident_prepare(view.packed, scene)
    return native_host, scene, view


def _same_snaps(scene, view, packed):
    """The view's patched snap index answers like one prepared afresh."""
    from built_core import Vec3 as V, resident_prepare, surface_hit
    index, fresh = view.inference_index, resident_prepare(packed, scene)
    args = (np.array([0], dtype=np.int64), np.eye(4).ravel().tolist(), 100., 100.,
            50., 50., 1000., 200)
    for a, b in zip(index.edges_near(*args), fresh.edges_near(*args)):
        np.testing.assert_allclose(a, b)
    for x, y in [(11.5, 3.25), (11.5, 4.25), (20.25, 3.5), (5.5, 5.5)]:
        hit = surface_hit(index, 0, V(x, y, 4), V(0, 0, -1))
        assert (hit is None) == (surface_hit(fresh, 0, V(x, y, 4), V(0, 0, -1)) is None), (x, y)


def _hit(packed, x, y):
    from built_core import Vec3 as V, packed_surface
    return packed_surface(packed, 0, V(x, y, 4), V(0, 0, -1)) is not None


def test_a_line_across_tagged_faces_edits_in_place(tagged, monkeypatch):
    from built_core import Vec3 as V
    from built_core.edits import build_add_edge
    host, scene, view = tagged
    packed = view.packed
    code = int(packed.instances["info"][0, 0])
    assert packed._range_plan is not None
    assert _counts(packed, code) == _fresh_counts(scene)
    assert not _hit(packed, 10.5, 3.5) and _hit(packed, 10.5, 4.5)
    history = host.viewport.history

    def no_pack(*a, **k):
        raise AssertionError("an edit of a tagged mesh packed the scene")

    for y in (3.5, 4.5, 5.5):        # through a concealed row and two panel rows
        with monkeypatch.context() as m:
            m.setattr("built_core.pack_scene", no_pack)
            faces = len(scene.mesh.faces)
            history.execute(build_add_edge(scene, V(10.5, y, 0), V(13.5, y, 0), detect_faces=True))
            assert len(scene.mesh.faces) > faces
            view.set_scene(scene)
        assert view.packed is packed
        assert _counts(packed, code) == _fresh_counts(scene)
    # The split halves keep their tags: concealed ones stay hidden.
    assert not _hit(packed, 11.5, 3.25) and not _hit(packed, 11.5, 3.75)
    assert _hit(packed, 11.5, 4.25) and _hit(packed, 11.5, 5.75)

    for shown in (True, False, True):
        commands.set_tag_state(history, tags=[scene.layer("Concealed").key], visible=shown)
        view.set_scene(scene)
        assert view.packed is packed
        assert _counts(packed, code) == _fresh_counts(scene)
        assert _hit(packed, 11.5, 3.25) == shown and _hit(packed, 11.5, 4.25)

    _same_snaps(scene, view, packed)

    # An edit while the tag is shown, then hiding it again.
    history.execute(build_add_edge(scene, V(20.5, 2.5, 0), V(20.5, 6.5, 0), detect_faces=True))
    view.set_scene(scene)
    commands.set_tag_state(history, tags=[scene.layer("Concealed").key], visible=False)
    view.set_scene(scene)
    assert view.packed is packed
    assert _counts(packed, code) == _fresh_counts(scene)
    assert not _hit(packed, 20.25, 3.5) and _hit(packed, 20.75, 4.5)
    _same_snaps(scene, view, packed)


def test_a_new_tag_on_an_edited_face_takes_the_bake(tagged):
    from built_core import Vec3 as V
    from built_core.history import SnapshotMutation
    host, scene, view = tagged
    packed = view.packed
    code = int(packed.instances["info"][0, 0])
    scene.layers.append(L.Layer("Fresh", visible=False))

    face = scene.mesh.faces[30 * N + 30]
    corners = [(p.x(), p.y()) for p in face.vertices]
    x, y = (sum(c[0] for c in corners) / 4, sum(c[1] for c in corners) / 4)
    lo = min(corners)

    def retag(s):
        face.attrs["layer"] = "Fresh"
        # move_vertex takes an offset: the corner moves 0.1 along x and y
        # (an absolute target here stretched the neighbours over the cell).
        s.mesh.move_vertex(s.mesh.vertex_at(V(lo[0], lo[1], 0.)), V(.1, .1, 0.))

    host.viewport.history.execute(SnapshotMutation(retag))
    view.set_scene(scene)
    assert view.packed is packed
    assert _counts(packed, code) == _fresh_counts(scene)
    from built_core import pack_scene
    fresh = pack_scene(scene)
    assert [_hit(packed, x, y), _hit(packed, x + 1, y + 1)] == [_hit(fresh, x, y), _hit(fresh, x + 1, y + 1)]
    assert not _hit(fresh, x, y) and _hit(fresh, x + 1, y)      # (31, 30) is a Panels cell
    assert np.isfinite(packed.bounds[code]).all()


@pytest.mark.parametrize("moved", [False, True], ids=["as drawn", "a corner moved"])
@pytest.mark.parametrize("n", [40, N], ids=["small mesh", "ranged mesh"])
def test_a_face_hidden_by_its_own_tag_is_not_drawn_picked_or_snapped_on_a_fresh_pack(n, moved):
    """A face of a table-tagged mesh given a hidden tag through its own
    attributes: a fresh pack leaves it out of the draw, the pick and the
    snap index, and every other cell answers as its tag says."""
    from built_core import Vec3 as V, pack_scene, packed_surface, resident_prepare, surface_hit
    from built_core.scene import Scene
    global N
    keep, N = N, n
    try:
        scene = Scene()
        scene.layers.extend([L.Layer("Panels"), L.Layer("Concealed", visible=False), L.Layer("Fresh", visible=False)])
        _grid(scene)
    finally:
        N = keep
    face = scene.mesh.faces[30 * n + 30]           # the cell at (30, 30)
    face.attrs["layer"] = "Fresh"
    if moved:
        scene.mesh.move_vertex(scene.mesh.vertex_at(V(30., 30., 0.)), V(.1, .1, 0.))
    packed = pack_scene(scene)
    code = int(packed.instances["info"][0, 0])
    concealed = sum(1 for j in range(n) if j % 7 == 3) * n
    assert int(packed.commands["count"][code]) == (n * n - concealed - 1) * 6
    index = resident_prepare(packed, scene)

    def answers(x, y):
        ray = (V(x, y, 4), V(0, 0, -1))
        return packed_surface(packed, 0, *ray) is not None, surface_hit(index, 0, *ray) is not None

    assert answers(30.6, 30.6) == (False, False)
    for i, j in [(31, 30), (30, 31), (29, 29), (31, 31)]:
        assert answers(i + .5, j + .5) == ((j % 7 != 3),) * 2, (i, j)
