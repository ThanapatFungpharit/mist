//! The rewrites on lines written by hand (CODEGEN.md G10).

use rustc_hash::FxHashMap;

use super::duplicate::{candidates, duplicated, selections};
use super::*;
use crate::codegen::conserve::{is_near, optimized, violations};
use crate::codegen::facts::Facts;
use crate::codegen::line::{Label, Line, Role};
use crate::codegen::{Attempt, Layout, emit};
use crate::content::Content;
use crate::mlog::Cmp;
use crate::mlog::text::tokens;

/// Lines of MLOG with labels: `name:` places one, and jumps name them.
struct Written {
    items: Vec<Item>,
    weights: Weights,
    labels: FxHashMap<String, Label>,
}

fn written(lines: &[&str]) -> Written {
    let mut weights = Weights::default();
    let mut labels: FxHashMap<String, Label> = FxHashMap::default();
    let mut label =
        |name: &str| *(labels.entry(name.to_owned())).or_insert_with(|| weights.label());
    let mut items = Vec::new();
    for line in lines {
        if let Some(name) = line.strip_suffix(':') {
            items.push(Item::Label(label(name)));
            continue;
        }
        let words: Vec<Name> = tokens(line).into_iter().map(Name::from).collect();
        items.push(match words[..] {
            [jump, to, always] if jump == "jump" && always == "always" => {
                Line::jump(label(&to), None).into()
            }
            [jump, to, cmp, x, y] if jump == "jump" => {
                let cmp = Cmp::ALL.iter().find(|c| cmp == c.text()).unwrap();
                Line::jump_if(label(&to), *cmp, x, y).into()
            }
            // `ret x name`: a return address.
            [ret, dest, to] if ret == "ret" => Line::set_label(dest, label(&to)).into(),
            _ => Line::plain(words).into(),
        });
    }
    Written {
        items,
        weights,
        labels,
    }
}

impl Written {
    /// The lines `items` as text, with labels by name.
    fn shown(&self, items: &[Item]) -> Vec<String> {
        let name = |label: Label| {
            let found = self.labels.iter().find(|(_, l)| **l == label);
            found.map_or("?", |(name, _)| name)
        };
        let lines = items.iter().filter_map(Item::line);
        lines
            .map(|line| {
                if let Some(label) = line.always() {
                    return format!("jump {} always", name(label));
                }
                match &line.code {
                    crate::codegen::Code::Jump {
                        label,
                        test: Some(t),
                    } => format!("jump {} {} {} {}", name(*label), t.cmp.text(), t.x, t.y),
                    crate::codegen::Code::SetLabel { dest, label } => {
                        format!("ret {dest} {}", name(*label))
                    }
                    _ => line.tokens().join_words(),
                }
            })
            .collect()
    }
}

trait Words {
    fn join_words(&self) -> String;
}

impl Words for [Name] {
    fn join_words(&self) -> String {
        let words: Vec<&str> = self.iter().map(|t| t.as_str()).collect();
        words.join(" ")
    }
}

/// The lines after every rewrite but tail duplication, with a two-name block table
/// and the variables of packed `words`.
fn cleaned(lines: &[&str], declared: &[&'static str], words: &[&'static str]) -> Vec<String> {
    let content: Content = [(
        Name::new("block"),
        vec![Name::new("graphite-press"), Name::new("multi-press")],
    )]
    .into_iter()
    .collect();
    let set = |names: &[&'static str]| -> FxHashSet<Name> {
        names.iter().map(|n| Name::new(*n)).collect()
    };
    let (declared, words) = (set(declared), set(words));
    let mut written = written(lines);
    let cleanup = Cleanup {
        content: ContentNames::new(&content, &declared),
        words: &words,
        elements: &declared,
        use_format: false,
    };
    let options = Options {
        limit: 1000,
        duplicate: false,
        select: false,
    };
    let items = std::mem::take(&mut written.items);
    let (items, _) = optimize(items, &mut written.weights, &cleanup, options);
    written.shown(&items)
}

fn folded(lines: &[&str], declared: &[&'static str]) -> Vec<String> {
    cleaned(lines, declared, &[])
}

/// A keyed element at a constant index, as tail duplication leaves it: lookup,
/// sensor @name, read and write all fold.
#[test]
fn constant_content_folds_to_the_keyed_variable() {
    let access = [
        "lookup block _v1 0",
        "sensor _v1 _v1 @name",
        "read _v3 @this _v1",
        "op or _v2 _v3 16",
        "write _v2 @this _v1",
    ];
    let keyed = ["op or graphite-press graphite-press 16"];
    assert_eq!(folded(&access, &["graphite-press"]), keyed);
    // A name the program never declares keeps its read and write: a write by key to
    // a variable no line names does nothing.
    let kept = [
        "read _v3 @this \"graphite-press\"",
        "op or _v2 _v3 16",
        "write _v2 @this \"graphite-press\"",
    ];
    assert_eq!(folded(&access, &[]), kept);
}

#[test]
fn constant_content_keeps_what_it_cannot_fold() {
    let declared = ["graphite-press", "multi-press", "_t0_1"];
    // Past the table, lookup gives null: left as it is.
    let past = ["lookup block _v1 2", "print _v1"];
    assert_eq!(folded(&past, &declared), past);
    // A table element, whose name starts with `_`, keeps its read (STORAGE.md
    // §5.7).
    let element = ["read _v0 @this \"_t0_1\"", "print _v0"];
    assert_eq!(folded(&element, &declared), element);
    // A generated variable holds its content through the lines in between.
    let apart = [
        "lookup block _v1 1",
        "wait 1",
        "sensor _v2 _v1 @name",
        "print _v2",
    ];
    assert_eq!(
        folded(&apart, &declared),
        ["wait 1", "print \"multi-press\""]
    );
}

/// 7 / 2 is a fraction and 7 / 0 is null: neither becomes a literal (OPTIMIZE.md
/// §2).
#[test]
fn a_division_of_constants_folds_to_an_integer_only() {
    for (line, folds_to) in [
        ("op div _v1 8 2", Some("print 4")),
        ("op div _v1 7 2", None),
        ("op div _v1 7 0", None),
        ("op idiv _v1 7 2", Some("print 3")),
    ] {
        let lines = [line, "print _v1"];
        let expected = folds_to.map_or(lines.to_vec(), |line| vec![line]);
        assert_eq!(folded(&lines, &[]), expected);
    }
    // The index of an odd-only sieve's copied first pass (issue #41).
    let index = [
        "op div _v1 2 2",
        "lookup block _v1 _v1",
        "sensor _v1 _v1 @name",
        "print _v1",
    ];
    assert_eq!(folded(&index, &[]), ["print \"multi-press\""]);
}

/// A packed word is an integer in [0, 2^53): every step converts back to a double
/// exactly, so one step equals two (OPTIMIZE.md O14).
#[test]
fn constant_bitwise_steps_on_a_packed_word_chain() {
    let chained = |steps: &[&str], expected: &[&str]| {
        let lines = [&["top:", "print kiln"], steps, &["jump top always"]].concat();
        let expected = [&["print kiln"], expected, &["jump top always"]].concat();
        assert_eq!(cleaned(&lines, &[], &["kiln", "_a0_0"]), expected);
    };
    chained(
        &[
            "op or kiln kiln 8",
            "op or kiln kiln 128",
            "op or kiln kiln 2048",
        ],
        &["op or kiln kiln 2184"],
    );
    chained(
        &["op and kiln kiln -9", "op and kiln kiln -129"],
        &["op and kiln kiln -137"],
    );
    chained(
        &["op xor kiln kiln 3", "op xor kiln 5 kiln"],
        &["op xor kiln kiln 6"],
    );
    // Through a generated variable that is dead after.
    chained(
        &["op or _v0 _a0_0 1", "op or _a0_0 _v0 2", "print _a0_0"],
        &["op or _a0_0 _a0_0 3", "print _a0_0"],
    );
    // Not a packed word: it may be past 2^53, where a step rounds. Constants past
    // 2^53, different operators, and a step whose result is still read.
    for kept in [
        &["op or smelter smelter 1", "op or smelter smelter 2"][..],
        &["op or kiln kiln 9007199254740992", "op or kiln kiln 1"],
        &["op or kiln kiln 1", "op and kiln kiln 3"],
        &["op or _v0 kiln 1", "op or kiln _v0 2", "print _v0"],
    ] {
        chained(kept, kept);
    }
    // A jump target between.
    let lines = [
        "print kiln",
        "op or kiln kiln 1",
        "in:",
        "op or kiln kiln 2",
        "jump in always",
    ];
    let expected: Vec<&str> = lines.into_iter().filter(|x| *x != "in:").collect();
    assert_eq!(cleaned(&lines, &[], &["kiln"]), expected);
}

/// `k = 2` before each of two calls of a function made of `body`: how many are
/// left once those a call keeps are gone.
fn frame_sets(before: &str, body: &str) -> usize {
    let calls = [
        before,
        "set _v1 2",
        "ret _ret0 back",
        "jump f always",
        "back:",
        "set _v1 2",
        "ret _ret0 again",
        "jump f always",
        "again:",
        "print _v1",
        "end",
        "f:",
        body,
        "set @counter _ret0",
    ];
    let lines: Vec<&str> = calls.into_iter().filter(|x| !x.is_empty()).collect();
    let mut view = View::new(written(&lines).items);
    copies::remove_repeated_sets(&mut view, true);
    view.apply();
    let sets = view
        .lines()
        .filter(|x| x.tokens().join_words() == "set _v1 2");
    sets.count()
}

#[test]
fn a_frame_value_is_kept_across_a_call_that_doesnt_write_it() {
    assert_eq!(frame_sets("", "print _v1"), 1);
    assert_eq!(frame_sets("", "op add _v1 _v1 1"), 2);
    assert_eq!(frame_sets("", "sensor _v1 @unit @x"), 2);
    // A jump to the first call's return address, which `k` may reach holding
    // anything.
    assert_eq!(frame_sets("jump back notEqual _v9 0", "print _v1"), 2);
}

/// The second `set _v3 2` goes, as `_v3` already holds 2, but the two jumps around
/// it don't become `jump head lessThan _v1 _v0` until tail duplication is done: the
/// loop's first pass is copied in place of `jump head`, where `_v3 * _v3` folds to
/// 4 (#42).
#[test]
fn a_branch_turns_around_only_once_tail_duplication_is_done() {
    let mut written = written(&[
        "set _v3 2",
        "jump exit greaterThanEq _v1 _v0",
        "set _v3 2",
        "jump head always",
        "exit:",
        "print _v3",
        "end",
        "head:",
        "op mul _v4 _v3 _v3",
        "op add _v3 _v3 1",
        "print _v4",
        "jump head lessThan _v3 _v1",
        "jump exit always",
    ]);
    written.weights.set(written.labels["head"], 10.0);
    let (content, none) = (Content::default(), FxHashSet::default());
    let cleanup = Cleanup {
        content: ContentNames::new(&content, &none),
        words: &none,
        elements: &none,
        use_format: false,
    };
    let options = Options {
        limit: 1000,
        duplicate: true,
        select: false,
    };
    let items = std::mem::take(&mut written.items);
    let (items, _) = optimize(items, &mut written.weights, &cleanup, options);
    let expected = [
        "set _v3 2",
        "jump exit greaterThanEq _v1 _v0",
        "set _v3 3",
        "print 4",
        "jump head lessThan 3 _v1",
    ];
    assert_eq!(written.shown(&items)[..5], expected);
}

#[test]
fn a_return_address_threads_through_jumps_but_not_past_the_end() {
    let written = written(&[
        "ret _ret0 back",
        "jump f always",
        "back:",
        "jump join always",
        "join:",
        "jump past always",
        "f:",
        "set @counter _ret0",
        "past:",
    ]);
    let mut view = View::new(written.items.clone());
    assert!(jumps::thread_returns(&mut view));
    view.apply();
    assert_eq!(written.shown(&view.items)[0], "ret _ret0 join");
}

/// Each line the copies take from runs that much less often: what it has left and
/// its copies come to what it ran before, also when copies end at each other's
/// jumps, and the weights still conserve flow.
#[test]
fn tail_duplication_moves_weight_from_originals_to_copies() {
    let mut checked = 0;
    for (name, source) in crate::testing::programs() {
        let mut program = optimized(&source);
        crate::calls::prepare_calls(&mut program, true, 150);
        let options = crate::storage::Options {
            memory: vec!["bank1".into()],
            ..Default::default()
        };
        crate::storage::select_storage(&mut program, &options).unwrap();
        crate::calls::plan_calls(&mut program, Some("bank2".into())).unwrap();
        let facts = Facts::new(&program, program.storage.as_ref().unwrap());
        let attempt = Attempt {
            layout: Layout {
                rotate: true,
                nested: false,
                loop_fills: false,
            },
            duplicate: true,
            select: false,
        };
        let how = crate::codegen::Options {
            declare_unreached: true,
            duplicate: true,
        };
        let emitted = emit(&facts, how, attempt).unwrap().emitter;
        let mut weights = emitted.weights;
        let view = View::new(emitted.out);
        let is_conserved = violations(&view, &weights, &[]).is_empty();
        let before = weigh(&view, &weights);
        let found = candidates(&view, &weights);
        for chosen in selections(&found, 200) {
            // A line's copies share its place in memory: a role is the one change.
            let new = View::new(duplicated(&view, &chosen, &mut weights));
            let after = weigh(&new, &weights);
            // A copy saves its jump or nothing, however the weights were made.
            assert!(
                after.iter().sum::<f64>() <= before.iter().sum::<f64>() + 1e-9,
                "{name}"
            );
            let mut left: FxHashMap<*const Line, f64> = FxHashMap::default();
            for (n, weight) in after.iter().enumerate() {
                *left.entry(new.line(n)).or_default() += weight;
            }
            let shared = |m: &usize| view.line(*m).role == Role::None;
            for m in (0..view.len()).filter(shared) {
                let left = left.get(&std::ptr::from_ref(view.line(m))).copied();
                let left = left.unwrap_or(0.0);
                if chosen.iter().any(|c| c.line == m) {
                    // The jump is gone: its copy saves it.
                    assert!(left <= before[m] + 1e-9, "{name}: line {m}");
                } else {
                    assert!(is_near(left, before[m]), "{name}: line {m}");
                }
            }
            if is_conserved && matches!(name.as_str(), "digit-sum" | "gcd-sum" | "sort") {
                assert_eq!(violations(&new, &weights, &[]), [""; 0], "{name}");
            }
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked}");
}

/// An operation made already goes, or copies the variable that holds its result;
/// not once something it reads changed, past a jump target, or for `rand`.
#[test]
fn an_operation_is_made_once_in_a_straight_run() {
    let twice = |second: &str, between: &str| {
        let lines = [
            "sensor _v1 @unit @x",
            "op mod _v2 _v1 7",
            "print _v2",
            between,
            second,
            "print _v2",
            "print _v3",
        ];
        let lines: Vec<&str> = lines.into_iter().filter(|x| !x.is_empty()).collect();
        let shown = folded(&lines, &[]);
        shown.iter().filter(|x| x.starts_with("op mod")).count()
    };
    assert_eq!(twice("op mod _v2 _v1 7", ""), 1);
    assert_eq!(twice("op mod _v3 _v1 7", ""), 1);
    assert_eq!(twice("op mod _v2 _v1 8", ""), 2);
    assert_eq!(twice("op mod _v2 _v1 7", "sensor _v1 @unit @y"), 2);
    // Written over since: neither variable holds the result.
    assert_eq!(twice("op mod _v3 _v1 7", "sensor _v2 @unit @y"), 2);
    let random = ["op rand _v1 9", "print _v1", "op rand _v1 9", "print _v1"];
    assert_eq!(folded(&random, &[]), random);
    // An exposed variable may change at any time.
    let exposed = [
        "op add _v1 shared 1",
        "print _v1",
        "op add _v1 shared 1",
        "print _v1",
    ];
    assert_eq!(folded(&exposed, &[]), exposed);
    let entered = [
        "sensor _v1 @unit @x",
        "op mod _v2 _v1 7",
        "print _v2",
        "in:",
        "op mod _v2 _v1 7",
        "print _v2",
        "op add _v1 _v1 _v2",
        "jump in lessThan _v1 50",
    ];
    let kept: Vec<&str> = entered.into_iter().filter(|x| *x != "in:").collect();
    assert_eq!(folded(&entered, &[]), kept);
}

/// A jump past one that failed on the same operands is settled, until one of them
/// changes.
#[test]
fn a_failed_jump_settles_the_next_on_the_same_operands() {
    // The jumps left, and whether the lines after the second still are.
    let left = |first: &str, between: &str, second: &str| {
        let lines = [
            "sensor _v1 @unit @x",
            "sensor _v2 @unit @y",
            first,
            between,
            second,
            "print _v2",
            "end",
            "out:",
            "print _v1",
        ];
        let shown = folded(&lines, &[]);
        let jumps = shown.iter().filter(|x| x.starts_with("jump"));
        let is_reached = shown.iter().any(|x| x == "print _v2");
        (jumps.cloned().collect::<Vec<_>>(), is_reached)
    };
    let first = "jump out lessThan _v1 _v2";
    // The same one never holds, its opposite always does.
    let one = vec![first.to_owned()];
    assert_eq!(left(first, "print 1", first), (one.clone(), true));
    let opposite = "jump out greaterThanEq _v1 _v2";
    assert_eq!(left(first, "print 1", opposite), (one, false));
    for (between, second) in [
        ("print 1", "jump out greaterThan _v1 _v2"),
        ("print 1", "jump out lessThan _v2 _v1"),
        ("sensor _v2 @unit @y", first),
    ] {
        let both = vec![first.to_owned(), second.to_owned()];
        assert_eq!(left(first, between, second), (both, true));
    }
}

/// `set X A` goes when `X` can hold the value all along.
#[test]
fn a_value_is_computed_in_the_element_it_is_stored_in() {
    let merged = |lines: &[&str]| folded(lines, &["graphite-press"]);
    // Read again after the copy, and set on both ways of a branch.
    let read_after = [
        "sensor _v0 @unit @x",
        "jump other lessThan _v0 3",
        "op mod _v1 _v0 9",
        "jump store always",
        "other:",
        "op add _v1 _v0 4",
        "store:",
        "print 1",
        "set graphite-press _v1",
        "wait 1",
        "jump out equal _v1 2",
        "print graphite-press",
        "out:",
        "print _v1",
    ];
    let expected = [
        "sensor _v0 @unit @x",
        "jump other lessThan _v0 3",
        "op mod graphite-press _v0 9",
        "jump store always",
        "op add graphite-press _v0 4",
        "print 1",
        "wait 1",
        "jump out equal graphite-press 2",
        "print graphite-press",
        "print graphite-press",
    ];
    assert_eq!(merged(&read_after), expected);
    // The old value of the element is still read, or it is written while the
    // variable's value is still needed: by its name, or by a key.
    let value = ["sensor _v0 @unit @x", "op mod _v1 _v0 9"];
    for rest in [
        &[
            "print graphite-press",
            "set graphite-press _v1",
            "print _v1",
        ][..],
        &[
            "wait 1",
            "read _v2 @this _v0",
            "set graphite-press _v1",
            "print _v2",
        ],
        &[
            "wait 1",
            "print 1",
            "set graphite-press _v1",
            "wait 1",
            "set graphite-press 5",
            "print _v1",
        ],
        &[
            "wait 1",
            "print 1",
            "set graphite-press _v1",
            "wait 1",
            "write 5 @this _v0",
            "print _v1",
        ],
        // Not an element: another processor may read it at any time.
        &["wait 1", "print 1", "set shared _v1", "print _v1"],
    ] {
        let lines = [&value[..], rest].concat();
        let copies = |lines: &[String]| {
            let copies = lines
                .iter()
                .filter(|x| x.starts_with("set") && x.ends_with("_v1"));
            copies.count()
        };
        assert_eq!(copies(&merged(&lines)), 1, "{rest:?}");
    }
    // A loop: the value of the last pass is still in the element.
    let around = [
        "top:",
        "sensor _v0 @unit @x",
        "print graphite-press",
        "op mod _v1 _v0 9",
        "jump top equal _v1 4",
        "wait 1",
        "set graphite-press _v1",
        "jump top always",
    ];
    let kept: Vec<&str> = around.into_iter().filter(|x| *x != "top:").collect();
    assert_eq!(merged(&around), kept);
}

/// The lines after every rewrite but tail duplication, where prints may merge
/// through `format`. Each value prints at most `longest` characters.
fn templates(lines: &[&str], longest: Option<usize>) -> Vec<String> {
    let mut written = written(lines);
    let (content, none) = (Content::default(), FxHashSet::default());
    let cleanup = Cleanup {
        content: ContentNames::new(&content, &none),
        words: &none,
        elements: &none,
        use_format: true,
    };
    let options = Options {
        limit: 1000,
        duplicate: false,
        select: false,
    };
    let items = std::mem::take(&mut written.items).into_iter();
    let items = items.map(|item| match item {
        Item::Line(line) => Line::clone(&line).with_longest(longest).into(),
        label => label,
    });
    let (items, _) = optimize(items.collect(), &mut written.weights, &cleanup, options);
    written.shown(&items)
}

#[test]
fn a_constant_fills_its_placeholder() {
    let lines = [
        "sensor _v0 @unit @x",
        "print \"{0}-{0}!\"",
        "format \"a\"",
        "format _v0",
    ];
    let expected = ["sensor _v0 @unit @x", "print \"a-{0}!\"", "format _v0"];
    assert_eq!(templates(&lines, None), expected);
    // Only the first placeholder left: a value filled one before it.
    let after = [
        "sensor _v0 @unit @x",
        "print \"{0}-{0}!\"",
        "format _v0",
        "format \"a\"",
    ];
    assert_eq!(templates(&after, None), after);
}

/// The template takes as many prints as surely fit the text buffer, a
/// placeholder counting for its own three characters until it is filled.
#[test]
fn a_template_takes_the_prints_that_fit() {
    let text = format!("print \"{}\"", "x".repeat(20));
    let mut lines = vec!["sensor _v0 @unit @x"];
    for _ in 0..30 {
        lines.extend(["print _v0", &text]);
    }
    lines.push("printflush message1");
    let first = |longest: Option<usize>| {
        let shown = templates(&lines, longest);
        let formats = shown[2..].iter().take_while(|x| x.starts_with("format"));
        formats.count()
    };
    // Below 400 characters: 84, 23 and 23 a pair, and a value more.
    assert_eq!(first(None), 4);
    assert_eq!(first(Some(3)), 18);
    assert_eq!(first(Some(1)), 18);
}

/// Where each value of a temporary is needed was found again for every `set` that copies
/// it: with many of both, as tail duplication leaves them, that took seconds.
#[test]
fn copies_of_a_temporary_with_many_writers_are_tried_in_time() {
    const COUNT: usize = 450;
    let mut lines = Vec::new();
    for k in 0..COUNT {
        lines.push(format!("jump w{k} equal x {k}"));
    }
    lines.push("end".to_owned());
    for k in 0..COUNT {
        lines.extend([
            format!("w{k}:"),
            format!("op add _t0 x {k}"),
            "jump all always".to_owned(),
        ]);
    }
    lines.push("all:".to_owned());
    // `_v{k}` changes while `_t0` is still needed, so no `set` can go.
    for k in 0..COUNT {
        lines.push(format!("set _v{k} _t0"));
        lines.push(format!("op add _v{k} _v{k} 1"));
        lines.push(format!("print _v{k}"));
    }
    lines.push("print _t0".to_owned());
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut view = View::new(written(&lines).items);
    let start = std::time::Instant::now();
    assert!(!coalesce::compute_in_place(
        &mut view,
        &FxHashSet::default()
    ));
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}
