# 🌫️ Mist

**A small, statically typed language for Mindustry processors, with a compiler that works hard to make your logic run fast.**

Mindustry Logic (MLOG) is a tiny assembly language: `jump 17 greaterThanEq _v0 0.5`, no functions, no arrays, no types, and at most 1,000 lines on a processor. Mist lets you write the program you have in mind, and compiles it to MLOG that you paste into the game. No mod is needed.

```mist
link reactor = reactor1;
link display = message1;

let fraction = reactor.sensor(@cryofluid) / reactor.sensor(@liquidCapacity);
let safe = fraction >= 0.5;
reactor.set_enabled(safe);

print("Cryofluid: ");
print(floor(fraction * 100));
print("%\n");
if safe { print("[green]running"); } else { print("[red]stopped: low cryofluid"); }
display.print_flush();
```

Mist turns that into 15 lines of MLOG, of which each pass runs 12 or 13:

```mlog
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

Three `print`s became one and a `format`, and the end of the program was copied into both branches, which saves a jump.

## ✨ Features

- **A real language.** Structs, enums, methods, `match`, functions, closures, generics, operators and overloads for your own types, arrays, lists, tuples and modules. All of it is settled while compiling, so abstractions cost nothing by themselves.
- **Mistakes are caught before the game sees them.** Static types, ownership and borrowing in the style of Rust, exhaustive `match`, and checked array indices. The checker reports every mistake at once.
- **It speaks Mindustry.** Buildings and units are typed values with methods: `b.sensor(@health)` is a `number`, `@firstItem` an `Item`. World processors and communication between processors are covered too.
- **Speed is the only goal.** The compiler minimizes the instructions *executed*, and spends lines up to the limit of 1,000 to do so.
- **Arrays and recursion,** which MLOG has not. The compiler picks a storage for each array, with or without memory blocks.
- **Several processors.** `processors { logic: 4 }` moves heavy functions to helper processors that run at the same time.
- **A language server** in the same binary, for errors, completion and more in your editor.

An example of the errors:

```mist
enum Mode { Patrol, Guard }

let mut bins = [0; 4];
let mode = Mode::Patrol;
bins[4] = 1;
match mode {
    Mode::Patrol => print("patrol"),
}
```

```errors
error: index 4 is out of range for Array<number, 4> (valid: 0 to 3)
 --> main.mist:5:6
  |
5 | bins[4] = 1;
  |      ^

error: 'match' is not exhaustive: missing Mode::Guard
 --> main.mist:6:1
  |
6 | match mode {
  | ^^^^^^^^^^^^

error: aborting due to 2 previous errors
```

## 🏁 Quick start

You need [Rust](https://rustup.rs/) 1.96 or later.

```sh
git clone https://github.com/ThanapatFungpharit/mist.git && cd mist
make install                                              # puts `mist` in ~/.cargo/bin
mist examples/02_reactor_safety.mist -o reactor.mlog
```

Without `make`, run `cargo install --locked --path crates/mist-cli`. To remove it, run `make uninstall`. Both take `ROOT=folder`, to use `folder/bin` instead.

Then, in the game:

1. Link the blocks that the program names, here `reactor1` and `message1`, to a processor.
2. Open the processor, choose **Edit**, then **Load from Clipboard**, with the contents of `reactor.mlog` on your clipboard.

[Getting started](docs/guide/getting-started.md) goes through this step by step, with a first program of your own.

## 🧭 A taste of the language

```mist
link post = vault1;
link display = message1;

enum Health { Good, Worn, Critical }

impl Health {
    func of(b: Building) -> Health {
        let fraction = b.sensor(@health) / b.sensor(@maxHealth);
        if fraction < 0.25 { Health::Critical }
        else if fraction < 0.75 { Health::Worn }
        else { Health::Good }
    }
}

// Lists the damaged blocks linked to the processor.
let mut damaged: Vec<Building, 8> = Vec::new();
for b in links() {
    if Health::of(b) != Health::Good and not damaged.is_full() { damaged.push(b); }
}
for b in damaged {
    print(b, match Health::of(b) { Health::Critical => ": critical\n", _ => ": worn\n" });
}
display.print_flush();

// Sends a poly to repair what is broken, or home.
ubind @poly as u {
    let spot = u.locate_damaged();
    if spot.found {
        u.approach(spot.x, spot.y, 4);
        u.aim(spot.x, spot.y, true);
    } else {
        u.move(post.sensor(@x), post.sensor(@y));
    }
}
```

[`examples/`](examples/README.md) has complete programs: reactor safety, drone mining, item transport, a formation, and more. [`09_tour.mist`](examples/09_tour.mist) uses nearly every feature.

## 📖 Documentation

| | |
|---|---|
| **Learn** | [Getting started](docs/guide/getting-started.md), then the tutorial, from [language basics](docs/guide/language-basics.md) to [units](docs/guide/units.md) and [world processors](docs/guide/world-processors.md) |
| **Copy a program** | [Recipes](docs/guide/recipes.md) for common jobs, [`examples/`](examples/README.md) |
| **Solve a problem** | [Troubleshooting](docs/guide/troubleshooting.md), [Performance and limits](docs/guide/performance.md) |
| **Set up** | [The `mist` command](docs/guide/command-line.md), [Editors](docs/guide/editors.md) |
| **Look up** | [Mindustry operations](docs/MINDUSTRY.md), [Semantics](docs/SEMANTICS.md), [Grammar](docs/GRAMMAR.md) |
| **Work on Mist** | [CONTRIBUTING.md](CONTRIBUTING.md), [Design and architecture](docs/DOCS.md) |

[docs/README.md](docs/README.md) lists every page. The examples in the guide and in this file are compiled, and their output compared, by the tests.

## 🚀 How fast is it?

Against [Mindcode](https://github.com/cardillan/mindcode) 3.21.8, on 142 pairs of programs that print the same ([method and full results](research/mindcode-bench/RESULTS.md)):

| Instructions executed (geometric mean) | Mist | Mist `--unsafe` |
|---|---|---|
| ÷ Mindcode's speed goal | **0.68** | **0.67** |
| ÷ Mindcode's size goal | **0.53** | **0.52** |

Mist's figures include its array bounds checks, which Mindcode doesn't make and `--unsafe` leaves out. With both recursion stacks in a memory bank, Mist runs fewer steps than the better of Mindcode's two goals on 128 programs, the same on 5 and more on 9. Two of the programs, `sieve` and `pascal-row`, Mist works out almost entirely while compiling, which lowers its figures. The runs were made in emulators, not in the game.

## 🔬 Is it right?

The repository has a reference interpreter and an MLOG emulator that follows the game's own source. The tests compile hundreds of programs, with arrays in every kind of storage, and check that the optimized MLOG does what the program says, with every action in the world. The target is build 160+ of the game (v8).

## 🤝 Contributing

Bug reports and changes are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains the setup, the tests and the conventions.

## 📄 License

[MIT](LICENSE)
