# SPDX-License-Identifier: GPL-3.0-or-later
"""Council review 2026-12-03, components and parameters (docs/audit/
council-1203.md, batch 1). Each test is one row, as the general concept the
row names: an edit changes only the data the person touched; Drive from
keeps a part's cuts and placement, or says why it cannot; a swap replaces
what the item gave and keeps what the person set. Every fixture is
synthetic test data."""
from copy import deepcopy

import pytest

from built_core import Matrix4, command_protocol as live
from built_core.history import History, MakeComponentOfCommand
from built_core.scene import Scene
from built_core.solids import solid_volume
from tests.test_hosted_role import box, rows_of
from tests.test_live_recipes import apply
from tests.test_parametric_components import bench, place, size, state
from tests.test_sketch_rows import member


def world_points(g, m=None):
    x = g.xform if g.xform is not None else Matrix4()
    m = x if m is None else m * x
    out = [m.map(v.position) for v in g.mesh.vertices]
    for c in g.children or []:
        if not c.hidden:
            out += world_points(c, m)
    return out


def span(g, axis):
    ps = world_points(g)
    return (min(getattr(p, axis)() for p in ps), max(getattr(p, axis)() for p in ps))


def volume(g, m=None):
    """The solid volume of a placement's tree (m³), every part's own."""
    total = solid_volume(g) if g.mesh.faces else 0
    for c in g.children or []:
        total += volume(c)
    return total


# ---- E3 · Save as type keeps exact values and metadata -------------------------------------------

def catalogue_bench():
    """The workbench whose catalogue-width column drives Width, with an
    order code that drives nothing (data for schedules)."""
    t = bench()
    t["types"] = {"v": 1, "label": "W", "columns": [
        {"key": "cw", "label": "Catalogue width", "kind": "length", "unit": "mm", "pick": 1, "drives": "W"},
        {"key": "D", "label": "Depth", "kind": "length", "unit": "mm"},
        {"key": "H", "label": "Height", "kind": "length", "unit": "mm"},
        {"key": "code", "label": "Order code", "kind": "text"}],
        "rows": [{"id": "1650", "values": {"cw": 1650, "D": 700, "H": 900, "code": "WB-1650"}}]}
    return t


def test_save_as_type_keeps_exact_values_and_metadata():
    scene = Scene()
    h = History(scene)
    g = place(h, catalogue_bench(), "1650")
    assert size(g)[0] == pytest.approx(1.65) and live.component_info(scene, [g.uid])["custom"] == 0
    live.component_set(h, [g.uid], {"W": 1800.0004})
    slats = sum(1 for c in g.children if c.name == "Shelf slat")
    depth = len(h.undo_stack)
    reply = live.component_save_type(h, g.uid)
    assert len(h.undo_stack) == depth + 1, "the new type and the copy on it: one step"
    t = live.component_template(scene, state(g)["preset"])
    new = t["types"]["rows"][-1]
    assert reply["id"] == new["id"] == "1800" and reply["name"] == "Workbench 1800", "a type label, never blank"
    assert new["values"]["cw"] == 1800.0004, "the exact value, by the column that drives Width"
    assert new["values"]["code"] == "WB-1650", "a data column is kept"
    assert "W" not in new["values"]
    # The copy is that type now: same geometry, nothing Custom.
    assert state(g)["type"] == "1800" and state(g)["values"] == {}
    assert size(g)[0] == pytest.approx(1.8, abs=1e-6)
    assert sum(1 for c in g.children if c.name == "Shelf slat") == slats
    info = live.component_info(scene, [g.uid])
    assert info["custom"] == 0 and info["shown"] == "1800"
    apply(h, "undo")
    assert state(g)["type"] == "1650" and state(g)["values"] == {"W": 1800.0004}


# ---- E5 · mixed values editable; E14 · limit messages --------------------------------------------

def test_one_value_for_copies_that_differ_and_limits_in_the_inputs_words():
    scene = Scene()
    h = History(scene)
    a = place(h, bench(), "1200")
    b = place(h, bench(), "1800", at=(0, 2, 0))
    info = live.component_info(scene, [a.uid, b.uid])
    width = next(v for v in info["type_values"] if v["key"] == "W")
    assert width["mixed"] and width["value"] == "1200 · 1800"
    depth = len(h.undo_stack)
    live.component_set(h, [a.uid, b.uid], {"W": 1500})
    assert len(h.undo_stack) == depth + 1
    assert size(a)[0] == pytest.approx(1.5) and size(b)[0] == pytest.approx(1.5)
    assert state(a)["type"] == "1200" and state(b)["type"] == "1800", "each keeps its own type"
    # Past the range: the message names the input, its bound and unit, and
    # which copies it holds.
    a.name, b.name = "Bench A", "Bench B"
    live.component_set(h, [a.uid], {"W": 3000})
    (one,) = live.component_info(scene, [a.uid])["failures"]
    assert one == "Width held at 2400 mm, its maximum (3000 mm asked)"
    (both,) = live.component_info(scene, [a.uid, b.uid])["failures"]
    assert both == "Width held at 2400 mm, its maximum (3000 mm asked) · 1 of 2 copies: Bench A"
    assert "W at its limit" not in both
    live.component_set(h, [a.uid, b.uid], {"W": 3000})
    assert live.component_info(scene, [a.uid, b.uid])["failures"] == ["Width held at 2400 mm, its maximum (3000 mm asked) · all 2 copies"]


# ---- E12 · copies counted by template; E13 · Use in Cut only where supported ---------------------

@pytest.fixture
def sheet(native_host, monkeypatch):
    from tests.test_library_sheet import Renderer
    monkeypatch.setattr(native_host.view, "renderer", Renderer())
    monkeypatch.setattr(native_host.view, "_ui_attached", True, raising=False)
    return native_host.window


def buttons(sh):
    from tests.test_library_sheet import detail
    return [v["label"] for b in detail(sh) if b["kind"] == "buttons" for v in b["buttons"]]


def test_copies_are_counted_by_their_template_and_use_in_cut_only_where_it_arms_cut(sheet):
    from built_render import wgpu_library as L
    from tests.test_library_sheet import act, frame, tiles

    win = sheet
    h = win.viewport.history
    place(h, bench(), "1800")
    place(h, bench(), "1200", at=(0, 2, 0))
    assert L.open_library(win, "components")
    act(win, "search", "Workbench")
    sh = frame(win)
    (row,) = [t for t in tiles(sh) if t["label"] == "Workbench"]
    assert row["right"] == "2", "two placed copies of its template"
    act(win, "search", "Workbench is:unused")
    assert "Workbench" not in [t["label"] for t in tiles(frame(win))]
    act(win, "search", "Workbench is:used")
    assert "Workbench" in [t["label"] for t in tiles(frame(win))]
    # A component's type table places; it does not arm Cut.
    act(win, "focus", row["id"])
    labels = buttons(frame(win))
    assert any(b.startswith("Place ") for b in labels) and "Use in Cut" not in labels
    # A profile series arms Cut as well as Sweep.
    assert L.open_library(win, "profiles")
    act(win, "search", "")
    sh = frame(win)
    series = [t for t in tiles(sh) if t["id"].startswith("type:")]
    assert series, "a bundled profile series with types"
    act(win, "focus", series[0]["id"])
    assert "Use in Cut" in buttons(frame(win))


# ---- E2 · a bulk edit patches one field per copy; E4 · every override counted and reachable -------

def imported(win, tmp_path, monkeypatch, data, catalog, planes):
    """An imported family (a synthetic decoder payload) with stretch planes
    saved with its Library item; returns a function placing one type."""
    import json
    import sys
    import time
    from pathlib import Path
    from types import SimpleNamespace
    from built_render import wgpu_library as L
    from tests.test_library_sheet import act, detail, frame, tiles

    monkeypatch.setenv("BUILT_SETTINGS_DIR", str(tmp_path / "prefs"))
    folder = tmp_path / "Set"
    folder.mkdir()
    (folder / "cabinet.rfa").touch()
    monkeypatch.setitem(sys.modules, "built_rfa", SimpleNamespace(read_family=lambda path: json.dumps(data)))
    if catalog:
        (folder / "cabinet.txt").write_text(catalog)
    L.import_collection(folder)
    deadline = time.monotonic() + 15
    paths = []
    while time.monotonic() < deadline and not paths:
        paths = list(tmp_path.glob("prefs/data/Built/collections/*/collection.json"))
        time.sleep(.025)
    manifest = json.loads(paths[0].read_text())
    stem = Path(manifest["items"][0]["file"]).stem
    manifest["stretch"] = {stem: {"master": 0, "planes": planes}}
    paths[0].write_text(json.dumps(manifest))
    assert L.open_library(win, "families")
    item = tiles(frame(win))[0]
    act(win, "focus", item["id"])
    types = next(b for b in detail(frame(win)) if b["kind"] == "types")["types"]
    armed = []
    monkeypatch.setattr(win, "_start_place", lambda g, align=False: armed.append(g))

    def put(name, x=0):
        act(win, "typeplace", next(r["id"] for r in types["rows"] if r["cells"][0] == name))
        g = armed[-1]
        live.place_group(win.viewport.history, g.uid, [[1, 0, 0], [0, 1, 0], [0, 0, 1]], [x, 0, 0], _pending=g)
        return g
    return put


def inspector(win, uids, data):
    """The inspector's Component data for these copies."""
    import json
    from types import SimpleNamespace
    from built_render import inspector_selection
    scene = win.viewport.scene
    scene.select([g for g in scene.groups if g.uid in uids])
    win.view.renderer = SimpleNamespace(ui_panel_set=lambda key, value: data.update({key: json.loads(value)}))
    win.view._panel_selection_sig = None
    inspector_selection(win.view, win)
    return data["selection"]["component"]


def act_inspector(win, verb, args):
    import json
    import built_render
    built_render.inspector_action(win, win.view, json.dumps([verb, args]))


def test_a_bulk_edit_changes_one_value_on_each_family_copy(sheet, tmp_path, monkeypatch):
    from tests.test_rfa_import import payload
    win = sheet
    put = imported(win, tmp_path, monkeypatch, payload(), ",Width##LENGTH##MILLIMETERS,Depth##LENGTH##MILLIMETERS\nWide,1600,600\n",
                   [{"param": "Width", "at": [1500, 0, 0], "normal": [1, 0, 0], "saved": 1000, "side": "far"},
                    {"param": "Depth", "at": [0, 3500, 0], "normal": [0, 1, 0], "saved": 600, "side": "far"}])
    a = put("Wide")
    before = set(id(g) for g in win.viewport.scene.groups)
    apply(win.viewport.history, "copy_placements", placements=[a.uid], delta=[3, 0, 0])
    (b,) = [g for g in win.viewport.scene.groups if id(g) not in before]
    act_inspector(win, "component.set", {"owners": [a.uid], "values": {"Depth": 650}})
    act_inspector(win, "component.set", {"owners": [b.uid], "values": {"Depth": 700}})
    assert a.ext["rfa_custom"] == {"Depth": 650} and b.ext["rfa_custom"] == {"Depth": 700}
    d = inspector(win, [a.uid, b.uid], {})
    depth_row = next(v for v in d["type_values"] if v["key"] == "Depth")
    assert depth_row["mixed"] and depth_row["value"] == "650 · 700", "each copy's own value, not the first's"
    assert d["custom"] == 2
    h = win.viewport.history
    depth = len(h.undo_stack)
    act_inspector(win, "component.set", {"owners": [a.uid, b.uid], "values": {"Width": 1800}})
    assert len(h.undo_stack) == depth + 1, "one step for the selection"
    assert a.ext["rfa_custom"] == {"Depth": 650, "Width": 1800}
    assert b.ext["rfa_custom"] == {"Depth": 700, "Width": 1800}, "b keeps its own Depth"
    assert a.mesh is not b.mesh, "different values: their own definitions"
    h.undo()
    assert a.ext["rfa_custom"] == {"Depth": 650} and b.ext["rfa_custom"] == {"Depth": 700}
    # Revert of both: each back to its type.
    act_inspector(win, "component.revert", {"owners": [a.uid, b.uid]})
    assert "rfa_custom" not in a.ext and "rfa_custom" not in b.ext


def test_every_override_of_a_family_copy_is_counted_and_reachable(sheet, tmp_path, monkeypatch):
    from tests.test_rfa_import import payload
    win = sheet
    data = payload()
    data["types"][0]["parameters"] = [{"name": f"Data {i}", "value": f"v{i}", "kind": "Text", "units": None} for i in range(8)] + [
        {"name": "Travel", "value": "300", "kind": "Length", "units": "mm"}]
    put = imported(win, tmp_path, monkeypatch, data, None,
                   [{"param": "Travel", "at": [2500, 0, 0], "normal": [1, 0, 0], "saved": 300, "side": "far"}])
    g = put("Standard")
    act_inspector(win, "component.set", {"owners": [g.uid], "values": {"Travel": 350}})
    assert g.ext["rfa_custom"] == {"Travel": 350}
    d = inspector(win, [g.uid], {})
    assert d["custom"] == 1, "the ninth field's edit is counted"
    travel = next(v for v in d["type_values"] if v["key"] == "Travel")
    assert travel["custom"] and travel["editable"] and not travel["more"], "listed first, with its Revert"
    assert len(d["type_values"]) == 9, "every value reachable"
    assert sum(1 for v in d["type_values"] if v["more"]) == 1, "the rest of the data folds away"


# ---- I3 · a swap replaces what the item gives, keeps what the person set -------------------------

def opening_item(uid, name, cls, symbol, pset, prop, hosts=("IfcWall",)):
    """A hosted box: class, plan symbol and one mapped property of its own."""
    return dict(
        uid=uid, name=name, pack="", primitive="component", rev=1, locks={},
        record={"class": cls, "predefined_type": cls.upper()[3:]},
        values=dict(
            roles={"host": {"optional": True, "class": list(hosts), "symbol": symbol, "sill": 0}} if hosts else {},
            params=[dict(key="W", name="Width", kind="length", unit="mm", expr=900),
                    dict(key="H", name="Height", kind="length", unit="mm", expr=1200),
                    dict(key="note", name="Note", kind="text", expr="x")],
            contents=[dict(key="body", name="Body", box={"size": ["W", 60, "H"], "at": [0, 0, 0]})],
            ifc={"map": [{"from": "note", "to": f"{pset}.{prop}"}]}))


def test_a_swap_replaces_what_the_item_gives_and_keeps_what_the_person_set():
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (6, .2, 2.7))
    other = box(scene, "Other wall", "IfcWall", (6, .2, 2.7), at=(0, 5, 0))
    window = opening_item("00000000000000d1", "Glazed", "IfcWindow", "sash", "Pset_WindowCommon", "Reference")
    door = opening_item("00000000000000d2", "Leaf", "IfcDoor", "swing", "Pset_DoorCommon", "Reference")
    # Its body is a frame wider than its leaf: what the cut follows.
    door["values"]["contents"][0]["box"]["size"] = ["W + 100", 60, "H + 50"]

    def put(item, host, x):
        g = live.component_copy(scene, item, None)
        apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
              offset=[x, host.mesh.vertices[0].position.y(), 0],
              wall_host={"uid": host.uid, "sill": 0, "offset": 0, "flipped": False})
        return g

    def detail_of(g):
        return next(j["detail"]["uid"] for j in rows_of(scene, "junction") if j["roles"]["hosted"]["placement"] == g.uid)

    # What a door gets by rule in a wall: placed on its own for reference.
    reference = put(door, other, 1)
    door_detail = detail_of(reference)
    g = put(window, wall, 1)
    window_detail = detail_of(g)
    g.name = "W-01"
    psets = dict(g.ifc["psets"])
    psets["Pset_Mine"] = {"Checked": True}
    g.ifc = dict(g.ifc, psets=psets)
    assert g.ifc["class"] == "IfcWindow" and g.ext["wall_host"]["symbol"] == "sash"
    full = solid_volume(other) + 0  # untouched
    depth = len(h.undo_stack)
    live.component_swap(h, [g.uid], door)
    assert len(h.undo_stack) == depth + 1
    assert g.ifc["class"] == "IfcDoor" and g.ifc["predefined_type"] == "DOOR"
    assert "Pset_WindowCommon" not in g.ifc["psets"] and g.ifc["psets"]["Pset_DoorCommon"]["Reference"] == "x"
    assert g.ifc["psets"]["Pset_Mine"] == {"Checked": True} and g.name == "W-01", "what the person set stays"
    assert g.ext["wall_host"]["symbol"] == "swing"
    assert detail_of(g) == door_detail
    (opening,) = wall.ifc["openings"]
    left, sill, right, top = opening["wall_rect"]
    # Width and Height carry by key (900 × 1200); the door's frame is its own.
    assert 6 * (right - left) == pytest.approx(1.0) and 2.7 * (top - sill) == pytest.approx(1.25), "the cut follows the door"
    assert solid_volume(other) == pytest.approx(full)
    apply(h, "undo")
    assert g.ifc["class"] == "IfcWindow" and g.ext["wall_host"]["symbol"] == "sash" and detail_of(g) == window_detail
    apply(h, "redo")
    # A class the person set themselves is theirs: a swap keeps it.
    g.ifc = dict(g.ifc, **{"class": "IfcShadingDevice"})
    live.component_swap(h, [g.uid], window)
    assert g.ifc["class"] == "IfcShadingDevice"
    # An item with no hosted role: the wall is mended, the link goes.
    before = solid_volume(wall)
    plain = opening_item("00000000000000d3", "Panel", "IfcFurniture", "", "Pset_Panel", "Reference", hosts=())
    live.component_swap(h, [g.uid], plain)
    assert "wall_host" not in g.ext and "host_role" not in g.ext
    assert not wall.ifc.get("openings") and solid_volume(wall) > before
    assert not any(j["roles"]["hosted"]["placement"] == g.uid for j in rows_of(scene, "junction"))


# ---- G1, G2, G8, G16 · Drive from keeps the part ----------------------------------------------

def make_component(h, groups, name):
    h.execute(MakeComponentOfCommand([], [], groups, name=name))
    return h.scene.groups[-1] if h.scene.groups[-1].name == name else next(g for g in h.scene.groups if g.name == name)


def part_of(scene, g, name=None):
    parts = live.component_parts(scene, g.uid)
    return parts[0] if name is None else next(p for p in parts if p["name"] == name)


def test_drive_from_keeps_a_parts_end_cut():
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member({"library": "basic/timber"}, ((0, 0, 0), (2, 0, 0)))])
    rail = scene.groups[0]
    apply(h, "live_set", row=dict(kind="cut", owner=rail.uid, uid="c070000000000a01", operation="trim",
                                  cutter={"plane": {"origin": [1, 0, 0], "normal": [1, 1, 0]}}))
    trimmed = span(rail, "x")
    g = make_component(h, [rail], "Rail")
    live.component_make_parametric(h, g.uid)
    before = volume(g)
    part = part_of(scene, g)
    assert part["refused"] is None
    # Rotation driven to its own value: nothing changes, the mitre stays.
    apply(h, "component_drive", placement=g.uid, part=part["key"], field="rotation", expr="0")
    assert volume(g) == pytest.approx(before, rel=1e-6)
    assert span(g, "x") == pytest.approx(trimmed, abs=1e-6)
    # A longer part keeps its mitre at its end.
    apply(h, "component_drive", placement=g.uid, part=part["key"], field="length", expr="2500")
    lo, hi = span(g, "x")
    assert hi - lo == pytest.approx(trimmed[1] - trimmed[0] + .5, abs=1e-6)


def test_drive_from_refuses_a_part_whose_cut_its_recipe_cannot_carry():
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member({"library": "basic/timber"}, ((0, 0, 0), (1, 0, 0)))])
    rail = scene.groups[0]
    frame = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, .5, 0, .0725, 1]
    apply(h, "live_set", row={"uid": "c070000000000a02", "kind": "cut", "owner": rail.uid,
                               "cutter": {"hole": {"d": 12, "depth": "through", "segments": 24, "frame": frame}}})
    g = make_component(h, [rail], "Drilled")
    live.component_make_parametric(h, g.uid)
    before, revision = volume(g), h.revision
    part = part_of(scene, g)
    assert part["refused"] == "Its hole is not part of its recipe"
    from built_core.protocol import commands
    with pytest.raises(ValueError, match="hole is not part of its recipe"):
        commands.run(h, "component_drive", placement=g.uid, part=part["key"], field="rotation", expr="0")
    assert h.revision == revision and volume(g) == pytest.approx(before)


def test_drive_from_keeps_a_nested_parts_path_and_placement():
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member({"library": "basic/timber"}, ((0, 0, 0), (1.5, 0, 0)))])
    cassette = make_component(h, [scene.groups[0]], "Cassette")
    apply(h, "move_placements", placements=[cassette.uid], delta=[0, 0, 1.25])
    rack = make_component(h, [cassette], "Rack")
    live.component_make_parametric(h, rack.uid)
    z = span(rack, "z")
    part = part_of(scene, rack)
    apply(h, "component_drive", placement=rack.uid, part=part["key"], field="rotation", expr="0")
    assert span(rack, "z") == pytest.approx(z, abs=1e-6), "the rail stays in its cassette, 1.25 m up"
    names = [c.name for c in rack.children[0].children]
    assert "Cassette" in names, "remade in its place in the assembly"
    apply(h, "component_drive", placement=rack.uid, part=part["key"], field="length", expr="W - 100")
    assert span(rack, "z") == pytest.approx(z, abs=1e-6)


def test_drive_from_offers_section_numbers_in_their_units_along_a_bent_path():
    scene = Scene()
    h = History(scene)
    profile = {"family": "rhs", "params": {"width": 60, "height": 40, "web": 4, "radius": 5}}
    apply(h, "create_sweeps", sweeps=[dict(profile=profile, path=dict(points=[[0, 0, 0], [1, 0, 0], [1, 1, 0]]))])
    g = make_component(h, [scene.groups[0]], "Guide")
    live.component_make_parametric(h, g.uid)
    part = part_of(scene, g)
    fields = {f["field"]: f for f in part["fields"]}
    assert "length" not in fields, "a bent part has no single length"
    assert {"rotation", "profile.params.width", "profile.params.radius"} <= set(fields)
    assert "profile.params.flange" not in fields, "a hollow section has no flange"
    assert fields["rotation"]["unit"] == "°" and fields["profile.params.radius"]["unit"] == "mm"
    assert fields["profile.params.radius"]["domain"]["min_ok"] is True
    # A zero fillet is valid; a zero width says what is wrong in its unit.
    apply(h, "component_drive", placement=g.uid, part=part["key"], field="profile.params.radius", expr="0")
    from built_core.protocol import commands
    with pytest.raises(ValueError, match="width 0 mm: must be more than 0 mm"):
        commands.run(h, "component_drive", placement=g.uid, part=part["key"], field="profile.params.width", expr="W - W")
    apply(h, "component_drive", placement=g.uid, part=part["key"], field="profile.params.width", expr="W / 10")
    (lo, hi) = span(g, "y")
    assert hi - lo > 1, "the whole bent path is kept"


def test_a_slope_is_a_percentage_that_may_be_zero():
    scene = Scene()
    h = History(scene)
    profile = {"family": "channel", "params": {"width": 80, "height": 160, "web": 7.5, "flange": 11.5, "slope": 8, "radius": 0}}
    apply(h, "create_sweeps", sweeps=[dict(profile=profile, path=dict(points=[[0, 0, 0], [1, 0, 0]]))])
    g = make_component(h, [scene.groups[0]], "Tapered guide")
    live.component_make_parametric(h, g.uid)
    part = part_of(scene, g)
    fields = {f["field"]: f for f in part["fields"]}
    assert fields["profile.params.slope"]["unit"] == "%" and fields["profile.params.slope"]["value"] == 8
    apply(h, "component_drive", placement=g.uid, part=part["key"], field="profile.params.slope", expr="0")
    fields = {f["field"]: f for f in part_of(scene, g)["fields"]}
    assert fields["profile.params.slope"]["value"] == 0
    from built_core.protocol import commands
    with pytest.raises(ValueError, match="slope 120%: must be less than 100%"):
        commands.run(h, "component_drive", placement=g.uid, part=part["key"], field="profile.params.slope", expr="120")


# ---- E16 (decided) · Replace component… opens the Swap preview for parametric copies -------------

def test_replace_component_on_a_parametric_copy_opens_the_swap_preview(sheet, monkeypatch):
    import built_render
    from tests.test_components_followups import table
    win = sheet
    h = win.viewport.history
    g = place(h, bench(), "1800")
    place(h, table(), "1600", at=(0, 3, 0))
    scene = win.viewport.scene
    scene.select([g])
    asked = []
    monkeypatch.setattr("built_render.chrome_forms.ask_choice", lambda *a, **k: asked.append(a))
    built_render.choose_replacement(win)
    assert not asked, "not the bare list of definitions"
    d = inspector(win, [g.uid], {})
    (choice,) = [c for c in d["swap"] if c["name"] == "Table"]
    assert "Width" in " ".join(choice["carry"]) and choice["lose"], "carried inputs and losses shown"
    assert d["swap_whole"] is True, "the whole-definition replace is its own choice"
    act_inspector(win, "component.swap_to", {"owners": [g.uid], "key": choice["key"]})
    assert state(g)["preset"] == table()["uid"] and size(g)[0] == pytest.approx(1.8), "Width carried"
    # The explicit other choice: the classic list of definitions.
    scene.select([g])
    built_render.choose_replacement(win)
    act_inspector(win, "component.replace_definition", {"owners": [g.uid]})
    assert asked, "replacing the whole definition asks which"


# ---- Owner report · the place preview draws the component, its box only past a measured budget ---

def grid(n):
    """n small boxes in a component: 12 edges each (synthetic)."""
    from built_core import Vec3
    from built_core.group import Group
    g = Group(name="Grid")
    g.component = True
    kids = []
    for i in range(n):
        c = Group(name=f"b{i}")
        x = i * .02
        pts = [Vec3(x + dx, dy, dz) for dz in (0, .01) for dy in (0, .01) for dx in (0, .01)]
        for f in ([0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]):
            c.mesh.add_face([pts[k] for k in f])
        kids.append(c)
    g.children = kids
    return g


def test_the_place_preview_draws_the_component_itself():
    import time
    import built_core
    from tools.place_group import PlaceGroupTool
    # A Library component: its own edges, not its box.
    g = live.component_copy(Scene(), bench(), "1800")
    tool = PlaceGroupTool(g, False, None)
    assert len(tool._segments) == 180 and not tool._preview_boxed
    # 3,600 edges (over the old 2,000 cap): still the component.
    tool = PlaceGroupTool(grid(300), False, None)
    assert len(tool._segments) == 3600 and not tool._preview_boxed
    t0 = time.perf_counter()
    for _ in range(10):
        tool._machine.preview()
    per_frame = (time.perf_counter() - t0) / 10
    assert per_frame < .004, f"{per_frame * 1000:.2f} ms a redraw"
    # Past the measured budget (24,000 edges): its box, and the tool says so.
    big = PlaceGroupTool(grid(2100), False, None)
    assert len(big._segments) == 12 and big._preview_boxed
    assert built_core.placement_template(grid(2100), False, None)[1] == big._segments
