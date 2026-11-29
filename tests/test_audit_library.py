# SPDX-License-Identifier: GPL-3.0-or-later
"""Library generality audit (docs/audit/library.md): one Profiles kind for
every 2D drawing (sections folded in, saved ones migrated), a preset's node
found by its name, data instead of names for families, groups and swatches."""
import copy
import json
from types import SimpleNamespace

from built_core import structure
from built_core.history import History
from built_core.scene import Scene


# ---- L4: a preset's node is found by key, then by name -------------------------------------

def test_a_preset_files_under_the_models_node_of_that_name_whatever_its_key():
    from core import bim_registry
    from tests.test_slab_footing_presets import slab
    scene = Scene()
    history = History(scene)
    registry = copy.deepcopy(bim_registry.get(scene))
    # A node the user made (or a template's): its key is not its name.
    registry.setdefault("structure", {})["nodes"] = {
        "n7": {"name": " slabs ", "parent": None, "order": 0, "recipe": {"class": "IfcSlab"}}}
    scene.plugin_data["bim_registry"] = registry
    g = slab(history)
    nodes = scene.plugin_data["bim_registry"]["structure"]["nodes"]
    assert structure.node_of(g) == "n7"
    assert list(nodes) == ["n7"], "no second Slabs node"


def test_a_preset_node_is_still_made_when_none_has_its_name():
    from tests.test_slab_footing_presets import slab
    scene = Scene()
    history = History(scene)
    g = slab(history)
    nodes = scene.plugin_data["bim_registry"]["structure"]["nodes"]
    assert structure.node_of(g) == "Slabs" and nodes["Slabs"]["name"] == "Slabs"
