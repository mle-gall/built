# SPDX-License-Identifier: GPL-3.0-or-later
"""Build a stud wall and apply its opening with the native Library and Sweep."""
import os

import pytest
from formats import igz

from tests.test_council_repeats_window import DUMP, Session
from tests.test_live_recipes import apply, setup_groups
from tests.test_parametric_components import box_component
from tests.test_template_interaction import pattern


@pytest.mark.window
@pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")
def test_draw_members_group_and_apply_from_library(tmp_path):
    scene, history, _ = setup_groups(0)
    opening = box_component(scene, .9, .15, 2)
    opening.name = "Opening"
    opening.ifc = {"class":"IfcDoor"}
    wall = dict(uid="abcd000000000008", primitive="template", rev=1, name="Stud wall",
                pack="", record={"class":"IfcWall"}, locks={}, values={
                    "roles":{"stud":{"name":"Stud","relation":"part_of","count":"many","takes":"",
                                     "files_as":{"class":"IfcMember"}}},
                    "rule":{"assembly":{"key":"wall","class":"IfcWall","classes":["IfcWall"]}}})
    detail = pattern()
    detail["values"]["rule"] = {"assembly":{"classes":["IfcWall"]}}
    apply(history, "preset_update", rows=[detail, wall])
    model = tmp_path / "Opening.built"
    igz.save_scene(scene, model)
    session = Session(tmp_path, model, [[.25,-.1,0],[.7,-.1,0],[.45,.09,2]],
                      [[-1,-1,0],[2,1.5,3]], {"kind":"top"})
    left, right, door = session.px
    # Library › Profiles › Rectangle › Use in Sweep. End each sweep before
    # drawing the next one so each stud has its own placement and stock.
    steps = ["menu library", "wait 300", "click 263 126", "wait 250", "click 399 416",
             "wait 250", "click 1010 407", "wait 300"]
    for point in (left, right):
        x, y = map(int, point.split())
        steps += [f"move {point}", "wait 150", f"click {point}", f"move {x} {y-60}",
                  "key up", "type 3000", "key enter", "wait 200", "key escape", "wait 150"]
    steps += ["key escape", DUMP, "tool select", f"click {left}", f"click {right} left shift",
              "menu library", "wait 300", "click 193 126", "wait 250", "click 139 177", "wait 250",
              "click 99 259", "wait 250", "click 405 342", "wait 250",
              DUMP, "tool select", f"click {door}", f"click {left} left shift", "menu library", "wait 300",
              "click 193 126", "wait 200", "click 98 282", "wait 200", "click 410 276", "wait 300",
              "click 1060 407", "wait 350", DUMP, "key escape", "menu undo", "wait 300", DUMP,
              "menu redo", "wait 300", DUMP]
    drawn, grouped, applied, undone, redone = session.work(steps)
    assert [r["kind"] for r in drawn["rows"]] == ["sweep","sweep"]
    assert len(grouped["selection"]) == 1
    def junctions(snapshot):
        return [r for r in snapshot["rows"] if r["kind"] == "junction"]
    row, = junctions(applied)
    assert row["state"] == "ok" and len(row["takes"]["crossed"]) == 2
    assert {s["kind"] for s in applied["rows"]} == {"junction","sweep","cut"}
    assert len(row["contents"]) == 3
    assert not junctions(undone)
    assert junctions(redone) == [row]
