# SPDX-License-Identifier: GPL-3.0-or-later
"""References into a Repeat's copies (docs/audit/modelling.md M16).

An anchor, a run member or a junction role binds to "copy k of Repeat R"
and the member inside it, for a Repeat of one member or of a group. A count
or spacing change keeps what is bound to the copies that are still there;
what was bound to a copy that is gone says so (`copy_gone`) and keeps its
last geometry, never moving to another copy."""
import hashlib
from collections import Counter

import pytest

from built_core import command_protocol as cp
from built_core.history import History, MakeNestedGroupCommand
from built_core.scene import Scene
from formats import igz
from tests import addon_cases
from tests.test_live_recipes import apply
from tests.test_persistent_ids import face_id
from tests.test_sketch_rows import member

HE, IPE = addon_cases.profile("en/he200a"), addon_cases.profile("en/ipe240")
REPEAT = "00000000000000b1"


def derived(name):
    return hashlib.sha256(name.encode()).hexdigest()[:16]


def copy_of(scene, k, part=()):
    """Copy k's member: the copy itself, or the member `part` inside it."""
    uid = derived(f"built:repeat:v1:{REPEAT}:{k}")
    for p in part:
        uid = derived(f"built:repeat:v1:{uid}:{p}")
    return scene.groups_by_uid().get(uid)


def place(h, *specs):
    scene = h.scene
    before = {g.uid for g in scene.groups}
    apply(h, "create_sweeps", sweeps=[member(p, pts) for p, pts in specs])
    return [g for g in scene.groups if g.uid not in before]


def grouped(h, parts, name):
    h.execute(MakeNestedGroupCommand([], [], parts, name=name))
    return next(g for g in h.scene.groups if g.name == name)


def repeat(h, source, along, count, step):
    apply(h, "live_set", row=dict(kind="repeat", v=1, uid=REPEAT, source=source.uid,
                                  run={"points": [[0, 0, 0], list(along)]}, rule={"count": count, "step": step}))
    return row(h.scene, REPEAT)


def row(scene, uid):
    return next(r for r in cp.live_rows(scene) if r["uid"] == uid)


def recipe(scene, g):
    return cp.live_sweep(scene, g.uid)


def set_rule(h, **rule):
    apply(h, "live_set", row=dict(row(h.scene, REPEAT), rule=rule))


def states(scene):
    return Counter((r["kind"], r["state"]) for r in cp.live_rows(scene))


def bad(scene):
    return [(r["kind"], r.get("key"), r["state"], r.get("reason")) for r in cp.live_rows(scene) if r["state"] != "ok"]


def reopen(scene, tmp_path):
    path = tmp_path / "repeat-refs.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    return back


def world(scene, g):
    """The occurrence's world matrix: its path's transforms, from the top."""
    import numpy as np
    m = np.eye(4)
    nodes = scene.groups
    for uid in scene.occurrence_path(g):
        node = next(n for n in nodes if n.uid == uid)
        if node.xform is not None:
            m = m @ np.array(node.xform.data(), dtype=float).reshape(4, 4).T
        nodes = node.children
    return m


def world_extent(scene, g, axis):
    """The member's extent along an axis, in the world."""
    import numpy as np
    m = world(scene, g)
    vals = [(m @ np.array([*v.position_tuple(), 1.0]))[axis] for v in g.mesh.vertices]
    return min(vals), max(vals)


def side_face(g, sign):
    """The member's face whose normal is ±Y, furthest out that way."""
    best = None
    for f in g.mesh.faces:
        pts = [v.position_tuple() for v in f.loop]
        ys = {round(p[1], 9) for p in pts}
        if len(ys) != 1:
            continue
        y = ys.pop()
        if best is None or y * sign > best[0] * sign:
            best = (y, f)
    return best[1]


# ---- Anchors: purlins drawn onto a repeated rafter ------------------------------------------

@pytest.mark.parametrize("source_kind", ["member", "group"])
def test_a_purlin_anchored_to_a_copy_follows_its_spacing_and_reports_a_gone_copy(source_kind, tmp_path):
    scene = Scene()
    h = History(scene)
    rafter, = place(h, (HE, [[0, 0, 3], [4, 0, 3]]))
    source = rafter
    part = ()
    if source_kind == "group":
        post, = place(h, (HE, [[0, 0, 0], [0, 0, 2.9]]))
        source = grouped(h, [rafter, post], "Frame")
        part = (rafter.uid,)
    repeat(h, source, (0, 1.5, 0), count=3, step=1500)
    last = copy_of(scene, 3, part)
    assert last is not None
    # The purlin's ends picked on the source rafter's -Y side and on the
    # last copy's +Y side, as the Sweep tool binds them.
    start = cp.live_picked_element(scene, scene.occurrence_path(rafter), face_id(rafter.mesh, side_face(rafter, -1)))
    end = cp.live_picked_element(scene, scene.occurrence_path(last), face_id(last.mesh, side_face(last, 1)))
    assert "repeat" not in start
    assert (end["repeat"], end["copy"], end["part"] if part else []) == (REPEAT, 3, list(part))
    purlin, = place(h, (IPE, [[2, -0.5, 3.215], [2, 5, 3.215]]))
    spec = recipe(scene, purlin)
    spec["path"] = dict(spec["path"], ends=[dict(to=start, extend=True), dict(to=end, extend=True)])
    apply(h, "live_set", row={k: v for k, v in spec.items() if k not in ("cut_rows", "parent_frame", "profile_name", "resolved_points", "owner_frame")})
    assert row(scene, recipe(scene, purlin)["uid"])["state"] == "ok"
    span = lambda: world_extent(scene, purlin, 1)
    assert span() == pytest.approx((-0.1, 4.6), abs=1e-6)
    # Wider spacing: the copy moves, the purlin with it, in the same step.
    steps = len(h.undo_stack)
    set_rule(h, count=3, step=2000)
    assert len(h.undo_stack) == steps + 1
    assert span() == pytest.approx((-0.1, 6.1), abs=1e-6)
    apply(h, "undo")
    assert span() == pytest.approx((-0.1, 4.6), abs=1e-6)
    # One copy fewer: copy 3 is gone. The purlin says so and keeps its
    # geometry; it is not bound to copy 2.
    set_rule(h, count=2, step=1500)
    assert copy_of(scene, 3, part) is None
    assert row(scene, recipe(scene, purlin)["uid"])["state"] == "copy_gone"
    assert purlin.uid in cp.junction_problem_owners(scene, "copy_gone")
    assert span() == pytest.approx((-0.1, 4.6), abs=1e-6)
    # Back to three: copy 3 is there again and the purlin binds it.
    set_rule(h, count=3, step=1500)
    assert row(scene, recipe(scene, purlin)["uid"])["state"] == "ok"
    apply(h, "undo")
    apply(h, "undo")
    assert row(scene, recipe(scene, purlin)["uid"])["state"] == "ok"
    back = reopen(scene, tmp_path)
    assert not bad(back), bad(back)
    saved = next(r for r in cp.live_rows(back) if r["owner"] == purlin.uid)
    assert saved["path"]["ends"][1]["to"]["repeat"] == REPEAT


# ---- Junctions: cap plates on a repeated column pair (garage beat 5) ------------------------

CAP = "e3c1a5d07b2f4c96"


def column_pairs(h):
    """Two columns, grouped and repeated twice 2.5 m apart; an IPE 200
    seated across each pair's tops."""
    apply(h, "preset_update", rows=addon_cases.rows("steel-connections-en"))
    ipe = addon_cases.profile("en/ipe200")
    cols = place(h, (HE, [[0, 0, 0], [0, 0, 2.4]]), (HE, [[2.5, 0, 0], [2.5, 0, 2.4]]))
    pair = grouped(h, cols, "Pair")
    repeat(h, pair, (0, 5, 0), count=2, step=2500)
    beams = place(h, *[(ipe, [[-0.1, y, 2.5], [2.6, y, 2.5]]) for y in (0, 2.5, 5)])
    return cols, beams


def test_cap_plates_on_the_copies_of_a_repeated_column_pair_size_trim_and_follow(tmp_path):
    scene = Scene()
    h = History(scene)
    cols, beams = column_pairs(h)
    found = [s for s in cp.junction_suggest(scene, CAP)["suggestions"] if s["fit"] == "match"]
    assert len(found) == 6
    # The copies' columns bind as copy k of the Repeat and their column in it.
    on_copies = [s for s in found if "station" in s["roles"]["joining"]]
    assert len(on_copies) == 4
    assert all(s["roles"]["joining"]["part"] in ([c.uid] for c in cols) for s in on_copies)
    apply(h, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found])
    assert not bad(scene), bad(scene)
    caps = [r for r in cp.live_rows(scene) if r["kind"] == "junction" and (r.get("detail") or {}).get("uid") == CAP]
    assert len(caps) == 6
    # Every one sized from the column type (HEA 200 → 15 mm plate).
    assert {c["params"]["plate_t"] for c in caps} == {15}
    # The copies' columns are trimmed under their plates like the source's.
    tops = sorted(round(world_extent(scene, copy_of(scene, k, (c.uid,)), 2)[1], 6) for k in (1, 2) for c in cols)
    assert tops == [pytest.approx(world_extent(scene, cols[0], 2)[1])] * 4
    # Assemblies beside the Repeat, never inside a copy.
    owner = scene.groups_by_uid()[row(scene, REPEAT)["owner"]]
    inside = {g.uid for c in owner.children for g in c.children}
    assert not inside & {c["owner"] for c in caps}
    # Wider spacing: copies keep their plates (the beams no longer meet them,
    # so those plates are out of their rule, not rebound).
    set_rule(h, count=2, step=2600)
    assert all(row(scene, c["uid"])["state"] in ("ok", "outside", "failed", "lost") for c in caps)
    apply(h, "undo")
    assert not bad(scene), bad(scene)
    # One copy fewer: its two plates report the gone copy.
    set_rule(h, count=1, step=2500)
    gone = [row(scene, c["uid"]) for c in caps if row(scene, c["uid"])["state"] != "ok"]
    assert len(gone) == 2
    assert all(g["state"] == "lost" and g["reason"]["criterion"] == "copy_gone" for g in gone)
    assert all("station 2" in g["reason"]["words"] for g in gone)
    assert set(cp.junction_problem_owners(scene, "copy_gone")) == {g["owner"] for g in gone}

    apply(h, "undo")
    assert not bad(scene), bad(scene)
    back = reopen(scene, tmp_path)
    assert not bad(back), bad(back)


# ---- Junctions: hangers on a repeated pair of joists ---------------------------------------

def rect(b, h):
    return dict(library="basic/flat", family="rectangle", params=dict(width=b, height=h))


def test_joist_hangers_on_a_repeated_pair_of_joists_trim_every_copy(tmp_path):
    from tests.addon_cases import _rows
    scene = Scene()
    h = History(scene)
    rows = {r["uid"]: r for r in _rows("timber-joints")}
    hanger = next(r for r in rows.values() if r["name"] == "Joist hanger")
    apply(h, "preset_update", rows=[rows["9090f8e107a037c2"], hanger])
    place(h, (rect(63, 200), [[0, 0, 0], [4, 0, 0]]), (rect(63, 200), [[0, 3, 0], [4, 3, 0]]))
    joists = place(h, (rect(45, 195), [[0.4, 0.0315, 0], [0.4, 2.9685, 0]]),
                   (rect(45, 195), [[0.8, 0.0315, 0], [0.8, 2.9685, 0]]))
    pair = grouped(h, joists, "Joist pair")
    repeat(h, pair, (0.8, 0, 0), count=3, step=800)
    found = [s for s in cp.junction_suggest(scene, hanger["uid"])["suggestions"] if s["fit"] == "match"]
    assert len(found) == 2 * 2 * 4  # two ends of eight joists
    apply(h, "junction_apply", detail=hanger["uid"], bindings=[s["roles"] for s in found])
    assert not bad(scene), bad(scene)
    every = joists + [copy_of(scene, k, (j.uid,)) for k in (1, 2, 3) for j in joists]
    for j in every:
        assert world_extent(scene, j, 1) == pytest.approx((0.0345, 2.9655), abs=1e-6)
    # Count 2: copy 3's hangers report it gone; copies 1 and 2 stay trimmed.
    set_rule(h, count=2, step=800)
    lost = [r for r in cp.live_rows(scene) if r["kind"] == "junction" and r["state"] == "lost"]
    assert len(lost) == 4 and all(r["reason"]["criterion"] == "copy_gone" for r in lost)
    for j in joists + [copy_of(scene, k, (j.uid,)) for k in (1, 2) for j in joists]:
        assert world_extent(scene, j, 1) == pytest.approx((0.0345, 2.9655), abs=1e-6)
    apply(h, "undo")
    assert not [r for r in cp.live_rows(scene) if r["kind"] == "junction" and r["state"] != "ok"]
    back = reopen(scene, tmp_path)
    assert not [r for r in cp.live_rows(back) if r["state"] not in ("ok",)], bad(back)


# ---- Runs: a deck over a repeated bay -------------------------------------------------------

def test_a_deck_over_a_copy_of_a_repeated_bay_follows_it_and_reports_it_gone(tmp_path):
    from tests.test_audit_modelling import PLATE
    scene = Scene()
    h = History(scene)
    cp.live_seed_presets(scene, [PLATE])
    beams = place(h, (HE, [[0, 0, 2.4], [0, 5, 2.4]]), (HE, [[2.5, 0, 2.4], [2.5, 5, 2.4]]))
    bay = grouped(h, beams, "Bay")
    repeat(h, bay, (4, 0, 0), count=2, step=4000)
    picked = [copy_of(scene, 1, (b.uid,)) for b in beams]
    host = cp.live_host(scene, picked[0].uid)
    assert host["copy"] == {"repeat": REPEAT, "copy": 1, "part": [beams[0].uid]}
    run = cp.live_over_members(scene, [p.uid for p in picked])
    assert run["noun"] == "beams" and [m["copy"] for m in run["members"]] == [1, 1]
    # What the Sweep tool sends: a row uid becomes its axis, a copy's
    # reference goes as it is.
    corners = run["faces"]["over"]
    o = corners[0]
    xy = [[(c[0] - o[0]) * 1000, (c[1] - o[1]) * 1000] for c in corners]
    curves = [dict(id=i + 1, kind="line", a=xy[i], b=xy[(i + 1) % len(xy)]) for i in range(len(xy))]
    members = [{"sweep": m, "at": "start"} if isinstance(m, str) else m for m in run["members"]]
    before = {g.uid for g in scene.groups}
    apply(h, "create_sweeps", sweeps=[dict(preset_uid=PLATE["uid"], attachment="origin",
          path=dict(points=[o], depth=8, dir=[0, 0, 1], along=dict(members=members, face="over", closed=False)),
          profile=dict(drawing=dict(name="Deck plate outline", use="profile", curves=curves, next_id=len(xy) + 1, origin=[0, 0])))])
    deck, = [g for g in scene.groups if g.uid not in before]
    xs = lambda: world_extent(scene, deck, 0)
    assert xs() == pytest.approx((4 - 0.1, 6.5 + 0.1), abs=1e-6)
    set_rule(h, count=2, step=4500)
    assert xs() == pytest.approx((4.5 - 0.1, 7 + 0.1), abs=1e-6)
    apply(h, "undo")
    set_rule(h, count=0, step=4000)
    assert row(scene, recipe(scene, deck)["uid"])["state"] == "copy_gone"
    assert xs() == pytest.approx((4 - 0.1, 6.5 + 0.1), abs=1e-6)
    apply(h, "undo")
    assert row(scene, recipe(scene, deck)["uid"])["state"] == "ok"
    back = reopen(scene, tmp_path)
    assert not bad(back), bad(back)


# ---- Junctions: cleats on repeated frames ---------------------------------------------------

def test_purlin_cleats_on_repeated_frames(tmp_path):
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=addon_cases.rows("purlin-connections-en"))
    cleat = next(r for r in addon_cases.rows("purlin-connections-en") if r["name"] == "Purlin cleat")
    rafter, left, right = place(h, (HE, [[0, 0, 3], [4, 0, 3]]), (HE, [[0, 0, 0], [0, 0, 2.9]]), (HE, [[4, 0, 0], [4, 0, 2.9]]))
    frame = grouped(h, [rafter, left, right], "Frame")
    repeat(h, frame, (0, 4, 0), count=2, step=2000)
    place(h, (IPE, [[1, -0.5, 3.215], [1, 4.5, 3.215]]), (IPE, [[3, -0.5, 3.215], [3, 4.5, 3.215]]))
    found = [s for s in cp.junction_suggest(scene, cleat["uid"])["suggestions"] if s["fit"] == "match"]
    assert len(found) == 6
    assert sum("station" in s["roles"]["main"] for s in found) == 4
    apply(h, "junction_apply", detail=cleat["uid"], bindings=[s["roles"] for s in found])
    assert not bad(scene), bad(scene)
    set_rule(h, count=1, step=2000)
    lost = [r for r in cp.live_rows(scene) if r["kind"] == "junction" and r.get("detail") and r["state"] != "ok"]
    assert len(lost) == 2 and all(r["reason"]["criterion"] == "copy_gone" for r in lost)
    apply(h, "undo")
    assert not bad(scene), bad(scene)
    back = reopen(scene, tmp_path)
    assert not bad(back), bad(back)


def test_cleats_along_repeated_rafters_under_one_purlin_take_the_rafter_as_main():
    """Along a Repeat the copy may be either member: here the rafters are
    repeated and one purlin crosses them, resting its ends on the first and
    last (the hands-on take). The detail's own rule picks main (the rafter);
    nothing assumes the copy is the joining member."""
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=addon_cases.rows("purlin-connections-en"))
    cleat = next(r for r in addon_cases.rows("purlin-connections-en") if r["name"] == "Purlin cleat")
    rafter, = place(h, (HE, [[0, 0, 0], [4, 0, 0]]))
    plain = len(rafter.mesh.faces)
    repeat(h, rafter, (0, 1.5, 0), count=3, step=1500)
    place(h, (addon_cases.profile("en/ipe200"), [[2, 0, 0.195], [2, 4.5, 0.195]]))
    found = cp.junction_suggest(scene, cleat["uid"])["suggestions"]
    assert [s["fit"] for s in found] == ["match"] * 4
    on_copy = next(s for s in found if "station" in s["roles"]["main"])
    apply(h, "junction_apply", detail=cleat["uid"], bindings=on_copy["roles"], along={"end": "both"})
    rows = cp.live_rows(scene)
    children = [r for r in rows if r["kind"] == "junction" and r.get("key", "").endswith((":start", ":end"))]
    assert len(children) == 4 and all(r["state"] == "ok" for r in rows), bad(scene)  # the source and 3 copies
    assert sum("station" in r["roles"]["main"] for r in children) == 3
    set_rule(h, count=2, step=1500)
    rows = cp.live_rows(scene)
    assert len([r for r in rows if r["kind"] == "junction" and r.get("key", "").endswith((":start", ":end"))]) == 3
    # A copy past the purlin's reach has no cleat, and none of the source's
    # holes either.
    set_rule(h, count=4, step=1500)
    assert len(copy_of(scene, 4).mesh.faces) == plain
    assert len(copy_of(scene, 3).mesh.faces) > plain


@pytest.mark.parametrize("run", [
    {"points": [[0, 0, 0], [0, 1, 0], [1, 1, 0]]},
    {"polar": {"centre": [1, 0, 0], "axis": [0, 0, 1], "angle": 90}},
])
def test_axis_end_follows_the_adaptive_copys_own_span(run, tmp_path):
    scene = Scene()
    h = History(scene)
    host, source, probe = place(h, (HE, [[4, 0, 0], [4, 0, 1]]),
                                (IPE, [[0, 0, 0], [4, 0, 0]]),
                                (IPE, [[0, 0, 2], [4, 0, 2]]))
    spec = row(scene, recipe(scene, source)["uid"])
    anchor = {"sweep": recipe(scene, host)["uid"], "at": "start"}
    spec["path"]["ends"] = [spec["path"]["points"][0], {"to": anchor, "extend": True}]
    apply(h, "live_set", row=spec)
    apply(h, "live_set", row=dict(kind="repeat", uid=REPEAT, source=source.uid,
                                  run=run, rule={"divide": 2}, orientation="fixed", adapt="adaptive"))
    copied = copy_of(scene, 2)
    assert world_extent(scene, copied, 0)[1] == pytest.approx(4.)
    assert world_extent(scene, copied, 0)[0] != pytest.approx(0.)
    # An offset from the copy's end. The source's end carried by the
    # station's transform would put it one metre beyond the actual end.
    axis = dict(repeat=REPEAT, copy=2, of=dict(sweep=spec["uid"], at={"from": "end", "mm": 100}))
    target = row(scene, recipe(scene, probe)["uid"])
    target["path"]["ends"] = [target["path"]["points"][0], {"to": axis, "extend": True}]
    apply(h, "live_set", row=target)
    assert not bad(scene)
    assert world_extent(scene, probe, 0)[1] == pytest.approx(3.9)
    # Older saved copies only carry their ordinal. Rebinding after opening
    # one must still measure from the adaptive end.
    marker = dict(copied.ext["built.repeat"])
    marker.pop("path")
    copied.ext = {**copied.ext, "built.repeat": marker}
    loaded = reopen(scene, tmp_path)
    target["path"]["ends"][1]["to"]["of"]["at"]["mm"] = 200
    apply(History(loaded), "live_set", row=target)
    assert world_extent(loaded, loaded.groups_by_uid()[probe.uid], 0)[1] == pytest.approx(3.8)


def test_applied_copy_rereads_source_sketch_and_uses_review_words():
    from tests.test_junction_meetings import cleat_detail
    from tests.test_sketch_rows import sketch

    scene = Scene()
    history = History(scene)
    points = [(0, 0), (100, 0), (100, 200), (0, 200)]
    curves = [dict(kind="line", id=i + 1, a=p, b=points[(i + 1) % len(points)]) for i, p in enumerate(points)]
    drawing = sketch(curves)
    apply(history, "sketch_commit", row=drawing)
    _, source = place(history, (rect(100, 200), [[0, 0, 0], [8, 0, 0]]),
                         ({"sketch": drawing["uid"]}, [[3, .1, 0], [1, .1, 0]]))
    repeat(history, source, (3, 0, 0), count=1, step=3000)
    detail = cleat_detail(scene)
    detail["values"].update(meeting="lap", contents=[], rule={"meeting": "lap", "roles": {
        "joining": {"size": {"height": [180, 220]}}}})
    apply(history, "preset_update", rows=[detail])
    item = next(s for s in cp.junction_suggest(scene, detail["uid"])["suggestions"]
                if "station" in s["roles"]["joining"])
    use = apply(history, "junction_apply", detail=detail["uid"], bindings=item["roles"])["uid"]
    before = row(scene, use)
    assert before["state"] == "ok"
    for curve in curves:
        for key in ("a", "b"):
            x, y = curve[key]
            curve[key] = [x, y / 2]
    apply(history, "sketch_commit", row=drawing)
    after = row(scene, use)
    assert after["state"] == "outside" and after["frames"] == before["frames"]
    review = next(s for s in cp.junction_suggest(scene, detail["uid"])["suggestions"] if s["key"] == item["key"])
    assert after["reason"]["criterion"] == "size"
    assert after["reason"]["words"] == review["near"]["words"]
    assert "100 mm" in after["reason"]["words"]
    outside, = cp.junction_suggest(scene, detail["uid"])["outside"]
    assert outside["key"] == use and outside["near"] == after["reason"]
    assert cp.junction_counts(scene)["details"][detail["uid"]]["outside"] == 1
