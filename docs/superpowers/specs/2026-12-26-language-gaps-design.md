# Closing the language gaps

Approved in conversation on 2026-12-26.

## Intent

Mist lacks features that its users would expect of a small Rust-like language. Close every gap that can be closed without giving up speed.

## Goals

Seven steps, in this order. Each is tested, documented and committed on its own.

1. **Enums and patterns.** Variants that hold values (`Circle(number)`), generic enums, `Option<T>` and `Result<T, E>` in the library, nested patterns for tuples, structs and variants in `match` and `let`, `if let`, `while let`, `let … else`.
2. **Text and constants.** `f"{n} items"` where text is printed. Constant arrays and structs, `const` in `impl`, calls of functions in constants, `[[0; 3]; 3]`.
3. **Conveniences.** Structs: `==`, defaults of fields, `..p`. `(a, b) = (b, a)`, `loop`, `break value`, named arguments, nested functions. Type aliases, ranges as values, slices that copy a constant range.
4. **Traits**, resolved while compiling: bounds, operators, `for` over a program's types, `impl` on built-in types.
5. **Closures** in variables and as results, where the compiler knows which closure it is.
6. **Collections.** `Map<K, V, CAP>`, and content types as keys of arrays.
7. **Recursion with arrays**: the two cases that CALLS.md §6 lists as unsupported.

Errors that don't say that a feature is missing or how it is written, and the entry of TODO.md about editors, are corrected along the way.

## Non-goals

- References that are stored or returned, a heap, and concatenation, indexing or length of strings at run time: MLOG has no pointers or allocator, and emulating them is slow.
- Packages: there are no libraries to share yet.
- Functions that use the program's variables directly: `&mut` parameters do that.

## Constraints

- Programs that compile now still compile, and run no more instructions (`mist-bench bench --compare`). New words are therefore words only where they can't be names, or are already reserved.
- The checker reports every error and never a cascade (S15). The output is the same on every run.
- Each decision goes in its spec with a number, in the summary table, and in the guide. The Tree-sitter grammar and the JetBrains plugin follow the syntax, as far as their sources are in this repository.

## Approaches

How an enum that holds values is represented:

- **A tag, and variables of its own for the values of each variant (chosen).** Every variable keeps one type, so ranges and types stay exact, and those that nothing reads disappear. It takes more variables when several variants hold values.
- A tag, and variables that the variants share. Fewer variables, but each holds values of several types, which the IR (I3) and the range analysis rule out.
- A tag and a slot in an array. It works for recursive types, but each access costs instructions.

An enum without values stays what it is: one number, copied, comparable and usable as a constant.

## Left to the builder

The exact text of errors, the split into modules, and how patterns are lowered, as long as a `match` on plain values compiles to what it does now.
