# Control flow

Conditions, loops and `match`. Before: [Language basics](language-basics.md). Next: [Functions](functions.md).

## `if`

```mist
let heat = 0.8;
if heat > 0.9 {
    print("danger");
} else if heat > 0.5 {
    print("warm");
} else {
    print("fine");
}
```

```output
warm
```

- The braces are always needed. There is no `then` or `do` before them: leave those of older programs out.
- The condition must be a `bool`: write `if count > 0`, not `if count`.
- As an expression, `if` needs an `else`, and both sides must have the same type:

```mist
let stock = 120;
let label = if stock >= 100 { "full" } else { "filling" };
print(label);
```

```output
full
```

## `while`, `repeat` and `loop`

`while` tests before each lap, `repeat` after it, so its body runs at least once. `repeat` stops when its condition becomes **true**, and ends with `;`. The condition can use what the body declares.

```mist
let mut n = 100;
let mut halvings = 0;
while n > 1 {
    n = floor(n / 2);
    halvings += 1;
}

let mut tries = 0;
repeat {
    tries += 1;
} until tries * tries > 10;

print(halvings, " ", tries);
```

```output
6 4
```

`loop { … }` has no condition: it runs until a `break`, or for ever. What `break` is given is the value of the loop:

```mist
let mut n = 100;
let multiple = loop {
    n += 1;
    if n % 7 == 0 { break n; }
};
print(multiple);
```

```output
105
```

## `for`

Over numbers:

```mist
for i in 0..3 { print(i, " "); }
for i in 0..=3 { print(i, " "); }
for i in 10..0 step -5 { print(i, " "); }
```

```output
0 1 2 0 1 2 3 10 5 
```

- `a..b` leaves out `b`, and `a..=b` includes it.
- `step` must be known when the program is compiled, and can be a fraction. To count down it must be negative: `3..0` alone never runs, and is an error.
- The bounds are calculated once, before the first lap. The variable of the loop can't be assigned.

Over the elements of an [array or list](arrays-and-lists.md), with or without their index:

```mist
let names = ["duo", "hail", "lancer"];
for name in names { print(name, " "); }
for i, name in names { print(i, "=", name, " "); }
```

```output
duo hail lancer 0=duo 1=hail 2=lancer 
```

Elements that are tuples or structs can be taken apart right there:

```mist
for (item, amount) in [(@copper, 40), (@lead, 25)] { print(item, "=", amount, " "); }
```

```output
@copper=40 @lead=25 
```

While a loop goes over an array, the array can't be changed. To change elements, loop over the indices: `for i in 0..a.len { a[i] += 1; }`.

A range can also be kept in a variable. Its type is `Range`, and it knows its `start` and `end`, and what it `contains`:

```mist
let shift = 2..5;
for hour in shift { print(hour, " "); }
if not shift.contains(5) { print("done by 5"); }
```

```output
2 3 4 done by 5
```

## `break`, `continue` and labels

`break` leaves the innermost loop, and `continue` goes on with its next lap. Name a loop to reach it from one inside:

```mist
search: for x in 1..10 {
    for y in 1..10 {
        if x * y == 42 {
            print(x, " * ", y);
            break search;
        }
    }
}
```

```output
6 * 7
```

`stop()` ends the whole program for good. The processor then does nothing until its code is edited, so use it for errors that need a person.

## `match`

`match` compares a value with patterns, from the top, and takes the first arm that fits:

```mist
let wave = 27;
let kind = match wave {
    0 => "none",
    1 | 2 => "first",
    3..10 => "early",
    10..=30 if wave % 5 == 0 => "boss",
    10..=30 => "middle",
    _ => "late",
};
print(kind);
```

```output
middle
```

A pattern can be:

| Pattern | Fits |
|---|---|
| `5`, `"text"`, `true`, `@copper` | that value |
| `LIMIT` | the value of a constant |
| `State::Idle` | a variant of an enum |
| `1..5`, `1..=5`, `..0`, `10..` | numbers in a range |
| `a \| b` | what either fits |
| `n`, `mut n` | anything, and names it `n` |
| `(p, q)` | a tuple whose parts fit |
| `Order::Mine(p)` | a variant whose values fit |
| `Point { x: p, y, .. }` | a struct whose fields fit; `y` names the field `y`, and `..` skips the others |
| `_` | anything |

An arm may add a condition with `if`. Arms are separated by commas, which are optional after a block `{ … }`.

**Every value must be covered.** The compiler tells you what is missing:

```mist
enum Mode { Idle, Guard, Retreat }

let mode = Mode::Guard;
match mode {
    Mode::Idle => print("idle"),
    Mode::Guard => print("guard"),
}
```

```errors
error: 'match' is not exhaustive: missing Mode::Retreat
 --> main.mist:4:1
  |
4 | match mode {
  | ^^^^^^^^^^^^
```

Listing every variant rather than ending with `_` is a good habit: when you add a variant later, the compiler shows you each `match` to update. An arm that can never be taken is an error too.

An arm can also leave, with `return`, `break` or `continue`. Then it needs no value:

```mist
let mut total = 0;
for reading in [Some(5), None, Some(7)] {
    total += match reading {
        Some(n) => n,
        None => continue,
    };
}
print(total);
```

```output
12
```

An arm can also be an assignment, `0 => count += 1,`. More than one statement goes in braces: `0 => { count += 1; print(count); }`.

Patterns nest, and what they name can be used in the condition and the arm:

```mist
func place(at: (number, number)) -> str {
    match at {
        (0, 0) => "the origin",
        (x, y) if x == y => "on the diagonal",
        (0, _) | (_, 0) => "on an axis",
        _ => "elsewhere",
    }
}
print(place((0, 0)), ", ", place((3, 3)), ", ", place((0, 5)));
```

```output
the origin, on the diagonal, on an axis
```

`null` isn't a pattern. Test for it with `if x == null` first, or let `_` cover it.

## `if let`, `while let` and `let … else`

When only one pattern matters, `if let` is shorter than a `match`. It can have an `else`:

```mist
enum Order { Mine(Item), Wait }

let order = Order::Mine(@sand);
if let Order::Mine(item) = order {
    print("mining ", item);
} else {
    print("waiting");
}
```

```output
mining @sand
```

`while let` repeats as long as the pattern fits, and evaluates the value again each time:

```mist
func next(n: number) -> Option<number> {
    if n > 1 { Some(div_floor(n, 2)) } else { None }
}

let mut n = 20;
while let Some(half) = next(n) {
    print(half, " ");
    n = half;
}
```

```output
10 5 2 1 
```

`let … else` names the parts for the rest of the block. Its `else` runs when the pattern doesn't fit, and must leave, with `return`, `break`, `continue` or `stop()`:

```mist
func doubled(n: Option<number>) -> number {
    let Some(value) = n else { return 0; };
    value * 2
}
print(doubled(Some(4)), " ", doubled(None));
```

```output
8 0
```

A pattern that always fits needs no `else`: `let (x, y) = position;`, `let Point { x, .. } = p;`. `let _ = f();` drops a value.

## Waiting

`wait(seconds)` pauses the program. The rest of the world goes on, so read sensors again after it rather than before.
