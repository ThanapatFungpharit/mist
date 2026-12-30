//! What uses the things that the processor has one of: its bound unit (MINDUSTRY.md W5),
//! its draw buffer (W12) and its list of what a search found (W14).

use std::collections::BTreeSet;

use indexmap::IndexMap;

use super::closures::shown;
use super::{Checker, a};
use crate::semantics::analysis::{Binding, BindingId, BindingKind};
use crate::semantics::catalog::Operation;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Bind, Draw, Expr};
use crate::syntax::tokens::Str;

/// A call, as the unit-binding rules see it.
pub(super) struct UnitCall {
    /// `""` for the entry point.
    pub caller: Str,
    pub callee: Str,
    pub bound: Option<BindingId>,
    /// What the `draw` block around it draws on.
    pub canvas: Option<BindingId>,
    /// Whether it is in a loop over what a search found.
    pub searching: bool,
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
    /// Whether it has a `draw` block.
    draws: bool,
    /// Whether it has a search.
    searches: bool,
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
        let binding = self.open_block(expr, &b.name, Type::UnitRef);
        let outer = self.ctx.bound.replace(binding);
        self.block(&b.body, false);
        self.ctx.bound = outer;
        self.close_block(&b.name, Type::UnitRef);
        if let Some(otherwise) = &b.otherwise {
            self.block(otherwise, false);
        }
        Type::Unit
    }

    /// `draw display as d { … }` (MINDUSTRY.md W12).
    pub(super) fn draw(&mut self, expr: &Expr, d: &'a Draw) -> Type {
        let t = self.value(&d.display);
        if !t.is_lenient() && t != Type::Building {
            let message = format!("'draw' takes a display, such as display1, not {}", a(&t));
            self.error("W12", message, d.display.span);
        }
        self.ctx.draws = true;
        if let Some(canvas) = self.ctx.canvas {
            let name = &self.result.binding(canvas).name;
            let message = format!(
                "'{name}' is already drawn on here: 'draw' blocks can't be nested, as the \
                 processor has one draw buffer"
            );
            self.error("W12", message, expr.span);
        }
        let binding = self.open_block(expr, &d.name, Type::Canvas);
        let outer = self.ctx.canvas.replace(binding);
        let body = self.block(&d.body, false);
        self.ctx.canvas = outer;
        self.close_block(&d.name, Type::Canvas);
        // It always runs, unlike that of a `ubind`.
        if body == Type::Never {
            body
        } else {
            Type::Unit
        }
    }

    /// A search empties the list of the one before it (MINDUSTRY.md W14).
    pub(super) fn search(&mut self, span: Span) {
        self.ctx.searches = true;
        if self.ctx.searching {
            let message = "this search replaces what the loop around it goes over, as the \
                           processor has one list of what it found: search before the loop and \
                           keep what it needs, or go over a team's own with 'units_of' or \
                           'buildings_of'";
            self.error("W14", message, span);
        }
    }

    /// Declares the name that the block `expr` gives to what it is about.
    fn open_block(&mut self, expr: &Expr, name: &Str, ty: Type) -> BindingId {
        self.scopes.push(Default::default());
        self.declare(
            expr.id,
            Binding {
                name: name.clone(),
                ty,
                kind: BindingKind::Bound,
                mutable: false,
                declared_without_value: false,
                node: expr.id,
                span: expr.span,
            },
        )
    }

    fn close_block(&mut self, name: &Str, ty: Type) {
        self.scopes.pop();
        self.ctx.ended.insert(name.clone(), ty);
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
    /// argument must be the block's unit. Nor may anything draw inside a `draw`
    /// block but on its canvas, or search inside a loop over what a search found.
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
        let mut nested = Vec::new();
        let mut searched = Vec::new();
        // One that is given a canvas is only called while that is drawn on.
        let is_given = |name: &Str, body: &Body| {
            let is_canvas = |id: &BindingId| self.result.binding(*id).ty == Type::Canvas;
            let own = &body.params[..body.own];
            self.result.functions.contains_key(name) && own.iter().flatten().any(is_canvas)
        };
        for c in &self.unit_calls {
            let Some(callee) = bodies.get(&c.callee) else {
                continue;
            };
            if c.searching && callee.searches {
                let message = format!(
                    "{} searches, itself or through a call, which replaces what the loop around \
                     it goes over: the processor has one list of what it found",
                    shown(&c.callee)
                );
                searched.push((message, c.span));
            }
            if let Some(canvas) = c.canvas
                && callee.draws
                && !is_given(&c.callee, callee)
            {
                let message = format!(
                    "{} has a 'draw' block, itself or through a call, which can't run inside that \
                     of '{}': the processor has one draw buffer",
                    shown(&c.callee),
                    self.result.binding(canvas).name
                );
                nested.push((message, c.span));
            }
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
            if body.draws && is_given(name, body) {
                let message = format!(
                    "function '{name}' draws on the canvas it is given, so neither it nor what it \
                     calls can have a 'draw' block"
                );
                nested.push((
                    message,
                    self.body_span(sig.node.expect("a function of the program")),
                ));
            }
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
        for (message, span) in nested {
            self.error("W12", message, span);
        }
        for (message, span) in searched {
            self.error("W14", message, span);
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
                    draws: ctx.draws,
                    searches: ctx.searches,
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
    let (binds, draws, searches) = (callee.binds, callee.draws, callee.searches);
    // Inside a `ubind` block the unit is the block's, not a parameter.
    let args: Vec<BindingId> = if c.bound.is_none() {
        let controlled = callee.controls.iter();
        controlled.filter_map(|&j| callee.given(c, j)).collect()
    } else {
        Vec::new()
    };
    let caller = &mut bodies[&c.caller];
    let mut changed =
        binds && !caller.binds || draws && !caller.draws || searches && !caller.searches;
    caller.searches |= searches;
    caller.binds |= binds;
    caller.draws |= draws;
    for arg in args {
        if let Some(k) = caller.params.iter().position(|&p| p == Some(arg)) {
            changed |= caller.controls.insert(k);
        }
    }
    changed
}
