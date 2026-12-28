# Trial runs for the estimate: design

Date: 2026-12-28. Status: approved in conversation.

## Intent

The estimate of how often lines run (CODEGEN.md G11) chooses between finished programs, and at times the slower one. It guesses the chance of a branch from intervals its values lie in, so it knows nothing of what arrays hold (`a[i] > a[j]`), nor of an index that doesn't move evenly (`i = 2 * i + 1`).

Measured on 164 programs: with every branch's real chance, programs run 0.64% fewer steps (geometric mean), nearly all of it from choosing among programs that are finished anyway. That is the most any estimate can give. A prototype with trial runs on other inputs than those measured gave 0.49%.

## Goals

1. Each program the compiler considers is run for a while on stand-ins for what it can't know, and its branches are counted. The chance of a branch is what was counted, with the guess of today as one more time through it. A branch never reached keeps the guess.
2. No program of `bench` and `examples` runs more instructions. Any of the 142 paired programs that does is listed.
3. The cost in compile time is measured, and bounded by a number of steps.

## Rules

- **Three runs**, with `@links` as 5, 10 and 20: half of what the estimate takes it to be, that, and twice. One input alone made `run-length` 2.6 times slower.
- **`rand(n)`** gives numbers that look random, the same on every compilation.
- **What only the world knows is unknown**, and so is all that is worked out from it. A test on something unknown goes each way as often as the guess says, and keeps the guess. So programs that depend on sensors keep the estimate they have.
- The runs only weigh lines. Nothing they find may change what a program does.
- A run ends at the end of the program, at a failing check, after its steps, or at anything it doesn't model. It never fails.

## Not goals

- Weighing the choices made before storage is selected (O21, O23), and how deep recursion goes.
- Better formulas for the guess itself.

## Approaches

| Way | Trade-off |
|---|---|
| **Run each candidate (chosen)** | Sees what arrays hold. Costs compile time |
| Better formulas, such as an array's size as a hint for a loop's laps | Cheap, but can't tell what arrays hold |
| Run the finished MLOG of each candidate | Exact on the stand-ins, but tail duplication would still be led by the guess, and the compiler has no emulator |

## Tasks

1. `analysis::trial` and its use in `frequency` and `driver`, with tests: counts that match a program worked out by hand, unknown values that keep the guess, the same output on every run, and odd programs that must not fail.
2. Measure steps and compile time; G11 in CODEGEN.md, its table row, the changelog, golden files and `research/mindcode-bench/RESULTS.md`.

## Outcome

- The rules on the unknown had to go further than planned. The 142 programs only read `@links`, which the runs know, and showed none of it; a test of the suite did, a program 28% slower. A run makes up the way of an unknown test, and what followed from that was counted as evidence. Now no test counts between a made-up way and where the ways meet, and what depends on the way is unknown there. CODEGEN.md G11 has the rules.
- The laps of a loop that a run ends in don't count: they had made loops look endless, and `histogram` 30% slower.
- 142 programs: 0.66% fewer steps, 25 fewer and 7 more (`roman-numerals` 8.9%, `reactor-model` 1.1%, the others 0.2% or less). On 12 values of `@links` from 1 to 75, 0.75% fewer.
- The same programs with `@time` for `@links`, as a stand-in for programs about the world: 0.25% fewer, 4 fewer and none more.
- The estimate is off by a factor of 1.69 on average, from 2.27.
- `bench` and `examples`: goal 2 is missed by one program. `09_tour` runs 163 instructions, from 161, with the 1 link that `bench` gives it, 2 more with 2 links, and 4 fewer with 5 or more. `10_helper_processors` counts 2 more, but ends on the same tick: it waits for its helpers for longer. The inputs weren't changed to hide the first.
- Compiling `bench` takes 7% longer, and 10% more processor time.
