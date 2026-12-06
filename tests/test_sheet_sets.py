# SPDX-License-Identifier: GPL-3.0-or-later
"""Sheet sets: set recipes, Generate and Update (P6 slice G1,
docs/documentation.md §1.3, §1.6, §8).

A set recipe (Library kind `recipes`) makes pages per storey, façade,
section plane or schedule; the model keeps it as a sheet set with what it
made and what it leaves out. Generate is one step; Update runs it again:
a new storey adds a page, a page deleted by hand stays left out, a
generated dimension a person moved keeps its offset, hand work stays. The
views' template rules (overall and opening dimensions, tags) run on the
pages and anchor to model points; a hand annotation whose model point is
erased is lost: marked on the paper, listed in Problems and in the
Handover check, never deleted.

The building is synthetic: two storeys of box walls with the openings
add-on's door and windows hosted in them.
"""
import json
from types import SimpleNamespace

import pytest

import built_core as core
from built_core import command_protocol as protocol
from built_core.composition import AddItemCommand, EditItemCommand, TextoItem
from built_core.history import History, RemoveSheetCommand, SheetCommand
from built_core.scene import Scene
from tests.test_hosted_role import box
from tests.test_plan_symbols import DOOR, WINDOW, hosted, row

PLAN = {"format": "built.view_template", "v": 2, "kind": "plan", "scale": 100.0, "cut": {"height": 1.2},
        "drawing": "vectorial", "dimensions": ["overall", "openings"],
        "tags": [{"classes": ["IfcDoor", "IfcWindow"], "field": "type.name"}], "rev": 1}
ELEVATION = {"format": "built.view_template", "v": 2, "kind": "elevation", "scale": 100.0,
             "drawing": "vectorial", "dimensions": ["overall"], "rev": 1}
RECIPE = {"format": "built.set_recipe", "v": 1, "name": "Permit set", "paper": "A3", "landscape": True,
          "rules": [{"key": "plans", "name": "Plans", "for_each": {"kind": "storey"}, "template": "plan",
                     "number": "A-1{nn}", "title": "{storey} plan"},
                    {"key": "elev", "name": "Elevations", "for_each": {"kind": "facade"}, "template": "elev",
                     "per_sheet": 2, "number": "A-2{nn}"}]}


def entry(kind, id, name, data):
    return {"format": "built.library", "v": 1, "kind": kind, "id": id, "rev": 1, "name": name,
            "description": "", "tags": [], "saved": 0, "data": data}


def building():
    """Two storeys of four box walls (ground 0–3 m, level 1 3–6 m), a free
    column in the ground floor, a door and a window in the ground's south
    wall, a window upstairs."""
    scene = Scene()
    h = History(scene)
    walls = {}
    for level, z in (("L0", 0.0), ("L1", 3.0)):
        walls["S", level] = box(scene, f"South {level}", "IfcWall", (8, .2, 3), (0, 0, z))
        walls["N", level] = box(scene, f"North {level}", "IfcWall", (8, .2, 3), (0, 5.8, z))
        walls["W", level] = box(scene, f"West {level}", "IfcWall", (.2, 5.6, 3), (0, .2, z))
        walls["E", level] = box(scene, f"East {level}", "IfcWall", (.2, 5.6, 3), (7.8, .2, z))
    # A column standing free in the ground floor's room.
    walls["C", "L0"] = box(scene, "Column", "IfcColumn", (.4, .4, 3), (3.8, 2.8, 0))
    scene.plugin_data["bim_registry"] = {"storeys": {"L0": {"name": "Ground", "elevation": 0.0},
                                                     "L1": {"name": "Level 1", "elevation": 3.0}}}
    door = hosted(h, scene, walls["S", "L0"], row(DOOR), "900x2100", 1.0)
    window = hosted(h, scene, walls["S", "L0"], row(WINDOW), "1200x1200", 4.0, .9)
    upstairs = hosted(h, scene, walls["S", "L1"], row(WINDOW), "1200x1200", 2.0, 3.9)
    return SimpleNamespace(scene=scene, h=h, walls=walls, door=door, window=window, upstairs=upstairs)


def run(h, command, **args):
    reply = protocol.run(h, command, **args)
    assert reply["ok"], reply
    return reply


def generate(b, recipe=None):
    return run(b.h, "sheet_set_generate", recipe=entry("recipes", "permit", "Permit set", recipe or RECIPE),
               entries=[entry("scenes", "plan", "Plan 1:100", PLAN), entry("scenes", "elev", "Elevation 1:100", ELEVATION)])


def sheet(b, number):
    return next(c for c in b.scene.compositions if c.number == number)


def numbers(b):
    return [(c.number, c.name) for c in b.scene.compositions]


# ---- Generate ------------------------------------------------------------------------
def test_generate_makes_the_recipes_pages_in_one_undo_step():
    b = building()
    reply = generate(b)
    assert reply["made"] == 4 and reply["notes"] == []
    assert numbers(b) == [("A-101", "Ground plan"), ("A-102", "Level 1 plan"),
                          ("A-201", "North façade · East façade"), ("A-202", "South façade · West façade")]
    key = reply["set"]
    ground = sheet(b, "A-101")
    assert (ground.set, ground.made_by["rule"], ground.made_by["object"]) == (key, "plans", "storey:L0")
    assert (ground.paper, ground.landscape, ground.cajetin is not None) == ("A3", True, True)
    # Its view follows the plan template and shows its storey.
    [frame] = ground.frames
    assert (frame.template, frame.target, frame.gen) == ("plan", {"kind": "storey", "key": "L0"},
                                                         {"rule": "plans", "source": "storey:L0"})
    assert frame.scale_n == 100.0 and frame.show_title
    # Two façades to a page, each its own view; the record names both.
    assert [f.target["key"] for f in sheet(b, "A-201").frames] == ["N", "E"]
    assert core.sheet_made_by_words(b.scene, sheet(b, "A-201")) == ("Permit set", "Elevations · North façade · East façade")
    # The model keeps the recipe, its templates, and what the set made.
    state = b.scene.plugin_data["built.sheet_sets"][key]
    assert state["name"] == "Permit set" and state["recipe"]["rules"][0]["key"] == "plans"
    assert sorted(map(tuple, state["made"])) == [("elev", "facade:N"), ("elev", "facade:S"),
                                                 ("plans", "storey:L0"), ("plans", "storey:L1")]
    assert set(b.scene.plugin_data["library"]["scenes"]) == {"plan", "elev"}
    # One step: undo takes the pages, the set and the templates back together.
    b.h.undo()
    assert b.scene.compositions == [] and "built.sheet_sets" not in b.scene.plugin_data
    assert "scenes" not in b.scene.plugin_data.get("library", {})
    b.h.redo()
    assert len(b.scene.compositions) == 4


def test_the_templates_rules_dimension_and_tag_the_views_on_model_points():
    b = building()
    generate(b)
    ground = sheet(b, "A-101")
    dims = {c.gen["source"]: c for c in ground.cotas}
    assert set(dims) == {"dim:overall:x", "dim:overall:y", f"dim:opening:{b.door.uid}", f"dim:opening:{b.window.uid}"}
    x = dims["dim:overall:x"]
    # 8 m at 1:100 is 80 mm on the paper, between two corners of the walls.
    assert (x.axis, round(x.dx_mm, 6), x.scale_n) == ("h", 80.0, 100.0)
    assert (x.a_world[0], x.b_world[0]) == (0.0, 8.0)
    assert x.anchor_uid == ground.frames[0].uid and x.hold_a is not None and x.hold_b is not None
    # The door's width, from jamb to jamb.
    d = dims[f"dim:opening:{b.door.uid}"]
    assert abs(abs(d.b_world[0] - d.a_world[0]) - 0.9) < 1e-6
    tags = {t.gen["source"]: t.text for t in ground.etiquetas}
    assert tags == {f"tag:0:{b.door.uid}": b.door.name, f"tag:0:{b.window.uid}": b.window.name}
    # Upstairs: its own window only (the cut at 4.2 m crosses it, not the ground's).
    upstairs = sheet(b, "A-102")
    assert {t.gen["source"] for t in upstairs.etiquetas} == {f"tag:0:{b.upstairs.uid}"}
    # Elevations: overall width and height, each in its own view.
    assert sorted(c.gen["source"] for c in sheet(b, "A-201").cotas) == ["dim:overall:x", "dim:overall:x",
                                                                         "dim:overall:y", "dim:overall:y"]


# ---- Update --------------------------------------------------------------------------
def test_a_rerun_changes_nothing_and_a_new_storey_adds_a_page():
    b = building()
    key = generate(b)["set"]
    again = run(b.h, "sheet_set_update", set=key)
    assert (again["made"], again["updated"], again["left_out"]) == (0, [], [])
    registry = json.loads(json.dumps(b.scene.plugin_data["bim_registry"]))
    registry["storeys"]["L2"] = {"name": "Roof", "elevation": 6.0}
    b.scene.plugin_data["bim_registry"] = registry
    reply = run(b.h, "sheet_set_update", set=key)
    assert reply["made"] == 1
    assert numbers(b)[-1] == ("A-103", "Roof plan")
    assert sheet(b, "A-103").made_by["object"] == "storey:L2"
    # Level 1's band now stops at the roof: its page is brought up to date.
    assert reply["updated"] == ["A-102"]


def test_a_page_deleted_by_hand_stays_left_out():
    b = building()
    key = generate(b)["set"]
    b.h.execute(RemoveSheetCommand(sheet(b, "A-102")))
    reply = run(b.h, "sheet_set_update", set=key)
    assert reply["left_out"] == [("plans", "storey:L1")] and reply["made"] == 0
    assert reply["left_out_words"] == ["Plans · Level 1"]
    assert "A-102" not in [n for n, _ in numbers(b)]
    assert b.scene.plugin_data["built.sheet_sets"][key]["left_out"] == [["plans", "storey:L1"]]
    # And on every run after.
    again = run(b.h, "sheet_set_update", set=key)
    assert (again["made"], again["left_out"]) == (0, [])
    assert "A-102" not in [n for n, _ in numbers(b)]


def test_the_register_knows_what_update_would_change_without_changing_anything():
    """The register's banner (P6 U1): a new storey asks for a page, a page
    deleted by hand is about to be left out; reading it changes nothing."""
    b = building()
    key = generate(b)["set"]
    assert list(core.sheet_set_pending(b.scene)) == []
    registry = json.loads(json.dumps(b.scene.plugin_data["bim_registry"]))
    registry["storeys"]["L2"] = {"name": "Roof", "elevation": 6.0}
    b.scene.plugin_data["bim_registry"] = registry
    b.h.execute(RemoveSheetCommand(sheet(b, "A-202")))
    before = json.dumps(b.scene.plugin_data["built.sheet_sets"], sort_keys=True)
    [pending] = core.sheet_set_pending(b.scene)
    assert (pending["key"], pending["name"]) == (key, "Permit set")
    assert pending["new"] == ["Roof"] and pending["gone"] == ["South façade"]
    assert json.dumps(b.scene.plugin_data["built.sheet_sets"], sort_keys=True) == before
    assert len(b.scene.compositions) == 3
    run(b.h, "sheet_set_update", set=key)
    assert list(core.sheet_set_pending(b.scene)) == []
    # The record's Made by, in parts.
    assert core.sheet_made_by_parts(b.scene, sheet(b, "A-201")) == (
        "Permit set", "Elevations", "facade", ["North façade", "East façade"])
    assert core.sheet_made_by_parts(b.scene, sheet(b, "A-101"))[2:] == ("storey", ["Ground"])


def test_a_moved_generated_dimension_keeps_its_offset_and_hand_work_stays():
    b = building()
    key = generate(b)["set"]
    ground = sheet(b, "A-101")
    x = next(c for c in ground.cotas if c.gen["source"] == "dim:overall:x")
    original = x
    b.h.execute(SheetCommand(EditItemCommand(x, {"sep_mm": x.sep_mm + 6.0})))
    moved = x.sep_mm
    note = TextoItem(x_mm=30, y_mm=30, w_mm=60, text="Hand note")
    b.h.execute(SheetCommand(AddItemCommand(ground, note)))
    frame = ground.frames[0]
    b.h.execute(SheetCommand(EditItemCommand(frame, {"x_mm": frame.x_mm + 10})))
    # The east walls move 1 m east: the overall width grows.
    run(b.h, "move_placements", placements=[b.walls["E", "L0"].uid, b.walls["E", "L1"].uid], delta=[1.0, 0, 0])
    reply = run(b.h, "sheet_set_update", set=key)
    assert "A-101" in reply["updated"]
    x = next(c for c in ground.cotas if c.gen["source"] == "dim:overall:x")
    assert x is original, "the same item, made again in place"
    assert round(x.dx_mm, 6) == 90.0, "made again from the model"
    assert x.sep_mm == moved, "the offset a person gave it stays"
    assert note in list(ground.texts) and note.text == "Hand note"
    assert len(ground.frames) == 1 and ground.frames[0] is frame


def test_an_issued_page_waits_for_its_next_revision():
    b = building()
    key = generate(b)["set"]
    ground = sheet(b, "A-101")
    revs = [{"rev": "P01", "issue": "I1", "date": "2026-12-06", "purpose": "", "drawn": "x"}]
    b.h.execute(SheetCommand(EditItemCommand(ground, {"revisions": revs})))
    run(b.h, "move_placements", placements=[b.walls["E", "L0"].uid], delta=[1.0, 0, 0])
    before = [(c.gen["source"], c.dx_mm) for c in ground.cotas]
    reply = run(b.h, "sheet_set_update", set=key)
    assert reply["waiting"] == ["A-101"]
    assert [(c.gen["source"], c.dx_mm) for c in ground.cotas] == before


# ---- Lost annotations ----------------------------------------------------------------
def hand_dimension(b, page):
    """A hand dimension on the ground plan between two corners only the
    west wall has, bound to them as the Dimension tool binds it."""
    from built_render import sheet_frames
    frame = page.frames[0]
    item = core.sheet_new_cota(page, (150.0, 100.0), (150.0, 150.0), -5.0, "v", b.scene)
    item.anchor_uid = frame.uid
    item.a_world = [0.2, 0.2, 0.0]
    item.b_world = [0.2, 5.8, 0.0]
    b.h.execute(SheetCommand(AddItemCommand(page, item)))
    assert sheet_frames.capture_hold(b.scene, item, "a_world") and sheet_frames.capture_hold(b.scene, item, "b_world")
    return item


def readiness(scene):
    from tests.test_tree_links import _View, _Win
    from views import wgpu_ui
    win, view = _Win(scene), _View()
    win._on_zoom_selection = lambda: None
    view._ui_lens = 2
    wgpu_ui._tree(view, win)
    return json.loads(view.renderer.calls["ui_panel_set"][1])


def test_an_erased_anchor_point_gives_a_lost_item_on_the_paper_in_problems_and_handover(tmp_path):
    b = building()
    generate(b)
    ground = sheet(b, "A-101")
    item = hand_dimension(b, ground)
    assert core.sheet_lost_count(ground, b.scene) == 0 and list(core.sheet_lost_annotations(b.scene)) == []
    assert "annotation_lost/" not in readiness(b.scene)["checks"].get("*", {})
    run(b.h, "delete_placements", placements=[b.walls["W", "L0"].uid])
    # Never deleted: it stays where it was, and says so.
    assert item in list(ground.cotas) and (item.x_mm, item.y_mm) == (150.0, 100.0)
    assert core.sheet_lost_count(ground, b.scene) == 1
    [lost] = core.sheet_lost_annotations(b.scene)
    assert (lost["number"], lost["kind"], sorted(lost["ends"])) == ("A-101", "Dimension", ["a", "b"])
    assert core.sheet_lost_marks(b.scene, ground) == [(150.0, 100.0), (150.0, 150.0)]
    check = readiness(b.scene)["checks"]["*"]["annotation_lost/"]
    assert check[0] == "Annotation point lost" and check[1][0]["name"] == "A-101 · Dimension"
    # An update makes its own items again and leaves the hand one alone.
    run(b.h, "sheet_set_update", set=ground.set)
    assert item in list(ground.cotas) and core.sheet_lost_count(ground, b.scene) == 1
    # Undo the erase: found again.
    b.h.undo()
    b.h.undo()
    assert core.sheet_lost_count(ground, b.scene) == 0
    b.h.redo()
    b.h.redo()
    assert core.sheet_lost_count(ground, b.scene) == 1
    # The file keeps it lost.
    from built_core.formats.igz import load_into, save_scene
    path = tmp_path / "lost.igz"
    save_scene(b.scene, path)
    back = Scene()
    load_into(back, path)
    page = next(c for c in back.compositions if c.number == "A-101")
    assert core.sheet_lost_count(page, back) == 1


def settle(view, rounds=800):
    import time
    from built_render import sheet_frames
    for _ in range(rounds):
        if not sheet_frames._redraw_tick(view):
            return
        time.sleep(0.005)


def test_an_end_on_a_section_corner_is_lost_when_the_view_no_longer_draws_anything_there():
    """The Dimension tool binds a plan's cut corners: points of the view's
    drawing, not model vertices. Such an end is lost when the view's
    current drawing has nothing near where it was."""
    from built_core.camera import OrbitCamera
    from built_render import sheet_frames
    b = building()
    generate(b)
    ground = sheet(b, "A-101")
    frame = ground.frames[0]
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=b.scene, camera=OrbitCamera(), history=b.h),
                           window=lambda: None)
    settle(view)
    # The column's corners at the cut height (1.2 m): no vertex there.
    item = core.sheet_new_cota(ground, (200.0, 100.0), (204.0, 100.0), 5.0, "h", b.scene)
    item.anchor_uid = frame.uid
    item.a_world = [3.8, 2.8, 1.2]
    item.b_world = [4.2, 2.8, 1.2]
    b.h.execute(SheetCommand(AddItemCommand(ground, item)))
    assert not sheet_frames.capture_hold(b.scene, item, "a_world"), "no vertex stands at a cut corner"
    memo, holds = {}, {}
    sheet_frames.follow_anchors(view.source_viewport, ground, memo, holds)
    assert core.sheet_lost_count(ground, b.scene) == 0
    run(b.h, "delete_placements", placements=[b.walls["C", "L0"].uid])
    settle(view)
    sheet_frames.follow_anchors(view.source_viewport, ground, memo, holds)
    assert core.sheet_lost_count(ground, b.scene) == 1
    assert sorted(dict(core.sheet_lost_annotations(b.scene)[0])["ends"]) == ["a", "b"]
    b.h.undo()
    settle(view)
    sheet_frames.follow_anchors(view.source_viewport, ground, memo, holds)
    assert core.sheet_lost_count(ground, b.scene) == 0


# ---- Recipes ---------------------------------------------------------------------------
def test_a_bad_recipe_is_refused_and_the_plain_one_needs_no_library():
    b = building()
    bad = dict(RECIPE, rules=[{"key": "x", "for_each": {"kind": "room"}}])
    reply = protocol.run(b.h, "sheet_set_generate", recipe=bad)
    assert not reply["ok"] and "room" in reply["rejected"]
    assert core.set_recipe_check(json.dumps(bad)) is not None
    plain = json.loads(core.set_recipe_plain())
    assert core.set_recipe_check(json.dumps(plain)) is None
    reply = run(b.h, "sheet_set_generate", recipe=plain)
    # Two storeys, four façades two to a page, no section plane yet.
    assert [n for n, _ in numbers(b)] == ["A-101", "A-102", "A-201", "A-202"]
    # Its views follow plain templates of their kind, kept in the model once.
    assert {f.template for c in b.scene.compositions for f in c.frames} == {"set-plan", "set-elevation"}
    words = core.sheet_made_by_words(b.scene, sheet(b, "A-101"))
    assert words == ("Drawing set", "Plans · Ground")
    assert [s["name"] for s in core.sheet_sets(b.scene)] == ["Drawing set"]


def test_a_section_rule_follows_tagged_planes_and_schedules_fill_on_numbered_sheets():
    from built_core import Vec3
    from built_core.section import SectionPlane
    b = building()
    b.scene.section_planes = [SectionPlane(Vec3(4, 3, 0), Vec3(1, 0, 0), name="A")]
    schedule = {"format": "built.schedule", "v": 1, "name": "Openings", "lists": "class == 'IfcDoor' or class == 'IfcWindow'",
                "columns": [{"key": "name", "title": "Name", "field": "copy.name"}]}
    recipe = {"format": "built.set_recipe", "v": 1, "name": "Sections",
              "rules": [{"key": "sect", "for_each": {"kind": "plane"}, "number": "A-3{nn}"},
                        {"key": "sched", "for_each": {"kind": "schedule", "items": ["openings"]}, "number": "A-6{nn}"}]}
    reply = run(b.h, "sheet_set_generate", recipe=recipe, entries=[entry("schedules", "openings", "Openings", schedule)])
    assert numbers(b) == [("A-301", "Section A"), ("A-601", "Openings")]
    assert sheet(b, "A-301").frames[0].target == {"kind": "plane", "key": b.scene.section_planes[0].uid}
    [part] = sheet(b, "A-601").schedules
    assert part.schedule == "openings" and reply["made"] == 2


def test_generated_pages_draw_and_print():
    from built_core.camera import OrbitCamera
    from built_render import sheet_frames
    import time
    b = building()
    generate(b)
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=b.scene, camera=OrbitCamera(), history=b.h),
                           window=lambda: None)
    for _ in range(800):
        if not sheet_frames._redraw_tick(view):
            break
        time.sleep(0.005)
    ground = sheet(b, "A-101")
    contents, _, _, errors = sheet_frames.frame_contents(view, [ground])
    assert errors == []
    assert len(contents[ground.frames[0]._doc_key]["segs"]) > 20, "the plan draws its walls"
