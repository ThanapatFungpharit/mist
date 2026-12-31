# Generics and modules

Reusing code for several types, and across files. Before: [Ownership](ownership.md). Next: [The standard library](library.md).

## Generic functions

A function can leave a type open, `<T>`, or a number, `<const N>`:

```mist
func either<T>(first: bool, a: T, b: T) -> T {
    if first { a } else { b }
}

func sum<const N>(values: &Array<number, N>) -> number {
    let mut total = 0;
    for v in values { total += v; }
    total
}

print(either(true, "yes", "no"), " ", either(false, 1, 2), " ", sum(&[1, 2, 3]));
```

```output
yes 2 6
```

What `T` and `N` stand for mostly follows from the arguments, or from the type that the result is needed as. Where nothing says it, write it: `sum::<3>(&values)`.

A length in a type can be calculated from other numbers, with `+`, `-`, `*`, `/`, `%` and parentheses:

```mist
func with_last<const N>(values: &Array<number, N>, last: number) -> Array<number, N + 1> {
    let mut all = [last; N + 1];
    for i, v in values { all[i] = v; }
    all
}

let all = with_last(&[1, 2, 3], 4);
print(all.len, " ", all[3]);
```

```output
4 4
```

`N` has to follow from something simpler then: an argument of the type `Array<number, N + 1>` alone doesn't say what `N` is.

The compiler makes one function for each list of types that you use, so generics cost nothing at run time. The body is checked for each type it is used with, and an error names it. To say what a type must have instead, use a [trait](#traits).

```mist
struct Point { x: number, y: number }

func is_positive<T>(a: T) -> bool { a > 0 }
print(is_positive(1));
print(is_positive(Point { x: 1, y: 2 }));
```

```errors
error: '>' needs numbers, found a Point, which has no 'operator compare' (in 'is_positive<Point>')
 --> main.mist:3:37
  |
3 | func is_positive<T>(a: T) -> bool { a > 0 }
  |                                     ^
```

## Generic structs

```mist
struct Ring<const N> { items: Array<number, N>, at: number }

impl Ring<N> {
    func new() -> Ring<N> { Ring { items: [0; N], at: 0 } }
    func push(&mut self, x: number) {
        self.items[self.at] = x;
        self.at = (self.at + 1) % N;
    }
    func average(&self) -> number {
        let mut total = 0;
        for x in self.items { total += x; }
        total / N
    }
}

let mut recent = Ring::<4>::new();
for x in 1..=6 { recent.push(x); }
print(recent.average());
```

```output
4.5
```

`impl Ring<N>` names the open parts again, without `const`. In a type, write them all: `let r: Ring<4> = Ring::new();`.

## Traits

A trait lists functions that a type must have. `impl … for` gives them to a type, and `<T: Shape>` takes only types that have them:

```mist
trait Shape {
    func area(&self) -> number;
    func twice(&self) -> number { self.area() * 2 }
}

struct Square { side: number }
struct Rect { w: number, h: number }

impl Shape for Square {
    func area(&self) -> number { self.side ** 2 }
}

impl Shape for Rect {
    func area(&self) -> number { self.w * self.h }
}

func larger<A: Shape, B: Shape>(a: &A, b: &B) -> number { max(a.area(), b.area()) }

let s = Square { side: 3 };
let r = Rect { w: 2, h: 5 };
print(larger(&s, &r), " ", r.twice());
```

```output
10 20
```

`area` ends in `;`, so each type writes it. `twice` has a body, which every type gets that doesn't write its own. `Self` is the type itself, in a trait and in any `impl` block: `func new() -> Self`.

A type without the trait is an error where you use it:

```mist
trait Shape { func area(&self) -> number; }

func double<T: Shape>(x: &T) -> number { x.area() * 2 }
print(double(&5));
```

```errors
error: 'double' needs a type with the trait 'Shape' for 'T', and a number has no 'impl Shape'
 --> main.mist:4:7
  |
4 | print(double(&5));
  |       ^^^^^^^^^^
```

A type with a method `next` can be gone over with `for`, until `next` gives `None`:

```mist
struct Countdown { left: number }

impl Countdown {
    func next(&mut self) -> Option<number> {
        if self.left == 0 { return None; }
        self.left -= 1;
        Some(self.left)
    }
}

for n in (Countdown { left: 3 }) { print(n, " "); }
```

```output
2 1 0 
```

Built-in types can have traits and functions of their own too:

```mist
impl number {
    func clamped(self, low: number, high: number) -> number { max(low, min(high, self)) }
}

impl Array<T, N> {
    func last(&self) -> T { self[N - 1] }
}

let speed = 12;
print(speed.clamped(0, 10), " ", [3, 4, 5].last());
```

```output
10 5
```

They are for the file that has the `impl` block, and for files that import it.

A trait is not a type of its own: an array holds one type, not "anything with an area". For a mix of shapes, use an enum with values.

## Versions of a function

A function of a type can have several versions, which take different arguments. Each one but the first says `overload`:

```mist
struct Tank { level: number }

impl Tank {
    func fill(&mut self) { self.level = 100; }
    overload func fill(&mut self, by: number) { self.level = min(self.level + by, 100); }
    overload func fill(&mut self, from: &mut Tank) {
        let moved = min(from.level, 100 - self.level);
        self.level += moved;
        from.level -= moved;
    }
}

let mut a = Tank { level: 0 };
let mut b = Tank { level: 0 };
a.fill(30);
b.fill();
a.fill(&mut b);
print(a.level, " ", b.level);
```

```output
100 30
```

The game's types can get versions too, here of `move`:

```mist
struct Place { x: number, y: number }

impl Unit {
    overload func move(self, to: &Place) { self.move(to.x, to.y); }
}

let home = Place { x: 10, y: 20 };
ubind @poly as u {
    u.move(&home);
    u.move(30, 40);
}
```

- A call takes the version that its arguments fit. If several do, the last one added wins: first those of the modules, in the order of the `import`s, then those of your file.
- Inside a version, the function's name means the ones below it, so `self.move(to.x, to.y)` is the game's.
- Only functions of a type have versions. Two functions outside of `impl` blocks can't share a name.
- Operators have versions as well: `overload operator *`. See [Operators](structs-and-enums.md#operators).

Without `overload`, taking a name that is in use is an error, and so is an `overload` of nothing:

```mist
struct Tank { level: number }

impl Tank {
    func fill(&mut self) { self.level = 100; }
    overload func fil(&mut self, by: number) { self.level += by; }
}
```

```errors
error: 'Tank' has no function 'fil' that this could overload: write 'func' for a new one
 --> main.mist:5:5
  |
5 |     overload func fil(&mut self, by: number) { self.level += by; }
  |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

error: aborting due to 1 previous error
```

## Modules

Code that several programs share goes in a file of its own. `export` marks what other files may use:

```mist shapes.mist
export struct Rect { w: number, h: number }

impl Rect {
    func area(&self) -> number { self.w * self.h }
}

export const UNIT = 8;

export func square(side: number) -> Rect { Rect { w: side, h: check(side) } }

func check(side: number) -> number { max(side, 0) }
```

`import shapes;` reads `shapes.mist` from the folder of the main file:

```mist
import shapes;

let r = shapes::square(3);
let s = shapes::Rect { w: 2, h: 5 };
print(r.area(), " ", s.area() * shapes::UNIT);
```

```output
9 80
```

- Names of a module are written with its name before them.
- `check` isn't exported, so only `shapes.mist` can use it. The fields and methods of an exported type are exported with it.
- A module declares functions, types and constants. It has no statements, links or `expose`, as those are about the processor: pass a `Building` to a function of the module instead.
- A module sees only its own names and those of the modules it imports, not those of the main file.
- Compile only the main file: `mist main.mist`. The modules become part of the same program, so calling into one costs nothing extra.

A module can be in another folder. Its path starts from the folder of the main file, in every file of the program, and `..` goes one folder up:

```mist lib/grid.mist
import shapes;

export func cells(side: number) -> number { shapes::square(side).area() / shapes::UNIT }
```

```mist ../common/grid.mist
export const SIZE = 16;
```

```mist
import lib/grid;
import ../common/grid as map;

print(grid::cells(map::SIZE));
```

```output
32
```

A module is called by the last part of its path. `as` gives it another name in this file, which it needs where two would have the same.

## The library's modules

Mist comes with modules of its own, in the folder `std`. `import std/vector;` gives `Vector2`, a place on the map that units and buildings take for `x, y`. [The standard library](library.md) shows what is in it.
