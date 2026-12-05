# SPDX-License-Identifier: GPL-3.0-or-later
"""Schedules on sheets (P6 slice K2, docs/documentation.md §4.4): a placed
schedule lists the model's elements, draws with the sheet's pens and type,
continues in another frame (beside it, then on the next sheet) when it is
longer than its frame, updates when a change touching it settles, stays as
issued on an issued sheet until the next revision, edits a cell through
the schedule's own command with undo, and prints alike in PDF, SVG and DXF.

Models are synthetic: a wall with doors and a window from the openings
add-on (tests/test_plan_symbols.py), the add-on's door schedule kept in
the model's Library.
"""
import copy
import json
import re
import time

import pytest

from built_core import command_protocol as live
from tests.test_hosted_role import box
from tests.test_plan_symbols import DOOR, hosted, model, pdf_lines, row
from scripts.build_addons import ADDONS

DOOR_SCHEDULE = json.loads((ADDONS / "doors-windows-generic" / "items" / "schedules" / "door-schedule.json").read_text())


def keep(scene, *entries):
    """The model's Library holds these schedules."""
    lib = dict(scene.plugin_data.get("library") or {})
    lib["schedules"] = {e["id"]: copy.deepcopy(e) for e in entries}
    scene.plugin_data["library"] = lib


def doors(n=0, window=False):
    """The add-on's door and window model with `n` more doors on more
    walls, every door named D-01…, the door schedule in its Library, an A3
    sheet with its plan frame, and a history its window reads."""
    from built_core.protocol import commands
    m = model(window=window)
    m.sheet.paper = "A3"
    walls = [m.wall]
    for i in range(n):
        if i % 4 == 0:
            walls.append(box(m.scene, f"Wall {len(walls) + 1}", "IfcWall", (5, .2, 2.7), at=(0, 3 * len(walls), 0)))
        hosted(m.h, m.scene, walls[-1], row(DOOR), "900x2100", .2 + 1.2 * (i % 4))
    marks = 0
    for g in m.scene.groups:
        for c in [g] + list(getattr(g, "children", None) or []):
            if (c.ifc or {}).get("class") == "IfcDoor":
                marks += 1
                commands.run(m.h, "rename_placement", placement=c.uid, name=f"D-{marks:02d}")
    keep(m.scene, DOOR_SCHEDULE)
    m.view.source_viewport.history = m.h
    m.doors = marks
    return m


def place(m, x=20., y=150., w=380., h=130., sheet=None, schedule="door-schedule"):
    """Place a schedule as the sheet's Place does: its parts, one step."""
    from built_core import sheet_schedule_parts
    from built_core.composition import AddItemCommand, CompoundCommand
    from built_core.history import CompoundCommand as Steps, InsertSheetCommand, SheetCommand
    sheet = sheet or m.sheet
    placed, more = sheet_schedule_parts(m.scene, sheet, schedule, "Door schedule", x, y, w, h)
    here = [AddItemCommand(sheet, item) for on, item in placed if on is None]
    for on, item in placed:
        if on is not None:
            on.schedules.append(item)
    steps = [SheetCommand(CompoundCommand(here))] + [InsertSheetCommand(s) for s in more]
    m.h.execute(Steps(steps) if len(steps) > 1 else steps[0])
    return [item for _, item in placed], list(more)


def settle(m, rounds=400):
    """The window's ticks until frames and tables are drawn."""
    from built_render import sheet_frames
    for _ in range(rounds):
        if not sheet_frames._redraw_tick(m.view):
            return
        time.sleep(0.005)
    raise AssertionError("never settled")


def shown(item):
    from built_core import sheet_schedule_shown
    return sheet_schedule_shown(item)


def marks(slice_):
    return [line["row"][0] for line in slice_["lines"] if "row" in line]


def test_a_door_schedule_from_the_add_on_lists_the_models_doors():
    m = doors(n=2)
    (item,), more = place(m)
    assert more == [] and item in m.sheet.schedules
    s = shown(item)
    assert s["status"] in ("up_to_date", "pending")
    settle(m)
    s = shown(item)
    assert s["status"] == "up_to_date"
    assert marks(s["slice"]) == ["D-01", "D-02", "D-03"]
    first = next(line["row"] for line in s["slice"]["lines"] if "row" in line)
    heads = s["slice"]["heads"]
    assert heads[:3] == ["Mark", "Type", "Width (mm)"]
    assert first[1] == "Door single leaf 900 × 2100" and first[2] == "900" and first[-1] in ("Wall", "Wall 2")
    assert s["slice"]["title"] == "Door schedule"
    # The totals line counts them (the mark column's total).
    assert {"total": ["3", "", "", "", "", "", "", ""]} in s["slice"]["lines"]


def test_a_placed_schedule_draws_with_the_sheets_pens_and_its_frame_fits_its_rows():
    m = doors()
    m.sheet.cajetin = m.sheet.default_cajetin()
    m.sheet.cajetin.line_color = "#334455"
    m.sheet.cajetin.line_mm = 0.13
    from built_render.sheet_workspace import schedule_look as look
    (item,), _ = place(m)
    assert item.h_mm < 130, "a short table's frame is only as tall as its rows"
    fields = look(m.sheet)
    assert fields["color"] == "#334455" and fields["line_mm"] == 0.13


def test_a_model_edit_marks_it_out_of_date_until_it_settles():
    from built_core.protocol import commands
    from built_render import sheet_frames
    m = doors()
    (item,), _ = place(m)
    settle(m)
    commands.run(m.h, "rename_placement", placement=m.door.uid, name="D-77")
    sheet_frames._redraw_tick(m.view)
    assert shown(item)["status"] == "pending"
    assert sheet_frames.sheet_status(m.view, m.sheet)["word"] == "Out of date"
    settle(m)
    s = shown(item)
    assert s["status"] == "up_to_date" and marks(s["slice"]) == ["D-77"]
    # A step that touches nothing it lists leaves it alone.
    before = shown(item)["hash"]
    box(m.scene, "Shed", "IfcBuildingElementProxy", (1, 1, 1), at=(30, 0, 0))
    settle(m)
    assert shown(item)["hash"] == before


def test_issuing_freezes_it_and_a_model_edit_marks_it_changed_until_the_next_revision():
    from built_core.protocol import commands
    from built_render import sheet_frames
    m = doors()
    m.sheet.uid, m.sheet.number = "sheet-a", "A-601"
    (item,), _ = place(m)
    settle(m)
    reply = sheet_frames.issue_sheets(m.view, m.h, [m.sheet], "For comment")
    assert reply["ok"], reply
    settle(m)
    assert shown(item)["status"] == "issued"
    assert sheet_frames.sheet_status(m.view, m.sheet)["word"] == "Up to date"
    commands.run(m.h, "rename_placement", placement=m.door.uid, name="D-99")
    settle(m)
    s = shown(item)
    assert s["status"] == "changed"
    assert marks(s["slice"]) == ["D-01"], "the paper shows the issue"
    assert marks(s["live"]) == ["D-99"], "the current model is still known"
    assert sheet_frames.sheet_status(m.view, m.sheet)["word"] == "Changed since P01"
    # The issued sheet's page prints the issue.
    from built_core import sheet_page_json
    page = json.loads(sheet_page_json(m.sheet, None, None, m.scene))
    part = next(i for i in page["items"] if i["kind"] == "schedule")
    texts = [op.get("text") for op in part["display"]]
    assert "D-01" in texts and "D-99" not in texts
    assert part["schedule"]["status"] == "changed"
    # The next revision shows the model again.
    commands.run(m.h, "sheet_rev_start", sheet=m.sheet)
    settle(m)
    s = shown(item)
    assert s["status"] == "up_to_date" and marks(s["slice"]) == ["D-99"]
    # Undo goes back to the issued paper.
    m.h.undo()
    settle(m)
    assert marks(shown(item)["slice"]) == ["D-01"]


def test_a_long_schedule_continues_beside_it_then_on_the_next_sheet():
    m = doors(n=11)
    assert m.doors == 12
    # 45 mm frames hold the title, the header and eight lines.
    items, more = place(m, x=20, y=150, w=180, h=45)
    assert len(items) == 2 and more == [], "the second part fits beside the first"
    assert items[1].x_mm == pytest.approx(20 + 180 + 6) and items[1].y_mm == 150
    assert items[1].chain == items[0].chain and (items[0].part, items[1].part) == (1, 2)
    settle(m)
    a, b = shown(items[0])["slice"], shown(items[1])["slice"]
    assert marks(a) + marks(b) == [f"D-{i:02d}" for i in range(1, 13)]
    assert b["title"] == "Door schedule (continued)" and b["heads"] == a["heads"]
    assert "total" in b["lines"][-1] and shown(items[1])["more"] == 0
    # One frame too few (its second taken away): the last part says so.
    from built_core.composition import RemoveItemCommand
    from built_core.history import SheetCommand
    m.h.execute(SheetCommand(RemoveItemCommand(m.sheet, items[1])))
    settle(m)
    assert shown(items[0])["more"] == 13 - 8
    # Too wide for two side by side: the rest goes on the next sheet.
    m2 = doors(n=11)
    items, more = place(m2, x=20, y=150, w=300, h=45)
    assert len(more) == 1 and len(items) == 2
    sheets = list(m2.scene.compositions)
    assert sheets.index(more[0]) == sheets.index(m2.sheet) + 1
    assert items[1] in more[0].schedules and more[0].number and more[0].number != m2.sheet.number
    settle(m2)
    assert marks(shown(items[1])["slice"])[0] == "D-09"


def test_the_cell_hit_test_returns_the_element_key_and_an_edit_is_one_undo_step():
    from built_core import sheet_schedule_cell
    m = doors()
    (item,), _ = place(m)
    settle(m)
    page = json.loads(__import__("built_core").sheet_page_json(m.sheet, None, None, m.scene))
    part = next(i for i in page["items"] if i["kind"] == "schedule")
    hit = part["schedule"]["hit"]
    a, b, key = next(r for r in hit["rows"] if r[2])
    x = item.x_mm + (hit["xs"][0] + hit["xs"][1]) / 2
    y = item.y_mm + (a + b) / 2
    element, column = sheet_schedule_cell(item, x, y)
    assert element == key == m.door.uid and column == "mark"
    assert sheet_schedule_cell(item, x, item.y_mm + 1) is None, "the title"
    # The edit a double-click opens: K1's command, as the inspector's.
    reply = live.schedule_cell_set(m.h, DOOR_SCHEDULE["data"], element, "mark", "D-42")
    assert reply["ok"], reply
    settle(m)
    assert marks(shown(item)["slice"]) == ["D-42"]
    m.h.undo()
    settle(m)
    assert marks(shown(item)["slice"]) == ["D-01"]
    # A type value says where it goes before it changes anything.
    w = sheet_schedule_cell(item, item.x_mm + (hit["xs"][2] + hit["xs"][3]) / 2, y)
    assert w == (element, "w")
    reply = live.schedule_cell_set(m.h, DOOR_SCHEDULE["data"], element, "w", "1000")
    assert not reply["ok"] and reply["needs"] == "type"


def test_linked_files_are_a_per_schedule_option_the_sheet_shows():
    m = doors()
    (item,), _ = place(m)
    settle(m)
    page = json.loads(__import__("built_core").sheet_page_json(m.sheet, None, None, m.scene))
    info = next(i for i in page["items"] if i["kind"] == "schedule")["schedule"]
    assert info["linked"] is True and info["source"] is True
    off = copy.deepcopy(DOOR_SCHEDULE)
    off["data"]["scope"] = {"linked": False}
    off["rev"] = 2
    keep(m.scene, off)
    from built_core import sheet_schedules_sync
    sheet_schedules_sync(m.scene, None, False, False)
    page = json.loads(__import__("built_core").sheet_page_json(m.sheet, None, None, m.scene))
    info = next(i for i in page["items"] if i["kind"] == "schedule")["schedule"]
    assert info["linked"] is False


def test_pdf_svg_and_dxf_draw_the_table_as_its_paint_ops(tmp_path):
    from built_core import sheet_item_display
    from built_render import sheet_frames
    m = doors(n=1)
    (item,), _ = place(m)
    settle(m)
    ops = json.loads(sheet_item_display(item))
    lines = [o["pts"] for o in ops if o.get("op") == "line"]
    texts = [o["text"] for o in ops if o.get("text")]
    assert lines and "D-02" in texts and "Door schedule" in texts
    out = tmp_path / "sheet.pdf"
    sheet_frames.export_pdf(m.view, [m.sheet], out)
    drawn = pdf_lines(out)

    def found(seg):
        a, b = (seg[0], seg[1]), (seg[2], seg[3])
        return any(p == pytest.approx(a, abs=.01) and q == pytest.approx(b, abs=.01)
                   for line in drawn for p, q in (line, line[::-1]))
    assert all(map(found, lines)), "every rule of the table is in the PDF"
    svg = tmp_path / "sheet.svg"
    sheet_frames.export_sheet_vector("svg", m.view, m.sheet, svg)
    body = svg.read_text()
    for t in ("Door schedule", "D-01", "D-02", "Width (mm)"):
        assert t in body, t
    dxf = tmp_path / "sheet.dxf"
    sheet_frames.export_sheet_vector("dxf", m.view, m.sheet, dxf)
    body = dxf.read_text(errors="replace")
    for t in ("Door schedule", "D-01", "D-02"):
        assert t in body, t


def test_a_placed_schedule_survives_save_and_reopen_with_its_issue(tmp_path):
    from built_core.formats.igz import load_into, save_scene
    from built_core.scene import Scene
    from built_render import sheet_frames
    m = doors()
    m.sheet.uid, m.sheet.number = "sheet-a", "A-601"
    (item,), _ = place(m)
    settle(m)
    assert sheet_frames.issue_sheets(m.view, m.h, [m.sheet], "For comment")["ok"]
    from built_core.protocol import commands
    commands.run(m.h, "rename_placement", placement=m.door.uid, name="D-55")
    path = tmp_path / "model.built"
    save_scene(m.scene, path, backup=False)
    back = Scene()
    load_into(back, path)
    sheet = next(s for s in back.compositions if s.number == "A-601")
    (again,) = sheet.schedules
    assert (again.schedule, again.chain, again.part) == ("door-schedule", item.chain, 1)
    from built_core import sheet_schedules_sync
    sheet_schedules_sync(back, None, False, True)
    s = shown(again)
    assert s["status"] == "changed" and marks(s["slice"]) == ["D-01"] and marks(s["live"]) == ["D-55"]


def test_a_duplicated_part_is_a_schedule_of_its_own():
    from built_core import sheet_duplicates
    m = doors()
    (item,), _ = place(m)
    (dup,) = sheet_duplicates(m.sheet, [item])
    assert dup.uid and dup.uid != item.uid and dup.chain == dup.uid and dup.part == 1


def test_a_fixed_table_places_as_a_schedule_item():
    from built_core import sheet_schedule_parts
    from built_core.composition import Composicion
    from built_core.scene import Scene
    scene = Scene()
    sheet = Composicion(name="Junctions")
    rows = [["Mark", "Count"]] + [[f"J{i}", str(i)] for i in range(1, 80)]
    placed, more = sheet_schedule_parts(scene, sheet, "", "Junctions", 10, 10, 277, 190, rows)
    assert len(placed) >= 2
    for on, it in placed:
        (on or sheet).schedules.append(it)
    scene.compositions.append(sheet)
    scene.compositions.extend(more)
    texts = [t for _, it in placed for t in marks(shown(it)["slice"])]
    assert texts == [f"J{i}" for i in range(1, 80)]
