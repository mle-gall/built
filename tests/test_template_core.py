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
    assert manifest["built_format"] == 4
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
    staged = live.template_edit_op(session, dict(op="param_rename", key="W", value="Span"))
    assert "duplicated" in staged["toast"]
    new_id = staged["template"]["uid"]
    assert new_id != t["uid"] and staged["template"]["pack"] == ""
    assert state(a)["preset"] == state(b)["preset"] == t["uid"]
    reply = live.template_edit_done(session)
    assert reply["ok"] and "duplicated" in reply["toast"]
    assert state(a)["preset"] == new_id
    assert reply["template"] == new_id and new_id != t["uid"]
    assert state(b)["preset"] == t["uid"]
    assert live.component_template(scene, new_id)["pack"] == ""
    apply(history, "undo")
    assert state(a)["preset"] == t["uid"]
    assert live.component_template(scene, new_id) is None


def test_layout_offsets_are_local_and_stable_across_pages():
    scene = Scene()
    history = History(scene)
    copy = place(history, bench(), "1200")
    session = live.template_edit_begin(history, copy)
    both = live.template_layout(session)
    first, second = both
    assert second["offset"][0] >= first["offset"][0] + size(first["preview"])[0]
    assert second["offset"][1:] == [0, 0]
    assert live.template_layout(session, 1, 1)[0]["offset"] == second["offset"]
    assert len(scene.groups) == 1
    live.template_edit_cancel(session)


def test_edit_stair_assembly_use_and_undo():
    from built_core.layers import Layer
    from tests.test_presets_1129 import steel_model, stair_parts

    scene, history = steel_model()
    _, group = stair_parts(history)
    layer = Layer("Stair")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[group.uid], tag=layer.key)
    session = live.template_edit_begin(history, group)
    assert session.inspector["use"] == "assembly"
    template = session.inspector["template"]
    post = template["values"]["roles"]["post"]
    before = len(history.undo_stack)
    live.template_edit_op(session, dict(op="role_set", key="post", value=dict(post, name="Support")))
    assert live.template_edit_done(session)["ok"]
    info = live.assembly_roles(scene, group.uid)
    assert info["rule"]["roles"][0]["label"] == "Support"
    assert len(history.undo_stack) == before + 1
    apply(history, "undo")
    assert live.assembly_roles(scene, group.uid)["rule"]["roles"][0]["label"] == "Post"


@pytest.mark.parametrize("done", [False, True])
def test_drawn_history_steps_close_with_session(done):
    from built_core import Vec3
    from built_core.history import AddEdgeCommand
    from tests.test_parametric_components import box_component

    scene = Scene()
    history = History(scene)
    group = box_component(scene)
    live.component_make_parametric(history, group)
    stack = len(history.undo_stack)
    s = live.template_edit_begin(history, group)
    master = s.master
    loose = scene.mesh
    scene.mesh = master.mesh
    try:
        history.execute(AddEdgeCommand(Vec3(3, 0, 0), Vec3(4, 0, 0)))
    finally:
        scene.mesh = loose
    assert len(history.undo_stack) == stack + 1
    assert size(group)[0] == 1.8
    if done:
        assert live.template_edit_done(s)["ok"]
        assert size(group)[0] == 4 and len(history.undo_stack) == stack + 1
        apply(history, "undo")
        assert size(group)[0] == 1.8
        apply(history, "redo")
        assert size(group)[0] == 4
    else:
        live.template_edit_cancel(s)
        assert len(history.undo_stack) == stack and not history.redo_stack
        assert size(group)[0] == 1.8


def test_migrate_archived_document_corpus(tmp_path):
    with ZipFile(Path(__file__).parent / "fixtures" / "document-parity.zip") as archived:
        for i, member in enumerate(archived.namelist()):
            if not member.endswith((".igz", ".built")):
                continue
            original = tmp_path / (str(i) + Path(member).suffix)
            original.write_bytes(archived.read(member))
            scene = Scene()
            igz.load_into(scene, original)
            migrated = tmp_path / f"migrated-{i}.built"
            igz.save_scene(scene, migrated)
            with ZipFile(migrated) as current:
                assert json.loads(current.read("document.json"))["built_format"] == 4, member
            restored = Scene()
            igz.load_into(restored, migrated)
            assert len(restored.groups) == len(scene.groups), member
            assert len(restored.mesh.faces) == len(scene.mesh.faces), member


def test_protocol_fixture():
    scene = Scene()
    history = History(scene)
    context = {"history": history, "placement": place(history, bench(), "1200")}
    calls = json.loads((Path(__file__).parent / "fixtures" / "template-session.json").read_text())
    for call in calls:
        args = [context[a[1:]] if isinstance(a, str) and a.startswith("$") else a for a in call["args"]]
        answer = getattr(live, call["verb"])(*args)
        if "save" in call:
            context[call["save"]] = answer
        if "keys" in call:
            assert set(call["keys"]) <= answer.keys(), call["verb"]
        if "row_keys" in call:
            assert answer and all(set(call["row_keys"]) <= row.keys() for row in answer), call["verb"]
        if call.get("null"):
            assert answer is None
        if call.get("group"):
            assert answer.mesh is not None


def test_junction_session_uses_role_dimensions_and_commits_checks_once():
    from tests.test_live_junction import junction, setup

    scene, history, _, _, _ = setup()
    before = len(history.undo_stack)
    row = junction(scene)
    session = live.template_edit_begin(history, row["owner"])
    assert session.inspector["use"] == "applied"
    check = {"key": "clearance", "name": "Clearance", "test": "gap > main.width"}
    staged = live.template_edit_op(session, {"op": "check_set", "value": check})
    assert "main.width" in staged["reason"] and "Clearance" in staged["reason"]
    assert junction(scene)["state"] == "ok"
    assert live.template_edit_done(session)["ok"]
    row = junction(scene)
    assert row["state"] == "outside" and row["reason"]["criterion"] == "check"
    assert len(history.undo_stack) == before + 1
    apply(history, "undo")
    assert junction(scene)["state"] == "ok"


def test_dimension_refuses_a_plane_that_would_invert_another_type():
    from tests.test_parametric_components import box_component

    scene = Scene()
    history = History(scene)
    master = box_component(scene)
    scene.groups.remove(master)
    scene.kept_components.append(master)
    t = bench()
    t["values"]["master"] = master.uid
    t["values"]["contents"] = []
    t["values"]["params"][0].pop("limits")
    t["types"]["rows"][0]["values"]["W"] = 200
    copy = place(history, t, "1800")
    session = live.template_edit_begin(history, copy)
    with pytest.raises(ValueError, match="1200.*smaller than the part beyond"):
        live.template_param_from_dimension(session, {"point": [0, 0, 0], "normal": [1, 0, 0]},
                                         {"point": [1800, 0, 0], "normal": [1, 0, 0]}, "Width")
    assert "stretch" not in session.inspector["template"]["values"]
    live.template_edit_cancel(session)


def test_preview_copy_keeps_its_pose_and_identity_during_edits():
    scene = Scene()
    history = History(scene)
    copy = place(history, bench(), "1200", (8, 2, 0))
    session = live.template_edit_begin(history, copy)
    private = session.copy
    assert private is not copy and private.mesh is not copy.mesh
    revised = {"op": "part_field", "key": "top", "field": "box.size.0", "value": "=W + 250"}
    result = live.template_edit_op(session, revised)
    assert result["preview"] is private and size(private)[0] == 1.45
    assert size(copy)[0] == 1.2 and session.inspector == result["inspector"]
    live.template_edit_cancel(session)
    assert size(copy)[0] == 1.2


def test_adopt_stair_keeps_world_geometry_and_globalids(tmp_path):
    from tests.dev_deps import need
    ifcopenshell = need("ifcopenshell")
    from core.ifc_identity import object_guid
    from formats.ifc.export import save_ifc
    from tests.test_presets_1129 import steel_model, stair_parts

    scene, history = steel_model()
    parts, _ = stair_parts(history, group_them=False)
    template = next(p for p, _ in live.preset_catalog(scene) if p["name"] == "Stair")
    ids = [g.uid for g in parts]
    guids = [object_guid(scene, {"group": g}) for g in parts]
    from built_core.outliner import world_matrix

    def points():
        samples = []
        for g in parts:
            world = world_matrix(scene.groups, g)
            vertices = [v.position for v in g.mesh.vertices]
            samples.append([(world.map(v) if world is not None else v).toTuple() for v in vertices])
        return samples

    before = points()
    steps = len(history.undo_stack)
    reply = live.template_adopt(history, template["uid"], ids)
    assert reply["ok"], reply
    stair = scene.resolve_occurrence([reply["uid"]])
    assert len(history.undo_stack) == steps + 1
    assert {g.uid for g in stair.children} == set(ids)
    assert points() == before
    assert [g.ifc["guid"] for g in parts] == guids
    refused = live.template_adopt(history, template["uid"], ids[:1])
    assert not refused["ok"] and "is part of Stair" in refused["rejected"]
    assert len(history.undo_stack) == steps + 1
    path = tmp_path / "adopted.built"
    igz.save_scene(scene, path)
    with ZipFile(path) as archive:
        assert "built.templates.v1" in json.loads(archive.read("document.json"))["requires"]
    scene2 = Scene()
    igz.load_into(scene2, path)
    ifc = tmp_path / "adopted.ifc"
    save_ifc(scene2, ifc)
    model = ifcopenshell.open(str(ifc))
    occurrence, = model.by_type("IfcStair")
    assert occurrence.IsTypedBy[0].RelatingType.is_a("IfcStairType")
    members = [e for rel in occurrence.IsDecomposedBy for e in rel.RelatedObjects]
    assert {e.GlobalId for e in members} == set(guids)
    assert sorted(e.PredefinedType for e in members) == ["POST", "STRINGER", "USERDEFINED"]
    apply(history, "undo")
    assert {g.uid for g in scene.groups} == set(ids)
    assert points() == before


def test_converted_stair_keeps_its_ifc_members(tmp_path):
    from core.ifc_identity import object_guid
    from formats.ifc.export import save_ifc
    from tests.dev_deps import need

    ifcopenshell = need("ifcopenshell")
    fixture = Path(__file__).parent / "fixtures" / "built_format" / "templates" / "stair.built"
    scene = Scene()
    igz.load_into(scene, fixture)
    group, = scene.groups
    expected = {g.name: object_guid(scene, {"group": g}) for g in group.children}
    assert set(expected) == {"Post", "Tread", "Stringer"}
    for stage in ("converted", "reopened"):
        ifc = tmp_path / f"{stage}.ifc"
        save_ifc(scene, ifc)
        model = ifcopenshell.open(str(ifc))
        stair, = model.by_type("IfcStair")
        assert stair.Name == "Stair" and stair.PredefinedType == "NOTDEFINED"
        assert stair.IsTypedBy[0].RelatingType.is_a("IfcStairType")
        aggregate, = stair.IsDecomposedBy
        assert aggregate.is_a("IfcRelAggregates")
        assert {e.Name: e.GlobalId for e in aggregate.RelatedObjects} == expected
        assert all(e.is_a("IfcMember") and e.PredefinedType == "NOTDEFINED"
                   for e in aggregate.RelatedObjects)
        if stage == "converted":
            path = tmp_path / "converted.built"
            igz.save_scene(scene, path)
            scene = Scene()
            igz.load_into(scene, path)


def test_adoption_preserves_only_explicit_manual_roles():
    from tests.test_presets_1129 import steel_model, stair_parts

    scene, history = steel_model()
    parts, _ = stair_parts(history, group_them=False)
    sloped, level, _ = parts
    # An existing record may name a different role in the new assembly.
    for member in (sloped, level):
        member.ifc = dict(member.ifc, **{"class": "IfcMember", "predefined_type": "POST"})
    sloped.ifc = dict(sloped.ifc, role="post")
    template = next(p for p, _ in live.preset_catalog(scene) if p["name"] == "Stair")
    reply = live.template_adopt(history, template["uid"], [sloped.uid, level.uid])
    assert reply["ok"], reply
    assert sloped.ifc["role"] == "post" and sloped.ifc["predefined_type"] == "POST"
    assert level.ifc.get("role") is None and level.ifc["object_type"] == "TREAD"
