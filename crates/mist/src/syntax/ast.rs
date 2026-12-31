//! Abstract syntax tree for Mist (GRAMMAR.md §3–§6).
//!
//! Every node records the source span it was parsed from, and an id that no
//! other node of the program has: what the checker finds out about a node is
//! kept under it.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use indexmap::{IndexMap, IndexSet};

use super::aliases::Aliases;
use super::tokens::{Str, Token};
use crate::numbers::Number;
use crate::source::{Diagnostic, Folder, Span};

/// Tells the nodes of one program apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

macro_rules! operators {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),* }

        impl $name {
            /// The operator as it is written.
            pub fn text(self) -> &'static str {
                match self { $($name::$variant => $text),* }
            }
        }
    };
}

operators! {
    BinaryOp {
        Range = "..",
        RangeInclusive = "..=",
        Or = "or",
        And = "and",
        Eq = "==",
        Ne = "!=",
        Lt = "<",
        Le = "<=",
        Gt = ">",
        Ge = ">=",
        BitOr = "|",
        BitXor = "^",
        BitAnd = "&",
        Shl = "<<",
        Shr = ">>",
        Add = "+",
        Sub = "-",
        Mul = "*",
        Div = "/",
        Mod = "%",
        Pow = "**",
    }
}

operators! {
    UnaryOp {
        Not = "not",
        Neg = "-",
        BitNot = "~",
        Deref = "*",
        Borrow = "&",
        BorrowMut = "&mut",
    }
}

operators! {
    AssignOp {
        Assign = "=",
        Add = "+=",
        Sub = "-=",
        Mul = "*=",
        Div = "/=",
        Mod = "%=",
        Pow = "**=",
        BitAnd = "&=",
        BitOr = "|=",
        BitXor = "^=",
        Shl = "<<=",
        Shr = ">>=",
    }
}

// Types (GRAMMAR.md §4.3).

#[derive(Clone, Debug)]
pub struct TypeExpr {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Clone, Debug)]
pub enum TypeKind {
    /// `number`, `Position`, `Array<number, 4>`.
    Named { name: Str, args: Vec<TypeArg> },
    /// `&T` or `&mut T`.
    Ref { inner: Box<TypeExpr>, mutable: bool },
    /// `(A, B)`: at least two (GRAMMAR.md D26).
    Tuple(Vec<TypeExpr>),
    /// `func(A) -> B`, of a parameter only (GRAMMAR.md D29). `name` is that of the
    /// type parameter which stands for the function given ([`Generics::hidden`]).
    Function {
        name: Str,
        params: Vec<TypeExpr>,
        result: Option<Box<TypeExpr>>,
    },
    /// Left out, for a parameter of a closure.
    Inferred,
    /// `()`.
    Unit,
}

#[derive(Clone, Debug)]
pub enum TypeArg {
    /// A type, or the name of a constant that is a length.
    Type(TypeExpr),
    Size(i128),
    /// `N * 2 + 1`.
    Length(Length),
}

/// A length that is calculated in a type (GRAMMAR.md D27).
#[derive(Clone, Debug)]
pub enum Length {
    Number(i128),
    /// The name of a constant, or of a type with values to count (SEMANTICS.md S49).
    Name(TypeExpr),
    /// `first`, then each operator of one level with its right side, from left to right: a
    /// chain can be any length, and only brackets nest (GRAMMAR.md D16).
    Chain(Box<Length>, Vec<(BinaryOp, Length)>),
}

impl Length {
    /// The names in it, in order.
    pub fn names(&self) -> Vec<&TypeExpr> {
        match self {
            Length::Number(_) => Vec::new(),
            Length::Name(name) => vec![name],
            Length::Chain(first, rest) => {
                let rest = rest.iter().flat_map(|(_, length)| length.names());
                first.names().into_iter().chain(rest).collect()
            }
        }
    }

    /// The same calculation with other names.
    pub fn renamed(&self, name: &mut impl FnMut(&TypeExpr) -> Length) -> Length {
        match self {
            Length::Number(n) => Length::Number(*n),
            Length::Name(t) => name(t),
            Length::Chain(first, rest) => {
                let first = Box::new(first.renamed(name));
                let rest = rest.iter().map(|(op, length)| (*op, length.renamed(name)));
                Length::Chain(first, rest.collect())
            }
        }
    }
}

impl From<TypeArg> for Length {
    fn from(arg: TypeArg) -> Length {
        match arg {
            TypeArg::Type(t) => Length::Name(t),
            TypeArg::Size(n) => Length::Number(n),
            TypeArg::Length(length) => length,
        }
    }
}

// Expressions (GRAMMAR.md §6).

#[derive(Debug)]
pub struct Expr {
    pub id: NodeId,
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Debug)]
pub enum ExprKind {
    Number(Number),
    /// The decoded text, with escapes already applied.
    Str(Str),
    Bool(bool),
    /// `null`: no unit or building (SEMANTICS.md S16).
    Null,
    /// A Mindustry constant such as `@copper` (name without `@`).
    Constant(Str),
    /// `()`.
    Unit,
    /// A plain identifier: a variable or function name.
    Name(Str),
    /// `State::Idle`.
    /// `name: value`, only as an argument of a call (GRAMMAR.md D40).
    Named {
        name: Str,
        value: Box<Expr>,
    },
    Variant {
        enumeration: Str,
        variant: Str,
    },
    /// `largest::<number>` or `Stack::<number, 8>::new`: a function to call, with
    /// its type arguments (GRAMMAR.md D27).
    Path(Path),
    /// `Position { x: 1, y: 2 }`.
    Struct {
        name: Str,
        fields: Vec<FieldInit>,
        /// `..p`: what has the other fields (GRAMMAR.md D37).
        base: Option<Box<Expr>>,
    },
    /// `[a, b, c]`: at least one element.
    Array(Vec<Expr>),
    /// `(a, b)`: at least two values (GRAMMAR.md D26).
    Tuple(Vec<Expr>),
    /// `f"{n} items"`: the texts, as strings, and what stands between them (GRAMMAR.md
    /// D35).
    Format(Vec<Expr>),
    /// `[value; count]`: `count` copies of `value`, a constant (SEMANTICS.md
    /// S21).
    ArrayRepeat {
        value: Box<Expr>,
        count: Box<Expr>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Closure(Closure),
    Field {
        target: Box<Expr>,
        name: Str,
    },
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
    },
    /// `a[1..4]`: a copy of some of the elements (GRAMMAR.md D43).
    Slice {
        target: Box<Expr>,
        /// Either end may be left out.
        ends: [Option<Box<Expr>>; 2],
        is_inclusive: bool,
    },
    Block(Block),
    If(If),
    Bind(Bind),
    Draw(Draw),
    While {
        label: Option<Label>,
        condition: Box<Expr>,
        body: Block,
    },
    /// `repeat { body } until condition`: the body runs at least once.
    Repeat {
        label: Option<Label>,
        body: Block,
        condition: Box<Expr>,
    },
    /// `loop { body }`: until a `break`, which may give a value (GRAMMAR.md D39).
    Loop {
        label: Option<Label>,
        body: Block,
    },
    For(For),
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
        form: MatchForm,
    },
}

/// How a `match` is written (GRAMMAR.md D34).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchForm {
    Match,
    /// `if let p = x { … }`, and whether it has an `else`: that is a second arm, `_`.
    IfLet(bool),
    /// The body of a `while let p = x { … }`: the second arm, `_`, leaves the loop.
    WhileLet,
}

/// A function's name with type arguments, its own or its type's (GRAMMAR.md D27).
#[derive(Debug)]
pub struct Path {
    /// The type whose function it is, and its arguments.
    pub owner: Option<(Str, Vec<TypeArg>)>,
    pub name: Str,
    pub args: Vec<TypeArg>,
}

/// `|x| x * 2`, or `|x: number| -> number { … }`: a function written where it is
/// given to another (GRAMMAR.md D29).
#[derive(Debug)]
pub struct Closure {
    pub params: Vec<Param>,
    pub result: Option<TypeExpr>,
    pub body: Box<Expr>,
}

/// The name of a loop, as in `outer: while …` and `break outer;` (GRAMMAR.md
/// D22).
#[derive(Clone, Debug)]
pub struct Label {
    pub name: Str,
    pub span: Span,
}

/// `for var in iterable { … }` (GRAMMAR.md D13). The node of the loop
/// declares `var`.
#[derive(Debug)]
pub struct For {
    pub label: Option<Label>,
    /// The `i` of `for i, x in a`.
    pub index: Option<LoopIndex>,
    pub var: Str,
    pub iterable: Box<Expr>,
    /// What follows `step`, for a range.
    pub step: Option<Box<Expr>>,
    pub body: Block,
}

#[derive(Debug)]
pub struct LoopIndex {
    pub id: NodeId,
    pub name: Str,
    pub span: Span,
}

impl For {
    /// The ends of the range counted over, and whether the last is included.
    pub fn range(&self) -> Option<(&Expr, &Expr, bool)> {
        match &self.iterable.kind {
            ExprKind::Binary { op, left, right } if op.is_range() => {
                Some((left, right, *op == BinaryOp::RangeInclusive))
            }
            _ => None,
        }
    }
}

impl BinaryOp {
    pub fn is_range(self) -> bool {
        matches!(self, BinaryOp::Range | BinaryOp::RangeInclusive)
    }
}

impl Expr {
    /// What `&x` or `&mut x` borrows, or the expression itself.
    pub fn lent(&self) -> &Expr {
        match &self.kind {
            ExprKind::Unary {
                op: UnaryOp::Borrow | UnaryOp::BorrowMut,
                operand,
            } => operand,
            _ => self,
        }
    }

    /// Whether this is written as a place: a variable, `*p`, a field or an
    /// index. Any other expression is a temporary value.
    /// What an argument gives, without its name.
    pub fn given(&self) -> &Expr {
        match &self.kind {
            ExprKind::Named { value, .. } => value,
            _ => self,
        }
    }

    /// The parameter that an argument names.
    pub fn parameter(&self) -> Option<&Str> {
        match &self.kind {
            ExprKind::Named { name, .. } => Some(name),
            _ => None,
        }
    }

    pub fn is_place(&self) -> bool {
        matches!(
            self.kind,
            ExprKind::Name(_)
                | ExprKind::Field { .. }
                | ExprKind::Index { .. }
                | ExprKind::Unary {
                    op: UnaryOp::Deref,
                    ..
                }
        )
    }

    /// The operand that starts the expression, for a binary operator, a
    /// call, a field access or an index: `a` in `a + b`, `a(b)`, `a.b` and
    /// `a[b]`. Chains of them can be any length (GRAMMAR.md D16), so they
    /// are walked in a loop, never by recursion.
    pub fn first_operand(&self) -> Option<&Expr> {
        match &self.kind {
            ExprKind::Binary { left: first, .. }
            | ExprKind::Call { callee: first, .. }
            | ExprKind::Field { target: first, .. }
            | ExprKind::Index { target: first, .. } => Some(first),
            _ => None,
        }
    }

    fn first_operand_mut(&mut self) -> Option<&mut Expr> {
        match &mut self.kind {
            ExprKind::Binary { left: first, .. }
            | ExprKind::Call { callee: first, .. }
            | ExprKind::Field { target: first, .. }
            | ExprKind::Index { target: first, .. } => Some(first),
            _ => None,
        }
    }
}

/// Takes a chain apart link by link: dropping it by recursion would overflow
/// the stack.
impl Drop for Expr {
    fn drop(&mut self) {
        let mut next = self.first_operand_mut().and_then(take_chain);
        while let Some(mut link) = next {
            next = link.first_operand_mut().and_then(take_chain);
        }
    }
}

/// What `expr` holds, if it is a link of a chain, leaving `()` in its place.
fn take_chain(expr: &mut Expr) -> Option<Expr> {
    expr.first_operand()?;
    Some(Expr {
        id: expr.id,
        span: expr.span,
        kind: std::mem::replace(&mut expr.kind, ExprKind::Unit),
    })
}

#[derive(Debug)]
pub struct FieldInit {
    pub id: NodeId,
    pub span: Span,
    pub name: Str,
    pub value: Expr,
}

/// A block. As an expression, it has the id of the expression.
#[derive(Debug)]
pub struct Block {
    pub id: NodeId,
    pub span: Span,
    pub statements: Vec<Stmt>,
    /// The final expression without `;`: the block's value.
    pub tail: Option<Box<Expr>>,
    /// Whether it is an `unsafe` block: the indices written in it aren't
    /// checked at run time (SEMANTICS.md S20).
    pub is_unsafe: bool,
}

#[derive(Debug)]
pub struct If {
    pub condition: Box<Expr>,
    pub then: Block,
    /// A block, or another `if`.
    pub otherwise: Option<Box<Expr>>,
}

/// `ubind target as name [release] { body } [else { otherwise }]`: the body
/// runs with `name` bound to the processor (MINDUSTRY.md W5).
#[derive(Debug)]
pub struct Bind {
    pub target: Box<Expr>,
    pub name: Str,
    pub body: Block,
    pub otherwise: Option<Block>,
    pub release: bool,
}

/// `draw display as name { body }`: what the body draws on `name` is sent to the
/// display where the block ends (MINDUSTRY.md W12).
#[derive(Debug)]
pub struct Draw {
    pub display: Box<Expr>,
    pub name: Str,
    pub body: Block,
}

// Patterns (GRAMMAR.md §6.7).

#[derive(Debug)]
pub struct Pattern {
    pub id: NodeId,
    pub span: Span,
    pub kind: PatternKind,
}

#[derive(Debug)]
pub enum PatternKind {
    Wildcard,
    /// A number, a string, a bool or game content.
    Literal(Expr),
    /// The name of a constant, or one for the value matched, which the node of the
    /// pattern then declares: only the checker can tell (GRAMMAR.md D33).
    Name {
        name: Expr,
        mutable: bool,
    },
    /// `1..5`, `1..=5`, `..0` or `10..`: the numbers between two values, each a
    /// number or the name of a constant.
    Range {
        start: Option<Expr>,
        end: Option<Expr>,
        inclusive: bool,
    },
    Variant {
        enumeration: Str,
        variant: Str,
        /// One for each value of the variant: `None` without parentheses.
        values: Option<Vec<Pattern>>,
    },
    /// `(p, q)`: at least two.
    Tuple(Vec<Pattern>),
    /// `Point { x, y: p, .. }`.
    Struct {
        name: Str,
        fields: Vec<FieldPattern>,
        /// Whether it ends in `..`, for the fields that it leaves out.
        is_open: bool,
    },
}

#[derive(Debug)]
pub struct FieldPattern {
    pub name: Str,
    pub span: Span,
    pub pattern: Pattern,
}

#[derive(Debug)]
pub struct MatchArm {
    pub span: Span,
    /// `1 | 2`: it is enough that one matches.
    pub patterns: Vec<Pattern>,
    /// `if ready`: the arm is only taken if it holds too.
    pub guard: Option<Expr>,
    pub body: Expr,
}

// Statements (GRAMMAR.md §5).

#[derive(Debug)]
pub struct Stmt {
    pub id: NodeId,
    pub span: Span,
    pub kind: StmtKind,
}

#[derive(Debug)]
pub enum StmtKind {
    Let(Let),
    Destructure(Box<Destructure>),
    Assign {
        /// A place: a name, a dereference, a field access or an index.
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    /// `(a, b) = value;` (GRAMMAR.md D38).
    AssignParts {
        targets: Vec<Target>,
        value: Expr,
    },
    Return(Option<Expr>),
    /// `break;`, or `break outer;` out of the loop with that label. Out of a `loop`, it
    /// may give a value (GRAMMAR.md D39).
    Break {
        label: Option<Label>,
        value: Option<Expr>,
    },
    Continue(Option<Label>),
    Expr {
        expr: Expr,
        /// False for a block-like expression statement written without `;`,
        /// which must have type `()` (GRAMMAR.md §2).
        terminated: bool,
    },
}

/// Where a part of a value goes, in `(a, b.x, _) = value;` (GRAMMAR.md D38).
#[derive(Debug)]
pub enum Target {
    Place(Expr),
    /// `_`: nowhere.
    Nowhere,
    Parts(Span, Vec<Target>),
}

impl Target {
    /// The places in it, in order.
    pub fn places(&self) -> Vec<&Expr> {
        match self {
            Target::Place(place) => vec![place],
            Target::Nowhere => Vec::new(),
            Target::Parts(_, parts) => parts.iter().flat_map(Target::places).collect(),
        }
    }
}

#[derive(Debug)]
pub struct Let {
    pub name: Str,
    pub mutable: bool,
    pub ty: Option<TypeExpr>,
    pub value: Option<Expr>,
}

/// `let (a, mut b, _) = value;`: names for the parts of a value (GRAMMAR.md D26,
/// D33).
#[derive(Debug)]
pub struct Destructure {
    pub pattern: Pattern,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    /// `else { … }`, for a value that doesn't match: it never goes on (D34).
    pub otherwise: Option<Block>,
}

/// What starts the name of a value that a pattern takes apart right where it is given, as in
/// `for (a, b) in pairs` (GRAMMAR.md D33): no program can write it.
const UNNAMED: &str = "_.";

/// A name for such a value, unlike that of any other with another `id`.
pub fn unnamed(id: NodeId) -> Str {
    format!("{UNNAMED}{}", id.0).into()
}

pub fn is_unnamed(name: &str) -> bool {
    name.starts_with(UNNAMED)
}

/// The name of what `_` stands for, where a name is declared.
pub const NOTHING: &str = "_";

/// The name of a parameter as a message shows it: a pattern has none.
pub fn shown_name(name: &str) -> &str {
    if is_unnamed(name) { NOTHING } else { name }
}

// Declarations (GRAMMAR.md §4).

#[derive(Debug)]
pub struct Item {
    pub id: NodeId,
    pub span: Span,
    /// Whether other files can use it (D28).
    pub exported: bool,
    pub kind: ItemKind,
}

#[derive(Debug)]
pub enum ItemKind {
    Function(Function),
    Struct(Struct),
    Enum(Enum),
    Const(Const),
    Impl(Impl),
    Link(Link),
    Expose(Expose),
    Remote(Remote),
    Processors(Processors),
    Import(Import),
    Alias(Alias),
    Trait(Trait),
}

/// `trait Shape { func area(&self) -> number; }` (GRAMMAR.md D44).
#[derive(Debug)]
pub struct Trait {
    pub name: Str,
    /// Each a [`Function`], generic over [`SELF_TYPE`].
    pub members: Vec<Item>,
}

/// `type Grid<T> = Array<Array<T, 8>, 8>;` (GRAMMAR.md D42).
#[derive(Debug)]
pub struct Alias {
    pub name: Str,
    pub generics: Vec<Generic>,
    /// Without aliases in it.
    pub ty: TypeExpr,
}

/// `import lib/shapes as s;` (GRAMMAR.md D28).
#[derive(Debug)]
pub struct Import {
    /// The path as it is written, `lib/shapes`.
    pub path: Str,
    pub span: Span,
    /// The module that it means ([`Folder::module`]).
    pub module: Str,
    /// What this file calls it, `s`: what follows `as`, or the end of the path.
    pub name: Str,
    pub name_span: Span,
}

#[derive(Debug)]
pub struct Function {
    /// Its path, `Position::length`, for a function of an `impl` block.
    pub name: Str,
    /// The type whose `impl` block it is in.
    pub owner: Option<Str>,
    /// Whether an operator calls it: it is declared with `operator` (GRAMMAR.md D49).
    pub is_operator: bool,
    pub generics: Generics,
    pub params: Vec<Param>,
    /// `None` when no `-> T` is written: the function returns `()`.
    pub return_type: Option<TypeExpr>,
    /// Empty for one that a trait only asks for.
    pub body: Block,
    /// Whether it is written as an `overload` of one that the type has (SEMANTICS.md S52).
    pub overload: bool,
    pub is_required: bool,
}

/// What starts the end of the name of a function that isn't the only one of its path: a
/// version of it, or one that another file adds to the type (SEMANTICS.md S52). Digits
/// and `_` follow. No program can write it.
pub const VERSION: char = '‡';

/// `name` as it is written, without what tells the versions of a function apart.
pub fn without_version(name: &str) -> &str {
    name.split_once(VERSION).map_or(name, |(name, _)| name)
}

/// `text` with the names in it as they are written, without what tells versions apart.
pub fn without_versions(text: &str) -> String {
    let mut parts = text.split(VERSION);
    let first = parts.next().unwrap_or_default().to_owned();
    let is_mark = |c: char| c.is_ascii_digit() || c == '_';
    parts.fold(first, |text, part| text + part.trim_start_matches(is_mark))
}

impl Function {
    /// Whether a trait has it.
    pub fn is_of_trait(&self) -> bool {
        self.generics.outer == 1 && *self.generics.params[0].name == *SELF_TYPE
    }

    /// The name as it is declared, without its type's.
    pub fn own_name(&self) -> &str {
        without_version(self.path_end())
    }

    /// Its name as it is declared, without its type's: `-` for either kind.
    pub fn written_name(&self) -> &str {
        match self.own_name() {
            NEGATE => "-",
            name => name,
        }
    }

    /// Whether it is an operator with its type on the right, as in `2 * v`
    /// (SEMANTICS.md S45).
    pub fn is_on_right(&self) -> bool {
        self.is_operator && self.params.first().is_none_or(|p| *p.name != *SELF)
    }

    /// What it is declared with: `operator` for one, and otherwise `func`.
    pub fn keyword(&self) -> &'static str {
        if self.is_operator { "operator" } else { "func" }
    }

    /// The end of its path, without its type's: with what tells it from other versions.
    pub fn path_end(&self) -> &str {
        match &self.owner {
            Some(owner) => &self.name[owner.len() + "::".len()..],
            None => &self.name,
        }
    }
}

/// `T` or `const N` between a declaration's `<` and `>` (GRAMMAR.md D27).
#[derive(Clone, Debug)]
pub struct Generic {
    pub id: NodeId,
    pub name: Str,
    pub span: Span,
    /// Whether it stands for a number. In an `impl` block's list, which only
    /// names them, the type's declaration says so.
    pub is_const: bool,
    /// The traits that the type must have, and where they are named (D44).
    pub bounds: Vec<(Str, Span)>,
}

/// What a function leaves open: nothing, for most.
#[derive(Clone, Debug, Default)]
pub struct Generics {
    /// Those of its `impl` block, then its own.
    pub params: Vec<Generic>,
    /// How many are its `impl` block's.
    pub outer: usize,
    /// How many at the end aren't written: one for each parameter that is a
    /// function, which stands for the function given (SEMANTICS.md S32).
    pub hidden: usize,
    /// Its tokens, from `func` on, which each instance is parsed from again.
    pub tokens: Range<usize>,
}

impl Generics {
    /// Those written, its `impl` block's too.
    pub fn written(&self) -> &[Generic] {
        &self.params[..self.params.len() - self.hidden]
    }

    /// Those written after its name.
    pub fn own(&self) -> &[Generic] {
        &self.params[self.outer..self.params.len() - self.hidden]
    }
}

/// The path of a function of an `impl` block.
pub fn member_path(owner: &str, name: &str) -> Str {
    format!("{owner}::{name}").into()
}

/// What a method calls the value it is called on (GRAMMAR.md D24).
pub const SELF: &str = "self";
/// The type that an `impl` block or a trait is about (GRAMMAR.md D44).
pub const SELF_TYPE: &str = "Self";

/// `impl Position { func length(&self) … }`: the functions of a struct or an
/// enum (GRAMMAR.md D24).
#[derive(Debug)]
pub struct Impl {
    /// The trait that the block is for, and where it is named (D44).
    pub of: Option<(Str, Span)>,
    pub name: Str,
    pub name_span: Span,
    /// Its names for what its type leaves open.
    pub generics: Vec<Generic>,
    /// Each a [`Function`] or a [`Const`].
    pub members: Vec<Item>,
}

#[derive(Debug)]
pub struct Param {
    pub id: NodeId,
    pub span: Span,
    pub name: Str,
    pub ty: TypeExpr,
    /// `= value`: what a call that leaves it out passes (GRAMMAR.md D25).
    pub default: Option<Expr>,
}

#[derive(Debug)]
pub struct StructField {
    pub id: NodeId,
    pub span: Span,
    pub name: Str,
    pub ty: TypeExpr,
    /// `= value`: what a literal that leaves it out has (GRAMMAR.md D37).
    pub default: Option<Expr>,
}

#[derive(Debug)]
pub struct Struct {
    pub name: Str,
    pub generics: Vec<Generic>,
    pub fields: Vec<StructField>,
    /// The variants of the enum that it stands for, and how many values each holds:
    /// none for a struct.
    pub variants: Vec<(Str, usize)>,
}

#[derive(Debug)]
pub struct Enum {
    pub name: Str,
    pub variants: Vec<Variant>,
    /// For one whose variants hold values, the struct that has a field for each
    /// ([`value_field`]; SEMANTICS.md S33).
    pub data: Option<Struct>,
}

/// The field of a value of a variant, the `n`th from 0. No program can write it.
pub fn value_field(variant: &str, n: usize) -> Str {
    format!("{variant}.{n}").into()
}

/// `Idle`, or `Idle = 1` (GRAMMAR.md D23).
#[derive(Debug)]
pub struct Variant {
    pub name: Str,
    pub number: Option<Number>,
    /// How many values it holds.
    pub values: usize,
    pub span: Span,
}

/// `const NAME: T = value;`: a value every function sees, known when the
/// program is compiled (SEMANTICS.md S21).
#[derive(Debug)]
pub struct Const {
    /// Its path, `Tank::MAX`, for one of an `impl` block (GRAMMAR.md D36).
    pub name: Str,
    /// The type whose `impl` block it is in.
    pub owner: Option<Str>,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
}

impl Const {
    /// The name as it is declared, without its type's.
    pub fn own_name(&self) -> &str {
        match &self.owner {
            Some(owner) => &self.name[owner.len() + "::".len()..],
            None => &self.name,
        }
    }
}

/// `link name = block1;`: a block linked to the processor (MINDUSTRY.md W1).
#[derive(Debug)]
pub struct Link {
    pub name: Str,
    pub block: Str,
}

/// `expose name: T;`: a variable of this processor that other processors read
/// and write by name (MINDUSTRY.md W6).
#[derive(Debug)]
pub struct Expose {
    pub name: Str,
    pub ty: TypeExpr,
}

/// `remote name = processor2 { x: T, … }`: a linked processor and the
/// variables of it this program reads and writes (MINDUSTRY.md W7).
#[derive(Debug)]
pub struct Remote {
    pub name: Str,
    pub block: Str,
    pub fields: Vec<StructField>,
}

/// `processors { main: hyper, processor1: logic }` or `processors { logic: 4 }`: the
/// processors that the program runs on (GRAMMAR.md D30).
#[derive(Debug)]
pub struct Processors {
    pub entries: Vec<ProcessorEntry>,
}

#[derive(Debug)]
pub struct ProcessorEntry {
    pub span: Span,
    /// A processor, or the kind that is counted.
    pub name: Str,
    pub value: ProcessorValue,
}

#[derive(Debug)]
pub enum ProcessorValue {
    /// The kind of one processor.
    Kind(Str),
    /// How many there are of a kind.
    Count(Number),
}

/// A declaration or a top-level statement.
#[derive(Debug)]
pub enum TopLevel {
    Item(Item),
    Stmt(Stmt),
}

/// The functions that calls of generic ones made, each an [`Item`]: a list that
/// only grows, so that what is in it can be borrowed meanwhile.
#[derive(Debug, Default)]
pub struct Instances(OnceLock<Box<Instance>>);

#[derive(Debug)]
struct Instance {
    item: Item,
    rest: Instances,
}

impl Instances {
    /// Adds a function at the end.
    pub fn push(&self, item: Item) -> &Item {
        let mut end = self;
        while let Some(instance) = end.0.get() {
            end = &instance.rest;
        }
        let instance = end.0.get_or_init(|| {
            Box::new(Instance {
                item,
                rest: Instances::default(),
            })
        });
        &instance.item
    }

    pub fn iter(&self) -> impl Iterator<Item = &Item> {
        std::iter::successors(self.0.get(), |instance| instance.rest.0.get())
            .map(|instance| &instance.item)
    }
}

/// `f<number, 2>(x)` in a list, without the `::` that D27 asks for. If `f` is a
/// variable, it is `f < number` and `2 > (x)`, which only the checker can tell.
#[derive(Clone, Debug)]
pub struct Unmarked {
    /// The name before the `<`.
    pub name: Span,
    /// The last `>`.
    pub close: Span,
    /// The `)` that ends the arguments.
    pub end: Span,
    /// What is wrong if it is a function.
    pub error: Diagnostic,
}

#[derive(Debug)]
pub struct Program {
    pub span: Span,
    /// Declarations and top-level statements, in source order (D6).
    pub body: Vec<TopLevel>,
    /// How many ids its nodes have: they are below this.
    pub nodes: u32,
    /// The declarations of the other files, in the order of [`Self::files`].
    pub modules: Vec<Item>,
    /// What the names in each file stand for, the program's own first.
    pub files: Vec<Names>,
    /// Modules that couldn't be read, or don't parse: nothing is known of what
    /// they declare.
    pub missing: Vec<Str>,
    /// The files of the library that the program uses, each with the type that it
    /// declares (SEMANTICS.md S31, S35).
    pub library: Vec<(u32, Str)>,
    /// Each use of a name of another file.
    pub foreign: Vec<(Str, Span)>,
    /// What is wrong with the files as such.
    pub problems: Vec<Diagnostic>,
    /// What reads as a call with type arguments, but is two comparisons.
    pub unmarked: Vec<Unmarked>,
    /// Where aliases are used, and which: the tree has what they stand for (D42).
    pub aliased: Vec<(Span, Str)>,
    /// Whether a range is a value somewhere (D43).
    pub has_ranges: bool,
    /// The enums that `Some`, `None`, `Ok` and `Err` stand for a variant of (D51).
    pub shortened: IndexSet<Str>,
    /// What is allowed, but hardly what was meant.
    pub warnings: Vec<Diagnostic>,
    /// The tokens of every file, for the instances of generic functions.
    pub tokens: Vec<Token>,
    /// What the checker makes of generic functions (SEMANTICS.md S29).
    pub instances: Instances,
}

/// What the names in a file stand for (GRAMMAR.md D28): a module's declarations
/// are called `lib/shapes::area` in the whole program. Its own file leaves the module
/// out, and one that imports it may have another name for that.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// The folder of the program, which paths start from.
    pub folder: Folder,
    /// The module that the file is, such as `lib/shapes`: empty for the program's own,
    /// unless another file imports it.
    pub module: Str,
    pub types: IndexSet<Str>,
    pub functions: IndexSet<Str>,
    /// Its constants, and what it links, exposes and reaches on other processors.
    pub values: IndexSet<Str>,
    /// The modules that it imports, by what it calls them.
    pub imports: IndexMap<Str, Str>,
    /// The functions declared inside others, those of outer blocks first (D41).
    pub nested: Vec<Nested>,
    /// What the aliases of the whole program stand for (D42).
    pub aliases: Arc<Aliases>,
    /// Whether the tree keeps `Self` as it is written.
    pub is_written: bool,
}

/// A function declared in a block of another, seen in all of the block.
#[derive(Clone, Debug)]
pub struct Nested {
    pub name: Str,
    /// `outer::name`, after the module's name.
    pub full: Str,
    /// Where the block is in the file.
    pub block: Range<usize>,
}

impl Names {
    /// The name that something the file declares has in the whole program.
    pub fn full(&self, name: &Str) -> Str {
        if self.module.is_empty() {
            name.clone()
        } else {
            member_path(&self.module, name)
        }
    }

    /// The name in the program of the function `name` that a block around `at` declares.
    pub fn inner(&self, name: &str, at: usize) -> Option<&Str> {
        let mut seen = self.nested.iter().rev();
        let found = seen.find(|n| *n.name == *name && n.block.contains(&at));
        found.map(|n| &n.full)
    }

    /// `text`, for a reader of this file: with the names of the program as they are
    /// written there, and without what tells versions of a function apart.
    pub fn shortened(&self, text: &str) -> String {
        let own = (!self.module.is_empty()).then(|| (format!("{}::", self.module), String::new()));
        let imports = self.imports.iter();
        let imports = imports.map(|(name, module)| (format!("{module}::"), format!("{name}::")));
        let names: Vec<(String, String)> = own.into_iter().chain(imports).collect();
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        let mut before = None;
        while let Some(c) = rest.chars().next() {
            // Not in the middle of another path.
            let starts = !before
                .is_some_and(|c: char| c.is_alphanumeric() || matches!(c, '_' | ':' | '/' | '.'));
            let known = names.iter().filter(|_| starts);
            if let Some((full, name)) = known.clone().find(|(full, _)| rest.starts_with(full)) {
                out += name;
                rest = &rest[full.len()..];
                before = Some(':');
            } else if c == VERSION {
                let end = |c: char| !(c.is_ascii_digit() || c == '_');
                rest = &rest[c.len_utf8()..];
                rest = &rest[rest.find(end).unwrap_or(rest.len())..];
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                before = Some(c);
            }
        }
        out
    }

    /// The name in the whole program of what this file writes as `path`: a function or
    /// a type, and what follows it.
    pub fn resolved(&self, path: &str) -> Str {
        let (first, rest) = path.split_once("::").unwrap_or((path, ""));
        match self.imports.get(first) {
            Some(module) if !rest.is_empty() => member_path(module, rest),
            _ if self.types.contains(first) || self.functions.contains(first) => {
                self.full(&path.into())
            }
            _ => path.into(),
        }
    }
}

impl Program {
    /// Every declaration, those in an `impl` block after it, and those of modules
    /// last.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.own_items().chain(with_members(self.modules.iter()))
    }

    /// The declarations in the program's own file.
    pub fn own_items(&self) -> impl Iterator<Item = &Item> {
        with_members(self.body.iter().filter_map(|node| match node {
            TopLevel::Item(item) => Some(item),
            TopLevel::Stmt(_) => None,
        }))
    }

    /// Whether a file is one of the library.
    pub fn is_library(&self, file: u32) -> bool {
        self.library.iter().any(|(f, _)| *f == file)
    }

    /// Whether `name` is a type that the library declares for this program.
    pub fn is_library_type(&self, name: &str) -> bool {
        self.library.iter().any(|(_, n)| **n == *name)
    }

    /// Whether `name` is one of a module that couldn't be read.
    pub fn is_missing(&self, name: &str) -> bool {
        name.split_once("::")
            .is_some_and(|(module, _)| self.missing.iter().any(|m| **m == *module))
    }

    /// The functions that run: those declared, but for generic ones, whose
    /// instances come last.
    pub fn functions(&self) -> impl Iterator<Item = (&Item, &Function)> {
        let all = self.items().chain(self.instances.iter());
        all.filter_map(|item| match &item.kind {
            ItemKind::Function(f) if f.generics.params.is_empty() => Some((item, f)),
            _ => None,
        })
    }

    pub fn statements(&self) -> impl Iterator<Item = &Stmt> {
        self.body.iter().filter_map(|node| match node {
            TopLevel::Stmt(stmt) => Some(stmt),
            TopLevel::Item(_) => None,
        })
    }
}

/// `items`, each `impl` block followed by what is in it.
fn with_members<'a>(items: impl Iterator<Item = &'a Item>) -> impl Iterator<Item = &'a Item> {
    items.flat_map(|item| {
        let inner = match &item.kind {
            ItemKind::Impl(block) => &block.members[..],
            ItemKind::Trait(t) => &t.members,
            _ => &[],
        };
        std::iter::once(item).chain(inner)
    })
}

/// The operators that a type can have, as they are declared (GRAMMAR.md D49).
pub const OPERATORS: [&str; 7] = ["+", "-", "*", "/", "%", "**", COMPARE];

/// The function of a type that an operator between its values calls (SEMANTICS.md S45).
pub fn operator_function(op: BinaryOp) -> Option<&'static str> {
    Some(match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Mod => "%",
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => COMPARE,
        BinaryOp::Pow => "**",
        _ => return None,
    })
}

/// As [`operator_function`], for `-x`.
pub fn unary_function(op: UnaryOp) -> Option<&'static str> {
    match op {
        UnaryOp::Neg => Some(NEGATE),
        _ => None,
    }
}

/// As [`operator_function`], for `+=` and the like.
pub fn assign_function(op: AssignOp) -> Option<&'static str> {
    operator_function(match op {
        AssignOp::Add => BinaryOp::Add,
        AssignOp::Sub => BinaryOp::Sub,
        AssignOp::Mul => BinaryOp::Mul,
        AssignOp::Div => BinaryOp::Div,
        AssignOp::Mod => BinaryOp::Mod,
        AssignOp::Pow => BinaryOp::Pow,
        AssignOp::BitAnd => BinaryOp::BitAnd,
        AssignOp::BitOr => BinaryOp::BitOr,
        AssignOp::BitXor => BinaryOp::BitXor,
        AssignOp::Shl => BinaryOp::Shl,
        AssignOp::Shr => BinaryOp::Shr,
        AssignOp::Assign => return None,
    })
}

/// The function that `<`, `<=`, `>` and `>=` call. It gives a number below, at or above 0.
pub const COMPARE: &str = "compare";
/// The function that `-x` calls. `operator -` declares it, as it does that of `a - b`.
pub const NEGATE: &str = "unary -";
/// The function that prints a value where a text is made (SEMANTICS.md S53).
pub const SHOW: &str = "show";
/// The function that `for` calls for each value (SEMANTICS.md S46).
pub const NEXT: &str = "next";
