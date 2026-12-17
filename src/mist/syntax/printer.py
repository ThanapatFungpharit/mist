"""Render AST nodes as S-expressions, showing structure and grouping.

``a + b * c`` prints as ``(+ a (* b c))``. Intended for tests and debugging.
"""

from mist.numbers import Number
from mist.syntax import ast


def _type(t: ast.TypeExpr | int) -> str:
    match t:
        case int():
            return str(t)
        case ast.NamedType(name=name, args=()):
            return name
        case ast.NamedType(name=name, args=args):
            return f"{name}<{', '.join(map(_type, args))}>"
        case ast.RefType(inner=inner, mutable=mutable):
            return ("&mut " if mutable else "&") + _type(inner)
        case ast.UnitType():
            return "()"
    raise TypeError(f"not a type: {t!r}")


def _pattern(p: ast.Pattern) -> str:
    match p:
        case ast.WildcardPattern():
            return "_"
        case ast.LiteralPattern(value=value):
            return sexpr(value)
        case ast.VariantPattern(enum=enum, variant=variant):
            return f"{enum}::{variant}"
    raise TypeError(f"not a pattern: {p!r}")


def _block(b: ast.Block) -> str:
    parts = [sexpr(s) for s in b.statements]
    if b.tail is not None:
        parts.append(f"(tail {sexpr(b.tail)})")
    return ("(unsafe" if b.unsafe else "(block") + "".join(" " + p for p in parts) + ")"


def _number(value: Number) -> str:
    return repr(value)


def _chain(node: ast.Binary | ast.Call | ast.FieldAccess | ast.Index) -> str:
    """A binary operator, a call, a field access or an index, and the chain
    of them down its first operand, such as ``a + b + c`` or ``a.b[0].c()``.
    Chains can be any length (GRAMMAR.md D16), so they are walked in a
    loop: each link renders as a head, its first operand, then a tail."""
    heads: list[str] = []
    tails: list[str] = []
    first: ast.Expr = node
    while True:
        match first:
            case ast.Binary(op=op, left=left, right=right):
                heads.append(f"({op.value} ")
                tails.append(f" {sexpr(right)})")
                first = left
            case ast.Call(callee=callee, args=args):
                heads.append("(call ")
                tails.append("".join(" " + sexpr(a) for a in args) + ")")
                first = callee
            case ast.FieldAccess(target=target, name=name):
                heads.append("(. ")
                tails.append(f" {name})")
                first = target
            case ast.Index(target=target, index=index):
                heads.append("(index ")
                tails.append(f" {sexpr(index)})")
                first = target
            case _:
                break
    return "".join(heads) + sexpr(first) + "".join(reversed(tails))


def sexpr(node: ast.Node) -> str:
    """Render a node (expression, statement, declaration or program)."""
    match node:
        # Expressions.
        case ast.NumberLit(value=value):
            return _number(value)
        case ast.StringLit(value=value):
            return (
                '"'
                + value.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
                + '"'
            )
        case ast.BoolLit(value=value):
            return "true" if value else "false"
        case ast.NullLit():
            return "null"
        case ast.ConstantLit(name=name):
            return f"@{name}"
        case ast.UnitLit():
            return "()"
        case ast.Name(name=name):
            return name
        case ast.EnumVariant(enum=enum, variant=variant):
            return f"{enum}::{variant}"
        case ast.StructLit(name=name, fields=fields):
            inits = "".join(f" ({f.name} {sexpr(f.value)})" for f in fields)
            return f"(struct {name}{inits})"
        case ast.ArrayLit(elements=elements):
            return "(array" + "".join(" " + sexpr(e) for e in elements) + ")"
        case ast.ArrayRepeat(value=value, count=count):
            return f"(array-repeat {sexpr(value)} {count})"
        case ast.Unary(op=op, operand=operand):
            return f"({op.value} {sexpr(operand)})"
        case ast.Binary() | ast.Call() | ast.FieldAccess() | ast.Index():
            return _chain(node)
        case ast.Block():
            return _block(node)
        case ast.If(condition=c, then=t, otherwise=o):
            otherwise = "" if o is None else " " + sexpr(o)
            return f"(if {sexpr(c)} {_block(t)}{otherwise})"
        case ast.Bind(target=t, name=n, body=b, otherwise=o, release=r):
            rest = f" {_block(o)}" if o is not None else ""
            mode = "ubind-release" if r else "ubind"
            return f"({mode} {sexpr(t)} {n} {_block(b)}{rest})"
        case ast.While(condition=c, body=b):
            return f"(while {sexpr(c)} {_block(b)})"
        case ast.Repeat(body=b, condition=c):
            return f"(repeat {_block(b)} {sexpr(c)})"
        case ast.For(var=var, iterable=it, body=b):
            return f"(for {var} {sexpr(it)} {_block(b)})"
        case ast.Match(scrutinee=s, arms=arms):
            rendered = "".join(
                f" ({_pattern(a.pattern)} {sexpr(a.body)})" for a in arms
            )
            return f"(match {sexpr(s)}{rendered})"
        # Statements.
        case ast.Let(name=name, mutable=mutable, type=t, value=v):
            parts = ["let"] + (["mut"] if mutable else []) + [name]
            if t is not None:
                parts.append(f": {_type(t)}")
            if v is not None:
                parts.append(f"= {sexpr(v)}")
            return "(" + " ".join(parts) + ")"
        case ast.Assign(target=target, op=op, value=value):
            return f"({op.value} {sexpr(target)} {sexpr(value)})"
        case ast.Return(value=value):
            return "(return)" if value is None else f"(return {sexpr(value)})"
        case ast.Break():
            return "(break)"
        case ast.Continue():
            return "(continue)"
        case ast.ExprStmt(expr=expr):
            return f"(expr {sexpr(expr)})"
        # Declarations.
        case ast.Function():
            mods = ("public " if node.public else "") + (
                "inline " if node.inline else ""
            )
            params = " ".join(f"({p.name} {_type(p.type)})" for p in node.params)
            ret = _type(node.return_type) if node.return_type else "()"
            return f"({mods}func {node.name} ({params}) {ret} {_block(node.body)})"
        case ast.Struct(name=name, fields=fields, public=public):
            body = "".join(f" ({f.name} {_type(f.type)})" for f in fields)
            return f"({'public ' if public else ''}struct {name}{body})"
        case ast.Enum(name=name, variants=variants, public=public):
            body = "".join(" " + v for v in variants)
            return f"({'public ' if public else ''}enum {name}{body})"
        case ast.Link(name=name, block=block):
            return f"(link {name} {block})"
        case ast.Export(name=name, type=type_):
            return f"(export {name} {_type(type_)})"
        case ast.Remote(name=name, block=block, fields=fields):
            body = "".join(f" ({f.name} {_type(f.type)})" for f in fields)
            return f"(remote {name} {block}{body})"
        case ast.Program(body=body, attributes=attributes):
            return "\n".join(sexpr(n) for n in (*attributes, *body))
        case ast.Attribute(name=name, args=args):
            body = "".join(f" ({a.name} {a.value})" for a in args)
            return f"(#{name}{body})"
    raise TypeError(f"cannot print {type(node).__name__}")
