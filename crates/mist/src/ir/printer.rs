//! A stable text form of the IR, for tests and debugging (IR.md §8).
//!
//! Values and arrays are numbered in order of definition within each
//! function, so the output doesn't depend on their ids.

use std::collections::hash_map::Entry;
use std::fmt::Write;

use rustc_hash::FxHashMap;

use super::nodes::*;
use crate::mlog::value::number_text;
use crate::numbers::Number;

pub fn program(p: &Program) -> String {
    let parts: Vec<String> = p.each_function().map(|f| function(f, &p.arrays)).collect();
    parts.join("\n\n") + "\n"
}

pub fn function(f: &Function, arrays: &Arrays) -> String {
    let mut p = Printer {
        f,
        arrays,
        values: FxHashMap::default(),
        array_names: FxHashMap::default(),
        blocks: f.order.iter().enumerate().map(|(i, b)| (*b, i)).collect(),
    };
    let params = p.decls(&f.params);
    let results: Vec<String> = f.results.iter().map(Shape::to_string).collect();
    let mut out = format!("func {}({params}) -> ({})", f.name, results.join(", "));
    if f.world_effects {
        out.push_str(" effects");
    }
    if let Some(strategy) = f.strategy {
        let _ = write!(out, " [{strategy}]");
    }
    out.push_str(" {\n");
    for (b, block) in f.each_block() {
        let _ = write!(out, "b{}", p.blocks[&b]);
        if !block.params.is_empty() {
            let params: Vec<String> = block.params.iter().map(|v| p.decl(*v)).collect();
            let _ = write!(out, "({})", params.join(", "));
        }
        out.push_str(":\n");
        for i in &block.instrs {
            let _ = writeln!(out, "  {}", p.instr(i));
        }
        let _ = writeln!(out, "  {}", p.terminator(&block.terminator));
    }
    out.push('}');
    out
}

struct Printer<'a> {
    f: &'a Function,
    arrays: &'a Arrays,
    values: FxHashMap<ValueId, String>,
    array_names: FxHashMap<ArrayId, String>,
    blocks: FxHashMap<BlockId, usize>,
}

impl Printer<'_> {
    fn value(&mut self, v: ValueId) -> String {
        let n = self.values.len();
        match self.values.entry(v) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(new) => {
                let hint = self.f[v].hint;
                new.insert(if hint.is_empty() {
                    format!("v{n}")
                } else {
                    format!("{hint}.{n}")
                })
                .clone()
            }
        }
    }

    fn array(&mut self, a: ArrayId) -> String {
        let n = self.array_names.len();
        match self.array_names.entry(a) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(new) => {
                let hint = self.arrays[a].hint;
                new.insert(if hint.is_empty() {
                    format!("a{n}")
                } else {
                    format!("{hint}.a{n}")
                })
                .clone()
            }
        }
    }

    fn operand(&mut self, x: Operand) -> String {
        match x {
            Operand::Value(v) => self.value(v),
            Operand::Undef(_) => "undef".to_owned(),
            Operand::Symbol(name, _) => format!("@{name}"),
            Operand::Const(Const::Bool(b)) => b.to_string(),
            Operand::Const(Const::Str(text)) => quoted(&text),
            Operand::Const(Const::Number(Number::Int(n))) => n.to_string(),
            Operand::Const(Const::Number(Number::Float(x))) => number_text(x),
            Operand::Const(Const::Variant {
                enumeration,
                variant,
                ..
            }) => format!("{enumeration}::{variant}"),
        }
    }

    fn operands(&mut self, xs: &[Operand]) -> String {
        let all: Vec<String> = xs.iter().map(|x| self.operand(*x)).collect();
        all.join(", ")
    }

    fn args(&mut self, args: &[Arg]) -> String {
        let all: Vec<String> = args
            .iter()
            .map(|a| match a {
                Arg::Scalar(x) => self.operand(*x),
                Arg::Array(a) => self.array(*a),
            })
            .collect();
        all.join(", ")
    }

    fn decl(&mut self, v: ValueId) -> String {
        let mut text = format!("{}: {}", self.value(v), self.f[v].ty);
        if let Some(range) = self.f[v].range {
            let _ = write!(text, " {range}");
        }
        text
    }

    fn decls(&mut self, dests: &[Dest]) -> String {
        let all: Vec<String> = dests
            .iter()
            .map(|d| match d {
                Dest::Value(v) => self.decl(*v),
                Dest::Array(a) => format!("{}: {}", self.array(*a), self.arrays[*a].shape()),
            })
            .collect();
        all.join(", ")
    }

    fn indexed(&mut self, a: ArrayId, indices: &[Operand]) -> String {
        format!("{}[{}]", self.array(a), self.operands(indices))
    }

    fn saved(&mut self, saved: &Saved) -> String {
        // In parentheses: what stays where it is.
        let is_moved = |k: usize| saved.moves.contains(&k);
        let shown = |text: String, k| {
            if is_moved(k) {
                text
            } else {
                format!("({text})")
            }
        };
        let values = saved.values.iter().enumerate();
        let mut items: Vec<String> = values.map(|(k, v)| shown(self.value(*v), k + 1)).collect();
        items.extend(saved.arrays.iter().map(|a| self.array(*a) + "[..]"));
        items.push(shown("@ret".to_owned(), 0));
        items.join(", ")
    }

    fn instr(&mut self, i: &Instr) -> String {
        match i {
            Instr::Copy { dest, src } => {
                format!("{} = copy {}", self.decl(*dest), self.operand(*src))
            }
            Instr::Op { dest, kind, args } => {
                format!("{} = {kind} {}", self.decl(*dest), self.operands(args))
            }
            Instr::Elem {
                dest,
                array,
                indices,
                checked,
                is_unsafe,
            } => {
                let mark = match (is_unsafe, checked) {
                    (true, _) => " unsafe",
                    (false, true) => "",
                    (false, false) => " unchecked",
                };
                let dest = self.value(*dest);
                format!("{dest} = elem {}{mark}", self.indexed(*array, indices))
            }
            Instr::Load { dest, elem } => {
                format!("{} = load {}", self.decl(*dest), self.value(*elem))
            }
            Instr::Store { elem, value } => {
                format!("store {}, {}", self.value(*elem), self.operand(*value))
            }
            Instr::Check {
                index,
                size,
                low,
                high,
            } => {
                let side = match (low, high) {
                    (true, true) => "",
                    (true, false) => " low",
                    (false, _) => " high",
                };
                format!("check {}, {size}{side}", self.operand(*index))
            }
            Instr::Slot { dest, array, index } => {
                format!(
                    "{} = slot {}, {index}",
                    self.value(*dest),
                    self.array(*array)
                )
            }
            Instr::Address {
                dest,
                block,
                offset,
                ..
            } => {
                let dest = self.value(*dest);
                let block = match block {
                    MemoryBlock::Named(name) => name.to_string(),
                    MemoryBlock::Held(v) => self.value(*v),
                };
                format!("{dest} = address {block}, {}", self.operand(*offset))
            }
            Instr::Bank { dest, part, layout } => {
                let dest = self.value(*dest);
                let blocks: Vec<&str> = layout.blocks.iter().map(|b| b.as_str()).collect();
                format!(
                    "{dest} = bank {} of {}",
                    self.operand(*part),
                    blocks.join(", ")
                )
            }
            Instr::TableName {
                dest,
                index,
                layout,
            } => {
                let dest = self.value(*dest);
                format!(
                    "{dest} = table_name {} of _a{}",
                    self.operand(*index),
                    layout.id
                )
            }
            Instr::TextRead { dest, codes, index } => {
                let codes: Vec<String> = codes.iter().map(u16::to_string).collect();
                let dest = self.decl(*dest);
                format!(
                    "{dest} = text_read [{}], {}",
                    codes.join(", "),
                    self.operand(*index)
                )
            }
            Instr::Key { dest, name, .. } => {
                format!("{} = key {}", self.value(*dest), self.operand(*name))
            }
            Instr::CopyArray {
                dest,
                dest_indices,
                src,
                src_indices,
                ..
            } => {
                let dest = self.indexed(*dest, dest_indices);
                format!("copy_array {dest}, {}", self.indexed(*src, src_indices))
            }
            Instr::Save { saved, checked } => {
                let unchecked = if *checked { "" } else { " unchecked" };
                format!("save {}{unchecked}", self.saved(saved))
            }
            Instr::Restore(saved) => {
                let mut text = format!("restore {}", self.saved(saved));
                for (p, by) in &saved.undone {
                    text += &format!(", {} back from {by:+}", self.value(*p));
                }
                text
            }
            Instr::Call {
                dests,
                function,
                args,
                tail,
            } => {
                let tail = if *tail { "tail " } else { "" };
                // The arguments are named first, as they come first.
                let call = format!("{tail}call {function}({})", self.args(args));
                if dests.is_empty() {
                    call
                } else {
                    format!("{} = {call}", self.decls(dests))
                }
            }
            Instr::Mindustry {
                dests,
                name,
                args,
                effect,
            } => {
                let text = format!("mindustry {name}({}) {effect}", self.operands(args));
                if dests.is_empty() {
                    text
                } else {
                    let dests: Vec<String> = dests.iter().map(|d| self.decl(*d)).collect();
                    format!("{} = {text}", dests.join(", "))
                }
            }
        }
    }

    fn edge(&mut self, edge: &Edge) -> String {
        let target = self.blocks[&edge.target];
        if edge.args.is_empty() {
            format!("b{target}")
        } else {
            format!("b{target}({})", self.operands(&edge.args))
        }
    }

    fn terminator(&mut self, t: &Terminator) -> String {
        match t {
            Terminator::Jump(edge) => format!("jump {}", self.edge(edge)),
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } => {
                let test = format!("{cmp} {}, {}", self.operand(*left), self.operand(*right));
                let then = self.edge(then);
                format!("branch {test} ? {then} : {}", self.edge(otherwise))
            }
            Terminator::Return(values) => format!("return {}", self.args(values))
                .trim_end()
                .to_owned(),
            Terminator::End => "end".to_owned(),
            Terminator::Unreachable => "unreachable".to_owned(),
        }
    }
}

/// `text` as a JSON string in ASCII.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}
