# Arrays and lists

Many values of one type, in order or by a key. Before: [Structs and enums](structs-and-enums.md). Next: [Ownership](ownership.md).

## Arrays

`Array<T, N>` holds exactly `N` values. The length is part of the type and never changes.

```mist
let costs = [40, 25, 60];
let mut stock = [0; 4];
stock[1] = 12;
stock[1] += 3;
print(costs[2], " ", stock[1], " ", stock.len);
```

```output
60 15 4
```

- `[a, b, c]` lists the elements. `[value; N]` repeats one, and `N` must be known when the program is compiled: a number, a `const`, or the `.len` of another array.
- Indices start at 0. An index with a fraction is rounded towards 0.
- `[value; N]` copies a struct or an array too: `[[0; 3]; 3]` is a grid of 3 by 3.

Arrays of arrays, and of structs, work as you'd expect:

```mist
struct Slot { item: Item, amount: number }

let slots = [
    Slot { item: @copper, amount: 5 },
    Slot { item: @lead, amount: 8 },
];
let mut grid = [[0; 3], [0; 3]];
grid[1][2] = 7;

let mut total = 0;
for slot in slots { total += slot.amount; }
print(total, " ", grid[1][2]);
```

```output
13 7
```

A range between the brackets copies a part of an array into a shorter one. Its ends are numbers or constants, and either may be left out:

```mist
let days = [5, 8, 2, 9, 4, 1, 7];
let work = days[..5];
let rest = days[5..];
print(work.len, " ", rest[0] + rest[1]);
```

```output
5 8
```

## Indices are checked

An index that is known to be wrong is an error:

```mist
let bins = [0; 4];
print(bins[4]);
```

```errors
error: index 4 is out of range for Array<number, 4> (valid: 0 to 3)
 --> main.mist:2:12
  |
2 | print(bins[4]);
  |            ^
```

An index calculated at run time is tested when it is used, unless the compiler can prove it is right. If it is wrong, **the program stops for good**, rather than read or write something else. A processor that suddenly does nothing has often met such an index.

The test costs one or two instructions. `for x in a` and `for i in 0..a.len` need none. Where you are sure and speed matters, `unsafe` leaves the tests out:

```mist
let table = [3, 1, 4, 1, 5, 9, 2, 6];
let i = @links % 8;
print(unsafe { table[i] });
```

If you are wrong, anything may happen, silently. `mist --unsafe` does this for a whole program.

## An element for each item

Content and enums work as indices, and their type as the length, for an array with an element for each value:

```mist
enum Mode { Idle, Mine, Build }

let mut stock: Array<number, Item> = [0; Item];
stock[@copper] = 5;
stock[@lead] += 2;

let names: Array<str, Mode> = ["idle", "mine", "build"];
print(stock[@copper] + stock[@lead], " ", stock.len, " ", names[Mode::Mine]);
```

```output
7 20 mine
```

It works for `Item`, `Liquid`, `Block`, `UnitType`, `Team` and your own enums without values. If an item may be `null`, test it first: `stock[null]` stops the program, like any wrong index.

## Lists: `Vec`

`Vec<T, CAP>` holds a number of values that changes, up to `CAP`. MLOG has no memory to grow into, so the capacity is fixed.

```mist
let mut queue: Vec<Item, 8> = Vec::new();
queue.push(@copper);
queue.push(@lead);
queue.push(@sand);

let first = queue.remove(0);
print(first, " ", queue.len, " ", queue.contains(@lead), "\n");
for i, item in queue { print(i, ":", item, " "); }
```

```output
@copper 2 1
0:@lead 1:@sand 
```

| | |
|---|---|
| `Vec::new()`, `Vec::from(&array)` | an empty list, or one with a copy of an array's elements |
| `v.push(x)` | add at the end |
| `v.pop()`, `v.last()` | take the last element, or copy it |
| `v.insert(i, x)`, `v.remove(i)` | add or take one at `i`, and move those after it |
| `v.swap_remove(i)` | take one, and put the last in its place: faster, where the order doesn't matter |
| `v.index_of(x)`, `v.contains(x)` | where `x` is first, or -1; whether it is there |
| `v.clear()`, `v.is_empty()`, `v.is_full()`, `v.capacity()` | |
| `v[i]`, `v.len`, `for x in v` | as for an array |

**What stops the program:** `push` or `insert` on a full list, `pop` or `last` on an empty one, and an index that isn't below `v.len`. Test first:

```mist
let mut recent: Vec<number, 3> = Vec::new();
for i in 0..5 {
    if recent.is_full() { recent.remove(0); }
    recent.push(i * 10);
}
for x in recent { print(x, " "); }
```

```output
20 30 40 
```

A new `Vec` needs its type, as `Vec::new()` alone doesn't say what it is for.

## Values by keys: `Map`

`Map<K, V, CAP>` keeps up to `CAP` values, each by a key: a unit, a number, a text, or a struct.

```mist
let mut ammo: Map<str, number, 4> = Map::new();
ammo.set("duo", 12);
ammo.set("hail", 5);
ammo.set("duo", ammo.get_or("duo", 0) + 3);

if let Option::Some(n) = ammo.get("hail") { print("hail: ", n, "\n"); }
ammo.remove("hail");
for i in 0..ammo.len { print(ammo.key_at(i), ": ", ammo.value_at(i)); }
```

```output
hail: 5
duo: 15
```

| | |
|---|---|
| `m.set(k, x)` | give `k` the value `x`; a new key in a full map stops the program |
| `m.get(k)`, `m.get_or(k, other)` | the value of `k`, as an [`Option`](structs-and-enums.md), or `other` if there is none |
| `m.has(k)`, `m.remove(k)` | whether `k` has a value; take it away |
| `m.key_at(i)`, `m.value_at(i)` | the entries, with `i` from 0 up to `m.len` |
| `m.clear()`, `m.is_empty()`, `m.is_full()` | like those of a `Vec` |

A map looks at its keys one after another, so keep it small. For items and your own enums, an [array with an element for each](#an-element-for-each-item) is faster.

## Arrays in functions

Pass arrays and lists by reference, so that they stay usable afterwards. A function can take any length with `<const N>`:

```mist
func largest<const N>(values: &Array<number, N>) -> number {
    let mut best = values[0];
    for v in values { best = max(best, v); }
    best
}
print(largest(&[3, 9, 4]), " ", largest(&[1, 2]));
```

```output
9 2
```

## How big can an array be?

The compiler chooses where each array lives, and you normally don't need to care:

| Array | Without a memory block |
|---|---|
| indices known when compiling, any size that fits | plain variables |
| indices calculated at run time | up to 262 elements each, and about 350 for all of them; one of up to 800 as a last resort, which fills most of the program |
| `bool`s | many more: up to 53 share one variable |
| never changed after it is made | often a constant string, read in one instruction |

Past that, or to save lines, give the compiler a memory cell (64 values) or bank (512 values), linked to the processor:

```sh
mist sorter.mist --memory bank1
```

Without one, too large an array gives the error `no storage fits array`, which lists what was tried, and too many of them `array … doesn't fit the content categories left`. See [Performance and limits](performance.md#memory-blocks).
