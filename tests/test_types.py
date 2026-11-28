"""Types: key/value type tables on Library items (docs/general-base.md,
Types). One Library item per series with its sizes as types; a placed
member keeps item + type id; swaps of one or many members are one History
step; edits read Custom; Save as type keeps additions beside pack rows;
CSV import names every bad row; older per-size members map to their type."""
import json

import pytest

from tests import addon_cases
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from built_core import command_protocol as cp
from built_render import wgpu_library as L
import built_render
from tests.test_library_destinations import Renderer, win  # noqa: F401


def _items(win):
    return L.type_items(win)


def _item(win, name, pack=None):
    return next(i for i in _items(win) if i["name"] == name and (pack is None or i["category"] == pack))


def _browse(**kw):
    st = {"sort": "name", "facet": "all", "group": "none", "filter": "", "scope": "s:all", "fold": [], "recent": [], "cursor": None}
    st.update(kw)
    return json.dumps(st)


def _owners(win):
    return {r["owner"] for r in cp.live_rows(win.viewport.scene) if r["kind"] == "sweep"}


def _member(win, item, type_id, x=0.0, points=None, attachment=None):
    """One member drawn with a type: the spec the Sweep tool makes."""
    table = item["types"]
    row = next(r for r in table["rows"] if r["id"] == type_id)
    drives = {c["key"]: c["drives"] for c in table["columns"] if c.get("drives")}
    base = dict(item["type_item"]["values"]["profile"])
    params = dict(base.get("params", {}))
    params.update({drives[k]: v for k, v in row["values"].items() if k in drives})
    spec = {"path": {"points": points or [[x, 0, 0], [x, 0, 2.6]]}, "type_item": dict(item["type_item"], types=item["types"]),
            "profile": {"library": type_id, "family": base["family"], "params": params,
                        "type": {"item": item["type_item"]["uid"], "id": type_id, "item_name": item["name"],
                                 "label": row["values"].get("size", ""), "values": row["values"], "drives": drives}}}
    if attachment:
        spec["attachment"] = attachment
    before = _owners(win)
    cp.create_sweeps(win.viewport.history, [spec])
    win.viewport.notify_scene_changed()
    (owner,) = _owners(win) - before
    return owner


def _last_owner(win, before):
    (owner,) = _owners(win) - before
    return owner


def _profile(win, owner):
    return cp.live_sweep(win.viewport.scene, owner)["profile"]


def test_one_item_per_series_with_its_sizes_as_types(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    addon_cases.install(win, "steel-profiles-aisc", tmp_path)
    items = [i for i in _items(win) if i["source"] == "mine"]
    by_pack = {}
    for i in items:
        by_pack.setdefault(i["category"], []).append(i)
    assert len(by_pack["Steel profiles · EN"]) == 29
    assert len(by_pack["Steel profiles · AISC"]) == 14
    assert sum(len(i["types"]["rows"]) for i in by_pack["Steel profiles · EN"]) == 1554
    hea = _item(win, "HEA")
    assert hea["group"] == "I and H" and len(hea["types"]["rows"]) == 24
    assert hea["sub"].startswith("24 types · h ") and hea["sub"].endswith("provisional")
    # The sizes are no longer presets (Presets keeps real presets).
    presets = L.PresetsProvider().items(L.Ctx(win, win.view))
    assert not [p for p in presets if p.get("preset", {}).get("profile_item")]
    assert any(p["name"] == "Steel column" for p in presets)
    # W has two pick keys and is named W12 × 26.
    w = _item(win, "W")
    picks = [c for c in w["types"]["columns"] if c.get("pick")]
    assert [c["key"] for c in picks] == ["depth", "weight"]


def test_search_lands_on_the_type_through_spaces_case_and_aliases(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    addon_cases.install(win, "steel-profiles-aisc", tmp_path)
    items = _items(win)
    text = json.dumps(items)
    for query, item in [("hea200", "HEA"), ("HEA 200", "HEA"), ("HE 200 A", "HEA"), ("ipbl200", "HEA"), ("W8X18", "W"), ("w12x26", "W")]:
        keys = built_render.library_filtered(text, _browse(filter=query))
        names = [next(i["name"] for i in items if i["key"] == k) for k in keys]
        groups = built_render.library_groups(text, _browse(filter=query))
        ranked = [next(i["name"] for i in items if i["key"] == k) for g in groups for k in g[2]]
        assert item in names, (query, names)
        assert ranked[0] == item, (query, ranked[:5])


def test_the_detail_lists_the_types_with_filters_and_places_the_highlighted_one(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    items = _items(win)
    hea = _item(win, "HEA")
    sheet = json.loads(built_render.library_sheet(json.dumps({
        "type": "profiles", "items": items, "st": json.loads(_browse(filter="hea200", cursor=hea["key"])),
        "current": None, "model_uses": {}, "unnamed": 0, "usage_pending": False})))
    kinds = [b["kind"] for b in sheet["detail"]]
    assert "types" in kinds
    types = next(b for b in sheet["detail"] if b["kind"] == "types")["types"]
    selected = [r for r in types["rows"] if r.get("selected")]
    assert [r["id"] for r in selected] == ["en/he200a"]
    assert types["filters"][0]["chips"], "range chips from the table's own values"
    assert any(b["kind"] == "buttons" and b["buttons"][0]["label"] == "Place HEA 200" for b in sheet["detail"])
    # Placing arms Sweep with the type: the chip names item and type.
    machine = win._tools["sweep"]._machine
    win._activate_tool("sweep")
    assert machine.set("type", {"item": dict(hea["type_item"], types=hea["types"]), "id": "en/he200a"})
    assert win._tools["sweep"]._state("chip").startswith("HEA 200 · ")
    # ↑↓ steps to the neighbouring size.
    assert machine.set("type_step", 1)
    assert win._tools["sweep"]._state("chip").startswith("HEA 220 · ")
    assert machine.set("type_step", -2)
    assert win._tools["sweep"]._state("chip").startswith("HEA 180 · ")


def test_a_swap_of_many_members_is_one_step_and_custom_edits_revert(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    hea = _item(win, "HEA")
    a = _member(win, hea, "en/he200a", 0.0)
    b = _member(win, hea, "en/he240a", 1.0)
    history = win.viewport.history
    payload = lambda verb, v: built_render.inspector_action(win, win.view, json.dumps([f"types.{verb}", v]))
    payload("swap", {"owners": [a, b], "item": hea["key"], "id": "en/he260a", "keep": False})
    for o in (a, b):
        p = _profile(win, o)
        assert p["type"]["id"] == "en/he260a" and p["params"]["height"] == 250
    history.undo()
    assert _profile(win, a)["type"]["id"] == "en/he200a" and _profile(win, b)["type"]["id"] == "en/he240a"
    # tf edited: Custom; keep the edit on a swap or not; revert.
    payload("edit", {"owners": [a], "param": "flange", "value": 12.0})
    p = _profile(win, a)
    assert p["params"]["flange"] == 12.0 and p["type"]["id"] == "en/he200a"
    payload("swap", {"owners": [a], "item": hea["key"], "id": "en/he220a", "keep": True})
    p = _profile(win, a)
    assert p["type"]["id"] == "en/he220a" and p["params"]["flange"] == 12.0 and p["params"]["height"] == 210
    payload("revert", {"owners": [a]})
    assert _profile(win, a)["params"]["flange"] == 11.0
    # The model carries the item it uses, so the file opens anywhere.
    assert any(r.get("profile_item") and r["uid"] == hea["type_item"]["uid"] for r, src in cp.preset_catalog(win.viewport.scene) if src == "model")


def test_save_as_type_keeps_the_addition_beside_the_read_only_pack_rows(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    hea = _item(win, "HEA")
    a = _member(win, hea, "en/he200a")
    payload = lambda verb, v: built_render.inspector_action(win, win.view, json.dumps([f"types.{verb}", v]))
    payload("edit", {"owners": [a], "param": "flange", "value": 12.0})
    payload("save", {"owners": [a], "item": hea["key"], "key": "200 tf12", "aliases": "HEA 200 heavy", "dest": "mine", "use": "this"})
    hea = _item(win, "HEA")
    added = [r for r in hea["types"]["rows"] if r.get("origin")]
    assert len(added) == 1 and added[0]["origin"] == "mine" and added[0]["values"]["tf"] == 12.0
    assert len(hea["types"]["rows"]) == 25
    p = _profile(win, a)
    assert p["type"]["id"] == added[0]["id"] and p["params"]["flange"] == 12.0
    # The pack's own rows are untouched; the same key again is refused.
    with pytest.raises(ValueError, match="already exists"):
        L.save_type(win, hea["key"], "mine", {"values": {"size": "200 tf12"}})


def test_csv_import_names_every_bad_row_and_keeps_the_good_ones(win, tmp_path):
    item = {"uid": "a1b2c3d4e5f60718", "name": "Glulam beam", "pack": "", "primitive": "sweep", "profile_item": True,
            "rev": 1, "record": {"class": "IfcBeam"}, "locks": {},
            "values": {"profile": {"library": "basic/rectangle", "family": "rectangle", "params": {"width": 90, "height": 180}}},
            "types": {"v": 1, "label": "b × h", "columns": [
                {"key": "b", "kind": "length", "unit": "mm", "pick": 1, "drives": "width"},
                {"key": "h", "kind": "length", "unit": "mm", "pick": 2, "drives": "height"},
                {"key": "grade", "label": "Grade", "kind": "choice", "choices": ["GL24h", "GL28h", "GL32h"]}],
                "rows": [{"id": "90x180", "values": {"b": 90, "h": 180, "grade": "GL24h"}}]}}
    L.save_item(win, "presets", "mine", "Glulam beam", json.dumps(item), id=item["uid"])
    key = f"type:mine:{item['uid']}"
    csv = tmp_path / "glulam.csv"
    csv.write_text("b##length##mm,h##length##mm,grade,supplier\n90,225,GL24h,Acme\n115,36O,GL24h,\n115,315,GL30x,\n90,225,GL28h,\n140,360,GL28h,\n")
    words = L.type_import_csv(win, key, str(csv))
    assert "5 rows · 2 ready · 3 to fix" in words
    # Every problem waits in the editor's error bar (board D4).
    problems = " · ".join(win.view._ui_lib["types"]["problems"][key])
    assert "“36O” is not a length" in problems and "“GL30x” is not a Grade (GL24h, GL28h, GL32h)" in problems
    assert "90 × 225 already exists (row 1)" in problems
    # Each change in the editor is undoable, one at a time.
    stack = win.view._ui_lib["types"]["undo"][key]
    assert len(stack) == 1
    glulam = next(i for i in _items(win) if i["key"] == key)
    assert len(glulam["types"]["rows"]) == 3
    assert any(c["key"] == "supplier" for c in glulam["types"]["columns"]), "unknown columns are offered, never dropped"
    bad = tmp_path / "bad.csv"
    bad.write_text("b,h\nx,y\n")
    with pytest.raises(ValueError, match="0 ready"):
        L.type_import_csv(win, key, str(bad))
    # A pack table is read-only.
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    with pytest.raises(ValueError, match="read-only"):
        L.type_import_csv(win, _item(win, "HEA")["key"], str(csv))


def test_a_member_drawn_with_an_older_size_row_maps_to_its_item_and_type(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    hea = _item(win, "HEA")
    # An older member: the per-size profile, no type.
    spec = {"profile": {"library": "en/he200a", "family": "i", "params": {"height": 190.0, "width": 200.0, "web": 6.5, "flange": 10.0, "radius": 18.0},
                        "catalogue": {"name": "HE 200 A"}}, "path": {"points": [[0, 0, 0], [0, 0, 2.6]]}}
    before = _owners(win)
    cp.create_sweeps(win.viewport.history, [spec])
    owner = _last_owner(win, before)
    payload = lambda verb, v: built_render.inspector_action(win, win.view, json.dumps([f"types.{verb}", v]))
    payload("swap", {"owners": [owner], "item": hea["key"], "id": "en/he240a", "keep": False})
    p = _profile(win, owner)
    assert p["type"]["item"] == hea["type_item"]["uid"] and p["type"]["id"] == "en/he240a" and p["params"]["height"] == 230


@pytest.mark.parametrize("name,first,second,param,value", [
    ("Door leaf", "830x2040", "930x2040", "width", 930),
    ("Rectangular section", "45x195", "63x200", "height", 200),
])
def test_generic_examples_swap_like_steel(win, name, first, second, param, value):
    """Types are not a steel feature: the bundled door leaf (W × H) and
    rectangular section (b × h) place and swap through the same calls."""
    item = next(i for i in _items(win) if i["name"] == name and i["source"] == "bundled")
    owner = _member(win, item, first)
    built_render.inspector_action(win, win.view, json.dumps(["types.swap", {"owners": [owner], "item": item["key"], "id": second, "keep": False}]))
    p = _profile(win, owner)
    assert p["type"]["id"] == second and p["params"][param] == value
    # Data columns travel with the member (a door's fire rating).
    if name == "Door leaf":
        assert p["type"]["values"]["fire"] == "FD30"


def _act(win, verb, value):
    built_render.inspector_action(win, win.view, json.dumps([f"types.{verb}", value]))


def test_a_door_leaf_cuts_its_opening_and_a_wider_type_re_cuts_it(win):
    scene, history = win.viewport.scene, win.viewport.history
    cp.create_sweeps(history, [dict(profile=dict(library="basic/wall", params=dict(width=200, height=3000)),
                                    attachment="bottom_left", path=dict(points=[[0, 0, 0], [6, 0, 0]]))])
    wall = scene.groups[-1]
    door = next(i for i in _items(win) if i["name"] == "Door leaf" and i["source"] == "bundled")
    leaf = _member(win, door, "830x2040", points=[[1, 0, 0], [1, 0.04, 0]], attachment="bottom_left")
    _act(win, "host", {"owners": [leaf]})
    opening, = wall.ifc["openings"]
    x0, z0, x1, z1 = opening["wall_rect"]
    assert abs((x1 - x0) * 6 - 0.83) < 1e-6 and abs((z1 - z0) * 3 - 2.04) < 1e-6
    hosted = [r for r in cp.live_rows(scene) if r["kind"] == "junction" and r.get("meeting") == "hosted"]
    assert hosted, "the door opening detail sizes its frame and lintel"
    _act(win, "swap", {"owners": [leaf], "item": door["key"], "id": "930x2040", "keep": False})
    opening, = wall.ifc["openings"]
    x0, z0, x1, z1 = opening["wall_rect"]
    assert abs((x1 - x0) * 6 - 0.93) < 1e-6
    history.undo()
    opening, = wall.ifc["openings"]
    assert abs((opening["wall_rect"][2] - opening["wall_rect"][0]) * 6 - 0.83) < 1e-6


def test_custom_mass_follows_the_edited_section_and_the_preview_names_the_change(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    hea = _item(win, "HEA")
    a = _member(win, hea, "en/he200a")
    _act(win, "edit", {"owners": [a], "param": "flange", "value": 12.0})
    summary = built_render.wgpu_library.type_selection(win.viewport.scene, [win.viewport.scene.groups_by_uid()[a]])
    mass = next(v for v in summary["values"] if v["key"] == "mass")
    assert float(mass["value"]) > 42.3 and mass["edited"]
    _act(win, "preview", {"owners": [a], "item": hea["key"], "id": "en/he240a"})
    p = win.viewport.scene._type_preview
    assert p["tag"].startswith("HEA 240") and "kg" in p["tag"] and len(p["lines"]) > 8
    _act(win, "preview", {"owners": [a], "item": hea["key"], "id": None})
    assert win.viewport.scene._type_preview is None


def test_right_click_lists_neighbouring_types_and_swaps(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    hea = _item(win, "HEA")
    a = _member(win, hea, "en/he200a")
    g = win.viewport.scene.groups_by_uid()[a]
    menu = built_render.context_menu_build(win, None, [g])
    texts = [r.text() for r in menu.rows]
    assert any(t.startswith("HEA: 160 | 180 | 200 | 220 | 240 | More") for t in texts), texts
    assert "Select same type" in texts and "Select same item" in texts
    built_render.context_menu_run(win, None, menu.kind, "types.swap.en/he240a", [g])
    assert _profile(win, a)["type"]["id"] == "en/he240a"


def test_a_rule_ticks_types_by_id(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    found = L.type_items(win)
    detail = {"uid": "c0de000000000001", "name": "Knee", "pack": "", "primitive": "junction", "rev": 1, "record": {}, "locks": {},
              "values": {"meeting": "end_face", "roles": {"main": {"name": "Column"}, "joining": {"name": "Rafter"}},
                         "rule": {"roles": {"main": {"profile": [{"family": "i"}], "types": ["en/he200a"]}}}}}
    roles = built_render.wgpu_library.type_rule_roles(win, json.dumps(detail))
    main, = roles
    assert main["ticked"] == ["en/he200a"] and any(i["name"].startswith("HEA") for i in main["items"])
    assert found


def test_a_swap_re_sizes_the_end_plate_and_flags_a_junction_outside_its_detail(win, tmp_path):
    from tests.junction_starter_cases import HE, IPE, sweeps
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    addon_cases.install(win, "steel-connections-en", tmp_path)
    ctx = L.Ctx(win, win.view)
    scene, history = win.viewport.scene, win.viewport.history
    plate = next(r for r in L.PresetsProvider().items(ctx) if r["name"] == "End plate, 4 bolts")
    column, rafter = sweeps(history, (HE, [[0, 0, 0], [0, 0, 3]]), (IPE, [[0, 0, 2], [0, 2, 2]]))
    scene.select([scene.groups_by_uid()[u] for u in (column, rafter)])
    L.PresetsProvider().run(ctx, "apply", plate)
    junction = lambda: next(r for r in cp.live_rows(scene) if r["kind"] == "junction" and not r.get("parent"))
    before = junction()["params"]
    ipe = _item(win, "IPE")
    _act(win, "swap", {"owners": [rafter], "item": ipe["key"], "id": "en/ipe300", "keep": False})
    after = junction()
    assert after["state"] == "ok" and after["params"]["plate_h"] > before["plate_h"]
    _act(win, "swap", {"owners": [rafter], "item": ipe["key"], "id": "en/ipe450", "keep": False})
    outside = junction()
    assert outside["state"] == "outside" and outside["params"]["plate_h"] == after["params"]["plate_h"]
    history.undo()
    assert junction()["state"] == "ok"
