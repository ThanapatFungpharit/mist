"""The check of an installed ``mist`` against its source (mist.update)."""

import json
from pathlib import Path

import pytest

from mist import update

CODE = "def f(x):\n    if x:\n        x = 'a b'\n    return x\n"


class Install:
    """A source directory, and an install made from it."""

    def __init__(self, tmp: Path) -> None:
        self.root = tmp / "source"
        self.here = tmp / "installed"
        self.module = self.root / "src" / "mist" / "a.py"
        self.module.parent.mkdir(parents=True)
        self.here.mkdir()
        self.module.write_text(CODE)
        (self.root / "setup.py").write_text("")
        (self.root / "pyproject.toml").write_text("[project]\nname = 'mist'\n")
        self.builds: list[bool] = []
        self.works = True
        self.runs: list[list[str]] = []
        self.install()

    def install(self) -> None:
        text = update.stamp(self.root, compiled=True)
        (self.here / update.STAMP).write_text(text)

    def build(self, root: Path, compiled: bool) -> bool:
        assert root == self.root
        self.builds.append(compiled)
        return self.works

    def run_again(self, argv: list[str]) -> int:
        self.runs.append(argv)
        return 7


@pytest.fixture
def install(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Install:
    made = Install(tmp_path)
    monkeypatch.delenv(update.SETTING, raising=False)
    monkeypatch.delenv(update.REBUILT, raising=False)
    monkeypatch.setattr(update, "__file__", str(made.here / "update.py"))
    monkeypatch.setattr(update, "source_directory", lambda: made.root)
    monkeypatch.setattr(update, "_build", made.build)
    monkeypatch.setattr(update, "_run_again", made.run_again)
    return made


type Capture = pytest.CaptureFixture[str]


@pytest.mark.parametrize(
    "code",
    [
        CODE,
        CODE.replace("x = 'a b'", "x  =  'a b'  # why"),
        "\n\n" + CODE.replace("    ", "  "),
    ],
)
def test_formatting_is_no_change(install: Install, capsys: Capture, code: str) -> None:
    install.module.write_text(code)
    assert update.check([]) is None
    assert capsys.readouterr().err == ""


@pytest.mark.parametrize(
    "code",
    [
        CODE.replace("'a b'", "'ab'"),
        # The same text but for whitespace, and another program.
        CODE.replace("    return", "        return"),
        "def f(:",
    ],
)
def test_changed_code_is_outdated(install: Install, capsys: Capture, code: str) -> None:
    install.module.write_text(code)
    for _ in range(2):  # the second answer is the one kept
        assert update.check([]) is None
        captured = capsys.readouterr()
        assert captured.err.startswith("mist: outdated: ")
        assert captured.out == ""
    assert install.builds == []


def test_a_new_or_removed_file_is_a_change(install: Install, capsys: Capture) -> None:
    other = install.module.with_name("b.json")
    other.write_text("[1]")
    update.check([])
    assert "outdated" in capsys.readouterr().err
    install.install()
    other.write_text("[ 1 ]\n")
    update.check([])
    assert capsys.readouterr().err == ""
    other.unlink()
    update.check([])
    assert "outdated" in capsys.readouterr().err


def test_only_what_is_built_counts_in_pyproject(
    install: Install, capsys: Capture
) -> None:
    project = install.root / "pyproject.toml"
    project.write_text(project.read_text() + "[tool.ruff]\nline-length = 90\n")
    update.check([])
    assert capsys.readouterr().err == ""
    project.write_text("[project]\nname = 'mist'\nversion = '2'\n")
    update.check([])
    assert "outdated" in capsys.readouterr().err


def test_env_file_allows_the_build(install: Install, capsys: Capture) -> None:
    (install.root / ".env").write_text("A=2\nexport MIST_AUTO_BUILD = 'on' # yes\n")
    assert update.check(["x.mist"]) is None  # nothing changed
    assert install.builds == []
    install.module.write_text("y = 1\n")
    assert update.check(["x.mist", "-o", "out"]) == 7
    assert install.builds == [True]
    assert install.runs == [["x.mist", "-o", "out"]]
    assert capsys.readouterr().out == ""


def test_the_environment_goes_before_the_file(
    install: Install, monkeypatch: pytest.MonkeyPatch
) -> None:
    (install.root / ".env").write_text("MIST_AUTO_BUILD=1\n")
    monkeypatch.setenv(update.SETTING, "0")
    install.module.write_text("y = 1\n")
    assert update.check([]) is None
    assert install.builds == []


def test_a_failed_build_runs_the_old_one_and_is_not_repeated(
    install: Install, monkeypatch: pytest.MonkeyPatch, capsys: Capture
) -> None:
    monkeypatch.setenv(update.SETTING, "1")
    install.works = False
    install.module.write_text("y = 1\n")
    assert update.check([]) is None
    assert "the build failed. Running the old build" in capsys.readouterr().err
    assert update.check([]) is None
    assert "failed to build before" in capsys.readouterr().err
    assert install.builds == [True]
    install.module.write_text("y = 2\n")
    update.check([])
    assert install.builds == [True, True]
    assert install.runs == []


def test_the_run_after_a_build_never_builds(
    install: Install, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv(update.SETTING, "1")
    monkeypatch.setenv(update.REBUILT, "1")
    install.module.write_text("y = 1\n")
    assert update.check([]) is None
    assert install.builds == []


def test_the_source_tree_has_no_stamp() -> None:
    """`mist-dev` is always its source, so it never checks."""
    assert not Path(update.__file__).with_name(update.STAMP).exists()


def test_stamp_is_the_same_for_the_same_source(install: Install) -> None:
    first = update.stamp(install.root, compiled=False)
    assert first == update.stamp(install.root, compiled=False)
    assert json.loads(first)["compiled"] is False
