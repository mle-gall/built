# SPDX-License-Identifier: GPL-3.0-or-later
"""The Project tree on huge composites (perf/composite-tree, 2026-12-03).

Every tag of a linked file has a row under the file without searching,
also when the file has a filing structure that does not file by it (a tag
added after the structure was proposed: hidden, empty, nested, accented).
A search reads every placement once per model version, a slice per frame,
and keeps it: typing then filters in Rust, shows its first page of rows, and
Select all acts on every match. At the owner's scale (several linked files,
200 000 placements, thousands of tags, deep tag folders) typing a letter
then refining it keeps every tree rebuild under a frame (33 ms) and
expanding a file with 2 000 children takes under 50 ms, in the main
thread's CPU time, best of three trials."""
from __future__ import annotations

import os
import time
from pathlib import Path

import pytest

from tests.composite_fixture import LATE_TAGS
from tests.test_tree_links import _View, _Win

FRAME_MS = 33.0
EXPAND_MS = 50.0


class _Window(_Win):
    """The test window, with the toasts it was asked to show."""

    def __init__(self, scene):
        super().__init__(scene)
        self.toasts = []

    def notify(self, tone, text, *_a, **_k):
        self.toasts.append((tone, text))


def _open(host):
    from built_core.scene import Scene
    from formats import igz
    import views.wgpu_ui as wu
    scene = Scene()
    igz.load_into(scene, Path(host))
    win, view = _Window(scene), _View()

    def rows():
        wu._tree(view, win)
        return [dict(key=t[0], name=t[1], depth=n[0], count=n[1], row=n[4], eye=n[5])
                for t, n in view.renderer.calls["ui_set_tree"][0]]

    def search(query):
        """Type a query, then let the frames read the index: the rows and the
        slowest rebuild, in the main thread's CPU time (other processes on a
        shared machine stretch wall time, not the tree's work)."""
        wu._tree_action(win, view, wu.SEP.join(["filter", query]))
        worst, got = 0.0, None
        for _ in range(10000):
            start = time.thread_time()
            got = rows()
            worst = max(worst, (time.thread_time() - start) * 1000)
            if not any(r["key"] == "searching:" for r in got):
                return got, worst
        raise AssertionError("the search index never finished")

    rows()
    return scene, win, view, rows, search


@pytest.fixture(scope="module")
def small(tmp_path_factory):
    """A host linking a structured ride with late tags and a file without structure."""
    from tests.composite_fixture import _file
    folder = tmp_path_factory.mktemp("composite-tags")
    ride = _file(folder / "Ride.igz", {"Ride": None, "Track": "Ride", "Supports": "Ride"},
                 {"Rails": "Track", "Columns": "Supports"}, 400, late=LATE_TAGS,
                 hidden={"Réservations cachées"})
    plain = _file(folder / "Plain.igz", {"Équipements": None, "Sous-sol": "Équipements"},
                  {"Pompes": "Sous-sol", "Vide": "Équipements", "Été": None}, 300,
                  late={"Ajoutée vide": ("Sous-sol", "Équipements", 0)}, structured=False,
                  hidden={"Pompes"})
    host = _file(folder / "Host.igz", {"Site works": None}, {"Paths": "Site works"}, 20, links_to=(ride, plain))
    return host


def _expand_all(view, rows):
    """Open every node row, as a user clicking each chevron does."""
    for _ in range(12):
        got = rows()
        closed = [r["key"] for r in got if r["row"] == 0 and r["key"].startswith("n:") and r["key"] not in view._ui_exp]
        if not closed:
            return got
        view._ui_exp.update(closed)
        view._ui_tree_sig = None
    return rows()


def test_every_tag_of_a_linked_file_has_a_row_without_search(small):
    scene, win, view, rows, _ = _open(small)
    got = _expand_all(view, rows)
    names = [r["name"] for r in got]
    # The structured ride: its nodes, then the tags no node files by.
    for tag in ("Rails", "Columns", *LATE_TAGS):
        assert tag in names, tag
    # The file without a structure: every tag, the empty and hidden ones too.
    for tag in ("Pompes", "Vide", "Été", "Ajoutée vide"):
        assert tag in names, tag
    hidden = next(r for r in got if r["name"] == "Réservations cachées")
    assert hidden["eye"] == 0
    # A late tag sits in its folder, under the file, after the nodes.
    nodes = view._ui_tree["nodes"]
    zone = next(k for k, n in nodes.items() if n["name"] == "Zone été")
    chain, key = [], nodes[zone]["parent"]
    while key:
        chain.append((nodes[key]["name"], nodes[key]["kind"]))
        key = nodes[key]["parent"]
    assert [name for name, _ in chain[:2]] == ["Clearances", "Track"], chain
    assert chain[-1][1] == "link", chain
    # A tag folder the filing already has as a node is that node: no two
    # siblings of one name ("Ride" the node and "Ride" the folder).
    siblings = {}
    for k, n in nodes.items():
        siblings.setdefault(n["parent"], []).append(n["name"])
    for parent, names_under in siblings.items():
        assert len(names_under) == len(set(names_under)), (parent, sorted(names_under))
    # Its placements are under it, not loose at the file's top.
    gabarit = next(k for k, n in nodes.items() if n["name"] == "Gabarit d'enveloppe dégagement")
    assert len(view._ui_tree["direct"][gabarit]) == 3


def test_a_search_shows_a_page_and_select_all_takes_every_match(small):
    import views.wgpu_ui as wu
    scene, win, view, rows, search = _open(small)
    got, _ = search("e")
    more = [r for r in got if r["key"] == "m:search"]
    pick = [r for r in got if r["key"] == "sm:search"]
    assert more and pick, [r["key"] for r in got][-5:]
    assert len(got) <= 200 + 2
    total = pick[0]["count"]
    assert total > 200
    wu._tree_action(win, view, wu.SEP.join(["loose", "sm:search"]))
    # Every match, shown or not, except those on hidden tags (never selected).
    hidden = sum(1 for g in view._ui_tree_search.matches("e") if not scene.entity_visible(g))
    assert hidden and len(scene.selection) == total - hidden
    assert win.toasts[-1] == ("info", f"Selected {total - hidden} of {total} matches: hidden items stay unselected")
    # Show more adds a page; a new query starts on its first page again.
    wu._tree_action(win, view, wu.SEP.join(["loose", "m:search"]))
    assert len(rows()) > len(got)
    got, _ = search("en")
    assert len(got) <= 200 + 2
    # A narrower query keeps only what the wider one matched.
    got, _ = search("enveloppe")
    # A row holding one match folds into it, named by its path: the match is its last name.
    names = {r["name"].split(" › ")[-1] for r in got}
    assert "Gabarit d'enveloppe dégagement" in names and "Enveloppe vide" in names
    # `is:` words read live state: the full walk answers them.
    got, _ = search("is:hidden")
    assert any(r["row"] in (1, 2) for r in got)
    assert not any(r["key"] == "sm:search" for r in got)


@pytest.fixture(scope="module")
def huge(tmp_path_factory):
    from tests.composite_fixture import build_huge
    return build_huge(tmp_path_factory.mktemp("composite-huge"))["host"]


@pytest.mark.slow
@pytest.mark.perf
def test_typing_and_expanding_at_the_owners_scale(huge):
    scene, win, view, rows, search = _open(huge)
    tree = view._ui_tree["tree"]
    placements = sum(len(v) for v in tree.direct.values()) + sum(len(v) for v in tree.links.values())
    assert placements >= 200_000 and len(scene.layers) >= 2_000
    # Best of three trials, as the other release budgets: a busy machine
    # slows one trial, a slow tree slows them all. Each starts cold (a new
    # index, read while the first letter waits).
    timings = {}
    for _trial in range(3):
        search("")
        view._ui_tree_search = None
        for query in ("e", "en", "env", "enve", "enveloppe", "tag 01", "tag 0123"):
            got, worst = search(query)
            timings[query] = min(worst, timings.get(query, worst))
    print({k: round(v, 1) for k, v in timings.items()})
    slow = {k: round(v, 1) for k, v in timings.items() if v >= FRAME_MS}
    assert not slow, f"tree rebuilds over {FRAME_MS} ms while typing: {slow}"
    search("")
    nodes = view._ui_tree["nodes"]
    wide = max((k for k, n in nodes.items() if n["kind"] == "link"),
               key=lambda k: len(view._ui_tree["children"].get(k, ())))
    assert len(view._ui_tree["children"][wide]) >= 2_000
    took = None
    for _trial in range(3):
        view._ui_exp.discard(f"n:{wide}")
        view._ui_tree_sig = None
        rows()
        view._ui_exp.add(f"n:{wide}")
        view._ui_tree_sig = None
        start = time.thread_time()
        got = rows()
        ms = (time.thread_time() - start) * 1000
        took = ms if took is None else min(took, ms)
    print(f"expand {len(view._ui_tree['children'][wide])} children: {took:.1f} ms")
    assert sum(r["depth"] == 1 for r in got) >= 2_000
    assert took < EXPAND_MS, took
