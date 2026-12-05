# SPDX-License-Identifier: GPL-3.0-or-later
"""The in-place editor shares the template transaction with the viewport."""
import os

import pytest

from built_core import command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from tests.test_parametric_components import box_component, bench, place, size


def test_dimension_from_a_plain_copy_files_once_and_undo_restores_it():
    scene = Scene()
    history = History(scene)
    copy = box_component(scene)
    original = copy.mesh
    mark = len(history.undo_stack)
    session = live.template_edit_begin(history, copy)
    assert session.master.mesh is not original
    assert not (copy.ext or {}).get("built.component")
    live.template_param_from_dimension(session, {"point": [0, 0, 0], "normal": [-1, 0, 0]},
                                       {"point": [1800, 0, 0], "normal": [1, 0, 0]}, "Width")
    assert live.template_edit_done(session)["ok"]
    assert len(history.undo_stack) == mark + 1
    assert size(copy) == [1.8, .7, .9]
    history.undo()
    assert copy.mesh is original and not (copy.ext or {}).get("built.component")


def test_drawer_hover_keeps_the_placement_and_history_unchanged():
    scene = Scene()
    history = History(scene)
    copy = place(history, bench(), "1800")
    before = copy.definition, copy.ext, history.revision
    session = live.template_edit_begin(history, copy)
    for row in ["1200", "1800", "1200"]:
        preview = live.template_preview(session, row)
        assert size(preview)[0] == int(row) / 1000
        assert (copy.definition, copy.ext, history.revision) == before
    live.template_edit_cancel(session)


@pytest.mark.window
@pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")
def test_window_dimension_files_width_and_command_z_restores_plain_copy(tmp_path):
    from formats import igz
    from tests.test_council_repeats_window import Session, DUMP

    original, filed, undone = [tmp_path / f"{name}.built" for name in ("original", "filed", "undone")]
    scene = Scene()
    box_component(scene)
    igz.save_scene(scene, original)
    window = Session(tmp_path / "window", original, [[.9, .35, .9]],
                     [[-.8, -.4, -.3], [2.5, 1.3, 1.4]], {"kind": "iso"})
    entered, closed = window.work([
        f"double {window.px[0]}", "wait 350", DUMP, "tool dimension",
        "menu view:view_right", "wait 350", "click 685 452",
        "menu view:view_left", "wait 350", "click 585 452", "wait 350",
        "type Width", "key enter", "wait 350", "click-command template.done", "wait 450", DUMP,
        f"menu save_to:{filed}", "wait 200", "key z cmd", "wait 350", f"menu save_to:{undone}",
    ])
    assert entered["edit"] and closed["edit"] is None
    after = Scene()
    igz.load_into(after, filed)
    template = live.template_edit_begin(History(after), after.groups[0]).inspector
    assert any(p["name"] == "Width" and p["expr"] == 1800 for p in template["params"])
    restored = Scene()
    igz.load_into(restored, undone)
    assert not (restored.groups[0].ext or {}).get("built.component")
    assert size(restored.groups[0]) == [1.8, .7, .9]


def test_enter_on_a_type_stages_only_that_copy_in_the_same_undo_step():
    scene = Scene()
    history = History(scene)
    first = place(history, bench(), "1800")
    second = place(history, bench(), "1800")
    before = len(history.undo_stack)
    session = live.template_edit_begin(history, first)
    session.choose_type("1200")
    assert size(first)[0] == size(second)[0] == 1.8
    assert size(session.copy)[0] == 1.2
    assert live.template_edit_done(session)["ok"]
    assert size(first)[0] == 1.2 and size(second)[0] == 1.8
    assert len(history.undo_stack) == before + 1
    history.undo()
    assert size(first)[0] == size(second)[0] == 1.8


def inspect_hover(app):
    import json
    from pathlib import Path

    def snapshot():
        view = app.window._host.view
        copy = app.scene.groups[0]
        record = {"preview": getattr(view, "_template_hover", None),
                  "type": copy.ext["built.component"]["type"],
                  "undo": len(app.viewport.history.undo_stack)}
        with Path(__file__).with_suffix(".jsonl").open("a") as stream:
            print(json.dumps(record), file=stream)

    app.add_menu_action("Read hover", snapshot)


@pytest.mark.window
@pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")
def test_pointer_over_drawer_rows_previews_without_filing(tmp_path):
    import inspect
    import json
    from formats import igz
    from tests.test_council_repeats_window import Session, SETUP, VIEW

    scene = Scene()
    place(History(scene), bench(), "1800")
    original = tmp_path / "bench.built"
    igz.save_scene(scene, original)
    window = Session(tmp_path / "window", original, [[.9, .35, .9]],
                     [[-.8, -.4, -.3], [2.5, 1.3, 1.4]], {"kind": "iso"})
    plugin = window.plugins / "hover.py"
    plugin.write_text(inspect.getsource(inspect_hover).replace("def inspect_hover(", "def setup("))
    sample = "menu extension:hover:0"
    window.launch([SETUP, VIEW, "wait 250", f"double {window.px[0]}", "wait 350",
                   "click 1190 618", "wait 350",  # Types · Open table
                   "move 211 672", "wait 300", sample,
                   "move 211 700", "wait 300", sample,
                   "move 650 500", "wait 300", sample])
    seen = [json.loads(row) for row in plugin.with_suffix(".jsonl").read_text().splitlines()]
    assert [r["preview"] for r in seen] == ["1200", "1800", False]
    assert all(r["type"] == "1800" and r["undo"] == seen[0]["undo"] for r in seen)


def _context_labels(scene, group):
    import built_core
    scene.begin_group_edit(group)
    try:
        return {row[0][1]: row[0][2] for row in built_core.project_context_rows(scene, "", set())}
    finally:
        scene.end_group_edit()


def test_the_tree_inside_an_edit_says_each_parts_recipe():
    from built_core.history import MakeComponentOfCommand, MakeNestedGroupCommand
    from tests.test_live_recipes import apply
    scene = Scene()
    history = History(scene)
    flat = lambda w, h: {"library": "basic/flat", "family": "rectangle", "params": {"width": w, "height": h, "web": 0, "flange": 0}}
    apply(history, "create_sweeps", sweeps=[dict(profile=flat(1800, 700), path=dict(points=[[0, 0, .86]], depth=40, dir=[0, 0, 1]),
                                                 attachment="bottom_left")])
    top = scene.groups[-1]
    top.name = "Top"
    apply(history, "create_sweeps", sweeps=[dict(profile=flat(30, 100), path=dict(points=[[0, 0, .7], [1.8, 0, .7]]))
                                            for _ in range(2)])
    rails = scene.groups[-2:]
    make = MakeNestedGroupCommand([], [], rails, name="Rails")
    history.execute(make)
    history.execute(MakeComponentOfCommand([], [], [top, make.container], name="Workbench"))
    labels = _context_labels(scene, scene.groups[-1])
    assert labels["Top"] == "Extrude · 40"
    assert labels["Rails"] == "Group"
    # A template copy's generated parts are named by its contents.
    copy = place(history, bench(), "1800")
    labels = _context_labels(scene, copy)
    assert labels["Top"] == "Box · W × D × 40"
    assert labels["Shelf slat"] == "Repeat · 11"
    assert labels["Drawer left"] == "Box · 500 × 400 × 150 · Show when drawer == 'Left' or drawer == 'Both'"


def stud_wall():
    """Studs, plates, noggings and one brace under a Stud wall assembly rule
    whose Plate role is a compound condition (board A7)."""
    from built_core.history import MakeNestedGroupCommand
    from built_core.layers import Layer
    from tests.test_live_recipes import apply
    from tests.test_member_roles import steel_model, place as members
    scene, h = steel_model()
    paths = [((x, 0, 0.045), (x, 0, 2.355)) for x in (0, 0.6, 1.2)]
    paths += [((0, 0, 0), (1.2, 0, 0)), ((0, 0, 2.4), (1.2, 0, 2.4)), ((0, 0, 1.2), (0.6, 0, 1.2)), ((0.1, 0, 0.1), (1.1, 0, 2.3))]
    parts = members(h, *paths, key="basic/timber")
    for p, name in zip(parts, ["Stud"] * 3 + ["Plate"] * 2 + ["Nogging", "Brace"]):
        p.name = name
    make = MakeNestedGroupCommand([], [], parts)
    h.execute(make)
    wall = make.container
    wall.name = "Stud wall"
    layer = Layer("Framing")
    scene.layers.append(layer)
    apply(h, "set_tag", placements=[wall.uid], tag=layer.key)
    roles = [{"key": "stud", "label": "Stud", "class": "IfcMember", "when": "vertical"},
             {"key": "plate", "label": "Plate", "class": "IfcMember", "takes": "band == 'horizontal' and at in ('bottom', 'top')"},
             {"key": "nogging", "label": "Nogging", "class": "IfcMember", "takes": "band == 'horizontal'"}]
    apply(h, "member_assembly_rule", assembly=dict(key="stud_wall", label="Stud wall", tags=[layer.key], classes=[],
          **{"class": "IfcWall"}, rule={"roles": roles}))
    return scene, h, wall


def test_an_assemblys_members_say_their_roles_in_the_tree_and_on_the_model():
    """Board A7: inside an assembly each member's row says its role, a
    member no role takes says so with its direction, also in the template
    editor's copy; the roles carry their words and their labels' places."""
    import built_core
    scene, h, wall = stud_wall()
    rows = lambda: [(r[0][1], r[0][2]) for r in built_core.project_context_rows(scene, "", set())]
    scene.begin_group_edit(wall)
    shown = rows()
    scene.end_group_edit()
    assert ("Stud", "role Stud · Sweep · 45 × 145") in shown, shown
    assert any(n == "Plate" and w.startswith("role Plate") for n, w in shown)
    assert any(n == "Brace" and w.startswith("no role · sloped") for n, w in shown), shown
    # The template editor edits a copy of the assembly: its rows by their rows.
    session = live.template_edit_begin(h, wall)
    copy = session.copy
    scene._template_assembly = (copy.uid, wall.uid)
    scene.begin_group_edit(copy)
    shown = rows()
    scene.end_group_edit()
    assert any(w.startswith("role Stud") for _, w in shown), shown
    roles = live.template_roles(scene, wall.uid)
    words = {r["label"]: r["words"] for r in roles["roles"]}
    assert words == {"Stud": "upright", "Plate": "level, at the bottom or top", "Nogging": "level"}
    tags = [t["text"] for t in roles["tags"]]
    assert tags == ["Stud · upright", "Plate · level, at the bottom or top", "Nogging · level", "No role · sloped"]
    assert all(len(t["points"]) == 1 and len(t["points"][0]) == 3 for t in roles["tags"])


def test_a_measured_parameter_keeps_its_short_key_and_a_tenth_of_a_millimetre():
    scene = Scene()
    history = History(scene)
    copy = box_component(scene)
    session = live.template_edit_begin(history, copy)
    live.template_param_from_dimension(session, {"point": [0, 0, 0], "normal": [-1, 0, 0]},
                                       {"point": [1799.99996, 0, 0], "normal": [1, 0, 0]}, "W")
    live.template_edit_op(session, {"op": "param_rename", "key": "W", "value": "Width"})
    reply = live.template_edit_op(session, {"op": "types_set", "value": {"name": "Bench {W}"}})
    width, = reply["inspector"]["params"]
    assert (width["key"], width["name"], width["expr"]) == ("W", "Width", 1800.0)
    assert reply["inspector"]["template"]["types"]["name"] == "Bench {W}"
    assert session.copies["count"] == 1
    live.template_edit_cancel(session)


def inspect_selection(app):
    import json
    from pathlib import Path

    def snapshot():
        names = [getattr(s, "name", None) for s in app.scene.selection]
        with Path(__file__).with_suffix(".jsonl").open("a") as stream:
            print(json.dumps(names), file=stream)

    app.add_menu_action("Read selection", snapshot)


@pytest.mark.window
@pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")
def test_a_click_on_a_generated_part_opens_it_in_the_inspector(tmp_path):
    """A template's parts are drawn from the template, not picked from the
    document: a click on the drawer still selects the drawer."""
    import inspect
    import json
    from formats import igz
    from tests.test_council_repeats_window import Session, SETUP, VIEW

    scene = Scene()
    place(History(scene), bench(), "1800")
    original = tmp_path / "bench.built"
    igz.save_scene(scene, original)
    window = Session(tmp_path / "window", original, [[.9, .35, .9], [.37, 0, .78]],
                     [[-.8, -.4, -.3], [2.5, 1.3, 1.4]], {"kind": "iso"})
    plugin = window.plugins / "selection.py"
    plugin.write_text(inspect.getsource(inspect_selection).replace("def inspect_selection(", "def setup("))
    copy, drawer = window.px
    window.launch([SETUP, VIEW, "wait 250", f"double {copy}", "wait 400", f"move {drawer}", "wait 200",
                   f"click {drawer}", "wait 400", "menu extension:selection:0"])
    seen = [json.loads(row) for row in plugin.with_suffix(".jsonl").read_text().splitlines()]
    assert seen == [["Drawer left"]]
