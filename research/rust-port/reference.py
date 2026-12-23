"""What the Python compiler makes of the corpus at one stage, one JSON value a
line, to compare with ``cargo run --example stages``'s.

Usage: python research/rust-port/reference.py STAGE
"""

import dataclasses
import json
import os
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
OUT = ROOT / "target" / "port"

LONG = 5000
"""Sources longer than this skip the parts that recurse."""


def at(span) -> str:
    return f"{span.start}-{span.end}@{span.line}:{span.column}"


def nodes(root):
    from mist.syntax import ast

    stack = [root]
    while stack:
        node = stack.pop()
        if isinstance(node, (list, tuple)):
            stack += node
        elif isinstance(node, ast.Node):
            yield node
            stack += [getattr(node, f.name) for f in dataclasses.fields(node)]


def syntax(source: str):
    from mist.syntax.lexer import tokenize
    from mist.syntax.parser import parse
    from mist.syntax.printer import sexpr
    from mist.syntax.tokens import MistSyntaxError

    try:
        tokens = [f"{t.text}|{t.value!r}|{at(t.span)}" for t in tokenize(source)]
        program = parse(source)
    except MistSyntaxError as e:
        return {"error": f"{at(e.span)} {e.message}"}
    spans = sorted({at(n.span) for n in nodes(program)}) if len(source) < LONG else []
    return {"tokens": tokens, "ast": sexpr(program), "spans": spans}


def semantics(source: str):
    from mist.semantics.checker import Binding, check_source
    from mist.syntax.tokens import MistSyntaxError

    try:
        r = check_source(source)
    except MistSyntaxError:
        return None
    except (KeyError, RuntimeError, OverflowError) as e:
        return {"crash": repr(e)}
    types, names = set(), set()
    if len(source) < LONG:
        for n in nodes(r.program):
            if id(n) in r.types:
                types.add(f"{at(n.span)} {r.types[id(n)]}")
            to = r.names.get(id(n))
            if isinstance(to, Binding):
                names.add(f"{at(n.span)} {to.name}: {to.type} {at(to.node.span)}")
            elif to is not None:
                names.add(f"{at(n.span)} fn {to.name}")
    return {
        "errors": [f"{at(e.span)} {e.message}" for e in r.errors],
        "types": sorted(types),
        "names": sorted(names),
        "functions": [
            f"{f.name}({', '.join(f'{n}: {t}' for n, t in f.params)}) -> {f.returns}"
            for f in r.functions.values()
        ],
        "recursive": sorted(r.recursive),
        "operations": len(r.operations),
        "links": r.links,
        "exports": {n: str(t) for n, t in r.exports.items()},
        "remotes": {
            n: {f: str(t) for f, t in fs.items()} for n, fs in r.remotes.items()
        },
        "null_init": len(r.null_init),
        "allocation": r.allocation
        and [r.allocation.micro, r.allocation.logic, r.allocation.hyper],
    }


def ir(source: str):
    """The IR, checked and unsafe, right after lowering."""
    from mist.ir import lower, print_program
    from mist.semantics.checker import check_source
    from mist.syntax.tokens import MistSyntaxError

    try:
        r = check_source(source)
    except (MistSyntaxError, KeyError, RuntimeError, OverflowError):
        return None
    if not r.ok:
        return None
    out = []
    for unsafe in (False, True):
        # Not verified: that takes gigabytes for a program of 10,000 blocks.
        out.append(print_program(lower(r, unsafe)))
    return out


def by_value() -> None:
    """Makes the passes compare operands by value, as Rust's do, where they
    compare them by identity, name elements again once loads are gone, and
    let a loop cover every array it fills, not one of them."""
    from importlib import import_module

    from mist.ir.nodes import Value

    # By name: the package gives the passes the names of their modules.
    cfg, logic, lse = (import_module(f"mist.opt.{m}") for m in ("cfg", "logic", "lse"))
    if getattr(cfg, "by_value", False):
        return
    cfg.by_value = True
    cfg._same = logic._same = lambda a, b: a == b
    cfg._operand_key = lambda x: x if not isinstance(x, Value) else id(x)

    def meet(states):
        first, *rest = states

        def common(part):
            others = [getattr(s, part) for s in rest]
            known = getattr(first, part).items()
            return {k: v for k, v in known if all(o.get(k) == v for o in others)}

        return lse.State(common("exact"), common("loose"))

    lse._meet = meet
    dead_stores = lse._dead_stores

    def dead_stores_renamed(f, elements):
        elements.keys = lse._Elements(f).keys
        return dead_stores(f, elements)

    lse._dead_stores = dead_stores_renamed

    def overwritten(f):
        escaping, array_of = lse._escaping(f)
        dom = lse.Dominators(f)
        found = lse.loops(dom)
        stored = {
            array_of[i.elem]
            for b in f.blocks
            for i in b.instrs
            if isinstance(i, lse.Store) and i.elem in array_of
        }
        changed = False
        for a in sorted(stored - escaping, key=lambda a: a.hint):
            its = {v: x for v, x in array_of.items() if x is a}
            covering = {
                loop.header: (a, loop.blocks)
                for loop in found
                if lse._covers(loop, dom, its) is a
            }
            changed |= lse._overwritten_array(f, dom, a, covering, array_of)
        return changed

    lse._overwritten = overwritten


def opt(source: str):
    """Each function after each pass, as its CRC-32, and the final IR. With
    SHOW, the text after that many passes."""
    from functools import partial
    from zlib import crc32

    from mist.ir import lower, print_function, print_program
    from mist.opt import optimize_function, pipeline
    from mist.opt.summary import summarize
    from mist.semantics.checker import check_source
    from mist.syntax.tokens import MistSyntaxError

    by_value()
    try:
        r = check_source(source)
    except (MistSyntaxError, KeyError, RuntimeError, OverflowError):
        return None
    if not r.ok or len(source) > 4 * LONG:
        return None
    show = int(os.environ.get("SHOW", "0"))
    out = []
    for unsafe in (False, True):
        program = lower(r, unsafe)
        trace = []

        def traced(f, run, name, trace=trace):
            changed = run(f)
            text = print_function(f)
            trace.append(f"{name} {crc32(text.encode()):08x}")
            if len(trace) == show:
                trace[-1] = f"{name} {text}"
            return changed

        for f in [*program.functions.values(), program.main]:
            names = "sccp ranges peephole copies gvn lse licm strength dce logic simplify"
            passes = pipeline(summarize(program))
            optimize_function(
                f,
                program,
                tuple(
                    partial(traced, run=p, name=n)
                    for n, p in zip(names.split(), passes, strict=True)
                ),
            )
        out.append([trace, print_program(program)])
    return out


def loops(source: str):
    """How often each block of the optimized program runs, and what copying
    loops and joins makes of it."""
    from zlib import crc32

    from mist.ir import lower, print_program
    from mist.opt import optimize
    from mist.opt.freq import program_frequencies, solve
    from mist.opt.unroll import duplicate_joins, repeat_shifting, unroll
    from mist.semantics.checker import check_source
    from mist.syntax.tokens import MistSyntaxError

    by_value()
    try:
        r = check_source(source)
    except (MistSyntaxError, KeyError, RuntimeError, OverflowError):
        return None
    if not r.ok or len(source) > LONG:
        return None
    program = optimize(lower(r, False))
    runs, per = program_frequencies(program)
    blocks = []
    for f in [program.main, *program.functions.values()]:
        freq, probs = per["" if f is program.main else f.name]
        solved = solve(f.blocks, probs, f.entry)
        blocks.append([[repr(float(x[b])) for b in f.blocks] for x in (freq, solved)])
    out = [[[f"{n} {float(x)!r}" for n, x in runs.items()], blocks]]
    for budget in (60, 1000):
        program = optimize(lower(r, False))
        for _ in range(4):
            added = [
                [unroll(f, budget), duplicate_joins(f, budget), repeat_shifting(f, budget)]
                for f in [program.main, *program.functions.values()]
            ]
            text = print_program(program)
            out.append([added, f"{crc32(text.encode()):08x}"])
            optimize(program)
        out.append(print_program(program))
    return out


def ran(run):
    """An outcome, or that the run crashed."""
    try:
        o = run()
    except Exception:  # noqa: BLE001 - compared as a crash
        return "crash"
    return [o.printed, o.ending, o.log, o.overflow]


def behavior(source: str):
    """What a program does, run unoptimized for at most 20,000 steps."""
    from mist.ir import lower
    from mist.ir.interp import run
    from mist.semantics.checker import check_source
    from mist.syntax.tokens import MistSyntaxError

    try:
        r = check_source(source)
    except (MistSyntaxError, KeyError, RuntimeError, OverflowError):
        return None
    if not r.ok:
        return None
    program = lower(r, False)
    return [
        ran(lambda: run(program, 20_000)),
        ran(lambda: run(program, 20_000, mlog_print=True, block="@conveyor")),
    ]


def emulate(case: str):
    """What the emulator makes of MLOG that ``emulate.py`` wrote."""
    from mist.codegen.emulate import Emulator
    from mist.ir.interp import show

    options = json.loads(case)
    text = options.pop("text")
    out = []
    for runs, buffers in ((1, False), (2, True)):
        em = Emulator(text, buffers=buffers, **options)
        result = ran(lambda em=em, runs=runs: em.run(20_000, runs))
        out.append(
            [result, em.executed, {n: show(x) for n, x in em.variables.items()}]
        )
    return out


STAGES = {
    "syntax": syntax,
    "semantics": semantics,
    "ir": ir,
    "opt": opt,
    "loops": loops,
    "run": behavior,
    "emulate": emulate,
}


def run(job):
    stage, source = job
    sys.setrecursionlimit(100_000)
    return json.dumps(STAGES[stage](source), sort_keys=True)


def main() -> None:
    stage = sys.argv[1]
    own = OUT / f"{stage}.json"
    corpus = json.loads((own if own.exists() else OUT / "corpus.json").read_text())
    with ProcessPoolExecutor(int(os.environ.get("JOBS", "8"))) as pool:
        lines = pool.map(run, [(stage, s) for s in corpus], chunksize=50)
        (OUT / f"{stage}.python").write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
