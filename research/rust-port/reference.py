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


def fixed_order() -> None:
    """Gives the orders Python takes from addresses or sets the order Rust
    does: that of the definitions, or of the blocks."""
    import builtins
    import dataclasses
    from importlib import import_module

    from mist.ir.nodes import Array

    plan, strip = (import_module(f"mist.{m}") for m in ("calls.plan", "storage.strip"))
    if getattr(plan, "fixed_order", False):
        return
    plan.fixed_order = True
    saves, split_one, candidates = plan._saves, strip._split_one, strip._candidates

    def ordered_saves(f, re_entering):
        order = {builtins.id(v): k for k, v in enumerate(values_of(f))}
        order |= {builtins.id(a): k for k, a in enumerate(arrays_of(f, {}))}
        plan.id = lambda x: order.get(builtins.id(x), builtins.id(x))
        try:
            return saves(f, re_entering)
        finally:
            plan.id = builtins.id

    def ordered_split(f, *rest):
        strip.order = f.blocks
        return split_one(f, *rest)

    def ordered_candidates(loop, *rest):
        blocks = {b: None for b in strip.order if b in loop.blocks}
        return candidates(dataclasses.replace(loop, blocks=blocks), *rest)

    plan._saves = ordered_saves
    strip._split_one, strip._candidates = ordered_split, ordered_candidates
    assert Array.__hash__ is object.__hash__


def in_turn() -> None:
    """Keeps the steps of all calls to one helper in order, as CALLS.md C7
    says: each call has a value of its own for its helper, which Python takes
    for another helper."""
    from importlib import import_module
    from sys import intern

    remote = import_module("mist.calls.remote")
    if getattr(remote, "in_turn", False):
        return
    remote.in_turn = True
    role = remote._role

    def by_name(i, free=()):
        what, processor = role(i, free)
        return what, processor and intern(processor.hint)

    remote._role = by_name


def values_of(f):
    """The values of a function, in the order of their definitions."""
    from mist.ir.nodes import Value

    out = [p for p in f.params if isinstance(p, Value)]
    for b in f.blocks:
        out += b.params
        for i in b.instrs:
            out += i.defs()
    return out


def arrays_of(f, seen):
    """The arrays of a function, in the order they are first named."""
    from mist.ir.nodes import Array, Return

    def add(x):
        if isinstance(x, Array):
            seen.setdefault(x)
        elif isinstance(x, list):
            for y in x:
                add(y)

    add(f.params)
    for b in f.blocks:
        for i in b.instrs:
            for name in ("array", "dest", "src", "dests", "args", "arrays"):
                add(getattr(i, name, None))
        if isinstance(b.terminator, Return):
            add(b.terminator.values)
    return seen


def layout(x) -> str:
    from mist.ir.nodes import Keyed, Memory, Packed, Scalar, Spanned, Table, Text

    match x:
        case None:
            return "none"
        case Scalar(id=n):
            return f"scalar {n}"
        case Memory(block=b, base=n):
            return f"memory {b} {n}"
        case Keyed(category=c, base=n):
            return f"keyed {c} {n}"
        case Spanned():
            return f"spanned {' '.join(x.blocks)} {x.capacity} {x.table} {x.table_base}"
        case Packed():
            return f"packed {x.per_word} {x.bits} of {x.words.size} {layout(x.words.layout)}"
        case Table():
            return f"table {x.id} {x.size} {x.keyed or '-'} {x.prefix}"
        case Text():
            codes = " ".join(map(str, x.codes))
            return f"text {codes} / {x.offset} {x.divisor} {x.category or '-'}"


def flag(x: bool) -> int:
    return int(x)


def described(program) -> str:
    """Everything storage selection and call planning decide."""
    from mist.ir import print_program
    from mist.storage.names import name_values

    lines = [print_program(program)]
    names = name_values(program).values
    seen = {}
    for f in [program.main, *program.functions.values()]:
        values = values_of(f)
        kept = [str(values.index(v)) for v in f.unchanged_params]
        lines.append(f"{f.name}: {' '.join(names.get(v, '-') for v in values)}")
        lines.append(f"unchanged {' '.join(kept)}")
        arrays_of(f, seen)
    lines += [f"{a.hint} {a.size} {layout(a.layout)}" for a in seen]
    if s := program.storage:
        lines += [
            f"declared {' '.join(sorted(s.declared))}",
            f"memory {' '.join(f'{b}={n}' for b, n in s.memory.items())}",
            f"categories {' '.join(sorted(s.categories))}",
            *(f"span {layout(x)}" for x in s.spans),
            *(f"packed {' '.join(map(str, x))}" for x in s.packed),
            *(f"text {' '.join(map(str, x))}" for x in s.texts),
            f"words {' '.join(sorted(s.words))}",
            f"flags {flag(s.keeps_object)} {flag(s.objects)}",
        ]
    if s := program.stack:
        lines.append(f"stack {layout(s.layout)} {s.capacity} {flag(s.objects)}")
    lines.append(f"links {' '.join(program.links)}")
    lines += [f"inlined {n} {a} {b}" for n, (a, b) in program.inlined.items()]
    lines.append(f"split {program.split} {program.branched} {flag(program.helper)}")
    return "\n".join(lines) + "\n"


def optimized(source: str):
    """A function that gives copies of the optimized program, if it checks."""
    import pickle

    from mist.ir import lower
    from mist.opt import optimize
    from mist.semantics.checker import check_source
    from mist.syntax.tokens import MistSyntaxError

    by_value()
    fixed_order()
    try:
        r = check_source(source)
    except (MistSyntaxError, KeyError, RuntimeError, OverflowError):
        return None
    if not r.ok or len(source) > 4 * LONG:
        return None
    program = pickle.dumps(optimize(lower(r, False)))
    return lambda: pickle.loads(program)


def summed(texts):
    """Each text's CRC-32, or with SHOW, the whole text of that number."""
    from zlib import crc32

    show = int(os.environ.get("SHOW", "-1"))
    return [
        t if k == show else f"{crc32(t.encode()):08x}" for k, t in enumerate(texts)
    ]


def storage(source: str):
    """The program with each storage configuration, calls planned."""
    from mist.calls import plan_calls
    from mist.storage import Options, StorageError, select_storage

    copy = optimized(source)
    if copy is None:
        return None
    both = ("cell1", "bank1")
    configs = [
        Options(),
        Options(memory=both),
        Options(prefer="scalar"),
        Options(memory=both, prefer="memory"),
        Options(prefer="keyed"),
        Options(pack=True),
        Options(memory=("bank1",), pack=True),
        Options(tables="both", prefer="table"),
        Options(tables="both", prefer="hybrid"),
        Options(memory=("cell1",), memory_keeps_object=False),
        Options(memory=("cell1", "cell2", "cell3"), prefer="spanned"),
        Options(memory=("cell1", "cell2"), prefer_size=True, tables="full"),
        Options(split=900),
        Options(memory=both, split=300, branches=False),
    ]
    out = []
    for options in configs:
        program = copy()
        try:
            select_storage(program, options)
            plan_calls(program, "bank2" if options.memory == ("cell1",) else None)
        except StorageError as e:
            out.append(f"error {e}")
        else:
            out.append(described(program))
    return summed(out)


def prepare(source: str):
    """The program prepared at several speed levels, then with storage."""
    from mist.calls import plan_calls, prepare_calls
    from mist.calls.remote import schedule
    from mist.storage import Options, StorageError, select_storage

    copy = optimized(source)
    if copy is None:
        return None
    out = []
    for inline, budget in ((False, 0), (True, 0), (True, 150), (True, 1000)):
        program = copy()
        prepare_calls(program, inline, budget)
        schedule(program)
        out.append(described(program))
        try:
            select_storage(program, Options(memory=("cell1",), split=600))
            plan_calls(program)
        except StorageError as e:
            out.append(f"error {e}")
        else:
            out.append(described(program))
    return summed(out)


def generated(output) -> str:
    """Everything code generation gives."""
    flags = f"{flag(output.restarts_at_zero)} {flag(output.selectable)}"
    report, warnings = output.report(), "\n".join(output.warnings)
    return f"{output.text}{report}\n{warnings}\n{float(output.estimate)!r} {flags}\n"


def generate_with(source: str, duplicate: bool):
    """MLOG for the program with several storage configurations."""
    from mist.calls import plan_calls, prepare_calls
    from mist.calls.remote import schedule
    from mist.codegen import generate
    from mist.codegen.emit import CodegenError
    from mist.storage import Options, StorageError, select_storage

    copy = optimized(source)
    if copy is None:
        return None
    both = ("cell1", "bank1")
    spanned = Options(memory=("cell1", "cell2", "cell3"), prefer="spanned")
    configs = [
        (Options(), False, None),
        (Options(memory=both, prefer="memory"), True, None),
        (Options(prefer="keyed"), True, None),
        (Options(prefer="keyed"), False, 0),
        (Options(memory=("bank1",), pack=True), True, 150),
        (Options(tables="both", prefer="table"), True, None),
        (Options(tables="both", prefer="hybrid"), False, 1000),
        (Options(memory=("cell1",), memory_keeps_object=False), True, None),
        (spanned, True, 0),
        (Options(split=700), True, 500),
    ]
    out = []
    for options, unreached, budget in configs:
        program = copy()
        if budget is not None:
            prepare_calls(program, True, budget)
        schedule(program)
        try:
            select_storage(program, options)
            plan_calls(program, "bank2" if len(options.memory) == 1 else None)
            out.append(
                generated(generate(program, unreached, False, duplicate=duplicate))
            )
        except (StorageError, CodegenError, ValueError) as e:
            out.append(f"error {e}")
        except TypeError as e:
            out.append(f"crash {e}")
    return summed(out)


def draft(source: str):
    return generate_with(source, False)


def full(source: str):
    return generate_with(source, True)


def compiled(source: str):
    """The whole compiler, with several options."""
    from dataclasses import replace

    from mist.codegen.emit import CodegenError
    from mist.compiler import CompileOptions, compile_source
    from mist.storage import StorageError
    from mist.syntax.tokens import MistSyntaxError

    by_value()
    fixed_order()
    in_turn()
    both = ("cell1", "bank1")
    configs = [
        CompileOptions(),
        CompileOptions(
            memory=both, stack="bank2", unsafe=True, declare_unreached=False
        ),
        CompileOptions(memory=("cell1",), speed=False),
    ]
    out = []
    for options in configs:
        try:
            output = compile_source(source, options)
        except MistSyntaxError as e:
            out.append(f"error {e.message}")
        except (StorageError, CodegenError, ValueError) as e:
            out.append(f"error {e}")
        except TypeError as e:
            out.append(f"crash {e}")
        else:
            text = "".join(
                f"# {h.name}: {h.kind}\n{generated(o)}" for h, o in output.helpers
            )
            out.append(text + generated(replace(output, helpers=())))
    return summed(out)


def helpers(source: str):
    """Which functions helpers run, the ticks, and the programs."""
    in_turn()
    from mist.calls.placement import Estimator, cheapest_helper, fastest, numbered
    from mist.calls.remote import (
        call_remotely,
        helper,
        movable,
        offloadable,
        schedule,
    )
    from mist.processors import IPT, Allocation

    copy = optimized(source)
    if copy is None:
        return None
    base = copy()
    names = offloadable(base)
    out = [f"{' '.join(names)} / {' '.join(sorted(movable(base)))}"]
    for allocation in (Allocation(1, 2, 0), Allocation(0, 1, 1), Allocation(3, 0, 0)):
        given = allocation.helpers(base.links)
        estimator = Estimator(base, IPT[allocation.main])
        assignment = fastest(estimator, names, given)
        placed = " ".join(f"{n}={h.name}" for n, h in assignment.items())
        out.append(f"{placed} {estimator.ticks(assignment)!r}")
        for name in names:
            if name not in assignment:
                h = cheapest_helper(estimator, assignment, name, given)
                assignment[name] = h
                out.append(f"{name} {h.name} {estimator.ticks(assignment)!r}")
        remotes = numbered(assignment, names)
        program = copy()
        call_remotely(program, remotes)
        schedule(program, movable(program))
        out.append(described(program))
        for h in given:
            if own := [n for n, r in remotes.items() if r.processor == h.name]:
                out.append(described(helper(copy(), own)))
    return summed(out)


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
    "storage": storage,
    "prepare": prepare,
    "helpers": helpers,
    "draft": draft,
    "generate": full,
    "compile": compiled,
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
        with (OUT / f"{stage}.python").open("w") as out:
            # In order, as they are done: a part can be compared before the end.
            for line in pool.map(run, [(stage, s) for s in corpus], chunksize=4):
                out.write(line + "\n")
                out.flush()


if __name__ == "__main__":
    main()
