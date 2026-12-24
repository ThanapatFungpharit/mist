//! Whether a program's MLOG does what the program does.

use mist::analysis::names::name_values;
use mist::codegen::Output;
use mist::intern::Name;
use mist::ir::{Instr, Operand, Program, Scalar, ValueId};
use mist::mlog::Value;
use rustc_hash::FxHashMap;

use crate::{Ending, Outcome, VariableNames, emulator, interpret, interpreter};

/// The interpreter's stand-ins for built-in variables.
pub fn builtins(program: &Program) -> FxHashMap<Name, Value> {
    let mut found = FxHashMap::default();
    let one = Value::Number(1.0);
    for f in program.each_function() {
        for i in f.instrs() {
            i.for_each_use(|x| {
                if let Operand::Symbol(name, Scalar::Number) = x {
                    found.insert(name, one); // `@thisx` and the like
                }
            });
            if let Instr::Mindustry {
                dests, name, args, ..
            } = i
                && *name == "builtin"
                && let Operand::Symbol(name, _) = args[0]
            {
                let value = if f.type_of(dests[0].into()) == Scalar::Number {
                    one
                } else {
                    Value::Object(Name::new(format!("<{name}>")))
                };
                found.insert(name, value);
            }
        }
    }
    found
}

/// How to emulate `output`, the MLOG of `program`, which has its storage.
pub fn options(program: &Program, output: &Output) -> emulator::Options {
    let storage = program.storage.as_ref().expect("a planned program");
    emulator::Options {
        content: storage.content.clone(),
        builtins: builtins(program),
        keeps_object: storage.keeps_object,
        restarts_at_zero: output.restarts_at_zero,
        ..emulator::Options::default()
    }
}

/// The variable of each value.
pub fn variables(program: &Program) -> VariableNames {
    let functions = [&program.main]
        .into_iter()
        .chain(program.functions.values());
    (functions.zip(name_values(program).into_values()))
        .flat_map(|(f, names)| {
            let names = names.into_iter().enumerate();
            names.filter_map(|(v, name)| Some(((f.name, ValueId::from(v)), name?)))
        })
        .collect()
}

/// What `program` does once planned, with its values in the variables that MLOG
/// keeps them in.
pub fn reference(program: &Program, block: Option<Name>) -> Outcome {
    let options = interpreter::Options {
        names: Some(&variables(program)),
        static_frames: true,
        mlog_print: true,
        block,
        ..interpreter::Options::default()
    };
    interpret(program, &options)
}

/// Whether an emulated run matches the reference. Printed text is compared as a
/// whole: merged prints (CODEGEN.md G10) split it otherwise. When the reference
/// ran out of steps, only what both printed counts.
pub fn is_same(got: &Outcome, reference: &Outcome) -> bool {
    let (a, b) = (got.printed.concat(), reference.printed.concat());
    if reference.ending != Ending::Timeout {
        return a == b && (got.ending, &got.log) == (reference.ending, &reference.log);
    }
    a.chars().zip(b.chars()).all(|(x, y)| x == y)
}
