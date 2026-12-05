# SPDX-License-Identifier: GPL-3.0-or-later
"""Component zones take uncut assembly stock in the same history step."""
from built_core import command_protocol as live
from built_core.history import MakeNestedGroupCommand
from built_core.protocol import queries
from tests.test_live_recipes import apply, setup_groups
from tests.test_member_roles import place
from tests.test_parametric_components import box_component


def pattern():
    return dict(uid="abcd000000000007", primitive="template", rev=1,
                name="Framed opening", pack="", record={}, locks={}, values={
        "roles": {"opening": {"attached": True}, "wall": {"count": "one"},
                  "crossed": {"from": "@wall", "count": "many",
                              "takes": "crosses(rough)"}},
        "params": [{"key": "gap", "expr": 0}],
        "zones": {"rough": {"frame": "@opening", "at": ["-gap", -200, -50],
                            "size": ["opening.width + 2 * gap", 400, "opening.height"]}},
        "checks": [{"key": "fits", "name": "Opening height", "test": "opening.height < 2100"}],
        "contents": [{"key": "notch", "on": "@crossed", "row": {"kind": "cut", "cutter": {"zone": "rough"}}},
                     {"key": "header", "member": {"role": "header", "frame": "@opening",
                      "into": "@wall", "type_of": "@crossed", "path": [[0, 0, "opening.height"],
                                                                       ["opening.width", 0, "opening.height"]]}}]})


def test_opening_tracks_taken_set_and_owned_member():
    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=2)
    members = place(history, *(([x, 0, 0], [x, 0, 3]) for x in (0.25, 1.25, 2.25)))
    group = MakeNestedGroupCommand([], [], members)
    history.execute(group)
    wall = group.container
    p = pattern()
    apply(history, "preset_update", rows=[p])
    count = len(history.undo_stack)
    uid = apply(history, "template_apply", template=p["uid"], roles={
        "opening": {"placement": component.uid}, "wall": {"placement": wall.uid}},
        values={"gap": 10})["uid"]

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
    member, = place(history, ([0.25, 0, 0], [0.25, 0, 1]))
    group = MakeNestedGroupCommand([], [], [member])
    history.execute(group)
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    ids = all_ids(member.mesh)
    uid = apply(history, "template_apply", template=p["uid"], roles={
        "opening": {"placement": component.uid}, "wall": {"placement": group.container.uid}})["uid"]
    j = next(r for r in queries.live_rows(scene) if r["uid"] == uid)
    assert j["contents"][0]["kind"] == "left_out" and not len(member.mesh.faces)
    assert group.container.children[0].uid == member.uid
    apply(history, "delete_placements", placements=[j["owner"]])
    assert all_ids(member.mesh) == ids


def test_person_can_split_disconnected_member_then_keep_again():
    scene, history, _ = setup_groups(0)
    component = box_component(scene, w=0.5, d=0.15, h=0.5)
    member, = place(history, ([0.25, 0, -1], [0.25, 0, 2]))
    group = MakeNestedGroupCommand([], [], [member])
    history.execute(group)
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    uid = apply(history, "template_apply", template=p["uid"], roles={
        "opening": {"placement": component.uid}, "wall": {"placement": group.container.uid}})["uid"]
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
    source, = place(history, ([-1.75, 0, 0], [-1.75, 0, 3]))
    rep = repeat(history, source, [4, 0, 0], 2, 1000)
    assembly = scene.groups_by_uid()[rep["owner"]]
    p = pattern()
    p["values"]["contents"].pop()
    apply(history, "preset_update", rows=[p])
    uid = apply(history, "template_apply", template=p["uid"], roles={
        "opening": {"placement": opening.uid}, "wall": {"placement": assembly.uid}})["uid"]

    def taken():
        return next(r for r in queries.live_rows(scene) if r["uid"] == uid)["takes"]["crossed"]

    before = taken()
    set_rule(history, count=4, step=1000)
    assert len(taken()) == 1
    stack = next(r for r in queries.live_rows(scene) if r["owner"] == taken()[0] and r["kind"] == "cut_stack")
    assert len(stack["cuts"]) == 1 and stack["slots"]["repeat"]["row"] == REPEAT
    apply(history, "undo")
    assert taken() == before


def test_duct_floor_and_curtain_wall_checks_name_member_or_term():
    from copy import deepcopy
    for component_role, assembly_role, many, cls in [
        ("duct", "floor", "joists", "IfcDuctSegment"), ("window", "grid", "transoms", "IfcWindow")
    ]:
        scene, history, _ = setup_groups(0)
        component = box_component(scene, w=.05, d=.3, h=.05)
        component.ifc = {"class": cls}
        members = place(history, ((-.8, .15, .025), (.8, .15, .025)),
                        ((-.8, 1.15, .025), (.8, 1.15, .025)))
        group = MakeNestedGroupCommand([], [], members)
        history.execute(group)
        is_duct = component_role == "duct"
        roles = {component_role: {"count": "one", "attached": not is_duct}, assembly_role: {"count": "one"},
                 many: {"count": "many", "from": "@"+assembly_role, "takes": "crosses(frame)"}}
        p = deepcopy(pattern())
        v = p["values"]
        v.update(roles=roles, zones={"frame": {"frame": "@"+component_role, "at": [0, -20, -10],
                      "size": [component_role+".width", component_role+".depth + 40", component_role+".height + 20"]}})
        if is_duct:
            v["checks"] = [{"key": "ratio", "name": "Joist depth", "each": many,
                            "test": "duct.width <= joists.height * 0.4"}]
            cutter = {"hole": {"zone": "frame", "d": "duct.width"}}
        else:
            roles["mullions"] = {"count": "many", "from": "@grid", "takes": "inside(frame)"}
            v["checks"] = [{"key": "clear", "name": "Mullion clearance", "test": "mullions.count == 0 and window.width < 100"}]
            cutter = {"zone": "frame"}
        v["contents"] = [{"key": "penetration", "on": "@"+many, "row": {"kind":"cut", "cutter":cutter}}]
        apply(history, "preset_update", rows=[p])
        uid = apply(history, "template_apply", template=p["uid"], roles={
            component_role: {"placement": component.uid}, assembly_role: {"placement": group.container.uid}})["uid"]

        def joint():
            return next(r for r in queries.live_rows(scene) if r["uid"] == uid)

        assert joint()["state"] == "ok", joint()
        assert joint()["takes"][many] == [members[0].uid]
        apply(history, "move_placements", placements=[component.uid], delta=[0, 1, 0])
        assert joint()["takes"][many] == [members[1].uid]
        apply(history, "scale_selection", placements=[component.uid], anchor=[0, 1, 0], factors=[3, 1, 1])
        assert joint()["state"] == "outside" and v["checks"][0]["name"] in joint()["reason"]["words"]
        assert joint()["takes"][many] == [members[1].uid]
        apply(history, "undo")
        assert joint()["state"] == "ok"
        apply(history, "undo")
        assert joint()["takes"][many] == [members[0].uid]
        apply(history, "delete_placements", placements=[joint()["owner"]])
        assert not live.live_sweep(scene, members[0].uid).get("cuts")
        apply(history, "undo")
        apply(history, "junction_release", uid=uid)
        assert all(r.get("junction") != uid for r in queries.live_rows(scene))
        apply(history, "undo")
        assert joint()["takes"][many] == [members[0].uid]
