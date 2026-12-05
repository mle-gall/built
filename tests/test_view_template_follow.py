# SPDX-License-Identifier: GPL-3.0-or-later
"""View template v2 and Follow (P6 slice S2, docs/documentation.md §1.2, §1.5).

A view template (Library kind `scenes`) carries a sheet view's kind, scale,
plan cut, drawing, pens and plan symbols; a sheet view follows one the
model keeps and shows a target (storey, façade, section plane). A value
set on the view by hand wins until it follows again; a template edit is one
step that restates every following view, and only those redraw; an issued
sheet keeps its paper until its next revision. Façades are the model box's
four sides, each replaced by an elevation plane placed on it (owner Q2);
plan symbols default to Fine at 1:50 and larger, Coarse below (owner Q6).

Models are synthetic boxes; files go to tmp_path.
"""
import json
import time
from types import SimpleNamespace

import numpy as np
import pytest

import built_core as core
from built_core import command_protocol as protocol

PLAN = {"format": "built.view_template", "v": 2, "kind": "plan", "scale": 100.0,
        "cut": {"height": 1.0}, "drawing": "vectorial", "plan_symbols": "by_scale",
        "pens": {"pen_cut_mm": 0.5}, "camera": {"perspective": False},
        "section": {"active": None, "planes_shown": False, "cuts_shown": True}, "rev": 1}
ELEVATION = {"format": "built.view_template", "v": 2, "kind": "elevation", "scale": 100.0,
             "drawing": "vectorial", "camera": {"perspective": False}, "rev": 1}


def entry(id, name, data):
    return {"format": "built.library", "v": 1, "kind": "scenes", "id": id, "rev": 1,
            "name": name, "description": "", "tags": [], "saved": 0, "data": data}


def model(templates=None):
    """Two boxes on two storeys' worth of height, the model's view
    templates, and a sheet with two plan views (one to follow, one plain)."""
    from built_core.camera import OrbitCamera
    from built_core.composition import Composicion, MarcoVista
    from built_core.group import Group
    from built_core.history import History
    from built_core.scene import Scene
    from scripts.sheets_fixture import _box
    scene = Scene()
    low, north = Group(name="Low"), Group(name="North")
    _box(low.mesh, 0, 0, 0, 4, 3, 2.5)
    _box(north.mesh, 0, 6, 0, 4, 8, 5.5)
    scene.groups.extend([low, north])
    scene.plugin_data["bim_registry"] = {"storeys": {"L0": {"name": "Ground", "elevation": 0.0},
                                                     "L1": {"name": "Level 1", "elevation": 3.0}}}
    scene.plugin_data["library"] = {"scenes": templates if templates is not None else {
        "plan": entry("plan", "Plan 1:100", PLAN), "elev": entry("elev", "Elevation 1:100", ELEVATION)}}
    sheet = Composicion(name="Plans")
    follower = MarcoVista(view_key="std:top", w_mm=150, h_mm=120, scale_n=200, style="vectorial", x_mm=20, y_mm=20)
    plain = MarcoVista(view_key="std:top", cam_target=(2., 4., 0.), w_mm=150, h_mm=120, scale_n=100,
                       style="vectorial", x_mm=200, y_mm=20)
    sheet.frames.extend([follower, plain])
    scene.compositions.append(sheet)
    history = History(scene)
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=scene, camera=OrbitCamera(), history=history),
                           window=lambda: None)
    return SimpleNamespace(scene=scene, history=history, view=view, sheet=sheet, follower=follower,
                           plain=plain, low=low, north=north)


def run(m, command, **args):
    reply = protocol.run(m.history, command, **args)
    assert reply["ok"], reply
    return reply


def settle(view, rounds=600):
    from built_render import sheet_frames
    for _ in range(rounds):
        if not sheet_frames._redraw_tick(view):
            return
        time.sleep(0.005)
    raise AssertionError("the redraw never settled")


def segs(view, sheet, frame):
    from built_render import sheet_frames
    contents, _, _, errors = sheet_frames.frame_contents(view, [sheet])
    assert errors == []
    return np.asarray(contents[frame._doc_key]["segs"]).copy(), np.asarray(contents[frame._doc_key]["kinds"]).copy()


# ---- the template ----------------------------------------------------------------
def test_a_v1_template_opens_as_v2_with_the_kind_of_its_camera():
    up = lambda d: json.loads(core.view_template_upgrade(json.dumps(d)))
    v1 = {"format": "built.view_template", "v": 1, "camera": {"perspective": False},
          "section": {"active": {"point": [0, 0, 1.2], "normal": [0, 0, 1]}}}
    plan = up(v1)
    assert (plan["v"], plan["kind"], plan["scale"], plan["plan_symbols"], plan["cut"]["height"]) == \
        (2, "plan", 100.0, "by_scale", 1.2)
    assert up({"v": 1, "camera": {"perspective": True}})["kind"] == "3d"
    assert up({"v": 1, "camera": {"perspective": False}, "section": {"active": {"normal": [1, 0, 0]}}})["kind"] == "section"
    assert up({"v": 1, "camera": {"perspective": False}, "section": {"active": None}})["kind"] == "elevation"
    # A model keeping a v1 item: a view follows it as the plan it is.
    m = model({"old": entry("old", "Old plan", v1)})
    run(m, "frame_follow", frame=m.follower, template="old")
    assert (m.follower.template, m.follower.scale_n, m.follower.style) == ("old", 100.0, "vectorial")
    assert m.follower.target == {"kind": "storey", "key": "L0"}


def test_a_hand_value_survives_a_template_edit_and_follow_restores_it():
    m = model()
    run(m, "frame_follow", frame=m.follower, template="plan")
    f = m.follower
    assert (f.template, f.scale_n, f.pen_cut_mm, f.template_rev, f.hand) == ("plan", 100.0, 0.5, 1, {})
    run(m, "frame_set_hand", frame=f, field="scale_n", value=50.0)
    assert (f.scale_n, f.hand) == (50.0, {"scale_n": 50.0})
    reply = run(m, "view_template_edit", template="plan", changes={"scale": 200.0, "pens.pen_cut_mm": 0.7})
    assert reply["frames"] == 1 and reply["rev"] == 2
    assert (f.scale_n, f.pen_cut_mm, f.template_rev) == (50.0, 0.7, 2), "the hand value stays"
    run(m, "frame_follow", frame=f, field="scale_n")
    assert (f.scale_n, f.hand) == (200.0, {})
    # Each was one step.
    m.history.undo()
    assert (f.scale_n, f.hand) == (50.0, {"scale_n": 50.0})
    m.history.undo()
    assert (f.scale_n, f.pen_cut_mm, f.template_rev) == (50.0, 0.5, 1)
    assert m.scene.plugin_data["library"]["scenes"]["plan"]["data"]["scale"] == 100.0
    # Update the template from this view: its hand values go into the template.
    reply = run(m, "view_template_edit", template="plan", from_frame=f)
    data = m.scene.plugin_data["library"]["scenes"]["plan"]["data"]
    assert (data["scale"], f.hand, f.scale_n) == (50.0, {}, 50.0)
    # Stop following: the view keeps what it shows.
    run(m, "frame_follow", frame=f, template="")
    assert (f.template, f.hand, f.target, f.scale_n) == ("", {}, {}, 50.0)


def test_following_a_template_of_another_library_keeps_it_in_the_model_in_one_step():
    m = model({})
    mine = entry("mine01", "My plan", dict(PLAN, scale=50.0))
    run(m, "frame_follow", frame=m.follower, entry=mine)
    held = m.scene.plugin_data["library"]["scenes"]["mine01"]
    assert held["name"] == "My plan" and held["data"]["v"] == 2
    assert (m.follower.template, m.follower.scale_n) == ("mine01", 50.0)
    m.history.undo()
    assert "mine01" not in m.scene.plugin_data.get("library", {}).get("scenes", {})
    assert m.follower.template == ""


def test_a_new_template_from_a_view_follows_it():
    m = model({})
    m.follower.plan_symbols = "coarse"
    reply = run(m, "view_template_new", frame=m.follower, name="Ground plan")
    held = m.scene.plugin_data["library"]["scenes"][reply["template"]]
    data = held["data"]
    assert (held["name"], data["kind"], data["scale"], data["plan_symbols"]) == ("Ground plan", "plan", 200.0, "coarse")
    assert m.follower.template == reply["template"] and m.follower.hand == {}
    # A generated name follows the template's scale; a given one stays.
    plain = run(m, "view_template_new", frame=m.plain)["template"]
    assert m.scene.plugin_data["library"]["scenes"][plain]["name"] == "Plan 1:100"
    run(m, "view_template_edit", template=plain, changes={"scale": 50.0})
    assert m.scene.plugin_data["library"]["scenes"][plain]["name"] == "Plan 1:50"
    run(m, "view_template_edit", template=reply["template"], changes={"scale": 20.0})
    assert m.scene.plugin_data["library"]["scenes"][reply["template"]]["name"] == "Ground plan"


# ---- drawing -------------------------------------------------------------------------
def test_a_storey_plan_cuts_at_its_height_and_shows_what_is_below():
    from built_render import sheet_frames
    m = model()
    run(m, "frame_follow", frame=m.follower, template="plan", target={"kind": "storey", "key": "L0"})
    view = sheet_frames.saved_view(m.scene, m.follower)
    assert view.section["plane"]["point"][2] == pytest.approx(1.0)
    _, kinds = segs(m.view, m.sheet, m.follower)
    assert (kinds == 2).sum() >= 8, "both boxes cut at 1 m"
    # Level 1 cuts at 4 m: only the tall box is cut.
    run(m, "frame_follow", frame=m.follower, target={"kind": "storey", "key": "L1"})
    assert sheet_frames.saved_view(m.scene, m.follower).section["plane"]["point"][2] == pytest.approx(4.0)
    _, kinds = segs(m.view, m.sheet, m.follower)
    assert 4 <= (kinds == 2).sum() < 8
    run(m, "frame_set_hand", frame=m.follower, field="cut_height", value=0.5)
    assert sheet_frames.saved_view(m.scene, m.follower).section["plane"]["point"][2] == pytest.approx(3.5)


def test_resolved_and_hand_set_views_print_the_same_pdf(tmp_path):
    from built_core.composition import Composicion, MarcoVista
    from built_render import sheet_frames
    from tests.test_plan_symbols import pdf_lines
    m = model()
    big = dict(PLAN, scale=50.0, pens={"pen_cut_mm": 0.7, "pen_edge_mm": 0.25})
    m.scene.plugin_data["library"]["scenes"]["big"] = entry("big", "Plan 1:50", big)
    run(m, "frame_follow", frame=m.follower, template="big")
    # The same values held by hand on a view following another template.
    other = Composicion(name="By hand")
    twin = MarcoVista(view_key="std:top", w_mm=150, h_mm=120, scale_n=100, style="vectorial", x_mm=20, y_mm=20)
    other.frames.append(twin)
    m.scene.compositions.append(other)
    run(m, "frame_follow", frame=twin, template="plan")
    for field, value in (("scale_n", 50.0), ("pen_cut_mm", 0.7), ("pen_edge_mm", 0.25)):
        run(m, "frame_set_hand", frame=twin, field=field, value=value)
    one, two = tmp_path / "resolved.pdf", tmp_path / "hand.pdf"
    m.sheet.frames.remove(m.plain)
    sheet_frames.export_pdf(m.view, [m.sheet], one)
    sheet_frames.export_pdf(m.view, [other], two)
    a, b = sorted(pdf_lines(one)), sorted(pdf_lines(two))
    assert len(a) > 20 and a == b


def test_a_template_edit_redraws_only_its_views(monkeypatch):
    from built_render import sheet_frames
    m = model()
    run(m, "frame_follow", frame=m.follower, template="plan")
    settle(m.view)
    drawn = []
    prepare = sheet_frames.prepare_drawing

    def counted(source, frame, *args):
        drawn.append(frame._doc_key)
        return prepare(source, frame, *args)
    monkeypatch.setattr(sheet_frames, "prepare_drawing", counted)
    before, _ = segs(m.view, m.sheet, m.follower)
    plain, _ = segs(m.view, m.sheet, m.plain)
    assert drawn == []
    run(m, "view_template_edit", template="plan", changes={"scale": 50.0})
    settle(m.view)
    assert set(drawn) == {m.follower._doc_key}, "only the following view redraws"
    after, _ = segs(m.view, m.sheet, m.follower)
    assert not np.array_equal(before, after)
    np.testing.assert_array_equal(segs(m.view, m.sheet, m.plain)[0], plain)
    # Any other plugin data still reaches every view.
    drawn.clear()
    from built_core.history import SetPluginDataCommand
    m.history.execute(SetPluginDataCommand("bim_registry", {"storeys": {"L0": {"name": "Ground", "elevation": 0.2}}}))
    settle(m.view)
    assert set(drawn) == {m.follower._doc_key, m.plain._doc_key}


def test_an_issued_sheet_keeps_its_views_until_the_next_revision():
    from built_render import sheet_frames
    m = model()
    m.sheet.number = "A-101"
    run(m, "frame_follow", frame=m.follower, template="plan")
    settle(m.view)
    issued, _ = segs(m.view, m.sheet, m.follower)
    reply = sheet_frames.issue_sheets(m.view, m.history, [m.sheet], "For comment")
    assert reply["ok"], reply
    settle(m.view)
    run(m, "view_template_edit", template="plan", changes={"scale": 50.0})
    assert m.follower.scale_n == 50.0, "the record takes the new values"
    settle(m.view)
    np.testing.assert_array_equal(segs(m.view, m.sheet, m.follower)[0], issued)
    assert sheet_frames.sheet_status(m.view, m.sheet)["word"] == "Changed since P01"
    run(m, "sheet_rev_start", sheet=m.sheet)
    settle(m.view)
    assert not np.array_equal(segs(m.view, m.sheet, m.follower)[0], issued)


# ---- façades and elevation planes ---------------------------------------------------
def test_a_placed_elevation_plane_replaces_the_box_facade_on_its_side():
    from built_render import sheet_frames
    m = model()
    run(m, "frame_follow", frame=m.follower, template="elev", target={"kind": "facade", "key": "N"})
    keys = [(k, key) for k, key, _ in core.sheet_view_targets(m.scene)]
    assert ("facade", "N") in keys
    bare = sheet_frames.saved_view(m.scene, m.follower)
    assert bare.section["active"] is None
    _, kinds = segs(m.view, m.sheet, m.follower)
    assert (kinds == 2).sum() == 0, "the box façade cuts nothing"
    # An elevation plane through the tall box, facing north.
    reply = run(m, "place_section_plane", point=[2.0, 7.0, 0.0], normal=[0.0, 1.0, 0.0], name="North wall",
                elevation=True)
    plane = m.scene.section_planes[-1]
    assert plane.elevation
    targets = {(k, key): label for k, key, label in core.sheet_view_targets(m.scene)}
    assert targets[("facade", "N")].endswith("North wall"), "the north façade is now the plane's"
    assert targets[("facade", "S")] == "South façade", "the other sides keep their box façade"
    view = sheet_frames.saved_view(m.scene, m.follower)
    assert view.section["active"] == plane.uid
    _, kinds = segs(m.view, m.sheet, m.follower)
    assert (kinds == 2).sum() >= 4, "the plane cuts the tall box"
    # Back to a section: the box façade returns.
    run(m, "edit_section_plane", uid=plane.uid, field="elevation", value="off")
    assert not plane.elevation
    assert sheet_frames.saved_view(m.scene, m.follower).section["active"] is None
    m.history.undo()
    assert plane.elevation
    # The flag is kept by the file.
    from built_core.section import SectionPlane
    assert SectionPlane.from_dict(plane.to_dict()).elevation
    assert "elevation" not in SectionPlane.from_dict({"point": [0, 0, 0], "normal": [0, 0, 1]}).to_dict()


# ---- plan symbols by scale (owner Q6) -------------------------------------------------
def test_plan_symbols_are_fine_at_one_to_fifty_and_coarse_below():
    from tests.test_plan_symbols import drawing, local, model as door_model, symbols
    assert [core.plan_symbol_detail(v, n) for v, n in
            (("", 50), ("", 20), ("", 100), ("by_scale", 75), ("fine", 200), ("off", 20))] == \
        ["fine", "fine", "coarse", "coarse", "fine", "off"]
    m = door_model(window=False)
    assert m.frame.plan_symbols == "" and m.frame.scale_n == 50
    fine = local(m.door, symbols(drawing(m)))
    assert len(fine) >= 18, "the leaf and its arc"
    m.frame.scale_n = 100
    coarse = local(m.door, symbols(drawing(m)))
    assert coarse.shape[0] == 1, "one line across the opening"


# ---- the window: the inspector's actions and the Q3 prompt ---------------------------
from tests.test_sheets_workspace import host  # noqa: E402,F401  (the headless window)
from tests.test_sheet_record import win  # noqa: E402,F401
from tests.shell_isolation import restore_shell_patches  # noqa: E402,F401  (autouse)


def test_the_inspector_saves_follows_and_an_issued_sheet_asks_first(win):
    from tests.test_sheets_workspace import _act, _sheets
    host = win
    ws = _sheets(host)
    rec = host.view.renderer
    comp = ws.composer.comp
    plan = comp.frames[0]
    key = plan._doc_key
    prompts = lambda: [a for n, a in rec.calls if n == "ui_set_sheet_prompt"]
    _act(host, f"template_new\x1f{key}")
    assert plan.template, "the view follows the template it was saved as"
    host.view.draw_frame()
    choices = rec.page()["choices"]
    assert f"model:{plan.template}" in [k for k, _ in choices["templates"]]
    assert choices["template_info"][plan.template]["kind"] == "plan"
    assert any(kind == "storey" for _, _, kind in choices["targets"])
    _act(host, f"hand\x1f{key}\x1f" + json.dumps({"field": "cut_height", "value": 0.9}))
    assert plan.hand == {"cut_height": 0.9}
    _act(host, "issue\x1fsheet")
    _act(host, "answer\x1fissue\x1f")
    assert comp.revisions[-1]["rev"] == "P01"
    asked = len(prompts())
    _act(host, f"follow\x1f{key}\x1f" + json.dumps({"field": "cut_height"}))
    assert len(prompts()) == asked + 1 and plan.hand == {"cut_height": 0.9}, "asked, nothing changed yet"
    _act(host, "answer\x1frev\x1f")
    assert plan.hand == {} and comp.revisions[-1]["rev"] == "P02"
    # Update the template from this view, then stop following.
    _act(host, f"hand\x1f{key}\x1f" + json.dumps({"field": "cut_height", "value": 1.4}))
    _act(host, f"template_update\x1f{key}")
    held = ws.composer._scene().plugin_data["library"]["scenes"][plan.template]["data"]
    assert held["cut"]["height"] == 1.4 and plan.hand == {}
    _act(host, f"follow\x1f{key}\x1f" + json.dumps({"template": ""}))
    assert plan.template == ""
    assert host.errors == []
