# SPDX-License-Identifier: GPL-3.0-or-later
"""Member roles from drawn direction (docs/general-base.md, Member roles):
a profile says nothing about use; vertical is a Column, horizontal a Beam,
anything else a Brace, by a rule that is data on the template or preset. A
manual choice sticks; without one the role follows the member."""
import time

import pytest

from built_core import command_protocol as cp
from built_core.history import History
from built_core.scene import Scene
from built_core import structure
from formats import igz
from tests.test_live_recipes import apply
from tests.dev_deps import need

VERTICAL = ((0, 0, 0), (0, 0, 3))
HORIZONTAL = ((0, 0, 3), (4, 0, 3))
SLOPED = ((0, 0, 0), (4, 0, 3))


def steel_model():
    from built_render import wgpu_start as ws
    scene = Scene()
    t = next(t for t in ws.TEMPLATES if t[0] == "steel")
    assert t[6]["tolerance"] == 5  # the rule is the template's data
    assert ws.apply_structure(scene, t[3], t[4], t[6])
    return scene, History(scene)


def member(a, b, key="en/he200a", **extra):
    from tests.addon_cases import profile
    spec = dict(path=dict(points=[list(a), list(b)]), **extra)
    if key:
        spec["profile"] = profile(key)  # else the preset's own
    return spec


def place(history, *paths, **extra):
    scene = history.scene
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[member(a, b, **extra) for a, b in paths])
    return [g for g in scene.groups if g.uid not in before]


def by_uid(scene, uid):
    return scene.groups_by_uid()[uid]


def classes(scene, uids):
    groups = scene.groups_by_uid()
    return [groups[u].ifc["class"] for u in uids]


def rotate(history, uid, axis, angle, center):
    apply(history, "rotate_selection", center=list(center), axis=list(axis), angles=[angle], placements=[uid])


def test_direction_gives_the_class_the_node_and_the_predefined_type():
    scene, history = steel_model()
    col, beam, brace = place(history, VERTICAL, HORIZONTAL, SLOPED)
    assert [g.ifc["class"] for g in (col, beam, brace)] == ["IfcColumn", "IfcBeam", "IfcMember"]
    assert [g.ifc.get("predefined_type") for g in (col, beam, brace)] == ["COLUMN", "BEAM", "BRACE"]
    assert [structure.node_of(g) for g in (col, beam, brace)] == ["steel.columns", "steel.beams", "steel.bracing"]
    # No role is stored while it comes from direction.
    assert "role" not in col.ifc
    info = cp.member_roles(scene, [col.uid])
    assert info["current"] == "column" and info["manual"] is False and info["derived"] == "column"
    assert [r["key"] for r in info["roles"]] == ["column", "beam", "brace"]
    mixed = cp.member_roles(scene, [col.uid, beam.uid])
    assert mixed["current"] == "mixed"


def test_within_the_tolerance_and_just_outside_it():
    scene, history = steel_model()
    near, off = place(history, ((0, 0, 3), (4, 0, 3.28)), ((0, 0, 3), (4, 0, 3.45)))  # 4.0° and 6.4°
    assert near.ifc["class"] == "IfcBeam" and off.ifc["class"] == "IfcMember"
    rule = cp.member_roles(scene, [near.uid])
    apply(history, "member_role_rule", rule={"tolerance": 7, "roles": rule["roles"]})
    assert by_uid(scene, off.uid).ifc["class"] == "IfcBeam"
    assert scene.plugin_data["bim_registry"]["structure"]["roles"]["tolerance"] == 7
    apply(history, "undo")
    assert by_uid(scene, off.uid).ifc["class"] == "IfcMember"


def test_rotating_a_beam_upright_makes_it_a_column_in_one_undo_step():
    scene, history = steel_model()
    beam, = place(history, HORIZONTAL)
    steps = len(history.undo_stack) if hasattr(history, "undo_stack") else None
    rotate(history, beam.uid, (0, 1, 0), -90, HORIZONTAL[0])
    beam = by_uid(scene, beam.uid)
    assert beam.ifc["class"] == "IfcColumn" and structure.node_of(beam) == "steel.columns"
    if steps is not None:
        assert len(history.undo_stack) == steps + 1
    apply(history, "undo")
    beam = by_uid(scene, beam.uid)
    assert beam.ifc["class"] == "IfcBeam" and structure.node_of(beam) == "steel.beams"
    apply(history, "redo")
    assert by_uid(scene, beam.uid).ifc["class"] == "IfcColumn"


def test_a_manual_role_sticks_through_a_rotation_and_auto_gives_it_back():
    scene, history = steel_model()
    beam, = place(history, HORIZONTAL)
    apply(history, "member_role", owners=[beam.uid], role="brace")
    g = by_uid(scene, beam.uid)
    assert g.ifc["class"] == "IfcMember" and g.ifc["role"] == "brace"
    assert structure.node_of(g) == "steel.bracing"
    rotate(history, beam.uid, (0, 1, 0), -90, HORIZONTAL[0])
    assert by_uid(scene, beam.uid).ifc["class"] == "IfcMember"  # kept
    info = cp.member_roles(scene, [beam.uid])
    assert info["manual"] is True and info["derived"] == "column"
    apply(history, "member_role", owners=[beam.uid], role=None)
    g = by_uid(scene, beam.uid)
    assert g.ifc["class"] == "IfcColumn" and "role" not in g.ifc
    for _ in range(3):
        apply(history, "undo")
    g = by_uid(scene, beam.uid)
    assert g.ifc["class"] == "IfcBeam" and "role" not in g.ifc


def test_a_class_picked_by_hand_becomes_the_manual_role():
    # Not filed (no template): the record editor's class is free.
    scene = Scene()
    history = History(scene)
    beam, = place(history, HORIZONTAL)
    # The record editor's IFC class picker.
    from core import record_inspector
    record_inspector.edit(history, [scene.occurrence_path(beam)], "fields", {"class": "IfcColumn"}, "IFC4")
    assert by_uid(scene, beam.uid).ifc.get("role") == "column"
    rotate(history, beam.uid, (0, 0, 1), 90, HORIZONTAL[0])
    assert by_uid(scene, beam.uid).ifc["class"] == "IfcColumn"


def test_a_preset_never_fixes_a_role_and_a_preset_rule_replaces_the_models():
    # Owner decision 2026-11-30: Steel column keeps its profile and
    # material; drawn level it is a beam, by its direction.
    scene, history = steel_model()
    from tests.addon_cases import _rows
    column = next(r for r in _rows("steel-profiles-en") if r["name"] == "Steel column")
    g, = place(history, HORIZONTAL, key=None, preset_uid=column["uid"], preset_definition=column)
    assert g.ifc["class"] == "IfcBeam" and g.ifc["material"] == "S355"
    assert not cp.member_roles(scene, [g.uid]).get("fixed_by")
    # Even a preset that still locks its class (an older file's copy).
    locked = dict(column, uid="c01d0000000c01d0", locks=dict(column["locks"], **{"class": "fixed"}))
    h, = place(history, HORIZONTAL, key=None, preset_uid=locked["uid"], preset_definition=locked)
    assert h.ifc["class"] == "IfcBeam"
    # A timber preset with its own rule: posts, joists and braces.
    from tests.addon_cases import profile
    timber = dict(uid="7a11b0a7d0e5c0de", name="Timber member", pack="", primitive="sweep", rev=1,
                  values={"profile": profile("basic/timber"), "roles": {"roles": [
                      {"key": "post", "label": "Post", "when": "vertical", "class": "IfcColumn"},
                      {"key": "joist", "label": "Joist", "when": "horizontal", "class": "IfcBeam", "predefined_type": "JOIST"},
                      {"key": "brace", "label": "Brace", "when": "other", "class": "IfcMember", "predefined_type": "BRACE"}]}},
                  record={"class": "IfcBeam", "material": "C24"}, locks={"class": "fixed"})
    joist, post = place(history, HORIZONTAL, VERTICAL, key=None, preset_uid=timber["uid"], preset_definition=timber)
    assert joist.ifc["class"] == "IfcBeam" and joist.ifc["predefined_type"] == "JOIST"
    assert post.ifc["class"] == "IfcColumn"
    assert [r["key"] for r in cp.member_roles(scene, [post.uid])["roles"]] == ["post", "joist", "brace"]


def test_without_a_template_the_default_rule_classes_members():
    scene = Scene()
    history = History(scene)
    col, beam, brace = place(history, VERTICAL, HORIZONTAL, SLOPED)
    assert [g.ifc["class"] for g in (col, beam, brace)] == ["IfcColumn", "IfcBeam", "IfcMember"]
    # Walls keep theirs.
    wall, = place(history, HORIZONTAL, key="basic/wall")
    assert wall.ifc["class"] == "IfcWall"


def test_save_open_keeps_manual_roles_and_old_files_derive(tmp_path):
    scene, history = steel_model()
    col, beam = place(history, VERTICAL, HORIZONTAL)
    apply(history, "member_role", owners=[beam.uid], role="brace")
    saved = tmp_path / "roles.built"
    igz.save_scene(scene, saved)
    back = Scene()
    igz.load_into(back, saved)
    groups = back.groups_by_uid()
    assert groups[col.uid].ifc["class"] == "IfcColumn"
    assert groups[beam.uid].ifc["class"] == "IfcMember" and groups[beam.uid].ifc["role"] == "brace"
    # A file from before roles: every member was IfcBeam under Beams.
    for g in (col, beam):
        g = by_uid(scene, g.uid)
        rec = {k: v for k, v in g.ifc.items() if k not in ("role", "predefined_type")}
        rec["class"] = "IfcBeam"
        g.ifc = rec
        g.ext = {**g.ext, "structure": {"node": "steel.beams"}}
    old = tmp_path / "old.built"
    igz.save_scene(scene, old)
    back = Scene()
    igz.load_into(back, old)
    groups = back.groups_by_uid()
    assert groups[col.uid].ifc["class"] == "IfcColumn"
    assert structure.node_of(groups[col.uid]) == "steel.columns"
    assert groups[beam.uid].ifc["class"] == "IfcBeam" and "role" not in groups[beam.uid].ifc


def test_ifc_export_writes_the_three_classes(tmp_path):
    ifcopenshell = need("ifcopenshell")
    from formats.ifc.export import save_ifc
    scene, history = steel_model()
    col, beam, brace = place(history, VERTICAL, HORIZONTAL, SLOPED)
    out = tmp_path / "frame.ifc"
    save_ifc(scene, out)
    model = ifcopenshell.open(str(out))
    names = {cls: sorted(e.Name for e in model.by_type(cls, include_subtypes=False))
             for cls in ("IfcColumn", "IfcBeam", "IfcMember")}
    assert [len(v) for v in names.values()] == [1, 1, 1], names
    assert model.by_type("IfcColumn")[0].PredefinedType == "COLUMN"
    assert model.by_type("IfcMember")[0].PredefinedType == "BRACE"
    # Rotate the beam upright: the export follows.
    rotate(history, beam.uid, (0, 1, 0), -90, HORIZONTAL[0])
    save_ifc(scene, out)
    model = ifcopenshell.open(str(out))
    assert len(model.by_type("IfcColumn", include_subtypes=False)) == 2
    assert len(model.by_type("IfcBeam", include_subtypes=False)) == 0


def test_the_quantity_schedule_groups_by_role():
    from core.bim import quantities_csv
    scene, history = steel_model()
    place(history, VERTICAL, VERTICAL[::-1], HORIZONTAL, SLOPED)
    rows = quantities_csv(scene).splitlines()[1:]
    counts = {}
    for r in rows:
        counts[r.split(",")[0]] = counts.get(r.split(",")[0], 0) + 1
    assert counts == {"IfcColumn": 2, "IfcBeam": 1, "IfcMember": 1}


def test_the_structure_tree_lists_members_under_their_role_node():
    scene, history = steel_model()
    col, beam, brace = place(history, VERTICAL, HORIZONTAL, SLOPED)
    members = {}
    for row in structure._memberships(scene, structure.bim_registry.get(scene)):
        members.setdefault(row[3], set()).add(row[0].uid)
    assert col.uid in members["steel.columns"] and beam.uid in members["steel.beams"]
    assert brace.uid in members["steel.bracing"]


@pytest.mark.slow
def test_rotating_200_members_re_derives_roles_within_the_live_budget():
    scene, history = steel_model()
    paths = [((i * 0.5, 0, 3), (i * 0.5, 4, 3)) for i in range(200)]
    beams = place(history, *paths)
    uids = [g.uid for g in beams]
    # Time the compiled multi-term path as well as record changes and filing.
    roles = cp.member_roles(scene, [uids[0]])["roles"]
    for row in roles:
        row["takes"] += " and length > 1000"
    apply(history, "member_role_rule", rule={"roles": roles})
    t0 = time.perf_counter()
    apply(history, "rotate_selection", center=[0, 0, 3], axis=[1, 0, 0], angles=[90], placements=uids)
    took = time.perf_counter() - t0
    assert set(classes(scene, uids)) == {"IfcColumn"}
    # The rotate alone, for comparison: a model with no roles to change.
    t1 = time.perf_counter()
    apply(history, "rotate_selection", center=[0, 0, 3], axis=[0, 0, 1], angles=[90], placements=uids)
    plain = time.perf_counter() - t1
    assert set(classes(scene, uids)) == {"IfcColumn"}
    print(f"rotate 200 members: {took * 1000:.0f} ms with roles changing, {plain * 1000:.0f} ms without")
    # The roles' own share: re-deriving, re-classing and re-filing 200
    # members stays inside general-base §3.4's 100 ms for a 200-copy edit.
    assert took - plain < 0.1, (took, plain)


def test_an_older_file_keeps_what_its_fixed_class_preset_gave_as_a_manual_role(tmp_path):
    """Saved when Steel column fixed the class: a level member classed
    IfcColumn keeps that as its manual role on open; the model's copy of the
    preset stops fixing it, so members drawn later follow their direction."""
    scene, history = steel_model()
    from tests.addon_cases import _rows
    column = next(r for r in _rows("steel-profiles-en") if r["name"] == "Steel column")
    old = dict(column, uid="c01d0000000c01d1", locks=dict(column["locks"], **{"class": "fixed"}))
    g, = place(history, HORIZONTAL, key=None, preset_uid=old["uid"], preset_definition=old)
    ifc = dict(g.ifc)
    ifc.update({"class": "IfcColumn", "predefined_type": "COLUMN"})
    ifc.pop("role", None)
    g.ifc = ifc  # as the fixed preset left it
    saved = tmp_path / "old.built"
    igz.save_scene(scene, saved)
    back = Scene()
    igz.load_into(back, saved)
    kept = back.groups_by_uid()[g.uid]
    assert kept.ifc["class"] == "IfcColumn" and kept.ifc.get("role") == "column"
    copy = next(p for p, _ in cp.preset_catalog(back) if p["uid"] == old["uid"])
    assert "class" not in copy["locks"]
    history = History(back)
    later, = place(history, HORIZONTAL, key=None, preset_uid=old["uid"])
    assert later.ifc["class"] == "IfcBeam" and not later.ifc.get("role")


def test_ordered_stud_wall_roles_and_no_role_round_trip(tmp_path):
    from built_core.history import MakeNestedGroupCommand
    from built_core.layers import Layer

    scene, history = steel_model()
    parts = place(history, VERTICAL, HORIZONTAL, ((0, 0, 0), (4, 0, 0)),
                  ((0, 0, 1.5), (4, 0, 1.5)), SLOPED)
    stud, top, bottom, nogging, sloped = [p.uid for p in parts]
    make = MakeNestedGroupCommand([], [], parts)
    history.execute(make)
    group = make.container.uid
    layer = Layer("Framing")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[group], tag=layer.key)
    geometry = [(p.mesh, p.xform, len(p.mesh.faces)) for p in make.container.children]
    rules = [
        {"key": "stud", "label": "Stud", "class": "IfcMember", "when": "vertical"},
        {"key": "plate", "label": "Plate", "class": "IfcMember",
         "takes": "band == 'horizontal' and at in ('bottom', 'top')"},
        {"key": "nogging", "label": "Nogging", "class": "IfcMember", "takes": "band == 'horizontal'"},
    ]
    apply(history, "member_assembly_rule", assembly=dict(key="frame", label="Frame", tags=[layer.key],
          classes=[], **{"class": "IfcElementAssembly"}, rule={"roles": rules}))

    def check(model):
        result = cp.template_roles(model, group)
        assert [r["count"] for r in result["roles"]] == [1, 2, 1]
        assert [set(r["members"]) for r in result["roles"]] == [{stud}, {top, bottom}, {nogging}]
        assert set(result["also_taken_by"]["plate"]["nogging"]) == {top, bottom}
        assert result["rule"]["roles"][0]["takes"] == "band == 'vertical'"
        assert result["unassigned"] == [sloped]
        assert cp.member_roles(model, [sloped])["current"] is None
        assert cp.junction_problem_owners(model, "no_role") == [sloped]

    check(scene)
    for p, (mesh, frame, face_count) in zip(make.container.children, geometry, strict=True):
        assert p.mesh is mesh and p.xform == frame and len(p.mesh.faces) == face_count
    apply(history, "member_role", owners=[top], role="nogging")
    assert set(cp.template_roles(scene, group)["roles"][2]["members"]) == {top, nogging}
    apply(history, "undo")
    check(scene)
    path = tmp_path / "frame.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    check(back)


def test_member_conditions_read_stock_tag_and_original_record():
    from built_core.layers import Layer

    scene, history = steel_model()
    beam, = place(history, HORIZONTAL)
    layer = Layer("Field members")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[beam.uid], tag=layer.key)
    rule = {"roles": [{"key": "long", "label": "Long member", "class": "IfcMember",
                       "takes": "class == 'IfcBeam' and tags has 'Field members' and length >= 3999 and width > 0"}]}
    apply(history, "member_role_rule", rule=rule)
    assert cp.member_roles(scene, [beam.uid])["current"] == "long"
    assert by_uid(scene, beam.uid).ifc["class"] == "IfcMember"
    other = Layer("Spare members")
    scene.layers.append(other)
    apply(history, "set_tag", placements=[beam.uid], tag=other.key)
    assert cp.member_roles(scene, [beam.uid])["current"] is None


def test_tag_only_sidebar_preserves_assembly_problem_branch():
    from types import SimpleNamespace
    from built_core import project_sidebar

    scene = Scene()
    tree = SimpleNamespace(_host_roots=-1, unfiled=[], links={})
    rows = [([key], [depth] + [0] * 10) for key, depth in
            [("n:", 0), ("g:unfiled", 1), ("jv:", 0), ("jp:no_role:assembly", 1)]]
    shown, _ = project_sidebar(scene, tree, rows, "", set(), "", False, set())
    keys = [fields[0] for fields, _ in shown]
    assert "n:" not in keys and "g:unfiled" not in keys
    assert keys[-2:] == ["jv:", "jp:no_role:assembly"]
