//! The MLOG lines of each operation of the game (MINDUSTRY.md §5).

use std::sync::LazyLock;

use rustc_hash::FxHashMap;

use crate::intern::Name;
use crate::semantics::catalog::{self, Operation, PICKS};

/// Each operation's lines. `$n` is its operand `n`, the receiver first, and
/// `%n` its destination `n`: the result, or a structure's fields, and then
/// the temporaries. `#n` is the keyword of a variant given as operand `n`, `@#n`
/// the built-in variable of that name, and `sort` and `order` are what the last operand, a `Pick`, stands for.
const LINES: &[(&str, &str)] = &[
    ("Building.sensor", "sensor %0 $0 $1"),
    ("Building.print_flush", "printflush $0"),
    ("Building.draw_flush", "drawflush $0"),
    ("Building.set_enabled", "control enabled $0 $1"),
    ("Building.aim", "control shoot $0 $1 $2 $3"),
    ("Building.aim_unit", "control shootp $0 $1 $2"),
    ("Building.configure", "control config $0 $1"),
    ("Building.set_color", "control color $0 $1"),
    ("Building.config_item", "sensor %0 $0 @config"),
    ("Building.config_liquid", "sensor %0 $0 @config"),
    ("Building.config_unit", "sensor %0 $0 @config"),
    ("Building.config_block", "sensor %0 $0 @config"),
    ("Building.ammo_item", "sensor %0 $0 @currentAmmoType"),
    ("Building.ammo_liquid", "sensor %0 $0 @currentAmmoType"),
    ("Building.payload_unit", "sensor %0 $0 @payloadType"),
    ("Building.payload_block", "sensor %0 $0 @payloadType"),
    ("Building.read", "read %0 $0 $1"),
    ("Building.write", "write $2 $0 $1"),
    ("Building.read_var", "read %0 $0 $1"),
    ("Building.write_var", "write $2 $0 $1"),
    ("Building.radar", "radar #1 #2 #3 sort $0 order %0"),
    ("Unit.sensor", "sensor %0 $0 $1"),
    ("Unit.move", "ucontrol move $1 $2"),
    ("Unit.approach", "ucontrol approach $1 $2 $3"),
    ("Unit.pathfind", "ucontrol pathfind $1 $2"),
    ("Unit.auto_pathfind", "ucontrol autoPathfind"),
    ("Unit.stop", "ucontrol stop"),
    ("Unit.idle", "ucontrol idle"),
    ("Unit.boost", "ucontrol boost $1"),
    ("Unit.aim", "ucontrol target $1 $2 $3"),
    ("Unit.aim_unit", "ucontrol targetp $1 $2"),
    ("Unit.drop_item", "ucontrol itemDrop $1 $2"),
    ("Unit.take_item", "ucontrol itemTake $1 $2 $3"),
    ("Unit.clear_item", "ucontrol itemDrop @air 0"),
    ("Unit.locate_ore", "ulocate ore core true $1 %1 %2 %0 %3"),
    (
        "Unit.locate_damaged",
        "ulocate damaged core true @copper %1 %2 %0 %3",
    ),
    (
        "Unit.locate_spawn",
        "ulocate spawn core true @copper %1 %2 %0 %3",
    ),
    (
        "Unit.get_block",
        "set %0 null; ucontrol getBlock $1 $2 %0 %1 %2",
    ),
    (
        "Unit.get_building",
        "set %0 null; ucontrol getBlock $1 $2 %1 %0 %2",
    ),
    (
        "Unit.get_floor",
        "set %0 null; ucontrol getBlock $1 $2 %1 %2 %0",
    ),
    ("Unit.build", "ucontrol build $1 $2 $3 $4 0"),
    ("Unit.build_with", "ucontrol build $1 $2 $3 $4 $5"),
    ("Unit.deconstruct", "ucontrol deconstruct $1 $2"),
    ("Unit.payload_unit", "sensor %0 $0 @payloadType"),
    ("Unit.payload_block", "sensor %0 $0 @payloadType"),
    ("Unit.enter_payload", "ucontrol payEnter"),
    ("Unit.drop_payload", "ucontrol payDrop"),
    ("Unit.take_unit", "ucontrol payTake 1"),
    ("Unit.take_building", "ucontrol payTake 0"),
    ("Unit.mine", "ucontrol mine $1 $2"),
    ("Unit.set_flag", "ucontrol flag $1"),
    ("Unit.unbind", "ucontrol unbind"),
    ("Unit.within", "set %0 0; ucontrol within $1 $2 $3 %0"),
    ("Unit.radar", "uradar #1 #2 #3 sort 0 order %0"),
    (
        "Unit.locate_building",
        "ulocate building #1 $2 @copper %1 %2 %0 %3",
    ),
    ("Content.sensor", "sensor %0 $0 $1"),
    ("ubind", "ubind $0; set %0 @unit"),
    ("get_link", "getlink %0 $0"),
    ("wait", "wait $0"),
    ("stop", "stop"),
    ("print_char", "printchar $0"),
    ("lookup_item", "lookup item %0 $0"),
    ("lookup_liquid", "lookup liquid %0 $0"),
    ("lookup_unit", "lookup unit %0 $0"),
    ("lookup_block", "lookup block %0 $0"),
    ("lookup_team", "lookup team %0 $0"),
    ("pack_color", "packcolor %0 $0 $1 $2 $3"),
    ("unpack_color", "unpackcolor %0 %1 %2 %3 $0"),
    ("draw_clear", "draw clear $0 $1 $2"),
    ("draw_color", "draw color $0 $1 $2 $3"),
    ("draw_color_packed", "draw col $0"),
    ("draw_stroke", "draw stroke $0"),
    ("draw_line", "draw line $0 $1 $2 $3"),
    ("draw_rect", "draw rect $0 $1 $2 $3"),
    ("draw_rect_outline", "draw lineRect $0 $1 $2 $3"),
    ("draw_poly", "draw poly $0 $1 $2 $3 $4"),
    ("draw_poly_outline", "draw linePoly $0 $1 $2 $3 $4"),
    ("draw_triangle", "draw triangle $0 $1 $2 $3 $4 $5"),
    ("draw_image", "draw image $0 $1 $2 $3 $4"),
    ("draw_print", "draw print $0 $1 @#2"),
    ("draw_translate", "draw translate $0 $1"),
    ("draw_scale", "draw scale $0 $1"),
    ("draw_rotate", "draw rotate 0 0 $0"),
    ("draw_reset", "draw reset"),
];

#[derive(Clone, Copy)]
enum Part {
    Text(Name),
    Operand(usize),
    Dest(usize),
    Keyword(usize),
    /// The built-in variable of that name.
    Constant(usize),
    Sort,
    Order,
}

type Template = Vec<Vec<Part>>;

static TEMPLATES: LazyLock<FxHashMap<&str, Template>> = LazyLock::new(|| {
    let part = |word: &str| {
        let at = || word[1..].parse().expect("a number");
        match word.as_bytes()[0] {
            b'$' => Part::Operand(at()),
            b'%' => Part::Dest(at()),
            b'#' => Part::Keyword(at()),
            _ if word.starts_with("@#") => Part::Constant(word[2..].parse().expect("a number")),
            _ if word == "sort" => Part::Sort,
            _ if word == "order" => Part::Order,
            _ => Part::Text(word.into()),
        }
    };
    let line = |text: &str| text.split_whitespace().map(part).collect();
    LINES
        .iter()
        .map(|(name, lines)| (*name, lines.split(';').map(line).collect()))
        .collect()
});

/// The lines of `op`, each as its tokens, from the tokens of its
/// destinations and of its operands. An enum's operand is its variant's name.
pub fn lines(op: &Operation, dests: &[Name], operands: &[Name]) -> Vec<Vec<Name>> {
    let pick = || {
        let picked = operands.last().expect("a pick");
        let (_, sort, order) = PICKS.iter().find(|p| *picked == p.0).expect("a known pick");
        (Name::new(*sort), Name::new(order.to_string()))
    };
    let token = |part: &Part| match *part {
        Part::Text(text) => text,
        Part::Operand(n) => operands[n],
        Part::Dest(n) => dests[n],
        Part::Keyword(n) => Name::new(&*catalog::keyword(&operands[n])),
        Part::Constant(n) => Name::new(format!("@{}", catalog::keyword(&operands[n]))),
        Part::Sort => pick().0,
        Part::Order => pick().1,
    };
    TEMPLATES[op.name]
        .iter()
        .map(|line| line.iter().map(token).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semantics::catalog::{OPERATIONS, operation};

    fn text(name: &str, dests: &[&str], operands: &[&str]) -> String {
        let names = |xs: &[&str]| xs.iter().map(|x| Name::from(*x)).collect::<Vec<_>>();
        lines(operation(name).unwrap(), &names(dests), &names(operands))
            .iter()
            .map(|line| {
                line.iter()
                    .map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn every_operation_has_lines() {
        assert_eq!(OPERATIONS.len(), LINES.len());
        for op in OPERATIONS.iter() {
            assert!(TEMPLATES.contains_key(op.name), "{}", op.name);
        }
    }

    #[test]
    fn operands_take_their_places() {
        assert_eq!(
            text(
                "Building.radar",
                &["u"],
                &["b", "Enemy", "Any", "Boss", "LowestMaxHealth"]
            ),
            "radar enemy any boss maxHealth b 0 u"
        );
        assert_eq!(
            text(
                "Unit.radar",
                &["u"],
                &["me", "Enemy", "Any", "Any", "Nearest"]
            ),
            "uradar enemy any any distance 0 1 u"
        );
        assert_eq!(
            text(
                "Unit.locate_building",
                &["f", "x", "y", "b"],
                &["me", "Core", "true"]
            ),
            "ulocate building core true @copper x y f b"
        );
        assert_eq!(
            text("Unit.get_building", &["b", "t1", "t2"], &["me", "x", "y"]),
            "set b null\nucontrol getBlock x y t1 b t2"
        );
    }
}
