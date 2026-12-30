//! Render syntax trees as S-expressions, showing structure and grouping.
//!
//! `a + b * c` prints as `(+ a (* b c))`. Intended for tests and debugging.

use super::ast::{
    Block, Expr, ExprKind, Function, Generic, Item, ItemKind, Label, Length, MatchForm, Pattern,
    PatternKind, ProcessorEntry, ProcessorValue, Program, Stmt, StmtKind, StructField, Target,
    TopLevel, TypeArg, TypeExpr, TypeKind,
};

fn joined<T>(items: &[T], mut render: impl FnMut(&T) -> String) -> String {
    items.iter().map(|x| format!(" {}", render(x))).collect()
}

pub fn type_text(t: &TypeExpr) -> String {
    match &t.kind {
        TypeKind::Named { name, args } if args.is_empty() => name.to_string(),
        TypeKind::Named { name, args } => {
            format!("{name}{}", type_args(args))
        }
        TypeKind::Ref { inner, mutable } => {
            format!(
                "{}{}",
                if *mutable { "&mut " } else { "&" },
                type_text(inner)
            )
        }
        TypeKind::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(type_text).collect();
            format!("({})", parts.join(", "))
        }
        TypeKind::Function { params, result, .. } => {
            let params: Vec<String> = params.iter().map(type_text).collect();
            let result = result.as_ref().map(|t| format!(" -> {}", type_text(t)));
            format!("func({}){}", params.join(", "), result.unwrap_or_default())
        }
        TypeKind::Unit => "()".to_owned(),
        TypeKind::Inferred => "_".to_owned(),
    }
}

/// `(N + 1) * 2`.
fn length_text(length: &Length) -> String {
    let inner = |length: &Length| match length {
        Length::Chain(..) => format!("({})", length_text(length)),
        _ => length_text(length),
    };
    match length {
        Length::Number(n) => n.to_string(),
        Length::Name(name) => type_text(name),
        Length::Chain(first, rest) => {
            let rest = rest.iter();
            let rest = rest.map(|(op, length)| format!(" {} {}", op.text(), inner(length)));
            inner(first) + &rest.collect::<String>()
        }
    }
}

/// `<number, 8>`, or nothing.
fn type_args(args: &[TypeArg]) -> String {
    let text = |a: &TypeArg| match a {
        TypeArg::Type(t) => type_text(t),
        TypeArg::Size(n) => n.to_string(),
        TypeArg::Length(length) => length_text(length),
    };
    let args: Vec<String> = args.iter().map(text).collect();
    if args.is_empty() {
        String::new()
    } else {
        format!("<{}>", args.join(", "))
    }
}

/// `<T, const N>`, or nothing.
pub fn generics(list: &[Generic]) -> String {
    let text = |g: &Generic| {
        let bounds: Vec<&str> = g.bounds.iter().map(|(name, _)| &**name).collect();
        let word = if g.is_const { "const " } else { "" };
        let colon = if bounds.is_empty() { "" } else { ": " };
        format!("{word}{}{colon}{}", g.name, bounds.join(" + "))
    };
    let list: Vec<String> = list.iter().map(text).collect();
    if list.is_empty() {
        String::new()
    } else {
        format!("<{}>", list.join(", "))
    }
}

fn pattern(p: &Pattern) -> String {
    match &p.kind {
        PatternKind::Wildcard => "_".to_owned(),
        PatternKind::Literal(value) => expr(value),
        PatternKind::Range {
            start,
            end,
            inclusive,
        } => {
            let text = |x: &Option<Expr>| x.as_ref().map_or_else(String::new, expr);
            let dots = if *inclusive { "..=" } else { ".." };
            format!("{}{dots}{}", text(start), text(end))
        }
        PatternKind::Name { name, mutable } => {
            format!("{}{}", if *mutable { "mut " } else { "" }, expr(name))
        }
        PatternKind::Variant {
            enumeration,
            variant,
            values,
        } => {
            let values = values.as_ref().map(|values| patterns(values));
            format!("{enumeration}::{variant}{}", values.unwrap_or_default())
        }
        PatternKind::Tuple(parts) => patterns(parts),
        PatternKind::Struct {
            name,
            fields,
            is_open,
        } => {
            let fields = joined(fields, |f| format!("({} {})", f.name, pattern(&f.pattern)));
            format!(
                "(struct {name}{fields}{})",
                if *is_open { " .." } else { "" }
            )
        }
    }
}

/// `(p q)`.
fn patterns(list: &[Pattern]) -> String {
    format!("({})", joined(list, pattern).trim_start())
}

fn block(b: &Block) -> String {
    let tail = b
        .tail
        .as_ref()
        .map_or_else(String::new, |t| format!(" (tail {})", expr(t)));
    format!(
        "({}{}{tail})",
        if b.is_unsafe { "unsafe" } else { "block" },
        joined(&b.statements, stmt)
    )
}

/// A chain of binary operators, calls, field accesses and indices down its
/// first operand: each link renders as a head, its first operand, then a
/// tail.
fn chain(node: &Expr) -> String {
    let mut heads = String::new();
    let mut tails = Vec::new();
    let mut first = node;
    while let Some(next) = first.first_operand() {
        match &first.kind {
            ExprKind::Binary { op, right, .. } => {
                heads.push_str(&format!("({} ", op.text()));
                tails.push(format!(" {})", expr(right)));
            }
            ExprKind::Call { args, .. } => {
                heads.push_str("(call ");
                tails.push(format!("{})", joined(args, expr)));
            }
            ExprKind::Field { name, .. } => {
                heads.push_str("(. ");
                tails.push(format!(" {name})"));
            }
            ExprKind::Index { index, .. } => {
                heads.push_str("(index ");
                tails.push(format!(" {})", expr(index)));
            }
            _ => unreachable!("only these have a first operand"),
        }
        first = next;
    }
    tails.reverse();
    format!("{heads}{}{}", expr(first), tails.concat())
}

pub fn expr(node: &Expr) -> String {
    match &node.kind {
        ExprKind::Number(value) => value.to_string(),
        ExprKind::Str(value) => format!(
            "\"{}\"",
            value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
        ),
        ExprKind::Bool(value) => value.to_string(),
        ExprKind::Null => "null".to_owned(),
        ExprKind::Constant(name) => format!("@{name}"),
        ExprKind::Unit => "()".to_owned(),
        ExprKind::Name(name) => name.to_string(),
        ExprKind::Variant {
            enumeration,
            variant,
        } => format!("{enumeration}::{variant}"),
        ExprKind::Path(path) => {
            let own = format!("{}{}", path.name, type_args(&path.args));
            match &path.owner {
                Some((owner, args)) => format!("{owner}{}::{own}", type_args(args)),
                None => own,
            }
        }
        ExprKind::Struct { name, fields, base } => {
            let base = base.as_ref().map(|b| format!(" (.. {})", expr(b)));
            format!(
                "(struct {name}{}{})",
                joined(fields, |f| format!("({} {})", f.name, expr(&f.value))),
                base.unwrap_or_default()
            )
        }
        ExprKind::Format(parts) => format!("(format{})", joined(parts, expr)),
        ExprKind::Tuple(parts) => format!("(tuple{})", joined(parts, expr)),
        ExprKind::Array(elements) => format!("(array{})", joined(elements, expr)),
        ExprKind::ArrayRepeat { value, count } => {
            format!("(array-repeat {} {})", expr(value), expr(count))
        }
        ExprKind::Unary { op, operand } => format!("({} {})", op.text(), expr(operand)),
        ExprKind::Binary { .. }
        | ExprKind::Call { .. }
        | ExprKind::Field { .. }
        | ExprKind::Index { .. } => chain(node),
        ExprKind::Slice {
            target,
            ends: [start, end],
            is_inclusive,
        } => {
            let end_text = |e: &Option<Box<Expr>>| e.as_ref().map_or(String::new(), |e| expr(e));
            let op = if *is_inclusive { "..=" } else { ".." };
            let ends = format!("{}{op}{}", end_text(start), end_text(end));
            format!("(slice {} {ends})", expr(target))
        }
        ExprKind::Closure(c) => {
            let params = joined(&c.params, |p| format!("({} {})", p.name, type_text(&p.ty)));
            let result = c.result.as_ref().map(|t| format!(" -> {}", type_text(t)));
            format!(
                "(closure ({}){} {})",
                params.trim_start(),
                result.unwrap_or_default(),
                expr(&c.body)
            )
        }
        ExprKind::Named { name, value } => format!("({name}: {})", expr(value)),
        ExprKind::Block(b) => block(b),
        ExprKind::If(i) => {
            let otherwise = i
                .otherwise
                .as_ref()
                .map_or_else(String::new, |o| format!(" {}", expr(o)));
            format!("(if {} {}{otherwise})", expr(&i.condition), block(&i.then))
        }
        ExprKind::Bind(b) => {
            let otherwise = b
                .otherwise
                .as_ref()
                .map_or_else(String::new, |o| format!(" {}", block(o)));
            format!(
                "({} {} {} {}{otherwise})",
                if b.release { "ubind-release" } else { "ubind" },
                expr(&b.target),
                b.name,
                block(&b.body)
            )
        }
        ExprKind::Draw(d) => format!("(draw {} {} {})", expr(&d.display), d.name, block(&d.body)),
        ExprKind::While {
            label: name,
            condition,
            body,
        } => {
            format!("(while {}{} {})", label(name), expr(condition), block(body))
        }
        ExprKind::Repeat {
            label: name,
            body,
            condition,
        } => {
            format!(
                "(repeat {}{} {})",
                label(name),
                block(body),
                expr(condition)
            )
        }
        ExprKind::Loop { label: name, body } => {
            format!("(loop {}{})", label(name), block(body))
        }
        ExprKind::For(node) => {
            let index = (node.index.as_ref()).map_or_else(String::new, |i| format!("{} ", i.name));
            let step =
                (node.step.as_ref()).map_or_else(String::new, |s| format!("(step {}) ", expr(s)));
            format!(
                "(for {}{index}{} {} {step}{})",
                label(&node.label),
                node.var,
                expr(&node.iterable),
                block(&node.body)
            )
        }
        ExprKind::Match {
            scrutinee,
            arms,
            form,
        } => format!(
            "({} {}{})",
            match form {
                MatchForm::Match => "match",
                MatchForm::IfLet(_) => "if-let",
                MatchForm::WhileLet => "while-let",
            },
            expr(scrutinee),
            joined(arms, |a| {
                let patterns: Vec<String> = a.patterns.iter().map(pattern).collect();
                let guard =
                    (a.guard.as_ref()).map_or_else(String::new, |g| format!(" (if {})", expr(g)));
                format!("({}{guard} {})", patterns.join(" | "), expr(&a.body))
            })
        ),
    }
}

fn label(label: &Option<Label>) -> String {
    label
        .as_ref()
        .map_or_else(String::new, |l| format!("{}: ", l.name))
}

pub fn stmt(node: &Stmt) -> String {
    match &node.kind {
        StmtKind::Destructure(d) => {
            let ty = d.ty.as_ref().map(|t| format!(" : {}", type_text(t)));
            let otherwise = d.otherwise.as_ref().map(|b| format!(" {}", block(b)));
            format!(
                "(let {}{} = {}{})",
                pattern(&d.pattern),
                ty.unwrap_or_default(),
                expr(&d.value),
                otherwise.unwrap_or_default()
            )
        }
        StmtKind::Let(l) => {
            let mut parts = vec!["let".to_owned()];
            if l.mutable {
                parts.push("mut".to_owned());
            }
            parts.push(l.name.to_string());
            parts.extend(l.ty.as_ref().map(|t| format!(": {}", type_text(t))));
            parts.extend(l.value.as_ref().map(|v| format!("= {}", expr(v))));
            format!("({})", parts.join(" "))
        }
        StmtKind::Assign { target, op, value } => {
            format!("({} {} {})", op.text(), expr(target), expr(value))
        }
        StmtKind::AssignParts { targets, value } => {
            format!("(=(tuple{}) {})", joined(targets, target), expr(value))
        }
        StmtKind::Return(None) => "(return)".to_owned(),
        StmtKind::Return(Some(value)) => format!("(return {})", expr(value)),
        StmtKind::Break { label: to, value } => {
            let to = to.as_ref().map(|l| format!(" {}", l.name));
            let value = value.as_ref().map(|v| format!(" (value {})", expr(v)));
            format!(
                "(break{}{})",
                to.unwrap_or_default(),
                value.unwrap_or_default()
            )
        }
        StmtKind::Continue(None) => "(continue)".to_owned(),
        StmtKind::Continue(Some(to)) => format!("(continue {})", to.name),
        StmtKind::Expr { expr: e, .. } => format!("(expr {})", expr(e)),
    }
}

fn function(f: &Function) -> String {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| {
            let default = p.default.as_ref().map(|e| format!(" = {}", expr(e)));
            let ty = type_text(&p.ty);
            format!("({} {ty}{})", p.name, default.unwrap_or_default())
        })
        .collect();
    format!(
        "({}{} {}{} ({}) {} {})",
        if f.overload { "overload " } else { "" },
        f.keyword(),
        f.written_name(),
        generics(f.generics.own()),
        params.join(" "),
        f.return_type
            .as_ref()
            .map_or_else(|| "()".to_owned(), type_text),
        block(&f.body)
    )
}

fn target(target: &Target) -> String {
    match target {
        Target::Place(place) => expr(place),
        Target::Nowhere => "_".to_owned(),
        Target::Parts(_, parts) => format!("(tuple{})", joined(parts, self::target)),
    }
}

fn fields(fields: &[StructField]) -> String {
    joined(fields, |f| format!("({} {})", f.name, type_text(&f.ty)))
}

pub fn item(node: &Item) -> String {
    if node.exported {
        return format!("(export {})", declaration(&node.kind));
    }
    declaration(&node.kind)
}

fn declaration(kind: &ItemKind) -> String {
    match kind {
        ItemKind::Function(f) => function(f),
        ItemKind::Struct(s) => format!(
            "(struct {}{}{})",
            s.name,
            generics(&s.generics),
            fields(&s.fields)
        ),
        ItemKind::Enum(e) => {
            let list = e.data.as_ref().map(|d| generics(&d.generics));
            let mut values = e.data.iter().flat_map(|d| &d.fields);
            let variants = joined(&e.variants, |v| match v.number {
                Some(n) => format!("({} {n})", v.name),
                None if v.values > 0 => {
                    let values: Vec<&StructField> = values.by_ref().take(v.values).collect();
                    format!(
                        "({}{})",
                        v.name,
                        joined(&values, |f| format!(" {}", type_text(&f.ty))
                            .trim()
                            .to_owned())
                    )
                }
                None => v.name.to_string(),
            });
            format!("(enum {}{}{variants})", e.name, list.unwrap_or_default())
        }
        ItemKind::Const(c) => {
            let ty = c.ty.as_ref().map(|t| format!(" : {}", type_text(t)));
            format!(
                "(const {}{} = {})",
                c.name,
                ty.unwrap_or_default(),
                expr(&c.value)
            )
        }
        ItemKind::Trait(t) => format!("(trait {}{})", t.name, joined(&t.members, item)),
        ItemKind::Alias(a) => {
            let list = generics(&a.generics);
            format!("(type {}{list} {})", a.name, type_text(&a.ty))
        }
        ItemKind::Impl(i) => {
            let list = generics(&i.generics);
            let of = i.of.as_ref().map(|(name, _)| format!("{name} for "));
            let of = of.unwrap_or_default();
            format!("(impl {of}{}{list}{})", i.name, joined(&i.members, item))
        }
        ItemKind::Import(i) => {
            let is_other = i.path.rsplit('/').next() != Some(&*i.name);
            let name = is_other.then(|| format!(" as {}", i.name));
            format!("(import {}{})", i.path, name.unwrap_or_default())
        }
        ItemKind::Link(l) => format!("(link {} {})", l.name, l.block),
        ItemKind::Expose(e) => format!("(expose {} {})", e.name, type_text(&e.ty)),
        ItemKind::Remote(r) => format!("(remote {} {}{})", r.name, r.block, fields(&r.fields)),
        ItemKind::Processors(p) => {
            let entry = |e: &ProcessorEntry| match &e.value {
                ProcessorValue::Kind(kind) => format!("({} {kind})", e.name),
                ProcessorValue::Count(n) => format!("({} {n})", e.name),
            };
            format!("(processors{})", joined(&p.entries, entry))
        }
    }
}

pub fn program(node: &Program) -> String {
    let body = node.body.iter().map(|n| match n {
        TopLevel::Item(i) => item(i),
        TopLevel::Stmt(s) => stmt(s),
    });
    body.collect::<Vec<_>>().join("\n")
}
