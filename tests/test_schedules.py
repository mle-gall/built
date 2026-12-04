# SPDX-License-Identifier: GPL-3.0-or-later
"""Schedules core (docs/documentation.md §4, slice K1): rows from templates
with type, copy name, parameters and record data; grouping, sorting and
totals; linked rows read-only with their source named; cells that edit the
model through the inspector's own commands, one undo step each, with what
cannot be edited refused and the reason given."""
import os
import time

import pytest

from built_core import command_protocol as live
from built_core.group import Group
from built_core.history import History
from built_core.protocol import commands
from built_core.scene import Scene
from tests.test_live_repeat import apply, repeat
from tests.test_parametric_components import bench, place, size, state

FIELDS = ["copy.name", "type.name", "param.W", "param.slats", "param.drawer", "class"]


def schedule(**over):
    data = {"format": "built.schedule", "v": 1, "name": "Benches", "lists": "class == 'IfcFurniture'", "rows": "copy",
            "columns": [{"key": "mark", "title": "Mark", "field": "copy.name", "sort": "asc", "total": "count"},
                        {"key": "type", "title": "Type", "field": "type.name"},
                        {"key": "W", "title": "Width", "field": "param.W", "total": "sum"},
                        {"key": "slats", "title": "Slats", "field": "param.slats"},
                        {"key": "drawer", "title": "Drawer", "field": "param.drawer"},
                        {"key": "class", "title": "Class", "field": "class"}]}
    data.update(over)
    return data


def benches():
    scene = Scene()
    h = History(scene)
    marks = {}
    for mark, ty, x in (("B10", "1800", 0), ("B2", "1800", 3), ("B9", "1200", 6)):
        g = place(h, bench(), ty, at=(x, 0, 0))
        commands.run(h, "rename_placement", placement=g.uid, name=mark)
        marks[mark] = g
    return scene, h, marks


def rows(table):
    return [r for g in table["groups"] for r in g["rows"]]


def reason(table, key, cell):
    """A cell's reason, or its column's when every cell shares it."""
    return cell.get("reason") or next(c for c in table["columns"] if c["key"] == key)["reason"]


def cells(table, mark):
    row = next(r for r in rows(table) if r["cells"][0]["text"] == mark)
    return {c: cell for c, cell in zip([c["key"] for c in table["columns"]], row["cells"])}, row


def test_rows_sort_naturally_with_where_each_edit_goes_and_totals():
    scene, h, marks = benches()
    t = live.schedule_rows(scene, schedule())
    assert [r["cells"][0]["text"] for r in rows(t)] == ["B2", "B9", "B10"]
    assert t["totals"][0] == "3" and t["totals"][2] == "4800"
    b2, row = cells(t, "B2")
    assert row["key"] == marks["B2"].uid and row["elements"] == [marks["B2"].uid]
    assert b2["type"]["text"] == "Workbench 1800" and b2["type"]["source"] == "computed"
    assert (b2["W"]["text"], b2["W"]["source"], b2["W"]["unit"]) == ("1800", "type_value", "mm")
    assert b2["W"]["reason"] == "Width is set by the type 1800"
    assert b2["slats"]["source"] == "formula" and "floor((W - 100) / 150, 1)" in reason(t, "slats", b2["slats"])
    assert (b2["drawer"]["text"], b2["drawer"]["source"]) == ("Left", "copy_value")
    assert b2["class"]["text"] == "IfcFurniture"
    assert t["columns"][2]["unit"] == "mm"
    # Per type, grouped by type: a count, and what differs says so.
    live.component_set(h, [marks["B10"].uid], {"drawer": "Both"})
    t = live.schedule_rows(scene, schedule(rows="type", group=["type"],
                                           columns=[{"key": "type", "field": "type.name", "sort": "asc"},
                                                    {"key": "n", "field": "count", "total": "count"},
                                                    {"key": "W", "field": "param.W"}, {"key": "drawer", "field": "param.drawer"}]))
    assert [(g["label"], g["count"]) for g in t["groups"]] == [("Workbench 1200", 1), ("Workbench 1800", 2)]
    big = t["groups"][1]["rows"][0]
    assert big["count"] == 2 and big["cells"][1]["text"] == "2"
    assert big["cells"][2]["source"] == "type_value"
    assert (big["cells"][3]["text"], big["cells"][3]["source"]) == ("varies", "varies")
    assert t["totals"][1] == "3"


def test_a_type_cell_asks_where_it_goes_and_each_edit_is_one_undo_step():
    scene, h, marks = benches()
    b2 = marks["B2"].uid
    reply = live.schedule_cell_set(h, schedule(), b2, "W", "1900")
    assert not reply["ok"] and reply["needs"] == "type" and reply["copies"] == 2
    assert "change the type (2 copies follow) or this copy only" in reply["rejected"]
    depth = len(h.undo_stack)
    reply = commands.run(h, "schedule_cell_set", schedule=schedule(), element=b2, column="W", value="1900 mm", to="type")
    assert reply["ok"] and len(h.undo_stack) == depth + 1
    assert size(marks["B2"])[0] == pytest.approx(1.9) and size(marks["B10"])[0] == pytest.approx(1.9)
    assert size(marks["B9"])[0] == pytest.approx(1.2)
    t = live.schedule_rows(scene, schedule())
    assert cells(t, "B10")[0]["W"]["text"] == "1900"
    h.undo()
    assert size(marks["B2"])[0] == pytest.approx(1.8) and size(marks["B10"])[0] == pytest.approx(1.8)
    # This copy only: Custom, the other copy of the type stays.
    assert live.schedule_cell_set(h, schedule(), b2, "W", "1650", to="copy")["ok"]
    assert size(marks["B2"])[0] == pytest.approx(1.65) and size(marks["B10"])[0] == pytest.approx(1.8)
    w = cells(live.schedule_rows(scene, schedule()), "B2")[0]["W"]
    assert w["source"] == "copy_value" and "away from its type" in w["reason"]  # only B2 is Custom
    # A copy value, a name: one step each, undone like the inspector's.
    assert live.schedule_cell_set(h, schedule(), b2, "drawer", "Right")["ok"]
    assert state(marks["B2"])["values"]["drawer"] == "Right"
    assert live.schedule_cell_set(h, schedule(), b2, "mark", "B1")["ok"]
    assert marks["B2"].name == "B1"
    h.undo()
    h.undo()
    assert marks["B2"].name == "B2" and state(marks["B2"])["values"].get("drawer") is None


def test_formulas_worked_out_values_and_out_of_limit_values_are_refused_with_the_reason():
    scene, h, marks = benches()
    b9 = marks["B9"].uid
    depth = len(h.undo_stack)
    refused = live.schedule_cell_set(h, schedule(), b9, "slats", "4")
    assert not refused["ok"] and "follows the formula floor((W - 100) / 150, 1) in Workbench" in refused["rejected"]
    assert live.schedule_cell_set(h, schedule(), b9, "type", "x")["rejected"].startswith("Its type is chosen in the inspector")
    assert live.schedule_cell_set(h, schedule(), b9, "W", "3000", to="copy")["rejected"] == "Width must be between 1200 mm and 2400 mm"
    assert live.schedule_cell_set(h, schedule(), b9, "W", "wide", to="type")["rejected"] == "Width is a number in mm"
    assert live.schedule_cell_set(h, schedule(), b9, "drawer", "Diagonal")["rejected"] == "Drawer is one of None, Left, Right, Both"
    assert len(h.undo_stack) == depth
    with pytest.raises(KeyError):
        live.schedule_cell_set(h, schedule(), "nothing", "W", "1")
    with pytest.raises(KeyError):
        live.schedule_cell_set(h, schedule(), b9, "height", "1")


def test_record_values_edit_through_the_record_commands():
    scene = Scene()
    h = History(scene)
    beam = Group(name="Beam 1")
    beam.ifc = {"class": "IfcBeam", "name": "Beam 1",
                "psets": {"Pset_BeamCommon": {"Span": {"kind": "length", "value": 4.2}}}}
    scene.groups.append(beam)
    s = schedule(lists="class == 'IfcBeam'", columns=[
        {"key": "name", "field": "copy.name"}, {"key": "span", "field": "pset.Pset_BeamCommon.Span"},
        {"key": "ref", "field": "pset.Pset_BeamCommon.Reference"}, {"key": "desc", "field": "ifc.description"},
        {"key": "W", "field": "param.W"}])
    t = live.schedule_rows(scene, s)
    row = rows(t)[0]
    assert [c["text"] for c in row["cells"]] == ["Beam 1", "4.2", "", "", ""]
    assert row["cells"][4]["source"] == "computed"
    assert live.schedule_cell_set(h, s, beam.uid, "span", "5.5")["ok"]
    assert beam.ifc["psets"]["Pset_BeamCommon"]["Span"]["value"] == 5.5
    assert live.schedule_cell_set(h, s, beam.uid, "ref", "B-01")["ok"]
    assert beam.ifc["psets"]["Pset_BeamCommon"]["Reference"]["value"] == "B-01"
    assert live.schedule_cell_set(h, s, beam.uid, "desc", "Ridge")["ok"]
    assert beam.ifc["description"] == "Ridge"
    for _ in range(3):
        h.undo()
    assert "Reference" not in beam.ifc["psets"]["Pset_BeamCommon"] and not beam.ifc.get("description")
    assert beam.ifc["psets"]["Pset_BeamCommon"]["Span"]["value"] == 4.2


def test_a_repeat_copy_cell_goes_through_its_repeat():
    scene = Scene()
    h = History(scene)
    source = place(h, bench(), "1800")
    apply(h, "live_set", row=repeat(source))
    assembly = scene.groups[-1]
    copy = assembly.children[-1]
    key = f"{assembly.uid}/{copy.uid}"
    t = live.schedule_rows(scene, schedule(columns=[{"key": "W", "field": "param.W"}, {"key": "drawer", "field": "param.drawer"}]))
    assert key in [r["key"] for r in rows(t)]
    assert live.schedule_cell_set(h, schedule(), key, "drawer", "Right")["ok"]
    manual = live.live_repeat(scene, assembly.uid)["manual"][copy.uid]
    assert manual["values"]["drawer"] == "Right"
    h.undo()
    assert copy.uid not in live.live_repeat(scene, assembly.uid).get("manual", {})


def test_linked_rows_are_listed_read_only_with_their_source(tmp_path):
    from built_core import links
    from formats import igz
    path = tmp_path / "annex.built"
    other = Scene()
    beam = Group(name="Annex beam")
    beam.ifc = {"class": "IfcBeam", "name": "Annex beam"}
    other.groups.append(beam)
    igz.save_scene(other, path)
    scene = Scene()
    h = History(scene)
    mine = Group(name="Host beam")
    mine.ifc = {"class": "IfcBeam", "name": "Host beam"}
    scene.groups.append(mine)
    scene.groups.append(links.make_link(scene, path))
    s = schedule(lists="class == 'IfcBeam'", columns=[{"key": "name", "field": "copy.name", "sort": "asc"}])
    t = live.schedule_rows(scene, s)
    assert [c["key"] for c in t["columns"]] == ["name", "source"]
    listed = {r["cells"][0]["text"]: r for r in rows(t)}
    assert set(listed) == {"Annex beam", "Host beam"}
    annex = listed["Annex beam"]
    assert annex["linked"] == "annex" and annex["cells"][1]["text"] == "annex"
    assert annex["cells"][0]["source"] == "linked" and "linked file annex" in reason(t, "name", annex["cells"][0])
    refused = live.schedule_cell_set(h, s, annex["key"], "name", "Renamed")
    assert not refused["ok"] and "open its source" in refused["rejected"]
    assert listed["Host beam"]["cells"][1]["text"] == "This model"
    # The Source column can be hidden; linked files can be left out.
    assert [c["key"] for c in live.schedule_rows(scene, dict(s, scope={"linked": True, "source": False}))["columns"]] == ["name"]
    assert [r["cells"][0]["text"] for r in rows(live.schedule_rows(scene, dict(s, scope={"linked": False})))] == ["Host beam"]


def test_a_step_stales_a_schedule_only_when_it_touches_what_it_lists():
    scene, h, marks = benches()
    t = live.schedule_rows(scene, schedule())
    assert live.schedule_stale(t, {"complete": True, "placements": {"modified": [marks["B2"].uid]}, "tags": {}})
    assert not live.schedule_stale(t, {"complete": True, "placements": {"modified": ["elsewhere"]}, "tags": {}})
    assert live.schedule_check(schedule(columns=[{"field": "door.width"}])) == "“door.width” is not a schedule field"
    assert live.schedule_check(schedule()) is None


def test_two_thousand_rows_within_budget():
    """§7: a schedule of 2,000 rows with no qty.* column in < 20 ms."""
    scene = Scene()
    for i in range(2000):
        g = Group(name=f"M{i}")
        g.ifc = {"class": "IfcMember", "name": f"M{i}", "storey": "Level 1",
                 "psets": {"Pset_MemberCommon": {"Reference": {"kind": "text", "value": f"R{i % 7}"}}}}
        scene.groups.append(g)
    s = schedule(lists="class == 'IfcMember'", columns=[
        {"key": "mark", "field": "copy.name", "sort": "asc", "total": "count"}, {"key": "class", "field": "class"},
        {"key": "storey", "field": "storey"}, {"key": "ref", "field": "pset.Pset_MemberCommon.Reference"}],
        group=["ref"])
    best = float("inf")
    for _ in range(5):
        t0 = time.perf_counter()
        t = live.schedule_rows(scene, s)
        best = min(best, (time.perf_counter() - t0) * 1000)
    assert t["count"] == 2000 and len(t["groups"]) == 7
    # The budget on a quiet machine (BUILT_PERF=1); under a loaded suite only
    # an order-of-magnitude regression fails.
    budget = 20 if os.environ.get("BUILT_PERF") else 200
    assert best < budget, f"2,000 rows took {best:.1f} ms"


def test_a_member_from_a_profile_lists_its_section_as_its_type():
    from tests import addon_cases
    from tests.test_sketch_rows import member
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member(addon_cases.profile("en/he200a"), [[0, 0, 0], [4, 0, 0]]),
                                      member({"library": "basic/i"}, [[0, 2, 0], [4, 2, 0]])])
    t = live.schedule_rows(scene, schedule(lists="class == 'IfcBeam'", columns=[
        {"key": "name", "field": "copy.name"}, {"key": "type", "field": "type.name", "sort": "asc"}]))
    assert [r["cells"][1]["text"] for r in rows(t)] == ["HEA 200", "I section"]
