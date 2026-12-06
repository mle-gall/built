# SPDX-License-Identifier: GPL-3.0-or-later
"""The sheet register and its inspectors in a real window (P6 slice U1,
docs/documentation.md §6), with real input, in a lived-in profile: a dozen
recent files (three gone), a model with 30 hand sheets (one without a title
block), and a small window. ⌘Z after each step.

- Generate set… in the dock's header makes the set; a view picked in the
  register is selected on the paper, and a click on its sheet's row shows
  the sheet's record again; Issue P01… at the Revisions caption issues it;
  an edit of the model in the Model workspace makes the banner say the
  sheet changed; Start P02 at the caption opens the next revision; ⌘Z.
- A view's scale typed in is held by hand and Follow takes the template's
  again; a Dimensions chip changes the template for every view following
  it; ⌘Z after each.
- A storey added makes the banner offer Update; its link makes the page.
- The sheet without a title block offers Add title block.
- In a short window the wheel brings a hand view's Save as template up.

Coordinates are logical pixels of the 1440×900 (or 1100×640) window, read
off the frames in docs; nothing is done through protocol verbs except
reading the model back (and adding a storey, which has no in-window editor)."""
import inspect
import json
import os
from pathlib import Path

import pytest

from scripts.isolated_launch import run

ROOT = Path(__file__).resolve().parents[1]
pytestmark = [pytest.mark.window,
              pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")]


def probe(app):
    import json
    import sys
    from pathlib import Path
    from built_core.settings import settings

    folder = Path(__file__).parent
    config = json.loads((folder / "config.json").read_text())

    def lived():
        settings().setValue("home/recent_files", json.dumps(
            [{"path": p, "pinned": i < 2} for i, p in enumerate(config["recents"])]))

    def storey():
        sys.path.insert(0, config["root"])
        from tests.test_hosted_role import box
        scene = app.scene
        scene.plugin_data.setdefault("bim_registry", {}).setdefault("storeys", {})["L2"] = {
            "name": "Level 2", "elevation": 6.0}
        box(scene, "South L2", "IfcWall", (8, .2, 3), (0, 0, 6.0))
        scene.version += 1
        app.window._host.view.update()

    def dump():
        import built_core as core
        sheets = [{"number": c.number, "set": c.set, "titleblock": c.cajetin is not None, "name": c.name,
                   "revs": [(r.get("rev"), bool(r.get("issue"))) for r in c.revisions],
                   "frames": [{"template": f.template, "hand": dict(f.hand), "scale": f.scale_n} for f in c.frames]}
                  for c in app.scene.compositions]
        lib = app.scene.plugin_data.get("library", {}).get("scenes", {})
        with (folder / "dump.jsonl").open("a") as stream:
            print(json.dumps({"sheets": sheets, "pending": [d["new"] for d in core.sheet_set_pending(app.scene)],
                              "templates": {k: v.get("data", {}).get("dimensions") for k, v in lib.items()}},
                             default=str), file=stream)

    for name, action in [("Lived", lived), ("Storey", storey), ("Dump", dump)]:
        app.add_menu_action(name, action)


LIVED, STOREY, DUMP = (f"menu extension:probe:{i}" for i in range(3))


def model(path):
    """The two-storey building of the sheet-set tests and 30 hand sheets."""
    from built_core.composition import Composicion
    from built_core.formats.igz import save_scene
    from built_core.history import InsertSheetCommand
    from tests.test_sheet_sets import building
    b = building()
    for n in range(30):
        sheet = Composicion()
        sheet.name, sheet.number, sheet.paper = (f"Detail {n + 1}" if n else "Site photos"), f"D-{n + 1:02d}", "A3"
        if n == 7:
            sheet.name = "Sketch without a title block"
        else:
            sheet.cajetin = sheet.default_cajetin()
        b.h.execute(InsertSheetCommand(sheet))
    save_scene(b.scene, str(path))


def launch(folder, steps, size="1440x900"):
    plugins = folder / "profile/data/built/plugins"
    plugins.mkdir(parents=True)
    (plugins / "probe.py").write_text(inspect.getsource(probe).replace("def probe(", "def setup("))
    studies = folder / "studies"
    studies.mkdir()
    recents = []
    for i in range(12):
        path = studies / f"Study {i + 1} of the long-named warehouse extension.built"
        if i % 4 != 3:
            path.write_bytes(b"")
        recents.append(str(path))
    (plugins / "config.json").write_text(json.dumps(dict(recents=recents, root=str(ROOT))))
    doc = folder / "lived.igz"
    model(doc)
    binary = os.getenv("BUILT_BINARY", ROOT / "rust/built_app/target/release/built")
    script = folder / "steps.txt"
    script.write_text("\n".join(["wait 1500", LIVED, "wait-open", "wait 1500", "menu sheets", "wait 2500",
                                 *steps, "quit", ""]))
    result = run([binary, str(doc), "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv", "--size", size,
                  "--script", script, "--shots", folder],
                 settings=folder / "profile", text=True, capture_output=True, timeout=300)
    output = result.stdout + result.stderr
    assert result.returncode == 0, output[-3000:]
    assert "Traceback" not in output, output[-3000:]
    dumps = plugins / "dump.jsonl"
    return [json.loads(line) for line in dumps.read_text().splitlines()] if dumps.exists() else []


def sheet(d, number):
    return next(s for s in d["sheets"] if s["number"] == number)


GENERATE = ["click 1294 72", "wait 6000"]


def test_generate_pick_record_issue_change_and_start_the_next_revision(tmp_path):
    steps = [*GENERATE, DUMP,
             # The view's row selects it; the sheet's row shows the record;
             # the view clicked on the paper, then the sheet's row again.
             "click 1265 202", "wait 1200", "click 1240 176", "wait 800", "click 605 396", "wait 800",
             "click 1240 176", "wait 800",
             # Issue P01… at the Revisions caption, its purpose, Enter.
             "click 1381 652", "wait 1200", "type For comment", "key enter", "wait 5000", DUMP,
             # The model: the ground floor's window erased.
             "click 245 20", "wait 600", "click 267 60", "wait 2500", "click 562 576", "wait 800",
             "key delete", "wait 1500", "click 245 20", "wait 600", "click 267 85", "wait 8000",
             "capture changed",
             # Start P02 at the caption (the banner moved it down), then ⌘Z.
             "click 1387 670", "wait 2500", DUMP, "key z cmd", "wait 2500", DUMP, "capture undone"]
    generated, issued, started, undone = launch(tmp_path, steps)
    assert [s["number"] for s in generated["sheets"] if s["set"]] == ["A-101", "A-102", "A-201", "A-202"]
    assert sheet(issued, "A-101")["revs"] == [["P01", True]]
    assert sheet(started, "A-101")["revs"] == [["P01", True], ["P02", False]]
    assert sheet(undone, "A-101")["revs"] == [["P01", True]]
    assert (tmp_path / "changed.png").is_file() and (tmp_path / "undone.png").is_file()


def test_a_view_held_by_hand_follows_again_and_a_rule_changes_its_template(tmp_path):
    steps = [*GENERATE, "click 1265 202", "wait 1200",
             # Scale typed in: held by hand (amber edge, Follow).
             "click 1328 615", "wait 300", "key a cmd", "type 1:50", "key enter", "wait 2500", DUMP,
             "capture held",
             "click 1407 615", "wait 2500", DUMP, "key z cmd", "wait 2500", DUMP,
             # Dimensions: Rooms switched on the template, then ⌘Z.
             "click 1263 845", "wait 2500", DUMP, "key z cmd", "wait 2500", DUMP]
    held, followed, back, rooms, undone = launch(tmp_path, steps)
    frame = lambda d, n: sheet(d, n)["frames"][0]
    assert frame(held, "A-101")["hand"] == {"scale_n": 50.0} and frame(held, "A-101")["scale"] == 50.0
    assert frame(followed, "A-101")["hand"] == {} and frame(followed, "A-101")["scale"] == 100.0
    assert frame(back, "A-101")["hand"] == {"scale_n": 50.0}
    plan = frame(rooms, "A-101")["template"]
    assert rooms["templates"][plan] == ["overall", "openings", "rooms"]
    assert frame(rooms, "A-102")["template"] == plan, "both plans follow the template that changed"
    assert undone["templates"][plan] == ["overall", "openings"]


def test_a_new_storey_is_offered_in_the_banner_and_updated_from_it(tmp_path):
    steps = [*GENERATE, STOREY, "wait 3000", DUMP, "capture banner",
             "click 1400 132", "wait 7000", DUMP, "key z cmd", "wait 3000", DUMP]
    offered, updated, undone = launch(tmp_path, steps)
    assert offered["pending"] == [["Level 2"]]
    assert "A-103" in [s["number"] for s in updated["sheets"]] and updated["pending"] == []
    assert "A-103" not in [s["number"] for s in undone["sheets"]] and undone["pending"] == [["Level 2"]]


def test_the_filter_finds_the_sheet_without_a_title_block_and_adds_one(tmp_path):
    steps = ["click 1188 102", "wait 300", "type title", "wait 1500", "click 1240 176", "wait 2500",
             "capture no-title-block", "click 1197 355", "wait 2500", DUMP, "key z cmd", "wait 2500", DUMP]
    added, undone = launch(tmp_path, steps)
    assert sheet(added, "D-08")["titleblock"] is True
    assert sheet(undone, "D-08")["titleblock"] is False


def test_a_short_window_wheels_to_a_hand_views_save_as_template(tmp_path):
    # A model view placed by hand on D-01 (the rail's first tool, a drag),
    # the mouse wheel over the inspector, Save as template, then ⌘Z.
    notches = [s for _ in range(6) for s in ("notch 960 500 -3", "wait 300")]
    steps = ["click 26 180", "wait 500", "drag 200 150 500 380", "wait 4000", "move 960 500", *notches,
             "capture wheeled", "click 865 574", "wait 2500", DUMP, "key z cmd", "wait 2500", DUMP]
    saved, undone = launch(tmp_path, steps, size="1100x640")
    [view] = sheet(saved, "D-01")["frames"]
    assert view["template"], "Save as template, reached by the wheel, made the view follow a new template"
    assert sheet(undone, "D-01")["frames"][0]["template"] == ""
