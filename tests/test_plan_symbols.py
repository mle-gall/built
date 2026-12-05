# SPDX-License-Identifier: GPL-3.0-or-later
"""Plan symbols (docs/documentation.md §2, slice P1): a template's 2D part,
drawn in a plan instead of the parts it hides. The door's leaf and arc and
the window's glass lines are data of the openings add-on, not app code: a
plan frame at Fine shows the symbol and not the 3D leaf, Coarse the
opening line, Off the projection; the symbol follows the copy's values;
files whose host roles named a symbol keep it as a template part; the
add-on's schedules list its doors and windows."""
import json
from types import SimpleNamespace

import numpy as np
import pytest

from built_core import Vec3, command_protocol as live
from built_core.history import History
from built_core.scene import Scene
from tests import addon_cases
from tests.test_hosted_role import box
from tests.test_sketch_rows import apply

SYMBOL_KINDS = (4, 5, 6)
DOOR, WINDOW = "Door single leaf", "Window"


def row(name):
    return next(r for r in addon_cases.rows("doors-windows-generic") if r["name"] == name)


def hosted(h, scene, wall, item, type_id, x, sill=0.):
    g = live.component_copy(scene, item, type_id)
    apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
          offset=[x, .05, sill], wall_host={"uid": wall.uid, "sill": sill, "offset": 0, "flipped": False})
    return g


def model(door=None, window=True):
    """A wall with a door and a window from the add-on, cut by a plan
    section at 1.2 m, and a sheet with a plan frame of it."""
    from built_core.camera import OrbitCamera
    from built_core.composition import Composicion, MarcoVista
    from built_core.section import SectionPlane
    scene = Scene()
    h = History(scene)
    wall = box(scene, "Wall", "IfcWall", (5, .2, 2.7))
    d = hosted(h, scene, wall, door or row(DOOR), "900x2100", .5)
    w = hosted(h, scene, wall, row(WINDOW), "1200x1200", 2.5, .9) if window else None
    scene.section_planes = [SectionPlane(Vec3(0, 0, 1.2), Vec3(0, 0, 1), active=True)]
    sheet = Composicion(name="Ground floor")
    frame = MarcoVista(view_key="std:top", cam_target=(2.5, .1, 0.), w_mm=180, h_mm=120,
                       scale_n=50, style="vectorial", x_mm=20, y_mm=20)
    sheet.frames.append(frame)
    scene.compositions.append(sheet)
    view = SimpleNamespace(source_viewport=SimpleNamespace(scene=scene, camera=OrbitCamera()),
                           window=lambda: None)
    return SimpleNamespace(scene=scene, h=h, wall=wall, door=d, window=w, sheet=sheet, frame=frame, view=view)


def drawing(m):
    from built_render import sheet_frames
    task = sheet_frames.prepare_drawing(m.view.source_viewport, m.frame)
    while not task.advance():
        pass
    return task.draw()


def local(g, world):
    """World points into a copy's frame (mm)."""
    xf = np.array(g.xform.data(), dtype=float).reshape(4, 4).T
    inv = np.linalg.inv(xf)
    pts = np.c_[world.reshape(-1, 3), np.ones(len(world.reshape(-1, 3)))]
    return (inv @ pts.T).T[:, :3].reshape(world.shape) * 1000


def symbols(d):
    kinds = np.asarray(d["kinds"])
    return np.asarray(d["world"])[np.isin(kinds, SYMBOL_KINDS)]


def ink_inside(d, g, lo, hi):
    """Projection lines (not symbols) with both ends inside a box of the
    copy's plan (mm): what a closed leaf draws."""
    kinds = np.asarray(d["kinds"])
    pts = local(g, np.asarray(d["world"])[~np.isin(kinds, SYMBOL_KINDS)])
    inside = np.all((pts[..., 0] > lo[0]) & (pts[..., 0] < hi[0]) & (pts[..., 1] > lo[1]) & (pts[..., 1] < hi[1]), axis=1)
    return int(inside.sum())


# The closed leaf of a 900 door (frame 60, leaf 40 thick at y 30..70).
LEAF = ((62, 29), (838, 71))


def test_the_add_on_ships_symbols_and_schedules_with_its_feature():
    from scripts.build_addons import build
    import tempfile
    from pathlib import Path
    door, window = row(DOOR), row(WINDOW)
    for r in (door, window):
        assert "symbol" not in r["values"]["roles"]["host"], "the role names no symbol: the template draws it"
        parts = {c["key"]: c for c in r["values"]["contents"] if "plan_symbol" in c}
        assert {p["plan_symbol"]["detail"] for p in parts.values()} == {"fine", "coarse"}
    assert row(DOOR)["values"]["contents"][-2]["plan_symbol"]["hides"] == ["leaf", "handle_*"]
    with tempfile.TemporaryDirectory() as folder:
        plan = live.pack_read(str(build(addon_cases.ADDONS / "doors-windows-generic", Path(folder))))
    manifest = json.loads((addon_cases.ADDONS / "doors-windows-generic" / "pack.json").read_text())["pack"]
    assert manifest["version"] == "2.0.0" and "template.plan_symbol.v1" in manifest["requires"]["features"]
    assert sorted(i["id"] for i in plan["items"]) == ["door-schedule", "window-schedule"]


def test_fine_draws_the_arc_not_the_leaf_coarse_the_opening_and_off_the_projection():
    m = model()
    fine = drawing(m)
    pts = local(m.door, symbols(fine))
    # The door's own symbol: the open leaf at the hinge and the arc its tip
    # draws, radius W − 2 × frame = 780, back to the closed tip. It opens
    # In (the type's default): past the frame's depth, hinge (60, 100).
    near = pts[(pts[..., 0] < 900).all(axis=1)]
    radius = np.hypot(near[..., 0] - 60, near[..., 1] - 100).max()
    assert radius == pytest.approx(780, abs=2)
    assert (near[..., 1] >= 100 - 1e-6).all()
    assert ink_inside(fine, m.door, *LEAF) == 0, "the leaf draws no line and no cut"
    # The jambs are still cut: only the hidden parts leave the drawing.
    kinds = np.asarray(fine["kinds"])
    assert (kinds == 2).sum() > 0
    m.frame.plan_symbols = "off"
    off = drawing(m)
    assert len(symbols(off)) == 0
    assert ink_inside(off, m.door, *LEAF) > 0, "without symbols the leaf is cut as drawn"
    m.frame.plan_symbols = "coarse"
    coarse = local(m.door, symbols(drawing(m)))
    door_lines = coarse[(coarse[..., 0] < 900).all(axis=1)]
    assert door_lines.shape[0] == 1
    assert door_lines[0, :, 1] == pytest.approx([50, 50]), "one line across the opening at mid depth"


def test_the_symbol_follows_the_doors_width_and_hand():
    m = model(window=False)
    live.component_set(m.h, [m.door.uid], {"W": 1200, "hand": "Right"})
    d = drawing(m)
    pts = local(m.door, symbols(d)).reshape(-1, 3)
    # Hinge at the right jamb (x = W − frame = 1140), radius 1080.
    radius = np.hypot(pts[:, 0] - 1140, pts[:, 1] - 100).max()
    assert radius == pytest.approx(1080, abs=2)
    assert pts[:, 0].min() == pytest.approx(60, abs=1)
    live.component_set(m.h, [m.door.uid], {"swing": "Out"})
    pts = local(m.door, symbols(drawing(m))).reshape(-1, 3)
    assert (pts[:, 1] <= 1e-6).all(), "an outward door opens out of the copy's front"
    assert ink_inside(drawing(m), m.door, (62, 29), (1138, 71)) == 0


def test_the_window_draws_its_glass_lines_per_light():
    m = model()
    pts = local(m.window, symbols(drawing(m)))
    mine = pts[(pts[..., 0] > -1).all(axis=1) & (pts[..., 0] < 1201).all(axis=1) & (abs(pts[..., 1] - 40) < 60).all(axis=1)]
    glass = mine[(abs(mine[..., 1, ] - 36) < 1e-6).all(axis=1) | (abs(mine[..., 1] - 44) < 1e-6).all(axis=1)]
    assert len(glass) == 4, "two lights, two lines each"


def pdf_lines(path):
    """The straight pieces a PDF's page draws (`m`/`l` paths, the page's
    own coordinates: the writer draws a frame in frame millimetres)."""
    import re
    import zlib
    data = path.read_bytes()
    out = []
    for body in re.findall(rb"stream\r?\n(.*?)endstream", data, re.S):
        try:
            body = zlib.decompress(body)
        except zlib.error:
            pass
        at = None
        for x, y, op in re.findall(rb"(-?[\d.]+) (-?[\d.]+) ([ml])\b", body):
            p = (float(x), float(y))
            if op == b"l" and at is not None:
                out.append((at, p))
            at = p
    return out


def test_a_plan_sheet_and_its_pdf_show_the_arc_and_not_the_leaf(tmp_path):
    from built_render import sheet_frames
    m = model(window=False)
    contents, _, _, errors = sheet_frames.frame_contents(m.view, [m.sheet])
    assert not errors
    c = contents[m.frame._doc_key]
    kinds = np.asarray(c["kinds"])
    segs = np.asarray(c["segs"])
    arc = segs[kinds == 4]
    assert len(arc) >= 18
    out = tmp_path / "plan.pdf"
    sheet_frames.export_pdf(m.view, [m.sheet], out)
    lines = pdf_lines(out)

    def drawn(s):
        a, b = (s[0], s[1]), (s[2], s[3])
        return any(p == pytest.approx(a, abs=.01) and q == pytest.approx(b, abs=.01)
                   for line in lines for p, q in (line, line[::-1]))
    assert sum(map(drawn, arc)) == len(arc), "every symbol line is in the PDF"
    # The same sheet without symbols draws the leaf's cut, which the plan
    # with symbols left out.
    m.frame.plan_symbols = "off"
    off, _, _, _ = sheet_frames.frame_contents(m.view, [m.sheet])
    leaf = [s for s in np.asarray(off[m.frame._doc_key]["segs"]) if not any(
        np.allclose(s, t, atol=1e-6) for t in segs)]
    assert leaf, "the leaf's own lines"
    assert not any(map(drawn, leaf)), "the PDF of the plan has none of them"


def test_a_door_without_a_symbol_draws_its_leaf_and_the_model_opens_without_the_add_on(tmp_path):
    from formats import igz
    bare = row(DOOR)
    bare["uid"] = "00000000000000e1"
    bare["values"]["contents"] = [c for c in bare["values"]["contents"] if "plan_symbol" not in c]
    m = model(door=bare, window=False)
    d = drawing(m)
    assert len(symbols(d)) == 0 and ink_inside(d, m.door, *LEAF) > 0, "no symbol: the leaf is drawn"
    # The add-on's door: its template lives in the model, so a model opened
    # where the add-on was never installed still draws it.
    m = model(window=False)
    path = tmp_path / "door.built"
    igz.save_scene(m.scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    m.scene = reopened
    m.view.source_viewport.scene = reopened
    m.frame = reopened.compositions[0].frames[0]
    m.door = next(g for g in reopened.groups if g.ifc.get("class") == "IfcDoor")
    d = drawing(m)
    assert len(symbols(d)) > 0 and ink_inside(d, m.door, *LEAF) == 0


def test_a_file_whose_role_named_a_symbol_keeps_it_as_a_template_part(tmp_path):
    from formats import igz
    old = row(DOOR)
    old["uid"] = "00000000000000e2"
    old["values"]["contents"] = [c for c in old["values"]["contents"] if "plan_symbol" not in c]
    old["values"]["roles"]["host"]["symbol"] = "swing"
    m = model(door=old, window=False)
    t = live.component_template(m.scene, old["uid"])
    assert "symbol" not in t["values"]["roles"]["host"]
    (part,) = [c for c in t["values"]["contents"] if "plan_symbol" in c]
    assert part["plan_symbol"]["items"][1]["arc"]["r"] == "x_max - x_min"
    # The shape the role drew: the open leaf from the left jamb and the
    # arc over the box parts' width (900).
    pts = local(m.door, symbols(drawing(m))).reshape(-1, 3)
    assert np.hypot(pts[:, 0], pts[:, 1]).max() == pytest.approx(900, abs=1)
    # The viewport's cut overlay draws the same symbol.
    m.scene.show_all_cutters = True
    (outline,) = live.live_cut_display(m.scene)
    assert len(outline["lines"]) >= 12 + 18, "the opening's prism and the arc"
    # Saved and reopened, the part stays and nothing is migrated twice.
    path = tmp_path / "old.built"
    igz.save_scene(m.scene, path)
    reopened = Scene()
    igz.load_into(reopened, path)
    t = live.component_template(reopened, old["uid"])
    assert len([c for c in t["values"]["contents"] if "plan_symbol" in c]) == 1


def test_the_packs_schedules_list_doors_and_windows_with_type_and_copy_name():
    from scripts.build_addons import ADDONS
    m = model()
    commands = __import__("built_core.protocol", fromlist=["commands"]).commands
    commands.run(m.h, "rename_placement", placement=m.door.uid, name="D-01")
    for kind, mark, ty in (("door-schedule", "D-01", "Door single leaf 900 × 2100"), ("window-schedule", None, "Window 1200 × 1200")):
        item = json.loads((ADDONS / "doors-windows-generic" / "items" / "schedules" / f"{kind}.json").read_text())
        t = live.schedule_rows(m.scene, item["data"])
        rows = [r for g in t["groups"] for r in g["rows"]]
        assert len(rows) == 1
        cells = {c["key"]: cell["text"] for c, cell in zip(t["columns"], rows[0]["cells"])}
        assert cells["type"] == ty
        assert cells["mark"] == (mark or (m.window.name))
        assert cells["host"] == "Wall"


@pytest.mark.perf
def test_thousands_of_doors_place_their_symbols_in_bounded_slices():
    """The plan-symbol pass runs in the capture's own slices (R1's target,
    sheets/redraw/capture.rs), never as one block at the end of the walk:
    5000 door copies cut by the plan draw every symbol, and no slice of the
    capture takes much longer than the slice target (the pass alone took
    about 13 ms at 10,000 copies)."""
    N = 5000
    from time import thread_time
    from built_core.camera import OrbitCamera
    from built_core.composition import Composicion, MarcoVista
    from built_core.section import SectionPlane
    from built_render import sheet_frames
    scene = Scene()
    h = History(scene)
    door = row(DOOR)
    for i in range(N):
        g = live.component_copy(scene, door, "900x2100")
        apply(h, "place_group", template=g.uid, _pending=g, basis=[[1, 0, 0], [0, 1, 0], [0, 0, 1]],
              offset=[(i % 100) * 1.2, (i // 100) * 1.5, 0])
    scene.section_planes = [SectionPlane(Vec3(0, 0, 1.2), Vec3(0, 0, 1), active=True)]
    # Fine named: at 1:400 the default by scale is Coarse (owner Q6).
    frame = MarcoVista(view_key="std:top", cam_target=(60, 37, 0), w_mm=400, h_mm=280, scale_n=400,
                       style="vectorial", x_mm=10, y_mm=10, plan_symbols="fine")
    sheet = Composicion(name="Doors")
    sheet.frames.append(frame)
    scene.compositions.append(sheet)
    task = sheet_frames.prepare_drawing(SimpleNamespace(scene=scene, camera=OrbitCamera()), frame)
    cpu = []
    while True:
        start = thread_time()
        done = task.advance()
        cpu.append((thread_time() - start) * 1000)
        if done:
            break
    d = task.draw()
    one = len(symbols(drawing(model(window=False))))
    assert len(symbols(d)) == N * one
    print(f"{N} doors: {len(cpu)} slices, max {max(cpu):.3f} ms CPU")
    # The slice target is 2.8 ms; other windows and suite workers can
    # deschedule this thread.
    assert max(cpu) <= 4
