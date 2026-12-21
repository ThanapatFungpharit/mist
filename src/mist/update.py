"""Whether the installed ``mist`` is still the source it was built from.

``setup.py`` puts a checksum of the source in every install. One made from a
directory compares it with that directory on each run. When the code there has
changed, it says so and runs as it is, or first builds itself again where
``MIST_AUTO_BUILD=1`` is set, in the environment or the directory's ``.env``.

The checksum is of the parsed code, so formatting and comments don't change
it. Indentation does where it changes the code, which is why it isn't a
checksum of the text without whitespace. Parsing takes half a second, so a
checksum of the bytes goes first, and the last answer is kept.

``setup.py`` loads this file by itself: it imports nothing from Mist.
"""

import ast
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tomllib
from collections.abc import Iterator
from importlib import metadata
from pathlib import Path
from typing import IO

STAMP = "build.json"
"""Written by ``setup.py`` next to this module; the source tree has none."""

SEEN = "build-seen.json"
"""The last source compared with the stamp, and the last that didn't build."""

SETTING = "MIST_AUTO_BUILD"
REBUILT = "MIST_REBUILT"
"""Set for the run after a build, which never builds again."""


def source_files(root: Path) -> list[Path]:
    """The files an install is made of, in a fixed order."""
    package = root / "src" / "mist"
    files = [p for p in package.rglob("*") if p.suffix in (".py", ".json")]
    return [root / "pyproject.toml", root / "setup.py", *sorted(files)]


def _read(root: Path) -> list[tuple[str, bytes]]:
    return [
        (p.relative_to(root).as_posix(), p.read_bytes()) for p in source_files(root)
    ]


def _meaning(name: str, data: bytes) -> bytes:
    """What ``data`` says, however it is laid out; ``data`` if it is broken."""
    try:
        if name.endswith(".py"):
            return ast.dump(ast.parse(data)).encode("utf-8", "surrogatepass")
        if name.endswith(".json"):
            return json.dumps(json.loads(data)).encode()
        tables = tomllib.loads(data.decode())
        built_from = [tables.get("project"), tables.get("build-system")]
        return json.dumps(built_from, default=str).encode()
    except SyntaxError, ValueError:
        return data


def _digest(parts: Iterator[tuple[str, bytes]]) -> str:
    h = hashlib.sha256()
    for name, data in parts:
        h.update(f"{name}\0{len(data)}\0".encode())
        h.update(data)
    return h.hexdigest()


def bytes_checksum(files: list[tuple[str, bytes]]) -> str:
    return _digest(iter(files))


def code_checksum(files: list[tuple[str, bytes]]) -> str:
    return _digest((name, _meaning(name, data)) for name, data in files)


def stamp(root: Path, *, compiled: bool) -> str:
    """The text of ``STAMP`` for an install built from ``root``."""
    files = _read(root)
    return json.dumps(
        {
            "bytes": bytes_checksum(files),
            "code": code_checksum(files),
            "compiled": compiled,
        }
    )


def _load(path: Path) -> dict[str, object]:
    try:
        found = json.loads(path.read_text())
    except OSError, ValueError:
        return {}
    return found if isinstance(found, dict) else {}


def _save(path: Path, values: dict[str, object]) -> None:
    try:
        path.write_text(json.dumps(values))
    except OSError:
        pass  # only the next run's time is lost


def source_directory() -> Path | None:
    """The directory this install was made from, if it is still there."""
    try:
        text = metadata.distribution("mist").read_text("direct_url.json")
    except metadata.PackageNotFoundError:
        return None
    if text is None:
        return None
    origin = json.loads(text)
    if "dir_info" not in origin:
        return None
    root = Path.from_uri(origin["url"])
    return root if (root / "src" / "mist").is_dir() else None


def auto_build(root: Path) -> bool:
    """Whether ``SETTING`` is on. The environment goes before ``.env``, which
    is read from the source directory only: the folder of the program being
    compiled has no say in what runs."""
    value = os.environ.get(SETTING)
    if value is None:
        value = ""
        try:
            lines = (root / ".env").read_text().splitlines()
        except OSError, ValueError:
            lines = []
        for line in lines:
            name, _, rest = line.strip().removeprefix("export ").partition("=")
            if name.strip() == SETTING:
                value = rest.partition("#")[0].strip().strip("\"'")
    return value.lower() in ("1", "true", "yes", "on")


def _lock(path: Path) -> IO[bytes] | None:
    """The open lock file, or nothing if another ``mist`` holds it. The
    system lets go of it when the process ends, however it ends."""
    file = os.fdopen(os.open(path, os.O_RDWR | os.O_CREAT), "r+b")
    if sys.platform != "win32":
        import fcntl

        try:
            fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            file.close()
            return None
    return file


def _install_script() -> str:
    """The ``uvs`` script that installs what this install has: with the
    language server where pygls is there (LSP.md L1)."""
    return "install-lsps" if importlib.util.find_spec("pygls") else "install"


def _build(root: Path, compiled: bool) -> bool:
    """Install the source as it is now; its output goes to stderr, as stdout
    is for MLOG."""
    env = dict(os.environ)
    if not compiled:
        env["MIST_MYPYC"] = "0"
    try:
        done = subprocess.run(
            ["uv", "run", "uvs", _install_script()],
            check=False,
            cwd=root,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=sys.stderr,
        )
    except OSError as e:
        _say(f"can't run uv: {e}")
        return False
    return done.returncode == 0


def _run_again(argv: list[str]) -> int:
    """Run the command with the new build: this process has the old one."""
    # -P: a folder named `mist` where the user is must not be imported.
    command = [sys.executable, "-P", "-m", "mist", *argv]
    env = {**os.environ, REBUILT: "1"}
    return subprocess.run(command, check=False, env=env).returncode


def _say(message: str) -> None:
    print(f"mist: {message}", file=sys.stderr, flush=True)


def check(argv: list[str]) -> int | None:
    """Compare this install with its source. Gives the exit status if a new
    build ran the command in its place, or ``None`` to go on."""
    here = Path(__file__).parent
    built = _load(here / STAMP)
    if not built:
        return None
    root = source_directory()
    if root is None:
        return None
    try:
        files = _read(root)
    except OSError:
        return None
    raw = bytes_checksum(files)
    if raw == built.get("bytes"):
        return None
    seen = _load(here / SEEN)
    if seen.get("bytes") != raw:
        seen = {**seen, "bytes": raw, "code": code_checksum(files)}
        _save(here / SEEN, seen)
    code = seen["code"]
    if code == built.get("code"):
        return None

    old = f"outdated: the source in {root} has changed. Running the old build"
    how = f"update it with `uv run uvs {_install_script()}` in {root}"
    if os.environ.get(REBUILT):
        _say(f"{old}.")
        return None
    if not auto_build(root):
        _say(f"{old}; {how}, or set {SETTING}=1 in its .env.")
        return None
    if seen.get("failed") == code:
        _say(f"{old}, as this source failed to build before; {how}.")
        return None
    lock = _lock(here / "build.lock")
    if lock is None:
        _say(f"{old}, as another mist is building the new one.")
        return None
    with lock:
        _say(f"the source in {root} has changed; building it (takes minutes).")
        if not _build(root, built.get("compiled") is not False):
            _save(here / SEEN, {**seen, "failed": code})
            _say(f"the build failed. Running the old build; {how}.")
            return None
    return _run_again(argv)
