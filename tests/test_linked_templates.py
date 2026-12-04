# SPDX-License-Identifier: GPL-3.0-or-later
"""Host-owned occurrences use a qualified source template through a mount."""
import pytest

import built_core
from built_core import command_protocol as live
from built_core.group import Group
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests.test_live_recipes import apply
from tests.test_mount_projections import mount
from tests.test_parametric_components import bench, place, size, state


def linked(tmp_path):
    path = tmp_path / "source.built"
    source = Scene()
    place(History(source), bench(), "1200")
    marker = Group(name="Marker")
    source.groups.append(marker)
    igz.save_scene(source, path)
    editor = Scene()
    igz.load_into(editor, path)
    host = Scene()
    wrapper = mount(host, path, select={"uids": [marker.uid]})
    item, = live.component_templates(host)
    assert item["linked_template"] == {
        "mount_path": [wrapper.uid], "expected_document_uid": editor.doc_id,
        "preset_uid": bench()["uid"],
    }
    h = History(host)
    copy = place(h, item, "1200")
    assert [g.name for g in wrapper.children] == ["Marker"]
    assert live.component_template(host, bench()["uid"]) is None
    assert "template" not in state(copy)
    built_core.poll_mounted_sources(host)
    return editor, h, wrapper, copy


def test_source_done_cancel_and_type_rename(tmp_path):
    source, host, _, copy = linked(tmp_path)
    history = History(source)
    target = source.groups[0]
    length = len(host.undo_stack)
    before = host.scene.content_version
    for commit in (False, True):
        s = live.template_edit_begin(history, target)
        live.template_edit_op(s, {"op": "types_set", "value": {"name": "Table {W}"}})
        if commit:
            live.template_edit_done(s)
        else:
            live.template_edit_cancel(s)
        changed = built_core.poll_mounted_sources(host.scene)
        assert changed == commit
        assert state(copy)["rev"] == 1 + commit
    assert copy.name == "Table 1200"
    assert len(host.undo_stack) == length and host.scene.content_version == before


def test_per_copy_values_undo_and_detach(tmp_path):
    source, h, _, first = linked(tmp_path)
    second = place(h, live.component_templates(h.scene)[0], "1200")
    live.component_set(h, [first], {"W": 1560})
    assert size(first)[0] == pytest.approx(1.56)
    assert size(second)[0] == pytest.approx(1.2)
    apply(h, "undo")
    assert size(first) == size(second)
    live.component_duplicate_locally(h, [first])
    assert "linked_template" not in state(first)
    assert state(first)["preset"] != bench()["uid"]
    assert live.component_template(h.scene, state(first)["preset"])["name"] == "Workbench"
    assert "linked_template" in state(second)
    apply(h, "undo")
    assert state(first)["linked_template"] == state(second)["linked_template"]


def test_missing_mount_and_type_keep_geometry_and_report_reason(tmp_path):
    source, h, _, copy = linked(tmp_path)
    geometry = size(copy)
    saved = tmp_path / "host.built"
    igz.save_scene(h.scene, saved)
    history = History(source)
    session = live.template_edit_begin(history, source.groups[0])
    live.template_edit_op(session, {"op": "type_row_set", "key": "1200", "value": None})
    live.template_edit_done(session)
    built_core.poll_mounted_sources(h.scene)
    assert h.scene._linked_template_problems == {"Workbench · type 1200 was removed": [copy]}
    apply(history, "undo")
    built_core.poll_mounted_sources(h.scene)
    assert not h.scene._linked_template_problems
    (tmp_path / "source.built").unlink()
    opened = Scene()
    igz.load_into(opened, saved)
    built_core.poll_mounted_sources(opened)
    restored = next(g for g in opened.groups if g.ext and "built.component" in g.ext)
    assert size(restored) == pytest.approx(geometry)
    assert any("Workbench" in k and "missing" in k for k in opened._linked_template_problems)


def test_replaced_document_cannot_bind_by_preset_uid(tmp_path):
    source, h, _, copy = linked(tmp_path)
    saved = tmp_path / "host.built"
    igz.save_scene(h.scene, saved)
    other = Scene()
    place(History(other), bench(), "1800")
    replacement = tmp_path / "replacement.built"
    igz.save_scene(other, replacement)
    assert source.doc_id != other.doc_id
    replacement.replace(tmp_path / "source.built")
    opened = Scene()
    igz.load_into(opened, saved)
    built_core.poll_mounted_sources(opened)
    restored = next(g for g in opened.groups if g.ext and "built.component" in g.ext)
    assert size(restored) == pytest.approx(size(copy))
    assert opened._linked_template_problems == {"Workbench · source document was replaced": [restored]}


@pytest.mark.parametrize("reason", ["source template is missing", "source template changed kind"])
def test_source_template_loss_and_undo(tmp_path, reason):
    from tests.test_live_presets import steel

    source, host, _, copy = linked(tmp_path)
    geometry = size(copy)
    history = History(source)
    uid = bench()["uid"]
    if reason == "source template is missing":
        apply(history, "preset_delete", uid=uid)
    else:
        apply(history, "preset_update", rows=[dict(steel(), uid=uid)])
    built_core.poll_mounted_sources(host.scene)
    assert host.scene._linked_template_problems == {f"Workbench · {reason}": [copy]}
    assert size(copy) == pytest.approx(geometry)
    apply(history, "undo")
    built_core.poll_mounted_sources(host.scene)
    assert not host.scene._linked_template_problems
    assert size(copy) == pytest.approx(geometry)


def test_host_undo_reapplies_current_source_values(tmp_path):
    source, h, _, copy = linked(tmp_path)
    live.component_set(h, [copy], {"W": 1560})
    session = live.template_edit_begin(History(source), source.groups[0])
    row = bench()["types"]["rows"][0]
    row["values"]["H"] = 1100
    live.template_edit_op(session, {"op": "type_row_set", "value": row})
    live.template_edit_done(session)
    built_core.poll_mounted_sources(h.scene)
    assert size(copy) == pytest.approx([1.56, .6, 1.1])
    apply(h, "undo")
    built_core.poll_mounted_sources(h.scene)
    assert size(copy) == pytest.approx([1.2, .6, 1.1])


def test_drawn_master_from_nested_disk_mount_detaches_with_host(tmp_path):
    from tests.test_parametric_components import box_component

    def write_source():
        scene = Scene()
        g = box_component(scene)
        live.component_make_parametric(History(scene), g)
        marker = Group(name="Marker")
        scene.groups.append(marker)
        path = tmp_path / "source.built"
        igz.save_scene(scene, path)
        return path, marker.uid

    source, marker = write_source()
    middle = Scene()
    inner = mount(middle, source, select={"uids": [marker]})
    middle_path = tmp_path / "middle.built"
    igz.save_scene(middle, middle_path)
    host = Scene()
    outer = mount(host, middle_path)
    item, = live.component_templates(host)
    assert item["linked_template"]["mount_path"] == [outer.uid, inner.uid]
    h = History(host)
    copy = place(h, item, "1800")
    live.component_set(h, [copy], {"W": 2100})
    live.component_duplicate_locally(h, [copy])
    assert size(copy) == pytest.approx([2.1, .7, .9])
    local = live.component_template(host, state(copy)["preset"])
    assert local["values"]["master"] == host.kept_components[0].uid
    live.component_set(h, [copy], {"W": 2200})
    assert size(copy) == pytest.approx([2.2, .7, .9])
