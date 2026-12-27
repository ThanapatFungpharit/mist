# Functions

Declaring functions, tuples, closures and recursion. Before: [Control flow](control-flow.md). Next: [Structs and enums](structs-and-enums.md).

## Declare and call

```mist
func clamp(x: number, low: number, high: number) -> number {
    if x < low { return low; }
    if x > high { return high; }
    x
}

print(clamp(120, 0, 100));
```

```output
100
```

- Every parameter has a type. `-> T` gives the type of the result; without it, the function returns nothing.
- The last expression, without `;`, is the result. `return` leaves early.
- Functions are declared outside of other functions and blocks, in any order. They may be used before they are declared.
- Parameters can't be assigned. Copy one into a `let mut` to change it.

## What a function can see

A function sees its parameters, its own variables, constants, links, and `expose` and `remote` variables. **It doesn't see the program's `let` variables:**

```mist
let bonus = 5;
func score(hits: number) -> number { hits * 10 + bonus }
print(score(3));
```

```errors
error: unknown name 'bonus'
 --> main.mist:2:50
  |
2 | func score(hits: number) -> number { hits * 10 + bonus }
  |                                                  ^^^^^
```

Make it a `const` if it never changes, or pass it as an argument. To let a function change a variable, [lend it](ownership.md#lending-with-mut): `score(&mut total)`.

## Defaults

A parameter can have a default, which a call may leave out. The parameters after it then need one too.

```mist
func price(amount: number, each: number = 5, tax: number = 0) -> number {
    amount * each + tax
}
print(price(2), " ", price(2, 10), " ", price(2, 10, 3));
```

```output
10 20 23
```

A default is a constant or `null`.

An argument can say which parameter it is for. That tells the reader what a bare `true` means, and lets a call leave out any default, not only the last ones:

```mist
func aim(x: number, y: number = 0, speed: number = 5, fire: bool = false) {
    print(x, " ", y, " ", speed, " ", fire, "\n");
}

aim(3, fire: true);
aim(speed: 9, x: 1);
```

```output
3 0 5 1
1 0 9 0
```

Arguments with a name come after those without. Built-in functions take theirs in order only.

## Functions in functions

A helper that only one function needs can stand in it. Nothing else sees it, and it sees none of the variables around it, so give it what it needs:

```mist
func area(w: number, h: number) -> number {
    func positive(x: number) -> number { max(x, 0) }
    positive(w) * positive(h)
}
print(area(3, 4), " ", area(-3, 4));
```

```output
12 0
```

## Tuples

A tuple groups a few values without declaring a struct, for example to return two results:

```mist
func split(total: number, size: number) -> (number, number) {
    (div_floor(total, size), total % size)
}

let (stacks, rest) = split(130, 50);
print(stacks, " stacks and ", rest, "\n");

let pair = split(77, 10);
print(pair.0, " ", pair.1);
```

```output
2 stacks and 30
7 7
```

A parameter can take a tuple or a struct apart as well. It has a type like any other, and `_` stands for one that isn't used:

```mist
func length((x, y): (number, number), _: number) -> number { hypot(x, y) }
print(length((3, 4), 0));
```

```output
5
```

`_` skips a part: `let (stacks, _) = split(130, 50);`. Without `let`, the parts go to variables that exist already: `(a, b) = (b, a);` swaps two. A tuple has at least two parts. Past two or three, a [struct](structs-and-enums.md) with names is easier to read.

## Functions that take functions

A parameter can be a function. Its type is written `func(number) -> bool`. Give it a **closure**, `|x| …`, or the name of a function:

```mist
func count_if<const N>(items: &Array<number, N>, test: func(number) -> bool) -> number {
    let mut found = 0;
    for x in items {
        if test(x) { found += 1; }
    }
    found
}

func is_even(x: number) -> bool { x % 2 == 0 }

let levels = [3, 8, 12, 5, 20];
let limit = 6;
print(count_if(&levels, |x| x > limit), " ", count_if(&levels, is_even));
```

```output
3 3
```

(`<const N>` makes the function work for any length: see [Generics](generics-and-modules.md).)

Unlike a function, a closure uses the variables around it, and can change those that are `let mut`:

```mist
func each<const N>(items: &Array<number, N>, do_it: func(number)) {
    for x in items { do_it(x); }
}

let mut total = 0;
each(&[4, 5, 6], |x| { total += x; });
print(total);
```

```output
15
```

- Its parameters can be patterns too: `|(x, y)| x + y`, `|_, b| b`.
- A closure for a function that returns nothing needs braces and a `;`: `|x| { total += x; }`.
- `return` inside a closure leaves the closure, not the function around it. Such a closure says its type: `|x| -> number { … }`.
- Closures can't be in a struct or an array, and an `if` can't choose between two. This is what makes them free: which function is called is known when the program is compiled.

`let` keeps a closure, or a function by its name. Write the types of a closure's parameters, as nothing else says them here:

```mist
let mut price = 5;
let cost = |count: number| count * price;
print(cost(2));
price = 7;
print(" ", cost(2));
```

```output
10 14
```

The closure uses `price` as it is when it is called. A variable that holds a function always holds the same one.

A function can also give one. The closure takes the variables that it uses with it, so each call makes one of its own:

```mist
func counter(step: number) -> func() -> number {
    let mut n = 0;
    || { n += step; n }
}

let ones = counter(1);
let tens = counter(10);
ones();
print(ones(), " ", tens());
```

```output
2 10
```

## Recursion

A function can call itself:

```mist
func fibonacci(n: number) -> number {
    if n < 2 { n } else { fibonacci(n - 1) + fibonacci(n - 2) }
}
print(fibonacci(10));
```

```output
55
```

MLOG has no stack, so the compiler builds one, from the processor's variables or from a memory block that you give with `--stack bank1`. Its size is limited: a recursion that goes too deep stops the program. The compiler warns where the stack holds only a few calls. A function whose recursive call is the very last thing it does needs no stack at all, and becomes a loop. So does most often one that calls itself in a single place, such as `n * fact(n - 1)`: it becomes two loops. One that never reaches its end then runs forever. Where a loop is just as clear, it is as fast or faster.

Each call has arrays of its own, and can pass and return them:

```mist
func smaller(values: &Array<number, 4>, count: number, limit: number) -> number {
    if count == 0 { return 0; }
    let mut rest = [0; 4];
    for i in 1..count { rest[i - 1] = values[i]; }
    let found = smaller(&rest, count - 1, limit);
    if values[0] < limit { found + 1 } else { found }
}
print(smaller(&[4, 9, 2, 7], 4, 5));
```

```output
2
```

That copies the array at each call, and keeps it on the stack. Passing the same array on, as in `sort(a, low, middle)`, costs nothing.

## `inline`

The compiler copies functions into their callers wherever that makes the program faster and it still fits. So you rarely need the keyword, which forces the copy:

```mist
inline func square(x: number) -> number { x * x }
print(square(7));
```

```output
49
```

Split programs into functions for clarity: a function that is used once costs nothing. A recursive function can't be `inline`.
