"""Build Mist. A wheel or an install is compiled with mypyc and gives the
command ``mist``; ``MIST_MYPYC=0`` leaves it plain Python, where there is no C
compiler. An editable install, the one ``uv run`` makes in the repository, is
always plain Python and gives ``mist-dev``: each environment has the command
that says which code it runs."""

import os
import sys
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

EDITABLE = "editable_wheel" in sys.argv or "develop" in sys.argv

ext_modules = []
if not EDITABLE and "bdist_wheel" in sys.argv and os.environ.get("MIST_MYPYC") != "0":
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

setup(
    ext_modules=ext_modules,
    entry_points={
        "console_scripts": ["mist-dev = mist:main" if EDITABLE else "mist = mist:main"]
    },
)
