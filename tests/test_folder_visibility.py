"""Synthetic regressions for independent folder visibility and stable tag rows."""
import built_core
import json

from tests.test_project_drawing_filters import Project
from views.wgpu_ui import SEP

from built_core import layers as L
from built_core.scene import Scene
from built_core.history import History
from built_core.protocol import commands


def document():
    scene = Scene()
    scene.layer_folders = ['parent', 'nested']
    scene.folder_parents = {'nested': 'parent'}
    scene.layers.extend([L.Layer('A', folder='nested'), L.Layer('B', folder='parent')])
    return scene


def test_independent_flags_and_every_undo_redo():
    scene = document()
    history = History(scene)
    states = []
    for names, folders, on in [([], ['parent'], False), (['A'], [], False),
                                ([], ['parent'], True)]:
        states.append(built_core.tag_edits.layer_state(scene))
        commands.set_tag_state(history, tags=[scene.layer(n).key for n in names],
                               folders=folders, visible=on)
        assert history.last_error is None
    assert not scene.layer('A').visible
    assert not built_core.tag_edits.effective_visible(scene, scene.layer('A'))
    assert built_core.tag_edits.effective_visible(scene, scene.layer('B'))
    final = built_core.tag_edits.layer_state(scene)
    for state in reversed(states):
        assert history.undo()
        assert built_core.tag_edits.layer_state(scene) == state
    for _ in states:
        assert history.redo()
    assert built_core.tag_edits.layer_state(scene) == final


def test_expand_collapse_reuses_the_document_projection():
    project = Project(scene=document())
    project.rows()
    projection = project.view._ui_tree_model[1]
    for expanded in (True, False, True):
        rows = project.action("toggle", "preview-folder:parent")
        assert ("preview-folder:nested" in rows) == expanded
        assert project.view._ui_tree_model[1] is projection


def test_visibility_and_rename_keep_row_keys_and_expansion():
    project = Project(scene=document())
    parent, nested = "preview-folder:parent", "preview-folder:nested"
    project.action("toggle", parent)
    rows = project.action("eye", parent)
    assert rows[parent][1][8] and not rows[nested][1][8]
    assert project.scene.layer("A").visible and not rows["preview-tag:B"][1][5]
    project.action("tagstate", json.dumps({"tags": ["A"], "visible": False}))
    project.action("eye", parent)
    rows = project.action("tagfolder", "rename" + SEP + json.dumps({"folder": "parent", "name": "Renamed"}))
    assert rows[parent][0] == "Renamed" and rows[parent][1][8]
    assert not rows[nested][1][8] and not project.scene.layer("A").visible


def test_structural_refresh_keeps_folded_folder():
    project = Project(scene=document())
    for _ in range(2):
        project.action("toggle", "preview-folder:parent")
    project.scene.layers.append(L.Layer("C"))
    project.scene.version += 1
    rows = project.rows()
    assert "preview-tag:C" in rows and "preview-folder:nested" not in rows
    assert not rows["preview-folder:parent"][1][8]


def test_igz_folder_and_child_flags_roundtrip_and_legacy(tmp_path):
    from formats.igz import save_scene, load_into
    import json
    scene = document()
    scene.folder_visibility = {'parent': False}
    scene.layer('A').visible = False
    path = tmp_path / 'synthetic.igz'
    save_scene(scene, path)
    loaded = Scene()
    load_into(loaded, path)
    assert loaded.folder_visibility == {'parent': False}
    assert loaded.layer('B').visible and not loaded.layer('A').visible
    payload = json.loads(path.read_text())
    del payload['scene']['layer_folder_visibility']
    path.write_text(json.dumps(payload))
    load_into(loaded, path)
    assert loaded.folder_visibility == {}
    assert built_core.tag_edits.effective_visible(loaded, loaded.layer('B'))
    assert not built_core.tag_edits.effective_visible(loaded, loaded.layer('A'))


def test_import_preserves_own_flags():
    from formats.skp import apply_payload
    scene = Scene()
    apply_payload(scene, {'layers': [{'name': 'A', 'visible': True}, {'name': 'B', 'visible': False}],
                          'layer_folders': [{'key': 'f', 'name': 'folder', 'hidden': True,
                                             'tags': ['A', 'B']}]})
    assert scene.layer('A').visible and not scene.layer('B').visible
    assert not built_core.tag_edits.effective_visible(scene, scene.layer('A'))
    scene.folder_visibility['folder'] = True
    assert built_core.tag_edits.effective_visible(scene, scene.layer('A'))
    assert not built_core.tag_edits.effective_visible(scene, scene.layer('B'))


def test_metal_visibility_uses_instance_updates_without_repack(monkeypatch):
    from tests.test_wgpu_updates import fixture_scene, Renderer, assert_matches_fresh_pack
    from views.wgpu_view import _paint_key
    scene, updates = fixture_scene()
    scene.layer_folders = ['folder']
    scene.layers.append(L.Layer('A', folder='folder'))
    scene.groups[0].layer = 'A'
    updates.apply(*updates.diff(scene), Renderer())
    old_key, old_bounds = _paint_key(scene), scene._bounds_key()
    monkeypatch.setattr('built_core.pack_scene', lambda *a, **k: (_ for _ in ()).throw(AssertionError('repack')))
    history = History(scene)
    commands.set_tag_state(history, folders=['folder'], visible=False)
    assert scene._bounds_key() != old_bounds
    assert _paint_key(scene) == old_key
    updates.journal_valid = False
    renderer = Renderer()
    delta = updates.diff(scene)
    assert delta is not None
    updates.apply(*delta, renderer)
    assert renderer.calls
    assert_matches_fresh_pack(updates, scene)
    history.undo()
    updates.journal_valid = False
    updates.apply(*updates.diff(scene), renderer)
    assert_matches_fresh_pack(updates, scene)


def test_folder_eye_sequence_is_three_undoable_toggles():
    scene = document()
    project = Project(scene=scene)
    history = project.win.viewport.history
    project.action("eye", "preview-folder:parent")
    assert scene.layer("A").visible
    project.action("tagstate", json.dumps({"tags": ["A"], "visible": False}))
    project.action("eye", "preview-folder:parent")
    assert not scene.layer("A").visible and scene.layer("B").visible
    assert len(history.undo_stack) == 3
    for _ in range(3):
        assert history.undo()
    assert scene.layer("A").visible and built_core.tag_edits.folder_visible(scene, "parent")
    for _ in range(3):
        assert history.redo()
    assert not scene.layer("A").visible and built_core.tag_edits.folder_visible(scene, "parent")


def test_linked_tags_keep_folder_flags_separate(tmp_path):
    scene = Scene()
    tags = {'layers': [L.Layer('A', folder='f').to_dict()],
            'folders': ['f'], 'folder_visibility': {'f': False}}
    built_core.link_sync_tags(scene, str(tmp_path / 'synthetic.igz'), tags)
    tag = next(ly for ly in scene.layers if ly.folder)
    assert tag.visible and not built_core.tag_edits.effective_visible(scene, tag)
    scene.folder_visibility[tag.folder] = True
    assert built_core.tag_edits.effective_visible(scene, tag)


def test_visibility_change_rebakes_a_face_tag_added_after_upload():
    from built_core import InstanceUpdates, pack_scene, Vec3
    from built_core.scene import Scene

    scene = Scene()
    scene.layers.append(L.Layer("Trim"))
    mesh = scene.mesh
    face = mesh.add_face([Vec3(0, 0, 0), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    updates = InstanceUpdates(scene, pack_scene(scene))
    face.attrs["layer"] = "Trim"
    mesh.move_vertex(mesh.vertices[0], Vec3(0, 0, .1))
    updates.apply(*updates.diff(scene))
    scene.layers[-1].visible = False
    assert updates.diff(scene) is None
    hidden = pack_scene(scene)
    assert not hidden.commands["count"].any()
    # The three independent, untagged edges remain visible and pickable.
    assert sum(hidden.edge_commands["count"]) == 6
    scene.layers[-1].visible = True
    assert sum(pack_scene(scene).commands["count"]) == 3


def test_tag_on_both_a_link_placement_and_its_faces_uses_the_row_mask(native_host):
    from built_core import Vec3
    from built_core.group import Group

    view = native_host.view
    scene = native_host.viewport.scene
    scene.clear()
    scene.layers.append(L.Layer("File / Untagged", folder="File"))
    scene.layer_folders = ["File"]
    group = Group(name="Linked part")
    group.layer = "File / Untagged"
    face = group.mesh.add_face([Vec3(0, 0, 0), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    face.attrs["layer"] = group.layer
    scene.groups.append(group)
    scene.folder_visibility = {"File": False}
    view.set_scene(scene)
    packed = view.packed
    row = packed.groups.index(group)
    assert packed.instances["info"][row, 2] & 1
    for visible in (True, False, True):
        commands.set_tag_state(native_host.viewport.history, folders=["File"], visible=visible)
        view.set_scene(scene)
        assert view.packed is packed
        assert bool(packed.instances["info"][row, 2] & 1) != visible
        assert packed.commands["count"].sum() == 3


def test_mixed_face_edge_tags_restore_draws_picks_and_snaps(native_host):
    import numpy as np
    from built_core import Vec3 as V, resident_prepare, packed_surface, surface_hit
    from built_core.group import Group
    from tests.shell_isolation import attach_test_renderer

    attach_test_renderer(native_host)
    scene = native_host.viewport.scene
    scene.clear()
    scene.layers.extend([L.Layer("Panels"), L.Layer("Guides")])
    part = Group(name="Mixed")
    for x in (0, 3):
        face = part.mesh.add_face([V(x, 0, 0), V(x + 1, 0, 0), V(x, 1, 0)])
        if x == 0:
            face.attrs["layer"] = "Panels"
    ghost = part.mesh.add_face([V(6, 0, 0), V(7, 0, 0), V(6, 1, 0)])
    ghost.attrs.update({"hidden": True, "layer": "Panels"})
    guide = part.mesh.add_edge(V(0, 3, 0), V(1, 3, 0))
    guide.layer = "Guides"
    seam = part.mesh.add_edge(V(0, 4, 0), V(1, 4, 0))
    seam.hidden = True
    seam.layer = "Guides"
    scene.groups.append(part)
    scene.show_hidden_geometry = True
    view = native_host.view
    view.set_scene(scene, focus=(0., 0., 0.))
    packed = view.packed
    # Requesting edit capacity must not start a copy of the mutable indices
    # that the following eye clicks write.
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(1) as worker:
        packed.reserve(worker)
        assert packed.reserving is None and packed.room is not None
    row = packed.groups.index(part)
    code = packed.instances["info"][row, 0]
    index = resident_prepare(packed, scene)
    view.inference_index = index
    tree = index.protos[code]
    initial = [int(getattr(packed, t)["count"][code])
               for t in ("commands", "edge_commands", "hidden_commands", "hidden_edge_commands")]
    assert initial[0] == 6 and initial[2] == 3 and initial[3] == 2
    for tag, shown, counts in [("Panels", False, (3, initial[1], 0, 2)),
                               ("Guides", False, (3, initial[1] - 2, 0, 0)),
                               ("Panels", True, (6, initial[1] - 2, 3, 0)),
                               ("Guides", True, initial)]:
        commands.set_tag_state(native_host.viewport.history, tags=[tag], visible=shown)
        view.set_scene(scene)
        assert view.packed is packed and view.inference_index is index
        assert [int(getattr(packed, t)["count"][code]) for t in
                ("commands", "edge_commands", "hidden_commands", "hidden_edge_commands")] == list(counts)
        for x, visible in [(0.25, scene.layer("Panels").visible), (3.25, True)]:
            origin, direction = V(x, .25, 4), V(0, 0, -1)
            assert (packed_surface(packed, row, origin, direction) is not None) == visible
            assert (surface_hit(index, row, origin, direction) is not None) == visible
        assert index.protos[code] is tree
        fresh = resident_prepare(packed, scene)
        args = (np.array([row], dtype=np.int64), np.eye(4).ravel().tolist(), 100., 100.,
                50., 50., 1000., 200)
        for a, b in zip(index.edges_near(*args), fresh.edges_near(*args)):
            np.testing.assert_allclose(a, b)


def test_mixed_tags_open_hidden_and_restore_after_mesh_edit(native_host):
    from built_core import Vec3 as V
    from tests.shell_isolation import attach_test_renderer

    attach_test_renderer(native_host)
    scene = native_host.viewport.scene
    scene.clear()
    scene.layers.append(L.Layer("Panels"))
    scene.layer("Panels").visible = False
    face = scene.mesh.add_face([V(0, 0, 0), V(1, 0, 0), V(0, 1, 0)])
    face.attrs["layer"] = "Panels"
    scene.mesh.add_face([V(3, 0, 0), V(4, 0, 0), V(3, 1, 0)])
    view = native_host.view
    view.set_scene(scene, focus=(0., 0., 0.))
    packed = view.packed
    assert packed.commands["count"].sum() == 3
    commands.set_tag_state(native_host.viewport.history, tags=["Panels"], visible=True)
    view.set_scene(scene)
    assert view.packed is packed and packed.commands["count"].sum() == 6
    scene.mesh.move_vertex(scene.mesh.vertices[0], V(0, 0, .2))
    view.set_scene(scene)
    edited = view.packed
    commands.set_tag_state(native_host.viewport.history, tags=["Panels"], visible=False)
    view.set_scene(scene)
    assert view.packed is edited and edited.commands["count"].sum() == 3
