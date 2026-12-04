# SPDX-License-Identifier: GPL-3.0-or-later
"""Hosting is a role, not a class (docs/components.md, Hosting): any
component that declares `values.roles.host` (the classes it sits in, its
default sill) is placed into a face of its host, and its
opening comes from the first hosted detail whose rule takes it, then the
generic one. Nothing here is a door or a window: a socket box in a wall and
a sleeve in a slab."""
import pytest

from built_core import Vec3, command_protocol as live
from built_core.group import Group
from built_core.history import History
from built_core.scene import Scene
from built_core.solids import solid_volume
from formats import igz
from tests.test_sketch_rows import apply, rows_of

GENERIC = "8ccdd727386a50c6"  # the bundled Hosted opening


def box(scene, name, cls, size, at=(0, 0, 0)):
    g = Group(name=name)
    (x0, y0, z0), (dx, dy, dz) = at, size
    pts = [Vec3(x0 + x, y0 + y, z0 + z) for z in (0, dz) for y in (0, dy) for x in (0, dx)]
    for face in ([0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]):
        g.mesh.add_face([pts[i] for i in face])
    g.ifc = {"class": cls}
    scene.groups.append(g)
    return g


def template(uid, name, cls, hosts, size, sill=0):
    """A box component with a hosted role: test data, no trade content."""
    w, d, h = size
    return dict(
        uid=uid, name=name, pack="", primitive="component", rev=1, locks={},
        record={"class": cls},
        values=dict(
            roles={"host": {"optional": True, "class": hosts, "sill": sill}},
            params=[dict(key="W", name="Width", kind="length", unit="mm", expr=w),
                    dict(key="H", name="Height", kind="length", unit="mm", expr=h)],
            contents=[dict(key="body", name="Body", box={"size": ["W", d, "H"], "at": [0, 0, 0]})]))


def socket_box():
    return template("00000000000000b1", "Socket box", "IfcOutlet", ["IfcWall"], (80, 50, 80), sill=300)


def sleeve():
    return template("00000000000000b2", "Sleeve", "IfcBuildingElementProxy", ["IfcSlab"], (200, 250, 200))


def junction(scene):
    (j,) = rows_of(scene, "junction")
    return j


def test_a_socket_box_declares_a_hosted_role_and_cuts_its_wall_by_the_generic_detail(tmp_path):
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    before = solid_volume(wall)
    g = live.component_copy(scene, socket_box(), None)
    role = g.ext["host_role"]
    assert role["hosts"] == ["IfcWall"] and role["sill"] == pytest.approx(300)
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
          offset=[1.0, 0, .3], wall_host={"uid": wall.uid, "sill": .3, "offset": 0, "flipped": False})
    (opening,) = wall.ifc["openings"]
    left, sill, right, top = opening["wall_rect"]
    assert 4 * (right - left) == pytest.approx(.08) and 2.7 * sill == pytest.approx(.3)
    assert solid_volume(wall) == pytest.approx(before - .08 * .08 * .2)
    j = junction(scene)
    # No detail names IfcOutlet: the generic hosted opening takes it.
    assert j["meeting"] == "hosted" and j["state"] == "ok" and j["detail"]["uid"] == GENERIC
    assert "symbol" not in g.ext["wall_host"], "what a plan draws is the template's plan symbol part"
    apply(h, "undo")
    assert not wall.ifc.get("openings") and solid_volume(wall) == pytest.approx(before)
    apply(h, "redo")
    path = tmp_path / "socket.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    assert junction(reopened)["detail"]["uid"] == GENERIC
    assert solid_volume(next(x for x in reopened.groups if x.name == "Wall")) == pytest.approx(before - .08 * .08 * .2)


def test_a_sleeve_is_hosted_in_a_slab_and_refuses_a_wall():
    scene = Scene()
    h = History(scene)
    slab = box(scene, "Slab", "IfcSlab", (4, 3, .25))
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7), at=(0, 5, 0))
    before = solid_volume(slab)
    g = live.component_copy(scene, sleeve(), None)
    # Its role names slabs only: a wall is refused, nothing changes.
    with pytest.raises(Exception, match="Slab"):
        apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
              offset=[1, 5, .5], wall_host={"uid": wall.uid, "sill": .5, "offset": 0, "flipped": False})
    assert not wall.ifc.get("openings")
    # Into the slab's top (normal +Z, "up" along the slab's long side):
    # the place tool's basis turns the copy's depth (y) down through it.
    outline = [[1.9, 1.4, .25], [2.1, 1.4, .25], [2.1, 1.6, .25], [1.9, 1.6, .25]]
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 0, -1], [0, 1, 0]],
          offset=[1.9, 1.4, .25],
          wall_host={"uid": slab.uid, "outline": outline, "normal": [0, 0, 1], "up": [0, 1, 0],
                     "sill": 1.4, "offset": 0, "flipped": False})
    (opening,) = slab.ifc["openings"]
    assert solid_volume(slab) == pytest.approx(before - .2 * .2 * .25)
    assert sum(len(f.holes) for f in slab.mesh.faces) == 2, "a hole through the top and the soffit"
    j = junction(scene)
    assert j["meeting"] == "hosted" and j["state"] == "ok" and j["detail"]["uid"] == GENERIC
    apply(h, "undo")
    assert solid_volume(slab) == pytest.approx(before)


def test_a_door_without_a_named_detail_takes_the_one_whose_rule_takes_its_class():
    """Library audit M3: no hard-coded fallback uid. The bundled Door opening
    names IfcDoor in its rule, so a hosted door placed without a detail
    takes it; the generic opening is only the fallback."""
    from tests import addon_cases
    door = next(r for r in addon_cases.rows("doors-windows-generic") if r["name"] == "Door single leaf")
    assert any("plan_symbol" in c for c in door["values"]["contents"])
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    g = live.component_copy(scene, door, "900x2100")
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=[1.5, .05, 0],
          wall_host={"uid": wall.uid, "sill": 0, "offset": 0, "flipped": False})
    assert junction(scene)["detail"]["uid"] == "30e27bad196ea165"  # the bundled Door opening


def test_explicit_hosted_detail_shows_its_failed_role_until_replaced():
    scene = Scene()
    history = History(scene)
    wall = box(scene, "Service panel", "IfcWall", (3, .7, .7))
    sensor = live.component_copy(scene, template("00000000000000a1", "Access sensor", "IfcSensor",
                                                 ["IfcWall"], (300, 50, 300)), None)
    door_detail = "30e27bad196ea165"
    sensor.ext["junction"] = door_detail
    apply(history, "place_group", template=sensor.uid, _pending=sensor,
          basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=[1, 0, .2],
          wall_host={"uid": wall.uid, "sill": .2, "offset": 0, "flipped": False})
    record = live.hosted_details(scene, sensor.uid)
    assert record["detail"] == door_detail and record["detail_name"] == "Door opening"
    assert "IfcSensor" in record["problem"] and "IfcDoor" in record["problem"]
    assert door_detail not in {d["uid"] for d in record["details"]}


def test_a_drawn_component_declares_a_hosted_role_and_its_copies_follow():
    """The inspector's Hosted in: the template's role is edited in one
    step; every copy carries it (and loses it again with Free)."""
    from copy import deepcopy
    from tests.test_parametric_components import box_component, state
    scene = Scene()
    h = History(scene)
    g = box_component(scene, .08, .05, .08)
    live.component_make_parametric(h, g.uid)
    assert "host_role" not in g.ext
    t = deepcopy(live.component_template(scene, state(g)["preset"]))
    t["values"]["roles"] = {"host": {"optional": True, "class": ["IfcWall", "IfcWallStandardCase"]}}
    live.component_template_set(h, t)
    assert g.ext["host_role"]["hosts"] == ["IfcWall", "IfcWallStandardCase"]
    copy = live.component_copy(scene, live.component_template(scene, state(g)["preset"]), state(g)["type"])
    assert copy.ext["host_role"]["hosts"][0] == "IfcWall", "a new copy placed from the Library is hosted"
    apply(h, "undo")
    assert "host_role" not in g.ext
