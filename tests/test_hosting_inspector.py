# SPDX-License-Identifier: GPL-3.0-or-later
"""The inspector's Hosted in and Hosted detail (docs/components.md §2a),
through the same actions the window sends: a class list, and the detail
a placed copy takes in its host (what it cuts)."""
from __future__ import annotations

import json

import pytest
from tests.shell_isolation import restore_shell_patches  # noqa: F401
import built_render
from built_core import command_protocol as live
from tests.test_hosted_role import box, template
from tests.test_hosting_any_host import FRONT, OPENING, RECESS, FITTING, junctions
from tests.test_sketch_rows import apply


def act(win, verb, value):
    built_render.inspector_action(win, win.view, json.dumps([verb, value]))


def test_hosted_detail_and_hosted_in_from_the_inspector(native_host):
    win = native_host.window
    scene, h = win.viewport.scene, win.viewport.history
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    g = live.component_copy(scene, template("00000000000000c7", "Socket box", "IfcOutlet", ["IfcWall"], (80, 50, 80)), None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 0, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    assert junctions(scene)[0]["detail"]["uid"] == OPENING
    act(win, "component.hosted_detail", {"owners": [g.uid], "detail": RECESS})
    assert junctions(scene)[0]["detail"]["uid"] == RECESS
    act(win, "component.hosted_detail", {"owners": [g.uid], "detail": FITTING})
    assert junctions(scene)[0]["detail"]["uid"] == FITTING and not wall.ifc.get("openings")
    # Hosted in: several classes at once; a wall brings its standard case.
    act(win, "component.host", {"owners": [g.uid], "hosts": ["IfcWall", "IfcBeam"]})
    assert g.ext["host_role"]["hosts"] == ["IfcWall", "IfcBeam", "IfcWallStandardCase"]
    act(win, "component.host", {"owners": [g.uid], "hosts": []})
    assert "host_role" not in g.ext
