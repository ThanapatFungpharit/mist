# The standard library

What comes with Mist. Before: [Generics and modules](generics-and-modules.md). Next: [Blocks and sensors](blocks-and-sensors.md).

Most of it is always there, without an `import`: functions such as `max`, `floor` and `print`, the types [`Vec` and `Map`](arrays-and-lists.md), and the constants of `math` and `number`. Lists and arrays can [find, count and sort](arrays-and-lists.md#find-count-sort-and-take-out). [SEMANTICS.md](../SEMANTICS.md) lists them all.

```mist
print(max(3, 7), " ", floor(math::PI * 100), " ", hypot(3, 4));
```

```output
7 314 5
```

A number has two functions of its own. `x.clamp(low, high)` keeps it between two others, and `x.rescale(low, high, to_low, to_high)` moves it from one scale to another, such as a health of 0 to 460 to a bar of 0 to 80 pixels:

```mist
let health = 115;
print(health.rescale(0, 460, 0, 80), " ", 130.clamp(0, 100), " ", (-5).clamp(0, 100));
```

```output
20 100 0
```

What not every program needs is in modules of the folder `std`, which you import. There is one so far, `std/vector`.

## Vectors

`std/vector` has the type `Vector2`: a place on the map, or a way from one place to another, in tiles.

```mist
import std/vector;

let base = vector::Vector2::new(10, 20);
let ore = vector::Vector2::new(13, 24);
let way = ore - base;

print(f"from {base} to {ore}\n");
print(f"way {way}, {way.length()} tiles\n");
print(f"halfway {base.lerp(&ore, 0.5)}\n");
print(f"twice as far {base + 2 * way}");
```

```output
from (10, 20) to (13, 24)
way (3, 4), 5 tiles
halfway (11.5, 22)
twice as far (16, 28)
```

| | Gives |
|---|---|
| `Vector2::new(x, y)` | A place |
| `Vector2::from_angle(degrees, length)` | A way in a direction: 0 is right, 90 up. The length is 1 if you leave it out |
| `a + b`, `a - b`, `-a`, `a * n`, `n * a`, `a / n` | A vector |
| `a.normalized()` | The same direction with a length of 1 |
| `a.rotated(degrees)` | `a` turned to the left |
| `a.lerp(&b, t)` | The place at a part of the way: `t` is 0 at `a` and 1 at `b` |
| `a.length()`, `a.distance(&b)` | Tiles |
| `a.angle()` | Degrees, from 0 to 360 |
| `a.dot(&b)` | The dot product: 0 at a right angle |

You write no `&` around an operator, but a method that takes another vector needs one: `a.distance(&b)`. That way `b` can still be used afterwards.

## Vectors for units and buildings

With the import, `position()` says where a unit or a building is, and what takes `x, y` takes a vector too:

```mist
import std/vector;

let home = vector::Vector2::new(50, 50);

ubind @poly as u {
    let away = u.position() - home;
    if away.length() > 10 { u.move(&(home + away.normalized() * 10)); }
}
```

This keeps a poly within 10 tiles of `home`. These take a vector:

- Of a unit: `move`, `approach`, `pathfind`, `aim`, `mine`, `build`, `deconstruct`, `within`, `get_block`, `get_building` and `get_floor`.
- Of a building: `aim`.

The rest of their arguments stay the same: `u.approach(&home, 5)` is `u.approach(50, 50, 5)`. Both ways work side by side, as the library adds [versions](generics-and-modules.md#versions-of-a-function) of the game's functions. A vector costs nothing by itself: `u.move(&home)` is the same instruction as `u.move(50, 50)`.

Each file imports the library itself: what a module of yours imports isn't seen by the main file.

## Adding to the library

The library's types are like your own, so an `impl` block can add functions to them, and versions of those they have. Here `*` also takes two vectors:

```mist
import std/vector;

impl vector::Vector2 {
    func rounded(&self) -> Self { Self { x: round(self.x), y: round(self.y) } }
    overload operator *(&self, other: &Self) -> Self {
        Self { x: self.x * other.x, y: self.y * other.y }
    }
}

let size = vector::Vector2::new(2.6, 4.2);
print(size.rounded(), " ", size.rounded() * vector::Vector2::new(10, 100), " ", size.rounded() * 2);
```

```output
(3, 4) (30, 400) (6, 8)
```

[`12_vectors.mist`](../../examples/12_vectors.mist) is a whole program with vectors and overloads. The exact rules are in [SEMANTICS.md](../SEMANTICS.md), S52 and S54.
