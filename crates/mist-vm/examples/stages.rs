//! What the compiler makes of a corpus at one stage, one JSON value a line,
//! to compare with `research/rust-port/reference.py`'s.
//!
//! Usage: cargo run -p mist-vm --example stages -- STAGE CORPUS.json

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use mist::intern::Name;
use mist::ir;
use mist::mlog::Value as MlogValue;
use mist::numbers::Number;
use mist::semantics::{self, Resolved};
use mist::source::{Span, quoted};
use mist::syntax::tokens::TokenValue;
use mist::syntax::{self, printer};
use mist_vm::{Emulator, Ending, Outcome, emulator, interpret, interpreter};
use rayon::prelude::*;
use serde_json::{Value, json};

/// Sources longer than this skip the parts that recurse.
const LONG: usize = 5000;

fn at(s: Span) -> String {
    format!("{}-{}@{}:{}", s.start, s.end, s.line, s.column)
}

fn value(v: &TokenValue) -> String {
    match v {
        TokenValue::None => "None".into(),
        TokenValue::Text(s) => quoted(s),
        TokenValue::Number(Number::Int(n)) => n.to_string(),
        TokenValue::Number(Number::Float(x)) => mist::numbers::float_text(*x),
    }
}

fn syntax_stage(source: &str) -> Value {
    let parsed = syntax::tokenize(source).and_then(|t| Ok((t, syntax::parse(source)?)));
    let (tokens, program) = match parsed {
        Ok(p) => p,
        Err(e) => return json!({"error": format!("{} {}", at(e.span), e.message)}),
    };
    let tokens: Vec<String> = tokens
        .iter()
        .map(|t| format!("{}|{}|{}", t.text, value(&t.value), at(t.span)))
        .collect();
    let spans: BTreeSet<String> = if source.chars().count() < LONG {
        spans(&format!("{program:?}")).into_iter().map(at).collect()
    } else {
        BTreeSet::new()
    };
    json!({"tokens": tokens, "ast": printer::program(&program), "spans": spans})
}

/// The spans in a node's debug text.
fn spans(debug: &str) -> Vec<Span> {
    debug.split("Span { ").skip(1).map(span).collect()
}

fn span(text: &str) -> Span {
    let mut n = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap());
    let mut next = || n.next().unwrap();
    Span {
        start: next(),
        end: next(),
        line: next(),
        column: next(),
    }
}

fn semantics_stage(source: &str) -> Value {
    let Ok((program, r)) = semantics::check_source(source) else {
        return Value::Null;
    };
    let mut types = BTreeSet::new();
    let mut names = BTreeSet::new();
    if source.chars().count() < LONG {
        let debug = format!("{program:?}");
        for part in debug.split("id: NodeId(").skip(1) {
            let (id, rest) = part.split_once(')').unwrap();
            let id = mist::syntax::ast::NodeId(id.parse().unwrap());
            let here = at(span(rest.split_once("Span { ").unwrap().1));
            if let Some(t) = r.types.get(&id) {
                types.insert(format!("{here} {t}"));
            }
            match r.names.get(&id) {
                Some(Resolved::Binding(b)) => {
                    let b = r.binding(*b);
                    names.insert(format!("{here} {}: {} {}", b.name, b.ty, at(b.span)));
                }
                Some(Resolved::Function(f)) => {
                    names.insert(format!("{here} fn {f}"));
                }
                None => {}
            }
        }
    }
    let functions: Vec<String> = r
        .functions
        .values()
        .map(|f| {
            let params: Vec<String> = f.params.iter().map(|(n, t)| format!("{n}: {t}")).collect();
            format!("{}({}) -> {}", f.name, params.join(", "), f.returns)
        })
        .collect();
    let errors: Vec<String> = r
        .errors
        .iter()
        .map(|e| format!("{} {}", at(e.span), e.message))
        .collect();
    let fields = |fs: &indexmap::IndexMap<mist::syntax::tokens::Str, semantics::Type>| {
        fs.iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect::<BTreeMap<_, _>>()
    };
    #[allow(clippy::iter_over_hash_type)]
    let recursive: BTreeSet<String> = r.recursive.iter().map(|n| n.to_string()).collect();
    json!({
        "errors": errors,
        "types": types,
        "names": names,
        "functions": functions,
        "recursive": recursive,
        "operations": r.operations.len(),
        "links": r.links.iter().map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<BTreeMap<_, _>>(),
        "exports": fields(&r.exports),
        "remotes": r.remotes.iter().map(|(n, fs)| (n.to_string(), fields(fs)))
            .collect::<BTreeMap<_, _>>(),
        "null_init": r.null_init.len(),
        "allocation": r.allocation.map(|a| [a.micro, a.logic, a.hyper]),
    })
}

/// The IR, checked and unsafe, right after lowering.
fn ir_stage(source: &str) -> Value {
    let Ok((program, analysis)) = semantics::check_source(source) else {
        return Value::Null;
    };
    if !analysis.is_ok() {
        return Value::Null;
    }
    let texts: Vec<String> = [false, true]
        .into_iter()
        .map(|is_unsafe| {
            let lowered = ir::lower(&program, &analysis, is_unsafe);
            ir::verify(&lowered).unwrap();
            ir::printer::program(&lowered)
        })
        .collect();
    json!(texts)
}

/// Each function after each pass, as its CRC-32, and the final IR. With SHOW,
/// the text after that many passes.
fn opt_stage(source: &str) -> Value {
    let Ok((program, analysis)) = semantics::check_source(source) else {
        return Value::Null;
    };
    if !analysis.is_ok() || source.chars().count() > 4 * LONG {
        return Value::Null;
    }
    let show = std::env::var("SHOW").map_or(0, |n| n.parse().unwrap());
    let results: Vec<Value> = [false, true]
        .into_iter()
        .map(|is_unsafe| {
            let mut lowered = ir::lower(&program, &analysis, is_unsafe);
            let mut trace = Vec::new();
            mist::opt::optimize_with(&mut lowered, |name, f, arrays| {
                let text = ir::printer::function(f, arrays);
                trace.push(format!("{name} {:08x}", crc32(text.as_bytes())));
                if trace.len() == show {
                    trace[show - 1] = format!("{name} {text}");
                }
            });
            ir::verify(&lowered).unwrap();
            json!([trace, ir::printer::program(&lowered)])
        })
        .collect();
    json!(results)
}

/// How often each block of the optimized program runs, and what copying loops
/// and joins makes of it.
fn loops_stage(source: &str) -> Value {
    use mist::analysis::frequency::{Frequencies, solve};
    use mist::numbers::float_text;
    use mist::opt::{duplicate_joins, optimize, repeat_shifting, unroll};
    let Ok((program, analysis)) = semantics::check_source(source) else {
        return Value::Null;
    };
    if !analysis.is_ok() || source.chars().count() > LONG {
        return Value::Null;
    }
    let mut lowered = ir::lower(&program, &analysis, false);
    optimize(&mut lowered);
    let frequencies = Frequencies::new(&lowered);
    let calls: Vec<String> = (frequencies.calls.iter())
        .map(|(name, x)| format!("{name} {}", float_text(*x)))
        .collect();
    let functions = [&lowered.main]
        .into_iter()
        .chain(lowered.functions.values());
    let blocks: Vec<Value> = (functions.zip(frequencies.blocks.values()))
        .map(|(f, found)| {
            let nodes: Vec<usize> = f.order.iter().map(|b| b.index()).collect();
            let chances: Vec<Vec<(usize, f64)>> = (found.chances.iter())
                .map(|row| row.iter().map(|(b, p)| (b.index(), *p)).collect())
                .collect();
            let solved = solve(&nodes, &chances, nodes[0], 1.0);
            let texts = |runs: &[f64]| -> Vec<String> {
                nodes.iter().map(|b| float_text(runs[*b])).collect()
            };
            json!([texts(&found.runs), texts(&solved)])
        })
        .collect();
    let mut out = vec![json!([calls, blocks])];
    for budget in [60, 1000] {
        let mut copied = lowered.clone();
        for _ in 0..4 {
            let added: Vec<[usize; 3]> = [&mut copied.main]
                .into_iter()
                .chain(copied.functions.values_mut())
                .map(|f| {
                    [
                        unroll(f, budget),
                        duplicate_joins(f, budget),
                        repeat_shifting(f, budget),
                    ]
                })
                .collect();
            ir::verify(&copied).unwrap();
            let text = ir::printer::program(&copied);
            out.push(json!([added, format!("{:08x}", crc32(text.as_bytes()))]));
            optimize(&mut copied);
        }
        out.push(json!(ir::printer::program(&copied)));
    }
    json!(out)
}

/// The checksum that Python's `zlib.crc32` gives.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// What a program does, run unoptimized for at most 20,000 steps.
fn run_stage(source: &str) -> Value {
    let Ok((program, analysis)) = semantics::check_source(source) else {
        return Value::Null;
    };
    if !analysis.is_ok() {
        return Value::Null;
    }
    let lowered = ir::lower(&program, &analysis, false);
    let options = |mlog_print, block| interpreter::Options {
        steps: 20_000,
        mlog_print,
        block,
        ..Default::default()
    };
    let conveyor = Some(Name::new("@conveyor"));
    json!([
        ran(|| interpret(&lowered, &options(false, None))),
        ran(|| interpret(&lowered, &options(true, conveyor))),
    ])
}

/// An outcome, or that the run panicked.
fn ran(run: impl FnOnce() -> Outcome) -> Value {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(o) => {
            let ending = match o.ending {
                Ending::End => "end",
                Ending::Stop => "stop",
                Ending::Timeout => "timeout",
            };
            json!([o.printed, ending, o.log, o.overflow])
        }
        Err(_) => json!("crash"),
    }
}

/// What the emulator makes of MLOG that Python generated
/// (`research/rust-port/emulate.py`).
fn emulate_stage(case: &str) -> Value {
    let case: Value = serde_json::from_str(case).unwrap();
    let names = |v: &Value| -> Vec<Name> {
        let names = v.as_array().unwrap().iter();
        names
            .map(|n| Name::new(n.as_str().unwrap().to_owned()))
            .collect()
    };
    let options = emulator::Options {
        content: (case["content"].as_object().unwrap().iter())
            .map(|(category, v)| (Name::new(category.clone()), names(v)))
            .collect(),
        builtins: (case["builtins"].as_object().unwrap().iter())
            .map(|(name, x)| {
                let x = match x {
                    Value::String(s) => MlogValue::Object(Name::new(s.clone())),
                    _ => MlogValue::Number(x.as_f64().unwrap()),
                };
                (Name::new(name.clone()), x)
            })
            .collect(),
        keeps_object: case["keeps_object"].as_bool().unwrap(),
        restarts_at_zero: case["restarts_at_zero"].as_bool().unwrap(),
        ..Default::default()
    };
    let results: Vec<Value> = [(1, false), (2, true)]
        .into_iter()
        .map(|(runs, buffers)| {
            let options = emulator::Options {
                buffers,
                ..options.clone()
            };
            let mut em = Emulator::new(case["text"].as_str().unwrap(), options);
            let result = ran(|| em.run(20_000, runs));
            let variables: BTreeMap<String, String> = {
                #[allow(clippy::iter_over_hash_type)]
                em.variables
                    .iter()
                    .map(|(n, x)| (n.to_string(), x.show()))
                    .collect()
            };
            json!([result, em.executed, variables])
        })
        .collect();
    json!(results)
}

/// The spellings of a number, given as its bits.
fn numbers_stage(bits: &str) -> Value {
    use mist::numbers::{float_text, literal_value, round_to, short_text, spell};
    let x = f64::from_bits(bits.parse().unwrap());
    let text = float_text(x);
    let unsigned = float_text(x.abs());
    json!([
        text,
        short_text(x),
        spell(x),
        float_text(literal_value(&unsigned)),
        float_text(round_to(x, 6))
    ])
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let corpus: Vec<String> =
        serde_json::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
    let stage = match &*args[1] {
        "syntax" => syntax_stage,
        "semantics" => semantics_stage,
        "ir" => ir_stage,
        "opt" => opt_stage,
        "loops" => loops_stage,
        "numbers" => numbers_stage,
        "run" => run_stage,
        "emulate" => emulate_stage,
        other => panic!("no stage {other}"),
    };
    std::panic::set_hook(Box::new(|_| {})); // reported as "crash"
    let run = |s: &String| catch_unwind(|| stage(s)).unwrap_or_else(|_| json!("crash"));
    let lines: Vec<String> = corpus.par_iter().map(|s| run(s).to_string()).collect();
    println!("{}", lines.join("\n"));
}
