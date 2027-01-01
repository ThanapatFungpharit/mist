# Larger design decisions

Eight areas in which a language like Mist could go several ways: what it does in each, why, and what a later version could change. Everything but the parts under *Later* describes the compiler as it is. "v1" is the language as it is now.

---

## V1. Strings

**Decision.** `str` is an immutable value that copies, like a number (SEMANTICS.md S12). Strings come from literals, `@name` sensing and `read_var` names. `==` and `!=` compare them (S5), and `print` prints them. `print(f"{n} items")` prints a text with values in it (GRAMMAR.md D35, SEMANTICS.md S36). There is no concatenation, indexing or length, and an f-string is no value to keep: `"a" + "b"` is an error.

**Why.** An MLOG string is an immutable object that a variable points to: `set` copies the pointer, so copying is free, and nothing can change one in place. The only way to build text is `print` into the text buffer, which is what concatenation would compile to anyway. Ownership has nothing to track.

An f-string needs no run-time strings: its parts are printed in turn, `print n` and `print " items"`.

**Later.** Formats such as a number of digits, `{n:2}`, would have to be calculated, as MLOG prints a number in one way only.

## V2. Generics and traits

**Decision.** Functions and structs can be generic over types and whole numbers (GRAMMAR.md D27). Each list of arguments makes an instance, checked and compiled as a function of its own (SEMANTICS.md S29). A trait says what a type must be able to do (GRAMMAR.md D44, SEMANTICS.md S43), and a call finds its function when the program is compiled.

**Why.** Speed is the objective (V8), and an instance runs exactly what a function written for its types would: nothing is looked up at run time. Most calls are inlined anyway, so a generic function rarely costs more code than a plain one. An instance is checked after its types are known, so a body needs no trait to say what a `T` can do. The price is that an error in a body shows when it is called with a type that it doesn't fit; the error names the instance. With `T: Shape`, the call itself is the error.

There is no value of a trait's type, whose functions would be found at run time: MLOG could only do that with `@counter` tables, and an enum with values (S33) does it where a program wants it.

## V3. Dynamic collections (`Vec`, `Map`)

**Decision.** `Vec<T, CAP>` is a library struct, `{ items: Array<T, CAP>, len: number }`, with a capacity in its type (SEMANTICS.md S31). There is no heap.

**Why.** MLOG has no allocator. Every array already has a capacity known at compile time, and storage selection picks its strategy from that capacity (STORAGE.md §6). A `Vec` without one would only hide it. What the library adds is that the count and the elements stay in step.

`Map<K, V, CAP>` keeps values by keys the same way (SEMANTICS.md S50). It searches its keys in order. A hash would need an instruction or more for each part of a key, and one for a free place that it finds taken, which a search of a few entries beats; and content, the key that is used most, has an index of its own already (S49).

## V4. Modules and packages

**Decision.** A file can `import` others, by their path from the folder of the program, and uses what they `export` by the module's name (GRAMMAR.md D28, SEMANTICS.md S30). The compiler reads them all and compiles one program. There are no packages.

**Why.** Functions that several programs share should be written once. But a processor holds one program, and the whole of it is needed at once: storage, static frames and the stack are planned across every function. So modules change names, not code generation, and a call into one costs what any call does. `export` is a word of its own, as `expose` already gives a variable to other processors (GRAMMAR.md D20).

Paths start from the program and not from the file that has them, so that a module has one path in the whole program. The cost is that the paths in a module of another folder only fit programs whose folder has the same files.

**Later.** Packages with versions, once there are libraries to share.

## V5. Fixed-size arrays

**Decision.** Storage selection chooses a strategy for each array, from its access pattern and an instruction-cost model (STORAGE.md §5, §6):

- **scalarized variables**: constant indices, or a selection on a small run-time index;
- **memory blocks**: values in a `--memory` cell or bank;
- **dynamically keyed processor variables**: `lookup` gives a name that `read` and `write` use on `@this`;
- **constant strings**, for arrays that never change;
- **packed words**, for arrays of `bool`;
- **jump tables** over variables, for small arrays and single accesses, and as the fallback for arrays that nothing else holds.

The size report lists the resources each needs.

**Why.** No single representation wins: scalarized variables are free with constant indices, memory needs a block, and keying is limited by a content category's size. The compiler knows the accesses, so it chooses.

## V6. Keyed array capacity and key domains

**Decision.** A keyed array's capacity is limited by the content category whose names it uses. In the default v8 table, read in game, `item` has 20 names, `liquid` 11, `unit` 56 and `block` 262 (STORAGE.md §5.3, §8.1). A key is an integer index, range-checked like any array index, and it stops the program when out of range. No other key types exist in v1.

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

**Decision.** The optimizer's only objective is fewer instructions executed (DOCS §8.1). Code size is a hard limit, not a goal: a trade of size for speed (inlining, unrolling, duplication) is taken whenever it lowers the dynamic count and the program still fits in 1,000 instructions. Past the limit, the trades that buy the least speed per instruction are given up first; code generation fails with the size report (CODEGEN.md G6) only when the program doesn't fit even without them.

v1 never trades speed for size on its own: speed is given up only to fit.

**Why.** Instruction capacity is fixed per processor, but a program that fits gains nothing from being smaller, while every executed instruction costs time on every run. The report shows where the size goes, function by function, inlining included, so the programmer can still mark functions, split the program across processors, or use memory instead of scalarized arrays.

**Built.** `compile_program` compiles at speed levels, fastest first, and keeps the first program that fits: every non-recursive function inlined (CALLS.md C2) with an unrolling and duplication budget of 4,000, 2,000, 1,500, 1,000, 500, 150 and 0 IR instructions (OPTIMIZE.md O12, O13, O19, O21, O23), then the size-neutral inlining rule. Code generation then chooses the loop layout by its estimate (CODEGEN.md G4) and spends the room left on tail duplication (G10). The program is lowered and optimized once, and each level starts from a copy of it. When the fastest level doesn't fit, the others are compiled at once and the first that fits is kept. The two loop layouts, and the successors of tail duplication's beam search (G10), are also computed at once. They run on rayon's threads, one per core across the whole compile. The results are combined in a fixed order, so the program doesn't depend on which finishes first. `--no-speed-trades` compiles at the last level only. `mist-bench bench` measures each change on the instructions executed in the emulator.

**Built since.** Past the limit, code generation runs again with each run of equal stores to consecutive elements, such as an array's initialization, written as a loop (4 lines for memory, 6 for keyed storage, instead of one per element). The report says how many became loops. Below the limit they stay unrolled.

**Built since.** Small arrays get an arm for each element at every access (STORAGE.md M9). Larger ones may get them at single accesses (M10). Each level is compiled with and without them, and the estimate chooses. Where an arm would end with the block's branch, the level is compiled without such arms too, and they are kept only if the estimate is at least 5% lower.

**Built since.** The repeated bodies of counted loops (OPTIMIZE.md O21) take lines that tables and copies may use better. So each level is compiled with and without them, and the estimate chooses.

**Built since.** The first level that fits isn't always the fastest: one that unrolls less may leave room for jump tables (STORAGE.md M10) or copies that save more. So when its program has 900 lines or more, or another that it was compiled to and that the estimate put behind has, the next two levels that give another program are finished too, each with all the programs it is compiled to, unless their estimate before tail duplication is over twice the finished program's: the one that looks slowest before it may save the most by it. One that also fills the processor is kept if the estimate (CODEGEN.md G11) puts it at least 5% lower. A shorter program isn't considered: against it, the estimate would compare its guesses about how often loops run. Which levels fit is found without tail duplication, which is most of the work.

**Built since.** With several processors (`processors { … }`, GRAMMAR.md D30), self-contained functions run on helper processors and are called through the helpers' variables; calls to different helpers run at the same time (CALLS.md C7). They move where an estimate of the ticks a run takes says running at the same time saves more than the protocol costs, even when the program fits; a program that then fits no speed level moves its largest functions left until it fits (CALLS.md C8). With processors of several kinds, ticks, not executed instructions, are what placement minimizes: an instruction on a hyper processor takes a third of the time one on a logic processor does.

**Later.** Past the limit, also pick smaller storage strategies, reporting each choice.

---

## Summary

| #  | Area               | v1                                                                  |
|----|--------------------|---------------------------------------------------------------------|
| V1 | Strings            | Immutable, copied; literals, names and printing only                |
| V2 | Generics, traits   | One instance for each list of types; traits, all found when compiling |
| V3 | `Vec`, `Map`       | Library structs with a fixed capacity; no heap                       |
| V4 | Modules            | `import` of files by their path from the program; no packages        |
| V5 | Fixed-size arrays  | Variables, memory, keyed, constant strings, packed or tables, chosen by cost |
| V6 | Keyed arrays       | A category's size; integer keys, range-checked                       |
| V7 | Verification       | Differential testing at every stage; Lean later                      |
| V8 | Instruction limit  | Minimize executed instructions; speed levels, fastest that fits; with several processors, functions on helpers where they cut the ticks and past 1,000, else the report |
