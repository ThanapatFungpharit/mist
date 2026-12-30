//! The syntax tree, as S-expressions (GRAMMAR.md).

use mist::source::Diagnostic;
use mist::syntax::ast::{ExprKind, Program, StmtKind, TopLevel};
use mist::syntax::parser::MAX_EXPRESSION_DEPTH;
use mist::syntax::{parse, parse_expr, printer};

use crate::{assert_each, assert_rejected, docs};

fn expr(source: &str) -> String {
    printer::expr(&parse_expr(source).unwrap_or_else(|e| panic!("{source}: {e}")))
}

fn program(source: &str) -> String {
    printer::program(&parse(source).unwrap_or_else(|e| panic!("{source}: {e}")))
}

/// Every Mist example in the specs parses. Several are fragments, which is
/// fine: parsing checks syntax only.
#[test]
fn examples_in_the_specs_parse() {
    for file in ["DOCS.md", "GRAMMAR.md", "SEMANTICS.md", "MINDUSTRY.md"] {
        let blocks = docs::blocks(file, "mist");
        assert!(!blocks.is_empty(), "{file}");
        for (line, source) in blocks {
            if let Err(e) = parse(&source) {
                panic!("{file}:{line}: {e}\n{source}");
            }
        }
    }
}

// GRAMMAR.md §6.1: every level and associativity rule.
const PRECEDENCE: &[(&str, &str)] = &[
    // Left associativity at every left level.
    ("a or b or c", "(or (or a b) c)"),
    ("a and b and c", "(and (and a b) c)"),
    ("a | b | c", "(| (| a b) c)"),
    ("a ^ b ^ c", "(^ (^ a b) c)"),
    ("a & b & c", "(& (& a b) c)"),
    ("a << b >> c", "(>> (<< a b) c)"),
    ("a - b + c", "(+ (- a b) c)"),
    ("a / b * c % d", "(% (* (/ a b) c) d)"),
    // Right associativity of **.
    ("a ** b ** c", "(** a (** b c))"),
    // Levels, lowest to highest.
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
    // Rules where levels interact.
    ("a & 1 == 0", "(== (& a 1) 0)"),
    ("x ** -y", "(** x (- y))"),
    ("*p.x", "(* (. p x))"),
    ("(*p).x", "(. (* p) x)"),
    ("-f(x)", "(- (call f x))"),
    // Prefix operators nest.
    ("- - x", "(- (- x))"),
    // `--` is an error only at the end (D10).
    ("a--b", "(- a (- b))"),
    ("not not p", "(not (not p))"),
    ("&*p", "(& (* p))"),
    ("&mut x", "(&mut x)"),
    ("**p", "(* (* p))"),
    ("~x", "(~ x)"),
    // `!` is `not` on the level of the other prefix operators (D9).
    ("!a == b", "(== (not a) b)"),
    ("a == !b", "(== a (not b))"),
    ("!a and !!b", "(and (not a) (not (not b)))"),
    ("!a != b", "(!= (not a) b)"),
    ("not !a", "(not (not a))"),
    // Postfix operators apply left to right.
    ("a.b[i](x)", "(call (index (. a b) i) x)"),
    ("f()(1, 2,)", "(call (call f) 1 2)"),
    // Parentheses override.
    ("(a + b) * c", "(* (+ a b) c)"),
    ("(a < b) == c", "(== (< a b) c)"),
];

const PRIMARY: &[(&str, &str)] = &[
    ("42", "42"),
    ("1.5", "1.5"),
    (r#""hi\n""#, r#""hi\n""#),
    ("true", "true"),
    ("false", "false"),
    ("@copper", "@copper"),
    ("()", "()"),
    ("x", "x"),
    ("State::Idle", "State::Idle"),
    ("Position { x: 1, y: 2 }", "(struct Position (x 1) (y 2))"),
    ("Position { x: 1, }", "(struct Position (x 1))"),
    ("Position { x, y: 2 }", "(struct Position (x x) (y 2))"),
    ("Position { y: 2, x }", "(struct Position (y 2) (x x))"),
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
    ("[0; W * H]", "(array-repeat 0 (* W H))"),
    ("match x { A => 1, _ => 2 }", "(match x (A 1) (_ 2))"),
    ("[[0; 2]; 3]", "(array-repeat (array-repeat 0 2) 3)"),
    ("[P { x: 1 }]", "(array (struct P (x 1)))"),
    // Block-like expressions.
    (
        "if x < 0 { 0 } else if x > 1 { 1 } else { x }",
        "(if (< x 0) (block (tail 0)) (if (> x 1) (block (tail 1)) (block (tail x))))",
    ),
    ("if c { f(); }", "(if c (block (expr (call f))))"),
    (
        "if (P { x: 1 }).x == 1 { }",
        "(if (== (. (struct P (x 1)) x) 1) (block))",
    ),
    ("while c { f(); }", "(while c (block (expr (call f))))"),
    (
        "repeat { f(); } until c",
        "(repeat (block (expr (call f))) c)",
    ),
    ("for i in 0..n { }", "(for i (.. 0 n) (block))"),
    ("for i in 0..=n { }", "(for i (..= 0 n) (block))"),
    (
        "for i in n - 1..0 step -k { }",
        "(for i (.. (- n 1) 0) (step (- k)) (block))",
    ),
    (
        "for step in step step step { }",
        "(for step step (step step) (block))",
    ),
    ("for i, x in a { }", "(for i x a (block))"),
    (
        r#"match state {
            0 => idle(),
            -1 => back(),
            "s" => s(),
            true => t(),
            @copper => c(),
            State::Idle => { a(); }
            _ => stopped()
        }"#,
        r#"(match state (0 (call idle)) (-1 (call back)) ("s" (call s)) (true (call t)) (@copper (call c)) (State::Idle (block (expr (call a)))) (_ (call stopped)))"#,
    ),
    ("match x { _ => 1, }", "(match x (_ 1))"),
    // Alternatives, ranges and conditions (D14).
    (
        "match x { 1 | -2 | A => 1, 0..5 | 7..=N | ..-3 | ..=-1 | 9.. => 2, S::A | S::B if a | b => 3, _ if c => 4, _ => 5 }",
        "(match x (1 | -2 | A 1) (0..5 | 7..=N | ..-3 | ..=-1 | 9.. 2) (S::A | S::B (if (| a b)) 3) (_ (if c) 4) (_ 5))",
    ),
    ("match x { }", "(match x)"),
    // A match scrutinee is not a struct literal, but may hold one.
    ("match state { _ => 1 }", "(match state (_ 1))"),
    (
        "match (P { x: 1 }) { _ => 1 }",
        "(match (struct P (x 1)) (_ 1))",
    ),
    (
        "match f(P { x: 1 }) { _ => 1 }",
        "(match (call f (struct P (x 1))) (_ 1))",
    ),
    // Neither is what comes before another block (D31).
    ("if a { b }", "(if a (block (tail b)))"),
    (
        "if a == b { c } else if S::A { d } else { e }",
        "(if (== a b) (block (tail c)) (if S::A (block (tail d)) (block (tail e))))",
    ),
    (
        "if (P { x: 1 }).f([Q { x }]) { a }",
        "(if (call (. (struct P (x 1)) f) (array (struct Q (x x)))) (block (tail a)))",
    ),
    (
        "if { P { x: 1 } } { a }",
        "(if (block (tail (struct P (x 1)))) (block (tail a)))",
    ),
    (
        "if a { P { x: 1 } }",
        "(if a (block (tail (struct P (x 1)))))",
    ),
    ("while a { b(); }", "(while a (block (expr (call b))))"),
    ("for x in a { b(); }", "(for x a (block (expr (call b))))"),
    (
        "for x in 9..n step k { }",
        "(for x (.. 9 n) (step k) (block))",
    ),
    (
        "if a { x: while b { } }",
        "(if a (block (tail (while x: b (block)))))",
    ),
];

#[test]
fn expressions() {
    assert_each(PRECEDENCE, |(source, tree)| expr(source) == tree);
    assert_each(PRIMARY, |(source, tree)| expr(source) == tree);
}

const EXPRESSION_ERRORS: &[(&str, &str)] = &[
    ("a && b", "Mist has no '&&': use 'and'"),
    ("a < 1 || !b", "Mist has no '||': use 'or'"),
    ("a and b&&c", "Mist has no '&&': use 'and'"),
    ("a | | b", "to close the closure's parameters"),
    ("a < b < c", "cannot be chained"),
    ("a == b != c", "cannot be chained"),
    ("a..b..c", "cannot be chained"),
    ("a +", "expected an expression"),
    ("(a", "expected ')'"),
    ("f(a b)", "expected ')'"),
    ("if a b", "expected '{' after the 'if' condition, found 'b'"),
    (
        "while a b",
        "expected '{' after the 'while' condition, found 'b'",
    ),
    (
        "for x in a b",
        "expected '{' after the 'for' header, found 'b'",
    ),
    ("if a then { }", "after the 'if' condition, found 'then'"),
    ("for x in a do { }", "after the 'for' header, found 'do'"),
    ("if P { x: 1 }.f() { }", "needs parentheses"),
    ("while a == m::P { x: 1 } { }", "needs parentheses"),
    ("for x in P { x: 1 }.a { }", "needs parentheses"),
    ("match P { x: 1 } { }", "needs parentheses"),
    // What newcomers write (D5, D9, D27).
    ("big<number>(1, 2)", "'::' before the '<': 'big::<…>'"),
    ("Vec<number, 8>::new()", "'::' before the '<': 'Vec::<…>'"),
    ("Vec<Array<number, 2>>::new()", "'::' before the '<'"),
    ("a < b > (c)", "cannot be chained"),
    ("f(7 // 2)", "expected ')'"),
    ("[]", "at least one element"),
    ("[0; ]", "expected an expression"),
    ("[1, 2", "expected ']'"),
    ("[1 2]", "expected ']'"),
    ("match x { 1 => a 2 => b }", "expected ','"),
    ("match x { - y => 1 }", "expected a number"),
    ("match x { (1) => 1 }", "two parts"),
    ("match x { 1 | => 1 }", "expected a pattern"),
    ("match x { .. => 1 }", "'..' alone matches everything"),
    (
        "match x { 1..= => 1 }",
        "expected the last number after '..='",
    ),
    (
        "match x { 1..S::A => 1 }",
        "expected '=>' after the pattern",
    ),
    (
        "match x { 1 if a, _ => 1 }",
        "expected '=>' after the arm's condition",
    ),
];

#[test]
fn expression_errors() {
    assert_rejected(EXPRESSION_ERRORS, parse_expr);
}

// Statements and semicolons (GRAMMAR.md §2, §5).

const STATEMENTS: &[(&str, &str)] = &[
    ("let x = 1;", "(let x = 1)"),
    ("let mut x: number = 1;", "(let mut x : number = 1)"),
    ("let x: bool;", "(let x : bool)"),
    ("let v: Array<number, 4>;", "(let v : Array<number, 4>)"),
    (
        "let v: Array<Array<number, 2>, 3>;",
        "(let v : Array<Array<number, 2>, 3>)",
    ),
    (
        "let v: Array<Array<number, 2>>;",
        "(let v : Array<Array<number, 2>>)",
    ),
    (
        "let v: Array<number, 4>= x;",
        "(let v : Array<number, 4> = x)",
    ),
    ("let r: &mut &number;", "(let r : &mut &number)"),
    ("let u: ();", "(let u : ())"),
    (
        "let mut v: Array<number, 4> = [0; 4];",
        "(let mut v : Array<number, 4> = (array-repeat 0 4))",
    ),
    ("[1, 2][0];", "(expr (index (array 1 2) 0))"),
    (
        "match [1][0] { _ => 1 }",
        "(expr (match (index (array 1) 0) (_ 1)))",
    ),
    ("x = 1;", "(= x 1)"),
    ("*p = *p + 1;", "(= (* p) (+ (* p) 1))"),
    ("p.x += 1;", "(+= (. p x) 1)"),
    ("a[i] -= 1;", "(-= (index a i) 1)"),
    ("x *= 2; x /= 2; x %= 2;", "(*= x 2)\n(/= x 2)\n(%= x 2)"),
    (
        "x **= 2; x &= 2; x |= 2; x ^= 2; x <<= 2; x >>= 2;",
        "(**= x 2)\n(&= x 2)\n(|= x 2)\n(^= x 2)\n(<<= x 2)\n(>>= x 2)",
    ),
    (
        "let v: Array<Array<number, 2>>= x;",
        "(let v : Array<Array<number, 2>> = x)",
    ),
    ("f();", "(expr (call f))"),
    ("repeat { } until c;", "(expr (repeat (block) c))"),
    (
        "a: repeat { b: while c { break a; } } until c;",
        "(expr (repeat a: (block (tail (while b: c (block (break a))))) c))",
    ),
    (
        "a: for i in 0..1 { continue a; }",
        "(expr (for a: i (.. 0 1) (block (continue a))))",
    ),
    (";;", ""),
    (
        "func f() { while c { break; continue; } return; }",
        "(func f () () (block (expr (while c (block (break) (continue)))) (return)))",
    ),
    (
        "func f() -> number { return 1; }",
        "(func f () number (block (return 1)))",
    ),
    // Block-like statements need no semicolon.
    (
        "if c { } while c { } for i in 0..1 { } match x { _ => 1 } { } f();",
        "(expr (if c (block)))\n(expr (while c (block)))\n(expr (for i (.. 0 1) (block)))\n(expr (match x (_ 1)))\n(expr (block))\n(expr (call f))",
    ),
    // An assignment as a body is a block of that one statement (D50).
    (
        "match x { 1 => s += 1, _ => (a, b) = (b, a) }",
        "(expr (match x (1 (block (+= s 1))) (_ (block (=(tuple a b) (tuple b a))))))",
    ),
    (
        "f(|x| t = x, 1);",
        "(expr (call f (closure ((x _)) (block (= t x))) 1))",
    ),
    // They end at their brace: this isn't a subtraction.
    (
        "func f() -> number { if c { } - 1 }",
        "(func f () number (block (expr (if c (block))) (tail (- 1))))",
    ),
    (
        "func f() -> number { if c { 1 } else { 2 } }",
        "(func f () number (block (tail (if c (block (tail 1)) (block (tail 2))))))",
    ),
    // With a semicolon, one isn't the tail.
    (
        "func f() { if c { }; }",
        "(func f () () (block (expr (if c (block)))))",
    ),
    (
        "let x = (if c { 1 } else { 2 }) + 1;",
        "(let x = (+ (if c (block (tail 1)) (block (tail 2))) 1))",
    ),
    // Declarations (GRAMMAR.md §4).
    (
        "func add(a: number, b: number,) -> number { a + b }",
        "(func add ((a number) (b number)) number (block (tail (+ a b))))",
    ),
    (
        "func get() -> number { 42 }",
        "(func get () number (block (tail 42)))",
    ),
    (
        "func id(x: number) -> number { x }",
        "(func id ((x number)) number (block (tail x)))",
    ),
    (
        "func inspect(value: &number) { print(*value) }",
        "(func inspect ((value &number)) () (block (tail (call print (* value)))))",
    ),
    (
        "struct Position { x: number, y: number, }",
        "(struct Position (x number) (y number))",
    ),
    ("struct Empty {}", "(struct Empty)"),
    (
        "enum State { Idle, Running, Finished }",
        "(enum State Idle Running Finished)",
    ),
    ("enum Never {}", "(enum Never)"),
    (
        "enum State { Idle = 1, Running, Failed = -1 }",
        "(enum State (Idle 1) Running (Failed -1))",
    ),
    ("const A = 1 + 2;", "(const A = (+ 1 2))"),
    (
        "const N: number = 4; let v: Array<bool, N>;",
        "(const N : number = 4)\n(let v : Array<bool, N>)",
    ),
    // `impl` (D24).
    (
        "impl P { func new() -> P { P { } } func f(&self, n: number,) { } func g(&mut self,) { } func h(self) { } }",
        "(impl P (func new () P (block (tail (struct P)))) (func f ((self &P) (n number)) () (block)) (func g ((self &mut P)) () (block)) (func h ((self P)) () (block)))",
    ),
    ("impl P { }", "(impl P)"),
    (
        "p.a[0].f(1).g(); P::new(2);",
        "(expr (call (. (call (. (index (. p a) 0) f) 1) g)))\n(expr (call P::new 2))",
    ),
    // Defaults (D25).
    (
        "func f(a: number, b: number = 1 + 2) { }",
        "(func f ((a number) (b number = (+ 1 2))) () (block))",
    ),
    // Tuples (D26).
    (
        "let (a, mut b, _): (number, bool, ()) = (1, true, ());",
        "(let (a mut b _) : (number, bool, ()) = (tuple 1 true ()))",
    ),
    ("t.0.1 = t.10.x;", "(= (. (. t 0) 1) (. (. t 10) x))"),
    ("f((1, 2,), (3));", "(expr (call f (tuple 1 2) 3))"),
    // Type parameters (D27).
    (
        "func f<T, const N>(x: Array<T, N>) -> T { x[0] }",
        "(func f<T, const N> ((x Array<T, N>)) T (block (tail (index x 0))))",
    ),
    ("struct S<T,> { x: T }", "(struct S<T> (x T))"),
    (
        "impl S<T, N> { func f<U>(&self, x: U) {} }",
        "(impl S<T, N> (func f<U> ((self &S<T, N>) (x U)) () (block)))",
    ),
    ("f::<number, 3>(1);", "(expr (call f<number, 3> 1))"),
    (
        "S::<Array<number, 2>>::new();",
        "(expr (call S<Array<number, 2>>::new))",
    ),
    (
        "S::<number>::of::<bool>(1);",
        "(expr (call S<number>::of<bool> 1))",
    ),
    ("S::of::<bool>(1);", "(expr (call S::of<bool> 1))"),
    // Modules (D28).
    (
        "import shapes; let a: shapes::Point = shapes::Point { x: 1 };",
        "(import shapes)\n(let a : shapes::Point = (struct shapes::Point (x 1)))",
    ),
    ("export func f() {}", "(export (func f () () (block)))"),
    (
        "import lib/a/shapes; import ../../common/shapes as other; shapes::f(); let o: other::T = other::T::N;",
        "(import lib/a/shapes)\n(import ../../common/shapes as other)\n(expr (call lib/a/shapes::f))\n(let o : ../../common/shapes::T = ../../common/shapes::T::N)",
    ),
    (
        "import s; s::f::<number>(s::S::<bool>::new(), s::E::A, s::N);",
        "(import s)\n(expr (call s::f<number> (call s::S<bool>::new) s::E::A s::N))",
    ),
    // Closures (D29).
    ("go(|| x);", "(expr (call go (closure () x)))"),
    (
        "go(|x, y: number| x | y, 1);",
        "(expr (call go (closure ((x _) (y number)) (| x y)) 1))",
    ),
    (
        "go(|x| -> number { return x; });",
        "(expr (call go (closure ((x _)) -> number (block (return x)))))",
    ),
    (
        "func f(g: func(number, &T) -> bool, h: func()) {}",
        "(func f ((g func(number, &T) -> bool) (h func())) () (block))",
    ),
    // `self` is a name everywhere else.
    ("let self = 1;", "(let self = 1)"),
];

#[test]
fn statements_and_declarations() {
    assert_each(STATEMENTS, |(source, tree)| program(source) == tree);
}

const STATEMENT_ERRORS: &[(&str, &str)] = &[
    ("let x = 1", "expected ';'"),
    ("x = 1", "expected ';'"),
    ("f(7 // 2);", "'//' starts a comment"),
    ("let a = 7 // 2;\nf(a);", "use 'div_floor(a, b)'"),
    (
        "let a = f(b) // (c + 1) * 2;\nf(a);",
        "use 'div_floor(a, b)'",
    ),
    ("if a // 2 == 1 {\n b(); }", "use 'div_floor(a, b)'"),
    // Comments that say something.
    ("let a = 7 // One.\nf(a);", "expected ';'"),
    ("let a = 7 // 2 entries\nf(a);", "expected ';'"),
    ("let a = 7 // a (b)\nf(a);", "expected ';'"),
    ("let a = 7 // (one)\nf(a);", "expected ';'"),
    ("let a = 7 // floor(b);\nf(a);", "use 'div_floor(a, b)'"),
    ("let a = 7 // 2\nf(a);", "use 'div_floor(a, b)'"),
    ("let a = 7 // -2;\nf(a);", "use 'div_floor(a, b)'"),
    ("a //= 2;\nf(a);", "use 'a = div_floor(a, b)'"),
    ("let a = @links- 1;", "put a space before it: '@links -'"),
    ("let a = @links-@time;", "put a space before it: '@links -'"),
    ("let a = @links-(1);", "put a space before it: '@links -'"),
    (
        "let a = s.f<number>(1);",
        "or call it by its type, as in 'Type::f::<…>(…)'",
    ),
    (
        "let a = s.f<number, 2>(1);",
        "a method called with '.' takes no type",
    ),
    (
        "let a = s.f::<number, 2>(1);",
        "a method called with '.' takes no type",
    ),
    (
        "let a = Q<number> { x: 1 };",
        "a struct literal takes no type arguments",
    ),
    (
        "let a = Q<number, 2> { x: 1 };",
        "a struct literal takes no type arguments",
    ),
    (
        "f(Q<number, 2> { x: 1 });",
        "a struct literal takes no type arguments",
    ),
    ("if a { } elif (b) { }", "use 'else if'"),
    ("if a { } elif (b) and c { }", "use 'else if'"),
    (
        "var (a, b) = (1, 2);",
        "as in 'let (a, mut b) = …', not 'var'",
    ),
    (
        "func f() { if a { 1 } else { 2 } | 1 }",
        "with the '|' after it",
    ),
    (
        "let x = big<number, 2>(1);",
        "'::' before the '<': 'big::<…>'",
    ),
    ("f(big<Array<number, 2>, 2>(a));", "'big::<…>'"),
    ("return m::big<number, 2>(1);", "'m::big::<…>'"),
    ("print(a<b, c>(d + ));", "expected an expression"),
    ("var x = 1;", "not 'var'"),
    ("if a { } elif b { }", "Mist has no 'elif': use 'else if'"),
    ("let x = if a { 1 } elsif not b { 2 };", "use 'else if'"),
    (
        "func f() { if a { 1 } else { 2 } + 1 }",
        "to use its value with the '+' after it, put parentheses around the 'if'",
    ),
    ("{ 1 } / 2;", "put parentheses around the block"),
    ("f()", "expected ';'"),
    ("repeat { } until c", "expected ';'"),
    ("func f() { let x = 1 }", "expected ';'"),
    ("func f() { return 1 print(1); }", "expected ';'"),
    ("func f() { loop { continue print(1); } }", "expected ';'"),
    ("func f() { a b }", "expected ';'"),
    ("let x;", "needs a type annotation or a value"),
    ("1 = x;", "invalid assignment target"),
    ("f() = x;", "invalid assignment target"),
    ("a = b = c;", "expected ';'"),
    ("func f() { 1", "or '}' to end the block, found end of file"),
    ("func f() { if c { }", "expected '}' to close the block"),
    ("}", "expected an expression"),
    (
        "export func f() { } public func g() { }",
        "Mist has no 'public': write 'export'",
    ),
    ("public let x = 1;", "Mist has no 'public': write 'export'"),
    ("public func f() { }", "Mist has no 'public'"),
    ("export public func f() { }", "Mist has no 'public'"),
    ("impl P { public func f() { } }", "Mist has no 'public'"),
    ("func f() { public func g() { } }", "Mist has no 'public'"),
    // The words of other languages.
    ("fn f() { }", "declared with 'func', not 'fn'"),
    ("export fn f() { }", "declared with 'func', not 'fn'"),
    ("function f() { }", "declared with 'func', not 'function'"),
    ("impl P { def f() { } }", "declared with 'func', not 'def'"),
    ("func f() { fn g() { } }", "declared with 'func', not 'fn'"),
    ("i++;", "Mist has no '++': use '+= 1'"),
    ("i--;", "Mist has no '--': use '-= 1'"),
    ("func f() { i-- }", "Mist has no '--': use '-= 1'"),
    // Names for types.
    (
        "type A = B; type B = Array<A, 2>; let x: A = 1; print(x);",
        "type 'A' stands for itself",
    ),
    (
        "type P<T> = (T, T); let x: P = (1, 2); print(x.0);",
        "'P<T>' takes 1 type argument(s), but 0 were given",
    ),
    (
        "type P = (number, number); let x: P<number> = (1, 2); print(x.0);",
        "'P' does not take type arguments",
    ),
    (
        "type P<T> = (T, T); let x: P<3> = (1, 2); print(x.0);",
        "'T' of 'P' stands for a type, not for 3",
    ),
    (
        "type P = (number, number); let x = P { x: 1 }; print(1);",
        "'P' stands for (number, number), which is no struct",
    ),
    // A generic one too, which leaves the parts open.
    (
        "type P<T> = (T, T); let x = P { x: 1 }; print(1);",
        "'P' stands for (T, T), which is no struct or enum",
    ),
    (
        "type Q<T> = (T, T); type P<T> = Q<T>; let x = P { }; print(1);",
        "'P' stands for (T, T), which is no struct or enum",
    ),
    (
        "type P<T, const N> = (T, Array<T, N>); print(P { x: 1 }.x);",
        "'P' stands for (T, Array<T, N>), which is no struct or enum",
    ),
    (
        "struct S<T> { x: T } type A = S<number>; let x = A { x: 1 }; print(x.x);",
        "has its own name: 'S { … }'",
    ),
    (
        "struct S<T> { x: T } impl S<T> { func new(x: T) -> S<T> { S { x: x } } } type A<T> = S<T>; print(A::new(1).x);",
        "write what 'A' leaves open",
    ),
    (
        "func f() { type A = number; } f();",
        "'type' starts a declaration",
    ),
    // Declarations inside of others.
    (
        "if c { func g() { } }",
        "'func' starts a declaration, which goes at the top level or in a function",
    ),
    ("func f() { struct S { } }", "'struct' starts a declaration"),
    ("if c { import a; }", "'import' starts a declaration"),
    (
        "export job: number;",
        "declared with 'expose', as in 'expose job: number;'",
    ),
    (
        "export link a = message1;",
        "expected 'func', 'struct', 'enum', 'const', 'type' or 'trait' after 'export', found 'link'",
    ),
    (
        "export impl S { }",
        "the functions of an exported type are exported with it",
    ),
    (
        "import shapes::area;",
        "expected ';' after the import, found '::'",
    ),
    ("import a/../b;", "'..' only goes at the start of a path"),
    ("import ..;", "expected '/' after '..', found ';'"),
    (
        "import ../;",
        "expected an identifier for the module to import",
    ),
    (
        "import a/;",
        "expected an identifier for the module to import",
    ),
    (
        "import /a;",
        "expected an identifier for the module to import",
    ),
    (
        "import a as;",
        "expected an identifier for the module's name in this file",
    ),
    (
        "import a as b/c;",
        "expected ';' after the import, found '/'",
    ),
    ("let import = 1;", "found 'import'"),
    (
        "a: f();",
        "expected 'while', 'repeat', 'loop' or 'for' after a label",
    ),
    (
        "let mut a = 1; (a, 2) = (2, 3);",
        "invalid assignment target",
    ),
    (") = 2;", "expected an expression, found ')'"),
    (
        "f(a: 1, 2);",
        "an argument without a name can't follow one with a name",
    ),
    ("let mut a = 1; (a,) = 2;", "expected two places or more"),
    ("let mut a = 1; (a, _) += (2, 3);", "found '_'"),
    ("for i, in a { }", "for the element"),
    ("const A;", "expected '=' after the constant's name"),
    ("const A = 1", "expected ';' after the constant"),
    ("func f() { const A = 1; }", "outside of functions"),
    // The compiler decides what is inlined (D7).
    ("inline func f() { }", "Mist has no 'inline': leave it out"),
    ("export inline func f() { }", "Mist has no 'inline'"),
    ("inline export func f() { }", "Mist has no 'inline'"),
    ("inline fn f() { }", "Mist has no 'inline'"),
    (
        "impl P { inline func f(&self) { } }",
        "Mist has no 'inline'",
    ),
    (
        "impl P { overload inline func f(&self) { } }",
        "Mist has no 'inline'",
    ),
    (
        "impl P { inline overload func f(&self) { } }",
        "Mist has no 'inline'",
    ),
    (
        "impl P { inline operator -(&self) -> P { P { } } }",
        "Mist has no 'inline'",
    ),
    ("trait T { inline func f(&self); }", "Mist has no 'inline'"),
    ("func f() { inline func g() { } }", "Mist has no 'inline'"),
    ("func f(x) { }", "expected ':'"),
    ("func f() -> { }", "expected an identifier for a type"),
    ("struct S { x }", "expected ':'"),
    // `impl` (D24).
    ("func f(a: number =) { }", "expected an expression"),
    ("let (a, b);", "expected '=' after the names"),
    ("let t = (1,);", "a tuple has at least two parts"),
    ("let t: (number) = 1;", "a tuple has at least two parts"),
    ("t.01;", "expected the number of a part"),
    ("t.0x1;", "expected the number of a part"),
    ("t.1e3;", "expected the number of a part"),
    ("func f<>() {}", "expected a type parameter, found '>'"),
    (
        "func f<1>() {}",
        "expected an identifier for a type parameter",
    ),
    ("enum E<T> { A }", "only if its variants hold values"),
    (
        "struct S<const N> {} impl S<const N> {}",
        "'const' is written where the type is declared",
    ),
    (
        "let f: Array<func(), 2> = g;",
        "a function type can only be the type of a parameter, a 'let' or a result",
    ),
    (
        "func f(g: func() = h) {}",
        "a parameter that is a function has no default",
    ),
    ("go(|x);", "to close the closure's parameters"),
    ("go(|x| -> number x);", "expected '{' to open a block"),
    ("impl { }", "expected an identifier for the type"),
    ("impl P;", "expected '{' to open the 'impl' block"),
    (
        "impl P { x: number }",
        "expected 'func', 'operator', 'const' or '}' in an 'impl' block",
    ),
    ("impl P { func f()", "expected '{'"),
    (
        "impl P { func f(&self) { }",
        "expected 'func', 'operator', 'const' or '}' in an 'impl' block",
    ),
    ("public impl P { }", "Mist has no 'public'"),
    ("func f() { impl P { } }", "'impl' starts a declaration"),
    (
        "func f(self) { }",
        "'self' is the first parameter of a function in an 'impl' block",
    ),
    ("func f(self: number) { }", "'self' is the first parameter"),
    (
        "impl P { func f(self: P) { } }",
        "'self' is the first parameter",
    ),
    (
        "impl P { func f(a: number, &self) { } }",
        "'self' is the first parameter",
    ),
    (
        "impl P { func f(&self, &mut self) { } }",
        "'self' is the first parameter",
    ),
    ("impl P { func f(&self a: number) { } }", "expected ')'"),
    ("enum E { A: number }", "expected '}'"),
    (
        "enum E { A = N }",
        "expected the variant's number, found 'N'",
    ),
    ("type S { x: number }", "expected '=' after the type's name"),
    ("let v: Array<number, 1.5>;", "whole numbers"),
    ("let v: Array<number;", "expected '>'"),
];

#[test]
fn statement_and_declaration_errors() {
    assert_rejected(STATEMENT_ERRORS, parse);
}

/// A `)` where type arguments start closes nothing.
#[test]
fn a_parenthesis_that_closes_nothing_in_type_arguments() {
    for (source, start) in [
        ("let v: Vec<)", 11),
        ("func f(a: Array<)", 16),
        ("let a: Array<number, );", 21),
    ] {
        let e = parse(source).unwrap_err();
        let expected = "expected an identifier for a type, found ')'";
        assert_eq!((&*e.message, e.span.start), (expected, start), "{source}");
    }
}

#[test]
fn top_level_order_is_preserved() {
    let tree = parse("let a = 1; func f() { } let b = 2;").unwrap();
    let items: Vec<bool> = tree
        .body
        .iter()
        .map(|node| matches!(node, TopLevel::Item(_)))
        .collect();
    assert_eq!(items, [false, true, false]);
}

#[test]
fn spans_cover_nodes() {
    let source = "let total = a + b * c;";
    let tree = parse(source).unwrap();
    let stmt = tree.statements().next().unwrap();
    assert_eq!(&source[stmt.span.start..stmt.span.end], source);
    let StmtKind::Let(l) = &stmt.kind else {
        panic!("a let");
    };
    let value = l.value.as_ref().unwrap();
    assert_eq!(&source[value.span.start..value.span.end], "a + b * c");
    let ExprKind::Binary { right, .. } = &value.kind else {
        panic!("a sum");
    };
    assert_eq!(&source[right.span.start..right.span.end], "b * c");
    let error = parse("let x = 1;\nlet y = ;").unwrap_err();
    assert_eq!((error.span.line, error.span.column), (2, 9));
}

// The nesting limit (GRAMMAR.md D16).

/// A way the grammar nests, by the deepest level.
type Nesting = fn(usize) -> String;

fn around(open: &str, inner: &str, close: &str, levels: usize) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

/// Sources whose deepest level, `k`, starts at the only `z` (or `Z` in a
/// type).
const NESTINGS: &[(&str, Nesting)] = &[
    ("parentheses", |k| around("(", "z", ")", k - 1) + ";"),
    ("call arguments", |k| around("f(", "z", ")", k - 1) + ";"),
    ("indices", |k| around("a[", "z", "]", k - 1) + ";"),
    ("array elements", |k| around("[", "z", "]", k - 1) + ";"),
    ("array repeats", |k| around("[", "z", "; 2]", k - 1) + ";"),
    ("struct fields", |k| {
        around("S { a: ", "z", " }", k - 1) + ";"
    }),
    ("blocks in expressions", |k| {
        // The value is level 1; each `-{ … }` adds the operand, the block and
        // the block's tail. (A tail starting with `{` would be a block-like
        // statement.)
        let inner = around("(", "z", ")", (k - 1) % 3);
        format!("y = {};", around("-{ ", &inner, " }", (k - 1) / 3))
    }),
    ("statement blocks", |k| around("{ ", "z", " }", k - 1)),
    ("if conditions", |k| around("if ", "z", " {}", k)),
    ("if bodies", |k| around("if c { ", "z", " }", k - 1)),
    ("else if", |k| "if c {} else ".repeat(k - 1) + "{ z }"),
    ("while conditions", |k| around("while ", "z", " {}", k)),
    ("for iterables", |k| around("for i in ", "z", " {}", k)),
    ("repeat conditions", |k| {
        "repeat {} until ".repeat(k - 2) + "(z);"
    }),
    ("match scrutinees", |k| around("match ", "z", " {}", k)),
    ("match arms", |k| {
        around("match x { _ => ", "(z)", " }", k - 1)
    }),
    ("ubind targets", |k| around("ubind ", "z", " as u {}", k)),
    ("return values", |k| {
        format!("return {};", around("(", "z", ")", k - 1))
    }),
    ("assigned values", |k| {
        format!("a = {}z;", "-".repeat(k - 1))
    }),
    ("negation", |k| "-".repeat(k - 1) + "z;"),
    ("borrows", |k| "&mut ".repeat(k - 1) + "z;"),
    ("double dereference", |k| {
        // The statement's expression is level 1; `**` adds two, `*` one.
        "*".repeat((k - 1) % 2) + &"**".repeat((k - 1) / 2) + "z;"
    }),
    ("not", |k| "not ".repeat(k - 1) + "z;"),
    ("!", |k| "!".repeat(k - 1) + "z;"),
    ("not after and", |k| {
        format!("a and {}z;", "not ".repeat(k - 1))
    }),
    ("power", |k| "a ** ".repeat(k - 1) + "z;"),
    ("reference types", |k| {
        format!("let a: {}Z = 1;", "&".repeat(k - 1))
    }),
    ("type arguments", |k| {
        format!("let a: {};", around("A<", "Z", ">", k - 1))
    }),
    ("parameter types", |k| {
        format!("func f(a: {}Z) {{}}", "&mut ".repeat(k - 1))
    }),
    ("mixed", |k| {
        // The condition is level 1; each step adds an argument, an element, a
        // field, an operand and a parenthesized expression.
        let inner = around("(", "z", ")", (k - 1) % 5);
        let steps = around("f([S { a: -(", &inner, ")}])", (k - 1) / 5);
        format!("if {steps} {{}}")
    }),
];

fn parse_error(source: &str) -> Diagnostic {
    parse(source).expect_err("too deep")
}

#[test]
fn the_nesting_limit_is_exact() {
    for (name, make) in NESTINGS {
        if let Err(e) = parse(&make(MAX_EXPRESSION_DEPTH)) {
            panic!("{name}: {e}");
        }
        let source = make(MAX_EXPRESSION_DEPTH + 1);
        let error = parse_error(&source);
        assert!(
            error.message.contains("the limit is 128 levels"),
            "{name}: {error}"
        );
        // It is reported at the level past it.
        let leaf = source.find('Z').or_else(|| source.find('z'));
        assert_eq!(Some(error.span.start), leaf, "{name}");
    }
}

#[test]
fn the_nesting_limit_counts_nesting_not_length() {
    let ok = |source: &str| {
        let parsed: Result<Program, _> = parse(source);
        assert!(parsed.is_ok(), "{:.60}…: {}", source, parsed.unwrap_err());
    };
    // Each statement starts again from level 0.
    ok(&(around("(", "z", ")", 127) + ";").repeat(3));
    for joined in [
        vec!["not a"; 300].join(" and "),
        vec!["-a"; 300].join(" + "),
        vec!["a ** b"; 300].join(" + "),
        [&*around("(", "a", ")", 120); 5].join(", "),
    ] {
        ok(&format!("f({joined});"));
    }
    // Left-associative chains and precedence levels are not nesting.
    ok(&format!("y = {};", vec!["a"; 2000].join(" + ")));
    ok("y = a .. b or c and d == e | f ^ g & h << i + j * k ** l;");
    ok(&format!(
        "if c {{}} {}else {{}}",
        "else if c {} ".repeat(126)
    ));
}

#[test]
fn the_nesting_limit_holds_on_huge_input() {
    let error = parse_error(&format!("y = {};", around("(", "1", ")", 100_000)));
    // The value is level 1, so level 129 starts after the 128th `(`.
    assert_eq!(error.span.start, "y = ".len() + MAX_EXPRESSION_DEPTH);
}

/// Where the program means something without what is after the `//`, as only a
/// division would be written (GRAMMAR.md D9).
#[test]
fn a_lost_divisor_is_a_warning() {
    let places = |source: &str| -> Vec<(usize, usize)> {
        let warnings = parse(source).unwrap().warnings;
        warnings
            .iter()
            .map(|w| (w.span.line, w.span.column))
            .collect()
    };
    for (source, place) in [
        ("let a = 7 // 2\n  + 1;", (1, 11)),
        ("let a = 1;\nlet b = a // (a + 1);\n  - 2;", (2, 11)),
        ("print(7 // 2\n);", (1, 9)),
        ("let a = 7 // 2\n;", (1, 11)),
    ] {
        assert_eq!(places(source), [place], "{source}");
    }
    for source in [
        "let a = 7; // 2",
        "let a = 7 // tiles\n  + 1;",
        "let a = 7 // 2 tiles\n  + 1;",
        "let a = 7 // the width (in tiles)\n  + 1;",
        "let a = [1, // 0\n  2 // 1\n];",
        "let a = \"7 // 2\" == \"\"\n  or true;",
        "let a = 7 /* 2 */\n  + 1;",
    ] {
        assert_eq!(places(source), [], "{source}");
    }
}
