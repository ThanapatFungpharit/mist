"""Line weights conserve flow through code generation (CODEGEN.md G11).

The estimate of how often lines run must stay true as code generation
splits a block's weight among its branch's edges, copies a loop's test to
its bottom (G4), jumps past a branch it settles, and tail-duplicates
(G10): each moves weight from some lines to others, and none may make or
lose any."""

from __future__ import annotations

import random
from pathlib import Path

import pytest
from test_behavior import PROGRAMS
from test_codegen import JOINS, generate, planned

from mist.calls.graph import call_graph
from mist.codegen import emit, post
from mist.codegen.conserve import TOLERANCE, recursive_entries, violations
from mist.compiler import CompileOptions, compile_program
from mist.instructions import flow
from mist.instructions.operands import Label, Var
from mist.instructions.set.instructions import Set
from mist.ir.nodes import Call
from mist.opt.dom import Dominators
from mist.opt.freq import block_frequencies, program_frequencies, solve

ROOT = Path(__file__).parent.parent
SOURCES = sorted(
    [
        *(ROOT / "examples").glob("*.mist"),
        *(ROOT / "bench").glob("*.mist"),
        *(ROOT / "research" / "mindcode-bench" / "out").glob("*.mist"),
    ]
)
OPTIONS = {
    "8_primes": CompileOptions(memory=("bank1",)),
    "fib": CompileOptions(stack="bank2"),
}
"""The settings bench/bench.py compiles these with."""


def near(a: float, b: float) -> bool:
    return abs(a - b) <= TOLERANCE * max(abs(a), abs(b), 1.0)


def functions():
    for k, source in enumerate(PROGRAMS):
        program = planned(source)
        for f in [program.main, *program.functions.values()]:
            yield k, f


# The checker itself.


def lines(*items):
    weights = {}
    out = []
    for it in items:
        if isinstance(it, tuple):
            label, weight = it
            weights[label] = weight
            out.append(flow.LabelDef(label))
        else:
            out.append(it)
    return out, weights


def test_conserved_weights_pass():
    a, b = Label("_la"), Label("_lb")
    items, weights = lines(
        (a, 1.0),
        Set(Var("x"), 1),
        flow.LessThan(b, Var("x"), 2),
        Set(Var("y"), 1),
        (b, 1.0),
        flow.End(),
    )
    assert violations(items, weights) == []


def test_weight_that_comes_from_nowhere_is_caught():
    a, b = Label("_la"), Label("_lb")
    items, weights = lines((a, 1.0), flow.Always(b), (b, 3.0), flow.Stop())
    assert [v.kind for v in violations(items, weights)] == ["in"]


def test_weight_that_goes_nowhere_is_caught():
    a, b = Label("_la"), Label("_lb")
    items, weights = lines((a, 1.0), Set(Var("x"), 1), (b, 0.5), flow.Stop())
    assert {v.kind for v in violations(items, weights)} == {"out", "sole"}


# The solve: exact, and the loop estimate on the program's own graph.


def test_the_solve_is_the_loop_estimate_on_the_programs_graph():
    for k, f in functions():
        freq, probs = block_frequencies(f)
        order = Dominators(f).rpo
        solved = solve(order, probs, order[0])
        for b in order:
            assert near(solved[b], freq[b]), (k, f.name)


def test_the_solve_conserves_flow_on_any_graph():
    # Code generation redirects edges, so the graph may lose the shape the
    # loop estimate needs; the solve still gives each block its inflow.
    rng = random.Random(11)
    checked = 0
    for k, f in functions():
        _, given = block_frequencies(f)
        order = Dominators(f).rpo
        probs = {b: dict(d) for b, d in given.items()}
        for b in order:
            if probs.get(b) and rng.random() < 0.3:
                old = rng.choice(sorted(probs[b], key=order.index))
                new = rng.choice(order)
                chance = probs[b].pop(old)
                probs[b][new] = probs[b].get(new, 0.0) + chance
        solved = solve(order, probs, order[0])
        inflow = dict.fromkeys(order, 0.0)
        inflow[order[0]] = 1.0
        for b in order:
            for s, p in probs.get(b, {}).items():
                inflow[s] += solved[b] * p
        endless = [b for b in order if solved[b] >= 1 / (1 - 0.9999) / 2]
        for b in order:
            if not endless:
                assert near(solved[b], inflow[b]), (k, f.name)
        checked += 1
    assert checked > 50


# Code generation.


@pytest.mark.parametrize("path", SOURCES, ids=lambda p: p.stem)
def test_emitted_weights_conserve_flow(path, monkeypatch):
    found = check_emitted(monkeypatch, [path.read_text()], OPTIONS.get(path.stem))
    assert found == []


@pytest.mark.parametrize("start", range(0, len(PROGRAMS), 20))
def test_emitted_weights_conserve_flow_in_small_programs(start, monkeypatch):
    found = check_emitted(monkeypatch, PROGRAMS[start : start + 20], None)
    assert found == []


def check_emitted(monkeypatch, sources, options) -> list[str]:
    """The violations in each program the emitter makes, at every speed
    level and in both loop layouts."""
    found: list[str] = []
    program = []
    real_generate = emit._generate

    def capture(p, *args, **kwargs):
        program.append(p)
        return real_generate(p, *args, **kwargs)

    real = post.optimize_mlog

    def checked(items, limit, weights, *args, **kwargs):
        exempt = recursive_entries(program[-1])
        found.extend(str(v) for v in violations(items, weights, exempt))
        return real(items, limit, weights, *args, **kwargs)

    monkeypatch.setattr(emit, "_generate", capture)
    monkeypatch.setattr(post, "optimize_mlog", checked)
    for source in sources:
        compile_program(source, options or CompileOptions())
    return found


def test_a_copied_test_takes_its_flow_from_the_header(monkeypatch):
    # Loop rotation (G4): the header and its copies at the bottom run, all
    # told, as often as the header did, and leave as often as it did.
    real = emit._Emitter.solved
    seen = []

    def checked(self, order):
        copies, redirects = list(self.copies), list(self.redirects)
        runs = real(self, order)
        freq = self.frequency.get(self.f, {})
        if copies and not redirects and freq:
            probs = self.probability[self.f]
            for h in {c.header for c, _, _ in copies}:
                mine = [c for c, _, _ in copies if c.header is h]
                assert near(runs[h] + sum(runs[c] for c in mine), freq[h])
                for leave, p in probs[h].items():
                    out = runs[h] * p + sum(runs[c] * p for c in mine)
                    assert near(out, freq[h] * p), leave
            seen.append(len(copies))
        return runs

    monkeypatch.setattr(emit._Emitter, "solved", checked)
    for source in [*PROGRAMS[:40], (ROOT / "bench" / "sort.mist").read_text()]:
        generate(planned(source))
    assert sum(seen) > 10


def test_a_branch_hands_out_its_runs_and_no_more(monkeypatch):
    # Branch splitting: the lines of a block's edges run, all told, no
    # more often than the block (an edge whose jump goes straight to a
    # block's label has no lines of its own).
    real = emit._Emitter.solved
    seen = []

    def checked(self, order):
        handed: dict[object, float] = {}
        for node, factor in self.pending.values():
            if node is not None:
                handed[node] = handed.get(node, 0.0) + factor
        for node, total in handed.items():
            assert total <= 1 + 1e-9, node
        seen.extend(handed.values())
        return real(self, order)

    monkeypatch.setattr(emit._Emitter, "solved", checked)
    for source in PROGRAMS[:60]:
        generate(planned(source))
    assert seen


@pytest.mark.parametrize("source", [JOINS, *PROGRAMS[:12]])
def test_tail_duplication_moves_weight_from_originals_to_copies(source, monkeypatch):
    # Each line the copies take from runs that much less often: what it
    # has left and its copies come to what it ran before.
    real = post._apply
    checked = []

    def audited(view, chosen, weights, ledger=None):
        ledger = {}
        before = post._line_weights(view, weights)
        new = real(view, chosen, weights, ledger)
        after_view = post._View(new)
        after = post._line_weights(after_view, weights)
        original = {id(line.i): m for m, line in enumerate(view.lines)}
        replaced = {c[1] for c in chosen}
        left = dict.fromkeys(range(len(before)), 0.0)
        copied = dict.fromkeys(range(len(before)), 0.0)
        for k, line in enumerate(after_view.lines):
            if id(line.i) in ledger:
                copied[ledger[id(line.i)]] += after[k]
            elif id(line.i) in original:
                left[original[id(line.i)]] = after[k]
        for m, w in enumerate(before):
            if m in replaced:  # the jump is gone: its copy saves it
                assert copied[m] <= w + 1e-9
            else:
                assert near(left[m] + copied[m], w), m
        checked.append(len(chosen))
        return new

    monkeypatch.setattr(post, "_apply", audited)
    generate(planned(source))
    if source is JOINS:
        assert checked


@pytest.mark.parametrize(
    "path",
    [p for p in SOURCES if p.stem in {"digit-sum", "gcd-sum", "sort"}],
    ids=lambda p: p.stem,
)
def test_copies_at_each_others_jumps_keep_the_flow(path, monkeypatch):
    # Two copies may end at each other's jumps (G10): their flows come
    # from each other, solved together, and leave the weights conserved.
    real = post._apply
    made = []

    cycles = []

    def checked(view, chosen, weights, ledger=None):
        new = real(view, chosen, weights, ledger)
        ends = {c[1]: c[2][-1] for c in chosen}
        if any(ends.get(ends[n]) == n for n in ends):
            cycles.append(1)
        if not violations(view.items, weights):
            assert violations(new, weights) == [], [c[1] for c in chosen]
            made.append(len(chosen))
        return new

    monkeypatch.setattr(post, "_apply", checked)
    compile_program(path.read_text(), OPTIONS.get(path.stem) or CompileOptions())
    assert made
    if path.stem == "digit-sum":  # it makes such a pair: the test sees one
        assert cycles


@pytest.mark.parametrize("path", SOURCES, ids=lambda p: p.stem)
def test_a_function_runs_as_often_as_its_calls_say(path, monkeypatch):
    # Across functions: one that isn't recursive runs exactly as often as
    # the blocks that call it, and no jump past a settled branch changes
    # how often a block that calls runs (which would leave the callee's
    # estimate stale).
    emitters = []
    real_init = emit._Emitter.__init__

    def init(self, *args, **kwargs):
        real_init(self, *args, **kwargs)
        emitters.append(self)

    real_generate = emit._generate
    checked = []

    def capture(program, *args, **kwargs):
        runs, per = program_frequencies(program)
        recursive = call_graph(program).recursive
        functions = {"": program.main, **program.functions}
        calls = dict.fromkeys(functions, 0.0)
        for name, f in functions.items():
            freq, _ = per[name]
            for b in f.blocks:
                for i in b.instrs:
                    if isinstance(i, Call) and i.function in calls:
                        calls[i.function] += runs[name] * freq.get(b, 0.0)
        for name in program.functions:
            if name not in recursive:
                assert near(runs[name], calls[name]), name
                checked.append(name)
        return real_generate(program, *args, **kwargs)

    monkeypatch.setattr(emit._Emitter, "__init__", init)
    monkeypatch.setattr(emit, "_generate", capture)
    compile_program(path.read_text(), OPTIONS.get(path.stem) or CompileOptions())
    assert emitters
    assert all(e.call_drift == 0 for e in emitters)
