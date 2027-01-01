# Changelog

All notable changes to Mist are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `number::HUGE` is larger than any number you compare it with, and `number::MAX_INT` the last whole number up to which all are exact (SEMANTICS.md S51).
- Editors describe keywords, such as `ubind` and `match`, and show examples of built-in functions, methods and types. The parameters of math functions have names that say what they are, as in `angle(x, y)` and `sin(degrees)` (LSP.md L7).
- `for b in links()` goes over the linked blocks, and in a world processor `units_of(team)`, `players_of(team)`, `cores_of(team)` and `buildings_of(team)` over a team's own (MINDUSTRY.md W14).
- `overload func move(self, to: &Place) { … }` in an `impl` block adds a version of a function that a type has already, also one of the game or of a module. A call takes the topmost version that its arguments fit: those of the file, then of its imports (GRAMMAR.md D48, SEMANTICS.md S52).
- Any file can add functions to any type, also to one of a module: `impl shapes::Rect { … }` (SEMANTICS.md S52).
- An operator can have its type on the right, for `2 * v`: `operator *(by: number, v: &Self) -> Self { … }`. A type can have `**` too, and traits can ask for operators (GRAMMAR.md D49, SEMANTICS.md S45).
- `func show(&self)` says how a type is printed, in `print`, f-strings and whatever else takes a text (SEMANTICS.md S53).
- `import std/vector;` gives `vector::Vector2`, a place on the map with its operators, which `u.move(&home)`, `b.aim(&at, true)` and the like then take for `x, y` (SEMANTICS.md S54).
- `v.retain(|x| …)` keeps the elements of a `Vec` that pass a test. `v.index_where(|x| …)`, `v.count(|x| …)` and `v.sort_by(|x| …)` find, count and sort, in arrays too (SEMANTICS.md S56).
- `x.clamp(low, high)` and `x.rescale(low, high, to_low, to_high)` for numbers (SEMANTICS.md S56).
- The compiler warns about a statement that does nothing, such as `n == 2;`, where `n = 2;` was meant, or `n + 1;`. Editors offer the `=` (SEMANTICS.md S55).
- An assignment can be the body of a `match` arm or a closure without braces: `State::Idle => count += 1,` and `|x| total += x` (GRAMMAR.md D50).
- `Some`, `None`, `Ok` and `Err` are short for `Option::Some` and the others, also in patterns. A function, a constant or a variable of the program with such a name comes first (GRAMMAR.md D51).
- The condition of a `repeat { … } until c;` can use what its body declares (GRAMMAR.md §6.6).
- Numbers past 2^63, such as `1e30`, can be used. They were an error (CODEGEN.md §2.1).

### Changed

- **Breaking:** a program that gives a `Vec` its own `retain`, `index_where`, `count` or `sort_by`, an array one of the last three, or a `number` its own `clamp` or `rescale` in an `impl` block writes `overload func` now, as the error says. In the `impl` block of a trait, the function needs another name (SEMANTICS.md S52, S56).
- **Breaking:** the math constants are in a module that needs no import: `math::PI`, `math::E`, `math::DEG_TO_RAD` and `math::RAD_TO_DEG`, with the same values. The error for `@pi`, `@e`, `@degToRad` and `@radToDeg` gives the new name (SEMANTICS.md S51).
- **Breaking:** drawing is a block, `draw display1 as d { d.rect(0, 0, 8, 8); }`, which shows the drawing at its end and wherever it is left. `draw_rect` and the others are methods of `d`, a `Canvas`, which can be passed to functions, and `draw_flush` is gone. The errors for the old names show the block (MINDUSTRY.md W12).
- **Breaking:** `d.print`, `show_message` and `try_show_message` take their text instead of showing what was printed: `d.print(40, 40, f"Items: {n}", TextAlign::Center)` and `show_message(MessageKind::Announce, "Attack!", 3)`. `print_char(…)` and `print_locale(…)` can be a part of a text. The compiler warns where a text may show what was printed before it as well (MINDUSTRY.md W13).
- **Breaking:** markers are values: `make_marker` is `Marker::new`, which gives a `Marker`, and `set_marker_color` and the others are its methods, as in `m.set_color(color)`. `Marker::get(id)` is the marker with a number. The errors for the old names give the new ones (MINDUSTRY.md W11).
- **Breaking:** `found_unit(i)` and `found_building(i)` are gone: `for u in find_units(@crux, x, y, 10) { … }` goes over what is found. Another search inside such a loop is an error (MINDUSTRY.md W14).
- **Breaking:** a type's operators are declared with `operator` and their symbol, `operator +(&self, other: &Self) -> Self`, no longer by methods with the names `add`, `sub`, `mul`, `div`, `rem`, `neg` and `compare`, which are names like any other now. The error for a type that has only the method says what to write (GRAMMAR.md D49).
- **Breaking:** a type with a method `show(&self)` is printed by it, also an enum, whose number `print` showed before. `print(*self)` in that `show` still does (SEMANTICS.md S53).
- **Breaking:** functions that a file adds to a type of the game or of another module are for that file and those that import it, not for the whole program (SEMANTICS.md S52).
- **Breaking:** `Canvas` and `Marker` are built-in types, and `links` a built-in function, as are `units_of`, `players_of`, `cores_of` and `buildings_of` for world processors. A program can't declare its own by these names; variables can have them.
- **Breaking:** `inline` is gone, as the compiler already copies functions wherever that is faster and fits. Leave it out, as the error says and editors offer to. A function that had it may now also run on a helper processor (GRAMMAR.md D7).
- **Breaking:** where the body of a `repeat` declares a variable with the name of one outside, the condition after `until` means the one in the body now (GRAMMAR.md §6.6).
- Errors for common mistakes say what to write: a variable of the program in a function, a variant without its enum, `for a, b in pairs`, `break n;` in a `while`, `if a = 1`, `c ? a : b`, `x?`, `[number; 3]`, `impl<T>` and `println`. Editors offer to correct some of them.
- The end of a `draw` block undoes `d.translate`, `d.scale` and `d.rotate`, which the display would keep. This costs one instruction, only in blocks that use them (MINDUSTRY.md W12).
- `for` over a type's own `next`, and `while let` with one, run as fast as the same loop written by hand where the compiler copies `next` into them. One that counts to 200 ran 1,002 instructions and now runs 640 (OPTIMIZE.md O13).
- `try_show_message` no longer leaves a text that it couldn't show for the next message.
- A number literal too large for a number, such as `1e400`, is an error where it is written (GRAMMAR.md D2).
- Indices worked out from the clock, such as `floor(@time / 500) % 8`, need no bounds check, as `@time`, `@tick`, `@second` and `@minute` are never negative; nor does `floor(x % 8)` need one for the upper end. The benchmarks `const_table` and `histogram` run 14% and 13% fewer instructions (OPTIMIZE.md O10).
- The compiler tries more versions of a program where one of them ran out of lines (DECISIONS.md V8).
- The guide has [recipes](docs/guide/recipes.md): short programs for common jobs.

### Fixed

- A trait that gives a `Vec` a function that it has already, such as `capacity`, gets an error at that function. It had no position, and said to write `overload`, which a trait's function can't have (SEMANTICS.md S43).
- Editors offer `release` after `ubind u as v`, and `step` after the range of a `for` (LSP.md L5).
- The compiler no longer panics with `no fixed point after 50 rounds` on some loops with two conditions whose counters are used after them (OPTIMIZE.md O10).
- Programs with long straight runs of statements, and those that fill a processor, compile many times faster. Their MLOG is the same.

## [0.3.0] - 2026-12-29

The language is much larger, with enums that hold values, patterns, traits, closures, modules, generics, `Vec` and `Map`, and many programs run fewer instructions. Changes below that can stop a v0.2.0 program from compiling, or an old command from working, are marked **Breaking**. To update a program:

- Take `then` and `do` out of `if`, `while` and `for`.
- Replace `#[parallel(logic = 4)]` with `processors { logic: 4 }`, and `export x: number;` with `expose x: number;`.
- Rename your own names that are now keywords or built in: `const`, `impl`, `import`, the functions `copy` and `number`, the type `Vec`, and the other names listed below.
- Drop `--version` and `--memory-numbers-only` from commands. The game must be v8, build 160 or later.

### Added

- Variants of an enum can hold values: `enum Shape { Circle(number), Rect(number, number), Empty }`, made as `Shape::Circle(2)`. Such an enum can be generic, and moves like a struct (GRAMMAR.md D32, SEMANTICS.md S33).
- Patterns name what they match and take it apart: `n if n > 10 =>`, `(0, y) =>`, `Shape::Circle(r) =>`, `Point { x, .. } =>`, nested as deep as needed, in a `match` and in a `let` (GRAMMAR.md D33, SEMANTICS.md S34).
- `if let p = x { … } else { … }`, `while let p = x { … }` and `let p = x else { … };` (GRAMMAR.md D34).
- `Option<T>` and `Result<T, E>`, for values that may be missing (SEMANTICS.md S35).
- `print(f"{n} items")` puts values between the text (GRAMMAR.md D35, SEMANTICS.md S36).
- Constants can be arrays, tuples, structs and enums with values, `const COSTS = [5, 7, 11];`, and the results of functions, which run while compiling: `const PRIMES = primes();` (SEMANTICS.md S21).
- `impl Tank { const MAX = 100; }` gives a type constants, `Tank::MAX` (GRAMMAR.md D36).
- `==` and `!=` compare structs, tuples, arrays and enums with values, part by part (SEMANTICS.md S5).
- Fields can have defaults, `struct Style { size: number = 8 }`, and `Style { bold: true, ..plain }` takes the other fields from `plain` (GRAMMAR.md D37, SEMANTICS.md S37).
- `loop { … }` runs until a `break`, and `break value;` gives it a value: `let n = loop { … break n; … };` (GRAMMAR.md D39, SEMANTICS.md S39). `loop` is still a name anywhere else.
- `(a, b) = (b, a);` assigns several places at once (GRAMMAR.md D38, SEMANTICS.md S38).
- Arguments can be named: `aim(3, fire: true)` (GRAMMAR.md D40, SEMANTICS.md S40).
- `a..b` is a value of the type `Range`, and `a[1..4]` copies a part of an array (GRAMMAR.md D43).
- Traits say which functions a type must have: `trait Shape { func area(&self) -> number; }`, `impl Shape for Square { … }`, `func f<T: Shape>(x: &T)`. A trait can write functions out for all its types, and `Self` is the type of an `impl` block (GRAMMAR.md D44, SEMANTICS.md S43).
- `impl number { … }`, `impl Array<T, N> { … }` and the like give built-in types functions (SEMANTICS.md S44).
- `+`, `-`, `*`, `/`, `%`, `<` and the like work on a program's types that have a method for them, such as `add` or `compare` (SEMANTICS.md S45).
- `for x in e` goes over any type with a method `next(&mut self) -> Option<T>` (SEMANTICS.md S46).
- `let double = |x: number| x * 2;` keeps a closure, or a function by its name, in a variable (SEMANTICS.md S47).
- Functions can give functions: `func adder(n: number) -> func(number) -> number { |x| x + n }` (SEMANTICS.md S48).
- Arrays take content and enums as indices, `stock[@copper]`, `names[Mode::Idle]`, and a type as their length: `Array<number, Item>` has an element for each item (SEMANTICS.md S49).
- Functions that sense, or that command the unit they are given, move to helper processors where a program doesn't fit otherwise, so `processors { hyper: 2 }` helps programs that are mostly unit code (CALLS.md C7, C8).
- For a program with `processors { … }`, `mist` shows which processors and blocks to link to the main one, in which order, and which file goes where (CALLS.md C8).
- `Map<K, V, CAP>` keeps values by keys of any type that `==` compares: `seen.set(unit, 3)`, `seen.get_or(unit, 0)` (SEMANTICS.md S50).
- Recursive functions can take, keep and return arrays of their own: `sum(&rest, n - 1)` (STORAGE.md M11, CALLS.md §6). Such programs were rejected.
- `return`, `break` and `continue` can stand where a value does, such as `Option::None => return 0,` in a `match` (GRAMMAR.md D45). At the end of a block they need no `;`.
- `for (a, b) in pairs`, `func f((x, y): (number, number))` and `|_, (a, b)| a + b` take apart what they are given, and `let _ = f();` drops a value (GRAMMAR.md D33).
- Lengths in types can be calculated: `Array<number, N * 2 + 1>` (GRAMMAR.md D27).
- `link`, `expose`, `remote` and `processors` are names anywhere but where they start a declaration, as `type` is (GRAMMAR.md D46).
- The syntax errors of a file are reported together, not only the first (SEMANTICS.md S15).
- `type Route = Array<Point, 3>;` gives a type another name, which may be generic and exported (GRAMMAR.md D42).
- A function can be declared in another, for that one's use only (GRAMMAR.md D41).
- `[e; N]` repeats arrays and structs too: `[[0; 3]; 3]` (SEMANTICS.md S8).
- Blocks have no `then` or `do` before them any more: `if ready { … }`, `while n > 0 { … }`, `for x in items { … }` (GRAMMAR.md D31). **Breaking:** take the two words out of programs. They aren't keywords now. A struct literal in the header of an `if`, `while` or `for` needs parentheses, as in a `match`: `if (P { x: 1 }).is_ok() { … }`.
- Errors say what to write instead for `7 // 2`, `a //= 2`, `@links-1`, `elif`, `var`, `f<number>(…)` and `s.f<number>(…)`, a reference used as a value, and an `if` or a block at the start of a statement whose value goes on with an operator. The language server fixes them where the fix is clear. Where `7 // 2` compiles as `7`, it is a warning.
- Errors also say what to write for `do { … }`, `switch`, `use`, `pub`, a comment after `#`, `func f(): T`, `let mut (a, b)`, `a == not b`, `0 => x = 2,` in a `match`, `if let p = x and c`, `f"{a // b}"`, and a label that no loop has.
- A guide to the language and the game, `docs/guide`, with an index of all documents, `docs/README.md`, and `CONTRIBUTING.md`. The tests compile its programs and compare what they print.
- A plugin for JetBrains IDEs, `editors/jetbrains`: syntax colors, folding and indentation, everything that `mist lsp` gives, and actions that compile a program and copy its MLOG or show it beside the program.
- An extension for Zed, `editors/zed`: a Tree-sitter grammar for syntax colors, outline and indentation, and everything that `mist lsp` gives.
- `mist lsp` completes a line on Enter, in an editor that formats while typing: a statement gets its `;`, and a header such as `if ready` its `{ … }` (LSP.md L10).
- `mist lsp` completes the path of an `import`: modules, folders and `..`, one part at a time (LSP.md L5).
- `&` borrows a temporary value, not only a place, so calls that take references nest: `length(&sub(&a, &b))`, `f(&1)`. `&mut` still needs a place (SEMANTICS.md S11).
- `!` is another way to write `not`: `if !ready`. It binds as tightly as `-`, so `!a == b` is `(!a) == b` (GRAMMAR.md D9).
- `a && b` and `a || b` are errors that say to use `and` and `or` (GRAMMAR.md D9).
- `const LIMIT = 50;` names a value that is known when the program is compiled. Every function sees it, it costs nothing at run time, and it can be an array's length (`[0; N]`, `Array<number, N>`) or a `match` pattern (GRAMMAR.md D19, SEMANTICS.md S21). **Breaking:** `const` is now a keyword.
- `**=`, `<<=`, `>>=`, `&=`, `^=` and `|=` (GRAMMAR.md D10).
- `Position { x, y: 2 }` takes the field `x` from the variable `x` (GRAMMAR.md D21).
- `a.len` is the number of elements of an array, known when the program is compiled (SEMANTICS.md S22).
- `for i in 0..=9` includes the last number, and `step` says how far to go: `for i in 9..=0 step -1` counts down (GRAMMAR.md D13, SEMANTICS.md S23). **Breaking:** a range of constants that counts the wrong way, such as `3..0`, is now an error; it never ran.
- `for i, x in a` gives the index of each element too (GRAMMAR.md D13).
- `for` goes over arrays of structs and of arrays. Each element is read in place, without a copy (SEMANTICS.md S17).
- `outer: for …` names a loop, for `break outer;` and `continue outer;` (GRAMMAR.md D22).
- `print` takes several values: `print(name, ": ", count);` (SEMANTICS.md S13).
- `copy(&p)` copies a struct or an array, which using `p` by value would move (SEMANTICS.md S24). **Breaking:** a program's own function can't be called `copy`.
- A variant of an enum may say which number stands for it, `Mine = 1`, and `number(e)` gives the number of a variant or a `bool`, at no cost (GRAMMAR.md D23, SEMANTICS.md S25). **Breaking:** a program's own function can't be called `number`.
- `impl Position { func length(&self) -> number { … } }` gives a struct or an enum functions of its own: `p.length()` calls a method, which borrows `p` by itself, and `Position::new(1, 2)` a function without `self` (GRAMMAR.md D24, SEMANTICS.md S26). **Breaking:** `impl` is now a keyword.
- `func wait_for(x: number, steps: number = 10)`: a call may leave out the last arguments, if their parameters have a value (GRAMMAR.md D25, SEMANTICS.md S27).
- Tuples group values without a struct: `func f() -> (number, bool) { (1, true) }`, `t.0`, and `let (a, b) = f();` (GRAMMAR.md D26, SEMANTICS.md S28).
- `processors { main: world }` compiles a program for a world processor, which can also change blocks and rules, make units, bullets, waves, explosions and effects, show messages and markers, move the camera, play sounds and find a team's units and buildings (MINDUSTRY.md W10). **Breaking:** a program's own type can't be called `StatusEffect`, `Weather`, `Sound`, `MessageKind`, `WorldRule`, `WorldSwitch`, `TeamRule`, `EffectKind` or `MarkerKind`.
- `@air`, the floors, ores and other blocks of the map are constants, for `get_floor` and the like (MINDUSTRY.md §5.4).
- Functions and structs can be generic, over types and numbers: `struct Stack<T, const N> { items: Array<T, N>, len: number }`, `func largest<T>(a: T, b: T) -> T`. What a parameter stands for follows from the arguments or the result, or is written `largest::<number>(1, 2)` (GRAMMAR.md D27, SEMANTICS.md S29).
- A program can have several files: `import shapes;` gives what `shapes.mist` marks with `export`, as `shapes::area(…)` and `shapes::Point`. `import ../common/shapes as other;` takes a file of another folder, by its path from the folder of the program, and gives it another name (GRAMMAR.md D28, SEMANTICS.md S30). **Breaking:** `import` is a keyword.
- `Vec<T, CAP>` holds up to `CAP` elements: `let mut v: Vec<number, 8> = Vec::new(); v.push(1);`, with `pop`, `insert`, `remove`, `contains` and more, `v[i]`, `v.len` and `for x in v`. An index past its length stops the program, like one past the end of an array (SEMANTICS.md S31). **Breaking:** a program's own type can't be called `Vec`.
- Functions can take functions: `func each(v: &Vec<number, 8>, f: func(number))` is called with a closure, `each(&v, |x| { total += x; })`, which may use and change the variables around it, or with the name of a function. It costs nothing at run time (GRAMMAR.md D29, SEMANTICS.md S32).
- `match` takes ranges (`..0`, `1..5`, `1..=5`, `10..`), alternatives (`1 | 2 =>`, `State::Idle | State::Done =>`) and conditions (`3 if ready =>`). Ranges that cover every number need no `_` (GRAMMAR.md D14, SEMANTICS.md S14).
- More of the game (MINDUSTRY.md §2, §3). **Breaking:** a program's own function can't have the name of a new one, nor its struct be called `Rgba` or its enum `TextAlign`:
  - `configure` takes a liquid, a kind of unit, a block, a building or `null`, not only an item. `config_item()`, `ammo_item()`, `payload_unit()` and the like tell what a building is set to, fires and carries, and `set_color` colors an illuminator.
  - Units can `build_with` a setting, `deconstruct`, `auto_pathfind`, `enter_payload`, `clear_item`, `locate_spawn` and `get_floor`.
  - `sensor` takes an item in a variable, a kind of unit or a block, and 24 more properties, such as `@shield` and `@controller`. It works on content too: `@router.sensor(@copper)` is what a router costs (W9).
  - `lookup_item(i)` and the like go over all content by index.
  - `draw_print`, `draw_image`, `draw_poly_outline`, `draw_translate`, `draw_scale`, `draw_rotate` and `draw_reset`; colors as one number, with `pack_color`, `unpack_color` and `draw_color_packed`; `print_char`.
  - `stop()` ends the program for good.
- `round`, `sign`, `mod_floor`, `angle_diff`, `log_base` and `noise` (SEMANTICS.md S18).
- Items, liquids, kinds of unit, blocks and teams can be `null`, as what the game gives for them can: `chest.sensor(@firstItem) == null` (SEMANTICS.md S19).
- `make install` compiles and installs `mist`, and `make uninstall` removes it.
- `mist --docs` says under each error where the docs give the rule it is about, and `mist explain S17` prints that rule. An editor shows the rule as the error's code, with a link (SEMANTICS.md S15, LSP.md L2).
- `MarkerKind::Light` marks with a light, and `locate_building` finds `BlockGroup::Drill` and `BlockGroup::Shield` (MINDUSTRY.md W4, W10).
- `sensor` takes `@pingText`, `@bulletTime`, `@bulletLifetime`, and, on a world processor, `@cameraX`, `@cameraY`, `@cameraWidth` and `@cameraHeight` (MINDUSTRY.md W3, W10).

### Changed

- The main processor goes on with loops, branches, prints and unit commands while a helper runs, and waits only where the result is needed. Programs that used no helper for this reason now do: one with a loop after the call takes 987 ticks instead of 1,257 (CALLS.md C13).
- Loops that only calculate can run on helper processors without a function around them (CALLS.md C14).
- **Breaking:** `break x;` in a `loop` is an error where `x` is both a label and a variable. It meant the label. Write `break (x);` for the value, or give the label another name (GRAMMAR.md D22, D39).
- `mist::CompileError::Syntax` holds a list of errors.
- **Breaking:** `#[parallel(logic = 4)]` is now a declaration, `processors { logic: 4 }`. Processors of several kinds are named, `processors { main: hyper, processor1: logic, processor2: micro }`, so it no longer depends on the order they are linked in which is which, and the main one can be of any kind. The error for the old form gives the line to write. `processors` is a keyword, and `#[…]` is kept for attributes of declarations, as in Rust (GRAMMAR.md D17, D30, CALLS.md C8).
- **Breaking:** `export job: number;` is now `expose job: number;`: it exposes a variable to other processors. `export` is kept for modules, and using it is an error that names `expose` (GRAMMAR.md D20, MINDUSTRY.md W6).
- Everything that constants decide runs while compiling, up to 1,000,000 instructions: loops that fill and read arrays, and calls, recursive ones too. `print(fib(15))` is one instruction, and `examples/08_primes.mist` two, from 45,591 (OPTIMIZE.md O24).
- Recursion runs fewer instructions. A function that calls itself in one place, such as `n * fact(n - 1)`, becomes two loops without a stack, 3 to 5 times faster and as deep as it likes; one that never ends then goes on forever, where it stopped on a full stack (CALLS.md C11). In others, `n` comes back from `n - 1` instead of from the stack: 8% to 41% fewer instructions where a function calls itself twice or more (C10).
- What a recursive function keeps on the stack is written once and read once, also across several calls, and the stack pointer moves only to slots that are used: up to 30% fewer instructions in recursions that call themselves twice or more, and never more in the programs measured (CALLS.md C12, CODEGEN.md G18).
- Loops that go through an array with two indices, or compare neighbours, read each element once where a lap before already had it: `two-sum`, `selection-sort` and `insertion-sort` run 11 to 19% fewer instructions (OPTIMIZE.md O26).
- The compiler tries each program it may choose for a while, on made-up inputs, to see which of its lines run most. So it chooses better where that depends on what arrays hold: `priority-queue` runs 29% fewer instructions, `vending-machine` 15% and `coin-change` 13%. Programs that mostly read sensors gain little (CODEGEN.md G11).
- Programs that control units and buildings run fewer instructions: where a building is and what it is are sensed once (OPTIMIZE.md O25), a test that changes nothing goes, as in a `match` on a grade that an `if` chain gave (O9), and the bound unit isn't copied after an `if` or in a loop (MINDUSTRY.md W5).
- An index that is out of range and calculated from numbers alone, such as `a[2 + 1]` for an array of 3, is an error when the program is compiled, as `a[3]` was (SEMANTICS.md S21).

### Removed

- **Breaking:** the choice of the game's version, with `--version v8` or `146`, and the content of v7. Mist targets v8, build 160 or later (STORAGE.md M5). `mist --version` now prints the version of `mist`.
- **Breaking:** `--memory-numbers-only`, for the memory of builds before 160. Memory blocks keep any value (STORAGE.md §8.4).
- **Breaking:** the build guard, a first line with `@blockCount` that made programs wait on builds before 160. Those builds aren't supported, and programs run an instruction or more less without it (CODEGEN.md G9).
- **Breaking:** `@command-center`, a retired block that the game has no variable for: it read `null`. `lookup_block` still finds it (MINDUSTRY.md §5.3).

### Fixed

- A loop of more than about 25 laps with an `if` in it, whose result nothing uses, crashed the compiler: "no fixed point after 50 rounds" (OPTIMIZE.md §3).
- Where a helper processor stops the program, nothing that comes after the call shows any more, as on one processor. A `print_flush` could run before the wait for the helper (CALLS.md C7).
- `P { … }` for a generic name of a type that has none itself, such as `type P<T> = (T, T);`, is an error. It crashed the compiler, and `mist lsp` showed only an internal error (GRAMMAR.md D42).
- A constant whose function computes very large or very small numbers, such as `1e200`, is worked out as soon as any other. Each step took 4 milliseconds, so a thousand of them took seconds, and a loop without an end over an hour (SEMANTICS.md S21).
- A default that needs itself, such as `struct P { a: number = P { }.a }`, is an error. It overflowed the stack, which ended the compiler or the language server (SEMANTICS.md S21).
- Long chains of tests, such as a `match` with 2,000 arms or an `and` of 4,000 terms, are compiled or rejected in seconds. They took up to 42, for the square of their length.
- `mist` and `mist lsp` have room on the stack for the deepest code that the language allows. Constants from functions with many nested blocks that call themselves overflowed it, which ended the compiler or the server (SEMANTICS.md S21).
- The condition of a `while` runs before each lap, so moving a variable there, as in `while f(a) { … }`, is an error unless the body gives it a new value, and so is giving an immutable variable its value there. Such programs compiled, and could read a value that was gone (SEMANTICS.md S10, S12).
- `mist lsp` doesn't fail on a trait whose declaration is unfinished.
- `mist lsp` shows the defaults of a generic function's parameters as they are written, `b: number = 1 + 2 * K`, not as `(+ 1 (* 2 K))`.
- The JetBrains plugin shows the size of a program that has warnings, not a line of the program that has "of" in it.
- Programs with a long chain of small integers, such as a loop of 300 laps that is unrolled, compile soon: finding what one read of a string can stand for took time for the cube of its length (OPTIMIZE.md O15). One of 996 lines took 15 seconds, and takes 0.1.
- `impl X<T>` for a type `X` that isn't declared yet, or has no type parameters, crashed the compiler where one of its functions was called, and `mist lsp` showed only an internal error.
- A long array no longer takes time and memory for the square of its length: 100,000 elements took 1.5 GB. One with more, counting those of the arrays in it, is an error (SEMANTICS.md §2.2); a length such as `99999999` ended the compiler.
- A constant whose function copies large arrays could compile for hours: a copy now takes steps by its length (SEMANTICS.md S21).
- A function that a constant calls could give it another value than it gives the program (SEMANTICS.md S21): a number parameter such as `N` was the program's constant `N`, if there was one, a default was worked out with the variables of the caller, and the indices in `f(&mut a[next(&mut i)])` ran twice, or from right to left. `f::<3>()` and `Buf::<3>::new()` now work in constants too.
- A recursive function beside arrays often stopped at its first calls: the arrays took the largest content categories, and left the stack 11 slots. They now leave it the largest one that they can, and the compiler warns where the stack still holds fewer than 8 calls inside each other (CALLS.md C6).
- `let v: number = loop { stop(); };` crashed the compiler, as did any typed `let` of a `loop` that never gives a value.
- What follows a `let` or an assignment whose value always leaves, as in `let v = { return 1; }; 3`, is reported as unreachable (SEMANTICS.md §3.3).
- A recursive function that lent a local array to a function which called it again got wrong values in it: the inner call wrote over the array of the outer one, without an error.
- Recursion saves fewer arrays: not one that is made anew before it is read (CALLS.md §6).
- `print(u); let t = rand(9); print(t);` in a `ubind … as u` block printed the unit, not the number: a value such as `rand(9)` or `@time`, put in the variable of a unit that nothing reads any more, was read as the bound unit (MINDUSTRY.md W5).
- The carets under an error line up after characters that aren't one column wide, such as `日`, an emoji, or a tab inside what is underlined. Control characters in the source line are shown, not sent to the terminal.
- The estimate of how often lines run (CODEGEN.md G11) guesses the unknown bound of a loop, not its laps. It took a loop whose body is repeated for five times the work, and often picked the slower program.
- `mist-bench emulate` says which line of an MLOG file it can't run, and why; it crashed.
- Showing many errors no longer takes time that grows with the square of the file's length.
- An array used by value keeps its elements when later code in the same expression changes the variable it came from, as in `f(v, { v = [7, 8]; 0 })`, `f(&mut v, v)` or `for x in { v }` (IR.md §4.3).
- `sensor(@health)` on something that has an error, or can't be sensed, no longer also reports `@health` (SEMANTICS.md S15).
- A missing `&`, as in `f(p)` for `f(&p)`, no longer also reports the next use of `p` as a use after a move (SEMANTICS.md S15).

## [0.2.0] - 2026-12-24

The compiler is now written in Rust, has a language server, and generates programs that run fewer instructions. Four changes below are marked **Breaking**.

### Added

- `unsafe { … }` blocks, in which array indices aren't checked at run time (GRAMMAR.md D18, SEMANTICS.md S20). **Breaking:** `unsafe` is now a keyword.
- `--unsafe` compiles the whole program as if it were inside an `unsafe` block, functions included (SEMANTICS.md S20).
- Bounds checks are proven one side at a time (OPTIMIZE.md O20), accesses to larger arrays can go through jump tables that check the bounds for nothing (STORAGE.md M10), `select` replaces jumps that only choose a value (CODEGEN.md G17), and a program that fills the processor is compared at several speed levels (DECISIONS.md V8).
- Copies of a value into a temporary are read through past jumps, not only along a straight run of lines, and a `select` whose two ways give the same value is a `set` (CODEGEN.md G10, G17).
- Arrays that share a content category are placed one after another, the one used most first, where its index needs no arithmetic; the others find theirs with one `read` of a constant string. They fit when their sizes add up to the category's (STORAGE.md §5.3).
- The game's other built-in variables: `@mapw`, `@maph`, `@waveNumber`, `@waveTime`, `@blockCount`, `@unitCount`, `@itemCount`, `@liquidCount`, and the math constants `@pi`, `@e`, `@degToRad` and `@radToDeg` (SEMANTICS.md S4).
- `mist lsp`, a language server: errors as you type, hover, go to definition, references, renaming, an outline, completion and signature help (LSP.md).
- `mist lsp` describes names on hover, in completion and in signature help: your own by the `//` comment at their declaration, built-in ones by a sentence or two. Completion puts the likeliest names first, and block keywords bring their construct (LSP.md L5, L7).
- `mist lsp` gives inlay hints, the types of `let` and `for` variables and the names of parameters, and semantic tokens, which colour names by what the checker resolved (LSP.md L8, L9).

### Changed

- `mist` is one native binary with nothing else to install, and compiles faster: `examples/08_primes.mist` takes 1.7 seconds, from 10. Install it with `cargo install --path crates/mist-cli`; `mist lsp` is always included.
- **Breaking:** built-ins whose names misled or didn't follow one style are renamed; an old name is an error that gives the new one (MINDUSTRY.md W8, SEMANTICS.md S13, S18).
  - Functions: `getlink` → `get_link`, `draw_line_rect` → `draw_rect_outline`, `idiv` → `div_floor`, `len` → `hypot`.
  - `Building`: `printflush` → `print_flush`, `drawflush` → `draw_flush`, `enable` → `set_enabled`, `shoot` → `aim`, `shoot_at` → `aim_unit`.
  - `Unit`: `target` → `aim`, `target_unit` → `aim_unit`, `item_drop` → `drop_item`, `item_take` → `take_item`, `pay_drop` → `drop_payload`, `pay_take(true)` → `take_unit()`, `pay_take(false)` → `take_building()`, `flag` → `set_flag`.
  - Enums: `Target` → `UnitFilter`, `Group` → `BlockGroup`. `radar`'s `Sort` and order are one `Pick`: `Sort::Distance, 1` → `Pick::Nearest`. The order can no longer be computed at run time (MINDUSTRY.md W4).
- **Breaking:** `u.locate(group, enemy)` is renamed `u.locate_building` and returns a `Spot` (`found`, `x`, `y`, `building`) instead of a `Building`, so it finds buildings at any distance. `building` is the building itself, or `null` for another team's that is far from the unit (MINDUSTRY.md §2.2).
- The estimate of how often lines run, which chooses among programs, guesses what values are likely to be: it is off by a factor of 2.4 on average, from 8.5. Most programs run as many instructions as before; `examples/08_primes.mist` runs 3.5% fewer (CODEGEN.md G11).
- Loops run fewer instructions: one test serves several laps of a counted loop, loops that shift their values copy nothing, and loops on constants run while compiling (OPTIMIZE.md O19, O21, O24).
- Branches and operations that ranges and remainders settle are folded, and values are computed only on the paths that use them (OPTIMIZE.md O22, O23).
- The blocks of a loop can be laid out together, more prints merge into one template, and operations made already are reused (CODEGEN.md G4, G10).
- Declarations of keyed names go after the program, where they cost nothing; `--declare-first` puts them first, as before (CODEGEN.md G7).

### Removed

- **Breaking:** the Python package. Uninstall it before you install the new `mist`.

### Fixed

- Arithmetic, `sensor(@team)`, `get_block`, `locate` and a `match` on content give what the game gives in cases where they didn't, such as objects read as numbers and results without a unit (OPTIMIZE.md O9, O10, MINDUSTRY.md W3, §5.4, CODEGEN.md G4).
- Two functions on the same helper processor could run in the wrong order: the second was called before the first one's result was read, and the results were mixed up (CALLS.md C7).
- A store could be dropped as already overwritten when the later one wrote another element: an index passed on by a copy kept its old name, and a loop stepping by a fraction was taken to fill the whole array (OPTIMIZE.md).
- `@this.print_flush()` crashed the compiler.
- A program that loops forever was compiled by wrong estimates of how often its lines run: the longer the loop's body, the fewer times it was taken to run. Of 124 programs put in a `while true`, 16 now run fewer instructions a round (`bellman-ford` 71% fewer), 105 the same and 3 run more (CODEGEN.md G11).
- Compiling a program that compares a built-in such as `@unit` with a variable just set to `null` could take many minutes: the line-level cleanup repeated up to its pass limit without changing anything (CODEGEN.md G10).

## [0.1.0] - 2026-12-13

The first release: a compiler from Mist to Mindustry Logic (MLOG), targeting build 160.

### Language

- Static types, `let` bindings, functions, references (copy-in/copy-out, with borrow rules), structs, enums, `match`, `for` loops and arrays, including array literals (DOCS.md, GRAMMAR.md).
- Checker diagnostics rendered as rustc does, reporting every error without cascades (SEMANTICS.md S15); definite assignment and moves (S10).
- Mindustry integration: links, typed methods on `Building` and `Unit`, sensing, `radar`, `locate`, `getBlock`, `build`, unit binding with `ubind t as u { }`, and math functions (MINDUSTRY.md).
- Processor communication: exported variables (`export name: T;`) and remote processors (`remote w = processor2 { x: T }`) (MINDUSTRY.md W6, W7).
- `#[parallel(micro, logic, hyper)]` runs functions on helper processors (GRAMMAR.md D17, CALLS.md C7, C8).

### Compiler

- Pipeline: SSA IR with a reference interpreter that follows MLOG's numeric semantics (IR.md); SCCP, GVN, load/store elimination, range analysis, LICM, strength reduction, unrolling and DCE (OPTIMIZE.md).
- Inlining, recursive tail calls as loops, and a stack for recursion in a memory block (`--stack`) or in keyed variables, with overflow checks left out when the depth is proved bounded (CALLS.md).
- Array storage chosen per array by a cost model of instructions executed: variables, memory blocks, keyed variables, packed `bool` words, hybrid tables, arrays spanning blocks, constant strings and jump tables for small arrays (STORAGE.md M1–M9).
- Code generation with tail duplication chosen by a beam search over a static frequency estimate, one `read @counter` for `match`es and `if` chains, and a build guard for programs that rely on build 160 (CODEGEN.md G4, G9–G11).
- Several speed levels compiled on threads, keeping the fastest program that fits in 1,000 instructions (DECISIONS.md V8).
- The `mist` command: `mist file.mist [-o out.mlog] [--memory cell1 …] [--stack bank1] [--version v8] [--pack] [--prefer-size] [--tables full|hybrid|both] [--memory-numbers-only] [--declare-unreached] [--no-speed-trades] [--report] [--color auto|always|never]`.
- An MLOG emulator that checks generated programs, linked processors included, against the reference interpreter (CODEGEN.md §9).

### Confirmed in game (build 160)

- Content tables for `item`, `liquid`, `unit` and `block` (STORAGE.md §8.1).
- Memory blocks keep any value, not only numbers (STORAGE.md §8.4).
- Constant strings read with `read`, dispatch with `read @counter`, and control characters surviving the logic editor (STORAGE.md §8.8).
- `read` and `write` reach another processor's variables by name (MINDUSTRY.md §5.2).

[Unreleased]: https://github.com/ThanapatFungpharit/mist/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/ThanapatFungpharit/mist/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/ThanapatFungpharit/mist/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/ThanapatFungpharit/mist/releases/tag/v0.1.0
