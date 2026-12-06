"""The sheet record (P6 slice S1, docs/documentation.md §1.1, §1.4, §1.7):
numbers, revisions, issues with kept drawings, the derived status, and the
issued-sheet freeze of the redraw cache wired to real revisions.

Models are synthetic (tests/test_sheet_redraw_budgets.fixture,
scripts/sheets_fixture.py); files go to tmp_path.
"""
import json
import zipfile
from pathlib import Path
from types import SimpleNamespace

import numpy as np
import pytest

from tests.test_sheet_redraw_budgets import fixture

ROOT = Path(__file__).resolve().parents[1]


def _history(scene):
    from built_core.history import History
    return History(scene)


def _settle(view, rounds=400):
    """Run the window's redraw ticks until nothing is left to draw."""
    import time
    from built_render import sheet_frames
    for _ in range(rounds):
        if not sheet_frames._redraw_tick(view):
            return
        time.sleep(0.005)
    raise AssertionError("the redraw never settled")


def _segs(view, sheet):
    from built_render import sheet_frames
    contents, _, _, errors = sheet_frames.frame_contents(view, [sheet])
    assert errors == []
    return contents[sheet.frames[0]._doc_key]["segs"].copy()


def _issued(purpose="For comment"):
    """A plan sheet issued as P01 from a window, with its history."""
    from built_render import sheet_frames
    view, sheet, frame, inside, outside = fixture()
    scene = view.source_viewport.scene
    sheet.uid = "sheet-a"
    sheet.number = "A-101"
    history = _history(scene)
    view.source_viewport.history = history
    _settle(view)
    before = _segs(view, sheet)
    reply = sheet_frames.issue_sheets(view, history, [sheet], purpose)
    assert reply["ok"], reply
    return view, sheet, frame, inside, history, before


def _move(history, group, dx):
    from built_core import Vec3
    from built_core.history import MoveGroupCommand
    history.execute(MoveGroupCommand(group, Vec3(dx, 0, 0)))


# ---- numbers and title-block fields ----------------------------------------------
def test_today_sheets_open_numbered_from_their_title_block(tmp_path):
    from built_core.composition import Composicion
    from built_core.formats.igz import load_into, save_scene
    from built_core.scene import Scene
    scene = Scene()
    titled = Composicion(name="Plans")
    titled.cajetin = titled.default_cajetin()
    titled.cajetin.set_field("SHEET", "A-101")
    plain = Composicion(name="Notes")
    scene.compositions.extend([titled, plain])
    path = tmp_path / "today.igz"
    save_scene(scene, path, backup=False)
    # A file as written before sheets had numbers.
    doc = json.loads(path.read_text())
    for raw in doc["scene"]["compositions"]:
        assert raw.pop("number")                       # written numbered today
        for row in (raw.get("cajetin") or {}).get("campos", []):
            if row[1] == "{sheet.number}":
                row[1] = "A-101"
    path.write_text(json.dumps(doc))
    back = Scene()
    load_into(back, path)
    a, b = back.compositions
    assert (a.number, b.number) == ("A-101", "S-2")
    # The block's sheet row now reads the record, so a renumber reaches the paper.
    row = next(r for r in a.cajetin.campos if r[1] == "{sheet.number}")
    assert row
    from built_core.composition import expand_fields, set_field_context
    a.number = "A-102"
    set_field_context(comp=a, scene=back)
    try:
        assert expand_fields("{lamina}") == "A-102"
    finally:
        set_field_context()


def test_title_block_fields_read_the_record():
    from built_core.composition import Composicion, expand_fields, set_field_context
    from built_core.scene import Scene
    scene = Scene()
    a, b = Composicion(name="Ground floor"), Composicion(name="Roof")
    for s in (a, b):
        s.set = "permit"
    a.number = "A-201"
    a.revisions = [{"rev": "P01", "issue": "001", "date": "2026-12-01", "purpose": "", "drawn": "x"},
                   {"rev": "P02", "issue": "002", "date": "2026-12-04", "purpose": "", "drawn": "y"}]
    scene.compositions.extend([a, b])
    set_field_context(comp=a, scene=scene, index=0, total=2)
    try:
        text = "{sheet.number} {sheet.title} {sheet.rev} {sheet.rev_date} {set.name} {set.count}"
        assert expand_fields(text) == "A-201 Ground floor P02 2026-12-04 permit 2"
    finally:
        set_field_context()


def test_a_new_or_copied_sheet_gets_its_own_number_uid_and_no_revisions():
    from built_core.composition import Composicion
    from built_core.history import InsertSheetCommand
    from built_core.scene import Scene
    scene = Scene()
    history = _history(scene)
    first = Composicion(name="Plan")
    history.execute(InsertSheetCommand(first))
    first.number = "A-109"
    first.uid = "issued-sheet"
    first.revisions = [{"rev": "P01", "issue": "001", "date": "", "purpose": "", "drawn": ""}]
    copy = Composicion.from_dict(first.to_dict())
    history.execute(InsertSheetCommand(copy))
    assert copy.number == "A-110" and copy.uid == ""
    assert list(copy.revisions) == [] and copy.made_by is None
    history.undo()
    assert len(scene.compositions) == 1


# ---- status ----------------------------------------------------------------------
def test_status_from_fake_stamps():
    from built_core import sheet_status
    def word(**facts):
        return sheet_status(facts)["word"]
    assert word(state="issued", rev="P02", changed=False) == "Up to date"
    assert word(state="issued", rev="P02", changed=True) == "Changed since P02"
    assert word(state="issued", rev="P02", changed=None) == "Out of date"
    assert word(state="open", rev="P03", pending=True) == "Out of date"
    assert word(left_out=True) == "Left out"
    s = sheet_status({"hand": True, "lost": 2})
    assert (s["hand"], s["lost"], s["key"]) == (True, 2, "up_to_date")


# ---- issues ----------------------------------------------------------------------
def test_an_issue_appends_keeps_a_pdf_and_never_renumbers():
    import built_core as core
    from built_render import sheet_frames
    view, sheet, frame, inside, history, before = _issued()
    scene = view.source_viewport.scene
    assert [(r["rev"], r["issue"]) for r in sheet.revisions] == [("P01", "001")]
    kept = core.sheet_issued_drawing(scene, sheet)
    assert kept["pdf"][:4] == b"%PDF" and kept["purpose"] == "For comment"
    receipt = core.decode_receipt(kept["frames"])
    np.testing.assert_array_equal(receipt[frame.uid or 0][0]["segs"], before)
    # Issued: the paper never redraws, whatever the model does.
    _move(history, inside, 3.0)
    _settle(view)
    np.testing.assert_array_equal(_segs(view, sheet), before)
    status = sheet_frames.sheet_status(view, sheet)
    assert status["word"] == "Changed since P01", status
    # The next revision follows the model again; issuing it never touches P01.
    assert core.command_protocol.run(history, "sheet_rev_start", sheet=sheet)["rev"] == "P02"
    _settle(view)
    assert not np.array_equal(_segs(view, sheet), before)
    assert sheet_frames.issue_sheets(view, history, [sheet], "For construction")["ok"]
    assert [(r["rev"], r["issue"]) for r in sheet.revisions] == [("P01", "001"), ("P02", "002")]
    p01 = core.sheet_issued_drawing(scene, sheet, "P01")
    assert p01["pdf"] == kept["pdf"] and p01["drawn"] == kept["drawn"]
    assert [i["key"] for i in scene.sheet_issues["issues"]] == ["001", "002"]
    assert sheet_frames.sheet_status(view, sheet)["word"] == "Up to date"
    # Undo takes the issue back whole; redo brings it back.
    history.undo()
    assert [r["rev"] for r in sheet.revisions] == ["P01", "P02"]
    assert sheet.revisions[-1]["issue"] == "" and len(scene.sheet_issues["issues"]) == 1
    history.redo()
    assert sheet.revisions[-1]["issue"] == "002"


def test_an_issued_sheet_not_changed_is_up_to_date_after_its_redraw():
    from built_render import sheet_frames
    view, sheet, frame, inside, history, before = _issued()
    _settle(view)
    assert sheet_frames.sheet_status(view, sheet)["word"] == "Up to date"
    # An edit far from the frame's scope changes nothing it prints.
    outside = view.source_viewport.scene.groups[1]
    _move(history, outside, 1.0)
    _settle(view)
    assert sheet_frames.sheet_status(view, sheet)["word"] == "Up to date"


def _built(tmp_path, scene, name="model.built"):
    from built_core.formats.igz import save_scene
    path = tmp_path / name
    save_scene(scene, path, backup=False)
    return path


def _reopen(path):
    from built_core.formats.igz import load_into
    from built_core.camera import OrbitCamera
    from built_core.scene import Scene
    scene = Scene()
    load_into(scene, path)
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=scene, camera=OrbitCamera()),
                           window=lambda: None)
    return scene, view


def test_the_issued_drawing_survives_save_reopen_and_recovery(tmp_path):
    import built_core as core
    from built_core import snapshot_steps
    from formats import igz
    view, sheet, frame, inside, history, before = _issued()
    scene = view.source_viewport.scene
    _move(history, inside, 3.0)                       # the model moves on
    path = _built(tmp_path, scene)
    names = zipfile.ZipFile(path).namelist()
    assert "issued/001/A-101 P01.pdf" in names and "issued/001/A-101 P01.frames" in names
    back, bview = _reopen(path)
    (s,) = back.compositions
    assert core.sheet_rev_state(back, s)["state"] == "issued"
    _settle(bview)
    np.testing.assert_array_equal(_segs(bview, s), before)
    # Recovery autosave carries them too.
    steps = snapshot_steps(scene)
    while True:
        try:
            next(steps)
        except StopIteration as done:
            snapshot = done.value
            break
    rec = tmp_path / "recovery.built"
    igz.write_prepared(snapshot, rec, background=True)
    again, aview = _reopen(rec)
    _settle(aview)
    np.testing.assert_array_equal(_segs(aview, again.compositions[0]), before)


def test_changing_where_issued_drawings_are_kept_moves_them(tmp_path):
    import built_core as core
    view, sheet, frame, inside, history, before = _issued()
    scene = view.source_viewport.scene
    path = _built(tmp_path, scene)
    folder = tmp_path / "model issued"
    assert not folder.exists()
    assert core.command_protocol.run(history, "set_issued_store", store="folder")["ok"]
    _built(tmp_path, scene)
    assert (folder / "001" / "A-101 P01.pdf").read_bytes()[:4] == b"%PDF"
    assert not [n for n in zipfile.ZipFile(path).namelist() if n.startswith("issued/")]
    back, bview = _reopen(path)
    assert core.sheet_issued_store(back) == "folder"
    _settle(bview)
    np.testing.assert_array_equal(_segs(bview, back.compositions[0]), before)
    # And back inside the file: the folder copies go.
    h2 = _history(back)
    assert core.command_protocol.run(h2, "set_issued_store", store="file")["ok"]
    _built(tmp_path, back)
    assert not folder.exists()
    assert "issued/001/A-101 P01.pdf" in zipfile.ZipFile(path).namelist()
    third, tview = _reopen(path)
    _settle(tview)
    np.testing.assert_array_equal(_segs(tview, third.compositions[0]), before)


def test_a_missing_folder_drawing_says_so(tmp_path):
    import shutil
    import built_core as core
    from built_render import sheet_frames
    view, sheet, frame, inside, history, before = _issued()
    scene = view.source_viewport.scene
    core.command_protocol.run(history, "set_issued_store", store="folder")
    path = _built(tmp_path, scene)
    shutil.rmtree(tmp_path / "model issued")
    back, bview = _reopen(path)
    _settle(bview)
    assert sheet_frames.sheet_status(bview, back.compositions[0])["missing"]


def test_compare_against_an_issued_revision_works_offline(tmp_path):
    """The kept page and frames come from the file alone: copied by itself
    to another folder, the model still shows P01 as issued."""
    import shutil
    import built_core as core
    from built_render import sheet_frames
    view, sheet, frame, inside, history, before = _issued()
    scene = view.source_viewport.scene
    core.command_protocol.run(history, "sheet_rev_start", sheet=sheet)
    _move(history, inside, 3.0)
    _built(tmp_path, scene)
    away = tmp_path / "elsewhere"
    away.mkdir()
    shutil.copy(tmp_path / "model.built", away / "model.built")
    back, bview = _reopen(away / "model.built")
    (s,) = back.compositions
    p01 = core.sheet_issued_drawing(back, s, "P01")
    assert p01["pdf"][:4] == b"%PDF"
    _settle(bview)
    now = _segs(bview, s)
    assert not np.array_equal(now, before)
    (rev, member), = core.sheet_issued_revisions(back, s)
    bview._sheet_compare = {s._doc_key: member}
    _settle(bview)
    np.testing.assert_array_equal(_segs(bview, s), before)
    bview._sheet_compare = {}
    _settle(bview)
    np.testing.assert_array_equal(_segs(bview, s), now)
    assert sheet_frames.sheet_status(bview, s)["state"] == "open"


# ---- the window: Issue, Start and the Q3 prompt ---------------------------------
from tests.test_sheets_workspace import host  # noqa: E402,F401  (the headless window)


@pytest.fixture
def win(host, monkeypatch):
    """Shaded views render as a small picture (the recording renderer draws none)."""
    def pixels(w, h, **options):
        return 2, 2, bytes((200, 2, 3, 255) * 4)
    monkeypatch.setattr(host.view, "render_pixels", pixels)
    return host
from tests.shell_isolation import restore_shell_patches  # noqa: E402,F401  (autouse)


def test_the_q3_prompt_appears_once_per_sheet(win):
    host = win
    from tests.test_sheets_workspace import _act, _sheets
    from tests.test_sheets_workspace import _run_actions as run

    def _run_actions(host, *actions):
        run(host, *actions)
        host.view.draw_frame()
    ws = _sheets(host)
    rec = host.view.renderer
    comp = ws.composer.comp
    text = comp.texts[0]
    prompts = lambda: [a for n, a in rec.calls if n == "ui_set_sheet_prompt"]
    _act(host, "issue\x1fsheet")
    assert "Issue" in prompts()[-1][0]
    _act(host, "answer\x1fissue\x1fFor comment")
    assert [r["rev"] for r in comp.revisions] == ["P01"] and comp.revisions[0]["purpose"] == "For comment"
    import time
    for _ in range(400):                    # the live redraw behind the frozen paper
        host.view.draw_frame()
        record = rec.page()["choices"]["record"]
        if record["key"] != "out_of_date":
            break
        time.sleep(0.01)
    assert (record["state"], record["rev"]) == ("issued", "P01")
    # Issuing changed nothing it prints (its shaded view included).
    assert record["word"] == "Up to date", record
    asked = len(prompts())
    x = text.x_mm
    _run_actions(host, f"sheets:set\x1f{text._doc_key}\x1f" + json.dumps({"x_mm": x + 10}))
    assert len(prompts()) == asked + 1 and text.x_mm == x        # asked, nothing changed yet
    assert "P02" in prompts()[-1][1]
    _act(host, "answer\x1frev\x1f")
    assert text.x_mm == x + 10 and comp.revisions[-1]["rev"] == "P02"
    _run_actions(host, f"sheets:set\x1f{text._doc_key}\x1f" + json.dumps({"x_mm": x + 20}))
    _run_actions(host, f"sheets:set\x1f{text._doc_key}\x1f" + json.dumps({"y_mm": 30.0}))
    assert len(prompts()) == asked + 1 and text.x_mm == x + 20   # once per sheet
    # A lock prints nothing: it never asks.
    _act(host, "issue\x1fsheet")
    _act(host, "answer\x1fissue\x1f")
    asked = len(prompts())
    _run_actions(host, f"sheets:set\x1f{text._doc_key}\x1f" + json.dumps({"locked": True}))
    assert len(prompts()) == asked and text.locked
    # Cancel keeps the sheet as issued.
    _run_actions(host, f"sheets:set\x1f{text._doc_key}\x1f" + json.dumps({"x_mm": 5.0}))
    _act(host, "answer\x1fcancel\x1f")
    assert text.x_mm == x + 20 and comp.revisions[-1]["issue"]
    assert host.errors == []


def test_the_register_row_and_the_store_option(win):
    host = win
    from tests.test_sheets_workspace import _act, _sheets
    ws = _sheets(host)
    rec = host.view.renderer
    comp = ws.composer.comp
    _act(host, "issue\x1fsheet")
    _act(host, "answer\x1fissue\x1f")
    host.view.draw_frame()
    import json
    row = json.loads(ws.sheet_rows())["groups"][0]["sheets"][0]
    assert row["number"] == comp.number and row["rev"] == "P01"
    _, menu = ws.cluster()
    sheet_menu = dict(menu)["Sheet"]
    store = next(i for i in sheet_menu if i[1] == "Issued drawings in folder")
    assert store[4] == 0
    ws._toggle_store()
    import built_core as core
    assert core.sheet_issued_store(ws.composer._scene()) == "folder"
    assert host.errors == []


def test_a_model_edit_seen_only_by_a_shaded_view_changes_an_issued_sheet(win):
    """Issued, reopened state: the shaded view's paper is frozen, and an edit
    of the model it shows says Changed since P01."""
    import time
    from tests.test_sheets_workspace import _act, _sheets
    host = win
    ws = _sheets(host)
    rec = host.view.renderer
    comp = ws.composer.comp
    assert comp.frames[1].style != "vectorial"
    _act(host, "issue\x1fsheet")
    _act(host, "answer\x1fissue\x1f")

    def record(word):
        for _ in range(400):
            host.view.draw_frame()
            r = rec.page()["choices"]["record"]
            if r["word"] == word:
                return r
            time.sleep(0.01)
        return r
    assert record("Up to date")["word"] == "Up to date"
    import built_core as core
    history = ws._history()
    reply = core.command_protocol.run(history, "add_edge", a=[6.0, 4.0, 3.2], b=[6.0, 4.0, 9.0])
    assert reply["ok"], reply
    assert record("Changed since P01")["word"] == "Changed since P01"
    assert host.errors == []
