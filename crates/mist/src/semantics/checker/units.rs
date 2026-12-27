//! Unit binding (MINDUSTRY.md W5).

use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::closures::shown;
use super::{Checker, a};
use crate::semantics::analysis::{Binding, BindingId, BindingKind};
use crate::semantics::catalog::Operation;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Bind, Expr};
use crate::syntax::tokens::Str;

/// A call, as the unit-binding rules see it.
pub(super) struct UnitCall {
    /// `""` for the entry point.
    pub caller: Str,
    pub callee: Str,
    pub bound: Option<BindingId>,
    /// The binding each argument names, if it is just a name.
    pub args: Vec<Option<BindingId>>,
    pub span: Span,
}

/// What a body does with units, itself or through the functions it calls.
struct Body {
    /// Its parameters, then what it captures (S32).
    params: Vec<Option<BindingId>>,
    /// How many are parameters.
    own: usize,
    /// Whether it has a `ubind` block.
    binds: bool,
    /// The parameters it uses as its bound unit, by position.
    controls: BTreeSet<usize>,
}

impl<'a> Checker<'a> {
    pub(super) fn bind_unit(&mut self, expr: &Expr, b: &'a Bind) -> Type {
        let t = self.value(&b.target);
        if !t.is_lenient() && !matches!(t, Type::UnitType | Type::UnitRef) {
            self.error(
                "W5",
                format!(
                    "'ubind' takes a unit type, such as @poly, or a unit, not {}",
                    a(&t)
                ),
                b.target.span,
            );
        }
        self.ctx.binds = true;
        if let Some(bound) = self.ctx.bound {
            let name = &self.result.binding(bound).name;
            let message = format!("'{name}' is already bound here: 'ubind' blocks can't be nested");
            self.error("W5", message, expr.span);
        }
        self.scopes.push(Default::default());
        let binding = self.declare(
            expr.id,
            Binding {
                name: b.name.clone(),
                ty: Type::UnitRef,
                kind: BindingKind::Bound,
                mutable: false,
                declared_without_value: false,
                node: expr.id,
                span: expr.span,
            },
        );
        let outer = self.ctx.bound.replace(binding);
        self.block(&b.body, false);
        self.scopes.pop();
        self.ctx.bound = outer;
        self.ctx.unbound.insert(b.name.clone());
        if let Some(otherwise) = &b.otherwise {
            self.block(otherwise, false);
        }
        Type::Unit
    }

    /// A method that controls a unit needs it bound.
    pub(super) fn controlled(&mut self, receiver: &Expr, op: &Operation) {
        let id = self.result.named_binding(receiver.id);
        let wanted = match self.ctx.bound {
            Some(bound) if id == Some(bound) => return,
            Some(bound) => format!(
                "'{}' is the bound unit here",
                self.result.binding(bound).name
            ),
            None => {
                // A closure is called where the unit it captures is bound.
                let kind = id.map(|id| self.result.binding(id).kind);
                let is_captured = id.is_some_and(|id| self.ctx.captures.contains_key(&id));
                if let Some(id) = id
                    && (kind == Some(BindingKind::Param)
                        || kind == Some(BindingKind::Bound) && is_captured)
                {
                    self.ctx.controls.insert(id);
                    return;
                }
                "no unit is bound here".to_owned()
            }
        };
        self.error(
            "W5",
            format!(
                "'{}' controls a unit, and {wanted}: write it inside 'ubind … as u {{ … }}' on \
                 'u'",
                op.method()
            ),
            receiver.span,
        );
    }

    /// A function binds if it, or a function it calls, has a `ubind` block.
    /// It controls a parameter if it uses it as its bound unit, itself or
    /// through a call. Inside a block, nothing may bind; a controlled
    /// argument must be the block's unit.
    pub(super) fn check_unit_binding(&mut self) {
        let mut bodies = self.unit_summaries();
        for c in &mut self.unit_calls {
            if self.result.obtained.contains_key(&c.callee) {
                c.callee = self.result.runs(&c.callee).0.clone();
            }
        }
        let mut changed = true;
        while changed {
            changed = false;
            for call in &self.unit_calls {
                changed |= pass_up(&mut bodies, call);
            }
        }

        let mut errors = Vec::new();
        for c in &self.unit_calls {
            let Some(callee) = bodies.get(&c.callee) else {
                continue;
            };
            if let Some(bound) = c.bound
                && callee.binds
            {
                errors.push((
                    format!(
                        "{} binds a unit, which would replace '{}', bound here",
                        shown(&c.callee),
                        self.result.binding(bound).name
                    ),
                    c.span,
                ));
            }
            for &j in &callee.controls {
                let arg = callee.given(c, j);
                let passes = match c.bound {
                    Some(bound) => arg == Some(bound),
                    None => arg.is_some() && bodies[&c.caller].params.contains(&arg),
                };
                if passes {
                    continue;
                }
                let param = callee.params[j].expect("a controlled parameter is bound");
                errors.push((
                    format!(
                        "{} controls its unit '{}': call it inside 'ubind … as u {{ … }}' and \
                         pass 'u'",
                        shown(&c.callee),
                        self.result.binding(param).name
                    ),
                    c.span,
                ));
            }
        }
        for (name, sig) in &self.result.functions {
            let body = &bodies[name];
            if body.binds && !body.controls.is_empty() {
                errors.push((
                    format!(
                        "function '{name}' controls the unit it is given, so it can't bind a \
                         unit itself"
                    ),
                    self.body_span(sig.node.expect("a function of the program")),
                ));
            }
        }
        for (message, span) in errors {
            self.error("W5", message, span);
        }
    }

    fn unit_summaries(&self) -> IndexMap<Str, Body> {
        let mut params: IndexMap<&Str, Vec<Option<BindingId>>> = IndexMap::new();
        for (item, f) in self.program.functions() {
            let name = &f.name;
            if self.result.functions.get(name).and_then(|sig| sig.node) == Some(item.id) {
                let ids = f
                    .params
                    .iter()
                    .map(|p| self.result.declared.get(&p.id).copied());
                params.insert(name, ids.collect());
            }
        }
        for c in self.result.closures.values() {
            params.insert(&c.name, c.params.iter().copied().map(Some).collect());
        }
        self.unit_bodies
            .iter()
            .map(|(name, ctx)| {
                let mut params = params.swap_remove(name).unwrap_or_default();
                let own = params.len();
                let captures = self.result.captures.get(name);
                params.extend(captures.into_iter().flatten().map(|(id, _)| Some(*id)));
                let controls = (0..params.len())
                    .filter(|&k| params[k].is_some_and(|p| ctx.controls.contains(&p)))
                    .collect();
                let body = Body {
                    params,
                    own,
                    binds: ctx.binds,
                    controls,
                };
                (name.clone(), body)
            })
            .collect()
    }
}

impl Body {
    /// What the call `c` gives for the parameter or the capture `j`.
    fn given(&self, c: &UnitCall, j: usize) -> Option<BindingId> {
        if j < self.own {
            return c.args.get(j).copied().flatten();
        }
        self.params[j]
    }
}

/// What a call makes its caller do. Whether that is new.
fn pass_up(bodies: &mut IndexMap<Str, Body>, c: &UnitCall) -> bool {
    let Some(callee) = bodies.get(&c.callee) else {
        return false;
    };
    let binds = callee.binds;
    // Inside a `ubind` block the unit is the block's, not a parameter.
    let args: Vec<BindingId> = if c.bound.is_none() {
        let controlled = callee.controls.iter();
        controlled.filter_map(|&j| callee.given(c, j)).collect()
    } else {
        Vec::new()
    };
    let caller = &mut bodies[&c.caller];
    let mut changed = binds && !caller.binds;
    caller.binds |= binds;
    for arg in args {
        if let Some(k) = caller.params.iter().position(|&p| p == Some(arg)) {
            changed |= caller.controls.insert(k);
        }
    }
    changed
}
