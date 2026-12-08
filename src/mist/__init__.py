"""Mist: a statically checked language that compiles to Mindustry Logic."""

import argparse
import sys


def main(argv: list[str] | None = None) -> int:
    from mist.codegen import CodegenError
    from mist.compiler import CompileOptions, compile_source
    from mist.storage import StorageError

    parser = argparse.ArgumentParser(prog="mist", description="Compile Mist to MLOG.")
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
        "--memory-keeps-null",
        action="store_true",
        help="take memory blocks to keep null (unconfirmed in game)",
    )
    parser.add_argument(
        "--declare-unreached",
        action="store_true",
        help="put keyed-name declarations after the program (unconfirmed in game)",
    )
    parser.add_argument(
        "--report", action="store_true", help="print the size report to stderr"
    )
    args = parser.parse_args(argv)
    if args.source == "-":
        source = sys.stdin.read()
    else:
        with open(args.source) as f:
            source = f.read()
    options = CompileOptions(
        memory=tuple(args.memory),
        stack=args.stack,
        memory_keeps_null=args.memory_keeps_null,
        declare_unreached=args.declare_unreached,
        **({"version": args.version} if args.version else {}),
    )
    try:
        output = compile_source(source, options)
    except (ValueError, StorageError, CodegenError) as e:
        print(f"mist: {e}", file=sys.stderr)
        return 1
    if args.output:
        with open(args.output, "w") as f:
            f.write(output.text)
    else:
        sys.stdout.write(output.text)
    for warning in output.warnings:
        print(f"mist: warning: {warning}", file=sys.stderr)
    if args.report:
        print(output.report(), file=sys.stderr)
    return 0
