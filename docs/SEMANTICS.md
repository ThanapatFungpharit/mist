# Mist — Static Semantics

This document specifies what a program means and what the checker requires of it once it has parsed ([GRAMMAR.md](GRAMMAR.md)): names, types, mutability, initialization, `match`, ownership, borrowing, recursion and the built-in functions. The operations of the game are in [MINDUSTRY.md](MINDUSTRY.md). To learn the language, read the [guide](guide/language-basics.md).

Each rule is a numbered **Decision S*n***, which errors and the code cite. §12 lists them. `mist explain S17` prints one.

---

## 1. Names and scopes

### 1.1 Namespaces

**Decision S1: three namespaces.** Types, functions and values are separate namespaces:

| Namespace | Contains                                                    |
|-----------|-------------------------------------------------------------|
| Types     | Built-in types (§2.1), `struct` and `enum` declarations, other names for types (GRAMMAR.md D42), traits (S43), type parameters (S29) |
| Functions | `func` declarations and built-in functions (§9). Those in an `impl` block are in one of their type (S26) |
| Values    | `const` declarations, `let` bindings, parameters, `for` loop variables |

The grammar decides which namespace a name is looked up in. A callee is a function, or a variable that holds one (S32, S47). A name after `:` or `->` is a type. The part before `::` is a module (S30) or a type: an enum before a variant, any type of the program before one of its functions (S26). Any other name is a value. So a function and a variable may share a name.

Within a file, it is an error to declare two functions, or two types, with the same name. The same applies to two parameters of one function, two fields of one struct, two variants of one enum, and two fields in one struct literal. A declaration may not reuse the name of a built-in type or built-in function.

### 1.2 Scopes and shadowing

Functions and types are visible throughout the file, regardless of declaration order. They may be used before they are declared, and functions may be mutually recursive.

Values are lexically scoped (DOCS §5.1):

- A `let` binding is visible from the statement after it to the end of the enclosing block.
- A parameter is visible throughout its function's body.
- A `for` variable is visible in the loop body.
- A `let` may **shadow** an earlier binding of the same name, in the same or an outer block. The earlier binding still exists. It just can't be named any more.
- The condition of a `repeat … until c` sees the bindings of the body's block (GRAMMAR §6.6).

### 1.3 Top-level bindings

**Decision S2: functions cannot see top-level bindings.** Top-level `let`s are local variables of the program's entry point (GRAMMAR D6). Function bodies can't read or write them, so a function sees only its parameters and its own locals. To give a function access to top-level state, pass it by reference: `step(&mut state)`. The error for the name of one in a function says so.

This keeps every function's inputs and effects visible at the call site, which the borrow rules (§7) depend on.

### 1.4 Constants

**Decision S21: `const` names a value known when the program is compiled.** Every function sees it, unlike a top-level `let` (S2), since it can't change.

```mist
const SPEED = 0.5;
const STEPS = 3 / SPEED;
const FUEL = @coal;
const COSTS = [5, 7, 11];
const SQUARES = squares();

func squares() -> Array<number, 8> {
    let mut a = [0; 8];
    for i in 0..a.len { a[i] = i * i; }
    a
}

func cost(kind: number) -> number { COSTS[kind] }
```

- **What it holds.** A `number`, `bool`, `str`, enum variant or content constant, or an array, a tuple, a struct or an enum with values made of them. `null`, and built-ins that the processor sets, such as `@time` and `@this`, are errors, and so are a `Vec` and a `Map`.
- **How its value is written.** With literals, other constants, every operator but `..`, and the math functions of S18 that are exact: `min`, `max`, `abs`, `sign`, `floor`, `ceil`, `round`, `sqrt`, `div_floor` and `mod_floor`, `number` (S25), and `pack_color` (MINDUSTRY §2.3). It is computed as MLOG would compute it. A result that isn't finite, such as `1 / 0`, is an error, not `null`. One that no MLOG literal gives exactly becomes the nearest that a literal does.
- **Functions of the program** can be called, methods too: the compiler runs them. They can do everything but what needs the game or the processor, such as `print` or `@time`: the error says where that is. One that runs into `stop()`, or an index outside of its array, is an error, and so is one that takes more than 1,000,000 steps or 100 calls inside each other. A default that needs itself, `struct P { a: number = P { }.a }`, never ends either. An array that is copied, as `copy(&a)` is once one of the two changes, takes a step for each 64 elements. A function runs while compiling only for a constant, and may be called by the program as well: both give the same.
- **Generic functions** (S29) can be called where the call writes what their number parameters stand for, or an array in the arguments has that length. The compiler knows no types yet when it runs them, as the length of an array may depend on a constant. So a number that only the type of a value says is an error there, as `S` is for `struct Fixed<const S> { raw: number }`, and so is `T::new()`.
- **Order doesn't matter**: a constant may use one declared after it, itself or through a function. Constants that are defined by each other are an error, reported once.
- **Its type** is that of its value. A type may be written, `const N: number = 4;`, and must match.
- **With parts.** A field, or an element whose index is known, is a value like that of any constant: `COSTS[2]` costs nothing. An array that is indexed with a variable is kept once for the whole program, as an array that the top level makes and never changes, and lent to the functions that use it (STORAGE.md has the ways to keep one, some of which cost nothing to make). Using a constant by value is a copy, never a move: `let mut mine = COSTS;`. A part that moves (S12) is copied with `copy(&T.sizes)`.
- **Where it can be used.** Wherever its value can, at no cost: the program holds the value itself. So it is also an array length (`[0; N]`, `Array<number, N>`), a `match` pattern unless it has parts, and a constant index, which is checked while compiling (§3.6). `&N` borrows it like a temporary value; it can't be assigned or borrowed `&mut`.
- **Its name** is a value's (S1). It can't be that of another constant, a link, a remote processor or a shared variable. A `let` or a parameter may shadow it. In a type, `N` is always the constant.

---

## 2. Types

### 2.1 The types

| Type            | Values                                                                 |
|-----------------|------------------------------------------------------------------------|
| `number`        | 64-bit floats (DOCS §6.3)                                              |
| `bool`          | `true`, `false`                                                        |
| `str`           | String literals                                                        |
| `()`            | The unit value `()`                                                    |
| `Item`, `Liquid`, `UnitType`, `Block`, `Team` | Content constants (§2.3)                 |
| `Unit`, `Building` | Units and buildings in the world, or `null` (S19)                    |
| `StatusEffect`, `Weather`, `Sound` | Constants of world processors (MINDUSTRY.md W10)     |
| `Canvas`           | What a `draw` block draws on; it can't be kept (MINDUSTRY.md W12)    |
| `Marker`           | A marker on the map, which is its number (MINDUSTRY.md W11)          |
| `Array<T, N>`   | `N` elements of `T`                                                    |
| `&T`, `&mut T`  | References. Allowed only as parameter types (§7)                       |
| `S` (a struct)  | One value per field                                                    |
| `E` (an enum)   | One of its variants, with the values it holds (S33)                    |
| `(A, B)`        | A tuple: one value per part (S28)                                      |
| `Vec<T, CAP>`   | Up to `CAP` elements of `T` (S31)                                      |
| `Map<K, V, CAP>` | Up to `CAP` values of `V`, each by a key of `K` (S50)                  |
| `Option<T>`, `Result<T, E>` | A `T` or none, a `T` or an `E` (S35)                       |
| `Range`                 | The numbers from one up to another (S41)                       |
| `func(A) -> B`  | A function. Allowed only as the type of a parameter (S32), a `let` (S47) or a result (S48) |

**Decision S3: Mindustry types.** Kinds of things and the things themselves have types of their own. `UnitType` is a kind of unit, such as `@poly`. `Unit` is a particular unit at run time, such as the unit a `ubind` block binds or a result of `radar`. A block type such as `@router` is a `Block`, while a placed block is a `Building`.

There are no implicit conversions between types. `bool` is not a number, and nothing is truthy.

### 2.2 Type expressions

- A named type must name a built-in type, a struct, an enum or a type parameter (S29).
- `Array<T, N>` takes a type and a whole number `N ≥ 1`, or a constant that is one (S21). An array has at most 100,000 elements, with those of the arrays in it: no processor holds as many. A generic struct or enum takes what its declaration leaves open (S29). Other types take no arguments.
- `&T` and `&mut T` follow §7.1.

### 2.3 Constants

**Decision S4: the constant table.** The names after `@` and their types are in a data file, not in code: `crates/mist/src/semantics/constants.txt`. Its content follows the v8 table read in game (STORAGE.md §8.1). It holds:

- Items, typed `Item`: `@copper`, `@lead`, … the standard item list.
- Liquids, typed `Liquid`: `@water`, `@slag`, `@oil`, `@cryofluid`, ….
- Kinds of units, typed `UnitType`, such as `@poly`, and blocks, typed `Block`, such as `@router`.
- Teams, typed `Team`: `@derelict`, `@sharded`, `@crux`, `@malis`, `@green`, `@blue`.
- Built-in variables: `@time`, `@tick`, `@second`, `@minute`, `@ipt`, `@links`, `@thisx`, `@thisy`, `@mapw`, `@maph`, `@waveNumber`, `@waveTime`, `@blockCount`, `@unitCount`, `@itemCount`, `@liquidCount` (`number`), `@unit` (`Unit`), `@this` (`Building`).

What only world processors use, such as weather and sounds, is there too (MINDUSTRY.md W10). An `@name` that is not in the table is an error. The game's `@pi`, `@e`, `@degToRad` and `@radToDeg` are in the module `math` instead (S51), as `math::PI`, and the error for one gives that name.

---

## 3. Expressions

### 3.1 Operators

| Operators                         | Operands            | Result   |
|-----------------------------------|---------------------|----------|
| `+ - * / % **`                    | `number`, `number`  | `number` |
| `& \| ^ << >>` (infix)            | `number`, `number`  | `number` |
| `-` `~` (prefix)                  | `number`            | `number` |
| `< <= > >=`                       | `number`, `number`  | `bool`   |
| `== !=`                           | `T`, `T` (see below) | `bool`   |
| `and` `or`                        | `bool`, `bool`      | `bool`   |
| `not` `!`                         | `bool`              | `bool`   |
| `..`                              | `number`, `number`  | `Range` (S41) |

The table is for numbers and bools. On other types, an operator calls what the type declares for it (S45).

**Decision S5: equality.** `==` and `!=` require both operands to have the same type, which must be `number`, `bool`, `str`, an enum, a content type, `Team`, `Unit`, `Building`, `StatusEffect`, `Weather` or `Sound`, or a struct, a tuple, an array or an enum with values that is made of these. Two numbers are equal when they differ by less than 0.000001, as MLOG's `equal` compares them. Two units or buildings are equal when they are the same one, as MLOG's `equal` compares objects. `()`, references and a `Vec` can't be compared, nor what holds one.

Values with parts are equal when all their parts are, and enums with values when they are the same variant with equal values. They are compared in the order of declaration, up to the first part that differs. Comparing moves neither side: `a == b` reads both, and the left one is what it was before the right one ran.

`and` and `or` short-circuit: the right operand is evaluated only when needed.

**Decision S45: operators on other types.** Where an operand isn't a number, an operator calls the function that a type declares for it with `operator` (GRAMMAR.md D49):

| Operator | Calls | Gives |
|---|---|---|
| `a + b`, `a - b`, `a * b`, `a / b`, `a % b`, `a ** b` | `operator +` and so on | what the function gives |
| `a < b`, `a <= b`, `a > b`, `a >= b` | `operator compare` | whether that number is below, at most, above or at least 0 |
| `-a` | `operator -` with one parameter | what the function gives |

```mist
struct Vector { x: number, y: number }

impl Vector {
    operator +(&self, other: &Self) -> Self {
        Vector { x: self.x + other.x, y: self.y + other.y }
    }
    operator *(&self, by: number) -> Self { Vector { x: self.x * by, y: self.y * by } }
    overload operator *(by: number, v: &Self) -> Self { v * by }
}

let mut at = Vector { x: 1, y: 2 };
at += 2 * Vector { x: 3, y: 4 };
print(at.x, " ", at.y);
```

- **An operator belongs to the type of one of its values.** With `self`, that is the left one. Without, it is the second parameter, the right one, as in `operator *(by: number, v: &Self)` for `2 * v`. The other value may have any type, which the parameter says.
- **The left type comes first.** `a + b` calls the topmost `+` of `a`'s type, with `self`, that takes `b` (S52). If there is none, it calls the topmost `+` of `b`'s type, without `self`, that takes `a`.
- **Between numbers, an operator is always the game's.** So an `impl number` block declares none, and numbers have every operator that a trait (S43) asks for between them: their `impl` block leaves it out.
- **Operands are borrowed without a `&`** where the function takes a reference, also `&self`. One that takes a value moves it, as a call does (S12). The left one is evaluated first, on either type's operator.
- **`a += b` is `a = a + b`,** and so for the others. The place `a` is worked out once, after `b`. The function must give the type of `a`.
- **`==` and `!=` stay as they are** (S5): they compare all parts, and no function changes that. `and`, `or` and `not` are for bools only, and the bitwise operators for numbers.
- **They are functions of the type** (S26), also in modules, with versions (S52), and in constants (S21). They cost what the call costs (CALLS.md).

### 3.2 Conditions

The conditions of `if`, `while` and `until` must be `bool`.

### 3.3 Blocks and branches

- A block's type is its final expression's type, or `()` if it has none.
- An `if` without `else` has type `()`, and its block must have type `()`.
- An `if` with `else`, and a `match`, have the type shared by all branches. Every branch must have that type.
- Loops have type `()`, but for `loop` (S39).
- A block-like expression used as a statement without `;` must have type `()` (GRAMMAR §2).
- An expression statement with `;` may have any type. Its value is discarded, with a warning if that was all it did (S55).

**Decision S55: statements that do nothing.** A statement such as `n == 2;`, `n + 1;` or `floor(n);` is allowed, but nothing uses its value, so there is a warning. That of a comparison says to write `=`, and that of `n + 1;` to write `+=`:

- It is about a statement that is a name, a literal, a field, an element, an operator, a struct literal, a tuple or an array, whatever is calculated for it, and a call of something built in that only gives a value, such as `floor(n)` or `b.sensor(@health)`.
- A call of a function of the program or of a library has none, also if its result isn't used, as it may do something. So `f();` need not be `let _ = f();`. `ready and start();` has none either, as `start()` may do something.
- An `if`, a `match`, a loop or a block has none itself, but the statements in it may.
- There is one for a statement at most, also in a generic function (S29), and none for one with an error in it (S15).

**Diverging code.** `return`, `break` and `continue` never finish normally. Neither does one of them that stands for a value (GRAMMAR.md D45), nor what is given that value: `let x = return 1;` diverges. A block diverges if one of its statements diverges. An `if` with `else`, or a `match`, diverges if all its branches diverge. A diverging block or branch fits any expected type, so `if c { return 0; } else { 1 }` has type `number`. Statements after a diverging statement are unreachable, and that is an error.

**Decision S39: values of loops.** A `loop` (GRAMMAR.md D39) has the type that all its `break`s give, which must be the same, as for the branches of a `match`: `()` for a `break` without a value. If none is about it, it never ends, so it diverges, and a function may end with one. A `break` with a value out of a `while`, a `repeat` or a `for` is an error, as those also end by themselves, with no value.

**Decision S23: ranges and steps.** `for i in a..b step k` starts at `a` and adds `k` after each run of the body. Both ends are evaluated once, before the loop. They are numbers, whole or not.

- With `k > 0`, or without `step`, which means `step 1`, the loop runs while `i < b`, or `i <= b` for `a..=b`. With `k < 0`, it runs while `i > b`, or `i >= b`: `10..0 step -1` goes from 10 to 1.
- `k` must be known when the program is compiled (S21) and not 0. Its sign decides the comparison, which a step from a variable would have to do on every run of the body.
- A loop whose ends are known and that counts the wrong way, such as `for i in 3..0`, is an error, as it would never run. `3..3` is empty and allowed, and so is any range in a generic function whose ends depend on the instance (S29).
- A step such as `0.1` adds up its rounding, as `x += 0.1` does.

### 3.4 Where things may appear

**Decision S6: context rules.**
- `break` and `continue` only inside a loop body, and not across a function boundary. With a label (GRAMMAR.md D22), it must be that of a loop around it. Loops inside each other can't share a label.
- `return` only inside a function. At the top level it is an error.
- A call's callee must be a function's name (DOCS §2.1), or a method's after what it is called on (S26). Calling anything else is an error.
- `&e` and `&mut e` only as direct call arguments (§7.1).

### 3.5 Calls

A call must pass exactly one argument per parameter, but for those with a default (S27), and each argument's type must match the parameter's type. Arguments are evaluated left to right.

**Decision S29: generics.** A generic function or struct stands for one function or struct for each list of types and numbers it is used with, its *instances* (GRAMMAR.md D27):

```mist
struct Pair<A, B> { a: A, b: B }

impl Pair<A, B> {
    func new(a: A, b: B) -> Pair<A, B> { Pair { a, b } }
    func swap(self) -> Pair<B, A> { Pair { a: self.b, b: self.a } }
}

func sum<const N>(xs: &Array<number, N>) -> number {
    let mut total = 0;
    for x in xs { total += x; }
    total
}

let xs = [1, 2, 3];
print(sum(&xs), Pair::new(1, "one").swap().a);
```

- **What a parameter stands for** is what the call writes, `sum::<3>(&xs)`; or else what the arguments say, from the first to the last; or else the type that the result is needed as, as in `let p: Pair<number, str> = make();`. The first that says it counts, and the rest must agree. A literal of a generic struct takes it from the type it is needed as, or else from its fields. If nothing says it, that is an error. `null` says nothing.
- **A type must be written whole** where one is declared: `Pair<number, str>`, not `Pair`.
- **An instance is an ordinary function or struct,** named `sum<3>` or `Pair<number, str>`. Two structs are the same type if they are instances of the same declaration for the same arguments. A function is checked for each instance, also where bounds say what `T` must have (S43): a body that adds two `T` is an error for the instances where that is wrong. The error is reported once, for the first of them, and names it. A generic function that nothing calls has no instances, so of it only the syntax is checked.
- **What is only for other instances is no error.** `for i in 1..N - 1` runs zero times for an array of one element, though its ends then count the wrong way (S23). In `if N > 1 { a[1] }`, or with `a.len > 1`, the index isn't checked for the instances where the condition is known to be false, and likewise in the `else` where it is true.
- **A number parameter is a constant** (S21): it can be a length or a pattern.
- **`T::new()`** calls the function of the type that `T` stands for, if it has one.
- A function may call itself for other types, but not for ever larger ones: a program has at most 1,000 instances.
- An `impl` block of a generic struct is about all of its instances. Each has its own functions.

Each instance costs instructions like a function that is written out. Those that aren't inlined are listed by name in the report on calls.

### 3.6 Fields, indexing and structs

- `e.f` requires `e` to be a struct with a field `f`.
- `e[i]` requires `e` to be an `Array<T, N>`, or a `Vec<T, N>` (S31), and `i` a `number`, content or a variant (S49). The result has type `T`. An index whose value is known when the program is compiled (S21), such as `3` or `LAST - 1`, must be a whole number in `0..N`; otherwise it is an error, unless the access is only for other instances of a generic function (S29). A run-time index is not checked statically.
- **Decision S7: access through references.** If `e` is a reference parameter of type `&S` or `&mut S`, then `e.f` and `e[i]` look through it automatically, so `p.x` works without writing `(*p).x`. Writing through it needs `&mut` (§5).
- A struct literal `S { … }` must give every field exactly once, but for those of S37.
- `E::V` requires `E` to be an enum with a variant `V`, and `E::V(…)` one that holds values (S33).

**Decision S37: fields left out.** A literal may leave out two kinds of fields (GRAMMAR.md D37):

- **One with a default**, `size: number = 8` in the declaration. The value is one that a parameter may have (S27): a constant (S21), or `null`. Each literal gets a value of its own. In a generic struct it is checked for each instance (S29).
- **Any, before `..p`**, which gives the others from `p`, a value of the same type. The defaults don't count then. `p` is evaluated after the fields that are given. It is moved if a field that it gives is of a type that moves (S12), and only read otherwise, so `P { x: 1, ..p }` leaves `p` usable when the rest of it are numbers.

**Decision S28: tuples.** `(number, bool)` is a struct without a declaration, whose fields are called `0` and `1`. Two tuple types are the same if their parts are. So a tuple moves (S12), is borrowed part by part (§7.2), is compared part by part (S5), and can't be printed, and `let (a, b) = t;` moves all of `t` into its parts, those named `_` too. The type of a `null` in a tuple comes from where the tuple goes: a declared type, a parameter or a result.

```mist
func divided(a: number, b: number) -> (number, number) {
    (div_floor(a, b), a % b)
}
let (quotient, rest) = divided(17, 5);
```

### 3.7 Arrays

**Decision S8: arrays are initialized whole, with an explicit value.** Every element must be initialized before the array is used, and the source says how (GRAMMAR D15):

- `[a, b, c]` has type `Array<T, 3>`. All elements must have the same type `T`.
- `[e; N]` has type `Array<T, N>`, where `T` is the type of `e`. One value is made and copied into every element, a struct or an array too: `[[0; 3]; 3]`.

**Decision S22: `a.len` is the number of elements of an array**, a `number`. It works through a reference too, as `e.f` does. It can't be assigned, and nothing of the array is read for it. Where `a` is a variable, a field or an element, and nothing in it has to run, `a.len` is known when the program is compiled (S21): it can be an array length, as in `[0; a.len]`, and `a[a.len]` is out of range. A `const` can use that of another constant.

An array is an ordinary binding for initialization purposes (§6). `let a: Array<T, N>;` declares it without a value, and it must then be assigned a whole array, such as `a = [0; N];`, before any element is read or written.

Arrays are never implicitly zero-filled. The initialization cost is visible in the source: `[e; N]` costs `N` writes, which code generation can emit as unrolled `set`s or as a loop. The optimizer removes the initial writes it can prove are overwritten before they are read, or never read (OPTIMIZE.md O5).

`for x in a` iterates over the elements in order, and `for i, x in a` gives the index of each as well. `x` is a copy of the element if its type is a copy type (§8). Otherwise `x` is a reference to it, a `&T`, which is read in place like a reference parameter: `x.f`, `x[i]`, `x.len`, `f(x)`, or another `for` over it.

**Decision S17: an iterated array can't change during the loop.** `for x in a` reads `a`'s elements in place, one per iteration. It doesn't copy the array at loop entry, which would cost `N` copies.

- A copy keeps its value for the whole iteration. A reference has nothing to notice, as the element can't change.
- The body may read `a` freely.
- The body may not change `a`. Assigning to `a`, to any of its elements, or to any place that overlaps it (§7.2) is an error. So is passing an overlapping place as `&mut`, directly or by passing on a `&mut` parameter. A call can change the array only through a `&mut` argument, because functions can't see the caller's variables (S2), so this covers mutation inside called functions too.
- Places that don't overlap the iterated array may change. Inside `for x in s.items`, `s.count += 1` is allowed, and so is writing `g[1][0]` inside `for x in g[0]`.
- The array can't be moved and reassigned during the loop either, because reassigning it is an assignment. While `x` is a reference, it can't be moved at all.

The rule applies when the iterable is a place: a variable, a field, an index or a reference parameter. A temporary array, such as `for x in [1, 2, 3]`, has nothing else that could change it. That includes a block's value: `for x in { v }` walks a copy of `v`.

**Decision S49: content and enums as indices.** An index may be a value of `Item`, `Liquid`, `Block`, `UnitType` or `Team`, which stands for its id (MINDUSTRY.md §2.3), or of an enum of the program whose variants hold no values, which stands for its number (S25). That goes for arrays and for `Vec`. And where an array length is written, the name of such a type is how many values it has, so that an array has an element for each:

```mist
enum Mode { Idle, Mine, Build }

let mut stock: Array<number, Item> = [0; Item];
stock[@copper] = 5;
let names: Array<str, Mode> = ["idle", "mine", "build"];
let mode = if stock[@copper] > 3 { Mode::Mine } else { Mode::Idle };
print(names[mode], stock.len);
```

- **It is only another way to write a number.** `Array<number, Item>` is `Array<number, 20>`, and takes numbers and any other content as indices too.
- **How many.** For content, the length of its table (STORAGE.md §5.3); for `Team`, 256. For an enum, its highest number and one more, so a variant with a number of its own may leave elements that none stands for. An enum with a number below 0 is an error there. A program's own constant or type parameter of the same name counts first.
- **A constant index** is known when the program is compiled, and must be in range (§3.6). Content without an id, such as `@air`, is an error.
- **At run time** a `null` content stops the program, as an index out of range does, but in `unsafe`. A block that `lookup` doesn't know has the id 0 there (MINDUSTRY.md §5.3).

---

## 4. Functions

- A function's parameters have the types written.
- With `-> T`, the body must have type `T` or diverge, and every `return e` must have type `T`. Falling off the end without a value is an error, so a function that ends in `if c { return 1; }` with no `else` fails.
- Without `-> T`, the return type is `()`, and `return;` is allowed.
- `return;` without a value is allowed only when the return type is `()`.

**Decision S27: defaults.** A parameter may have a default, `func aim(x: number, y: number, fire: bool = true)`, which a call that leaves it out passes: `aim(1, 2)`. It is a constant of the parameter's type (S21) or `null` (S19), so it doesn't matter where or when it is evaluated. It can't use other parameters. A reference parameter can't have one. The parameters after one with a default need one too. A call leaves out the last ones, or any of them if it names what comes after (S40). A default costs what writing the value does.

**Decision S41: ranges as values.** `a..b` outside of a `for` header is a `Range`, a struct of the library with the numbers `start` and `end`:

```mist
let open = 8..17;
let hour = 9;
if open.contains(hour) { print("open until ", open.end); }
for h in open { print(" ", h); }
```

`contains(x)` is whether `x` is at least `start` and below `end`, and `is_empty()` whether nothing is. A loop over a range reads its ends once, before it starts, and takes a `step` (S23). Written in the header, `for i in a..b`, it needs no `Range`, and runs as fast either way. `a..=b` is no value, as a `Range` never includes its end. A program can declare a `Range` of its own, and then has no ranges as values.

**Decision S46: `for` over other types.** `for x in e` goes over a value of any type with a method `next` (S26) that gives an `Option` (S35):

```mist
struct Halves { from: number }

impl Halves {
    func next(&mut self) -> Option<number> {
        if self.from < 1 { return None; }
        self.from /= 2;
        Some(self.from)
    }
}

for x in (Halves { from: 8 }) { print(x, " "); }
```

- **The loop calls `next` before each run,** and gives the value to the variable, until it gets `None`. `break`, `continue` and `return` work as in any loop.
- **The loop takes `e`,** as a `let mut` of its own would (S12), so a reference isn't enough. To go on with the rest afterwards, write `while let Some(x) = e.next() { … }`, which borrows `e` each time.
- **The variable holds the value,** which a run may move, and not a reference as with an array of structs (S17).
- There is no index, and no `step` (S23). Arrays, a `Vec` and ranges are gone over as before, and so is what the game counts, such as `links()` (MINDUSTRY.md W14).
- It costs what the calls cost (CALLS.md). Where `next` is copied into the loop, the `Option` costs nothing: the loop runs as one written by hand (OPTIMIZE.md O13).

**Decision S42: parts of arrays.** `a[1..4]` is a new array with copies of the elements 1, 2 and 3 of `a`. Its type is `Array<T, 3>`, so both ends must be known when the program is compiled: numbers, constants or the numbers of a generic function. They are whole and within the array, and there is at least one element between them. `a` isn't moved, even if its elements move (S12): each is copied as `copy` does. A `Vec` has no parts, as how many elements it has isn't known.

**Decision S40: named arguments.** `aim(1, 2, fire: true)` gives the parameter `fire` its value by name (GRAMMAR.md D40). The arguments without a name go to the first parameters, in order. Each parameter gets one value at most, and those without a default need one. The arguments are evaluated in the order they are written in, so a name never changes when something runs, only where it goes, and it costs nothing. The functions and methods that the program declares have names to use. Built-in functions, variants and functions given as arguments (S32) don't: theirs are given in order. So the name of a parameter is part of what a function promises its callers.

**Decision S26: methods.** The functions in `impl P { … }` belong to the type `P` (GRAMMAR.md D24): a struct or an enum of the program, or a built-in type (S44).

- A function with `self` is a method, called on a value: `p.f(a)` means `P::f(p, a)`, which may be written too, with the `&` or `&mut` that `self` has. `self` has the type `P`, `&P` or `&mut P`, and is a parameter like any other: it can't be assigned (S9), a `&self` can't be written through, and the call follows the rules of §7 and §8.
- The method borrows what it is called on as it needs, without a `&`. For `&mut self` that must be a place that can be written: `p.f()` is an error if `p` isn't declared `mut`, and so is `make().f()`, whose change would be lost. For `&self` it may be a temporary value (S11). For `self` it is moved, unless it is an enum, which is copied (S12), so it can't be a field, an element or a reference parameter of a struct type; `copy(p).f()` copies it (S24).
- A reference parameter is passed on: in a method, `self.g()` calls another one on the same value.
- What it is called on is evaluated before the arguments, as the first of them (§3.5).
- A function without `self` is called on the type: `P::new(1)`. That is the use of `P::`, so `p.new(1)` is an error.
- Names are per type: two types may each have a `length`, a method may have the name of a field or of a function outside the block, and those in several blocks of one type must differ, unless they are versions of one function (S52). A function of an enum can't have the name of a variant.

A method costs what a function with the same parameters does, and is inlined under the same rules (CALLS.md).

**Decision S43: traits.** A trait is a list of functions that a type may have (GRAMMAR.md D44). `impl Shape for Square { … }` says that `Square` has the trait `Shape`, and holds its functions:

- **The functions are the type's own** (S26), called in the same ways: `s.area()`, `Square::area(&s)`. So a type can't have two of one name, also from two traits. Where the library has one already, such as `count` of a `Vec` (S56), the error says to give the trait's another name. Every file has them, whatever it imports. An `impl Square` block may add versions (S52).
- **The block has each function that the trait asks for,** with the same parameters, names included, and the same result, where `Self` stands for the type. It has no others, and no constants: those go in an `impl Square` block. A type has a trait once.
- **A function with a body** in the trait is one for each type whose block doesn't write it. Like a generic function (S29), it is checked for each type that it is used with, and only then.
- **A bound,** `<T: Shape + Named>`, on a function, a struct or an enum is checked where it is used: a type that lacks one of the traits is an error there, not in the body. The body may still use what no bound names, as it is checked for each instance. An `impl` block of a generic type is for all its instances, and repeats no bounds.
- **In a constant** (S21), a trait's function with a body can be called, unless it names `Self`.
- **A trait isn't a type:** no variable can hold "any `Shape`". Which function a call means is known when the program is compiled, so a trait costs nothing at run time.

**Decision S44: functions of built-in types.** An `impl` block may be for a type that Mist has: `number`, `bool`, `str`, content such as `Item`, `Unit`, `Building`, `Canvas`, `Marker`, the enums and structs of the game, the library's `Vec`, `Option`, `Result` and `Range`, and arrays, as `impl Array<T, N>`:

```mist
impl number {
    func half(self) -> number { self / 2 }
}

impl Array<T, N> {
    func first(&self) -> T { self[0] }
}

print(5.half(), [7, 8].first());
```

- **They are called as any others** (S26): `x.half()`, `number::half(x)`, `Array::<number, 4>::first(&a)`. A trait can be for a built-in type too (S43).
- **What the type has already** needs `overload` (S52): a function that the game gives it, such as `sensor` of a `Building` or `new` of a `Marker` (MINDUSTRY.md §2), or one that the library declares, such as `clamp` of a `number` (S56). Numbers have no other operators than the game's (S45).
- **They are for the file** that declares them and those that import it (S52).
- `null` is no value of its own type, and tuples and references have no `impl` blocks.

**Decision S52: versions of a function.** Any file can add functions to any type, also to one of a module or of the game, and versions of those that the type has. So the language stays small, and a library adds what it needs:

```mist
struct Place { x: number, y: number }

impl Unit {
    func hold(self) { self.move(self.sensor(@x), self.sensor(@y)); }
    overload func move(self, to: &Place) { self.move(to.x, to.y); }
}

ubind @poly as u {
    u.move(&Place { x: 10, y: 20 });
    u.move(30, 40);
    u.hold();
}
```

- **They stack.** At the bottom is what the type has everywhere: what the game or the library gives it, what the file that declares it says, and what its traits give it (S43). On top goes what each imported module adds, in the order of the `import`s, and then what the file itself adds, in the order it is written.
- **A file sees what it imports itself,** not what its modules import. Without `import std/vector;`, `u.move(&home)` is an error, and a function that only a module has is one that names the `import` to write. The type's constants (GRAMMAR.md D36) are the whole program's.
- **A call takes the topmost version that takes its arguments**: as many as there are parameters, but for defaults (S27), with their names (S40) and types. So one with the same parameters replaces what is below it, in the files that see it. If none fits, the error says which there are. An argument such as `None`, whose type is open, goes to the topmost version whose parameter gives it one. One with a mistake of its own is the only error, as it leaves open which version is meant.
- **`overload` needs something below it,** and what has something below it needs `overload` (GRAMMAR.md D48). So a new function of the game or of a library can't change unnoticed what a program calls.
- **Under its own name, a version sees what is below it.** `self.move(to.x, to.y)` above is the game's, also if a version on top takes two numbers. So a version can't call itself.
- **A version is a function of its own**: it may be generic or without `self`, and costs what any other does. Which one a call means is known when the program is compiled.
- Only a type's functions have versions: two functions outside of `impl` blocks can't have one name (S1).

### 4.1 Recursion

Functions may call themselves, also through others. The checker builds the call graph and finds its cycles. How the functions in one are called is up to CALLS.md.

---

## 5. Mutability

**Decision S9: what may be assigned.** An assignment `place = e`, or a compound assignment, is allowed only when the place is mutable:

| Place          | Mutable when                                                           |
|----------------|------------------------------------------------------------------------|
| `x`            | `x` is a `let mut` binding, or a `let` declared without a value (§6)   |
| `p.f`, `p[i]`  | `p` is a mutable place, or `p` is a `&mut` parameter (S7)              |
| `*p`           | `p` is a `&mut` parameter                                              |

**Decision S38: several places.** `(a, v[i], _) = e;` (GRAMMAR.md D38) needs `e` to be a tuple with as many parts, each of the type of its place. `e` is evaluated first, as a whole, so `(a, b) = (b, a)` swaps the two, arrays and structs too. Then the parts are stored from left to right, and each place is found only when its turn comes: `(i, v[i]) = (1, 9)` writes `v[1]`.

Parameters are immutable bindings: a parameter can't be reassigned, though a `&mut` parameter can be written through. `for` variables are immutable. `&mut x` requires `x` to be a mutable place.

---

## 6. Initialization

**Decision S10: definite assignment, as in Rust.**
- A value given to a binding with a type, `let x: T = value;`, must be a `T`.
- A binding declared without a value (`let x: T;`) must be assigned on every path before it is read.
- An immutable binding declared without a value may be assigned exactly once on each path. Assigning it inside a loop is an error, because the loop could assign it twice.
- `if`/`else` and `match` assign a binding if every branch assigns it.
- `while` and `for` bodies may run zero times, so an assignment inside them doesn't count afterwards. A `repeat` body always runs once, so its assignments do count.
- The condition of a `repeat … until c` runs after the body or after a `continue` in it. So a variable of the body can be read in `c` only if no `continue` comes before its `let` or its assignment.
- A `loop` ends at a `break` only, so what is assigned before each of them is assigned after it (S39).
- Arrays follow the same rule (S8): writing one element `a[i] = …` requires `a` to be initialized already, and doesn't initialize it.

---

## 7. References and borrowing

DOCS §7.3 passes reference parameters by **copy-in/copy-out**. A `&mut` argument is copied into the callee's frame and copied back after the call. That is only equivalent to passing a real reference if nothing else can observe the referenced value during the call. The rules below are designed to guarantee exactly that.

### 7.1 Where references may appear

**Decision S11: references live only for one call.**
- `&e` and `&mut e` may appear **only as call arguments**.
- `&e` takes a place (a variable, field, index, or a dereferenced reference parameter) or a **temporary value**: any other expression, as in `length(&sub(&a, &b))`, `f(&1)` or `f(&Vec2 { x: 0, y: 0 })`. The value is computed where the argument appears, lives for the call, and overlaps no place (§7.2). `&null` fits `&Unit` and the like (S19).
- `&mut e` takes only a place. What a function writes to a temporary value would be lost, so `f(&mut 1)` is an error.
- Reference types may appear **only as parameter types**. They can't be the type of a `let`, a return type, a struct field or an array element, and they can't be nested (`&&T`).
- A reference parameter may be passed on to another call: `g(p)`, `g(&*p)` and `g(&mut *p)` all re-borrow it for that call. A `&mut T` parameter can be passed where `&T` is expected.

**Lifting this restriction would break the calling convention in DOCS §7.3, not just make the checker harder.** A reference stored in a variable or struct, or returned, could outlive the call. Copy-in/copy-out would then no longer behave like a reference, and Mist would need real pointers, which MLOG doesn't have.

### 7.2 Borrow checking

Because a reference only lives for one call, borrow checking is local to each call:

- The places borrowed `&mut` in one call must not **overlap** any other place borrowed in that call, whether `&` or `&mut`.
- Two places overlap if one is a prefix of the other. `x` overlaps `x.f` and `x[i]`. `x.f` and `x.g` don't overlap. `a[i]` and `a[j]` overlap unless both indices are known when the program is compiled (S21) and differ.
- Shared borrows may overlap each other: `f(&x, &x)` is fine.
- Passing a borrowed place **by value** in the same call is allowed: `f(&mut x, x)` copies `x` before the call, and then nothing reads it during the call.
- Another argument of the same call may write a borrowed place, as in `f(&mut x, g(&mut x))` or `f(&x, { x = 5; 0 })`. Borrows are copied in only after every argument has been evaluated (DOCS §7.3), so the callee sees that write as it would through a real reference.

Errors: `f(&mut a, &a)`, `f(&mut a, &mut a)`, `f(&mut p.x, &mut p)`, `f(&mut v[0], &v)`.

---

## 8. Ownership and moves

**Decision S12: copy types and move types.**
- **Copy types** are `number`, `bool`, `str`, `()`, enums without values, content types, `Team`, `Unit`, `Building`, `Marker`, `StatusEffect`, `Weather` and `Sound`. Using one copies it. A `Canvas` can only be passed on (MINDUSTRY.md W12).
- **Move types** are structs, with tuples (S28) and `Vec` (S31) among them, enums whose variants hold values (S33), and arrays. Using one by value moves it: passing it as an argument, assigning it, returning it, or using it as a field value in a struct literal. Afterwards the source binding can't be used until it is assigned again (DOCS §4.1).

Rules:

- **Use after move** is an error. A binding that is moved on some path, and not reassigned on every path afterwards, counts as moved.
- **Moves in loops.** Moving a binding declared outside a loop, inside the loop's body or condition, is an error unless the loop assigns it a new value before the next iteration.
- **No partial moves.** A field or element with a move type can't be moved out: `let q = p.pos;` is an error when `pos` is a struct. Reading copy-type fields and elements is always allowed.
- **No moves out of references.** `*p`, or a field of `p`, can't be moved out when it has a move type and `p` is a reference parameter.
- **To keep a value** that would move, pass a copy: `f(copy(&p))` (S24).
- **Borrowing doesn't move**, and a moved binding can't be borrowed. A temporary value takes what it is made of, so `f(&{ p })` moves `p` into the block's value, unlike `f(&p)`.

---

## 9. Built-in functions

**Decision S13: the general built-ins.** The functions and methods for the game are in MINDUSTRY.md §2.

| Function                  | Parameters                                   | Returns  |
|---------------------------|----------------------------------------------|----------|
| `print(value, …)`         | One or more, each of any copy type except `()` | `()`     |
| `copy(&x)`                | A reference to a value of any type (S24)      | That type |
| `number(x)`               | An enum or a `bool` (S25)                    | `number` |
| `div_floor(a, b)`         | `number`, `number`                           | `number` |

`print` adds its values to the text buffer in order, with nothing between them: `print(name, ": ", count)`. As with any call, every argument is evaluated before the first is printed.

**Decision S53: `show` says how a type is printed.** A value of a type with a method `func show(&self)` is printed by calling it:

```mist
struct Place { x: number, y: number }

impl Place {
    func show(&self) { print(f"({self.x}, {self.y})"); }
}

let home = Place { x: 10, y: 20 };
print(f"home: {home}");
```

- It goes for whatever takes a text: `print`, f-strings (S36), `d.print`, `show_message` and the like (MINDUSTRY.md W13). It prints in its place among the others, once they all have their values, and shows the value as it was in its turn: `print(p, p.grow(), p)` may print two texts for `p`.
- **It borrows the value,** which stays where it is, and a reference to one can be printed too. `show` takes `&self`, or `self` if the type is copied, and gives nothing.
- **A type that `print` takes anyway** may have one, such as an enum, `Item` or `Team`. In that `show`, `print(*self)` is what the game prints. Numbers, bools and texts are always printed by the game.
- A struct, or an enum with values, has no text of its own: without a `show`, printing it is an error that says so.
- It is a method like any other: it can be called, be in a trait, and come from a module (S52).

**Decision S36: f-strings are only printed.** `print(f"{n} items")` is `print(n, " items")` (GRAMMAR.md D35): each part has a type that `print` takes, and all are evaluated before the first is printed. An f-string can stand between other arguments, and in the part of another. It can also be the text of what shows one, such as `d.print` (MINDUSTRY.md W13). Anywhere else it is an error, as the processor has no operation that puts a text together, so there is no `str` that it could be.

**Decision S24: `copy(&x)` copies.** It takes a reference to anything and returns what it refers to, so a struct or an array can be kept where using it by value would move it (S12): `store(copy(&p))`. The copy has storage of its own. A parameter that is a reference is passed as it is, `copy(p)`. Copying is written out because it costs an instruction for each number in the value. Only `print`, `copy` and `number` take more than one type.

**Decision S25: `number(e)` gives the number of a variant or a `bool`.** Each variant of an enum is a number in MLOG (IR.md I2), which nothing shows unless the program asks for it: `print(e)` prints it, and `number(e)` gives it, to put in an exposed variable, for example, whose type can't be an enum (MINDUSTRY.md W6).
- The first variant is 0 and each other one is 1 more than the one before it, unless the declaration says otherwise (GRAMMAR.md D23): in `enum E { A, B = 5, C }`, `C` is 6. A number is whole, between -2^53 and 2^53, and stands for one variant only.
- `number(true)` is 1 and `number(false)` is 0.
- It costs nothing by itself: the number is there already. On a constant it is a constant, which a `const` can hold.
- The built-in enums, such as `BlockGroup`, name words of an instruction and have no numbers.
- There is no way back, from a number to a variant: a `match` on the number gives one, and says what to do with the others.

**Decision S18: math functions.** Each is one MLOG `op`, of the same name except `hypot` (`len`, which reads as an array's length), S13's `div_floor` (`idiv`), `mod_floor` (`emod`), `angle_diff` (`angleDiff`) and `log_base` (`logn`), and takes and returns `number`s:

| Function | MLOG |
|----------|------|
| `min(a, b)`, `max(a, b)` | `op min r a b`, `op max r a b` |
| `angle(x, y)` | `op angle r x y`: the direction of (x, y), in degrees from 0 to 360 |
| `hypot(x, y)` | `op len r x y`: the length of the vector (x, y) |
| `div_floor(a, b)` | `op idiv r a b`: the quotient rounded down, so `div_floor(-7, 2)` is -4 |
| `mod_floor(a, b)` | `op emod r a b`: what is left of `div_floor(a, b)`, so `mod_floor(-1, 4)` is 3, where `-1 % 4` is -1 |
| `angle_diff(a, b)` | `op angleDiff r a b`: the angle between two directions, in degrees from 0 to 180 |
| `noise(x, y)` | `op noise r x y`: simplex noise, from -1 to 1, the same each time for the same point |
| `round(x)` | `op round r x`: the nearest integer, halves rounded up: `round(2.5)` is 3 and `round(-2.5)` is -2 |
| `sign(x)` | `op sign r x`: 1, 0 or -1 |
| `abs(x)`, `floor(x)`, `ceil(x)`, `sqrt(x)` | `op abs r x` and so on |
| `sin(x)`, `cos(x)`, `tan(x)` | angles in degrees, as in MLOG |
| `asin(x)`, `acos(x)`, `atan(x)` | results in degrees |
| `log(x)`, `log10(x)`, `log_base(x, b)` | natural and base-10 logarithms, and to the base `b` (`op logn r x b`) |
| `rand(x)` | `op rand r x`: a random number from 0 up to, not including, `x`, with a fraction (`floor(rand(6))` is a whole number from 0 to 5); a new one each call, so it is never merged, moved or folded |

A result outside the reals, such as `sqrt(-1)`, is `null`. Constant folding computes only `min`, `max`, `abs`, `sign`, `floor`, `ceil`, `round`, `sqrt`, `div_floor` and `mod_floor`, which are exact in Java's doubles. The game computes `angle` and `hypot` in floats, and the rest is left to run time too.

---

## 10. `match`

**Decision S14: `match` checking.**
- The scrutinee may be a `number`, `bool`, `str`, enum, content type, struct or tuple.
- Every pattern must have the scrutinee's type. A variant pattern must name a variant of the scrutinee's enum.
- **A condition** (`if`) must be a `bool`. An arm that has one may not be taken when its patterns match, so it doesn't count for the next two rules.
- **Exhaustiveness.** An enum needs every variant, or `_`. A `bool` needs `true` and `false`, or `_`. Numbers need ranges that leave none out, such as `..0`, `0` and `0..`, or `_`: every number counts, not only the whole ones, so `..0` and `1..` leave out 0.5. Every other type needs `_`.
- **Of a struct, a tuple or an enum with values**, every combination of parts counts. The error shows up to three that are left out, such as `Shape::Rect(_, false)`.
- **Unreachable patterns are errors:** any after `_` or a name, and one that matches only what earlier ones do, such as `3` after `1..5`.
- **Flow** (S10, S12). The condition of an arm runs before any later arm, and may not run: a variable that it moves can't be used in them, and one that it assigns isn't assigned there.

**Decision S34: names in patterns** (GRAMMAR.md D33).
- A name is a variable of its arm, of the block of its `if let` or `while let`, or of the statements after its `let`. It has the type of what it matches, and holds a value of its own: assigning to the variable that was matched doesn't change it.
- **Moves.** A pattern that names a part of a move type (S12) takes the whole value, in whichever arm it is: the variable that was matched can't be used afterwards. One that names only copy types, or nothing, leaves it. `match copy(&s) { … }` keeps `s`.
- **Through a reference**, `match self { … }` looks at what `self` refers to, if that is a struct or an enum with values. Naming a part of a move type there is an error, as it would move out of the reference.
- **A `let` must match every value**, or have an `else`, which can't go on after itself. In an `else`, and for a pattern in `if let` and `while let`, one that matches every value is an error: there is nothing to test.
- An `if let` has a value under the same rules as an `if` (§3.3), and the body of a `while let` has type `()`.

---

## 11. Diagnostics and implementation notes

**Decision S15: report every error.** After a syntax error, what is wrong is taken out of the text and the rest is read again (LSP.md L11), so the others are reported too: one for a line at most, as a second mostly comes of the first. They end where the meaning of the rest is a guess, as after a brace or a bracket that is missing or one too many. A program with a syntax error isn't checked further. The checker reports all errors it finds, sorted by position, each with a span and a message. An expression whose type can't be determined gets an internal error type. That type is compatible with everything, so one mistake doesn't cascade into many. A `match` with a wrong pattern isn't also said to miss a value. For the same reason, a value passed where a reference is due, `f(p)` for `f(&p)`, doesn't count as moved (S12). Warnings are few, and never keep a program from compiling: a statement that does nothing (S55), a `//` that was hardly meant as a comment (GRAMMAR.md D9), and what code generation finds (MINDUSTRY.md §6).
- The command line prints each error as rustc does: `error: message`, then ` --> file:line:column`, then the source line with the span underlined by carets (to the end of its first line), by the width that a terminal gives each character, and closes with `error: aborting due to N previous errors`. It colors them when standard error is a terminal and `NO_COLOR` is unset (`--color` overrides). Errors with no span, such as a program too large for a processor, print the header line alone (`source::Renderer`).
- Each error names the rule it is about: a decision, such as `S17`, or a section, such as `SEMANTICS.md §3.5` (`source::Rule`). `mist --docs` shows it under the error, and `mist explain S17` prints what the docs say about it, as they were when the compiler was built (`docs`):

```text
error: cannot assign to 'a' or its elements while a 'for' loop iterates over it
 --> main.mist:2:14
  |
2 | for x in a { a = [2]; }
  |              ^
  = docs: SEMANTICS.md S17: an iterated array can't change during the loop
```

**Decision S19: `null` for units, buildings and content.** A unit or building reference can be absent at run time: a unit that died, `@unit` before any bind, a `radar` miss. So can content: the `@firstItem` of an empty container, the block at a place out of reach. So `Unit`, `Building`, `Item`, `Liquid`, `UnitType`, `Block`, `Team`, `StatusEffect`, `Weather` and `Sound` can be written as `null`, and no other type can. (A `number` may still turn out `null` at run time, as `1 / 0` does; it counts as 0.)
- `null` is a literal. It fits those types only: `let a: Unit = null;`, `a = null;`, passing it as an argument. `let x = null;` is an error because it names no type.
- `==` and `!=` accept `null` against a value of those types, a narrow exception to S5. `null == null` is an error.
- `let mut a: Unit;` with no value starts as `null`, and so counts as assigned for S10. An immutable `let a: Unit;` still needs exactly one assignment, and every other type still needs a value before use.
- The `set a null` costs an instruction only when the optimizer can't prove the variable is assigned before it is read.

**Decision S20: in an `unsafe` block, an index is promised to be in range.** Outside one, an index the compiler can't prove in range is tested before the access, and the program stops when it fails (IR.md §4.2). `unsafe { … }` leaves the tests out for the accesses written in the block:

```mist
let mut total = 0;
for i in 0..n { total += unsafe { prices[order[i]] }; }
```

- It covers every index in the text of the block: reads, writes, references, whole sub-arrays, and blocks inside it. It doesn't cover the body of a function the block calls, inlined or not.
- If the promise is broken, anything may happen: the access may read `null` or another variable, write over another element, do nothing, or stop the program. Nothing warns of it.
- An access outside keeps its test even when an `unsafe` one to the same element ran before it: the promise is never taken as a proof.
- It changes nothing else. Types, borrows, moves, definite assignment and constant indices are checked as everywhere, and a constant index out of range is still an error. The overflow check of the stack (CALLS.md §6) stays too.
- `mist --unsafe` (`Options::is_unsafe`) compiles the whole program as if it were inside an `unsafe` block. Unlike a block, it covers the bodies of functions too, and the programs of helper processors (CALLS.md C8). Without the flag, the source alone says what is unsafe.

**Decision S30: modules.** A program is the file that is compiled and every file it imports, directly or through others (GRAMMAR.md D28). Each file has its own names: two may declare a `Point`, and neither sees the other's without the module's name before it. A module sees no more of the program that imports it than of any other file.

- A module only declares functions, types and constants. It has no statements, and links, `expose`, `remote` and attributes, which are about the processor, go in the file that is compiled: a function of a module takes a block as a parameter. An error says so for each.
- Using a declaration without `export` from another file is an error. The fields and functions of an exported type are exported with it. An exported function may take or return a type that isn't: other files can pass such a value on, but not name its type.
- Files may import each other: a declaration is visible in all of its file, wherever it stands, so the order doesn't matter. Each file is read once, whatever paths lead to it. That goes for the file that is compiled too: a module may import it, and then uses its exported functions, types and constants. What else that file holds stays its own.
- What a file calls a module, with `as` or without, is about that file only. Errors say the names as the file that they are in writes them; a module that it doesn't import has its path there, `lib/shapes::Point`.
- A module that can't be read is one error, one that doesn't parse has its syntax errors, and what is used of it is none (S15).
- Modules change names only. The program is compiled as if it were one file, so a call into a module is inlined like any other and costs nothing more.

**Decision S31: `Vec<T, CAP>` holds up to `CAP` elements.** It is a struct of the library, an array and the number of its elements that are in use, for collections that grow and shrink:

```mist
let mut queue: Vec<Item, 8> = Vec::new();
queue.push(@copper);
queue.push(@lead);
if queue.contains(@lead) { print(queue.len); }
for item in queue { print(item); }
let last = queue.pop();
```

| Function | |
|----------|-|
| `Vec::new()`, `Vec::from(&items)` | An empty one; one with a copy of an array's elements |
| `v.push(x)`, `v.pop()`, `v.last()` | Add an element at the end, take the last one, copy it |
| `v.insert(i, x)`, `v.remove(i)` | Add and take one at an index, and move those after it |
| `v.swap_remove(i)` | Take one, and put the last in its place |
| `v.index_of(x)`, `v.contains(x)` | Where an element is first, or -1; whether there is one. For types that `==` compares |
| `v.retain(test)`, `v.index_where(test)`, `v.count(test)`, `v.sort_by(key)` | With a function for each element (S56) |
| `v.clear()`, `v.is_empty()`, `v.is_full()`, `v.capacity()` | Take all elements away; whether there is none, or no room for one more; `CAP` |

- `v[i]` is a place, like an array's element, and `v.len` the number of elements. The index is tested against `v.len`, so that an element that isn't in use can't be reached: like an index past the end of an array it stops the program, and so do `push` on a full one and `pop` and `last` on an empty one. In an `unsafe` block (S20) `v[i]` isn't tested.
- `for x in v` and `for i, x in v` go over the elements (S17). The loop reads the length once: the `Vec` can't change while it runs.
- `v.len` can't be assigned, the array isn't a field that a program can name, and `Vec { … }` can't be written: the length and the elements stay in step.
- It has a move type, like every struct (S12). Its capacity is part of its type; `func f<const N>(v: &Vec<number, N>)` takes any.
- It is written in Mist (`crates/mist/src/syntax/vec.mist`) and read with a program that names it. Its functions are generic ones (S29), inlined like any other, and its elements are an array, stored as any (STORAGE.md). What is wrong with an instance of it is reported where the program asks for it.
- The name `Vec` can't be given to another type, a type parameter or a module.

**Decision S33: variants hold values.** `enum Shape { Circle(number), Rect(number, number), Empty }` is an enum whose value is a variant together with what that variant holds:

```mist
enum Shape { Circle(number), Rect(number, number), Empty }

impl Shape {
    func area(&self) -> number {
        match self {
            Shape::Circle(r) => 3.14 * r ** 2,
            Shape::Rect(w, h) => w * h,
            Shape::Empty => 0,
        }
    }
}

let shapes = [Shape::Circle(1), Shape::Rect(2, 3), Shape::Empty];
for s in shapes { print(s.area()); }
```

- **Making one** takes as many values as the variant holds, each of its type: `Shape::Rect(2, 3)`. One without values has no `()`.
- **Only a pattern gives the values** (S34). There are no fields to read, so a value of another variant can't be read by mistake.
- **It is a struct** in every other way: one variable for the variant and one for each value of each variant, so `Shape` is four. It moves (S12), is compared by its variant and the values of that (S5), and can't be printed or given to `number`. Values that the variant in question doesn't hold are never written or read. It can't contain itself, as there is no memory to put a chain of them in.
- **An enum without values** stays what it was: a number that is copied and compared (S25).
- **It may be generic** (S29): `enum Tree<T> { … }`. What its parameters stand for comes from the values or the type that is expected, `let l: List<str> = List::Zero;`, or is written, `List::<str>::Zero`.

**Decision S35: `Option` and `Result`** are enums of the library, for a value that may be missing:

```mist
func half(n: number) -> Option<number> {
    if n % 2 == 0 { Some(n / 2) } else { None }
}

func fuel(item: Item) -> Result<number, str> {
    match item {
        @coal => Ok(1),
        @spore-pod => Ok(1.15),
        _ => Err("it doesn't burn"),
    }
}

print(half(7).unwrap_or(0));
match fuel(@sand) {
    Ok(power) => print(power),
    Err(why) => print(why),
}
```

| Function | What it does |
|---|---|
| `o.is_some()`, `o.is_none()` | Whether an `Option` has a value; whether it has none |
| `r.is_ok()`, `r.is_err()` | The same of a `Result` |
| `x.unwrap()` | The value of either; without one, the program stops |
| `x.unwrap_or(other)` | The value of either, or `other` |

- They are declared as `enum Option<T> { Some(T), None }` and `enum Result<T, E> { Ok(T), Err(E) }`. Their variants may be written without it: `Some(1)` is `Option::Some(1)` (GRAMMAR.md D51).
- Like `Vec`, they are written in Mist (`crates/mist/src/syntax/option.mist` and `result.mist`) and read with a program that names them or one of their variants. Unlike `Vec`, a program can declare an `Option` or a `Result` of its own, which it then gets instead.
- A `Unit` or a `Building` that may be missing is `null` already (S19), and needs no `Option`.

**Decision S50: `Map<K, V, CAP>`** keeps up to `CAP` values, each by a key of its own:

```mist
let mut fired: Map<Unit, number, 8> = Map::new();
ubind @poly as u {
    fired.set(u, fired.get_or(u, 0) + 1);
}
if let Some(n) = fired.remove(@unit) { print(n); }
for i in 0..fired.len { print(fired.key_at(i), ": ", fired.value_at(i), "\n"); }
```

| Function | What it does |
|----------|-|
| `Map::new()` | One without entries |
| `m.set(k, x)` | Gives `k` the value `x`, in the place of the one that it has |
| `m.get(k)`, `m.get_or(k, other)` | A copy of the value of `k`: as an `Option` (S35), or `other` without one |
| `m.has(k)`, `m.index_of(&k)` | Whether `k` has a value; which entry it is, or -1 |
| `m.remove(k)` | Takes `k` and its value away, and gives the value as an `Option` |
| `m.key_at(i)`, `m.value_at(i)` | A copy of the key and of the value of entry `i`, from 0 up to `m.len` |
| `m.clear()`, `m.is_empty()`, `m.is_full()`, `m.capacity()` | Take all entries away; whether there is none, or no room for one more; `CAP` |

- **A key** is of any type that `==` compares (S5), structs and enums with values too. For content and enums, an array with an element for each is faster where it fits (S49).
- **A full map stops the program** at a `set` with a key that it doesn't have, and so does an entry that isn't below `m.len`.
- **The order** of the entries is that in which their keys were first set, but `remove` puts the last one in the place of the one that it takes.
- **It costs** a comparison for each entry up to the one with the key: a search in order. For the few entries that fit a processor, working out where a key would be takes more instructions than that.
- **Its length and its entries stay in step,** as with a `Vec` (S31): `m.len` can't be assigned, the arrays aren't fields that a program can name, `Map { … }` can't be written, and two maps can't be compared.
- It is written in Mist (`crates/mist/src/syntax/map.mist`) and read with a program that names it. A program can declare a `Map` of its own, which it then gets instead. One with an `Option` of its own has no `Map` of the library, which gives the library's.

**Decision S51: numbers with names.** The library declares the limits of the type `number` as constants of it (GRAMMAR.md D36), and the constants of mathematics in a module, `math` (GRAMMAR.md D28):

| Constant | Value | |
|----------|-------|-|
| `number::HUGE` | 1e300 | Larger than any number that it is compared with, as a start for a minimum; `-number::HUGE` for a maximum |
| `number::MAX_INT` | 9007199254740992 | 2⁵³: every whole number up to it is exact |
| `math::PI`, `math::E` | 3.1415927410125732, 2.7182817459106445 | |
| `math::DEG_TO_RAD`, `math::RAD_TO_DEG` | 0.01745329238474369, 57.2957763671875 | What to multiply degrees or radians by |

```mist
let mut nearest = number::HUGE;
for b in links() { nearest = min(nearest, b.sensor(@x)); }
print(nearest, " ", 90 * math::DEG_TO_RAD);
```

- **`HUGE` is not infinite**: the game reads an infinite literal as 0, and a result that isn't finite is `null`. It is far below the largest number, about 1.8e308, so ten times as much is still a number.
- **Those of `math` are the game's**, which are 32-bit floats: hence `PI` isn't the nearest number to π.
- **`math` needs no `import`.** The functions of mathematics, such as `sin`, have no module's name before them (§9).
- **The program's own come first.** With `impl number { const HUGE = 5; }`, `number::HUGE` is that one. In a file that declares a type `math` or imports a module of that name, `math` is that; `import math as own;` keeps both.
- They are constants like any other: they can be used in a `const`, a pattern or a default, and the compiler computes with them.

**Decision S54: the library's modules.** What not every program needs is in modules of the library, in the folder `std`: `import std/vector;`. They are written in Mist, and use nothing that a program's own modules couldn't. `std/vector` has places on the map:

| `vector::Vector2` | |
|---|---|
| `Vector2::new(x, y)`, `Vector2::from_angle(degrees, length)` | A place, or a way in a direction; the length is 1 if it is left out |
| `a + b`, `a - b`, `-a`, `a * n`, `n * a`, `a / n` | |
| `a.length()`, `a.distance(&b)`, `a.angle()`, `a.dot(&b)` | Numbers; angles are in degrees |
| `a.normalized()`, `a.rotated(degrees)`, `a.lerp(&b, t)` | Vectors; `t` is 0 at `a` and 1 at `b` |
| `print(a)` | `(3, 4)` (S53) |
| `u.position()`, `b.position()` | Where a unit or a building is |
| `u.move(&a)`, `approach`, `pathfind`, `aim`, `mine`, `build`, `deconstruct`, `within`, `get_block`, `get_building`, `get_floor`; `b.aim(&a, fire)` | The game's own (MINDUSTRY.md §2), with a vector for `x, y` |

```mist
import std/vector;

let home = vector::Vector2::new(50, 50);

ubind @poly as u {
    if u.position().distance(&home) > 10 { u.move(&home); }
}
```

- A vector costs nothing by itself: `u.move(&home)` is the same instruction as `u.move(50, 50)`.
- `std` is the library's folder, so a program's own can't have that name at the start of a path.
- A module of the library is read only for a program that imports it. It is `crates/mist/src/syntax/vector.mist`.

**Decision S56: functions with a test or a key.** A `Vec` and an array have functions that take a function for their elements (S32), and a `number` has two of its own:

```mist
struct Job { id: number, due: number }

let mut jobs: Vec<Job, 8> = Vec::new();
for i in 0..6 { jobs.push(Job { id: i, due: (i * 5) % 7 }); }
jobs.retain(|j| j.due != 0);
jobs.sort_by(|j| j.due);
let at = jobs.index_where(|j| j.id == 4);
if at >= 0 { jobs[at].due = 9; }
print(jobs.count(|j| j.due > 3), " ", 12.clamp(0, 10), " ", 5.rescale(0, 10, 0, 100));
```

| Function | On | Gives |
|---|---|---|
| `v.retain(test)` | `Vec` | Keeps the elements that pass, in their order |
| `v.index_where(test)` | `Vec`, arrays | Where the first that passes is, or -1, as `index_of` does |
| `v.count(test)` | `Vec`, arrays | How many pass |
| `v.sort_by(key)` | `Vec`, arrays | Sorts by a number, the lowest first. Equal ones keep their order |
| `x.clamp(low, high)` | `number` | `x`, but at least `low` and at most `high` |
| `x.rescale(low, high, to_low, to_high)` | `number` | Where `x` is on the scale from `to_low` to `to_high`, if it is on the one from `low` to `high`. It isn't clamped. If `low` is `high`, `to_low` |

- **A test is a `func(&T) -> bool`, and a key a `func(&T) -> number`.** They get a reference, so that elements that move work too: a number is read with `*x`.
- **They are always there,** as `push` is, and like it follow S52: a program that gives a `Vec` a `count` of its own writes `overload`.
- **`index_where` gives a place, not a copy,** so that the element can be changed: `jobs[at].due = 9`.
- **`sort_by` is an insertion sort**: it compares each element with those before it, up to the one that it goes after. That is fast for short lists, and for those that are nearly sorted. Twice the elements take up to four times as long. The key is calculated at each comparison.
- They are written in Mist, in `vec.mist`, `array.mist` and `number.mist` of `crates/mist/src/syntax`. The last two are read only with a program that has one of the names.

**Decision S32: functions as parameters.** A parameter of a type such as `func(number) -> number` takes a function: a closure (GRAMMAR.md D29), the name of a function, or a parameter of the caller's that is one:

```mist
func map<T, U, const N>(items: &Array<T, N>, f: func(T) -> U) -> Array<U, N> {
    let mut out = [f(items[0]); N];
    for i in 1..N { out[i] = f(items[i]); }
    out
}

func double(x: number) -> number { x * 2 }

let scale = 3;
let a = map(&[1, 2, 3], double);
let b = map(&a, |x| x * scale > 10);
print(a[2], b[0]);
```

- **It costs what a call costs.** The function given is known when the program is compiled: a function is checked and compiled once for each function that it is given, like an instance of a generic one (S29). No choice is left for run time, and the call is inlined where that is faster.
- **It isn't a value.** A parameter that is a function can be called, given to another function, kept with `let` (S47) or returned (S48). It can't be in a field or an array. A closure can only be written as an argument for such a parameter, or after `let x =`.
- **Types.** The closure's parameters are what the function's declaration says, after the other arguments and the expected result have said what its type parameters stand for. The closure's result may settle the last of them, as `U` above. Where nothing says a type, it is written. A function given by its name must take and return exactly what is declared. A generic function, `print`, `copy` and `number` are given in a closure that calls them.
- **A closure uses the variables around it** by reference: it reads what they hold when it runs, and changes those that are `let mut`, or what a `&mut` refers to. They must hold a value where the closure is written. A closure can't move a variable out, as it may run again; it can `copy` it.
- **They count as borrowed by the call** (§7.2). `f(&mut n, || { n += 1; })` is an error, and so is `each(&v, |x| { v.push(x); })`: the closure would change what the function holds a reference to. Two closures in one call may change the same variable: one runs at a time. An array that a `for` loop goes over can't be changed in a closure in the loop either (S17).
- **`return` leaves the closure.** One that has it says its result, `|x| -> number { … }`, unless the function's declaration does. `break` and `continue` don't reach a loop around the closure.
- **The bound unit** (MINDUSTRY.md W5) of the `ubind` block around a closure can be controlled in it, if the function it is given to binds no other.
- An `unsafe` block covers the closures written in it (S20).

**Decision S47: functions in variables.** `let` keeps a function: a closure, the name of a function, or another variable or parameter that holds one:

```mist
func twice(f: func(number) -> number, x: number) -> number { f(f(x)) }

let mut scale = 3;
let grow = |x: number| x * scale;
let half: func(number) -> number = |x| x / 2;
print(grow(2), " ", twice(grow, 1), " ", half(8));
scale = 10;
print(" ", grow(2));
```

- **It always holds the same function,** so that a call costs no more than one by name. There is no `let mut` of a function, no assigning to it, and no `let` without a value. An `if` or a `match` can't give one of several closures: put the choice in the closure.
- **Types.** Nothing says what the closure takes, so its parameters' types are written, or that of the variable. The result follows from the body.
- **It uses the variables around it when it runs,** not as they were at the `let` (S32). So they are free in between: they can be read, changed and borrowed. Where the variable is called or given to a function, they must hold a value (S10), they count as borrowed by that call (§7.2), and a `for` loop around it must not go over an array that the function changes (S17).
- `let g = f;` is another name for the same function.

**Decision S48: functions as results.** A function can give a function, whose type it declares:

```mist
func adder(n: number) -> func(number) -> number { |x| x + n }

func counter() -> func() -> number {
    let mut n = 0;
    || { n += 1; n }
}

let add3 = adder(3);
let ids = counter();
print(add3(4), " ", ids(), ids());
```

- **It takes the function's variables with it.** Those of `adder` that the closure uses are part of what `adder` returns, with the values that they hold then. Each call makes a function with variables of its own, so a second `counter()` starts again. What it uses of others, such as of a closure that `adder` was given, it still uses by reference.
- **It can't take a reference** (`self` in a method that has `&self`, or a parameter `a: &Array<…>`): that ends with the call. Let the closure use a copy.
- **It always gives the same function,** whichever `return` it leaves by. A function by its name, and what another call gives, can be returned too.
- **The result is kept with `let` or given to a function,** as any other (S47). `adder(3)(4)` is an error that says so.
- **It costs** the results that the function returns more, which are gone where it is inlined (CALLS.md).

**Decision S16: there is no `public`.** What other files may use is marked with `export` (S30). `public` is a reserved word, and using it is a syntax error that names `export`: as a word without an effect, it would look like it exports something.

**Side tables are keyed by node identity.** The parser gives each AST node that a table can be about a `NodeId` of its own, so two `x` in different places are told apart. Every table the checker produces, such as resolved names and expression types, is keyed by that id. IR lowering reads these tables the same way. An instance of a generic function (S29) has nodes, and so ids, of its own.

---

## 12. Summary of decisions

| #   | Topic                       | Decision |
|-----|-----------------------------|----------------|
| S1  | Namespaces                  | Separate namespaces for types, functions and values; the grammar position decides |
| S2  | Top-level bindings          | Not visible inside functions; pass them by reference |
| S3  | Mindustry types             | `Item`, `Liquid`, `UnitType`, `Block`, `Team` for constants; `Unit`, `Building` for run-time references |
| S4  | Constants table             | A data file: items, liquids, units, blocks, teams, built-in variables. An unknown `@name` is an error |
| S5  | Equality                    | Same type only; every type but `()`, references, `Vec` and `Map`. Structs, tuples, arrays and enums with values part by part |
| S6  | Context rules               | `break`/`continue` in loops; `return` in functions only; calls only on names of functions and methods |
| S7  | Access through references   | `p.x` and `p[i]` look through reference parameters automatically |
| S8  | Arrays                      | Initialized whole by `[a, b, c]` or `[e; N]`; no implicit zero-fill |
| S9  | Mutability                  | `let mut`; parameters immutable; writing through needs `&mut` |
| S10 | Definite assignment         | Rust rules; `let x: T;` assigned once on each path; loops counted conservatively |
| S11 | References                  | `&e` only as call arguments, of a place or a temporary value; `&mut e` of a place only; reference types only as parameter types |
| S12 | Copy vs move                | Scalars, `str`, enums, content and run-time references copy; structs, tuples and arrays move |
| S13 | Built-ins                   | `print`, of one or more values; `copy`; `number`; `div_floor` |
| S14 | `match`                     | Exhaustive, also by ranges; patterns that match nothing new are errors; arms with a condition count for neither |
| S15 | Diagnostics                 | All errors, those of syntax first, sorted by position, with cascades suppressed; rendered rustc-style |
| S19 | `null`                      | Literal for `Unit`, `Building`, content, teams, status effects, weather and sounds only; `let mut a: Unit;` starts as `null`; `==`/`!=` against `null` allowed |
| S16 | `public`                    | An error that names `export` |
| S17 | Iterated arrays             | `for x in a` reads `a` in place, without a copy; `x` is a copy, or a reference to an element that moves; changing `a` in the loop is an error |
| S18 | Math functions              | `min`, `max`, `angle`, `angle_diff`, `hypot`, `mod_floor`, `abs`, `sign`, `floor`, `ceil`, `round`, `sqrt`, trigonometry in degrees, `log`, `log10`, `log_base`, `noise`, `rand` |
| S20 | `unsafe` blocks             | Indices written in one aren't tested at run time; a broken promise may do anything; every other rule holds; `--unsafe` covers the whole program |
| S21 | Constants                   | `const`: values known while compiling, arrays, structs and the results of functions too; seen by every function; usable as array lengths, patterns and constant indices |
| S22 | Array length                | `a.len`: a number known when the program is compiled |
| S23 | Ranges and steps            | `a..=b` includes `b`; `step` is a constant other than 0, whose sign says which way to count |
| S24 | Copies                      | `copy(&x)` returns what a reference refers to, a struct or an array too |
| S25 | Numbers of variants         | `number(e)`, of an enum or a `bool`; variants count from 0, or from the number one is given |
| S26 | Methods                     | `impl P`: `p.f()` borrows or moves `p` as `self` says; `P::f()` without `self`; also for built-in types (S44) |
| S27 | Defaults of parameters      | Constants or `null`; a call may leave out the last arguments |
| S28 | Tuples                      | A struct whose fields are numbers: moves, is borrowed and is compared as one |
| S29 | Generics                    | One function or struct for each use with other types; parameters come from the call, its arguments or its result |
| S30 | Modules                     | Only declarations; `export` for what other files use; each file sees only its own names and those it imports; compiled as one program |
| S31 | `Vec<T, CAP>`               | A library struct with a fixed capacity: `v[i]` and `for` go by its length; a full `push` or an index past the length stops |
| S32 | Functions as parameters     | Closures and function names, for parameters of a `func` type only; compiled once for each function given; a closure uses the variables around it by reference |
| S33 | Values of variants          | The variant and a variable for each value: moves like a struct, is compared with `==`, and only patterns read it |
| S34 | Names in patterns           | Variables of their own; naming a part that moves takes the whole value; a `let` matches every value or has an `else` |
| S35 | `Option<T>`, `Result<T, E>` | Library enums, with `unwrap`, `unwrap_or` and tests; a program may declare its own |
| S36 | f-strings                   | Only as an argument of `print`, which prints the parts in order, or as the text of what shows one |
| S37 | Fields left out             | Those with a default, a constant or `null`; or all others, taken from the value after `..` |
| S38 | Several places              | The value first, all of it, and then each place from left to right |
| S39 | Values of loops             | A `loop` has the type of what its `break`s give, and `!` without one; no other loop has a value |
| S40 | Named arguments             | For the parameters of the program's functions, each once, evaluated as they are written |
| S41 | Ranges as values            | `a..b` is a `Range` of the library, with `start`, `end`, `contains` and `is_empty`; `for` goes over one |
| S42 | Parts of arrays             | `a[1..4]` copies elements into a shorter array; both ends are constants, and in range |
| S43 | Traits                      | Functions that a type must have; bounds are checked at the use, and functions with a body are made for each type |
| S44 | Functions of built-in types | `impl number { … }` and `impl Array<T, N> { … }`; `overload` over a method of the game |
| S45 | Operators on other types | `a + b` calls the `operator +` of the left type, or else of the right one, and `a < b` asks `operator compare`; `==` stays part by part |
| S46 | `for` over other types | Calls `next(&mut self) -> Option<T>` before each run, until `None`; the loop takes the value |
| S47 | Functions in variables | `let f = \|x: number\| x * 2;` or a function's name; always the same function; it uses the variables around it as they are at the call |
| S48 | Functions as results | `func adder(n: number) -> func(number) -> number { \|x\| x + n }`; always the same function; each call makes one with variables of its own |
| S49 | Content and enums as indices | `stock[@copper]`, `names[Mode::Idle]`; a type as a length is how many values it has: `Array<number, Item>` |
| S50 | `Map<K, V, CAP>` | A library struct with values by keys, searched in order; `get` gives an `Option`; a `set` past the capacity stops |
| S51 | Numbers with names | `number::HUGE`, `number::MAX_INT`; `math::PI`, `E`, `DEG_TO_RAD`, `RAD_TO_DEG`, without an import; the program's own come first |
| S52 | Versions of a function | `overload func` adds one to a type's function; a call takes the topmost that fits, among what the file has and imports |
| S53 | `show` | `func show(&self)` prints a value of the type, in `print`, f-strings and texts |
| S54 | The library's modules | `import std/vector;` for `Vector2`, which units and buildings then take for `x, y` |
| S55 | Statements that do nothing | `n == 2;` and `n + 1;` have a warning; a call of a function that may do something has none |
| S56 | Functions with a test or a key | `retain`, `index_where`, `count` and `sort_by` of a `Vec`, the last three also of arrays; `clamp` and `rescale` of a `number` |
