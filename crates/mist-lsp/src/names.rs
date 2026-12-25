//! The Mist that describes a name: declarations, as hover shows them.

use mist::semantics::analysis::{BUILTIN_FUNCTIONS, COPY, Default, FunctionSig, NUMBER};
use mist::semantics::catalog::{self, BUILTIN_ENUMS, BUILTIN_STRUCTS, Operation};
use mist::semantics::constants::Constant;
use mist::semantics::{Analysis, Type};
use mist::syntax::ast::{Function, Item, ItemKind, NodeId, Program, SELF};
use mist::syntax::tokens::Str;

use crate::descriptions;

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
        let params = op.params.iter();
        params.map(|(n, t)| format!("{n}: {}", types(t))).collect()
    };
    // `sensor`'s type depends on its argument (MINDUSTRY.md W3).
    let returns = if sensor {
        String::new()
    } else {
        arrow(&op.returns)
    };
    Declaration {
        label: format!("{}({}){returns}", op.name, parameters.join(", ")),
        parameters,
    }
}

pub fn operation_doc(op: &Operation) -> &'static str {
    descriptions::of(descriptions::FUNCTIONS, op.name)
}

/// The parameter that stands for any number of further ones.
pub const MORE: &str = "...";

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
        _ => format!("{name}: {t}"),
    };
    let defaults = (0..sig.params.len()).map(|k| match sig.default_of(k) {
        Some(default) => format!(" = {}", value(default)),
        None => String::new(),
    });
    let parameters: Vec<String> = (sig.params.iter().zip(defaults))
        .map(|(param, default)| written(param) + &default)
        .collect();
    let public = node.is_some_and(|f| f.public);
    let inline = node.is_some_and(|f| f.inline);
    Declaration {
        label: format!(
            "{}{}func {}({}){}",
            if public { "public " } else { "" },
            if inline { "inline " } else { "" },
            sig.name,
            parameters.join(", "),
            arrow(&sig.returns)
        ),
        parameters,
    }
}

/// A default, as it could be written.
fn value(default: &Default) -> String {
    match default {
        Default::Constant(Constant::Number(n)) => n.to_string(),
        Default::Constant(Constant::Bool(b)) => b.to_string(),
        Default::Constant(Constant::Str(s)) => format!("{s:?}"),
        Default::Constant(Constant::Content(name)) => format!("@{name}"),
        Default::Constant(Constant::Variant {
            enumeration,
            variant,
        }) => format!("{enumeration}::{variant}"),
        Default::Null => "null".to_owned(),
        Default::Wrong => "?".to_owned(),
    }
}

/// Whether a function is called on a value, `v.f()` (SEMANTICS.md S26).
pub fn is_method(sig: &FunctionSig) -> bool {
    (sig.params.first()).is_some_and(|(name, _)| &**name == SELF)
}

/// A method as it is called: its declaration without `self` among the
/// parameters to write.
pub fn method(sig: &FunctionSig, node: Option<&Function>) -> Declaration {
    let mut declaration = function(sig, node);
    declaration.parameters.remove(0);
    declaration
}

/// The functions of a type that the program declares: their names there, and
/// their declarations.
pub fn functions_of<'a>(
    program: &'a Program,
    analysis: &'a Analysis,
    owner: &'a str,
) -> impl Iterator<Item = (&'a FunctionSig, &'a Item, &'a Function)> {
    let functions = analysis.functions.values();
    let declared = functions.filter_map(move |sig| {
        let (item, f) = function_of(program, sig)?;
        Some((sig, item, f))
    });
    declared.filter(move |(_, _, f)| f.owner.as_deref() == Some(owner))
}

/// The declaration a table refers to.
pub fn item(program: &Program, node: Option<NodeId>) -> Option<&Item> {
    program.items().find(|item| Some(item.id) == node)
}

pub fn function_of<'a>(
    program: &'a Program,
    sig: &FunctionSig,
) -> Option<(&'a Item, &'a Function)> {
    let found = item(program, sig.node)?;
    match &found.kind {
        ItemKind::Function(f) => Some((found, f)),
        _ => None,
    }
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
pub fn builtin(name: &str, is_called: bool) -> Option<(String, &'static str)> {
    if !is_called && let Some(t) = Type::builtin(name) {
        return Some((t.to_string(), descriptions::of(descriptions::TYPES, name)));
    }
    let doc = match descriptions::of(descriptions::FUNCTIONS, name) {
        "" => descriptions::of(descriptions::TYPES, name),
        doc => doc,
    };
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
