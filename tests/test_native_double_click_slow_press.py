# SPDX-License-Identifier: GPL-3.0-or-later
"""A double click whose first press is slow to handle is still a double click.

The window counted the double-click interval from when it began handling the
first press. A first press that took longer than the interval (the first
selection of a component on a loaded machine) turned the second press of a
quick double click into a single click, and test_native_input_ownership
failed about once in ten runs under load. Here a plugin's pickable makes
every press take longer than the interval, deterministically."""
import json
import os
import sys
from pathlib import Path

import pytest

from scripts.isolated_launch import run

ROOT = Path(__file__).resolve().parents[1]

SLOW = '''
import time

def setup(app):
    # Asked before the model's geometry on every pick: longer than the
    # double-click interval (0.5 s), and never a hit.
    def pick(viewport, px, py):
        time.sleep(0.7)
        return None
    app.add_pickable(pick=pick)
'''


@pytest.mark.window
@pytest.mark.window_size(1280, 800)
@pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")
def test_a_slow_first_press_still_makes_a_double_click(tmp_path):
    binary = Path(os.getenv("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    if sys.platform != "darwin" or not binary.is_file():
        pytest.skip("requires the macOS release shell")
    run([sys.executable, ROOT / "tests/fixtures/shell/make_kinds.py", tmp_path], check=True)
    plugins = tmp_path / "profile/data/built/plugins"
    plugins.mkdir(parents=True)
    (plugins / "slow_pick.py").write_text(SLOW)
    script = tmp_path / "steps.txt"
    # The Door component, as in input-ownership.txt.
    script.write_text("wait 550\ndouble 649 545\nstate\nquit\n")
    result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv",
                  "--size", "1280x800", "--script", script, tmp_path / "kinds.built"],
                 settings=tmp_path / "profile", text=True, capture_output=True, check=True, timeout=90)
    output = result.stdout + result.stderr
    states = [json.loads(line.removeprefix("[built] state ")) for line in output.splitlines()
              if line.startswith("[built] state ")]
    assert states and states[0]["errors"] == 0, output
    assert states[0]["edit_group"] == "Door", output
