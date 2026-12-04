# SPDX-License-Identifier: GPL-3.0-or-later
"""Parametric components (UX pass 8, docs/components.md): a component is a
template with no required roles, in the junction detail's format. A column
of its type table is set by the type, every other parameter by the copy;
parts follow values, Show when switches them, stretch planes move drawn
geometry; copies with equal values share one definition; every change is
one History step; the template travels with the model."""
from copy import deepcopy

import pytest

from built_core import Matrix4, Vec3, command_protocol as live
from built_core.group import Group
from built_core.history import History
from built_core.scene import Scene
from core.bim_registry import get
from formats import igz
from tests.test_live_recipes import apply
from tests.dev_deps import need


def bench():
    """A workbench drawn from values: no trade content, a test fixture."""
    return dict(
        uid="00000000000000a1", name="Workbench", pack="", primitive="component", rev=1, locks={},
        record={"class": "IfcFurniture"},
        values=dict(
            params=[
                dict(key="W", name="Width", kind="length", unit="mm", expr=1800, limits={"range": [1200, 2400]}),
                dict(key="D", name="Depth", kind="length", unit="mm", expr=700),
                dict(key="H", name="Height", kind="length", unit="mm", expr=900),
                dict(key="slats", name="Shelf slats", unit="count", expr="floor((W - 100) / 150, 1)"),
                dict(key="drawer", name="Drawer", kind="choice", choices=["None", "Left", "Right", "Both"], expr="Left"),
                dict(key="top", name="Top", kind="material", expr="Oak")],
            contents=[
                dict(key="top", name="Top", box={"size": ["W", "D", 40], "at": [0, 0, "H - 40"]}, material="top"),
                dict(key="leg", name="Leg", box={"size": [40, 40, "H - 40"], "at": [0, 0, 0]},
                     repeat={"count": 2, "step": ["W - 40", 0, 0]}),
                dict(key="slat", name="Shelf slat", box={"size": [100, "D - 60", 20], "at": [30, 30, 150]},
                     repeat={"count": "slats", "step": ["(W - 160) / max(slats - 1, 1)", 0, 0]}),
                dict(key="drawer_l", name="Drawer left", box={"size": [500, 400, 150], "at": [120, 0, "H - 200"]},
                     when="drawer == 'Left' or drawer == 'Both'"),
                dict(key="drawer_r", name="Drawer right", box={"size": [500, 400, 150], "at": ["W - 620", 0, "H - 200"]},
                     when="drawer == 'Right' or drawer == 'Both'")],
            ifc={"map": [{"from": "drawer", "to": "Pset_FurnitureTypeCommon.Style"}]}),
        types={"v": 1, "label": "W", "columns": [
            {"key": "W", "label": "Width", "kind": "length", "unit": "mm", "pick": 1},
            {"key": "D", "label": "Depth", "kind": "length", "unit": "mm"},
            {"key": "H", "label": "Height", "kind": "length", "unit": "mm"}],
            "rows": [{"id": "1200", "values": {"W": 1200, "D": 600, "H": 900}},
                     {"id": "1800", "values": {"W": 1800, "D": 700, "H": 900}}]})


def points(g, m=None):
    """Every vertex of a placement's tree in world coordinates."""
    x = g.xform if g.xform is not None else Matrix4()
    m = x if m is None else m * x
    out = [m.map(v.position) for v in g.mesh.vertices]
    for c in g.children or []:
        if not c.hidden:
            out += points(c, m)
    return out


def size(g):
    ps = points(g)
    return [round(max(getattr(p, a)() for p in ps) - min(getattr(p, a)() for p in ps), 6) for a in ("x", "y", "z")]


def names(g):
    return sorted(c.name for c in g.children)


def place(h, template, type_id=None, at=(0, 0, 0)):
    scene = h.scene
    g = live.component_copy(scene, template, type_id)
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=list(at))
    return g


def state(g):
    return g.ext["built.component"]


def test_place_a_type_then_values_per_copy_and_custom_in_one_step_each():
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1800")
    reg = get(scene)
    assert live.component_template(scene, "00000000000000a1")["name"] == "Workbench"
    assert "template" not in state(a), "the template is filed in the model, not on the copy"
    assert size(a) == pytest.approx([1.8, 0.7, 0.9])
    assert names(a).count("Shelf slat") == 11 and "Drawer left" in names(a) and "Drawer right" not in names(a)
    assert a.ifc["class"] == "IfcFurniture"
    assert reg["types"][a.ifc["type"]]["name"] == "Workbench 1800"
    import csv
    import io
    from core.bim import quantities_csv
    a.name = 'Bench, "east"'
    row = next(r for r in csv.DictReader(io.StringIO(quantities_csv(scene))) if r["class"] == "IfcFurniture")
    assert row["type"] == "Workbench 1800" and row["copy_name"] == a.name
    # This copy: a choice that is not a column; Show when switches parts.
    apply(h, "undo")
    assert a not in scene.groups and "components" not in get(scene)
    apply(h, "redo")
    live.component_set(h, [a.uid], {"drawer": "Both"})
    assert "Drawer right" in names(a) and state(a)["values"] == {"drawer": "Both"}
    assert a.ifc["psets"]["Built_Parameters"]["drawer"] == "Both"
    # A column edited on a copy makes it Custom (from 1800); parts follow.
    live.component_set(h, [a.uid], {"W": 1650})
    assert size(a)[0] == pytest.approx(1.65)
    assert names(a).count("Shelf slat") == 10
    info = live.component_info(scene, [a.uid])
    assert info["shown"] == "from 1800" and info["custom"] == 1
    assert [v["key"] for v in info["type_values"]] == ["W", "D", "H"]
    assert [v["key"] for v in info["copy_values"]] == ["slats", "drawer", "top"]
    assert next(v for v in info["type_values"] if v["key"] == "W")["custom"]
    # Each edit is one undo step.
    apply(h, "undo")
    assert size(a)[0] == pytest.approx(1.8) and "Drawer right" in names(a)
    apply(h, "undo")
    assert "Drawer right" not in names(a)
    apply(h, "redo")
    apply(h, "redo")
    # Revert: the column's edit cleared; the copy is its type again.
    live.component_set(h, [a.uid], {"W": None})
    assert size(a)[0] == pytest.approx(1.8) and live.component_info(scene, [a.uid])["custom"] == 0


def test_equal_values_share_one_definition_and_a_type_swap_keeps_per_copy_values():
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1800")
    b = place(h, bench(), "1200", at=(3, 0, 0))
    assert a.mesh is not b.mesh
    live.component_set(h, [b.uid], {"drawer": "Right"})
    # Swap b to 1800: the columns come from the type, Drawer stays.
    live.component_set(h, [b.uid], None, "1800", True)
    assert size(b) == pytest.approx([1.8, 0.7, 0.9])
    assert state(b)["type"] == "1800" and state(b)["values"] == {"drawer": "Right"}
    live.component_set(h, [b.uid], {"drawer": "Left"})
    assert state(a)["key"] == state(b)["key"]
    assert b.definition is a.definition, "equal values share one definition"
    # Mixed selection reads as mixed.
    live.component_set(h, [b.uid], {"W": 2000})
    info = live.component_info(scene, [a.uid, b.uid])
    assert next(v for v in info["type_values"] if v["key"] == "W")["value"] == "1800 · 2000"
    # Keep: a Custom copy swapped with its edits.
    live.component_set(h, [b.uid], None, "1200", True, True)
    assert size(b)[0] == pytest.approx(2.0) and size(b)[1] == pytest.approx(0.6)


def test_a_value_outside_the_range_is_clamped_and_said():
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1800")
    live.component_set(h, [a.uid], {"W": 9000})
    assert size(a)[0] == pytest.approx(2.4)
    assert live.component_info(scene, [a.uid])["failures"] == ["Width held at 2400 mm, its maximum (9000 mm asked)"]


def test_try_values_names_failures():
    t = bench()
    t["values"]["contents"].append(dict(key="rail", name="Rail", box={"size": ["W - 1300", 30, 30]}))
    cases = dict(map(tuple, live.component_try(t, "1800")))
    assert cases["Width 1200 (min)"] == "Rail: width -100 mm"
    assert cases["Width 2400 (max)"] == ""
    assert cases["Drawer Both"] == ""


def test_an_edited_template_re_evaluates_its_copies_in_one_step(tmp_path):
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1800")
    t = deepcopy(live.component_template(scene, "00000000000000a1"))
    t["types"]["rows"][1]["values"]["D"] = 800
    live.component_template_set(h, t)
    assert size(a)[1] == pytest.approx(0.8)
    assert live.component_template(scene, "00000000000000a1")["rev"] == 2
    apply(h, "undo")
    assert size(a)[1] == pytest.approx(0.7)
    apply(h, "redo")
    # The model carries its templates and copies: it opens anywhere.
    path = tmp_path / "bench.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    g = next(g for g in back.groups if g.ext and "built.component" in g.ext)
    assert size(g)[1] == pytest.approx(0.8)
    assert live.component_template(back, "00000000000000a1")["rev"] == 2
    h2 = History(back)
    live.component_set(h2, [g.uid], {"W": 1500})
    assert size(g)[0] == pytest.approx(1.5)


def box_component(scene, w=1.8, d=0.7, h=0.9):
    """A plain drawn component: a box, as the Workbench would be drawn."""
    g = Group(name="Bench")
    pts = [Vec3(x, y, z) for z in (0, h) for y in (0, d) for x in (0, w)]
    for face in ([0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]):
        g.mesh.add_face([pts[i] for i in face])
    g.component = True
    g.xform = Matrix4()
    g.ifc = {"class": "IfcFurniture"}
    scene.groups.append(g)
    return g


def test_make_parametric_keeps_the_size_and_stretches_drawn_geometry():
    scene = Scene()
    h = History(scene)
    g = box_component(scene)
    reply = live.component_make_parametric(h, g.uid)
    t = reply["template"]
    assert [p["key"] for p in t["values"]["params"]] == ["W", "D", "H"]
    assert [r["id"] for r in t["types"]["rows"]] == ["1800"], "its current size is the first type"
    assert size(g) == pytest.approx([1.8, 0.7, 0.9]), "placed copies do not change"
    assert state(g)["type"] == "1800"
    live.component_set(h, [g.uid], {"W": 2400, "H": 750})
    assert size(g) == pytest.approx([2.4, 0.7, 0.75])
    apply(h, "undo")
    assert size(g) == pytest.approx([1.8, 0.7, 0.9])
    apply(h, "undo")
    assert "built.component" not in (g.ext or {})
    assert not scene.kept_components


def test_show_when_and_choices_follow_the_junction_grammar():
    t = bench()
    t["values"]["contents"][3]["when"] = "drawer != 'None' and W >= 1500"
    scene = Scene()
    h = History(scene)
    a = place(h, t, "1200")
    assert "Drawer left" not in names(a)
    live.component_set(h, [a.uid], {"W": 1600})
    assert "Drawer left" in names(a)


def wall_box(scene, length=4, thickness=.2, height=2.7):
    wall = Group(name="Wall")
    pts = [Vec3(x, y, z) for z in (0, height) for y in (0, thickness) for x in (0, length)]
    for face in ([0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]):
        wall.mesh.add_face([pts[i] for i in face])
    wall.ifc = {"class": "IfcWall"}
    scene.groups.append(wall)
    return wall


def test_the_generic_door_pack_hosts_follows_w_and_maps_its_hand_to_ifc(tmp_path):
    """The CC0 pack's door: placed in a wall, its opening follows W in the
    same step; its hand (a per-copy choice) is written as the occurrence's
    OperationType and its fire rating (a column) on the IfcDoorType, all by
    the pack's mapping data."""
    need("ifcopenshell")
    import ifcopenshell
    from formats.ifc import save_ifc
    from tests import addon_cases
    door = next(r for r in addon_cases.rows("doors-windows-generic") if r["name"] == "Door single leaf")
    scene = Scene()
    h = History(scene)
    wall = wall_box(scene)
    g = live.component_copy(scene, door, "900x2100")
    assert size(g) == pytest.approx([0.9, 0.1, 2.1])
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=[1.5, .05, 0],
          wall_host={"uid": wall.uid, "sill": 0, "offset": 0, "flipped": False})
    # The rectangle is in wall fractions (4 m long, 2.7 m high).
    left, _, right, top = wall.ifc["openings"][0]["wall_rect"]
    assert 4 * (right - left) == pytest.approx(.9) and 2.7 * top == pytest.approx(2.1)
    live.component_set(h, [g.uid], {"hand": "Right"}, "1000x2100", True)
    left, _, right, _ = wall.ifc["openings"][0]["wall_rect"]
    assert 4 * (right - left) == pytest.approx(1.0), "the opening follows the type in the same step"
    apply(h, "undo")
    left, _, right, _ = wall.ifc["openings"][0]["wall_rect"]
    assert 4 * (right - left) == pytest.approx(.9)
    apply(h, "redo")
    assert "Handle" in names(g)
    path = tmp_path / "door.ifc"
    report = save_ifc(scene, path)
    assert not report.problems, report.problems
    model = ifcopenshell.open(str(path))
    (occ,) = model.by_type("IfcDoor")
    assert occ.OperationType == "SINGLE_SWING_RIGHT"
    assert occ.OverallWidth == pytest.approx(1.0)
    ty = occ.IsTypedBy[0].RelatingType
    assert ty.is_a("IfcDoorType") and ty.Name == "Door single leaf 1000 × 2100"
    assert ty.OperationType == "SINGLE_SWING_LEFT", "the type keeps its listed (default) hand"
    props = {p.Name: p.NominalValue.wrappedValue for ps in ty.HasPropertySets for p in ps.HasProperties}
    assert props["FireRating"] == "EI60"


def test_a_copy_named_after_its_type_takes_the_new_types_name():
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1800")
    b = place(h, bench(), "1800", at=(3, 0, 0))
    assert a.name == "Workbench 1800"
    b.name = "WB-2"
    live.component_set(h, [a.uid, b.uid], None, "1200", True)
    assert (a.name, b.name) == ("Workbench 1200", "WB-2"), "a name given by hand is kept"
    apply(h, "undo")
    assert a.name == "Workbench 1800"


def test_stretch_planes_move_an_imported_definition_and_refuse_a_type_that_inverts_it():
    """Board D2: planes over a family's saved mesh (opt-in), proposed from
    its Width and Height; a type smaller than what lies beyond a plane is
    refused before saving."""
    from built_core import rfa_library_definitions as defs_of
    from tests.test_rfa_import import payload
    data = payload()
    data["types"] = data["types"][:1]
    data["geometries"]["g"]["parts"] = data["geometries"]["g"]["parts"][:1]
    data["types"][0]["components"][0]["transform"] = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
    definition = defs_of(data)[0]
    assert size(definition) == pytest.approx([1, 1, 0])
    planes = [{"param": "Width", "at": [500, 500, 0], "normal": [1, 0, 0], "saved": 1000, "side": "both"}]
    assert live.stretch_check(definition, planes, {"Width": 600}) == ""
    assert "smaller than the part beyond its plane" in live.stretch_check(definition, planes, {"Width": -20})
    assert live.stretch_definition(definition, planes, {"Width": 1400}) == 1
    assert size(definition) == pytest.approx([1.4, 1, 0])
