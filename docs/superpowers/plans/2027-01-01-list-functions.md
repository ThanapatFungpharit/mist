# List, array and number functions: implementation plan

**Goal:** `retain`, `index_where`, `count`, `sort_by`, `clamp` and `rescale` in the library, without an import.

**Spec:** `docs/superpowers/specs/2027-01-01-list-functions-design.md`

**Architecture:** They are written in Mist: in `vec.mist`, `number.mist` and a new `array.mist`. The last two are read only with a program that uses or declares one of their names, as the constants of `number` are. `Layers` treats a library file as the home of the type it is for, so they are seen in every file (S52).

## Constraints

- No exception to S52: a program's own needs `overload`.
- No program of `bench` and `examples` changes its MLOG.
- No function runs more instructions than the spec's table says for a loop by hand, but for `clamp` and `rescale` (7).

## Review focus

- An empty `Vec`, one element, all or none kept, a full one.
- Elements that move (structs), and `Unit`s, whose test calls a method.
- Equal keys keep their order.
- Use only from a module, and on a constant array.
- `rescale` where the first scale is empty gives `c`.

## Tasks

- [x] 1. **Functions.** `crates/mist/tests/suite/lists.rs` with literal output, run by interpreter and emulator. Then `syntax/{vec,array,number}.mist`, the loading in `syntax/parser.rs` (`NUMBER_FUNCTIONS`, `ARRAY_FUNCTIONS`, and a test that they name what the files have), and `is_everywhere` in `semantics/layers.rs`.
- [x] 2. **Errors.** Tests for a clash with and without `overload`, in a program, a module and a trait. Then `check_layer` in `checker/overloads.rs`: a clash with a trait's function is reported at that function (S43): "'Vec' has a function 'count' already: give the one of the trait 'Count' another name".
- [x] 3. **Editors.** A test in `crates/mist-lsp/tests/features.rs`: completion after `.` offers them on a `Vec`, an array and a number, and hover shows their comment.
- [x] 4. **Docs.** SEMANTICS.md S31, S43, S44 and the table, the guide (arrays and lists, library, recipes), the changelog, and `the_reference_names_everything_built_in`.
- [x] 5. **Measure.** The spec's table, `bench --compare`, and the three projects rewritten in a scratch folder. The results go under Outcome in the spec.
