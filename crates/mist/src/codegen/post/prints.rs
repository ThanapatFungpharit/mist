//! Merging `print` and `wait` lines (CODEGEN.md G10).

use super::view::View;
use crate::codegen::line::{Item, Kind, Line, is_number};
use crate::intern::Name;
use crate::mlog::Value;
use crate::mlog::text::{number, quoted, unquoted};

/// `LExecutor.maxTextBuffer`: `print` appends no further.
pub const TEXT_BUFFER: usize = 400;
/// The longest text a non-string value prints: a Java `double` takes at most 24
/// characters, `null` 4, a content, block, unit or team name fewer than 64.
const VALUE_TEXT_MAX: usize = 64;

/// What `format` puts its value in the place of.
const PLACEHOLDER: &str = "{0}";

/// What `print` appends for a constant operand.
fn constant_text(token: Name) -> Option<String> {
    if token.starts_with('"') {
        Some(unquoted(&token))
    } else if is_number(&token) {
        Some(Value::Number(token.parse().expect("a number")).printed())
    } else {
        (token == "null").then(|| "null".to_owned())
    }
}

/// The most characters a `print` or a `format` appends.
fn longest(line: &Line) -> usize {
    let constant = constant_text(line.uses[0]).map(|text| text.chars().count());
    constant.or(line.longest).unwrap_or(VALUE_TEXT_MAX)
}

/// An upper bound on the text buffer's length before each line, along every
/// path; `None` before a line no path reaches. `printflush` and `draw print` empty it; past
/// `TEXT_BUFFER` it is unbounded.
fn text_bounds(view: &View) -> Vec<Option<usize>> {
    let mut before = vec![None; view.len()];
    before[0] = Some(0);
    let mut work = vec![0];
    while let Some(n) = work.pop() {
        let line = view.line(n);
        let length = before[n].expect("a line reached");
        let mut after = match line.kind {
            Kind::PrintFlush => 0,
            Kind::Print | Kind::Format => length + longest(line),
            Kind::PrintChar => length + 1,
            Kind::Draw if line.is_draw_print() => 0,
            // Text of the map's, which may hold a placeholder.
            Kind::Other if line.is_locale_print() => TEXT_BUFFER,
            _ => length,
        };
        if after >= TEXT_BUFFER {
            after = 1 << 30;
        }
        for m in view.successors(n) {
            if Some(after) > before[m] {
                before[m] = Some(after);
                work.push(m);
            }
        }
    }
    before
}

fn print(text: &str) -> Line {
    Line::plain(vec!["print".into(), Name::new(quoted(text))])
}

/// Merges the prints of a straight run of lines. Adjacent constants always
/// become one string: `print` truncates the same either way. With `use_format`,
/// the run's constants become one string with `{0}` for each value, filled in by
/// `format` where the value was printed, when the buffer is known to stay within
/// `TEXT_BUFFER` (where `format`, unlike `print`, would not truncate). The caller
/// guarantees no printed text contains a placeholder.
pub fn merge_prints(view: &mut View, use_format: bool) -> bool {
    let mut bounds = None;
    let mut changed = false;
    let mut n = 0;
    while n < view.len() {
        if view.line(n).kind != Kind::Print {
            n += 1;
            continue;
        }
        let mut group = vec![n];
        let mut end = n + 1;
        while end < view.len() && !view.is_leader(end) {
            let line = view.line(end);
            if line.kind == Kind::Print {
                group.push(end);
            } else if line.dest.is_none() || line.ends {
                // Only lines that just write a variable may stand between.
                break;
            }
            end += 1;
        }
        let texts: Vec<Option<String>> = (group.iter())
            .map(|g| constant_text(view.line(*g).uses[0]))
            .collect();
        if use_format && texts.iter().flatten().count() >= 2 {
            let bounds = bounds.get_or_insert_with(|| text_bounds(view));
            // As many of them as are sure to fit, also while each value is still a
            // placeholder.
            let mut total = bounds[n].unwrap_or(0);
            let is_fitting = |(g, text): &(&usize, &Option<String>)| {
                let length = longest(view.line(**g));
                total += if text.is_some() {
                    length
                } else {
                    length.max(PLACEHOLDER.len())
                };
                total < TEXT_BUFFER
            };
            let fitting = group.iter().zip(&texts).take_while(is_fitting).count();
            if texts[..fitting].iter().flatten().count() >= 2 {
                merge_with_format(view, &group[..fitting], &texts[..fitting]);
                return true;
            }
        }
        // Runs of adjacent constants only.
        let mut k = 0;
        while k < group.len() {
            let first = k;
            let mut text = String::new();
            while let Some(Some(t)) = texts.get(k)
                && group[k] == group[first] + (k - first)
            {
                text.push_str(t);
                k += 1;
            }
            if k - first >= 2 {
                view.edit(group[first], print(&text));
                group[first + 1..k].iter().for_each(|g| view.remove(*g));
                changed = true;
            }
            k = k.max(first + 1);
        }
        n = end;
    }
    changed
}

/// Prints the constants of `group` at once, with a placeholder for each value.
fn merge_with_format(view: &mut View, group: &[usize], texts: &[Option<String>]) {
    let template: String = (texts.iter())
        .map(|t| t.as_deref().unwrap_or(PLACEHOLDER))
        .collect();
    let head = print(&template);
    for (g, text) in group.iter().zip(texts) {
        if text.is_some() {
            view.remove(*g);
        } else {
            let line = view.line(*g);
            let format = Line::plain(vec!["format".into(), line.uses[0]]);
            view.edit(*g, format.with_longest(line.longest));
        }
    }
    if texts[0].is_some() {
        view.edit(group[0], head);
    } else {
        view.insert(view.pos[group[0]], vec![Item::from(head)]);
    }
}

/// `print "…{0}…"` then, in the same straight run, a `format` of a constant that
/// fills its first placeholder: the text holds the constant itself, and the
/// `format` goes. A value merged into a template may turn out constant once tail
/// duplication has copied the lines.
pub fn fill_placeholders(view: &mut View) -> bool {
    let mut changed = false;
    // The template printed last, while no `format` has filled any of it.
    let mut template: Option<(usize, String)> = None;
    for n in 0..view.len() {
        if view.is_leader(n) {
            template = None;
        }
        let line = view.line(n);
        match line.kind {
            Kind::Print => {
                let text = constant_text(line.uses[0]).filter(|text| text.contains(PLACEHOLDER));
                template = text.map(|text| (n, text));
            }
            Kind::Format => {
                if let Some((at, text)) = template.take()
                    && let Some(value) = constant_text(line.uses[0])
                {
                    let filled = text.replacen(PLACEHOLDER, &value, 1);
                    view.edit(at, print(&filled));
                    view.remove(n);
                    changed = true;
                }
            }
            // Only lines that just write a variable may stand between.
            _ if line.dest.is_none() || line.ends => template = None,
            _ => {}
        }
    }
    changed
}

/// `wait a` then `wait b` with constant times, on adjacent lines that no jump
/// enters between, become one `wait` of their total. A time of 0 or less still
/// yields one tick, so it counts as 0. The game rounds each wait up to whole
/// ticks, so the merged wait can be shorter by less than a tick for each wait
/// merged.
pub fn merge_waits(view: &mut View) -> bool {
    let time = |line: &Line| -> Option<f64> {
        let constant = line.kind == Kind::Wait && is_number(&line.uses[0]);
        constant.then(|| line.uses[0].parse().expect("a number"))
    };
    let mut changed = false;
    let mut n = 0;
    while n + 1 < view.len() {
        let times = time(view.line(n)).zip(time(view.line(n + 1)));
        n += 1;
        if let Some((a, b)) = times
            && !view.is_leader(n)
            && let Some(total) = number(a.max(0.0) + b.max(0.0))
        {
            view.edit(n - 1, Line::plain(vec!["wait".into(), Name::new(total)]));
            view.remove(n);
            n += 1;
            changed = true;
        }
    }
    changed
}
