# Mist: design and architecture

What Mist is for, what its target can do, and how the compiler turns one into the other. It is for people who work on the compiler or want to know why Mist is as it is. To learn the language, read the [guide](guide/getting-started.md).

This is the overview. The details are in documents of their own, each with numbered decisions that the code cites; [the index](README.md) lists them. Where they say more than this one, they count.

---

## 1. Overview

Mist is a statically typed, expression-oriented language with ownership, made for one target: Mindustry Logic (MLOG), the assembly language of the processors in the game Mindustry.

Its goals, in the order that settles conflicts:

1. **Correct.** The MLOG does what the program says. What the compiler can know to be wrong is an error, and an array index that it can't prove is tested at run time.
2. **Fast.** The program runs as few instructions as possible (§8.1). Nothing else is optimized for its own sake.
3. **Predictable.** The same source gives the same MLOG. An operation of the game is one instruction wherever that is possible, so its cost is visible.
4. **Small.** The language has what programs for a processor need. It isn't a general-purpose language.

---

## 2. Language syntax

The syntax follows Rust, with fewer constructs and with words where they read better (`and`, `or`, `not`). [GRAMMAR.md](GRAMMAR.md) specifies all of it.

### 2.1 Functions

```mist
func calculate(x: number) -> number {
    if x < 0 { return 0; }
    x * 2
}

inline func clamp01(x: number) -> number {
    if x < 0 { 0 } else if x > 1 { 1 } else { x }
}
```

The final expression of a block, without a `;`, is its value. Functions are called by their name. A function can be given to another as an argument, by its name or as a closure (SEMANTICS.md S32), kept in a variable (S47) or returned (S48), as long as the compiler knows which one it is. Recursion is allowed (§7.3).

### 2.2 Variables

`let` declares a variable that doesn't change, `let mut` one that does, and `const` a value that is known when the program is compiled and that every function sees, which may be an array or what a function computes (SEMANTICS.md S9, S21). A function doesn't see the `let`s of the top level (SEMANTICS.md S2).

### 2.3 Visibility

A declaration is visible in all of its file. `export` lets other files use it, through `import` (SEMANTICS.md S30).

### 2.4 Conditional expressions

```mist
let result = if x > 10 { 100 } else { 0 };
```

### 2.5 Loops

`while`, `repeat … until`, and `for … in` over ranges, arrays and lists. A loop may have a label for `break` and `continue` (GRAMMAR.md D13, D22).

### 2.6 Pattern matching

```mist
match state {
    0 => idle(),
    1 | 2 => running(),
    3..10 if ready => waiting(),
    _ => stopped()
}
```

The arms must cover every value, and an arm that can never be taken is an error (SEMANTICS.md S14). Patterns take tuples, structs and variants with values apart and name what is in them, also in `let`, `if let` and `while let` (GRAMMAR.md D33, D34).

---

## 3. Type system

Types are static, and there are no implicit conversions ([SEMANTICS.md](SEMANTICS.md) §2).

### 3.1 Primitive types

| Type | |
|---|---|
| `number` | A 64-bit floating-point number, MLOG's only kind of number |
| `bool` | True or false |
| `str` | Text that never changes |

### 3.2 Mindustry types

`Item`, `Liquid`, `UnitType`, `Block` and `Team` are content, constants such as `@copper`. `Unit` and `Building` are things in the world. Operations are methods of `Unit` and `Building`, so a value can only be used for what it is ([MINDUSTRY.md](MINDUSTRY.md)).

### 3.3 User-defined types

Structs, enums, tuples and `impl` blocks, all of which may be generic. A struct is one MLOG variable for each field, and a variant of an enum is a number, with a variable for each value that a variant holds (SEMANTICS.md S33), so neither costs anything by itself. Each use of a generic function or struct with other types is compiled as one of its own (SEMANTICS.md S29).

---

## 4. Ownership and borrowing

Ownership is checked while compiling and costs nothing at run time ([SEMANTICS.md](SEMANTICS.md) §7, §8).

### 4.1 Ownership

A struct or an array has one owner. Using it by value moves it, and `copy(&value)` copies it where both are needed. Small values, such as numbers and units, are copied.

### 4.2 Immutable borrowing

`&T` reads what it refers to. Several may exist at once, and a temporary value can be borrowed too.

### 4.3 Mutable borrowing

`&mut T` may change what it refers to, which nothing else may refer to in the same call:

```mist
func update(value: &mut number) {
    *value = *value + 1;
}
```

### 4.4 Why borrowing matters

MLOG has no pointers. A reference parameter is compiled as a copy in and a copy out, or as the argument's own variable (§7.3). The rules make sure that nobody can tell: what is lent `&mut` is lent once, and a reference can't outlive its call. They also tell the optimizer which values a call can change, so the rest can stay in variables.

### 4.5 No special output parameters

A function that sets a variable of its caller takes a `&mut`. There is no `out` or `inout`.

---

## 5. Storage model

A program has two kinds of storage: the processor's variables, and memory blocks linked to it.

### 5.1 Processor variables

MLOG's variables are global in the processor, have no types, and there may be as many as a program names. One that was never assigned holds `null`.

Mist's scopes, shadowing and mutability exist in the source only. The compiler gives every value a generated name, such as `_v0`, reuses the names of values that are no longer needed, and never writes a name from the source. So a variable called `copper` can't collide with the variable `copper` of a keyed array (§5.5). Exposed variables (MINDUSTRY.md W6) are the exception, as other processors know them by name.

### 5.2 Fixed-size arrays

`Array<T, N>` says nothing about where the elements are. The compiler chooses a storage for each array from how it is used and what each access would cost (§8.3).

### 5.3 Dynamic collections

There is no heap. `Vec<T, CAP>` is a struct of an array and a length, with the capacity in its type (SEMANTICS.md S31), and `Map<K, V, CAP>` one of two arrays and a length (S50).

### 5.4 Memory blocks

A memory cell holds 64 values, a memory bank 512, at numeric addresses. A block keeps any value (STORAGE.md §8.4). Which blocks are linked depends on the world, so they are given on the command line.

### 5.5 Dynamically keyed processor variables

A processor can read and write its **own** variables by name at run time: `read` and `write` accept `@this` as the block and a string as the address. So an array can live in ordinary variables, with a string to select one, and needs no memory block.

#### Confirmed behavior

The following program has been verified in game:

```mlog
draw scale hello lol 0 255 0 0
write 10 @this "hello"
read result @this "hello"
set kk "lol"
write 67 @this kk
```

Resulting processor variables:

| Variable | Value   |
|----------|---------|
| `hello`  | `10`    |
| `lol`    | `67`    |
| `result` | `10`    |
| `kk`     | `"lol"` |

This establishes that:

1. `write value @this key` stores `value` into the processor variable named by `key`.
2. `read result @this key` loads the processor variable named by `key`.
3. The key may be a string literal (`"hello"`) or a variable holding a string (`kk`), so it can be computed at runtime.
4. Names that appear only as operands of a `draw` instruction (`hello`, `lol`) exist as processor variables that `read`/`write` can reach.

#### Keys must be declared

`read`/`write` on `@this` can only reach variables that already exist. They never create one. A variable exists only if its name appears as an operand somewhere in the program.

This has also been verified in game. In a program where `hello` appears nowhere else:

```mlog
write 67 @this "hello"
```

does nothing. No variable `hello` is created and nothing is stored.

A dynamically keyed array therefore needs every possible key name to appear as an operand somewhere in the code. A `write` to an undeclared key is silently lost, so the compiler must guarantee that every key it can generate has been declared.

#### Keys are names, not positions

Two more behaviors have been verified in game:

1. **A number address does nothing.** With `a`, `b` and `c` declared, `read r @this 0`, `read r @this 1` and `read r @this 2` all give `null`, and `write 99 @this 1` changes no variable. A processor's own variables can only be reached by name, so a dynamically keyed array still needs a string key for each element.
2. **A number literal that MLOG can't parse becomes a variable name.** In `op strictEqual ok r -9223372036854775808`, the last operand is not read as −2⁶³. It names a variable that holds `null`, and a string key reaches it like any other variable:

   ```mlog
   set z -9223372036854775808
   set k "-9223372036854775808"
   write 7 @this k
   read r4 @this k
   ```

   leaves the variable `-9223372036854775808` holding `7` and `r4` holding `7`. Number-looking names don't help build keys, because MLOG can't turn a number into a string at run time. But they are a hazard for code generation: a literal MLOG can't parse doesn't cause an error, it silently reads as `null`. The compiler must only emit number literals in forms MLOG reads as numbers.

#### Declaring variables with a `draw` instruction

A `draw` instruction is a cheap way to declare key names, as it takes up to six. Any variable name written as an operand is defined by the program, but the instruction does not assign it a value. Because MLOG variables are dynamically typed, a variable that exists but has never been assigned holds `null`.

This is the MLOG equivalent of a declaration without initialization:

```mist
let x: bool;
```

In Mist that binding exists but has no value set. In MLOG the corresponding variable exists and holds `null`. That is fine for array storage, because the program writes the real element values before reading them.

In the example above, `draw scale hello lol 0 255 0 0` declares `hello` and `lol` in one instruction. `draw triangle` takes six coordinate operands, so it can declare up to six names in a single instruction:

```mlog
draw triangle copper lead metaglass graphite sand coal
```

The instruction is there for its names, not for drawing. By default the compiler puts it after the end of the program, where it never runs: naming a variable is enough to declare it (CODEGEN.md G7).

#### Deriving keys from an index

MLOG can't build a string such as `"elem" + i`. But `lookup` gives the content with a number, and `sensor` its name:

```text
index -> lookup -> content -> sensor @name -> string key
```

So the variables of such an array are named after content. For an array of *n* elements in the category `item`, they are the names of the items 0 to *n* − 1:

```mlog
draw triangle copper lead metaglass graphite sand coal
lookup item content i
sensor key content @name
write value @this key
read result @this key
```

The names and their order belong to a version of the game, so they are in a data file, `crates/mist/content/v8.txt`, not in the code (STORAGE.md M5).

An array can have as many elements as its category has names: 262 for blocks in v8. It can hold values of any type.

An access is one operation until code generation, so that nothing can come between an index and the key made from it.

#### Sharing a category between arrays

Several arrays can share one `lookup` category by taking one part of it each, one after another. With an array of 100 elements and one of 50:

| Array | Elements  | Content indices |
|-------|-----------|-----------------|
| A     | `0..100`  | 0 to 99         |
| B     | `0..50`   | 100 to 149      |

In general, element `i` of an array whose part starts at index *b*, its **base**, uses content index:

$$
\text{index} = b + i
$$

The arrays fit as long as their sizes add up to at most *N*, the number of entries in the category.

The array at base 0 needs no arithmetic, so that place goes to the array used most at run-time indices. The others cost one extra instruction per access when `i` is only known at runtime: an `op add`, or a `read` of a constant string that holds the content indices, which also truncates the index and checks its bounds. When `i` is a compile-time constant, the compiler folds the mapping away. The compiler counts this cost when it chooses which arrays share a category.

---

## 6. MLOG target specification

What the compiler assumes about the game, build 160 (v8).

### 6.1 Processor limits

| Processor       | Instructions per tick | Instructions per second |
|-----------------|-----------------------|-------------------------|
| Micro Processor | 2                     | 120                     |
| Logic Processor | 8                     | 480                     |
| Hyper Processor | 25                    | 1,500                   |

A program has at most 1,000 instructions, on every kind of processor. More processors hold more: `processors { … }` (GRAMMAR.md D30) lets the compiler move functions to helper processors (CALLS.md C7, C8).

### 6.2 Link range

A micro processor reaches 10 tiles, a logic processor 22 and a hyper processor 42.

### 6.3 Numeric representation

MLOG's numbers are 64-bit floating-point numbers. Whole numbers are exact from −2⁵³ to 2⁵³. Not every number can be written as a literal: MLOG takes one that it can't read for the name of a variable, so the compiler writes only forms that it reads (CODEGEN.md §2.1).

### 6.4 Other constraints

| Feature             | Constraint                                    |
|---------------------|-----------------------------------------------|
| Text buffer         | 400 characters before `printflush`            |
| Message block       | 400 characters, 24 newlines                   |
| Draw buffer         | 256 commands before `drawflush`               |
| Display             | 1,024 commands waiting to be drawn            |
| Logic display       | 80 × 80 pixels                                |
| Large logic display | 176 × 176 pixels                              |
| Unit binding        | One `@unit` per processor                     |

- What goes past a buffer is lost without an error.
- Past the last line, or at `end`, a program starts over and its variables keep their values. Editing the code resets them.
- Control flow is jumps to lines and writes to `@counter`. There are no calls, scopes, arrays or operations on strings.
- Taking, dropping and building by units has cooldowns.

[MINDUSTRY.md §5.3](MINDUSTRY.md#53-checked-against-the-games-source) lists what was checked against the game's source, and [STORAGE.md §8](STORAGE.md#8-behaviors-tested-in-game) what was tested in the game.

---

## 7. Compiler architecture

The compiler is a library, the crate `mist`, with one function to call: `mist::compile(source, &Options)`.

| Crate | |
|---|---|
| `crates/mist` | The compiler |
| `crates/mist-cli` | The command `mist` |
| `crates/mist-lsp` | The language server, which uses the compiler's parser and checker |
| `crates/mist-vm` | A reference interpreter for the IR, an emulator for MLOG, and the model of the game's world that both act on. For tests and measuring only |
| `crates/mist-bench` | Tools to run and measure programs |

### 7.1 Compilation pipeline

| Step | Stage | Module of `mist` | Specified in |
|---|---|---|---|
| 1–3 | Read the file and its modules, split it into tokens, parse it into a syntax tree | `syntax` | GRAMMAR.md |
| 4–5 | Resolve names; check types, places and borrows | `semantics::checker` | SEMANTICS.md |
| 6 | Check initialization and moves | `semantics::flow` | SEMANTICS.md §6, §8 |
| 7 | Lower the tree to the IR | `ir::lower` | IR.md |
| 8 | Optimize the IR | `opt` | OPTIMIZE.md |
| 9 | Inline and unroll, as far as the speed level allows, and optimize again; choose a storage for each array; plan the calls that are left | `calls`, `storage` | CALLS.md, STORAGE.md |
| 10 | Write MLOG | `codegen::emit` | CODEGEN.md |
| 11 | Optimize the MLOG, line by line, and duplicate paths where that saves jumps | `codegen::post` | CODEGEN.md §6.1 |
| 12 | Count lines, report, resolve labels to line numbers | `codegen` | CODEGEN.md §7 |

`driver` runs them. Steps 9 to 12 run several times, for up to eight **speed levels**, which allow less and less code to be added for speed. The fastest level whose program fits 1,000 lines is kept, and where a program nearly fills the processor, two more levels are compared with it by an estimate of the instructions that each runs (DECISIONS.md V8, CODEGEN.md G11). With helper processors, functions are first placed on processors, and each helper's program is compiled the same way.

Independent work, such as the levels, runs on threads. Results are collected in the order of the input, so the output never depends on timing.

`analysis` holds what only reads the IR, such as ranges and frequencies, and `mlog` the values and arithmetic of MLOG, which the optimizer, the interpreter and the emulator share.

### 7.2 Intermediate representation

The IR is a control-flow graph in SSA form, with block parameters. It keeps open what later stages decide: a call says nothing about how it is made, an array nothing about where it is, and an operation of the game is one instruction ([IR.md](IR.md)).

### 7.3 Functions and calling conventions

MLOG has no instruction for calls. The only way back to a caller is to write a line number to `@counter`. Each function is compiled in one of three ways:

| Strategy        | Used for                                         | Cost                                                                 |
|-----------------|--------------------------------------------------|----------------------------------------------------------------------|
| Inline          | `inline` functions, and others while the program fits | The body at every call; nothing for the call itself |
| Call by address | Other functions that aren't recursive | The body once; 2 instructions for each call, 1 for each return, and copies of arguments |
| Stack           | Recursive functions                              | As by address, and saving what is still needed around recursive calls |

#### Inline

The body is substituted at the call site, and parameters are replaced by the argument values. A `return` inside the body becomes a jump to the end of that copy, or disappears if it is already last. Constant arguments can then be folded into the body.

A function marked `inline` is always inlined. It is a compile error to mark a recursive function `inline`.

#### Call by address

Each function gets a **static frame**: fixed, compiler-generated variables for its parameters, its locals, its result, and its return address. This is safe because a non-recursive function can never have two active calls at the same time.

To call, the caller copies the arguments into the frame, stores the line number to return to, and jumps to the function. To return, the function writes that line number into `@counter`.

```mist
func square(x: number) -> number {
    x * x
}

let a = square(3);
let b = square(a);
```

```mlog
set square_x 3
set square_ret 3
jump 9 always
set a square_result
set square_x a
set square_ret 7
jump 9 always
set b square_result
end
op mul square_result square_x square_x
set @counter square_ret
```

Lines 0–2 and 4–6 are the two calls, and lines 9–10 are the function body and its return. (Variable names here are readable for illustration. Real generated names follow §5.1.)

Further rules:

- **Tail calls.** When a function's last action is calling another function, the caller passes on its own return address (`set g_ret f_ret`) and jumps. The callee then returns directly to the original caller.
- **Reference parameters use copy-in / copy-out.** A `&T` argument is copied into the frame. A `&mut T` argument is copied in before the call and copied back out afterward. This is equivalent to passing a reference because the borrowing rules (§4) guarantee that nothing else reads or writes the referenced value during the call, so nobody can tell copying from aliasing. If the argument is an element of a dynamically keyed array, its key is computed once and reused for the copy back. The key is computed where the argument appears, but the value is copied in only after every argument has been evaluated, so an argument that writes a borrowed place, such as `f(&mut x, g(&mut x))` or `f(&x, { x = 5; 0 })`, is seen by the callee just as it would be through a real reference. A borrowed temporary value, as in `f(&g(x))`, is passed as it is: it has no place that another argument could write.
- **Structs** are passed and returned as one variable per field.

#### Stack

A function is **recursive** if it is part of a cycle in the call graph, including mutual recursion. Recursive functions still use static frames and return addresses. The difference is at call sites that can re-enter a function that is still active, meaning calls to a function in the same cycle.

At those call sites, the caller writes every value it still needs after the call onto a stack, then reads them back afterward. That includes its return address and any parameters and locals that are still live. Only live values are saved:

- A recursive call in tail position saves nothing and compiles to a loop.
- A call from a recursive function to a non-recursive function uses plain call by address with no stack traffic.
- A parameter that every call in the cycle passes on unchanged, such as a modulus or a limit, keeps its value and is not saved (CALLS.md C9). One that steps, as in `fib(n - 1)`, is undone instead (C10).
- A value needed after several calls is written once, before the first, and read once, when it is needed (C12).
- A function that calls itself in only one place, such as a factorial, becomes two loops and needs no stack, where what follows the call can be computed from its parameters (C11).

Each value written or read costs about 2 instructions: one to move the stack pointer and one for the `write` or `read`.

**Stack storage.** The stack is an array plus a stack-pointer variable, stored using the strategies in §5:

| Stack given                                 | Storage                                   |
|---------------------------------------------|-------------------------------------------|
| A memory block (`--stack`)                  | Memory Cell (depth 64) or Memory Bank (depth 512), for values of any type |
| None                                        | Dynamically keyed processor variables (§5.5) |

Memory block names (`cell1`, `bank1`) depend on how the processor is linked in the world, so the memory block for the stack is given as a compiler option, for example `--stack cell1`. If a program needs a stack and no usable storage is available, compilation fails with an error that names the recursive functions.

**Overflow.** Writing past the end of a memory block does not raise an error in MLOG. If the compiler can prove that recursion depth stays within the stack's capacity, it emits no check. Otherwise it checks before it writes and executes `stop` on overflow, so the failure is visible instead of silently corrupting data.

#### Choosing a strategy

1. Build the call graph and find its cycles. Functions in a cycle use the stack. If one of them is marked `inline`, report an error.
2. Inline every function marked `inline`.
3. Inline every remaining non-recursive function where inlining is no worse in both program size and executed instructions. This holds when the function is called from only one place, or when its body is no bigger than the call overhead. For a body of *B* instructions with *p* argument copies, called from *k* places, that means:

   $$
   k \cdot B \leq B + 1 + k \cdot (p + 2)
   $$

4. Compile every other function by return address.

These are the rules for the smallest program. As speed is the goal (§8.1), the compiler first inlines every function that isn't recursive, and falls back to them only when no faster program fits (CALLS.md C2).

### 7.4 Code generation

Code generation writes the optimized IR as MLOG, resolves values to variables and labels to lines, and declares the names of keyed arrays. It fails if the program has more than 1,000 lines, with a report of the largest functions ([CODEGEN.md](CODEGEN.md)).

### 7.5 Editor support

`mist lsp` is a language server on top of the compiler's own parser and checker, so an editor reports what `mist` would ([LSP.md](LSP.md)). It also compiles in the background, to report a program that doesn't fit a processor.

---

## 8. Optimization

### 8.1 Optimization objective: maximum speed

Mist has exactly one optimization objective: **minimize the total number of MLOG instructions executed at run time.**

There is no goal for the size of the code. It is a limit of the target, 1,000 instructions, and not something to minimize. A program that has room left is often made longer:

- functions are inlined, and loops unrolled;
- code is duplicated where that removes a calculation, a branch or a jump;
- after each such trade, the program is optimized again.

A trade is never rejected only because it makes the program larger. When the program doesn't fit, the trades that save the least for their lines go first.

Every instruction counts as one, as the processor runs a fixed number of them in a tick, whatever they do. `mist-bench` measures the instructions that the examples and benchmarks run, and a change that makes any of them run more needs a good reason (DECISIONS.md V7).

An optimization must be general. It is never made for one program.

### 8.2 General optimizations

| On the IR ([OPTIMIZE.md](OPTIMIZE.md)) | On the MLOG ([CODEGEN.md](CODEGEN.md)) |
|---|---|
| Constant propagation through branches (SCCP) | Rotated loops, with the test at the bottom |
| Value numbering, for repeated calculations (GVN) | Tail duplication, chosen by a beam search |
| Range analysis, which removes bounds checks and branches | Copies of variables propagated and removed |
| Loads and stores of array elements that aren't needed | `select` in place of short jumps |
| Loops: invariant code, strength reduction, unrolling | `match` through one `read @counter` |
| Loops over constants, run while compiling | Texts printed together, with `format` |
| Dead code, and code moved to where it is used | Operations folded or merged across lines |

Each keeps the meaning of the program: what it prints, what it does in the world and in which order, and whether it stops.

### 8.3 Storage-strategy optimization

For each array, the compiler estimates what every storage would cost, with its initialization and the declaration of its names, weighed by how often each line runs ([STORAGE.md](STORAGE.md) §6):

| Storage | Good for |
|---|---|
| A variable for each element | Indices known when compiling |
| Dynamically keyed variables | Run-time indices without a memory block |
| A memory cell or bank | Run-time indices, larger arrays |
| A constant string | Arrays that never change: one instruction for an access |
| Bits of numbers | Arrays of `bool` |
| Jump tables | Changing elements in place, and testing the index for nothing |

---

## 9. Safety and verification

A program that compiles has no errors of types, ownership, initialization or `match` coverage. At run time, it stops rather than use an array index that is out of range, a full `Vec` or `Map`, or a full stack. An `unsafe` block, or `--unsafe`, leaves the tests of indices out, on the word of the programmer (SEMANTICS.md S20):

```mist
let x = unsafe { a[i] };
```

What isn't checked: that a `Unit` or `Building` isn't `null`, that linked blocks exist, and that two processors agree on the variables they share.

### 9.1 Compiler verification

There are no proofs. The tests compile programs under many settings, run the MLOG in the emulator, and compare what it prints and does with the reference interpreter (DECISIONS.md V7). As both start from the IR that lowering makes, the meaning of the language itself is tested against literal output.

---

## 10. Mindustry integration

[MINDUSTRY.md](MINDUSTRY.md) specifies the operations of the game: methods of buildings and units, functions for everything else, sensors, unit binding, communication between processors, and world processors.

---

## 11. Open design decisions

[DECISIONS.md](DECISIONS.md) records what was decided about strings, generics, collections, modules, arrays, verification and the instruction limit, and what a later version could change. [TODO.md](TODO.md) lists the open work.

---

## 12. Guiding principle

Mist doesn't imitate a general-purpose language, and doesn't pass every quirk of MLOG on to the programmer. It offers a clean programming model, and lets the compiler know the target deeply: ownership says which changes are safe, analysis how values and loops behave, and the cost of each instruction which program is best.
