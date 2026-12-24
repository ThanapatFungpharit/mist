//! The leaves of a type: the scalars and arrays its values are made of (I3,
//! I4).

use std::rc::Rc;

use rustc_hash::FxHashMap;

use crate::intern::Name;
use crate::ir::Scalar;
use crate::semantics::{Analysis, Type};

/// Field names from the root value to a leaf. The paths of nested structs
/// share their ends: structs may nest as deep as their declarations go
/// (GRAMMAR.md D16).
#[derive(Clone, Default)]
pub struct Path(Option<Rc<Step>>);

struct Step {
    field: Name,
    rest: Path,
}

impl Path {
    /// This path, from a value that has its root as `field`.
    fn under(&self, field: Name) -> Path {
        Path(Some(Rc::new(Step {
            field,
            rest: self.clone(),
        })))
    }

    /// The rest of the path, if `field` is its first name.
    pub fn enter(&self, field: &str) -> Option<Path> {
        let step = self.0.as_ref()?;
        (step.field == field).then(|| step.rest.clone())
    }

    /// `name.a.b`, for the path `a.b` of the variable `name`.
    pub fn hint(&self, name: &str) -> Name {
        let mut text = name.to_owned();
        let mut path = self;
        while let Some(step) = &path.0 {
            text.push('.');
            text.push_str(&step.field);
            path = &step.rest;
        }
        Name::new(text)
    }
}

/// One scalar or array a value of some type is made of.
#[derive(Clone)]
pub struct Leaf {
    pub path: Path,
    /// The scalar type, or the element type of an array leaf.
    pub ty: Scalar,
    /// Empty for a scalar leaf.
    pub dims: Vec<u64>,
}

impl Leaf {
    pub fn is_array(&self) -> bool {
        !self.dims.is_empty()
    }
}

/// The leaves of every type asked for so far, in declaration order.
pub struct LeafTable<'a> {
    analysis: &'a Analysis,
    known: FxHashMap<Type, Rc<[Leaf]>>,
}

impl<'a> LeafTable<'a> {
    pub fn new(analysis: &'a Analysis) -> Self {
        LeafTable {
            analysis,
            known: FxHashMap::default(),
        }
    }

    /// The types inside `ty` are visited with a stack of their own, not by
    /// recursion.
    pub fn of(&mut self, ty: &Type) -> Rc<[Leaf]> {
        let mut stack = vec![ty.clone()];
        while let Some(t) = stack.last() {
            if self.known.contains_key(t) {
                stack.pop();
                continue;
            }
            let missing: Vec<Type> = self
                .parts(t)
                .filter(|p| !self.known.contains_key(*p))
                .cloned()
                .collect();
            if missing.is_empty() {
                let leaves = self.combine(t);
                self.known.insert(stack.pop().expect("a type"), leaves);
            } else {
                stack.extend(missing);
            }
        }
        self.known[ty].clone()
    }

    /// The types a value of type `t` is made of, one level down.
    fn parts<'t>(&self, t: &'t Type) -> Box<dyn Iterator<Item = &'t Type> + 't>
    where
        'a: 't,
    {
        match t {
            Type::Ref { inner, .. } => Box::new(std::iter::once(&**inner)),
            Type::Struct(name) => Box::new(self.analysis.structs[name].fields.values()),
            Type::Array(element, _) => Box::new(std::iter::once(&**element)),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// The leaves of `t`, from those of its parts.
    fn combine(&self, t: &Type) -> Rc<[Leaf]> {
        match t {
            Type::Ref { inner, .. } => self.known[&**inner].clone(),
            Type::Struct(name) => self.analysis.structs[name]
                .fields
                .iter()
                .flat_map(|(field, ty)| {
                    let field = Name::new(&**field);
                    self.known[ty].iter().map(move |leaf| Leaf {
                        path: leaf.path.under(field),
                        ..leaf.clone()
                    })
                })
                .collect(),
            Type::Array(element, size) => self.known[&**element]
                .iter()
                .map(|leaf| Leaf {
                    dims: std::iter::once(size).chain(&leaf.dims).copied().collect(),
                    ..leaf.clone()
                })
                .collect(),
            scalar => Scalar::of(scalar)
                .map(|ty| Leaf {
                    path: Path::default(),
                    ty,
                    dims: Vec::new(),
                })
                .into_iter()
                .collect(),
        }
    }
}
