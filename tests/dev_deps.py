# SPDX-License-Identifier: GPL-3.0-or-later
"""Development-only dependencies (requirements-dev.txt).

A test that reads an exported IFC with a real consumer needs ifcopenshell
(and ifctester for IDS). They are not runtime dependencies, so a fresh venv
from requirements.txt alone lacks them: such a test skips and says how to
install them, instead of failing on the import."""
import pytest

INSTALL = ".venv/bin/python -m pip install -r requirements-dev.txt"


def need(module):
    """The module, or skip the test: `module` is a dev dependency."""
    return pytest.importorskip(module, reason=f"{module} is a development dependency; install it with {INSTALL}")
