//! Variables that only hold a value until a `set` copies it to another one
//! (CODEGEN.md G10).

use rustc_hash::{FxHashMap, FxHashSet};

use super::copies::substituted;
use super::view::View;
use crate::bits::BitSet;
use crate::codegen::line::{Kind, Line, Role, is_generated, is_number, is_temporary};
use crate::intern::Name;

/// `set X A` goes where `X` can hold `A`'s value all along: each line that gives
/// `A` this value writes `X` instead, and each that reads it reads `X`. `A` is a
/// temporary, and `X` a generated variable or a keyed element, one of
/// `elements`, which only this program reads and writes. An array's element is
/// then computed in place, and read there afterwards.
///
/// One `set` at a time, as each changes what the next may do. No line is added
/// and none runs more often. It hides constants from the other rewrites, which
/// follow them through temporaries only, so it comes last.
pub fn compute_in_place(view: &mut View, elements: &FxHashSet<Name>) -> bool {
    let mut changed = false;
    let mut n = 0;
    // Where each temporary's values are needed, until the lines change.
    let mut regions = Regions::default();
    while n < view.len() {
        let copy = view.line(n).assignment().filter(|(x, a)| {
            x != a && is_temporary(a) && (is_generated(x) || elements.contains(x))
        });
        n += 1;
        let Some((x, a)) = copy else {
            continue;
        };
        if let Some(new) = (Merge { view, x, a }).lines(n - 1, &mut regions) {
            for (m, line) in new {
                match line {
                    Some(line) => view.edit(m, line),
                    None => view.remove(m),
                }
            }
            view.apply();
            regions.clear();
            // A line fewer.
            n -= 1;
            changed = true;
        }
    }
    changed
}

/// The lines that write a temporary, each with those before which it holds that value.
type Regions = FxHashMap<Name, Vec<(usize, BitSet)>>;

struct Merge<'v> {
    view: &'v View,
    x: Name,
    a: Name,
}

impl Merge<'_> {
    /// Whether line `n` may read or write `X` by its name, as a string.
    fn may_name_x(&self, line: &Line) -> bool {
        let ([_, _, target, key], Kind::Read | Kind::Write) = (line.tokens(), line.kind) else {
            return false;
        };
        if is_number(key) || !(target == "@this" || is_generated(target)) {
            return false;
        }
        match key.strip_prefix('"') {
            Some(name) => name.strip_suffix('"') == Some(self.x.as_str()),
            // A key made at run time never names a generated variable.
            None => !is_generated(&self.x),
        }
    }

    fn writes_x(&self, line: &Line) -> bool {
        line.written().any(|w| w == self.x) || line.kind == Kind::Write && self.may_name_x(line)
    }

    fn reads_x(&self, line: &Line) -> bool {
        line.uses.contains(&self.x) || line.kind == Kind::Read && self.may_name_x(line)
    }

    fn is_copy(&self, n: usize) -> bool {
        self.view.line(n).assignment() == Some((self.x, self.a))
    }

    /// Whether `A` holds something still needed before line `n`.
    fn is_live_before(&self, n: usize) -> bool {
        let line = self.view.line(n);
        line.uses.contains(&self.a)
            || line.dest != Some(self.a) && self.view.is_live_after(n, self.a)
    }

    /// The lines before which `A` holds a value that comes from before `starts`.
    fn region(&self, starts: impl IntoIterator<Item = usize>) -> BitSet {
        let mut seen = BitSet::with_capacity(self.view.len());
        let mut work: Vec<usize> = starts.into_iter().collect();
        while let Some(n) = work.pop() {
            if !self.is_live_before(n) || !seen.insert(n) {
                continue;
            }
            if self.view.line(n).dest != Some(self.a) {
                work.extend(self.view.successors(n));
            }
        }
        seen
    }

    /// Whether some path from after line `d` reads the `X` of before it.
    fn is_x_needed_after(&self, d: usize) -> bool {
        let mut seen = BitSet::with_capacity(self.view.len());
        let mut work: Vec<usize> = self.view.successors(d).collect();
        while let Some(n) = work.pop() {
            if !seen.insert(n) {
                continue;
            }
            let line = self.view.line(n);
            if self.reads_x(line) {
                return true;
            }
            if line.dest != Some(self.x) {
                work.extend(self.view.successors(n));
            }
        }
        false
    }

    /// What replaces each line that changes for the `set X A` at line `m` to go,
    /// `None` for one that goes, if it can.
    fn lines(&self, m: usize, regions: &mut Regions) -> Option<Vec<(usize, Option<Line>)>> {
        let view = self.view;
        if view.lines().any(|line| line.maybe.contains(&self.a)) {
            return None;
        }
        let is_clobbered = |n: usize| {
            self.writes_x(view.line(n)) && !self.is_copy(n) && view.is_live_after(n, self.a)
        };
        // What reads the value after the `set` is among the lines below: most end here.
        if self.region([m]).iter().any(is_clobbered) {
            return None;
        }
        // The lines that give `A` the value copied, with those whose value some
        // line reads as well as one of theirs.
        let all = regions.entry(self.a).or_insert_with(|| {
            let writers = (0..view.len()).filter(|n| view.line(*n).dest == Some(self.a));
            (writers.map(|d| (d, self.region(view.successors(d))))).collect()
        });
        let mut others: Vec<&(usize, BitSet)> = all.iter().collect();
        let mut web: BitSet = [m].into_iter().collect();
        let mut makers: Vec<usize> = Vec::new();
        while let Some(k) = others.iter().position(|(_, own)| !own.is_disjoint(&web)) {
            let (d, own) = others.remove(k);
            makers.push(*d);
            own.iter().for_each(|n| {
                web.insert(n);
            });
        }
        // Read before anything wrote it.
        if !self.region([0]).is_disjoint(&web) {
            return None;
        }
        if web.iter().any(is_clobbered) || makers.iter().any(|d| self.is_x_needed_after(*d)) {
            return None;
        }
        let mut new = Vec::new();
        for n in 0..view.len() {
            let is_maker = makers.contains(&n);
            if !is_maker && !web.contains(n) {
                continue;
            }
            if web.contains(n) && self.is_copy(n) {
                new.push((n, None));
                continue;
            }
            let line = view.line(n);
            let mut changed = None;
            if web.contains(n) && line.uses.contains(&self.a) {
                let read = substituted(line, |u| (u == self.a).then_some(self.x))?;
                if read.uses.contains(&self.a) {
                    return None;
                }
                changed = Some(read);
            }
            if is_maker {
                if line.role != Role::None {
                    return None;
                }
                let at = line.kind.dest()?;
                let mut tokens = changed.as_ref().unwrap_or(line).tokens().to_vec();
                *tokens.get_mut(at)? = self.x;
                changed = Some(Line::plain(tokens));
            }
            if let Some(line) = changed {
                new.push((n, Some(line)));
            }
        }
        Some(new)
    }
}
