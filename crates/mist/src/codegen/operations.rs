//! The MLOG lines of each operation of the game (MINDUSTRY.md §5).

use std::sync::LazyLock;

use rustc_hash::FxHashMap;

use crate::intern::Name;
use crate::semantics::catalog::{self, Operation, PICKS};

/// Each operation's lines. `$n` is its operand `n`, the receiver first, and
/// `%n` its destination `n`: the result, or a structure's fields, and then
/// the temporaries. `#n` is the keyword of a variant given as operand `n`, `@#n`
/// the built-in variable of that name, and `sort` and `order` are what the last operand, a `Pick`, stands for.
/// A line after `unless@0` is left out when operand 0 is a built-in constant.
const LINES: &[(&str, &str)] = &[
    ("Building.sensor", "sensor %0 $0 $1"),
    ("Building.print_flush", "printflush $0"),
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
    ("Canvas.clear", "draw clear $0 $1 $2"),
    ("Canvas.color", "draw color $0 $1 $2 $3"),
    ("Canvas.color_packed", "draw col $0"),
    ("Canvas.stroke", "draw stroke $0"),
    ("Canvas.line", "draw line $0 $1 $2 $3"),
    ("Canvas.rect", "draw rect $0 $1 $2 $3"),
    ("Canvas.rect_outline", "draw lineRect $0 $1 $2 $3"),
    ("Canvas.poly", "draw poly $0 $1 $2 $3 $4"),
    ("Canvas.poly_outline", "draw linePoly $0 $1 $2 $3 $4"),
    ("Canvas.triangle", "draw triangle $0 $1 $2 $3 $4 $5"),
    ("Canvas.image", "draw image $0 $1 $2 $3 $4"),
    ("Canvas.print", "draw print $0 $1 @#2"),
    ("Canvas.translate", "draw translate $0 $1"),
    ("Canvas.scale", "draw scale $0 $1"),
    ("Canvas.rotate", "draw rotate 0 0 $0"),
    ("Canvas.reset", "draw reset"),
    ("Canvas.flush", "drawflush $0"),
    // For world processors (MINDUSTRY.md W10).
    ("get_block", "getblock block %0 $0 $1"),
    ("get_floor", "getblock floor %0 $0 $1"),
    ("get_ore", "getblock ore %0 $0 $1"),
    ("get_building", "getblock building %0 $0 $1"),
    ("set_block", "setblock block $2 $0 $1 $3 $4"),
    ("set_floor", "setblock floor $2 $0 $1"),
    ("set_ore", "setblock ore $2 $0 $1"),
    ("spawn_unit", "set %0 null; spawn $0 $1 $2 $3 $4 %0 $5"),
    (
        "spawn_bullet",
        "bullet null $0 $1 $2 $3 $4 $5 $6 $7 $8 $9 $10 $11",
    ),
    ("apply_status", "status false $1 $0 $2"),
    ("clear_status", "status true $1 $0"),
    ("weather_active", "weathersense %0 $0"),
    ("set_weather", "weatherset $0 $1"),
    ("spawn_wave", "spawnwave $0 $1 false"),
    ("next_wave", "spawnwave 0 0 true"),
    ("set_rule", "setrule #0 $1"),
    ("switch_rule", "setrule #0 $1"),
    ("set_team_rule", "setrule #0 $2 $1"),
    ("set_map_area", "setrule mapArea 0 $0 $1 $2 $3"),
    ("ban", "setrule ban $0"),
    ("unban", "setrule unban $0"),
    ("show_message", "message #0 $1 @wait"),
    // Where it can't show the text, the text stays printed.
    ("try_show_message", "message #0 $1 %0; printflush null"),
    ("print_locale", "localeprint $0"),
    ("pan_camera", "cutscene pan $0 $1 $2"),
    ("zoom_camera", "cutscene zoom $0"),
    ("shake_camera", "cutscene shake $0 $1"),
    ("end_cutscene", "cutscene stop"),
    ("cutscene_active", "set %0 0; cutscene active %0"),
    ("show_hud", "cutscene setHud $0"),
    ("hud_shown", "set %0 0; cutscene getHud %0"),
    ("show_effect", "effect #0 $1 $2 $3 $4"),
    ("show_block_fall", "effect blockFall $0 $1 0 0 $2"),
    ("explode", "explosion $0 $1 $2 $3 $4 $5 $6 $7 $8"),
    ("set_rate", "setrate $0"),
    ("fetch_unit", "unless@0 set %0 null; fetch unit %0 $0 $1"),
    (
        "fetch_unit_of",
        "unless@0 set %0 null; fetch unit %0 $0 $2 $1",
    ),
    (
        "fetch_player",
        "unless@0 set %0 null; fetch player %0 $0 $1",
    ),
    ("fetch_core", "unless@0 set %0 null; fetch core %0 $0 $1"),
    (
        "fetch_building",
        "unless@0 set %0 null; fetch build %0 $0 $1",
    ),
    (
        "fetch_building_of",
        "unless@0 set %0 null; fetch build %0 $0 $2 $1",
    ),
    ("count_units", "unless@0 set %0 0; fetch unitCount %0 $0"),
    (
        "count_units_of",
        "unless@0 set %0 0; fetch unitCount %0 $0 0 $1",
    ),
    (
        "count_players",
        "unless@0 set %0 0; fetch playerCount %0 $0",
    ),
    ("count_cores", "unless@0 set %0 0; fetch coreCount %0 $0"),
    (
        "count_buildings",
        "unless@0 set %0 0; fetch buildCount %0 $0",
    ),
    (
        "count_buildings_of",
        "unless@0 set %0 0; fetch buildCount %0 $0 0 $1",
    ),
    (
        "find_units",
        "query circle unit $0 $1 $2 $3; sensor %0 @queries @size",
    ),
    (
        "find_units_in",
        "query rect unit $0 $1 $2 $3 $4; sensor %0 @queries @size",
    ),
    ("found_unit", "read %0 @queries $0"),
    (
        "find_buildings",
        "query circle building $0 $1 $2 $3; sensor %0 @queries @size",
    ),
    (
        "find_buildings_in",
        "query rect building $0 $1 $2 $3 $4; sensor %0 @queries @size",
    ),
    ("found_building", "read %0 @queries $0"),
    ("get_flag", "getflag %0 $0"),
    ("set_flag", "setflag $0 $1"),
    ("Building.set_prop", "setprop $1 $0 $2"),
    ("Unit.set_prop", "setprop $1 $0 $2"),
    ("play_sound", "playsound false $0 $1 $2 $3"),
    ("play_sound_at", "playsound true $0 $3 $4 0 $1 $2"),
    ("play_music", "playmusic $0 true"),
    ("stop_music", "playmusic null true"),
    ("sync", "sync #0"),
    ("send_to_clients", "clientdata $0 $1 $2"),
    ("Marker.new", "makemarker #0 $1 $2 $3 true"),
    // Lowering gives the number itself.
    ("Marker.get", "set %0 $0"),
    ("Marker.remove", "setmarker remove $0"),
    ("Marker.set_position", "setmarker pos $0 $1 $2"),
    ("Marker.set_end", "setmarker endPos $0 $1 $2"),
    ("Marker.set_text", "setmarker flushText $0 false"),
    ("Marker.set_locale", "setmarker flushText $0 true"),
    ("Marker.set_color", "setmarker color $0 $1"),
    ("Marker.set_radius", "setmarker radius $0 $1"),
    ("Marker.set_stroke", "setmarker stroke $0 $1"),
    ("Marker.set_outline", "setmarker outline $0 $1"),
    ("Marker.set_rotation", "setmarker rotation $0 $1"),
    ("Marker.set_shape", "setmarker shape $0 $1 $2 $3"),
    ("Marker.set_arc", "setmarker arc $0 $1 $2"),
    ("Marker.set_font_size", "setmarker fontSize $0 $1"),
    ("Marker.set_text_height", "setmarker textHeight $0 $1"),
    ("Marker.set_text_align", "setmarker textAlign $0 @#1"),
    ("Marker.set_line_align", "setmarker lineAlign $0 @#1"),
    ("Marker.set_label", "setmarker labelFlags $0 $1 $2"),
    ("Marker.set_texture", "setmarker texture $0 false $1"),
    ("Marker.set_size", "setmarker textureSize $0 $1 $2"),
    ("Marker.set_layer", "setmarker drawLayer $0 $1"),
    ("Marker.show", "setmarker world $0 $1"),
    ("Marker.show_on_minimap", "setmarker minimap $0 $1"),
    ("Marker.set_light", "setmarker light $0 $1"),
    ("Marker.set_autoscale", "setmarker autoscale $0 $1"),
    ("Marker.set_quad_position", "setmarker posi $0 $1 $2 $3"),
    ("Marker.set_quad_texture", "setmarker uvi $0 $1 $2 $3"),
    ("Marker.set_quad_color", "setmarker colori $0 $1 $2"),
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

struct TemplateLine {
    parts: Vec<Part>,
    /// Whether a constant first operand makes it unnecessary: only a team that is
    /// `null` leaves a result as it was (MINDUSTRY.md W10).
    unless_constant: bool,
}

type Template = Vec<TemplateLine>;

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
    let line = |text: &str| {
        let rest = text.strip_prefix("unless@0 ");
        TemplateLine {
            parts: rest.unwrap_or(text).split_whitespace().map(part).collect(),
            unless_constant: rest.is_some(),
        }
    };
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
        .filter(|line| !(line.unless_constant && operands[0].starts_with('@')))
        .map(|line| line.parts.iter().map(token).collect())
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
        // A loop does what those that it goes over stand for (MINDUSTRY.md W14).
        let own = OPERATIONS.iter().filter(|op| !op.is_walked_only());
        assert_eq!(own.clone().count(), LINES.len());
        for op in own {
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
