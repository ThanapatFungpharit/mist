//! Checks that line weights conserve flow (CODEGEN.md G11).
//!
//! The weights say how often each line runs, kept true by code generation and
//! tail duplication as they split a block's weight among its edges, copy a loop's
//! test to its bottom (G4), jump past a branch they settle, and copy lines (G10).
//! Whatever the chances of the branches, flow that is conserved satisfies, for
//! each line `L` of weight `w(L)`:
//!
//! - **out**: `L`'s successors together run at least `w(L)` times: every run of
//!   `L` goes on to one of them. A line that may go anywhere (a return,
//!   `@counter`) or nowhere (`stop`) is left out.
//! - **in**: `w(L)` is at most what could reach it: the weights of all its
//!   predecessors, plus one run for line 0. A line that something may reach from
//!   anywhere (a return address, a table entry) is left out.
//! - **sole**: `w(L)` is at least the weights of the predecessors that can only go
//!   to `L` (a `jump … always`, a line that falls through).
//!
//! The first line of a recursive function is left out of **in** and **sole**: its
//! calls from within come to more than it runs by any finite count, so the
//! estimate settles how often it runs instead.

use super::line::{Label, Weights};
use super::post::view::View;
use super::post::weigh;
use crate::analysis::frequency::MAX_CYCLIC;
use crate::ir::Program;

/// The relative error a check allows: a loop that never leaves loses `1 -
/// MAX_CYCLIC` of its flow on each trip, by the estimate, so that it runs a finite
/// number of times; rounding is far below it.
pub const TOLERANCE: f64 = 2.0 * (1.0 - MAX_CYCLIC);

pub fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

/// Where the weights of the lines don't conserve flow. The lines at the labels
/// `exempt` are left out of **in** and **sole**.
pub fn violations(view: &View, weights: &Weights, exempt: &[Label]) -> Vec<String> {
    let exceeds = |a: f64, b: f64| a > b * (1.0 + TOLERANCE) + TOLERANCE;
    let w = weigh(view, weights);
    let size = view.len();
    let exempt: Vec<usize> = exempt.iter().filter_map(|label| view.at(*label)).collect();
    let (mut inflow, mut sole) = (vec![0.0; size], vec![0.0; size]);
    let mut is_unknown = vec![false; size];
    if let Some(first) = inflow.first_mut() {
        *first += 1.0;
    }
    let mut out = Vec::new();
    let mut found = |kind: &str, n: usize, bound: f64| {
        out.push(format!(
            "{kind} at line {n} ({:?}): {} vs {bound}",
            view.line(n).code,
            w[n]
        ));
    };
    for n in 0..size {
        let line = view.line(n);
        let mut after: Vec<usize> = view.successors(n).collect();
        after.sort_unstable();
        after.dedup();
        // Of a dispatch, each entry gets some.
        if line.jumps_anywhere || !line.targets().is_empty() {
            after.iter().for_each(|s| is_unknown[*s] = true);
            continue;
        }
        after.iter().for_each(|s| inflow[*s] += w[n]);
        if let [only] = after[..] {
            sole[only] += w[n];
        }
        let passed = after.iter().map(|s| w[*s]).sum();
        if !after.is_empty() && exceeds(w[n], passed) {
            found("out", n, passed);
        }
    }
    for n in (0..size).filter(|n| !exempt.contains(n)) {
        if !is_unknown[n] && exceeds(w[n], inflow[n]) {
            found("in", n, inflow[n]);
        }
        if exceeds(sole[n], w[n]) {
            found("sole", n, sole[n]);
        }
    }
    out
}

/// A program, optimized.
pub fn optimized(source: &str) -> Program {
    let (program, analysis) = crate::semantics::check_source(source).unwrap();
    let mut lowered = crate::ir::lower(&program, &analysis, false);
    crate::opt::optimize(&mut lowered);
    lowered
}

mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::analysis::calls::CallGraph;
    use crate::analysis::frequency::Frequencies;
    use crate::calls::{plan_calls, prepare_calls};
    use crate::codegen::facts::Facts;
    use crate::codegen::line::{Item, Line};
    use crate::codegen::{Attempt, Layout, Options, emit};
    use crate::intern::Name;
    use crate::ir::Instr;
    use crate::mlog::Cmp;
    use crate::storage::{self, select_storage};
    use crate::testing::{PROGRAMS, at_run_time, programs};

    fn found(items: Vec<Item>, weights: &Weights) -> Vec<String> {
        let kinds = violations(&View::new(items), weights, &[]).into_iter();
        kinds
            .map(|v| v.split(' ').next().unwrap().to_owned())
            .collect()
    }

    fn set(name: &str) -> Item {
        Line::set(name.into(), "1".into()).into()
    }

    #[test]
    fn the_checker_finds_weight_made_and_lost() {
        let mut weights = Weights::default();
        let stop = || Line::plain(vec!["stop".into()]).into();
        let [a, b] = [1.0, 1.0].map(|w| weights.weighed(w));
        let conserved = vec![
            Item::Label(a),
            set("x"),
            Line::jump_if(b, Cmp::LessThan, "x".into(), "2".into()).into(),
            set("y"),
            Item::Label(b),
            Line::plain(vec!["end".into()]).into(),
        ];
        assert!(found(conserved, &weights).is_empty());
        let more = weights.weighed(3.0);
        let jump = Line::jump(more, None).into();
        let made = vec![Item::Label(a), jump, Item::Label(more), stop()];
        assert_eq!(found(made, &weights), ["in"]);
        let less = weights.weighed(0.5);
        let lost = vec![Item::Label(a), set("x"), Item::Label(less), stop()];
        assert_eq!(found(lost, &weights), ["out", "sole"]);
    }

    /// The program at several speed levels, planned.
    fn planned(source: &str) -> Vec<Program> {
        let base = optimized(source);
        let levels = [(true, 4000), (true, 500), (true, 0), (false, 0)];
        let programs = levels.into_iter().flat_map(|(inline_all, budget)| {
            let mut prepared = base.clone();
            prepare_calls(&mut prepared, inline_all, budget);
            [700, 0].map(|split| {
                let options = storage::Options {
                    split,
                    memory: vec!["bank1".into()],
                    ..storage::Options::default()
                };
                let mut program = prepared.clone();
                select_storage(&mut program, &options).unwrap();
                plan_calls(&mut program, Some("bank2".into())).unwrap();
                program
            })
        });
        programs.collect()
    }

    /// Every example, benchmark and program paired with Mindcode's, and the small
    /// programs.
    fn all() -> Vec<(String, String)> {
        let small = PROGRAMS.iter().enumerate().flat_map(|(n, source)| {
            let source = (*source).to_owned();
            let both = [at_run_time(&source), Some(source)].into_iter().flatten();
            both.map(move |source| (format!("program {n}"), source))
        });
        programs().into_iter().chain(small).collect()
    }

    /// The emitter's lines conserve flow in every layout of loops.
    #[test]
    fn emitted_weights_conserve_flow() {
        let failed: Vec<String> = all()
            .into_par_iter()
            .flat_map_iter(|(name, source)| {
                let mut found = Vec::new();
                for (k, program) in planned(&source).iter().enumerate() {
                    let facts = Facts::new(program, program.storage.as_ref().unwrap());
                    let recursive = CallGraph::new(program).recursive;
                    let layouts = [false, true].map(|nested| [false, true].map(|r| (nested, r)));
                    for (nested, rotate) in layouts.into_iter().flatten() {
                        let attempt = Attempt {
                            layout: Layout {
                                rotate,
                                nested,
                                loop_fills: false,
                            },
                            duplicate: true,
                            select: false,
                        };
                        let options = Options {
                            declare_unreached: true,
                            duplicate: true,
                        };
                        let emitted = emit(&facts, options, attempt).unwrap();
                        let first = emitted.spans.iter();
                        let first = first.filter(|span| recursive.contains(&span.name));
                        let exempt: Vec<Label> = first.map(|span| span.first).collect();
                        let view = View::new(emitted.emitter.out);
                        let wrong = violations(&view, &emitted.emitter.weights, &exempt);
                        found.extend(
                            wrong
                                .iter()
                                .map(|v| format!("{name} {k} {nested} {rotate}: {v}")),
                        );
                    }
                }
                found
            })
            .collect();
        assert!(failed.is_empty(), "{} {failed:#?}", failed.len());
    }

    /// Across functions: one that isn't recursive runs exactly as often as the
    /// blocks that call it.
    #[test]
    fn a_function_runs_as_often_as_its_calls_say() {
        let mut checked = 0;
        for (name, source) in all() {
            for program in planned(&source) {
                let runs = Frequencies::new(&program);
                let recursive = CallGraph::new(&program).recursive;
                for callee in program.functions.keys().filter(|f| !recursive.contains(*f)) {
                    let mut calls = 0.0;
                    let functions = [(Name::default(), &program.main)].into_iter();
                    let others = program.functions.iter().map(|(name, f)| (*name, f));
                    for (caller, f) in functions.chain(others) {
                        for (b, block) in f.each_block() {
                            let to = |i: &&Instr| matches!(i, Instr::Call { function, .. } if function == callee);
                            let count = block.instrs.iter().filter(to).count();
                            let each = runs.calls[&caller] * runs.blocks[&caller].runs[b.index()];
                            calls += count as f64 * each;
                        }
                    }
                    assert!(is_near(runs.calls[callee], calls), "{name}: {callee}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 20, "{checked}");
    }
}
