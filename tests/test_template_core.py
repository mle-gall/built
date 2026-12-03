# SPDX-License-Identifier: GPL-3.0-or-later
"""Template session protocol and model migration."""
import json
from pathlib import Path
from zipfile import ZipFile

import pytest

from built_core import command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests.test_live_recipes import apply
from tests.test_parametric_components import bench, place, size, state


def test_session_done_cancel_and_undo():
    scene = Scene()
    history = History(scene)
    row = bench()
    first = place(history, row, "1200")
    other = place(history, row, "1800")
    before = len(history.undo_stack)
    meshes = [g.mesh for g in (first, other)]
    op = dict(op="record_set", value={"class": "IfcFurniture", "description": "Revised"})
    session = live.template_edit_begin(history, first.uid)
    assert live.template_edit_op(session, op)["template"]["primitive"] == "template"
    assert size(live.template_preview(session, "1800")) == size(other)
    assert len(live.template_layout(session, limit=1)) == 1
    assert {case["type"] for case in live.template_try(session)} == {None, "1200", "1800"}
    assert live.template_complete(session, "sl", 2)[0]["insert"] == "slats"
    live.template_edit_cancel(session)
    assert len(history.undo_stack) == before
    assert live.component_template(scene, row["uid"])["record"] == row["record"]
    session = live.template_edit_begin(history, first)
    live.template_edit_op(session, op)
    assert state(other)["rev"] == 1
    assert live.template_edit_done(session)["ok"]
    assert len(history.undo_stack) == before + 1
    assert all(state(g)["rev"] == 2 and g.mesh is mesh for g, mesh in zip((first, other), meshes))
    apply(history, "undo")
    assert all(state(g)["rev"] == 1 for g in (first, other))
    assert live.component_template(scene, row["uid"])["rev"] == 1


def test_type_draft_keeps_shape_then_recovers():
    scene = Scene()
    h = History(scene)
    t = bench()
    g = place(h, t, "1200")
    old_mesh = g.mesh
    check = dict(key="fits", name="Top fits", test="W >= 1500")
    s = live.template_edit_begin(h, g)
    live.template_edit_op(s, {"op": "check_set", "value": check})
    failed = [c for c in live.template_try(s) if c["type"] == "1200" and c["case"] == "default"]
    assert failed and all("Top fits" in c["reason"] and "1500" in c["reason"] for c in failed)
    assert live.template_edit_done(s)["ok"]
    row = live.component_template(scene, t["uid"])["types"]["rows"][0]
    assert row["hidden"] and row["draft"]["rev"] == 2
    assert g.mesh is old_mesh and "Top fits" in state(g)["outside"]
    s = live.template_edit_begin(h, g)
    live.template_edit_op(s, dict(op="check_set", value=dict(check, test="W >= 1000")))
    assert live.template_edit_done(s)["ok"]
    row = live.component_template(scene, t["uid"])["types"]["rows"][0]
    assert not row.get("hidden") and not row.get("draft") and "outside" not in state(g)


def test_open_registry_only_template(tmp_path):
    scene = Scene()
    t = bench()
    scene.plugin_data = {"bim_registry": {"components": {t["uid"]: t}}}
    path = tmp_path / "old.built"
    igz.save_scene(scene, path)
    opened = Scene()
    igz.load_into(opened, path)
    assert live.component_template(opened, t["uid"])["name"] == t["name"]
    assert "components" not in opened.plugin_data["bim_registry"]
    igz.save_scene(opened, path)
    with ZipFile(path) as archive:
        manifest = json.loads(archive.read("document.json"))
    assert manifest["built_format"] == 3
    assert manifest["ext"]["built.presets"]["rows"][0]["primitive"] == "template"


@pytest.mark.parametrize("fixture", sorted((Path(__file__).parent / "fixtures").rglob("*.igz")), ids=lambda p: p.name)
def test_old_fixture_opens_and_saves_current_format(fixture, tmp_path):
    scene = Scene()
    igz.load_into(scene, fixture)
    saved = tmp_path / "migrated.built"
    igz.save_scene(scene, saved)
    restored = Scene()
    igz.load_into(restored, saved)
    assert len(restored.groups) == len(scene.groups)
    assert len(restored.mesh.faces) == len(scene.mesh.faces)


def test_private_master_edit_undo_restores_master_and_copies():
    from tests.test_parametric_components import box_component
    from built_core import Vec3

    scene = Scene()
    h = History(scene)
    g = box_component(scene)
    t = live.component_make_parametric(h, g.uid)["template"]
    old = t["values"]["master"]
    initial = size(g)
    session = live.template_edit_begin(h, g)
    master = session.master
    vertex = next(iter(master.mesh.vertices))
    master.mesh.move_vertex(vertex, Vec3(-0.2, 0, 0))
    assert size(g) == initial
    assert live.template_edit_done(session)["ok"]
    assert live.component_template(scene, t["uid"])["values"]["master"] != old
    assert size(g)[0] > initial[0]
    apply(h, "undo")
    assert live.component_template(scene, t["uid"])["values"]["master"] == old
    assert size(g) == initial


def test_dimension_refuses_nonparallel_and_creates_typed_plane():
    from tests.test_parametric_components import box_component

    scene = Scene()
    h = History(scene)
    g = box_component(scene)
    live.component_make_parametric(h, g)
    session = live.template_edit_begin(h, g)
    first = {"point": [0, 0, 0], "normal": [-1, 0, 0]}
    second = {"point": [1800, 0, 0], "normal": [1, 0, 0]}
    with pytest.raises(ValueError, match="parallel"):
        live.template_param_from_dimension(session, first, dict(second, normal=[0, 1, 0]), "Span")
    staged = live.template_param_from_dimension(session, first, second, "Span", "both")
    plane = staged["template"]["values"]["stretch"][-1]
    assert plane["at"] == [900, 0, 0] and plane["saved"] == 1800 and plane["side"] == "both"
    assert all(c["reason"] is None for c in live.template_try(session))
    live.template_edit_cancel(session)


@pytest.mark.parametrize("fixture", sorted((Path(__file__).parent / "fixtures" / "built_format" / "templates").glob("*.built")), ids=lambda p: p.stem)
def test_template_corpus_stable_after_migration(fixture, tmp_path):
    scene = Scene()
    igz.load_into(scene, fixture)
    first, second = tmp_path / "first.built", tmp_path / "second.built"
    igz.save_scene(scene, first)
    reopened = Scene()
    igz.load_into(reopened, first)
    igz.save_scene(reopened, second)
    def contents(path):
        with ZipFile(path) as archive:
            return json.loads(archive.read("document.json"))
    a, b = contents(first), contents(second)
    assert a.get("ext") == b.get("ext")
    rows = a.get("ext", {}).get("built.presets", {}).get("rows", [])
    if fixture.stem != "stair":
        assert rows and all(r["primitive"] == "template" for r in rows)
    registry = a["scene"].get("plugin_data", {}).get("bim_registry", {})
    assert "components" not in registry and "assemblies" not in registry.get("structure", {})


def test_pack_edit_duplicates_only_the_edited_use():
    scene = Scene()
    history = History(scene)
    t = dict(bench(), pack="Example")
    a = place(history, t, "1200")
    b = place(history, t, "1800")
    session = live.template_edit_begin(history, a)
    live.template_edit_op(session, dict(op="param_rename", key="W", value="Span"))
    reply = live.template_edit_done(session)
    assert reply["ok"] and "duplicated" in reply["toast"]
    new_id = state(a)["preset"]
    assert reply["template"] == new_id and new_id != t["uid"]
    assert state(b)["preset"] == t["uid"]
    assert live.component_template(scene, new_id)["pack"] == ""
    apply(history, "undo")
    assert state(a)["preset"] == t["uid"]
    assert live.component_template(scene, new_id) is None
