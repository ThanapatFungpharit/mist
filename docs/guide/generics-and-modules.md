# Generics and modules

Reusing code for several types, and across files. Before: [Ownership](ownership.md). Next: [Blocks and sensors](blocks-and-sensors.md).

## Generic functions

A function can leave a type open, `<T>`, or a number, `<const N>`:

```mist
func either<T>(first: bool, a: T, b: T) -> T {
    if first then { a } else { b }
}

func sum<const N>(values: &Array<number, N>) -> number {
    let mut total = 0;
    for v in values do { total += v; }
    total
}

print(either(true, "yes", "no"), " ", either(false, 1, 2), " ", sum(&[1, 2, 3]));
```

```output
yes 2 6
```

What `T` and `N` stand for mostly follows from the arguments, or from the type that the result is needed as. Where nothing says it, write it: `sum::<3>(&values)`.

The compiler makes one function for each list of types that you use, so generics cost nothing at run time. There are no traits: the body is checked for each type it is used with, and an error names it.

```mist
struct Point { x: number, y: number }

func is_same<T>(a: &T, b: &T) -> bool { *a == *b }
print(is_same(&1, &2));
print(is_same(&Point { x: 1, y: 2 }, &Point { x: 1, y: 2 }));
```

```errors
error: values of type Point cannot be compared with '==' (in 'is_same<Point>')
 --> main.mist:3:41
  |
3 | func is_same<T>(a: &T, b: &T) -> bool { *a == *b }
  |                                         ^^^^^^^^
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
        for x in self.items do { total += x; }
        total / N
    }
}

let mut recent = Ring::<4>::new();
for x in 1..=6 do { recent.push(x); }
print(recent.average());
```

```output
4.5
```

`impl Ring<N>` names the open parts again, without `const`. In a type, write them all: `let r: Ring<4> = Ring::new();`.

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
