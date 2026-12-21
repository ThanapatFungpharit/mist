"""Build Mist. A wheel or an install is compiled with mypyc and gives the
command ``mist``; ``MIST_MYPYC=0`` leaves it plain Python, where there is no C
compiler. An editable install, the one ``uv run`` makes in the repository, is
always plain Python and gives ``mist-dev``: each environment has the command
that says which code it runs."""

import importlib.util
import os
import sys
from pathlib import Path

from setuptools import setup
from setuptools.command.build_py import build_py

INTERPRETED = {
    "src/mist/__main__.py",
    "src/mist/codegen/emulate.py",
    "src/mist/lsp/server.py",
    "src/mist/world.py",
}
"""Modules left as Python: ``python -m mist`` needs ``__main__``'s code
object, the language server subclasses pygls's, which the build doesn't have,
and tests and research scripts subclass ``Emulator`` and ``World``,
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


def _stamp() -> str:
    """The checksum of the source (mist.update), without importing Mist."""
    spec = importlib.util.spec_from_file_location("update", "src/mist/update.py")
    assert spec is not None and spec.loader is not None
    update = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(update)
    text = update.stamp(Path.cwd(), compiled=bool(ext_modules))
    assert isinstance(text, str)
    return text


STAMP = "" if EDITABLE else _stamp()
"""Taken before the files are copied: a later change makes it outdated."""


class BuildPy(build_py):
    """Puts the checksum in the package, for `mist` to see it is outdated."""

    def run(self) -> None:
        super().run()
        if STAMP:
            (Path(self.build_lib) / "mist" / "build.json").write_text(STAMP)


setup(
    cmdclass={"build_py": BuildPy},
    ext_modules=ext_modules,
    entry_points={
        "console_scripts": ["mist-dev = mist:main" if EDITABLE else "mist = mist:main"]
    },
)
