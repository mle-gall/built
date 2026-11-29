# SPDX-License-Identifier: GPL-3.0-or-later
"""Generality audit, modelling lane (docs/audit/modelling.md): concepts
that were special cases of one preset or one profile."""
import pytest
from built_core import command_protocol as cp
from built_core.history import History
from built_core.scene import Scene
from tests.test_live_recipes import apply
from tests.test_presets_1129 import _bounds, _place_along, _preset, _walls, new_groups


def _wall_type(scene, name="Wall type", width=250):
    """A wall preset on a Rectangular section, as a pack's wall type or a
    user's own would be: the class says wall, the profile says nothing."""
    uid = "a0d17a11a0d17a11"
    cp.live_seed_presets(scene, [{"uid": uid, "name": name, "pack": "", "primitive": "sweep", "rev": 1,
                                  "values": {"profile": {"library": "basic/rectangle", "family": "rectangle",
                                                         "params": {"width": width, "height": 2700, "web": 0, "flange": 0}},
                                             "attachment": "bottom_left"},
                                  "record": {"class": "IfcWall", "predefined_type": "STANDARD"},
                                  "naming": "", "node": "", "locks": {"class": "fixed"}}])
    return uid


# ---- M1. A wall is its class, not its profile ----------------------------------------------

def test_walls_drawn_with_any_section_classed_as_walls_make_a_run_and_take_no_role():
    scene = Scene()
    history = History(scene)
    uid = _wall_type(scene)
    pts = [[0, 0, 0], [0, 4, 0], [6, 4, 0], [6, 0, 0], [0, 0, 0]]
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[dict(preset_uid=uid, path=dict(points=[a, b])) for a, b in zip(pts, pts[1:])])
    walls = new_groups(scene, before)
    assert len(walls) == 4
    run = cp.live_wall_run(scene, walls[1].uid)
    assert run and run["closed"] and len(run["members"]) == 4
    # No member role: walls keep their class (a beam's role would make
    # the horizontal ones IfcBeam).
    assert all(w.ifc["class"] == "IfcWall" for w in walls)
    # A slab within them and a footing under them, as with the Wall profile.
    inner = _place_along(history, walls[0].uid, "Slab", "inner")
    outer = _place_along(history, walls[0].uid, "Slab", "outer")
    (ilo, ihi), (olo, ohi) = _bounds(inner), _bounds(outer)
    # The faces are the section's 250 mm apart.
    assert (ohi[0] - olo[0]) - (ihi[0] - ilo[0]) == pytest.approx(0.5)
    foot = _place_along(history, walls[0].uid, "Strip footing")
    assert cp.live_sweep(scene, foot.uid)["profile"]["params"]["width"] == pytest.approx(250 + 300)


def test_a_wall_profile_reclassed_as_a_beam_is_no_wall():
    scene = Scene()
    history = History(scene)
    walls = _walls(history, [[0, 0, 0], [0, 4, 0], [6, 4, 0]], closed=False)
    assert cp.live_wall_run(scene, walls[0].uid)["kind"] == "wall"
    ifc = dict(walls[0].ifc)
    ifc["class"] = "IfcBeam"
    walls[0].ifc = ifc
    # Now a run of beams of its own, no longer one of the walls'.
    run = cp.live_wall_run(scene, walls[0].uid)
    assert run["kind"] == "IfcBeam" and len(run["members"]) == 1
    assert cp.live_wall_run(scene, walls[1].uid)["members"] == [cp.live_sweep(scene, walls[1].uid)["uid"]]


# ---- M6. A strip footing follows the slab it goes under -------------------------------------

def test_a_strip_footing_under_a_slab_follows_the_slab_in_the_same_step():
    from tests.test_slab_footing_presets import slab
    scene = Scene()
    history = History(scene)
    s = slab(history, width=8000, height=6000)  # top at z 0, 200 deep
    walls = _walls(history, [[0.5, -0.5, 0], [0.5, -5.5, 0], [7.5, -5.5, 0], [7.5, -0.5, 0]])
    foot = _place_along(history, walls[0].uid, "Strip footing")
    assert _bounds(foot)[1][2] == pytest.approx(-0.2)
    row = cp.live_sweep(scene, foot.uid)
    assert [r["sweep"] for r in row["path"]["along"]["under"]] == [cp.live_sweep(scene, s.uid)["uid"]]
    # The slab made 300 deep: the footing goes down with it, one undo.
    slab_row = cp.live_sweep(scene, s.uid)
    slab_row["path"]["depth"] = 300
    steps = len(history.undo_stack)
    apply(history, "live_set", row={k: v for k, v in slab_row.items()
                                    if k not in ("cut_rows", "parent_frame", "profile_name", "resolved_points", "owner_frame")})
    assert len(history.undo_stack) == steps + 1
    lo, hi = _bounds(foot)
    assert hi[2] == pytest.approx(-0.3) and lo[2] == pytest.approx(-0.55)
    apply(history, "undo")
    assert _bounds(foot)[1][2] == pytest.approx(-0.2)


# ---- M5. Upright is the Sweep's mode; the Steel template seeds no Column --------------------

def test_the_steel_template_seeds_no_column_and_a_vertical_member_is_a_column_by_its_role():
    from tests.test_member_roles import VERTICAL, member
    from tests.test_presets_1129 import steel_model
    scene, history = steel_model()
    assert "Column" not in {p["name"] for p, _ in cp.preset_catalog(scene)}
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[member(*VERTICAL)])
    g, = new_groups(scene, before)
    assert g.ifc["class"] == "IfcColumn" and g.ifc.get("predefined_type") == "COLUMN"


# ---- M4. A Repeat of several objects ---------------------------------------------------------

def test_a_move_copy_of_several_objects_and_loose_lines_becomes_one_repeat_in_one_step():
    from built_core.group import Group
    from built_core.mesh import Mesh
    from tests.test_move_copy import V, _Vp, _ctx
    from built_core import Input
    from tools.move import MoveTool
    scene = Scene()
    parts = []
    for i in range(2):
        mesh = Mesh()
        mesh.add_face([V(i, 0), V(i + 0.2, 0), V(i + 0.2, 1), V(i, 1)])
        parts.append(Group(mesh, name=f"Member {i}"))
    scene.groups.extend(parts)
    line = scene.mesh.add_edge(V(0, 0), V(1.2, 0))
    scene.select([*parts, line])
    vp = _Vp(scene)
    tool = MoveTool()
    tool.on_click(_ctx(vp, 0, 0))
    tool.on_key(vp, Input.Key_Control, Input.NoModifier)
    tool.on_click(_ctx(vp, 0, 3))
    assert vp.history.last_error is None
    steps = len(vp.history.undo_stack)
    assert tool.on_array_value(vp, 3, "/")
    # One step: the source wrapped in a group and repeated.
    assert len(vp.history.undo_stack) == steps
    rows = [r for r in cp.live_rows(scene) if r["kind"] == "repeat"] if hasattr(cp, "live_rows") else None
    sources = [g for g in scene.groups if {c.uid for c in g.children} >= {p.uid for p in parts}]
    assert len(sources) == 1, [g.name for g in scene.groups]
    assert not scene.mesh.edges, "the loose line went into the source"
    if rows is not None:
        assert len(rows) == 1 and rows[0]["source"] == sources[0].uid
    vp.history.undo()
    assert {p.uid for p in parts} <= {g.uid for g in scene.groups}
    assert len(scene.mesh.edges) == 1


# ---- M2, M3. Runs of any member kind; a plate over members ---------------------------------

PLATE = {"uid": "a0d17a11a0d1b1a7", "name": "Deck plate", "pack": "", "primitive": "sweep", "rev": 1,
         "values": {"profile": {"library": "basic/flat", "params": {"width": 3000, "height": 2000}},
                    "attachment": "bottom_left", "depth": 8},
         "record": {"class": "IfcPlate", "predefined_type": "SHEET"}, "naming": "", "node": "", "locks": {"class": "fixed"}}


def _over(history, run):
    """What the Sweep tool sends for a plate over picked members."""
    corners = run["faces"]["over"]
    o = corners[0]
    xy = [[(c[0] - o[0]) * 1000, (c[1] - o[1]) * 1000] for c in corners]  # dir +Z: across X, up Y
    curves = [dict(id=i + 1, kind="line", a=xy[i], b=xy[(i + 1) % len(xy)]) for i in range(len(xy))]
    members = [{"sweep": m, "at": "start"} for m in run["members"]]
    spec = dict(preset_uid=PLATE["uid"], attachment="origin",
                path=dict(points=[o], depth=8, dir=[0, 0, 1], along=dict(members=members, face="over", closed=run["closed"])),
                profile=dict(drawing=dict(name="Deck plate outline", use="profile", curves=curves, next_id=len(xy) + 1, origin=[0, 0])))
    before = {g.uid for g in history.scene.groups}
    apply(history, "create_sweeps", sweeps=[spec])
    g, = new_groups(history.scene, before)
    return g


def test_a_plate_over_two_beams_covers_their_footprints_at_their_top_and_follows_them():
    from tests.test_member_roles import member
    scene = Scene()
    history = History(scene)
    cp.live_seed_presets(scene, [PLATE])
    before = {g.uid for g in scene.groups}
    # Two HEA 200 beams 2.5 m apart, 5 m long, drawn on their axes at 2.4 m.
    apply(history, "create_sweeps", sweeps=[member((0, 0, 2.4), (0, 5, 2.4)), member((2.5, 0, 2.4), (2.5, 5, 2.4))])
    a, b = new_groups(scene, before)
    run = cp.live_over_members(scene, [a.uid, b.uid])
    assert run["noun"] == "beams" and len(run["members"]) == 2
    plate = _over(history, run)
    lo, hi = _bounds(plate)
    # Flange edge to flange edge (HEA 200 is 200 wide), end to end, on top.
    assert hi[0] - lo[0] == pytest.approx(2.5 + 0.2)
    assert hi[1] - lo[1] == pytest.approx(5)
    beam_top = _bounds(a)[1][2]
    assert lo[2] == pytest.approx(beam_top) and hi[2] == pytest.approx(beam_top + 0.008)
    assert plate.ifc["class"] == "IfcPlate"
    # Move one beam out: the plate widens in the same step; undo restores.
    steps = len(history.undo_stack)
    apply(history, "move_placements", placements=[b.uid], delta=[0.5, 0, 0])
    assert len(history.undo_stack) == steps + 1
    assert _bounds(plate)[1][0] - _bounds(plate)[0][0] == pytest.approx(3.0 + 0.2)
    apply(history, "undo")
    assert _bounds(plate)[1][0] - _bounds(plate)[0][0] == pytest.approx(2.7)


def test_a_ring_of_beams_is_a_run_with_faces_over_it():
    from tests.test_member_roles import member
    scene = Scene()
    history = History(scene)
    pts = [(0, 0, 3), (0, 4, 3), (6, 4, 3), (6, 0, 3), (0, 0, 3)]
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[member(p, q) for p, q in zip(pts, pts[1:])])
    beams = new_groups(scene, before)
    assert all(g.ifc["class"] == "IfcBeam" for g in beams)
    run = cp.live_wall_run(scene, beams[0].uid)
    assert run["kind"] == "IfcBeam" and run["noun"] == "beams"
    assert run["closed"] and len(run["members"]) == 4
    assert set(run["faces"]) == {"inner", "outer", "centre", "over"}
    assert all(c[2] == pytest.approx(run["top"]) for c in run["faces"]["over"])
