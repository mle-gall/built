# SPDX-License-Identifier: GPL-3.0-or-later
"""Council batch 4 in a native window, with real pointer input in a
lived-in profile: a Sweep started on a column's face is anchored to it
(FL2); a double-click on a Repeat enters it and a copy then shows its own
position (FL5). Only reading the model back uses protocol verbs."""
import inspect
import json
import os
from pathlib import Path

import pytest

from scripts.isolated_launch import run

ROOT = Path(__file__).resolve().parents[1]
pytestmark = [pytest.mark.window,
              pytest.mark.skipif(os.getenv("BUILT_WINDOW_TESTS") != "1", reason="requires native window")]


def probe(app):
    import json
    from pathlib import Path
    from built_core import Vec3, command_protocol as live, units
    from built_core.settings import settings

    folder = Path(__file__).parent
    config = json.loads((folder / "points.json").read_text())

    def setup():
        units.apply_units(app.scene, units.with_profile({}, "millimetric"))
        units.bind_scene(app.scene)
        settings().setValue("home/recent_files", json.dumps([{"path": p, "pinned": i < 2} for i, p in enumerate(config["recents"])]))

    def view():
        camera = app.viewport.camera
        v = config["view"]
        camera.set_view(v["kind"])
        camera.perspective = v.get("perspective", False)
        if "yaw" in v:
            camera.yaw, camera.pitch = v["yaw"], v["pitch"]
        lo, hi = config["bounds"]
        camera.fit_to(Vec3(*lo), Vec3(*hi))

    def pixels():
        v = app.window._host.view
        offset = getattr(v, "chrome_offset", (0, 0))
        coords = []
        for point in config["points"]:
            xy = v._world_to_pixel(Vec3(*point)) or (-10000, -10000)
            coords.append([round(xy[0] + offset[0]), round(xy[1] + offset[1])])
        (folder / "pixels.json").write_text(json.dumps(coords))

    def dump():
        edit = app.scene.edit_group
        out = dict(rows=live.live_rows(app.scene), selection=[getattr(s, "uid", None) for s in app.scene.selection],
                   edit=getattr(edit, "uid", None))
        with (folder / "dump.jsonl").open("a") as stream:
            print(json.dumps(out, default=str), file=stream)

    for name, action in [("Setup", setup), ("View", view), ("Pixels", pixels), ("Dump", dump)]:
        app.add_menu_action(name, action)


SETUP, VIEW, PIXELS, DUMP = (f"menu extension:probe:{i}" for i in range(4))


class Session:
    """A private, lived-in profile (a dozen recents, three gone) with the
    probe; the first launch learns where `points` are on screen."""

    def __init__(self, folder, model, points, bounds, view):
        self.folder, self.model = folder, model
        self.plugins = folder / "profile/data/built/plugins"
        self.plugins.mkdir(parents=True)
        (self.plugins / "probe.py").write_text(inspect.getsource(probe).replace("def probe(", "def setup("))
        studies = folder / "studies"
        studies.mkdir()
        recents = []
        for i in range(12):
            path = studies / f"Study {i + 1} of the long-named warehouse extension.built"
            if i % 4 != 3:
                path.write_bytes(b"")
            recents.append(str(path))
        (self.plugins / "points.json").write_text(json.dumps(dict(points=points, bounds=bounds, recents=recents, view=view)))
        self.launch([SETUP, "wait 200", VIEW, "wait 300", PIXELS])
        self.px = [" ".join(map(str, p)) for p in json.loads((self.plugins / "pixels.json").read_text())]

    def launch(self, steps):
        binary = os.getenv("BUILT_BINARY", ROOT / "rust/built_app/target/release/built")
        script = self.folder / "steps.txt"
        script.write_text("\n".join(["wait 600", *steps, "quit", ""]))
        result = run([binary, "--new-instance", "--root", ROOT, "--venv", ROOT / ".venv", "--size", "1280x800",
                      "--script", script, "--shots", self.folder, self.model],
                     settings=self.folder / "profile", text=True, capture_output=True, timeout=180)
        assert result.returncode == 0 and "Traceback" not in result.stderr, result.stderr[-3000:]

    def work(self, steps):
        self.launch([SETUP, "wait 200", VIEW, "wait 300", *steps])
        return [json.loads(line) for line in (self.plugins / "dump.jsonl").read_text().splitlines()]


def column(tmp_path, repeat=False):
    from built_core.history import History
    from built_core.scene import Scene
    from formats import igz
    from tests import addon_cases
    from tests.test_live_recipes import apply
    from tests.test_sketch_rows import member
    scene = Scene()
    h = History(scene)
    apply(h, "create_sweeps", sweeps=[member(addon_cases.profile("en/he200a"), [[0, 0, 0], [0, 0, 3]])])
    if repeat:
        apply(h, "live_set", row=dict(kind="repeat", v=1, uid="00000000000000b1", source=scene.groups[0].uid,
                                      run={"points": [[0, 0, 0], [3, 0, 0]]}, rule={"count": 3, "step": 1000}))
    path = tmp_path / "column.built"
    igz.save_scene(scene, path)
    return path, scene.groups[0].uid


@pytest.mark.parametrize("case", ["web", "flange"])
def test_a_sweep_started_on_a_columns_face_is_anchored_to_it(tmp_path, case):
    """FL2: the web seen square in a side view, the flange off its centre in
    a perspective view; the new member's first end is `to` that face."""
    model, uid = column(tmp_path)
    if case == "web":
        points, view = [[-0.0036, -0.04, 2.2], [-0.0036, 0.03, 1.6]], {"kind": "left"}
        bounds = [[-0.5, -0.5, 1.2], [0.5, 0.5, 2.8]]
        second = ["key right", "wait 200", "type 1500", "key enter"]
    else:
        points, view = [[0.06, -0.095, 1.2], [0.06, -1.5, 1.2]], {"kind": "iso", "perspective": True, "yaw": -0.9, "pitch": 0.35}
        bounds = [[-1.5, -2.5, 0], [1, 0.5, 3]]
        second = []
    s = Session(tmp_path / "s", model, points, bounds, view)
    a, b = s.px
    dumps = s.work(["tool sweep", "wait 300", f"move {a}", "wait 300", f"click {a}", "wait 200", f"move {b}", "wait 300",
                    *(second or [f"click {b}"]), "wait 400", "key escape", "wait 200", DUMP, "capture placed"])
    member = [r for r in dumps[-1]["rows"] if r["kind"] == "sweep" and r["owner"] != uid]
    assert len(member) == 1, dumps[-1]["rows"]
    end = member[0]["path"]["ends"][0]
    assert end["to"]["path"] == [uid] and end["to"]["id"].startswith("f:"), member[0]["path"]


def test_a_double_click_enters_a_repeat_and_a_copy_shows_its_own_position(tmp_path):
    """FL5: from outside, a double-click on a copy enters the Repeat like
    any group; a click then selects that copy, whose record is its own."""
    from tests.test_repeat_refs import derived
    model, uid = column(tmp_path, repeat=True)
    copy2 = derived("built:repeat:v1:00000000000000b1:2")
    s = Session(tmp_path / "s", model, [[2.0, -0.095, 1.5]], [[-0.5, -1, 0], [3.5, 1, 3]], {"kind": "front"})
    p, = s.px
    dumps = s.work([f"move {p}", "wait 200", f"double {p}", "wait 400", DUMP, f"click {p}", "wait 400", DUMP, "capture copy"])
    entered, picked = dumps
    assert entered["edit"] is not None and entered["edit"] != uid
    assert picked["selection"] == [copy2], picked
