# Mist v1: the open design decisions

DOCS.md §11 lists eight areas left open. This file records what v1 does in each, why, and what a later version could change. Each decision describes the compiler as it is. None of them adds a feature.

---

## V1. Strings

**Decision.** `str` is an immutable value that copies, like a number (SEMANTICS.md S12). Strings come from literals, `@name` sensing and `read_var` names. `==` and `!=` compare them (S5), and `print` prints them. There is no concatenation, indexing, length or formatting: `"a" + "b"` is an error.

**Why.** An MLOG string is an immutable object that a variable points to: `set` copies the pointer, so copying is free, and nothing can change one in place. The only way to build text is `print` into the text buffer, which is what concatenation would compile to anyway. Ownership has nothing to track.

**Later.** Formatting could print its parts in turn: `print(f"{n} items")` would become `print n; print " items"`. That needs no run-time strings.

## V2. Generics and traits

**Decision.** None in v1. `Array<T, N>` is the only generic type (SEMANTICS.md), and functions aren't generic (GRAMMAR.md).

**Why.** Every instance of a generic function would be its own copy of the code, and code size is the scarcest resource (1,000 instructions). Without generics, the cost of each function shows in the source.

**Later.** Monomorphized generics, with each instance listed in the size report as inlined functions are now. Traits would be static: no run-time dispatch, which MLOG could only do with `@counter` tables.

## V3. Dynamic collections (`Vec`)

**Decision.** No `Vec` and no heap in v1. A collection with a varying length is a fixed-capacity array plus a count, which the program keeps itself.

**Why.** MLOG has no allocator. Every array already has a capacity known at compile time, and storage selection picks its strategy from that capacity (STORAGE.md §6). A `Vec` would only hide the capacity.

**Later.** `Vec<T, CAP>` as a library struct `{ items: Array<T, CAP>, len: number }` with `push` and `pop` methods. Its storage would be the array's, chosen as now, and a full `push` would stop like an out-of-range index.

## V4. Modules and packages

**Decision.** One source file is one program. `public` is accepted and has no effect (SEMANTICS.md S16), and enum variants use `::` so paths can come later (GRAMMAR.md D12).

**Why.** A processor holds one program, and the whole program is needed at once anyway: storage, static frames and the stack are planned across every function.

**Later.** One module per file, `use` to import, and `public` to export. The compiler would still read every module and plan the program as one, so modules would change names, not code generation.

## V5. Fixed-size arrays

**Decision.** Storage selection chooses one of three strategies for each array, from its access pattern and an instruction-cost model (STORAGE.md §5, §6):

- **scalarized variables**: constant indices, or a selection on a small run-time index;
- **memory blocks**: numbers in a `--memory` cell or bank;
- **dynamically keyed processor variables**: `lookup` gives a name that `read` and `write` use on `@this`.

The size report lists the resources each needs.

**Why.** No single representation wins: scalarized variables are free with constant indices, memory needs a block and holds only numbers (and maybe `null`), and keying is limited by a content category's size. The compiler knows the accesses, so it chooses.

## V6. Keyed array capacity and key domains

**Decision.** A keyed array's capacity is limited by the content category whose names it uses. For example, `item` has 22 names in the seeded table (STORAGE.md §5.3, §8.1). A key is an integer index, range-checked like any array index, and it stops the program when out of range. No other key types exist in v1. The category tables are unconfirmed until tested in game (STORAGE.md §8).

**Why.** `lookup` turns an index into a content name, and that name is the variable's key. So the number of distinct keys is the number of names in the category.

**Later.** Keys of a content type (an `Item` as its own key, with no `lookup`), and arrays that span categories.

## V7. Formal verification

**Decision.** v1 checks the compiler by testing, not proof:

- the reference interpreter runs the program after every stage: after lowering, optimization, storage, planning and static names;
- the MLOG emulator runs the generated code against the interpreter, comparing what is printed and the world log (CODEGEN.md §9, MINDUSTRY.md §5.1);
- the interpreter asserts the facts the compiler relies on, such as value ranges (O10) and that unchecked saves never overflow (CALLS.md §6);
- mutation tests show that these comparisons catch broken code.

**Why.** Proofs need a fixed semantics, and the language and target were still moving in v1. Differential testing covers the same transformations.

**Later.** Lean proofs for the parts with the clearest specifications, first: ownership and borrowing (S11–S17), then the depth bound that removes overflow checks (CALLS.md §6), then the storage rewrites (DOCS §9.1).

## V8. Optimizing under the 1,000-instruction limit

**Decision.** The optimizer aims at fewer instructions executed. Code size is held back in two places:

- inlining has a size rule (`worth_inlining`, CALLS.md C2): inline only when the copies cost no more than the calls;
- code generation fails with the size report when the program exceeds 1,000 instructions (CODEGEN.md G6).

v1 never trades speed for size on its own.

**Why.** A silent trade would change how fast the program runs in a way the programmer can't see. The report shows where the size goes, function by function, inlining included. The programmer can then mark functions, split the program across processors, or use memory instead of scalarized arrays.

**Later.** An option that, past the limit, undoes inlining and picks smaller storage strategies, reporting each choice.

---

## Summary

| #  | Area               | v1                                                                  |
|----|--------------------|---------------------------------------------------------------------|
| V1 | Strings            | Immutable, copied; literals, names and printing only                |
| V2 | Generics, traits   | None; `Array<T, N>` only                                             |
| V3 | `Vec`              | None; fixed capacity plus a count                                    |
| V4 | Modules            | One file; `public` accepted, no effect                               |
| V5 | Fixed-size arrays  | Variables, memory or keyed, chosen by cost                           |
| V6 | Keyed arrays       | A category's size; integer keys, range-checked                       |
| V7 | Verification       | Differential testing at every stage; Lean later                      |
| V8 | Instruction limit  | Inlining size rule; error with a report past 1,000                   |
