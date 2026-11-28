# SPDX-License-Identifier: GPL-3.0-or-later
"""Loading a linked file while another thread is still importing a module
the loader uses.

The native code took modules from sys.modules directly. A module is there
from the moment its import starts, before its body has run: the document
thread, loading a linked file, then read "partially initialized module
'core.bim_registry' has no attribute 'get'" while the window was importing
that module. The link failed to load ("Some linked documents could not be
loaded"), and in test_native_input_ownership the component under the first
double click was not there, about once in ten runs under load."""
import importlib.abc
import importlib.util
import sys
import threading
import time

import pytest

from built_core import link_load_source
from built_core.history import History
from built_core.scene import Scene
from formats import igz
from tests.test_hide_objects import _group

NAME = "core.bim_registry"


class SlowLoader(importlib.abc.Loader):
    """The real module, its body started only after `started` is set."""

    def __init__(self, spec, started):
        self.real, self.started = spec, started

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        self.started.set()
        time.sleep(0.6)  # the body runs late; the module is in sys.modules meanwhile
        self.real.loader.exec_module(module)


class SlowFinder(importlib.abc.MetaPathFinder):
    def __init__(self, started):
        self.started = started

    def find_spec(self, name, path, target=None):
        if name != NAME:
            return None
        sys.meta_path.remove(self)
        try:
            real = importlib.util.find_spec(name)
        finally:
            sys.meta_path.insert(0, self)
        return importlib.util.spec_from_loader(name, SlowLoader(real, self.started), origin=real.origin)


@pytest.fixture
def slow_registry_import():
    saved = sys.modules.pop(NAME, None)
    started = threading.Event()
    finder = SlowFinder(started)
    sys.meta_path.insert(0, finder)
    try:
        yield started
    finally:
        sys.meta_path.remove(finder)
        if saved is not None:
            sys.modules[NAME] = saved
        import core
        core.bim_registry = sys.modules[NAME]


def test_a_link_loads_while_another_thread_imports_what_it_needs(tmp_path, slow_registry_import):
    source = tmp_path / "parts.built"
    scene = Scene()
    History(scene)
    scene.groups.append(_group("Stringer"))
    igz.save_scene(scene, source)
    importer = threading.Thread(target=lambda: __import__(NAME))
    importer.start()
    assert slow_registry_import.wait(5)
    try:
        # The module is in sys.modules, its body not run yet.
        assert not hasattr(sys.modules[NAME], "get")
        definition = link_load_source(str(source))
    finally:
        importer.join(5)
    assert definition is not None
