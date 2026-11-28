"""Portable add-on fixtures shared by the recording scenes and protocol tests."""
from copy import deepcopy
from functools import lru_cache
from pathlib import Path
from tempfile import TemporaryDirectory

from scripts.build_addons import build

ADDONS = Path(__file__).resolve().parents[1] / "addons"


@lru_cache
def _rows(pack):
    from built_core import command_protocol
    with TemporaryDirectory() as folder:
        path = build(ADDONS / pack, Path(folder))
        return command_protocol.pack_read(str(path))["rows"]


def rows(pack):
    return deepcopy(_rows(pack))


def profile(key):
    region = key.partition("/")[0]
    pack = {"basic/timber": "timber-joints", "basic/stud": "timber-joints",
            "basic/duct": "mep-penetrations"}.get(key)
    if region in ("en", "aisc"):
        pack = "steel-profiles-" + region
    if pack:
        for row in _rows(pack):
            if row.get("profile_size") and row["values"]["profile"]["library"] == key:
                return deepcopy(row["values"]["profile"])
            if row.get("profile_item"):
                found = next((t for t in row["types"]["rows"] if t["id"] == key), None)
                if found:
                    return _with_series(row, found)
        raise KeyError(key)
    return {"library": key}


def _with_series(item, row):
    """A steel type as a member's profile, with the catalogue steps (two
    smaller and two larger sizes of the series by height) junction rules
    count, as the per-size rows carried them."""
    from scripts.build_steel_profiles import profile_of
    out = profile_of(item, row)
    height = lambda t: t["values"].get("h", t["values"].get("D"))
    order = sorted(item["types"]["rows"], key=lambda t: (height(t), t["values"].get("b") or 0, t["values"].get("mass") or 0))
    i = next(n for n, t in enumerate(order) if t["id"] == row["id"])
    out["catalogue"]["series"] = [[t["id"], float(height(t))] for t in order[max(0, i - 2):i + 3]]
    return out


def install(win, pack, folder):
    from built_render import wgpu_library
    path = build(ADDONS / pack, folder)
    result = wgpu_library.import_pack(win, str(path), "mine")
    assert result["needs"] == 0
    return result
