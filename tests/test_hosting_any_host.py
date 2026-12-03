# SPDX-License-Identifier: GPL-3.0-or-later
"""Hosting, second pass (docs/components.md §2a): any element is a host,
and what a hosted copy does to its host is the hosted detail's (an
opening, a recess, or nothing), never the component's. A copy follows its
host; a host that is gone is reported, the copy is never moved elsewhere.
Test data only: boxes with classes, no trade content."""
import pytest

from built_core import Matrix4, command_protocol as live
from built_core.history import History
from built_core.protocol import queries
from built_core.scene import Scene
from built_core.solids import solid_volume
from formats import igz
from tests.test_hosted_role import box, template
from tests.test_sketch_rows import apply

OPENING, RECESS, FITTING = "8ccdd727386a50c6", "e3c5a0f1b2d40017", "f2b8d4e6a1c30958"
FRONT = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]


def junctions(scene):
    return [r for r in queries.live_rows(scene) if r["kind"] == "junction"]


def hanger():
    """A fitting taller than the beam it hangs on: 100 wide, 50 deep, 400 high."""
    return template("00000000000000c1", "Hanger", "IfcDiscreteAccessory", ["IfcBeam", "IfcColumn"], (100, 50, 400))


def hang(h, g, beam, x=1.0, z=-.1):
    """Onto the beam's front face (y = 0, facing -y), outside it: the copy
    sits in front of the face and runs past its top and bottom."""
    outline = [[x, 0, z], [x + .1, 0, z], [x + .1, 0, z + .4], [x, 0, z + .4]]
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[x, -.05, z],
          wall_host={"uid": beam.uid, "outline": outline, "normal": [0, -1, 0], "up": [0, 0, 1],
                     "sill": 0, "offset": 0, "flipped": False})


def world_min(g):
    m = g.xform
    pts = [m.map(v.position) if m is not None else v.position for v in g.mesh.vertices]
    for c in g.children or []:
        cm = c.xform if c.xform is not None else Matrix4()
        pts += [(m * cm if m is not None else cm).map(v.position) for v in c.mesh.vertices]
    return [round(min(getattr(p, a)() for p in pts), 6) for a in ("x", "y", "z")]


@pytest.mark.parametrize("placed", [True, False])
def test_a_fitting_on_a_beam_cuts_nothing_and_follows_its_beam(placed):
    scene = Scene()
    h = History(scene)
    beam = box(scene, "Beam", "IfcBeam", (4, .2, .3))
    if placed:
        beam.xform = Matrix4()  # swept member, or a box moved by its vertices
    before = solid_volume(beam)
    g = live.component_copy(scene, hanger(), None)
    hang(h, g, beam)
    assert solid_volume(beam) == pytest.approx(before), "nothing is cut"
    assert not (beam.ifc.get("openings") or []) and "opening_frame" not in (beam.ext or {})
    assert "fills" not in (g.ifc or {}), "it fills no opening"
    (j,) = junctions(scene)
    assert j["meeting"] == "hosted" and j["state"] == "ok" and j["detail"]["uid"] == FITTING
    assert j["params"]["offset"] == pytest.approx(-50, abs=1), "the copy stands 50 mm in front of the face"
    at = world_min(g)
    # The beam moves: the hanger follows; it turns: it turns with it.
    apply(h, "move_placements", placements=[beam.uid], delta=[0, 0, 1])
    assert world_min(g) == pytest.approx([at[0], at[1], at[2] + 1])
    apply(h, "rotate_selection", center=[0, 0, 0], axis=[0, 0, 1], angles=[90], placements=[beam.uid])
    moved = world_min(g)
    # (x, y) turns to (-y, x): the hanger in front of the face is now beside it.
    assert moved == pytest.approx([0, 1.0, at[2] + 1], abs=1e-6)
    assert junctions(scene)[0]["state"] == "ok"
    # The beam is deleted: the junction says so; the hanger stays where it is.
    apply(h, "delete_placements", placements=[beam.uid])
    assert world_min(g) == pytest.approx(moved)
    (j,) = junctions(scene)
    assert j["state"] == "lost" and j["reason"]["role"] == "host"
    assert live.hosted_details(scene, g.uid)["gone"] is True, "the inspector says the host is gone"
    # Moving the orphan does not fail and does not bind it to anything else.
    apply(h, "move_placements", placements=[g.uid], delta=[1, 0, 0])
    apply(h, "undo")
    apply(h, "undo")
    assert junctions(scene)[0]["state"] == "ok" and world_min(g) == pytest.approx(moved)
    # Removed with its copy: the junction goes, the beam stays whole.
    apply(h, "delete_placements", placements=[g.uid])
    assert not junctions(scene) and solid_volume(beam) == pytest.approx(before)


@pytest.mark.parametrize("cls", ["IfcPlate", "IfcCovering"])
def test_a_plate_and_a_covering_host_an_opening(cls):
    scene = Scene()
    h = History(scene)
    host = box(scene, "Host", cls, (2, .05, 1.2))
    before = solid_volume(host)
    t = template("00000000000000c2", "Grille", "IfcAirTerminal", [cls], (200, 50, 200), sill=400)
    g = live.component_copy(scene, t, None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[.5, 0, .4],
          wall_host={"uid": host.uid, "sill": .4, "offset": 0, "flipped": False})
    assert solid_volume(host) == pytest.approx(before - .2 * .2 * .05)
    (j,) = junctions(scene)
    assert j["detail"]["uid"] == OPENING and j["state"] == "ok"


def test_a_role_with_several_hosts_takes_the_detail_its_actual_host_takes():
    """The Library picks a detail for the first host it can (an opening in a
    wall); placed on a beam instead, the beam's rule wins: nothing is cut."""
    scene = Scene()
    h = History(scene)
    beam = box(scene, "Beam", "IfcBeam", (4, .2, .3))
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7), at=(0, 5, 0))
    t = template("00000000000000c3", "Box", "IfcJunctionBox", ["IfcWall", "IfcBeam"], (80, 50, 80))
    g = live.component_copy(scene, t, None)
    g.ext["junction"] = OPENING  # what the Library armed it with
    outline = [[1, 0, .1], [1.08, 0, .1], [1.08, 0, .18], [1, 0, .18]]
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 0, .1],
          wall_host={"uid": beam.uid, "outline": outline, "normal": [0, -1, 0], "up": [0, 0, 1],
                     "sill": .1, "offset": 0, "flipped": False})
    (j,) = junctions(scene)
    assert j["detail"]["uid"] == FITTING and not beam.ifc.get("openings")
    w = live.component_copy(scene, t, None)
    w.ext["junction"] = OPENING
    before = solid_volume(wall)
    apply(h, "place_group", template=w.uid, _pending=w, basis=FRONT, offset=[1, 5, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .2)


def recess_detail(cls):
    """A model detail naming the copy's class: a recess as deep as the copy."""
    return dict(uid="0000000000000ec1", name="Box recess", pack="", primitive="junction", rev=1, locks={},
                record={"class": "IfcElementAssembly"},
                values=dict(meeting="hosted", roles={"host": {}, "hosted": {}},
                            rule={"meeting": "hosted", "roles": {"host": {"class": ["IfcWall"]}, "hosted": {"class": [cls]}}},
                            contents=[{"key": "recess", "hosted_opening": True, "depth": "hosted.depth"}],
                            params=[]))


def test_a_recess_cuts_as_deep_as_its_detail_says_and_exports_as_a_recess(tmp_path):
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    before = solid_volume(wall)
    apply(h, "preset_update", rows=[recess_detail("IfcJunctionBox")])
    t = template("00000000000000c4", "Box", "IfcJunctionBox", ["IfcWall"], (80, 50, 80), sill=300)
    g = live.component_copy(scene, t, None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 0, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    (j,) = junctions(scene)
    assert j["detail"]["uid"] == "0000000000000ec1" and j["state"] == "ok"
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .05), "50 mm deep, not through"
    (entry,) = wall.ifc["openings"]
    assert entry["recess"] is True
    # The back face is whole: no hole through it.
    assert sum(len(f.holes) for f in wall.mesh.faces) == 1
    from formats.ifc.export import save_ifc
    path = tmp_path / "recess.ifc"
    save_ifc(scene, path)
    text = path.read_text()
    import re
    fill = re.search(r"(#\d+)\s*=\s*IFCJUNCTIONBOX\(", text).group(1)
    opening = re.search(r"(#\d+)\s*=\s*IFCOPENINGELEMENT\(", text).group(1)
    assert re.search(rf"IFCRELFILLSELEMENT\([^;]*,{opening},{fill}\);", text)
    assert ".RECESS." in text and ".OPENING." not in text


def test_the_hosted_detail_is_a_choice_and_decides_what_is_cut():
    """The inspector's Hosted detail: the details the host's class and the
    copy's take, each with what it cuts; another one is one step."""
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    before = solid_volume(wall)
    t = template("00000000000000c5", "Socket box", "IfcOutlet", ["IfcWall"], (80, 50, 80), sill=300)
    g = live.component_copy(scene, t, None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 0, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    info = live.hosted_details(scene, g.uid)
    cuts = {d["uid"]: d["cuts"] for d in info["details"]}
    assert info["detail"] == OPENING and info["host"] == "Wall"
    assert cuts[OPENING] == "opening" and cuts[RECESS] == "recess" and cuts[FITTING] == "none"
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .2)
    apply(h, "set_hosted_detail", placement=g.uid, detail=RECESS)
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .05)
    assert junctions(scene)[0]["detail"]["uid"] == RECESS
    apply(h, "set_hosted_detail", placement=g.uid, detail=FITTING)
    assert solid_volume(wall) == pytest.approx(before) and not wall.ifc.get("openings")
    (j,) = junctions(scene)
    assert j["detail"]["uid"] == FITTING and j["state"] == "ok"
    apply(h, "undo")
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .05)
    apply(h, "undo")
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .2)
    assert junctions(scene)[0]["detail"]["uid"] == OPENING
    apply(h, "redo")
    apply(h, "redo")
    # Saved and opened again: the copy is still linked, nothing cut.
    import tempfile, pathlib
    path = pathlib.Path(tempfile.mkdtemp()) / "fitting.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    (j,) = junctions(reopened)
    assert j["detail"]["uid"] == FITTING
    w = next(x for x in reopened.groups if x.name == "Wall")
    assert solid_volume(w) == pytest.approx(before)


def test_the_template_names_several_hosts_from_the_inspector():
    """Hosted in is a class list: the model's classes or the IFC
    vocabulary's, several at once; a wall brings its standard case."""
    from copy import deepcopy
    from tests.test_parametric_components import box_component, state
    scene = Scene()
    h = History(scene)
    g = box_component(scene, .08, .05, .08)
    live.component_make_parametric(h, g.uid)
    t = deepcopy(live.component_template(scene, state(g)["preset"]))
    t["values"]["roles"] = {"host": {"optional": True, "class": ["IfcBeam", "IfcPlate", "IfcCovering"]}}
    live.component_template_set(h, t)
    assert g.ext["host_role"]["hosts"] == ["IfcBeam", "IfcPlate", "IfcCovering"]
    info = live.component_info(scene, [g.uid])
    assert info["hosts"] == ["IfcBeam", "IfcPlate", "IfcCovering"]


def test_a_fitting_follows_a_swept_member_its_path_moves():
    """A member placed with the Sweep tool moves by its path: the fitting
    linked to it rides on the path's frame, not only on the placement."""
    from tests.test_sketch_rows import member
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member(dict(library="basic/timber"), ((0, 0, 1), (4, 0, 1)))])
    beam = scene.groups[0]
    beam.ifc["class"] = "IfcBeam"
    # Its face looking at -y, wherever the section put it.
    m = beam.xform if beam.xform is not None else Matrix4()
    face = next(f for f in beam.mesh.faces if m.mapVector(f.normal()).y() < -.99)
    pts = [m.map(v) for v in face.vertices]
    y, z0 = pts[0].y(), min(p.z() for p in pts)
    g = live.component_copy(scene, hanger(), None)
    outline = [[1, y, z0], [1.1, y, z0], [1.1, y, z0 + .4], [1, y, z0 + .4]]
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, y - .05, z0],
          wall_host={"uid": beam.uid, "outline": outline, "normal": [0, -1, 0], "up": [0, 0, 1],
                     "sill": 0, "offset": 0, "flipped": False})
    (j,) = junctions(scene)
    assert j["detail"]["uid"] == FITTING and j["state"] == "ok"
    at = world_min(g)
    apply(h, "move_placements", placements=[beam.uid], delta=[0, 0, .6])
    assert world_min(g) == pytest.approx([at[0], at[1], at[2] + .6], abs=1e-6)
    apply(h, "undo")
    assert world_min(g) == pytest.approx(at, abs=1e-6)


def test_opposing_recesses_use_their_own_occupied_depth(tmp_path):
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Host", "IfcWall", (3, .7, .7))
    apply(h, "preset_update", rows=[recess_detail("IfcJunctionBox")])
    t = template("00000000000000c8", "Sensor", "IfcJunctionBox", ["IfcWall"], (300, 50, 300))
    before = solid_volume(wall)
    for y, sign in [(0, 1), (.7, -1)]:
        g = live.component_copy(scene, t, None)
        apply(h, "place_group", template=g.uid, _pending=g,
              basis=[[sign, 0, 0], [0, sign, 0], [0, 0, 1]],
              offset=[1 if sign == 1 else 1.3, y, .2],
              wall_host={"uid": wall.uid, "sill": .2, "offset": 0, "flipped": False})
    assert solid_volume(wall) == pytest.approx(before - 2 * .3 * .3 * .05)
    assert len(wall.ifc["openings"]) == 2
    assert all("frame" in entry and "depth" in entry for entry in wall.ifc["openings"])
    # Prior files persisted the shared frame on the host. A live recess
    # already records its depth, including which side of that frame it cuts.
    wall.ext["opening_frame"] = wall.ifc["openings"][0]["frame"]
    for entry in wall.ifc["openings"]:
        del entry["frame"]
        del entry["depth"]
    path = tmp_path / "shared-frame.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    host = reopened.groups_by_uid()[wall.uid]
    a, b = host.ifc["openings"]
    assert a["depth"][1] < b["depth"][0]
    assert len(a["frame"]) == len(b["frame"]) == 16



def test_role_binds_clearance_independently_of_the_body():
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Host", "IfcWall", (4, .2, 2.7))
    t = template("00000000000000c9", "Sensor", "IfcSensor", ["IfcWall"], (300, 50, 300))
    t["values"]["params"].append(dict(key="clear_span", name="Clear span", kind="length", unit="mm", expr=400))
    t["values"]["roles"]["host"]["aperture"] = {"width": "clear_span"}
    g = live.component_copy(scene, t, None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 0, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    def width():
        left, _, right, _ = wall.ifc["openings"][0]["wall_rect"]
        return (right - left) * 4
    assert width() == pytest.approx(.4)
    live.component_set(h, [g.uid], {"clear_span": 500}, None, True)
    assert width() == pytest.approx(.5)


def test_nested_host_is_addressed_in_its_parent_and_recuts_after_a_move():
    from built_core.history import MakeNestedGroupCommand
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Panel", "IfcWall", (4, .2, 2.7))
    h.execute(MakeNestedGroupCommand([], [], [wall], name="Module"))
    parent = scene.groups[0]
    parent.xform = Matrix4()
    apply(h, "move_placements", placements=[parent.uid], delta=[0, 3, 0])
    t = template("00000000000000cb", "Sensor", "IfcSensor", ["IfcWall"], (300, 50, 300))
    g = live.component_copy(scene, t, None)
    apply(h, "place_group", template=g.uid, _pending=g, basis=FRONT, offset=[1, 3, .3],
          wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    assert g.ext["wall_host"]["path"] == [parent.uid, wall.uid]
    old = wall.ifc["openings"][0]["wall_rect"][0]
    apply(h, "move_placements", placements=[g.uid], delta=[.4, 0, 0])
    assert wall.ifc["openings"][0]["wall_rect"][0] == pytest.approx(old + .1)


def test_a_repeated_panel_hosts_one_cut_at_its_station(tmp_path):
    from tests.test_repeat_refs import copy_of, repeat, reopen, set_rule

    scene = Scene()
    history = History(scene)
    panel = box(scene, "Panel", "IfcPlate", (2, .2, 1))
    panel.xform = Matrix4()
    repeat(history, panel, (5, 0, 0), count=3, step=2500)
    station = copy_of(scene, 2)
    fill = live.component_copy(scene, template("00000000000000ce", "Insert", "IfcSensor",
                                               ["IfcPlate"], (100, 50, 100)), None)
    x = world_min(station)[0] + .5
    apply(history, "place_group", template=fill.uid, _pending=fill, basis=FRONT, offset=[x, 0, .3],
          wall_host={"uid": station.uid, "sill": .3, "offset": 0, "flipped": False})
    assert not panel.ifc.get("openings") and not copy_of(scene, 3).ifc.get("openings")
    assert solid_volume(station) == pytest.approx(solid_volume(panel) - .1 * .1 * .2)
    set_rule(history, count=3, step=3000)
    assert world_min(fill)[0] == pytest.approx(world_min(copy_of(scene, 2))[0] + .5)
    assert copy_of(reopen(scene, tmp_path), 2).ifc["openings"][0]["fill_uid"] == fill.uid
    set_rule(history, count=1, step=3000)
    assert junctions(scene)[0]["reason"]["criterion"] == "copy_gone"
    apply(history, "undo")
    assert junctions(scene)[0]["state"] == "ok"


def test_a_recess_keeps_its_face_on_a_swept_host():
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[dict(profile=dict(library="basic/wall", params=dict(width=700, height=700)),
          attachment="bottom_left", path=dict(points=[[0, 0, 0], [3, 0, 0]]))])
    wall = scene.groups[-1]
    apply(h, "preset_update", rows=[recess_detail("IfcSensor")])
    fill = live.component_copy(scene, template("00000000000000cf", "Sensor", "IfcSensor",
                                               ["IfcWall"], (300, 50, 300)), None)
    volume = solid_volume(wall)
    outline = [[1, .5, .7], [1, .2, .7], [1.3, .2, .7], [1.3, .5, .7]]
    apply(h, "place_group", template=fill.uid, _pending=fill, basis=[[0, -1, 0], [0, 0, -1], [1, 0, 0]],
          offset=outline[0], wall_host={"uid": wall.uid, "outline": outline, "normal": [0, 0, 1],
                                       "up": [1, 0, 0], "sill": 1, "offset": 0, "flipped": False})
    opening, = wall.ifc["openings"]
    assert abs(opening["frame"][6]) == pytest.approx(.7)
    assert solid_volume(wall) == pytest.approx(volume - .3 * .3 * .05)
    assert junctions(scene)[0]["state"] == "ok"


@pytest.mark.parametrize("base,actual", [("IfcBeam", "IfcBeamStandardCase"),
                                        ("IfcFlowSegment", "IfcDuctSegment")])
def test_host_subtypes_take_a_chosen_recess_but_default_to_no_cut(base, actual, tmp_path):
    scene = Scene()
    history = History(scene)
    host = box(scene, "Host", actual, (4, .4, 1))
    volume = solid_volume(host)
    fill = live.component_copy(scene, template("00000000000000ca", "Sensor", "IfcSensor",
                                               [base], (100, 50, 100)), None)
    apply(history, "place_group", template=fill.uid, _pending=fill, basis=FRONT, offset=[1, 0, .3],
          wall_host={"uid": host.uid, "sill": .3, "offset": 0, "flipped": False})
    choices = live.hosted_details(scene, fill.uid)
    assert choices["detail"] == FITTING and solid_volume(host) == pytest.approx(volume)
    assert {d["uid"] for d in choices["details"]} == {FITTING, OPENING, RECESS}
    apply(history, "set_hosted_detail", placement=fill.uid, detail=RECESS)
    assert junctions(scene)[0]["state"] == "ok"
    assert solid_volume(host) == pytest.approx(volume - .1 * .05 * .1)
    assert host.ifc["openings"][0]["recess"]
    path = tmp_path / "chosen.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    assert live.hosted_details(reopened, fill.uid)["detail"] == RECESS
    apply(history, "undo")
    assert live.hosted_details(scene, fill.uid)["detail"] == FITTING


def test_model_detail_declares_which_hosts_prefer_it_and_which_can_choose_it():
    from copy import deepcopy

    detail = recess_detail("IfcSensor")
    detail["values"]["rule"]["roles"]["host"] = {
        "may_be_chosen_on": ["IfcBeam", "IfcDuctSegment"],
        "default_on": ["IfcBeam"],
    }
    for cls, default, available in [("IfcBeamStandardCase", detail["uid"], True),
                                    ("IfcDuctSegment", FITTING, True), ("IfcPlate", OPENING, False)]:
        scene = Scene()
        history = History(scene)
        host = box(scene, "Host", cls, (4, .4, 1))
        apply(history, "preset_update", rows=[detail])
        t = template("00000000000000cb", "Sensor", "IfcSensor", [cls], (100, 50, 100))
        fill = live.component_copy(scene, t, None)
        apply(history, "place_group", template=fill.uid, _pending=fill, basis=FRONT, offset=[1, 0, .3],
              wall_host={"uid": host.uid, "sill": .3, "offset": 0, "flipped": False})
        info = live.hosted_details(scene, fill.uid)
        assert info["detail"] == default
        assert info["problem"] is None
        assert (detail["uid"] in {d["uid"] for d in info["details"]}) is available
        if cls == "IfcDuctSegment":
            apply(history, "set_hosted_detail", placement=fill.uid, detail=detail["uid"])
            chosen = live.hosted_details(scene, fill.uid)
            assert chosen["detail"] == detail["uid"] and chosen["problem"] is None
            revised = deepcopy(detail)
            revised["values"]["rule"]["roles"]["host"]["may_be_chosen_on"] = ["IfcBeam"]
            apply(history, "preset_update", rows=[revised])
            row, = junctions(scene)
            assert row["state"] == "outside"
            assert row["reason"] == {"role": "host", "criterion": "class", "value": cls, "limit": ["IfcBeam"]}
            assert cls in live.hosted_details(scene, fill.uid)["problem"]
            apply(history, "undo")
            assert junctions(scene)[0]["state"] == "ok"
        elif not available:
            # A saved choice no longer takes the host. A provisional Library
            # suggestion is ignored, but an explicit choice shows its failed term.
            fill.ext["junction"] = detail["uid"]
            fill.ext["junction_picked"] = False
            assert live.hosted_details(scene, fill.uid)["detail"] == default
            fill.ext["junction_picked"] = True
            invalid = live.hosted_details(scene, fill.uid)
            assert invalid["detail"] == detail["uid"] and invalid["detail_name"] == detail["name"]
            assert all(word in invalid["problem"] for word in ("host", "IfcPlate", "IfcBeam", "IfcDuctSegment"))
            assert detail["uid"] not in {d["uid"] for d in invalid["details"]}
            apply(history, "set_hosted_detail", placement=fill.uid, detail=default)
            assert live.hosted_details(scene, fill.uid)["problem"] is None
