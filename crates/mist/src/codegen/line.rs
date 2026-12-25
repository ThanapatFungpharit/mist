//! Lines of MLOG whose jumps still go to labels, with what each line reads and
//! writes.

use std::sync::Arc;

use crate::intern::Name;
use crate::mlog::Cmp;

/// A place in the program that jumps go to and that weights are counted from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Label(u32);

impl Label {
    /// What a line taken out leaves in its place. Nothing jumps to it.
    pub const GONE: Label = Label(0);
}

/// The labels made for a program and, for those that say so, how often the
/// lines after each run per run of the program (CODEGEN.md G11).
#[derive(Clone, Debug)]
pub struct Weights(Vec<f64>);

impl Default for Weights {
    fn default() -> Weights {
        Weights(vec![f64::NAN])
    }
}

impl Weights {
    /// A new label, which says nothing of how often its lines run.
    pub fn label(&mut self) -> Label {
        self.weighed(f64::NAN)
    }

    /// A new label, whose lines run `weight` times.
    pub fn weighed(&mut self, weight: f64) -> Label {
        self.0.push(weight);
        Label(self.0.len() as u32 - 1)
    }

    pub fn set(&mut self, label: Label, weight: f64) {
        self.0[label.0 as usize] = weight;
    }

    pub fn get(&self, label: Label) -> Option<f64> {
        Some(self.0[label.0 as usize]).filter(|w| !w.is_nan())
    }
}

/// How a `jump` or a `select` compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Cmp(Cmp),
    Strict,
}

impl Comparison {
    pub fn text(self) -> &'static str {
        match self {
            Comparison::Cmp(cmp) => cmp.text(),
            Comparison::Strict => "strictEqual",
        }
    }
}

/// The condition of a jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Test {
    pub cmp: Comparison,
    pub x: Name,
    pub y: Name,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Code {
    /// A line without a label, as its tokens.
    Plain(Vec<Name>),
    /// `jump <line> <cmp> x y`; without a test, `jump <line> always`.
    Jump { label: Label, test: Option<Test> },
    /// `set dest <line>`: a return address (DOCS §7.3).
    SetLabel { dest: Name, label: Label },
    /// `write <line> target address`: push a return address (CALLS.md C5,
    /// returns on the stack).
    PushLabel {
        label: Label,
        target: Name,
        address: Name,
    },
    /// `read @counter target address`: return to the address on top of the
    /// stack, which only `PushLabel` wrote.
    PopReturn { target: Name, address: Name },
    /// `op add @counter index <line + offset>`: into the `@counter` table at
    /// `label` (STORAGE.md §5.7).
    TableJump {
        index: Name,
        label: Label,
        offset: i64,
    },
    /// `read @counter "<lines>" index`: jump to the line whose number is the
    /// character at `index` of the string (build 160's `ReadI` on a string).
    /// Out of range, the read gives NaN and execution falls through: `falls`
    /// says whether the index may be (CODEGEN.md G4).
    TableRead {
        index: Name,
        labels: Vec<Label>,
        falls: bool,
    },
}

/// What a line is, as far as the passes on lines ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Set,
    Op,
    Read,
    Sensor,
    Lookup,
    GetLink,
    PackColor,
    Select,
    Print,
    PrintChar,
    Format,
    PrintFlush,
    Write,
    Wait,
    Draw,
    End,
    Stop,
    /// Any other instruction without a label.
    Other,
    Jump,
    SetLabel,
    PushLabel,
    PopReturn,
    TableJump,
    TableRead,
}

impl Kind {
    fn of(keyword: &str) -> Kind {
        match keyword {
            "set" => Kind::Set,
            "op" => Kind::Op,
            "read" => Kind::Read,
            "sensor" => Kind::Sensor,
            "lookup" => Kind::Lookup,
            "getlink" => Kind::GetLink,
            "packcolor" => Kind::PackColor,
            "select" => Kind::Select,
            "print" => Kind::Print,
            "printchar" => Kind::PrintChar,
            "format" => Kind::Format,
            "printflush" => Kind::PrintFlush,
            "write" => Kind::Write,
            "wait" => Kind::Wait,
            "draw" => Kind::Draw,
            "end" => Kind::End,
            "stop" => Kind::Stop,
            _ => Kind::Other,
        }
    }

    /// The token that names the variable the instruction writes, for those that
    /// do nothing else.
    pub fn dest(self) -> Option<usize> {
        match self {
            Kind::Set
            | Kind::Read
            | Kind::Sensor
            | Kind::GetLink
            | Kind::PackColor
            | Kind::Select => Some(1),
            Kind::Op | Kind::Lookup => Some(2),
            _ => None,
        }
    }

    /// Whether the instruction does nothing but write its variable, from
    /// others: a `sensor` and a `read` also read the world.
    pub fn is_pure(self) -> bool {
        matches!(
            self,
            Kind::Set | Kind::Op | Kind::Lookup | Kind::PackColor | Kind::Select | Kind::SetLabel
        )
    }
}

/// What a line is for, where that matters after it was emitted. A copy of the
/// line, or what a rewrite makes of it, has no role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    None,
    /// A `draw triangle` that is there only to name keyed elements (G7).
    Declaration,
    /// The jump past the first-run block.
    Guard,
    /// The line that marks the first run as done.
    Done,
}

/// A line of MLOG. Lines are shared between versions of the program and never
/// change: a rewrite makes a new one.
#[derive(Clone, Debug)]
pub struct Line {
    pub code: Code,
    pub kind: Kind,
    pub role: Role,
    /// Keyed names it also declares, in operands it leaves unused, written
    /// after its own (CODEGEN.md G16).
    pub declares: Vec<Name>,
    /// For a `print` or a `format`, the most characters its value takes, where
    /// that is known (CODEGEN.md G10).
    pub longest: Option<usize>,
    /// The variable the line writes, if any.
    pub dest: Option<Name>,
    /// Variables the line may write, besides `dest`.
    pub maybe: Vec<Name>,
    /// The tokens the line reads.
    pub uses: Vec<Name>,
    /// Whether the line may jump to any line, through `@counter`.
    pub jumps_anywhere: bool,
    /// Whether control never falls through to the next line.
    pub ends: bool,
}

/// Where other instructions name their results. Without a unit, some are left
/// as they were, so a line may write them and never surely does (MINDUSTRY.md
/// §5.3). `None` if that isn't known.
pub fn outputs(tokens: &[Name]) -> Option<&'static [usize]> {
    let second = tokens.get(1).map_or("", |t| t.as_str());
    match (tokens[0].as_str(), second) {
        ("ucontrol", "getBlock") => Some(&[4, 5, 6]),
        ("ucontrol", "within") => Some(&[5]),
        ("ulocate", _) => Some(&[5, 6, 7, 8]),
        ("uradar" | "radar", _) => Some(&[7]),
        ("unpackcolor", _) => Some(&[1, 2, 3, 4]),
        // For world processors (MINDUSTRY.md W10).
        ("fetch" | "getblock", _) => Some(&[2]),
        ("spawn", _) => Some(&[6]),
        ("weathersense" | "getflag", _) => Some(&[1]),
        ("cutscene", "active" | "getHud") => Some(&[2]),
        ("message", _) => Some(&[3]),
        (
            "ucontrol" | "control" | "ubind" | "drawflush" | "setblock" | "bullet" | "status"
            | "weatherset" | "spawnwave" | "setrule" | "cutscene" | "effect" | "explosion"
            | "setrate" | "query" | "setflag" | "setprop" | "playsound" | "playmusic" | "sync"
            | "clientdata" | "localeprint" | "makemarker" | "setmarker",
            _,
        ) => Some(&[]),
        _ => None,
    }
}

impl Line {
    fn new(code: Code, kind: Kind) -> Line {
        Line {
            code,
            kind,
            role: Role::None,
            declares: Vec::new(),
            longest: None,
            dest: None,
            maybe: Vec::new(),
            uses: Vec::new(),
            jumps_anywhere: false,
            ends: false,
        }
    }

    /// A line without a label, from its tokens.
    pub fn plain(tokens: Vec<Name>) -> Line {
        let kind = Kind::of(&tokens[0]);
        let mut line = Line::new(Code::Plain(Vec::new()), kind);
        let operands = tokens[1..].iter().copied();
        if let Some(at) = kind.dest() {
            line.dest = Some(tokens[at]);
            line.uses = if kind == Kind::Op {
                tokens[3..].to_vec()
            } else {
                let others = operands.enumerate().filter(|(n, _)| n + 1 != at);
                others.map(|(_, t)| t).collect()
            };
            line.jumps_anywhere = tokens[at] == "@counter";
        } else if kind == Kind::Other {
            if let Some(outputs) = outputs(&tokens) {
                let written = outputs.iter().map(|n| tokens[*n]);
                line.jumps_anywhere = written.clone().any(|t| t == "@counter");
                line.maybe = written.filter(|t| is_generated(t)).collect();
                let others = operands.enumerate();
                let others = others.filter(|(n, _)| !outputs.contains(&(n + 1)));
                line.uses = others.map(|(_, t)| t).collect();
            } else {
                // An instruction not known may write any variable it names.
                line.uses = operands.collect();
                line.maybe = (line.uses.iter().copied())
                    .filter(|t| is_generated(t))
                    .collect();
                line.jumps_anywhere = line.uses.iter().any(|t| *t == "@counter");
            }
        } else {
            line.uses = operands.collect();
        }
        line.ends = line.jumps_anywhere || matches!(kind, Kind::End | Kind::Stop);
        line.code = Code::Plain(tokens);
        line
    }

    /// Whether it draws the text buffer, and so empties it.
    pub fn is_draw_print(&self) -> bool {
        matches!(&self.code, Code::Plain(tokens) if self.kind == Kind::Draw && tokens[1] == "print")
    }

    /// Whether it adds a text of the map's locale bundle to the text buffer.
    pub fn is_locale_print(&self) -> bool {
        matches!(&self.code, Code::Plain(tokens) if tokens[0] == "localeprint")
    }

    pub fn set(dest: Name, value: Name) -> Line {
        Line::plain(vec!["set".into(), dest, value])
    }

    pub fn jump(label: Label, test: Option<Test>) -> Line {
        Line {
            uses: test.iter().flat_map(|t| [t.x, t.y]).collect(),
            ends: test.is_none(),
            ..Line::new(Code::Jump { label, test }, Kind::Jump)
        }
    }

    pub fn jump_if(label: Label, cmp: Cmp, x: Name, y: Name) -> Line {
        let cmp = Comparison::Cmp(cmp);
        Line::jump(label, Some(Test { cmp, x, y }))
    }

    pub fn set_label(dest: Name, label: Label) -> Line {
        Line {
            dest: Some(dest),
            ..Line::new(Code::SetLabel { dest, label }, Kind::SetLabel)
        }
    }

    pub fn push_label(label: Label, target: Name, address: Name) -> Line {
        let code = Code::PushLabel {
            label,
            target,
            address,
        };
        Line {
            uses: vec![target, address],
            ..Line::new(code, Kind::PushLabel)
        }
    }

    pub fn pop_return(target: Name, address: Name) -> Line {
        Line {
            uses: vec![target, address],
            jumps_anywhere: true,
            ends: true,
            ..Line::new(Code::PopReturn { target, address }, Kind::PopReturn)
        }
    }

    pub fn table_jump(index: Name, label: Label, offset: i64) -> Line {
        let code = Code::TableJump {
            index,
            label,
            offset,
        };
        Line {
            uses: vec![index],
            jumps_anywhere: true,
            ends: true,
            ..Line::new(code, Kind::TableJump)
        }
    }

    pub fn table_read(index: Name, labels: Vec<Label>, falls: bool) -> Line {
        let code = Code::TableRead {
            index,
            labels,
            falls,
        };
        Line {
            uses: vec![index],
            // An index that may be past the string falls through, as a
            // conditional jump does.
            ends: !falls,
            ..Line::new(code, Kind::TableRead)
        }
    }

    pub fn with_role(self, role: Role) -> Line {
        Line { role, ..self }
    }

    pub fn with_longest(self, longest: Option<usize>) -> Line {
        Line { longest, ..self }
    }

    /// Its tokens, for a line without a label; none otherwise.
    pub fn tokens(&self) -> &[Name] {
        match &self.code {
            Code::Plain(tokens) => tokens,
            _ => &[],
        }
    }

    /// `set dest value`, not a return address, as the variable and the value.
    pub fn assignment(&self) -> Option<(Name, Name)> {
        match &self.code {
            Code::Plain(tokens) if self.kind == Kind::Set => Some((tokens[1], tokens[2])),
            _ => None,
        }
    }

    /// The label the line jumps to or takes the number of, if any.
    pub fn label(&self) -> Option<Label> {
        match self.code {
            Code::Jump { label, .. }
            | Code::SetLabel { label, .. }
            | Code::PushLabel { label, .. }
            | Code::TableJump { label, .. } => Some(label),
            _ => None,
        }
    }

    /// The lines a `read @counter` dispatch may go to.
    pub fn targets(&self) -> &[Label] {
        match &self.code {
            Code::TableRead { labels, .. } => labels,
            _ => &[],
        }
    }

    /// Every label it names.
    pub fn labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.label()
            .into_iter()
            .chain(self.targets().iter().copied())
    }

    /// The label of a `jump … always`.
    pub fn always(&self) -> Option<Label> {
        match self.code {
            Code::Jump { label, test: None } => Some(label),
            _ => None,
        }
    }

    pub fn is_jump(&self) -> bool {
        self.kind == Kind::Jump
    }

    /// Whether it sets or pushes a return address.
    pub fn gives_address(&self) -> bool {
        matches!(self.kind, Kind::SetLabel | Kind::PushLabel)
    }

    /// The variables the line writes or may write.
    pub fn written(&self) -> impl Iterator<Item = Name> + '_ {
        self.dest.into_iter().chain(self.maybe.iter().copied())
    }

    /// The generated variables the line reads: those liveness follows.
    pub fn variables_read(&self) -> impl Iterator<Item = Name> + '_ {
        self.uses.iter().copied().filter(|t| is_generated(t))
    }

    /// `dest`, if it is a generated variable.
    pub fn generated_dest(&self) -> Option<Name> {
        self.dest.filter(|d| is_generated(d))
    }
}

/// A line of the program, or a label before the next one.
#[derive(Clone, Debug)]
pub enum Item {
    Label(Label),
    Line(Arc<Line>),
}

impl Item {
    pub fn line(&self) -> Option<&Line> {
        match self {
            Item::Label(_) => None,
            Item::Line(line) => Some(line),
        }
    }
}

impl From<Line> for Item {
    fn from(line: Line) -> Item {
        Item::Line(Arc::new(line))
    }
}

// What a token is.

pub fn is_number(token: &str) -> bool {
    fn digits(text: &[u8]) -> &[u8] {
        let count = text.iter().take_while(|c| c.is_ascii_digit()).count();
        &text[count..]
    }
    let text = token.as_bytes();
    let whole = text.strip_prefix(b"-").unwrap_or(text);
    let mut rest = digits(whole);
    if rest.len() == whole.len() {
        return false;
    }
    if let Some(part) = rest.strip_prefix(b".") {
        rest = digits(part);
        if rest.len() == part.len() {
            return false;
        }
    }
    if let Some(power) = rest.strip_prefix(b"e") {
        let power = power.strip_prefix(b"-").unwrap_or(power);
        return !power.is_empty() && digits(power).is_empty();
    }
    rest.is_empty()
}

/// A temporary or a value's variable, `_t0` or `_v0`.
pub fn is_temporary(token: &str) -> bool {
    let number = token
        .strip_prefix("_v")
        .or_else(|| token.strip_prefix("_t"));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// A variable whose name the compiler made up: only the lines that name it
/// read it (STORAGE.md §7), and no keyed `read` reaches it.
pub fn is_generated(token: &str) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    token.starts_with('_') && token.bytes().all(word)
}

/// A variable that isn't generated: an exposed variable, which other
/// processors may read and write at any time (MINDUSTRY.md W6), a keyed
/// element, which an access by a run-time key may also reach (STORAGE.md §5.3),
/// or a linked block's name.
pub fn is_shared(token: &str) -> bool {
    token.starts_with(|c: char| c.is_ascii_alphabetic())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        && !matches!(token, "null" | "true" | "false")
}

pub fn is_constant(token: &str) -> bool {
    token.starts_with(['"', '%']) || matches!(token, "null" | "true" | "false") || is_number(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        Line::plain(
            crate::mlog::text::tokens(text)
                .into_iter()
                .map(Name::from)
                .collect(),
        )
    }

    #[test]
    fn tokens_are_told_apart() {
        for number in ["0", "-1", "1.5", "2e5", "2.5e-7"] {
            assert!(is_number(number) && is_constant(number), "{number}");
        }
        for other in ["", "-", "1.", ".5", "1e", "1e-", "1x", "--1", "x1"] {
            assert!(!is_number(other), "{other}");
        }
        assert!(is_temporary("_v12") && is_temporary("_t0"));
        assert!(!is_temporary("_v") && !is_temporary("_ret1") && !is_temporary("_v1x"));
        assert!(is_generated("_ret1") && !is_generated("ret") && !is_generated("_a-b"));
        assert!(is_shared("phase-fabric") && !is_shared("null") && !is_shared("@unit"));
    }

    #[test]
    fn a_line_knows_what_it_reads_and_writes() {
        let names = |line: &Line| line.uses.iter().map(|n| n.as_str()).collect::<Vec<_>>();
        let of = line("op add _v1 _v2 3");
        assert_eq!(
            (of.dest, names(&of)),
            (Some("_v1".into()), vec!["_v2", "3"])
        );
        let of = line("lookup item _v1 _v2");
        assert_eq!(
            (of.dest, names(&of)),
            (Some("_v1".into()), vec!["item", "_v2"])
        );
        let of = line("ucontrol getBlock _v0 _v1 _v2 _t0 x");
        assert_eq!(
            (of.dest, names(&of)),
            (None, vec!["getBlock", "_v0", "_v1"])
        );
        assert_eq!(of.maybe, ["_v2", "_t0"]);
        let of = line("set @counter _ret0");
        assert!(of.jumps_anywhere && of.ends);
        assert!(line("stop").ends && !line("print _v0").ends);
        assert_eq!(line("print _v0").maybe, Vec::<Name>::new());
    }
}
