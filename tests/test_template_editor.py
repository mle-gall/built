# SPDX-License-Identifier: GPL-3.0-or-later
"""The in-place editor shares the template transaction with the viewport."""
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


def test_window_dimension_files_width_and_command_z_restores_plain_copy(tmp_path):
    import os
    import pytest
    from formats import igz
    from tests.test_council_repeats_window import Session, DUMP

    if os.getenv("BUILT_WINDOW_TESTS") != "1":
        pytest.skip("requires native window")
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
        "type Width", "key enter", "wait 350", "click 1034 284", "wait 450", DUMP,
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
