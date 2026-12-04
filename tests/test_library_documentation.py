# SPDX-License-Identifier: GPL-3.0-or-later
"""Schedules and Set recipes as Library kinds, and packs that carry them as
items (docs/documentation.md §1.8, slice L1): a pack with schedule and
recipe items builds, verifies (a bad hash refuses all) and installs all or
none, into a folder destination or into the model."""
import json
import os
import shutil
from pathlib import Path

import pytest

from built_core import command_protocol as live
from built_render import wgpu_library as L
from scripts import build_addons
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from tests.test_library_destinations import act, frame, tiles, win  # noqa: F401

SCHEDULE = {"format": "built.schedule", "v": 1, "name": "Member list", "lists": "class == 'IfcBeam'", "rows": "copy",
            "columns": [{"key": "mark", "title": "Mark", "field": "copy.name", "sort": "asc", "total": "count"},
                        {"key": "type", "title": "Type", "field": "type.name"}]}
RECIPE = {"format": "built.set_recipe", "v": 1, "name": "Permit set", "paper": "A3", "landscape": True,
          "rules": [{"key": "plans", "name": "Plans", "for_each": {"kind": "storey"}, "number": "A-1{nn}"}]}


def item(kind, id, name, data):
    return {"format": "built.library", "v": 1, "kind": kind, "id": id, "rev": 1, "name": name, "data": data}


def pack_folder(tmp_path, rows=True):
    """A pack source folder: one timber row (optional) and two items."""
    folder = tmp_path / "doc-pack"
    (folder / "rows").mkdir(parents=True)
    manifest = {"format": "built.presets", "v": 2, "rows": [],
                "pack": {"id": "fe" * 16, "name": "Documentation test", "version": "1.0.0", "licence": "CC0-1.0",
                         "description": "Items beside rows", "units": {"length": "mm", "angle": "deg"},
                         "requires": {"built": ">= 1.0", "features": []}, "files": {}}}
    if rows:
        source = build_addons.ADDONS / "timber-joints"
        row = json.loads((source / "pack.json").read_text())["rows"][0]
        shutil.copy(source / row, folder / row)
        manifest["rows"] = [row]
        manifest["pack"]["requires"]["features"] = ["junction.v1"]
    for kind, id, name, data in (("schedules", "member-list", "Member list", SCHEDULE),
                                 ("recipes", "permit-set", "Permit set", RECIPE)):
        path = folder / "items" / kind / f"{id}.json"
        path.parent.mkdir(parents=True)
        path.write_text(json.dumps(item(kind, id, name, data), indent=2) + "\n")
    (folder / "pack.json").write_text(json.dumps(manifest, indent=2) + "\n")
    build_addons.rehash(folder)
    return folder


def mine():
    return Path(os.environ["BUILT_SETTINGS_DIR"]) / "data/Built/Library"


def test_a_pack_with_schedule_and_recipe_items_builds_and_verifies(tmp_path):
    folder = pack_folder(tmp_path)
    manifest = json.loads((folder / "pack.json").read_text())
    assert manifest["items"] == [{"kind": "recipes", "file": "items/recipes/permit-set.json"},
                                 {"kind": "schedules", "file": "items/schedules/member-list.json"}]
    assert "items.v1" in manifest["pack"]["requires"]["features"]
    assert set(manifest["pack"]["files"]) == {*manifest["rows"], *(i["file"] for i in manifest["items"])}
    assert build_addons.rehash(folder) == []
    built = build_addons.build(folder, tmp_path / "dist")
    plan = live.pack_read(str(built))
    assert [(i["kind"], i["name"]) for i in plan["items"]] == [("recipes", "Permit set"), ("schedules", "Member list")]
    assert plan["items"][1]["source"]["path"] == "items/schedules/member-list.json"
    assert len(plan["rows"]) == 1
    # An item edited after the pack was written: the whole pack is refused.
    path = folder / "items/schedules/member-list.json"
    path.write_text(path.read_text().replace("IfcBeam", "IfcColumn"))
    with pytest.raises(ValueError, match="--rehash"):
        build_addons.build(folder, tmp_path / "again")
    tampered = tmp_path / "tampered"
    shutil.copytree(folder, tampered)
    with pytest.raises(ValueError, match="hash"):
        live.pack_read(str(tampered))


def test_items_install_with_the_rows_all_or_none(win, tmp_path):
    built = build_addons.build(pack_folder(tmp_path), tmp_path / "dist")
    scene = win.viewport.scene
    # A destination that fails half way (recipes cannot be written): the
    # rows and the schedule written before it are taken back.
    blocked = mine() / "recipes"
    blocked.mkdir(parents=True, exist_ok=True)
    blocked.chmod(0o500)
    try:
        with pytest.raises(Exception):
            L.import_pack(win, str(built), "mine")
    finally:
        blocked.chmod(0o700)
    assert not [i for k in ("schedules", "recipes", "presets") for i in L.library_items(k, scene) if i["source"] == "mine"]
    report = L.import_pack(win, str(built), "mine")
    assert report == {"ok": 3, "needs": 0, "skipped": 0, "items": 2, "destination": "My library"}
    schedules = [i for i in L.library_items("schedules", scene) if i["source"] == "mine"]
    assert [(i["name"], i["category"]) for i in schedules] == [("Member list", "Documentation test")]
    assert [i["name"] for i in L.library_items("recipes", scene) if i["source"] == "mine"] == ["Permit set"]
    # Listed under its own tab, described in words, kept in the model on Use.
    L.open_library(win, "schedules")
    frame(win)
    act(win, "side", "s:mine")
    sheet = frame(win)
    shown = {t["label"]: t for t in tiles(sheet)}
    assert set(shown) == {"Member list"}
    act(win, "focus", shown["Member list"]["id"])
    rows = {r[0]: r[1] for b in frame(win)["detail"]["blocks"] if b["kind"] == "kv" for r in b["rows"]}
    assert rows["Lists"] == "class == 'IfcBeam'" and rows["Columns"] == "Mark, Type"
    act(win, "menu", shown["Member list"]["id"], "apply")
    kept = [i for i in L.library_items("schedules", scene) if i["source"] == "model"]
    assert [i["name"] for i in kept] == ["Member list"] and "apply" not in kept[0]["verbs"]
    win.viewport.history.undo()
    assert not [i for i in L.library_items("schedules", scene) if i["source"] == "model"]


def test_items_only_pack_into_the_model_is_one_step(win, tmp_path):
    built = build_addons.build(pack_folder(tmp_path, rows=False), tmp_path / "dist")
    scene = win.viewport.scene
    h = win.viewport.history
    before = len(h.undo_stack)
    report = L.import_pack(win, str(built), "model")
    assert report == {"ok": 2, "needs": 0, "skipped": 0, "items": 2, "destination": "This model"}
    assert len(h.undo_stack) == before + 1
    assert {(i["source"], i["name"]) for k in ("schedules", "recipes") for i in L.library_items(k, scene)} == {
        ("model", "Member list"), ("model", "Permit set")}
    h.undo()
    assert not [i for k in ("schedules", "recipes") for i in L.library_items(k, scene)]
