# SPDX-License-Identifier: GPL-3.0-or-later
"""A linked ride whose tags were reorganised after its filing was proposed
(composite_fixture.build_reorganised): its one top node, Ride, is the link's
row, so its filing shows at the host's top level.

Every tag has a row without searching: a tag no node files by sits inside
its folders, and a folder the filing already has at that spot is that node
(Ride > Reference > Clearance > Ride Envelope under the filing's own
Reference, not in a second Ride after it). A node whose recipe names a tag
the file no longer has says so on its row."""
from pathlib import Path

import pytest


@pytest.fixture(scope="module")
def tree(tmp_path_factory):
    from built_core.scene import Scene
    from formats import igz
    from tests.composite_fixture import build_reorganised
    from tests.test_project_drawing_filters import Project
    paths = build_reorganised(tmp_path_factory.mktemp("reorganised"))
    scene = Scene()
    igz.load_into(scene, Path(paths["host"]))
    project = Project(scene=scene)
    for _ in range(8):                       # open every row
        rows = project.rows()
        closed = [k for k, (_, state) in rows.items() if state[7] and not state[8]]
        if not closed:
            break
        for k in closed:
            project.action("toggle", k)
    return project.view.renderer.calls["ui_set_tree"][0]


def _path(rows, name):
    """The names of the rows above `name`'s row, top first."""
    at = next(i for i, (text, _) in enumerate(rows) if text[1] == name)
    depth, path = rows[at][1][0], [name]
    for text, state in reversed(rows[:at]):
        if state[0] < depth:
            path.insert(0, text[1])
            depth = state[0]
    return path


def test_a_tag_no_node_files_by_sits_in_the_filings_own_folders(tree):
    names = [text[1] for text, _ in tree]
    assert _path(tree, "Ride Envelope") == ["space_ride.igz", "Reference", "Clearance", "Ride Envelope"]
    # The reorganised tags take their places the same way, and no second
    # Ride or Reference row is made for them.
    assert _path(tree, "Lines") == ["space_ride.igz", "Reference", "Construction", "Lines"]
    assert names.count("Reference") == 1 and "Ride" not in names
    # Its placements are listed under it.
    at = names.index("Ride Envelope")
    assert [text[1] for text, _ in tree[at + 1:at + 4]] == [f"Ride Envelope {1000 + i}" for i in range(3)]


def test_a_node_naming_a_tag_that_is_gone_says_what_it_looks_for(tree):
    rows = {text[1]: text for text, _ in tree}
    for old in ("Construction lines", "Reference images and planes", "Reference models"):
        assert rows[old][3] == f"No tag «{old}»", rows[old][3]
    # A node whose tag is there says nothing of the kind, nor does a folder
    # node, whose recipe names its tag folder.
    for there in ("Rails", "Track", "Reference", "Clearance"):
        assert not rows[there][3].startswith("No tag"), (there, rows[there][3])
