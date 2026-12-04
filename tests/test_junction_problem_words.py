# SPDX-License-Identifier: GPL-3.0-or-later
"""The Junctions › Problems view reads as words (polish 2026-12-03 items 1–2).

A group heading is the criterion's words from one table
(built_types/src/problems.rs), never its key ("copy gone"). A row names the
members by their own names, the host or main last; a member still named after
its section (as placed from Library › Profiles) reads as its class and a short
id, so two problems on members of the same sections never look the same."""
from built_core import command_protocol as cp
from built_core.history import History
from built_core.scene import Scene
from tests.test_repeat_refs import column_pairs, set_rule


def problems(scene, *open_keys):
    scene._junction_view = "problems"
    return cp.junction_view_rows(scene, ["jv:", *open_keys])


def test_problem_headings_are_words_and_rows_tell_members_apart():
    scene = Scene()
    h = History(scene)
    cols, beams = column_pairs(h)
    from tests.test_repeat_refs import CAP
    found = [s for s in cp.junction_suggest(scene, CAP)["suggestions"] if s["fit"] == "match"]
    from tests.test_live_recipes import apply
    apply(h, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found])
    # One copy fewer: the plates on its two columns lose their member.
    set_rule(h, count=1, step=2500)
    heads = [r for r in problems(scene) if r[3] == "junction-problem"]
    assert [r[1] for r in heads] == ["Repeat copy removed"], heads
    key = heads[0][0]
    rows = [r for r in problems(scene, key) if r[3] == "junction-failure"]
    assert len(rows) == 2, rows
    labels = [r[1] for r in rows]
    assert labels == sorted(labels), "rows keep one order"
    # Distinct, by member, never by section sizes.
    assert len(set(labels)) == 2, labels
    sections = {g.name for g in [*cols, *beams]}
    for label in labels:
        parts = label.split(" · ")
        assert not set(parts) & sections, label
        # The gone column's copy, then the beam it sat under (the main) last.
        assert "(copy 2)" in parts[0] and parts[0].startswith("Column #"), label
        assert parts[-1].startswith("Beam #"), label
    # The failed term is the row's label cell: words, not a key.
    assert all("copy 2" in r[2] and "_" not in r[2] for r in rows), rows


def test_a_named_member_reads_by_its_name():
    scene = Scene()
    h = History(scene)
    cols, beams = column_pairs(h)
    cols[0].name = "C1"
    beams[0].name = "Ridge beam"
    from tests.test_repeat_refs import CAP
    from tests.test_live_recipes import apply
    found = [s for s in cp.junction_suggest(scene, CAP)["suggestions"] if s["fit"] == "match"]
    apply(h, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found])
    scene._junction_view = "detail"
    detail_rows = cp.junction_view_rows(scene, ["jv:", f"jd:{CAP}"])
    labels = [r[1] for r in detail_rows if r[4] == 2]
    assert "C1 · Ridge beam" in labels, labels
