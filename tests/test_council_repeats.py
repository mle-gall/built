# SPDX-License-Identifier: GPL-3.0-or-later
"""Council review 2026-12-03, batch 4 (fix/council-repeats): Repeats,
references and role rules. Role identity survives a shared IFC class
(E11); a Repeat's run is its extent (FL4); a copy's position is its own
(FL5, E15); a Repeat offers its source's details (FL3)."""
import pytest

from built_core import command_protocol as cp
from tests.test_live_recipes import apply
from tests.test_presets_1129 import _find, filing_of, steel_model, stair_parts


def pipe_rule(tag):
    roles = [("riser", "Riser", "vertical"), ("run", "Run", "horizontal"), ("fall", "Fall", "other")]
    return {"key": "pipes", "label": "Pipes", "tags": [tag], "classes": [], "class": "IfcElementAssembly",
            "rule": {"tolerance": 5, "roles": [
                {"key": k, "label": label, "when": band, "class": "IfcPipeSegment"} for k, label, band in roles]}}


def test_roles_sharing_one_class_keep_their_identity_through_filing_and_reopen(tmp_path):
    """E11: three roles all IfcPipeSegment, no predefined or object type.
    Each member files under its own role and none becomes manual."""
    from built_core.layers import Layer
    from built_core.scene import Scene
    from formats import igz
    scene, history = steel_model()
    parts, group = stair_parts(history)  # sloped, level, upright
    layer = Layer("Pipes")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[group.uid], tag=layer.key)
    apply(history, "member_assembly_rule", assembly=pipe_rule(layer.key))

    def check(s):
        roles = [cp.member_roles(s, [p.uid]) for p in parts]
        assert [(r["current"], r["derived"], r["manual"]) for r in roles] == [
            ("fall", "fall", False), ("run", "run", False), ("riser", "riser", False)]
        assert [n for n, _, _ in filing_of(s, parts)] == ["Fall", "Run", "Riser"]
        assert all(_find(s, p.uid).ifc["class"] == "IfcPipeSegment" for p in parts)
        assert all("role" not in _find(s, p.uid).ifc for p in parts)

    check(scene)
    # A later edit to the members (a move, a record field by hand) keeps
    # them where they are: the shared class names no one role.
    apply(history, "move_placements", placements=[parts[0].uid], delta=[0, 0.5, 0])
    check(scene)
    from built_core.history import SetRecordCommand
    history.execute(SetRecordCommand([_find(scene, p.uid) for p in parts], {"description": "Rack"}))
    assert history.last_error is None
    check(scene)
    path = tmp_path / "pipes.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    check(back)


def test_an_assembly_files_under_the_node_its_rule_names_never_by_sort_order():
    """G4: two filing nodes give IfcStair. With no node named the stair's
    roles are not filed and the inspector says why; a rule naming the node
    files them there. One node giving the class files as before."""
    import copy
    from core import bim_registry
    from built_core.layers import Layer
    scene, history = steel_model()
    registry = copy.deepcopy(bim_registry.get(scene))
    nodes = registry["structure"]["nodes"]
    nodes["a.existing"] = dict(copy.deepcopy(nodes["steel.stairs"]), name="Existing only")
    scene.plugin_data["bim_registry"] = registry
    parts, stair = stair_parts(history)
    before = filing_of(scene, parts)
    layer = Layer("Stair")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[stair.uid], tag=layer.key)
    info = cp.assembly_roles(scene, stair.uid)
    assert [k for k, _ in info["filing"]["ambiguous"]] == ["a.existing", "steel.stairs"]
    assert filing_of(scene, parts) == before  # not filed by sort order
    rule = dict(info["assembly"], node="steel.stairs")
    apply(history, "member_assembly_rule", assembly=rule)
    assert filing_of(scene, parts) == [(name, "IfcMember", "steel.stairs") for name in ("Stringer", "Tread", "Post")]
    assert cp.assembly_roles(scene, stair.uid)["filing"]["node"] == "steel.stairs"
    # A node the model no longer has is said, not guessed.
    apply(history, "member_assembly_rule", assembly=dict(rule, node="gone.node"))
    assert cp.assembly_roles(scene, stair.uid)["filing"]["missing"] == "gone.node"


# ---- Repeats ---------------------------------------------------------------------------------

from tests.test_repeat_refs import HE, REPEAT, copy_of, place, repeat, row  # noqa: E402


def copies(scene):
    return cp.live_repeat(scene, row(scene, REPEAT)["owner"])["copies"]


def test_a_rule_switch_keeps_the_extent_a_move_copy_laid_out():
    """FL4: joists ×9 at 400 as Move copy wrote them before (the run one
    step, the count no step), then Spacing 600: six copies over the same
    3600 mm, not none; back to Count keeps the extent too."""
    from built_core.history import History
    from built_core.scene import Scene
    scene = Scene()
    h = History(scene)
    joist, = place(h, (HE, [[0, 0, 0], [4, 0, 0]]))
    apply(h, "live_set", row=dict(kind="repeat", v=1, uid=REPEAT, source=joist.uid,
                                  run={"points": [[0, 0, 0], [0, 0.4, 0]]}, rule={"count": 9}))
    assert copies(scene) == 9
    assert cp.live_repeat(scene, row(scene, REPEAT)["owner"])["extent"] == pytest.approx(3600)
    apply(h, "live_set", row=dict(row(scene, REPEAT), rule={"spacing": 600}))
    assert copies(scene) == 6
    r = row(scene, REPEAT)
    assert r["run"]["points"][1] == pytest.approx([0, 3.6, 0])
    assert cp.live_repeat(scene, r["owner"])["extent"] == pytest.approx(3600)
    apply(h, "live_set", row=dict(r, rule={"count": 4}))
    r = row(scene, REPEAT)
    assert copies(scene) == 4 and r["rule"]["step"] == pytest.approx(900)
    assert copy_of(scene, 4) is not None
    # A count's run is its steps: Count 5 at 900 runs 4500 mm.
    apply(h, "live_set", row=dict(r, rule={"count": 5, "step": 900}))
    assert row(scene, REPEAT)["run"]["points"][1] == pytest.approx([0, 4.5, 0])
    apply(h, "undo")
    apply(h, "undo")
    apply(h, "undo")
    assert copies(scene) == 9


def test_a_copy_placed_by_hand_is_named_by_its_station_and_shows_only_its_own_position():
    """FL5 and E15: a copy moved by hand reads as the person's position on
    its own record; the Repeat lists each such copy by station and source,
    and a copy whose station went is listed for review, never on another
    copy's record."""
    from built_core.history import History
    from built_core.scene import Scene
    scene = Scene()
    h = History(scene)
    joist, = place(h, (HE, [[0, 0, 0], [4, 0, 0]]))
    joist.name = "Joist"
    repeat(h, joist, (0, 0.4, 0), count=3, step=400)
    second, third = copy_of(scene, 2), copy_of(scene, 3)
    apply(h, "move_placements", placements=[third.uid], delta=[0, 0.15, 0])
    own = cp.live_repeat(scene, third.uid)
    assert own["selected_copy"] == third.uid and third.uid in own["manual"]
    edits = own["edits"]
    assert [(e["copy"], e["station"], e["review"]) for e in edits] == [(third.uid, 3, False)]
    assert cp.live_repeat(scene, row(scene, REPEAT)["owner"])["source_name"] == "Joist"
    # Count 2: copy 3's station is gone; its edit waits for review, listed
    # under the Repeat by its station.
    apply(h, "live_set", row=dict(row(scene, REPEAT), rule={"count": 2, "step": 400}))
    listed = cp.live_repeat(scene, row(scene, REPEAT)["owner"])["edits"]
    assert [(e["station"], e["review"], e["present"]) for e in listed] == [(3, True, False)]
    other = cp.live_repeat(scene, second.uid)
    assert other["selected_copy"] == second.uid and second.uid not in other.get("manual", {})


def test_copies_of_a_detailed_member_carry_no_cuts_until_the_detail_goes_along():
    """FL3: a rafter with a purlin cleat at one meeting, repeated: the copies
    have neither the cleat nor its holes, and the Repeat names the detail.
    Applied along the Repeat (in place of the source's use), each copy the
    purlin meets gets it; the copy past the purlin's end gets nothing."""
    from built_core.history import History
    from built_core.scene import Scene
    from tests import addon_cases
    scene = Scene()
    h = History(scene)
    apply(h, "preset_update", rows=addon_cases.rows("purlin-connections-en"))
    cleat = next(r for r in addon_cases.rows("purlin-connections-en") if r["name"] == "Purlin cleat")
    rafter, = place(h, (HE, [[0, 0, 0], [4, 0, 0]]))
    plain = len(rafter.mesh.faces)
    place(h, (addon_cases.profile("en/ipe200"), [[2, -0.5, 0.195], [2, 2, 0.195]]))
    found = [s for s in cp.junction_suggest(scene, cleat["uid"])["suggestions"] if s["fit"] == "match"]
    assert len(found) == 1
    apply(h, "junction_apply", detail=cleat["uid"], bindings=found[0]["roles"])
    holed = len(rafter.mesh.faces)
    assert holed > plain
    repeat(h, rafter, (0, 1.5, 0), count=2, step=1500)
    assert [len(copy_of(scene, k).mesh.faces) for k in (1, 2)] == [plain, plain]
    offered = cp.repeat_source_details(scene, REPEAT)
    assert [(d["name"], d["copies"]) for d in offered] == [("Purlin cleat", 2)]
    along = {"end": "both", "replaces": offered[0]["junction"]}
    apply(h, "junction_apply", detail=cleat["uid"], bindings=offered[0]["roles"], along=along)
    rows = cp.live_rows(scene)
    assert offered[0]["junction"] not in {r["uid"] for r in rows}
    assert len(copy_of(scene, 1).mesh.faces) > plain
    assert len(copy_of(scene, 2).mesh.faces) == plain
    assert len(scene.groups_by_uid()[rafter.uid].mesh.faces) == holed
    assert cp.repeat_source_details(scene, REPEAT) == []
    apply(h, "undo")
    assert offered[0]["junction"] in {r["uid"] for r in cp.live_rows(scene)}


def test_a_detail_at_two_of_the_sources_meetings_is_one_line_and_goes_along_once():
    """A beam seated on two column caps, repeated: the Repeat names the cap
    plate once (with both meetings), not once per meeting, and Apply along
    on both ends replaces both of the source's uses in one step."""
    from tests.test_cap_plate import CAP, frame, matches
    scene, h = frame()
    found = matches(scene)
    assert len(found) == 2
    apply(h, "junction_apply", detail=CAP, bindings=[s["roles"] for s in found])
    beam = scene.groups_by_uid()[found[0]["roles"]["main"]["placement"]]     # the beam's flange seats them
    repeat(h, beam, (0, 3, 0), count=2, step=3000)
    offered = cp.repeat_source_details(scene, REPEAT)
    assert [(d["detail"], len(d["uses"])) for d in offered] == [(CAP, 2)]
    owner = row(scene, REPEAT)["owner"]
    assert len(cp.live_repeat(scene, owner)["source_details"]) == 1
    uses = [u["junction"] for u in offered[0]["uses"]]
    along = {"end": "both", "replaces": uses}
    apply(h, "junction_apply", detail=CAP, bindings=offered[0]["roles"], along=along)
    left = {r["uid"] for r in cp.live_rows(scene)}
    assert not left & set(uses)
    assert cp.repeat_source_details(scene, REPEAT) == []
    apply(h, "undo")
    assert set(uses) <= {r["uid"] for r in cp.live_rows(scene)}
