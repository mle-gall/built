# SPDX-License-Identifier: GPL-3.0-or-later
"""The demo-recording kit: beats compile to the app's own script steps with
repeatable human timing and play through the real input path; the
keystroke overlay shows what is played; V looks straight at a face."""
from __future__ import annotations

import json
import math
import os
from pathlib import Path

import pytest

from scripts.play_beat import BeatError, compile_beat, play

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / "docs/beats/box-and-cylinder.beat"
SCRIPT_VERBS = {"open", "wait", "move", "press", "release", "click", "key", "type", "menu",
                "notch", "capture", "state", "quit"}


def test_the_example_beat_compiles_to_script_steps():
    beat = compile_beat(EXAMPLE.read_text())
    assert beat.size == (1600, 1000)
    verbs = {s.split()[0] for s in beat.steps}
    assert verbs <= SCRIPT_VERBS, verbs - SCRIPT_VERBS
    # A blank model, then the overlay on, before the first key.
    assert beat.steps.index("key enter") < beat.steps.index("menu show_keystrokes") < beat.steps.index("key r")
    # Typing is one character at a time with a pause between.
    first = beat.steps.index("type 4")
    assert beat.steps[first + 1].startswith("wait ") and beat.steps[first + 2] == "type ;"
    # The pointer travels: many small moves between the clicks, not a jump.
    moves = [s for s in beat.steps if s.startswith("move ")]
    assert len(moves) > 100
    # The orbit is a middle-button drag.
    assert any(s.startswith("press ") and s.endswith(" middle") for s in beat.steps)


def test_a_beat_plays_the_same_every_time_and_a_seed_gives_another_take():
    text = EXAMPLE.read_text()
    assert compile_beat(text).steps == compile_beat(text).steps
    assert compile_beat(text, seed=3).steps != compile_beat(text).steps


def test_a_beat_with_a_mistake_says_where():
    with pytest.raises(BeatError, match="line 2"):
        compile_beat("pause 10\njump 1 2\n")
    with pytest.raises(BeatError):
        compile_beat("type 4 3\n")
    beat = compile_beat("model examples/a.built\nkeystrokes off\nkey r\n")
    assert "key enter" not in beat.steps and "menu show_keystrokes" not in beat.steps


def _states(stdout: str):
    return [json.loads(line.split(" ", 2)[2]) for line in stdout.splitlines()
            if line.startswith("[built] state ")]


def _binary():
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    if os.environ.get("BUILT_WINDOW_TESTS") != "1" or not binary.is_file():
        pytest.skip("requires the native window")
    return binary


@pytest.mark.window_size(1600, 1000)
def test_the_example_beat_draws_through_the_window_and_the_overlay_shows_it(tmp_path):
    binary = _binary()
    text = EXAMPLE.read_text().replace("key r                       # Rectangle",
                                       "key r\nstep state", 1)
    beat = compile_beat(text + "\nstep state\n")
    beat.steps = [s for s in beat.steps if not s.startswith("capture ")]
    result = play(beat, background=True, shots=None, quit_at_end=True, binary=binary, timeout=240)
    assert result.returncode == 0, result.stderr[-2000:]
    states = _states(result.stdout)
    armed, final = states[0], states[-1]
    assert armed["tool"] == "RectangleTool"
    assert ["R", "Rectangle", False] in armed["keystrokes"]
    # A box and a cylinder: the box's 6 faces less the covered top plus
    # the cylinder's sides and cap, all drawn by the tools.
    assert final["faces"] > 20 and final["errors"] == 0, final
    assert ["⇧Z", "", False] in final["keystrokes"] or final["keystrokes"] == []


@pytest.mark.window_size(1600, 1000)
def test_v_looks_straight_at_the_face_under_the_cursor(tmp_path):
    binary = _binary()
    beat = compile_beat("""
key r
click 640 520
point 820 600
type 4;3
key enter
key p
click 760 540
point 760 420
type 2.5
key enter
key space
point 700 500
step state
key v
pause 900
step state
""")
    result = play(beat, background=True, shots=None, quit_at_end=True, binary=binary, timeout=240)
    assert result.returncode == 0, result.stderr[-2000:]
    before, after = _states(result.stdout)[:2]     # (quit prints one more)
    assert before["camera_perspective"] and not after["camera_perspective"]
    fx, fy, fz = after["camera_forward"]
    # Square to a wall: level, along one of the box's horizontal axes.
    assert abs(fz) < 1e-6 and max(abs(fx), abs(fy)) == pytest.approx(1.0, abs=1e-6)
    # The world's up stays up on screen.
    assert after["camera_up_vector"][2] == pytest.approx(1.0, abs=1e-6)
    # The point under the cursor comes to the centre at the scale it had
    # (the distance becomes its depth).
    assert after["camera_distance"] < before["camera_distance"]
    assert ["V", "", False] in after["keystrokes"]
    assert not math.isnan(after["camera_distance"])


def test_a_beat_names_its_addons_and_the_player_installs_them_at_start(tmp_path):
    from scripts.play_beat import install_addons

    beat = compile_beat("addon steel-profiles-en steel-connections-en\naddon steel-profiles-en\npause 100\n")
    assert beat.addons == ["steel-profiles-en", "steel-connections-en"]
    assert all(not s.startswith("addon") for s in beat.steps)
    assert install_addons(tmp_path, []) is None
    plugin = install_addons(tmp_path, beat.addons)
    assert plugin == tmp_path / "data/built/plugins/beat_addons.py"
    assert sorted(p.name for p in (tmp_path / "addons").iterdir()) == [
        "steel-connections-en.builtpack", "steel-profiles-en.builtpack"]
    compile(plugin.read_text(), str(plugin), "exec")
    with pytest.raises(BeatError, match="unknown add-on"):
        install_addons(tmp_path, ["steel-profiles-xx"])


@pytest.mark.window_size(1600, 1000)
def test_a_steel_beat_starts_with_its_addons_in_my_library(tmp_path):
    binary = _binary()
    beat = compile_beat("addon steel-profiles-en steel-connections-en\npause 300\n")
    result = play(beat, background=True, shots=None, quit_at_end=True, binary=binary, timeout=120)
    assert result.returncode == 0, result.stderr[-2000:]
    import json
    from pathlib import Path
    rows = len(json.loads((Path(__file__).resolve().parents[1] / "addons/steel-profiles-en/pack.json").read_text())["rows"])
    assert f"add-on steel-profiles-en.builtpack: {rows} rows in My library" in result.stdout, result.stdout[-2000:]
    assert "add-on steel-connections-en.builtpack: " in result.stdout


def test_beats_chain_into_one_take_with_one_start_and_a_report_per_beat():
    from scripts.play_beat import compile_take, perf_table

    take = compile_take([("one", "size 1600 900\naddon steel-profiles-en\nkey r\n"),
                         ("two", "addon timber-joints\nkey p\n")], perf=True)
    assert take.size == (1600, 900)
    assert take.addons == ["steel-profiles-en", "timber-joints"]
    # One blank model at the start; each beat goes on from the one before.
    assert take.steps.count("key enter") == 1
    assert take.marks == ["one", "two"]
    assert take.steps.count("state") == 3
    assert take.steps.index("key r") < take.steps.index("key p")
    # Only the first beat opens a model or plays the Start page; sizes agree.
    with pytest.raises(BeatError, match="two line 1: only the first"):
        compile_take([("one", "key r\n"), ("two", "model examples/a.built\n")])
    with pytest.raises(BeatError, match="differs"):
        compile_take([("one", "size 1600 900\n"), ("two", "size 1600 1000\n")])
    start = compile_take([("one", "start page\nkey enter\n")])
    assert start.steps.count("key enter") == 1 and start.steps.index("menu show_keystrokes") < start.steps.index("key enter")
    # The report: one row per beat from the perf lines the state steps print.
    lines = "\n".join([
        '[built] perf {"frame_ms": {"n": 5, "median": 1, "p95": 2, "max": 3}, "span_ms": 900.0}',
        '[built] perf {"frame_ms": {"n": 60, "median": 4, "p95": 9, "max": 40}, '
        '"step_ms": {"n": 9, "median": 1, "p95": 1, "max": 120}, "span_ms": 4200.0}',
        '[built] perf {"frame_ms": {"n": 30, "median": 4, "p95": 6, "max": 12}, "span_ms": 2100.0}'])
    assert perf_table(take, lines) == [
        {"beat": "one", "seconds": 4.2, "frames": 60, "longest_ms": 120, "longest_in": "step_ms", "frame_p95_ms": 9},
        {"beat": "two", "seconds": 2.1, "frames": 30, "longest_ms": 12, "longest_in": "frame_ms", "frame_p95_ms": 6}]
