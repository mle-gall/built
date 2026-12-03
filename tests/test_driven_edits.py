# SPDX-License-Identifier: GPL-3.0-or-later
"""Hand-edited recipe outputs survive source edits until Follow source."""
import pytest
from built_core import command_protocol as cp
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests.test_audit_modelling import PLATE, _over
from tests.test_live_recipes import apply, box, setup_groups
from tests.test_live_repeat import repeat
from tests.test_member_roles import member
from tests.test_presets_1129 import _place_along, _walls


@pytest.mark.parametrize("kind", ["Slab", "Plate", "Strip footing"])
def test_hand_outline_and_follow_source(kind, tmp_path):
    scene = Scene()
    history = History(scene)
    if kind == "Plate":
        cp.live_seed_presets(scene, [PLATE])
        apply(history, "create_sweeps", sweeps=[
            member((x, 0, 3), (x, 5, 3)) for x in (0, 2)])
        supports = list(scene.groups)
        part = _over(history, cp.live_over_members(scene, [g.uid for g in supports]))
    else:
        supports = _walls(history, [[0, 0, 0], [0, 4, 0], [6, 4, 0], [6, 0, 0]])
        part = _place_along(history, supports[0].uid, kind, "inner")
    uid = part.uid

    def outline(doc):
        row = cp.live_sweep(doc, uid)
        if kind == "Strip footing":
            return row["path"]["points"]
        return next(r["curves"] for r in cp.live_rows(doc) if r["uid"] == row["profile"]["sketch"])

    row = cp.live_sweep(scene, uid)
    if kind == "Strip footing":
        row["path"]["points"][0][0] += .25
        apply(history, "live_set", row=row)
    else:
        sketch = next(r for r in cp.live_rows(scene) if r["uid"] == row["profile"]["sketch"])
        sketch["curves"][0]["a"][0] += 250
        sketch["curves"][-1]["b"] = sketch["curves"][0]["a"]
        apply(history, "sketch_commit", row=sketch)
    manual = outline(scene)
    assert "outline" in cp.live_sweep(scene, uid)["manual"]
    apply(history, "move_placements", placements=[supports[-1].uid], delta=[.8, .2, 0])
    assert outline(scene) == manual
    apply(history, "delete_placements", placements=[supports[-1].uid])
    assert cp.live_sweep(scene, uid)["manual"]["outline"]["review"]
    assert outline(scene) == manual
    apply(history, "undo")
    path = tmp_path / "edited.built"
    igz.save_scene(scene, path)
    opened = Scene()
    igz.load_into(opened, path)
    assert "outline" in cp.live_sweep(opened, uid)["manual"]
    assert outline(opened) == manual
    apply(history, "live_set", row=dict(cp.live_sweep(scene, uid), driven_edit={"follow": "outline"}))
    assert outline(scene) != manual
    apply(history, "undo")
    assert outline(scene) == manual and "outline" in cp.live_sweep(scene, uid)["manual"]


def test_copy_position_conflict_and_recovery(tmp_path):
    scene, history, (source,) = setup_groups(1)
    apply(history, "live_set", row=box(source))
    rule = repeat(source)
    apply(history, "live_set", row=rule)
    assembly = scene.groups[-1]
    copy = assembly.children[-1]
    apply(history, "move_placements", placements=[copy.uid], delta=[0, .3, 0])
    position = copy.xform.data()[12:15]
    assert position == pytest.approx([2, .3, 0])
    stale = cp.live_repeat(scene, copy.uid)
    apply(history, "live_set", row=dict(stale, driven_edit={"set_position": {"copy": copy.uid, "position": [2, .4, 0]}}))
    position = [2, .4, 0]
    apply(history, "live_set", row=dict(stale, rule={"divide": 5}))
    assert assembly.children[3].xform.data()[12:15] == pytest.approx(position)
    apply(history, "live_set", row=dict(rule, rule={"divide": 2}))
    conflict = cp.live_repeat(scene, assembly.uid)
    assert conflict["manual"][copy.uid]["review"]
    assert [g.xform.data()[12] for g in assembly.children] == pytest.approx([1., 2.])
    path = tmp_path / "station-needs-review.built"
    igz.save_scene(scene, path)
    opened = Scene()
    igz.load_into(opened, path)
    assert cp.live_repeat(opened, assembly.uid)["manual"] == conflict["manual"]
    apply(history, "live_set", row=rule)
    assert cp.live_repeat(scene, assembly.uid)["state"] == "edit_needs_review"
    assert assembly.children[-1].xform.data()[12:15] == pytest.approx([2, 0, 0])
    apply(history, "live_set", row=dict(rule, driven_edit={"use_saved_position": copy.uid}))
    assert assembly.children[-1].xform.data()[12:15] == pytest.approx(position)
    apply(history, "undo")
    apply(history, "live_set", row=dict(rule, driven_edit={"follow": copy.uid}))
    assert assembly.children[-1].xform.data()[12:15] == pytest.approx([2, 0, 0])
    apply(history, "undo")
    assert cp.live_repeat(scene, assembly.uid)["manual"][copy.uid]["review"]
