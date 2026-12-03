# SPDX-License-Identifier: GPL-3.0-or-later
"""Drive from… on the numbers of a recipe part inside a parametric
component (docs/components.md §2b, board B3). The part's numbers that
follow parameters are evaluated per copy *before* its recipe runs; the
recipe runs once per value set, and copies with equal values share the
definition it makes. Two copies at different sizes each get their own."""
import pytest

from built_core import Matrix4, command_protocol as live
from built_core.history import History, MakeComponentOfCommand
from built_core.scene import Scene
from formats import igz
from tests.test_sketch_rows import apply, member


def rail_component():
    """A component drawn in Built: one swept rail 1.5 m long (a test fixture)."""
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member(dict(library="basic/timber"), ((0, 0, 0), (1.5, 0, 0)))])
    h.execute(MakeComponentOfCommand([], [], [scene.groups[0]], name="Rail"))
    g = scene.groups[0]
    live.component_make_parametric(h, g.uid)
    return scene, h, g


def points(g, m=None):
    x = g.xform if g.xform is not None else Matrix4()
    m = x if m is None else m * x
    out = [m.map(v.position) for v in g.mesh.vertices]
    for c in g.children or []:
        out += points(c, m)
    return out


def length(g):
    ps = points(g)
    return round(max(p.x() for p in ps) - min(p.x() for p in ps), 6)


def state(g):
    return g.ext["built.component"]


def test_a_rail_length_follows_width_per_copy():
    scene, h, a = rail_component()
    (part,) = live.component_parts(scene, a.uid)
    fields = {f["field"]: f for f in part["fields"]}
    assert fields["length"]["value"] == pytest.approx(1500) and fields["length"]["expr"] is None
    assert any(f.startswith("profile.params.") for f in fields)
    # Drive from…: the rail is 100 shorter than the component's width.
    apply(h, "component_drive", placement=a.uid, part=part["key"], field="length", expr="W - 100")
    assert length(a) == pytest.approx(1.4)
    (part,) = live.component_parts(scene, a.uid)
    assert {f["field"]: f for f in part["fields"]}["length"]["expr"] == "W - 100"
    # A second copy at another size: its own rail; the first keeps its own.
    t = live.component_template(scene, state(a)["preset"])
    b = live.component_copy(scene, t, state(a)["type"])
    apply(h, "place_group", template=b.uid, _pending=b, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]], offset=[0, 2, 0])
    live.component_set(h, [b.uid], {"W": 2000})
    assert length(b) == pytest.approx(1.9) and length(a) == pytest.approx(1.4)
    assert state(a)["key"] != state(b)["key"]
    # Equal values share one definition: the recipe ran once for them.
    live.component_set(h, [a.uid], {"W": 2000})
    assert length(a) == pytest.approx(1.9) and a.children[0].mesh is b.children[0].mesh
    apply(h, "undo")
    assert length(a) == pytest.approx(1.4)
    # A profile number follows too, by the same grammar.
    size = next(f for f in fields if f.startswith("profile.params."))
    apply(h, "component_drive", placement=a.uid, part=part["key"], field=size, expr="H / 10")
    (part,) = live.component_parts(scene, a.uid)
    driven = {f["field"]: f for f in part["fields"]}[size]
    info = live.component_info(scene, [a.uid])
    height = float(next(v["value"] for v in info["type_values"] + info["copy_values"] if v["key"] == "H"))
    assert driven["expr"] == "H / 10" and driven["value"] == pytest.approx(height / 10)
    # Back to a plain number: the value it has now, and no expression.
    apply(h, "component_drive", placement=a.uid, part=part["key"], field="length")
    (part,) = live.component_parts(scene, a.uid)
    plain = {f["field"]: f for f in part["fields"]}["length"]
    assert plain["expr"] is None and plain["value"] == pytest.approx(1400)


def test_a_bad_expression_is_refused_and_nothing_changes(tmp_path):
    scene, h, a = rail_component()
    (part,) = live.component_parts(scene, a.uid)
    revision = h.revision
    from built_core.protocol import commands
    with pytest.raises(ValueError, match="length -500 mm"):
        commands.run(h, "component_drive", placement=a.uid, part=part["key"], field="length", expr="W - 2000")
    assert h.revision == revision and length(a) == pytest.approx(1.5)
    apply(h, "component_drive", placement=a.uid, part=part["key"], field="length", expr="W / 2")
    path = tmp_path / "rail.built"
    igz.save_scene(scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    g = reopened.groups[0]
    assert length(g) == pytest.approx(.75)
    h2 = History(reopened)
    live.component_set(h2, [g.uid], {"W": 1000})
    assert length(g) == pytest.approx(.5)
