# SPDX-License-Identifier: GPL-3.0-or-later
"""A search's matches deep in a model: from the fourth level down, a row
whose only shown child is one row folds into it, so the match is named by
its path ("Level 3 › Level 4 › Level 5 › Bracket 12") instead of being
indented out of the column; the dock paints the path with the match's name
whole and the full path on hover. The first levels (files, Not filed, top
nodes) keep their own rows."""
from tests.test_browser_filter import project_with
from tests.test_project_occurrences import _container, _group


def _deep(depth=6):
    inner = [_group("Bracket 12"), _group("Plate 3")]
    for level in reversed(range(1, depth)):
        inner = [_container(f"Level {level}", inner)]
    return project_with(*inner, _group("Outside"))


def _rows(project, query):
    project.action("filter", query)
    return [(text[1], state[0]) for text, state in project.view.renderer.calls["ui_set_tree"][0]]


def test_a_single_deep_match_is_one_row_named_by_its_path():
    rows = _rows(_deep(), "bracket")
    names = [name for name, _ in rows]
    # Not filed, Level 1 and Level 2 keep their rows; the chain below folds.
    assert names[:3] == ["Not filed", "Level 1", "Level 2"], names
    assert ("Level 3 › Level 4 › Level 5 › Bracket 12", 3) in rows, rows


def test_shallow_matches_and_rows_with_several_matches_stay_rows_of_their_own():
    rows = _rows(_deep(), "level 2")
    assert [name for name, _ in rows if "›" in name] == [], rows
    rows = _rows(_deep(), "*t*")              # Bracket 12 and Plate 3 both match
    # The chain folds down to the row holding both; they stay rows of their own.
    assert ("Level 3 › Level 4 › Level 5", 3) in rows, rows
    assert ("Bracket 12", 4) in rows and ("Plate 3", 4) in rows, rows
