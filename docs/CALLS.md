# Mist — Call Lowering

This document specifies call lowering (DOCS.md §7.3): which calls are inlined, how the rest are marked for code generation, how recursive calls keep the values they still need, and which functions run on helper processors (§8). It sits between optimization (OPTIMIZE.md), storage selection (STORAGE.md) and code generation (CODEGEN.md).

Each design choice is a numbered **Decision C*n***, which the code cites. §9 lists them.

---

## 1. Where call lowering runs

**Decision C1: call lowering runs in two steps, around storage selection.**

1. **Before storage selection: inlining** (§3) and **recursive tail calls as loops** (§4). Both are IR-to-IR transformations, and the optimizer runs again afterwards. An inlined body is optimized together with its call site: constant arguments fold into it (DOCS §7.3), and arrays it takes by reference become the caller's arrays before storage is chosen.
2. **After storage selection: planning** (§5, §6). Every call that is left is marked with its strategy, tail calls are marked, and each call that can re-enter an active function gets explicit `save` and `restore` instructions around it. The stack these use is laid out like an array (STORAGE.md), in storage that storage selection has left free.

Code generation then emits each call from its marks: argument copies into the callee's frame, the return address, the jump, and `set @counter` to return (DOCS §7.3).

---

## 2. The call graph

The call graph has an edge from each function to each function it calls. A function is **recursive** if it is on a cycle, including mutual recursion and a function that calls itself. The cycles are the graph's strongly connected components (Tarjan's algorithm), so two functions are in the same cycle exactly when they are in the same component.

The entry function is never called, so it is never recursive.

---

## 3. Inlining

**Decision C2: inline in two cases, callees first.**

- A function marked `inline` is inlined at every call site. The checker already reports `inline` on a recursive function (SEMANTICS.md).
- Any other non-recursive function is inlined at every call site when that is no worse in size (DOCS §7.3 step 3). With `B` the size of the body, `p` the argument copies of a call and `k` the number of call sites:

  $$k \cdot B \leq B + 1 + k \cdot (p + 2)$$

  `B` counts the IR instructions and terminators of the body, an estimate of its MLOG size before storage and code generation. `p` counts the scalar arguments: array arguments are passed by layout (STORAGE.md M2) and cost no copy.

This size rule predates the speed objective (DOCS §8.1, DECISIONS.md V8). It is now the fallback: at every speed level but the last, **every non-recursive function is inlined** (`prepare_calls(speed=True)`), since a call executes its argument copies, a jump and a return that an inlined body doesn't, and constant arguments fold into the copy. The rule above applies only when the program would not fit otherwise, or with `--no-speed-trades`.

Functions are inlined callees first, in a postorder of the call graph, so a body is inlined after its own calls have been. A function that is no longer called after inlining is removed. So is one that the program never calls, at the end of `calls::expand`: also a function whose calls all ran while compiling (OPTIMIZE.md O24).

**Not into recursion when the callee has local arrays.** Its arrays would become the recursive caller's local arrays, which are saved whole, element by element, around every re-entering call that they outlive (§6). Keeping the call is cheaper: the callee's arrays are static. Such call sites keep the call, and the function stays when any does.

Inlining copies the callee's value ranges and its unchecked `elem` marks into the caller. That is sound: they were proven without any facts about the callee's parameters, and the optimization that follows can only tighten them.

**How a call is inlined.** The block with the call is split after the call; the rest becomes a **continuation block** whose parameters are the call's scalar results. The callee's blocks are copied with fresh values. Its scalar parameters become the call's arguments, and its array parameters the caller's arrays, which is the same storage as passing them by reference (IR.md I6). Its local arrays get fresh copies per call site. Each `return` becomes a jump to the continuation, passing the returned values; a returned array is copied into the call's destination array first, and move elimination (STORAGE.md M1) usually merges it away. The caller has world effects if either function had them.

---

## 4. Recursive tail calls

**Decision C3: a function's tail calls to itself become a loop.** A call `r = f(args)` in `f`, followed directly by `return r` (the call's results, in order), becomes a jump back to the start of the body with the arguments as the new parameter values. The function's body gets a loop header whose parameters replace the function's parameters. No frame is saved and no return address is pushed: DOCS §7.3, "A recursive call in tail position saves nothing and compiles to a loop."

The function's entry block has no parameters (IR.md I1), so the transformation adds a new entry block that jumps to the old one, which becomes the loop header with fresh parameters standing for the function's parameters.

Only scalars can be rebound this way: arrays are storage, not values. A self-call qualifies only if each of its array arguments is the function's own array parameter in the same position. `f(b, a, n - 1)`, which swaps two array parameters, stays a call.

The results of a call include the final values of its `&mut` scalar arguments, and a `return` ends with the final values of the function's own `&mut` parameters (IR.md I6). The condition "followed by a `return` of its results, in order" compares the whole lists, so a call qualifies only when those line up.

As built, a call counts as followed by a `return` also when its block jumps to a block that does nothing but return, passing the call's results as that block's parameters. Optimization leaves the `return` of an `if` in such a join block.

A function whose only recursion was such a call is no longer recursive afterwards.

A tail call to another function is only marked (§5): code generation passes the caller's own return address on (DOCS §7.3, "Tail calls").

---

## 5. Strategies

**Decision C4: every call left after inlining is marked, and call-by-address is the default.**

- A function is either **by address** (non-recursive) or **stack** (recursive). Both use a static frame: fixed variables for its parameters, its values and its return address (DOCS §7.3). The values are named as in STORAGE.md M7, so the frame is the function's `_v…` names, which it shares only with functions that can't be active at the same time.
- A call is a **tail call** when it is followed directly by a `return` of its results, in order. Code generation then forwards the caller's return address and jumps, instead of storing a new one.
- **Results are passed in shared variables**, one for each result position (`_r0`, `_r1`, …), the same for every function, and read right after the call returns. That is what makes forwarding valid: when `f` tail-calls `g`, `g` returns straight to `f`'s caller, which reads `g`'s results where it expects `f`'s. With a result variable per function (`f_result`), `f`'s caller would read the wrong variable, and a tail call could not be forwarded or skip saving the return address. The interpreter passes results itself, so this rule is checked only by code generation's own tests.

---

**Decision C11: a function that calls itself in one place becomes two loops** (`calls::linear`), where what follows the call can do without a stack. `if n <= 1 { 1 } else { n * fact(n - 1) }` goes down to the base case, running what comes before the call each time, and then up, running what follows it, until it is back at the call from outside.

- What is needed after the call must come from the parameters: from those that the call passes on unchanged, and those it passes as `p + c` with a constant whole `c`, where going up takes `c` off again. A few operations on them may be computed again, and elements loaded again if the function writes no array: at most two instructions for each value needed, and four. An element reference made before the call, as in `a[n] += 1; f(a, n - 1); a[n] *= 2;`, counts too.
- **Whole numbers.** A parameter that steps must be whole in every call (C10).
- **When it is back.** A parameter that steps tells: it has the value it was given. Without one, or where none is whole, a counter goes up on the way down, so nothing need be whole: `1 + depth(n - 1)` works for any `n`.
- Local arrays keep the stack, as does a call in a loop, one of two calls, and a function on a cycle with another. Array parameters must be passed on in their place.
- This runs after the first round of inlining, which shows what the calls pass, and another follows: the loops may be inlined where the function is called.
- Without a stack, nothing limits the depth. **A recursion that never ends goes on forever, as a tail call's does (C3), where it would have stopped on a full stack.**

---

## 6. The stack

A call **re-enters** when its callee is in the same cycle as the caller: the callee may call the caller again, which writes over the caller's static frame. Calls to functions outside the caller's cycle don't re-enter, and need nothing more than call by address.

**Decision C5: save exactly the values live after a re-entering call, and the return address.**

- Around each re-entering call, `save v1, …` before it keeps the caller's values that are live after the call on the stack (not counting the call's results, nor the parameters that C9 and C10 leave out), and `restore v1, …` after it reads them back into the same variables. The return address is saved too, unless the call is a tail call. What is on the stack already isn't written again, and what isn't needed yet isn't read (C12). Liveness is the one used for names (STORAGE.md M7), where using an element reference keeps its offset or key live: an element of a memory or keyed array used after the call has its offset or key saved.
- `save` and `restore` are the only instructions that break SSA: `restore` writes values that are already defined. They are added last, after all optimization, and the optimizer must not run afterwards.
- Each saved value costs about two instructions to write and two to read (DOCS §7.3).
- **With a memory stack, return addresses live on it** (CODEGEN.md §4.1). A call to a function that uses the stack writes its return line there and the function returns with `read @counter`, so the return address is never copied into a variable, saved and restored. The line is in slot 0 of the called function's part (C12). The check of a `save` counts that slot too, and the depth proof below needs one slot more than the `save`s take, for the innermost call.

**Decision C9: a parameter that every call in its cycle passes on unchanged is never saved.** A re-entering call writes into the callee's frame only what its arguments say. A parameter whose argument, in every call in the cycle (tail calls included), is the calling function's own parameter that qualifies in turn keeps the value it was first given for as long as anything in the cycle is active, so saving and restoring it around a call changes nothing.

- **Groups.** Qualifying parameters form groups, joined by the calls that pass one to another: `walk(n + 1, m, limit)` joins `walk`'s `m` to itself, and with `f(k, m)` calling `g(m, k)` and `g(m, k)` calling `f(k - 1, m)`, `f`'s second parameter and `g`'s first are one group. Within one entry into the cycle from outside, every member of a group holds the value the first call gave it, so a call writes into each member's variable the value it already holds. A group may hold at most one parameter of each function: `h(b, a, n - 1)` from `h(a, b, n)` would join `a` and `b`, which differ, so both stay saved. A parameter passed anything else (a changed value, a constant, another value) doesn't qualify, nor does one fed by a parameter that doesn't; this is computed as a greatest fixed point.
- **Its variable is its own.** The parameter's value lives in its variable only if nothing else writes it. Within a function, naming (STORAGE.md M7) gives a slot to another value once the parameter is dead, so naming **reserves** the slot of each such parameter for the whole function. Other functions of the cycle, and the functions they call, have their own slots already. A parameter whose slot a block parameter shares is left out: reserving it would undo the coalescing that removed a copy on a jump's edge, an instruction that runs every time, while other values just move to another slot for free.
- `&T` and `&mut T` scalar parameters are copied in (DOCS §7.3), so they are values like any other: a borrowed `&m` passed on as `m` qualifies; a `&mut acc` written before the call passes a new value and doesn't.
- Each parameter left out saves a push and a pop per re-entering call: about four instructions with a memory stack, eight with a keyed one, and a stack slot per level.

**Decision C10: a parameter that steps by a constant is undone, not saved** (`calls::undo`). `fib(n - 1)` leaves `n - 1` in `n`'s variable, and it is still there when the call returns, if every call of `fib` leaves its parameter as it was given. Adding 1 then gives `n` back: one instruction, where a push and a pop take four, or eight with a keyed stack.

- For a function that is on no cycle with another. Its variable is reserved, as in C9. A call that passes something else for the parameter, neither the parameter nor a step from it, saves it, also where nothing needs it afterwards.
- **Whole numbers.** `0.1 - 1 + 1` isn't `0.1`, so the parameter must be a whole number in every activation: each call, from outside and from the function itself, passes a number whose range is of whole ones within 2⁵¹, or a step of at most 4,096 from another such parameter (`calls::steps`, a greatest fixed point over the program). Calls that step are taken to stay within 2⁵², as counters are (OPTIMIZE.md O10).
- **When.** Where the estimate says it runs less than saving. Reserving the variable may cost a copy to a block parameter that shared it, which is counted.
- **Steps are joined.** The undoing waits until something needs the parameter (`Emitter::shifted`). Another step from it takes the two at once, so between `fib(n - 1)` and `fib(n - 2)` there is one `op sub`. A step that is used after the call, as in `f(n - 1) + f(n - 1)`, is computed again rather than saved, and then costs nothing.

**Decision C12: what an activation keeps has a slot, and stays there from one call to the next** (`calls::frame`). In `f(n - 1) + f(n - 2) * x`, `x` is written to the stack before the first call and read after the second. In between it stays where it is.

- **Slots.** An activation's part of the stack starts where `_sp` is when it is called. Slot 0 is for the return address, then each value of a `save` has one, then the elements of its arrays. A call leaves exactly the slots of its `save`, without gaps, and the called function's part starts right after them. So the stack is as deep as if each call pushed and popped everything. A value keeps its slot from one `save` to the next, unless that leaves a gap. The values that the most calls keep get the first slots.
- **A `save` writes** what isn't sure to be in its slot: what no earlier `save` put there on some way to the call, what was in a slot that an earlier call gave to the function it called, and what has been defined again since, as in a loop. This goes forward over the blocks, keeping what all ways into a block agree on.
- **A `restore` reads** what is used before the next `save` on some way from there, where being written by that `save` is a use. This goes backward over the blocks. The return address is used by a `return` and a tail call, and a parameter that is kept (C9, C10) by both and by every re-entering call. Printed, what stays where it is stands in parentheses: `restore (y), (@ret)`.
- **Arrays** are written before each call and read after it, as they may change at any store.
- **Other calls.** A call without a `save`, of a function on another cycle or one that leads to a cycle, leaves nothing of the caller's part but a return address in memory: the values are all in their variables then. Everything is read back before such a call and written again after it if needed. Other functions don't touch the stack, and their calls change nothing.
- **The pointer** goes straight to the next slot used (CODEGEN.md §5).

**Decision C6: the stack lives in a memory block given by `--stack`, or in keyed variables.**

- If `--stack cell1` names a block, the stack is that block. Build 160's memory keeps any value (STORAGE.md §8.4), so every saved value qualifies.
- **Memory keeps every value** (STORAGE.md §8.4), so the block holds any stack.
- The block must not also be one of the `--memory` blocks. Return addresses are numbers and always fit.
- Otherwise the stack is keyed (DOCS §7.3, "Stack") in a content category that no keyed array uses, with at most as many slots as the category has entries (262 in `block`, the largest in the v8 table). When the depth is proved bounded (below), the keyed stack gets only the slots it can reach, so it declares only those names.
- **Arrays make room.** Beside a keyed stack, each array is keyed in the smallest category that holds it, not the largest (STORAGE.md §5.3), which costs nothing at run time. Where that leaves no category, or room for fewer than 8 calls inside each other by the largest `save`, storage is selected again with each category left out in turn, the largest first, until the stack holds more. Arrays then share the others, and may pay an `add` for it.
- **A small stack is warned about.** Where it still holds fewer than 8 calls, and the depth isn't proved to fit, the compiler says how many it holds and suggests `--stack`.
- When neither is possible, compilation fails with an error that names the recursive functions (DOCS §7.3).
- **Overflow.** Every `save` checks that the stack has room for what it pushes and executes `stop` when it doesn't (DOCS §7.3, "Overflow"). When the depth is proved bounded and the deepest stack fits, every `save` is marked `unchecked` and no check is emitted. The proof (`calls::bound`) covers one shape: a self-recursive function, the only one that saves, with a `number` parameter `p` that every outside call passes at most `M` (a constant or a value whose range says so), every call to itself passes as `p - c` with a constant `c ≥ 1`, and every saving call is reached only through branches showing `p > L` or `p ≥ L` (not `p == L`: MLOG's `equal` has a tolerance). Then at most `⌊(M − L)/c⌋ + 1` saves are active at once. `fib(10)` fits the keyed stack unchecked this way, with 18 slots. The interpreter asserts that an unchecked `save` never overflows. Otherwise, a `save` dominated in its function by a checked `save` of at least as many slots needs no check of its own: both start from the same place, that of the function's part (C12). `fib` checks once per activation instead of before each of its two calls.

**Arrays local to a recursive function** have one static storage, like its values, so a re-entering call would overwrite them. Around each re-entering call, every local array that may be used after it (a later access reachable from the call; arrays have no SSA liveness) is saved element by element after the values, and restored before them. Storage selection records which array each `address` and `key` belongs to, so a `load` or `store` after the call is found even when its `address` was hoisted above it. An element costs a slot and, in code, a `read` of a memory or keyed element through a temporary plus the push, or just the push for a scalarized one. A memory stack takes any array's elements.

What may be used after a call is found going back over the function: a load, a copy or a call uses an array, and writing all of it, by a copy, a call's result or a store to each element as in `[1, 2, 3]`, means that what it held before isn't needed. So an array that is made anew after the call isn't saved, nor is one that the call itself gives back. Arrays that a recursive function takes and returns are in STORAGE.md M11.

---

## 7. Checking it

The reference interpreter (IR.md §8) can run a program **with static frames**: every value lives in its named variable (STORAGE.md M7) in **one set of variables for the whole program**, shared by every call, as in MLOG, instead of one set per call. A recursive call then writes over its caller's frame, exactly as it would in game, unless `save` and `restore` put the live values back. `save` and `restore` write and read only the slots planned (C12), of a stack of the planned capacity, and a full stack stops the program. The tests run every program after inlining, storage selection and planning, with static frames, and require the same output as before optimization.

**For code generation.** Copying arguments into the callee's frame is a parallel copy, as the copies on a jump's edge are (STORAGE.md M7): `f(b, a)` called from inside `f` with its own parameters swapped must not write `a` before reading it. The interpreter reads every argument before writing any parameter, so it can't catch a code generator that gets this wrong.

**As built**, the behavior tests run every program through inlining, storage selection and planning, with static frames, twice: with `--stack bank1`, where every program must print what it printed before optimization; and with no `--stack`, where the stack is keyed with up to 262 slots and a program may instead stop on overflow, as `depth(300)` does: the interpreter records that the stop was the overflow check's, and what was printed before it must match. Mutual recursion that isn't a tail call is among the programs, so saves between two functions run with static frames. So are random recursive functions, whose calls, branches and loops need values at different times (`recursion::random_recursion_prints_the_same`). A test removes the `save`s and `restore`s from `fib` and checks that its output changes.

---

## 8. Helper processors

**Decision C7: functions run on helper processors through their variables.** A program given more than one processor (C8) runs on one of them; the others are **helpers**, linked to it, each running a program the compiler writes for it. A call to a function moved to a helper becomes a **remote call**: the program writes the arguments into the helper's variables by name, then the function's number, and waits until the helper sets the number back to 0; the results are then in the helper's variables (MINDUSTRY.md §2.4).

```text
write a processor1 "mista0"      ; the arguments
write 1 processor1 "mistcall"    ; the function's number: run it
read _t0 processor1 "mistcall"   ; wait until it is 0 again
jump 2 greaterThan _t0 0
jump stop lessThan _t0 0         ; only if the function may stop
read r processor1 "mistr0"       ; the result
```

The helper's program reads its own `mistcall`; when it isn't 0, it reads the arguments, runs that function, writes the results to `mistr<k>`, then 0 to `mistcall`, and starts over. With nothing to do it is one line, `jump 0 equal mistcall 0`. The program writes the number after the arguments, and the helper writes 0 after the results, so neither reads a value the other hasn't finished writing: a processor runs its lines one at a time.

- **Which functions.** Besides loops (C14), a function can move when it touches nothing but its arguments, through everything it calls: no `mindustry` operation (no linked block, no `print`, since each processor has its own text buffer, no `@time`, `@unit` or `rand`), no `@this`, `@thisx`, `@thisy` or `@ipt`, which are each processor's own. It must take and return scalars only, which one variable each can hold, `&mut` scalars included (their final values are results, IR.md I6), and not be marked `inline`. Recursion is fine: the helper has its own stack. What it calls goes with it, and stays in the program too if the program calls it.
- **Functions that act on a unit** (`remote::acting`) can move as well. They take and give scalars only, and through everything they call they only calculate, sense units and buildings, read what all processors share (`@time`, `@tick`, `@second`, `@minute`, `@waveNumber`, `@waveTime`), and command the one unit that they are given. The helper binds that unit with `ubind` before it runs the function: the game binds a unit as it does a type, and a unit under logic control goes over to whichever processor commands it, with its state. Printing, drawing, linked blocks, memory, `wait`, `rand`, `@unit`, `@links` and `ubind` keep a function in place. A program that reads `@controller` keeps every function that commands a unit, since the game would answer with the helper where the program expects `@this`. What such a function does must happen where the call stands, so its call is written with steps of its own, `remote.run` and `remote.join`, which the schedule moves nothing past: the program waits, and nothing runs at once.
- **When.** Calls become remote calls after optimization and before inlining (C1), so constant arguments are already folded into them and the moved functions are never inlined into the program. The helper's program is compiled from the whole source again, keeping the functions it runs, at the fastest speed level that fits.
- **At once.** In each block, every helper is started as early as its arguments allow and waited for as late as its results allow (`calls::schedule`), in a later block where it can be (C13): a list schedule that keeps each value after its definition, every instruction that touches the world, an array or the stack in its order, each helper's writes, wait and reads in their order, and calls in order with the world (but see C8 for calls that only compute). Nothing passes a call to a function that itself talks to a helper. So helpers run at the same time as each other and as the program: three independent calls on three helpers take about as long as the longest, not the sum.
- **Names.** The protocol's variables don't start with `_`, which code generation keeps for its own names and may remove or move (CODEGEN.md §2.2). A helper processor can't also be a memory block.
- **Stopping.** A function that may stop (a check it can't prove, an array copy out of range, or recursion, whose stack may fill) makes its helper's program set `mistcall` to -1 before it stops. Waiting for such a helper takes a third line that stops the program on a negative value, so the program stops where the run without helpers would have: what it prints, shows or commands after the call stays after that wait. A helper not linked, or not running its program, gives `null`, which the wait takes for 0: the program goes on with `null` results.

**Decision C8: `processors { … }` gives the processors, and functions go where the program runs fastest.** The declaration (GRAMMAR.md D30) says which processors the program may use, its own included, and of which kind each is. Without it, or with one processor, the program compiles for one.

- **The processor model.** Each processor has its own instruction pointer and its own variables, and runs a fixed number of instructions per tick: micro 2, logic 8, hyper 25 (DOCS §6.1). Every processor runs every tick, so processors run at the same time; a processor waiting for a helper spends its instructions on the wait loop. A helper runs one call at a time: a call to a busy helper starts when it is done with the last, and a function lives on one helper, so two calls to it never overlap.
- **Who runs what.** The program runs on the processor declared as `main`. The others are helpers, by the names that the game gives the links of the main one: it names a linked processor of any kind `processor<n>` with the lowest free `n`. Where the declaration only counts them, they are of one kind and numbered after any processor the program links itself. Placement goes through them fastest first, then by number, so that a tie doesn't depend on the order of the declaration. The report (`--report`) and the command's output name each helper with its kind.
- **The estimate.** Placement ranks assignments of functions to helpers by an estimate of the **ticks** one run takes (`calls::placement::Estimator`). Each function's time per call is its IR instructions weighed by the static block frequencies (CODEGEN.md G11), its local callees' included, a recursive one as a loop. Within each block of the program, laid out as `schedule` will lay it out, time runs on: a start costs its writes and makes the helper busy for the function's time and the protocol's, scaled by the two processors' speeds; a wait costs until the helper is done; a local call costs its callee's time, or nothing if it only calculates and all it is given is constant once the loops around it are unrolled, as the compiler then runs it itself (OPTIMIZE.md O12, O24). Where the wait is in a later block (C13), what runs between the two, by the same frequencies, counts as done while the helper runs. The ticks are the program's time over its speed. On straight-line code the estimate is within a tenth of the emulated ticks; a loop whose trip count isn't known is taken to run 10 times, as G11 takes it, so the ticks of `bench/parallel.mist` are estimated at 76 and run at 488. It only has to rank placements, and the functions' costs are off by about the same factor.
- **Working while waiting.** Inlined, a function with a loop is blocks of its own, which a schedule within one block can't move past a wait. So the program is also scheduled before inlining (`schedule(program, movable(program))`), while each call is one instruction: a call to a function that touches nothing but its scalar arguments, through everything it calls, and can't stop (`schedule::movable`) moves like a computation, before the waits and the prints of their results, and is inlined there. It may still run forever, so it doesn't pass any other world operation (C13 moves the wait past those instead): `print` and `format` only fill the text buffer, which nothing sees before `printflush`, but a `printflush` or a block written would show that the program got there. A function that may stop keeps its place, so whatever was printed before it still is. The estimate moves the same calls.
- **The search.** Starting with every function in place, each round takes the single move, of a function to a helper or from one helper to another, that cuts the estimate most, if it cuts at least 2% (below that, the estimate's error could make the move a loss); of moves that tie, the one to the helper with the least work. So a program that fits still moves functions, but only where running them at once pays for the protocol: a short function, a slower helper, or two calls to one function keep the work in place.
- **Fitting.** If the program, so placed, fits no speed level (DECISIONS.md V8), the largest function left moves too, to the helper where it adds the fewest ticks, until it fits. A helper whose program doesn't fit hands its largest function to another helper. When every function that only calculates has moved and the program still doesn't fit, those that act on a unit move, the largest first; before that, none does, as it saves no time. Each goes to the helper that runs the least, of those of the fastest kind. From then on, a helper runs only the functions that the program itself calls. In a program with such functions, a helper that doesn't fit, with no other left to try, gives functions back: the smallest ones for which the program has room, if that makes both fit, or else its largest. To keep this quick, such a program isn't compiled in full while it has over 1,250 lines at every speed level, before jump tables and tail duplication, or over 1,000 at the smallest once a function that acts on a unit has moved. When no function can move, or moving them all doesn't fit, compilation fails with the size report and why.
- **Output.** The program's MLOG goes where it always does; each helper's goes to `out.<processorN>.mlog`, or on standard output after a `# processorN: a <kind> processor` line. The estimated ticks are in the report.
- **Connections.** Whenever a program declares helpers, the command also shows what to link to the main processor (`codegen::Connections`), on standard error, so that the MLOG stays as it is. Processors come first, by number: the helpers that run functions, with these, and those that the program links itself. A number below the last of them that has no work is shown too, as the game gives a linked processor the lowest free one. Then come the program's other blocks, and the memory blocks that hold its arrays and stack. Helpers above the last number are listed as not needed. A helper is linked to nothing: the program writes and reads its variables (C7).

**Decision C13: waits cross blocks.** The wait for a helper, with the reads of its results and what only calculates with them, moves to a later block (`calls::delay`), so the program goes on with loops, branches, prints and unit commands while the helper runs. In `let a = heavy(x); for … { … } print(a);`, it waits after the loop. The block it goes to is the last one where all of this holds:

- **Every way on goes through it,** but for those that end in `stop`, as `if bad { stop(); }` does, or never end. So no way uses the results before the wait, and none starts the helper again, or ends the pass, while it is busy. A `return` between the call and the use keeps the wait before it, as does a use on one side of an `if` only.
- **It is in the same loops.** A call in a loop is waited for in its own lap, and a result used in a later loop is waited for once, before it. In a function where some loop can be entered at two blocks, as branch threading may leave it (OPTIMIZE.md O9), no wait moves.
- **Nothing on the way needs the wait done:** no use of a result, no step with the same helper, no function that talks to a helper, and no call of a function that acts on a unit from a helper (C7).

What calculates with the results of two helpers, as `a + b` does, goes with the later of the two waits.

The wait for a helper that may stop the program doesn't leave its block: what comes after it shows only if the program goes on. That a function may never end isn't checked, as few loops can be proved to end. Where one doesn't, the program hangs as it would on one processor, but at the wait: what it prints, flushes and commands before that still shows. The pass runs before each schedule: before inlining, where a call is one instruction, and after it.

**Decision C14: loops become functions.** Before functions are placed, each loop that only calculates, in the program itself or in a function that does more than that, becomes a function (`calls::extract`), named after where it stands: `main.loop1` (a function called `main` shares the numbers of the program itself). So it can run on a helper, or run while one works, before a wait and the print of its result (C8), without a function in the source. What isn't moved is inlined again where it was, and a program that uses no helper is compiled without any of this.

- **Which loops.** The largest with one way in, whose ways out all go to one place, and whose instructions only calculate with scalars or call functions that could move (C7): no arrays, nothing of the world, and none of `@this`, `@thisx`, `@thisy` and `@ipt`. A `break` is fine. Its parameters are the values it uses from outside; its results are those it makes that are used after it, and not what merely passes by to the next loop, which would have to wait.
- **Not those that unrolling decides.** Where all that a loop is given is a constant once the loops around it are unrolled (OPTIMIZE.md O12), as in `for j in 0..3 { for k in 0..(j + 9) { … } }`, the compiler runs it itself (O24).
- **Slower helpers.** How many laps a loop makes is mostly a guess. So a loop goes to a helper slower than the main processor only if that also pays when it takes four times as long as estimated.

`mist-bench bench` reports the ticks of each program with helpers and of the same program alone on one processor of its kind. With four independent loops on scalars, `bench/parallel.mist` takes 488 ticks on four logic processors against 1,343 on one; `bench/mixed_kinds.mist`, the same on a hyper processor with two logic and two micro ones, hands one loop to a logic helper and takes 331 ticks against 430.

The behavior is checked by running the program and its helpers together in the emulator (CODEGEN.md §9, `run_linked`), each at its kind's speed, against the reference interpreter's run of the whole program; the tests compare the emulated ticks with those of the program alone on one processor, check the estimate against them, and lower the instruction limit so that small programs must move functions to fit.

---

## 9. Summary of decisions

| #  | Topic                  | Decision                                                                     |
|----|------------------------|------------------------------------------------------------------------------|
| C1 | Order                  | Inline and turn recursive tail calls into loops before storage selection; plan strategies and the stack after it |
| C2 | Inlining               | `inline` functions always; others when `k·B ≤ B + 1 + k·(p + 2)`, `B` in IR instructions, `p` scalar arguments only; callees first; never a callee with local arrays into a recursive function |
| C3 | Recursive tail calls   | A self-call followed by `return` of its results becomes a loop               |
| C4 | Strategies             | By address for non-recursive functions, stack for recursive ones; tail calls marked for return-address forwarding; results in shared per-position variables `_r<k>` |
| C5 | Saving                 | Around each call into the caller's own cycle, save the values live after it (but C9) and the return address; `save`/`restore` added last |
| C6 | Stack storage          | `--stack` block for any value, else keyed in a free category, the largest that arrays can leave; a warning where few calls fit; error naming the recursive functions otherwise; every push checked |
| C7 | Helper processors      | Self-contained functions run on helpers through their variables (`mistcall`, `mista<k>`, `mistr<k>`); helpers started early and waited for late; a helper that stops sets `mistcall` to -1 and the program stops too; functions that act on the unit they are given too, in their place |
| C8 | Processor allocation   | `processors { … }` gives the kind of each; the program on `main`, helpers `processor<n>`; functions placed by a greedy search on an estimate of ticks, then moved further only to fit, those that act on a unit last; calls that can't stop scheduled past waits and prints before inlining; the command shows what to link to the main one |
| C9 | Unchanged parameters   | A parameter that every call in its cycle passes on unchanged, in groups of at most one parameter per function, is never saved; naming reserves its slot |
| C10 | Undone parameters     | A whole parameter that a function's calls to itself pass as `p + c` gets its value back by taking `c` off after the call, where that runs less than saving it |
| C11 | Two loops             | A function that calls itself in one place, not a tail call, becomes a loop down and a loop up, if a few operations on its parameters give all that is needed after the call |
| C12 | Slots                 | Each value a function saves has a slot of its part of the stack: written once and read only when it is needed, across several calls; no gaps, so the stack is no deeper |
| C13 | Waits across blocks   | The wait for a helper that can't stop moves past loops, branches and calls, to the last block that every way on goes through before a result or the helper is needed, in the same loops; the estimate counts what runs meanwhile |
| C14 | Loops as functions    | Before placement, a loop that only calculates becomes a function, `main.loop1`, unless unrolling would decide it; to a slower helper only if it pays at four times the length; inlined again where it stays |
