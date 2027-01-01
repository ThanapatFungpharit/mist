//! Recursive-descent parser for Mist (GRAMMAR.md).
//!
//! Operator levels 1-11 of GRAMMAR.md §6.1 are parsed by operator precedence
//! in `operators`, with pending operators on an explicit stack. `unary`
//! handles levels 12-13, `postfix` level 14 and `primary` the operands.
//!
//! Nesting is bounded by [`MAX_EXPRESSION_DEPTH`] (GRAMMAR.md D16): every
//! recursive path through the grammar opens a level with `nested`. An error
//! ends the parse, so only success needs to restore what a level changed.

use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};

use super::aliases::Aliases;
use super::ast::{
    Alias, AssignOp, BinaryOp, Bind, Block, COMPARE, Closure, Const, Destructure, Draw, Enum,
    Expose, Expr, ExprKind, FieldInit, FieldPattern, For, Function, Generic, Generics, If, Impl,
    Import, Instances, Item, ItemKind, Label, Length, Let, Link, LoopIndex, MatchArm, MatchForm,
    NEGATE, NOTHING, Names, Nested, NodeId, OPERATORS, Param, Path, Pattern, PatternKind,
    ProcessorEntry, ProcessorValue, Processors, Program, Remote, SELF, SELF_TYPE, Stmt, StmtKind,
    Struct, StructField, Target, TopLevel, Trait, TypeArg, TypeExpr, TypeKind, UnaryOp, Unmarked,
    VERSION, Variant, member_path, unnamed, value_field,
};
use super::lexer::{DIVIDED, tokenize, tokenize_file};
use super::printer;
use super::recovery::syntax_errors;
use super::tokens::TokenKind as K;
use super::tokens::{Str, Token, TokenKind, TokenValue};
use crate::numbers::Number;
use crate::processors::{Allocation, Kind, MOST, number};
use crate::source::{Diagnostic, File, Rule, Sources, Span};

/// The deepest that expressions, blocks and types may nest (GRAMMAR.md D16).
pub const MAX_EXPRESSION_DEPTH: usize = 128;

const ONE_PART: &str = "a tuple has at least two parts";

type Parsed<T> = Result<T, Diagnostic>;

fn assign_op(kind: TokenKind) -> Option<AssignOp> {
    Some(match kind {
        K::Eq => AssignOp::Assign,
        K::PlusEq => AssignOp::Add,
        K::MinusEq => AssignOp::Sub,
        K::StarEq => AssignOp::Mul,
        K::SlashEq => AssignOp::Div,
        K::PercentEq => AssignOp::Mod,
        K::StarStarEq => AssignOp::Pow,
        K::AmpEq => AssignOp::BitAnd,
        K::PipeEq => AssignOp::BitOr,
        K::CaretEq => AssignOp::BitXor,
        K::LtLtEq => AssignOp::Shl,
        K::GtGtEq => AssignOp::Shr,
        _ => return None,
    })
}

/// The error about an operator outside of an `impl` block.
const OUTSIDE: &str = "an operator belongs to a type: write it in an 'impl' block, as in \
                       'impl Point { operator +(self, other: Point) -> Point { … } }'";

/// What is wrong with the symbol `kind` where an operator is declared (D49), if it is one
/// that no type has.
fn operator_error(kind: TokenKind) -> Option<String> {
    let text = kind.text();
    let single = text.trim_end_matches('=');
    Some(match kind {
        K::Lt | K::LtEq | K::Gt | K::GtEq => format!(
            "'<', '<=', '>' and '>=' are one operator: write 'operator {COMPARE}', which gives a \
             number below, at or above 0"
        ),
        K::EqEq | K::BangEq => {
            format!("'{text}' compares all parts of two values, which no operator changes")
        }
        K::And | K::Or | K::Not | K::Bang => format!("'{text}' is only for bools"),
        K::Amp | K::Pipe | K::Caret | K::Tilde | K::LtLt | K::GtGt => {
            format!("'{text}' is only for numbers")
        }
        K::Eq => "'=' stores a value, which no operator changes".to_owned(),
        _ if assign_op(kind).is_some() && OPERATORS.contains(&single) => {
            format!("'{text}' calls '{single}': write 'operator {single}'")
        }
        _ if assign_op(kind).is_some() => format!("'{text}' is only for numbers"),
        _ => return None,
    })
}

/// The function's name for the operator at `symbol`, by its parameters (D49): it only
/// reads its values, and gives one.
fn operator_name(symbol: &Token, params: &[Param], returns: bool) -> Parsed<Str> {
    let text = &symbol.text;
    let error = |message: String, span| Err(Diagnostic::new("D49", message, span));
    let has_self = params.first().is_some_and(|p| *p.name == *SELF);
    let name = match params.len() {
        1 if has_self && **text == *"-" => NEGATE.into(),
        2 => text.clone(),
        _ if **text == *"-" => {
            let message = "'-' goes between two values, as in 'operator -(self, other: …)', or \
                           before one, as in 'operator -(self)'";
            return error(message.to_owned(), symbol.span);
        }
        _ => {
            let message = format!(
                "'{text}' goes between two values: write 'operator {text}(self, other: …)'"
            );
            return error(message, symbol.span);
        }
    };
    for p in params {
        if matches!(p.ty.kind, TypeKind::Ref { mutable: true, .. }) {
            let name = if *p.name == *SELF { SELF } else { "" };
            let message = format!("an operator only reads its values: write '&{name}' for '&mut'");
            return error(message, p.span);
        }
        if p.default.is_some() {
            let message = format!(
                "an operator has both its values: '{}' needs no default",
                p.name
            );
            return error(message, p.span);
        }
    }
    if !returns {
        let message = format!("'operator {text}' gives a value: write its type, '-> …'");
        return error(message, symbol.span);
    }
    Ok(name)
}

/// The type `owner<T, N>` with the names that its `impl` block gives its parameters.
fn owner_type(owner: &Str, generics: &[Generic], span: Span) -> TypeExpr {
    let named = |name: &Str, args| TypeExpr {
        span,
        kind: TypeKind::Named {
            name: name.clone(),
            args,
        },
    };
    let args = generics.iter();
    let args = args.map(|g| TypeArg::Type(named(&g.name, Vec::new())));
    named(owner, args.collect())
}

/// Infix operators of levels 1-11 (GRAMMAR.md §6.1): their level, and what
/// they are.
fn binary_op(kind: TokenKind) -> Option<(u8, BinaryOp)> {
    Some(match kind {
        K::DotDot => (1, BinaryOp::Range),
        K::DotDotEq => (1, BinaryOp::RangeInclusive),
        K::Or => (2, BinaryOp::Or),
        K::And => (3, BinaryOp::And),
        K::EqEq => (5, BinaryOp::Eq),
        K::BangEq => (5, BinaryOp::Ne),
        K::Lt => (5, BinaryOp::Lt),
        K::LtEq => (5, BinaryOp::Le),
        K::Gt => (5, BinaryOp::Gt),
        K::GtEq => (5, BinaryOp::Ge),
        K::Pipe => (6, BinaryOp::BitOr),
        K::Caret => (7, BinaryOp::BitXor),
        K::Amp => (8, BinaryOp::BitAnd),
        K::LtLt => (9, BinaryOp::Shl),
        K::GtGt => (9, BinaryOp::Shr),
        K::Plus => (10, BinaryOp::Add),
        K::Minus => (10, BinaryOp::Sub),
        K::Star => (11, BinaryOp::Mul),
        K::Slash => (11, BinaryOp::Div),
        K::Percent => (11, BinaryOp::Mod),
        _ => return None,
    })
}

/// The level of `*`, `/` and `%`.
const PRODUCT: u8 = 11;

/// The operators of a length in a type: those of numbers, but for `**` (D27).
fn length_op(kind: TokenKind) -> Option<(u8, BinaryOp)> {
    binary_op(kind).filter(|(level, _)| *level >= PRODUCT - 1)
}

/// The level of prefix `not`, between `and` and the comparisons.
const NOT_LEVEL: u8 = 4;

/// The error for chaining operators of a non-associative level.
fn chained(level: u8) -> Option<&'static str> {
    match level {
        1 => Some("'..' cannot be chained; use parentheses"),
        5 => Some("comparison operators cannot be chained; use parentheses"),
        _ => None,
    }
}

/// What is wrong with a statement that starts with `word` and a block, when `next`
/// was to go on with its value (D5).
pub(crate) fn ends_at_brace(word: &str, next: &Token) -> String {
    format!(
        "this statement ends at its '}}'; to use its value with the {next} after it, put \
         parentheses around the {}",
        if word == "'{'" { "block" } else { word }
    )
}

/// A word of its own only before a block (D39).
const LOOP: &str = "loop";

/// A word of its own only before the display to draw on (D47).
const DRAW: &str = "draw";

/// Whether the token `n` starts a `draw` block: a name follows it, as two names in a row
/// mean nothing else (D47).
pub fn starts_drawing(tokens: &[Token], n: usize) -> bool {
    tokens[n].kind == K::Ident
        && *tokens[n].text == *DRAW
        && tokens.get(n + 1).is_some_and(|t| t.kind == K::Ident)
}

/// A word of its own only before a name (D42).
const TYPE: &str = "type";
/// As `type` (D44).
const TRAIT: &str = "trait";
/// Words of their own only where they start a declaration (D46).
const INLINE: &str = "inline";
const LINK: &str = "link";
const EXPOSE: &str = "expose";
const REMOTE: &str = "remote";
const PROCESSORS: &str = "processors";
/// What a function of an `impl` block that adds to another has before it (D48).
pub const OVERLOAD: &str = "overload";
/// What an operator of a type is declared with (D49).
pub const OPERATOR: &str = "operator";
/// The words that start a declaration and are names anywhere else (D46).
pub const DECLARING: [&str; 6] = [TYPE, TRAIT, LINK, EXPOSE, REMOTE, PROCESSORS];

/// Whether the token `n` is a word that starts a declaration there: one that a name
/// follows, as two names in a row mean nothing else, or `processors` before a `{`.
pub fn starts_declaring(tokens: &[Token], n: usize) -> bool {
    let next = tokens.get(n + 1).map(|t| t.kind);
    tokens[n].kind == K::Ident
        && match &*tokens[n].text {
            PROCESSORS => next == Some(K::LBrace),
            word => DECLARING.contains(&word) && next == Some(K::Ident),
        }
}

fn starts_block_like(kind: TokenKind) -> bool {
    matches!(
        kind,
        K::LBrace | K::If | K::Match | K::While | K::For | K::Ubind | K::Unsafe
    )
}

/// Where the docs give the form of a declaration that starts with `kind`.
fn item_rule(first: &Token) -> Rule {
    match first.kind {
        K::Const => "D19",
        K::Impl => "D24",
        K::Import => "D28",
        K::Struct | K::Enum => "GRAMMAR.md §4.2",
        K::Func => "GRAMMAR.md §4.1",
        K::Ident => match &*first.text {
            LINK => "W1",
            EXPOSE => "W6",
            REMOTE => "W7",
            PROCESSORS => "D30",
            TRAIT => "D44",
            _ => "D42",
        },
        _ => "GRAMMAR.md §4",
    }
}

fn in_statement(e: Diagnostic) -> Diagnostic {
    e.within("GRAMMAR.md §5")
}

fn starts_item(kind: TokenKind) -> bool {
    matches!(
        kind,
        K::Public | K::Func | K::Struct | K::Enum | K::Const | K::Impl | K::Export | K::Import
    )
}

/// Parse a Mist program of one file.
pub fn parse(source: &str) -> Parsed<Program> {
    parse_files(&mut Sources::new(source))
}

/// The tree of one file with the names of aliases, and `Self`, where they are written, for
/// tools that compare it with the text.
pub fn parse_written(source: &str) -> Parsed<Program> {
    read_files(&mut Sources::new(source), &Arc::default(), true)
}

/// Parse a Mist program and the modules that it imports (GRAMMAR.md D28). Only a
/// syntax error in its own file is an `Err`; what is wrong with a module is in
/// [`Program::problems`].
pub fn parse_files(sources: &mut Sources) -> Parsed<Program> {
    let program = read_files(sources, &Arc::default(), false)?;
    let is_alias = |item: &Item| matches!(item.kind, ItemKind::Alias(_));
    if !program.items().any(is_alias) {
        return Ok(program);
    }
    // Again, with what the aliases stand for (D42).
    let (aliases, problems) = Aliases::of(&program);
    if let Some(e) = problems.iter().find(|e| e.span.file == 0) {
        let message = program.files[0].shortened(&e.message);
        return Err(Diagnostic::new(e.rule, message, e.span));
    }
    sources.restart();
    let mut program = read_files(sources, &Arc::new(aliases), false)?;
    program.problems.extend(problems);
    Ok(program)
}

fn read_files(sources: &mut Sources, aliases: &Arc<Aliases>, is_written: bool) -> Parsed<Program> {
    let tokens = tokenize(sources.main())?;
    let folder = sources.folder().clone();
    let names = |module: &Str| Names {
        folder: folder.clone(),
        module: module.clone(),
        aliases: aliases.clone(),
        is_written,
        ..Names::default()
    };
    let text = sources.main();
    let mut program = parse_file(tokens, text, names(&"".into()), 0, 0)?;
    let main: Option<Str> = sources.main_module().map(Into::into);
    // The modules found so far, and where each is imported first.
    let mut found: IndexMap<Str, Span> = IndexMap::new();
    let mut next = imports(&program);
    while !next.is_empty() {
        for (module, span) in std::mem::take(&mut next) {
            if found.contains_key(&module) {
                continue;
            }
            found.insert(module.clone(), span);
            if main.as_ref() == Some(&module) {
                program.name(names(&module))?;
                continue;
            }
            let file = u32::try_from(sources.files().len()).expect("few files");
            let is_library = module.starts_with(MODULES_FOLDER);
            let loaded = match library_module(&module) {
                Some((path, text)) => Ok(sources.add(File::new(path, text))),
                None if is_library => Err(no_library_module(&module)),
                None => sources.load(&module),
            };
            if loaded.is_ok() && is_library {
                program.library.push((file, module.clone()));
            }
            let parsed = match loaded {
                Ok(text) => tokenize_file(text, file)
                    .and_then(|tokens| {
                        let base = program.tokens.len();
                        parse_file(tokens, text, names(&module), program.nodes, base)
                    })
                    .map_err(|e| syntax_errors(text, e)),
                Err(message) => Err(vec![Diagnostic::new("D28", message, span)]),
            };
            match parsed {
                Ok(parsed) => {
                    next.extend(imports(&parsed));
                    program.add(parsed);
                }
                Err(errors) => {
                    let names = names(&module);
                    program.missing.push(module);
                    program.problems.extend(errors);
                    // So that files are numbered as `sources` does.
                    program.files.resize(sources.files().len(), names);
                }
            }
        }
    }
    for (name, path, source) in LIBRARY {
        let is_named = |t: &Token| t.kind == K::Ident && &*t.text == name;
        // A program may have an `Option` of its own (S35), but no `Vec` (S31).
        let types = &program.files[0].types;
        let is_own = name != VEC && types.contains(name)
            // `Map` gives an `Option`, which must be the library's (S50).
            || name == MAP && types.contains(OPTION);
        let is_used =
            name == RANGE && program.has_ranges || name == OPTION && program.is_library_type(MAP);
        let is_used = is_used || program.shortened.contains(name);
        if is_own || !(is_used || program.tokens.iter().any(is_named)) {
            continue;
        }
        let file = u32::try_from(sources.files().len()).expect("few files");
        let text = sources.add(File::new(path, source));
        let tokens = tokenize_file(text, file).expect("the library has no error");
        let names = Names::default();
        let parsed = parse_file(tokens, text, names, program.nodes, program.tokens.len());
        program.add(parsed.expect("the library has no error"));
        program.library.push((file, name.into()));
    }
    add_array_functions(&mut program, sources);
    add_number(&mut program, sources);
    add_math(&mut program, sources);
    Ok(program)
}

/// Whether a program may have a function of `owner`, one of the library's `names`: it has
/// one of its own, which needs `overload` (SEMANTICS.md S52), or calls one.
fn has_function_of(program: &Program, owner: &str, names: &[&str]) -> bool {
    let is_called = |pair: &[Token]| {
        let name = &&*pair[1].text;
        matches!(pair[0].kind, K::Dot | K::ColonColon) && (names.contains(name) || *name == TYPING)
    };
    let is_own = |item: &Item| match &item.kind {
        ItemKind::Function(f) => f.owner.as_deref() == Some(owner) && names.contains(&f.own_name()),
        _ => false,
    };
    program.tokens.windows(2).any(is_called) || program.items().any(is_own)
}

/// Adds the library's functions of arrays to a program that may use one (SEMANTICS.md S56).
fn add_array_functions(program: &mut Program, sources: &mut Sources) {
    if !has_function_of(program, ARRAY, &ARRAY_FUNCTIONS) {
        return;
    }
    let file = u32::try_from(sources.files().len()).expect("few files");
    let text = sources.add(File::new(
        "<library>/array.mist",
        include_str!("array.mist"),
    ));
    let tokens = tokenize_file(text, file).expect("the library has no error");
    let base = program.tokens.len();
    let parsed = parse_file(tokens, text, Names::default(), program.nodes, base);
    program.add(parsed.expect("the library has no error"));
    program.library.push((file, ARRAY.into()));
}

/// Adds the library's constants and functions of `number` to a program that may use one,
/// but for the constants that it declares itself (SEMANTICS.md S51, S56).
fn add_number(program: &mut Program, sources: &mut Sources) {
    // The type may have another name, or be `Self`, so the constant is enough.
    let is_named = |pair: &[Token]| {
        pair[0].kind == K::ColonColon && NUMBER_CONSTANTS.contains(&&*pair[1].text)
            || &*pair[0].text == "number" && pair[1].kind == K::ColonColon
    };
    let is_used = program.tokens.windows(2).any(is_named)
        || has_function_of(program, "number", &NUMBER_FUNCTIONS);
    if !is_used {
        return;
    }
    let own: Vec<Str> = (program.items())
        .filter_map(|item| match &item.kind {
            ItemKind::Const(c) => Some(c.name.clone()),
            ItemKind::Function(f) => Some(f.name.clone()),
            _ => None,
        })
        .collect();
    let file = u32::try_from(sources.files().len()).expect("few files");
    let text = sources.add(File::new(
        "<library>/number.mist",
        include_str!("number.mist"),
    ));
    let tokens = tokenize_file(text, file).expect("the library has no error");
    let base = program.tokens.len();
    let parsed = parse_file(tokens, text, Names::default(), program.nodes, base);
    let mut parsed = parsed.expect("the library has no error");
    for node in &mut parsed.body {
        if let TopLevel::Item(item) = node
            && let ItemKind::Impl(block) = &mut item.kind
        {
            (block.members)
                .retain(|m| !matches!(&m.kind, ItemKind::Const(c) if own.contains(&c.name)));
        }
    }
    program.add(parsed);
    program.library.push((file, "number".into()));
}

/// Adds the library's module `math` to a program that uses it (SEMANTICS.md S51).
fn add_math(program: &mut Program, sources: &mut Sources) {
    let is_used = |(name, _): &(Str, Span)| {
        let module = name.rsplit_once("::").map(|(module, _)| module);
        module == Some(MATH_MODULE)
    };
    if !program.foreign.iter().any(is_used) {
        return;
    }
    let file = u32::try_from(sources.files().len()).expect("few files");
    let text = sources.add(File::new("<library>/math.mist", include_str!("math.mist")));
    let tokens = tokenize_file(text, file).expect("the library has no error");
    let names = Names {
        module: MATH_MODULE.into(),
        ..Names::default()
    };
    let parsed = parse_file(tokens, text, names, program.nodes, program.tokens.len());
    program.add(parsed.expect("the library has no error"));
    program.library.push((file, MATH_MODULE.into()));
}

/// The library's constants of `number`, and those of its module `math` (SEMANTICS.md S51).
pub const NUMBER_CONSTANTS: [&str; 2] = ["HUGE", "MAX_INT"];
/// The library's functions of `number` and of arrays (SEMANTICS.md S56).
pub const NUMBER_FUNCTIONS: [&str; 2] = ["clamp", "rescale"];
pub const ARRAY_FUNCTIONS: [&str; 3] = ["index_where", "count", "sort_by"];
/// The name that an editor puts where one is being typed, which may become any (LSP.md).
pub const TYPING: &str = "mist__completion";
pub const MATH_CONSTANTS: [&str; 4] = ["PI", "E", "DEG_TO_RAD", "RAD_TO_DEG"];
/// What their paths start with. No file of a program can have such a path.
pub const LIBRARY_FOLDER: &str = "<library>/";
pub const MATH_MODULE: &str = "<library>/math";
pub const MATH: &str = "math";

/// The folder that the library's modules are imported from, and those that there are, each
/// with its file (SEMANTICS.md S54).
pub const MODULES_FOLDER: &str = "std/";
pub const MODULES: [(&str, &str, &str); 1] = [(
    "vector",
    "<library>/vector.mist",
    include_str!("vector.mist"),
)];

/// The path and the text of a module of the library.
fn library_module(module: &str) -> Option<(&'static str, &'static str)> {
    let own = module.strip_prefix(MODULES_FOLDER)?;
    let (_, path, text) = MODULES.iter().find(|(name, ..)| *name == own)?;
    Some((path, text))
}

/// The module of the library with a function `name` for the type `owner` of another file,
/// such as `position` for `Unit`.
pub fn library_module_with(owner: &str, name: &str) -> Option<String> {
    let has = |text: &str| {
        let program = parse(text).expect("the library has no error");
        program.items().any(|item| match &item.kind {
            ItemKind::Function(f) => f.owner.as_deref() == Some(owner) && f.own_name() == name,
            _ => false,
        })
    };
    let (module, ..) = MODULES.iter().find(|(.., text)| has(text))?;
    Some(format!("{MODULES_FOLDER}{module}"))
}

fn no_library_module(module: &str) -> String {
    let all = MODULES.iter();
    let all: Vec<String> = all
        .map(|(name, ..)| format!("'{MODULES_FOLDER}{name}'"))
        .collect();
    format!(
        "the library has no module '{module}', only {}; a folder of your own needs another \
         name than 'std'",
        all.join(", ")
    )
}

/// The type of arrays, which an `impl` block gives functions (SEMANTICS.md S44).
pub const ARRAY: &str = "Array";
/// The struct of the library with a number of values that changes (SEMANTICS.md S31).
pub const VEC: &str = "Vec";
/// The struct of the library that keeps values by keys (SEMANTICS.md S50).
pub const MAP: &str = "Map";
/// The enums of the library (SEMANTICS.md S35).
pub const OPTION: &str = "Option";
pub const RESULT: &str = "Result";
/// The variants of those that have short names, each with its enum (D51).
pub const SHORT: [(&str, &str); 4] = [
    ("Some", OPTION),
    ("None", OPTION),
    ("Ok", RESULT),
    ("Err", RESULT),
];

/// What to write for `name`, which prints in other languages.
pub fn print_hint(name: &str) -> &'static str {
    match name {
        "println" => ": write 'print(…)', with \"\\n\" for a new line",
        _ => ": write 'print(…)'",
    }
}

/// The enum of the variant that `name` is short for, unless it is that of something else.
fn short_owner(name: &str) -> Option<&'static str> {
    let found = SHORT.iter().find(|(variant, _)| *variant == name);
    found.map(|(_, enumeration)| *enumeration)
}

/// The struct of the library that a range is (SEMANTICS.md S41).
pub const RANGE: &str = "Range";

/// The types of the library, each with its file: a program that names one gets it.
const LIBRARY: [(&str, &str, &str); 5] = [
    (VEC, "<library>/vec.mist", include_str!("vec.mist")),
    // Before the `Option` that it uses.
    (MAP, "<library>/map.mist", include_str!("map.mist")),
    (OPTION, "<library>/option.mist", include_str!("option.mist")),
    (RESULT, "<library>/result.mist", include_str!("result.mist")),
    (RANGE, "<library>/range.mist", include_str!("range.mist")),
];

fn imports(program: &Program) -> Vec<(Str, Span)> {
    let imports = program.own_items().filter_map(|item| match &item.kind {
        ItemKind::Import(i) => Some((i.module.clone(), i.span)),
        _ => None,
    });
    imports.collect()
}

fn parse_file(
    tokens: Vec<Token>,
    text: &str,
    names: Names,
    nodes: u32,
    base: usize,
) -> Parsed<Program> {
    let mut parser = Parser::new(tokens.clone());
    parser.names = declared(&tokens, names);
    parser.nodes = nodes;
    parser.base = base;
    let program = parser.program();
    let mut program = program.map_err(|mut e| {
        e.message = parser.names.shortened(&e.message);
        // In `let x = f<number, 2>(1);`, the `,` can't go on with a comparison.
        let inside = |u: &&Unmarked| (u.name.start..u.close.end).contains(&e.span.start);
        if let Some(u) = parser.unmarked.iter().find(inside) {
            return u.error.clone();
        }
        let e = e.within("GRAMMAR.md §3");
        divided(&tokens, text, &e).unwrap_or(e)
    })?;
    program.warnings = undivided(&tokens, text);
    program.tokens = tokens;
    Ok(program)
}

/// The error for `a // b`, if `e` is what comes of it: `//` starts a comment, so what
/// follows the operand is missing (D9). Only a comment that reads as the rest of an
/// expression counts, as `2);` does and `2 entries` doesn't.
fn divided(tokens: &[Token], text: &str, e: &Diagnostic) -> Option<Diagnostic> {
    if !e.message.starts_with("expected ") {
        return None;
    }
    let next = tokens.partition_point(|t| t.span.start < e.span.start);
    let before = &tokens[next.checked_sub(1)?];
    let is_operand = |t: &Token| matches!(t.kind, K::Number | K::Ident | K::AtIdent);
    if !(is_operand(before) || matches!(before.kind, K::RParen | K::RBracket)) {
        return None;
    }
    let rest = text.chars().skip(before.span.end);
    let line: String = rest.take_while(|&c| c != '\n').collect();
    let (is_assigned, span) = divisor(before, &line)?;
    let message = if is_assigned {
        DIVIDED.replace("'div_floor", "'a = div_floor")
    } else {
        DIVIDED.to_owned()
    };
    Some(Diagnostic::new("D9", message, span))
}

/// Warnings for `a // b` where the program means something without `b`, as in
/// `let x = a // 2` with `+ 1;` on the next line (D9).
fn undivided(tokens: &[Token], text: &str) -> Vec<Diagnostic> {
    if !text.contains("//") {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for pair in tokens.windows(2) {
        let [before, next] = pair else { continue };
        let is_operand = matches!(
            before.kind,
            K::Number | K::Ident | K::AtIdent | K::RParen | K::RBracket
        );
        let goes_on =
            binary_op(next.kind).is_some() || matches!(next.kind, K::RParen | K::Semicolon);
        if !(is_operand && goes_on && before.span.line < next.span.line) {
            continue;
        }
        let rest = &chars[before.span.end..next.span.start];
        let line: String = rest.iter().take_while(|&&c| c != '\n').collect();
        if let Some((_, span)) = divisor(before, &line) {
            let message = "'//' starts a comment, so what is after it is left out: to divide and \
                           round down, use 'div_floor(a, b)'";
            found.push(Diagnostic::new("D9", message, span));
        }
    }
    found
}

/// Where `//` is in `line`, which goes on after the operand `before`, if the comment
/// reads as what to divide by. Also whether that is assigned, as in `a //= 2;`.
fn divisor(before: &Token, line: &str) -> Option<(bool, Span)> {
    let is_operand = |t: &Token| matches!(t.kind, K::Number | K::Ident | K::AtIdent);
    let blank = line.chars().take_while(|c| c.is_whitespace()).count();
    let comment = tokenize(line.trim_start().strip_prefix("//")?).ok()?;
    let (_, code) = comment.split_last()?; // without the end of the file
    let last = code.last()?.kind;
    let is_assigned = code[0].kind == K::Eq; // `a //= 2;`
    let is_signed = code[0].kind == K::Minus;
    let code = &code[usize::from(is_assigned || is_signed)..];
    let is_code = match code {
        [number] => number.kind == K::Number && !is_signed,
        // A remark may be in parentheses, but doesn't end with a `;` as well.
        [first, second, ..] if first.kind == K::LParen || second.kind == K::LParen => {
            (is_operand(first) || first.kind == K::LParen)
                && matches!(last, K::Semicolon | K::LBrace)
        }
        [first, second, ..] => {
            let goes_on = binary_op(second.kind).is_some()
                || matches!(second.kind, K::Dot | K::LBracket | K::Comma)
                || ends_code(second.kind);
            is_operand(first) && goes_on && ends_code(last)
        }
        [] => false,
    };
    if !is_code {
        return None;
    }
    let mut span = before.span;
    span.start = before.span.end + blank;
    span.column += span.start - before.span.start;
    span.end = span.start + 2;
    Some((is_assigned, span))
}

/// The error for `s.f<number>(1)`: its type arguments, at `span`, have no place there
/// (D27).
fn method_args(name: &str, span: Span) -> Diagnostic {
    let message = format!(
        "a method called with '.' takes no type arguments: leave them out if they follow from \
         the call, or call it by its type, as in 'Type::{name}::<…>(…)'"
    );
    Diagnostic::new("D27", message, span)
}

/// Whether `tokens` start with the fields of a struct, as in `{ x: 1 }`, and not a
/// block, where only a loop follows a label.
fn opens_fields(tokens: &[Token]) -> bool {
    let kind = |n: usize| tokens.get(n).map(|t| t.kind);
    kind(0) == Some(K::LBrace)
        && kind(1) == Some(K::Ident)
        && kind(2) == Some(K::Colon)
        && !matches!(kind(3), Some(K::While | K::For | K::Repeat))
        && !(kind(3) == Some(K::Ident) && *tokens[3].text == *LOOP && kind(4) == Some(K::LBrace))
}

/// How many of `tokens`, which start at a `<`, could be type arguments, up to the `>`
/// that closes them.
fn type_args_length(tokens: &[Token]) -> Option<usize> {
    /// More tokens than type arguments have.
    const MOST: usize = 32;
    let mut depth = 0usize;
    for (n, t) in tokens.iter().enumerate().take(MOST) {
        match t.kind {
            K::Lt => depth += 1,
            K::Gt => depth -= 1,
            K::GtGt if depth >= 2 => depth -= 2,
            K::Comma | K::Ident | K::Number | K::ColonColon => {}
            _ => return None,
        }
        if depth == 0 {
            return Some(n + 1);
        }
    }
    None
}

/// `expr`, if a value can be assigned to it.
fn assignable(expr: Expr) -> Parsed<Expr> {
    if expr.is_place() {
        return Ok(expr);
    }
    Err(Diagnostic::new(
        "GRAMMAR.md §5",
        "invalid assignment target: expected a variable, '*expr', a field or an index",
        expr.span,
    ))
}

fn ends_code(kind: TokenKind) -> bool {
    matches!(
        kind,
        K::Semicolon | K::RParen | K::RBracket | K::LBrace | K::RBrace
    )
}

/// `names`, with those that a file declares and imports: outside all braces.
fn declared(tokens: &[Token], mut names: Names) -> Names {
    names.nested.clear();
    let mut depth = 0usize;
    for (n, token) in tokens.iter().enumerate() {
        let set = match token.kind {
            K::LBrace => {
                depth += 1;
                continue;
            }
            K::RBrace => {
                depth = depth.saturating_sub(1);
                continue;
            }
            K::Struct | K::Enum => &mut names.types,
            K::Func => &mut names.functions,
            K::Const => &mut names.values,
            K::Ident if matches!(&*token.text, TYPE | TRAIT) => &mut names.types,
            K::Ident if matches!(&*token.text, LINK | EXPOSE | REMOTE) => &mut names.values,
            K::Import => {
                if depth == 0
                    && let Some((path, name)) = imported(&tokens[n + 1..])
                {
                    let module = names.folder.module(&path).into();
                    names.imports.entry(name).or_insert(module);
                }
                continue;
            }
            _ => continue,
        };
        if depth == 0
            && let Some(name) = tokens.get(n + 1).filter(|t| t.kind == K::Ident)
        {
            set.insert(name.text.clone());
        }
    }
    // The library's module needs no import, unless the name is taken (SEMANTICS.md S51).
    if !names.types.contains(MATH) {
        let module = || MATH_MODULE.into();
        names.imports.entry(MATH.into()).or_insert_with(module);
    }
    names
}

/// The path and the name of the import that `tokens` go on with, after its first word.
/// What is wrong with it is up to the parser.
fn imported(tokens: &[Token]) -> Option<(String, Str)> {
    let is_path = |t: &&Token| matches!(t.kind, K::DotDot | K::Slash | K::Ident);
    let path: Vec<&Token> = tokens.iter().take_while(is_path).collect();
    let last = path.last().filter(|t| t.kind == K::Ident)?;
    let name = match &tokens[path.len()..] {
        [word, name, ..] if word.kind == K::As && name.kind == K::Ident => name,
        _ => last,
    };
    let path = path.iter().map(|t| t.kind.text().to_owned()).zip(&path);
    let path = path.map(|(text, t)| {
        if t.kind == K::Ident {
            t.text.to_string()
        } else {
            text
        }
    });
    Some((path.collect(), name.text.clone()))
}

/// The paths that a file imports, and what it calls each, even if it doesn't parse.
pub fn written_imports(tokens: &[Token]) -> Vec<(String, Str)> {
    let imports = (tokens.iter().enumerate()).filter(|(_, t)| t.kind == K::Import);
    imports
        .filter_map(|(n, _)| imported(&tokens[n + 1..]))
        .collect()
}

impl Program {
    /// Gives the program's own file the name that another file imports it by: what it
    /// declares then has its full name everywhere, as in any module.
    fn name(&mut self, names: Names) -> Parsed<()> {
        let end = self.tokens.iter().position(|t| t.kind == K::Eof);
        let tokens = self.tokens[..=end.expect("the end of the file")].to_vec();
        // The same tree as before, so its nodes have the same ids.
        let own = parse_file(tokens, "", names, 0, 0)?;
        self.body = own.body;
        self.files.splice(..1, own.files);
        self.foreign.splice(..own.foreign.len(), own.foreign);
        self.aliased.retain(|(span, _)| span.file > 0);
        self.aliased.extend(own.aliased);
        Ok(())
    }

    /// Takes the declarations of a module's file.
    fn add(&mut self, module: Program) {
        for node in module.body {
            let (span, what) = match node {
                TopLevel::Stmt(stmt) => (stmt.span, "statements"),
                TopLevel::Item(item) => match item.kind {
                    ItemKind::Link(_) => (item.span, "links"),
                    ItemKind::Expose(_) => (item.span, "exposed variables"),
                    ItemKind::Remote(_) => (item.span, "remote processors"),
                    ItemKind::Processors(_) => (item.span, "processors"),
                    _ => {
                        self.modules.push(item);
                        continue;
                    }
                },
            };
            let message = format!(
                "a module only declares functions, types and constants: {what} go in the program \
                 that imports it"
            );
            self.problems.push(Diagnostic::new("D28", message, span));
        }
        self.files.extend(module.files);
        self.foreign.extend(module.foreign);
        self.unmarked.extend(module.unmarked);
        self.aliased.extend(module.aliased);
        self.has_ranges |= module.has_ranges;
        self.shortened.extend(module.shortened);
        self.warnings.extend(module.warnings);
        self.tokens.extend(module.tokens);
        self.nodes = module.nodes;
    }
}

/// `item`, a generic function of `program`, parsed again as an instance of its own
/// called `name`, of the type `owner`. Its nodes have the ids from `nodes` on, in
/// the same order. Gives also the first id that is free after it.
pub fn instance(
    program: &Program,
    item: &Item,
    (name, owner): (Str, Option<Str>),
    nodes: u32,
) -> (Item, u32) {
    let ItemKind::Function(generic) = &item.kind else {
        unreachable!("only functions have instances");
    };
    let mut tokens = program.tokens[generic.generics.tokens.clone()].to_vec();
    tokens.push(program.tokens.last().expect("the end of the file").clone());
    let mut parser = Parser::new(tokens);
    parser.names = program.files[item.span.file as usize].clone();
    parser.nodes = nodes;
    parser.is_instance = true;
    if let Some(owner) = generic.owner.as_ref().filter(|_| !generic.is_of_trait()) {
        let outer = &generic.generics.params[..generic.generics.outer];
        parser.itself = Some(owner_type(owner, outer, item.span));
    }
    let id = parser.id();
    let outer = &generic.generics.params[..generic.generics.outer];
    parser.open = outer.iter().map(|g| g.name.clone()).collect();
    let owner_name = generic.owner.as_ref().map(|name| (name, outer));
    let parsed = parser.function(owner_name);
    let mut function = parsed.expect("a function that was parsed before");
    function.name = name;
    function.owner = owner;
    function.generics = Generics::default();
    let instance = Item {
        id,
        span: item.span,
        exported: item.exported,
        kind: ItemKind::Function(function),
    };
    (instance, parser.nodes)
}

/// Parse a single expression (for tests and tooling).
pub fn parse_expr(source: &str) -> Parsed<Expr> {
    let mut parser = Parser::new(tokenize(source)?);
    let expr = parser.expr().map_err(|e| e.within("GRAMMAR.md §6"))?;
    if !parser.at(K::Eof) {
        let found = parser.tok();
        let message = format!("unexpected {found} after the expression");
        return Err(parser.error(message).about("GRAMMAR.md §6"));
    }
    Ok(expr)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// True while parsing the header of an `if`, a loop or a `match`, where
    /// `Name {` must open the block or the arms rather than a struct literal
    /// (GRAMMAR.md §6.4).
    no_struct: bool,
    /// Nesting levels open around the current token (GRAMMAR.md D16).
    depth: usize,
    /// How many nodes have an id.
    nodes: u32,
    /// The label just read, for the loop that starts at the current token.
    label: Option<Label>,
    /// The loops around: their labels, and whether a `break` may give them a value.
    loops: Vec<(Option<Str>, bool)>,
    /// What the names in this file stand for (GRAMMAR.md D28).
    names: Names,
    /// The type parameters in scope: they hide the file's types.
    open: Vec<Str>,
    /// Each use of a name of another file.
    foreign: Vec<(Str, Span)>,
    /// What may be calls without the `::` of their type arguments (D27).
    unmarked: Vec<Unmarked>,
    /// Where aliases are used, and which.
    aliased: Vec<(Span, Str)>,
    /// What `Self` is in the `impl` block around (D44).
    itself: Option<TypeExpr>,
    /// What tells the function that comes next from others of its path (SEMANTICS.md S52),
    /// and how many overloads the file has so far.
    version: Option<String>,
    overloads: usize,
    /// How many ranges are values, and not what a loop goes over.
    ranges: usize,
    /// The function whose body the current token is in.
    within: Option<Str>,
    /// The functions declared in it, and in others before: they are items as well (D41).
    inner: Vec<Item>,
    /// Whether this is a generic function parsed again: those in it are known already.
    is_instance: bool,
    /// What the parameters just read take apart, each with the name of what it is given
    /// (D33).
    taken: Vec<(Str, Pattern)>,
    /// The variables in scope that have a short name of a variant, which they hide, and
    /// the enums that such a name stood for a variant of (D51).
    hiding: Vec<Str>,
    /// Those of the block just read, which are in scope after the `until` that follows it.
    hidden: Vec<Str>,
    shortened: IndexSet<Str>,
    /// How many tokens come before this file's in the program's.
    base: usize,
}

/// An operator waiting for its right operand: its level, the operator, or
/// `None` for `not`, and where it is.
type Pending = (u8, Option<BinaryOp>, Span);

/// What an array is indexed with: a number, or the ends of a part of it.
enum Index {
    Element(Box<Expr>),
    /// Whether the last is included, too.
    Part([Option<Box<Expr>>; 2], bool),
}

/// A statement, or the final expression of a block.
enum Statement {
    Stmt(Stmt),
    Tail(Expr),
    /// A function, which is an item of the program (D41).
    Declared,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Parser {
            tokens,
            pos: 0,
            no_struct: false,
            depth: 0,
            nodes: 0,
            label: None,
            loops: Vec::new(),
            names: Names::default(),
            open: Vec::new(),
            foreign: Vec::new(),
            unmarked: Vec::new(),
            aliased: Vec::new(),
            itself: None,
            version: None,
            overloads: 0,
            ranges: 0,
            within: None,
            inner: Vec::new(),
            is_instance: false,
            taken: Vec::new(),
            hiding: Vec::new(),
            hidden: Vec::new(),
            shortened: IndexSet::new(),
            base: 0,
        }
    }

    fn id(&mut self) -> NodeId {
        let id = NodeId(self.nodes);
        self.nodes += 1;
        id
    }

    fn node(&mut self, span: Span, kind: ExprKind) -> Expr {
        Expr {
            id: self.id(),
            span,
            kind,
        }
    }

    /// A block as an expression: one node, with one id.
    fn block_expr(block: Block) -> Expr {
        Expr {
            id: block.id,
            span: block.span,
            kind: ExprKind::Block(block),
        }
    }

    /// Open one nesting level, starting at the current token.
    fn enter(&mut self) -> Parsed<()> {
        if self.depth >= MAX_EXPRESSION_DEPTH {
            let message = format!(
                "expression is nested too deeply: the limit is {MAX_EXPRESSION_DEPTH} levels"
            );
            return Err(self.error(message).about("D16"));
        }
        self.depth += 1;
        Ok(())
    }

    /// `parse`, one nesting level deeper.
    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        self.enter()?;
        let found = parse(self)?;
        self.depth -= 1;
        Ok(found)
    }

    /// `parse` between brackets, where a struct literal is allowed again.
    fn bracketed<T>(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        let saved = std::mem::replace(&mut self.no_struct, false);
        let found = parse(self)?;
        self.no_struct = saved;
        Ok(found)
    }

    /// An expression of a header, which a `{` ends: a struct literal needs
    /// brackets around it (GRAMMAR.md §6.4).
    fn header(&mut self) -> Parsed<Box<Expr>> {
        let saved = std::mem::replace(&mut self.no_struct, true);
        let found = self.boxed_expr()?;
        self.no_struct = saved;
        Ok(found)
    }

    /// The block after a header, such as the condition of an `if` (D31).
    fn body(&mut self, place: &str) -> Parsed<Block> {
        if !self.at(K::LBrace) {
            let mut message = format!("expected '{{' {place}, found {}", self.tok());
            if self.at(K::Eq) && place.ends_with("condition") {
                message += ": to compare, write '=='";
            }
            return Err(self.error(message).about("D31"));
        }
        self.block(false)
    }

    // Token helpers.

    fn tok(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.tok().kind == kind
    }

    fn next_is(&self, kind: TokenKind) -> bool {
        (self.tokens.get(self.pos + 1)).is_some_and(|t| t.kind == kind)
    }

    /// Whether the `|` here opens the parameters of a closure, where it may also be an
    /// operator: `||`, or a name and what goes on with or ends the parameters.
    fn at_closure(&self) -> bool {
        let kind = |n: usize| self.tokens.get(self.pos + n).map(|t| t.kind);
        self.at(K::Pipe)
            && match kind(1) {
                Some(K::Pipe | K::Underscore) => true,
                Some(K::Ident) => {
                    matches!(
                        kind(2),
                        Some(K::Pipe | K::Comma | K::Colon | K::ColonColon | K::LBrace)
                    )
                }
                // `|(a, b)| a + b`, unlike `| (a + b)`.
                Some(K::LParen) => self
                    .after_parens(self.pos + 1)
                    .is_some_and(|n| matches!(self.tokens[n].kind, K::Pipe | K::Comma | K::Colon)),
                _ => false,
            }
    }

    fn advance(&mut self) -> Token {
        let token = self.tok().clone();
        if token.kind != K::Eof {
            self.pos += 1;
        }
        token
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        let found = self.at(kind);
        if found {
            self.advance();
        }
        found
    }

    fn expect(&mut self, kind: TokenKind, context: &str) -> Parsed<Token> {
        if self.at(kind) {
            return Ok(self.advance());
        }
        let space = if context.is_empty() { "" } else { " " };
        Err(self.error(format!(
            "expected '{}'{space}{context}, found {}",
            kind.text(),
            self.tok()
        )))
    }

    /// Consume `>` closing type arguments (GRAMMAR.md §4.3).
    ///
    /// `>>`, `>=` and `>>=` are split: their first `>` is consumed and the rest
    /// is left as a token, so `Array<Array<T, 1>>` and `Array<T, 1>= x` parse.
    fn expect_gt(&mut self) -> Parsed<()> {
        let rest = match self.tok().kind {
            K::GtGt => K::Gt,
            K::GtEq => K::Eq,
            K::GtGtEq => K::GtEq,
            _ => return self.expect(K::Gt, "to close the type arguments").map(drop),
        };
        let token = &mut self.tokens[self.pos];
        *token = Token {
            kind: rest,
            text: rest.text().into(),
            value: TokenValue::None,
            span: second_half(token.span),
        };
        Ok(())
    }

    fn ident(&mut self, context: &str) -> Parsed<Token> {
        if self.at(K::Ident) {
            return Ok(self.advance());
        }
        Err(self.error(format!(
            "expected an identifier {context}, found {}",
            self.tok()
        )))
    }

    fn name(&mut self, context: &str) -> Parsed<Str> {
        self.ident(context).map(|t| t.text)
    }

    // Names of other files (D28).

    /// `shapes::area`, if `first` is an imported module and a `::` follows.
    fn foreign(&mut self, first: &Token) -> Parsed<Option<Str>> {
        let Some(module) = self.names.imports.get(&first.text).cloned() else {
            return Ok(None);
        };
        if !self.eat(K::ColonColon) {
            return Ok(None);
        }
        let name = self.name("for something that the module declares");
        let full = member_path(&module, &name.map_err(|e| e.about("D28"))?);
        self.foreign.push((full.clone(), self.span(first.span)));
        Ok(Some(full))
    }

    /// The type that `name` is in this file, by its name in the program.
    fn own_type(&self, name: &Str) -> Str {
        if self.names.types.contains(name) && !self.open.contains(name) {
            self.names.full(name)
        } else {
            name.clone()
        }
    }

    /// The name that `first` starts, which the parser just took.
    fn type_name(&mut self, first: &Token) -> Parsed<Str> {
        let foreign = self.foreign(first)?;
        if foreign.is_none() && self.at(K::ColonColon) {
            return Err(self.not_imported(first));
        }
        Ok(foreign.unwrap_or_else(|| self.own_type(&first.text)))
    }

    /// `units::Point` where `units` can only be a module.
    fn not_imported(&self, first: &Token) -> Diagnostic {
        let name = &first.text;
        let is_library = MODULES.iter().any(|(own, ..)| *own == &**name);
        let folder = if is_library { MODULES_FOLDER } else { "" };
        let message =
            format!("module '{name}' isn't imported here: write 'import {folder}{name};'");
        Diagnostic::new("D28", message, first.span)
    }

    /// An error at the current token. The innermost construct being parsed
    /// gives its rule ([`Diagnostic::within`]).
    fn error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new("", message, self.tok().span)
    }

    /// From `start` to the end of the last consumed token.
    fn span(&self, start: Span) -> Span {
        start.to(self.tokens[self.pos.saturating_sub(1)].span)
    }

    /// Parse `item { "," item } [ "," ]` up to (not including) `close`.
    fn comma_list<T>(
        &mut self,
        close: TokenKind,
        mut item: impl FnMut(&mut Self) -> Parsed<T>,
    ) -> Parsed<Vec<T>> {
        let mut items = Vec::new();
        while !self.at(close) {
            items.push(item(self)?);
            if !self.eat(K::Comma) {
                break;
            }
        }
        Ok(items)
    }

    // Program and declarations (§3, §4).

    fn program(&mut self) -> Parsed<Program> {
        let start = self.tok().span;
        let mut body = Vec::new();
        while !self.at(K::Eof) {
            if self.eat(K::Semicolon) {
                continue;
            }
            if self.at(K::HashLBracket) {
                return Err(self.attribute());
            }
            if starts_item(self.tok().kind) || self.at_word() {
                let rule = item_rule(self.tok());
                let item = self.item().map_err(|e| e.within(rule))?;
                body.push(TopLevel::Item(item));
                body.extend(self.inner.drain(..).map(TopLevel::Item));
            } else {
                match self.statement(false).map_err(in_statement)? {
                    Statement::Stmt(stmt) => body.push(TopLevel::Stmt(stmt)),
                    _ => unreachable!("only a block has a tail or functions"),
                }
            }
        }
        Ok(Program {
            span: self.span(start),
            body,
            nodes: self.nodes,
            modules: Vec::new(),
            files: vec![std::mem::take(&mut self.names)],
            missing: Vec::new(),
            library: Vec::new(),
            foreign: std::mem::take(&mut self.foreign),
            unmarked: std::mem::take(&mut self.unmarked),
            aliased: std::mem::take(&mut self.aliased),
            has_ranges: self.ranges > 0,
            shortened: std::mem::take(&mut self.shortened),
            warnings: Vec::new(),
            problems: Vec::new(),
            tokens: Vec::new(),
            instances: Instances::default(),
        })
    }

    /// Why there is no attribute here (D17): `#[…]` is kept for those of the
    /// declaration after it. The two there were are declarations now (D30).
    fn attribute(&mut self) -> Diagnostic {
        let start = self.advance().span;
        // Rust has some that are keywords here, such as `#[inline]`.
        if !self.tok().text.starts_with(char::is_alphabetic) {
            let message = format!("expected an attribute's name, found {}", self.tok());
            return self.error(message).about("D17");
        }
        let name = self.advance().text;
        let declaration = match &*name {
            "parallel" => {
                // As they are written, each kind once.
                let counts = self.counts().unwrap_or_default();
                let blocks = self.tokens.iter().filter(|t| t.kind == K::Ident);
                let linked = blocks.filter_map(|t| number(&t.text)).max();
                Allocation::of_counts(&counts, linked.unwrap_or(0))
                    .unwrap_or_else(|| Allocation::of_kind(Kind::Logic, 4, 0))
                    .declaration()
            }
            "world" => "processors { main: world }".to_owned(),
            _ => {
                let message = format!("unknown attribute '{name}': Mist has none yet");
                return Diagnostic::new("D17", message, self.span(start));
            }
        };
        let message = format!("processors are a declaration, not an attribute:\n  {declaration}");
        Diagnostic::new("D17", message, self.span(start))
    }

    /// `(micro = 1, logic = 2)`, if that is what follows.
    fn counts(&mut self) -> Option<Vec<(Kind, u32)>> {
        self.expect(K::LParen, "").ok()?;
        let count = |parser: &mut Self| {
            let kind = parser.name("")?;
            parser.expect(K::Eq, "")?;
            let count = match parser.advance().value {
                TokenValue::Number(Number::Int(n)) => u32::try_from(n).ok().filter(|n| *n <= MOST),
                _ => None,
            };
            let known = Kind::named(&kind).zip(count);
            known.ok_or_else(|| parser.error(""))
        };
        self.comma_list(K::RParen, count).ok()
    }

    /// `processors { … }`, after its first word (D30).
    fn processors(&mut self) -> Parsed<Processors> {
        self.expect(K::LBrace, "to list the processors")?;
        let entries = self.comma_list(K::RBrace, Self::processor)?;
        self.expect(K::RBrace, "to close the processors")?;
        Ok(Processors { entries })
    }

    fn processor(&mut self) -> Parsed<ProcessorEntry> {
        let name = self.ident("for a processor, or for a kind to count")?;
        self.expect(K::Colon, "after the processor's name")?;
        let token = self.tok().clone();
        let value = match token.value {
            TokenValue::Number(n) => ProcessorValue::Count(n),
            TokenValue::Text(kind) if token.kind == K::Ident => ProcessorValue::Kind(kind),
            _ => {
                return Err(self.error(format!(
                    "expected a kind such as 'logic', or a number of processors, found {}",
                    self.tok()
                )));
            }
        };
        self.advance();
        Ok(ProcessorEntry {
            span: self.span(name.span),
            name: name.text,
            value,
        })
    }

    fn item(&mut self) -> Parsed<Item> {
        let id = self.id();
        let start = self.tok().span;
        let exported = self.eat(K::Export);
        self.open.clear();
        self.reject_public()?;
        self.reject_fn()?;
        let is_alone = !matches!(self.tok().kind, K::Func | K::Struct | K::Enum | K::Const)
            && !(self.at_word() && matches!(&*self.tok().text, TYPE | TRAIT));
        if exported && is_alone {
            let found = self.tok();
            let is_shared = !self.at_word() || &*found.text == EXPOSE;
            let message = if found.kind == K::Ident && is_shared {
                "'export' lets other files use a declaration; a variable that other processors \
                 read and write is declared with 'expose', as in 'expose job: number;'"
                    .to_owned()
            } else if found.kind == K::Impl {
                "the functions of an exported type are exported with it: write 'impl' alone"
                    .to_owned()
            } else {
                format!(
                    "expected 'func', 'struct', 'enum', 'const', 'type' or 'trait' after 'export', found \
                     {found}"
                )
            };
            return Err(self.error(message).about("D20"));
        }
        let kind = self.item_kind()?;
        Ok(Item {
            id,
            span: self.span(start),
            exported,
            kind,
        })
    }

    fn item_kind(&mut self) -> Parsed<ItemKind> {
        if self.eat_word(LINK) {
            let name = self.name("for the link name")?;
            self.expect(K::Eq, "after the link name")?;
            let block = self.block_name()?;
            self.expect(K::Semicolon, "after the link")?;
            return Ok(ItemKind::Link(Link { name, block }));
        }
        if self.eat(K::Import) {
            return self.import().map(ItemKind::Import);
        }
        if self.eat_word(EXPOSE) {
            let name = self.name("for the exposed variable's name")?;
            self.expect(K::Colon, "after the exposed variable's name")?;
            let ty = self.ty()?;
            self.expect(K::Semicolon, "after the exposed variable")?;
            return Ok(ItemKind::Expose(Expose { name, ty }));
        }
        if self.eat_word(REMOTE) {
            let name = self.name("for the remote processor's name")?;
            self.expect(K::Eq, "after the remote processor's name")?;
            let block = self.block_name()?;
            self.expect(K::LBrace, "to list the remote processor's variables")?;
            let fields = self.comma_list(K::RBrace, Self::struct_field)?;
            self.expect(K::RBrace, "to close the remote processor's variables")?;
            return Ok(ItemKind::Remote(Remote {
                name,
                block,
                fields,
            }));
        }
        if self.eat_word(PROCESSORS) {
            return self.processors().map(ItemKind::Processors);
        }
        if self.eat(K::Impl) {
            return self.implementation().map(ItemKind::Impl);
        }
        match self.tok().kind {
            K::Func => self.function(None).map(ItemKind::Function),
            K::Struct => self.structure().map(ItemKind::Struct),
            K::Enum => self.enumeration().map(ItemKind::Enum),
            K::Const => self.constant(None).map(ItemKind::Const),
            K::Ident if *self.tok().text == *TRAIT => self.trait_().map(ItemKind::Trait),
            K::Ident => self.alias().map(ItemKind::Alias),
            _ => unreachable!("`starts_item` names what starts a declaration"),
        }
    }

    /// Whether a word starts a declaration here that is a name elsewhere.
    fn at_word(&self) -> bool {
        starts_declaring(&self.tokens, self.pos)
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.at_word() && *self.tok().text == *word;
        if found {
            self.advance();
        }
        found
    }

    fn trait_(&mut self) -> Parsed<Trait> {
        self.advance();
        let name = self.name("for the trait's name")?;
        let name = self.names.full(&name);
        self.expect(K::LBrace, "to open the trait")?;
        // Its functions are generic over the type that has it.
        let itself = Generic {
            id: self.id(),
            name: SELF_TYPE.into(),
            span: self.tok().span,
            is_const: false,
            bounds: Vec::new(),
        };
        let itself = [itself];
        let mut members = Vec::new();
        while !self.eat(K::RBrace) {
            let id = self.id();
            let start = self.tok().span;
            self.reject_public()?;
            self.reject_fn()?;
            if !self.at(K::Func) && !self.at_operator() {
                let message = format!(
                    "expected 'func', 'operator' or '}}' in a trait, found {}",
                    self.tok()
                );
                return Err(self.error(message));
            }
            self.open = vec![SELF_TYPE.into()];
            let function = self.function(Some((&name, &itself)))?;
            members.push(Item {
                id,
                span: self.span(start),
                exported: false,
                kind: ItemKind::Function(function),
            });
        }
        Ok(Trait { name, members })
    }

    fn alias(&mut self) -> Parsed<Alias> {
        self.advance();
        let name = self.name("for the type's name")?;
        let name = self.names.full(&name);
        let generics = self.generics(true)?;
        if let Some((_, span)) = generics.iter().flat_map(|g| &g.bounds).next() {
            let message = "another name for a type has no bounds: the type itself has them";
            return Err(Diagnostic::new("D42", message, *span));
        }
        self.expect(K::Eq, "after the type's name")?;
        let ty = self.ty()?;
        self.expect(K::Semicolon, "after the type")?;
        Ok(Alias { name, generics, ty })
    }

    /// Whether `name`, which starts with `first`, is an alias, and not a type parameter.
    fn is_alias(&self, name: &Str, first: &Token) -> bool {
        self.names.aliases.contains(name) && !(first.text == *name && self.open.contains(name))
    }

    /// The type that the alias `name` stands for before `::` or `{`, where it needs a
    /// name, and its type arguments.
    fn meant(&mut self, name: &Str, first: &Token) -> Parsed<(Str, Vec<TypeArg>)> {
        let at = self.span(first.span);
        self.aliased.push((at, name.clone()));
        let wrong = |message: String| Err(Diagnostic::new("D42", message, at));
        let aliases = self.names.aliases.clone();
        let is_literal = self.at(K::LBrace);
        let mut args = Vec::new();
        if !is_literal && self.next_is(K::Lt) {
            self.advance();
            args = self.type_args()?;
            if !self.at(K::ColonColon) {
                return Err(self.error("expected '::' after a type's arguments"));
            }
        } else if aliases.is_generic(name) && !is_literal {
            return wrong(format!(
                "write what '{name}' leaves open, as in '{name}::<…>::…'"
            ));
        }
        // A literal doesn't say what a generic one leaves open.
        let is_open = is_literal && aliases.is_generic(name);
        let ty = if is_open {
            aliases.declared(name).clone()
        } else {
            aliases.applied(name, &args, at)?
        };
        let text = printer::type_text(&ty);
        match (ty.kind, aliases.named(name)) {
            (TypeKind::Named { name, args }, _) if !is_literal || !is_open && args.is_empty() => {
                Ok((name, args))
            }
            (_, None) => wrong(format!(
                "'{name}' stands for {text}, which is no struct or enum"
            )),
            (_, Some(own)) => wrong(format!(
                "a literal of a generic struct has its own name: '{own} {{ … }}'"
            )),
        }
    }

    /// The type that a pattern names `name`: what it is matched with says the rest.
    fn matched_type(&mut self, name: Str, first: &Token) -> Parsed<Str> {
        if let Some(TypeKind::Named { name, .. }) = self.itself(&name).map(|t| &t.kind) {
            return Ok(name.clone());
        }
        if !self.is_alias(&name, first) {
            return Ok(name);
        }
        let at = first.span;
        self.aliased.push((at, name.clone()));
        let own = self.names.aliases.named(&name).cloned();
        own.ok_or_else(|| {
            let message = format!("'{name}' stands for a type that is no struct or enum");
            Diagnostic::new("D42", message, at)
        })
    }

    /// `public`, which other languages have for `export` (SEMANTICS.md S16).
    fn reject_public(&self) -> Parsed<()> {
        let next = self.tokens.get(self.pos + 1);
        let is_pub = self.at(K::Ident)
            && &*self.tok().text == "pub"
            && next.is_some_and(|t| starts_item(t.kind) || t.kind == K::Ident);
        if !(self.at(K::Public) || is_pub) {
            return Ok(());
        }
        let message = format!(
            "Mist has no {}: write 'export' before a declaration that other files may use; the \
             functions of an exported type are exported with it",
            self.tok()
        );
        Err(self.error(message).about("S16"))
    }

    /// `fn f` and the like, which other languages have for `func f`, and `inline`, which
    /// programs once had. Two names in a row mean nothing in Mist, so a variable may still
    /// be called `fn`.
    fn reject_fn(&self) -> Parsed<()> {
        let word = self.tok();
        let is_declared = || {
            let next = &self.tokens[self.pos + 1];
            matches!(next.kind, K::Func | K::Export | K::Public | K::Ident)
        };
        if self.at(K::Ident) && *word.text == *INLINE && is_declared() {
            let message = "Mist has no 'inline': leave it out, as the compiler copies a \
                           function to where it is called wherever that is faster";
            return Err(self.error(message).about("D7"));
        }
        let is_word = matches!(&*word.text, "fn" | "fun" | "def" | "function");
        if !(is_word && self.next_is(K::Ident)) {
            return Ok(());
        }
        let message = format!("a function is declared with 'func', not {word}");
        Err(self.error(message).about("GRAMMAR.md §4.1"))
    }

    /// `use lib::shapes;`, `switch x {` and `do {`, which other languages have for
    /// something here. Each may still be a name, as `fn` may.
    fn reject_words(&self) -> Parsed<()> {
        if !self.at(K::Ident) {
            return Ok(());
        }
        let kind = self.tokens.get(self.pos + 1).map(|t| t.kind);
        let is_header = || {
            let next = self.after_parens(self.pos + 1);
            next.is_some_and(|n| self.tokens[n].kind == K::LBrace)
        };
        let (message, rule) = match &*self.tok().text {
            "use" if kind == Some(K::Ident) => {
                let path = self.tokens[self.pos + 1..].iter();
                let path = path
                    .take_while(|t| matches!(t.kind, K::Ident | K::ColonColon | K::Dot | K::Slash));
                let names = path.filter(|t| t.kind == K::Ident).map(|t| &*t.text);
                let path = names.collect::<Vec<_>>().join("/");
                (format!("Mist has no 'use': write 'import {path};'"), "D28")
            }
            "switch"
                if matches!(kind, Some(K::Ident | K::AtIdent | K::Number | K::Star))
                    && !self.names.functions.contains(&self.tok().text)
                    || kind == Some(K::LParen) && is_header() =>
            {
                let message =
                    "Mist has no 'switch': use 'match', as in 'match x { 1 => …, _ => … }'";
                (message.to_owned(), "GRAMMAR.md §6.7")
            }
            OPERATOR if self.is_operator_declared() => (OUTSIDE.to_owned(), "D49"),
            OVERLOAD if kind == Some(K::Func) => {
                let message = "'overload' adds a version to a function of a type: it goes in an \
                               'impl' block, as in 'impl Unit { overload func move(…) { … } }'";
                (message.to_owned(), "D48")
            }
            "do" if kind == Some(K::LBrace) => {
                let message =
                    "Mist has no 'do': use 'repeat { … } until c', which stops when 'c' is true";
                (message.to_owned(), "GRAMMAR.md §6.6")
            }
            _ => return Ok(()),
        };
        Err(self.error(message).about(rule))
    }

    /// `x = y = 2`: right after the `y`.
    fn reject_chained(&self) -> Parsed<()> {
        if assign_op(self.tok().kind).is_none() {
            return Ok(());
        }
        let message = "an assignment has no value to assign: write each on its own, as in \
                       '{ y = 2; x = y; }'";
        Err(self.error(message).about("GRAMMAR.md §5"))
    }

    /// The token after the `)` that closes the `(` that is at `open`.
    fn after_parens(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        let close = self.tokens[open..].iter().position(|t| {
            match t.kind {
                K::LParen => depth += 1,
                K::RParen => depth -= 1,
                _ => {}
            }
            depth == 0
        })?;
        let next = open + close + 1;
        (next < self.tokens.len()).then_some(next)
    }

    /// `var x`, which other languages have for `let mut x`.
    fn reject_var(&self) -> Parsed<()> {
        if !(self.at(K::Ident) && &*self.tok().text == "var") {
            return Ok(());
        }
        let is_parts = self.next_is(K::LParen)
            && (self.after_parens(self.pos + 1)).is_some_and(|n| self.tokens[n].kind == K::Eq);
        if is_parts {
            let message =
                "variables are declared with 'let', as in 'let (a, mut b) = …', not 'var'";
            return Err(self.error(message).about("D26"));
        }
        if !self.next_is(K::Ident) {
            return Ok(());
        }
        let message = "a variable is declared with 'let', or 'let mut' if it changes, not 'var'";
        Err(self.error(message).about("GRAMMAR.md §5"))
    }

    /// `elif c` and the like after the block of an `if`, for `else if c`.
    fn reject_elif(&self) -> Parsed<()> {
        let word = self.tok();
        let is_word = matches!(&*word.text, "elif" | "elsif" | "elseif");
        let kind = self.tokens.get(self.pos + 1).map(|t| t.kind);
        let is_condition = matches!(
            kind,
            Some(K::Ident | K::AtIdent | K::Number | K::True | K::False | K::Not | K::Bang)
        );
        // `elif(a);` may be a call; before a block, it is a condition.
        let is_header = || {
            let next = self.after_parens(self.pos + 1);
            let mut rest = next.into_iter().flat_map(|n| &self.tokens[n..]);
            let end = rest.find(|t| matches!(t.kind, K::LBrace | K::Semicolon | K::RBrace));
            end.is_some_and(|t| t.kind == K::LBrace)
        };
        if !(is_word && (is_condition || self.next_is(K::LParen) && is_header())) {
            return Ok(());
        }
        let message = format!("Mist has no {word}: use 'else if'");
        Err(self.error(message).about("GRAMMAR.md §6.5"))
    }

    /// `f<number>(…)` or `Vec<number, 8>::new()`, without the `::` that type arguments
    /// need in an expression (D27). `f<number, 2>(x)` may be two comparisons: it is
    /// noted, for when either the parser or the checker finds that it isn't.
    fn reject_type_args(&mut self, operand: &Expr) -> Parsed<()> {
        let method = match &operand.kind {
            ExprKind::Name(_) | ExprKind::Variant { .. } => None,
            ExprKind::Field { name, .. } => Some(name),
            _ => return Ok(()),
        };
        if !self.at(K::Lt) {
            return Ok(());
        }
        let Some(length) = type_args_length(&self.tokens[self.pos..]) else {
            return Ok(());
        };
        let args = &self.tokens[self.pos..self.pos + length];
        let close = args[length - 1].span;
        let Some(next) = self.tokens.get(self.pos + length) else {
            return Ok(());
        };
        let is_call = next.kind == K::LParen && next.span.start == close.end;
        let is_list = args.iter().any(|t| t.kind == K::Comma);
        if method.is_none() && next.kind == K::LBrace && !self.no_struct {
            let fields = &self.tokens[self.pos + length..];
            let is_type = self.names.types.contains(&self.tokens[self.pos - 1].text);
            if is_list && !is_type && !opens_fields(fields) {
                return Ok(());
            }
            let message = "a struct literal takes no type arguments: they follow from its fields, \
                           or from a type before the '='";
            let span = self.tok().span.to(close);
            return Err(Diagnostic::new("D27", message, span));
        }
        if !is_call && (method.is_some() || next.kind != K::ColonColon) {
            return Ok(());
        }
        let before = self.tokens[..self.pos].iter().rev();
        let name = before.take_while(|t| t.span.start >= operand.span.start);
        let name: Vec<&str> = name.map(|t| &*t.text).collect();
        let name: String = name.into_iter().rev().collect();
        let message =
            format!("type arguments in an expression need '::' before the '<': '{name}::<…>'");
        let error = match method {
            Some(name) => method_args(name, self.tok().span.to(close)),
            None => self.error(message).about("D27"),
        };
        if !(is_call && is_list) {
            return Err(error);
        }
        if let Some(next) = self.after_parens(self.pos + length) {
            self.unmarked.push(Unmarked {
                name: operand.span,
                close,
                end: self.tokens[next - 1].span,
                error,
            });
        }
        Ok(())
    }

    fn block_name(&mut self) -> Parsed<Str> {
        let block = self.name("for the linked block, such as 'message1'")?;
        if !block.ends_with(|c: char| c.is_ascii_digit()) {
            return Err(self.error(format!(
                "'{block}' isn't a linked block name: those end in a number, such as 'message1'"
            )));
        }
        Ok(block)
    }

    /// `import ../lib/shapes as s;`, after its first word (D28).
    fn import(&mut self) -> Parsed<Import> {
        let start = self.tok().span;
        let mut path = String::new();
        while self.eat(K::DotDot) {
            self.expect(K::Slash, "after '..'")?;
            path += "../";
        }
        let mut name = self.ident("for the module to import")?;
        path += &name.text;
        while self.eat(K::Slash) {
            if self.at(K::DotDot) {
                return Err(self.error("'..' only goes at the start of a path"));
            }
            name = self.ident("for the module to import")?;
            path = path + "/" + &name.text;
        }
        let span = self.span(start);
        if self.eat(K::As) {
            name = self.ident("for the module's name in this file")?;
        }
        self.expect(K::Semicolon, "after the import")?;
        Ok(Import {
            module: self.names.folder.module(&path).into(),
            path: path.into(),
            span,
            name: name.text,
            name_span: name.span,
        })
    }

    /// Whether `overload` is a word here: before a function (D48).
    fn at_overload(&self) -> bool {
        let next = self.tokens.get(self.pos + 1);
        self.at(K::Ident)
            && *self.tok().text == *OVERLOAD
            && next.is_some_and(|t| t.kind == K::Func || matches!(&*t.text, OPERATOR | INLINE))
    }

    /// Whether what starts here is `operator +(a: …`, which is no expression.
    fn is_operator_declared(&self) -> bool {
        let rest = &self.tokens[self.pos + 1..];
        let is_symbol = rest.first().is_some_and(|t| OPERATORS.contains(&&*t.text));
        let kinds = rest.iter().skip(1).take(3).map(|t| t.kind);
        is_symbol && kinds.eq([K::LParen, K::Ident, K::Colon])
    }

    /// The symbol after `operator`, or `compare` (D49).
    fn operator_symbol(&mut self) -> Parsed<Token> {
        if OPERATORS.contains(&&*self.tok().text) {
            return Ok(self.advance().clone());
        }
        let message = operator_error(self.tok().kind).unwrap_or_else(|| {
            let all: Vec<String> = OPERATORS.iter().map(|o| format!("'{o}'")).collect();
            let all = all.join(", ");
            format!(
                "expected an operator after '{OPERATOR}', one of {all}, found {}",
                self.tok()
            )
        });
        Err(self.error(message).about("D49"))
    }

    /// Whether `operator` is here, which is a word where a function of a type starts (D49).
    fn at_operator(&self) -> bool {
        self.at(K::Ident) && *self.tok().text == *OPERATOR
    }

    /// `impl Position { func …  func … }` (D24).
    fn implementation(&mut self) -> Parsed<Impl> {
        if self.at(K::Lt) {
            let message = "type parameters go after the type only, as in 'impl Stack<T>'";
            return Err(self.error(message).about("D27"));
        }
        let is_path = |t: &&Token| matches!(t.kind, K::Ident | K::ColonColon);
        let after = self.tokens[self.pos..].iter().find(|t| !is_path(t));
        let of = if after.is_some_and(|t| t.kind == K::For) {
            let first = self.ident("for the trait")?;
            let of = self.type_name(&first)?;
            let at = self.span(first.span);
            self.expect(K::For, "after the trait")?;
            Some((of, at))
        } else {
            None
        };
        let mut name = self.ident("for the type whose functions these are")?;
        let is_own = self.names.types.contains(&name.text) && !self.at(K::ColonColon);
        let full = self.type_name(&name)?;
        name.span = self.span(name.span);
        let generics = self.generics(false)?;
        self.itself = Some(owner_type(&full, &generics, name.span));
        self.expect(K::LBrace, "to open the 'impl' block")?;
        let mut members = Vec::new();
        while !self.eat(K::RBrace) {
            let id = self.id();
            let start = self.tok().span;
            self.reject_public()?;
            if self.at(K::Const) {
                let constant = self.constant(Some(&full)).map_err(|e| e.within("S21"))?;
                members.push(Item {
                    id,
                    span: self.span(start),
                    exported: false,
                    kind: ItemKind::Const(constant),
                });
                continue;
            }
            let overload = self.at_overload();
            if overload && of.is_some() {
                let message = "a trait's functions are the type's own: 'overload' goes in an \
                               'impl' block without 'for'";
                return Err(self.error(message).about("D48"));
            }
            if overload {
                self.advance();
                self.overloads += 1;
            }
            self.reject_public()?;
            self.reject_fn()?;
            if !self.at(K::Func) && !self.at_operator() {
                let message = format!(
                    "expected 'func', 'operator', 'const' or '}}' in an 'impl' block, found {}",
                    self.tok()
                );
                return Err(self.error(message));
            }
            // The type may have one of this name, or another file give it one.
            let file = self.tok().span.file;
            self.version = if overload {
                Some(format!("{VERSION}{file}_{}", self.overloads))
            } else {
                (!is_own && of.is_none()).then(|| format!("{VERSION}{file}"))
            };
            self.open.truncate(generics.len());
            let mut function = self.function(Some((&full, &generics)))?;
            function.overload = overload;
            members.push(Item {
                id,
                span: self.span(start),
                exported: false,
                kind: ItemKind::Function(function),
            });
        }
        self.itself = None;
        Ok(Impl {
            of,
            name: full,
            name_span: name.span,
            generics,
            members,
        })
    }

    /// What `name` stands for if it is `Self` in an `impl` block. A type of the program may
    /// be called that.
    fn itself(&self, name: &str) -> Option<&TypeExpr> {
        let is_own = name == SELF_TYPE && !self.names.is_written;
        let is_own = is_own && !self.names.types.contains(name);
        self.itself.as_ref().filter(|_| is_own)
    }

    /// `self`, `&self` or `&mut self`, the first parameter of a method of
    /// `owner` (D24).
    fn receiver(&mut self, (owner, generics): (&Str, &[Generic])) -> Option<Param> {
        let kinds = |n: usize| self.tokens.get(self.pos + n).map(|t| t.kind);
        let (length, mutable) = match (kinds(0), kinds(1)) {
            (Some(K::Amp), Some(K::Mut)) => (3, Some(true)),
            (Some(K::Amp), _) => (2, Some(false)),
            _ => (1, None),
        };
        let name = self.tokens.get(self.pos + length - 1)?;
        if name.kind != K::Ident || &*name.text != SELF {
            return None;
        }
        // `self: T` is refused with the other parameters.
        if self.tokens.get(self.pos + length)?.kind == K::Colon {
            return None;
        }
        let id = self.id();
        let start = self.tok().span;
        self.pos += length;
        let span = self.span(start);
        let named = match generics {
            // In a trait.
            [itself] if *itself.name == *SELF_TYPE => owner_type(&itself.name, &[], span),
            _ => owner_type(owner, generics, span),
        };
        let ty = match mutable {
            None => named,
            Some(mutable) => TypeExpr {
                span,
                kind: TypeKind::Ref {
                    inner: Box::new(named),
                    mutable,
                },
            },
        };
        Some(Param {
            id,
            span,
            name: SELF.into(),
            ty,
            default: None,
        })
    }

    /// `owner` is the type whose `impl` block it is in, and that block's names for
    /// what the type leaves open.
    fn function(&mut self, owner: Option<(&Str, &[Generic])>) -> Parsed<Function> {
        let start = self.pos;
        // A function sees none of the variables around it.
        let hiding = std::mem::take(&mut self.hiding);
        let is_operator = self.at_operator();
        self.advance();
        // `func *(…)`
        let kind = self.tok().kind;
        if !is_operator
            && (kind != K::Eq && operator_error(kind).is_some() || OPERATORS.contains(&kind.text()))
        {
            let text = kind.text();
            let message = operator_error(kind).unwrap_or_else(|| {
                format!("'{text}' is an operator, not a name: write 'operator {text}'")
            });
            return Err(self.error(message).about("D49"));
        }
        let symbol = match is_operator {
            true => Some(self.operator_symbol()?),
            false => None,
        };
        let name = match &symbol {
            Some(symbol) => symbol.text.clone(),
            None => self.name("for the function name")?,
        };
        let outer = owner.map_or(&[][..], |(_, generics)| generics);
        let mut generics = outer.to_vec();
        generics.extend(self.generics(true)?);
        self.expect(K::LParen, "after the function name")?;
        let receiver = owner.and_then(|owner| self.receiver(owner));
        let mut params: Vec<Param> = receiver.into_iter().collect();
        if params.is_empty() || self.eat(K::Comma) {
            params.extend(self.comma_list(K::RParen, Self::param)?);
        }
        // Each function given is a type parameter of its own (SEMANTICS.md S32).
        let written = generics.len();
        for p in &params {
            if let TypeKind::Function { name, .. } = &p.ty.kind {
                generics.push(Generic {
                    id: p.id,
                    name: name.clone(),
                    span: p.span,
                    is_const: false,
                    bounds: Vec::new(),
                });
            }
        }
        let hidden = generics.len() - written;
        self.expect(K::RParen, "to close the parameter list")?;
        let name = match &symbol {
            Some(symbol) => operator_name(symbol, &params, self.at(K::Arrow))?,
            None => name,
        };
        let name = match owner {
            Some((owner, _)) => {
                let version = self.version.take().unwrap_or_default();
                member_path(owner, &(name.to_string() + &version))
            }
            None => match self.names.inner(&name, self.tokens[start].span.start) {
                Some(full) => full.clone(),
                None => self.names.full(&name),
            },
        };
        let taken = std::mem::take(&mut self.taken);
        if self.at(K::Colon) {
            let message = "the type of a result follows '->', not ':'";
            return Err(self.error(message).about("GRAMMAR.md §4.1"));
        }
        let return_type = if self.eat(K::Arrow) {
            Some(match self.at(K::Func) {
                true => self.function_type("->").map_err(|e| e.within("D29"))?,
                false => self.ty()?,
            })
        } else {
            None
        };
        let around = self.within.replace(name.clone());
        let is_trait = matches!(outer, [itself] if *itself.name == *SELF_TYPE);
        let is_required = is_trait && self.at(K::Semicolon);
        let body = if is_required {
            Block {
                id: self.id(),
                span: self.advance().span,
                statements: Vec::new(),
                tail: None,
                is_unsafe: false,
            }
        } else {
            let mut body = self.block(false)?;
            self.take_apart(&mut body, taken);
            body
        };
        self.within = around;
        self.hiding = hiding;
        Ok(Function {
            name,
            owner: owner.map(|(owner, _)| owner.clone()),
            is_operator,
            generics: Generics {
                params: generics,
                outer: outer.len(),
                hidden,
                tokens: self.base + start..self.base + self.pos,
            },
            params,
            return_type,
            body,
            overload: false,
            is_required,
        })
    }

    /// `<T, const N>`, if there is one (D27). An `impl` block's list, `<T, N>`, only
    /// names what its type declares.
    fn generics(&mut self, declares: bool) -> Parsed<Vec<Generic>> {
        if !self.eat(K::Lt) {
            return Ok(Vec::new());
        }
        let list = self.comma_list(K::Gt, |p| {
            if !declares && p.at(K::Const) {
                let message = "'const' is written where the type is declared: an 'impl' block \
                               only names its parameters, as in 'impl Stack<T, N>'";
                return Err(p.error(message));
            }
            let is_const = p.eat(K::Const);
            let name = p.ident("for a type parameter")?;
            p.open.push(name.text.clone());
            let id = p.id();
            let mut bounds = Vec::new();
            if declares && !is_const && p.eat(K::Colon) {
                loop {
                    let first = p.ident("for a trait")?;
                    let bound = p.type_name(&first)?;
                    bounds.push((bound, p.span(first.span)));
                    if !p.eat(K::Plus) {
                        break;
                    }
                }
            }
            Ok(Generic {
                id,
                name: name.text,
                span: name.span,
                is_const,
                bounds,
            })
        });
        let list = list.map_err(|e| e.within("D27"))?;
        if list.is_empty() {
            return Err(self
                .error("expected a type parameter, found '>'")
                .about("D27"));
        }
        self.expect(K::Gt, "to close the type parameters")?;
        Ok(list)
    }

    fn param(&mut self) -> Parsed<Param> {
        let is_self = |t: &Token| t.kind == K::Ident && &*t.text == SELF;
        let first = &self.tokens[self.pos..];
        let first = first.iter().find(|t| !matches!(t.kind, K::Amp | K::Mut));
        if first.is_some_and(is_self) {
            let message = "'self' is the first parameter of a function in an 'impl' block, \
                           written 'self', '&self' or '&mut self', without a type";
            return Err(self.error(message).about("D24"));
        }
        let id = self.id();
        let start = self.tok().span;
        let name = self.parameter()?;
        self.expect(K::Colon, "after the parameter name")?;
        let ty = if self.at(K::Func) {
            self.function_type(&name).map_err(|e| e.within("D29"))?
        } else {
            self.ty()?
        };
        if self.at(K::Eq) && matches!(ty.kind, TypeKind::Function { .. }) {
            let message = "a parameter that is a function has no default";
            return Err(self.error(message).about("D29"));
        }
        let default = if self.eat(K::Eq) {
            Some(self.expr().map_err(|e| e.within("D25"))?)
        } else {
            None
        };
        Ok(Param {
            id,
            span: self.span(start),
            name,
            ty,
            default,
        })
    }

    /// The name of a parameter. For a pattern, that is one for what the pattern takes
    /// apart, which goes to [`Self::taken`].
    fn parameter(&mut self) -> Parsed<Str> {
        let (name, pattern) = self.named_value("for the parameter name")?;
        self.taken.extend(pattern.map(|p| (name.clone(), p)));
        Ok(name)
    }

    /// A name, `_`, or a pattern that takes a value apart, with a name for that value
    /// (D33).
    fn named_value(&mut self, context: &str) -> Parsed<(Str, Option<Pattern>)> {
        if self.eat(K::Underscore) {
            return Ok((NOTHING.into(), None));
        }
        let is_path = self.next_is(K::ColonColon) || self.next_is(K::LBrace);
        if self.at(K::LParen) || self.at(K::Ident) && is_path {
            let pattern = self.pattern().map_err(|e| e.within("D33"))?;
            return Ok((unnamed(pattern.id), Some(pattern)));
        }
        let name = self.name(context)?;
        self.hide(&name);
        Ok((name, None))
    }

    /// Starts `body` with a `let` for each of the patterns, which gives names to the parts of
    /// a value.
    fn take_apart(&mut self, body: &mut Block, taken: Vec<(Str, Pattern)>) {
        let mut lets = Vec::new();
        for (name, pattern) in taken {
            let span = pattern.span;
            let value = self.node(span, ExprKind::Name(name));
            let kind = StmtKind::Destructure(Box::new(Destructure {
                pattern,
                ty: None,
                value,
                otherwise: None,
            }));
            let id = self.id();
            lets.push(Stmt { id, span, kind });
        }
        body.statements.splice(0..0, lets);
    }

    /// `func(A, B) -> C`, the type of the parameter `name`.
    fn function_type(&mut self, name: &str) -> Parsed<TypeExpr> {
        let start = self.expect(K::Func, "")?.span;
        self.expect(K::LParen, "to open the parameter types")?;
        let params = self.comma_list(K::RParen, Self::ty)?;
        self.expect(K::RParen, "to close the parameter types")?;
        let result = if self.eat(K::Arrow) {
            Some(Box::new(self.ty()?))
        } else {
            None
        };
        Ok(TypeExpr {
            span: self.span(start),
            kind: TypeKind::Function {
                name: format!("func {name}").into(),
                params,
                result,
            },
        })
    }

    /// `|x, y: number| body` or `|x| -> number { … }`.
    fn closure(&mut self) -> Parsed<Expr> {
        let start = self.expect(K::Pipe, "")?.span;
        let loops = std::mem::take(&mut self.loops);
        // Those of a function around, if this is in a default.
        let around = std::mem::take(&mut self.taken);
        let hiding = self.hiding.len();
        let params = self.comma_list(K::Pipe, Self::closure_param)?;
        let taken = std::mem::replace(&mut self.taken, around);
        self.expect(K::Pipe, "to close the closure's parameters")?;
        let (result, mut body) = if self.eat(K::Arrow) {
            let result = self.ty()?;
            (Some(result), self.block(false).map(Self::block_expr)?)
        } else {
            (None, self.bracketed(Self::body_value)?)
        };
        self.hiding.truncate(hiding);
        if !taken.is_empty() {
            let mut block = self.block_of(body.span, Vec::new());
            self.take_apart(&mut block, taken);
            block.tail = Some(Box::new(body));
            body = Self::block_expr(block);
        }
        self.loops = loops;
        let span = self.span(start);
        let body = Box::new(body);
        let closure = Closure {
            params,
            result,
            body,
        };
        Ok(self.node(span, ExprKind::Closure(closure)))
    }

    fn closure_param(&mut self) -> Parsed<Param> {
        let id = self.id();
        let start = self.tok().span;
        let name = self.parameter()?;
        let span = self.span(start);
        let ty = if self.eat(K::Colon) {
            self.ty()?
        } else {
            TypeExpr {
                span,
                kind: TypeKind::Inferred,
            }
        };
        Ok(Param {
            id,
            span: self.span(start),
            name,
            ty,
            default: None,
        })
    }

    fn structure(&mut self) -> Parsed<Struct> {
        self.expect(K::Struct, "")?;
        let name = self.name("for the struct name")?;
        let name = self.names.full(&name);
        let generics = self.generics(true)?;
        self.expect(K::LBrace, "to open the struct body")?;
        let fields = self.comma_list(K::RBrace, Self::field_with_default)?;
        self.expect(K::RBrace, "to close the struct body")?;
        Ok(Struct {
            name,
            generics,
            fields,
            variants: Vec::new(),
        })
    }

    fn struct_field(&mut self) -> Parsed<StructField> {
        let id = self.id();
        let name = self.ident("for the field name")?;
        self.expect(K::Colon, "after the field name")?;
        let ty = self.ty()?;
        Ok(StructField {
            id,
            span: self.span(name.span),
            name: name.text,
            ty,
            default: None,
        })
    }

    /// A field of a struct, which may have a default (D37).
    fn field_with_default(&mut self) -> Parsed<StructField> {
        let mut field = self.struct_field()?;
        if self.eat(K::Eq) {
            field.default = Some(self.expr()?);
            field.span = self.span(field.span);
        }
        Ok(field)
    }

    fn enumeration(&mut self) -> Parsed<Enum> {
        self.expect(K::Enum, "")?;
        let name = self.name("for the enum name")?;
        let name = self.names.full(&name);
        let generics = self.generics(true)?;
        self.expect(K::LBrace, "to open the enum body")?;
        let mut fields = Vec::new();
        let variants = self.comma_list(K::RBrace, |p| p.variant(&mut fields))?;
        self.expect(K::RBrace, "to close the enum body")?;
        if fields.is_empty() {
            if let Some(g) = generics.first() {
                let message = "an enum has type parameters only if its variants hold values";
                return Err(Diagnostic::new("D27", message, g.span));
            }
            return Ok(Enum {
                name,
                variants,
                data: None,
            });
        }
        if let Some(v) = variants.iter().find(|v| v.number.is_some()) {
            let message = "the variants of an enum that holds values have no numbers";
            return Err(Diagnostic::new("D32", message, v.span));
        }
        let data = Struct {
            name: name.clone(),
            generics,
            fields,
            variants: variants
                .iter()
                .map(|v| (v.name.clone(), v.values))
                .collect(),
        };
        Ok(Enum {
            name,
            variants,
            data: Some(data),
        })
    }

    /// A variant, whose values are added to `fields`.
    fn variant(&mut self, fields: &mut Vec<StructField>) -> Parsed<Variant> {
        let start = self.tok().span;
        let name = self.name("for the variant name")?;
        let mut values = 0;
        if self.eat(K::LParen) {
            let types = self.comma_list(K::RParen, Self::ty)?;
            if types.is_empty() {
                let message = "expected the type of a value: a variant that holds none has no '()'";
                return Err(self.error(message).about("D32"));
            }
            self.expect(K::RParen, "to close the variant's values")?;
            values = types.len();
            for (n, ty) in types.into_iter().enumerate() {
                fields.push(StructField {
                    id: self.id(),
                    span: ty.span,
                    name: value_field(&name, n),
                    ty,
                    default: None,
                });
            }
        }
        let number = if self.eat(K::Eq) {
            let is_negative = self.eat(K::Minus);
            let TokenValue::Number(n) = self.tok().value else {
                let error = self.error(format!(
                    "expected the variant's number, found {}",
                    self.tok()
                ));
                return Err(error.about("D23"));
            };
            self.advance();
            Some(if is_negative { -n } else { n })
        } else {
            None
        };
        Ok(Variant {
            name,
            number,
            values,
            span: self.span(start),
        })
    }

    /// `const NAME: T = value;` (D19).
    fn constant(&mut self, owner: Option<&Str>) -> Parsed<Const> {
        self.expect(K::Const, "")?;
        let name = self.name("for the constant's name")?;
        let ty = if self.eat(K::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        self.expect(K::Eq, "after the constant's name: it needs a value")?;
        let value = self.expr()?;
        self.expect(K::Semicolon, "after the constant")?;
        Ok(Const {
            name: owner.map_or(name.clone(), |owner| member_path(owner, &name)),
            owner: owner.cloned(),
            ty,
            value,
        })
    }

    // Types (§4.3).

    /// Each type, including each `&` and type argument, is a level (D16).
    fn ty(&mut self) -> Parsed<TypeExpr> {
        self.nested(Self::type_body)
            .map_err(|e| e.within("GRAMMAR.md §4.3"))
    }

    /// `[number; 3]` and `number[]`, as other languages write the type of an array.
    fn reject_array_type(&self) -> Parsed<()> {
        if !self.at(K::LBracket) {
            return Ok(());
        }
        let message = "the type of an array is 'Array<T, N>', as in 'Array<number, 3>'";
        Err(self.error(message).about("GRAMMAR.md §4.3"))
    }

    fn type_body(&mut self) -> Parsed<TypeExpr> {
        let start = self.tok().span;
        let kind = if self.eat(K::Amp) {
            let mutable = self.eat(K::Mut);
            let inner = Box::new(self.ty()?);
            TypeKind::Ref { inner, mutable }
        } else if self.eat(K::LParen) {
            let parts = self.comma_list(K::RParen, Self::ty)?;
            if parts.len() == 1 {
                return Err(self.error(ONE_PART).about("D26"));
            }
            self.expect(K::RParen, "to close the tuple type")?;
            if parts.is_empty() {
                TypeKind::Unit
            } else {
                TypeKind::Tuple(parts)
            }
        } else if self.at(K::Func) {
            let message = "a function type can only be the type of a parameter, a 'let' or a result, as in 'func \
                           apply(f: func(number) -> number)'";
            return Err(self.error(message).about("D29"));
        } else {
            self.reject_array_type()?;
            let name = self.ident("for a type")?;
            let first = name;
            if let Some(itself) = self.itself(&first.text) {
                let kind = itself.kind.clone();
                let span = first.span;
                return Ok(TypeExpr { span, kind });
            }
            let name = self.type_name(&first)?;
            self.reject_array_type()?;
            let at = self.span(start);
            let args = if self.at(K::Lt) {
                self.type_args()?
            } else {
                Vec::new()
            };
            if self.is_alias(&name, &first) {
                let ty = self.names.aliases.applied(&name, &args, at)?;
                self.aliased.push((at, name));
                return Ok(ty);
            }
            TypeKind::Named { name, args }
        };
        Ok(TypeExpr {
            span: self.span(start),
            kind,
        })
    }

    /// `<number, 8>`.
    fn type_args(&mut self) -> Parsed<Vec<TypeArg>> {
        self.expect(K::Lt, "before the type arguments")?;
        let args = self.comma_list(K::Gt, Self::type_arg)?;
        self.expect_gt()?;
        Ok(args)
    }

    fn type_arg(&mut self) -> Parsed<TypeArg> {
        if !self.at(K::Number) && !self.at_length() {
            let ty = self.ty()?;
            if length_op(self.tok().kind).is_none() {
                return Ok(TypeArg::Type(ty));
            }
            return self.length_after(Length::Name(ty)).map(TypeArg::Length);
        }
        Ok(match self.length()? {
            Length::Number(n) => TypeArg::Size(n),
            Length::Name(ty) => TypeArg::Type(ty),
            length => TypeArg::Length(length),
        })
    }

    /// Whether the `(` here opens a part of a length and not a tuple: nothing in a length
    /// has a comma.
    fn at_length(&self) -> bool {
        if !self.at(K::LParen) {
            return false;
        }
        let Some(end) = self.after_parens(self.pos) else {
            return false;
        };
        let inside = &self.tokens[self.pos..end];
        let is_calculated = |t: &Token| t.kind == K::Number || length_op(t.kind).is_some();
        !inside.iter().any(|t| t.kind == K::Comma)
            && (inside.iter().any(is_calculated) || length_op(self.tokens[end].kind).is_some())
    }

    /// `(N + 1) * 2`: only what can't end the type arguments, so no `>` (D27).
    fn length(&mut self) -> Parsed<Length> {
        let first = self.length_part()?;
        self.length_after(first)
    }

    /// The rest of a length that starts with `first`.
    fn length_after(&mut self, first: Length) -> Parsed<Length> {
        let first = self.length_level(first, PRODUCT)?;
        self.length_level(first, PRODUCT - 1)
    }

    /// `first` and what the operators of `level` after it join to it.
    fn length_level(&mut self, first: Length, level: u8) -> Parsed<Length> {
        let mut rest = Vec::new();
        while let Some((_, op)) = length_op(self.tok().kind).filter(|(l, _)| *l == level) {
            self.advance();
            let part = self.length_part()?;
            let part = if level < PRODUCT {
                self.length_level(part, PRODUCT)?
            } else {
                part
            };
            rest.push((op, part));
        }
        Ok(if rest.is_empty() {
            first
        } else {
            Length::Chain(Box::new(first), rest)
        })
    }

    fn length_part(&mut self) -> Parsed<Length> {
        if self.eat(K::LParen) {
            let inner = self.nested(Self::length)?;
            self.expect(K::RParen, "to close the parenthesis")?;
            return Ok(inner);
        }
        let TokenValue::Number(value) = self.tok().value else {
            return self.ty().map(Length::Name);
        };
        self.advance();
        match value {
            Number::Int(n) => Ok(Length::Number(n)),
            Number::Float(_) => Err(self.error("type arguments must be whole numbers")),
        }
    }

    // Statements and blocks (§2, §5).

    /// A block is a level: blocks nest through statements without `expr`.
    fn block(&mut self, is_unsafe: bool) -> Parsed<Block> {
        self.nested(|p| p.block_body(is_unsafe))
    }

    fn block_body(&mut self, is_unsafe: bool) -> Parsed<Block> {
        let id = self.id();
        let open = self.expect(K::LBrace, "to open a block");
        let start = open.map_err(in_statement)?.span;
        let hiding = self.hiding.len();
        self.declare_inner(start);
        let (statements, tail) = self.bracketed(|p| {
            let mut statements = Vec::new();
            let mut tail = None;
            while !p.at(K::RBrace) {
                if p.at(K::Eof) {
                    let message = "expected '}' to close the block, found end of file";
                    return Err(in_statement(p.error(message)));
                }
                if p.eat(K::Semicolon) {
                    continue;
                }
                match p.statement(true).map_err(in_statement)? {
                    Statement::Stmt(stmt) => statements.push(stmt),
                    Statement::Declared => {}
                    Statement::Tail(expr) => {
                        tail = Some(Box::new(expr));
                        break;
                    }
                }
            }
            p.expect(K::RBrace, "to close the block")
                .map_err(in_statement)?;
            Ok((statements, tail))
        })?;
        self.hidden = self.hiding.split_off(hiding);
        Ok(Block {
            id,
            span: self.span(start),
            statements,
            tail,
            is_unsafe,
        })
    }

    /// The functions that the block opened at `start` declares are seen up to `end`.
    fn end_nested(&mut self, start: usize, end: usize) {
        for n in &mut self.names.nested {
            if n.block.start == start {
                n.block.end = end;
            }
        }
    }

    /// Notes the functions that the block opened at `open` declares: all of it sees them.
    fn declare_inner(&mut self, open: Span) {
        let Some(within) = self.within.as_ref().filter(|_| !self.is_instance) else {
            return;
        };
        let mut depth = 0usize;
        let mut found = Vec::new();
        let mut end = open.start;
        for (n, t) in self.tokens[self.pos..].iter().enumerate() {
            end = t.span.start;
            match t.kind {
                K::LBrace | K::LParen | K::LBracket => depth += 1,
                K::RBrace | K::RParen | K::RBracket if depth == 0 => break,
                K::RBrace | K::RParen | K::RBracket => depth -= 1,
                K::Func if depth == 0 => {
                    let name = &self.tokens[self.pos + n + 1];
                    if name.kind == K::Ident {
                        found.push((name.text.clone(), member_path(within, &name.text)));
                    }
                }
                _ => {}
            }
        }
        let nested = found.into_iter().map(|(name, full)| Nested {
            name,
            full,
            block: open.start..end,
        });
        self.names.nested.extend(nested);
    }

    /// A function in the body of another. It sees nothing of what is around it.
    #[inline(never)] // as `destructure`
    fn inner_function(&mut self) -> Parsed<()> {
        let id = self.id();
        let start = self.tok().span;
        let loops = std::mem::take(&mut self.loops);
        let open = std::mem::take(&mut self.open);
        let function = self.function(None)?;
        self.loops = loops;
        self.open = open;
        if !self.is_instance {
            self.inner.push(Item {
                id,
                span: self.span(start),
                exported: false,
                kind: ItemKind::Function(function),
            });
        }
        Ok(())
    }

    /// Parse one statement.
    ///
    /// Gives a tail instead when it is a block's final expression: an
    /// expression with no `;` directly before `}`.
    fn statement(&mut self, allow_tail: bool) -> Parsed<Statement> {
        let start = self.tok().span;
        if self.eat(K::Let) {
            if self.at(K::Mut) && self.next_is(K::LParen) {
                let message =
                    "'mut' goes before each name that changes, as in 'let (mut a, b) = …'";
                return Err(self.error(message).about("D26"));
            }
            let is_pattern = matches!(self.tok().kind, K::LParen | K::Underscore)
                || self.at(K::Ident) && (self.next_is(K::ColonColon) || self.next_is(K::LBrace))
                || self.next_is(K::LParen) && short_owner(&self.tok().text).is_some();
            let kind = if is_pattern {
                let rule = if self.at(K::LParen) { "D26" } else { "D33" };
                StmtKind::Destructure(self.destructure().map_err(|e| e.within(rule))?)
            } else {
                StmtKind::Let(self.binding(start)?)
            };
            if matches!(kind, StmtKind::Let(_)) && self.at(K::Else) {
                let message = "a name matches every value, so there is nothing for an 'else': it \
                               goes with a pattern such as 'let Option::Some(x) = …'";
                return Err(self.error(message).about("D34"));
            }
            return self.finish(kind, start);
        }
        if self.at_jump() {
            let kind = self.jump()?;
            if allow_tail && self.at(K::RBrace) {
                return Ok(self.stmt(kind, start));
            }
            return self.finish(kind, start);
        }
        // No other statement starts with `name:` (GRAMMAR.md D22).
        if self.at(K::Ident) && self.tokens[self.pos + 1].kind == K::Colon {
            self.label = self.jump_label();
            self.advance();
            if !matches!(self.tok().kind, K::While | K::Repeat | K::For) && !self.at_loop() {
                let message = format!(
                    "expected 'while', 'repeat', 'loop' or 'for' after a label, found {}",
                    self.tok()
                );
                return Err(self.error(message).about("D22"));
            }
        }

        if self.at(K::Const) {
            let message =
                "a constant is declared outside of functions and blocks, where all of them see it";
            return Err(self.error(message).about("D19"));
        }
        self.reject_fn()?;
        self.reject_var()?;
        self.reject_words()?;
        self.reject_public()?;
        if self.within.is_some() && self.at(K::Func) {
            self.inner_function().map_err(|e| e.within("D41"))?;
            return Ok(Statement::Declared);
        }
        // At the top level, a declaration isn't parsed as a statement.
        if starts_item(self.tok().kind) || self.at_word() {
            let place = if self.at(K::Func) {
                "at the top level or in a function"
            } else {
                "outside of functions and blocks"
            };
            let message = format!("{} starts a declaration, which goes {place}", self.tok());
            return Err(self.error(message).about("D6"));
        }

        if starts_block_like(self.tok().kind) || self.at_loop() || self.at_draw() {
            // A statement that starts with a block-like expression ends at
            // its closing `}` and needs no `;` (GRAMMAR.md §2).
            let word = self.tok().to_string();
            let expr = self.primary()?;
            // Those that could start the next statement are up to the checker.
            let is_operand = !matches!(self.tok().kind, K::Minus | K::Star | K::StarStar | K::Amp);
            let is_operand = is_operand && !self.at_closure();
            if is_operand && binary_op(self.tok().kind).is_some() {
                let message = ends_at_brace(&word, self.tok());
                return Err(Diagnostic::new("D5", message, expr.span));
            }
            let terminated = self.eat(K::Semicolon);
            if !terminated && allow_tail && self.at(K::RBrace) {
                return Ok(Statement::Tail(expr));
            }
            return Ok(self.stmt(StmtKind::Expr { expr, terminated }, start));
        }

        let expr = match self.assignment_or_value()? {
            Ok(assignment) => return self.finish(assignment, start),
            Err(expr) => expr,
        };
        if allow_tail && self.at(K::RBrace) {
            return Ok(Statement::Tail(expr));
        }
        if allow_tail && !self.at(K::Semicolon) {
            let message = format!(
                "expected ';' after the statement, or '}}' to end the block, found {}",
                self.tok()
            );
            return Err(self.error(message).about("D5"));
        }
        let terminated = true;
        self.finish(StmtKind::Expr { expr, terminated }, start)
    }

    /// `x = 2` or `(a, b) = (b, a)`, or else the value that is here.
    fn assignment_or_value(&mut self) -> Parsed<Result<StmtKind, Expr>> {
        if self.assigns_parts() {
            let targets = self.targets().map_err(|e| e.within("D38"))?;
            self.expect(K::Eq, "")?;
            let value = self.expr()?;
            return Ok(Ok(StmtKind::AssignParts { targets, value }));
        }
        let expr = self.expr()?;
        let Some(op) = assign_op(self.tok().kind) else {
            return Ok(Err(expr));
        };
        self.advance();
        let target = assignable(expr)?;
        let value = self.expr()?;
        Ok(Ok(StmtKind::Assign { target, op, value }))
    }

    /// The body of a `match` arm or of a closure: a value, or an assignment, which is a
    /// block of that one statement (D50).
    fn body_value(&mut self) -> Parsed<Expr> {
        let start = self.tok().span;
        let kind = match self.assignment_or_value()? {
            Ok(assignment) => assignment,
            Err(expr) => return Ok(expr),
        };
        self.reject_chained()?;
        let span = self.span(start);
        let id = self.id();
        let block = self.block_of(span, vec![Stmt { id, span, kind }]);
        Ok(Self::block_expr(block))
    }

    /// Whether a statement is `(a, b) = …`: whether an `=` follows its brackets (D38).
    fn assigns_parts(&self) -> bool {
        let mut depth = 0usize;
        if !self.at(K::LParen) {
            return false;
        }
        for (n, t) in self.tokens[self.pos..].iter().enumerate() {
            match t.kind {
                K::LParen => depth += 1,
                K::RParen => depth -= 1,
                K::Semicolon | K::Eof => return false,
                _ => {}
            }
            if depth == 0 {
                return self.tokens[self.pos + n + 1].kind == K::Eq;
            }
        }
        false
    }

    /// `(a, b.x, _)` before the `=` (D38).
    fn targets(&mut self) -> Parsed<Vec<Target>> {
        self.expect(K::LParen, "")?;
        let targets = self.bracketed(|p| {
            p.comma_list(K::RParen, |p| {
                let start = p.tok().span;
                if p.eat(K::Underscore) {
                    return Ok(Target::Nowhere);
                }
                if p.at(K::LParen) {
                    let parts = p.nested(Self::targets)?;
                    return Ok(Target::Parts(p.span(start), parts));
                }
                Ok(Target::Place(assignable(p.expr()?)?))
            })
        })?;
        if targets.len() < 2 {
            let message = "expected two places or more, as in '(a, b) = (b, a)': one needs no '()'";
            return Err(self.error(message));
        }
        self.expect(K::RParen, "to close the places")?;
        Ok(targets)
    }

    fn at_jump(&self) -> bool {
        matches!(self.tok().kind, K::Return | K::Break | K::Continue)
    }

    /// `return x`, `break x` or `continue`, up to where a value ends.
    fn jump(&mut self) -> Parsed<StmtKind> {
        match self.advance().kind {
            K::Return if self.ends_value() => Ok(StmtKind::Return(None)),
            K::Return => self.expr().map(|value| StmtKind::Return(Some(value))),
            K::Break => self.leaving().map_err(|e| e.within("D39")),
            _ => Ok(StmtKind::Continue(self.jump_label())),
        }
    }

    /// A jump where a value is due, which never gets one: a block of that one statement
    /// (D45).
    #[inline(never)] // as `destructure`
    fn jump_value(&mut self) -> Parsed<Expr> {
        let start = self.tok().span;
        let kind = self.jump()?;
        let span = self.span(start);
        let id = self.id();
        let block = self.block_of(span, vec![Stmt { id, span, kind }]);
        Ok(Self::block_expr(block))
    }

    /// Whether what may follow a value is here, and so none is.
    fn ends_value(&self) -> bool {
        self.ends_value_at(self.pos)
    }

    fn ends_value_at(&self, at: usize) -> bool {
        let kind = self.tokens.get(at).map(|t| t.kind);
        matches!(
            kind,
            None | Some(
                K::Semicolon | K::Comma | K::RBrace | K::RParen | K::RBracket | K::Else | K::Eof
            )
        )
    }

    /// What follows `break`: a name is the label of a loop around, if one has it (D39).
    fn leaving(&mut self) -> Parsed<StmtKind> {
        let mut label = None;
        if self.at(K::Ident) {
            let name = &self.tok().text;
            let is_known = self.loops.iter().any(|(l, _)| l.as_ref() == Some(name));
            let takes_value = self.loops.last().is_some_and(|(_, gives)| *gives);
            if is_known || self.ends_value_at(self.pos + 1) && !takes_value {
                label = self.jump_label();
            }
        }
        let has_value = !self.ends_value();
        let value = has_value.then(|| self.expr()).transpose()?;
        Ok(StmtKind::Break { label, value })
    }

    /// Whether a `loop { … }` starts here. It is a name in the header of a block (D39).
    fn at_draw(&self) -> bool {
        starts_drawing(&self.tokens, self.pos)
    }

    fn at_loop(&self) -> bool {
        self.is_loop(self.pos)
    }

    fn is_loop(&self, at: usize) -> bool {
        let kind = |n: usize| self.tokens.get(at + n).map(|t| t.kind);
        kind(0) == Some(K::Ident)
            && *self.tokens[at].text == *LOOP
            && kind(1) == Some(K::LBrace)
            && !self.no_struct
    }

    #[inline(never)] // as `destructure`
    fn endless(&mut self) -> Parsed<Expr> {
        let word = self.advance().span;
        let label = self.label.take();
        let start = label.as_ref().map_or(word, |l| l.span);
        let body = self.lap(label.as_ref(), true, |p| p.block(false))?;
        let span = self.span(start);
        Ok(self.node(span, ExprKind::Loop { label, body }))
    }

    /// `parse`, for the body of a loop.
    fn lap(
        &mut self,
        label: Option<&Label>,
        gives: bool,
        parse: impl FnOnce(&mut Self) -> Parsed<Block>,
    ) -> Parsed<Block> {
        self.loops.push((label.map(|l| l.name.clone()), gives));
        let body = parse(self)?;
        self.loops.pop();
        Ok(body)
    }

    /// The label at the current token, if one is there.
    fn jump_label(&mut self) -> Option<Label> {
        self.at(K::Ident).then(|| {
            let Token { text, span, .. } = self.advance();
            Label { name: text, span }
        })
    }

    fn stmt(&mut self, kind: StmtKind, start: Span) -> Statement {
        Statement::Stmt(Stmt {
            id: self.id(),
            span: self.span(start),
            kind,
        })
    }

    /// Require the terminating `;`.
    fn finish(&mut self, kind: StmtKind, start: Span) -> Parsed<Statement> {
        if !self.eat(K::Semicolon) {
            let message = format!("expected ';' after the statement, found {}", self.tok());
            return Err(self.error(message).about("D5"));
        }
        Ok(self.stmt(kind, start))
    }

    fn binding(&mut self, start: Span) -> Parsed<Let> {
        let mutable = self.eat(K::Mut);
        let name = self.name("after 'let'")?;
        let ty = if self.eat(K::Colon) {
            Some(match self.at(K::Func) {
                true => self.function_type(&name).map_err(|e| e.within("D29"))?,
                false => self.ty()?,
            })
        } else {
            None
        };
        let value = if self.eat(K::Eq) {
            Some(self.expr()?)
        } else {
            None
        };
        if ty.is_none() && value.is_none() {
            return Err(Diagnostic::new(
                "S10",
                format!("'let {name}' needs a type annotation or a value"),
                self.span(start),
            ));
        }
        self.hide(&name);
        Ok(Let {
            name,
            mutable,
            ty,
            value,
        })
    }

    /// `(a, mut b, _): T = value`, after `let` (D26, D33), and an `else` (D34).
    #[inline(never)] // it would take room on the stack in each nested block
    fn destructure(&mut self) -> Parsed<Box<Destructure>> {
        let pattern = self.pattern()?;
        let ty = if self.eat(K::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        self.expect(K::Eq, "after the names: they need a value")?;
        let value = self.expr()?;
        let otherwise = if self.eat(K::Else) {
            Some(self.block(false)?)
        } else {
            None
        };
        Ok(Box::new(Destructure {
            pattern,
            ty,
            value,
            otherwise,
        }))
    }

    // Expressions (§6).

    /// Parse an expression, one nesting level deeper (GRAMMAR.md D16).
    ///
    /// Every expression nested in another one passes through here, except the
    /// operands of prefix operators and `**`, which `operators` and `unary`
    /// count themselves. The precedence levels below are not separate levels.
    fn expr(&mut self) -> Parsed<Expr> {
        // In a header, nothing would be left to run.
        if self.at_jump() && !self.no_struct {
            return self.nested(Self::jump_value);
        }
        self.nested(Self::operators)
    }

    fn boxed_expr(&mut self) -> Parsed<Box<Expr>> {
        self.expr().map(Box::new)
    }

    fn unary_node(&mut self, op: UnaryOp, start: Span, operand: Expr) -> Expr {
        let span = start.to(operand.span);
        let operand = Box::new(operand);
        self.node(span, ExprKind::Unary { op, operand })
    }

    fn binary_node(&mut self, op: BinaryOp, left: Expr, right: Expr) -> Expr {
        self.ranges += usize::from(op.is_range());
        let span = left.span.to(right.span);
        let (left, right) = (Box::new(left), Box::new(right));
        self.node(span, ExprKind::Binary { op, left, right })
    }

    /// Parse levels 1-11 of GRAMMAR.md §6.1 by operator precedence.
    ///
    /// Operators wait on `pending` until one of a lower level (or the end of
    /// the expression) arrives. A pending `not` has level 4 and no operator;
    /// it holds a nesting level for its operand until it is applied.
    fn operators(&mut self) -> Parsed<Expr> {
        let mut operands: Vec<Expr> = Vec::new();
        let mut pending: Vec<Pending> = Vec::new();
        loop {
            // `not` may start an operand only where level 4 is allowed:
            // first, or after `..`, `or`, `and` or another `not`.
            while self.at(K::Not) && pending.last().is_none_or(|p| p.0 <= NOT_LEVEL) {
                let start = self.advance().span;
                self.enter()?;
                pending.push((NOT_LEVEL, None, start));
            }
            let operand = self.unary()?;
            self.reject_type_args(&operand)?;
            operands.push(operand);
            self.reject_doubled()?;
            // `a[2..]` has no end.
            let is_open = matches!(self.tok().kind, K::DotDot) && self.next_is(K::RBracket);
            let found = binary_op(self.tok().kind).filter(|_| !is_open);
            let level = found.map_or(0, |(level, _)| level);
            while pending.last().is_some_and(|p| p.0 > level) {
                self.apply(&mut operands, &mut pending);
            }
            if pending.last().is_some_and(|p| p.0 == level) {
                if let Some(message) = chained(level) {
                    return Err(self.error(message).about("GRAMMAR.md §6.1"));
                }
                self.apply(&mut operands, &mut pending); // left-associative
            }
            let Some((level, op)) = found else {
                return Ok(operands.pop().expect("one operand is left"));
            };
            let span = self.advance().span;
            pending.push((level, Some(op), span));
        }
    }

    /// Report `&&` or `||` after an operand, which other languages have for
    /// `and` and `or` (D9), and `++` or `--`, for `+= 1` and `-= 1` (D10). None
    /// has a meaning there: a borrow is no operand of `&`, and nothing starts with
    /// `|` or `+`. `a--b` is `a - (-b)`, so `--` counts only at the end.
    fn reject_doubled(&self) -> Parsed<()> {
        let first = self.tok();
        let (word, rule) = match first.kind {
            K::Amp => ("and", "D9"),
            K::Pipe => ("or", "D9"),
            K::Plus => ("+= 1", "D10"),
            K::Minus => ("-= 1", "D10"),
            _ => return Ok(()),
        };
        // The end of the file comes after any other token.
        let second = &self.tokens[self.pos + 1];
        if second.kind != first.kind || second.span.start != first.span.end {
            return Ok(());
        }
        let ends = |t: &Token| matches!(t.kind, K::Semicolon | K::RBrace | K::Eof);
        if first.kind == K::Minus && !self.tokens.get(self.pos + 2).is_some_and(ends) {
            return Ok(());
        }
        let sign = first.kind.text();
        Err(Diagnostic::new(
            rule,
            format!("Mist has no '{sign}{sign}': use '{word}'"),
            first.span.to(second.span),
        ))
    }

    /// Apply the last pending operator of `operators` to its operands.
    fn apply(&mut self, operands: &mut Vec<Expr>, pending: &mut Vec<Pending>) {
        let (_, op, start) = pending.pop().expect("an operator is pending");
        let right = operands.pop().expect("an operand for each operator");
        let applied = if let Some(op) = op {
            let left = operands.pop().expect("a left operand");
            self.binary_node(op, left, right)
        } else {
            self.depth -= 1; // the `not` operand's level closes
            self.unary_node(UnaryOp::Not, start, right)
        };
        operands.push(applied);
    }

    /// Levels 12 (prefix) and 13 (`**`, right).
    fn unary(&mut self) -> Parsed<Expr> {
        let Token { kind, span, .. } = *self.tok();
        let op = match kind {
            K::Minus => UnaryOp::Neg,
            K::Tilde => UnaryOp::BitNot,
            // `not`, but binding as tightly as the others here (D9).
            K::Bang => UnaryOp::Not,
            // `**` in prefix position is two dereferences.
            K::Star | K::StarStar => UnaryOp::Deref,
            K::Amp => UnaryOp::Borrow,
            _ => {
                let base = self.postfix()?;
                if !self.eat(K::StarStar) {
                    return Ok(base);
                }
                // The exponent is a `unary`, so `**` nests to the right.
                let exponent = self.nested(Self::unary)?;
                return Ok(self.binary_node(BinaryOp::Pow, base, exponent));
            }
        };
        self.advance();
        let op = if op == UnaryOp::Borrow && self.eat(K::Mut) {
            UnaryOp::BorrowMut
        } else {
            op
        };
        // The operand nests one level deeper, two for `**p`.
        let operand = if kind == K::StarStar {
            let inner = self.nested(|p| p.nested(Self::unary))?;
            self.unary_node(UnaryOp::Deref, second_half(span), inner)
        } else {
            self.nested(Self::unary)?
        };
        Ok(self.unary_node(op, span, operand))
    }

    /// `x` or `name: x` (D40).
    fn argument(&mut self) -> Parsed<Expr> {
        if !self.at(K::Ident) || !self.next_is(K::Colon) {
            return self.expr();
        }
        let Token {
            text: name, span, ..
        } = self.advance();
        self.advance();
        let value = self.boxed_expr()?;
        let span = self.span(span);
        Ok(self.node(span, ExprKind::Named { name, value }))
    }

    /// Level 14, left.
    fn postfix(&mut self) -> Parsed<Expr> {
        let mut expr = self.primary()?;
        let mut slices = 0;
        loop {
            let start = expr.span;
            let first = |expr| Box::new(expr);
            let kind = if self.eat(K::LParen) {
                let args = self.bracketed(|p| {
                    let args = p.comma_list(K::RParen, Self::argument)?;
                    let mut rest = args.iter().skip_while(|a| a.parameter().is_none());
                    if let Some(late) = rest.find(|a| a.parameter().is_none()) {
                        let message = "an argument without a name can't follow one with a name";
                        return Err(Diagnostic::new("D40", message, late.span));
                    }
                    p.expect(K::RParen, "to close the argument list")?;
                    Ok(args)
                })?;
                let callee = first(expr);
                ExprKind::Call { callee, args }
            } else if self.eat(K::Dot) {
                if self.at(K::Number) {
                    expr = self.parts_of(expr)?;
                    continue;
                }
                let name = self.name("after '.'")?;
                // `s.f::<number>(1)`, as Rust has it.
                if self.at(K::ColonColon)
                    && let Some(length) = type_args_length(&self.tokens[self.pos + 1..])
                {
                    let close = self.tokens[self.pos + length].span;
                    return Err(method_args(&name, self.tok().span.to(close)));
                }
                let target = first(expr);
                ExprKind::Field { target, name }
            } else if self.eat(K::LBracket) {
                let index = self.bracketed(|p| {
                    let index = p.index()?;
                    p.expect(K::RBracket, "to close the index")?;
                    Ok(index)
                })?;
                let target = first(expr);
                match index {
                    Index::Element(index) => ExprKind::Index { target, index },
                    Index::Part(ends, is_inclusive) => {
                        // Those of one chain nest, as nothing walks them in a loop.
                        slices += 1;
                        if self.depth + slices > MAX_EXPRESSION_DEPTH {
                            let message = "too many parts of parts of an array in one expression";
                            return Err(self.error(message).about("D16"));
                        }
                        ExprKind::Slice {
                            target,
                            ends,
                            is_inclusive,
                        }
                    }
                }
            } else {
                return Ok(expr);
            };
            let span = self.span(start);
            expr = self.node(span, kind);
        }
    }

    /// What stands between `[` and `]` after an array (D43).
    fn index(&mut self) -> Parsed<Index> {
        let start = if matches!(self.tok().kind, K::DotDot | K::DotDotEq) {
            None
        } else {
            Some(self.boxed_expr()?)
        };
        if let Some(range) = &start
            && matches!(&range.kind, ExprKind::Binary { op, .. } if op.is_range())
        {
            self.ranges -= 1;
            let mut range = start.expect("a range");
            let ExprKind::Binary { op, left, right } =
                std::mem::replace(&mut range.kind, ExprKind::Unit)
            else {
                unreachable!("a range");
            };
            let is_inclusive = op == BinaryOp::RangeInclusive;
            return Ok(Index::Part([Some(left), Some(right)], is_inclusive));
        }
        match start {
            Some(index) if !self.at(K::DotDot) => Ok(Index::Element(index)),
            start => {
                let is_inclusive = self.advance().kind == K::DotDotEq;
                let end = if self.at(K::RBracket) && !is_inclusive {
                    None
                } else {
                    Some(self.boxed_expr()?)
                };
                Ok(Index::Part([start, end], is_inclusive))
            }
        }
    }

    /// `.0`, or `.0.1`, which is one number to the lexer: parts of a tuple
    /// (D26).
    fn parts_of(&mut self, mut target: Expr) -> Parsed<Expr> {
        let token = self.advance();
        let mut end = token.span.start;
        for index in token.text.split('.') {
            let is_index = index == "0"
                || (!index.starts_with('0') && index.chars().all(|c| c.is_ascii_digit()));
            if !is_index || index.is_empty() {
                let message = format!("expected the number of a part of a tuple, found '{token}'");
                return Err(Diagnostic::new("D26", message, token.span));
            }
            end += index.len();
            let span = Span { end, ..target.span };
            end += 1; // the dot
            let name = index.into();
            let target_of = Box::new(target);
            target = self.node(
                span,
                ExprKind::Field {
                    target: target_of,
                    name,
                },
            );
        }
        Ok(target)
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let Token {
            kind, span: start, ..
        } = *self.tok();
        let literal = match (kind, &self.tok().value) {
            (K::Number, TokenValue::Number(value)) => Some(ExprKind::Number(*value)),
            (K::String, TokenValue::Text(value)) => Some(ExprKind::Str(value.clone())),
            (K::AtIdent, TokenValue::Text(name)) => Some(ExprKind::Constant(name.clone())),
            (K::True, _) => Some(ExprKind::Bool(true)),
            (K::False, _) => Some(ExprKind::Bool(false)),
            (K::Null, _) => Some(ExprKind::Null),
            _ => None,
        };
        // No name ends with a `-`, so it was meant for the operator (D4).
        if self.at(K::AtIdent)
            && let Some(name) = self.tok().text.strip_suffix('-')
        {
            let message = format!(
                "'-' is a part of names after '@': to subtract, put a space before it: '{name} -'"
            );
            return Err(self.error(message).about("D4"));
        }
        if let Some(literal) = literal {
            self.advance();
            return Ok(self.node(start, literal));
        }
        match kind {
            // `let x = outer: loop { … }` (D22).
            K::Ident if self.next_is(K::Colon) && self.is_loop(self.pos + 2) => {
                self.label = self.jump_label();
                self.advance();
                self.endless().map_err(|e| e.within("D39"))
            }
            K::Ident if self.at_loop() => self.endless().map_err(|e| e.within("D39")),
            K::Ident if self.at_draw() => {
                self.advance();
                let kind = self.draw().map_err(|e| e.within("W12"))?;
                let span = self.span(start);
                Ok(self.node(span, kind))
            }
            K::Ident => self.path_or_struct(),
            K::LParen => {
                self.advance();
                if self.eat(K::RParen) {
                    let span = self.span(start);
                    return Ok(self.node(span, ExprKind::Unit));
                }
                self.bracketed(|p| {
                    let inner = p.expr()?;
                    if !p.eat(K::Comma) {
                        p.expect(K::RParen, "to close the parenthesis")?;
                        return Ok(inner);
                    }
                    let mut parts = vec![inner];
                    parts.extend(p.comma_list(K::RParen, Self::expr)?);
                    if parts.len() == 1 {
                        return Err(p.error(ONE_PART).about("D26"));
                    }
                    p.expect(K::RParen, "to close the tuple")?;
                    let span = p.span(start);
                    Ok(p.node(span, ExprKind::Tuple(parts)))
                })
            }
            K::Pipe => self.nested(Self::closure).map_err(|e| e.within("D29")),
            K::FormatStart => self.format().map_err(|e| e.within("D35")),
            K::LBracket => self.array().map_err(|e| e.within("D15")),
            K::LBrace => self.block(false).map(Self::block_expr),
            K::Unsafe => {
                self.advance();
                self.block(true).map(Self::block_expr)
            }
            K::If => self.conditional().map_err(|e| e.within("GRAMMAR.md §6.5")),
            K::Repeat | K::Match | K::While | K::Ubind | K::For => {
                self.advance();
                let (kind, rule) = match kind {
                    K::Repeat => (self.repeat(), "GRAMMAR.md §6.6"),
                    K::Match => (self.matching(), "GRAMMAR.md §6.7"),
                    K::While => (self.while_loop(), "GRAMMAR.md §6.6"),
                    K::Ubind => (self.bind(), "W5"),
                    _ => (self.for_loop(), "GRAMMAR.md §6.6"),
                };
                let kind = kind.map_err(|e| e.within(rule))?;
                let span = self.span(start);
                Ok(self.node(span, kind))
            }
            K::Not => {
                let message = "'not' takes in all of a comparison: put parentheses around it, as in \
                               'a == (not b)', or write '!'";
                Err(self.error(message).about("D9"))
            }
            _ => {
                let message = format!("expected an expression, found {}", self.tok());
                Err(self.error(message).about("GRAMMAR.md §6.2"))
            }
        }
    }

    fn path_or_struct(&mut self) -> Parsed<Expr> {
        let first = self.advance();
        if matches!(&*first.text, "print" | "println")
            && self.at(K::Bang)
            && self.next_is(K::LParen)
        {
            let name = &first.text;
            let message = format!("Mist has no '{name}!'{}", print_hint(name));
            return Err(Diagnostic::new("GRAMMAR.md §6.2", message, first.span));
        }
        if let Some(enumeration) = self.short_for(&first) {
            let variant = first.text;
            let kind = ExprKind::Variant {
                enumeration,
                variant,
            };
            return Ok(self.node(first.span, kind));
        }
        let mut name = self.path_name(&first)?;
        let mut args = Vec::new();
        let is_type = self.at(K::ColonColon) || self.at(K::LBrace) && !self.no_struct;
        if is_type && self.is_alias(&name, &first) {
            (name, args) = self.meant(&name, &first)?;
        } else if is_type
            && let Some(TypeKind::Named {
                name: own,
                args: open,
            }) = self.itself(&name).map(|t| t.kind.clone())
        {
            name = own;
            if self.at(K::ColonColon) {
                args = open;
            }
        }
        let kind = if self.eat(K::ColonColon) {
            let is_own = first.text == name;
            let path = self.path(name, args)?;
            // `units::Point::new(…)` or `units::Point { … }`.
            let is_longer = self.at(K::ColonColon) || self.at(K::LBrace) && !self.no_struct;
            if is_own && is_longer && matches!(path, ExprKind::Variant { .. }) {
                return Err(self.not_imported(&first));
            }
            path
        } else if self.at(K::LBrace) && !self.no_struct {
            self.advance();
            let (fields, base) = self
                .bracketed(|p| {
                    let mut fields = Vec::new();
                    let mut base = None;
                    while !p.at(K::RBrace) {
                        if p.eat(K::DotDot) {
                            base = Some(Box::new(p.expr()?));
                            break;
                        }
                        fields.push(p.field_init()?);
                        if !p.eat(K::Comma) {
                            break;
                        }
                    }
                    if base.is_some() && p.at(K::Comma) {
                        let message = "'..' comes last in a struct literal, without a ',' after it";
                        return Err(p.error(message).about("D37"));
                    }
                    p.expect(K::RBrace, "to close the struct literal")?;
                    Ok((fields, base))
                })
                .map_err(|e| e.within("GRAMMAR.md §6.4"))?;
            ExprKind::Struct { name, fields, base }
        } else {
            ExprKind::Name(name)
        };
        if self.no_struct && opens_fields(&self.tokens[self.pos..]) {
            let message = "a struct literal before a block needs parentheses around it";
            return Err(Diagnostic::new("GRAMMAR.md §6.4", message, first.span));
        }
        let span = self.span(first.span);
        Ok(self.node(span, kind))
    }

    /// The enum of the variant that the name `first`, just read, is short for: `Option` for
    /// `Some`. What the program itself calls by that name comes first (D51).
    fn short_for(&mut self, first: &Token) -> Option<Str> {
        let name = &first.text;
        let enumeration = short_owner(name)?;
        let is_path = self.at(K::ColonColon) || self.at(K::LBrace) && !self.no_struct;
        let is_own = self.names.functions.contains(name)
            || self.names.values.contains(name)
            || self.hiding.contains(name)
            || self.names.inner(name, first.span.start).is_some();
        if is_path || is_own {
            return None;
        }
        let enumeration = self.own_type(&enumeration.into());
        self.shortened.insert(enumeration.clone());
        Some(enumeration)
    }

    /// Notes a variable that the program declares: it hides a short name (D51).
    fn hide(&mut self, name: &Str) {
        if short_owner(name).is_some() {
            self.hiding.push(name.clone());
        }
    }

    /// The name that `first` starts, by what follows: a type before `::` or `{`, a
    /// function before a call.
    fn path_name(&mut self, first: &Token) -> Parsed<Str> {
        if let Some(full) = self.foreign(first)? {
            return Ok(full);
        }
        let name = &first.text;
        let has_args = self.at(K::ColonColon)
            && (self.tokens.get(self.pos + 1)).is_some_and(|t| t.kind == K::Lt);
        let is_call = has_args || self.at(K::LParen);
        let is_type = self.at(K::ColonColon) || self.at(K::LBrace) && !self.no_struct;
        let own = self.own_type(name);
        Ok(if is_type && own != *name {
            own
        } else if is_call && let Some(full) = self.names.inner(name, first.span.start) {
            full.clone()
        } else if is_call && self.names.functions.contains(name) {
            self.names.full(name)
        } else {
            name.clone()
        })
    }

    /// What follows `name::`: a variant, a function of a type, or type arguments
    /// (D12, D24, D27).
    fn path(&mut self, name: Str, given: Vec<TypeArg>) -> Parsed<ExprKind> {
        let args = |p: &mut Self| p.type_args().map_err(|e| e.within("D27"));
        let (owner, owner_args) = if given.is_empty() && self.at(K::Lt) {
            let owner_args = args(self)?;
            if !self.eat(K::ColonColon) {
                return Ok(ExprKind::Path(Path {
                    owner: None,
                    name,
                    args: owner_args,
                }));
            }
            (name, owner_args)
        } else {
            (name, given)
        };
        let member = self.name("after '::'").map_err(|e| e.within("D12"))?;
        let has_args = self.at(K::ColonColon)
            && (self.tokens.get(self.pos + 1)).is_some_and(|t| t.kind == K::Lt);
        if owner_args.is_empty() && !has_args {
            return Ok(ExprKind::Variant {
                enumeration: owner,
                variant: member,
            });
        }
        let own_args = if has_args {
            self.advance();
            args(self)?
        } else {
            Vec::new()
        };
        Ok(ExprKind::Path(Path {
            owner: Some((owner, owner_args)),
            name: member,
            args: own_args,
        }))
    }

    fn field_init(&mut self) -> Parsed<FieldInit> {
        let id = self.id();
        let field = self.ident("for the field name")?;
        // `P { x }` is `P { x: x }` (D21).
        let value = if self.at(K::Comma) || self.at(K::RBrace) {
            self.node(field.span, ExprKind::Name(field.text.clone()))
        } else {
            self.expect(K::Colon, "after the field name")?;
            self.expr()?
        };
        Ok(FieldInit {
            id,
            span: self.span(field.span),
            name: field.text,
            value,
        })
    }

    /// `f"{n} items"` (D35).
    fn format(&mut self) -> Parsed<Expr> {
        let start = self.expect(K::FormatStart, "")?.span;
        let mut parts = Vec::new();
        while !self.eat(K::FormatEnd) {
            if !self.eat(K::LBrace) {
                parts.push(self.primary()?);
                continue;
            }
            if self.at(K::RBrace) {
                let message = "expected a value between the braces of an f-string, as in f\"{n}\"";
                return Err(self.error(message));
            }
            parts.push(self.bracketed(Self::expr)?);
            self.expect(K::RBrace, "to close the part of the f-string")?;
        }
        let span = self.span(start);
        Ok(self.node(span, ExprKind::Format(parts)))
    }

    fn array(&mut self) -> Parsed<Expr> {
        let start = self.expect(K::LBracket, "")?.span;
        let kind = self.bracketed(|p| {
            if p.at(K::RBracket) {
                return Err(p.error("an array literal needs at least one element"));
            }
            let first = p.expr()?;
            if p.eat(K::Semicolon) {
                let count = p.boxed_expr()?;
                p.expect(K::RBracket, "to close the array literal")?;
                let value = Box::new(first);
                return Ok(ExprKind::ArrayRepeat { value, count });
            }
            let mut elements = vec![first];
            while p.eat(K::Comma) && !p.at(K::RBracket) {
                elements.push(p.expr()?);
            }
            p.expect(K::RBracket, "to close the array literal")?;
            Ok(ExprKind::Array(elements))
        })?;
        let span = self.span(start);
        Ok(self.node(span, kind))
    }

    fn bind(&mut self) -> Parsed<ExprKind> {
        let target = self.boxed_expr()?;
        self.expect(
            K::As,
            "after the unit to bind, as in 'ubind @poly as u { … }'",
        )?;
        let hiding = self.hiding.len();
        let name = self.name("for the bound unit's name")?;
        self.hide(&name);
        let release = self.at(K::Ident) && &*self.tok().text == "release";
        if release {
            self.advance();
        }
        let body = self.block(false)?;
        self.hiding.truncate(hiding);
        let otherwise = if self.eat(K::Else) {
            Some(self.block(false)?)
        } else {
            None
        };
        Ok(ExprKind::Bind(Bind {
            target,
            name,
            body,
            otherwise,
            release,
        }))
    }

    fn draw(&mut self) -> Parsed<ExprKind> {
        let display = self.boxed_expr()?;
        self.expect(
            K::As,
            "after the display to draw on, as in 'draw display1 as d { … }'",
        )?;
        let hiding = self.hiding.len();
        let name = self.name("for what to draw on")?;
        self.hide(&name);
        let body = self.block(false)?;
        self.hiding.truncate(hiding);
        Ok(ExprKind::Draw(Draw {
            display,
            name,
            body,
        }))
    }

    fn conditional(&mut self) -> Parsed<Expr> {
        let start = self.expect(K::If, "")?.span;
        if self.eat(K::Let) {
            return self.if_let(start).map_err(|e| e.within("D34"));
        }
        let condition = self.header()?;
        let then = self.body("after the 'if' condition")?;
        let otherwise = self.otherwise()?.map(Box::new);
        let span = self.span(start);
        Ok(self.node(
            span,
            ExprKind::If(If {
                condition,
                then,
                otherwise,
            }),
        ))
    }

    /// The `else` of an `if`, if it has one.
    fn otherwise(&mut self) -> Parsed<Option<Expr>> {
        self.reject_elif()?;
        if !self.eat(K::Else) {
            return Ok(None);
        }
        if self.at(K::If) {
            // `else if` recurses here, not through `expr`: count it (D16).
            return self.nested(Self::conditional).map(Some);
        }
        self.block(false).map(Self::block_expr).map(Some)
    }

    /// `if let p = x { … } else { … }`, after its `let`: a `match` with the arms `p` and
    /// `_` (D34).
    #[inline(never)] // as `destructure`
    fn if_let(&mut self, start: Span) -> Parsed<Expr> {
        let (patterns, scrutinee) = self.let_header()?;
        let then = self.body("after the value of an 'if let'")?;
        let arm = self.arm(patterns, Self::block_expr(then));
        let otherwise = self.otherwise()?;
        let form = MatchForm::IfLet(otherwise.is_some());
        let otherwise = match otherwise {
            Some(e) => e,
            None => {
                let end = self.end();
                Self::block_expr(self.block_of(end, Vec::new()))
            }
        };
        let arms = vec![arm, self.wildcard_arm(otherwise)];
        let span = self.span(start);
        Ok(self.node(
            span,
            ExprKind::Match {
                scrutinee,
                arms,
                form,
            },
        ))
    }

    /// `p = x`, or `p | q = x`.
    fn let_header(&mut self) -> Parsed<(Vec<Pattern>, Box<Expr>)> {
        let patterns = self.patterns()?;
        self.expect(K::Eq, "after the pattern")?;
        let value = self.header()?;
        // No `bool` has parts.
        let has_parts = |p: &Pattern| {
            use PatternKind::{Struct, Tuple, Variant};
            matches!(p.kind, Struct { .. } | Tuple(_) | Variant { .. })
        };
        if let ExprKind::Binary { op, .. } = &value.kind
            && matches!(op, BinaryOp::And | BinaryOp::Or)
            && patterns.iter().any(has_parts)
        {
            let message = format!(
                "nothing can follow the value of an 'if let' or a 'while let' with '{}': nest an \
                 'if' in the block, or use a 'match' with a condition",
                op.text()
            );
            return Err(Diagnostic::new("D34", message, value.span));
        }
        Ok((patterns, value))
    }

    fn arm(&self, patterns: Vec<Pattern>, body: Expr) -> MatchArm {
        MatchArm {
            span: patterns[0].span.to(body.span),
            patterns,
            guard: None,
            body,
        }
    }

    /// The arm for what the pattern of a `let` doesn't match.
    fn wildcard_arm(&mut self, body: Expr) -> MatchArm {
        let pattern = Pattern {
            id: self.id(),
            span: body.span,
            kind: PatternKind::Wildcard,
        };
        self.arm(vec![pattern], body)
    }

    /// The last character read, where something that isn't written would be.
    fn end(&self) -> Span {
        let last = self.tokens[self.pos.saturating_sub(1)].span;
        Span {
            start: last.end.saturating_sub(1).max(last.start),
            column: last.column + (last.end - last.start).saturating_sub(1),
            ..last
        }
    }

    /// A block that isn't written.
    fn block_of(&mut self, span: Span, statements: Vec<Stmt>) -> Block {
        Block {
            id: self.id(),
            span,
            statements,
            tail: None,
            is_unsafe: false,
        }
    }

    fn while_loop(&mut self) -> Parsed<ExprKind> {
        let label = self.label.take();
        if self.eat(K::Let) {
            return self.while_let(label).map_err(|e| e.within("D34"));
        }
        let condition = self.header()?;
        let body = self.lap(label.as_ref(), false, |p| {
            p.body("after the 'while' condition")
        })?;
        Ok(ExprKind::While {
            label,
            condition,
            body,
        })
    }

    /// `while let p = x { … }`, after its `let`: `while true { match x { p => { … }, _ =>
    /// { break; } } }` (D34).
    #[inline(never)] // as `destructure`
    fn while_let(&mut self, label: Option<Label>) -> Parsed<ExprKind> {
        let (patterns, scrutinee) = self.let_header()?;
        let body = self.lap(label.as_ref(), false, |p| {
            p.body("after the value of a 'while let'")
        })?;
        let arm = self.arm(patterns, Self::block_expr(body));
        let end = self.end();
        let leave = Stmt {
            id: self.id(),
            span: end,
            kind: StmtKind::Break {
                label: None,
                value: None,
            },
        };
        let leave = Self::block_expr(self.block_of(end, vec![leave]));
        let span = arm.span;
        let arms = vec![arm, self.wildcard_arm(leave)];
        let expr = self.node(
            span,
            ExprKind::Match {
                scrutinee,
                arms,
                form: MatchForm::WhileLet,
            },
        );
        let lap = Stmt {
            id: self.id(),
            span,
            kind: StmtKind::Expr {
                expr,
                terminated: true,
            },
        };
        Ok(ExprKind::While {
            label,
            condition: Box::new(self.node(span, ExprKind::Bool(true))),
            body: self.block_of(span, vec![lap]),
        })
    }

    fn repeat(&mut self) -> Parsed<ExprKind> {
        let label = self.label.take();
        let body = self.lap(label.as_ref(), false, |p| p.block(false))?;
        self.expect(K::Until, "after the 'repeat' body")?;
        // The condition sees the functions that the body declares, as it does the rest.
        self.end_nested(body.span.start, usize::MAX);
        let hiding = self.hiding.len();
        self.hiding.append(&mut self.hidden);
        let condition = self.boxed_expr()?;
        self.hiding.truncate(hiding);
        self.end_nested(body.span.start, condition.span.end);
        Ok(ExprKind::Repeat {
            label,
            body,
            condition,
        })
    }

    fn for_loop(&mut self) -> Parsed<ExprKind> {
        let label = self.label.take();
        let span = self.tok().span;
        let hiding = self.hiding.len();
        let (mut var, mut pattern) = self.named_value("for the loop variable")?;
        let mut index = None;
        if self.at(K::Comma) && pattern.is_none() {
            self.advance();
            let element = self.named_value("for the element")?;
            let name = std::mem::replace(&mut var, element.0);
            pattern = element.1;
            index = Some(LoopIndex {
                id: self.id(),
                name,
                span,
            });
        }
        self.expect(K::In, "after the loop variable")?;
        let iterable = self.header()?;
        if matches!(iterable.kind, ExprKind::Binary { op, .. } if op.is_range()) {
            self.ranges -= 1;
        }
        // `step` is a word of its own only here.
        let mut step = None;
        if self.at(K::Ident) && &*self.tok().text == "step" {
            self.advance();
            step = Some(self.header()?);
        }
        let mut body = self.lap(label.as_ref(), false, |p| p.body("after the 'for' header"))?;
        self.hiding.truncate(hiding);
        self.take_apart(
            &mut body,
            pattern.map(|p| (var.clone(), p)).into_iter().collect(),
        );
        Ok(ExprKind::For(For {
            label,
            index,
            var,
            iterable,
            step,
            body,
        }))
    }

    fn matching(&mut self) -> Parsed<ExprKind> {
        let scrutinee = self.header()?;
        self.expect(K::LBrace, "to open the match arms")?;
        let mut arms = Vec::new();
        while !self.at(K::RBrace) {
            let start = self.tok().span;
            let patterns = self.patterns()?;
            let guard = if self.eat(K::If) {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect(
                K::FatArrow,
                if guard.is_some() {
                    "after the arm's condition"
                } else {
                    "after the pattern"
                },
            )?;
            // A jump and an assignment are blocks too, but not written as one.
            let is_opened = self.at(K::LBrace) || self.at(K::Unsafe);
            let body = if self.at(K::LBrace) {
                Self::block_expr(self.block(false)?)
            } else {
                self.body_value()?
            };
            let is_block = is_opened && matches!(body.kind, ExprKind::Block(_));
            arms.push(MatchArm {
                span: self.span(start),
                patterns,
                guard,
                body,
            });
            if self.eat(K::Comma) {
                continue;
            }
            // The comma may be left out after a block body, or after the
            // last arm.
            if !(is_block || self.at(K::RBrace)) {
                return Err(self.error(format!(
                    "expected ',' between match arms, found {}",
                    self.tok()
                )));
            }
        }
        self.expect(K::RBrace, "to close the match arms")?;
        Ok(ExprKind::Match {
            scrutinee,
            arms,
            form: MatchForm::Match,
        })
    }

    /// `p`, or `p | q`.
    fn patterns(&mut self) -> Parsed<Vec<Pattern>> {
        let mut patterns = vec![self.pattern()?];
        while self.eat(K::Pipe) {
            patterns.push(self.pattern()?);
        }
        Ok(patterns)
    }

    fn pattern(&mut self) -> Parsed<Pattern> {
        let id = self.id();
        let start = self.tok().span;
        let kind = self.nested(Self::pattern_kind);
        let kind = kind.map_err(|e| e.within("D14"))?;
        Ok(Pattern {
            id,
            span: self.span(start),
            kind,
        })
    }

    #[inline(never)] // as `destructure`
    fn pattern_kind(&mut self) -> Parsed<PatternKind> {
        let start = self.tok().span;
        if self.eat(K::Underscore) {
            return Ok(PatternKind::Wildcard);
        }
        if self.at(K::DotDot) || self.at(K::DotDotEq) {
            return self.range_pattern(None);
        }
        if self.eat(K::LParen) {
            let parts = self.comma_list(K::RParen, Self::pattern)?;
            if parts.len() < 2 {
                return Err(self.error(ONE_PART).about("D26"));
            }
            self.expect(K::RParen, "to close the pattern")?;
            return Ok(PatternKind::Tuple(parts));
        }
        if self.eat(K::Mut) {
            let first = self.ident("after 'mut'")?;
            let name = self.node(first.span, ExprKind::Name(first.text));
            return Ok(PatternKind::Name {
                name,
                mutable: true,
            });
        }
        let is_name = self.at(K::Ident);
        let value = if is_name {
            let first = self.advance();
            let foreign = self.foreign(&first)?;
            if foreign.is_none()
                && let Some(enumeration) = self.short_for(&first)
            {
                return self.variant_values(enumeration, first.text);
            }
            if self.eat(K::ColonColon) {
                let name = foreign.unwrap_or_else(|| self.own_type(&first.text));
                let name = self.matched_type(name, &first)?;
                return self.variant_pattern(name);
            }
            if self.at(K::LBrace) {
                let name = foreign.unwrap_or_else(|| self.own_type(&first.text));
                let name = self.matched_type(name, &first)?;
                return self.struct_pattern(name);
            }
            if self.at(K::LParen) {
                let message = "a variant in a pattern needs its enum, as in 'Shape::Circle(r)'";
                return Err(Diagnostic::new("D33", message, first.span));
            }
            let name = foreign.unwrap_or(first.text);
            self.node(start, ExprKind::Name(name))
        } else {
            self.pattern_value()?
        };
        if self.at(K::DotDot) || self.at(K::DotDotEq) {
            return self.range_pattern(Some(value));
        }
        Ok(if is_name {
            PatternKind::Name {
                name: value,
                mutable: false,
            }
        } else {
            PatternKind::Literal(value)
        })
    }

    /// `Some(p)`, after `Option::` (D33).
    fn variant_pattern(&mut self, enumeration: Str) -> Parsed<PatternKind> {
        let variant = self.name("after '::'")?;
        self.variant_values(enumeration, variant)
    }

    /// `(p)`, after `Option::Some`.
    fn variant_values(&mut self, enumeration: Str, variant: Str) -> Parsed<PatternKind> {
        let values = if self.eat(K::LParen) {
            let values = self.comma_list(K::RParen, Self::pattern)?;
            self.expect(K::RParen, "to close the variant's values")?;
            Some(values)
        } else {
            None
        };
        Ok(PatternKind::Variant {
            enumeration,
            variant,
            values,
        })
    }

    /// `{ x, y: p, .. }`, after the name of a struct (D33).
    fn struct_pattern(&mut self, name: Str) -> Parsed<PatternKind> {
        self.expect(K::LBrace, "")?;
        let mut fields = Vec::new();
        let mut is_open = false;
        while !self.at(K::RBrace) {
            if self.eat(K::DotDot) {
                is_open = true;
                break;
            }
            fields.push(self.field_pattern()?);
            if !self.eat(K::Comma) {
                break;
            }
        }
        self.expect(K::RBrace, "to close the struct's pattern")?;
        Ok(PatternKind::Struct {
            name,
            fields,
            is_open,
        })
    }

    /// `x: p`, or `x` or `mut x` for `x: x` and `x: mut x`.
    fn field_pattern(&mut self) -> Parsed<FieldPattern> {
        let start = self.tok().span;
        let mutable = self.eat(K::Mut);
        let field = self.ident("for the field name")?;
        let pattern = if !mutable && self.eat(K::Colon) {
            self.pattern()?
        } else {
            let name = self.node(field.span, ExprKind::Name(field.text.clone()));
            Pattern {
                id: self.id(),
                span: self.span(start),
                kind: PatternKind::Name { name, mutable },
            }
        };
        Ok(FieldPattern {
            name: field.text,
            span: self.span(start),
            pattern,
        })
    }

    /// The rest of a range, from its dots.
    fn range_pattern(&mut self, start: Option<Expr>) -> Parsed<PatternKind> {
        let inclusive = self.at(K::DotDotEq);
        let dots = self.advance().span;
        let ends = [
            K::FatArrow,
            K::Pipe,
            K::If,
            K::Comma,
            K::RParen,
            K::RBrace,
            K::Eq,
        ];
        let is_open = ends.iter().any(|k| self.at(*k));
        if is_open && (inclusive || start.is_none()) {
            let message = if inclusive {
                "expected the last number after '..='"
            } else {
                "'..' alone matches everything: write '_'"
            };
            return Err(Diagnostic::new("D14", message, dots));
        }
        let end = if is_open {
            None
        } else {
            Some(self.pattern_value()?)
        };
        Ok(PatternKind::Range {
            start,
            end,
            inclusive,
        })
    }

    /// A literal or the name of a constant.
    fn pattern_value(&mut self) -> Parsed<Expr> {
        let start = self.tok().span;
        match self.tok().kind {
            K::Minus => {
                self.advance();
                let TokenValue::Number(value) = self.tok().value else {
                    return Err(self.error("expected a number after '-' in a pattern"));
                };
                self.advance();
                let span = self.span(start);
                Ok(self.node(span, ExprKind::Number(-value)))
            }
            K::Number | K::String | K::True | K::False | K::AtIdent => self.primary(),
            K::Ident => {
                let first = self.advance();
                let name = self.foreign(&first)?.unwrap_or(first.text);
                Ok(self.node(start, ExprKind::Name(name)))
            }
            _ => Err(self.error(format!("expected a pattern, found {}", self.tok()))),
        }
    }
}

/// The span of a token without its first character.
fn second_half(span: Span) -> Span {
    Span {
        start: span.start + 1,
        column: span.column + 1,
        ..span
    }
}
