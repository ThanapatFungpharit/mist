//! What the checker finds out about a program.

use std::fmt;
use std::ops::Range;
use std::sync::LazyLock;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::catalog::{MATH_FUNCTIONS, Operation};
use super::constants::Constant;
use super::types::Type;
use crate::numbers::Number;
use crate::processors::Allocation;
use crate::source::{Diagnostic, Span};
use crate::syntax::ast::{NodeId, value_field};
use crate::syntax::parser::VEC;
use crate::syntax::tokens::Str;

/// Tells the bindings of one program apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BindingId(pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    Let,
    Param,
    For,
    /// The unit a `ubind` block binds (MINDUSTRY.md W5), or what a `draw` block draws
    /// on (W12).
    Bound,
    Link,
    Remote,
    Expose,
    /// A `const` (S21).
    Const,
}

/// A value binding: a `let`, a parameter, a loop variable, or one of the
/// names every function sees.
#[derive(Clone, Debug)]
pub struct Binding {
    pub name: Str,
    pub ty: Type,
    pub kind: BindingKind,
    pub mutable: bool,
    pub declared_without_value: bool,
    /// The node that declares it.
    pub node: NodeId,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FunctionSig {
    pub name: Str,
    pub params: Vec<(Str, Type)>,
    /// What the last parameters are when a call leaves them out (S27).
    pub defaults: Vec<Default>,
    pub returns: Type,
    /// The declaration, `None` for a built-in.
    pub node: Option<NodeId>,
    /// The generic function that it is an instance of (S29).
    pub origin: Option<Str>,
}

impl FunctionSig {
    /// How many arguments a call must give at least.
    pub fn required(&self) -> usize {
        self.params.len() - self.defaults.len()
    }

    /// The default of the parameter at `index`, if it has one.
    pub fn default_of(&self, index: usize) -> Option<&Default> {
        self.defaults.get(index.checked_sub(self.required())?)
    }
}

/// The value of a parameter that a call leaves out (S27).
#[derive(Clone, Debug, PartialEq)]
pub enum Default {
    Constant(Constant),
    Null,
    /// One with an error.
    Wrong,
}

#[derive(Clone, Debug)]
pub struct StructInfo {
    pub fields: IndexMap<Str, Type>,
    /// The declaration, `None` for a built-in.
    pub node: Option<NodeId>,
    /// What it is an instance of, for one of a generic struct (S29).
    pub origin: Option<Origin>,
    /// How many values each variant holds, for an enum whose variants hold some: the
    /// field [`TAG`] says which one it is, and there is one for each value (S33).
    pub variants: Option<IndexMap<Str, usize>>,
    /// What a literal that leaves a field out gives it (S37).
    pub defaults: IndexMap<Str, Default>,
}

/// The field of an enum with values that holds the variant.
pub const TAG: &str = "is";

impl StructInfo {
    /// The types of the values that a variant holds.
    pub fn values_of(&self, variant: &str) -> Vec<Type> {
        let count = self.variants.as_ref().and_then(|v| v.get(variant)).copied();
        (0..count.unwrap_or(0))
            .map(|n| self.fields.get(&value_field(variant, n)))
            .map(|t| t.cloned().unwrap_or(Type::Error))
            .collect()
    }
}

/// `Stack<number, 8>`: a generic struct and what its parameters stand for.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub name: Str,
    pub args: Vec<TypeArgument>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeArgument {
    Type(Type),
    Number(i128),
}

impl fmt::Display for TypeArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeArgument::Type(t) => t.fmt(f),
            TypeArgument::Number(n) => n.fmt(f),
        }
    }
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    /// The number that stands for each (S25).
    pub variants: IndexMap<Str, i64>,
    /// The declaration, `None` for a built-in.
    pub node: Option<NodeId>,
}

/// What a name refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Binding(BindingId),
    /// A function of the program, or a built-in one ([`Analysis::signature`]).
    Function(Str),
}

/// The variables of the bodies around that a closure uses, and whether it may change
/// each.
pub type Captures = IndexMap<BindingId, bool>;

/// `|x| x * 2`, checked where it is given (SEMANTICS.md S32).
#[derive(Clone, Debug)]
pub struct ClosureInfo {
    /// The function it became.
    pub name: Str,
    pub span: Span,
    pub params: Vec<BindingId>,
    /// What it uses of the variables that can be named where it is.
    pub uses: Captures,
}

/// What a function gives that gives a function (SEMANTICS.md S48). The type of its result
/// names this.
#[derive(Clone, Debug)]
pub struct Returned {
    /// The function that gives it.
    pub of: Str,
    /// As the function declares it.
    pub sig: FunctionSig,
    /// The function that every `return` gives, once the body is checked.
    pub function: Option<Str>,
    /// The variables of its own which that one uses: their values are the result.
    pub carried: Vec<BindingId>,
}

/// A function that a call gives (SEMANTICS.md S48).
#[derive(Clone, Debug)]
pub struct Obtained {
    pub sig: FunctionSig,
    /// What the function called gives, in `Analysis::returned`.
    pub from: Str,
    pub call: NodeId,
    /// The function that the call is in, `""` for the entry point.
    pub caller: Str,
    /// What the functions given to the call use of the variables that can be named there.
    pub uses: Captures,
    /// The variable of the caller that holds each one carried.
    pub variables: IndexMap<BindingId, BindingId>,
}

/// The result of checking a program.
#[derive(Debug, Default)]
pub struct Analysis {
    /// In the order of the source.
    pub errors: Vec<Diagnostic>,
    /// What is no error, but surely a mistake (SEMANTICS.md S55), in the same order.
    pub warnings: Vec<Diagnostic>,
    /// The type of every checked expression.
    pub types: FxHashMap<NodeId, Type>,
    /// What each name (and each call's callee) refers to.
    pub names: FxHashMap<NodeId, Resolved>,
    /// Every binding, by [`BindingId`].
    pub bindings: Vec<Binding>,
    /// The binding each `let`, parameter, `for` and `ubind` declares.
    pub declared: FxHashMap<NodeId, BindingId>,
    pub functions: IndexMap<Str, FunctionSig>,
    pub structs: IndexMap<Str, StructInfo>,
    pub enums: IndexMap<Str, EnumInfo>,
    /// Functions that are part of a call-graph cycle (DOCS.md §7.3).
    pub recursive: FxHashSet<Str>,
    /// The parameter that each argument is for, in a call that names some. A method's
    /// `self` doesn't count (S40).
    pub arguments: FxHashMap<NodeId, Vec<usize>>,
    /// The Mindustry operation each call of one performs (MINDUSTRY.md).
    pub operations: FxHashMap<NodeId, &'static Operation>,
    /// Each link's block, by link name (MINDUSTRY.md W1), remote processors
    /// included.
    pub links: IndexMap<Str, Str>,
    /// Each exposed variable's type, by name (MINDUSTRY.md W6).
    pub exposed: IndexMap<Str, Type>,
    /// The processors that the program declares (CALLS.md C8).
    pub allocation: Option<Allocation>,
    /// Whether the program is for a world processor (MINDUSTRY.md W10).
    pub world: bool,
    /// The variables declared for each remote processor, by its name
    /// (MINDUSTRY.md W7).
    pub remotes: IndexMap<Str, IndexMap<Str, Type>>,
    /// The value of each constant (SEMANTICS.md S21), and of each number that a
    /// type parameter stands for (S29).
    pub constants: IndexMap<BindingId, Constant>,
    /// The function that prints a value, for each printed one whose type has its own
    /// (S53).
    pub shows: FxHashMap<NodeId, Str>,
    /// The variant that an expression makes, with the values it holds (S33).
    pub made: FxHashMap<NodeId, Str>,
    /// The first element of each part of an array (S42).
    pub slices: FxHashMap<NodeId, u64>,
    /// The step of each `for` loop that has one (SEMANTICS.md S23).
    pub steps: FxHashMap<NodeId, Number>,
    /// The loop that each `break` or `continue` with a label leaves or goes
    /// on with (GRAMMAR.md D22).
    pub labels: FxHashMap<NodeId, NodeId>,
    /// `let mut` of a `Unit` or `Building` without a value, which starts as
    /// `null` (SEMANTICS.md S16).
    pub null_init: FxHashSet<NodeId>,
    /// The parameter that each callee names which is a function given (S32).
    pub given: FxHashMap<NodeId, BindingId>,
    pub closures: IndexMap<NodeId, ClosureInfo>,
    /// By the name that the type of the result has (S48).
    pub returned: IndexMap<Str, Returned>,
    /// By their own names (S48).
    pub obtained: IndexMap<Str, Obtained>,
    /// The variables of others that a function is given besides its arguments, for
    /// itself or for a function it calls (S32).
    pub captures: IndexMap<Str, Captures>,
}

impl Analysis {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn binding(&self, id: BindingId) -> &Binding {
        &self.bindings[id.0]
    }

    /// The parameter that the argument `n` of `call` is for.
    pub fn parameter_of(&self, call: NodeId, n: usize) -> usize {
        self.arguments.get(&call).map_or(n, |a| a[n])
    }

    /// The binding a name refers to, if it refers to one.
    pub fn named_binding(&self, name: NodeId) -> Option<BindingId> {
        match self.names.get(&name) {
            Some(Resolved::Binding(id)) => Some(*id),
            _ => None,
        }
    }

    /// The function `name` as it is declared: the generic one, for an instance.
    pub fn declared_function<'a>(&'a self, name: &'a Str) -> &'a Str {
        let origin = self.functions.get(name).and_then(|sig| sig.origin.as_ref());
        origin.unwrap_or(name)
    }

    /// The struct `name` as it is declared: the generic one, for an instance.
    pub fn declared_struct<'a>(&'a self, name: &'a Str) -> &'a Str {
        let origin = self.structs.get(name).and_then(|s| s.origin.as_ref());
        origin.map_or(name, |origin| &origin.name)
    }

    /// What a `Vec` holds and how many fit, if `t` is one (SEMANTICS.md S31).
    pub fn vec_parts(&self, t: &Type) -> Option<(&Type, u64)> {
        let Type::Struct(name) = t else {
            return None;
        };
        let origin = self.structs.get(name)?.origin.as_ref()?;
        match &origin.args[..] {
            [TypeArgument::Type(element), TypeArgument::Number(size)] if &*origin.name == VEC => {
                Some((element, u64::try_from(*size).unwrap_or(0)))
            }
            _ => None,
        }
    }

    /// Gives the nodes from `to` on what is known of those in `from`.
    pub(super) fn copy_nodes(&mut self, to: NodeId, from: Range<u32>) {
        for id in from.clone() {
            let (old, new) = (NodeId(id), NodeId(id - from.start + to.0));
            copy(&mut self.types, old, new);
            copy(&mut self.names, old, new);
            copy(&mut self.given, old, new);
            copy(&mut self.declared, old, new);
            copy(&mut self.operations, old, new);
            copy(&mut self.steps, old, new);
            copy(&mut self.made, old, new);
            copy(&mut self.shows, old, new);
        }
    }

    /// `t` as a program writes it: a function is what it takes and gives.
    pub fn shown_type(&self, t: &Type) -> String {
        let sig = match t {
            Type::Closure(name) => self.signature(name),
            _ => None,
        };
        let Some(sig) = sig else {
            return t.to_string();
        };
        let params: Vec<String> = sig.params.iter().map(|(_, t)| t.to_string()).collect();
        let shown = format!("func({})", params.join(", "));
        match &sig.returns {
            Type::Unit => shown,
            returns => format!("{shown} -> {returns}"),
        }
    }

    /// The function `name`: the program's, or else a built-in one.
    pub fn signature(&self, name: &str) -> Option<&FunctionSig> {
        (self.functions.get(name))
            .or_else(|| self.obtained.get(name).map(|o| &o.sig))
            .or_else(|| self.returned.get(name).map(|r| &r.sig))
            .or_else(|| BUILTIN_FUNCTIONS.get(name))
    }

    /// The function that a call of `name` runs, and what it captures, as the variables
    /// where `name` is: another than `name` if a call gave it (S48).
    pub fn runs<'a>(&'a self, name: &'a Str) -> (&'a Str, Vec<(BindingId, bool)>) {
        let mut function = name;
        let mut calls = Vec::new();
        while let Some(o) = self.obtained.get(function) {
            calls.push(o);
            function = (self.returned[&o.from].function.as_ref()).expect("a function returned");
        }
        let captures = self.captures.get(function).into_iter().flatten();
        let here = captures.map(|(&id, &mutable)| {
            let id = calls
                .iter()
                .rev()
                .fold(id, |id, o| *o.variables.get(&id).unwrap_or(&id));
            (id, mutable)
        });
        (function, here.collect())
    }
}

fn copy<T: Clone>(table: &mut FxHashMap<NodeId, T>, from: NodeId, to: NodeId) {
    if let Some(found) = table.get(&from).cloned() {
        table.insert(to, found);
    }
}

/// The function that gives the number of a variant or a bool (SEMANTICS.md S25).
pub const NUMBER: &str = "number";

/// The function that copies what a reference refers to (SEMANTICS.md S24).
pub const COPY: &str = "copy";

/// Functions every program has. `print` takes any number of values of any
/// printable type, `copy` a reference to any type, which it returns, and `number`
/// a `bool` or an enum: the checker sees to them.
pub static BUILTIN_FUNCTIONS: LazyLock<IndexMap<&'static str, FunctionSig>> = LazyLock::new(|| {
    let builtin = |name: &'static str, params: &[&str], ty: Type, returns: Type| {
        let sig = FunctionSig {
            name: name.into(),
            params: params.iter().map(|&p| (p.into(), ty.clone())).collect(),
            defaults: Vec::new(),
            returns,
            node: None,
            origin: None,
        };
        (name, sig)
    };
    let any = Type::Ref {
        mutable: false,
        inner: Type::Error.into(),
    };
    [
        builtin("print", &["value"], Type::Error, Type::Unit),
        builtin(COPY, &["value"], any.clone(), Type::Error),
        builtin(NUMBER, &["value"], Type::Error, Type::Number),
        builtin("rand", &["max"], Type::Number, Type::Number),
    ]
    .into_iter()
    .chain(MATH_FUNCTIONS.map(|(name, params)| builtin(name, params, Type::Number, Type::Number)))
    .collect()
});
