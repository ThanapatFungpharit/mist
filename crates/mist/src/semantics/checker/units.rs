//! Unit binding (MINDUSTRY.md W5).

use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::{Checker, a};
use crate::semantics::analysis::{Binding, BindingId, BindingKind};
use crate::semantics::catalog::Operation;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Bind, Expr, Function, ItemKind};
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
    params: Vec<Option<BindingId>>,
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
                if let Some(id) = id
                    && self.result.binding(id).kind == BindingKind::Param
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
                        "'{}' binds a unit, which would replace '{}', bound here",
                        c.callee,
                        self.result.binding(bound).name
                    ),
                    c.span,
                ));
            }
            for &j in &callee.controls {
                let arg = c.args.get(j).copied().flatten();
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
                        "'{}' controls its unit '{}': call it inside 'ubind … as u {{ … }}' and \
                         pass 'u'",
                        c.callee,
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
                    self.item_span(sig.node.expect("a function of the program")),
                ));
            }
        }
        for (message, span) in errors {
            self.error("W5", message, span);
        }
    }

    fn unit_summaries(&self) -> IndexMap<Str, Body> {
        let mut params: IndexMap<&Str, Vec<Option<BindingId>>> = IndexMap::new();
        for item in self.program.items() {
            if let ItemKind::Function(Function {
                name, params: ps, ..
            }) = &item.kind
                && self.result.functions.get(name).and_then(|sig| sig.node) == Some(item.id)
            {
                let ids = ps.iter().map(|p| self.result.declared.get(&p.id).copied());
                params.insert(name, ids.collect());
            }
        }
        self.unit_bodies
            .iter()
            .map(|(name, ctx)| {
                let params = params.swap_remove(name).unwrap_or_default();
                let controls = (0..params.len())
                    .filter(|&k| params[k].is_some_and(|p| ctx.controls.contains(&p)))
                    .collect();
                let body = Body {
                    params,
                    binds: ctx.binds,
                    controls,
                };
                (name.clone(), body)
            })
            .collect()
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
        controlled
            .filter_map(|&j| c.args.get(j).copied().flatten())
            .collect()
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
