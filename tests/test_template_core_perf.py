# SPDX-License-Identifier: GPL-3.0-or-later
"""Release budgets for editing a populated synthetic template."""
import os
from time import perf_counter

import pytest

from built_core import command_protocol as live
from built_core.group import copy_group
from built_core.history import History
from built_core.scene import Scene
from tests.test_parametric_components import bench, place


@pytest.mark.skipif(not os.environ.get("BUILT_PERF"), reason="release performance budget")
def test_edit_2000_copies_40_value_sets():
    scene = Scene()
    history = History(scene)
    t = bench()
    t["values"]["contents"] = t["values"]["contents"][:1]
    t["values"]["params"].append(dict(key="thickness", kind="length", expr=40))
    t["values"]["contents"][0]["box"]["size"][2] = "thickness"
    t["types"]["rows"] = [
        {"id": str(i), "values": {"W": 1200 + i * 10, "D": 700, "H": 900}} for i in range(40)
    ]
    originals = [place(history, t, str(i)) for i in range(40)]
    scene.groups.extend([copy_group(g) for g in originals for _ in range(49)])
    assert len(scene.groups) == 2000
    s = live.template_edit_begin(history, originals[0])
    start = perf_counter()
    live.template_edit_op(s, {"op": "param_set", "key": "thickness", "value": {"expr": 45}})
    op = perf_counter()
    assert all(c["reason"] is None for c in live.template_try(s))
    tried = perf_counter()
    live.template_preview(s, "1")
    preview = perf_counter()
    assert len(live.template_layout(s, 0, 8)) == 8
    layout = perf_counter()
    assert live.template_edit_done(s)["ok"]
    done = perf_counter()
    times = dict(op=op-start, try_all=tried-op, preview=preview-tried, first_eight=layout-preview, done=done-layout)
    print("Template core milliseconds", {k: round(v * 1000, 2) for k, v in times.items()})
    assert times["op"] < 0.016
    assert times["try_all"] < 0.005
    assert times["preview"] < 0.016
    assert times["first_eight"] < 0.05
    assert times["done"] < 0.15
