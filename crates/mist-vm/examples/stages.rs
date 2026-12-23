//! What the compiler makes of a corpus at one stage, one JSON value a line,
//! to compare with `research/rust-port/reference.py`'s.
//!
//! Usage: cargo run -p mist-vm --example stages -- STAGE CORPUS.json

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use indexmap::IndexSet;
use mist::analysis::names::name_values;
use mist::calls::placement::{Estimator, numbered};
use mist::calls::remote::{call_remotely, helper, offloadable};
use mist::calls::{movable, plan_calls, prepare_calls, schedule};
use mist::codegen::{self, CodegenError, Output, generate_any};
use mist::intern::Name;
use mist::ir::{self, Arrays, Layout, Program};
use mist::mlog::Value as MlogValue;
use mist::numbers::Number;
use mist::processors::Allocation;
use mist::semantics::{self, Resolved};
use mist::source::{Span, quoted};
use mist::storage::{Options, Strategy, Tables, select_storage};
use mist::syntax::tokens::TokenValue;
use mist::syntax::{self, printer};
use mist_vm::{Emulator, Ending, Outcome, emulator, interpret, interpreter};
use rayon::prelude::*;
use rustc_hash::FxHashSet;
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

fn layout_text(layout: Option<&Layout>, arrays: &Arrays) -> String {
    let or_dash = |name: &Option<Name>| name.map_or("-".to_owned(), |n| n.to_string());
    match layout {
        None => "none".to_owned(),
        Some(Layout::Scalar(id)) => format!("scalar {id}"),
        Some(Layout::Memory { block, base }) => format!("memory {block} {base}"),
        Some(Layout::Keyed { category, base }) => format!("keyed {category} {base}"),
        Some(Layout::Spanned(x)) => {
            let blocks = joined(&x.blocks);
            format!(
                "spanned {blocks} {} {} {}",
                x.capacity, x.table, x.table_base
            )
        }
        Some(Layout::Packed {
            words,
            per_word,
            bits,
        }) => {
            let words = &arrays[*words];
            let of = layout_text(words.layout.as_ref(), arrays);
            format!("packed {per_word} {bits} of {} {of}", words.size())
        }
        Some(Layout::Table(x)) => {
            format!(
                "table {} {} {} {}",
                x.id,
                x.size,
                or_dash(&x.keyed),
                x.prefix
            )
        }
        Some(Layout::Text(x)) => {
            let (codes, category) = (joined(&x.codes), or_dash(&x.category));
            format!("text {codes} / {} {} {category}", x.offset, x.divisor)
        }
    }
}

fn joined<T: ToString>(items: impl IntoIterator<Item = T>) -> String {
    let texts: Vec<String> = items.into_iter().map(|x| x.to_string()).collect();
    texts.join(" ")
}

fn sorted_names<'a>(names: impl IntoIterator<Item = &'a Name>) -> String {
    joined(names.into_iter().collect::<BTreeSet<_>>())
}

/// Everything storage selection and call planning decide.
fn described(p: &Program) -> String {
    let mut lines = vec![ir::printer::program(p)];
    let names = name_values(p);
    let mut seen = IndexSet::new();
    let functions = [&p.main].into_iter().chain(p.functions.values());
    for (f, names) in functions.zip(names.values()) {
        let mut values: Vec<ir::ValueId> = f.scalar_params().collect();
        seen.extend(f.array_params());
        for (_, block) in f.each_block() {
            values.extend(&block.params);
            for i in &block.instrs {
                values.extend(i.defs());
                i.for_each_array(|a| {
                    seen.insert(a);
                });
            }
            seen.extend(block.terminator.arrays());
        }
        let name = |v: &ir::ValueId| names[v.index()].map_or("-".to_owned(), |n| n.to_string());
        let at = |v: &ir::ValueId| values.iter().position(|x| x == v).unwrap();
        lines.push(format!("{}: {}", f.name, joined(values.iter().map(name))));
        let kept = f.unchanged_params.iter().map(at);
        lines.push(format!("unchanged {}", joined(kept)));
    }
    for a in seen {
        let a = &p.arrays[a];
        let layout = layout_text(a.layout.as_ref(), &p.arrays);
        lines.push(format!("{} {} {layout}", a.hint, a.size()));
    }
    if let Some(s) = &p.storage {
        lines.push(format!("declared {}", sorted_names(&s.declared)));
        let memory = s.memory.iter().map(|(b, n)| format!("{b}={n}"));
        lines.push(format!("memory {}", joined(memory)));
        lines.push(format!("categories {}", sorted_names(&s.categories)));
        for x in &s.spans {
            let layout = Layout::Spanned(x.clone());
            lines.push(format!("span {}", layout_text(Some(&layout), &p.arrays)));
        }
        lines.extend(
            s.packed
                .iter()
                .map(|(n, a, b)| format!("packed {n} {a} {b}")),
        );
        lines.extend(s.texts.iter().map(|(n, a)| format!("text {n} {a}")));
        lines.push(format!("words {}", sorted_names(&s.words)));
        let flags = [s.keeps_object, s.objects].map(u8::from);
        lines.push(format!("flags {}", joined(flags)));
    }
    if let Some(s) = &p.stack {
        let layout = layout_text(Some(&s.layout), &p.arrays);
        lines.push(format!(
            "stack {layout} {} {}",
            s.capacity,
            u8::from(s.objects)
        ));
    }
    lines.push(format!("links {}", joined(&p.links)));
    let inlined = p.inlined.iter();
    lines.extend(inlined.map(|(n, (a, b))| format!("inlined {n} {a} {b}")));
    let helper = u8::from(p.helper);
    lines.push(format!("split {} {} {helper}", p.split, p.branched));
    lines.join("\n") + "\n"
}

/// The optimized program, if it checks.
fn optimized(source: &str) -> Option<Program> {
    let (program, analysis) = semantics::check_source(source).ok()?;
    if !analysis.is_ok() || source.chars().count() > 4 * LONG {
        return None;
    }
    let mut lowered = ir::lower(&program, &analysis, false);
    mist::opt::optimize(&mut lowered);
    Some(lowered)
}

/// Each text's CRC-32, or with SHOW, the whole text of that number.
fn summed(texts: Vec<String>) -> Value {
    let show = std::env::var("SHOW").map_or(usize::MAX, |n| n.parse().unwrap());
    let sums = texts.into_iter().enumerate().map(|(k, text)| {
        if k == show {
            text
        } else {
            format!("{:08x}", crc32(text.as_bytes()))
        }
    });
    json!(sums.collect::<Vec<_>>())
}

/// `storage` and `calls` on a copy of the program, as text or the error.
fn planned(p: &Program, options: &Options, stack: Option<Name>) -> String {
    let mut p = p.clone();
    match select_storage(&mut p, options).and_then(|()| plan_calls(&mut p, stack)) {
        Ok(()) => {
            ir::verify(&p).unwrap();
            described(&p)
        }
        Err(e) => format!("error {e}"),
    }
}

/// The program with each storage configuration, calls planned.
fn storage_stage(source: &str) -> Value {
    let Some(program) = optimized(source) else {
        return Value::Null;
    };
    let with = |memory: &[&'static str], prefer| Options {
        memory: memory.iter().map(|b| Name::new(*b)).collect(),
        prefer,
        ..Options::default()
    };
    let both = ["cell1", "bank1"];
    let configs = [
        with(&[], None),
        with(&both, None),
        with(&[], Some(Strategy::Scalar)),
        with(&both, Some(Strategy::Memory)),
        with(&[], Some(Strategy::Keyed)),
        Options {
            pack: true,
            ..with(&[], None)
        },
        Options {
            pack: true,
            ..with(&["bank1"], None)
        },
        Options {
            tables: Some(Tables::Both),
            ..with(&[], Some(Strategy::Table))
        },
        Options {
            tables: Some(Tables::Both),
            ..with(&[], Some(Strategy::Hybrid))
        },
        Options {
            memory_keeps_object: false,
            ..with(&["cell1"], None)
        },
        with(&["cell1", "cell2", "cell3"], Some(Strategy::Spanned)),
        Options {
            prefer_size: true,
            tables: Some(Tables::Full),
            ..with(&["cell1", "cell2"], None)
        },
        Options {
            split: 900,
            ..with(&[], None)
        },
        Options {
            split: 300,
            branches: false,
            ..with(&both, None)
        },
    ];
    let texts = configs.iter().map(|options| {
        let stack =
            (options.memory.len() == 1 && options.memory[0] == "cell1").then(|| Name::new("bank2"));
        planned(&program, options, stack)
    });
    summed(texts.collect())
}

/// The program prepared at several speed levels, then with storage.
fn prepare_stage(source: &str) -> Value {
    let Some(program) = optimized(source) else {
        return Value::Null;
    };
    let options = Options {
        memory: vec![Name::new("cell1")],
        split: 600,
        ..Options::default()
    };
    let mut out = Vec::new();
    for (inline_all, budget) in [(false, 0), (true, 0), (true, 150), (true, 1000)] {
        let mut p = program.clone();
        prepare_calls(&mut p, inline_all, budget);
        schedule(&mut p, &FxHashSet::default());
        ir::verify(&p).unwrap();
        out.push(described(&p));
        out.push(planned(&p, &options, None));
    }
    summed(out)
}

/// Everything code generation gives, or the error.
fn generated(output: Result<Output, CodegenError>) -> String {
    use mist::numbers::float_text;
    match output {
        Err(e) => format!("error {e}"),
        Ok(o) => {
            let flags = [o.restarts_at_zero, o.is_selectable].map(u8::from);
            let (report, warnings) = (o.report(), o.warnings.join("\n"));
            let estimate = float_text(o.estimate);
            let flags = joined(flags);
            format!("{}{report}\n{warnings}\n{estimate} {flags}\n", o.text)
        }
    }
}

/// MLOG for the program with several storage configurations.
fn generate_with(source: &str, duplicate: bool) -> Value {
    let Some(program) = optimized(source) else {
        return Value::Null;
    };
    let with = |memory: &[&'static str], prefer| Options {
        memory: memory.iter().map(|b| Name::new(*b)).collect(),
        prefer,
        ..Options::default()
    };
    let packed = Options {
        pack: true,
        ..with(&["bank1"], None)
    };
    let tables = |prefer| Options {
        tables: Some(Tables::Both),
        ..with(&[], Some(prefer))
    };
    let plain = Options {
        memory_keeps_object: false,
        ..with(&["cell1"], None)
    };
    let spanned = with(&["cell1", "cell2", "cell3"], Some(Strategy::Spanned));
    let split = Options {
        split: 700,
        ..with(&[], None)
    };
    let configs = [
        (with(&[], None), false, None),
        (
            with(&["cell1", "bank1"], Some(Strategy::Memory)),
            true,
            None,
        ),
        (with(&[], Some(Strategy::Keyed)), true, None),
        (with(&[], Some(Strategy::Keyed)), false, Some(0)),
        (packed, true, Some(150)),
        (tables(Strategy::Table), true, None),
        (tables(Strategy::Hybrid), false, Some(1000)),
        (plain, true, None),
        (spanned, true, Some(0)),
        (split, true, Some(500)),
    ];
    let texts = configs.iter().map(|(options, declare_unreached, budget)| {
        let mut p = program.clone();
        if let Some(budget) = budget {
            prepare_calls(&mut p, true, *budget);
        }
        schedule(&mut p, &FxHashSet::default());
        let stack = (options.memory.len() == 1).then(|| Name::new("bank2"));
        let planned = select_storage(&mut p, options).and_then(|()| plan_calls(&mut p, stack));
        if let Err(e) = planned {
            return format!("error {e}");
        }
        let how = codegen::Options {
            declare_unreached: *declare_unreached,
            duplicate,
        };
        generated(generate_any(&p, how))
    });
    summed(texts.collect())
}

fn draft_stage(source: &str) -> Value {
    generate_with(source, false)
}

fn generate_stage(source: &str) -> Value {
    generate_with(source, true)
}

/// The whole compiler, with several options.
fn compile_stage(source: &str) -> Value {
    use mist::{CompileError, Options, compile};
    let with = |memory: &[&'static str], stack: Option<&'static str>| Options {
        memory: memory.iter().map(|b| Name::new(*b)).collect(),
        stack: stack.map(Name::new),
        ..Options::default()
    };
    let configs = [
        with(&[], None),
        Options {
            is_unsafe: true,
            declare_unreached: false,
            ..with(&["cell1", "bank1"], Some("bank2"))
        },
        Options {
            speed: false,
            ..with(&["cell1"], None)
        },
    ];
    let texts = configs
        .iter()
        .map(|options| match compile(source, options) {
            Err(CompileError::Syntax(e)) => format!("error {}", e.message),
            Err(e) => format!("error {e}"),
            Ok(mut output) => {
                let helpers = std::mem::take(&mut output.helpers);
                let mut text = String::new();
                for (h, own) in helpers {
                    text += &format!("# {}: {}\n{}", h.name, h.kind, generated(Ok(own)));
                }
                text += &generated(Ok(output));
                text
            }
        });
    summed(texts.collect())
}

/// Which functions helpers run, the ticks, and the programs.
fn helpers_stage(source: &str) -> Value {
    use mist::numbers::float_text;
    let Some(base) = optimized(source) else {
        return Value::Null;
    };
    let names = offloadable(&base);
    let free = movable(&base);
    let mut out = vec![format!("{} / {}", joined(&names), sorted_names(&free))];
    for (micro, logic, hyper) in [(1, 2, 0), (0, 1, 1), (3, 0, 0)] {
        let allocation = Allocation {
            micro,
            logic,
            hyper,
        };
        let helpers = allocation.helpers(base.links.iter().map(|b| b.as_str()));
        let estimator = Estimator::new(&base, &helpers, allocation.main());
        let mut assignment = estimator.fastest(&names);
        let placed = (assignment.iter()).map(|(n, h)| format!("{n}={}", helpers[*h].name));
        let ticks = float_text(estimator.ticks(&assignment));
        out.push(format!("{} {ticks}", joined(placed)));
        for name in &names {
            if !assignment.contains_key(name) {
                let h = estimator.cheapest_helper(&assignment, *name, None).unwrap();
                assignment.insert(*name, h);
                let ticks = float_text(estimator.ticks(&assignment));
                out.push(format!("{name} {} {ticks}", helpers[h].name));
            }
        }
        let remotes = numbered(&assignment, &helpers, &names);
        let mut program = base.clone();
        call_remotely(&mut program, &remotes);
        let free = movable(&program);
        schedule(&mut program, &free);
        ir::verify(&program).unwrap();
        out.push(described(&program));
        for h in &helpers {
            let own: Vec<Name> = (remotes.iter())
                .filter(|(_, r)| r.processor == *h.name)
                .map(|(n, _)| *n)
                .collect();
            if !own.is_empty() {
                let program = helper(base.clone(), &own);
                ir::verify(&program).unwrap();
                out.push(described(&program));
            }
        }
    }
    summed(out)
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
        "storage" => storage_stage,
        "prepare" => prepare_stage,
        "helpers" => helpers_stage,
        "draft" => draft_stage,
        "generate" => generate_stage,
        "compile" => compile_stage,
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
