//! Rewrites of jumps and return addresses (CODEGEN.md G10, G17).

use rustc_hash::FxHashMap;

use super::view::View;
use crate::codegen::line::{
    Code, Comparison, Item, Label, Line, Role, Test, is_constant, is_generated,
};
use crate::intern::Name;

/// The most `set` lines an arm of a jump may have to become `select`.
const SELECT_ARM: usize = 4;

/// Leaves out the lines no path from line 0 reaches, but for keyed names
/// declared after the program, which are there only to be named (CODEGEN.md
/// G7).
pub fn remove_unreachable(view: &mut View) -> bool {
    let size = view.len();
    if size == 0 {
        return false;
    }
    let mut seen = vec![false; size];
    let mut count = 1;
    seen[0] = true;
    let mut work = vec![0];
    while let Some(n) = work.pop() {
        if view.goes_anywhere(n) {
            return false;
        }
        for m in view.successors(n) {
            if !seen[m] {
                seen[m] = true;
                count += 1;
                work.push(m);
            }
        }
    }
    let mut changed = false;
    if count < size {
        for (n, is_seen) in seen.into_iter().enumerate() {
            if !is_seen && view.line(n).role != Role::Declaration {
                view.remove(n);
                changed = true;
            }
        }
    }
    changed
}

/// Where a jump to `label` ends up: past every `jump … always` it leads to.
fn threaded(view: &View, label: Label) -> Label {
    let mut seen = vec![label];
    let mut address = label;
    while let Some(next) = (view.at(address))
        .filter(|n| *n < view.len())
        .and_then(|n| view.line(n).always())
        && !seen.contains(&next)
    {
        seen.push(next);
        address = next;
    }
    address
}

/// A jump to a `jump … always` goes to its target; a jump to the next line is
/// left out; with `invert`, `jump A if c` over a `jump B always` right before
/// `A` becomes `jump B if not c`.
pub fn shorten_jumps(view: &mut View, invert: bool) -> bool {
    let mut changed = false;
    let mut n = 0;
    while n < view.len() {
        let next = n + 1;
        let Code::Jump { label, test } = view.line(n).code else {
            n = next;
            continue;
        };
        let address = threaded(view, label);
        let at = view.at(label);
        if address != label {
            view.edit(n, Line::jump(address, test));
            changed = true;
        } else if at == Some(next) && next < view.len() {
            view.remove(n);
            changed = true;
        } else if invert
            && let Some(Test {
                cmp: Comparison::Cmp(cmp),
                x,
                y,
            }) = test
            && next < view.len()
            && at == Some(next + 1)
            && !view.is_leader(next)
            && let Some(past) = view.line(next).always()
        {
            view.edit(n, Line::jump_if(past, cmp.negate(), x, y));
            view.remove(next);
            changed = true;
            n += 1;
        }
        n += 1;
    }
    changed
}

/// A return address whose line is a `jump … always` becomes that jump's target,
/// as a jump's would: the call then returns past the jump, which it ran on every
/// return. Not through a jump past the end, to line 0 (G8).
pub fn thread_returns(view: &mut View) -> bool {
    let mut changed = false;
    for n in 0..view.len() {
        let line = view.line(n);
        let Some(label) = line.label().filter(|_| line.gives_address()) else {
            continue;
        };
        let mut seen = vec![label];
        let mut address = label;
        while let Some(next) = (view.at(address))
            .filter(|n| *n < view.len())
            .and_then(|n| view.line(n).always())
            && !seen.contains(&next)
            && view.at(next).is_some_and(|n| n < view.len())
        {
            seen.push(next);
            address = next;
        }
        if address != label {
            let new = match line.code {
                Code::SetLabel { dest, .. } => Line::set_label(dest, address),
                Code::PushLabel {
                    target,
                    address: place,
                    ..
                } => Line::push_label(address, target, place),
                _ => unreachable!("a return address"),
            };
            view.replace(n, new);
            changed = true;
        }
    }
    changed
}

/// One way out of a jump: the `set` lines it starts with.
struct Arm {
    /// What each writes, and the value.
    sets: Vec<(Name, Name)>,
    /// The line the run goes on to after them.
    then: usize,
    /// How many lines that takes.
    steps: usize,
}

impl Arm {
    /// The arm from line `start`, or `None` if it runs past the end. It holds
    /// only lines that set generated variables to constants or other ones.
    fn at(view: &View, start: usize) -> Option<Arm> {
        let mut sets = Vec::new();
        for n in start..view.len() {
            let line = view.line(n);
            let steps = n - start;
            if let Some(label) = line.always() {
                return Some(Arm {
                    sets,
                    then: view.target(label),
                    steps: steps + 1,
                });
            }
            let set = line.assignment().filter(|(dest, from)| {
                is_generated(dest)
                    && (is_constant(from) || is_generated(from))
                    && sets.len() < SELECT_ARM
            });
            let Some(set) = set else {
                return Some(Arm {
                    sets,
                    then: n,
                    steps,
                });
            };
            sets.push(set);
        }
        None
    }

    /// What `x` holds after the arm.
    fn value(&self, x: Name) -> Name {
        let set = self.sets.iter().find(|(dest, _)| *dest == x);
        set.map_or(x, |(_, value)| *value)
    }

    fn sets_twice(&self) -> bool {
        (self.sets.iter().enumerate())
            .any(|(n, (dest, _))| self.sets[..n].iter().any(|(d, _)| d == dest))
    }
}

/// A jump whose two ways only set variables and then meet becomes a `select`
/// for each variable, where no way gets longer: `jump L c` over one `set x a` is
/// `select x c x a`. A build 160 instruction (CODEGEN.md G9, G17).
pub fn make_selects(view: &mut View) -> bool {
    let mut references: FxHashMap<Label, usize> = FxHashMap::default();
    for label in view.lines().flat_map(Line::labels) {
        *references.entry(label).or_default() += 1;
    }
    let mut changed = false;
    let mut n = 0;
    while n < view.len() {
        match selected(view, n, &references) {
            Some((meet, new)) => {
                let (first, last) = (view.pos[n], view.pos[meet - 1]);
                let is_label = |item: &&Item| item.line().is_none();
                let labels = view.items[first..=last].iter().filter(is_label).cloned();
                let gone = std::iter::repeat(Item::Label(Label::GONE));
                let block = new.into_iter().map(Item::from).chain(labels).chain(gone);
                let block: Vec<Item> = block.take(last + 1 - first).collect();
                for (k, item) in (first..).zip(block) {
                    view.edit_item(k, item);
                }
                changed = true;
                n = meet;
            }
            None => n += 1,
        }
    }
    changed
}

/// Where the two ways out of the jump at line `n` meet and the lines that take
/// the place of all up to there, if there can be such.
fn selected(
    view: &View,
    n: usize,
    references: &FxHashMap<Label, usize>,
) -> Option<(usize, Vec<Line>)> {
    let Code::Jump {
        label,
        test: Some(test),
    } = view.line(n).code
    else {
        return None;
    };
    view.at(label)?;
    let there = view.target(label);
    let (near, mut far) = (Arm::at(view, n + 1)?, Arm::at(view, there)?);
    if there <= n {
        return None;
    }
    // Where the two ways meet: one may have run into the other's start.
    let meet = near.then;
    if meet == there {
        far = Arm {
            sets: Vec::new(),
            then: there,
            steps: 0,
        };
    }
    if meet != far.then || meet <= n {
        return None;
    }
    // Every line up to where they meet belongs to one of them, and only this
    // jump leads to the far one.
    let near_end = n + 1 + near.steps;
    let is_whole = if far.steps > 0 {
        if references[&label] != 1 {
            return None;
        }
        there <= near_end && near_end.max(there + far.steps) == meet
    } else {
        near_end == meet
    };
    if !is_whole || (n + 1..meet).any(|m| view.is_leader(m) && m != there) {
        return None;
    }
    let mut dests: Vec<Name> = Vec::new();
    for (dest, _) in far.sets.iter().chain(&near.sets) {
        if !dests.contains(dest) {
            dests.push(*dest);
        }
    }
    if dests.is_empty()
        || dests.len() > 1 + near.steps.min(far.steps)
        || near.sets_twice()
        || far.sets_twice()
    {
        return None;
    }
    // One after another, none may read what an earlier one wrote. In an arm, a
    // `set` may not read an earlier one's variable either.
    let values = far.sets.iter().chain(&near.sets).map(|(_, value)| *value);
    let mut reads = values.chain([test.x, test.y]);
    if dests.len() > 1 && reads.any(|x| dests.contains(&x)) {
        return None;
    }
    let new = dests.iter().map(|x| {
        let (a, b) = (far.value(*x), near.value(*x));
        // Where both ways give a variable the same value, it is a `set`, which
        // the cleanup can then copy through.
        Line::rewritten(if a == b {
            vec!["set".into(), *x, a]
        } else {
            let cmp = test.cmp.text().into();
            vec!["select".into(), *x, cmp, test.x, test.y, a, b]
        })
    });
    Some((meet, new.collect()))
}
