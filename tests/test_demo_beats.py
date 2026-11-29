# SPDX-License-Identifier: GPL-3.0-or-later
"""What the garage demo beats (docs/beats/garage/) needed from the app,
each as a general behaviour: the site map starts on the region and Enter searches
typed coordinates; a deck plate is a preset of the extrusion sweep; a size
typed with its series finds that size in the Sweep pickers; the beats
themselves compile and chain into one take."""
from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

from built_core import command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from scripts.play_beat import compile_take, play
from tests import addon_cases
from tests.test_live_recipes import apply
from tests.test_settings_sheet import win  # noqa: F401  (the settings sheet's window fixture)

ROOT = Path(__file__).resolve().parents[1]
GARAGE = sorted((ROOT / "docs/beats/garage").glob("*.beat"))


def preset(name):
    return next(p for p, _ in live.preset_catalog(None) if p["name"] == name)


def test_the_chequer_plate_deck_is_an_extrusion_preset_of_the_steel_pack():
    from built_core.solids import solid_volume

    row = next(r for r in addon_cases.rows("steel-connections-en") if r["name"] == "Chequer plate")
    assert row["primitive"] == "sweep" and row["values"]["depth"] == 8
    assert row["record"]["class"] == "IfcPlate" and row["locks"]["class"] == "fixed"
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=[row])
    apply(h, "create_sweeps", sweeps=[dict(preset_uid=row["uid"], attachment="bottom_left",
                                           profile=dict(library="basic/flat", params=dict(width=3000, height=2500)),
                                           path=dict(points=[[0, 0, 2.4]], dir=[0, 0, 1]))])
    deck = scene.groups[-1]
    assert deck.ifc["class"] == "IfcPlate" and deck.name == "CP-1"
    assert solid_volume(deck) == pytest.approx(3 * 2.5 * 0.008)


def test_site_placement_starts_on_the_region_and_enter_searches_typed_coordinates(win, monkeypatch):
    from tests.test_settings_sheet import act, frame, site_act
    from georef import tile_fetcher

    monkeypatch.setattr(tile_fetcher.TileFetcher, "request", lambda *a: None)
    win.open_preferences(page="location")
    frame(win)
    opened = act(win, "b", "add_location")
    assert opened["id"] == "site-placement"
    # Enter in the address field runs Search (large_sheet.rs enter_verbs).
    assert opened["enter_verbs"] == {"site_query": "site_search"}
    zoom = lambda sheet: next(b["map"]["zoom"] for b in sheet["content"]["blocks"] if b.get("kind") == "map")
    # No location yet: the whole region, not a street of the sun's default place.
    assert zoom(opened) <= 6
    site_act(win, "v", "site_query", "45.1885, 5.7245")
    searched = site_act(win, "verb", "site_search")
    assert zoom(searched) >= 18


def test_the_garage_beats_compile_and_chain_into_one_take():
    assert [p.stem for p in GARAGE] == ["01-blank-start", "03-footing-slab-walls", "04-roof-trusses",
                                        "05-steel-mezzanine", "10-handover", "11-blender"]
    take = compile_take([(p.stem, p.read_text()) for p in GARAGE], perf=True)
    assert take.size == (1600, 900) and take.start_page
    assert take.addons == ["steel-profiles-en", "steel-connections-en", "timber-joints"]
    assert take.marks == [p.stem for p in GARAGE]
    # The Start page is played, not skipped: no Enter before the overlay.
    assert take.steps.index("menu show_keystrokes") < take.steps.index("key enter")


def _binary():
    binary = Path(os.environ.get("BUILT_BINARY", ROOT / "rust/built_app/target/release/built"))
    if os.environ.get("BUILT_WINDOW_TESTS") != "1" or not binary.is_file():
        pytest.skip("requires the native window")
    return binary


def _states(stdout):
    return [json.loads(line.split(" ", 2)[2]) for line in stdout.splitlines() if line.startswith("[built] state ")]


@pytest.mark.window_size(1600, 900)
def test_a_size_typed_with_its_series_is_picked_in_both_sweep_pickers(tmp_path):
    binary = _binary()
    beat = compile_take([("pick", """size 1600 900
addon steel-profiles-en
click 94 146
key l
type hea2
pause 300
key enter
pause 300
step state
key l
type ipe2
pause 300
key enter
pause 300
step state
""")])
    result = play(beat, background=True, shots=None, quit_at_end=True, binary=binary, timeout=240)
    assert result.returncode == 0, result.stderr[-2000:]
    assert "error" not in "\n".join(l for l in result.stdout.splitlines() if l.startswith("[built] error"))
    hea, ipe = _states(result.stdout)[:2]
    # "hea2" in the presets picker: HEA 200; then L lists the armed item's
    # types, where "ipe2" (another series) still finds IPE 200.
    assert "HEA 200" in hea["sweep_chip"], hea["sweep_chip"]
    assert "IPE 200" in ipe["sweep_chip"], ipe["sweep_chip"]
