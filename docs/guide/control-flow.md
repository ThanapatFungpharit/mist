# Control flow

Conditions, loops and `match`. Before: [Language basics](language-basics.md). Next: [Functions](functions.md).

## `if`

```mist
let heat = 0.8;
if heat > 0.9 then {
    print("danger");
} else if heat > 0.5 then {
    print("warm");
} else {
    print("fine");
}
```

```output
warm
```

- `then` goes before the block, and the braces are always needed.
- The condition must be a `bool`: write `if count > 0 then`, not `if count then`.
- As an expression, `if` needs an `else`, and both sides must have the same type:

```mist
let stock = 120;
let label = if stock >= 100 then { "full" } else { "filling" };
print(label);
```

```output
full
```

## `while` and `repeat`

`while` tests before each lap, `repeat` after it, so its body runs at least once. `repeat` stops when its condition becomes **true**, and ends with `;`.

```mist
let mut n = 100;
let mut halvings = 0;
while n > 1 do {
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

`while true do { … }` runs for ever.

## `for`

Over numbers:

```mist
for i in 0..3 do { print(i, " "); }
for i in 0..=3 do { print(i, " "); }
for i in 10..0 step -5 do { print(i, " "); }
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
for name in names do { print(name, " "); }
for i, name in names do { print(i, "=", name, " "); }
```

```output
duo hail lancer 0=duo 1=hail 2=lancer 
```

While a loop goes over an array, the array can't be changed. To change elements, loop over the indices: `for i in 0..a.len do { a[i] += 1; }`.

A range is part of `for` and `match` only. It isn't a value that a variable can hold.

## `break`, `continue` and labels

`break` leaves the innermost loop, and `continue` goes on with its next lap. Name a loop to reach it from one inside:

```mist
search: for x in 1..10 do {
    for y in 1..10 do {
        if x * y == 42 then {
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

`null` isn't a pattern. Test for it with `if x == null then` first, or let `_` cover it.

## Waiting

`wait(seconds)` pauses the program. The rest of the world goes on, so read sensors again after it rather than before.
