//! Optimization of the generated MLOG (CODEGEN.md G10; DOCS §8.1).
//!
//! Runs on the emitted lines and labels, before labels become line numbers. Each
//! rewrite keeps what the program does and runs no more instructions on any
//! path. Generated variables (`_v…`, `_t…`) are only read by the lines that name
//! them (STORAGE.md §7): no keyed `read` reaches them.

mod coalesce;
mod copies;
mod duplicate;
mod fold;
mod frames;
mod jumps;
mod prints;
#[cfg(test)]
mod tests;
pub mod view;

use rustc_hash::FxHashSet;

pub use self::fold::ContentNames;
pub use self::prints::TEXT_BUFFER;
use self::view::View;
use super::line::{Item, Weights};
use crate::intern::Name;

/// What the rewrites may rely on.
pub struct Cleanup<'a> {
    pub content: ContentNames<'a>,
    /// The variables that hold packed words, whose constant bitwise steps chain.
    pub words: &'a FxHashSet<Name>,
    /// The keyed elements the program declares: only its own lines read and write
    /// them.
    pub elements: &'a FxHashSet<Name>,
    /// Whether prints may be merged through `format`.
    pub use_format: bool,
}

impl Cleanup<'_> {
    /// Applies every rewrite but tail duplication until none applies. None adds a
    /// line or runs one more, so their order matters little and they are not
    /// searched.
    ///
    /// Without `invert`, `jump A if c` over `jump B always` right before `A` stays
    /// two jumps, as it must while tail duplication may still replace `jump B
    /// always` with a copy of `B`, which may fold with what the lines before it
    /// set.
    fn run(&self, mut view: View, invert: bool, weights: &Weights) -> View {
        /// Runs a rewrite and then makes the changes it queued.
        fn apply(view: &mut View, rewrite: impl FnOnce(&mut View) -> bool) -> bool {
            let changed = rewrite(view);
            view.apply();
            changed
        }
        for _ in 0..10_000 {
            let v = &mut view;
            if apply(v, fold::fold_operations)
                | apply(v, |v| fold::fold_jumps(v, weights))
                | apply(v, jumps::remove_unreachable)
                || apply(v, |v| fold::fold_content(v, &self.content))
                || apply(v, copies::propagate_copies)
                    | apply(v, copies::remove_dead)
                    | apply(v, |v| fold::chain_bits(v, self.words))
                || apply(v, copies::reuse_operations)
                || apply(v, copies::fuse)
                || apply(v, |v| jumps::shorten_jumps(v, invert))
                || apply(v, jumps::thread_returns)
                || apply(v, |v| copies::remove_repeated_sets(v, false))
                || apply(v, copies::read_builtins)
                || self.use_format && apply(v, prints::fill_placeholders)
                || apply(v, |v| prints::merge_prints(v, self.use_format))
                || apply(v, prints::merge_waits)
                || apply(v, copies::propagate_across_jumps)
            {
                continue;
            }
            break;
        }
        view
    }
}

/// How often each line runs: the weight of the last label before it that has
/// one.
pub fn weigh(view: &View, weights: &Weights) -> Vec<f64> {
    let mut out = Vec::with_capacity(view.len());
    each_weight(&view.items, weights, |w| out.push(w));
    out
}

/// Calls `f` with how often each line runs.
pub fn each_weight(items: &[Item], weights: &Weights, mut f: impl FnMut(f64)) {
    let mut weight = 1.0;
    for item in items {
        match item {
            Item::Label(label) => weight = weights.get(*label).unwrap_or(weight),
            Item::Line(_) => f(weight),
        }
    }
}

/// The estimated instructions the program runs, each line weighed by how often
/// it runs (CODEGEN.md G11), and its lines. A rewrite that removes lines saves
/// their weight, and a copy takes its weight off the lines it copies, so the
/// estimate stays true through tail duplication.
fn score(items: &[Item], weights: &Weights) -> (f64, usize) {
    let (mut total, mut lines) = (0.0, 0);
    each_weight(items, weights, |w| {
        total += w;
        lines += 1;
    });
    (total, lines)
}

/// Whether some jump of the program could be a `select`.
pub fn is_selectable(items: &[Item]) -> bool {
    jumps::make_selects(&mut View::new(items.to_vec()))
}

/// How to optimize a program's lines.
#[derive(Clone, Copy)]
pub struct Options {
    /// The most lines tail duplication may leave.
    pub limit: usize,
    /// Whether to duplicate tails: a quick draft doesn't.
    pub duplicate: bool,
    /// Whether to use `select`, a build 160 instruction.
    pub select: bool,
}

/// Optimizes the lines `items`. Returns them with the estimate of the
/// instructions the program runs.
pub fn optimize(
    items: Vec<Item>,
    weights: &mut Weights,
    cleanup: &Cleanup<'_>,
    options: Options,
) -> (Vec<Item>, f64) {
    let select = |mut view: View, invert, weights: &Weights| {
        while options.select && jumps::make_selects(&mut view) {
            view.apply();
            view = cleanup.run(view, invert, weights);
        }
        view
    };
    // Branches over a jump turn around once tail duplication is done.
    let invert = !options.duplicate;
    let first = cleanup.run(View::new(items), invert, weights);
    let mut view = select(first, invert, weights);
    if frames::hoist(&mut view, weights) {
        view = cleanup.run(view, invert, weights);
    }
    if options.duplicate {
        let items = duplicate::search(view, options.limit, weights, cleanup);
        view = cleanup.run(View::new(items), true, weights);
    }
    view = select(view, true, weights);
    if copies::remove_repeated_sets(&mut view, true) {
        view.apply();
        view = cleanup.run(view, true, weights);
    }
    if coalesce::compute_in_place(&mut view, cleanup.elements) {
        view = cleanup.run(view, true, weights);
    }
    let estimate = score(&view.items, weights).0;
    (view.items, estimate)
}
