"""Imported steel profile packs in Library › Profiles: one item per series
grouped by the pack's shape families, provisional status and source on the
types, the sweep chip naming item and type."""
from tests import addon_cases
from tests.shell_isolation import restore_shell_patches  # noqa: F401
from built_render import wgpu_library as L
from tests.test_library_destinations import Renderer, win  # noqa: F401


def test_pack_sizes_list_under_family_names_with_their_status_and_source(win, tmp_path):
    addon_cases.install(win, "steel-profiles-en", tmp_path)
    items = [i for i in L.ProfilesProvider().items(L.Ctx(win, win.view)) if i.get("type_item") and i["source"] == "mine"]
    assert {row["category"] for row in items} == {"Steel profiles · EN"}
    groups = {row["group"] for row in items}
    assert {"I and H", "Channels", "Angles", "Hollow"} <= groups
    ipn = next(row for row in items if row["name"] == "IPN")
    details = {k: v for k, v, _ in ipn["defaults"]}
    assert details["Pack"] == "Steel profiles · EN" and "EN 10365" in details["About"]
    t300 = next(r for r in ipn["types"]["rows"] if r["values"]["size"] == "300")
    assert t300["provisional"] and t300["source"]
    assert t300["values"]["mass"] > 0 and t300["values"]["A"] > 0
    slope = next(c for c in ipn["types"]["columns"] if c["key"] == "slope")
    assert slope["unit"] == "%" and t300["values"]["slope"] == 14

    # Using a type arms Sweep with it: the chip names item and type once.
    win._activate_tool("sweep")
    machine = win._tools["sweep"]._machine
    assert machine.set("type", {"item": dict(ipn["type_item"], types=ipn["types"]), "id": t300["id"]})
    chip = win._tools["sweep"]._state("chip")
    assert chip.startswith("IPN 300 · ") and chip.count("IPN 300") == 1, chip
