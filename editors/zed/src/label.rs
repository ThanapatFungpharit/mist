//! How a completion of `mist lsp` looks in the menu: Mist that Zed highlights
//! with the grammar, rather than the name and its detail as plain text.

use zed_extension_api::{
    lsp::{Completion, CompletionKind},
    CodeLabel, CodeLabelSpan,
};

/// `None` leaves the label to Zed, as for a detail of an unexpected form.
pub fn for_completion(completion: &Completion) -> Option<CodeLabel> {
    let name = completion.label.as_str();
    let detail = completion.detail.as_deref();
    match completion.kind.as_ref()? {
        // `func add(a: number) -> number` shows from the name on, and so do
        // `func Position::length(&self) -> number` and `Building.aim(x: number)`:
        // what is before the name was just typed.
        CompletionKind::Function | CompletionKind::Method => {
            shown("func ", from_name(detail?, name)?, " {}", name)
        }
        CompletionKind::Struct => declared("struct ", detail, name),
        CompletionKind::Enum => declared("enum ", detail, name),
        CompletionKind::Variable => match detail {
            Some(of) => shown("let ", &format!("{name}: {of}"), " = 0;", name),
            None => shown("let v = ", name, ";", name),
        },
        CompletionKind::Field => shown("struct S { ", &format!("{name}: {}", detail?), " }", name),
        CompletionKind::EnumMember => shown("enum E { ", name, " }", name),
        CompletionKind::Class => shown("let v: ", name, " = 0;", name),
        CompletionKind::Constant => {
            let mut label = shown("let v = ", name, ";", name)?;
            if let Some(detail) = detail {
                label
                    .spans
                    .push(CodeLabelSpan::literal(format!(" {detail}"), None));
            }
            Some(label)
        }
        CompletionKind::Module => shown("import ", name, ";", name),
        CompletionKind::Keyword => Some(CodeLabel {
            code: String::new(),
            spans: vec![CodeLabelSpan::literal(name, Some("keyword".into()))],
            filter_range: (0..name.len()).into(),
        }),
        _ => None,
    }
}

/// A signature without `func` and the type that the function belongs to.
/// Built-in operations, such as `wait(seconds: number)`, come without `func`.
fn from_name<'a>(signature: &'a str, name: &str) -> Option<&'a str> {
    let signature = signature.strip_prefix("func ").unwrap_or(signature);
    let path = &signature[..signature.find('(')?];
    let own = [
        ("::", path.rfind(&format!("::{name}"))),
        (".", path.rfind(&format!(".{name}"))),
    ];
    let at = own.iter().find_map(|(dot, at)| at.map(|at| at + dot.len()));
    Some(&signature[at.unwrap_or(0)..])
}

/// A struct or an enum. The program's own come without a detail.
fn declared(keyword: &str, detail: Option<&str>, name: &str) -> Option<CodeLabel> {
    match detail {
        Some(detail) => shown(keyword, detail.strip_prefix(keyword)?, "", name),
        None => shown(keyword, name, " {}", name),
    }
}

/// `text`, which starts with `name`, highlighted as it is between `before` and
/// `after`, and matched against what is typed by `name` alone.
fn shown(before: &str, text: &str, after: &str, name: &str) -> Option<CodeLabel> {
    if !text.starts_with(name) {
        return None;
    }
    Some(CodeLabel {
        code: format!("{before}{text}{after}"),
        spans: vec![CodeLabelSpan::code_range(
            before.len()..before.len() + text.len(),
        )],
        filter_range: (0..name.len()).into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(kind: CompletionKind, name: &str, detail: Option<&str>) -> Option<CodeLabel> {
        for_completion(&Completion {
            label: name.into(),
            label_details: None,
            detail: detail.map(Into::into),
            kind: Some(kind),
            insert_text_format: None,
        })
    }

    /// Checks the code given to Tree-sitter and the text in the menu.
    fn check(kind: CompletionKind, name: &str, detail: Option<&str>, code: &str, text: &str) {
        let label = label(kind, name, detail).expect("a label");
        let shown: String = label
            .spans
            .iter()
            .map(|span| match span {
                CodeLabelSpan::CodeRange(r) => &label.code[r.start as usize..r.end as usize],
                CodeLabelSpan::Literal(l) => l.text.as_str(),
            })
            .collect();
        assert_eq!(label.code, code);
        assert_eq!(shown, text);
        let filter = label.filter_range.start as usize..label.filter_range.end as usize;
        assert_eq!(&shown[filter], name);
    }

    #[test]
    fn functions_and_methods_show_their_signature() {
        use CompletionKind::{Function, Method};
        check(
            Function,
            "min",
            Some("func min(a: number, b: number) -> number"),
            "func min(a: number, b: number) -> number {}",
            "min(a: number, b: number) -> number",
        );
        check(
            Function,
            "wait",
            Some("wait(seconds: number)"),
            "func wait(seconds: number) {}",
            "wait(seconds: number)",
        );
        check(
            Method,
            "set_enabled",
            Some("Building.set_enabled(on: bool)"),
            "func set_enabled(on: bool) {}",
            "set_enabled(on: bool)",
        );
        check(
            Method,
            "length",
            Some("func Position::length(&self) -> number"),
            "func length(&self) -> number {}",
            "length(&self) -> number",
        );
        check(
            Function,
            "from",
            Some("func Vec<T, CAP>::from<const N>(items: &Array<T, N>) -> Vec<T, CAP>"),
            "func from<const N>(items: &Array<T, N>) -> Vec<T, CAP> {}",
            "from<const N>(items: &Array<T, N>) -> Vec<T, CAP>",
        );
    }

    #[test]
    fn values_show_their_type() {
        use CompletionKind::{Constant, EnumMember, Field, Variable};
        let number = Some("number");
        check(
            Variable,
            "total",
            number,
            "let total: number = 0;",
            "total: number",
        );
        check(Variable, "cell", None, "let v = cell;", "cell");
        check(Field, "x", number, "struct S { x: number }", "x: number");
        check(
            EnumMember,
            "Idle",
            Some("Mode::Idle"),
            "enum E { Idle }",
            "Idle",
        );
        check(
            Constant,
            "@totalItems",
            Some("property: number"),
            "let v = @totalItems;",
            "@totalItems property: number",
        );
    }

    #[test]
    fn types_show_their_declaration() {
        use CompletionKind::{Class, Enum, Struct};
        let spot = "struct Spot { found: bool, x: number }";
        check(
            Struct,
            "Spot",
            Some(spot),
            spot,
            "Spot { found: bool, x: number }",
        );
        check(Struct, "Position", None, "struct Position {}", "Position");
        check(Enum, "Mode", None, "enum Mode {}", "Mode");
        check(
            Class,
            "number",
            Some("number"),
            "let v: number = 0;",
            "number",
        );
        check(
            Class,
            "Array",
            Some("Array<T, N>"),
            "let v: Array = 0;",
            "Array",
        );
    }

    #[test]
    fn keywords_and_modules_are_themselves() {
        check(
            CompletionKind::Module,
            "shapes",
            None,
            "import shapes;",
            "shapes",
        );
        check(CompletionKind::Keyword, "while", None, "", "while");
    }

    #[test]
    fn an_unexpected_detail_is_left_to_zed() {
        assert!(label(CompletionKind::Function, "min", Some("max(a)")).is_none());
        assert!(label(CompletionKind::Method, "aim", Some("Unit.move()")).is_none());
        assert!(label(CompletionKind::Function, "min", None).is_none());
        assert!(label(CompletionKind::Text, "min", None).is_none());
    }
}
