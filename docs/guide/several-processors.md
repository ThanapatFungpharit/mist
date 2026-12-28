# Several processors

Sharing values between programs, and running one program on several processors. Before: [Displays and text](displays-and-text.md). Next: [World processors](world-processors.md).

There are two ways, for two needs:

| You want | Use |
|---|---|
| programs of their own that exchange values | `expose` and `remote` |
| one program to run faster, or to fit | `processors { … }` |

## Exposed variables

`expose` declares a variable that other processors can read and write:

```mist
expose target_x: number;
expose target_y: number;
expose is_ready: bool;

if is_ready {
    ubind @poly as u { u.approach(target_x, target_y, 3); }
}
```

- It is declared at the top level, without a value. It is visible in functions.
- It starts as `null`, which counts as 0 and false, and **keeps its value from pass to pass**. So it is also the way to remember something without a loop around the program.
- Its type is `number`, `bool`, `str`, `Unit`, `Building` or content. For an enum, share `number(e)`.
- Another processor may change it between any two lines. Take a copy, `let x = target_x;`, where the value must stay the same.
- It can't be lent with `&`, and its name can't end with a digit, start with `_`, or be the name of an item, liquid, unit or block.

## Remote variables

The other program links the processor with `remote`, and lists the variables it uses:

```mist
remote drone = processor1 { target_x: number, target_y: number, is_ready: bool }

drone.target_x = @thisx + 10;
drone.target_y = @thisy;
drone.is_ready = true;
```

`drone` is a `Building` as well, so `drone.sensor(@enabled)` works.

The two programs are compiled apart, so **nothing checks that they agree**. If a name is spelled differently, writing does nothing and reading gives `null`.

## Ask and answer

Two processors don't run in step. To hand over work, number the requests, and write the number last:

```mist
remote worker = processor2 { size: number, request: number, answer: number, answered: number }

func ask(size: number, id: number) -> number {
    worker.size = size;
    worker.request = id;
    repeat {} until worker.answered == id;
    worker.answer
}

print(ask(100, 1));
```

[`examples/11_inter_processor`](../../examples/11_inter_processor) has both sides of it.

Shared memory works too: link the same memory cell to both, and use [`read` and `write`](blocks-and-sensors.md#memory-cells-and-banks).

## One program on several processors

`processors` says which processors a program may use, and of which kind each is. `main` runs the program, and the others have the names that the game shows when you link them to it:

```mist
processors { main: logic, processor1: logic, processor2: micro }

link display = message1;

func primes_below(n: number) -> number {
    let mut count = 0;
    for k in 2..n {
        let mut is_prime = true;
        let mut d = 2;
        while is_prime and d * d <= k {
            if k % d == 0 { is_prime = false; }
            d += 1;
        }
        if is_prime { count += 1; }
    }
    count
}

func longest_chain(limit: number) -> number {
    let mut best = 0;
    for start in 1..limit {
        let mut n = start;
        let mut steps = 0;
        while n != 1 {
            n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 };
            steps += 1;
        }
        best = max(best, steps);
    }
    best
}

let primes = primes_below(1000 + @links);
let chain = longest_chain(300 + @links);
print(primes, " ", chain);
display.print_flush();
```

Where all are of one kind, a count is enough, with the main one included: `processors { logic: 4 }`. The helpers are then `processor1`, `processor2` and so on.

The kinds matter, as a hyper processor runs 25 instructions a tick, a logic one 8 and a micro one 2. The main one can be of any kind.

The compiler moves functions to the other processors, the **helpers**, where that finishes the program sooner or makes it fit. Here it moves `primes_below` to one, which works while the main processor runs `longest_chain`. The result is the same as on one processor.

- Compile with `-o`: `mist work.mist -o work.mlog` writes the main program to `work.mlog`, and that of the helper to `work.processor1.mlog`. More helpers have a file each.
- Add `--report` to see which kind of processor each program is for.
- `mist` then shows what to link, from the main processor only. The helpers need no link back, as the main one also reads their results:

  ```text
  Connections:
    main (logic)            work.mlog
    ├─ processor1 (logic)   work.processor1.mlog, runs primes_below
    └─ message1
  Link from main only: helpers need no link back.
  Not needed: processor2
  ```

- Paste each file into its own processor, and link them in the order shown. The game numbers processors in the order you link them, so one without a program may be listed too, to keep the numbers right. Check that each name is on a block of the kind that you declared: nothing else does.
- A helper that isn't linked, or doesn't run its program, isn't noticed: its results are then `null`.

What can move, and when it helps:

- Functions that just calculate: from numbers and other single values to numbers and other single values.
- Loops that just calculate, even outside any function. In the list of connections, such a loop is `main.loop1`, the first of the program, or `patrol.loop1`, the first in `patrol`.
- Where the program doesn't fit otherwise, functions that sense, or that command the unit they are given, as `func flee(u: Unit, x: number)` does. The main processor waits for them, so units get their commands in the same order. This makes a program fit, not run faster.
- One that prints, draws, waits, uses a linked block, takes an array or has a `ubind` of its own stays. So does every function that commands a unit, where the program reads `@controller`: the game would name the helper there, not `@this`. If a program is still too large, move such code out of the functions that command units, or add a processor.
- Each function lives on one helper, so two calls of the **same** function never run at the same time. Two different functions can.
- After a call to a helper, the main processor goes on with what comes next, loops, `if`s and unit commands included, and waits only where the result is needed. So call early, and use the result late. It waits at once where the function may stop the program, as with an index that isn't proved in range, or where the code may `return` before the use. A function that never ends still hangs the program, but only where it waits for the result.
- It pays for heavy work only, as asking a helper takes instructions too. The compiler uses no helper where it estimates that none pays, and `--report` shows it.
