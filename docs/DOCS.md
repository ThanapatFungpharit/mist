# Mist — Language Design Documentation

## 1. Overview

Mist is a statically typed, expression-oriented, ownership-aware programming language designed specifically for Mindustry Logic (MLOG).

Its purpose is to provide a high-level programming model while generating efficient, predictable MLOG instructions.

Mist is not intended to be a general-purpose language. Its design should reflect the capabilities, limitations, and unusual execution model of Mindustry Logic.

### Design goals

1. **Safety:** Detect invalid operations and unsafe memory access at compile time where possible.
2. **Predictability:** Make generated MLOG behavior understandable and deterministic.
3. **Efficiency:** Optimize instruction count and execution cost.
4. **Abstraction:** Provide useful language features without exposing unnecessary MLOG complexity.
5. **Verification:** Make compiler transformations and language guarantees amenable to formal verification.
6. **Simplicity:** Avoid unnecessary syntax and complicated language rules.

Mist should make complex programs easier to express without making their generated MLOG unnecessarily complex.

---

## 2. Language Syntax

Mist uses an expression-oriented syntax inspired by Rust, with a deliberately smaller surface language.

As in Rust, statements end with `;`. A block's final expression has no `;` and is the block's value. Block-like expressions used as statements (`if`, `match`, `while`, `for`, `ubind`, `unsafe` and plain blocks) need no `;`. The formal grammar is in [GRAMMAR.md](GRAMMAR.md).

### 2.1 Functions

Functions use `func`.

```mist
func add(a: number, b: number) -> number {
    a + b
}
```

The final expression in a block is its return value.

Explicit returns are also supported.

```mist
func calculate(x: number) -> number {
    if x < 0 then {
        return 0;
    }
    x * 2
}
```

Mark a function `inline` to have its body copied into every call site instead of being called:

```mist
inline func clamp01(x: number) -> number {
    if x < 0 then { 0 } else if x > 1 then { 1 } else { x }
}
```

Without `inline`, the function is called through a return address, or through a stack if it is recursive. The compiler may still inline an unmarked function when that is strictly cheaper. See §7.3 for how calls are compiled.

Recursion is allowed, but it requires stack storage (§7.3).

A function can be given to another one, as a closure or by its name:

```mist
func apply(f: func(number) -> number, x: number) -> number { f(x) }

let offset = 10;
print(apply(|x| x + offset, 5));
print(apply(clamp01, 5));
```

Which one is given is known when the program is compiled, so nothing is looked up at run time (SEMANTICS.md S32). Otherwise functions are called by name: they aren't values that a variable can hold.

### 2.2 Variables

Use `let` for immutable bindings and `let mut` for mutable bindings.

```mist
let x = 10;
let mut y = 20;
y = y + x;
```

Use `const` for a value that never changes and is known when the program is compiled. Every function sees it, it costs nothing at run time, and it can be the length of an array.

```mist
const LIMIT = 50;
const SIZE = LIMIT / 10;

func is_full(amount: number) -> bool { amount >= LIMIT }
let mut amounts = [0; SIZE];
```

Mutability is a source-language property. MLOG does not need to support lexical local variables or native mutable bindings.

The compiler determines how these bindings map to processor variables and other storage.

### 2.3 Visibility

A declaration is visible in all of its file. Use `export` to let other files of the program use it too, through `import` (§3.3, SEMANTICS.md S30).

```mist
export func calculate() -> number {
    42
}
```

There is no `public` (SEMANTICS.md S16).

### 2.4 Conditional expressions

```mist
let result = if x > 10 then {
    100
} else {
    0
};
```

### 2.5 Loops

```mist
while condition do {
    update()
}

repeat {
    update()
} until condition;

for item in items do {
    process(item)
}

for i, item in items do {
    print(i)
}

for i in 10..=0 step -2 do {
    print(i)
}
```

`0..n` leaves out `n`, and `0..=n` includes it. `break` leaves the innermost loop and `continue` goes on with its next iteration. A loop with a name, as in `rows: for …`, can be left from a loop inside it with `break rows;`.

The compiler lowers these constructs into MLOG control flow and jumps.

### 2.6 Pattern matching

```mist
match state {
    0 => idle(),
    1 | 2 => running(),
    3..10 if ready => waiting(),
    _ => stopped()
}
```

A pattern is a value, a range such as `3..10` or `10..`, an enum variant, or `_` for anything. `|` separates alternatives, and `if` adds a condition. The first arm that fits is taken.

The arms must cover every value, and an arm that can never be taken is an error.

---

## 3. Type System

Mist uses static typing.

### 3.1 Primitive types

| Type     | Description                  |
|----------|------------------------------|
| `number` | 64-bit floating-point number |
| `bool`   | Boolean value                |
| `str`    | String value                 |

`number` is the primary numeric type because MLOG uses floating-point values.

### 3.2 Mindustry types

Mist should provide domain-specific types for common Mindustry concepts:

- `Item`
- `Liquid`
- `Unit`
- `Team`
- `Block`
- `Building`

These types provide compile-time checking and meaningful APIs.

### 3.3 User-defined types

Mist should support user-defined structures and enumerations, declared with `struct` and `enum`. The keyword states the kind; it is never inferred from the body.

```mist
struct Position {
    x: number,
    y: number,
}

enum State {
    Idle,
    Running,
    Finished,
}
```

The representation of a struct is determined by the compiler. A variant of an enum is a number, counted from 0 or as the declaration says, and `number(state)` gives it:

```mist
enum Order {
    Mine = 1,
    Build,
    Attack = 10,
}

expose order: number;
order = number(Order::Build);
```

An `impl` block gives a type functions of its own. Those with `self` are called on a value, the others on the type (GRAMMAR.md D24, SEMANTICS.md S26):

```mist
struct Counter { count: number }

impl Counter {
    func new() -> Counter { Counter { count: 0 } }
    func add(&mut self, n: number) { self.count += n; }
    func is_full(&self) -> bool { self.count >= 100 }
}

let mut c = Counter::new();
c.add(5);
print(c.is_full());
```

A function or a struct can leave types open, `<T>`, and numbers, `<const N>`. What they stand for mostly follows from how it is used (GRAMMAR.md D27, SEMANTICS.md S29):

```mist
struct Stack<T, const N> { items: Array<T, N>, len: number }

impl Stack<T, N> {
    func push(&mut self, item: T) {
        self.items[self.len] = item;
        self.len += 1;
    }
}

func either<T>(first: bool, a: T, b: T) -> T {
    if first then { a } else { b }
}

let mut s: Stack<number, 4> = Stack { items: [0; 4], len: 0 };
s.push(either(true, 1, 2));
```

The compiler makes a function of its own for each list of types that one is called with, so generics cost nothing at run time.

A program can be split into files. `import shapes;` gives the exported declarations of `shapes.mist`, in the same folder (GRAMMAR.md D28, SEMANTICS.md S30):

```mist
import shapes;

print(shapes::area(3, 4));
```

There, `export` marks what other files may use: `export func area(w: number, h: number) -> number { w * h }`. It is compiled into the program as if it were written there.

A method is a function that is called differently: it isn't looked up at run time, and costs nothing more.

---

## 4. Ownership and Borrowing

Ownership and borrowing are fundamental to Mist's safety and optimization model.

Mist uses static ownership analysis inspired by Rust, without requiring a runtime borrow checker.

### 4.1 Ownership

An owned value has a single logical owner.

Moving a value transfers ownership rather than implicitly duplicating it. `copy(&value)` duplicates it where the program needs both.

### 4.2 Immutable borrowing

`&T` provides read-only access to a value.

```mist
func inspect(value: &number) {
    print(*value)
}
```

Multiple immutable borrows may coexist.

A temporary value can be borrowed too, so calls that take references nest without a `let` for each result: `inspect(&1)`, or `length(&sub(&a, &b))` (SEMANTICS.md S11).

### 4.3 Mutable borrowing

`&mut T` provides exclusive mutable access.

```mist
func update(value: &mut number) {
    *value = *value + 1;
}
```

A mutable borrow cannot coexist with other conflicting borrows. It needs a place, such as a variable: what is written to a temporary value would be lost.

### 4.4 Why borrowing matters

Borrowing gives the compiler information about aliasing and mutation.

This can enable:

- Eliminating redundant loads.
- Reusing previously loaded values.
- Avoiding unnecessary copies.
- Improving variable allocation.
- Detecting conflicting writes.
- Simplifying data-flow analysis.

References are compile-time abstractions. They do not imply that MLOG has native pointer or reference instructions.

### 4.5 No special output parameters

Mist should use the same ownership and borrowing rules for all function parameters.

```mist
func calculate(result: &mut number) {
    *result = 42;
}
```

There is no need for a separate `out`, `inout`, or similar parameter keyword.

How reference parameters are passed at runtime is described in §7.3.

---

## 5. Storage Model

Mist must distinguish between processor variables and memory blocks.

### 5.1 Processor variables

MLOG variables are global within a processor.

There is no hard limit on the number of variable names, but they do not behave like native lexical local variables.

Mist can still provide:

- Local bindings.
- Lexical scopes.
- Shadowing.
- Mutable and immutable variables.
- Temporary values.

The compiler manages their mapping to MLOG variables and can reuse storage where safe.

Source-level names are never emitted as-is. The compiler renames every source variable to a generated MLOG name that cannot collide with names it reserves for other purposes, such as content-name keys used by dynamically keyed arrays (see §5.5). For example, a Mist binding named `copper` does not become the MLOG variable `copper`.

### 5.2 Fixed-size arrays

Fixed-size arrays can be represented using independent processor variables or memory blocks.

The compiler should choose the representation based on access patterns and instruction costs.

Compile-time-known indices may resolve to direct variable selection. Runtime indexing may require selection logic or memory access.

### 5.3 Dynamic collections

`Vec<T, CAP>` holds a number of elements that varies, up to a capacity that is part of its type (SEMANTICS.md S31):

```mist
let mut waiting: Vec<number, 8> = Vec::new();
waiting.push(4);
for x in waiting do { print(x); }
```

MLOG has no heap, so the capacity is reserved when the program is compiled, and the elements are stored like those of any array of that length. A full `Vec` stops the program when one more is added.

### 5.4 Memory blocks

Memory blocks hold values at numeric addresses. On build 160, the target, a block keeps any value: numbers, `null`, strings, content, units and buildings. Earlier builds keep numbers only; `--memory-numbers-only` compiles for them (STORAGE.md §8.4).

| Storage     | Capacity    |
|-------------|-------------|
| Memory Cell | 64 values   |
| Memory Bank | 512 values  |

Memory capacity can often be expanded by adding more memory blocks.

Consequently, instruction count and memory-access cost generally deserve more optimization attention than minimizing memory capacity alone.

### 5.5 Dynamically keyed processor variables

MLOG allows a processor to read and write its **own** variables by name at runtime. `read` and `write` accept `@this` as the target and a string as the address. The string names the processor variable to access.

This gives Mist a way to build dynamically indexed arrays without memory blocks. The elements are ordinary processor variables, and a runtime string selects which one is accessed.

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

A `draw` instruction is a cheap way to declare key names. Any variable name written as an operand is defined by the program, but the instruction does not assign it a value. Because MLOG variables are dynamically typed, a variable that exists but has never been assigned holds `null`.

This is the MLOG equivalent of a declaration without initialization:

```mist
let x: bool;
```

In Mist that binding exists but has no value set. In MLOG the corresponding variable exists and holds `null`. That is fine for array storage, because the program writes the real element values before reading them.

In the example above, `draw scale hello lol 0 255 0 0` declares `hello` and `lol` in one instruction. `draw triangle` takes six coordinate operands, so it can declare up to six names in a single instruction:

```mlog
draw triangle copper lead metaglass graphite sand coal
```

The instruction is used for its declaration side effect, not for rendering. The compiler must account for any side effects on the draw buffer or draw state, for example if the program later calls `drawflush`.

#### Deriving keys from an index

To index the array numerically, the compiler needs a way to turn a number into a string key. MLOG has no string formatting, so a key cannot be built as `"elem" + i`. Content names solve this, because `lookup` maps a numeric index to content:

```text
index -> lookup -> content reference -> sensor @name -> string key
```

`lookup` returns the content (item, liquid, block or unit type) at a given numeric index within its category. Sensing `@name` from that reference gives its string name, such as `"copper"`, which can then be used as the key for `read`/`write` on `@this`.

This is why the array's variables are named after content: the names that are declared must be exactly the names that `lookup` + `@name` produce for the indices in use. For an array of length *n* backed by the `item` category, the compiler declares the names of items `0` to `n - 1`.

A conceptual sequence (item names listed in assumed `lookup item` order):

```mlog
draw triangle copper lead metaglass graphite sand coal
lookup item content i
sensor key content @name
write value @this key
read result @this key
```

The compiler should take the index-to-name table for each lookup category from the target game version rather than hard-coding it in the language, since content lists can change between versions.

#### Important indexing detail

The key must correspond to the content selected by the intended index.

If the index is incremented before the key is used, the compiler must preserve the selected content or its derived key, so that it does not accidentally access the next element.

Mist should model the selected element as one logical operation, rather than treating the lookup and index increment as unrelated instructions.

#### Advantages

- Supports dynamic indexing through a string key.
- Uses processor variables rather than memory-block storage.
- Does not require a separate processor or memory block.
- Can declare several variable names in a single `draw` instruction.
- Can store any processor-variable value (references, strings, etc.), not just numbers.

#### Limitations

- Every possible key must be declared as a variable name in the program. Writes to an undeclared key are silently dropped.
- With content-derived keys, the maximum array length is the number of entries in the `lookup` category used.
- Content names must map to distinct usable processor-variable names.
- Key names are fixed by the game, not chosen by the compiler. User variables cannot collide with them because the compiler renames all source variables (§5.1). However, two arrays that use the same `lookup` category would share keys unless the compiler separates them (see "Sharing a category between arrays" below).
- Index-based access requires `lookup`, `sensor`, and `read`/`write` instructions.
- It is not an unrestricted arbitrary-size array.
- The declaring `draw` instruction has a non-obvious side effect.
- The generated instruction count must be compared with other storage strategies.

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

The array at base 0 needs no arithmetic, so that place goes to the array used most at run-time indices. The others cost one extra instruction per access when `i` is only known at runtime: an `op add`, or a `read` of a constant string that holds the content indices, which also truncates the index and checks its bounds. When `i` is a compile-time constant, the compiler folds the mapping away. The compiler should include this cost when choosing which arrays share a category.

#### Compiler representation

Mist should treat this as a distinct storage strategy.

For example, an array can have a logical type independent of its physical representation:

```mist
let mut values: Array<number, 4>;
```

The compiler may choose among:

- Scalarized processor variables.
- Dynamically keyed processor variables.
- Memory Cell or Memory Bank storage.

The choice should depend on:

- Index range.
- Element type.
- Access pattern.
- Initialization cost.
- Read/write cost.
- Required capacity.
- Total generated instruction count.

The programmer should not need to manipulate variable names or content names manually unless explicitly using a low-level API.

---

## 6. MLOG Target Specification

The following values are the current working target assumptions for Mist.

### 6.1 Processor limits

| Processor       | Instructions per tick | Instructions per second |
|-----------------|-----------------------|-------------------------|
| Micro Processor | 2                     | 120                     |
| Logic Processor | 8                     | 480                     |
| Hyper Processor | 25                    | 1,500                   |

The program instruction limit is 1,000 instructions per processor.

Increasing processor speed does not increase this program-size limit. Linking more processors does: a processor reads and writes another's variables by name, so a program can hand work to helper processors and run with them at once (CALLS.md C7). `#[parallel(micro = 1, logic = 2, hyper = 1)]` at the top of a file gives the processors a program may use, and the compiler places functions on them for speed (GRAMMAR.md D17, CALLS.md C8). Programs on several processors talk through exposed and remote variables (MINDUSTRY.md §2.4). `examples/10_helper_processors.mist` runs four workloads on four processors this way.

### 6.2 Link range

| Processor       | Link range |
|-----------------|------------|
| Micro Processor | 10 tiles   |
| Logic Processor | 22 tiles   |
| Hyper Processor | 42 tiles   |

### 6.3 Numeric representation

MLOG uses 64-bit floating-point numbers.

Exact integer representation is available within:

$$
-2^{53} \leq n \leq 2^{53}
$$

### 6.4 Other constraints

| Feature            | Constraint                                 |
|--------------------|--------------------------------------------|
| Text buffer        | 400 characters before `printflush`         |
| Message block      | 220 characters, 24 newlines                |
| Draw buffer        | 256 operations before `drawflush`          |
| Display processing | 1,024 draw operations per tick per display |
| Logic Display      | 80 × 80                                    |
| Large Logic Display| 176 × 176                                  |
| Unit binding       | One `@unit` per processor                  |

Additional considerations:

- Unit actions such as `uradar`, `ulocate`, `build`, `mine`, `itemDrop`, and `itemTake` have per-unit cooldown behavior.
- Editing processor code resets variables and `@counter`.
- Off-screen displays may pause updating and drop overflowing draw operations.
- Before build 160, memory blocks store numbers only (STORAGE.md §8.4).
- Native arrays are unavailable.
- MLOG control flow uses flat jumps and `@counter`.
- Strings do not support general-purpose manipulation.
- MLOG does not provide native function calls or lexical scopes.

These are target constraints, not necessarily restrictions that should appear in Mist's source syntax.

---

## 7. Compiler Architecture

The compiler should separate language semantics from MLOG code generation.

### 7.1 Compilation pipeline

1. Lexical analysis.
2. Parsing.
3. Abstract syntax tree construction.
4. Name resolution.
5. Type checking.
6. Ownership and borrowing analysis.
7. Intermediate representation generation.
8. Optimization.
9. Call lowering: compile each function inline, by return address, or with a stack (§7.3).
10. Resource and instruction-cost analysis.
11. MLOG code generation.
12. Final validation.

### 7.2 Intermediate representation

The intermediate representation should describe operations independently of their final MLOG instruction sequences.

It should distinguish:

- Values.
- Addresses.
- Memory operands.
- Processor-variable operands.
- Dynamic variable keys.
- Control-flow operations.
- Domain-specific Mindustry operations.

It should also be capable of representing optimization metadata such as numeric ranges.

### 7.3 Functions and calling conventions

MLOG has no call or return instruction. The only way to return to a caller is to write a line number into `@counter`.

Each function is compiled with one of three strategies:

| Strategy        | Used for                                         | Cost                                                                 |
|-----------------|--------------------------------------------------|----------------------------------------------------------------------|
| Inline          | `inline` functions, and calls where inlining is strictly cheaper | Body copied at every call site; no call overhead      |
| Call by address | Every other non-recursive function (the default) | Body emitted once; 2 instructions per call plus argument copies, 1 per return |
| Stack           | Recursive functions                              | As call by address, plus saving and restoring live values around recursive calls |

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

At those call sites, the caller **pushes** every value it still needs after the call onto a stack, then **pops** them back afterward. That includes its return address and any parameters and locals that are still live. Only live values are saved:

- A recursive call in tail position saves nothing and compiles to a loop.
- A call from a recursive function to a non-recursive function uses plain call by address with no stack traffic.
- A parameter that every call in the cycle passes on unchanged, such as a modulus or a limit, keeps its value and is not saved (CALLS.md C9).

Each pushed or popped value costs about 2 instructions: one to move the stack pointer and one for the `write` or `read`.

**Stack storage.** The stack is an array plus a stack-pointer variable, stored using the strategies in §5:

| Stack given                                 | Storage                                   |
|---------------------------------------------|-------------------------------------------|
| A memory block (`--stack`)                  | Memory Cell (depth 64) or Memory Bank (depth 512), for values of any type |
| None                                        | Dynamically keyed processor variables (§5.5) |

With `--memory-numbers-only`, for builds before 160, a memory block holds the stack only if every saved value is a number that can't be `null`, a `bool` or an enum. Otherwise the stack is keyed.

Memory block names (`cell1`, `bank1`) depend on how the processor is linked in the world, so the memory block for the stack is given as a compiler option, for example `--stack cell1`. If a program needs a stack and no usable storage is available, compilation fails with an error that names the recursive functions.

**Overflow.** Writing past the end of a memory block does not raise an error in MLOG. If the compiler can prove that recursion depth stays within the stack's capacity, it emits no check. Otherwise it checks before each push and executes `stop` on overflow, so the failure is visible instead of silently corrupting data.

#### Choosing a strategy

1. Build the call graph and find its cycles. Functions in a cycle use the stack. If one of them is marked `inline`, report an error.
2. Inline every function marked `inline`.
3. Inline every remaining non-recursive function where inlining is no worse in both program size and executed instructions. This holds when the function is called from only one place, or when its body is no bigger than the call overhead. For a body of *B* instructions with *p* argument copies, called from *k* places, that means:

   $$
   k \cdot B \leq B + 1 + k \cdot (p + 2)
   $$

4. Compile every other function by return address.

If the program then exceeds the 1,000-instruction limit, compilation fails with a report of the largest functions and how often each one is inlined.

### 7.4 Code generation

Code generation converts the optimized intermediate representation into valid MLOG.

The compiler must account for instruction limits, processor execution speed, variable allocation, memory-block access, dynamic variable access, control-flow jumps, external operation costs, and buffer limits.

### 7.5 Editor support

`mist lsp` is a language server: errors as you type, hover, go to definition,
references, renaming, an outline, completion, signature help, inlay hints,
semantic highlighting and completing a line on Enter, all from the compiler's
own parser and checker ([LSP.md](LSP.md)).

---

## 8. Optimization

### 8.1 Optimization objective: maximum speed

Mist has exactly one optimization objective: **minimize the total number of MLOG instructions executed at run time.**

There is no code-size goal. Generated code size is a constraint imposed by the target, not something the optimizer minimizes.

- Inline functions aggressively when that reduces executed instructions.
- Unroll loops when that reduces executed instructions.
- Duplicate code when that removes repeated calculations, branches or jumps.
- Propagate constants and fold expressions after every transformation that may enable them.
- Optimize frequently executed paths before cold paths.
- Remove redundant assignments, temporaries and unnecessary control flow.
- Optimize after code generation as well, so the final MLOG holds no avoidable instructions.

#### Cost model

- **Static instruction count**: the number of instructions generated.
- **Dynamic instruction count**: the number of instructions actually executed.

The dynamic count is the metric. An optimization is never rejected merely because it makes the program larger. Hard limits of the MLOG environment still hold, above all the processor's 1,000-instruction capacity: a size-for-speed trade is taken only while the program still fits, and when it doesn't fit, the trades that buy the least speed per instruction are given up first.

Every significant transformation is benchmarked on its dynamic count and checked for correctness (DECISIONS.md V7).

#### Secondary priorities

After the dynamic count, and only where it is equal:

1. Reduce expensive external operations.
2. Eliminate unnecessary memory accesses.
3. Reduce memory capacity when deployment constraints justify it.

### 8.2 General optimizations

Potential optimizations include:

- Constant folding.
- Dead-code elimination.
- Common subexpression elimination.
- Copy propagation.
- Control-flow simplification.
- Loop optimization.
- Register-like variable allocation.
- Load/store elimination.
- Strength reduction.
- Storage-strategy selection.
- Dynamic-key reuse.

Optimizations must preserve source-language semantics.

### 8.3 Storage-strategy optimization

The compiler should compare the cost of different representations rather than committing to a single array implementation.

For example:

| Representation                | Potential advantage                       |
|-------------------------------|-------------------------------------------|
| Scalarized variables          | Minimal access overhead for known indices |
| Dynamically keyed variables   | Dynamic access without memory blocks      |
| Memory Cell                   | Compact storage                           |
| Memory Bank                   | Larger storage                            |
| Constant string               | One-instruction access to an array that never changes (STORAGE.md M8) |
| Jump table over variables     | Updating a small array in place (STORAGE.md M9) |

The cheapest representation depends on the number of elements, initialization, access frequency, and index behavior.

The compiler should include declaration and initialization costs, not only the cost of reading and writing an element.

---

## 9. Safety and Verification

Mist should provide static guarantees where practical.

Important checks include:

- Type correctness.
- Ownership correctness.
- Borrowing correctness.
- Valid control flow.
- Valid memory access.
- Collection bounds.
- Numeric range analysis.
- Dynamic-key validity.

An array index that can't be proven in range is tested at run time, and the program stops when it is out of range. Where the programmer knows better and the steps matter, an `unsafe` block leaves the tests out (SEMANTICS.md S20):

```mist
let x = unsafe { a[i] };
```

The `--unsafe` flag of the `mist` command does so for the whole program, functions included.

### 9.1 Compiler verification

Lean proofs are a possible future direction.

Potential proof targets:

- Ownership rules prevent conflicting mutable access.
- Type checking preserves valid operations.
- Lowering preserves program semantics.
- Optimizations preserve observable behavior.
- Generated control flow preserves source-language behavior.
- Storage-strategy transformations preserve array indexing and element identity.

---

## 10. Mindustry Integration

Mist should provide domain-specific abstractions over MLOG.

These should make common operations easier to use without hiding important execution costs.

Possible APIs include:

- Unit control.
- Building control.
- Item and liquid handling.
- Radar and locating.
- Logic displays.
- Sensors.
- Processor communication (MINDUSTRY.md §2.4).

Domain-specific types should help prevent invalid combinations of values and operations.

---

## 11. Open Design Decisions

The following remain areas for investigation rather than finalized language guarantees:

1. Exact string ownership and representation.
2. Traits: what a type parameter must be able to do.
3. Collections without a fixed capacity.
4. Packages: modules from elsewhere, with versions.
5. Exact fixed-size array representation.
6. Dynamically keyed array capacity and supported key domains.
7. Formal verification scope.
8. Optimization behavior under the 1,000-instruction limit.

What v1 does in each area is recorded in [DECISIONS.md](DECISIONS.md).

---

## 12. Guiding Principle

Mist should not attempt to imitate a general-purpose language or expose every MLOG limitation directly to the programmer.

Instead, it should provide a clean programming model and let the compiler understand the target deeply.

Ownership and borrowing provide information about safe transformations.

Static analysis provides information about ranges and behavior.

Storage analysis provides information about how arrays should be represented.

Optimization turns that information into efficient MLOG.

The ultimate goal is not to generate fewer lines of MLOG. It is to generate the best possible MLOG program while preserving the meaning of the Mist program.
