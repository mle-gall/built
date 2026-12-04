# SPDX-License-Identifier: GPL-3.0-or-later
"""Host descriptors, presentation, and selection replay against a shared source."""
import json
import os
from zipfile import ZipFile

import built_core
import pytest
from built_core import links
from built_core.group import Group
from built_core.layers import Layer
from built_core.scene import Scene
from formats import igz


def source(path):
    model = Scene()
    model.layers.append(Layer("Frame"))
    model.groups = [Group(name="First"), Group(name="Second")]
    for item in model.groups:
        item.layer = "Frame"
    igz.save_scene(model, path)
    editor = Scene()
    igz.load_into(editor, path)
    return editor


def mount(scene, path, host=None, select=None):
    wrapper = links.make_link(scene, path, host_path=host, select=select)
    scene.groups.append(wrapper)
    return wrapper


def test_subset_undo_reads_unsaved_editor_without_moving_source(tmp_path):
    path = tmp_path / "source.built"
    editor = source(path)
    first, second = editor.groups
    host = Scene()
    wrapper = mount(host, path, select={"uids": [first.uid]})
    host.selection.add(wrapper)
    edit = built_core.LinkSubset.prepare(wrapper, host, json.dumps({"uids": [second.uid]}))
    edit.apply(host, True)
    first.name = "Revised"
    edit.apply(host, False)
    assert [g.name for g in wrapper.children] == ["Revised"]
    assert list(editor.groups) == [first, second]
    assert first.layer == "Frame"
    assert wrapper in host.selection


@pytest.mark.parametrize("source_offline", [False, True])
def test_moved_project_retains_keyed_override_without_loading_links(tmp_path, source_offline):
    folder = tmp_path / "original"
    folder.mkdir()
    path = folder / "source.built"
    host_file = folder / "host.built"
    editor = source(path)
    host = Scene()
    mount(host, path, host_file)
    built_core.tag_edits.set_visible(host, ["source / Frame"], False)
    igz.save_scene(host, host_file)
    with ZipFile(host_file) as archive:
        manifest = json.loads(archive.read("document.json"))
    assert manifest["built_format"] == 4
    assert manifest["scene"]["link_mounts"][str(path)]["visibility"]["Frame"] is False
    moved = tmp_path / "moved"
    folder.rename(moved)
    source_file = moved / path.name
    offline = moved / "offline"
    if source_offline:
        source_file.rename(offline)
    loaded = Scene()
    igz.load_into(loaded, moved / host_file.name, include_links=False)
    assert not list(loaded.groups[0].children)
    igz.save_scene(loaded, moved / "again.built")
    if source_offline:
        offline.rename(source_file)
    igz.load_into(loaded, moved / "again.built")
    assert str(moved / path.name) in loaded.link_registry
    assert not loaded.layer_by_key("source / Frame").visible
    assert editor.layer_by_key("Frame").visible


def test_hard_link_cycle_and_independent_equal_file_names(tmp_path):
    host = Scene()
    wrappers = []
    for side in ["east", "west"]:
        folder = tmp_path / side
        folder.mkdir()
        path = folder / "detail.built"
        source(path)
        wrappers.append(mount(host, path))
    first, second = (w.children[0].layer for w in wrappers)
    assert first != second
    built_core.tag_edits.set_visible(host, [first], False)
    assert host.layer_by_key(second).visible
    alias = tmp_path / "alias.built"
    os.link(path, alias)
    with pytest.raises(links.LinkError, match="itself"):
        links.make_link(Scene(), path, host_path=alias)


def test_pack_history_restores_the_frozen_revision(tmp_path):
    from built_core.history import History
    path = tmp_path / "source.built"
    editor = source(path)
    host = Scene()
    wrapper = mount(host, path)
    history = History(host)
    history.execute(built_core.PackLinkCommand(host, path, True))
    assert built_core.link_is_packed(host, path)
    assert built_core.link_definition(wrapper) is None
    editor.groups[0].name = "Edited after packing"
    assert wrapper.children[0].name == "First"
    assert history.undo()
    assert wrapper.children[0].name == "Edited after packing"
    assert history.redo()
    assert wrapper.children[0].name == "First"
    assert built_core.link_is_packed(host, path)


def test_diamond_and_palette_collision(tmp_path):
    from built_core import Vec3
    from built_core.materials import Material
    leaf_path = tmp_path / "panel.built"
    leaf = Scene()
    leaf.materials["Finish"] = Material("Finish", color=(0.8, 0.1, 0.1))
    part = Group(name="Panel")
    part.mesh.add_face([Vec3(), Vec3(1, 0, 0), Vec3(0, 1, 0)]).attrs["mat"] = "Finish"
    leaf.groups = [part]
    igz.save_scene(leaf, leaf_path)
    host = Scene()
    host.materials["Finish"] = Material("Finish", color=(0.1, 0.1, 0.8))
    for name in ["East", "West"]:
        path = tmp_path / (name + ".built")
        middle = Scene()
        mount(middle, leaf_path, path)
        igz.save_scene(middle, path)
        mount(host, path)
    east, west = [w.children[0].children[0] for w in host.groups]
    assert east.uid != west.uid
    for copy in [east, west]:
        name = copy.mesh.faces[0].attrs["mat"]
        assert name != "Finish"
        assert tuple(host.materials[name].color) == pytest.approx((0.8, 0.1, 0.1))
    assert tuple(host.materials["Finish"].color) == pytest.approx((0.1, 0.1, 0.8))


def test_mounted_source_reuses_placements_with_another_palette_and_selector(tmp_path, monkeypatch):
    from built_core.materials import Material

    path = tmp_path / "finish.built"
    scene = Scene()
    scene.materials["Paint"] = Material("Paint", color=(0.9, 0.2, 0.1))
    part = Group(name="Column")
    part.material = {"mat": "Paint"}
    scene.groups = [part]
    igz.save_scene(scene, path)
    calls = []
    original = igz.load_into

    def counted(*args, **kwargs):
        calls.append(args[1])
        return original(*args, **kwargs)

    monkeypatch.setattr(igz, "load_into", counted)
    first, second, selected = Scene(), Scene(), Scene()
    plain = mount(first, path)
    second.materials["Paint"] = Material("Paint", color=(0.1, 0.2, 0.8))
    collision = mount(second, path)
    partial = mount(selected, path, select={"uids": [part.uid]})
    assert calls == [path]
    assert plain.children[0].material["mat"] == partial.children[0].material["mat"] == "Paint"
    name = collision.children[0].material["mat"]
    assert name != "Paint"
    assert tuple(second.materials[name].color) == pytest.approx((0.9, 0.2, 0.1))


def test_live_archive_reacquires_projected_paint_and_packed_archive_keeps_it(tmp_path):
    from built_core.materials import Material

    path = tmp_path / "source.built"
    scene = Scene()
    scene.materials["Paint"] = Material("Paint", color=(0.2, 0.3, 0.4))
    igz.save_scene(scene, path)
    editor = Scene()
    igz.load_into(editor, path)
    host = Scene()
    host.materials["Local"] = Material("Local")
    mount(host, path)
    source_uid = editor.materials["Paint"].uid
    for packed in (False, True):
        file = tmp_path / f"host-{packed}.built"
        if packed:
            built_core.link_set_packed(host, path, True)
        igz.save_scene(host, file)
        with ZipFile(file) as archive:
            saved = json.loads(archive.read("document.json"))["scene"]
        assert {mat["name"] for mat in saved["materials"]} == ({"Paint", "Local"} if packed else {"Local"})
        assert saved["link_mounts"][str(path)]["material_bindings"][source_uid]["name"] == "Paint"
        loaded = Scene()
        igz.load_into(loaded, file)
        assert tuple(loaded.materials["Paint"].color) == pytest.approx((0.2, 0.3, 0.4))


def test_opposite_host_visibility_after_source_rename(tmp_path):
    path = tmp_path / "source.built"
    editor = source(path)
    hidden, shown = Scene(), Scene()
    mount(hidden, path)
    mount(shown, path)
    key = "source / Frame"
    built_core.tag_edits.set_visible(hidden, [key], False)
    shown.layer_by_key(key).name = "My frame"
    editor.layer_by_key("Frame").name = "New source label"
    links.reload(hidden, path)
    links.reload(shown, path)
    assert hidden.layer_by_key(key).name == "New source label"
    assert not hidden.layer_by_key(key).visible
    assert shown.layer_by_key(key).visible and shown.layer_by_key(key).name == "My frame"
    assert editor.layer_by_key("Frame").visible


@pytest.mark.parametrize("background", [False, True])
def test_paint_used_on_local_geometry_survives_offline(tmp_path, background):
    from built_core import Vec3
    from built_core.materials import Material

    path = tmp_path / "source.built"
    scene = Scene()
    scene.materials["Paint"] = Material("Paint", color=(0.2, 0.3, 0.4))
    scene.layers.append(Layer("Frame", color=(0.1, 0.2, 0.3)))
    igz.save_scene(scene, path)
    host = Scene()
    file = tmp_path / "host.built"
    mount(host, path, file)
    face = host.mesh.add_face([Vec3(), Vec3(1, 0, 0), Vec3(0, 1, 0)])
    face.attrs["mat"] = "Paint"
    face.attrs["layer"] = "source / Frame"
    if background:
        from tests.test_background_autosave import drain
        igz.write_prepared(drain(built_core.snapshot_steps(host)), file, background=True)
    else:
        igz.save_scene(host, file)
    path.unlink()
    offline = Scene()
    igz.load_into(offline, file)
    assert offline.link_errors
    assert tuple(offline.layer_by_key("source / Frame").color) == pytest.approx((0.1, 0.2, 0.3))
    assert tuple(offline.materials["Paint"].color) == pytest.approx((0.2, 0.3, 0.4))


def test_literal_untagged_key_stays_distinct_from_the_default_tag(tmp_path):
    path = tmp_path / "source.built"
    scene = Scene()
    scene.layers.append(Layer("Untagged"))
    scene.groups = [Group(name="Default"), Group(name="Named")]
    scene.groups[1].layer = "Untagged"
    igz.save_scene(scene, path)
    host = Scene()
    wrapper = mount(host, path)
    first, second = [p.layer for p in wrapper.children]
    assert first != second
    built_core.tag_edits.set_visible(host, [second], False)
    archive = tmp_path / "drawing.built"
    igz.save_scene(host, archive)
    with ZipFile(archive) as file:
        row = json.loads(file.read("document.json"))["scene"]["link_mounts"][str(path)]
    assert row["visibility"] == {"Untagged": False}


def test_pack_preserves_opening_target_through_undo_and_redo(tmp_path):
    from built_core.history import History

    path = tmp_path / "source.built"
    editor = source(path)
    first, fill = editor.groups
    first.ifc = {"openings": [{"group_uid": fill.uid}]}
    host = Scene()
    wrapper = mount(host, path)
    history = History(host)
    pack = built_core.PackLinkCommand(host, path, True)
    for action in (lambda: history.execute(pack), history.undo, history.redo):
        action()
        host_first, host_fill = wrapper.children
        assert host_first.ifc["openings"][0]["group_uid"] == host_fill.uid
        assert first.ifc["openings"][0]["group_uid"] == fill.uid


def test_source_only_uses_unsaved_edits_and_skips_nested_wrappers(tmp_path):
    leaf = tmp_path / "leaf.built"
    source(leaf)
    file = tmp_path / "source.built"
    scene = Scene()
    parent = Group(name="Parent")
    parent.adopt([links.make_link(scene, leaf, host_path=file)])
    scene.groups.append(parent)
    igz.save_scene(scene, file)
    editor = Scene()
    igz.load_into(editor, file)
    editor.groups[0].name = "Edited parent"
    host = Scene()
    wrapper = links.make_link(host, file, include_nested=False)
    assert [g.name for g in wrapper.children] == ["Edited parent"]
    assert not list(wrapper.children[0].children)
    assert list(editor.groups[0].children)


def test_folder_overrides_and_aliases_saved_under_source_keys(tmp_path):
    path = tmp_path / "source.built"
    scene = Scene()
    scene.layer_folders = ["framing"]
    scene.layer_folder_names = {"framing": "Frame"}
    scene.layers.append(Layer("Members", folder="framing"))
    igz.save_scene(scene, path)
    host = Scene()
    mount(host, path)
    folder = "source / framing"
    folder_uid = host.layer_folder_uids[folder]
    key = "source / Members"
    tag_uid = host.layer_by_key(key).uid
    host.folder_visibility[folder] = False
    host.layer_folder_names[folder] = "Local framing"
    file = tmp_path / "host.built"
    igz.save_scene(host, file)
    with ZipFile(file) as archive:
        saved = json.loads(archive.read("document.json"))["scene"]
        row = saved["link_mounts"][str(path)]
    assert row["tag_bindings"]["Members"] == tag_uid
    assert row["folder_bindings"]["framing"] == folder_uid
    assert folder not in saved["layer_folders"]
    assert key not in [layer.get("key", layer["name"]) for layer in saved["layers"]]
    assert not ({"source_visible", "source_tag_names", "source_folder_names", "structure"} & row.keys())
    offline = Scene()
    igz.load_into(offline, file, include_links=False)
    igz.save_scene(offline, file)
    restored = Scene()
    igz.load_into(restored, file)
    assert restored.layer_folder_uids[folder] == folder_uid
    assert restored.layer_by_key(key).uid == tag_uid
    assert restored.layer_folder_names[folder] == "Local framing"
    assert not restored.folder_visibility[folder]
    assert row["folder_overrides"] == {"framing": False}
    assert row["folder_aliases"] == {"framing": "Local framing"}
    assert "loaded_mtime_ns" not in row


@pytest.mark.perf
@pytest.mark.skipif(not os.environ.get("BUILT_PERF"), reason="release performance budget")
def test_first_warm_mount_of_open_survey(tmp_path):
    import gc
    from time import perf_counter
    from tests.test_library_huge_perf import large_document

    path = large_document(tmp_path, survey=True)
    editor = Scene()
    igz.load_into(editor, path)
    hosts = [Scene(), Scene()]
    # The fixture builder creates thousands of temporary Python records before
    # the editor opens. Start with a settled heap, as when mounting an idle tab.
    # Automatic collection remains enabled throughout both timed operations.
    gc.collect()
    for host in hosts:
        start = perf_counter()
        wrapper = mount(host, path)
        elapsed = (perf_counter() - start) * 1000
        assert len(wrapper.children) == len(editor.groups)
        assert built_core.link_definition(wrapper)[0]._document_lease.source is editor._document_lease.source
        print(f"Warm mount {elapsed:.2f} ms")
        assert elapsed < 50
