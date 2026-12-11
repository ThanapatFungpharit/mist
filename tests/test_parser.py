import re
import sys
from collections.abc import Callable

import pytest

from mist.syntax import MistSyntaxError, ast, parse, parse_expr, sexpr
from mist.syntax.parser import MAX_EXPRESSION_DEPTH


def expr(source: str) -> str:
    return sexpr(parse_expr(source))


def program(source: str) -> str:
    return sexpr(parse(source))


# GRAMMAR.md §6.1: every level and associativity rule.
@pytest.mark.parametrize(
    ("source", "expected"),
    [
        # Left associativity at every left level.
        ("a or b or c", "(or (or a b) c)"),
        ("a and b and c", "(and (and a b) c)"),
        ("a | b | c", "(| (| a b) c)"),
        ("a ^ b ^ c", "(^ (^ a b) c)"),
        ("a & b & c", "(& (& a b) c)"),
        ("a << b >> c", "(>> (<< a b) c)"),
        ("a - b + c", "(+ (- a b) c)"),
        ("a / b * c % d", "(% (* (/ a b) c) d)"),
        # Right associativity of **.
        ("a ** b ** c", "(** a (** b c))"),
        # Levels, lowest to highest.
        ("a or b and c", "(or a (and b c))"),
        ("not a and b", "(and (not a) b)"),
        ("not a == b", "(not (== a b))"),
        ("a == b | c", "(== a (| b c))"),
        ("a | b ^ c", "(| a (^ b c))"),
        ("a ^ b & c", "(^ a (& b c))"),
        ("a & b << c", "(& a (<< b c))"),
        ("a << b + c", "(<< a (+ b c))"),
        ("a + b * c", "(+ a (* b c))"),
        ("a * -b", "(* a (- b))"),
        ("-a ** b", "(- (** a b))"),
        ("a ** b.c", "(** a (. b c))"),
        ("0..n - 1", "(.. 0 (- n 1))"),
        ("a..b or c", "(.. a (or b c))"),
        # Rules where levels interact.
        ("a & 1 == 0", "(== (& a 1) 0)"),
        ("x ** -y", "(** x (- y))"),
        ("*p.x", "(* (. p x))"),
        ("(*p).x", "(. (* p) x)"),
        ("-f(x)", "(- (call f x))"),
        # Prefix operators nest.
        ("- - x", "(- (- x))"),
        ("not not p", "(not (not p))"),
        ("&*p", "(& (* p))"),
        ("&mut x", "(&mut x)"),
        ("**p", "(* (* p))"),
        ("~x", "(~ x)"),
        # Postfix operators apply left to right.
        ("a.b[i](x)", "(call (index (. a b) i) x)"),
        ("f()(1, 2,)", "(call (call f) 1 2)"),
        # Parentheses override.
        ("(a + b) * c", "(* (+ a b) c)"),
        ("(a < b) == c", "(== (< a b) c)"),
    ],
)
def test_precedence(source: str, expected: str) -> None:
    assert expr(source) == expected


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("a < b < c", "cannot be chained"),
        ("a == b != c", "cannot be chained"),
        ("a..b..c", "cannot be chained"),
        ("a +", "expected an expression"),
        ("(a", "expected ')'"),
        ("f(a b)", "expected ')'"),
        ("[]", "at least one element"),
        ("[0; 0]", "at least 1"),
        ("[0; 1.5]", "whole number"),
        ("[0; n]", "expected 'number' for the array length"),
        ("[1, 2", "expected ']'"),
        ("[1 2]", "expected ']'"),
    ],
)
def test_expression_errors(source: str, message: str) -> None:
    with pytest.raises(MistSyntaxError, match=re.escape(message)):
        parse_expr(source)


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("42", "42"),
        ("1.5", "1.5"),
        ('"hi\\n"', '"hi\\n"'),
        ("true", "true"),
        ("false", "false"),
        ("@copper", "@copper"),
        ("()", "()"),
        ("x", "x"),
        ("State::Idle", "State::Idle"),
        ("Position { x: 1, y: 2 }", "(struct Position (x 1) (y 2))"),
        ("Position { x: 1, }", "(struct Position (x 1))"),
        ("Empty {}", "(struct Empty)"),
        ("{ 1 }", "(block (tail 1))"),
        ("{ f(); 1 }", "(block (expr (call f)) (tail 1))"),
        ("{ f(); }", "(block (expr (call f)))"),
        ("{}", "(block)"),
        ("[1, 2, 3]", "(array 1 2 3)"),
        ("[x,]", "(array x)"),
        ("[@copper, @lead]", "(array @copper @lead)"),
        ("[0; 4]", "(array-repeat 0 4)"),
        ("[a + 1; 2][0]", "(index (array-repeat (+ a 1) 2) 0)"),
        ("[[0; 2]; 3]", "(array-repeat (array-repeat 0 2) 3)"),
        ("[P { x: 1 }]", "(array (struct P (x 1)))"),
    ],
)
def test_primary_expressions(source: str, expected: str) -> None:
    assert expr(source) == expected


def test_if_else_chain() -> None:
    assert expr("if x < 0 then { 0 } else if x > 1 then { 1 } else { x }") == (
        "(if (< x 0) (block (tail 0)) (if (> x 1) (block (tail 1)) (block (tail x))))"
    )


def test_if_without_else() -> None:
    assert expr("if c then { f(); }") == "(if c (block (expr (call f))))"


def test_if_condition_may_contain_struct_literal() -> None:
    assert expr("if P { x: 1 }.x == 1 then { }") == (
        "(if (== (. (struct P (x 1)) x) 1) (block))"
    )


def test_loops() -> None:
    assert expr("while c do { f(); }") == "(while c (block (expr (call f))))"
    assert expr("repeat { f(); } until c") == "(repeat (block (expr (call f))) c)"
    assert expr("for i in 0..n do { }") == "(for i (.. 0 n) (block))"


def test_match() -> None:
    source = """match state {
        0 => idle(),
        -1 => back(),
        "s" => s(),
        true => t(),
        @copper => c(),
        State::Idle => { a(); }
        _ => stopped()
    }"""
    assert expr(source) == (
        "(match state (0 (call idle)) (-1 (call back)) "
        '("s" (call s)) (true (call t)) (@copper (call c)) '
        "(State::Idle (block (expr (call a)))) (_ (call stopped)))"
    )


def test_match_trailing_comma_and_empty() -> None:
    assert expr("match x { _ => 1, }") == "(match x (_ 1))"
    assert expr("match x { }") == "(match x)"


def test_match_scrutinee_is_not_a_struct_literal() -> None:
    assert expr("match state { _ => 1 }") == "(match state (_ 1))"
    assert expr("match (P { x: 1 }) { _ => 1 }") == "(match (struct P (x 1)) (_ 1))"
    # Inside a call in the scrutinee, struct literals are allowed again.
    assert expr("match f(P { x: 1 }) { _ => 1 }") == (
        "(match (call f (struct P (x 1))) (_ 1))"
    )


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("match x { a => 1 }", "'a' is not a pattern"),
        ("match x { 1 => a 2 => b }", "expected ','"),
        ("match x { - y => 1 }", "expected a number"),
        ("match x { (1) => 1 }", "expected a pattern"),
    ],
)
def test_match_errors(source: str, message: str) -> None:
    with pytest.raises(MistSyntaxError, match=re.escape(message)):
        parse_expr(source)


# Statements and semicolons (GRAMMAR.md §2, §5).


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("let x = 1;", "(let x = 1)"),
        ("let mut x: number = 1;", "(let mut x : number = 1)"),
        ("let x: bool;", "(let x : bool)"),
        ("let v: Array<number, 4>;", "(let v : Array<number, 4>)"),
        ("let v: Array<Array<number, 2>, 3>;", "(let v : Array<Array<number, 2>, 3>)"),
        ("let v: Array<Array<number, 2>>;", "(let v : Array<Array<number, 2>>)"),
        ("let v: Array<number, 4>= x;", "(let v : Array<number, 4> = x)"),
        ("let r: &mut &number;", "(let r : &mut &number)"),
        ("let u: ();", "(let u : ())"),
        (
            "let mut v: Array<number, 4> = [0; 4];",
            "(let mut v : Array<number, 4> = (array-repeat 0 4))",
        ),
        ("[1, 2][0];", "(expr (index (array 1 2) 0))"),
        ("match [1][0] { _ => 1 }", "(expr (match (index (array 1) 0) (_ 1)))"),
        ("x = 1;", "(= x 1)"),
        ("*p = *p + 1;", "(= (* p) (+ (* p) 1))"),
        ("p.x += 1;", "(+= (. p x) 1)"),
        ("a[i] -= 1;", "(-= (index a i) 1)"),
        ("x *= 2; x /= 2; x %= 2;", "(*= x 2)\n(/= x 2)\n(%= x 2)"),
        ("f();", "(expr (call f))"),
        ("repeat { } until c;", "(expr (repeat (block) c))"),
        (";;", ""),
    ],
)
def test_statements(source: str, expected: str) -> None:
    assert program(source) == expected


def test_control_statements() -> None:
    source = "func f() { while c do { break; continue; } return; }"
    assert program(source) == (
        "(func f () () (block (expr (while c (block (break) (continue)))) (return)))"
    )


def test_return_with_value() -> None:
    assert program("func f() -> number { return 1; }") == (
        "(func f () number (block (return 1)))"
    )


def test_block_like_statements_need_no_semicolon() -> None:
    source = (
        "if c then { } while c do { } for i in 0..1 do { } match x { _ => 1 } { } f();"
    )
    assert program(source) == (
        "(expr (if c (block)))\n(expr (while c (block)))\n"
        "(expr (for i (.. 0 1) (block)))\n(expr (match x (_ 1)))\n"
        "(expr (block))\n(expr (call f))"
    )


def test_block_like_statement_ends_at_its_brace() -> None:
    # `if c then { } - 1` is a statement followed by `-1`, not a subtraction.
    assert program("func f() -> number { if c then { } - 1 }") == (
        "(func f () number (block (expr (if c (block))) (tail (- 1))))"
    )


def test_block_like_tail() -> None:
    assert program("func f() -> number { if c then { 1 } else { 2 } }") == (
        "(func f () number (block (tail (if c (block (tail 1)) (block (tail 2))))))"
    )


def test_block_like_with_semicolon_is_not_the_tail() -> None:
    assert program("func f() { if c then { }; }") == (
        "(func f () () (block (expr (if c (block)))))"
    )


def test_block_like_operand_needs_parentheses() -> None:
    assert program("let x = (if c then { 1 } else { 2 }) + 1;") == (
        "(let x = (+ (if c (block (tail 1)) (block (tail 2))) 1))"
    )


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("let x = 1", "expected ';'"),
        ("x = 1", "expected ';'"),
        ("f()", "expected ';'"),
        ("repeat { } until c", "expected ';'"),
        ("func f() { let x = 1 }", "expected ';'"),
        ("func f() { return 1 }", "expected ';'"),
        ("func f() { break }", "expected ';'"),
        ("func f() { a b }", "expected ';'"),
        ("let x;", "needs a type annotation or a value"),
        ("1 = x;", "invalid assignment target"),
        ("f() = x;", "invalid assignment target"),
        ("a = b = c;", "expected ';'"),
        ("func f() { 1", "or '}' to end the block, found end of file"),
        ("func f() { if c then { }", "expected '}' to close the block"),
        ("}", "expected an expression"),
    ],
)
def test_statement_errors(source: str, message: str) -> None:
    with pytest.raises(MistSyntaxError, match=re.escape(message)):
        parse(source)


# Declarations (GRAMMAR.md §4).


def test_functions() -> None:
    source = """
        func add(a: number, b: number,) -> number { a + b }
        public func get() -> number { 42 }
        inline func id(x: number) -> number { x }
        public inline func both() { }
        func inspect(value: &number) { print(*value) }
    """
    assert program(source) == (
        "(func add ((a number) (b number)) number (block (tail (+ a b))))\n"
        "(public func get () number (block (tail 42)))\n"
        "(inline func id ((x number)) number (block (tail x)))\n"
        "(public inline func both () () (block))\n"
        "(func inspect ((value &number)) () (block (tail (call print (* value)))))"
    )


def test_structs_and_enums() -> None:
    source = """
        struct Position { x: number, y: number, }
        public struct Empty {}
        enum State { Idle, Running, Finished }
        public enum Never {}
    """
    assert program(source) == (
        "(struct Position (x number) (y number))\n"
        "(public struct Empty)\n"
        "(enum State Idle Running Finished)\n"
        "(public enum Never)"
    )


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("inline public func f() { }", "expected 'func' after 'inline'"),
        ("public let x = 1;", "expected 'func', 'struct' or 'enum'"),
        ("inline struct S { }", "expected 'func' after 'inline'"),
        ("func f(x) { }", "expected ':'"),
        ("func f() -> { }", "expected an identifier for a type"),
        ("struct S { x }", "expected ':'"),
        ("enum E { A: number }", "expected '}'"),
        ("type S { x: number }", "expected ';'"),
        ("let v: Array<number, 1.5>;", "whole numbers"),
        ("let v: Array<number;", "expected '>'"),
    ],
)
def test_declaration_errors(source: str, message: str) -> None:
    with pytest.raises(MistSyntaxError, match=re.escape(message)):
        parse(source)


def test_top_level_order_is_preserved() -> None:
    tree = parse("let a = 1; func f() { } let b = 2;")
    assert [type(n) for n in tree.body] == [ast.Let, ast.Function, ast.Let]


def test_spans_cover_nodes() -> None:
    source = "let total = a + b * c;"
    (stmt,) = parse(source).body
    assert isinstance(stmt, ast.Let)
    assert source[stmt.span.start : stmt.span.end] == source
    value = stmt.value
    assert value is not None
    assert source[value.span.start : value.span.end] == "a + b * c"
    assert isinstance(value, ast.Binary)
    assert source[value.right.span.start : value.right.span.end] == "b * c"


def test_error_location() -> None:
    with pytest.raises(MistSyntaxError) as info:
        parse("let x = 1;\nlet y = ;")
    assert (info.value.span.line, info.value.span.column) == (2, 9)


def test_spans_do_not_affect_equality() -> None:
    assert parse_expr("a+b") == parse_expr("a  +  b")
    assert parse_expr("a + b") == ast.Binary(
        op=ast.BinaryOp.ADD, left=ast.Name(name="a"), right=ast.Name(name="b")
    )


def test_deep_nesting_is_a_syntax_error() -> None:
    source = "(" * 1000 + "1" + ")" * 1000
    with pytest.raises(MistSyntaxError, match="nested too deeply"):
        parse_expr(source)
    with pytest.raises(MistSyntaxError, match="nested too deeply"):
        parse(f"let x = {source};")


def _pad(levels: int) -> tuple[str, str]:
    """Parentheses that add ``levels`` levels around an expression."""
    return "(" * levels, ")" * levels


def _block_in_expr(k: int) -> str:
    # The value is level 1; each `-{ … }` adds the operand, the block and the
    # block's tail. (A tail starting with `{` would be a block-like statement.)
    steps, extra = divmod(k - 1, 3)
    lp, rp = _pad(extra)
    return "y = " + "-{ " * steps + lp + "z" + rp + " }" * steps + ";"


def _double_deref(k: int) -> str:
    # The statement's expression is level 1; `**` adds two, `*` one.
    steps, extra = divmod(k - 1, 2)
    return "*" * extra + "**" * steps + "z;"


def _mixed(k: int) -> str:
    # The condition is level 1; each step adds an argument, an element, a
    # field, an operand and a parenthesized expression.
    steps, extra = divmod(k - 1, 5)
    lp, rp = _pad(extra)
    inner = "f([S { a: -(" * steps + lp + "z" + rp + ")}])" * steps
    return f"if {inner} then {{}}"


# Sources whose deepest level, ``k``, starts at the only `z` (or `Z` in a
# type), for each way the grammar nests (GRAMMAR.md D16).
NESTINGS: dict[str, Callable[[int], str]] = {
    "parentheses": lambda k: "(" * (k - 1) + "z" + ")" * (k - 1) + ";",
    "call arguments": lambda k: "f(" * (k - 1) + "z" + ")" * (k - 1) + ";",
    "indices": lambda k: "a[" * (k - 1) + "z" + "]" * (k - 1) + ";",
    "array elements": lambda k: "[" * (k - 1) + "z" + "]" * (k - 1) + ";",
    "array repeats": lambda k: "[" * (k - 1) + "z" + "; 2]" * (k - 1) + ";",
    "struct fields": lambda k: "S { a: " * (k - 1) + "z" + " }" * (k - 1) + ";",
    "blocks in expressions": _block_in_expr,
    "statement blocks": lambda k: "{ " * (k - 1) + "z" + " }" * (k - 1),
    "if conditions": lambda k: "if " * k + "z" + " then {}" * k,
    "if bodies": lambda k: "if c then { " * (k - 1) + "z" + " }" * (k - 1),
    "else if": lambda k: "if c then {} else " * (k - 1) + "{ z }",
    "while conditions": lambda k: "while " * k + "z" + " do {}" * k,
    "for iterables": lambda k: "for i in " * k + "z" + " do {}" * k,
    "repeat conditions": lambda k: "repeat {} until " * (k - 2) + "(z);",
    "match scrutinees": lambda k: "match " * k + "z" + " {}" * k,
    "match arms": lambda k: "match x { _ => " * (k - 1) + "(z)" + " }" * (k - 1),
    "ubind targets": lambda k: "ubind " * k + "z" + " as u {}" * k,
    "return values": lambda k: "return " + "(" * (k - 1) + "z" + ")" * (k - 1) + ";",
    "assigned values": lambda k: "a = " + "-" * (k - 1) + "z;",
    "negation": lambda k: "-" * (k - 1) + "z;",
    "borrows": lambda k: "&mut " * (k - 1) + "z;",
    "double dereference": _double_deref,
    "not": lambda k: "not " * (k - 1) + "z;",
    "not after and": lambda k: "a and " + "not " * (k - 1) + "z;",
    "power": lambda k: "a ** " * (k - 1) + "z;",
    "reference types": lambda k: "let a: " + "&" * (k - 1) + "Z = 1;",
    "type arguments": lambda k: "let a: " + "A<" * (k - 1) + "Z" + ">" * (k - 1) + ";",
    "parameter types": lambda k: "func f(a: " + "&mut " * (k - 1) + "Z) {}",
    "mixed": _mixed,
}


def _rejection(source: str) -> MistSyntaxError:
    with pytest.raises(MistSyntaxError) as info:
        parse(source)
    return info.value


@pytest.mark.parametrize("make", NESTINGS.values(), ids=NESTINGS.keys())
def test_nesting_limit_boundary(make: Callable[[int], str]) -> None:
    parse(make(MAX_EXPRESSION_DEPTH))
    source = make(MAX_EXPRESSION_DEPTH + 1)
    error = _rejection(source)
    assert f"the limit is {MAX_EXPRESSION_DEPTH} levels" in str(error)
    # The explicit limit fired, at the level past it: not Python's recursion
    # limit, which would report wherever the parser happened to be.
    leaf = "Z" if "Z" in source else "z"
    assert error.span.start == source.index(leaf)


def _deepened[T](frames: int, fn: Callable[[], T]) -> T:
    return fn() if frames == 0 else _deepened(frames - 1, fn)


@pytest.mark.parametrize("make", NESTINGS.values(), ids=NESTINGS.keys())
def test_nesting_limit_leaves_stack_headroom(make: Callable[[int], str]) -> None:
    """The limit fits well within Python's default recursion limit.

    A caller 150 frames deep can still parse at the limit, and is still told
    of the limit rather than running out of stack past it. That is what makes
    pure Python behave as the mypyc build, which uses no Python frames.
    """
    assert sys.getrecursionlimit() == 1000
    source = make(MAX_EXPRESSION_DEPTH)
    _deepened(150, lambda: parse(source))
    error = _deepened(150, lambda: _rejection(make(MAX_EXPRESSION_DEPTH + 1)))
    assert "the limit is" in str(error)


def test_nesting_limit_counts_nesting_not_length() -> None:
    """Levels close when their expression ends (GRAMMAR.md D16)."""
    deep = "(" * 127 + "z" + ")" * 127 + ";"
    parse(deep * 3)  # each statement starts again from level 0
    for joined in [
        " and ".join(["not a"] * 300),
        " + ".join(["-a"] * 300),
        " + ".join(["a ** b"] * 300),
        ", ".join(["(" * 120 + "a" + ")" * 120] * 5),
    ]:
        parse(f"f({joined});")
    # Left-associative chains and precedence levels are not nesting.
    parse("y = " + " + ".join(["a"] * 2000) + ";")
    parse("y = a .. b or c and d == e | f ^ g & h << i + j * k ** l;")
    parse("if c then {} " + "else if c then {} " * 126 + "else {}")


def test_nesting_limit_on_huge_input() -> None:
    error = _rejection("y = " + "(" * 100_000 + "1" + ")" * 100_000 + ";")
    # The value is level 1, so level 129 starts after the 128th `(`.
    assert error.span.start == len("y = ") + MAX_EXPRESSION_DEPTH
