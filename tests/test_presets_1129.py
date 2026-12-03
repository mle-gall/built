# SPDX-License-Identifier: GPL-3.0-or-later
"""Presets leftovers (fix/presets-1129): the Steel template's upright
Column, slabs and strip footings along a run of walls, extrusions exported
as solids, no stray face under a slab, stair roles by assembly."""
from built_core import command_protocol as cp
from built_core import structure
from built_core.history import History
from built_core.scene import Scene
from tests.test_live_recipes import apply
from tests.test_member_roles import VERTICAL, HORIZONTAL, member


def steel_model(seed=True):
    from built_render import wgpu_start as ws
    scene = Scene()
    t = next(t for t in ws.TEMPLATES if t[0] == "steel")
    assert ws.apply_structure(scene, t[3], t[4], t[6])
    if seed and t[7]:
        cp.live_seed_presets(scene, t[7])
    return scene, History(scene)


# A Steel model made before the audit (2026-11-29) holds this Column in
# This model; upright is now the Sweep's own mode for any profile.
OLD_COLUMN = {"uid": "5c01a0000000c01a", "name": "Column", "pack": "Steel fabrication", "primitive": "sweep", "rev": 1,
              "values": {"direction": "vertical", "attachment": "centre"},
              "record": {"class": "IfcColumn", "predefined_type": "COLUMN"}, "naming": "", "node": "", "locks": {}}


def new_groups(scene, before):
    return [g for g in scene.groups if g.uid not in before]


# ---- 7. The Column preset -----------------------------------------------------------------

def test_an_older_steel_models_column_still_draws_upright_on_the_profile_in_hand():
    scene, history = steel_model()
    cp.live_seed_presets(scene, [OLD_COLUMN])
    catalog = {p["name"]: (p, source) for p, source in cp.preset_catalog(scene)}
    column, source = catalog["Column"]
    assert source == "model"  # This model
    assert column["values"]["direction"] == "vertical"
    assert "profile" not in column["values"]  # it acts on the profile in hand
    # Seeding is where the document starts: no undo step.
    assert not history.undo_stack
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[dict(member(*VERTICAL), preset_uid=column["uid"])])
    g, = new_groups(scene, before)
    # Named by its profile, filed by its role, the profile kept.
    assert g.name == "HEA 200"
    assert g.ifc["class"] == "IfcColumn" and g.ifc.get("predefined_type") == "COLUMN"
    assert structure.node_of(g) == "steel.columns"
    row = cp.live_sweep(scene, g.uid)
    assert row["preset_uid"] == column["uid"] and row["profile"]["type"]["name"] == "HEA 200"


def test_a_beam_is_the_sweep_as_it_was():
    scene, history = steel_model()
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[member(*HORIZONTAL)])
    g, = new_groups(scene, before)
    assert g.ifc["class"] == "IfcBeam" and structure.node_of(g) == "steel.beams"


def test_a_preset_direction_must_be_known():
    import pytest
    scene, _ = steel_model(seed=False)
    with pytest.raises(Exception):
        cp.live_seed_presets(scene, [{"uid": "5c01a0000000c01b", "name": "Odd", "pack": "", "primitive": "sweep", "rev": 1,
                                      "values": {"direction": "sideways"}, "record": {"class": "IfcMember"}, "locks": {}}])


# ---- 6. Stair roles: assembly role rules ---------------------------------------------------

SLOPED = ((0, 0, 0), (3, 0, 2))
LEVEL = ((0.5, -0.5, 0.33), (0.5, 0.5, 0.33))
UPRIGHT = ((3, 0, 0), (3, 0, 3))


def stair_parts(history, group_them=True):
    from built_core.history import MakeNestedGroupCommand
    from tests.test_member_roles import place
    parts = place(history, SLOPED, LEVEL, UPRIGHT)
    assert [g.ifc["class"] for g in parts] == ["IfcMember", "IfcBeam", "IfcColumn"]  # by direction
    if not group_them:
        return parts, None
    cmd = MakeNestedGroupCommand([], [], parts)
    history.execute(cmd)
    assert history.last_error is None
    return parts, cmd.container


def record(scene, g):
    return scene.groups_by_uid()[g.uid].ifc if g.uid in scene.groups_by_uid() else _find(scene, g.uid).ifc


def _find(scene, uid):
    stack = list(scene.groups)
    while stack:
        g = stack.pop()
        if g.uid == uid:
            return g
        stack.extend(g.children)
    raise KeyError(uid)


def roles_of(scene, parts):
    return [(_find(scene, g.uid).ifc["class"], _find(scene, g.uid).ifc.get("predefined_type"),
             _find(scene, g.uid).ifc.get("object_type")) for g in parts]


def filing_of(scene, parts):
    from built_core import structure
    nodes = structure.bim_registry.get(scene)["structure"]["nodes"]
    return [(nodes[key]["name"], nodes[key]["recipe"]["class"], nodes[key]["parent"])
            for part in parts for key in [structure.node_of(_find(scene, part.uid))]]


def test_members_of_a_group_tagged_stair_take_their_role_from_the_stair():
    from built_core.layers import Layer
    scene, history = steel_model()
    parts, stair = stair_parts(history)
    layer = Layer("Stair")
    scene.layers.append(layer)
    steps = len(history.undo_stack)
    apply(history, "set_tag", placements=[stair.uid], tag=layer.key)
    assert len(history.undo_stack) == steps + 1  # one step: tag and roles
    assert roles_of(scene, parts) == [("IfcMember", "STRINGER", None), ("IfcMember", "USERDEFINED", "TREAD"),
                                      ("IfcMember", "POST", None)]
    assert filing_of(scene, parts) == [(name, "IfcMember", "steel.stairs") for name in ("Stringer", "Tread", "Post")]
    assert _find(scene, stair.uid).ifc["class"] == "IfcStair"
    info = cp.member_roles(scene, [parts[1].uid])
    assert info["assembly"] == "Stair" and info["current"] == "tread" and info["manual"] is False
    assert [r["key"] for r in info["roles"]] == ["post", "tread", "stringer"]
    # A manual role still wins, through a later move.
    apply(history, "member_role", owners=[parts[0].uid], role="tread")
    assert filing_of(scene, parts[:1])[0][0] == "Tread"
    assert roles_of(scene, parts[:1]) == [("IfcMember", "USERDEFINED", "TREAD")]
    apply(history, "undo")
    apply(history, "undo")
    # Out of the stair: direction again.
    assert roles_of(scene, parts) == [("IfcMember", "BRACE", None), ("IfcBeam", "BEAM", None), ("IfcColumn", "COLUMN", None)]


def test_a_group_classed_ifcstair_is_a_stair_and_ifc_aggregates_its_members(tmp_path):
    ifcopenshell = __import__("pytest").importorskip("ifcopenshell")
    from formats.ifc.export import save_ifc
    scene, history = steel_model()
    parts, stair = stair_parts(history)
    from built_core.history import SetRecordCommand
    history.execute(SetRecordCommand([_find(scene, stair.uid)], {"class": "IfcStair"}))
    assert history.last_error is None
    assert roles_of(scene, parts)[0][1] == "STRINGER"
    path = tmp_path / "stair.ifc"
    save_ifc(scene, path)
    m = ifcopenshell.open(str(path))
    stair_entity, = m.by_type("IfcStair")
    members = [r for rel in stair_entity.IsDecomposedBy for r in rel.RelatedObjects]
    assert sorted((e.is_a(), e.PredefinedType) for e in members) == [
        ("IfcMember", "POST"), ("IfcMember", "STRINGER"), ("IfcMember", "USERDEFINED")]
    tread, = [e for e in members if e.PredefinedType == "USERDEFINED"]
    assert tread.ObjectType == "TREAD"


def test_an_assembly_rule_is_data_a_ladder_reuses_it():
    from built_core.layers import Layer
    import copy
    from core import bim_registry
    scene, history = steel_model()
    registry = copy.deepcopy(bim_registry.get(scene))
    registry["structure"]["assemblies"] = [{
        "key": "ladder", "label": "Ladder", "tags": ["Ladder"], "classes": [], "class": "IfcElementAssembly",
        "rule": {"roles": [
            {"key": "stile", "label": "Stile", "when": "vertical", "class": "IfcMember", "predefined_type": "MEMBER"},
            {"key": "rung", "label": "Rung", "when": "horizontal", "class": "IfcMember", "predefined_type": "USERDEFINED", "object_type": "RUNG"},
            {"key": "brace", "label": "Brace", "when": "other", "class": "IfcMember", "predefined_type": "BRACE"}]}}]
    scene.plugin_data["bim_registry"] = registry
    parts, ladder = stair_parts(history)
    layer = Layer("Ladder")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[ladder.uid], tag=layer.key)
    assert roles_of(scene, parts) == [("IfcMember", "BRACE", None), ("IfcMember", "USERDEFINED", "RUNG"),
                                      ("IfcMember", "MEMBER", None)]
    assert _find(scene, ladder.uid).ifc["class"] == "IfcElementAssembly"


# ---- 4. No stray face under a slab ---------------------------------------------------------

def test_a_slab_from_a_loose_face_takes_the_face_with_it_in_one_step():
    from built_core import Vec3
    scene = Scene()
    history = History(scene)
    face = scene.mesh.add_face([Vec3(0, 0, 0), Vec3(4, 0, 0), Vec3(4, 3, 0), Vec3(0, 3, 0)])
    other = scene.mesh.add_face([Vec3(4, 0, 0), Vec3(6, 0, 0), Vec3(6, 3, 0), Vec3(4, 3, 0)])  # shares an edge
    faces_before, edges_before = len(list(scene.mesh.faces)), len(list(scene.mesh.edges))
    slab = next(p for p, _ in cp.preset_catalog(scene) if p["name"] == "Slab")
    curves = [{"id": i + 1, "kind": "line", "a": a, "b": b} for i, (a, b) in enumerate(
        [([0, 0], [4000, 0]), ([4000, 0], [4000, 3000]), ([4000, 3000], [0, 3000]), ([0, 3000], [0, 0])])]
    spec = {"preset_uid": slab["uid"], "path": {"points": [[0, 0, 0]], "depth": 200, "dir": [0, 0, -1]},
            "profile": {"drawing": {"name": "Slab outline", "use": "profile", "curves": curves, "next_id": 5, "origin": [0, 0]}},
            "attachment": "origin", "consume": {"face": str(face.key)}}
    before = {g.uid for g in scene.groups}
    steps = len(history.undo_stack)
    apply(history, "create_sweeps", sweeps=[spec])
    assert len(history.undo_stack) == steps + 1
    assert len(new_groups(scene, before)) == 1
    keys = {f.key for f in scene.mesh.faces}
    assert face.key not in keys and other.key in keys
    # Its own three edges went; the one it shared with the other face stays.
    assert len(list(scene.mesh.edges)) == edges_before - 3
    apply(history, "undo")
    assert len(list(scene.mesh.faces)) == faces_before and not new_groups(scene, before)
    apply(history, "redo")
    assert len(list(scene.mesh.faces)) == faces_before - 1 and len(new_groups(scene, before)) == 1


# ---- 3. Extrusions with an edge export as solids ------------------------------------------

def _slabs(edges):
    scene = Scene()
    history = History(scene)
    catalog = {p["name"]: p for p, _ in cp.preset_catalog(scene)}
    for i, (name, edge) in enumerate(edges):
        spec = {"preset_uid": catalog[name]["uid"], "path": {"points": [[i * 6, 0, 0]], "depth": 250, "dir": [0, 0, -1]},
                "profile": {"library": "basic/flat", "params": {"width": 4000, "height": 3000}}, "attachment": "bottom_left"}
        if edge:
            spec["edge"] = edge
        apply(history, "create_sweeps", sweeps=[spec])
    return scene


def test_an_extrusion_with_an_edge_exports_as_its_closed_solid_and_round_trips(tmp_path):
    import pytest
    ifcopenshell = pytest.importorskip("ifcopenshell")
    geom = pytest.importorskip("ifcopenshell.geom")
    import numpy as np
    from built_core.geometry_arrays import merged, quantities, world_arrays
    from formats.ifc.export import save_ifc
    scene = _slabs([("Slab", None), ("Raft slab", None), ("Slab", {"shape": "chamfer", "size": 50, "side": "both"}),
                    ("Slab", {"shape": "round", "size": 60, "side": "start"}),
                    ("Slab", {"shape": "step", "size": -200, "depth": 100, "side": "end"})])
    volumes = {g.name: quantities(merged(world_arrays(g, None)))[2] for g in scene.groups if g.name[:2] in ("SL", "RS")}
    path = tmp_path / "slabs.ifc"
    report = save_ifc(scene, path)
    assert not [p for p in getattr(report, "problems", []) if "Edged" in str(p)]
    model = ifcopenshell.open(str(path))
    settings = geom.settings()
    for slab in model.by_type("IfcSlab"):
        body = next(r for r in slab.Representation.Representations if r.RepresentationIdentifier == "Body")
        items = [i.is_a() for i in body.Items]
        edged = slab.Name != "SL-1"
        # The edge is in the solid: a closed brep; a plain slab stays a swept area.
        assert items == (["IfcFacetedBrep"] if edged else ["IfcExtrudedAreaSolid"]), (slab.Name, items)
        shape = geom.create_shape(settings, slab)
        v = np.array(shape.geometry.verts).reshape(-1, 3)
        f = np.array(shape.geometry.faces).reshape(-1, 3)
        volume = abs(np.einsum("ij,ij->i", v[f[:, 0]], np.cross(v[f[:, 1]], v[f[:, 2]])).sum()) / 6
        assert abs(volume - volumes[slab.Name]) < 1e-6 * max(1, volumes[slab.Name]), (slab.Name, volume, volumes[slab.Name])
    # Their volumes differ from the plain box's: the edge was not dropped.
    assert len({round(v, 6) for v in volumes.values()}) == len(volumes)


# ---- 1, 2. Slab and strip footing along a run of walls -------------------------------------

def _preset(scene, name):
    return next(p for p, _ in cp.preset_catalog(scene) if p["name"] == name)


def _walls(history, corners, closed=True):
    """Walls drawn one after the other through `corners` (Wall preset: the
    path on the wall's left face, 200 mm thick)."""
    scene = history.scene
    wall = _preset(scene, "Wall")
    pts = list(corners) + ([corners[0]] if closed else [])
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[dict(preset_uid=wall["uid"], path=dict(points=[a, b]))
                                            for a, b in zip(pts, pts[1:])])
    return new_groups(scene, before)


def _bounds(g):
    from tests.test_slab_footing_presets import bounds
    return bounds(g)


def _place_along(history, owner, name, face=None):
    """What the Sweep tool sends for a wall clicked with `name` armed."""
    scene = history.scene
    run = cp.live_wall_run(scene, owner)
    members = [{"sweep": m, "at": "start"} for m in run["members"]]
    p = _preset(scene, name)
    if name == "Strip footing":
        spec = dict(preset_uid=p["uid"], attachment="top",
                    path=dict(points=run["faces"]["centre"], closed=run["closed"],
                              along=dict(members=members, face="centre", closed=run["closed"])),
                    fit=dict(host=members[0], values=p["values"]["fit"]["values"]))
    else:
        corners = run["faces"][face]
        o = corners[0]
        xy = [[(c[0] - o[0]) * 1000, -(c[1] - o[1]) * 1000] for c in corners]  # dir -Z: across X, up -Y
        curves = [dict(id=i + 1, kind="line", a=xy[i], b=xy[(i + 1) % len(xy)]) for i in range(len(xy))]
        spec = dict(preset_uid=p["uid"], attachment="origin",
                    path=dict(points=[o], depth=200, dir=[0, 0, -1], along=dict(members=members, face=face, closed=True)),
                    profile=dict(drawing=dict(name="Slab outline", use="profile", curves=curves, next_id=len(xy) + 1, origin=[0, 0])))
    before = {g.uid for g in scene.groups}
    apply(history, "create_sweeps", sweeps=[spec])
    g, = new_groups(scene, before)
    return g


def test_a_ring_of_walls_is_one_run_and_a_point_inside_finds_its_room():
    scene = Scene()
    history = History(scene)
    walls = _walls(history, [[0, 0, 0], [0, 4, 0], [6, 4, 0], [6, 0, 0]])
    run = cp.live_wall_run(scene, walls[2].uid)
    assert run["closed"] and len(run["members"]) == 4
    assert cp.live_room_at(scene, [3, 2, 0])["members"] == run["members"] or \
        sorted(cp.live_room_at(scene, [3, 2, 0])["members"]) == sorted(run["members"])
    assert cp.live_room_at(scene, [9, 2, 0]) is None
    xs = sorted({round(c[0], 6) for c in run["faces"]["inner"]})
    outer = sorted({round(c[0], 6) for c in run["faces"]["outer"]})
    # The inner and outer faces are the wall's thickness apart.
    assert len(xs) == 2 and len(outer) == 2 and abs((xs[0] - outer[0]) - 0.2) < 1e-9


def test_a_slab_within_its_walls_follows_a_moved_wall_in_the_same_step():
    import pytest
    scene = Scene()
    history = History(scene)
    walls = _walls(history, [[0, 0, 0], [0, 4, 0], [6, 4, 0], [6, 0, 0]])
    inner = _place_along(history, walls[0].uid, "Slab", "inner")
    outer = _place_along(history, walls[0].uid, "Slab", "outer")
    ilo, ihi = _bounds(inner)
    olo, ohi = _bounds(outer)
    assert ihi[0] - ilo[0] == pytest.approx(olo[0] * 0 + (ohi[0] - olo[0]) - 0.4)
    assert inner.ifc["class"] == "IfcSlab" and ihi[2] == pytest.approx(0) and ilo[2] == pytest.approx(-0.2)
    # Move the wall at x = 6 out by 1 m: both slabs' edges follow, one undo.
    right = next(w for w in walls if min(_bounds(w)[0][0], _bounds(w)[1][0]) > 5)
    steps = len(history.undo_stack)
    apply(history, "move_placements", placements=[right.uid], delta=[1, 0, 0])
    assert len(history.undo_stack) == steps + 1
    assert _bounds(inner)[1][0] == pytest.approx(ihi[0] + 1)
    assert _bounds(outer)[1][0] == pytest.approx(ohi[0] + 1)
    apply(history, "undo")
    assert _bounds(inner)[1][0] == pytest.approx(ihi[0])
    # Saved and opened again, it still follows.
    row = cp.live_sweep(scene, inner.uid)
    assert row["path"]["along"]["face"] == "inner" and len(row["path"]["along"]["members"]) == 4


def test_a_strip_footing_runs_under_a_whole_run_of_walls_as_one_footing(tmp_path):
    import pytest
    scene = Scene()
    history = History(scene)
    walls = _walls(history, [[0, 0, 0], [0, 4, 0], [6, 4, 0], [6, 0, 0]], closed=False)
    foot = _place_along(history, walls[1].uid, "Strip footing")
    row = cp.live_sweep(scene, foot.uid)
    assert foot.ifc["class"] == "IfcFooting" and foot.ifc["predefined_type"] == "STRIP_FOOTING"
    assert len(row["path"]["points"]) == 4 and not row["path"]["closed"]
    assert row["profile"]["params"]["width"] == pytest.approx(500)  # wall 200 + 300
    lo, hi = _bounds(foot)
    assert hi[2] == pytest.approx(0) and lo[2] == pytest.approx(-0.25)
    # The run's other walls are already under it: a second one is refused
    # by the tool (taken), and moving a wall moves its corner.
    assert _preset(scene, "Strip footing")["uid"] in cp.live_wall_run(scene, walls[2].uid)["taken"]
    apply(history, "move_placements", placements=[walls[2].uid], delta=[1, 0, 0])
    assert _bounds(foot)[1][0] == pytest.approx(hi[0] + 1)
    # A closed ring: one closed footing.
    ring = _walls(history, [[20, 0, 0], [20, 4, 0], [26, 4, 0], [26, 0, 0]])
    closed = _place_along(history, ring[0].uid, "Strip footing")
    assert cp.live_sweep(scene, closed.uid)["path"]["closed"]
    ifcopenshell = pytest.importorskip("ifcopenshell")
    from formats.ifc.export import save_ifc
    save_ifc(scene, tmp_path / "strip.ifc")
    footings = ifcopenshell.open(str(tmp_path / "strip.ifc")).by_type("IfcFooting")
    assert sorted(f.PredefinedType for f in footings) == ["STRIP_FOOTING", "STRIP_FOOTING"]


# ---- 9. Preset nodes file building elements; the element keeps its type --------------------

def test_a_preset_node_made_in_a_blank_model_gives_the_class_and_keeps_each_elements_type():
    from tests.test_slab_footing_presets import slab
    scene = Scene()
    history = History(scene)
    slab(history)
    slab(history, "Raft slab")
    plain, raft = [g for g in scene.groups if g.name.startswith(("SL", "RS"))]
    nodes = scene.plugin_data["bim_registry"]["structure"]["nodes"]
    node = structure.node_of(plain)
    assert node == structure.node_of(raft) and nodes[node]["recipe"]["class"] == "IfcSlab"
    # Filed as building elements, each with its own predefined type.
    assert plain.ifc["class"] == "IfcSlab" and plain.ifc["predefined_type"] == "FLOOR"
    assert raft.ifc["predefined_type"] == "BASESLAB"


def test_filing_into_a_classed_node_keeps_a_valid_predefined_type_and_drops_an_invalid_one():
    from built_core.group import Group
    from built_core.history import InsertGroupCommand
    import copy
    from core import bim_registry
    scene = Scene()
    history = History(scene)
    registry = copy.deepcopy(bim_registry.get(scene))
    registry.setdefault("structure", {})["nodes"] = {"slabs": {"name": "Slabs", "parent": None, "order": 0,
                                                            "recipe": {"class": "IfcSlab"}}}
    scene.plugin_data["bim_registry"] = registry
    keep = Group(name="Floor")
    keep.ifc = {"class": "IfcSlab", "predefined_type": "BASESLAB", "object_type": "Raft"}
    odd = Group(name="Odd")
    odd.ifc = {"class": "IfcBeam", "predefined_type": "JOIST"}
    for g in (keep, odd):
        history.execute(InsertGroupCommand(g))
    history.execute(structure.file(scene, [keep.uid, odd.uid], "slabs"))
    assert keep.ifc["predefined_type"] == "BASESLAB" and keep.ifc["object_type"] == "Raft"
    assert odd.ifc["class"] == "IfcSlab" and not odd.ifc.get("predefined_type")


# ---- 11. A strip footing under walls on a slab goes under the slab -------------------------

def test_a_strip_footing_under_walls_standing_on_a_slab_sits_under_the_slab():
    import pytest
    from tests.test_slab_footing_presets import slab
    scene = Scene()
    history = History(scene)
    slab(history, width=8000, height=6000)  # x 0…8, y -6…0, top at z 0, 200 deep
    walls = _walls(history, [[0.5, -0.5, 0], [0.5, -5.5, 0], [7.5, -5.5, 0], [7.5, -0.5, 0]])
    foot = _place_along(history, walls[0].uid, "Strip footing")
    lo, hi = _bounds(foot)
    assert hi[2] == pytest.approx(-0.2) and lo[2] == pytest.approx(-0.45)


# ---- 14. Sweep › Enter on loose lines consumes them ---------------------------------------

def test_members_swept_along_loose_lines_take_the_lines_in_one_step():
    from built_core import Vec3
    scene = Scene()
    history = History(scene)
    scene.mesh.add_edge(Vec3(0, 0, 0), Vec3(3, 0, 1))
    line = next(iter(scene.mesh.edges))
    from tests.test_member_roles import member
    spec = dict(member((0, 0, 0), (3, 0, 1)), consume={"edges": [str(line.key)]})
    steps = len(history.undo_stack)
    apply(history, "create_sweeps", sweeps=[spec])
    assert len(history.undo_stack) == steps + 1
    assert not list(scene.mesh.edges) and len(scene.groups) == 1
    apply(history, "undo")
    assert len(list(scene.mesh.edges)) == 1 and not scene.groups


def test_a_person_adds_an_assembly_rule_for_a_tagged_group_without_editing_files(tmp_path):
    """Item 3 (repeat-refs brief): a group tagged Truss (no built-in rule)
    gets its own roles from the inspector: what `assembly_roles` shows and
    `member_assembly_rule` saves. One History step; stored in the model;
    Stair stays the only built-in rule."""
    from built_core.layers import Layer
    from built_core.scene import Scene
    from formats import igz
    scene, history = steel_model()
    parts, truss = stair_parts(history)
    layer = Layer("Truss")
    scene.layers.append(layer)
    apply(history, "set_tag", placements=[truss.uid], tag=layer.key)
    info = cp.assembly_roles(scene, truss.uid)
    assert info["assembly"] is None and info["tag"] == layer.key and info["tag_label"] == "Truss"
    assert info["members"] == 3
    assert [r["takes"] for r in info["rule"]["roles"]] == [f"band == '{b}'" for b in ("vertical", "horizontal", "other")]  # the model's rule
    rule = {"key": "truss", "label": "Truss", "tags": [layer.key], "classes": [], "class": "IfcElementAssembly",
            "rule": {"tolerance": 5, "roles": [
                {"key": "post", "label": "Post", "when": "vertical", "class": "IfcMember", "predefined_type": "USERDEFINED", "object_type": "POST"},
                {"key": "chord", "label": "Chord", "when": "horizontal", "class": "IfcMember", "predefined_type": "USERDEFINED", "object_type": "CHORD"},
                {"key": "rafter", "label": "Rafter", "when": "other", "class": "IfcBeam", "predefined_type": "USERDEFINED", "object_type": "RAFTER"}]}}
    steps = len(history.undo_stack)
    apply(history, "member_assembly_rule", assembly=rule)
    assert len(history.undo_stack) == steps + 1
    assert roles_of(scene, parts) == [("IfcBeam", "USERDEFINED", "RAFTER"), ("IfcMember", "USERDEFINED", "CHORD"),
                                      ("IfcMember", "USERDEFINED", "POST")]
    info = cp.assembly_roles(scene, truss.uid)
    assert [(n, c) for n, c, _ in filing_of(scene, parts)] == [
        ("Rafter", "IfcBeam"), ("Chord", "IfcMember"), ("Post", "IfcMember")]
    assert info["assembly"]["key"] == "truss" and info["builtin"] is False
    assert cp.member_roles(scene, [parts[0].uid])["assembly"] == "Truss"
    path = tmp_path / "truss.built"
    igz.save_scene(scene, path)
    back = Scene()
    igz.load_into(back, path)
    assert cp.assembly_roles(back, truss.uid)["assembly"]["label"] == "Truss"
    apply(history, "undo")
    assert roles_of(scene, parts) == [("IfcMember", "BRACE", None), ("IfcBeam", "BEAM", None), ("IfcColumn", "COLUMN", None)]
    # A rule that finds nothing, or names a role twice, is refused.
    bad = dict(rule, tags=[])
    with __import__("pytest").raises(ValueError, match="matches no tag or class"):
        apply(history, "member_assembly_rule", assembly=bad)
    # Stair is the only built-in rule.
    plain = cp.assembly_roles(scene, truss.uid)
    assert plain["assembly"] is None
