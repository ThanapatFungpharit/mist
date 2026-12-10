# Mindustry Integration

This document specifies Mist's access to the game world (DOCS §10; TODO §10): linked blocks, sensors, building and unit control, radar, displays, memory and processor communication. It follows two decisions taken with the user: **operations are methods on the domain types**, and **linked blocks are declared**.

---

## 1. Linked blocks

**Decision W1: `link name = block;` declares a linked block.**

```mist
link msg = message1;
link core = core1;
link screen = display1;
```

- A link is a top-level declaration, like a function. It binds `name`, of type `Building`, to the block the processor has linked under the MLOG name `block`. The block name is an identifier ending in digits (`message1`, `cell2`).
- Links are **visible everywhere**, inside functions too, unlike top-level `let` bindings (SEMANTICS S2): they name the processor's hardware, which doesn't change while the program runs.
- A link is a constant: it can't be assigned or borrowed mutably, and it costs nothing to use. Code generation writes the block name itself wherever the link is used.
- Two links can't name the same block, and a block named by a link can't also be given to `--memory` or `--stack`: arrays or the stack would overwrite what the program reads and writes there.

---

## 2. Methods and functions

**Decision W2: an operation is a method of the type it acts on; one with nothing to act on is a function.**

Every operation compiles to the MLOG instruction it names, so its cost stays visible: one instruction each. A unit operation acts on the unit its `ubind` block bound (§4). The arguments' types are checked as for any call.

### 2.1 Buildings (`Building`)

| Method                                   | MLOG                                  | Returns    |
|------------------------------------------|---------------------------------------|------------|
| `b.sensor(@p)`                           | `sensor r b @p`                       | §3         |
| `b.printflush()`                         | `printflush b`                        | `()`       |
| `b.drawflush()`                          | `drawflush b`                         | `()`       |
| `b.enable(on: bool)`                     | `control enabled b on`                | `()`       |
| `b.shoot(x: number, y: number, fire: bool)` | `control shoot b x y fire`         | `()`       |
| `b.shoot_at(u: Unit, fire: bool)`        | `control shootp b u fire`             | `()`       |
| `b.configure(c: Item)`                   | `control config b c`                  | `()`       |
| `b.read(i: number)`                      | `read r b i`                          | `number`   |
| `b.write(i: number, v: number)`          | `write v b i`                         | `()`       |
| `b.read_var(name: str)`                  | `read r b name`                       | `number`   |
| `b.write_var(name: str, v: number)`      | `write v b name`                      | `()`       |
| `b.radar(t1, t2, t3: Target, s: Sort, order: number)` | `radar t1 t2 t3 s b order r` | `Unit`     |

`read` and `write` reach a memory block's numbers by address. `read_var` and `write_var` reach another processor's variables by name: DOCS §5.5 confirmed that a processor's variables can only be reached by name, though only for `@this`, so reaching another processor's is one of the in-game tests (§5.2).

### 2.2 Units (`Unit`)

| Method                                         | MLOG (`u` bound by its block, §4)              | Returns |
|------------------------------------------------|------------------------------------------------|---------|
| `u.sensor(@p)`                                 | `sensor r u @p` (any unit, bound or not)        | §3      |
| `u.move(x, y)`                                 | `ucontrol move x y`                            | `()`    |
| `u.approach(x, y, radius)`                     | `ucontrol approach x y radius`                 | `()`    |
| `u.pathfind(x, y)`                             | `ucontrol pathfind x y`                        | `()`    |
| `u.stop()` / `u.idle()`                        | `ucontrol stop` / `ucontrol idle`              | `()`    |
| `u.boost(on: bool)`                            | `ucontrol boost on`                            | `()`    |
| `u.target(x, y, fire: bool)`                   | `ucontrol target x y fire`                     | `()`    |
| `u.target_unit(t: Unit, fire: bool)`           | `ucontrol targetp t fire`                      | `()`    |
| `u.item_drop(to: Building, amount)`            | `ucontrol itemDrop to amount`                  | `()`    |
| `u.item_take(from: Building, item: Item, amount)` | `ucontrol itemTake from item amount`        | `()`    |
| `u.pay_drop()` / `u.pay_take(units: bool)`     | `ucontrol payDrop` / `ucontrol payTake units`  | `()`    |
| `u.mine(x, y)`                                 | `ucontrol mine x y`                            | `()`    |
| `u.flag(v: number)`                            | `ucontrol flag v`                              | `()`    |
| `u.unbind()`                                   | `ucontrol unbind`                              | `()`    |
| `u.within(x, y, radius)`                       | `ucontrol within x y radius r`                 | `bool`  |
| `u.radar(t1, t2, t3: Target, s: Sort, order)`  | `uradar t1 t2 t3 s 0 order r`                  | `Unit`  |
| `u.locate(g: Group, enemy: bool)`              | `ulocate building g enemy @copper x y found r` | `Building` |
| `u.locate_ore(ore: Item)`                      | `ulocate ore core true ore x y found building` | `Spot`  |
| `u.locate_damaged()`                           | `ulocate damaged core true @copper x y found b` | `Spot` |
| `u.get_block(x, y)`                            | `ucontrol getBlock x y r b floor`              | `Block` |
| `u.get_building(x, y)`                         | `ucontrol getBlock x y type r floor`           | `Building` |
| `u.build(x, y, block: Block, rotation)`        | `ucontrol build x y block rotation 0`          | `()`    |

`number` parameters are left untyped above. `locate` gives `null` when nothing is found. A position is a predeclared struct, `struct Spot { found: bool, x: number, y: number }`, in tiles: `found` is false when nothing was found. `get_block` and `build` work only near the unit, as in the game.

Every unit method except `sensor` binds its unit (§4), which changes `@unit`, so even `within`, `radar` and `locate` count as **writing** the world: optimization must neither remove nor reorder them.

### 2.3 Functions

| Function                                 | MLOG                          | Returns |
|------------------------------------------|-------------------------------|---------|
| `getlink(i: number)`                     | `getlink r i`                 | `Building` |
| `wait(seconds: number)`                  | `wait seconds`                | `()`    |
| `draw_clear(r, g, b)`                    | `draw clear r g b`            | `()`    |
| `draw_color(r, g, b, a)`                 | `draw color r g b a`          | `()`    |
| `draw_stroke(width)`                     | `draw stroke width`           | `()`    |
| `draw_line(x, y, x2, y2)`                | `draw line x y x2 y2`         | `()`    |
| `draw_rect(x, y, w, h)`                  | `draw rect x y w h`           | `()`    |
| `draw_line_rect(x, y, w, h)`             | `draw lineRect x y w h`       | `()`    |
| `draw_poly(x, y, sides, radius, angle)`  | `draw poly x y sides radius angle` | `()` |
| `draw_triangle(x, y, x2, y2, x3, y3)`    | `draw triangle x y x2 y2 x3 y3` | `()`  |

Drawing commands go to the processor's one draw buffer, not to a display; `screen.drawflush()` sends the buffer to a display. So they are functions, not methods of a display. Every parameter is a `number`.

---

## 3. Sensing

**Decision W3: `sensor` takes a constant, and its type depends on it.** The argument of `sensor` is an item or liquid constant (the amount held, a `number`) or a **property** constant, whose type is fixed:

| Property                                                     | Type        |
|--------------------------------------------------------------|-------------|
| `@totalItems`, `@totalLiquids`, `@totalPower`, `@itemCapacity`, `@liquidCapacity`, `@powerCapacity`, `@powerNetStored`, `@powerNetCapacity`, `@powerNetIn`, `@powerNetOut`, `@ammo`, `@ammoCapacity`, `@health`, `@maxHealth`, `@heat`, `@efficiency`, `@progress`, `@timescale`, `@rotation`, `@x`, `@y`, `@shootX`, `@shootY`, `@size`, `@range`, `@mineX`, `@mineY`, `@flag`, `@speed`, `@payloadCount` | `number` |
| `@dead`, `@shooting`, `@boosting`, `@mining`, `@enabled`, `@controlled` | `bool` |
| `@firstItem`                                                 | `Item`      |
| `@team`                                                      | `Team`      |
| `@name`                                                      | `str`       |
| `@type`                                                      | `Block` for a building, `UnitType` for a unit |

A `bool` property reads MLOG's 1 or 0, which is how `bool` is encoded (IR.md I2), but sensing a `null` unit or building gives `null`, and a `bool` must be true or false. So a `bool` `sensor` is followed by `op notEqual r r 0`, which makes `null` false. Properties are constants of their own type, `Property`, usable only as `sensor`'s argument.

**Decision W4: built-in enums for radar and locate.** `Target` (`Any`, `Enemy`, `Ally`, `Player`, `Attacker`, `Flying`, `Boss`, `Ground`), `Sort` (`Distance`, `Health`, `Shield`, `Armor`, `MaxHealth`) and `Group` (`Core`, `Storage`, `Generator`, `Turret`, `Factory`, `Repair`, `Battery`, `Reactor`) are predeclared enums. Their arguments must be constant variants, which code generation writes as MLOG's keywords (`enemy`, `maxHealth`).

---

## 4. Binding units

**Decision W5: a unit is bound for a block.** MLOG's unit instructions act on the one unit bound to the processor (DOCS §6.4). Binding is a block, so where a unit is bound can be read from the source:

```
ubind @poly as u release {    // `release`, optional: unbind when the block ends
    u.move(tx, ty);
} else {                      // optional: runs when no unit was bound
    print("no poly");
}
u.move(tx, ty);               // error: 'u' is out of scope
```

- The target is a `UnitType`, which binds the next unit of that type, or a `Unit` value, such as one from `radar`, which binds that unit (§5.2).
- `ubind` is MLOG's `ubind`, then one `jump` to the `else` (or past the block) when `@unit` is `null`. The body runs only with a unit bound.
- `release` adds `ucontrol unbind` where the body ends, and before every `return`, `break` or `continue` that leaves the block. Without it the unit stays bound to the processor, as MLOG leaves it, but the name `u` ends with the block.
- A method that controls a unit (every `Unit` method but `sensor`) is allowed only on the innermost block's `u`. A copy (`let v = u; v.stop();`) is an error: `u` is the only name for the bound unit.
- A function may control a `Unit` parameter, as in `func go_to(u: Unit, x: number, y: number)`. It is then called only inside a block, with that block's `u`, or from another function that passes its own such parameter. A function that controls a parameter cannot have a `ubind` block itself, directly or through a call.
- Inside a block, nothing may bind another unit: a nested `ubind` block, or a call to a function that has one, directly or through a call, is an error.

Inside its block, `u` is `@unit` in the generated code: no `set u @unit`, and no `ubind` before a method. A unit argument a function only controls is never read, so its copy is left out too.

---

## 5. In the compiler

- **Types**: `Property` and the three enums are built in. `Unit` and `Building` values can be `null` at run time; the checker doesn't track it, as MLOG doesn't.
- **IR**: each operation is a `mindustry` instruction named `Building.sensor`, `Unit.move`, `ubind`, …, with the receiver as first operand and the effect from the table: `sensor`, `read`, `read_var`, `getlink` and a building's `radar` read the world; the rest write it (§2.2). A link is `v = mindustry link("message1")`, `pure`.
- **One table** (`mist.semantics.mindustry`) lists every operation with its parameters, result and effect, and how to build its MLOG instruction from the instruction layer (`mist.instructions`), which knows each instruction's full operand list. The checker, lowering, the interpreter and code generation all read it, and the emulator reads the MLOG.
- **Code generation** writes each template with its operands. A value made by `link` is written as the block name and emits nothing, as an element reference does (CODEGEN.md G3). It is never saved on the stack, since it never changes.

### 5.1 Checking it

The world isn't simulated. The interpreter and the emulator share one **world model** (`mist.world`), fed MLOG instructions: the emulator gives it the generated lines, and the interpreter builds each operation's instruction from the table with the run-time values as operands. Because both go through the instruction layer, a wrong operand order would be wrong in both: that layer's own tests check its shapes against MLOG.

- Each instruction that changes the world is logged as its text with the values of its operands. A unit instruction is logged with the unit bound at that moment, so the log shows which unit acted, and shows a missing `ubind`.
- Each instruction that reads the world gives a stand-in made from its operands, so different units stay different: `ubind @poly` binds `<poly>`, a radar gives `<radar turret1>`. A number is `1`, a `bool` property `1`, an item `@copper`.
- `read` and `write` on a memory block use the same memory as arrays do.

The tests compare the logs as well as what was printed.

### 5.2 In-game tests

- `read r processor2 "x"` and `write v processor2 "x"`: does a processor reach another's variables by name?
- `ubind` on a unit value that came from `radar`: does it bind that unit? **Answered by the game's source** (§5.3): yes, if the unit is on the processor's team and logic can control its type; otherwise `@unit` becomes `null`.

### 5.3 Checked against the game's source

[`LExecutor.java`](https://github.com/Anuken/Mindustry/blob/v160.7/core/src/mindustry/logic/LExecutor.java) and [`LParser.java`](https://github.com/Anuken/Mindustry/blob/v160.7/core/src/mindustry/logic/LParser.java) (v8, build 160.7) settle these:

- **Restarting**: past the last line, or after `end`, the counter goes back to 0, and a jump past the end does the same. CODEGEN.md G8 relies on this.
- **Binding**: `ubind <type>` takes that type's units in turn. With none, or when the rules forbid unit control, `@unit` is `null`; with a unit value, it binds that unit (§5.2).
- **`within`** writes 1 or 0, but only when a unit is bound: hence `set r 0` first (§5.4). `ulocate` with no unit sets only `found`; the building output keeps its old value.
- **Sensing**: `sensor @dead` of `null` is 1; any other property of `null` is `null`. The world model now gives both.
- **Printing** (`PrintI`): a number within 0.00001 of an integer prints as that integer; any other number prints as Java's `Double.toString` (`1.23456785E7`, `1.0E-4`). The interpreter (in MLOG mode) and the emulator now print the same way (`mist.ir.interp.mlog_text`).
- **Buffers**: `print` stops adding text at 400 characters and `draw` stops at 256 commands, silently, as §6 assumed.
- **Size**: the parser reads at most 1,000 instructions and ignores the rest, silently. Labels and `#` comments don't count. A line has at most 16 tokens, and an instruction it can't read becomes a no-op without an error.
- **Building control**: `control` only acts on a building linked to the processor. `enable`, `shoot` and `configure` on a building found by `ulocate`, `radar` or sensing do nothing.

### 5.4 As built

- **Front end**: `link` is a keyword. The checker puts the links in a scope outside every function's, as immutable `Building` bindings of kind `link`; flow analysis treats them as always assigned. A method call is a call whose callee is a field access on a `Building` or `Unit`; any other receiver keeps the old error, "only named functions can be called". Declaring a function named like an operation (`wait`) or an enum named `Target`, `Sort` or `Group` is an error.
- **Unit types**: `@poly`, `@mono` and the other unit types are now `UnitType` constants in `constants.json`, as are the blocks (`Block`). Both match the v8 table read in game (STORAGE.md §8.1).
- **Bools**: a `bool` sensor lowers to the instruction into a number, then `op notEqual r r 0`, so a `null` unit or building gives `false`. `within` is different: with no unit bound, MLOG leaves its result unchanged. So it is written `set r 0` then `ucontrol within x y radius r`, and its 0 or 1 is a `bool` as is. Variable naming keeps `r` apart from `x`, `y` and `radius`, which `set r 0` would otherwise overwrite before they are read.
- **`locate`**: `ulocate building <group> <enemy> @copper x y found result`. The ore operand is a placeholder that `building` ignores, and the three outputs other than the building go to temporaries nothing reads.
- **Binding (W5)**: the checker enforces the block rules, so a unit method never emits `ubind`: its receiver is the bound unit. A `ubind` block lowers to `u = mindustry ubind(t)`, a branch on `u == null` (`Symbol("null")`, written `null`), the body, and `Unit.unbind(u)` for `release`. Code generation tracks the variable that names the bound unit: a block with one predecessor starts with that predecessor's binding, unless the edge's copies write the variable; any other block starts with none. While a unit is bound, a read of that variable reads `@unit` instead. Once the program is emitted, a `set _vN x` that no line reads is left out, repeatedly: the bind's `set u @unit`, and a unit argument a function only controls. The interpreter asserts that each unit method's receiver is the bound unit. A test removes a `ubind` from generated code and checks that the comparison fails.
- **Stand-ins** (§5.1): the emulator reads an unassigned name ending in a digit, such as `message1`, as that block, `<message1>`. Generated variables all start with `_`, so the two can't clash. A `sensor` of content reads its `@name`, as before; other properties of content are `null`.
- **Draw log**: a `draw triangle` whose corners are all `null` or `0` draws nothing, so it isn't logged. That covers the declarations on the first run.
- **Names**: a value made by `link` gets no `_v` variable (STORAGE.md §7). Code generation writes the block's name wherever it is used, so a recursive call can't overwrite it.
- **Conflicts (W1)**: storage selection rejects a `--memory` block that the program links, and call planning rejects a linked `--stack` block.
- **Warnings** (§6): `Output.warnings`, which the `mist` command prints to stderr.
  - The draw warning follows calls: a loop that calls a function that draws, directly or further down, counts as drawing, and one that calls a function that flushes counts as flushing.
  - The text count is per block and starts over at a call, so text split across blocks or printed by a callee isn't counted.

---

## 6. Target limits

**The keyed declarations** (CODEGEN.md §8) are `draw triangle`s whose corners are keyed variables. From the second run on, those hold the previous run's values, and a `drawflush` would put real triangles on a display. So the declarations run on the first run only, behind `jump <past> notEqual _decl 0` and `set _decl 1`: on the first run every corner is still `null`, and the triangles have no area. That holds whether or not STORAGE.md §8.3 confirms that unreached declarations work.

DOCS §6.4 limits buffers the compiler can't always count. Code generation reports a **warning**:

- when a loop draws without a `drawflush` in the same loop, since the draw buffer holds 256 commands;
- when constant strings printed between two `printflush`es in straight-line code exceed 400 characters, the text buffer's size.

Unit binding is safe by W5.

---

## 7. Decisions to review

| #  | Topic          | Decision                                                                      |
|----|----------------|-------------------------------------------------------------------------------|
| W1 | Links          | `link name = block1;` at the top level, visible in every function, a constant `Building` |
| W2 | Operations     | Methods on `Building` and `Unit`; functions for `getlink`, `wait` and drawing |
| W3 | Sensing        | A constant item, liquid or property argument; the property fixes the type    |
| W4 | Radar, locate  | Built-in enums `Target`, `Sort`, `Group`, constant arguments                  |
| W5 | Unit binding   | `ubind t as u [release] { } [else { }]`; control only on the block's `u` or a function's unit parameter; no binding inside a block |
