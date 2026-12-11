"""Long chains (GRAMMAR.md D16): left-associative operators, such as
``x + x + … + x``, and postfix links, such as ``a.f.f.….v`` or ``x[0][0]…``.

A chain is one nesting level however long it is, so the parser accepts any
length. The checker, the flow analysis, lowering and the S-expression printer
walk a chain without recursing down it, and SSA construction reads a variable
back through any number of blocks, such as an `and` chain's: these programs
used to exhaust Python's recursion limit at a few hundred terms. A valid field
chain is as long as its structs nest, so those nest as deep as declared.
Optimizing a long `and` or `or` chain takes time about linear in its length
(OPTIMIZE.md O9): the longest chains here took minutes before.
"""

import pytest
from test_codegen import emulated

from mist.codegen import CodegenError
from mist.compiler import compile_program
from mist.ir import lower_source
from mist.ir.interp import run
from mist.semantics import check_source
from mist.syntax import parse
from mist.syntax.printer import sexpr

LENGTHS = (300, 1_000, 3_000, 10_000)
SHORTER = (300, 1_000, 5_000)
"""For tests whose programs are slower to lower and run."""


def chain(n: int, op: str, term: str = "x") -> str:
    return f" {op} ".join([term] * n)


def printed(source: str) -> list[str]:
    """What the reference interpreter prints, unoptimized."""
    result = run(lower_source(source))
    assert result.ending == "end"
    return result.printed


def errors(source: str) -> list[tuple[str, int, int]]:
    return [(d.message, d.span.start, d.span.end) for d in check_source(source).errors]


@pytest.mark.parametrize("n", LENGTHS)
def test_arithmetic_chain(n: int) -> None:
    source = f"let x = 3;\nprint({chain(n, '+')});\nprint(x{' - 1' * n});"
    assert printed(source) == [str(3 * n), str(3 - n)]


@pytest.mark.parametrize("n", LENGTHS)
def test_mixed_precedence_chain(n: int) -> None:
    # `x * 2 + x * 2 + …`: a `+` chain whose operands are `*`, and `x | 1 ^ …`
    # mixes operators of one chain.
    source = (
        f"let x = 3;\nprint({chain(n, '+', 'x * 2')});\n"
        f"print(1{' + x - 2' * (n // 2)});"
    )
    assert printed(source) == [str(6 * n), str(1 + n // 2)]


@pytest.mark.parametrize("n", SHORTER)
def test_logical_chains(n: int) -> None:
    # As values, as an `if` condition, and with `and` under `or`: `t or f and
    # t and …` is `t or (f and t and …)`, and `f and t or f or …` is
    # `((f and t) or f) or …`.
    source = (
        "let t = @time >= 0;\nlet f = not t;\n"
        f"print({chain(n, 'and', 't')});\n"
        f"print({chain(n - 1, 'or', 'f')} or t);\n"
        f"if {chain(n, 'and', 't')} and f then {{ print(1); }} else {{ print(2); }}\n"
        f"print(f or f and {chain(n, 'and', 't')});\n"
        f"print(f and t{' or f' * n});"
    )
    assert printed(source) == ["true", "true", "2", "false", "false"]


@pytest.mark.parametrize("n", SHORTER)
def test_chain_evaluation_order(n: int) -> None:
    # Left to right, and `and` stops at the first false operand.
    terms = " + ".join(f"{{ print({k}); {k} }}" for k in range(1, n + 1))
    source = (
        f"print({terms});\n"
        "let t = @time >= 0;\nlet mut k = 0;\n"
        f"print(t{' and { k += 1; k < 7 }' * n});\n"
        "print(k);"
    )
    assert printed(source) == [
        *(str(k) for k in range(1, n + 1)),
        str(n * (n + 1) // 2),
        "false",
        "7",
    ]


@pytest.mark.parametrize("n", LENGTHS)
def test_chain_that_never_finishes(n: int) -> None:
    # An operand that returns: the operands after it are never lowered as
    # running code.
    source = (
        "func f(x: number) -> number {\n"
        f"  return {chain(n, '+')} + {{ return 1; }} + {chain(n, '+')};\n"
        "}\nprint(f(2));"
    )
    assert printed(source) == ["1"]


@pytest.mark.parametrize("n", (300, 3_000))
def test_long_block_chains(n: int) -> None:
    # Not a chain in the source, but the same chain of blocks: `x` is read
    # back through every `if` before the `print`.
    source = (
        "let t = @time >= 0;\nlet mut x = 1;\nlet y = 2;\n"
        + "if t then { x += 1; }\n" * n
        + "print(x);\nprint(y);"
    )
    assert printed(source) == [str(n + 1), "2"]


@pytest.mark.parametrize("n", LENGTHS)
def test_chain_errors(n: int) -> None:
    # Every operand is reported, at its own span, with no cascade (S15).
    stride = len("true + ")
    assert errors(f"print({chain(n, '+', 'true')});") == [
        ("'+' needs numbers, found a bool", 6 + k * stride, 10 + k * stride)
        for k in range(n)
    ]
    assert errors(f"let x = 3;\nprint({chain(n, 'and')});") == [
        ("'and' needs bools, found a number", 17 + k * 6, 18 + k * 6) for k in range(n)
    ]


@pytest.mark.parametrize("n", LENGTHS)
def test_range_in_a_chain(n: int) -> None:
    source = f"let x = 3;\nprint({chain(n, '+')}..{chain(n, '-')});"
    end = len(source) - 2
    assert errors(source) == [("'..' is only allowed in a 'for' header", 17, end)]
    source = f"let x = 3;\nfor i in {chain(n, '-')}..{chain(n, '+')} do {{ print(i); }}"
    assert errors(source) == []


@pytest.mark.parametrize("n", LENGTHS)
def test_chain_flow(n: int) -> None:
    # Initialization (S10): only the first read is reported, and an
    # assignment in an `and` operand might not run.
    source = f"let x: number;\nprint({chain(n, '+')});"
    assert errors(source) == [("variable 'x' is used before it is assigned", 21, 22)]
    source = (
        "let x: number;\nlet b = @time > 3;\n"
        f"print(b and {{ x = 1; true }} and {chain(n, 'and', 'b')} and x > 0);"
    )
    end = len(source) - len(" > 0);")
    assert errors(source) == [("variable 'x' may be unassigned here", end - 1, end)]


@pytest.mark.parametrize(
    ("n", "folds"),
    [(300, True), (1_000, True), (5_000, True), (300, False), (1_000, False)],
)
def test_chain_compiles(n: int, folds: bool) -> None:
    # The whole pipeline, checked in the emulator. With `@time`, which the
    # emulator takes to be 1, nothing folds and the program grows with the
    # chain: past the 1,000-instruction limit is a CodegenError, not a crash.
    x = "3" if folds else "@time"
    value = 3 if folds else 1
    source = f"let x = {x};\nprint({chain(n, '+')});\nprint(x{' - 1' * n});"
    if not folds and n > 300:
        with pytest.raises(CodegenError):
            compile_program(source)
        return
    program, output = compile_program(source)
    assert "".join(emulated(program, output.text).printed) == (
        f"{value * n}{value - n}"
    )


# Postfix chains: fields, indices and method calls.


def structs(n: int) -> str:
    """Structs ``S0`` … ``Sn``, each the field ``f`` of the one before; the
    last holds ``v: number``."""
    decls = [f"struct S{i} {{ f: S{i + 1} }}" for i in range(n)]
    return "\n".join([*decls, f"struct S{n} {{ v: number }}"]) + "\n"


def nested(n: int, value: str = "@time") -> str:
    """``structs(n)`` and a mutable ``a0: S0``, built from the inside out."""
    lets = [f"let a{n} = S{n} {{ v: {value} }};"]
    lets += [f"let mut a{i} = S{i} {{ f: a{i + 1} }};" for i in range(n - 1, -1, -1)]
    return structs(n) + "\n".join(lets) + "\n"


@pytest.mark.parametrize("n", SHORTER)
def test_field_chain(n: int) -> None:
    # Read, assign, compound-assign and borrow through the chain, directly
    # and through references.
    v = f"a0{'.f' * n}.v"
    source = nested(n, "2") + (
        f"print({v});\n{v} = 10;\nprint({v});\n{v} += 5;\nprint({v});\n"
        "func bump(x: &mut number) { *x += 100; }\n"
        f"bump(&mut {v});\nprint({v});\n"
        f"func get(s: &S0) -> number {{ return s{'.f' * n}.v; }}\n"
        "print(get(&a0));\n"
        f"func double(s: &mut S0) {{ s{'.f' * n}.v *= 2; }}\n"
        f"double(&mut a0);\nprint({v});"
    )
    assert printed(source) == ["2", "10", "15", "115", "115", "230"]


@pytest.mark.parametrize("n", (300, 1_000))
def test_field_chain_compiles(n: int) -> None:
    # The whole pipeline, in the emulator, where @time is 1.
    v = f"a0{'.f' * n}.v"
    program, output = compile_program(
        nested(n) + f"print({v});\n{v} += 5;\nprint({v});"
    )
    assert "".join(emulated(program, output.text).printed) == "16"


@pytest.mark.parametrize("n", (300, 1_000))
def test_mixed_postfix_chain(n: int) -> None:
    # Indices at both ends of a field chain, one of them computed at run
    # time, and a field halfway down.
    half = n // 2
    decls = [
        f"struct S{i} {{ f: S{i + 1}" + (", g: number }" if i == half else " }")
        for i in range(n)
    ]
    decls.append(f"struct S{n} {{ v: number, w: Array<number, 3> }}")
    lets = []
    for name, v, w in (("a", "@time", "[1, 2, 3]"), ("c", "5", "[4, 5, 6]")):
        lets.append(f"let {name}{n} = S{n} {{ v: {v}, w: {w} }};")
        lets += [
            f"let {name}{i} = S{i} {{ f: {name}{i + 1}"
            + (f", g: {i} }};" if i == half else " };")
            for i in range(n - 1, -1, -1)
        ]
    fs = ".f" * n
    source = "\n".join(
        [
            *decls,
            *lets,
            "let mut arr = [a0, c0];",
            f"print(arr[1]{fs}.v);",
            f"arr[1]{fs}.w[2] += 10;",
            f"print(arr[1]{fs}.w[2]);",
            f"print(arr[0]{fs}.w[2]);",
            f"print(arr[1]{'.f' * half}.g);",
            "func bump(x: &mut number) { *x += 100; }",
            f"bump(&mut arr[0]{fs}.v);",
            f"print(arr[0]{fs}.v);",
            "let i = floor(@time % 2);",
            f"print(arr[i]{fs}.w[i]);",
        ]
    )
    expected = ["5", "16", "3", str(half), "101", "5"]
    assert printed(source) == expected
    program, output = compile_program(source)
    assert emulated(program, output.text).printed == expected


@pytest.mark.parametrize("n", LENGTHS)
def test_postfix_chain_errors(n: int) -> None:
    # The first link that fails is reported, and none above it (S15).
    assert errors("let x = 3;\nprint(x" + ".a" * n + ");") == [
        ("a number has no fields", 17, 20)
    ]
    assert errors("let x = 3;\nprint(x" + "[0]" * n + ");") == [
        ("cannot index a number", 17, 21)
    ]
    assert errors("let x = 3;\nprint(x" + ".m()" * n + ");") == [
        ("only named functions can be called", 17, 20)
    ]
    # But every index is checked, at its own span.
    assert errors("let x = [1];\nprint(x" + "[true]" * n + ");") == [
        ("cannot index a number", 19, 32),
        *(
            ("an index must be a number, found a bool", 21 + 6 * k, 25 + 6 * k)
            for k in range(n)
        ),
    ]


@pytest.mark.parametrize("n", (300, 3_000))
def test_postfix_place_errors(n: int) -> None:
    v = ".f" * n + ".v"
    source = nested(n) + f"func copy(s: S0) -> S0 {{ return s; }}\ncopy(a0){v} = 1;"
    start = source.index("copy(a0)")
    assert errors(source) == [
        ("cannot assign to a part of a temporary value", start, start + 8 + len(v))
    ]
    source = nested(n) + f"func set(s: &S0) {{ s{v} = 1; }}"
    start = source.rindex("s.f")
    assert errors(source) == [
        (
            "cannot write through a shared reference '&'; the parameter must be '&mut'",
            start,
            start + 1 + len(v),
        )
    ]
    source = nested(n) + f"let b = a0;\nb{v} += 1;"
    start = source.rindex("b.f")
    assert errors(source) == [
        (
            "cannot assign to immutable variable 'b' (declare it with 'let mut')",
            start,
            start + 1 + len(v),
        )
    ]


@pytest.mark.parametrize("n", (300, 3_000))
def test_postfix_chain_flow(n: int) -> None:
    # A struct can't be moved out of a field however deep (S12), and a
    # chain on an unassigned variable reads it (S10).
    source = nested(n) + f"let s = a0{'.f' * n};"
    start = source.rindex("a0")
    assert errors(source) == [
        (
            "cannot move a field out of a struct; pass it by reference instead",
            start,
            start + 2 + 2 * n,
        )
    ]
    source = structs(n) + f"let a: S0;\nprint(a{'.f' * n}.v);"
    start = source.rindex("a.f")
    assert errors(source) == [
        ("variable 'a' is used before it is assigned", start, start + 1)
    ]


@pytest.mark.parametrize("n", (300, 3_000))
def test_long_struct_cycles(n: int) -> None:
    # Each cycle is reported once, at its first struct, and a long
    # chain of structs leading into a cycle reports nothing more.
    source = "\n".join(f"struct S{i} {{ f: S{(i + 1) % n} }}" for i in range(n))
    cycle = " -> ".join(f"S{i}" for i in [*range(n), 0])
    assert errors(source) == [
        (f"struct 'S0' contains itself ({cycle})", 0, source.index("\n"))
    ]
    source = (
        structs(n).replace(f"struct S{n} {{ v: number }}", f"struct S{n} {{ c: C0 }}")
        + "struct C0 { d: C1 }\nstruct C1 { d: C0 }"
    )
    start = source.index("struct C0")
    assert errors(source) == [
        ("struct 'C0' contains itself (C0 -> C1 -> C0)", start, start + 19)
    ]


@pytest.mark.parametrize("n", LENGTHS)
def test_printed_chains(n: int) -> None:
    # The S-expression printer walks chains in a loop too.
    (stmt,) = parse(f"x{' + x' * (n - 1)};").body
    assert sexpr(stmt) == "(expr " + "(+ " * (n - 1) + "x" + " x)" * (n - 1) + ")"
    (stmt,) = parse(f"a{'.b[0].c()' * n};").body
    assert sexpr(stmt) == (
        "(expr " + "(call (. (index (. " * n + "a" + " b) 0) c))" * n + ")"
    )
    (stmt,) = parse(f"f(1){'(x - 1)' * n};").body
    assert sexpr(stmt) == "(expr " + "(call " * (n + 1) + "f 1)" + " (- x 1))" * n + ")"


@pytest.mark.parametrize(
    ("op", "term", "printed"), [("and", "t", "1"), ("or", "f", "0")]
)
def test_long_logical_chain_compiles(op: str, term: str, printed: str) -> None:
    # Threading a long `and` or `or` chain moves an edge per term. Each used
    # to rebuild the dominator tree, quadratic in a chain's join, so this
    # took minutes; it now takes seconds (OPTIMIZE.md O9).
    n = 3_000
    source = (
        "let t = @time >= 0;\nlet f = not t;\n"
        f"print({chain(n, op, term)});\n"
        f"if {chain(n, op, term)} {op} f then {{ print(1); }} else {{ print(2); }}"
    )
    program, output = compile_program(source)
    # MLOG prints a bool as 1 or 0. Both conditions are false.
    assert "".join(emulated(program, output.text).printed) == printed + "2"
