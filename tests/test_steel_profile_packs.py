"""The provisional steel profile packs: sources, generator and validation.

Every size in addons/steel-profiles-*/ is drawn with Built's parametric
families; its computed area and mass must match the listed values within
1 % (2 % for sloped flanges), every size cites a recorded source and is
provisional, and the committed rows are what the generator writes: one
Library item per series with its sizes as types, each type's driven values
giving exactly the drawn params.
"""
import csv
import json
from pathlib import Path

import pytest

from scripts import build_steel_profiles as gen
from tests.addon_cases import rows

ROOT = Path(__file__).resolve().parents[1]
PACKS = gen.folders()


def test_every_steel_pack_has_sources_and_provisional_sizes():
    assert {f.name for f in PACKS} >= {"steel-profiles-en", "steel-profiles-aisc"}
    for folder in PACKS:
        src = json.loads((folder / "source/sources.json").read_text(encoding="utf-8"))
        assert src["status"] == "provisional"
        for so in src["sources"].values():
            assert so["url"].startswith("https://") and so["accessed"] and so["title"]
        for fam in src["families"]:
            with open(folder / "source" / fam["file"], newline="", encoding="utf-8") as f:
                sizes = list(csv.DictReader(f))
            assert sizes, fam["file"]
            assert list(sizes[0]) == ["designation", "h", "b", "tw", "tf", "r1", "r2", "slope", "mass", "area", "status", "source"]
            for s in sizes:
                assert s["status"] == "provisional"
                assert all(sid in src["sources"] for sid in gen.source_ids(s["source"])), s


@pytest.mark.parametrize("folder", PACKS, ids=lambda f: f.name)
def test_computed_area_and_mass_match_the_listed_values(folder):
    src, kept, refused, stats = gen.evaluate(folder)
    assert kept
    for e in kept:
        p = e["props"]
        tol = gen.TOLERANCE_SLOPED if e["family"].get("sloped") else gen.TOLERANCE
        s = e["size"]
        mass = p["area"] * 1e-6 * gen.DENSITY
        if e["family"].get("mass") != "nominal":
            assert abs(mass / s["mass"] - 1) <= tol, e["key"]
        if not (e["family"]["shape"] in ("rhs", "chs") and s["tf"] != s["tw"]):
            assert abs(p["area"] / 100 / s["area"] - 1) <= tol, e["key"]
    # Every size that stays out is listed with its reason.
    report = (folder / "source/report.md").read_text(encoding="utf-8")
    for e in refused:
        assert e["why"] and f"| {e['size']['designation']} |" in report


# Items (one per series as the standard names it) and types per pack.
EXPECTED = {"steel-profiles-en": (29, 1554), "steel-profiles-aisc": (14, 1537), "steel-profiles-as-nzs": (7, 121),
            "steel-profiles-br": (2, 79), "steel-profiles-is": (12, 200)}


def _items(folder):
    manifest = json.loads((folder / "pack.json").read_text(encoding="utf-8"))
    rows_ = [json.loads((folder / n).read_text(encoding="utf-8")) for n in manifest["rows"]]
    assert not [r["name"] for r in rows_ if r.get("profile_size")]
    return [r for r in rows_ if r.get("profile_item")], [r for r in rows_ if not r.get("profile_item")]


def _type(items, item_name, name):
    item = next(i for i in items if i["name"] == item_name)
    return item, next(r for r in item["types"]["rows"] if gen.type_name(item["types"], item_name, r) == name)


def test_committed_rows_are_what_the_generator_writes():
    for folder in PACKS:
        differs, kept, refused = gen.generate(folder, check=True)
        assert not differs, f"{folder.name}: run scripts/build_steel_profiles.py ({differs[:5]})"
        items, _ = _items(folder)
        prefix = json.loads((folder / "source/sources.json").read_text(encoding="utf-8"))["prefix"]
        assert sum(len(i["types"]["rows"]) for i in items) == len(kept)
        for item in items:
            prov = item["provenance"]
            assert prov["status"] == "provisional" and prov["group"] in ("I and H", "Channels", "Angles", "Tees", "Hollow", "Pipe")
            assert prov["series"] == item["name"] and all(u.startswith("https://") for u in prov["sources"].values())
            assert item["uid"] == gen.item_uid(prefix, item["name"]) and item["depends"] == []
            for r in item["types"]["rows"]:
                assert r["provisional"] and r["id"].startswith(prefix + "/")
                assert all(sid in prov["sources"] for sid in gen.source_ids(r["source"]))


@pytest.mark.parametrize("folder", PACKS, ids=lambda f: f.name)
def test_one_item_per_series(folder):
    items, _ = _items(folder)
    got = (len(items), sum(len(i["types"]["rows"]) for i in items))
    assert got == EXPECTED[folder.name]
    assert len({i["name"] for i in items}) == len(items) and len({i["uid"] for i in items}) == len(items)
    if folder.name == "steel-profiles-en":
        assert [i["name"] for i in items][:12] == ["IPE", "IPE A", "IPE AA", "IPE O", "IPE V",
                                                    "HEA", "HEAA", "HEB", "HEM", "HEC", "HE heavy", "HL / HLZ"]


@pytest.mark.parametrize("folder", PACKS, ids=lambda f: f.name)
def test_every_type_reproduces_the_drawn_params(folder):
    # Type id = the per-size row's library key; its driven values give exactly
    # the params the generator draws and checks.
    src, kept, refused, stats = gen.evaluate(folder)
    drawn = {e["key"]: e["params"] for e in kept}
    items, _ = _items(folder)
    ids = [r["id"] for i in items for r in i["types"]["rows"]]
    assert len(ids) == len(set(ids)) and set(ids) == set(drawn)
    for item in items:
        table = item["types"]
        for r in table["rows"]:
            assert gen.driven(table, r) == drawn[r["id"]], r["id"]
        assert [gen.key_label(table, r) for r in table["rows"]] == \
            sorted((gen.key_label(table, r) for r in table["rows"]), key=gen.natural_key)
        default = table["rows"][len(table["rows"]) // 2]
        profile = item["values"]["profile"]
        assert profile["library"] == default["id"] and profile["params"] == drawn[default["id"]]
        assert profile["type"] == gen.type_ref(item, default) and profile["catalogue"]["name"] == profile["type"]["name"]
        listed = {c["key"] for c in table["columns"]}
        assert all(set(r["values"]) <= listed for r in table["rows"])
        assert {"A", "mass"} <= listed and not [c for c in table["columns"] if c["key"] in ("A", "mass") and not c.get("computed")]


def test_type_names_and_aliases():
    en, _ = _items(ROOT / "addons/steel-profiles-en")
    item, hea = _type(en, "HEA", "HEA 200")
    assert hea["id"] == "en/he200a" and {"HE 200 A", "HEA200", "HE200A", "IPBl 200"} <= set(hea["aliases"])
    assert "IPB 300" in _type(en, "HEB", "HEB 300")[1]["aliases"]
    assert "IPBv 300" in _type(en, "HEM", "HEM 300")[1]["aliases"]
    assert _type(en, "HE heavy", "HE 1000 × 584")[1]["id"] == "en/he1000x584"
    assert _type(en, "IPE", "IPE 240")[1]["id"] == "en/ipe240"
    assert _type(en, "L equal", "L 50 × 50 × 5")[1]["id"] == "en/l50x5"
    assert _type(en, "CHS cold-formed", "CHS 114.3 × 5 (cold-formed)")[1]["id"] == "en/chs114.3x5"
    for key in ("en/rhs100x5", "en/rhs100x4", "en/shs80x4", "en/upe200"):
        assert any(r["id"] == key for i in en for r in i["types"]["rows"])
    aisc, _ = _items(ROOT / "addons/steel-profiles-aisc")
    item, w = _type(aisc, "W", "W8 × 18")
    assert w["id"] == "aisc/w8x18" and "W8X18" in w["aliases"] and w["values"]["depth"] == "W8" and w["values"]["weight"] == 18
    assert item["types"]["label"] == "Depth × Weight" and [c["key"] for c in gen.picks(item["types"])] == ["depth", "weight"]
    # Pipe 2 STD stays out of the pack (report.md: its listed area uses a design wall).
    item, pipe = _type(aisc, "Pipe", "Pipe 3 · STD")
    assert "DN80 Sch 40" in pipe["aliases"] and "Pipe3STD" in pipe["aliases"]
    assert "DN50 Sch 80" in _type(aisc, "Pipe", "Pipe 2 · XS")[1]["aliases"]
    assert not [a for a in _type(aisc, "Pipe", "Pipe 2 · XXS")[1].get("aliases", []) if a.startswith("DN")]
    assert item["types"]["label"] == "NPS × Sch" and item["provenance"]["group"] == "Pipe"
    assert _type(aisc, "HSS rectangular", "HSS2 × 1 × 1/8")
    asnzs, _ = _items(ROOT / "addons/steel-profiles-as-nzs")
    assert _type(asnzs, "UB", "610 UB 125") and _type(asnzs, "EA", "200 × 200 × 26 EA")
    assert _type(asnzs, "UB", "150 UB 14.0")[1]["id"] == "as-nzs/150ub14.0"
    assert _type(is_ := _items(ROOT / "addons/steel-profiles-is")[0], "ISLB", "ISLB 100 (P)")[1]["aliases"][0] == "ISLB(P) 100"
    assert "MB 300" in _type(is_, "ISMB", "ISMB 300")[1]["aliases"]


def test_member_presets_keep_their_size_as_a_type():
    for name, key, item_name, type_name in (("steel-profiles-en", "en/he200a", "HEA", "HEA 200"),
                                            ("steel-profiles-aisc", "aisc/w8x18", "W", "W8 × 18")):
        items, others = _items(ROOT / "addons" / name)
        index = {r["id"]: (i, r) for i in items for r in i["types"]["rows"]}
        assert others
        for preset in others:
            profile = preset["values"]["profile"]
            item, row = index[profile["library"]]
            assert profile["type"] == gen.type_ref(item, row)
            # The preset's own params are kept as written; the hand-written AISC
            # beam draws W8 × 18 without its root radius (it reads as Custom).
            listed = gen.driven(item["types"], row)
            edits = sorted(k for k, v in profile["params"].items() if abs(listed[k] - v) > 1e-9)
            assert edits == (["radius"] if name == "steel-profiles-aisc" else []), (preset["name"], edits)
            assert [d["key"] for d in preset["depends"] if d["kind"] == "profile"] == [profile["library"]]
        column = next(p for p in others if p["values"]["profile"]["library"] == key)["values"]["profile"]["type"]
        assert (column["item_name"], column["name"]) == (item_name, type_name)


def test_packs_import_and_every_size_draws():
    from built_core import command_protocol
    for folder in PACKS:
        imported = rows(folder.name)
        assert not [r for r in imported if r.get("needs")]
        for r in imported:
            if r.get("profile_item"):
                for t in r["types"]["rows"]:
                    command_protocol.profile_properties(gen.profile_of(r, t), 64)


def test_sloped_flanges_and_toe_radii_change_the_drawing():
    from built_core import command_protocol
    ipn200 = {"height": 200, "width": 90, "web": 7.5, "flange": 11.3, "radius": 7.5}
    plain = command_protocol.profile_properties({"family": "i", "params": ipn200})
    sloped = command_protocol.profile_properties({"family": "i", "params": dict(ipn200, toe=4.5, slope=14, flange_at=22.5)})
    # EN 10365 lists IPN 200 at 33.4 cm²; the parallel-flange drawing without toes is 2 % heavier.
    assert abs(sloped["area"] / 3340 - 1) < 0.005
    assert plain["area"] > sloped["area"] * 1.015
    angle = {"height": 100, "width": 100, "web": 6, "radius": 12}
    # A toe radius equal to the leg thickness uses the whole leg end.
    full = command_protocol.profile_properties({"family": "angle", "params": dict(angle, toe=6)})
    assert full["area"] < command_protocol.profile_properties({"family": "angle", "params": angle})["area"]


@pytest.mark.parametrize("folder", PACKS, ids=lambda f: f.name)
def test_every_size_sweeps_into_a_member(folder):
    # At the default 24 facets per turn: no two profile points may weld into
    # one model vertex (fillets that end a hair before an edge's end).
    from built_core.history import History
    from built_core.protocol import queries
    from built_core.scene import Scene
    from tests.test_live_recipes import apply

    sizes = [gen.profile_of(r, t) for r in rows(folder.name) if r.get("profile_item") for t in r["types"]["rows"]]
    scene = Scene()
    apply(History(scene), "create_sweeps", sweeps=[
        dict(profile=p, path=dict(points=[[i, 0, 0], [i, 0, 1]])) for i, p in enumerate(sizes)])
    states = [row["state"] for row in queries.live_rows(scene)]
    assert [(p["catalogue"]["name"], s) for p, s in zip(sizes, states) if s != "ok"] == []
