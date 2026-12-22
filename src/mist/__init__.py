"""Mist: a statically checked language that compiles to Mindustry Logic."""

import argparse
import importlib
import importlib.util
import os
import sys
from collections.abc import Sequence

from mist.codegen import CodegenError
from mist.compiler import CompileOptions, compile_source
from mist.diagnostics import SourceErrors, render, summary
from mist.storage import StorageError
from mist.syntax.tokens import MistSyntaxError, Span
from mist.update import check


def _serve(argv: list[str]) -> int:
    """``mist lsp``: the language server (LSP.md L1). It never builds Mist
    again, as an editor wouldn't wait for that."""
    argparse.ArgumentParser(
        prog="mist lsp",
        description="Run the language server on standard input and output.",
    ).parse_args(argv)
    if importlib.util.find_spec("pygls") is None:
        print(
            "mist: 'mist lsp' needs the lsps extra: install mist[lsps]",
            file=sys.stderr,
        )
        return 1
    # By name, so that the compiled build doesn't follow it to pygls.
    status = importlib.import_module("mist.lsp.server").main()
    assert isinstance(status, int)
    return status


def main(argv: list[str] | None = None) -> int:
    words = sys.argv[1:] if argv is None else argv
    if words[:1] == ["lsp"]:
        return _serve(words[1:])
    parser = argparse.ArgumentParser(
        prog="mist",
        description="Compile Mist to MLOG.",
        epilog="'mist lsp' runs the language server (needs mist[lsps]).",
    )
    parser.add_argument("source", help="a .mist file, or - for standard input")
    parser.add_argument("-o", "--output", help="write MLOG here instead of stdout")
    parser.add_argument(
        "--memory",
        nargs="+",
        default=[],
        metavar="BLOCK",
        help="memory blocks for arrays",
    )
    parser.add_argument("--stack", metavar="BLOCK", help="a memory block for the stack")
    parser.add_argument("--version", default=None, help="target game version")
    parser.add_argument(
        "--pack",
        action="store_true",
        help="pack bool arrays into bits wherever possible (otherwise where "
        "the cost model finds it cheaper)",
    )
    parser.add_argument(
        "--prefer-size",
        action="store_true",
        help="choose array storage for the smallest program, not the fewest "
        "instructions executed",
    )
    parser.add_argument(
        "--tables",
        choices=("full", "hybrid", "both"),
        help="weigh @counter tables of variables (all elements, or past a keyed "
        "prefix) against the other layouts; without it, a hybrid table is "
        "only the fallback for arrays nothing else holds (STORAGE.md §5.7)",
    )
    parser.add_argument(
        "--memory-numbers-only",
        action="store_true",
        help="memory blocks hold numbers only, as before build 160",
    )
    parser.add_argument(
        "--declare-first",
        dest="declare_unreached",
        action="store_false",
        help="run keyed-name declarations at the start, on the first run only, "
        "instead of after the program where they never run (CODEGEN.md G7)",
    )
    parser.add_argument(
        "--declare-unreached",
        dest="declare_unreached",
        action="store_true",
        help="put keyed-name declarations after the program: the default",
    )
    parser.add_argument(
        "--no-speed-trades",
        action="store_true",
        help="don't trade size for speed: inline only where that doesn't grow "
        "the program, and unroll no loops (DOCS §8.1)",
    )
    parser.add_argument(
        "--unsafe",
        action="store_true",
        help="compile the whole program as if inside an unsafe block: no array "
        "index is checked at run time (SEMANTICS.md S20)",
    )
    parser.add_argument(
        "--report", action="store_true", help="print the size report to stderr"
    )
    parser.add_argument(
        "--color",
        choices=("auto", "always", "never"),
        default="auto",
        help="color diagnostics (auto: when stderr is a terminal and NO_COLOR "
        "is unset)",
    )
    args = parser.parse_args(argv)
    status = check(sys.argv[1:] if argv is None else argv)
    if status is not None:
        return status
    if args.source == "-":
        source, path = sys.stdin.read(), "<stdin>"
    else:
        with open(args.source) as f:
            source, path = f.read(), args.source
    color = args.color == "always" or (
        args.color == "auto"
        and os.environ.get("NO_COLOR", "") == ""
        and sys.stderr.isatty()
    )
    options = CompileOptions(
        memory=tuple(args.memory),
        stack=args.stack,
        memory_keeps_object=not args.memory_numbers_only,
        pack=args.pack,
        prefer_size=args.prefer_size,
        tables=args.tables,
        declare_unreached=args.declare_unreached,
        speed=not args.no_speed_trades,
        unsafe=args.unsafe,
        **({"version": args.version} if args.version else {}),
    )
    # A name for each kind of error: compiled by mypyc, one ``e`` would have
    # the first clause's type.
    try:
        output = compile_source(source, options)
    except MistSyntaxError as syntax:
        return _report(source, [(syntax.message, syntax.span)], path=path, color=color)
    except SourceErrors as errors:
        return _report(source, errors.errors, path=path, color=color)
    except (ValueError, StorageError, CodegenError) as e:
        sys.stderr.write(render(source, str(e), color=color))
        return 1

    if args.output:
        with open(args.output, "w") as f:
            f.write(output.text)
        stem, dot, extension = args.output.rpartition(".")
        for helper, program in output.helpers:
            name = helper.name
            path = f"{stem}.{name}.{extension}" if dot else f"{extension}.{name}"
            with open(path, "w") as f:
                f.write(program.text)
    else:
        sys.stdout.write(output.text)
        for helper, program in output.helpers:
            sys.stdout.write(f"# {helper.name}: a {helper.kind} processor\n")
            sys.stdout.write(program.text)
    for warning in output.warnings:
        sys.stderr.write(render(source, str(warning), level="warning", color=color))
    if args.report:
        print(output.report(), file=sys.stderr)
    return 0


def _report(
    source: str, errors: Sequence[tuple[str, Span]], *, path: str, color: bool
) -> int:
    """Print source errors as rustc does, then their count; give exit status 1."""
    for message, span in errors:
        sys.stderr.write(render(source, message, span, path=path, color=color))
        sys.stderr.write("\n")
    sys.stderr.write(summary(len(errors), color=color))
    return 1
