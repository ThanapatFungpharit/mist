//! An access that is split, and the split.

use crate::analysis::ranges::integral_values;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// The most instructions an arm copies.
pub(super) const REGION_MAX: usize = 8;
/// The largest array split whole: each access is copied once an element.
pub(super) const SIZE_MAX: u64 = 8;

/// Where each value is used: the block, and the instruction's number, the
/// terminator's being the one past the last.
pub(super) struct Uses(Vec<Vec<(BlockId, usize)>>);

impl Uses {
    pub fn new(f: &Function) -> Uses {
        let mut uses = vec![Vec::new(); f.value_count()];
        for (b, block) in f.each_block() {
            let mut at = |x: Operand, n: usize| {
                if let Operand::Value(v) = x {
                    uses[v.index()].push((b, n));
                }
            };
            for (n, i) in block.instrs.iter().enumerate() {
                i.for_each_use(|x| at(x, n));
            }
            block.terminator.for_each_use(|x| at(x, block.instrs.len()));
        }
        Uses(uses)
    }

    pub fn of(&self, v: ValueId) -> &[(BlockId, usize)] {
        &self.0[v.index()]
    }

    /// Whether `v` is used past what a site copies.
    pub fn outlives(&self, v: ValueId, site: &Site) -> bool {
        (self.of(v).iter()).any(|(b, n)| *b != site.block || *n >= site.reach())
    }

    /// The number of the instruction of `b` that takes `v`, if nothing else
    /// does.
    pub fn only(&self, v: ValueId, b: BlockId, block: &Block) -> Option<usize> {
        match self.of(v) {
            [(at, n)] if *at == b && *n < block.instrs.len() => Some(*n),
            _ => None,
        }
    }
}

/// An access at a run-time index: instructions `start..end` of `block` are what
/// each arm copies.
#[derive(Clone, Debug)]
pub(super) struct Site {
    pub block: BlockId,
    pub start: usize,
    pub end: usize,
    pub index: ValueId,
    /// The elements with an arm.
    pub first: i64,
    pub last: i64,
    /// Whether there is one more arm, which stops the program, for an index out
    /// of range.
    pub stops: bool,
    /// Whether each arm also copies the block's branch, which tests a loaded
    /// value: nothing is left of the block after the arms.
    pub branches: bool,
}

impl Site {
    /// The number after the last thing copied, the branch's being the one past
    /// the instructions.
    pub fn reach(&self) -> usize {
        self.end + usize::from(self.branches)
    }
}

/// Whether the arms for the access `at..end` of `b` can each end with the
/// block's branch, which then tests the element's variable itself: the branch
/// takes a value loaded there, and nothing the arms would compute is used in
/// another block.
pub(super) fn can_branch(f: &Function, b: BlockId, at: usize, end: usize, uses: &Uses) -> bool {
    let block = &f[b];
    let Terminator::Branch { left, right, .. } = block.terminator else {
        return false;
    };
    let tests_loaded = block.instrs[at..end].iter().any(|i| match i {
        Instr::Load { dest, .. } => [left, right].contains(&(*dest).into()),
        _ => false,
    });
    let is_movable = |i: &Instr| match i {
        Instr::Call { .. } | Instr::CopyArray { .. } => false,
        Instr::Elem { indices, .. } => !indices.iter().any(|x| x.value().is_some()),
        _ => true,
    };
    let stays = |d: ValueId| uses.of(d).iter().all(|(at, _)| *at == b);
    block.instrs.len() - at <= REGION_MAX
        && tests_loaded
        && block.instrs[end..].iter().all(is_movable)
        && block.instrs[at..].iter().flat_map(Instr::defs).all(stays)
}

/// Splits a site's block into the tests, the arms and the rest.
pub(super) fn split(f: &mut Function, mut site: Site) {
    let b = site.block;
    if site.stops || site.last - site.first >= SIZE_MAX as i64 {
        truncate(f, &mut site);
    }
    let uses = Uses::new(f);
    let mut region = f[b].instrs.split_off(site.start);
    let rest = region.split_off(site.end - site.start);
    let end = std::mem::replace(&mut f[b].terminator, Terminator::Unreachable);
    // The values computed in the arms and used later become parameters.
    let out: Vec<ValueId> = (region.iter().flat_map(Instr::defs))
        .filter(|d| uses.outlives(*d, &site))
        .collect();
    let params: Vec<ValueId> = out.iter().map(|d| f.add_value(f[*d])).collect();
    let passed: Vec<Operand> = params.iter().map(|p| (*p).into()).collect();
    let sub = bind(&out, &passed);
    let mut after = Vec::new();
    let terminator = if site.branches {
        end
    } else {
        let rest = f.add_block(Block {
            params,
            instrs: rest,
            terminator: end,
        });
        after.push(rest);
        Terminator::Jump(Edge {
            target: rest,
            args: out.iter().map(|d| (*d).into()).collect(),
        })
    };
    if !sub.is_empty() {
        let others = f.order.iter().copied().filter(|x| *x != b);
        for other in others.chain(after.iter().copied()).collect::<Vec<_>>() {
            rename(&mut f[other], &sub);
        }
    }
    let region = f.add_block(Block {
        params: Vec::new(),
        instrs: region,
        terminator,
    });
    let arms: Vec<BlockId> = (site.first..=site.last)
        .map(|k| {
            let arm = f.clone_blocks(&[region])[0];
            let index = [(site.index, Operand::number(k))].into_iter().collect();
            rename(&mut f[arm], &index);
            arm
        })
        .collect();
    let tests = if site.stops || arms.len() as u64 > SIZE_MAX {
        tree(f, &site, &arms)
    } else {
        chain(f, &site, &arms)
    };
    let at = f.order.iter().position(|x| *x == b);
    let at = at.expect("a block of the function") + 1;
    f.order.splice(at..at, [tests, arms, after].concat());
}

fn rename(block: &mut Block, sub: &Substitution) {
    for i in &mut block.instrs {
        i.map_uses(|x| replaced(sub, x));
    }
    block.terminator.map_uses(|x| replaced(sub, x));
}

/// Truncates the index as the access would (STORAGE.md M3), unless it is an
/// integer: the tests compare it. Only the elements take the truncated number:
/// in `a[i] += i`, what is added keeps its fraction.
fn truncate(f: &mut Function, site: &mut Site) {
    if integral_values(f)[site.index.index()] {
        return;
    }
    let whole = f.add_value(Value {
        ty: Scalar::Number,
        hint: Name::new("index"),
        range: None,
    });
    let sub = [(site.index, whole.into())].into_iter().collect();
    let instrs = &mut f[site.block].instrs;
    for i in &mut instrs[site.start..site.end] {
        if matches!(i, Instr::Elem { .. }) {
            i.map_uses(|x| replaced(&sub, x));
        }
    }
    let truncation = Instr::Op {
        dest: whole,
        kind: OpKind::BitOr,
        args: vec![site.index.into(), Operand::number(0)],
    };
    instrs.insert(site.start, truncation);
    site.start += 1;
    site.end += 1;
    site.index = whole;
}

fn branch(cmp: Cmp, index: ValueId, bound: i64, then: BlockId, otherwise: BlockId) -> Terminator {
    Terminator::Branch {
        cmp,
        left: index.into(),
        right: Operand::number(bound),
        then: Edge::to(then),
        otherwise: Edge::to(otherwise),
    }
}

/// Tests from the site's block on, one for each arm but the last. Returns the
/// blocks made.
fn chain(f: &mut Function, site: &Site, arms: &[BlockId]) -> Vec<BlockId> {
    let [first, others @ ..] = arms else {
        return Vec::new();
    };
    let made: Vec<BlockId> = (others.iter().skip(1))
        .map(|_| f.add_block(Block::default()))
        .collect();
    f[site.block].terminator = Terminator::Jump(Edge::to(*first));
    let tests = [site.block].into_iter().chain(made.iter().copied());
    for (k, test) in tests.enumerate().take(others.len()) {
        let next = made.get(k).copied().unwrap_or(arms[k + 1]);
        let number = site.first + k as i64;
        f[test].terminator = branch(Cmp::Equal, site.index, number, arms[k], next);
    }
    made
}

/// Tests from the site's block on that halve the arms, so that the estimate
/// (CODEGEN.md G11) takes each arm to run as often as another: they become one
/// `read @counter` whatever their shape. Returns the blocks made.
fn tree(f: &mut Function, site: &Site, arms: &[BlockId]) -> Vec<BlockId> {
    let mut made = Vec::new();
    let mut test = site.block;
    if site.stops {
        // An element out of range: storage selection makes it stop there.
        let array = (f[arms[0]].instrs.iter()).find_map(|i| match i {
            Instr::Elem { array, .. } => Some(*array),
            _ => None,
        });
        let elem = Instr::Elem {
            dest: f.new_value(Scalar::ElemRef),
            array: array.expect("an access"),
            indices: vec![Operand::number(-1)],
            checked: true,
            is_unsafe: false,
        };
        let out = f.add_block(Block {
            instrs: vec![elem],
            ..Block::default()
        });
        made.push(out);
        for (cmp, bound) in [(Cmp::LessThan, site.first), (Cmp::GreaterThan, site.last)] {
            let inside = f.add_block(Block::default());
            made.push(inside);
            f[test].terminator = branch(cmp, site.index, bound, out, inside);
            test = inside;
        }
    }
    let halving = Halving { site, arms };
    if let [arm] = arms {
        f[test].terminator = Terminator::Jump(Edge::to(*arm));
    } else {
        halving.halve(f, test, site.first, site.last, &mut made);
    }
    made
}

struct Halving<'a> {
    site: &'a Site,
    arms: &'a [BlockId],
}

impl Halving<'_> {
    /// `test` goes to the arm of an index in `lo..=hi`, more than one.
    fn halve(&self, f: &mut Function, test: BlockId, lo: i64, hi: i64, made: &mut Vec<BlockId>) {
        let middle = (lo + hi).div_euclid(2);
        let sides = [(lo, middle), (middle + 1, hi)];
        let [then, otherwise] = sides.map(|(n, m)| {
            if n == m {
                return self.arms[(n - self.site.first) as usize];
            }
            let new = f.add_block(Block::default());
            made.push(new);
            new
        });
        f[test].terminator = branch(Cmp::LessThan, self.site.index, middle + 1, then, otherwise);
        for (side, (n, m)) in [then, otherwise].into_iter().zip(sides) {
            if n != m {
                self.halve(f, side, n, m, made);
            }
        }
    }
}
