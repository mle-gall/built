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
                   "click 982 360", "wait 250", "click 980 435", "wait 350",
                   "move 430 705", "wait 300", sample,
                   "move 430 731", "wait 300", sample,
                   "move 650 500", "wait 300", sample])
    seen = [json.loads(row) for row in plugin.with_suffix(".jsonl").read_text().splitlines()]
    assert [r["preview"] for r in seen] == ["1200", "1800", False]
    assert all(r["type"] == "1800" and r["undo"] == seen[0]["undo"] for r in seen)
