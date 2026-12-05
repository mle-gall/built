# SPDX-License-Identifier: GPL-3.0-or-later
"""Component zones take uncut assembly stock in the same history step."""

from copy import deepcopy
import json
import os
from pathlib import Path
from statistics import median
from time import perf_counter

import pytest
from formats import igz
from built_core import command_protocol as live
from built_core.history import MakeNestedGroupCommand
from built_core.protocol import queries
from tests.test_live_recipes import apply, setup_groups
from tests.test_member_roles import place
from tests.test_parametric_components import box_component


def example(name):
    return json.loads((Path(__file__).parent / "fixtures" / "templates" / f"{name}.json").read_text())


def pattern():
    return dict(
        uid="abcd000000000007",
        primitive="template",
        rev=1,
        name="Framed opening",
        pack="",
        record={},
        locks={},
        values={
            "roles": {
                "opening": {"attached": True},
                "wall": {"count": "one"},
                "crossed": {"from": "@wall", "count": "many", "takes": "crosses(rough)"},
            },
            "params": [{"key": "gap", "expr": 0}],
            "zones": {
                "rough": {
                    "frame": "@opening",
                    "at": ["-gap", -200, -50],
                    "size": ["opening.width + 2 * gap", 400, "opening.height"],
                }
            },
            "checks": [{"key": "fits", "name": "Opening height", "test": "opening.height < 2100"}],
            "contents": [
                {"key": "notch", "on": "@crossed", "row": {"kind": "cut", "cutter": {"zone": "rough"}}},
                {
                    "key": "header",
                    "member": {
                        "role": "header",
                        "frame": "@opening",
                        "into": "@wall",
                        "type_of": "@crossed",
                        "path": [[0, 0, "opening.height"], ["opening.width", 0, "opening.height"]],
                    },
                },
            ],
        },
    )


def test_opening_tracks_taken_set_and_owned_member():
    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=2)
    members = place(history, *(([x, 0, 0], [x, 0, 3]) for x in (0.25, 1.25, 2.25)))
    group = MakeNestedGroupCommand([], [], members)
    history.execute(group)
    wall = group.container
    p = pattern()
    apply(history, "preset_update", rows=[p])
    stock = [igz._mesh_json(g.mesh) for g in members]
    count = len(history.undo_stack)
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": component.uid}, "wall": {"placement": wall.uid}},
        values={"gap": 10},
    )["uid"]

    def junction():
        return next(r for r in queries.live_rows(scene) if r["uid"] == uid)

    assert len(history.undo_stack) == count + 1
    assert junction()["state"] == "ok", junction()
    assert junction()["takes"]["crossed"] == [members[0].uid]
    header = next(g for g in wall.children if g.uid not in {m.uid for m in members})
    assert header.ifc["role"] == "header"
    initial = junction()["contents"]
    apply(history, "move_placements", placements=[component.uid], delta=[1, 0, 0])
    assert junction()["takes"]["crossed"] == [members[1].uid]
    assert not live.live_sweep(scene, members[0].uid).get("cuts")
    assert len(live.live_sweep(scene, members[1].uid)["cuts"]) == 1
    assert header.uid in {g.uid for g in wall.children}
    apply(history, "undo")
    assert junction()["contents"] == initial
    apply(history, "scale_selection", placements=[component.uid], anchor=[0, 0, 0], factors=[1, 1, 2])
    outside = junction()
    assert outside["state"] == "outside" and "Opening height" in outside["reason"]["words"]
    assert outside["contents"] == initial
    apply(history, "undo")
    assert junction()["state"] == "ok"
    apply(history, "delete_placements", placements=[junction()["owner"]])
    assert [igz._mesh_json(g.mesh) for g in members] == stock
    assert len(wall.children) == len(members)
    assert not live.live_sweep(scene, members[0].uid).get("cuts")
    apply(history, "undo")
    assert junction()["contents"] == initial
    apply(history, "junction_release", uid=uid)
    assert header.uid in {g.uid for g in wall.children}
    assert all(r.get("junction") != uid for r in queries.live_rows(scene))
    apply(history, "undo")
    assert junction()["contents"] == initial
    apply(history, "undo")
    assert len(wall.children) == len(members)
    assert all(not live.live_sweep(scene, m.uid).get("cuts") for m in members)


def test_full_cut_keeps_member_and_restores_stock():
    from tests.test_persistent_ids import all_ids

    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=2)
    (member,) = place(history, ([0.25, 0, 0], [0.25, 0, 1]))
    group = MakeNestedGroupCommand([], [], [member])
    history.execute(group)
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    ids = all_ids(member.mesh)
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": component.uid}, "wall": {"placement": group.container.uid}},
    )["uid"]
    j = next(r for r in queries.live_rows(scene) if r["uid"] == uid)
    assert j["contents"][0]["kind"] == "left_out" and not len(member.mesh.faces)
    assert live.junction_record(scene, uid)["contents"][0]["kind"] == "left_out"
    from core.bim import JunctionInventory

    assert member.uid in JunctionInventory(scene, queries.live_rows(scene)).hidden
    assert group.container.children[0].uid == member.uid
    apply(history, "delete_placements", placements=[j["owner"]])
    assert all_ids(member.mesh) == ids


def test_person_can_split_disconnected_member_then_keep_again():
    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=0.5)
    (member,) = place(history, ([0.25, 0, -1], [0.25, 0, 2]))
    group = MakeNestedGroupCommand([], [], [member])
    history.execute(group)
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": component.uid}, "wall": {"placement": group.container.uid}},
    )["uid"]
    j = next(r for r in queries.live_rows(scene) if r["uid"] == uid)
    assert j["contents"][0]["pieces"] == 2 and not len(member.children)
    apply(history, "interaction_pieces", junction=uid, member=member.uid, choice="split")
    assert len(member.children) == 1
    apply(history, "undo")
    assert not len(member.children)
    apply(history, "interaction_pieces", junction=uid, member=member.uid, choice="keep")
    assert not len(member.children)


def test_repeat_station_entering_zone_acquires_cut():
    from tests.test_repeat_refs import repeat, set_rule, REPEAT

    scene, history, _ = setup_groups(0)
    opening = box_component(scene, w=0.5, d=0.2, h=2)
    (source,) = place(history, ([-2.75, 0, 0], [-2.75, 0, 3]))
    rep = repeat(history, source, [4, 0, 0], 2, 1000)
    assembly = scene.groups_by_uid()[rep["owner"]]
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": opening.uid}, "wall": {"placement": assembly.uid}},
    )["uid"]

    def taken():
        return next(r for r in queries.live_rows(scene) if r["uid"] == uid)["takes"]["crossed"]

    before = taken()
    assert before == []
    set_rule(history, count=4, step=1000)
    assert len(taken()) == 1
    stack = next(r for r in queries.live_rows(scene) if r["owner"] == taken()[0] and r["kind"] == "cut_stack")
    assert len(stack["cuts"]) == 1 and stack["slots"]["repeat"]["row"] == REPEAT
    apply(history, "undo")
    assert taken() == before


@pytest.mark.parametrize("case", ["duct", "window"])
def test_duct_floor_and_curtain_wall_checks_name_member_or_term(case):
    is_duct = case == "duct"
    component_role, assembly_role, many = (
        ("duct", "floor", "joists") if is_duct else ("window", "grid", "transoms")
    )
    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.05, d=0.3, h=0.05)
    component.ifc = {"class": "IfcDuctSegment" if is_duct else "IfcWindow"}
    paths = [((-0.8, y, 0.025), (0.8, y, 0.025)) for y in (0.15, 1.15)]
    if not is_duct:
        paths.extend([((0.105, 1.07, 0.01), (0.105, 1.07, 0.04)), ((-0.4, 0.18, 0.04), (0.4, 0.18, 0.04))])
    members = place(history, *paths)
    for i, g in enumerate(members):
        g.ifc = {
            "role": ("joist" if is_duct else "transom") if i < 2 else ("mullion" if i == 2 else "panel"),
            "class": "IfcPlate" if i == 3 else "IfcMember",
        }
    group = MakeNestedGroupCommand([], [], members)
    history.execute(group)
    wall = group.container
    wall.ifc = {"class": "IfcSlab" if is_duct else "IfcCurtainWall"}
    if is_duct:
        wall.ext = {"built.assembly": "abcd000000000033"}
    p = example(case)
    v = p["values"]
    if is_duct:
        apply(history, "preset_update", rows=[example("hanger")])
    stock = [igz._mesh_json(g.mesh) for g in members]
    apply(history, "preset_update", rows=[p])
    bindings = {component_role: {"placement": component.uid}, assembly_role: {"placement": wall.uid}}
    uid = apply(history, "template_apply", template=p["uid"], roles=bindings)["uid"]

    def joint():
        return next(r for r in queries.live_rows(scene) if r["uid"] == uid)

    assert joint()["state"] == "ok", joint()
    assert joint()["takes"][many] == [members[0].uid]
    if is_duct:
        method = next(x for x in live.junction_record(scene, uid)["params"] if x["key"] == "method")
        assert method["choices"] == ["Hole", "Trim"] and method["value"] == "Hole"
    if not is_duct:
        assert joint()["takes"]["panels"] == [members[3].uid]
        assert len(wall.children) == len(members) + 2
    apply(history, "move_placements", placements=[component.uid], delta=[0, 1, 0])
    assert joint()["takes"][many] == [members[1].uid]
    apply(history, "scale_selection", placements=[component.uid], anchor=[0, 1, 0], factors=[3, 1, 1])
    assert joint()["state"] == "outside" and v["checks"][0]["name"] in joint()["reason"]["words"]
    assert joint()["takes"][many] == [members[1].uid]
    if is_duct:
        assert joint()["reason"]["member"] == members[1].uid
    else:
        assert not live.live_sweep(scene, members[2].uid).get("cuts")
    apply(history, "undo")
    assert joint()["state"] == "ok"
    apply(history, "undo")
    assert joint()["takes"][many] == [members[0].uid]
    apply(history, "delete_placements", placements=[joint()["owner"]])
    assert [igz._mesh_json(g.mesh) for g in members] == stock
    assert len(wall.children) == len(members)
    apply(history, "undo")
    apply(history, "junction_release", uid=uid)
    assert all(r.get("junction") != uid for r in queries.live_rows(scene))
    apply(history, "undo")
    assert joint()["takes"][many] == [members[0].uid]
    apply(history, "undo")
    assert len(wall.children) == len(members)
    if is_duct:
        uid = apply(history, "template_apply", template=p["uid"], roles=bindings, values={"method": "Trim"})[
            "uid"
        ]
        assert joint()["state"] == "ok", joint()
        children = {c["junction"] for c in joint()["contents"] if "junction" in c}
        assert len(children) == 4
        hangers = [r for r in queries.live_rows(scene) if r["uid"] in children]
        assert all(r["state"] == "ok" and r["contents"] for r in hangers), hangers
        assert {g.ifc["role"] for g in wall.children if g.uid not in {m.uid for m in members}} == {"trimmer"}
        apply(history, "delete_placements", placements=[joint()["owner"]])
        assert len(wall.children) == len(members)
        assert [igz._mesh_json(g.mesh) for g in members] == stock


def test_model_default_is_local_undoable_and_restored_on_open(tmp_path):
    from built_core.scene import Scene
    from built_core.protocol import commands

    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=2)
    component.ifc = {"class": "IfcDoor"}
    (member,) = place(history, ([0.25, 0, 0], [0.25, 0, 3]))
    group = MakeNestedGroupCommand([], [], [member])
    history.execute(group)
    wall = group.container
    wall.ifc = {"class": "IfcWall"}
    p = pattern()
    p["values"]["rule"] = {"assembly": {"classes": ["IfcWall"]}}
    p["values"]["roles"]["opening"]["takes"] = "class == 'IfcDoor'"
    invalid = deepcopy(p)
    invalid["values"]["rule"]["default_on"] = ["IfcWall"]
    assert not commands.run(history, "preset_update", rows=[invalid])["ok"]
    with pytest.raises(ValueError, match="default"):
        live.pack_export([invalid], {"name": "Interaction test"}, str(tmp_path / "bad.builtpack"))
    apply(history, "preset_update", rows=[p])
    apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": component.uid}, "wall": {"placement": wall.uid}},
    )

    def choices(model):
        return live.hosted_details(model, component.uid)

    assert choices(scene)["default_interaction"] is None
    assert choices(scene)["detail"] == p["uid"]
    apply(history, "interaction_default", fill="IfcDoor", host="IfcWall", detail=p["uid"])
    assert choices(scene)["default_interaction"] == p["uid"]
    path = tmp_path / "frame.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    assert choices(reopened)["default_interaction"] == p["uid"]
    apply(history, "undo")
    assert choices(scene)["default_interaction"] is None


def test_model_default_applies_to_new_hosted_copies_only():
    from tests.test_hosted_role import template

    scene, history, _ = setup_groups(0)
    members = place(history, ([0.25, 0, 0], [0.25, 0, 3]), ([1.25, 0, 0], [1.25, 0, 3]))
    group = MakeNestedGroupCommand([], [], members)
    history.execute(group)
    wall = group.container
    wall.ifc = {"class": "IfcWall"}
    detail = pattern()
    detail["values"]["rule"] = {"assembly": {"classes": ["IfcWall"]}}
    apply(history, "preset_update", rows=[detail])
    door = template("abcd000000000033", "Door", "IfcDoor", ["IfcWall"], (500, 150, 2000))

    def place_copy(x, **host_choice):
        copy = live.component_copy(scene, door, None)
        apply(
            history,
            "place_group",
            template=copy.uid,
            _pending=copy,
            basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            offset=[x, 0, 0],
            wall_host={
                **host_choice,
                "uid": wall.uid,
                "normal": [0, -1, 0],
                "up": [0, 0, 1],
                "outline": [[x, 0, 0], [x + 0.5, 0, 0], [x + 0.5, 0, 2], [x, 0, 2]],
                "sill": 0,
                "offset": 0,
                "flipped": False,
            },
        )
        return copy.uid

    earlier = live.component_copy(scene, door, None)
    apply(
        history,
        "place_group",
        template=earlier.uid,
        _pending=earlier,
        basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
        offset=[1, 0, 0],
    )
    apply(history, "interaction_default", fill="IfcDoor", host="IfcWall", detail=detail["uid"])
    assert not [r for r in live.live_rows(scene) if r["kind"] == "junction"]
    latest = place_copy(0)
    (row,) = [r for r in live.live_rows(scene) if r["kind"] == "junction"]
    assert row["roles"]["opening"]["placement"] == latest != earlier.uid
    assert row["takes"]["crossed"] == [members[0].uid]
    apply(history, "undo")
    assert not [r for r in live.live_rows(scene) if r["kind"] == "junction"]
    uncut = place_copy(0, interaction="")
    assert not [r for r in live.live_rows(scene) if r["kind"] == "junction"]
    assert not live.live_sweep(scene, members[0].uid).get("cuts")
    choices = live.hosted_details(scene, uncut)
    assert choices["detail"] is None and choices["interaction_none"]
    apply(history, "set_hosted_detail", placement=uncut, detail=detail["uid"])
    assert live.hosted_details(scene, uncut)["detail"] == detail["uid"]
    assert live.live_sweep(scene, members[0].uid)["cuts"]
    apply(history, "undo")
    assert live.hosted_details(scene, uncut)["interaction_none"]
    assert not live.live_sweep(scene, members[0].uid).get("cuts")


@pytest.mark.perf
@pytest.mark.skipif(not os.environ.get("BUILT_PERF"), reason="release performance budget")
def test_move_over_five_studs_and_three_added_members(tmp_path):
    from built_core.history import History
    from built_core.scene import Scene
    from tests.test_big_model_budgets import big_model

    scene = Scene()
    igz.load_into(scene, big_model(tmp_path / "ride.built"))
    history = History(scene)
    component = box_component(scene, w=1.2, d=0.2, h=2)
    members = place(history, *(([x, 0, 0], [x, 0, 3]) for x in (0.1, 0.3, 0.5, 0.7, 0.9)))
    group = MakeNestedGroupCommand([], [], members)
    history.execute(group)
    p = pattern()
    for key, x in [("left", 0), ("right", "opening.width")]:
        side = deepcopy(p["values"]["contents"][-1])
        side.update(key=key)
        side["member"].update(role="stud", path=[[x, 0, 0], [x, 0, "opening.height"]])
        p["values"]["contents"].append(side)
    apply(history, "preset_update", rows=[p])
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": component.uid}, "wall": {"placement": group.container.uid}},
    )["uid"]
    times = []
    for trial in range(10):
        start = perf_counter()
        apply(history, "move_placements", placements=[component.uid], delta=[0.01 * (-1) ** trial, 0, 0])
        times.append((perf_counter() - start) * 1000)
    row = next(r for r in queries.live_rows(scene) if r["uid"] == uid)
    assert len(row["takes"]["crossed"]) == 5 and len(row["contents"]) == 8
    print(f"Move over five studs and three additions: {median(times):.2f} ms")
    assert median(times) < 16


def test_frame_uses_only_declared_studs_and_bottom_plate(tmp_path):
    scene, history, _ = setup_groups(0)
    opening = box_component(scene, w=0.9, d=0.15, h=2)
    opening.ifc = {"class": "IfcDoor"}
    posts = place(history, *[([x, 0, 0], [x, 0, 3]) for x in (0.2, 0.6, 1.3, 1.7)])
    plates = place(history, *[([-1, 0, z], [3, 0, z]) for z in (0, 3)])
    group = MakeNestedGroupCommand([], [], [*posts, *plates])
    history.execute(group)
    wall = group.container
    wall.ifc = {"class": "IfcWall"}
    for m in posts:
        m.ifc = {"role": "stud", "class": "IfcMember"}
    for m in plates:
        m.ifc = {"role": "plate", "class": "IfcMember"}
    p = example("door")
    stock = [igz._mesh_json(g.mesh) for g in wall.children]
    apply(history, "preset_update", rows=[p])
    uid = apply(
        history,
        "template_apply",
        template=p["uid"],
        roles={"opening": {"placement": opening.uid}, "wall": {"placement": wall.uid}},
    )["uid"]

    def row():
        return next(r for r in queries.live_rows(scene) if r["uid"] == uid)

    assert row()["state"] == "ok", row().get("reason")
    assert set(row()["takes"]["crossed"]) == {m.uid for m in posts[:2]}
    assert row()["takes"]["bottom"] == [plates[0].uid]
    from core.bim import JunctionInventory

    inventory = JunctionInventory(scene, queries.live_rows(scene))
    added = {g.uid for g in wall.children} - {g.uid for g in [*posts, *plates]}
    assert set(inventory.members[uid]) == {opening.uid, wall.uid, posts[0].uid, posts[1].uid, plates[0].uid}
    assert set(inventory.realizers[uid]) == added
    assert added.isdisjoint(inventory.parts)
    from built_core.scene import Scene

    path = tmp_path / "interaction.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    loaded = next(r for r in queries.live_rows(reopened) if r["uid"] == uid)
    assert loaded["takes"] == row()["takes"] and loaded["contents"] == row()["contents"]
    from formats.ifc import save_ifc

    ifc = tmp_path / "frame.ifc"
    assert not save_ifc(reopened, ifc).problems
    assert ifc.read_text().count("IFCRELCONNECTSWITHREALIZINGELEMENTS(") == 4

    assert len(wall.children) == len(stock) + 5
    apply(history, "move_placements", placements=[opening.uid], delta=[1, 0, 0])
    assert set(row()["takes"]["crossed"]) == {m.uid for m in posts[2:]}
    apply(history, "scale_selection", placements=[opening.uid], anchor=[1, 0, 0], factors=[1, 1, 2])
    assert row()["state"] == "outside" and "Opening under the top plate" in row()["reason"]["words"]
    fixed = row()["params"]
    header = next(g for g in wall.children if (g.ifc or {}).get("role") == "header")
    previous = live.live_sweep(scene, header.uid)["path"]["points"]
    apply(history, "move_placements", placements=[opening.uid], delta=[0.5, 0, 0])
    assert row()["params"] == fixed
    assert set(row()["takes"]["crossed"]) == {m.uid for m in posts[2:]}
    after = live.live_sweep(scene, header.uid)["path"]["points"]
    assert after[0][0] - previous[0][0] == pytest.approx(0.5)
    apply(history, "delete_placements", placements=[row()["owner"]])
    assert [igz._mesh_json(g.mesh) for g in wall.children] == stock
