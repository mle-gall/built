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


@pytest.mark.skipif(not os.environ.get("BUILT_PERF"), reason="release performance budget")
def test_private_rebuild_with_large_master_and_driven_sweep():
    import numpy as np
    from built_core.group import Group

    scene = Scene()
    history = History(scene)
    master = Group(name="Grid")
    # 250 x 200 adjacent quads share their mesh between the private previews.
    cells = np.indices((250, 200)).reshape(2, -1).T
    xy = cells[:, None, :] + np.array([[0, 0], [1, 0], [1, 1], [0, 1]])
    points = np.zeros((len(cells), 4, 3))
    points[:, :, :2] = xy / 1000
    master.mesh.add_faces_bulk(points.reshape(-1, 3), [4] * len(cells), [1] * len(cells))
    assert len(master.mesh.faces) == 50_000
    scene.kept_components.append(master)
    t = bench()
    t["values"]["master"] = master.uid
    t["values"]["contents"] = [
        t["values"]["contents"][0],
        dict(key="rail", name="Rail", sweep={"profile": {"family": "rectangle", "params": {"width": 40, "height": 20}}},
             path={"points": [[0, 0, 0], [1, 0, 0]]}, fields={"length": "W"}),
    ]
    copy = place(history, t, "1200")
    session = live.template_edit_begin(history, copy)
    start = perf_counter()
    result = live.template_edit_op(session, dict(op="part_field", key="rail", field="length", value="=W + 100"))
    elapsed = perf_counter() - start
    assert len(result["preview"].children[0].mesh.faces) == 50_000
    assert len(result["preview"].children[-1].mesh.faces) > 0
    print("Private rebuild with 50,000 faces, box and driven sweep (ms)", round(elapsed * 1000, 2))
    assert elapsed < 0.016
    live.template_edit_cancel(session)


@pytest.mark.perf
@pytest.mark.skipif(not os.environ.get("BUILT_PERF"), reason="release performance budget")
def test_derive_roles_when_grouping_500_members_on_the_ride(tmp_path):
    from statistics import median

    from built_core.history import MakeNestedGroupCommand
    from formats import igz
    from tests.test_big_model_budgets import big_model
    from tests.test_live_recipes import apply
    from tests.test_member_roles import member

    scene = Scene()
    igz.load_into(scene, big_model(tmp_path / "ride.built"))
    history = History(scene)
    existing = {g.uid for g in scene.groups}
    sweep = member((0, 0, 0), (0, 1, 0))
    sweeps = [dict(sweep, path={"points": [[i, 0, 0], [i, 1, 0]]}) for i in range(500)]
    apply(history, "create_sweeps", sweeps=sweeps)
    ids = [g.uid for g in scene.groups if g.uid not in existing]
    template = next(p for p, _ in live.preset_catalog(scene) if p["name"] == "Stair")
    times = {"group": [], "adopt": []}
    for trial in range(6):
        for action in (("adopt", "group") if trial % 2 else ("group", "adopt")):
            members = [scene.resolve_occurrence([uid]) for uid in ids]
            group = MakeNestedGroupCommand([], [], members)
            start = perf_counter()
            if action == "adopt":
                assert live.template_adopt(history, template["uid"], ids)["ok"]
            else:
                history.execute(group)
            elapsed = (perf_counter() - start) * 1000
            if trial:
                times[action].append(elapsed)
            if action == "adopt":
                assert all(g.ifc.get("object_type") == "TREAD" for g in members)
            apply(history, "undo")
    grouped, adopted = median(times["group"]), median(times["adopt"])
    print(f"500 members on the ride: group {grouped:.2f} ms, adopt {adopted:.2f} ms")
    assert adopted - grouped < 10
