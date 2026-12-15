"""Short-circuit diamonds of ``bool`` values become logical operations
(OPTIMIZE.md §6, O18).

Lowering gives ``a and b`` and ``a or b`` as branches (IR.md §8): the value
of one is a block parameter that receives ``true`` or ``false`` from each
arm. When both operands are ``bool`` values already computed, one ``land``
or ``lor`` gives the same value::

    h:  branch equal p, true ? m : j(false)        h:  r = land p, q
    m:  branch equal q, true ? j(true) : j(false)  →     jump j(r)
"""

from __future__ import annotations

from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Edge,
    Function,
    Jump,
    Op,
    Operand,
    OpKind,
    Return,
    Value,
)
from mist.opt.util import predecessors
from mist.semantics.types import BOOL


def _same(a: Operand, b: Operand) -> bool:
    if isinstance(a, Const) and isinstance(b, Const):
        return a == b and type(a.value) is type(b.value)
    return a is b


def _bool_const(x: Operand) -> bool | None:
    """The value of a ``bool`` constant, or ``None`` for any other operand."""
    if isinstance(x, Const) and x.type == BOOL:
        return bool(x.value)
    return None


def _tested_value(cmp: Cmp, left: Operand, right: Operand, holds: bool) -> Value | None:
    """The ``bool`` value that is true exactly when ``left cmp right`` is
    ``holds``, if the branch only tests a ``bool`` value against ``true`` or
    ``false``. Any other test would need an instruction of its own."""
    if cmp not in (Cmp.EQUAL, Cmp.NOT_EQUAL):
        return None
    for tested, against in ((left, right), (right, left)):
        constant = _bool_const(against)
        if constant is None or not isinstance(tested, Value) or tested.type != BOOL:
            continue
        # `tested == true` and `tested != false` hold when it is true.
        if constant == ((cmp is Cmp.EQUAL) == holds):
            return tested
        return None
    return None


def _tested(f: Function) -> set[Value]:
    """The values that reach a ``branch`` or a ``return``, directly or passed
    on through the parameters of other blocks."""
    passed_to: dict[Value, list[Value]] = {}
    reached: list[Value] = []
    for b in f.blocks:
        t = b.terminator
        assert t is not None
        if isinstance(t, (Branch, Return)):
            # A returned value may be tested by a caller it is inlined into.
            reached.extend(x for x in t.uses() if isinstance(x, Value))
        for e in t.edges():
            for param, arg in zip(e.target.params, e.args, strict=True):
                if isinstance(arg, Value):
                    passed_to.setdefault(param, []).append(arg)
    # Walk back from each tested value to the values that feed it.
    tested: set[Value] = set()
    while reached:
        v = reached.pop()
        if v not in tested:
            tested.add(v)
            reached.extend(passed_to.get(v, ()))
    return tested


def _collapse(
    f: Function, h: Block, preds: dict[Block, list[Block]], tested: set[Value]
) -> bool:
    """Replace the diamond that ``h``'s branch starts with ``land`` or
    ``lor``, if it is one that O18 allows."""
    t = h.terminator
    if not isinstance(t, Branch):
        return False
    for to_middle, to_join, middle_on_true in (
        (t.then, t.otherwise, True),
        (t.otherwise, t.then, False),
    ):
        middle, join = to_middle.target, to_join.target
        middle_end = middle.terminator
        if (
            middle in (h, join, f.blocks[0])
            or join is h
            or to_middle.args
            or middle.params
            or middle.instrs
            or preds[middle] != [h]
            or not isinstance(middle_end, Branch)
            or middle_end.then.target is not join
            or middle_end.otherwise.target is not join
        ):
            continue
        # Exactly one parameter of the join tells the three edges apart.
        edges = [to_join, middle_end.then, middle_end.otherwise]
        differing = [
            k
            for k in range(len(join.params))
            if not all(_same(e.args[k], to_join.args[k]) for e in edges)
        ]
        if len(differing) != 1:
            continue
        (k,) = differing
        result_param = join.params[k]
        if result_param.type != BOOL or result_param in tested:
            # A tested result is better left to the branches: each arm
            # settles the test, and threading and code generation send it
            # straight to its side (O9, CODEGEN.md G4).
            continue
        short_circuit = _bool_const(to_join.args[k])
        on_true = _bool_const(middle_end.then.args[k])
        on_false = _bool_const(middle_end.otherwise.args[k])
        if short_circuit is None or on_true is None or on_false is None:
            continue
        if on_true == on_false:
            continue
        middle_value = _tested_value(
            middle_end.cmp, middle_end.left, middle_end.right, on_true
        )
        # `h` short-circuits to `true` for an `or` and to `false` for an
        # `and`. The `or` is true when `h` goes to the join, the `and` when
        # it goes to the middle.
        head_value = _tested_value(
            t.cmp, t.left, t.right, middle_on_true != short_circuit
        )
        if head_value is None or middle_value is None:
            continue
        result = Value(BOOL)
        kind = OpKind.OR if short_circuit else OpKind.AND
        h.instrs.append(Op(result, kind, [head_value, middle_value]))
        args = list(to_join.args)
        args[k] = result
        h.terminator = Jump(Edge(join, args))
        middle.terminator = None
        f.blocks.remove(middle)
        return True
    return False


def logical_operations(f: Function) -> bool:
    """Collapse each short-circuit diamond of two ``bool`` values that no
    branch tests into ``land`` or ``lor`` (O18)."""
    changed = False
    preds = predecessors(f)
    tested = _tested(f)
    for h in list(f.blocks):
        if h.terminator is None:
            continue  # a middle removed by an earlier collapse
        if _collapse(f, h, preds, tested):
            changed = True
            preds = predecessors(f)
    return changed
