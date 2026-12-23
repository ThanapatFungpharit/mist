//! What the language server answers over a corpus, one JSON value a line, to
//! compare with `research/rust-port/answers.py`'s.
//!
//! Usage: cargo run -p mist-lsp --example answers -- CORPUS.json [full]

use mist_lsp::{Document, modifiers};
use rayon::prelude::*;
use serde_json::{Value, json};

fn name(debug: impl std::fmt::Debug) -> String {
    format!("{debug:?}").to_lowercase()
}

fn crc(text: &str) -> u32 {
    !text.bytes().fold(!0u32, |crc, b| {
        (0..8).fold(crc ^ u32::from(b), |c, _| {
            (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
        })
    })
}

fn outline(o: &mist_lsp::Outline) -> Value {
    json!([
        o.name,
        name(o.kind),
        o.detail,
        o.range,
        o.name_range,
        o.children.iter().map(outline).collect::<Vec<_>>()
    ])
}

fn answers(source: &str, full: bool) -> Value {
    let d = Document::new(source);
    let size = source.chars().count();
    let tokens: Vec<String> = d
        .semantic_tokens()
        .iter()
        .map(|t| {
            let mut text = format!("{}-{} {}", t.start, t.end, t.kind.name());
            for (k, m) in modifiers::ALL.iter().enumerate() {
                if t.modifiers >> k & 1 == 1 {
                    text += &format!(" {m}");
                }
            }
            text
        })
        .collect();
    let hints: Vec<String> = d
        .hints(0, size)
        .iter()
        .map(|h| format!("{} {} {}", h.offset, h.label, name(h.kind)))
        .collect();
    let hovers: Vec<Value> = (0..=size)
        .step_by(3)
        .map(|at| {
            json!([
                d.hover(at).map(|h| json!([h.start, h.end, h.code, h.doc])),
                d.definition(at),
                d.references(at, at % 2 == 0),
                d.renameable(at).is_ok(),
            ])
        })
        .collect();
    let signatures: Vec<Value> = (0..=size)
        .step_by(size / 8 + 1)
        .map(|at| {
            let s = d.signature(at);
            json!(s.map(|s| json!([s.label, s.parameters, s.active, s.doc])))
        })
        .collect();
    let completions: Vec<Value> = (0..=size)
        .step_by(size / 5 + 1)
        .map(|at| {
            let lines: Vec<String> = d
                .completions(at)
                .iter()
                .map(|c| {
                    let kind = name(c.kind);
                    format!("{kind} {}|{}|{}|{}", c.label, c.detail, c.doc, c.snippet)
                })
                .collect();
            if full {
                json!(lines)
            } else {
                json!(crc(&lines.join("\n")))
            }
        })
        .collect();
    json!({
        "problems": d.problems.iter().map(|p| json!([p.start, p.end, p.message])).collect::<Vec<_>>(),
        "outline": d.outline().iter().map(outline).collect::<Vec<_>>(),
        "tokens": tokens,
        "hints": hints,
        "hovers": hovers,
        "signatures": signatures,
        "completions": completions,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let corpus: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let full = args.len() > 2;
    let lines: Vec<String> = corpus
        .par_iter()
        .map(|s| answers(s, full).to_string())
        .collect();
    println!("{}", lines.join("\n"));
}
