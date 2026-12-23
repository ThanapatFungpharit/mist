//! Access to array elements and whole arrays (CODEGEN.md §3.2, §3.3).

use super::{Emitter, TABLE_ENTRY, TABLE_INDEX, TABLE_NAME, TABLE_RETURN, integer};
use crate::codegen::line::Line;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::Cmp;
use crate::mlog::text::{coded, quoted};

/// Where a value lives: a variable, or an address of a memory block or `@this`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Variable(Name),
    Cell { target: Name, address: Name },
}

/// The storage a run of stores fills: a memory block, a content category, or a
/// table.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Run {
    Memory(Name),
    Keyed(Name),
    Table(Table),
}

/// `@this`, whose addresses are the names of variables.
fn this() -> Name {
    "@this".into()
}

fn key(name: Name) -> Place {
    Place::Cell {
        target: this(),
        address: Name::new(quoted(&name)),
    }
}

fn truncated(x: Operand) -> i128 {
    match x {
        Operand::Const(Const::Number(n)) => n.trunc(),
        _ => unreachable!("a constant index"),
    }
}

impl Emitter<'_> {
    /// Where an element reference points.
    fn place(&mut self, element: ValueId) -> Place {
        match self.function.elements[&element] {
            Instr::Slot { array, index, .. } => {
                let Some(Layout::Scalar(id)) = self.facts.program.arrays[*array].layout else {
                    unreachable!("a slot of a scalarized array")
                };
                Place::Variable(element_name(id, *index))
            }
            Instr::Address { block, offset, .. } => Place::Cell {
                target: match block {
                    MemoryBlock::Named(name) => self.block(*name),
                    MemoryBlock::Held(v) => self.operand((*v).into()),
                },
                address: self.operand(*offset),
            },
            // The variable the key names (STORAGE.md §5.3). Not a table
            // element's (§5.7): the line rewrites take a name with `_` as
            // reached only by name, and a table call reaches it too.
            Instr::Key {
                name: Operand::Const(Const::Str(name)),
                ..
            } if !name.starts_with('_') => Place::Variable(*name),
            Instr::Key { name, .. } => Place::Cell {
                target: this(),
                address: self.operand(*name),
            },
            _ => unreachable!("an element"),
        }
    }

    pub fn load(&mut self, dest: Name, element: ValueId) {
        match self.place(element) {
            Place::Variable(name) => self.set(dest, name),
            Place::Cell { target, address } => self.read(dest, target, address),
        }
    }

    pub fn store(&mut self, element: ValueId, value: Name) {
        match self.place(element) {
            Place::Variable(name) => self.set(name, value),
            Place::Cell { target, address } => self.write(value, target, address),
        }
    }

    // Runs of equal stores as loops (DECISIONS.md V8, "Later").

    /// For an element at a constant place in memory or keyed storage: its
    /// storage and its position there.
    fn run_place(&mut self, element: ValueId) -> Option<(Run, i128)> {
        match self.function.elements.get(&element)? {
            Instr::Address {
                block: MemoryBlock::Named(block),
                offset: Operand::Const(Const::Number(offset)),
                ..
            } => Some((Run::Memory(*block), offset.trunc())),
            Instr::Key {
                name: Operand::Const(Const::Str(name)),
                array: Some(array),
                ..
            } => {
                let run = match self.facts.program.arrays[*array].layout.as_ref()? {
                    Layout::Keyed { category, .. } => Run::Keyed(*category),
                    Layout::Table(table) => Run::Table(*table),
                    _ => return None,
                };
                let content = &self.facts.storage.content;
                let names = self.positions.entry(run).or_insert_with(|| match run {
                    Run::Table(table) => (0..table.size)
                        .filter_map(|k| Some((table.element(k as i64, content)?, k)))
                        .collect(),
                    Run::Keyed(category) => content[&category].iter().copied().zip(0..).collect(),
                    Run::Memory(_) => unreachable!("not keyed"),
                });
                names.get(name).map(|k| (run, i128::from(*k)))
            }
            _ => None,
        }
    }

    /// Emits the run of stores of one value into consecutive elements that starts
    /// at `instrs[start]` as a loop, if that is shorter. Returns where the run
    /// ends, or `None` to emit the store as it is.
    pub fn fill(&mut self, instrs: &[Instr], start: usize) -> Option<usize> {
        let Instr::Store { elem, value } = &instrs[start] else {
            return None;
        };
        let (run, position) = self.run_place(*elem)?;
        let value = self.operand(*value);
        let (mut last, mut count, mut end) = (position, 1, start + 1);
        for (n, i) in instrs.iter().enumerate().skip(start + 1) {
            match i {
                // These emit nothing.
                Instr::Slot { .. } | Instr::Address { .. } | Instr::Key { .. } => {}
                Instr::Store { elem, value: other }
                    if self.operand(*other) == value
                        && self.run_place(*elem) == Some((run, last + 1)) =>
                {
                    last += 1;
                    count += 1;
                    end = n + 1;
                }
                _ => break,
            }
        }
        let loop_lines = match run {
            Run::Memory(_) => 4,
            Run::Keyed(_) => 6,
            Run::Table(_) => 10,
        };
        if count <= loop_lines {
            return None;
        }
        self.fills += 1;
        let t = self.temporary();
        self.set(t, integer(position));
        let weight = self.function.runs[self.current.index()];
        let top = self.weights.weighed(weight * f64::from(count));
        self.place_label(top);
        match run {
            Run::Memory(block) => {
                let block = self.block(block);
                self.write(value, block, t);
            }
            Run::Table(table) => {
                let k = self.temporary();
                self.table_name(k, t, &table);
                self.write(value, this(), k);
            }
            Run::Keyed(category) => {
                let k = self.temporary();
                self.content_name(category, k, t);
                self.write(value, this(), k);
            }
        }
        self.op("add", t, t, integer(1));
        self.jump_if(top, Cmp::LessThanEq, t, integer(last));
        let after = self.weights.weighed(weight);
        self.place_label(after);
        Some(end)
    }

    // Whole-array copies.

    /// The places of the sub-array `a[indices…]`, in order: each a variable, or a
    /// target and an address computed into a temporary.
    fn elements(&mut self, a: ArrayId, indices: &[Operand]) -> Vec<Place> {
        let array = &self.facts.program.arrays[a];
        let layout = array.layout.as_ref().expect("storage for an array copied");
        let inner: u64 = array.dims[indices.len()..].iter().product();
        if indices.iter().all(|x| x.constant().is_some()) {
            let first = (indices.iter().zip(&array.dims)).fold(0, |first, (x, size)| {
                first * i128::from(*size) + truncated(*x)
            });
            let first = u64::try_from(first).expect("an index in bounds") * inner;
            return (first..first + inner)
                .map(|k| self.static_place(layout, k))
                .collect();
        }
        // A run-time leading index: linearize once (STORAGE.md M3).
        let linear = self.temporary();
        self.set(linear, integer(0));
        for (x, size) in indices.iter().zip(&array.dims) {
            self.op("mul", linear, linear, integer(size));
            let t = self.temporary();
            let x = self.operand(*x);
            self.op("or", t, x, integer(0));
            self.op("add", linear, linear, t);
        }
        if inner != 1 {
            self.op("mul", linear, linear, integer(inner));
        }
        (0..inner)
            .map(|k| self.dynamic_place(layout, linear, k))
            .collect()
    }

    /// `dest` = the block holding part `part` of a spanned array: its entry in
    /// the array's table.
    pub fn bank(&mut self, dest: Name, part: Name, layout: &Spanned) {
        let mut address = part;
        if layout.table_base != 0 {
            address = self.temporary();
            self.op("add", address, part, integer(layout.table_base));
        }
        let table = self.block(layout.table);
        self.read(dest, table, address);
    }

    /// `dest` = the name of content `index` of a category.
    pub fn content_name(&mut self, category: Name, dest: Name, index: Name) {
        self.lookup(category, dest, index);
        self.sensor(dest, dest, "@name".into());
    }

    /// `dest` = the name of element `index` of a table array: from `lookup` and
    /// `sensor` for a hybrid's keyed elements, else from a call into the array's
    /// `@counter` table (STORAGE.md §5.7).
    pub fn table_name(&mut self, dest: Name, index: Name, table: &Table) {
        let category = || table.keyed.expect("a hybrid's category");
        if table.prefix >= table.size {
            // Every element keyed: the bounds check leaves no table side.
            self.content_name(category(), dest, index);
            return;
        }
        let done = (table.prefix > 0).then(|| {
            let (done, in_table) = (self.weights.label(), self.weights.label());
            self.jump_if(in_table, Cmp::GreaterThanEq, index, integer(table.prefix));
            self.content_name(category(), dest, index);
            self.emit(Line::jump(done, None));
            self.place_label(in_table);
            done
        });
        let start = *(self.tables.entry(*table)).or_insert_with(|| self.weights.label());
        let back = self.weights.label();
        self.set(TABLE_INDEX.into(), index);
        // `and` with -2 truncates the index and finds its pair's entry.
        self.op("and", TABLE_ENTRY.into(), index, integer(-2));
        self.emit(Line::set_label(TABLE_RETURN.into(), back));
        let offset = -(table.prefix as i64);
        self.emit(Line::table_jump(TABLE_ENTRY.into(), start, offset));
        self.place_label(back);
        self.set(dest, TABLE_NAME.into());
        if let Some(done) = done {
            self.place_label(done);
        }
    }

    /// Each table used: an entry of two lines per two elements, which selects the
    /// name of one, then returns.
    pub fn tables_code(&mut self) {
        for (table, start) in std::mem::take(&mut self.tables) {
            self.place_label(start);
            let name = |k| Name::new(quoted(&element_name(table.id, k)));
            for k in (table.prefix..table.size).step_by(2) {
                if k + 1 < table.size {
                    self.line([
                        "select".into(),
                        TABLE_NAME.into(),
                        Cmp::LessThan.text().into(),
                        TABLE_INDEX.into(),
                        integer(k + 1),
                        name(k),
                        name(k + 1),
                    ]);
                } else {
                    self.set(TABLE_NAME.into(), name(k));
                }
                self.set("@counter".into(), TABLE_RETURN.into());
            }
        }
    }

    pub fn static_place(&mut self, layout: &Layout, k: u64) -> Place {
        match layout {
            Layout::Scalar(id) => Place::Variable(element_name(*id, k)),
            Layout::Memory { block, base } => Place::Cell {
                target: self.block(*block),
                address: integer(base + k),
            },
            Layout::Spanned(s) => Place::Cell {
                target: self.block(s.blocks[(k / s.capacity) as usize]),
                address: integer(k % s.capacity),
            },
            Layout::Keyed { category, base } => {
                key(self.facts.storage.content[category][(base + k) as usize])
            }
            Layout::Table(table) => {
                let name = table.element(k as i64, &self.facts.storage.content);
                key(name.expect("an element of the array"))
            }
            Layout::Packed { .. } | Layout::Text(_) => unreachable!("never copied whole"),
        }
    }

    fn dynamic_place(&mut self, layout: &Layout, linear: Name, k: u64) -> Place {
        let t = self.temporary();
        match layout {
            Layout::Spanned(s) => {
                self.op("add", t, linear, integer(k));
                let held = self.temporary();
                self.op("shr", held, t, integer(s.capacity.ilog2()));
                self.bank(held, held, s);
                self.op("and", t, t, integer(s.capacity - 1));
                Place::Cell {
                    target: held,
                    address: t,
                }
            }
            Layout::Memory { block, base } => {
                self.op("add", t, linear, integer(base + k));
                Place::Cell {
                    target: self.block(*block),
                    address: t,
                }
            }
            Layout::Keyed { category, base } => {
                self.op("add", t, linear, integer(base + k));
                self.content_name(*category, t, t);
                Place::Cell {
                    target: this(),
                    address: t,
                }
            }
            Layout::Table(table) => {
                self.op("add", t, linear, integer(k));
                self.table_name(t, t, table);
                Place::Cell {
                    target: this(),
                    address: t,
                }
            }
            Layout::Scalar(_) | Layout::Packed { .. } | Layout::Text(_) => {
                unreachable!("no run-time index into {layout:?}")
            }
        }
    }

    /// The variable that holds what is at `place`, reading it into `into` or a
    /// temporary if need be.
    pub fn read_place(&mut self, place: Place, into: Option<Name>) -> Name {
        match place {
            Place::Variable(name) => name,
            Place::Cell { target, address } => {
                let dest = into.unwrap_or_else(|| self.temporary());
                self.read(dest, target, address);
                dest
            }
        }
    }

    pub fn write_place(&mut self, place: Place, value: Name) {
        match place {
            Place::Variable(name) if name == value => {}
            Place::Variable(name) => self.set(name, value),
            Place::Cell { target, address } => self.write(value, target, address),
        }
    }

    pub fn copy_array(
        &mut self,
        (dest, dest_indices): (ArrayId, &[Operand]),
        (src, src_indices): (ArrayId, &[Operand]),
    ) {
        // The checker allows no copy from an array into itself (a sub-array
        // can't be moved out of one), so source and destination don't overlap.
        assert!(src != dest, "copy_array within one array");
        let from = self.elements(src, src_indices);
        let to = self.elements(dest, dest_indices);
        for (s, d) in from.into_iter().zip(to) {
            match d {
                Place::Variable(name) if matches!(s, Place::Cell { .. }) => {
                    self.read_place(s, Some(name));
                }
                _ => {
                    let value = self.read_place(s, None);
                    self.write_place(d, value);
                }
            }
        }
    }

    // Bounds checks and constant strings (STORAGE.md §5.8).

    pub fn text_read(&mut self, dest: Name, codes: &[u16], index: Operand) {
        if let Operand::Const(Const::Number(index)) = index {
            let code = usize::try_from(index.trunc()).ok();
            let code = code.and_then(|k| codes.get(k));
            self.set(dest, code.map_or("null".into(), integer));
            return;
        }
        let held = self.facts.texts.get(codes).copied();
        let text = held.unwrap_or_else(|| Name::new(coded(codes.iter().copied())));
        let index = self.operand(index);
        self.read(dest, text, index);
    }

    /// Emits the bounds check at `b[n]` and the read of a constant string it
    /// guards, right after it, as the read and one jump: past either end of the
    /// string the read gives `null`, and every character is a number. `read`
    /// truncates its index as the check's two jumps allow for (-1 < i < size).
    /// Only where the check needs both jumps. Returns whether it was emitted.
    pub fn check_read(&mut self, b: BlockId, n: usize) -> bool {
        let f = self.function.f;
        let instrs = &f[b].instrs;
        let (
            Instr::Check {
                index: checked,
                size,
                low: true,
                high: true,
            },
            Some(Instr::TextRead { dest, codes, index }),
        ) = (&instrs[n], instrs.get(n + 1))
        else {
            return false;
        };
        let (Some(x), Some(dest)) = (index.value(), self.named(*dest)) else {
            return false;
        };
        if index != checked
            || codes.len() as u64 != *size
            || (f[x].range).is_some_and(|r| r.lo > -1.0 || r.hi < *size as f64)
        {
            return false;
        }
        self.text_read(dest, codes, *index);
        self.stop_if_null(dest);
        self.fused.insert((b, n + 1));
        true
    }

    /// Stops unless `0 <= trunc(index) < size`, testing only the sides asked for
    /// that the index's range doesn't settle.
    pub fn check(&mut self, index: Operand, size: u64, low: bool, high: bool) {
        let range = match index {
            Operand::Const(Const::Number(x)) => Some((x.to_f64(), x.to_f64())),
            Operand::Value(v) => self.function.f[v].range.map(|r| (r.lo, r.hi)),
            _ => None,
        };
        let is_low_settled = range.is_some_and(|(lo, _)| lo > -1.0);
        let is_high_settled = range.is_some_and(|(_, hi)| hi < size as f64);
        let x = self.operand(index);
        if low && !is_low_settled {
            self.stop_if(Cmp::LessThanEq, x, integer(-1));
        }
        if high && !is_high_settled {
            self.stop_if(Cmp::GreaterThanEq, x, integer(size));
        }
    }
}
