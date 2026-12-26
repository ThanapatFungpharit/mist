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
- Structs can't be compared with `==` or printed. Compare or print their fields.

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

Variants carry no data. Where you need some, put the enum in a struct beside it.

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

Enums can have methods too. As enums are copied, `self` is fine there:

```mist
enum Level { Low, High }

impl Level {
    func of(fraction: number) -> Level {
        if fraction < 0.5 then { Level::Low } else { Level::High }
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

`impl` is for the types that your program declares, not for `number` or `Building`. A method costs exactly what a function does.
