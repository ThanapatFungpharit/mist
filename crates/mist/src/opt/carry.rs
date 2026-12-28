//! Elements found or read on one way into a block, reused there (OPTIMIZE.md O26).
//!
//! In `while lo < hi { let s = a[lo] + a[hi]; … }` each lap moves one of the two
//! indices, so one of the two elements is the one read a lap ago. Value numbering and
//! load elimination miss it, as no single value holds it on every way into the loop's
//! body. Here the ways that have it pass it to a new parameter of the block, and only
//! the others find or read it.
//!
//! An element is named by an [`Expr`] of its index. Over an edge, the expression of what
//! a block needs has the edge's arguments in the place of the block's parameters; at the
//! edge's start, something that has that expression is looked for, through the blocks
//! before it, and through parameters of their own where ways join.
//!
//! No path finds or reads more elements: what a way doesn't have, it computes where the
//! block would have. A parameter, which may cost a `set` on each edge, is only added where
//! it saves more than that. Where values can't share a variable, or an edge needs a jump of
//! its own, a program can still run a little more, so the driver compares both.

use rustc_hash::FxHashMap;

use super::rotate::rotate;
use crate::analysis::dominators::{Dominators, loops};
use crate::analysis::fold::integer_of;
use crate::analysis::summary::{Summaries, written_arrays};
use crate::content::Content;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;
use crate::numbers::EXACT_INT;

/// The most blocks gone back through for one value, and parameters added for it.
const MAX_STEPS: usize = 200;
const MAX_PARAMS: usize = 6;
/// The most blocks looked through for where something is needed.
const MAX_REGION: usize = 16;
/// The most changes made at once to one function.
const MAX_CHANGES: usize = 64;

/// Reuses elements in every function. The program's arrays are stored. Returns whether
/// anything changed.
pub fn carry(program: &mut Program) -> bool {
    let info = program.storage.as_ref().expect("storage is selected");
    let content = info.content.clone();
    let mut changed = false;
    for f in program.each_function_mut() {
        f.reorder();
        changed |= carry_in(f, &content);
    }
    changed
}

fn carry_in(f: &mut Function, content: &Content) -> bool {
    if !f.instrs().any(|i| matches!(i, Instr::Load { .. })) {
        return false;
    }
    // The loops that pass something on from lap to lap, by the block that takes it.
    let mut laps: Vec<BlockId> = Vec::new();
    let mut changed = carry_all(f, content, &mut laps);
    // The headers looked at: a loop changes, but keeps its first test.
    let mut seen: Vec<BlockId> = Vec::new();
    loop {
        let dom = Dominators::new(f);
        let mut found = loops(f, &dom).into_iter();
        let Some(l) = found.find(|l| !seen.contains(&l.header)) else {
            return changed;
        };
        seen.push(l.header);
        let mut rotated = f.clone();
        let Some(body) = rotate(&mut rotated, &dom, &l) else {
            continue;
        };
        if carry_one(&mut rotated, Some(body), content, &mut laps) {
            carry_all(&mut rotated, content, &mut laps);
            seen.push(body);
            rotated.rotated.push(body);
            *f = rotated;
            changed = true;
        }
    }
}

/// Carries until there is nothing left to, or [`MAX_CHANGES`] times.
fn carry_all(f: &mut Function, content: &Content, laps: &mut Vec<BlockId>) -> bool {
    let made = (0..MAX_CHANGES).take_while(|_| carry_one(f, None, content, laps));
    made.count() > 0
}

/// An expression, by its place in [`Exprs`].
type Id = usize;

/// What a value is, as far as equal expressions are equal values.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Expr {
    /// A constant, or a value that only its own name stands for.
    Leaf(Operand),
    /// A whole number and a constant, both and their sum exact.
    Sum(Id, i64),
    Op(OpKind, Vec<Id>),
    Mindustry(Name, Vec<Id>),
    Text(Vec<u16>, Id),
}

/// Every expression met, each once.
struct Exprs<'a> {
    all: Vec<Expr>,
    ids: FxHashMap<Expr, Id>,
    content: &'a Content,
}

impl Exprs<'_> {
    fn id(&mut self, e: Expr) -> Id {
        if let Some(id) = self.ids.get(&e) {
            return *id;
        }
        self.all.push(e.clone());
        self.ids.insert(e, self.all.len() - 1);
        self.all.len() - 1
    }

    fn sum(&mut self, x: Id, by: i64) -> Id {
        match self.all[x] {
            Expr::Sum(base, more) if more + by == 0 => base,
            Expr::Sum(base, more) => self.id(Expr::Sum(base, more + by)),
            Expr::Leaf(c) if integer_of(c).is_some() => {
                let n = integer_of(c).expect("an integer") + by;
                self.id(Expr::Leaf(Operand::number(n)))
            }
            _ if by == 0 => x,
            _ => self.id(Expr::Sum(x, by)),
        }
    }

    /// A pure operation: the name of the content with a constant index is known.
    fn operation(&mut self, name: Name, args: Vec<Id>) -> Id {
        let known = || {
            let (Expr::Mindustry(lookup, found), "sensor") = (&self.all[*args.first()?], &*name)
            else {
                return None;
            };
            let [category, index] = found[..] else {
                return None;
            };
            let (Expr::Leaf(Operand::Const(Const::Str(category))), Expr::Leaf(index), "lookup") =
                (&self.all[category], &self.all[index], &**lookup)
            else {
                return None;
            };
            let index = usize::try_from(integer_of(*index)?).ok()?;
            self.content.get(category)?.get(index).copied()
        };
        match known() {
            Some(name) => self.id(Expr::Leaf(Const::Str(name).into())),
            None => self.id(Expr::Mindustry(name, args)),
        }
    }

    /// `x` with the values of `sub` in the place of others.
    fn translated(&mut self, x: Id, sub: &FxHashMap<ValueId, Id>) -> Id {
        match self.all[x].clone() {
            Expr::Leaf(leaf) => leaf.value().and_then(|v| sub.get(&v)).map_or(x, |id| *id),
            Expr::Sum(base, by) => {
                let base = self.translated(base, sub);
                self.sum(base, by)
            }
            Expr::Op(kind, args) => {
                let args = args.iter().map(|a| self.translated(*a, sub)).collect();
                self.id(Expr::Op(kind, args))
            }
            Expr::Mindustry(name, args) => {
                let args = args.iter().map(|a| self.translated(*a, sub)).collect();
                self.operation(name, args)
            }
            Expr::Text(codes, index) => {
                let index = self.translated(index, sub);
                self.id(Expr::Text(codes, index))
            }
        }
    }

    fn for_each_leaf(&self, x: Id, f: &mut impl FnMut(ValueId)) {
        match &self.all[x] {
            Expr::Leaf(leaf) => leaf.value().into_iter().for_each(f),
            Expr::Sum(x, _) | Expr::Text(_, x) => self.for_each_leaf(*x, f),
            Expr::Op(_, args) | Expr::Mindustry(_, args) => {
                args.iter().for_each(|x| self.for_each_leaf(*x, f));
            }
        }
    }

    /// Whether two expressions surely have different values.
    fn differ(&self, x: Id, y: Id) -> bool {
        let constant = |x: Id| match self.all[x] {
            Expr::Leaf(leaf) => integer_of(leaf),
            _ => None,
        };
        match (&self.all[x], &self.all[y]) {
            _ if x == y => false,
            (
                Expr::Leaf(Operand::Const(Const::Str(a))),
                Expr::Leaf(Operand::Const(Const::Str(b))),
            ) => a != b,
            (Expr::Sum(a, m), Expr::Sum(b, n)) => a == b && m != n,
            (Expr::Sum(a, _), _) if *a == y => true,
            (_, Expr::Sum(b, _)) if *b == x => true,
            // Each content of a category has a name of its own.
            (Expr::Mindustry(f, a), Expr::Mindustry(g, b)) if f == g && a.len() == b.len() => {
                let own = match f.as_str() {
                    "lookup" => 1,
                    "sensor" => 0,
                    _ => return false,
                };
                let is_alike = |n: usize| n == own || a[n] == b[n];
                (0..a.len()).all(is_alike) && self.differ(a[own], b[own])
            }
            (Expr::Text(c, a), Expr::Text(d, b)) => {
                let rises = c.windows(2).all(|pair| pair[0] < pair[1]);
                c == d && rises && self.differ(*a, *b)
            }
            _ => constant(x).zip(constant(y)).is_some_and(|(a, b)| a != b),
        }
    }
}

/// Where an element is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Place {
    /// The variable of that name.
    Named(Id),
    /// A number of a memory block, by the block and the offset.
    At(MemoryBlock, Id),
}

/// What a block needs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Wanted {
    /// A value that only depends on others.
    Pure(Id),
    /// What an element of an array holds.
    Element(ArrayId, Place),
}

/// What an edge passes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Found {
    Old(Operand),
    /// A parameter to add, by its place in the plan.
    New(usize),
}

/// A parameter to add to `block`.
struct Param {
    block: BlockId,
    args: Vec<((BlockId, usize), Found)>,
}

struct Search<'a, 'c> {
    f: &'a Function,
    dom: &'a Dominators,
    /// The blocks that something is already passed to from lap to lap.
    laps: &'a [BlockId],
    incoming: Vec<Vec<(BlockId, usize)>>,
    exprs: Exprs<'c>,
    /// The expression of each value.
    of: Vec<Id>,
    /// The values that have each expression, with the blocks that define them.
    having: FxHashMap<Id, Vec<(BlockId, ValueId)>>,
    /// The block of each value that an instruction defines, and of each parameter.
    home: Vec<Option<BlockId>>,
    entered: Vec<Option<BlockId>>,
    places: FxHashMap<ValueId, (ArrayId, Place)>,
    /// How many times each value is used.
    uses: Vec<u32>,
    ty: Scalar,
    params: Vec<Param>,
    known: FxHashMap<(BlockId, Wanted), Option<Found>>,
    steps: usize,
}

/// Where something is needed on the ways on from a block: by its block and its
/// instruction, one on each way.
#[derive(Default)]
struct Sites {
    at: Vec<(BlockId, usize)>,
    /// Whether each block looked at meets one on every way; `None` while it is looked at.
    seen: FxHashMap<BlockId, Option<bool>>,
    /// Whether the program can stop before one.
    may_stop: bool,
}

/// A value to pass to `block`, in the place of what the instructions at `sites` define.
struct Change {
    block: BlockId,
    sites: Vec<(BlockId, usize)>,
    /// The new parameter's arguments: `None` where the edge computes its own.
    args: Vec<((BlockId, usize), Option<Found>)>,
    params: Vec<Param>,
    /// What each edge that computes its own computes.
    computed: Vec<((BlockId, usize), Wanted)>,
}

impl<'a, 'c> Search<'a, 'c> {
    fn new(
        f: &'a Function,
        dom: &'a Dominators,
        content: &'c Content,
        laps: &'a [BlockId],
    ) -> Search<'a, 'c> {
        let mut search = Search {
            f,
            dom,
            laps,
            incoming: f.incoming(),
            exprs: Exprs {
                all: Vec::new(),
                ids: FxHashMap::default(),
                content,
            },
            of: Vec::new(),
            having: FxHashMap::default(),
            home: vec![None; f.value_count()],
            entered: vec![None; f.value_count()],
            places: FxHashMap::default(),
            uses: vec![0; f.value_count()],
            ty: Scalar::Number,
            params: Vec::new(),
            known: FxHashMap::default(),
            steps: 0,
        };
        for n in 0..f.value_count() {
            let leaf = Expr::Leaf(Operand::Value(ValueId::from(n)));
            let id = search.exprs.id(leaf);
            search.of.push(id);
        }
        for b in &dom.rpo {
            for p in &f[*b].params {
                search.entered[p.index()] = Some(*b);
            }
            for i in &f[*b].instrs {
                search.define(*b, i);
            }
            let mut count = |x: Operand| {
                if let Operand::Value(v) = x {
                    search.uses[v.index()] += 1;
                }
            };
            f[*b].instrs.iter().for_each(|i| i.for_each_use(&mut count));
            f[*b].terminator.for_each_use(count);
        }
        search
    }

    fn operand(&mut self, x: Operand) -> Id {
        match x {
            Operand::Value(v) => self.of[v.index()],
            _ => self.exprs.id(Expr::Leaf(x)),
        }
    }

    fn is_whole(&self, x: Operand) -> bool {
        let is_exact = |r: Range| r.integer && r.lo.abs() <= EXACT_INT && r.hi.abs() <= EXACT_INT;
        match x {
            Operand::Value(v) => self.f[v].range.is_some_and(is_exact),
            _ => integer_of(x).is_some(),
        }
    }

    fn define(&mut self, b: BlockId, i: &Instr) {
        for d in i.defs() {
            self.home[d.index()] = Some(b);
        }
        let (dest, expr) = match i {
            Instr::Copy { dest, src } => (*dest, self.operand(*src)),
            Instr::Op { dest, kind, args } => {
                let by = match (kind, &args[..]) {
                    (OpKind::Add, [x, c]) if integer_of(*c).is_some() => Some((*x, *c, 1)),
                    (OpKind::Add, [c, x]) if integer_of(*c).is_some() => Some((*x, *c, 1)),
                    (OpKind::Sub, [x, c]) if integer_of(*c).is_some() => Some((*x, *c, -1)),
                    _ => None,
                };
                let by = by.filter(|(x, ..)| self.is_whole(*x) && self.is_whole((*dest).into()));
                let args: Vec<Id> = args.iter().map(|x| self.operand(*x)).collect();
                let id = match by {
                    Some((x, c, sign)) => {
                        let x = self.operand(x);
                        let c = integer_of(c).expect("an integer");
                        self.exprs.sum(x, sign * c)
                    }
                    None => self.exprs.id(Expr::Op(*kind, args)),
                };
                (*dest, id)
            }
            Instr::TextRead { dest, codes, index } => {
                let index = self.operand(*index);
                (*dest, self.exprs.id(Expr::Text(codes.clone(), index)))
            }
            Instr::Mindustry {
                dests,
                name,
                args,
                effect: Effect::Pure,
            } if dests.len() == 1 && *name != "link" => {
                let args = args.iter().map(|x| self.operand(*x)).collect();
                (dests[0], self.exprs.operation(*name, args))
            }
            Instr::Key {
                dest,
                name,
                array: Some(array),
            } => {
                let name = self.operand(*name);
                self.places.insert(*dest, (*array, Place::Named(name)));
                return;
            }
            Instr::Address {
                dest,
                block: block @ MemoryBlock::Named(_),
                offset,
                array: Some(array),
            } => {
                let offset = self.operand(*offset);
                (self.places).insert(*dest, (*array, Place::At(*block, offset)));
                return;
            }
            _ => return,
        };
        self.of[dest.index()] = expr;
        self.having.entry(expr).or_default().push((b, dest));
    }

    /// The arguments of `edge`, by the parameters they are passed to.
    fn passed(&mut self, edge: (BlockId, usize)) -> FxHashMap<ValueId, Id> {
        let e = self.f.edge(edge);
        let params = self.f[e.target].params.iter().copied();
        (params.zip(e.args.iter().map(|x| self.operand(*x)))).collect()
    }

    fn over(&mut self, wanted: Wanted, edge: (BlockId, usize)) -> Wanted {
        let passed = self.passed(edge);
        let mut over = |x: Id| self.exprs.translated(x, &passed);
        match wanted {
            Wanted::Pure(x) => Wanted::Pure(over(x)),
            Wanted::Element(array, Place::Named(x)) => {
                Wanted::Element(array, Place::Named(over(x)))
            }
            Wanted::Element(array, Place::At(block, x)) => {
                Wanted::Element(array, Place::At(block, over(x)))
            }
        }
    }

    /// A value with expression `x` at the end of `b`.
    fn holding(&self, x: Id, b: BlockId) -> Option<Operand> {
        if let Expr::Leaf(leaf) = self.exprs.all[x] {
            return Some(leaf);
        }
        let found = self.having.get(&x)?.iter();
        let mut found = found.filter(|(home, _)| self.dom.dominates(*home, b));
        found.next().map(|(_, v)| (*v).into())
    }

    /// Whether `i` leaves the element as it is, or `None` if it can't be told.
    /// `Some(Some(x))`: it is `x` after it.
    fn effect(&self, i: &Instr, array: ArrayId, place: Place) -> Option<Option<Operand>> {
        let relation = |elem: ValueId| {
            let (other, at) = *self.places.get(&elem)?;
            if other != array {
                return Some(false);
            }
            if at == place {
                return Some(true);
            }
            let differ = match (at, place) {
                (Place::Named(x), Place::Named(y)) => self.exprs.differ(x, y),
                (Place::At(a, x), Place::At(b, y)) => a == b && self.exprs.differ(x, y),
                _ => false,
            };
            differ.then_some(false)
        };
        match i {
            Instr::Load { dest, elem } => {
                let is_same = relation(*elem) == Some(true) && self.f[*dest].ty == self.ty;
                Some(is_same.then_some((*dest).into()))
            }
            Instr::Store { elem, value } => match relation(*elem)? {
                false => Some(None),
                // A memory block may not give back what was written: `null` reads as 0.
                true => {
                    let is_kept = matches!(place, Place::Named(_))
                        && !matches!(value, Operand::Undef(_))
                        && self.f.type_of(*value) == self.ty;
                    is_kept.then_some(Some(*value))
                }
            },
            Instr::CopyArray { dest, .. } => (*dest != array).then_some(None),
            Instr::Call {
                dests,
                function,
                args,
                ..
            } => {
                let unknown = Summaries::default();
                let mut written = written_arrays(*function, dests, args, &unknown);
                (!written.any(|a| a == array)).then_some(None)
            }
            _ => Some(None),
        }
    }

    /// Something that has what is `wanted` at the end of `b`.
    fn after(&mut self, wanted: Wanted, b: BlockId) -> Option<Found> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return None;
        }
        let place = match wanted {
            Wanted::Pure(x) => {
                if let Some(x) = self.holding(x, b) {
                    return Some(Found::Old(x));
                }
                x
            }
            Wanted::Element(array, place) => {
                for i in self.f[b].instrs.iter().rev() {
                    if let Some(x) = self.effect(i, array, place)? {
                        return Some(Found::Old(x));
                    }
                }
                match place {
                    Place::Named(x) | Place::At(_, x) => x,
                }
            }
        };
        // Before a value is defined, its name stands for what it was a lap ago.
        let mut is_defined = false;
        let mut find = |v: ValueId| is_defined |= self.home[v.index()] == Some(b);
        self.exprs.for_each_leaf(place, &mut find);
        if is_defined {
            return None;
        }
        self.before(wanted, b)
    }

    /// The same at the start of `b`.
    fn before(&mut self, wanted: Wanted, b: BlockId) -> Option<Found> {
        if let Some(found) = self.known.get(&(b, wanted)) {
            return *found;
        }
        let edges = self.incoming[b.index()].clone();
        let found = match edges[..] {
            [] => None,
            [edge] => {
                let wanted = self.over(wanted, edge);
                self.after(wanted, edge.0)
            }
            _ => self.join(wanted, b, &edges),
        };
        self.known.insert((b, wanted), found);
        found
    }

    /// The same where `edges` join: one value that all of them have, or a parameter.
    fn join(&mut self, wanted: Wanted, b: BlockId, edges: &[(BlockId, usize)]) -> Option<Found> {
        let n = self.params.len();
        if n >= MAX_PARAMS {
            return None;
        }
        self.known.insert((b, wanted), Some(Found::New(n)));
        self.params.push(Param {
            block: b,
            args: Vec::new(),
        });
        let mut args = Vec::new();
        for edge in edges {
            let over = self.over(wanted, *edge);
            let Some(found) = self.after(over, edge.0) else {
                self.forget(n);
                return None;
            };
            args.push((*edge, found));
        }
        let mut others = args.iter().map(|(_, x)| *x).filter(|x| *x != Found::New(n));
        if let Some(only @ Found::Old(x)) = others.next()
            && others.all(|x| x == only)
            && self.params.len() == n + 1
            && x.value().is_none_or(|v| self.is_before(v, b))
        {
            self.forget(n);
            return Some(only);
        }
        self.params[n].args = args;
        Some(Found::New(n))
    }

    /// Whether `v` is defined on every way to the start of `b`.
    fn is_before(&self, v: ValueId, b: BlockId) -> bool {
        let home = self.home[v.index()].or(self.entered[v.index()]);
        home.is_none_or(|home| home != b && self.dom.dominates(home, b))
    }

    /// Drops the parameters from `n` on, and what rests on them.
    fn forget(&mut self, n: usize) {
        self.params.truncate(n);
        self.known
            .retain(|_, found| !matches!(found, Some(Found::New(k)) if *k >= n));
    }

    /// The instructions of `b` that only compute `root`, once it isn't used.
    fn saved(&self, b: BlockId, root: ValueId) -> usize {
        let mut left: FxHashMap<ValueId, u32> = FxHashMap::default();
        let mut work = vec![root];
        let mut saved = 0;
        while let Some(v) = work.pop() {
            let block = self.f[b].instrs.iter();
            let Some(i) = block.into_iter().find(|i| i.defs().any(|d| d == v)) else {
                continue;
            };
            // A key only names what the others found.
            saved += usize::from(!matches!(i, Instr::Key { .. } | Instr::Address { .. }));
            i.for_each_use(|x| {
                if let Operand::Value(v) = x {
                    let left = left.entry(v).or_insert(self.uses[v.index()]);
                    *left -= 1;
                    if *left == 0 {
                        work.push(v);
                    }
                }
            });
        }
        saved
    }

    /// What computing `wanted` at the end of `b` takes.
    fn cost(&self, wanted: Wanted, b: BlockId) -> usize {
        match wanted {
            Wanted::Pure(x) => self.cost_of(x, b),
            Wanted::Element(_, Place::Named(x) | Place::At(_, x)) => 1 + self.cost_of(x, b),
        }
    }

    fn cost_of(&self, x: Id, b: BlockId) -> usize {
        if self.holding(x, b).is_some() {
            return 0;
        }
        match &self.exprs.all[x] {
            Expr::Leaf(_) => 0,
            Expr::Sum(x, _) | Expr::Text(_, x) => 1 + self.cost_of(*x, b),
            Expr::Op(_, args) | Expr::Mindustry(_, args) => {
                1 + args.iter().map(|x| self.cost_of(*x, b)).sum::<usize>()
            }
        }
    }

    /// What the instruction defines, if it is something to carry.
    fn wanted(&self, (b, at): (BlockId, usize)) -> Option<(ValueId, Wanted)> {
        match &self.f[b].instrs[at] {
            Instr::Mindustry { dests, name, .. } if *name == "sensor" => {
                Some((dests[0], Wanted::Pure(self.of[dests[0].index()])))
            }
            Instr::Load { dest, elem } => {
                let (array, place) = *self.places.get(elem)?;
                // A variable of its own, or a place that is a constant.
                let (Place::Named(x) | Place::At(_, x)) = place;
                let is_fixed =
                    matches!(self.exprs.all[x], Expr::Leaf(leaf) if leaf.value().is_none());
                (!is_fixed).then_some((*dest, Wanted::Element(array, place)))
            }
            _ => None,
        }
    }

    /// Whether every way on from `b`, itself included, comes to a site of `wanted`
    /// before what is wanted changes and before it leaves what `start` dominates.
    fn meets(&self, start: BlockId, b: BlockId, wanted: Wanted, sites: &mut Sites) -> bool {
        if let Some(known) = sites.seen.get(&b) {
            // A way that goes round may never come to one.
            return known.unwrap_or(false);
        }
        if !self.dom.dominates(start, b) || sites.seen.len() == MAX_REGION {
            return false;
        }
        sites.seen.insert(b, None);
        for (at, i) in self.f[b].instrs.iter().enumerate() {
            if self.wanted((b, at)).is_some_and(|(_, own)| own == wanted) {
                sites.at.push((b, at));
                sites.seen.insert(b, Some(true));
                return true;
            }
            if let Wanted::Element(array, place) = wanted
                && self.effect(i, array, place) != Some(None)
            {
                return false;
            }
            sites.may_stop |= matches!(i, Instr::Check { .. } | Instr::Call { .. });
        }
        let mut next = self.f[b].successors().peekable();
        let meets =
            next.peek().is_some() && next.all(|next| self.meets(start, next, wanted, sites));
        sites.seen.insert(b, Some(meets));
        meets
    }

    /// What to pass to `b` in the place of `wanted`, if that saves instructions on every
    /// way that has it.
    fn change(&mut self, b: BlockId, wanted: Wanted, dest: ValueId) -> Option<Change> {
        if !self.is_known(wanted, b, true) {
            return None;
        }
        self.ty = self.f[dest].ty;
        let mut sites = Sites::default();
        if !self.meets(b, b, wanted, &mut sites) {
            return None;
        }
        let saves = sites.at.iter().map(|site| {
            let (dest, _) = self.wanted(*site).expect("something to carry");
            (self.f[dest].ty == self.ty).then(|| self.saved(site.0, dest))
        });
        let saved = saves.collect::<Option<Vec<_>>>()?.into_iter().min()?;
        self.params.clear();
        self.known.clear();
        let mut args = Vec::new();
        let mut computed = Vec::new();
        let mut is_found = false;
        for edge in self.incoming[b.index()].clone() {
            self.steps = 0;
            let over = self.over(wanted, edge);
            let n = self.params.len();
            let mut found = self.after(over, edge.0);
            // Each parameter may cost a `set` on the way, and so may the one here.
            if found.is_some() && self.params.len() + 1 >= saved {
                self.forget(n);
                found = None;
            }
            if found.is_none() {
                // The program may stop first: nothing is moved before that.
                if sites.may_stop
                    || !self.is_known(over, edge.0, false)
                    || self.cost(over, edge.0) > saved
                {
                    return None;
                }
                computed.push((edge, over));
            }
            is_found |= found.is_some();
            args.push((edge, found));
        }
        // In a loop, a lap must have it for the next. What only the way in has saves
        // something once, and computing it at the end of a lap takes a jump each time,
        // unless the lap passes something on already.
        let is_back = |edge: &(BlockId, usize)| self.dom.dominates(b, edge.0);
        let mut back = args.iter().filter(|(edge, _)| is_back(edge)).peekable();
        if !self.laps.contains(&b)
            && back.peek().is_some()
            && back.all(|(_, found)| found.is_none())
        {
            return None;
        }
        is_found.then(|| Change {
            block: b,
            sites: sites.at,
            args,
            params: std::mem::take(&mut self.params),
            computed,
        })
    }

    /// Whether the values that `wanted` is made of are all defined at the end of `b`, or
    /// already at its start.
    fn is_known(&self, wanted: Wanted, b: BlockId, at_start: bool) -> bool {
        let (Wanted::Pure(x) | Wanted::Element(_, Place::Named(x) | Place::At(_, x))) = wanted;
        let mut is_known = true;
        let mut check = |v: ValueId| {
            let own = self.home[v.index()];
            is_known &= !(at_start && own == Some(b));
            let home = own.or(self.entered[v.index()]);
            is_known &= home.is_none_or(|home| self.dom.dominates(home, b));
        };
        self.exprs.for_each_leaf(x, &mut check);
        is_known
    }

    /// The first change to `b` that saves something: a value before a name, as with the
    /// value the name may not be needed.
    fn first(&mut self, b: BlockId) -> Option<Change> {
        if self.incoming[b.index()].len() < 2 {
            return None;
        }
        self.first_of(b, true).or_else(|| self.first_of(b, false))
    }

    fn first_of(&mut self, b: BlockId, values: bool) -> Option<Change> {
        let mut tried: Vec<Wanted> = Vec::new();
        let mut region = vec![b];
        let mut n = 0;
        while let Some(x) = region.get(n).copied() {
            n += 1;
            for at in 0..self.f[x].instrs.len() {
                if values != matches!(self.f[x].instrs[at], Instr::Load { .. }) {
                    continue;
                }
                let Some((dest, wanted)) = self.wanted((x, at)) else {
                    continue;
                };
                if tried.contains(&wanted) {
                    continue;
                }
                tried.push(wanted);
                if let Some(change) = self.change(b, wanted, dest) {
                    return Some(change);
                }
            }
            for next in self.f[x].successors() {
                let is_new = !region.contains(&next) && self.dom.dominates(b, next);
                if is_new && region.len() < MAX_REGION {
                    region.push(next);
                }
            }
        }
        None
    }
}

/// Makes one change, to `only` if that is given.
fn carry_one(
    f: &mut Function,
    only: Option<BlockId>,
    content: &Content,
    laps: &mut Vec<BlockId>,
) -> bool {
    let dom = Dominators::new(f);
    let mut search = Search::new(f, &dom, content, laps);
    let mut blocks = dom.rpo.iter().filter(|b| only.is_none_or(|x| x == **b));
    let Some(change) = blocks.find_map(|b| search.first(*b)) else {
        return false;
    };
    let is_lap = change
        .args
        .iter()
        .any(|(edge, found)| found.is_some() && dom.dominates(change.block, edge.0));
    let exprs = search.exprs;
    let having = search.having;
    let dests: Vec<ValueId> = (change.sites.iter())
        .map(|(b, at)| f[*b].instrs[*at].defs().next().expect("a value"))
        .collect();
    let like = Value {
        range: None,
        ..f[dests[0]]
    };
    // What each edge computes first, as the edges' numbers stay the same.
    let mut made: FxHashMap<(BlockId, usize), Operand> = FxHashMap::default();
    let mut moved: FxHashMap<(BlockId, usize), (BlockId, usize)> = FxHashMap::default();
    for (edge, wanted) in &change.computed {
        let mut block = Computing {
            f,
            exprs: &exprs,
            having: &having,
            dom: &dom,
            at: edge.0,
            out: Vec::new(),
        };
        let x = block.wanted(*wanted, &like);
        let out = block.out;
        made.insert(*edge, x);
        if matches!(f[edge.0].terminator, Terminator::Jump(_)) {
            f[edge.0].instrs.extend(out);
            continue;
        }
        let args = std::mem::take(&mut f.edge_mut(*edge).args);
        let target = change.block;
        let between = f.add_block(Block {
            params: Vec::new(),
            instrs: out,
            terminator: Terminator::Jump(Edge { target, args }),
        });
        f.edge_mut(*edge).target = between;
        let at = f.order.iter().position(|b| *b == edge.0);
        f.order
            .insert(at.expect("a block of the function") + 1, between);
        moved.insert(*edge, (between, 0));
    }
    let new: Vec<ValueId> = change.params.iter().map(|_| f.add_value(like)).collect();
    let operand = |x: Found| match x {
        Found::Old(x) => x,
        Found::New(n) => new[n].into(),
    };
    for (param, value) in change.params.iter().zip(&new) {
        f[param.block].params.push(*value);
        for (edge, x) in &param.args {
            let edge = moved.get(edge).unwrap_or(edge);
            f.edge_mut(*edge).args.push(operand(*x));
        }
    }
    let value = f.add_value(like);
    f[change.block].params.push(value);
    for (edge, x) in &change.args {
        let x = x.map_or_else(|| made[edge], operand);
        let edge = moved.get(edge).unwrap_or(edge);
        f.edge_mut(*edge).args.push(x);
    }
    for (b, at) in &change.sites {
        f[*b].instrs.remove(*at);
    }
    if is_lap && !laps.contains(&change.block) {
        laps.push(change.block);
    }
    f.substitute(&dests.into_iter().map(|dest| (dest, value.into())).collect());
    true
}

/// Writes the instructions that compute an expression at the end of a block.
struct Computing<'a> {
    f: &'a mut Function,
    exprs: &'a Exprs<'a>,
    having: &'a FxHashMap<Id, Vec<(BlockId, ValueId)>>,
    dom: &'a Dominators,
    at: BlockId,
    out: Vec<Instr>,
}

impl Computing<'_> {
    fn wanted(&mut self, wanted: Wanted, like: &Value) -> Operand {
        let (array, place) = match wanted {
            Wanted::Pure(x) => return self.value(x, like.ty),
            Wanted::Element(array, place) => (Some(array), place),
        };
        let elem = self.f.new_value(Scalar::ElemRef);
        let select = match place {
            Place::Named(x) => Instr::Key {
                dest: elem,
                name: self.value(x, Scalar::Str),
                array,
            },
            Place::At(block, x) => Instr::Address {
                dest: elem,
                block,
                offset: self.value(x, Scalar::Number),
                array,
            },
        };
        let dest = self.f.add_value(*like);
        self.out.extend([select, Instr::Load { dest, elem }]);
        dest.into()
    }

    fn value(&mut self, x: Id, ty: Scalar) -> Operand {
        if let Expr::Leaf(leaf) = self.exprs.all[x] {
            return leaf;
        }
        let known = self.having.get(&x).into_iter().flatten();
        let mut known = known.filter(|(home, _)| self.dom.dominates(*home, self.at));
        if let Some((_, v)) = known.next() {
            return (*v).into();
        }
        // Any value that has a part of it says what type that is.
        let types = |f: &Function, x: Id| {
            let known = self.having.get(&x).and_then(|all| all.first());
            known.map_or(Scalar::Number, |(_, v)| f[*v].ty)
        };
        let part = |c: &mut Self, x: Id| {
            let ty = match &c.exprs.all[x] {
                Expr::Mindustry(name, args) if *name == "lookup" => c.category(args[0]),
                _ => types(c.f, x),
            };
            c.value(x, ty)
        };
        let expr = self.exprs.all[x].clone();
        let i = match expr {
            Expr::Leaf(_) => unreachable!("a leaf is a value"),
            Expr::Sum(x, by) => {
                let args = vec![part(self, x), Operand::number(by)];
                let dest = self.f.new_value(ty);
                Instr::Op {
                    dest,
                    kind: OpKind::Add,
                    args,
                }
            }
            Expr::Op(kind, args) => {
                let args = args.iter().map(|x| part(self, *x)).collect();
                let dest = self.f.new_value(ty);
                Instr::Op { dest, kind, args }
            }
            Expr::Mindustry(name, args) => {
                let args = args.iter().map(|x| part(self, *x)).collect();
                Instr::Mindustry {
                    dests: vec![self.f.new_value(ty)],
                    name,
                    args,
                    effect: Effect::Pure,
                }
            }
            Expr::Text(codes, index) => {
                let index = part(self, index);
                let dest = self.f.new_value(ty);
                Instr::TextRead { dest, codes, index }
            }
        };
        let dest = i.defs().next().expect("a value");
        self.out.push(i);
        dest.into()
    }

    /// The type of what a `lookup` in the category gives.
    fn category(&self, category: Id) -> Scalar {
        match self.exprs.all[category] {
            Expr::Leaf(Operand::Const(Const::Str(name))) => match name.as_str() {
                "item" => Scalar::Item,
                "liquid" => Scalar::Liquid,
                "unit" => Scalar::UnitType,
                "block" => Scalar::Block,
                other => unreachable!("no array is keyed in '{other}'"),
            },
            _ => unreachable!("a category is a constant"),
        }
    }
}
