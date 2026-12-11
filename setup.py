"""Build Mist. With ``MIST_MYPYC=1`` the package is compiled with mypyc
(``uv run uvs build``); otherwise it is plain Python, as in development."""

import os
from pathlib import Path

from setuptools import setup

INTERPRETED = {
    "src/mist/__main__.py",
    "src/mist/codegen/emulate.py",
    "src/mist/world.py",
}
"""Modules left as Python: ``python -m mist`` needs ``__main__``'s code
object, and tests and research scripts subclass ``Emulator`` and ``World``,
which a compiled class can't allow."""

ext_modules = []
if os.environ.get("MIST_MYPYC") == "1":
    from mypyc.build import mypycify

    paths = sorted(
        p.as_posix()
        for p in Path("src/mist").rglob("*.py")
        if p.as_posix() not in INTERPRETED
    )
    ext_modules = mypycify(
        ["--strict", "--allow-redefinition", "--python-version", "3.14", *paths],
        opt_level="3",
    )

setup(ext_modules=ext_modules)
