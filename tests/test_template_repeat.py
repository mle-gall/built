# SPDX-License-Identifier: GPL-3.0-or-later
"""Ownership of component values and hosted cuts on generated occurrences."""
import pytest

from built_core import command_protocol as live
from built_core.history import History, MakeNestedGroupCommand
from built_core.scene import Scene
from built_core.solids import solid_volume
from tests.test_hosted_role import box, template
from tests.test_live_repeat import apply, repeat
from tests.test_parametric_components import bench, place, size


def test_repeated_values_share_geometry_follow_and_survive_a_missing_station():
    scene = Scene()
    history = History(scene)
    source = place(history, bench(), "1800")
    row = repeat(source)
    apply(history, "live_set", row=row)
    assembly = scene.groups[-1]
    a, b = [g.uid for g in assembly.children[-2:]]
    assert live.component_info(scene, [a])["repeat"]["source"] == source.uid
    selected = assembly.children[-2]
    live.component_set(history, [a, b], {"W": 1560})
    first, second = assembly.children[-2:]
    assert size(first)[0] == pytest.approx(1.56)
    assert selected is first
    assert first.definition is second.definition
    assert assembly.ext["built.live"]["distinct"] == 2
    assert size(source)[0] == pytest.approx(1.8)
    live.component_set(history, [source.uid], {"drawer": "Both"})
    assert all(any(c.name == "Drawer right" for c in g.children) for g in assembly.children)
    assert size(assembly.children[-1])[0] == pytest.approx(1.56)
    apply(history, "live_set", row=dict(row, driven_edit={"follow": a}))
    assert assembly.children[-2].definition is source.definition
    live.component_set(history, [b], {"W": None}, "1200", True)
    assert size(assembly.children[-1])[0] == pytest.approx(1.2)
    apply(history, "live_set", row=dict(row, rule={"divide": 2}))
    assert live.live_repeat(scene, assembly.uid)["manual"][b]["review"]
    with pytest.raises(ValueError, match="Repeat"):
        live.component_set(history, [b], {"W": 1500})


def test_value_equal_to_source_is_still_owned_after_save(tmp_path):
    from formats import igz

    scene = Scene()
    history = History(scene)
    source = place(history, bench(), "1800")
    row = repeat(source)
    apply(history, "live_set", row=row)
    copy = scene.groups[-1].children[0]
    uid = copy.uid
    live.component_set(history, [uid], {"W": 1800})
    assert copy.definition is source.definition
    position = [1.0, 0.3, 0.0]
    apply(history, "live_set", row=dict(row, driven_edit={"set_position": {"copy": uid, "position": position}}))
    path = tmp_path / "hand-values.built"
    igz.save_scene(scene, path)
    opened = Scene()
    igz.load_into(opened, path)
    edit = live.live_repeat(opened, uid)["manual"][uid]
    assert edit["values"] == {"W": 1800} and edit["position"] == position
    history = History(opened)
    live.component_set(history, [source.uid], {"W": 1500})
    assert size(opened.groups[-1].children[0])[0] == pytest.approx(1.8)
    apply(history, "live_set", row=dict(row, driven_edit={"follow": uid}))
    assert size(opened.groups[-1].children[0])[0] == pytest.approx(1.5)
    apply(history, "undo")
    assert live.live_repeat(opened, uid)["manual"][uid] == edit


@pytest.mark.parametrize("contents", ["wall", "group with wall", "group with wall and door"])
def test_hosted_cut_and_ifc_fill_only_repeat_together(contents, tmp_path):
    from formats.ifc import save_ifc

    scene = Scene()
    history = History(scene)
    wall = box(scene, "Wall", "IfcWall", (4, .2, 2.7))
    stock = solid_volume(wall)
    door = live.component_copy(scene, template("00000000000000a2", "Door", "IfcDoor", ["IfcWall"], (800, 100, 2000)))
    apply(history, "place_group", template=door.uid, _pending=door,
          basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=[1, 0, 0],
          wall_host=dict(uid=wall.uid, sill=0, offset=0, flipped=False))
    source = wall
    grouped = contents.startswith("group")
    carries_door = contents.endswith("door")
    if grouped:
        group = MakeNestedGroupCommand([], [], [wall, door] if carries_door else [wall])
        history.execute(group)
        assert history.last_error is None
        source = group.container
    row = dict(repeat(source), rule={"divide": 2}, adapt="identical")
    apply(history, "live_set", row=row)
    assembly = scene.groups[-1]
    assert len(assembly.children) == 2
    for copy in assembly.children:
        host = copy.children[0] if grouped else copy
        assert solid_volume(host) == pytest.approx(solid_volume(wall) if carries_door else stock)
    ifcopenshell = pytest.importorskip("ifcopenshell")
    path = tmp_path / "repeat.ifc"
    save_ifc(scene, path)
    model = ifcopenshell.open(str(path))
    expected = 3 if carries_door else 1
    openings = model.by_type("IfcOpeningElement")
    assert len({o.GlobalId for o in openings}) == len(openings) == expected
    assert len(model.by_type("IfcRelFillsElement")) == expected
    assert len({o.HasFillings[0].RelatedBuildingElement.GlobalId for o in openings}) == expected
    assert len({o.VoidsElements[0].RelatingBuildingElement.GlobalId for o in openings}) == expected
