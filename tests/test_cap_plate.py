# SPDX-License-Identifier: GPL-3.0-or-later
"""The EN cap plate (addons/steel-connections-en): a beam seated on column
tops. The meeting is found however the beam was drawn (seated on the tops or
through them, either way); the detail is the one suggested there, sizes its
plate from the column type and its bolts from the beam type, follows a swap
of either, switches its stiffeners on per use, and is counted in the bolt,
plate and weld schedules and exported as an IFC assembly."""
from collections import Counter

import pytest

from built_core import command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests import addon_cases
from tests.test_live_recipes import apply
from tests.test_sketch_rows import member
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from tests.test_library_destinations import win  # noqa: F401
from tests.dev_deps import need

CAP = "e3c1a5d07b2f4c96"
ROWS = addon_cases.rows("steel-connections-en")
DETAILS = {r["uid"]: r for r in ROWS}


def frame(beam_z=2.5, reverse=False, beam="en/ipe200", column="en/he200a", overhang=0.1):
    """Two columns 2.5 m apart and a beam over their tops, as the garage
    beat draws them; the EN connections installed in the model."""
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=ROWS)
    he, ipe = addon_cases.profile(column), addon_cases.profile(beam)
    path = [[-overhang, 0, beam_z], [2.5 + overhang, 0, beam_z]]
    if reverse:
        path.reverse()
    apply(h, "create_sweeps", sweeps=[member(he, [[0, 0, 0], [0, 0, 2.4]]), member(he, [[2.5, 0, 0], [2.5, 0, 2.4]]),
                                      member(ipe, path)])
    return scene, h


def matches(scene, uid=CAP):
    return [s for s in live.junction_suggest(scene, uid)["suggestions"] if s["fit"] == "match"]


def apply_all(scene, h):
    found = matches(scene)
    assert len(found) == 2
    reply = apply(h, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found])
    rows = live.live_rows(scene)
    assert all(r["state"] == "ok" for r in rows), [(r.get("key"), r["kind"], r["state"], r.get("reason")) for r in rows if r["state"] != "ok"]
    return reply, rows


def caps(rows):
    return [r for r in rows if r["kind"] == "junction" and (r.get("detail") or {}).get("uid") == CAP]


@pytest.mark.parametrize("beam_z", [2.5, 2.4], ids=["seated", "through the tops"])
@pytest.mark.parametrize("reverse", [False, True], ids=["drawn left to right", "drawn right to left"])
def test_a_beam_on_column_tops_is_suggested_the_cap_plate_and_no_other_detail(beam_z, reverse):
    scene, _ = frame(beam_z, reverse)
    seated = [m for m in live.meetings(scene) if m["kind"] == "end_face"]
    assert len(seated) == 2
    assert all(m["roles"]["main"]["face"] == "flange_outer" for m in seated)
    assert len(matches(scene)) == 2
    # No other steel detail, and no architecture one (Wall corner…), fits it;
    # End plate and Fin plate are near misses (their joining member is a
    # beam). Generic details without a rule (Butt with screws) fit any end.
    for p, _ in live.preset_catalog(scene):
        if p["primitive"] == "junction" and p["uid"] != CAP and p["values"].get("meeting") != "parts" \
                and p["pack"] != "Generic":
            assert not matches(scene, p["uid"]), p["name"]


def test_applied_to_all_it_trims_the_columns_and_drills_plate_and_flange():
    scene, h = frame()
    _, rows = apply_all(scene, h)
    assert len(caps(rows)) == 2
    cap = caps(rows)[0]
    params = cap["params"]
    # HEA 200 (190 × 200): a 15 mm plate, 30 mm edges; IPE 200: M16 at 56 mm.
    assert (params["plate_t"], params["bolt_d"], params["edge"], params["gauge"]) == (15, 16, 30, 56)
    # Bolts inside the column (between its flanges); the plate 15 mm proud.
    assert (params["pitch"], params["plate_l"], params["plate_w"]) == (110, 230, 230)
    assert params["stiffeners"] == 0
    keys = Counter(r.get("key") for r in rows if r.get("junction") == cap["uid"])
    assert keys["end_cut"] == 1 and keys["plate"] == 1 and not keys["stiffener_1"]
    groups = scene.groups_by_uid()
    columns = [g for g in groups.values() if (g.ifc or {}).get("class") == "IfcColumn"]
    for c in columns:
        top = max(c.xform.map(v.position).z() for v in c.mesh.vertices)
        # The seated beam's underside is at 2.4: the column stops a plate below.
        assert top == pytest.approx(2.4 - 0.015, abs=1e-6)
    bolts = [g for g in groups.values() if (g.ifc or {}).get("class") == "IfcMechanicalFastener"]
    assert len(bolts) == 8 and {g.ifc.get("d") for g in bolts} == {16}
    holes = Counter(r["owner"] for r in rows if r["kind"] == "cut" and "hole" in (r.get("cutter") or {}))
    beam = next(g.uid for g in groups.values() if (g.ifc or {}).get("class") == "IfcBeam")
    assert sum(holes.values()) >= 4 and beam in holes


def test_a_type_swap_resizes_and_stiffeners_switch_on_for_one_use(tmp_path):
    scene, h = frame()
    _, rows = apply_all(scene, h)
    beam = next(r for r in rows if r["kind"] == "sweep" and r["profile"].get("library", "").startswith("en/ipe"))
    columns = [r for r in rows if r["kind"] == "sweep" and r["profile"].get("library", "").startswith("en/he")]
    # A deeper beam takes M20; a bigger column a bigger, thicker plate.
    bigger = dict(beam, profile=addon_cases.profile("en/ipe300"))
    apply(h, "live_set", row=bigger)
    for c in columns:
        apply(h, "live_set", row=dict(c, profile=addon_cases.profile("en/he300a")))
    rows = live.live_rows(scene)
    assert all(r["state"] == "ok" for r in rows), [(r.get("key"), r["state"], r.get("reason")) for r in rows if r["state"] != "ok"]
    p = caps(rows)[0]["params"]
    assert (p["bolt_d"], p["plate_t"], p["plate_w"], p["gauge"], p["pitch"]) == (20, 20, 330, 80, 192)
    # Stiffeners on this use only: two plates in the beam web, then off again.
    one = caps(rows)[0]
    apply(h, "junction_set", row=dict(one, overrides={**one.get("overrides", {}), "stiffeners": 1}))
    rows = live.live_rows(scene)
    owned = Counter(r.get("key") for r in rows if r.get("junction") == one["uid"])
    assert owned["stiffener_1"] == owned["stiffener_2"] == 1
    other = caps(rows)[1]
    assert not any(r.get("key", "").startswith("stiffener") for r in rows if r.get("junction") == other["uid"])
    path = tmp_path / "cap.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    assert sorted(r["uid"] for r in live.live_rows(back)) == sorted(r["uid"] for r in rows)
    one = next(r for r in caps(rows) if r["uid"] == one["uid"])
    apply(h, "junction_set", row=dict(one, overrides={k: v for k, v in one["overrides"].items() if k != "stiffeners"}))
    assert not any(r.get("key", "").startswith("stiffener") for r in live.live_rows(scene))


def test_schedules_and_ifc_assemblies_count_it(tmp_path):
    from core.bim import junction_schedules
    scene, h = frame()
    apply_all(scene, h)
    tables = junction_schedules(scene)
    # The welds are drawn as their paths: linework, not leaky solids, so
    # Deliveries does not list them under Solid geometry problems.
    from built_core import solid_problem_targets
    assert solid_problem_targets(scene)[0] == []
    assert {r[0]: r[1] for r in tables["fasteners"][1:]} == {16: 8}
    plates = {r[-1]: r[4] for r in tables["plates"][1:]}
    assert plates.get("Cap plate, 4 bolts") == 2, tables["plates"]
    assert len(tables["welds"]) > 1
    assert sum(r[-1] for r in tables["holes"][1:]) == 16
    ifc = need("ifcopenshell")
    from formats.ifc import save_ifc
    path = tmp_path / "cap.ifc"
    assert not save_ifc(scene, path).problems
    model = ifc.open(str(path))
    assemblies = model.by_type("IfcElementAssembly")
    caps_ifc = [a for a in assemblies if a.IsTypedBy and a.IsTypedBy[0].RelatingType.Name == "Cap plate, 4 bolts"]
    assert len(caps_ifc) == 2
    parts = caps_ifc[0].IsDecomposedBy[0].RelatedObjects
    assert Counter(e.is_a() for e in parts) == {"IfcMechanicalFastener": 4, "IfcPlate": 1, "IfcFastener": 1}
    assert len(model.by_type("IfcVoidingFeature")) == 16


def test_in_the_app_a_type_swap_and_the_stiffener_switch_go_through_the_record(win, tmp_path):
    """As a person does it: packs imported, members drawn with their types,
    the detail applied to both meetings, then Types › swap on the beam and
    the record's End stiffeners switch on one use."""
    import json
    import built_render
    from tests.test_types import _act, _item, _member
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    addon_cases.install(win, "steel-connections-en", tmp_path)
    scene, history = win.viewport.scene, win.viewport.history
    hea, ipe = _item(win, "HEA"), _item(win, "IPE")
    _member(win, hea, "en/he200a", 0.0, [[0, 0, 0], [0, 0, 2.4]])
    _member(win, hea, "en/he200a", 0.0, [[2.5, 0, 0], [2.5, 0, 2.4]])
    beam = _member(win, ipe, "en/ipe200", 0.0, [[-.1, 0, 2.5], [2.6, 0, 2.5]])
    found = matches(scene, DETAILS[CAP])
    assert len(found) == 2
    # What the Junction tool sends for a Library detail: it and what it uses.
    defs = live.junction_definitions(DETAILS[CAP], ROWS)
    apply(history, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found], definitions=defs)
    _act(win, "swap", {"owners": [beam], "item": ipe["key"], "id": "en/ipe270", "keep": False})
    rows = live.live_rows(scene)
    assert all(r["state"] == "ok" for r in rows), [(r.get("key"), r["state"], r.get("reason")) for r in rows if r["state"] != "ok"]
    assert {c["params"]["bolt_d"] for c in caps(rows)} == {20}
    one = caps(rows)[0]
    record = live.junction_record(scene, one["uid"])
    switch = next(p for p in record["params"] if p["key"] == "stiffeners")
    assert switch["switch"] is True and switch["value"] == 0
    built_render.inspector_action(win, win.view, json.dumps(["junction.param", {"uid": one["uid"], "key": "stiffeners", "value": 1.0, "scope": "one"}]))
    owned = Counter(r.get("key") for r in live.live_rows(scene) if r.get("junction") == one["uid"])
    assert owned["stiffener_1"] == owned["stiffener_2"] == 1
    history.undo()
    assert not any(r.get("key", "").startswith("stiffener") for r in live.live_rows(scene))


@pytest.mark.parametrize("off", [0.0, 0.021, -0.03])
def test_a_beam_off_the_column_line_keeps_the_bolts_on_its_web_line_and_drills_one_flange(off):
    """A beam drawn from a snapped point a little off the column's axis: the
    plate and bolts follow the beam's centre line, so every hole goes through
    the plate and the bottom flange only (never the top flange)."""
    scene, h = Scene(), None
    h = History(scene)
    apply(h, "preset_update", rows=ROWS)
    he, ipe = addon_cases.profile("en/he200a"), addon_cases.profile("en/ipe200")
    apply(h, "create_sweeps", sweeps=[member(he, [[0, 0, 0], [0, 0, 2.4]]), member(he, [[0, 5, 0], [0, 5, 2.4]]),
                                      member(ipe, [[off, -0.085, 2.5], [off, 5.105, 2.5]])])
    apply_all(scene, h)
    beam = next(g for g in scene.groups_by_uid().values() if (g.ifc or {}).get("class") == "IfcBeam")
    zs = {round(beam.xform.map(v.position).z(), 4) for v in beam.mesh.vertices
          if abs(beam.xform.map(v.position).x() - off) < 0.045 and abs(beam.xform.map(v.position).y()) < 0.08}
    assert zs <= {2.4, 2.4085}, zs
    plate = next(g for g in scene.groups_by_uid().values() if (g.ifc or {}).get("class") == "IfcPlate")
    xs = [plate.xform.map(v.position).x() for v in plate.mesh.vertices]
    assert (min(xs) + max(xs)) / 2 == pytest.approx(off, abs=1e-6)


@pytest.mark.window_size(1600, 900)
def test_a_preset_typed_in_the_sizes_list_goes_on_to_the_presets(tmp_path):
    """Sweep with an IPE armed: L lists IPE sizes; "chequer" is none of them,
    so the list offers Other item…, and Enter there opens the presets with
    "chequer" already typed: Enter picks the Chequer plate."""
    from scripts.play_beat import compile_take, play
    from tests.test_demo_beats import _binary, _states
    binary = _binary()
    beat = compile_take([("deck", """size 1600 900
addon steel-profiles-en steel-connections-en
click 94 146
key l
type ipe2
pause 300
key enter
pause 300
key l
type chequer
pause 300
key enter
pause 400
key enter
pause 300
step state
""")])
    result = play(beat, background=True, shots=None, quit_at_end=True, binary=binary, timeout=240)
    assert result.returncode == 0, result.stderr[-2000:]
    state = _states(result.stdout)[-1]
    assert state["sweep_chip"].startswith("Chequer plate"), state["sweep_chip"]


def test_a_beam_stopped_at_the_column_axis_is_a_near_miss_that_says_why():
    """Seated on the tops and drawn top centre to top centre, the beam ends
    over the column's axis: half the bolts would find no steel. The meeting
    is a near miss on the detail's cover (the beam runs 0 mm past it), and
    the words say which term and by how much; nothing offers to change the
    beam (docs/audit/modelling.md, junctions without assumed layouts)."""
    scene, _ = frame(beam_z=2.5, overhang=0.0)
    found = live.junction_suggest(scene, CAP)["suggestions"]
    assert [s["fit"] for s in found] == ["near", "near"]
    assert {(s["near"]["criterion"], s["near"]["role"], s["near"]["value"]) for s in found} == {("cover", "main", 0.0)}
    assert all(s["near"]["words"] == "the beam runs 0 mm past the meeting; the detail needs 70 mm" for s in found), found[0]["near"]
    # Running on over the far face (100 mm past the axis) covers the bolts.
    scene, _ = frame(beam_z=2.5, overhang=0.1)
    assert len(matches(scene)) == 2


def test_a_beam_drawn_through_the_column_top_points_meets_them_end_to_end():
    """Its axis drawn through the columns' top points, centre to centre, the
    beam's ends and the columns' tops are together: an end-to-end meeting,
    as for any two members drawn so, whatever their orientation. The Cap
    plate (an end on a face) is not offered there."""
    scene, _ = frame(beam_z=2.4, overhang=0.0)
    assert {m["kind"] for m in live.meetings(scene)} == {"end_end"}
    assert not live.junction_suggest(scene, CAP)["suggestions"]


def test_a_beam_framing_into_a_column_side_is_offered_the_end_plate_not_the_cap_plate():
    """Item 2 of the brief: the EN pack already covers a beam into a column's
    flange (End plate, 4 bolts) or side (Fin plate); the cap plate is only
    for a beam on the column's top."""
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=ROWS)
    he, ipe = addon_cases.profile("en/he200a"), addon_cases.profile("en/ipe200")
    apply(h, "create_sweeps", sweeps=[member(he, [[0, 0, 0], [0, 0, 3]]), member(ipe, [[0, 0.095, 2.2], [0, 3, 2.2]])])
    fits = {p["name"] for p in ROWS if p["primitive"] == "junction" and p["values"].get("meeting") != "parts"
            and matches(scene, p)}
    assert {"End plate, 4 bolts", "Fin plate"} <= fits and "Cap plate, 4 bolts" not in fits


def test_a_beam_drawn_to_points_on_the_column_tops_is_found_and_told_it_stops_short():
    """A first try: the beam clicked on each column's top face, a little
    inside the axes (2.848 m between columns 3 m apart). The meetings are
    found and are near misses on cover, so the Junction tool says why."""
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=ROWS)
    he, ipe = addon_cases.profile("en/he200a"), addon_cases.profile("en/ipe200")
    apply(h, "create_sweeps", sweeps=[member(he, [[0, 0, 0], [0, 0, 2.4]]), member(he, [[0, 3, 0], [0, 3, 2.4]]),
                                      member(ipe, [[0, 0.076, 2.5], [0, 2.924, 2.5]])])
    found = live.junction_suggest(scene, CAP)["suggestions"]
    assert [(s["fit"], s["near"]["criterion"]) for s in found] == [("near", "cover")] * 2


def test_a_beam_well_off_the_column_line_is_a_near_miss_on_offset():
    """A beam start snapped to a flange tip sits 100 mm off the column's
    line: the meeting is still its underside, and the detail says how far
    off it is (offset, 30 mm allowed: a snapped fillet point is fine)."""
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=ROWS)
    he, ipe = addon_cases.profile("en/he200a"), addon_cases.profile("en/ipe200")
    apply(h, "create_sweeps", sweeps=[member(he, [[0, 0, 0], [0, 0, 2.4]]), member(he, [[0, 5, 0], [0, 5, 2.4]]),
                                      member(ipe, [[0.1, -0.095, 2.5], [0.1, 5.095, 2.5]])])
    found = live.junction_suggest(scene, CAP)["suggestions"]
    assert [(s["fit"], s["near"]["criterion"], s["near"]["value"]) for s in found] == [("near", "offset", 100.0)] * 2
    assert all(m["roles"]["main"]["face"] == "flange_outer" for m in live.meetings(scene))


def test_stiffeners_switch_by_a_show_when_condition_and_bare_switches_migrate(tmp_path):
    """Junction contents use the components' Show when (a condition in the
    expression grammar) instead of the bare on/off form. A model saved with
    `"when": "stiffeners"` opens the same and is saved as `stiffeners != 0`;
    a condition beyond on/off (`stiffeners >= 2`) switches its items."""
    from copy import deepcopy
    from tests.test_live_recipes import rewrite
    cap = DETAILS[CAP]
    assert {c.get("when") for c in cap["values"]["contents"]} - {None} == {"stiffeners != 0"}
    scene, h = frame()
    _, rows = apply_all(scene, h)
    one = caps(rows)[0]
    apply(h, "junction_set", row=dict(one, overrides={**one.get("overrides", {}), "stiffeners": 1}))
    path = tmp_path / "cap.built"
    igz.save_scene(scene, path)

    def bare(document):
        for p in document["ext"]["built.presets"]["rows"]:
            for c in p["values"].get("contents", []):
                if c.get("when") == "stiffeners != 0":
                    c["when"] = "stiffeners"
    old = tmp_path / "old.built"
    rewrite(path, old, bare)
    back = Scene()
    igz.load_into(back, old)
    stiffeners = lambda s: sorted(r["key"] for r in live.live_rows(s) if r.get("key", "").startswith("stiffener"))
    assert stiffeners(back) == ["stiffener_1", "stiffener_2"], "the old switch reads the same"
    saved = {}
    again = tmp_path / "again.built"
    igz.save_scene(back, again)
    rewrite(again, tmp_path / "copy.built", lambda d: saved.update(d["ext"]["built.presets"]))
    whens = {c.get("when") for p in saved["rows"] for c in p["values"].get("contents", [])} - {None}
    assert "stiffeners" not in whens and "stiffeners != 0" in whens, whens
    # A condition, not a switch: two stiffeners need a value of 2 or more.
    rows = deepcopy(ROWS)
    for c in next(r for r in rows if r["uid"] == CAP)["values"]["contents"]:
        if c.get("when"):
            c["when"] = "stiffeners >= 2"
    scene, h = frame()
    apply(h, "preset_update", rows=rows)
    _, rows = apply_all(scene, h)
    one = caps(rows)[0]
    apply(h, "junction_set", row=dict(one, overrides={**one.get("overrides", {}), "stiffeners": 1}))
    assert stiffeners(scene) == []
    one = caps(live.live_rows(scene))[0]
    apply(h, "junction_set", row=dict(one, overrides={**one.get("overrides", {}), "stiffeners": 2}))
    assert stiffeners(scene) == ["stiffener_1", "stiffener_2"]
