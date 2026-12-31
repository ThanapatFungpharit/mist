//! The Mist that describes a name: declarations, as hover shows them.

use mist::semantics::analysis::{BUILTIN_FUNCTIONS, COPY, Default, FunctionSig, NUMBER};
use mist::semantics::catalog::{self, BUILTIN_ENUMS, BUILTIN_STRUCTS, Operation};
use mist::semantics::constants::Constant;
use mist::semantics::layers::{Layers, Viewer};
use mist::semantics::{Analysis, Type};
use mist::syntax::ast::{
    Function, Item, ItemKind, NodeId, Param, Program, SELF, Trait, TypeKind, member_path,
    shown_name,
};
use mist::syntax::parser::{MAP, OPTION, RANGE, RESULT, VEC};
use mist::syntax::printer;
use mist::syntax::tokens::Str;

use crate::descriptions;
use crate::document::Document;

/// The type of `sensor(@type)`: a building's or a unit's (MINDUSTRY.md W3).
pub const SENSED_TYPE: &str = "Block or UnitType";

/// A function's declaration, and each of its parameters.
pub struct Declaration {
    pub label: String,
    pub parameters: Vec<String>,
}

fn arrow(t: &Type) -> String {
    match t {
        Type::Unit => String::new(),
        t => format!(" -> {t}"),
    }
}

pub fn operation(op: &Operation) -> Declaration {
    let sensor = op.method() == "sensor";
    let parameters: Vec<String> = if sensor {
        // The table's parameter type stands for any of these (MINDUSTRY.md W3).
        let what = match op.name {
            "Content.sensor" => "what: Property | Item",
            _ => "what: Property | Item | Liquid | UnitType | Block",
        };
        vec![what.to_owned()]
    } else {
        let types = |types: &[Type]| {
            let names: Vec<String> = types.iter().map(Type::to_string).collect();
            names.join(" | ")
        };
        let needed = op.params.len() - op.optional;
        let params = op.params.iter().enumerate();
        params
            .map(|(k, (n, t))| match &t[..] {
                // Whatever `print` takes (MINDUSTRY.md W13).
                [] => (*n).to_owned(),
                _ if k >= needed => format!("{n}: {} = null", types(t)),
                _ => format!("{n}: {}", types(t)),
            })
            .collect()
    };
    // `sensor`'s type depends on its argument (MINDUSTRY.md W3).
    let returns = if sensor {
        String::new()
    } else if op.is_walked_only() {
        // What a loop over it gives (MINDUSTRY.md W14).
        let (_, item) = op.walk().expect("what a loop goes over");
        format!(" -> each {}", item.returns)
    } else {
        arrow(&op.returns)
    };
    let name = match op.receiver {
        Some(_) => op.name.to_owned(),
        None => op.path(),
    };
    Declaration {
        label: format!("{name}({}){returns}", parameters.join(", ")),
        parameters,
    }
}

pub fn operation_doc(op: &Operation) -> String {
    descriptions::shown(descriptions::FUNCTIONS, op.name)
}

/// The parameter that stands for any number of further ones.
pub const MORE: &str = "...";

/// The declaration of a function of the program, which `document` shows: of a generic one
/// as it is written, as its types depend on the call.
pub(crate) fn declaration(
    document: &Document,
    analysis: &Analysis,
    f: &Function,
) -> Option<Declaration> {
    if f.generics.params.is_empty() {
        return Some(function(analysis.functions.get(&f.name)?, Some(f)));
    }
    let written = |p: &Param| {
        let is_mutable = matches!(p.ty.kind, TypeKind::Ref { mutable: true, .. });
        match &p.ty.kind {
            TypeKind::Ref { .. } if &*p.name == SELF && is_mutable => format!("&mut {SELF}"),
            TypeKind::Ref { .. } if &*p.name == SELF => format!("&{SELF}"),
            _ if &*p.name == SELF => SELF.to_owned(),
            _ => {
                let default = p.default.as_ref();
                let default = default.map(|e| format!(" = {}", document.code(e.span)));
                let default = default.unwrap_or_default();
                let name = shown_name(&p.name);
                format!("{name}: {}{default}", printer::type_text(&p.ty))
            }
        }
    };
    let parameters: Vec<String> = f.params.iter().map(written).collect();
    let returns = f.return_type.as_ref().map(printer::type_text);
    let name = match &f.owner {
        Some(owner) => {
            let outer = printer::generics(&f.generics.params[..f.generics.outer]);
            format!("{owner}{outer}::{}", f.written_name())
        }
        None => f.name.to_string(),
    };
    Some(Declaration {
        label: format!(
            "{} {name}{}({}){}",
            f.keyword(),
            printer::generics(f.generics.own()),
            parameters.join(", "),
            returns.map(|t| format!(" -> {t}")).unwrap_or_default()
        ),
        parameters,
    })
}

/// A function's declaration, given its node if the program declares it.
pub fn function(sig: &FunctionSig, node: Option<&Function>) -> Declaration {
    // The built-in functions that take any type.
    let any = match &*sig.name {
        _ if sig.node.is_some() => None,
        "print" => Some(("func print(value, ...)", vec!["value", MORE])),
        NUMBER => Some((
            "func number(value: bool | enum) -> number",
            vec!["value: bool | enum"],
        )),
        COPY => Some(("func copy(value: &T) -> T", vec!["value: &T"])),
        _ => None,
    };
    if let Some((label, parameters)) = any {
        return Declaration {
            label: label.to_owned(),
            parameters: parameters.into_iter().map(str::to_owned).collect(),
        };
    }
    let written = |(name, t): &(Str, Type)| match t {
        // As `self` is declared (GRAMMAR.md D24).
        Type::Ref { mutable, .. } if &**name == SELF => {
            format!("&{}{SELF}", if *mutable { "mut " } else { "" })
        }
        _ if &**name == SELF => SELF.to_owned(),
        _ => format!("{}: {t}", shown_name(name)),
    };
    let defaults = (0..sig.params.len()).map(|k| match sig.default_of(k) {
        Some(default) => format!(" = {}", value(default)),
        None => String::new(),
    });
    let parameters: Vec<String> = (sig.params.iter().zip(defaults))
        .map(|(param, default)| written(param) + &default)
        .collect();
    let name = match node.and_then(|f| Some((f.owner.as_ref()?, f))) {
        Some((owner, f)) => member_path(owner, f.written_name()),
        None => sig.name.clone(),
    };
    let written = node.and_then(|f| f.return_type.as_ref());
    let returns = match (&sig.returns, written) {
        (Type::Closure(_), Some(t)) => format!(" -> {}", printer::type_text(t)),
        (t, _) => arrow(t),
    };
    Declaration {
        label: format!(
            "{} {name}({}){}",
            node.map_or("func", Function::keyword),
            parameters.join(", "),
            returns
        ),
        parameters,
    }
}

/// A default, as it could be written.
fn value(default: &Default) -> String {
    match default {
        Default::Constant(value) => constant(value),
        Default::Null => "null".to_owned(),
        Default::Wrong => "?".to_owned(),
    }
}

fn constant(value: &Constant) -> String {
    let list = |values: &[Constant]| values.iter().map(constant).collect::<Vec<_>>().join(", ");
    match value {
        Constant::Number(n) => n.to_string(),
        Constant::Bool(b) => b.to_string(),
        Constant::Str(s) => format!("{s:?}"),
        Constant::Content(name) => format!("@{name}"),
        Constant::Variant {
            enumeration,
            variant,
        } => format!("{enumeration}::{variant}"),
        Constant::Array(elements) => format!("[{}]", list(elements)),
        Constant::Struct { name, fields } if name.is_empty() => {
            let parts: Vec<String> = fields.iter().map(|(_, x)| constant(x)).collect();
            format!("({})", parts.join(", "))
        }
        Constant::Struct { name, fields } => {
            let parts = fields.iter().map(|(n, x)| format!("{n}: {}", constant(x)));
            format!("{name} {{ {} }}", parts.collect::<Vec<_>>().join(", "))
        }
        Constant::Made {
            enumeration,
            variant,
            values,
        } if values.is_empty() => format!("{enumeration}::{variant}"),
        Constant::Made {
            enumeration,
            variant,
            values,
        } => format!("{enumeration}::{variant}({})", list(values)),
    }
}

/// Whether a function is called on a value, `v.f()` (SEMANTICS.md S26).
pub fn is_method(f: &Function) -> bool {
    f.params.first().is_some_and(|p| &*p.name == SELF)
}

/// A method as it is called: its declaration without `self` among the
/// parameters to write.
pub fn method(mut declaration: Declaration) -> Declaration {
    declaration.parameters.remove(0);
    declaration
}

/// The functions that a trait has, by name.
pub fn trait_functions(t: &Trait) -> Vec<String> {
    let functions = t.members.iter().filter_map(|item| match &item.kind {
        ItemKind::Function(f) => Some(format!("{} {}", f.keyword(), f.written_name())),
        _ => None,
    });
    functions.collect()
}

/// The functions that the program declares, but for those whose name is taken.
pub fn functions<'a>(
    program: &'a Program,
    analysis: &'a Analysis,
) -> impl Iterator<Item = (&'a Item, &'a Function)> {
    let functions = program.items().filter_map(|item| match &item.kind {
        ItemKind::Function(f) => Some((item, f)),
        _ => None,
    });
    functions.filter(|(item, f)| {
        let sig = analysis.functions.get(&f.name);
        !f.generics.params.is_empty() || sig.is_some_and(|sig| sig.node == Some(item.id))
    })
}

/// The functions `path` that the program's own file sees, the one added last first
/// (SEMANTICS.md S52).
pub fn seen<'a>(
    program: &'a Program,
    analysis: &'a Analysis,
    path: &str,
) -> Vec<(&'a Item, &'a Function)> {
    let all = path.rsplit_once("::").map(|(owner, name)| {
        let viewer = Viewer {
            file: 0,
            function: "",
        };
        Layers::of(program).seen(owner, name, viewer)
    });
    let all = all.unwrap_or_default().into_iter();
    let all: Vec<_> = all.map(|v| (v.item, v.function)).collect();
    if all.is_empty() {
        return find(program, analysis, path).into_iter().collect();
    }
    all
}

/// The function `path`, or the generic one that it is an instance of.
pub fn find<'a>(
    program: &'a Program,
    analysis: &'a Analysis,
    path: &str,
) -> Option<(&'a Item, &'a Function)> {
    let path = &path.into();
    let declared = analysis.declared_function(path);
    functions(program, analysis).find(|(_, f)| f.name == *declared)
}

/// The declaration a table refers to.
pub fn item(program: &Program, node: Option<NodeId>) -> Option<&Item> {
    program.items().find(|item| Some(item.id) == node)
}

/// `a: T, b: U`.
pub fn fields<N: AsRef<str>>(fields: impl IntoIterator<Item = (N, Type)>) -> String {
    let list: Vec<String> = fields
        .into_iter()
        .map(|(n, t)| format!("{}: {t}", n.as_ref()))
        .collect();
    list.join(", ")
}

/// The Mist that describes a built-in function, type or enum, and what it is
/// for. `number` is a type, and a function where it is called.
pub fn builtin(name: &str, is_called: bool) -> Option<(String, String)> {
    if !is_called && let Some(t) = Type::builtin(name) {
        let doc = descriptions::of(descriptions::TYPES, name);
        return Some((t.to_string(), doc.to_owned()));
    }
    let table = match descriptions::of(descriptions::FUNCTIONS, name) {
        "" => descriptions::TYPES,
        _ => descriptions::FUNCTIONS,
    };
    let doc = descriptions::shown(table, name);
    let code = if let Some(sig) = BUILTIN_FUNCTIONS.get(name) {
        function(sig, None).label
    } else if let Some(op) = catalog::function(name) {
        operation(op).label
    } else if let Some((_, variants)) = BUILTIN_ENUMS.iter().find(|(n, _)| *n == name) {
        format!("enum {name} {{ {} }}", variants.join(", "))
    } else if let Some((_, fs)) = BUILTIN_STRUCTS.iter().find(|(n, _)| *n == name) {
        format!("struct {name} {{ {} }}", fields(fs.iter().cloned()))
    } else if name == "Array" {
        "Array<T, N>".to_owned()
    } else if name == VEC {
        "struct Vec<T, CAP>".to_owned()
    } else if name == MAP {
        "struct Map<K, V, CAP>".to_owned()
    } else if name == OPTION {
        "enum Option<T> { Some(T), None }".to_owned()
    } else if name == RESULT {
        "enum Result<T, E> { Ok(T), Err(E) }".to_owned()
    } else if name == RANGE {
        "struct Range { start: number, end: number }".to_owned()
    } else {
        return None;
    };
    Some((code, doc))
}

/// `code` with each parameter, field or variant on a line of its own, when
/// there is more than one.
pub fn spread(code: &str) -> String {
    let Some(opens) = code.find(['(', '{']) else {
        return code.to_owned();
    };
    let mut items = Vec::new();
    let mut depth = 0;
    let mut start = opens + 1;
    let mut closes = start;
    for (i, c) in code.char_indices().skip_while(|&(i, _)| i <= opens) {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' if depth > 0 => depth -= 1,
            ',' if depth == 0 => {
                items.push(code[start..i].trim());
                start = i + 1;
            }
            ')' | '}' => {
                items.push(code[start..i].trim());
                closes = i;
                break;
            }
            _ => {}
        }
    }
    if items.len() < 2 || items.contains(&MORE) {
        return code.to_owned();
    }
    format!(
        "{}\n    {}\n{}",
        &code[..=opens],
        items.join(",\n    "),
        &code[closes..]
    )
}
