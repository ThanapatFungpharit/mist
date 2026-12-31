# Getting started

This page takes you from nothing to a Mist program running on a processor in Mindustry. You need no experience with Mindustry Logic (MLOG), and only a little with programming.

## What Mist does

A processor in Mindustry runs MLOG, a small assembly language: one instruction on each line, jumps to line numbers, no functions, no types, and at most 1,000 lines. You write a program in Mist, `mist` turns it into MLOG, and you paste the result into a processor. The game needs no mod: it only ever sees ordinary MLOG.

## Install the compiler

You need [Rust](https://rustup.rs/) 1.96 or later, and `git`.

```sh
git clone https://github.com/ThanapatFungpharit/mist.git
cd mist
make install
```

This compiles `mist` and puts it in Cargo's folder for programs, usually `~/.cargo/bin`. Without `make`, run `cargo install --locked --path crates/mist-cli`. Check that it works:

```sh
mist --help
```

If your shell doesn't find `mist`, add `~/.cargo/bin` to your `PATH`.

## Your first program

Save this as `hello.mist`:

```mist
link display = message1;

print("Hello from Mist!\n");
print("Links: ", @links);
display.print_flush();
```

- `link display = message1;` gives the message block that the game calls `message1` the name `display`.
- `print` adds text to the processor's text buffer. `@links` is a variable of the game: how many blocks the processor is linked to.
- `display.print_flush()` shows the buffer on the message block, and empties it.
- Every statement ends with `;`.

Compile it:

```sh
mist hello.mist
```

`mist` writes the MLOG to the terminal:

```mlog
print "Hello from Mist!\nLinks: "
print @links
printflush message1
```

The compiler joined the first two texts, because one `print` runs faster than two. To write a file instead, use `mist hello.mist -o hello.mlog`.

## Put it in the game

1. Build a processor and a message block near each other. A micro processor reaches 10 tiles.
2. Tap the processor, then tap the message block to link them. The game shows the name of the link, here `message1`.
3. Tap the processor again and open its editor with the pencil button.
4. Copy the MLOG on your computer. In the editor, choose **Edit**, then **Load from Clipboard**.
5. Go back. The message block shows your text.

The names must match. If the game called the message block `message2`, either write `message2` in the program or link the blocks in another order. [Blocks and sensors](blocks-and-sensors.md#link-a-block) explains where the names come from.

## A program runs again and again

When a processor reaches the end of its program, it starts over from the first line. So a program is usually written as **one pass**: look at the world, decide, act. You don't need a loop around it.

Variables of the processor keep their values from one pass to the next in MLOG, but **a Mist `let` starts afresh on each pass**, since the line that sets it runs again:

```mist
link display = message1;

let mut count = 0;
count += 1;
print(count);
display.print_flush();
```

```output
1
```

This shows `1` for ever. To count passes, keep the program in a loop, so that it never starts over:

```mist
link display = message1;

let mut count = 0;
while true {
    count += 1;
    print(count);
    display.print_flush();
    wait(1);
}
```

Variables declared with `expose` also keep their value from pass to pass: see [Several processors](several-processors.md#exposed-variables).

## A program that does something

This one turns a thorium reactor off while it has too little coolant. Link the reactor and a message block.

```mist
link reactor = reactor1;
link display = message1;

let coolant = reactor.sensor(@cryofluid) / reactor.sensor(@liquidCapacity);
let safe = coolant >= 0.5;
reactor.set_enabled(safe);

print("Coolant: ", floor(coolant * 100), "%\n");
print(if safe { "running" } else { "stopped" });
display.print_flush();
```

`reactor` is a `Building`, a type of Mist's own for blocks in the world. `sensor` reads something about it and `set_enabled` turns it on or off. An `if` is an expression: it has a value, which `print` takes here.

## When something is wrong

Mist checks a program before it writes any MLOG. Each error says where it is:

```mist
let mode = "fast";
let speed = mode * 2;
```

```errors
error: '*' needs numbers, found a str
 --> main.mist:2:13
  |
2 | let speed = mode * 2;
  |             ^^^^

error: aborting due to 1 previous error
```

Add `--docs` to the command to see which rule each error is about, as in `SEMANTICS.md §3.1`, and `mist explain SEMANTICS.md 3.1` to read it. [Troubleshooting](troubleshooting.md) lists the errors that people meet most.

## Where to go next

- [Recipes](recipes.md) has short programs for common jobs, to copy and change.
- [Language basics](language-basics.md) starts the tutorial of the language, one page for each subject.
- [Blocks and sensors](blocks-and-sensors.md) starts the part about the game.
- [Editors](editors.md) sets up errors, completion and more as you type.
- [`examples/`](../../examples/README.md) has complete programs to paste and change.
