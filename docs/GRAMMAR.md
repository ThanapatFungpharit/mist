# Mist — Grammar

This document is the formal grammar of Mist. It says only what can be **written**; [SEMANTICS.md](SEMANTICS.md) says what it means. To learn the language, read the [guide](guide/language-basics.md).

Each design choice is a numbered **Decision D*n***, which the parser's errors and the code cite. §9 lists them.

Notation is EBNF:

| Notation      | Meaning                          |
|---------------|----------------------------------|
| `"x"`         | Literal token                    |
| `A B`         | Sequence                         |
| `A \| B`      | Choice                           |
| `[ A ]`       | Optional                         |
| `{ A }`       | Zero or more                     |
| `( A )`       | Grouping                         |
| `UPPER`       | Token produced by the lexer (§1) |

---

## 1. Lexical structure

### 1.1 Whitespace and comments

Spaces, tabs, carriage returns and newlines separate tokens and are otherwise ignored. Line breaks have no meaning: statements end with `;` (§2).

**Decision D1: comments.** `//` starts a comment that runs to the end of the line. `/* … */` is a block comment and does not nest. `#` starts none: an error for it names `//`.

### 1.2 Identifiers and keywords

```ebnf
IDENT = ( letter | "_" ) { letter | digit | "_" } ;   (* not a keyword *)
letter = "A"…"Z" | "a"…"z" ;
digit  = "0"…"9" ;
```

A lone `_` is the wildcard token `"_"`, not an identifier.

**Reserved keywords:**

```text
and       as        break     const     continue  else      enum
export    false     for       func      if        impl      import
in        let       match     mut       not       null      or
public    repeat    return    struct    true      ubind     unsafe
until     while
```

**Decision D46: words that are also names.** `link`, `expose`, `remote`, `type` (D42) and `trait` (D44) start a declaration only where a name follows them, and `processors` (D30) only before a `{`. Two names in a row mean nothing else, so each is a name anywhere else: `let link = 1;`. The same goes for `loop` (D39), `draw` (D47), `overload` (D48), `operator` (D49), `step` (D13) and `release` (§5), in their own places.

Type names such as `number`, `bool`, `str`, `Item` and `Array` are **not** keywords. They are ordinary identifiers resolved during name resolution. `public` is reserved only so that using it is an error that names `export` (SEMANTICS.md S16).

### 1.3 Literals

```ebnf
NUMBER = dec_number | hex_number | bin_number ;
dec_number = digits [ "." digits ] [ exponent ] ;
exponent   = ( "e" | "E" ) [ "+" | "-" ] digits ;
digits     = digit { digit | "_" } ;
hex_number = "0x" hex_digit { hex_digit | "_" } ;
bin_number = "0b" ( "0" | "1" ) { "0" | "1" | "_" } ;

STRING = '"' { string_char | escape } '"' ;
FORMAT = 'f"' { format_char | escape | "{{" | "}}" | "{" expr "}" } '"' ;   (* D35; format_char: a string_char but '{' and '}' *)
escape = '\n' | '\"' | '\\' ;
(* string_char: any character except '"', '\', newline or carriage return *)
```

- **Decision D2: number literals.** Decimal with an optional fraction and exponent, hex `0x`, binary `0b`, and `_` as a digit separator. A literal must start with a digit (`.5` is not a literal), and there is no literal sign: `-1` is unary minus applied to `1`. All number literals have type `number`. One past the largest number, about 1.8e308, is an error.
- **Decision D35: f-strings.** `f"{n} items"` has parts between braces, each an expression, and stands for the texts and the values in order: `print(f"{n} of {MAX}")` is `print(n, " of ", MAX)` (SEMANTICS.md S36). The `f` stands right before the quote, so a variable `f` is still a name. `{{` and `}}` are the two braces themselves, and the escapes are those of other strings. A part is any expression, with strings and f-strings in it too, but it ends on the line it starts on. A `}` that closes nothing and an empty part, `{}`, are errors. There are no formats, such as `{n:2}`: MLOG prints a number in one way only. In `f"{a // b}"` the rest of the line is a comment (D1), and the error says so.

```mist
let stock = 40;
print(f"stock: {stock}, half: {stock / 2}");
print(f"{{a brace}}");
```

- **Decision D3: string literals.** Mist uses MLOG's escapes: `\n` for a newline, `\"` for a quote and `\\` for a backslash. The quote and backslash escapes are confirmed in game (`set result "f\"\\."`). Escapes are emitted to MLOG unchanged. A backslash followed by any other character is a syntax error, and a string cannot span lines.
- `true` and `false` are keyword literals of type `bool`.

### 1.4 Content and builtin constants

```ebnf
AT_IDENT = "@" ( letter | digit ) { letter | digit | "-" } ;
```

**Decision D4: Mindustry constants.** Constants are written as in MLOG: `@copper`, `@water`, `@poly`, `@router`, `@sharded`, and builtins such as `@time`. The name decides the type (`Item`, `Liquid`, `UnitType`, `Block`, `Team`, …) during type checking, using the content of the target game (DOCS §5.5). The lexer only recognizes the shape.

### 1.5 Operators and punctuation

```text
+   -   *   /   %   **          arithmetic
==  !=  <   <=  >   >=          comparison
&   |   ^   ~   <<  >>          bitwise (& is also borrow; * is also deref)
!                               not (also written `not`, D9)
=   +=  -=  *=  /=  %=  **=     assignment
<<= >>= &=  ^=  |=
->  =>  ..  ..= .   ,   :   ::  ;
(   )   {   }   [   ]   #[                 #[ is kept for attributes (D17)
```

`//` always starts a comment (D1), so integer division is the intrinsic `div_floor(a, b)` instead (D9). An error that comes of `a // b` says so. Where the program means something without the `b`, as when the next line goes on with `+ 1`, it is a warning, if the comment reads as code: a number, or something that ends as code does.

The lexer always takes the longest operator it can, so `**` is one token and `<=` is one token.

---

## 2. Statement termination

**Decision D5: mandatory semicolons, as in Rust.** Every statement ends with `;`, with three exceptions:

1. **A block's final expression** has no `;`. It is the block's value. Adding `;` turns it into a statement, and the block's value becomes `()`.
2. **An expression statement made of a block-like expression** needs no `;`. Block-like expressions are blocks, `unsafe` blocks, `if`, `match`, `while`, `for`, `loop`, `ubind` and `draw`. Without `;`, such a statement must have type `()`.
3. **A `return`, `break` or `continue` at the end of a block** needs no `;`: `if done { return }`. Nothing comes after it, so it makes no difference.

`repeat … until c` is **not** block-like, because it ends with the expression `c`. As a statement it needs `;`.

Rule 2 has a consequence. A statement that **starts** with a block-like expression ends at that expression's closing `}`. So `if c { … } - 1` is the statement `if c { … }` followed by `-1`, not a subtraction. To use a block-like expression as an operand at the start of a statement, wrap it in parentheses. After the `}`, `|x|` and `||` start a closure (D29), as where a function ends with the one that it gives.

Declarations are not statements, and go outside of functions and blocks (D6), but for a `func` in another (D41). Those that end with a `}` (`func`, `struct`, `enum`, `impl`, `remote`, `processors`) take no `;`; the others (`const`, `link`, `expose`, `import`) end with one (§3).

Extra `;` are allowed and ignored, so `;;` is fine.

---

## 3. Program structure

```ebnf
program = { item | statement | ";" } ;
item    = [ "export" ] ( function | struct_decl | enum_decl | const_decl | type_decl | trait_decl )
        | impl_block | link_decl | expose_decl | remote_decl | processors_decl | import ;
import      = "import" { ".." "/" } { IDENT "/" } IDENT [ "as" IDENT ] ";" ;
const_decl  = "const" IDENT [ ":" type ] "=" expr ";" ;
link_decl   = "link" IDENT "=" IDENT ";" ;
expose_decl = "expose" IDENT ":" type ";" ;
remote_decl = "remote" IDENT "=" IDENT "{" [ field { "," field } [ "," ] ] "}" ;   (* fields without defaults *)
processors_decl = "processors" "{" [ processor { "," processor } [ "," ] ] "}" ;
processor       = IDENT ":" ( IDENT | NUMBER ) ;
```

`link`, `expose` and `remote` declare a linked block, a variable other processors reach by name, and a linked processor's variables (MINDUSTRY.md W1, W6, W7). The block after `=` is a name ending in digits, such as `processor2`.

**Decision D6: top-level statements.** Statements such as `let a = square(3);` may stand at the top level. They form the program's entry point and run in order, once per processor cycle. Functions and types can be declared anywhere at the top level and are visible throughout the file. A top-level statement follows the same `;` rules as one in a block. There is no final-expression exception at the top level. A declaration in a function or a block is a syntax error that says where it goes.

**Decision D20: `expose`, not `export`.** A variable that other processors reach is declared with `expose`: it exposes the variable to them, and exports nothing from the file. `export` is for other files of the same program (D28). An error for `export job: number;` names `expose`. An error for `public` and `pub` names `export`, and one for `use` names `import`.

**Decision D28: modules.** `import shapes;` lets a file use what the file `shapes.mist` exports: the declarations that have `export` before them. They are called by the module's name, `shapes::area(&p)`, `shapes::Point`, `shapes::Kind::Dot` and `shapes::UNIT`, wherever a name of the file itself could stand. A path starts with one module at most, so `shapes::` can only be followed by what `shapes` declares itself. The functions of a type go with it, so an `impl` block isn't exported on its own. `import` and `export` are keywords. What a module may hold is up to SEMANTICS.md S30.

```mist
import shapes;

let p = shapes::Point { x: 3, y: 4 };
print(shapes::area(&p));
```

with, in `shapes.mist`:

```mist
export struct Point { x: number, y: number }

export func area(p: &Point) -> number {
    p.x * p.y
}
```

- **A path says which folder the file is in:** `import lib/shapes;` is `lib/shapes.mist`, and `import ../common/shapes;` goes one folder up first. `..` only stands at the start.
- **Every path starts from the folder of the program,** the file that is compiled, also in a module of another folder. So a module has the same path in every file, and a file can move to another folder without a change to what it imports.
- **The module's name is the last part of the path,** `shapes` for `lib/shapes`. `as` gives it another one in this file, `import lib/shapes as s;` for `s::area(&p)`: two modules of a file can't have the same name.

```mist
import lib/shapes;
import ../common/shapes as other;

print(shapes::area(3), other::area(4));
```

**Decision D19: constants.** `const NAME = value;` or `const NAME: T = value;` names a value that is known when the program is compiled (SEMANTICS.md S21). It is a declaration, so it goes at the top level only: a `const` in a function or a block is a syntax error that says so.

```mist
const SIZE = 4;
const LAST = SIZE - 1;
let mut cells: Array<number, SIZE> = [0; SIZE];
cells[LAST] = 1;
```

**Decision D17: `#[…]` is kept for attributes.** `#[` is one token, and will open an attribute of the declaration after it, as in Rust. There are none yet, so any is an error, `unknown attribute 'inline': Mist has none yet`. What holds for the whole program is a declaration of its own instead (D30): the errors for `#[parallel(…)]` and `#[world]`, which programs once had, give the declaration to write.

**Decision D30: `processors { … }` declares what the program runs on.** Processors differ in speed and range (DOCS §6.1), so a program says of which kind each is:

| Form | Meaning |
|---|---|
| `processors { main: hyper, processor1: logic, processor2: micro }` | The kind of each: of `main`, which runs the program, and of the linked processors that help it (CALLS.md C8), by the names that the game gives them |
| `processors { logic: 4 }` | So many of one kind, from 1 to 32, the main one included |
| `processors { main: world }` | A world processor, which has no helpers (MINDUSTRY.md W10) |

```mist
processors { main: hyper, processor1: logic, processor2: micro }
print(1);
```

- The kinds are `micro`, `logic`, `hyper` and `world`. They aren't keywords, nor is `main`.
- With names, `main` is required and can be of any kind. The others are blocks such as `processor1`, in any order, and numbers may be left out. A block that the program also links, with `link` or `remote`, is an error.
- With a count, the helpers are numbered after the last processor that the program links itself.
- Counts of several kinds are an error that gives the names to write, `name each processor when their kinds differ`: which block is which would depend on the order they are linked in, and nothing would show a mistake.
- A program has one such declaration at most, in its own file: modules have none (D28). Without it, the program is for one processor of any kind but `world`.

---

## 4. Declarations

### 4.1 Functions

```ebnf
function = "func" IDENT [ generics ]
           "(" [ param { "," param } [ "," ] ] ")"
           [ "->" ( type | func_type ) ] block ;
param    = ( IDENT | "_" | let_pattern ) ":" ( type [ "=" expr ] | func_type ) ;   (* D33 *)
func_type = "func" "(" [ type { "," type } [ "," ] ] ")" [ "->" type ] ;
generics = "<" generic { "," generic } [ "," ] ">" ;
generic  = "const" IDENT | IDENT [ ":" bounds ] ;   (* bounds: D44 *)
```

- **Decision D7: modifier order.** `export` comes before `func`, and in an `impl` block `overload` does (D48). There is no `inline`: the compiler copies a function to where it is called wherever that makes the program faster and it still fits (CALLS.md C2), so forcing it could only make a program larger. `inline func f()` is an error that says to leave it out, and `inline` a name like any other. `fn f()`, `fun f()`, `def f()` and `function f()` are errors that name `func`.
- An error for `func f(): T` names `->`.
- A function without `-> T` returns the unit type `()`. Its final expression, if any, must have type `()`.
- `<T, const N>` after the name leaves types and numbers open (D27, §4.4).
- **Decision D25: defaults.** `b: number = 1` gives a parameter the value it has in a call that leaves it out. What the value may be is up to SEMANTICS.md S27.
- **Decision D40: named arguments.** A call may say which parameter an argument is for, `aim(1, y: 2, fire: true)`, as a struct literal does for fields. The arguments without a name come first. What may be named is up to SEMANTICS.md S40. A label can't start an argument (D22), so `f(x: loop { … })` names `x`. A parameter that is `_` or a pattern has no name to give.
- A parameter may be a function: its type is `func(number, bool) -> number`, or `func()` for one that takes and returns nothing (D29, §6.9). That is the only place for such a type, and it has no default.

### 4.2 Structs and enums

```ebnf
struct_decl = "struct" IDENT [ generics ] "{" [ field   { "," field   } [ "," ] ] "}" ;
enum_decl   = "enum"   IDENT [ generics ] "{" [ variant { "," variant } [ "," ] ] "}" ;
field   = IDENT ":" type [ "=" expr ] ;   (* D37 *)
variant = IDENT [ "=" [ "-" ] NUMBER | "(" type { "," type } [ "," ] ")" ] ;
```

**Decision D8: declaration keywords.** Structs are declared with `struct` and enums with `enum`. The keyword alone decides the kind, so a body is never inspected to find out what is being declared. Entries are separated by commas, and a trailing comma is allowed. An empty body is allowed for both.

**Decision D23: numbers of variants.** A variant may give the number that stands for it, `Idle = 1`: a literal, not an expression. What the numbers mean is up to SEMANTICS.md S25.

**Decision D32: values of variants.** A variant may hold values, whose types go in parentheses: `enum Shape { Circle(number), Rect(number, number), Empty }`. `Shape::Circle(2)` makes one and a pattern takes it apart (D33). The values have no names, as those in the pattern say what they are; where there are many, a variant can hold a struct. A variant without values has no `()`. If any variant holds values, none has a number (D23), and the enum may be generic: `enum Option<T> { Some(T), None }`. What such an enum means is up to SEMANTICS.md S33.

**Decision D51: short names of variants.** `Some`, `None`, `Ok` and `Err` are short for `Option::Some`, `Option::None`, `Result::Ok` and `Result::Err` (SEMANTICS.md S35), in expressions and in patterns. No other variant has a short name (D12). What the program itself calls by one of these names comes first: a function, a constant, a `link`, an `expose` or a `remote` of the file, and a variable, a parameter or a function where it is in scope. There, the variant is written with its enum, also in a pattern. A type may have one of these names as well, as only `::` or a `{` follows that. In a file that declares an `Option` of its own, `Some` is a variant of that one.

```mist
func half(n: number) -> Option<number> {
    if n % 2 == 0 { Some(n / 2) } else { None }
}

match half(8) {
    Some(x) => print(x),
    None => print("odd"),
}
```

**Decision D42: names for types.** `type` gives a type another name:

```ebnf
type_decl = "type" IDENT [ generics ] "=" type ";" ;
```

```mist
const SIZE = 8;
type Row<T> = Array<T, SIZE>;
type Pair = (number, number);

let mut heat: Row<Pair> = [(0, 1); SIZE];
heat[2].0 = 5;
```

It is only a name: the compiler puts the type in its place, so `Pair` and `(number, number)` are one type, and messages say the latter. It may be generic, exported (D28) and declared after its uses, but not stand for itself or for a reference. In an expression or a pattern, the name of a struct or an enum goes before `{` and `::` as the type's own does, `Side::Left`. There, one that leaves something open says it, `Row2::<number>::new()`, and a literal of a generic struct has the struct's own name. An `impl` block is written for the type itself. `type` is a word of its own only before a name, so a variable may still be called `type`.

**Decision D24: `impl` blocks.** The functions of a type are declared in an `impl` block with its name (SEMANTICS.md S26). It is mostly a struct or an enum of the program, but may be a built-in type (S44):

```ebnf
impl_block = "impl" [ name "for" ] name [ "<" IDENT { "," IDENT } [ "," ] ">" ] "{" { method | const_decl } "}" ;   (* D36 *)
method     = [ "overload" ] ( "func" IDENT | "operator" operator ) [ generics ]
             "(" [ receiver [ "," ] | [ receiver "," ] param { "," param } [ "," ] ] ")"
             [ "->" ( type | func_type ) ] block ;
receiver   = [ "&" [ "mut" ] ] "self" ;
operator   = "+" | "-" | "*" | "/" | "%" | "**" | "compare" ;   (* D49 *)
```

```mist
struct Position { x: number, y: number }

impl Position {
    func origin() -> Position { Position { x: 0, y: 0 } }
    func distance(&self, other: &Position) -> number {
        hypot(self.x - other.x, self.y - other.y)
    }
    func shift(&mut self, dx: number) { self.x += dx; }
}

let mut p = Position::origin();
p.shift(3);
print(p.distance(&Position::origin()));
```

`self` is what the function is called on. It may only be the first parameter, and is written without a type, which the block already gives: `self`, `&self` or `&mut self`. It isn't a keyword, so anything else may be called `self`. In the block, `Self` is short for the type with what it leaves open, `Stack<T, N>`: `func new() -> Self`, `Self { … }`, `Self::new()`. A type of the program may still be called `Self`. An `impl` block is a declaration, so it goes at the top level only, before or after its type, and a type may have several. Other files may have some too, with the type's name as it is there: `impl vector::Vector2 { … }` (SEMANTICS.md S52).

**Decision D48: `overload`.** A function of a type may have several versions. Each one but the first says so with `overload` before `func`:

```mist
struct Tank { level: number }

impl Tank {
    func fill(&mut self) { self.level = 100; }
    overload func fill(&mut self, to: number) { self.level = to; }
}

let mut tank = Tank { level: 0 };
tank.fill(40);
print(tank.level);
```

So a name that is taken by mistake is an error, and so is an `overload` of a function that the type lacks, such as a misspelled one. Which version a call takes is up to SEMANTICS.md S52. `overload` is a word only before `func` or `operator` in an `impl` block (D46), and not in one for a trait, whose functions are the type's own.

**Decision D49: `operator`.** In an `impl` block or a trait, `operator` declares what an operator does with values of the type (SEMANTICS.md S45). Its symbol stands where a function has its name:

```mist
struct Money { cents: number }

impl Money {
    operator +(&self, other: &Self) -> Self { Money { cents: self.cents + other.cents } }
    operator -(&self) -> Self { Money { cents: -self.cents } }
    operator *(&self, by: number) -> Self { Money { cents: self.cents * by } }
    overload operator *(by: number, m: &Self) -> Self { m * by }
    operator compare(&self, other: &Self) -> number { self.cents - other.cents }
}

let price = Money { cents: 250 };
print((2 * price + -price).cents);
```

- `+`, `-`, `*`, `/`, `%` and `**` go between two values, so they have two parameters. With one, `operator -(&self)` is the `-` before a value, which is an operator of its own.
- `<`, `<=`, `>` and `>=` are one operator, whose name is the word `compare`.
- `+=` and the like have none of their own (D10): `a += b` calls `+`. `==` and `!=` compare all parts (SEMANTICS.md S5), `and`, `or` and `not` are for bools, and the bitwise operators for numbers. An error for each says so.
- An operator only reads its values, so none is a `&mut`, has both of them, so none has a default, and gives a value.
- It is called with its symbol only, so a function called `add` or `compare` has nothing to do with it. That an operator is declared as one, and not by a name that it happens to have, keeps a function `add` from giving a type a `+` that nobody meant.
- `operator` is a word only where a function of a type starts, and after `overload` (D46). Outside of an `impl` block or a trait, declaring one is an error.

### 4.3 Type expressions

```ebnf
type = "&" [ "mut" ] type
     | "(" ")"
     | "(" type "," type { "," type } [ "," ] ")"
     | name [ "<" type_arg { "," type_arg } [ "," ] ">" ] ;
type_arg = type | length ;
length      = length_term { ( "+" | "-" ) length_term } ;          (* D27 *)
length_term = length_part { ( "*" | "/" | "%" ) length_part } ;
length_part = NUMBER | name | "(" length ")" ;
name     = [ IDENT "::" ] IDENT ;   (* the first IDENT is a module, D28 *)
```

Examples: `number`, `&mut number`, `Array<number, 4>`, `Position`, `()`. The `<` and `>` in a type are never read as comparisons, because types appear only after `:` or `->`, or as type arguments.

A length in a type is a number, the name of a constant, or a calculation with them: `Array<number, SIZE>`, `Array<number, shapes::SIZE>`, `Array<number, (N + 1) * 2>`. It has the operators `+`, `-`, `*`, `/` and `%`, which mean what they do in an expression, and parentheses. Anything else, such as a call, gets a constant of its own.

When the parser expects the `>` that closes type arguments and finds the token `>>`, `>=` or `>>=`, it takes the first `>` from it and leaves the rest (`>`, `=` or `>=`). So `Array<Array<number, 2>>` and `let v: Array<number, 4>= x;` parse, even though the lexer produces a single token (§1.5).

### 4.4 Type parameters

**Decision D27: generics.** A function or a struct may leave types open, `<T>`, and whole numbers, `<const N>`. What a call or a type says they stand for goes in the same place, `Stack<number, 8>`. In an expression, where `<` compares, it takes a `::` first: `largest::<number>(1, 2)`, `Stack::<number, 8>::new()`. That is needed only where nothing else says it (SEMANTICS.md S29). A number may be calculated where a type is written, `-> Array<T, N + 1>` (§4.3):

```ebnf
generic_path = name "::" type_args
             | name "::" type_args "::" IDENT [ "::" type_args ]
             | name "::" IDENT "::" type_args ;
type_args = "<" type_arg { "," type_arg } [ "," ] ">" ;
```

```mist
struct Stack<T, const N> { items: Array<T, N>, len: number }

impl Stack<T, N> {
    func push(&mut self, item: T) {
        self.items[self.len] = item;
        self.len += 1;
    }
}

func largest<T, const N>(items: &Array<T, N>, first: T) -> T { first }

let mut s: Stack<number, 2> = Stack { items: [0, 0], len: 0 };
s.push(5);
print(largest(&s.items, 1), largest::<number, 2>(&s.items, 1));

func with<T, const N>(items: &Array<T, N>, last: T) -> Array<T, N + 1> {
    let mut all = [last; N + 1];
    for i, x in items { all[i] = x; }
    all
}

print(with(&[1, 2], 3)[2]);
```

**Decision D36: constants of a type.** An `impl` block may declare constants (D19) between its functions, called by the type's name:

```mist
struct Tank { level: number }

impl Tank {
    const MAX = 100;

    func share(&self) -> number { self.level / Tank::MAX }
}

let t = Tank { level: 25 };
print(t.share(), " of ", Tank::MAX);
```

Everything that S21 says holds for them, also in a pattern (`Tank::MAX => …`) and as a length in brackets (`[0; Tank::MAX]`). Within the block, the type's name is written too. They go with their type to files that import it. The `impl` of a generic type can't have one, since a constant has one value for all, and a constant can't have the name of a variant or a function of its type.

**Decision D44: traits.** `trait` says which functions a type must have, `impl Shape for Square` gives a type those functions, and `<T: Shape>` asks for a type that has them (SEMANTICS.md S43):

```ebnf
trait_decl = "trait" IDENT "{" { method | signature } "}" ;
signature  = "func" IDENT [ generics ]
             "(" [ receiver [ "," ] | [ receiver "," ] param { "," param } [ "," ] ] ")"
             [ "->" ( type | func_type ) ] ";" ;
bounds     = name { "+" name } ;   (* after ":" in generics *)
```

```mist
trait Shape {
    func area(&self) -> number;
    func twice(&self) -> number { self.area() * 2 }
}

struct Square { side: number }

impl Shape for Square {
    func area(&self) -> number { self.side ** 2 }
}

func largest<T: Shape>(a: &T, b: &T) -> number { max(a.area(), b.area()) }

let s = Square { side: 3 };
print(s.twice(), " ", largest(&s, &Square { side: 4 }));
```

A function that ends in `;` is one that each type writes. One with a body is there for all of them, unless the type has its own. `Self` is the type that has the trait. A trait may be exported (D28), takes no type parameters, and has no constants. The block for a trait may be in another file than the type. A `const` parameter and another name for a type (D42) have no bounds. `trait` is a word of its own only before a name, like `type`.

An `impl` block names what its type leaves open, in the same order and without `const`. The names are the block's own. An enum may be generic too (D32). A path with type arguments is only ever called.

---

## 5. Statements and blocks

```ebnf
block = "{" { statement | ";" } [ expr ] "}" ;

statement = let_stmt ";"
          | assign_stmt ";"
          | function                                (* in a function only: D41 *)
          | jump ";"                              (* the ";" may be left out before "}": §2 *)
          | [ label ] block_like_expr [ ";" ]    (* a label: before a loop only, §6.6 *)
          | label repeat_expr ";"
          | expr ";" ;

jump = "return" [ expr ]
     | "break" [ IDENT ] [ expr ]                 (* D39 *)
     | "continue" [ IDENT ] ;

let_stmt    = "let" [ "mut" ] IDENT [ ":" ( type | func_type ) ] [ "=" expr ]
            | "let" let_pattern [ ":" type ] "=" expr [ "else" block ] ;   (* D26, D33, D34 *)
let_pattern = "_" | tuple_pattern | struct_pattern | variant_pattern ;  (* §6.7 *)
assign_stmt = place assign_op expr | targets "=" expr ;                 (* D38 *)
targets     = "(" target "," target { "," target } [ "," ] ")" ;
target      = place | "_" | targets ;
assign_op   = "="   | "+=" | "-=" | "*=" | "/=" | "%=" | "**="
            | "<<=" | ">>=" | "&=" | "^=" | "|=" ;
place       = expr ;   (* checked to be a place expression, below *)

block_like_expr = block | if_expr | match_expr | while_expr | for_expr | loop_expr
                | ubind_expr | draw_expr | unsafe_expr ;

unsafe_expr = "unsafe" block ;

ubind_expr = "ubind" expr "as" IDENT [ "release" ] block [ "else" block ] ;
draw_expr  = "draw" expr "as" IDENT block ;
```

- **`ubind`** binds a unit to the processor for its block (MINDUSTRY.md W5). `release` is not a keyword: it means "release" only in that place. The block's value is `()`.
- **`draw`** draws on a display in its block (MINDUSTRY.md W12). Its value is `()`.

  **Decision D47: `draw` is a word only before a name.** `draw screen as d { … }` starts with two names in a row, which mean nothing else (D46). Anywhere else `draw` is a name, so a program's own `draw(…)` still works. The display is an expression that starts with a name, such as `screens[0]` or `get_link(1)`.

- **Decision D18: `unsafe` blocks.** `unsafe { … }` is a block in which the indices written aren't checked at run time (SEMANTICS.md S20). It is an expression with the block's value, so `let x = unsafe { a[i] };` works. `unsafe` is a keyword, and goes before a block only: a function or a loop can't be `unsafe`, but its body can hold an `unsafe` block.
- **Block value.** The optional trailing `expr` with no `;` is the block's value. Otherwise the block has type `()`. When a block ends with a block-like expression and no `;`, that expression is the block's value.
- **`let` without `=`** declares a binding with no value yet (`let x: bool;`). Its type annotation is then required. Reading it before assigning it is an error (SEMANTICS.md S10).
- **Assignment** is a statement, not an expression, so `a = b = c;` is a syntax error. The left side must be a **place**: a variable, a dereference `*e`, a field `e.f` or an index `e[i]`.
- **Decision D10: compound assignment.** Every arithmetic and bitwise operator has one: `+=`, `**=`, `<<=`, `|=` and so on. `and` and `or` have none. `x += e` means `x = x + e` with `x` evaluated once. There is no `++` or `--`: after an operand, `i++` and `i--;` are errors that name `+= 1` and `-= 1`. `a--b` is `a - (-b)`.
- **Decision D50: an assignment as a body.** The body of a `match` arm or of a closure may be one assignment, without braces: `State::Idle => count += 1,` and `|x| total += x` mean `{ count += 1; }` and `|x| { total += x; }`. So the arm or the closure gives `()`. It is still no value: it can't be an operand, an argument or what another assignment stores, and an arm next to it that gives a value is an error.
- **Decision D41: functions in functions.** A block in the body of a function may declare functions of its own, before or after they are used. Only that block sees them, so a helper needs no name that the whole program sees. They are functions like any other: they may be generic or recursive, and nothing of what is around them can be used inside, neither variables nor type parameters. For that, give it as an argument, or write a closure (D29). In a function, each has a name of its own, wherever it is, and messages call it `outer::inner`.

```mist
func largest_square(values: &Array<number, 4>) -> number {
    func square(x: number) -> number { x * x }

    let mut largest = 0;
    for x in values { largest = max(largest, square(x)); }
    largest
}
```

- **Decision D38: several places.** `(a, b) = (b, a);` takes a tuple apart into places that exist already, as `let (a, b) = …` does into new names (D26). A part may be `_`, which drops it, or parentheses of its own. Only `=` does this. In what order it happens is up to SEMANTICS.md S38.

```mist
let mut a = 1;
let mut b = 2;
(a, b) = (b, a);
```

- **Decision D11: `break` and `continue`.** They work in every kind of loop. Only a `break` out of a `loop` can carry a value (D39).
- **Decision D45: jumps as values.** `return`, `break` and `continue` may also stand where a whole expression does: as the body of a `match` arm or of a closure, after `=` or as an argument. Nothing gets a value then, as the program is elsewhere, so they fit any type (SEMANTICS.md §3.3). They are no operands: `1 + return 2` needs parentheses. In the header of an `if`, a loop or a `match`, they are an error, as nothing would be left to run.

```mist
func half_of(n: Option<number>) -> number {
    let x = match n {
        Some(x) if x > 0 => x,
        _ => return 0,
    };
    x / 2
}

print(half_of(Some(8)), half_of(None));
```

---

## 6. Expressions

### 6.1 Precedence and associativity

Every operator is listed. Levels run from **lowest** binding (1) to **highest** (14). An operator on a higher level groups first: `a + b * c` is `a + (b * c)` because `*` (level 11) is higher than `+` (level 10).

| Level | Operators                               | Kind    | Associativity       |
|-------|-----------------------------------------|---------|---------------------|
| —     | `=` `+=` `-=` `*=` `/=` `%=` `**=` `<<=` `>>=` `&=` `^=` `\|=` | statement | non-associative (not an expression, §5) |
| 1     | `..` `..=`                              | infix   | non-associative     |
| 2     | `or`                                    | infix   | left                |
| 3     | `and`                                   | infix   | left                |
| 4     | `not`                                   | prefix  | right (nests)       |
| 5     | `==` `!=` `<` `<=` `>` `>=`             | infix   | non-associative     |
| 6     | `\|`                                    | infix   | left                |
| 7     | `^`                                     | infix   | left                |
| 8     | `&`                                     | infix   | left                |
| 9     | `<<` `>>`                               | infix   | left                |
| 10    | `+` `-`                                 | infix   | left                |
| 11    | `*` `/` `%`                             | infix   | left                |
| 12    | `-` `~` `!` `&` `&mut` `*`              | prefix  | right (nests)       |
| 13    | `**`                                    | infix   | right               |
| 14    | `f(…)` `.field` `[index]`               | postfix | left                |

What each associativity means:

- **Left**: `a - b - c` is `(a - b) - c`.
- **Right**: `a ** b ** c` is `a ** (b ** c)`.
- **Non-associative**: two operators of the same level cannot be chained without parentheses. `a < b < c`, `a == b != c` and `a..b..c` are syntax errors.
- **Prefix, right (nests)**: prefix operators apply innermost first. `- - x` is `-(-x)`, `not not p` is `not (not p)`, and `&*p` is `&(*p)`.
- **Postfix, left**: postfix operators apply left to right. `a.b[i](x)` is `((a.b)[i])(x)`.

Rules where levels interact:

- **Prefix vs `**`.** `**` (13) binds tighter than prefix operators (12), so `-x ** 2` is `-(x ** 2)`. The right operand of `**` may itself start with a prefix operator: `x ** -y` is `x ** (-y)`.
- **Prefix vs postfix.** Postfix binds tightest, so `*p.x` is `*(p.x)` and `-f(x)` is `-(f(x))`. Write `(*p).x` to read a field through a reference.
- **`not` vs comparison.** `not` (4) is below comparison (5), so `not a == b` is `not (a == b)`. `!` (12) is above it, so `!a == b` is `(!a) == b`. For a `bool` `a` both give the same value.
- **Bitwise vs comparison.** Bitwise operators (6–9) are above comparison, so `a & 1 == 0` is `(a & 1) == 0`.
- **Range.** `..` is lowest, so `0..n - 1` is `0..(n - 1)`.

**Decision D9: operator spelling.**
- Logical operators are keywords: `and`, `or`, `not`. `!` is another way to write `not`, on the level of the other prefix operators: `!ready`, `!(a < b)`. There is no `&&` or `||`: after an operand, either is an error that names the keyword to use. There is no `c ? a : b` or `x?` either: the errors name `if` (§6.5) and `let … else` (D34). After an operator, `not` needs parentheses, `a == (not b)`, as it takes in all of a comparison (§6.1); `!` doesn't. That leaves `&` and `|` free, so `&` can be both bitwise AND (infix) and borrow (prefix), and `*` can be both multiplication and dereference. A token's position decides: at the start of an operand it is prefix, after an operand it is infix.
- `**` is power. Integer division, which MLOG has as `idiv`, is the intrinsic function `div_floor` rather than an operator (§1.5).

### 6.2 Expression grammar

The grammar encodes the table above, one rule per level.

```ebnf
expr       = range_expr | jump ;                                (* jump: D45, §5 *)
range_expr = or_expr [ ( ".." | "..=" ) or_expr ] ;             (* 1, non-assoc *)
or_expr    = and_expr { "or" and_expr } ;                       (* 2, left *)
and_expr   = not_expr { "and" not_expr } ;                      (* 3, left *)
not_expr   = "not" not_expr | cmp_expr ;                        (* 4, prefix *)
cmp_expr   = bor_expr [ cmp_op bor_expr ] ;                     (* 5, non-assoc *)
cmp_op     = "==" | "!=" | "<" | "<=" | ">" | ">=" ;
bor_expr   = bxor_expr { "|" bxor_expr } ;                      (* 6, left *)
bxor_expr  = band_expr { "^" band_expr } ;                      (* 7, left *)
band_expr  = shift_expr { "&" shift_expr } ;                    (* 8, left *)
shift_expr = add_expr { ( "<<" | ">>" ) add_expr } ;            (* 9, left *)
add_expr   = mul_expr { ( "+" | "-" ) mul_expr } ;              (* 10, left *)
mul_expr   = unary { ( "*" | "/" | "%" ) unary } ;              (* 11, left *)
unary      = ( "-" | "~" | "!" | "*" | "&" [ "mut" ] ) unary | power ; (* 12, prefix *)
power      = postfix [ "**" unary ] ;                           (* 13, right *)
postfix    = primary { call_args | "." ( IDENT | INDEX ) | "[" index "]" } ; (* 14, left *)
index      = expr | [ expr ] ".." [ expr ] | [ expr ] "..=" expr ;   (* D43 *)
call_args  = "(" [ arg { "," arg } [ "," ] ] ")" ;
arg        = [ IDENT ":" ] expr ;   (* those with a name last: D40 *)

primary = NUMBER | STRING | FORMAT | "true" | "false" | "null" | AT_IDENT
        | path
        | generic_path                                          (* §4.4 *)
        | struct_lit
        | array_lit
        | "(" expr ")"
        | "(" ")"
        | "(" expr "," expr { "," expr } [ "," ] ")"
        | block
        | if_expr
        | match_expr
        | while_expr
        | repeat_expr
        | for_expr
        | loop_expr
        | ubind_expr
        | draw_expr
        | unsafe_expr                                           (* §5 *)
        | closure ;

path = name [ "::" IDENT ] ;                                    (* name: §4.3 *)
```

`power = postfix [ "**" unary ]` gives `**` its right associativity: the right operand is a `unary`, which can contain another `**`.

In prefix position (where `unary` expects an operator), the token `**` means two dereferences: `**p` is `*(*p)`. The lexer produces `**` as one token (§1.5), so the parser splits it there.

- **Calls** are allowed only on a function's name, or that of a parameter that is a function (D29): `f(x)`, `v.f(x)` for a method, or `Position::f(x)` for another function of a type (D24). The parser accepts `postfix call_args` generally, and name resolution rejects calls on anything else. Built-ins such as `print` are called the same way.
- **Decision D12: enum variants.** They are written `State::Idle`, both in expressions and in patterns. Four have a short name too (D51). For any other without its enum, `Idle` or `Circle(r)`, the error says that it is missing. `::` cannot be confused with field access, and module paths are written the same way (D28). The functions of a type are written the same way, `Position::origin()` (D24).
- **Field access and indexing** are `p.x` and `a[i]`.
- `()` is the unit value.
- **Decision D26: tuples.** `(a, b)` is a value with several parts, `(number, bool)` its type and `t.0` its first part. A tuple has at least two parts: `(a)` is `a`, and `(a,)` is an error. `INDEX` is a whole number in decimal digits; `t.0.1`, which the lexer reads as `t` `.` `0.1`, is the second part of the first part. `let (a, mut b, _) = t;` names the parts, `_` those that aren't needed: it is a pattern (D33). What a tuple means is up to SEMANTICS.md S28.

### 6.3 Array literals

```ebnf
array_lit = "[" expr { "," expr } [ "," ] "]"
          | "[" expr ";" expr "]" ;
```

**Decision D15: array literals.** As in Rust:

- `[a, b, c]` lists the elements. It needs at least one element, and a trailing comma is allowed.
- `[e; N]` repeats `e` `N` times, an array or a struct too: `[[0; 3]; 3]`. `N` is an expression known when the program is compiled (SEMANTICS.md S21), a whole number of at least 1: `[0; 4]`, `[0; WIDTH * HEIGHT]`.

Examples: `[1, 2, 3]`, `[@copper, @lead]`, `[0; 4]`.

`[` is otherwise used only for indexing, which follows an operand (`a[i]`). An array literal starts an operand, so the two can't be confused. Inside the brackets, struct literals are allowed again, as inside parentheses (§6.4).

### 6.4 Struct literals

```ebnf
struct_lit = name "{" { field_init "," } [ field_init | ".." expr ] "}" ;
field_init = IDENT [ ":" expr ] ;
```

Example: `Position { x: 1, y: 2 }`.

**Decision D21: field shorthand.** `Position { x, y: 2 }` means `Position { x: x, y: 2 }`: a field without a value takes that of the variable or constant of its name.

**Decision D37: fields left out.** `size: number = 8` in a struct's declaration gives the field the value it has in a literal that leaves it out. `..p` at the end of a literal takes every field that isn't given from `p`, as in Rust. No `,` follows it. What the values may be is up to SEMANTICS.md S37.

```mist
struct Style { size: number = 8, bold: bool = false }

let plain = Style {};
let title = Style { bold: true, ..plain };
```

The headers of `if`, `while`, `for` and `match` are followed directly by `{`, so **a struct literal is not allowed in a header** unless it is inside brackets of any kind: `if (P { x: 1 }).is_ok() { … }`. `if ready {` always opens the block, and `match state {` the arms. A literal whose fields have values is reported as such, `a struct literal before a block needs parentheses around it`.

**Decision D31: no word before a block.** `if ready { … }`, `while n > 0 { … }` and `for x in items { … }` need nothing between the header and its block, as in Rust. The braces are always required. There is no `then` or `do`, which programs once had there. An error for `do { … }` names `repeat`.

### 6.5 Conditionals

```ebnf
if_expr = "if" ( expr_no_struct | let_header ) block [ "else" ( block | if_expr ) ] ;
let_header = "let" pattern { "|" pattern } "=" expr_no_struct ;   (* D34 *)
```

Without `else`, an `if` has type `()` and its block must have type `()` too. With `else`, both branches must have the same type. `else if` chains nest to the right.

### 6.6 Loops

```ebnf
while_expr  = "while" ( expr_no_struct | let_header ) block ;
repeat_expr = "repeat" block "until" expr ;
for_expr    = "for" [ ( IDENT | "_" ) "," ] ( IDENT | "_" | let_pattern ) "in" expr_no_struct
              [ "step" expr_no_struct ] block ;
loop_expr   = [ label ] "loop" block ;   (* D39 *)
label       = IDENT ":" ;      (* before a loop that starts a statement, §5, or a loop_expr *)
```

- Loops have type `()`, but for `loop` (D39).
- `repeat … until c` always runs the body at least once. After each run it evaluates `c` and stops when `c` is true. `c` sees what the body declares, as if it were the body's last line: `repeat { let x = read(); … } until x > 5;`. What a `continue` may have skipped has no value there (SEMANTICS.md S10). As a statement it needs `;` (§2).
- **Decision D13: what `for` iterates.** `for i in a..b` counts from `a` up to but not including `b`, and `a..=b` includes it. `step` after a range says how far to go each time (SEMANTICS.md S23): `for i in 9..=0 step -1`. It is a word of its own only there, and a name anywhere else. `for x in arr` iterates over the elements of an `Array<T, N>`, and `for i, x in arr` counts them too, from 0. Elsewhere, a range is a value (D43). Patterns have ranges of their own (D14). It also goes over a type of the program with a method `next` (SEMANTICS.md S46), and over what the game counts, as in `for b in links()` (MINDUSTRY.md W14). A pattern may take each element apart, `for (a, b) in pairs` (D33).
- **Decision D43: ranges and parts of arrays.** `let r = 0..n;` keeps a range, which `for i in r` goes over (SEMANTICS.md S41). Between the brackets of an index, a range takes a part of an array (S42): `a[1..4]`, `a[1..=3]`, `a[..n]` up to `n`, and `a[n..]` from `n` on. It is no place, so nothing can be assigned to it.
- **Decision D39: `loop`.** `loop { … }` runs its body until a `break`, and `break value;` makes the value that of the loop. A name right after `break` is a label if a loop around has it, and in a `loop` a value otherwise; `break outer value;` has both. Where a label and a variable have the same name, `break x;` in a `loop` is an error: `break (x);` gives the variable's value, and another name for the label leaves that loop. `loop` isn't a keyword: it means a loop only before a `{`, and in the header of an `if`, a loop or a `match`, not even there. So it stays a name for anything else.

```mist
let mut n = 100;
let multiple = loop {
    n += 1;
    if n % 7 == 0 { break n; }
};
```

- **Decision D22: labels.** A loop that starts a statement may have a name before it, and `break` and `continue` may say which loop they are about. Without a name, it is the innermost one.

```mist
let grid = [[1, 2], [3, 4]];
rows: for y, row in grid {
    for x, cell in row {
        if cell == 3 { break rows; }
        print(x + y);
    }
}
```

### 6.7 Pattern matching

```ebnf
match_expr = "match" expr_no_struct "{" [ arms ] "}" ;
arms       = arm { arm_sep arm } [ "," ] ;
arm        = pattern { "|" pattern } [ "if" expr ] "=>" ( expr | assign_stmt | block ) ;   (* D50 *)
arm_sep    = "," | (* nothing, if the previous arm's body is a block *) ;
pattern    = "_" | value_pattern | range_pattern | [ "mut" ] IDENT
           | variant_pattern | tuple_pattern | struct_pattern ;
variant_pattern = ( name "::" IDENT | short_name ) [ "(" pattern { "," pattern } [ "," ] ")" ] ;
short_name      = "Some" | "None" | "Ok" | "Err" ;   (* unless the program has its own: D51 *)
tuple_pattern   = "(" pattern "," pattern { "," pattern } [ "," ] ")" ;
struct_pattern  = name "{" { field_pattern "," } [ field_pattern | ".." ] "}" ;
field_pattern   = IDENT ":" pattern | [ "mut" ] IDENT ;
value_pattern = [ "-" ] NUMBER | STRING | "true" | "false" | AT_IDENT | name ;
(* a name alone is that of a constant, or a new one: D33 *)
range_pattern = value_pattern ".." [ value_pattern ]
              | value_pattern "..=" value_pattern
              | ( ".." | "..=" ) value_pattern ;
(* expr_no_struct: expr, but a struct_lit may appear only inside brackets, §6.4 *)
```

- `switch x { … }` is an error that names `match`.
- Arms are separated by commas, and a trailing comma is allowed. As in Rust, the comma after an arm whose body is a block may be left out.
- **Decision D14: patterns.** A pattern is a literal (also a negative number), `_`, an enum variant (`State::Idle`), a content constant (`@copper`) or the name of a constant (D19). It may also name what it matches, or take it apart (D33).
  - **A range** matches the numbers between its ends: `1..5` leaves out 5 and `1..=5` includes it, as in a loop (D13). Either end may be left out: `..0` is every negative number, and `10..` is 10 and all above. The ends are numbers or names of constants. A range with no numbers in it is an error.
  - **`|` separates alternatives**: `1 | 2 => …` takes the arm if one of them matches.
  - **`if` adds a condition**: `x if ready => …` takes the arm only if it holds as well. It is evaluated once a pattern of the arm has matched; otherwise the next arm is tried. Of `1 | 2 if ready`, it is a condition on both.

```mist
let signal = match heat {
    ..0 => "frozen",
    0..100 if cooling => "falling",
    0..100 => "fine",
    100 | 200 => "at a limit",
    _ => "too hot"
};
```

**Decision D33: patterns name parts, and take values apart.** As in Rust:

- **A name** matches everything, and names it in the arm: `n => n + 1`, `mut n => …`, `n if n > 10 => …`. If there is a constant of that name, the pattern is the constant. A name that starts with a capital letter and isn't a constant is an error, as it is nearly always a constant that is misspelled or a variant without its enum. `Some`, `None`, `Ok` and `Err` need none (D51).
- **`(p, q)`** matches a tuple whose parts match, and **`Shape::Circle(p)`** a variant whose values do (D32).
- **`Point { x: p, y }`** matches a struct whose fields do. `y` is short for `y: y`, and `..` at the end stands for the fields left out.
- **They nest**: `(Shape::Circle(0), _)`.
- **After `|`** nothing can be named, as only one of the alternatives has matched.
- **In a `let`** a name is always a new one, also if there is a constant with that name. `let (a, _) = t;`, `let Point { x, .. } = p;` and `let Shape::Circle(r) = s else { … };` (D34) start with a pattern, and so does `let _ = f();`, which drops a value. Any other `let` starts with a name.
- **In a `for`, and as a parameter** of a function or a closure, a pattern takes apart what it is given: `for (a, b) in pairs { … }`, `func len((x, y): (number, number))`, `|_, (a, b)| a + b`. It has to match every value, as there is no `else`. A parameter called `_` isn't used, and there may be several.

```mist
func len((x, y): (number, number)) -> number { hypot(x, y) }

for (x, y) in [(3, 4), (6, 8)] {
    print(len((x, y)), " ");
}
```

**Decision D34: `if let`, `while let` and `let … else`.** They test one pattern:

```mist
enum Order { Move(number, number), Mine(Item), Wait }

func next(n: number) -> Order {
    if n < 2 { Order::Move(n, 2 * n) } else if n < 4 { Order::Mine(@sand) } else { Order::Wait }
}

func first_x() -> number {
    let Order::Move(x, _) = next(0) else { return -1; };
    x
}

let mut n = first_x();
while let Order::Move(x, y) = next(n) {
    print(x, " ", y);
    n += 1;
}
if let Order::Mine(item) = next(n) {
    print(item);
} else {
    print("no item");
}
```

- `if let p = x { a } else { b }` is `match x { p => { a } _ => { b } }`, and may go on with `else if` or `else if let`. `p` can be alternatives, `if let 1 | 2 = n`.
- `while let p = x { a }` evaluates `x` before each lap, and ends when it doesn't match.
- `let p = x else { b };` names the parts of `x` for the statements after it. `b` runs if `x` doesn't match, and has to leave: with `return`, `break`, `continue` or `stop()`.
- There is no `and` after a pattern: nest an `if` in it, or use a `match` with a condition. The error for `if let Some(x) = o and x > 1` says so.

### 6.8 Nesting limit

**Decision D16: nesting depth.** Expressions, blocks and types may nest at most **128** levels deep. Nesting deeper is a syntax error, `expression is nested too deeply: the limit is 128 levels`, reported at the first token of the 129th level.

Each of these opens one level, inside whatever level encloses it:

- **An expression parsed in its own right**, as opposed to an operand of a binary operator. These are a statement's expression, a `let` or assigned value, a `return` value, a parenthesized expression, a call argument, an index, an array element, the value or length of `[e; N]`, a struct field value, the condition of `if`, `while` or `repeat … until`, a `for` iterable, a `match` scrutinee, the condition of a `match` arm, a `match` arm body that is not a block, a `ubind` target, the display of a `draw`, a part of a tuple, the `step` of a `for`, the default of a parameter, and the body of a closure that is not a block.
- **A `return`, `break` or `continue`** that stands for a value (D45), besides the value it gives.
- **A block**, whether it is a function body, a body of `if`, `while`, `for`, `repeat`, `match`, `ubind` or `draw`, or a block expression or statement.
- **Each `else if`.** A chain nests to the right (§6.5).
- **The operand of a prefix operator** (`-`, `~`, `!`, `*`, `&`, `&mut`, `not`), and **the right operand of `**`**. `**p` in prefix position is two dereferences, so its operand is two levels deeper.
- **A closure**, besides its body.
- **A type expression.** So is each type under a `&`, each type argument, each part of a tuple type and each pair of parentheses in a length.

The precedence levels of §6.1 are not nesting. `a + b * c` and `x` are both one level, as a statement. Left-associative chains are not nesting either: `a + b + c + …` is one level however long it is.

| Source                          | Deepest level       |
|---------------------------------|---------------------|
| `x;`                            | 1                   |
| `f((x));`                       | 3: `x`              |
| `{ x }` as a statement          | 2: `x`              |
| `- - x;`                        | 3: `x`              |
| `let a: &Array<number, 4> = b;` | 3: `number`         |

The limit keeps the recursive-descent parser well within a thread's stack: no level costs it more than six calls (§6.1 is parsed by operator precedence, not one function per level). So the limit, rather than a stack overflow, is always what stops deep nesting. The later passes recurse over the tree, and its depth is bounded except along chains, so they walk a chain without recursing down it. For a chain of binary operators, the checker, the flow analysis, lowering and the S-expression printer take its leftmost operand, then each right operand in turn, in the order recursion would, so a chain of any length compiles. Postfix chains (`a.b.c…`, `a[0][0]…`, `a.f().g()…`) are walked the same way from their innermost operand outwards, each link checked, and each index lowered, in the order recursion would. A long postfix chain that is already an error is reported once, at its first failing link. Method calls are the exception to any length: each is an argument of the next, which lowering goes down into, so more than 128 of them in one chain, counting those around it when the chain is itself an argument, are an error, `too many method calls in one chain`. A valid field chain is as long as the structs nest, and that is bounded only by their declarations, so the leaves of a struct type (IR.md I3) and the check that no struct contains itself don't recurse either. SSA construction reads a variable back through the blocks of an `and` or `or` chain, or of many statements in a row, with a stack of its own for the same reason (IR.md I1). Every construct added to the grammar must keep within six calls per level, or lower the limit. `MAX_EXPRESSION_DEPTH` in `syntax/parser.rs` holds the limit.

### 6.9 Closures

```ebnf
closure = "|" [ closure_param { "," closure_param } [ "," ] ] "|"
          ( expr | assign_stmt | "->" type block ) ;   (* D50 *)
closure_param = ( IDENT | "_" | let_pattern ) [ ":" type ] ;   (* D33 *)
```

**Decision D29: closures.** `|x| x * 2` is a function without a name, written where it is given to another function or kept with `let` (SEMANTICS.md S47). Its body goes as far as an expression can, so in a call it ends at the `,` or the `)`. It may be an assignment, `|x| total += x` (D50). More goes in a block, `|x| { print(x); total += x; }`. The types of its parameters and of its result follow from the function it is given to; where they don't, they are written, `|x: number| -> number { … }`. With `->` the body is a block. `||` in front of a body has no parameters; between two values it is still the error that names `or` (D9).

```mist
func each(items: &Array<number, 3>, f: func(number)) {
    for x in items { f(x); }
}

let mut total = 0;
each(&[1, 2, 3], |x| total += x);
each(&[1, 2, 3], |x| print(x));
```

What a closure may do is up to SEMANTICS.md S32, S47 and S48.

---

## 7. Checked examples

A test parses every Mist example in the specs (`crates/mist/tests/suite/parser.rs`), including the `;` rules (D5), `struct`/`enum` declarations (D8), top-level statements (D6), `let` without `=`, and assignment through `*`. The `match state {` example relies on the scrutinee rule (§6.4).

---

## 8. A complete example

```mist
// A state machine that counts down and reports.
enum State {
    Idle,
    Running,
    Finished,
}

struct Position { x: number, y: number }

func clamp01(x: number) -> number {
    if x < 0 { 0 } else if x > 1 { 1 } else { x }
}

func step(state: &mut State, count: &mut number) {
    match *state {
        State::Idle => { *state = State::Running; }
        State::Running => {
            *count -= 1;
            if *count <= 0 {
                *state = State::Finished;
            }
        }
        State::Finished => (),
    }
}

let mut state = State::Idle;
let mut count = 10;
let origin = Position { x: 0, y: 0 };

repeat {
    step(&mut state, &mut count);
} until state == State::Finished;

for i in 0..4 {
    print(clamp01(i / 4) + origin.x);
}
```

---

## 9. Summary of decisions

| #   | Topic                    | Decision |
|-----|--------------------------|----------------|
| D1  | Comments                 | `//` line comments, `/* */` block comments that do not nest |
| D2  | Number literals          | Decimal, fraction, exponent, `0x`, `0b`, `_` separators; no literal sign |
| D3  | String literals          | Escapes `\n`, `\"`, `\\`; any other backslash is an error |
| D4  | Mindustry constants      | MLOG spelling: `@copper`, `@sharded`, `@time` |
| D5  | Statement termination    | Mandatory `;`, as in Rust; none after a block's final expression, a block-like statement or a jump that ends a block |
| D6  | Top-level statements     | Allowed; they form the program entry point. Declarations go there only |
| D7  | Modifier order           | `export func`; there is no `inline` |
| D8  | Declaration keywords     | `struct` and `enum` instead of `type`; kind never inferred from the body |
| D9  | Operator spelling        | `and`/`or`/`not` keywords, and `!` for `not`; `&` `\|` `^` `~` `<<` `>>` bitwise; `**` power; `div_floor` intrinsic |
| D10 | Compound assignment      | `+=` `-=` `*=` `/=` `%=` `**=` `<<=` `>>=` `&=` `^=` `\|=` provided; no `++` or `--` |
| D11 | `break` / `continue`     | Provided; only a `break` out of a `loop` has a value |
| D12 | Enum variants            | `State::Idle` |
| D13 | `for` iteration          | `a..b` and `a..=b` ranges, with a `step`, and arrays, with an index |
| D14 | `match` patterns         | Literals, `_`, enum variants, content constants, names of constants, ranges; `\|` between alternatives, `if` for a condition |
| D15 | Array literals           | `[a, b, c]` and `[e; N]`, as in Rust |
| D16 | Nesting depth            | At most 128 levels of expressions, blocks and types (§6.8) |
| D17 | Attributes               | `#[…]` is kept for attributes of the declaration after it, as in Rust; there are none yet (§3) |
| D18 | `unsafe` blocks         | `unsafe { … }`: a block expression whose indices aren't checked at run time |
| D19 | Constants                | `const NAME: T = value;` at the top level only |
| D20 | Shared variables         | `expose name: T;`; `export` is for modules |
| D21 | Field shorthand          | `P { x }` means `P { x: x }` |
| D22 | Loop labels              | `name: for …`, `break name;`, `continue name;`; a variable of that name makes `break name;` in a `loop` an error |
| D23 | Numbers of variants      | `enum E { A = 1, B }`: a literal, which may be negative |
| D24 | `impl` blocks            | `impl P { func f(&self) { … } }`: `self` first and without a type, called as `p.f()`; without `self`, as `P::f()` |
| D25 | Defaults of parameters   | `b: number = 1`: a constant or `null`, for the last parameters |
| D26 | Tuples                   | `(a, b)`, `(A, B)`, `t.0` and `let (a, _) = t;`; at least two parts |
| D27 | Generics                 | `func f<T, const N>(…)`, `struct S<T>`, `impl S<T>`; `f::<number>(…)` where nothing else says it; lengths such as `N * 2 + 1` in types |
| D28 | Modules                  | `import lib/shapes as s;` for the file `lib/shapes.mist`, from the folder of the program; `export` before what others may use, `s::area(…)` |
| D29 | Closures                 | `\|x, y: number\| body`, `\|x\| -> number { … }`; `func(number) -> number` as the type of a parameter, a `let` or a result only |
| D30 | Processors               | `processors { main: hyper, processor1: logic }` names each and its kind; `processors { logic: 4 }` counts those of one kind; `main: world` for a world processor |
| D31 | Block headers            | `if c { … }`, `while c { … }`, `for x in a { … }`: no `then` or `do`; a struct literal in a header goes in brackets |
| D32 | Values of variants       | `enum Shape { Circle(number), Empty }`, made as `Shape::Circle(2)`; such an enum may be generic, and has no numbers |
| D33 | Patterns                 | `n`, `(p, q)`, `Shape::Circle(p)`, `Point { x, .. }`, nested; a name is a constant if there is one, and otherwise new; also in a `for` and as a parameter, where every value must match |
| D34 | `let` with a test        | `if let p = x { … } else { … }`, `while let p = x { … }`, `let p = x else { … };` |
| D35 | f-strings                | `f"{n} items"`: expressions between braces, `{{` and `}}` for the braces; no formats |
| D36 | Constants of a type      | `impl Tank { const MAX = 100; }`, called `Tank::MAX`; not for a generic type |
| D37 | Fields left out          | `size: number = 8` in a struct, and `P { x: 1, ..p }` in a literal |
| D38 | Several places           | `(a, b) = (b, a);`, with `_` and nested `()`; `=` only |
| D39 | `loop`                   | `loop { … }` until a `break`, which may give a value; a word of its own only before `{` |
| D40 | Named arguments          | `aim(x, fire: true)`: `name: value`, after those without a name |
| D41 | Functions in functions   | `func` in the body of another, seen in the block that declares it, and seeing nothing of the variables around |
| D42 | Names for types          | `type Row<T> = Array<T, 8>;` is the same type by another name |
| D43 | Ranges and parts         | `a..b` is a value outside of `for`, and `a[1..4]` a copy of a part of an array, where either end may be left out |
| D44 | Traits                   | `trait Shape { … }` lists functions, `impl Shape for Square { … }` has them, `<T: Shape>` asks for them; `Self` is the type itself |
| D45 | Jumps as values          | `return`, `break` and `continue` where a whole expression may stand, such as `_ => return 0,` |
| D46 | Words that are also names | `link`, `expose`, `remote`, `processors`, `type` and `trait` mean something only where they start a declaration |
| D47 | `draw` blocks | `draw screen as d { … }`; `draw` is a name unless one follows it |
| D48 | `overload` | `overload func f(…)` in an `impl` block adds a version of a function that the type has already |
| D49 | `operator` | `operator +(&self, other: &Self) -> Self` in an `impl` block or a trait, also `-`, `*`, `/`, `%` and `**`; `operator compare` for `<` and the like |
| D50 | An assignment as a body | `State::Idle => count += 1,` and `\|x\| total += x`, without braces; it gives `()` |
| D51 | Short names of variants | `Some`, `None`, `Ok` and `Err` for those of `Option` and `Result`; what the program calls by these names comes first |

Also settled:

- Statements end with `;`, as in Rust and C (D5).
- The declaration kind is explicit, never inferred from the body (D8).
- Every operator has an explicit precedence level and associativity (§6.1). Bitwise operators bind tighter than comparisons: `a & 1 == 0` is `(a & 1) == 0`.
- `repeat … until c` runs the body at least once, then stops when `c` is true. `c` sees what the body declares (§6.6).
- MLOG string literals support `\"` and `\\` (D3).
