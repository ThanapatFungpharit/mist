# Structs and enums

Types of your own, and functions that belong to them. Before: [Functions](functions.md). Next: [Arrays and lists](arrays-and-lists.md).

## Structs

A struct groups named values:

```mist
struct Post {
    x: number,
    y: number,
    fuel: Item,
}

let mut post = Post { x: 10, y: 20, fuel: @coal };
post.x += 5;
print(post.x, " ", post.y, " ", post.fuel);
```

```output
15 20 @coal
```

- A literal gives every field, in any order. `Post { x, y, fuel: @coal }` is short for `x: x, y: y`, when variables have the names of the fields.
- The variable must be `let mut` for its fields to change.
- A struct may hold other structs and arrays. It costs nothing: each field is a variable of its own in MLOG.
- `==` compares two structs field by field. It works for tuples, arrays and enums with values too.
- Structs can't be printed. Print their fields.

A field can have a default, a constant that a literal may leave out. And `..other` at the end of a literal takes the fields that you don't give from another value:

```mist
struct Style { size: number = 8, bold: bool = false, color: number }

let plain = Style { color: 1 };
let title = Style { bold: true, ..plain };
print(title.size, " ", title.color, "\n");
if title != plain { print("not the same"); }
```

```output
8 1
not the same
```

## Names for types

`type` gives a type a shorter or clearer name. It is the same type, not a new one:

```mist
type Point = (number, number);
type Route = Array<Point, 3>;

let route: Route = [(0, 0), (3, 4), (3, 10)];
let mut length = 0;
for i in 1..3 {
    length += hypot(route[i].0 - route[i - 1].0, route[i].1 - route[i - 1].1);
}
print(length);
```

```output
11
```

## Enums

An enum is one of several named variants:

```mist
enum Task { Idle, Mine, Deliver }

let task = Task::Mine;
print(match task {
    Task::Idle => "waiting",
    Task::Mine => "mining",
    Task::Deliver => "delivering",
});
```

```output
mining
```

Prefer an enum to numbers such as `0`, `1` and `2`: the compiler then checks that every `match` handles every case, and the program is as fast.

Each variant is a number, counted from 0 or as you say, and `number(e)` gives it, for example to tell another processor:

```mist
enum Order { Mine = 1, Build, Attack = 10 }
print(number(Order::Build), " ", number(Order::Attack));
```

```output
2 10
```

There is no way back from a number to a variant except a `match`:

```mist
enum Order { Mine = 1, Build, Attack = 10 }

func order_of(code: number) -> Order {
    match code {
        1 => Order::Mine,
        10 => Order::Attack,
        _ => Order::Build,
    }
}
print(order_of(10) == Order::Attack);
```

```output
1
```

## Variants with values

A variant can hold values, which only it has:

```mist
enum Order {
    Move(number, number),
    Mine(Item),
    Wait,
}

func describe(order: Order) {
    match order {
        Order::Move(x, y) => print("move to ", x, ", ", y),
        Order::Mine(item) => print("mine ", item),
        Order::Wait => print("wait"),
    }
    print("\n");
}

describe(Order::Move(10, 20));
describe(Order::Mine(@sand));
describe(Order::Wait);
```

```output
move to 10, 20
mine @sand
wait
```

- The names in a pattern, such as `x` and `y`, hold the values in that arm. There is no other way to get at them, so you can't read the item of an order to move.
- Such an enum is like a struct: it moves when you use it, `copy(&order)` copies it, and `==` doesn't compare it. It costs one variable for the variant and one for each value.
- Its variants have no numbers.

[Control flow](control-flow.md#match) has more on patterns, and `if let` for when only one variant matters.

## A value that may be missing

`Option<T>` is an enum that is always there. A value of it is `Some(value)` or `None`, which are short for `Option::Some(value)` and `Option::None`. Return it where there may be nothing to return, instead of a number such as `-1` that a caller can forget to test:

```mist
func index_of(items: &Array<Item, 3>, wanted: Item) -> Option<number> {
    for i, item in items {
        if item == wanted { return Some(i); }
    }
    None
}

let items = [@copper, @lead, @sand];
if let Some(i) = index_of(&items, @sand) {
    print("at ", i, "\n");
}
print(index_of(&items, @coal).unwrap_or(-1));
```

```output
at 2
-1
```

`Result<T, E>` also says why there is nothing: `Ok(value)` or `Err(why)`. These four are the only variants that need no enum before them. If your program has a function or a variable called `Some`, that is what `Some` means there.

| Function | What it does |
|---|---|
| `o.is_some()`, `o.is_none()` | tests an `Option` |
| `r.is_ok()`, `r.is_err()` | tests a `Result` |
| `x.unwrap_or(other)` | the value of either, or `other` |
| `x.unwrap()` | the value of either; without one, the program stops |

A unit or a building that may be missing is `null` instead ([Units](units.md)).

## Methods

An `impl` block gives a struct or an enum functions of its own:

```mist
struct Tank { amount: number, capacity: number }

impl Tank {
    func new(capacity: number) -> Tank {
        Tank { amount: 0, capacity }
    }

    func fraction(&self) -> number {
        self.amount / self.capacity
    }

    func fill(&mut self, more: number) {
        self.amount = min(self.amount + more, self.capacity);
    }
}

let mut tank = Tank::new(50);
tank.fill(30);
tank.fill(5);
print(tank.fraction());
```

```output
0.7
```

The first parameter says how a method uses what it is called on:

| | The method | Called on |
|---|---|---|
| `&self` | reads it | any value |
| `&mut self` | may change it | a `let mut` variable, or a part of one |
| `self` | takes it: a struct can't be used afterwards | any value |
| none | is called on the type: `Tank::new(50)` | |

Use `&self` unless you have a reason not to. You don't write the `&` in the call: `tank.fill(30)`, not `(&mut tank).fill(30)`.

Enums can have methods too. As enums without values are copied, `self` is fine there:

```mist
enum Level { Low, High }

impl Level {
    func of(fraction: number) -> Level {
        if fraction < 0.5 { Level::Low } else { Level::High }
    }
    func label(self) -> str {
        match self { Level::Low => "[red]low", Level::High => "[green]high" }
    }
}
print(Level::of(0.8).label());
```

```output
[green]high
```

A block can hold constants of the type as well, called with its name too:

```mist
struct Tank { amount: number }

impl Tank {
    const MAX = 50;

    func is_full(&self) -> bool { self.amount >= Tank::MAX }
}

print(Tank { amount: 50 }.is_full(), " ", Tank::MAX);
```

```output
1 50
```

A method costs exactly what a function does. [Built-in types](generics-and-modules.md#traits) can have methods too.

## Operators

`operator` says what `+`, `-`, `*`, `/`, `%`, `**` and `<` do with your types:

```mist
struct Vector { x: number, y: number }

impl Vector {
    operator +(&self, other: &Self) -> Self {
        Vector { x: self.x + other.x, y: self.y + other.y }
    }
    operator *(&self, by: number) -> Self {
        Vector { x: self.x * by, y: self.y * by }
    }
    operator compare(&self, other: &Self) -> number {
        hypot(self.x, self.y) - hypot(other.x, other.y)
    }
}

let step = Vector { x: 3, y: 4 };
let mut at = Vector { x: 1, y: 0 } + step * 2;
at += step;
print(at.x, ",", at.y, " ", step < at);
```

```output
10,12 1
```

| You write | The type needs |
|---|---|
| `a + b`, `a += b` | `operator +(&self, other: &Self) -> Self`, and so for `-`, `*`, `/`, `%` and `**` |
| `-a` | `operator -(&self) -> Self` |
| `a < b`, `a <= b`, `a > b`, `a >= b` | `operator compare(&self, other: &Self) -> number`: below 0 if `self` comes first, 0 if neither does, above 0 if `other` does |
| `a == b`, `a != b` | Nothing: they compare all parts |

You write no `&` around an operator.

With `self`, your type is on the left, as in `step * 2`. For `2 * step`, write one without `self`, where your type comes second. `overload` says that there is another `*` already:

```mist
struct Money { cents: number }

impl Money {
    operator *(&self, by: number) -> Self { Money { cents: self.cents * by } }
    overload operator *(by: number, m: &Self) -> Self { m * by }
}

let price = Money { cents: 250 };
print((price * 2).cents, " ", (2 * price).cents);
```

```output
500 500
```

The type of the other side can differ as well. Here a `Span` times a number is longer, and times a `Span` is an area:

```mist
struct Area { tiles: number }
struct Span { tiles: number }

impl Span {
    operator *(&self, by: number) -> Span { Span { tiles: self.tiles * by } }
    overload operator *(&self, other: &Span) -> Area { Area { tiles: self.tiles * other.tiles } }
}

let width = Span { tiles: 3 };
let height = width * 2;
print(height.tiles, " ", (width * height).tiles);
```

```output
6 18
```

Functions can have [versions](generics-and-modules.md#versions-of-a-function) too. For places on the map, use the library's [`Vector2`](library.md#vectors) instead of writing your own.

## Printing

A type with a method `show` can be printed. `show` prints the parts as it likes:

```mist
struct Place { x: number, y: number }

impl Place {
    func show(&self) { print(f"({self.x}, {self.y})"); }
}

let home = Place { x: 10, y: 20 };
print(f"home: {home}");
```

```output
home: (10, 20)
```
