"""A stable text form of the IR, for tests and debugging (IR.md §8).

Values and arrays are numbered in order of definition within each function,
so the output doesn't depend on object identity.
"""

from __future__ import annotations

import json
from collections.abc import Iterable

from mist.ir.nodes import (
    Address,
    Arg,
    Array,
    Bank,
    Block,
    Branch,
    Call,
    Check,
    Const,
    Copy,
    CopyArray,
    Edge,
    Elem,
    End,
    Function,
    Instr,
    Jump,
    Key,
    Load,
    Mindustry,
    Op,
    Operand,
    Program,
    Restore,
    Return,
    Save,
    Slot,
    Store,
    Symbol,
    TableName,
    Terminator,
    TextRead,
    Undef,
    Unreachable,
    Value,
)
from mist.numbers import Number
from mist.semantics.types import BOOL, STR, EnumType


def format_number(x: Number) -> str:
    if isinstance(x, float) and x.is_integer() and abs(x) < 1e15:
        return str(int(x))
    return repr(x) if isinstance(x, float) else str(x)


class _Names:
    def __init__(self) -> None:
        self.values: dict[Value, str] = {}
        self.arrays: dict[Array, str] = {}
        self.blocks: dict[Block, str] = {}

    def value(self, v: Value) -> str:
        if v not in self.values:
            n = len(self.values)
            self.values[v] = f"{v.hint}.{n}" if v.hint else f"v{n}"
        return self.values[v]

    def array(self, a: Array) -> str:
        if a not in self.arrays:
            n = len(self.arrays)
            self.arrays[a] = f"{a.hint}.a{n}" if a.hint else f"a{n}"
        return self.arrays[a]

    def operand(self, x: Operand | Array) -> str:
        match x:
            case Value():
                return self.value(x)
            case Array():
                return self.array(x)
            case Undef():
                return "undef"
            case Symbol(name=name):
                return f"@{name}"
            case Const(value=value, type=t):
                if t == BOOL:
                    return "true" if value else "false"
                if t == STR:
                    return json.dumps(value)
                if isinstance(t, EnumType):
                    return f"{t.name}::{value}"
                assert isinstance(value, (int, float))
                return format_number(value)
        raise AssertionError(x)

    def operands(self, xs: Iterable[Arg]) -> str:
        return ", ".join(self.operand(x) for x in xs)

    def decl(self, v: Value) -> str:
        text = f"{self.value(v)}: {v.type}"
        if v.range is not None:
            text += f" {v.range}"
        return text

    def array_decl(self, a: Array) -> str:
        return f"{self.array(a)}: [{a.element}; {', '.join(map(str, a.dims))}]"

    def indexed(self, a: Array, indices: Iterable[Operand]) -> str:
        return f"{self.array(a)}[{self.operands(indices)}]"


def _instr(n: _Names, instr: Instr) -> str:
    match instr:
        case Copy(dest=d, src=s):
            return f"{n.decl(d)} = copy {n.operand(s)}"
        case Op(dest=d, kind=k, args=args):
            return f"{n.decl(d)} = {k} {n.operands(args)}"
        case Elem(dest=d, array=a, indices=indices, checked=checked, unsafe=unsafe):
            mark = " unsafe" if unsafe else "" if checked else " unchecked"
            return f"{n.value(d)} = elem {n.indexed(a, indices)}{mark}"
        case Load(dest=d, elem=e):
            return f"{n.decl(d)} = load {n.value(e)}"
        case Store(elem=e, value=v):
            return f"store {n.value(e)}, {n.operand(v)}"
        case Check(index=i, size=size, low=low, high=high):
            side = "" if low and high else " low" if low else " high"
            return f"check {n.operand(i)}, {size}{side}"
        case Slot(dest=d, array=a, index=k):
            return f"{n.value(d)} = slot {n.array(a)}, {k}"
        case Address(dest=d, block=str() as block, offset=o):
            return f"{n.value(d)} = address {block}, {n.operand(o)}"
        case Address(dest=d, block=Value() as block, offset=o):
            return f"{n.value(d)} = address {n.operand(block)}, {n.operand(o)}"
        case Bank(dest=d, part=x, layout=layout):
            return f"{n.value(d)} = bank {n.operand(x)} of {', '.join(layout.blocks)}"
        case TableName(dest=d, index=x, layout=layout):
            return f"{n.value(d)} = table_name {n.operand(x)} of _a{layout.id}"
        case TextRead(dest=d, codes=codes, index=x):
            shown = ", ".join(map(str, codes))
            return f"{n.decl(d)} = text_read [{shown}], {n.operand(x)}"
        case Key(dest=d, name=name):
            return f"{n.value(d)} = key {n.operand(name)}"
        case CopyArray(dest=d, dest_indices=di, src=s, src_indices=si):
            return f"copy_array {n.indexed(d, di)}, {n.indexed(s, si)}"
        case Save(values=values, ret=ret) | Restore(values=values, ret=ret):
            word = "save" if isinstance(instr, Save) else "restore"
            items = [n.value(v) for v in values]
            items += [f"{n.array(a)}[..]" for a in instr.arrays]
            items += ["@ret"] if ret else []
            unchecked = (
                " unchecked" if isinstance(instr, Save) and not instr.checked else ""
            )
            return f"{word} {', '.join(items)}{unchecked}"
        case Call(dests=dests, function=f, args=args):
            call = f"call {f}({n.operands(args)})"
            if instr.tail:
                call = "tail " + call
            if not dests:
                return call
            names = ", ".join(
                n.decl(d) if isinstance(d, Value) else n.array_decl(d) for d in dests
            )
            return f"{names} = {call}"
        case Mindustry(dests=dests, name=name, args=args, effect=effect):
            text = f"mindustry {name}({n.operands(args)}) {effect}"
            if dests:
                text = f"{', '.join(n.decl(d) for d in dests)} = {text}"
            return text
    raise AssertionError(instr)


def _edge(n: _Names, edge: Edge) -> str:
    target = n.blocks[edge.target]
    return f"{target}({n.operands(edge.args)})" if edge.args else target


def _terminator(n: _Names, t: Terminator | None) -> str:
    match t:
        case Jump(edge=e):
            return f"jump {_edge(n, e)}"
        case Branch(cmp=c, left=a, right=b, then=then, otherwise=otherwise):
            return (
                f"branch {c} {n.operand(a)}, {n.operand(b)} "
                f"? {_edge(n, then)} : {_edge(n, otherwise)}"
            )
        case Return(values=values):
            return f"return {n.operands(values)}".rstrip()
        case End():
            return "end"
        case Unreachable():
            return "unreachable"
        case None:
            return "<no terminator>"
    raise AssertionError(t)


def print_function(f: Function) -> str:
    n = _Names()
    for i, b in enumerate(f.blocks):
        n.blocks[b] = f"b{i}"
    params = ", ".join(
        n.decl(p) if isinstance(p, Value) else n.array_decl(p) for p in f.params
    )
    results = ", ".join(str(r) for r in f.results)
    effects = " effects" if f.world_effects else ""
    if f.strategy is not None:
        effects += f" [{f.strategy}]"
    lines = [f"func {f.name}({params}) -> ({results}){effects} {{"]
    for b in f.blocks:
        label = n.blocks[b]
        if b.params:
            label += f"({', '.join(n.decl(p) for p in b.params)})"
        lines.append(f"{label}:")
        lines.extend(f"  {_instr(n, i)}" for i in b.instrs)
        lines.append(f"  {_terminator(n, b.terminator)}")
    lines.append("}")
    return "\n".join(lines)


def print_program(p: Program) -> str:
    parts = [print_function(f) for f in p.functions.values()]
    parts.append(print_function(p.main))
    return "\n\n".join(parts) + "\n"
