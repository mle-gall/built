# SPDX-License-Identifier: GPL-3.0-or-later
"""A search's matches deep in a linked file: the chain of rows above a
single match folds into the match's row, named by its path ("Track ›
Ties › A-416"), so the match is not indented out of the column; the dock
paints the path with the match's name whole and the full path on hover."""
from pathlib import Path

import pytest


@pytest.fixture(scope="module")
def host(tmp_path_factory):
    from tests.composite_fixture import build
    return Path(build(tmp_path_factory.mktemp("deep-search"), 600, scale=0.2)["host"])


def _search(host, query):
    from built_core.scene import Scene
    from formats import igz
    from tests.test_project_drawing_filters import Project
    scene = Scene()
    igz.load_into(scene, host)
    project = Project(scene=scene)
    project.rows()
    for _ in range(40):            # the index reads a slice per frame
        project.action("filter", query)
    return [(text[1], state[0]) for text, state in project.view.renderer.calls["ui_set_tree"][0]]


def test_a_single_deep_match_is_one_row_named_by_its_path(host):
    rows = _search(host, "A-416")
    names = [name for name, _ in rows]
    assert "Track › Ties › A-416" in names, names
    # The linked file keeps its own row, and the match sits right under it.
    file = next(i for i, (name, _) in enumerate(rows) if name == "A.igz")
    assert rows[file + 1] == ("Track › Ties › A-416", rows[file][1] + 1)


def test_rows_holding_several_matches_stay_rows_of_their_own(host):
    names = [name for name, _ in _search(host, "A-41")]
    # A-41, A-410 … A-419 sit under every tag: the tag rows stay.
    assert any(name.endswith("Ties") or name == "Ties" for name in names), names
    assert "A-410" in names or any(name.endswith("› A-410") for name in names), names
