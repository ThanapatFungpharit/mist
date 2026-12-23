//! Which strategy each group of arrays gets (STORAGE.md M6).

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::cost::{Cost, cost, packed_overhead, words_of};
use super::groups::{Group, Groups, Index, collect};
use super::{Options, StorageError, Strategy, block_capacity};
use crate::analysis::calls::CallGraph;
use crate::content::ContentTable;
use crate::intern::Name;
use crate::ir::*;
use crate::numbers::is_integer;

/// The smallest array a hybrid table takes by default: one past a content
/// category, which keyed storage would otherwise hold (§5.7).
const FALLBACK_MIN: u64 = 263;
/// The most elements a table array takes: its table has a line for each (less a
/// hybrid's keyed ones) and its declarations one for each six, so past this the
/// program can't fit a processor's 1000 lines.
const TABLE_MAX: u64 = 800;
/// A character's code is below this: `read` gives a Java `char`.
const CHARACTERS: f64 = 65536.0;
/// The most elements a constant string holds (§5.8). The game takes 100 KB of
/// code (`LogicBlock.maxByteLen`), and a character is written in up to six
/// bytes: one such string leaves three quarters of it.
const TEXT_MAX: u64 = 4096;
/// The most elements of all the program's constant strings, half the code the
/// game takes: past it, an array has to live elsewhere.
const TEXT_TOTAL: u64 = 8192;
/// What the fractions of a constant string may be divided by (§5.8).
const DIVISORS: [i64; 14] = [1, 2, 4, 5, 8, 10, 16, 20, 25, 32, 50, 64, 100, 1000];

/// The types of content that a `lookup` category gives.
pub(super) const CONTENT: [(&str, Scalar); 4] = [
    ("item", Scalar::Item),
    ("liquid", Scalar::Liquid),
    ("block", Scalar::Block),
    ("unit", Scalar::UnitType),
];

/// What was chosen for a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    /// Its elements are never read or written, so it needs no storage.
    Unused,
    /// Its elements are bits of the words of another group.
    Packed,
    In(Strategy),
}

/// A group chosen for some storage didn't fit what the others left: it may
/// still be packed (§5.5).
pub(super) struct Unplaced {
    pub group: usize,
    pub message: String,
}

/// Why each strategy is ruled out for a group.
struct Reasons(FxHashMap<Strategy, String>);

impl Reasons {
    fn possible(&self) -> Vec<Strategy> {
        let all = Strategy::ALL.into_iter();
        all.filter(|s| !self.0.contains_key(s)).collect()
    }
}

/// The words of a packed group.
pub(super) struct Words {
    pub array: ArrayId,
    /// The number of their own group.
    pub group: usize,
}

/// The groups of a program and what is chosen for each.
pub(super) struct Selection<'a> {
    pub options: &'a Options,
    pub table: &'a ContentTable,
    /// The program's groups, then those of the words of packed ones.
    pub groups: Vec<Group>,
    pub chosen: Vec<Choice>,
    /// The words of each packed group, by its number.
    pub words: IndexMap<usize, Words>,
    group_of: FxHashMap<ArrayId, usize>,
    /// The arrays a recursive function saves.
    saved: FxHashSet<ArrayId>,
    enums: FxHashMap<Name, Vec<Name>>,
}

/// `values` as characters: as they are, or with one operation after the read, a
/// subtraction or a division that gives each value back exactly.
fn characters(values: &[f64]) -> Option<Text> {
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let text = |codes: Vec<u16>, offset, divisor| Text {
        codes,
        offset,
        divisor,
        category: None,
    };
    if values.iter().all(|v| is_integer(*v)) {
        let is_plain = low >= 0.0 && high < CHARACTERS;
        let offset = if is_plain { 0.0 } else { -low };
        if high + offset >= CHARACTERS || low.abs() > 2_f64.powi(52) {
            return None;
        }
        let codes = values.iter().map(|v| (v + offset) as u16).collect();
        return Some(text(codes, offset as i64, 1));
    }
    DIVISORS.into_iter().find_map(|divisor| {
        let d = divisor as f64;
        let code = |v: &f64| {
            let c = (v * d).round_ties_even();
            ((0.0..CHARACTERS).contains(&c) && c / d == *v).then_some(c as u16)
        };
        let codes: Option<Vec<u16>> = values.iter().map(code).collect();
        Some(text(codes?, 0, divisor))
    })
}

/// The row-major number of the element at constant `indices`.
fn flat(indices: &[Index], dims: &[u64]) -> Option<i128> {
    indices.iter().zip(dims).try_fold(0, |flat, (x, size)| {
        let Operand::Const(Const::Number(n)) = x.operand else {
            return None;
        };
        Some(flat * i128::from(*size) + n.trunc())
    })
}

impl<'a> Selection<'a> {
    pub fn new(
        program: &Program,
        options: &'a Options,
        table: &'a ContentTable,
        shared: &mut Groups,
    ) -> Selection<'a> {
        let (groups, group_of) = collect(program, shared);
        let recursive = CallGraph::new(program).recursive;
        let mut saved = FxHashSet::default();
        for f in program.functions.values() {
            if recursive.contains(&f.name) {
                saved.extend(super::groups::arrays_of(f));
            }
        }
        Selection {
            options,
            table,
            groups,
            chosen: Vec::new(),
            words: IndexMap::new(),
            group_of,
            saved,
            enums: program.enums.clone(),
        }
    }

    /// Chooses each group's strategy and lays the groups out.
    pub fn select(mut self, program: &mut Program) -> Result<StorageInfo, StorageError> {
        self.choose(&mut program.arrays)?;
        loop {
            match self.lay_out(&mut program.arrays) {
                Ok(info) => return Ok(info),
                // The fallback of research/ARRAY-GAP.md D1: nothing unpacked
                // fits.
                Err(Unplaced { group, message }) => {
                    let g = &self.groups[group];
                    if self.chosen[group] == Choice::Packed
                        || self.why_not_packed(g).is_some()
                        || !self.pack(group, &mut program.arrays)
                    {
                        return Err(StorageError(message));
                    }
                }
            }
        }
    }

    fn choose(&mut self, arrays: &mut Arrays) -> Result<(), StorageError> {
        let count = self.groups.len();
        self.chosen = vec![Choice::Unused; count];
        let mut characters = 0;
        for k in 0..count {
            let g = &self.groups[k];
            if g.accesses.is_empty() && !g.is_copied() {
                continue; // only bounds-checked
            }
            let mut why = self.reasons(g);
            match self.text(g) {
                Ok(text) if characters + g.size() <= TEXT_TOTAL => {
                    self.groups[k].text = Some(text);
                }
                Ok(_) => {
                    let reason = format!("the program's strings would pass {TEXT_TOTAL} elements");
                    why.0.insert(Strategy::Text, reason);
                }
                Err(reason) => {
                    why.0.insert(Strategy::Text, reason);
                }
            }
            let g = &self.groups[k];
            let possible = why.possible();
            let forced = self.options.prefer.filter(|s| possible.contains(s));
            let unpackable = self.why_not_packed(g);
            let wants_packing = self.options.pack
                || possible.is_empty()
                || (forced.is_none() && self.packing_is_cheaper(g, &possible));
            if unpackable.is_none() && wants_packing && self.pack(k, arrays) {
                continue;
            }
            let g = &self.groups[k];
            let strategy = match forced.or_else(|| self.cheapest(g, &possible)) {
                Some(strategy) => strategy,
                // Every other strategy failed, packing included (§5.7).
                None if self.falls_back(g) => Strategy::Hybrid,
                None => return Err(no_storage(g, &why, unpackable)),
            };
            self.chosen[k] = Choice::In(strategy);
            if strategy == Strategy::Text {
                characters += g.size();
            }
        }
        Ok(())
    }

    fn cost(&self, g: &Group, strategy: Strategy) -> Cost {
        cost(g, strategy, self.largest_category())
    }

    /// The most names a content category has.
    pub fn largest_category(&self) -> u64 {
        let sizes = self.table.categories.values().map(Vec::len);
        sizes.max().unwrap_or(0) as u64
    }

    fn cheapest(&self, g: &Group, possible: &[Strategy]) -> Option<Strategy> {
        possible.iter().copied().min_by(|a, b| {
            let (x, y) = (self.cost(g, *a), self.cost(g, *b));
            x.compare(y, self.options.prefer_size).then(a.cmp(b))
        })
    }

    /// Whether packing `g`, its words in their cheapest storage, costs less than
    /// every unpacked candidate.
    fn packing_is_cheaper(&self, g: &Group, possible: &[Strategy]) -> bool {
        let (words, overhead) = packed_overhead(g);
        let by_word = self.reasons(&words).possible();
        // A constant string can't hold them: they change.
        let by_word: Vec<Strategy> =
            (by_word.into_iter().filter(|s| *s != Strategy::Text)).collect();
        let (Some(packed), Some(best)) =
            (self.cheapest(&words, &by_word), self.cheapest(g, possible))
        else {
            return false;
        };
        let packed = self.cost(&words, packed) + overhead;
        (packed.compare(self.cost(g, best), self.options.prefer_size)).is_lt()
    }

    /// Gives group `k` an array of words, and chooses the words' storage.
    /// Returns whether some fits them.
    fn pack(&mut self, k: usize, arrays: &mut Arrays) -> bool {
        let g = &self.groups[k];
        let mut words = words_of(g);
        words.elems.clone_from(&g.elems);
        words.accesses = [&g.accesses[..], &g.accesses[..]].concat();
        let mut possible = self.reasons(&words).possible();
        possible.retain(|s| *s != Strategy::Text);
        let Some(strategy) = self.cheapest(&words, &possible) else {
            return false;
        };
        let array = arrays.add(Array {
            element: words.element,
            dims: words.dims.clone(),
            hint: words.hint,
            layout: None,
        });
        words.arrays.push(array);
        let group = self.groups.len();
        self.groups.push(words);
        self.chosen.push(Choice::In(strategy));
        self.words.insert(k, Words { array, group });
        self.chosen[k] = Choice::Packed;
        true
    }

    /// Why each strategy but a constant string is ruled out for `g`.
    fn reasons(&self, g: &Group) -> Reasons {
        let mut why = FxHashMap::default();
        let options = self.options;
        let size = g.size();
        let mut rule_out = |s: Strategy, reason: String| {
            why.insert(s, reason);
        };
        let is_constant = g.is_copied_at_constants
            && (g.elems.iter()).all(|(indices, _)| indices.iter().all(|x| x.is_constant()));
        if !is_constant {
            rule_out(Strategy::Scalar, "it is indexed at run time".into());
        }
        let largest_block = self.largest_block();
        let no_block = "no memory block is given (--memory)";
        if !(matches!(g.element, Scalar::Number | Scalar::Bool | Scalar::Enum(_))
            || options.memory_keeps_object)
        {
            let reason = format!("memory blocks hold numbers, not {}", g.element);
            rule_out(Strategy::Memory, reason);
        } else if options.memory.is_empty() {
            rule_out(Strategy::Memory, no_block.into());
        } else if size > largest_block {
            let reason = format!("{size} elements don't fit a memory block");
            rule_out(Strategy::Memory, reason);
        } else if g.element == Scalar::Number
            && !options.memory_keeps_object
            && !self.is_never_null(g)
        {
            let reason = "it may hold null, which memory might not keep (STORAGE.md §8.4)";
            rule_out(Strategy::Memory, reason.into());
        }
        let span = self.span_capacity();
        if !options.memory_keeps_object {
            let reason = "spanning memory blocks needs memory that keeps objects (build 160)";
            rule_out(Strategy::Spanned, reason.into());
        } else if options.memory.is_empty() {
            rule_out(Strategy::Spanned, no_block.into());
        } else if size <= largest_block {
            rule_out(Strategy::Spanned, "it fits one memory block".into());
        } else if size > span {
            let reason = format!(
                "{size} elements don't fit the memory blocks given ({span} numbers, with room \
                 for the table)"
            );
            rule_out(Strategy::Spanned, reason);
        }
        let capacity = self.largest_category();
        if size > capacity {
            let reason = format!(
                "{size} elements need more keys than a content category has ({capacity} in \
                 game version {})",
                self.table.version
            );
            rule_out(Strategy::Keyed, reason);
        }
        for s in [Strategy::Table, Strategy::Hybrid] {
            if !options.memory_keeps_object {
                rule_out(s, "a table's select needs build 160".into());
            } else if size > TABLE_MAX {
                let reason = format!("{size} elements would make a table past {TABLE_MAX} lines");
                rule_out(s, reason);
            } else if !options.tables.is_some_and(|t| t.allows(s)) {
                let reason = if s == Strategy::Hybrid {
                    format!(
                        "a hybrid table is only a fallback, for arrays of {FALLBACK_MIN} to \
                         {TABLE_MAX} elements that aren't bool"
                    )
                } else {
                    "full tables are experimental (--tables)".into()
                };
                rule_out(s, reason);
            }
        }
        Reasons(why)
    }

    /// The constant string that holds `g`, or why there is none (§5.8). Every
    /// store gives an element the one constant it ever holds, so a read sees it
    /// whenever it runs: the checker's definite assignment (SEMANTICS.md S10)
    /// puts each read after the stores.
    fn text(&self, g: &Group) -> Result<Text, String> {
        let size = g.size();
        if !self.options.memory_keeps_object {
            return Err("read on a string needs build 160".into());
        }
        if g.is_copied() {
            return Err("it is copied whole".into());
        }
        if size > TEXT_MAX {
            return Err(format!("{size} elements make a string past {TEXT_MAX}"));
        }
        let mut written: IndexMap<usize, Operand> = IndexMap::new();
        for op in &g.ops {
            let Some(value) = op.stored else {
                continue;
            };
            let k = flat(&op.indices, &g.dims).and_then(|k| usize::try_from(k).ok());
            let Some(k) = k.filter(|k| (*k as u64) < size) else {
                return Err("it is written at run time".into());
            };
            if !matches!(value, Operand::Const(_) | Operand::Symbol(..)) {
                return Err("it holds values that aren't constant".into());
            }
            if *written.entry(k).or_insert(value) != value {
                return Err("an element changes".into());
            }
        }
        let Some((_, first)) = written.first() else {
            return Err("nothing is stored in it".into());
        };
        let none = || format!("a character can't stand for each {}", g.element);
        // An element without a store is never read: optimization removed it.
        let some = self.character(*first, g.element).ok_or_else(none)?;
        let mut values = vec![some; size as usize];
        for (k, x) in &written {
            values[*k] = self.character(*x, g.element).ok_or_else(none)?;
        }
        let mut text = characters(&values).ok_or("its numbers don't fit characters")?;
        let category = CONTENT.iter().find(|(_, ty)| *ty == g.element);
        text.category = category.map(|(name, _)| (*name).into());
        Ok(text)
    }

    /// The number that stands for constant `x` in a string of `element`s.
    fn character(&self, x: Operand, element: Scalar) -> Option<f64> {
        match (x, element) {
            (Operand::Symbol(name, ty), _) => {
                let (category, _) = CONTENT.iter().find(|(_, t)| *t == element && *t == ty)?;
                let names = self.table.categories.get(&Name::new(*category))?;
                names.iter().position(|n| *n == name).map(|k| k as f64)
            }
            (Operand::Const(Const::Variant { variant, .. }), Scalar::Enum(name)) => {
                let k = self.enums[&name].iter().position(|v| *v == variant);
                Some(k.expect("a variant of the enum") as f64)
            }
            (Operand::Const(Const::Number(n)), Scalar::Number) => Some(n.to_f64()),
            (Operand::Const(Const::Bool(b)), Scalar::Bool) => Some(b.into()),
            _ => None,
        }
    }

    /// Whether `g`, which nothing else holds, takes a hybrid table by default
    /// (§5.7): only without `--tables` (which decides by itself), for build 160,
    /// and only a non-`bool` array of `FALLBACK_MIN` to `TABLE_MAX` elements.
    fn falls_back(&self, g: &Group) -> bool {
        self.options.tables.is_none()
            && self.options.memory_keeps_object
            && g.element != Scalar::Bool
            && (FALLBACK_MIN..=TABLE_MAX).contains(&g.size())
    }

    /// Why `g` can't be packed, if it can't.
    fn why_not_packed(&self, g: &Group) -> Option<String> {
        if g.element != Scalar::Bool {
            return Some(format!("only bool arrays are packed, not {}", g.element));
        }
        if g.is_copied() {
            return Some("it is copied whole".into());
        }
        let is_saved = g.arrays.iter().any(|a| self.saved.contains(a));
        is_saved.then(|| "a recursive function saves it".into())
    }

    /// Whether memory holding numbers only would take `g` too.
    pub fn is_plain(&self, g: &Group) -> bool {
        match g.element {
            Scalar::Bool | Scalar::Enum(_) => true,
            Scalar::Number => self.is_never_null(g),
            _ => false,
        }
    }

    /// Whether no element of `g` can hold `null`, wherever it is copied from.
    fn is_never_null(&self, g: &Group) -> bool {
        let mut seen = FxHashSet::default();
        let mut work = vec![g];
        while let Some(g) = work.pop() {
            if !g.stores_no_null {
                return false;
            }
            for a in &g.copied_from {
                let k = self.group_of[a];
                if seen.insert(k) {
                    work.push(&self.groups[k]);
                }
            }
        }
        true
    }

    /// The memory blocks given, with what each holds: their names were checked.
    pub fn blocks(&self) -> impl Iterator<Item = (Name, u64)> + '_ {
        let names = self.options.memory.iter();
        names.map(|m| (*m, block_capacity(*m).expect("a checked name")))
    }

    pub fn largest_block(&self) -> u64 {
        self.blocks().map(|(_, c)| c).max().unwrap_or(0)
    }

    /// The most elements one array can span: the blocks of the largest size
    /// given, less its table's entries.
    fn span_capacity(&self) -> u64 {
        let largest = self.largest_block();
        let count = self.blocks().filter(|(_, c)| *c == largest).count() as u64;
        (count * largest).saturating_sub(count)
    }
}

fn no_storage(g: &Group, why: &Reasons, unpackable: Option<String>) -> StorageError {
    let packed = unpackable.unwrap_or_else(|| "its words fit no storage either".into());
    let reasons: Vec<String> = (Strategy::ALL.iter())
        .map(|s| format!("{s}: {}", why.0[s]))
        .chain([format!("packed: {packed}")])
        .collect();
    StorageError(format!(
        "no storage fits array '{}' ({})",
        g.hint,
        reasons.join("; ")
    ))
}
