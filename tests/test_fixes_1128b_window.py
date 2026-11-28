# SPDX-License-Identifier: GPL-3.0-or-later
"""Fix batch 2026-11-28 (evening) in a real window, with real input, in a
lived-in profile (a dozen recent files, three of them gone):

- a new model's Sheets workspace draws its view (it stayed on "Updating the
  view…" with "capture rows may only change visibility and tint");
- a section drawn with the Cut tool (D on a member's face) cuts the member
  as soon as the Sketch workspace's Done is clicked, before any other
  pointer event.

Nothing is done through protocol verbs except reading the model back."""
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
    from pathlib import Path
    from built_core import Vec3, command_protocol as live
    from built_core.settings import settings

    folder = Path(__file__).parent
    config = json.loads((folder / "config.json").read_text())

    def lived():
        settings().setValue("home/recent_files", json.dumps(
            [{"path": p, "pinned": i < 2} for i, p in enumerate(config["recents"])]))

    def pixels():
        v = app.window._host.view
        offset = getattr(v, "chrome_offset", (0, 0))
        out = []
        for point in config["points"]:
            xy = v._world_to_pixel(Vec3(*point)) or (-10000, -10000)
            out.append([round(xy[0] + offset[0]), round(xy[1] + offset[1])])
        (folder / "pixels.json").write_text(json.dumps(out))

    def dump():
        rows = live.live_rows(app.scene)
        with (folder / "dump.jsonl").open("a") as stream:
            print(json.dumps({"rows": rows, "sheets": len(getattr(app.scene, "composiciones", []) or [])},
                             default=str), file=stream)

    for name, action in [("Lived", lived), ("Pixels", pixels), ("Dump", dump)]:
        app.add_menu_action(name, action)


LIVED, PIXELS, DUMP = (f"menu extension:probe:{i}" for i in range(3))


def launch(folder, steps, size="1440x900", points=()):
    plugins = folder / "profile/data/built/plugins"
    if not plugins.exists():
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
        (plugins / "config.json").write_text(json.dumps(dict(recents=recents, points=list(points))))
    binary = os.getenv("BUILT_BINARY", ROOT / "rust/built_app/target/release/built")
    script = folder / "steps.txt"
    script.write_text("\n".join(["wait 500", LIVED, "wait 200", *steps, "quit", ""]))
    result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv", "--size", size,
                  "--script", script, "--shots", folder],
                 settings=folder / "profile", text=True, capture_output=True, timeout=180)
    assert result.returncode == 0, result.stderr[-3000:]
    return result.stdout + result.stderr, plugins


def test_a_new_models_sheet_draws_its_view(tmp_path):
    output, _ = launch(tmp_path, ["menu new", "wait 800", "menu sheets", "wait 2500", "capture sheet"])
    assert "capture rows may only change" not in output, output[-3000:]
    assert "Traceback" not in output, output[-3000:]
    assert (tmp_path / "sheet.png").is_file()


def test_a_section_drawn_with_the_cut_tool_cuts_at_done(tmp_path):
    # A Slab preset by two corners (iso view of a new model), then the Cut
    # tool: the slab, D over its top face, a rectangle inside it, Done.
    steps = ["menu new", "wait 800",
             "tool sweep", "wait 150", "key l", "wait 300", "type Slab", "wait 300", "key enter", "wait 300",
             "move 520 560", "click 520 560", "move 760 640", "wait 200", "click 760 640", "wait 500",
             "key escape", "wait 300",
             "tool cut", "wait 300", "move 640 600", "wait 400", "click 640 600", "wait 400",
             "move 646 606", "wait 300", "key d", "wait 1000",
             "type r", "move 640 420", "click 640 420", "move 760 480", "wait 200", "click 760 480", "wait 300",
             "click-command sketch_done", "wait 150", DUMP, "wait 300", DUMP]
    output, plugins = launch(tmp_path, steps)
    assert "Traceback" not in output, output[-3000:]
    at_done, later = [json.loads(line) for line in (plugins / "dump.jsonl").read_text().splitlines()]
    sweeps = [r for r in at_done["rows"] if r["kind"] == "sweep"]
    cuts = [r for r in at_done["rows"] if r["kind"] == "cut"]
    sections = [r for r in at_done["rows"] if r["kind"] == "sketch"]
    assert len(sweeps) == 1 and len(sections) == 1, at_done
    # The cut is there at Done, on the slab, by the drawn section.
    assert len(cuts) == 1, at_done
    assert cuts[0]["owner"] == sweeps[0]["owner"] and cuts[0]["cutter"] == {"section": sections[0]["uid"]}
    assert cuts[0]["state"] == "ok"
    assert [r["uid"] for r in later["rows"] if r["kind"] == "cut"] == [cuts[0]["uid"]]
