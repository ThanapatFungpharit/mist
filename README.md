# 🌫️ Mist

**A small, statically typed language for Mindustry processors, with a compiler that tries real hard to make your logic run fast.**

Mindustry Logic (MLOG) is a tiny assembly language: `jump 17 greaterThanEq _v0 0.5`, no functions, no arrays, no types, and a hard limit of 1,000 lines per processor. It's fun until a program grows. Mist lets you write the program you have in mind, with structs, enums, `match`, functions, references and arrays, and compiles it into MLOG you can paste straight into the game.

```mist
link reactor = reactor1;
link display = message1;

let fraction = reactor.sensor(@cryofluid) / reactor.sensor(@liquidCapacity);
let safe = fraction >= 0.5;
reactor.set_enabled(safe);

print("Cryofluid: ");
print(floor(fraction * 100));
print("%\n");
if safe then { print("[green]running"); } else { print("[red]stopped: low cryofluid"); }
display.print_flush();
```

Mist turns that into 15 lines of MLOG, and each run executes 12 or 13 of them:

```text
sensor _v0 reactor1 @cryofluid
sensor _v1 reactor1 @liquidCapacity
op div _v0 _v0 _v1
op greaterThanEq _v1 _v0 0.5
control enabled reactor1 _v1
print "Cryofluid: {0}%\n"
op mul _v1 _v0 100
op floor _v1 _v1
format _v1
jump 13 greaterThanEq _v0 0.5
print "[red]stopped: low cryofluid"
printflush message1
end
print "[green]running"
printflush message1
```

The five `print` calls became two `print`s and a `format`. The `if` doesn't jump back to shared code afterwards: the compiler copied the tail into each branch, because the extra lines cost nothing and the skipped jump saves a step every run.

---

## ✨ Why Mist?

### 🚀 Speed is the only goal

Every processor runs a fixed number of instructions per tick, so **instructions executed** is what makes logic feel fast. Mist optimizes for exactly that. Lines matter only as the 1,000-line limit, so Mist happily spends them: it inlines functions, unrolls loops and duplicates code while the program still fits. It compiles your program at several speed levels and keeps the fastest one that fits.

Against [Mindcode](https://github.com/cardillan/mindcode) 3.21.5 on 142 matching programs that print identical output ([full results](research/mindcode-bench/RESULTS.md)):

| Instructions executed (geometric mean) | Mist | Mist `--unsafe` |
|---|---|---|
| ÷ Mindcode's speed goal | **0.83** | **0.82** |
| ÷ Mindcode's size goal | **0.65** | **0.64** |

`--unsafe` leaves out the array bounds checks, which Mindcode never makes. Most programs have none left to remove, but 23 of the 142 run faster, by up to 20%.

Against the better of Mindcode's two goals on each program, Mist with its checks runs fewer steps on 103, the same on 9 and more on 30, with both compilers keeping the recursion stack in a memory bank. The best case is a matrix-chain solver, fully unrolled: **85% fewer** steps. The worst run-length encodes 120 cells, where Mist checks array indices and Mindcode checks none: **34% more** (24% with `--unsafe`).

### 🛡️ Mistakes are caught before the game sees them

Mist has a real type checker, Rust-style ownership and borrowing, definite assignment, exhaustive `match` and constant index checks. It reports every error at once, with no cascades:

```text
error: index 4 is out of range for Array<number, 4> (valid: 0 to 3)
 --> rover.mist:5:6
  |
5 | bins[4] = 1;
  |      ^

error: 'match' is not exhaustive: missing Mode::Guard
 --> rover.mist:6:1
  |
6 | match mode {
  | ^^^^^^^^^^^^

error: aborting due to 2 previous errors
```

### 🎮 It speaks Mindustry

Buildings and units are typed values with methods, and each method compiles to one MLOG instruction, so costs stay visible:

```mist
link post = vault1;

ubind @poly as u {
    let damaged = u.locate_damaged();
    if damaged.found then {
        u.approach(damaged.x, damaged.y, 4);
        u.aim(damaged.x, damaged.y, true);
    } else {
        u.move(post.sensor(@x), post.sensor(@y));
    }
}
```

- `link` names the processor's blocks. `sensor` returns a properly typed value: `@health` is a `number`, `@dead` is a `bool`, `@firstItem` is an `Item`.
- `ubind … as u` scopes a unit to a block, and the checker makes sure no code can bind a second unit behind your back.
- Content constants like `@copper` and `@poly` are checked against the game version's content tables.

### 🧠 Arrays and recursion

MLOG has neither. Mist chooses where each array lives (plain variables, `@counter` jump tables, memory cells or banks, packed bits) by estimating which choice runs fastest. Recursive functions work even without a memory block: if no bank is linked, the stack lives in processor variables.

An index that can't be proven in range is tested, and the program stops when it is wrong. Where you know better and the steps matter, `unsafe { a[i] }` leaves the test out, and the `--unsafe` flag leaves out every one.

### 🔬 Checked against an emulator

The compiler ships with a reference interpreter and an MLOG emulator that follows the game's own `LExecutor`. More than 8,000 tests check that the optimized MLOG does exactly what the source program does, including every world action the program takes.

---

## 🧭 A quick tour of the language

```mist
enum Health { Good, Worn, Critical }
struct Point { x: number, y: number }

func classify(fraction: number) -> Health {
    if fraction < 0.25 then { Health::Critical }
    else if fraction < 0.75 then { Health::Worn }
    else { Health::Good }
}

func swap(a: &mut number, b: &mut number) {
    let t = *a;
    *a = *b;
    *b = t;
}

let mut scores = [0; 4];
for i in 0..@links do {
    let b = get_link(i);
    if b.sensor(@dead) then { continue; }
    // …
}

let label = match classify(0.6) {
    Health::Good => "good",
    Health::Worn => "worn",
    Health::Critical => "CRITICAL",
};
```

Everything is an expression, statements end with `;`, and `if`, `while` and `for` use `then` or `do` before their block. [`examples/09_tour.mist`](examples/09_tour.mist) uses every feature of the language in one program.

A program can also run on several processors. `#[parallel(logic = 4)]` at the top of a file gives it helper processors, and the compiler moves heavy functions to them so they run at the same time as the main program. [`examples/10_helper_processors.mist`](examples/10_helper_processors.mist) runs four workloads this way, one file per processor.

---

## 🏁 Getting started

You need [uv](https://docs.astral.sh/uv/). It fetches Python 3.14 for you, and Mist has no other dependencies, but for the optional [language server](#️-editor-support).

```sh
git clone https://github.com/ThanapatFungpharit/mist.git && cd mist
uv run uvs install                              # compiles and installs `mist` (takes several minutes)
mist examples/02_reactor_safety.mist            # MLOG on stdout
mist examples/02_reactor_safety.mist -o out.mlog
mist examples/08_primes.mist --report           # how many lines, where they went
```

Installing needs a C compiler, as Mist is compiled to native code with mypyc. Without one, set `MIST_MYPYC=0` to install it as plain Python, or skip the install and run `uv run mist-dev` in place of `mist`. The MLOG is the same; it only takes longer to make.

Copy the MLOG, open a processor in the game, use **Import from clipboard**, and link the blocks the program names (`reactor1`, `message1`, …). Useful flags:

| Flag | What it does |
|---|---|
| `--memory cell1 bank1` | let arrays live in memory blocks |
| `--stack bank1` | keep the recursion stack in a memory bank |
| `--report` | print the size report: lines per function, inlining, storage |
| `--no-speed-trades` | don't grow the code to save steps |
| `--unsafe` | check no array index at run time, as if the whole program were in an `unsafe` block |

`mist --help` lists the rest.

### 🖊️ Editor support

The language server is optional. Install it in place of the plain install, then point your editor at `mist lsp` for `.mist` files:

```sh
uv run uvs install-lsps   # mist with the `lsps` extra, mist[lsps]
```

It reports errors as you type and gives hover, go to definition, references, renaming, an outline, completion, signature help, inlay hints and semantic highlighting ([docs/LSP.md](docs/LSP.md)). While changing the compiler, `uv run mist-dev lsp` serves the source as it is (after `uv sync`). In Neovim 0.11 or later:

```lua
vim.filetype.add({ extension = { mist = "mist" } })
vim.lsp.config("mist", { cmd = { "mist", "lsp" }, filetypes = { "mist" }, root_markers = { ".git" } })
vim.lsp.enable("mist")
```

In a JetBrains IDE, add a server with the command `mist lsp` and the file pattern `*.mist` in the [LSP4IJ](https://plugins.jetbrains.com/plugin/23257-lsp4ij) plugin.

### 📚 Examples

| Program | What it does |
|---|---|
| [`01_formation`](examples/01_formation.mist) | Every poly circles the processor on a turning ring |
| [`02_reactor_safety`](examples/02_reactor_safety.mist) | Shuts a thorium reactor down when its coolant runs low |
| [`03_reactors_safety`](examples/03_reactors_safety.mist) | The same for every linked reactor |
| [`04_repair_patrol`](examples/04_repair_patrol.mist) | A poly patrols a building and heals anything damaged nearby |
| [`05_drone_mining`](examples/05_drone_mining.mist) | A poly mines the nearest ore and unloads into a container |
| [`06_item_transport`](examples/06_item_transport.mist) | A poly ferries items from the core to a container |
| [`07_conveyor_upgrade`](examples/07_conveyor_upgrade.mist) | A poly replaces copper conveyors with titanium ones |
| [`08_primes`](examples/08_primes.mist) | Sums the primes below 5,000 with a sieve |
| [`09_tour`](examples/09_tour.mist) | A tour of every language feature |
| [`10_helper_processors`](examples/10_helper_processors.mist) | Four workloads on four processors: `#[parallel]` moves the heavy functions to helpers |
| [`11_inter_processor`](examples/11_inter_processor) | A boss and a worker on two processors, sharing variables by name with `export` and `remote` |

[`examples/README.md`](examples/README.md) lists which blocks each one links.

[`11_inter_processor/`](examples/11_inter_processor) is one example in two files: `boss.mist` and `worker.mist`, a boss and a worker on two processors that share variables by name. Neither works alone. [`examples/README.md`](examples/README.md) has the setup.

---

## ⚙️ How it works

```text
source ─▶ parse ─▶ check ─▶ SSA IR ─▶ optimize & inline ─▶ choose storage ─▶ plan calls ─▶ MLOG ─▶ MLOG passes
```

The optimizer runs SCCP, GVN, load/store elimination, loop optimizations, unrolling and inlining on an SSA IR. A cost model then places each array, and each remaining call is planned: by return address, or with a stack for recursion. The last stage is an MLOG-level pass that, among other things, beam-searches which code paths to duplicate, guided by a static estimate of how often each line runs. Where the stages are independent, they run on threads (Python 3.14 free-threaded).

## 📖 Learn more

| If you want… | Read |
|---|---|
| the whole language and compiler, in one place | [docs/DOCS.md](docs/DOCS.md), the source of truth |
| exact syntax | [GRAMMAR.md](docs/GRAMMAR.md) |
| types, borrowing, diagnostics | [SEMANTICS.md](docs/SEMANTICS.md) |
| buildings, units, sensors | [MINDUSTRY.md](docs/MINDUSTRY.md) |
| how it gets fast | [OPTIMIZE.md](docs/OPTIMIZE.md), [STORAGE.md](docs/STORAGE.md), [CALLS.md](docs/CALLS.md), [CODEGEN.md](docs/CODEGEN.md), [IR.md](docs/IR.md) |
| what's done and what's next | [TODO.md](docs/TODO.md), [DECISIONS.md](docs/DECISIONS.md) |
| how it compares to Mindcode | [research/](research/README.md) |

Each spec records its design choices as numbered decisions, such as `S15` or `W5`, and the code cites them.

## 🤝 Contributing

```sh
uv run uvs check   # ruff, formatting, mypy, and the full test suite: all must pass
uv run uvs fix     # auto-fix lint and formatting
uv run mist-dev examples/08_primes.mist   # the compiler as the source is now, in plain Python
uv run uvs install # update `mist`, compiled with mypyc, about 1.4x faster
uv run uvs build   # the same as a wheel in dist/
```

`mist` is the source as it was when you last installed it. When the code has changed since (formatting and comments don't count), it says so on stderr and runs the old build. To have it build and install the new one first, which takes several minutes, copy `.env.example` to `.env`, which sets `MIST_AUTO_BUILD=1`. While changing the compiler, use `mist-dev`.

[CLAUDE.md](CLAUDE.md) covers the pipeline, conventions and common pitfalls. One rule matters most: optimizations must be general compiler improvements, never tuned for a particular benchmark.

## 📄 License

[MIT](LICENSE)
