//! What the names that `type` declares stand for (GRAMMAR.md D42).
//!
//! An alias may be of another file, so the files are parsed once to find them all, and
//! again with what they mean: the parser then puts the type in the place of the name, and
//! nothing after it knows of aliases.

use indexmap::{IndexMap, IndexSet};

use super::ast::{Alias, Generic, Item, ItemKind, Length, Program, TypeArg, TypeExpr, TypeKind};
use super::parser::MAX_EXPRESSION_DEPTH;
use super::tokens::Str;
use crate::source::{Diagnostic, Span};

/// The most types that one may be written with, once aliases are replaced. Each may name
/// another twice, which doubles it every time.
const LARGEST: usize = 1_000;

/// Every alias of a program, by its full name.
#[derive(Debug, Default)]
pub struct Aliases(IndexMap<Str, Meaning>);

#[derive(Debug)]
struct Meaning {
    generics: Vec<Generic>,
    /// Without aliases.
    ty: TypeExpr,
}

impl Aliases {
    /// Those that `program` declares, and what is wrong with them. A wrong use of one in
    /// another is up to the parser.
    pub fn of(program: &Program) -> (Aliases, Vec<Diagnostic>) {
        let mut declared: IndexMap<&str, (&Item, &Alias)> = IndexMap::new();
        let mut constants = IndexSet::new();
        for item in program.items() {
            match &item.kind {
                ItemKind::Alias(a) => {
                    declared.entry(&a.name).or_insert((item, a));
                }
                ItemKind::Const(c) => {
                    constants.insert((item.span.file, &*c.name));
                }
                _ => {}
            }
        }
        let mut search = Search {
            program,
            declared,
            constants,
            found: Aliases::default(),
            open: IndexSet::new(),
            problems: IndexMap::new(),
        };
        for n in 0..search.declared.len() {
            let name = *search.declared.get_index(n).expect("one of them").0;
            search.settle(name);
        }
        (search.found, search.problems.into_values().collect())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn is_generic(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|m| !m.generics.is_empty())
    }

    /// The type that the alias `name` stands for, with its type parameters.
    pub fn declared(&self, name: &str) -> &TypeExpr {
        &self.0[name].ty
    }

    /// The name of the type that the alias `name` stands for, if it has one.
    pub fn named(&self, name: &str) -> Option<&Str> {
        match &self.0.get(name)?.ty.kind {
            TypeKind::Named { name, .. } => Some(name),
            _ => None,
        }
    }

    /// The type that `name<args>`, written at `at`, stands for.
    pub fn applied(&self, name: &str, args: &[TypeArg], at: Span) -> Result<TypeExpr, Diagnostic> {
        let Meaning { generics, ty } = &self.0[name];
        let wrong = |message: String| Err(Diagnostic::new("D42", message, at));
        if generics.is_empty() && !args.is_empty() {
            return wrong(format!("'{name}' does not take type arguments"));
        }
        if generics.len() != args.len() {
            let names: Vec<&str> = generics.iter().map(|g| &*g.name).collect();
            return wrong(format!(
                "'{name}<{}>' takes {} type argument(s), but {} were given",
                names.join(", "),
                generics.len(),
                args.len()
            ));
        }
        for (g, arg) in generics.iter().zip(args) {
            let n = match arg {
                TypeArg::Size(n) => n.to_string(),
                TypeArg::Length(_) => "a number".to_owned(),
                TypeArg::Type(_) => continue,
            };
            if !g.is_const {
                let g = &g.name;
                return wrong(format!("'{g}' of '{name}' stands for a type, not for {n}"));
            }
        }
        let given = |name: &str| {
            let n = generics.iter().position(|g| *g.name == *name)?;
            Some(&args[n])
        };
        let ty = replaced(ty, &given, at);
        if is_too_large(&ty) {
            return wrong(format!("'{name}' stands for a type that is too large"));
        }
        Ok(ty)
    }
}

/// `ty` at `at`, with what is `given` for its type parameters.
pub fn replaced<'g>(
    ty: &TypeExpr,
    given: &impl Fn(&str) -> Option<&'g TypeArg>,
    at: Span,
) -> TypeExpr {
    let inner = |t: &TypeExpr| replaced(t, given, at);
    let kind = match &ty.kind {
        TypeKind::Named { name, args } => {
            if let (true, Some(TypeArg::Type(t))) = (args.is_empty(), given(name)) {
                return t.clone();
            }
            let args =
                args.iter().map(|arg| match arg {
                    TypeArg::Type(t) => match &t.kind {
                        TypeKind::Named { name, args } if args.is_empty() => given(name)
                            .cloned()
                            .unwrap_or_else(|| TypeArg::Type(inner(t))),
                        _ => TypeArg::Type(inner(t)),
                    },
                    TypeArg::Size(n) => TypeArg::Size(*n),
                    TypeArg::Length(length) => TypeArg::Length(length.renamed(&mut |t| {
                        match &t.kind {
                            TypeKind::Named { name, args } if args.is_empty() => given(name)
                                .map_or_else(|| Length::Name(inner(t)), |arg| arg.clone().into()),
                            _ => Length::Name(inner(t)),
                        }
                    })),
                });
            TypeKind::Named {
                name: name.clone(),
                args: args.collect(),
            }
        }
        kind => with_inner(kind, inner),
    };
    TypeExpr { span: at, kind }
}

/// `kind`, one without a name, with each type in it replaced.
fn with_inner<'t>(
    kind: &'t TypeKind,
    mut replace: impl FnMut(&'t TypeExpr) -> TypeExpr,
) -> TypeKind {
    match kind {
        TypeKind::Ref { inner, mutable } => TypeKind::Ref {
            inner: Box::new(replace(inner)),
            mutable: *mutable,
        },
        TypeKind::Tuple(parts) => TypeKind::Tuple(parts.iter().map(replace).collect()),
        TypeKind::Function {
            name,
            params,
            result,
        } => TypeKind::Function {
            name: name.clone(),
            params: params.iter().map(&mut replace).collect(),
            result: result.as_ref().map(|t| Box::new(replace(t))),
        },
        kind => kind.clone(),
    }
}

/// How many parts a length has, `None` if it nests too deeply from `depth` on.
fn size_of(length: &Length, depth: usize) -> Option<usize> {
    let Length::Chain(first, rest) = length else {
        return Some(1);
    };
    if depth > MAX_EXPRESSION_DEPTH {
        return None;
    }
    let mut size = size_of(first, depth + 1)?;
    for (_, part) in rest {
        size += size_of(part, depth + 1)?;
    }
    Some(size)
}

fn is_too_large(ty: &TypeExpr) -> bool {
    let mut count = 0;
    let mut left = vec![(ty, 1)];
    while let Some((t, depth)) = left.pop() {
        count += 1;
        if count > LARGEST || depth > MAX_EXPRESSION_DEPTH {
            return true;
        }
        match &t.kind {
            TypeKind::Named { args, .. } => {
                for arg in args {
                    match arg {
                        TypeArg::Type(t) => left.push((t, depth + 1)),
                        TypeArg::Size(_) => {}
                        TypeArg::Length(length) => {
                            let Some(size) = size_of(length, depth + 1) else {
                                return true;
                            };
                            count += size;
                        }
                    }
                }
            }
            TypeKind::Ref { inner, .. } => left.push((inner, depth + 1)),
            TypeKind::Tuple(parts) => left.extend(parts.iter().map(|t| (t, depth + 1))),
            _ => {}
        }
    }
    false
}

struct Search<'a> {
    program: &'a Program,
    declared: IndexMap<&'a str, (&'a Item, &'a Alias)>,
    /// The constants of each file, which another names in full.
    constants: IndexSet<(u32, &'a str)>,
    found: Aliases,
    /// Those that wait for the one being settled.
    open: IndexSet<&'a str>,
    problems: IndexMap<&'a str, Diagnostic>,
}

impl<'a> Search<'a> {
    fn settle(&mut self, name: &'a str) {
        if self.found.contains(name) {
            return;
        }
        let (item, alias) = self.declared[name];
        let problem = if self.open.contains(name) {
            format!("type '{name}' stands for itself")
        } else if self.open.len() >= MAX_EXPRESSION_DEPTH {
            format!("too many types stand for one another before '{name}'")
        } else {
            self.open.insert(name);
            let ty = self.expanded(&alias.ty, item.span.file, &alias.generics);
            self.open.pop();
            let generics = alias.generics.clone();
            self.found.0.insert(name.into(), Meaning { generics, ty });
            return;
        };
        let problem = Diagnostic::new("D42", problem, item.span);
        self.problems.entry(name).or_insert(problem);
    }

    /// The type argument `ty`, which may be the name of a constant.
    fn argument(&mut self, ty: &'a TypeExpr, file: u32, generics: &[Generic]) -> TypeExpr {
        let mut ty = self.expanded(ty, file, generics);
        self.name_constant(&mut ty, file, generics);
        ty
    }

    /// Gives `ty` the name that it has in the whole program, if it is a constant of `file`.
    fn name_constant(&self, ty: &mut TypeExpr, file: u32, generics: &[Generic]) {
        if let TypeKind::Named { name, args } = &mut ty.kind
            && args.is_empty()
            && !generics.iter().any(|g| g.name == *name)
            && self.constants.contains(&(file, &**name))
        {
            *name = self.program.files[file as usize].full(name);
        }
    }

    /// `ty`, written in `file`, without aliases.
    fn expanded(&mut self, ty: &'a TypeExpr, file: u32, generics: &[Generic]) -> TypeExpr {
        let is_open = |name: &str| generics.iter().any(|g| *g.name == *name);
        let kind = match &ty.kind {
            TypeKind::Named { name, args } => {
                let mut own = Vec::new();
                for arg in args {
                    own.push(match arg {
                        TypeArg::Size(n) => TypeArg::Size(*n),
                        TypeArg::Type(t) => TypeArg::Type(self.argument(t, file, generics)),
                        TypeArg::Length(length) => {
                            // A name in it is a constant, or an enum: no alias to expand.
                            TypeArg::Length(length.renamed(&mut |t| {
                                let mut t = t.clone();
                                self.name_constant(&mut t, file, generics);
                                Length::Name(t)
                            }))
                        }
                    });
                }
                let alias = self.declared.get_key_value(&**name).map(|(name, _)| *name);
                if let Some(alias) = alias.filter(|name| !is_open(name)) {
                    self.settle(alias);
                    let is_known = self.found.contains(alias);
                    let meant = is_known.then(|| self.found.applied(alias, &own, ty.span).ok());
                    return meant.flatten().unwrap_or(TypeExpr {
                        span: ty.span,
                        kind: TypeKind::Inferred, // reported already, or by the parser
                    });
                }
                TypeKind::Named {
                    name: name.clone(),
                    args: own,
                }
            }
            kind => with_inner(kind, |t| self.expanded(t, file, generics)),
        };
        TypeExpr {
            span: ty.span,
            kind,
        }
    }
}
