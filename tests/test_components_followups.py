# SPDX-License-Identifier: GPL-3.0-or-later
"""The parametric-components lane's leftovers (docs/components.md):
Save as type… in one History step, Swap component… to another item with
its values carried by key, and stretch planes drawn on a copy."""
from copy import deepcopy

import pytest

from built_core import command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from tests.test_live_recipes import apply
from tests.test_parametric_components import bench, place, size, state


def table(n=2):
    """A second item: a table with Width and Depth (no Height parameter,
    no drawer), test data only."""
    return dict(
        uid="00000000000000c1", name="Table", pack="", primitive="component", rev=1, locks={},
        record={"class": "IfcFurniture"},
        values=dict(
            params=[dict(key="W", name="Width", kind="length", unit="mm", expr=1600, limits={"range": [800, 3000]}),
                    dict(key="D", name="Depth", kind="length", unit="mm", expr=800),
                    dict(key="top", name="Top", kind="material", expr="Ash")],
            contents=[dict(key="top", name="Top", box={"size": ["W", "D", 30], "at": [0, 0, 720]}, material="top"),
                      dict(key="leg", name="Leg", box={"size": [50, 50, 720], "at": [0, 0, 0]},
                           repeat={"count": 2, "step": ["W - 50", 0, 0]})]),
        types={"v": 1, "label": "W", "columns": [
            {"key": "W", "label": "Width", "kind": "length", "unit": "mm", "pick": 1},
            {"key": "D", "label": "Depth", "kind": "length", "unit": "mm"}],
            "rows": [{"id": "1600", "values": {"W": 1600, "D": 800}},
                     {"id": "1800", "values": {"W": 1800, "D": 700}}][:n]})


def test_save_as_type_is_one_history_step():
    scene = Scene()
    h = History(scene)
    t = bench()
    g = place(h, t, "1800")
    live.component_set(h, [g.uid], {"W": 2000})
    assert state(g)["values"] == {"W": 2000}
    depth = len(h.undo_stack)
    row = deepcopy(live.component_template(scene, t["uid"]))
    row["types"]["rows"].append({"id": "2000", "values": {"W": 2000, "D": 700, "H": 900}})
    live.component_template_set(h, row, [g.uid], "2000")
    assert len(h.undo_stack) == depth + 1, "the new row and the copy on it: one step"
    assert state(g)["type"] == "2000" and state(g)["values"] == {}
    assert size(g)[0] == pytest.approx(2.0)
    apply(h, "undo")
    assert state(g)["type"] == "1800" and state(g)["values"] == {"W": 2000}
    assert [r["id"] for r in live.component_template(scene, t["uid"])["types"]["rows"]] == ["1200", "1800"]


def test_swap_component_carries_values_by_key_and_lists_what_is_lost():
    scene = Scene()
    h = History(scene)
    g = place(h, bench(), "1800")
    live.component_set(h, [g.uid], {"top": "Walnut"})
    preview = live.component_swap_preview(scene, g.uid, table())
    # The type whose columns match the carried values (W 1800, D 700).
    assert preview["type"] == "1800"
    assert set(preview["carry"]) == {"Width", "Depth", "Top"}
    assert set(preview["lose"]) == {"Height", "Drawer"}
    depth = len(h.undo_stack)
    live.component_swap(h, [g.uid], table())
    assert len(h.undo_stack) == depth + 1
    s = state(g)
    assert s["preset"] == "00000000000000c1" and s["type"] == "1800"
    assert s["values"] == {"top": "Walnut"}, "a per-copy value carries; the columns match the type"
    assert size(g) == pytest.approx([1.8, 0.7, 0.75])
    assert g.name == "Table 1800"
    # A width no type has: the closest by id, the width Custom.
    apply(h, "undo")
    live.component_set(h, [g.uid], {"W": 2100})
    live.component_swap(h, [g.uid], table())
    assert state(g)["values"]["W"] == 2100 and size(g)[0] == pytest.approx(2.1)
    apply(h, "undo")
    apply(h, "undo")
    assert state(g)["preset"] == bench()["uid"]


def test_a_stretch_plane_drawn_on_a_copy_moves_its_axis_plane_and_adds_one_on_a_new_axis():
    """Board B2: the tool drags the plane an axis already has (here
    Width's, from the middle to 300 mm from the left, the left side
    moving), keeps its saved size, and every copy follows in one step."""
    from tests.test_parametric_components import box_component
    scene = Scene()
    h = History(scene)
    g = box_component(scene)
    live.component_make_parametric(h, g.uid)
    depth = len(h.undo_stack)
    reply = live.component_stretch_plane(h, g.uid, [0.3, 0.35, 0.45], [-1, 0, 0])
    assert reply["param"] == "W" and len(h.undo_stack) == depth + 1
    t = live.component_template(scene, state(g)["preset"])
    (w,) = [p for p in t["values"]["stretch"] if p["param"] == "W"]
    assert w["at"][0] == pytest.approx(300) and w["normal"] == [-1, 0, 0] and w["saved"] == 1800
    assert size(g) == pytest.approx([1.8, 0.7, 0.9]), "at its saved size nothing moves"
    live.component_set(h, [g.uid], {"W": 2400})
    assert size(g)[0] == pytest.approx(2.4)
    xs = [p.x() for p in __import__("tests.test_parametric_components", fromlist=["points"]).points(g)]
    assert min(xs) == pytest.approx(-0.6), "the left side moved, the right stayed"
    apply(h, "undo")
    apply(h, "undo")
    t = live.component_template(scene, state(g)["preset"])
    assert [p["at"][0] for p in t["values"]["stretch"] if p["param"] == "W"] == [900]


def test_a_template_without_drawn_geometry_refuses_a_stretch_plane():
    scene = Scene()
    h = History(scene)
    g = place(h, bench(), "1800")
    with pytest.raises(Exception, match="drawn geometry"):
        live.component_stretch_plane(h, g.uid, [0.5, 0.3, 0.4], [1, 0, 0])
