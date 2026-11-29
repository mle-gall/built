# SPDX-License-Identifier: GPL-3.0-or-later
"""Presets leftovers (fix/presets-1129): the Steel template's upright
Column, slabs and strip footings along a run of walls, extrusions exported
as solids, no stray face under a slab, stair roles by assembly."""
from built_core import command_protocol as cp
from built_core import structure
from built_core.history import History
from built_core.scene import Scene
from tests.test_live_recipes import apply
from tests.test_member_roles import VERTICAL, HORIZONTAL, member


def steel_model(seed=True):
    from built_render import wgpu_start as ws
    scene = Scene()
    t = next(t for t in ws.TEMPLATES if t[0] == "steel")
    assert ws.apply_structure(scene, t[3], t[4], t[6])
    if seed:
        cp.live_seed_presets(scene, t[7])
    return scene, History(scene)


def new_groups(scene, before):
    return [g for g in scene.groups if g.uid not in before]


# ---- 7. The Column preset -----------------------------------------------------------------

def test_the_steel_template_starts_with_an_upright_column_on_the_profile_in_hand():
    scene, history = steel_model()
    catalog = {p["name"]: (p, source) for p, source in cp.preset_catalog(scene)}
    column, source = catalog["Column"]
    assert source == "model"  # This model, seeded by the template
    assert column["values"]["direction"] == "vertical"
    assert "profile" not in column["values"]  # it acts on the profile in hand
    # Seeding is where the document starts: no undo step.
    assert not history.undo_stack
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[dict(member(*VERTICAL), preset_uid=column["uid"])])
    g, = new_groups(scene, before)
    # Named by its profile, filed by its role, the profile kept.
    assert g.name == "HEA 200"
    assert g.ifc["class"] == "IfcColumn" and g.ifc.get("predefined_type") == "COLUMN"
    assert structure.node_of(g) == "steel.columns"
    row = cp.live_sweep(scene, g.uid)
    assert row["preset_uid"] == column["uid"] and row["profile"]["type"]["name"] == "HEA 200"


def test_a_beam_is_the_sweep_as_it_was():
    scene, history = steel_model()
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[member(*HORIZONTAL)])
    g, = new_groups(scene, before)
    assert g.ifc["class"] == "IfcBeam" and structure.node_of(g) == "steel.beams"


def test_a_preset_direction_must_be_known():
    import pytest
    scene, _ = steel_model(seed=False)
    with pytest.raises(Exception):
        cp.live_seed_presets(scene, [{"uid": "5c01a0000000c01b", "name": "Odd", "pack": "", "primitive": "sweep", "rev": 1,
                                      "values": {"direction": "sideways"}, "record": {"class": "IfcMember"}, "locks": {}}])
