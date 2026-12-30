# Language basics

Values, variables, arithmetic and text. Next: [Control flow](control-flow.md).

## Statements and comments

A program is a list of statements, which run from top to bottom. Each ends with `;`. There is no `main` function.

```mist
// A comment, to the end of the line.
/* A comment
   over several lines. These can't be nested. */
let width = 4;
print(width * 2);
```

```output
8
```

Blocks such as `if … { }` need no `;` after them.

## Types

Every value has a type, which is known when the program is compiled.

| Type | Values | Examples |
|---|---|---|
| `number` | 64-bit floating-point numbers | `3`, `0.5`, `2.5e-1`, `0xFF`, `0b1010`, `1_000` |
| `bool` | true or false | `true`, `false` |
| `str` | text that never changes | `"copper: "` |
| `Item`, `Liquid`, `UnitType`, `Block`, `Team` | content of the game | `@copper`, `@water`, `@poly`, `@router`, `@crux` |
| `Building`, `Unit` | things in the world | `link` names, `@this`, `@unit` |
| `()` | nothing: what a function without a result gives | `()` |

On top of these you can build [structs and enums](structs-and-enums.md), [arrays and lists](arrays-and-lists.md) and [tuples](functions.md#tuples).

There is no integer type. Whole numbers are exact up to 2⁵³; beyond that, a `number` rounds.

A `bool` isn't a number: `if 1` and `true + 1` are errors. `number(b)` turns one into 1 or 0.

## Variables

`let` declares a variable that keeps its value, and `let mut` one that can change:

```mist
let limit = 50;
let mut amount = 10;
amount = amount + 5;
amount *= 2;
print(amount, " of ", limit);
```

```output
30 of 50
```

The compound assignments are `+=`, `-=`, `*=`, `/=`, `%=`, `**=`, `<<=`, `>>=`, `&=`, `^=` and `|=`. There is no `++`.

The type follows from the value. You can also write it, `let limit: number = 50;`, and need to when the value alone doesn't say it, as with `null`:

```mist
let mut target: Unit = null;
```

A variable can be declared first and assigned later, as long as every way to its first use assigns it:

```mist
let state: str;
if @links > 0 { state = "linked"; } else { state = "alone"; }
print(state);
```

```output
linked
```

Declaring a name again hides the earlier variable, even with another type. A variable ends with the block it is declared in.

```mist
let x = 5;
let x = "five";
{
    let x = true;
}
print(x);
```

```output
five
```

## Constants

`const` names a value known when the program is compiled. Unlike `let`, it is visible inside functions, and it can be the length of an array:

```mist
const BINS = 8;
const LIMIT = BINS * 100;
const MAIN_ITEM = @silicon;

func is_over(total: number) -> bool { total > LIMIT }

let totals = [0; BINS];
print(is_over(900), " ", MAIN_ITEM);
```

```output
1 @silicon
```

A constant can be a number, `bool`, string, enum variant or content, or an array, a tuple or a struct of them. It can be calculated from other constants, with operators and with functions, your own too: the compiler runs them, so a table costs no instructions to calculate.

```mist
const COSTS = [5, 7, 11];
const SQUARES = squares();

func squares() -> Array<number, 6> {
    let mut a = [0; 6];
    for i in 0..a.len { a[i] = i * i; }
    a
}

func price(kind: number, count: number) -> number { COSTS[kind] * count }

print(price(1, 2), " ", SQUARES[5]);
```

```output
14 25
```

What needs the game can't be a constant: `const START = @time;` is an error, and so is one whose function prints.

## Operators

From what binds tightest to what binds loosest:

| Operators | Meaning |
|---|---|
| `f(x)`, `a[i]`, `s.field` | call, element, field |
| `**` | power, from the right: `2 ** 3 ** 2` is `2 ** 9` |
| `-x`, `~x`, `not x`, `!x`, `*r` | negative, bits flipped, not, what a reference refers to |
| `*`, `/`, `%` | `/` always gives a fraction; `%` has the sign of the left side |
| `+`, `-` | |
| `<<`, `>>` | shift bits |
| `&` | bitwise and |
| `^` | bitwise exclusive or |
| `\|` | bitwise or |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | comparisons, which can't be chained: write `0 < x and x < 9` |
| `and` | the right side runs only if the left is true |
| `or` | the right side runs only if the left is false |

```mist
print(7 / 2, " ", div_floor(7, 2), " ", -7 % 3, " ", mod_floor(-7, 3), "\n");
print(-2 ** 2, " ", 1 | 2 == 3, " ", not true or true);
```

```output
3.5 3 -1 2
-4 1 1
```

`&&` and `||` don't exist: `and` and `or` do. Bitwise operators bind tighter than comparisons, unlike in C, so `flags & 1 == 1` means `(flags & 1) == 1`.

**Division by zero** gives `null` in MLOG, not an error. `null` counts as 0 in arithmetic, so check a divisor that may be 0.

**`==` on numbers** allows a difference of 0.000001, as the game's comparison does, so `0.1 + 0.2 == 0.3` is true. That also makes very small numbers, such as packed colors, all equal.

## Math functions

| Functions | |
|---|---|
| `abs(x)`, `sign(x)`, `min(a, b)`, `max(a, b)` | `sign` gives -1, 0 or 1 |
| `floor(x)`, `ceil(x)`, `round(x)` | |
| `sqrt(x)`, `log(x)`, `log10(x)`, `log_base(x, base)` | `log` is the natural logarithm |
| `sin(a)`, `cos(a)`, `tan(a)`, `asin(x)`, `acos(x)`, `atan(x)` | **angles are in degrees** |
| `hypot(x, y)`, `angle(x, y)` | the length and direction of a vector |
| `angle_diff(a, b)` | the smaller angle between two directions |
| `div_floor(a, b)`, `mod_floor(a, b)` | rounded down, so `mod_floor` has the sign of `b` |
| `noise(x, y)` | simplex noise, the same for the same `x` and `y` |
| `rand(n)` | a random number from 0 up to `n` |

Some numbers have names:

| Constants | |
|---|---|
| `number::HUGE` | larger than any number you compare it with |
| `number::MAX_INT` | 9007199254740992: whole numbers up to here are exact |
| `math::PI`, `math::E` | |
| `math::DEG_TO_RAD`, `math::RAD_TO_DEG` | multiply an angle by one to convert it |

`number::HUGE` is the start for finding the smallest of some numbers, and `-number::HUGE` for the largest:

```mist
let mut low = number::HUGE;
let mut high = -number::HUGE;
for x in [12, -5, 30] {
    low = min(low, x);
    high = max(high, x);
}
print(low, " ", high);
```

```output
-5 30
```

```mist
print(sin(90), " ", hypot(3, 4), " ", angle(0, 1), " ", angle_diff(350, 10));
```

```output
1 5 90 20
```

## Text

`print` takes one or more values and puts nothing between them. It can't print a struct, a tuple or an array: print their parts.

```mist
let count = 3;
print("Units: ", count, "\n", "ready: ", count > 2);
```

```output
Units: 3
ready: 1
```

- A `bool` prints as `1` or `0`, and an enum as the number of its variant. For words, use `if ready { "yes" } else { "no" }`, or a `match`.
- Content, blocks and units print as their name in the game, such as `copper` or `thorium-reactor`. (The outputs in this guide come from the project's emulator, which shows content as `@copper`.)
- In a string, `\n` starts a new line, `\"` is a quote and `\\` a backslash. There are no other escapes.
- Color text with the game's markup: `"[green]ok[]"`.
- A number that is very close to a whole one prints as that whole number.

Text is built by printing it. Strings can be compared, copied and passed around, but not joined, cut or measured: `"a" + "b"` is an error.

The text buffer holds 400 characters, and what is printed beyond them is lost.

## `null`

Things in the world may not be there: a unit dies, a search finds nothing. So `Unit`, `Building` and all content types can be `null`. Numbers, `bool`s and strings can't be written as `null`.

```mist
link chest = container1;

let first = chest.sensor(@firstItem);
if first == null { print("empty"); } else { print("has ", first); }
```

The compiler doesn't make you test for `null`. Asking a `null` unit for its health gives `null`, which counts as 0 in arithmetic and as false in a `bool`.

## Blocks have values

A block `{ … }` gives the value of its last expression, if that has no `;`:

```mist
let area = {
    let w = 3;
    let h = 4;
    w * h
};
print(area);
```

```output
12
```

This is how functions return values and how `if` and `match` choose them. A stray `;` after the last expression takes the value away, and is the usual cause of `must return a number on every path`.
