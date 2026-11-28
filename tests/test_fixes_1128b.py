# SPDX-License-Identifier: GPL-3.0-or-later
"""Fix batch 2026-11-28 (evening): title block rows in the user's language,
selection toasts that count objects, toasts without a meaningless button,
and swept members that say what they are."""
from __future__ import annotations

from contextlib import contextmanager

import pytest

from tests.shell_isolation import restore_shell_patches  # noqa: F401
from built_core import i18n
from built_core.group import Group
from built_core.mesh import Mesh
from built_core import Vec3


@contextmanager
def language(code):
    before = i18n.current_language()
    i18n.set_language(code)
    try:
        yield
    finally:
        i18n.set_language(before)


# -- Title block rows (item 2) ------------------------------------------------

def _labels(block):
    return [row[0] for row in block.campos]


def test_a_new_title_block_reads_in_english_from_english_sources():
    from built_core.composition import Cajetin
    with language("en"):
        assert _labels(Cajetin()) == ["PROJECT", "AUTHOR", "DATE", "SCALE", "SHEET"]


def test_a_new_title_block_reads_in_the_users_language():
    from built_core.composition import Cajetin
    with language("es"):
        assert _labels(Cajetin()) == ["PROYECTO", "AUTOR", "FECHA", "ESCALA", "LÁMINA"]
    with language("fr"):
        assert _labels(Cajetin()) == ["PROJET", "AUTEUR", "DATE", "ÉCHELLE", "PLANCHE"]


def test_fields_find_their_row_whatever_language_wrote_it():
    """A file made in Spanish keeps its rows: SCALE sets its ESCALA row,
    {sheet} reads its LÁMINA row, and a French block's rows work too."""
    from built_core.composition import Cajetin, Composicion, expand_fields, set_field_context
    with language("en"):
        old = Cajetin(campos=[["PROYECTO", "Casa"], ["ESCALA", ""], ["LÁMINA", "A-1"]])
        old.set_field("SCALE", "1:50")
        old.set_field("DATE", "28/11/2026")
        assert old.campos == [["PROYECTO", "Casa"], ["ESCALA", "1:50"], ["LÁMINA", "A-1"],
                              ["DATE", "28/11/2026"]]
    with language("fr"):
        comp = Composicion(name="Plan")
        comp.cajetin = Cajetin()
        comp.cajetin.set_field("SHEET", "B-2")
        assert ["PLANCHE", "B-2"] in comp.cajetin.campos
        set_field_context(comp=comp)
        try:
            assert expand_fields("{sheet}") == "B-2"
        finally:
            set_field_context()


def test_a_new_sheets_title_block_gets_its_date_and_scale_in_its_own_rows():
    from built_core.composition import Cajetin
    with language("es"):
        block = Cajetin()
        block.set_field("DATE", "28/11/2026")
        block.set_field("SCALE", "1:100")
        rows = dict(block.campos)
        assert rows["FECHA"] == "28/11/2026" and rows["ESCALA"] == "1:100"
        assert len(block.campos) == 5


# -- Selection toasts (item 4) -------------------------------------------------

def _box(x=0.0):
    mesh = Mesh()
    p = [Vec3(x + (i & 1), (i >> 1) & 1, i >> 2) for i in range(8)]
    for q in ([0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]):
        mesh.add_face([p[i] for i in q])
    return mesh


def _toast(win):
    return win._chrome_history[0].title


def test_select_all_counts_objects_with_their_plural(native_host):
    win = native_host.window
    scene = win.viewport.scene
    scene.groups.extend(Group(_box(2.0 * i), name=f"Box {i}") for i in range(3))
    scene.version += 1
    win._on_select_all()
    assert _toast(win) == "Selected 3 objects"
    win._on_select_none()
    assert _toast(win) == "Deselected 3 objects"
    win._on_select_none()
    assert _toast(win) == "Nothing selected"
    with language("ru"):
        win._on_select_all()
        assert _toast(win) == "Выбрано: 3 объекта"
    with language("pl"):
        win._on_select_all()
        assert _toast(win) == "Zaznaczono: 3 obiekty"


def test_select_all_names_loose_geometry_by_kind(native_host):
    win = native_host.window
    scene = win.viewport.scene
    scene.groups.append(Group(_box(), name="Box"))
    for face in list(_box(3.0).faces):
        scene.mesh.add_face(list(face.vertices))
    scene.version += 1
    win._on_select_all()
    assert _toast(win) == "Selected 1 object, 6 faces, 12 edges"


def test_one_object_is_singular(native_host):
    win = native_host.window
    scene = win.viewport.scene
    scene.groups.append(Group(_box(), name="Box"))
    scene.version += 1
    win._on_select_all()
    assert _toast(win) == "Selected 1 object"


def test_the_open_toast_has_no_button(native_host, tmp_path, monkeypatch):
    """"Opened Trio.built" had a "Show" button: the project is already in
    front, so there was nothing to show."""
    from built_render import chrome_dialogs as cd
    win = native_host.window
    monkeypatch.setattr(cd, "live", lambda parent: win.view if parent is win else None)
    bar, _ = win._import_progress("Opening Trio.built…", monotonic=True)
    cd.opened(bar, win, str(tmp_path / "Trio.built"))
    row = cd.history(win)[0]
    assert row.title == "Opened Trio.built"
    assert row.action_label == "" and row.action is None


# -- What a swept member says it is (items 6 and 7) ---------------------------

def test_a_catalogue_member_keeps_its_designation_and_a_flat_bar_reads_by_its_size():
    """The inspector's Profile read "HE 200 × 190" for an HE 200 A: only a
    size the element re-dimensions (a flat bar, a slab's outline) is named
    by its width and height."""
    from built_core import command_protocol as live
    from built_core.history import History
    from built_core.scene import Scene
    from tests.test_slab_footing_presets import column, slab
    h = History(Scene())
    member = column(h)
    # Its type's name (Types: HE 200 A is HEA › 200), never "HE 200 × 190".
    assert live.live_sweep(h.scene, member.uid)["profile_name"] == "HEA 200"
    plate = slab(h, width=4000, height=3000)
    assert live.live_sweep(h.scene, plate.uid)["profile_name"].endswith("4000 × 3000")
