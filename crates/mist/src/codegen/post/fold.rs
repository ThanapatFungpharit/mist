//! Rewrites that compute with constants (CODEGEN.md G10).

use rustc_hash::{FxHashMap, FxHashSet};

use super::view::View;
use crate::codegen::line::{
    Code, Comparison, Item, Kind, Label, Line, Test, Weights, is_constant, is_generated, is_number,
};
use crate::content::{Content, has_constant};
use crate::intern::Name;
use crate::mlog::text::EXACT_INTEGER;
use crate::mlog::{OpKind, Value, evaluate};
use crate::numbers::is_integer;

fn number(token: &str) -> f64 {
    token.parse().expect("a number")
}

/// Whether an operator is computed on constant operands. Only an integer result
/// of at most 2^53 is kept, so `div 8 2` folds while `div 7 2`, whose fraction's
/// literal the game might read back differently, and a division by zero, which
/// gives `null`, stay (OPTIMIZE.md §2).
fn is_foldable(kind: OpKind) -> bool {
    use OpKind::*;
    kind.cmp().is_some()
        || matches!(
            kind,
            Add | Sub
                | Mul
                | Div
                | IDiv
                | Mod
                | Pow
                | Max
                | Min
                | Abs
                | Floor
                | Ceil
                | And
                | EMod
                | Round
                | Sign
        )
        || matches!(kind, BitOr | BitAnd | BitXor | Shl | Shr)
}

/// What `op kind _ args` gives, if it is folded.
fn folded(kind: &str, args: &[Name]) -> Option<Name> {
    let kind = OpKind::parse(kind).filter(|k| is_foldable(*k))?;
    if args.is_empty() || !args.iter().all(|a| is_number(a) && !a.contains('e')) {
        return None;
    }
    let args: Vec<Value> = args.iter().map(|a| Value::Number(number(a))).collect();
    let result = match evaluate(kind, &args) {
        Value::Null | Value::Object(_) => return None,
        result => result.number(),
    };
    (is_integer(result) && result.abs() <= EXACT_INTEGER)
        .then(|| Name::new((result as i64).to_string()))
}

/// `op add x 2 3` becomes `set x 5` when the result is an integer of at most
/// 2^53, which reads back exactly; `select x c a b y y` becomes `set x y`.
pub fn fold_operations(view: &mut View) -> bool {
    let mut changed = false;
    for n in 0..view.len() {
        let line = view.line(n);
        let value = match (line.kind, line.tokens()) {
            // The same value both ways (G17), once copies are read through.
            (Kind::Select, [_, _, _, _, _, x, y]) if x == y => Some(*x),
            (Kind::Op, [_, kind, _, args @ ..]) => folded(kind, args),
            _ => None,
        };
        if let (Some(value), Some(dest)) = (value, line.dest) {
            view.replace(n, Line::plain(vec!["set".into(), dest, value]));
            changed = true;
        }
    }
    changed
}

/// Whether the jump `test` is taken, where the jumps of `failed` were not and
/// nothing they compare changed since.
fn settled(test: Test, failed: &[Test]) -> Option<bool> {
    failed.iter().find_map(|t| {
        if (t.x, t.y) != (test.x, test.y) {
            None
        } else if t.cmp == test.cmp {
            Some(false)
        } else {
            match (t.cmp, test.cmp) {
                (Comparison::Cmp(a), Comparison::Cmp(b)) if a == b.negate() => Some(true),
                _ => None,
            }
        }
    })
}

/// Folds a conditional jump on two number constants, or on what a jump before it
/// in the same straight run compared already. The lines after one that is
/// never taken now run as often as it did, where nothing jumps to them: not as
/// seldom as a loop is left, once copies of its laps settle its test
/// (CODEGEN.md G11).
pub fn fold_jumps(view: &mut View, weights: &Weights) -> bool {
    let mut changed = false;
    let mut failed: Vec<Test> = Vec::new();
    for n in 0..view.len() {
        if view.is_leader(n) {
            failed.clear();
        }
        let line = view.line(n);
        let Code::Jump {
            label,
            test: Some(test),
        } = line.code
        else {
            if !failed.is_empty() {
                let is_written = |x| line.written().any(|w| w == x);
                failed.retain(|t| !is_written(t.x) && !is_written(t.y));
            }
            if line.ends {
                failed.clear();
            }
            continue;
        };
        let constant = match test.cmp {
            Comparison::Cmp(cmp) if is_number(&test.x) && is_number(&test.y) => {
                let [x, y] = [test.x, test.y].map(|t| Value::Number(number(&t)));
                Some(cmp.holds(x, y))
            }
            _ => None,
        };
        let is_taken = constant.or_else(|| settled(test, &failed));
        if is_taken.is_none()
            && [test.x, test.y]
                .iter()
                .all(|x| is_constant(x) || is_generated(x))
        {
            failed.push(test);
        }
        if let Some(is_taken) = is_taken {
            if is_taken {
                view.replace(n, Line::jump(label, None));
            } else {
                view.remove(n);
                if n + 1 < view.len() && !view.is_leader(n + 1) {
                    for k in view.pos[n] + 1..view.pos[n + 1] {
                        let is_weight = |l: &Label| weights.get(*l).is_some();
                        if matches!(&view.items[k], Item::Label(l) if is_weight(l)) {
                            view.edit_item(k, Item::Label(Label::GONE));
                        }
                    }
                }
            }
            changed = true;
        }
    }
    changed
}

/// What constant content folds with: the content table storage selection used
/// (STORAGE.md M5, §8.1), and the keyed names the program declares.
pub struct ContentNames<'a> {
    categories: &'a Content,
    /// Each content constant's name, by its token (`@graphite-press`).
    by_token: FxHashMap<Name, Name>,
    /// The string literals of the keyed elements' variable names. A table's
    /// elements, whose names start with `_`, keep their `read` and `write`
    /// (STORAGE.md §5.7).
    keyed: FxHashMap<Name, Name>,
}

impl<'a> ContentNames<'a> {
    pub fn new(categories: &'a Content, declared: &FxHashSet<Name>) -> ContentNames<'a> {
        let names = || categories.values().flatten();
        let declared = names().filter(|name| declared.contains(name));
        ContentNames {
            categories,
            by_token: names().map(|n| (Name::new(format!("@{n}")), *n)).collect(),
            keyed: declared
                .map(|n| (Name::new(format!("\"{n}\"")), *n))
                .collect(),
        }
    }
}

/// Folds content at constant indices, as tail duplication leaves it when it
/// copies a loop's first passes:
///
/// - `lookup block x 0` becomes `set x @graphite-press`: the content at that
///   index of the table storage selection used;
/// - `sensor y @graphite-press @name` becomes `set y "graphite-press"`, also
///   when the content is read from a generated variable set to it earlier in the
///   straight run;
/// - `read x @this "graphite-press"` becomes `set x graphite-press`, and
///   `write v @this "graphite-press"` becomes `set graphite-press v`, for a
///   keyed element's name: the variable its key names (STORAGE.md §5.3,
///   "Constant keys").
pub fn fold_content(view: &mut View, content: &ContentNames<'_>) -> bool {
    let mut changed = false;
    // The content name each generated variable holds, in this run.
    let mut held: FxHashMap<Name, Name> = FxHashMap::default();
    for n in 0..view.len() {
        if view.is_leader(n) {
            held.clear();
        }
        let line = view.line(n);
        let new = match (line.kind, line.tokens()) {
            (Kind::Lookup, [_, category, dest, index])
                if index.bytes().all(|c| c.is_ascii_digit()) =>
            {
                let names = content.categories.get(category);
                let index: Option<usize> = index.parse().ok();
                (names.zip(index))
                    .and_then(|(names, index)| names.get(index))
                    .filter(|name| has_constant(name))
                    .map(|name| (*dest, Name::new(format!("@{name}"))))
            }
            (Kind::Sensor, [_, dest, from, property]) if *property == "@name" => {
                let name = held.get(from).or_else(|| content.by_token.get(from));
                name.map(|name| (*dest, Name::new(format!("\"{name}\""))))
            }
            (Kind::Read, [_, dest, target, key]) if *target == "@this" => {
                content.keyed.get(key).map(|name| (*dest, *name))
            }
            (Kind::Write, [_, value, target, key]) if *target == "@this" => {
                content.keyed.get(key).map(|name| (*name, *value))
            }
            _ => None,
        };
        if let Some((dest, value)) = new {
            view.replace(n, Line::plain(vec!["set".into(), dest, value]));
            changed = true;
        }
        let line = view.line(n);
        for w in line.written() {
            held.remove(&w);
        }
        if let Some((dest, value)) = line.assignment()
            && is_generated(&dest)
            && let Some(name) = content.by_token.get(&value)
        {
            held.insert(dest, *name);
        }
        if line.ends {
            held.clear();
        }
    }
    changed
}

/// `token` as an integer literal in `[-2^53, 2^53)`, if it is one.
///
/// Bitwise operators work on longs (`LogicOp`): from operands in that range, a
/// 54-bit two's complement one, they give a result in it too, which converts
/// back to a double exactly.
fn bit_constant(token: &str) -> Option<i64> {
    const BITS: i64 = 1 << 53;
    let value = token.parse().ok()?;
    (-BITS..BITS).contains(&value).then_some(value)
}

/// `line` as `op <or|and|xor> dest x c`, either way round: its operator, `x` and
/// the constant `c`.
fn bit_step(line: &Line) -> Option<(OpKind, Name, i64)> {
    let [_, kind, _, x, y] = line.tokens() else {
        return None;
    };
    let kind = OpKind::parse(kind).filter(|k| {
        line.kind == Kind::Op && matches!(k, OpKind::BitOr | OpKind::BitAnd | OpKind::BitXor)
    })?;
    let step = |x: &Name, c: &Name| Some((kind, *x, bit_constant(c)?));
    step(x, y).or_else(|| step(y, x))
}

/// `op or A W c1` then, on the very next line, `op or B A c2`, where `W` holds a
/// packed word, becomes `op or B W (c1 | c2)` (and the same for `and` and `xor`)
/// when `A` is `B` or dead after. A word is an integer in `[0, 2^53)` (or
/// `null`, which reads as 0), so every step stays in the range where one
/// rounding equals two (OPTIMIZE.md O14).
pub fn chain_bits(view: &mut View, words: &FxHashSet<Name>) -> bool {
    if words.is_empty() {
        return false;
    }
    let mut changed = false;
    let mut n = 0;
    while n + 1 < view.len() {
        let (first, second) = (view.line(n), view.line(n + 1));
        n += 1;
        if view.is_leader(n) {
            continue;
        }
        let Some((kind, word, c1)) = bit_step(first).filter(|(_, x, _)| words.contains(x)) else {
            continue;
        };
        let (Some(middle), Some(dest)) = (first.dest, second.dest) else {
            continue;
        };
        let Some((_, _, c2)) = bit_step(second).filter(|(k, x, _)| *k == kind && *x == middle)
        else {
            continue;
        };
        if middle != dest && (!is_generated(&middle) || view.is_live_after(n, middle)) {
            continue;
        }
        let merged = match kind {
            OpKind::BitOr => c1 | c2,
            OpKind::BitAnd => c1 & c2,
            _ => c1 ^ c2,
        };
        let merged = Name::new(merged.to_string());
        let tokens = vec!["op".into(), kind.text().into(), dest, word, merged];
        view.edit(n, Line::plain(tokens));
        view.remove(n - 1);
        n += 1;
        changed = true;
    }
    changed
}
