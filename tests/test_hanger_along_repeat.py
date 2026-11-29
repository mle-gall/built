# SPDX-License-Identifier: GPL-3.0-or-later
"""A junction whose detail trims the joining member (the Joist hanger's end
cut) applies along a Repeat: each copy is cut as a plain solid (general-base
§5.6), every station gets its hanger, and a count change follows."""
from collections import Counter

import pytest

from built_core import command_protocol as cp
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests.addon_cases import _rows
from tests.test_live_recipes import apply

REPEAT = "00000000000000a7"


def rect(b, h):
    return dict(library="basic/flat", family="rectangle", params=dict(width=b, height=h))


def joist_frame():
    scene = Scene()
    h = History(scene)
    rows = {r["uid"]: r for r in _rows("timber-joints")}
    hanger = next(r for r in rows.values() if r["name"] == "Joist hanger")
    apply(h, "preset_update", rows=[rows["9090f8e107a037c2"], hanger])

    def sweep(p, pts):
        apply(h, "create_sweeps", sweeps=[dict(profile=p, path=dict(points=pts))])
        return scene.groups[-1]

    sweep(rect(63, 200), [[0, 0, 0], [4, 0, 0]])
    sweep(rect(63, 200), [[0, 3, 0], [4, 3, 0]])
    joist = sweep(rect(45, 195), [[0.4, 0.0315, 0], [0.4, 2.9685, 0]])
    apply(h, "live_set", row=dict(kind="repeat", v=1, source=joist.uid, uid=REPEAT,
                                   run={"points": [[0.4, 0, 0], [3.6, 0, 0]]}, rule={"divide": 8}))
    return scene, h, hanger


def span_y(g):
    ys = [g.xform.map(v.position).y() for v in g.mesh.vertices]
    return min(ys), max(ys)


def copies(scene):
    """The Repeat's source and its copies: every joist."""
    rep = next(r for r in cp.live_rows(scene) if r["uid"] == REPEAT)
    groups = scene.groups_by_uid()
    return [groups[rep["source"]], *groups[rep["owner"]].children]


def test_the_joist_hanger_applies_along_a_repeat_and_follows_its_count(tmp_path):
    scene, h, hanger = joist_frame()
    match = next(s for s in cp.junction_suggest(scene, hanger["uid"])["suggestions"] if s["fit"] == "match")
    revision = h.revision
    reply = apply(h, "junction_apply", detail=hanger["uid"], bindings=match["roles"], along={"end": "both"})
    assert h.revision == revision + 1
    states = Counter((r["kind"], r["state"]) for r in cp.live_rows(scene))
    assert all(s == "ok" for (_, s) in states), states
    along = next(r for r in cp.live_rows(scene) if r["uid"] == reply["uid"])
    children = [r for r in cp.live_rows(scene) if r.get("parent") == along["uid"]]
    assert len(children) == 2 * len(copies(scene))
    # Each copy is trimmed 3 mm (the gap) short of both beam faces.
    for copy in copies(scene):
        lo, hi = span_y(copy)
        assert (lo, hi) == pytest.approx((0.0345, 2.9655), abs=1e-6)
    # Fewer copies: their hangers and cuts go in the same step.
    rep = next(r for r in cp.live_rows(scene) if r["uid"] == REPEAT)
    apply(h, "live_set", row=dict(rep, rule={"divide": 4}))
    children = [r for r in cp.live_rows(scene) if r.get("parent") == along["uid"]]
    assert len(children) == 2 * len(copies(scene)) == 2 * 5
    for copy in copies(scene):
        assert span_y(copy) == pytest.approx((0.0345, 2.9655), abs=1e-6)
    bad = [(r["kind"], r["state"], r.get("key"), r["owner"]) for r in cp.live_rows(scene) if r["state"] != "ok"]
    assert not bad, bad
    apply(h, "undo")
    assert len([r for r in cp.live_rows(scene) if r.get("parent") == along["uid"]]) == 2 * len(copies(scene))
    for copy in copies(scene):
        assert span_y(copy) == pytest.approx((0.0345, 2.9655), abs=1e-6)
    saved = tmp_path / "joists.built"
    igz.save_scene(scene, saved)
    back = Scene()
    igz.load_into(back, saved)
    stale = [(r["kind"], r.get("key"), r["owner"]) for r in cp.live_rows(back) if r["state"] != "ok"]
    assert not stale, (stale, [(r["kind"], r["owner"]) for r in cp.live_rows(scene) if r["kind"] == "cut_stack"])
    for copy in copies(back):
        assert span_y(copy) == pytest.approx((0.0345, 2.9655), abs=1e-6)


from tests.shell_isolation import restore_shell_patches  # noqa: E402,F401
from tests.test_library_destinations import Renderer, win  # noqa: E402,F401


def test_library_apply_with_a_repeat_selected_goes_along_it(win, tmp_path):
    """Library › Presets › Joist hanger › Apply with a beam and the joists'
    Repeat selected applies on every copy (it was refused as "None")."""
    from tests import addon_cases
    from built_render import wgpu_library as L
    addon_cases.install(win, "timber-joints", tmp_path)
    scene, h = win.viewport.scene, win.viewport.history

    def sweep(p, pts):
        apply(h, "create_sweeps", sweeps=[dict(profile=p, path=dict(points=pts))])
        return scene.groups[-1]

    beam = sweep(rect(63, 200), [[0, 0, 0], [4, 0, 0]])
    sweep(rect(63, 200), [[0, 3, 0], [4, 3, 0]])
    joist = sweep(rect(45, 195), [[0.4, 0.0315, 0], [0.4, 2.9685, 0]])
    apply(h, "live_set", row=dict(kind="repeat", v=1, source=joist.uid, uid=REPEAT,
                                   run={"points": [[0.4, 0, 0], [3.6, 0, 0]]}, rule={"divide": 4}))
    ctx = L.Ctx(win, win.view)
    hanger = next(r for r in L.PresetsProvider().items(ctx) if r["name"] == "Joist hanger")
    owner = next(r for r in cp.live_rows(scene) if r["uid"] == REPEAT)["owner"]
    flashes = []
    win.viewport.flash_status = lambda text, *a, **k: flashes.append(text)
    for picked in ([beam, scene.groups_by_uid()[owner]], [beam, scene.groups_by_uid()[owner].children[1]]):
        scene.select(picked)
        L.PresetsProvider().run(ctx, "apply", hanger)
        rows = cp.live_rows(scene)
        along = [r for r in rows if r["kind"] == "junction" and r.get("along")]
        assert len(along) == 1 and along[0]["state"] == "ok", (flashes, [r.get("state") for r in rows])
        assert len([r for r in rows if r.get("parent") == along[0]["uid"]]) == 2 * len(copies(scene))
        assert "None" not in flashes[-1]
        apply(h, "undo")
