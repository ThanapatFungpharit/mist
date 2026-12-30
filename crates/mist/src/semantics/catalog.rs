//! The Mindustry operations Mist offers (MINDUSTRY.md): one table, read by the
//! checker, lowering, the interpreter and code generation, which writes each
//! as MLOG (`codegen`).

use std::sync::LazyLock;

use indexmap::IndexMap;

use super::types::{BUILTIN_TYPES, Type};
use crate::mlog::OpKind;
use crate::syntax::tokens::Str;

fn enumeration(name: &str) -> Type {
    Type::Enum(name.into())
}

/// Predeclared structs: `Spot` is what `locate_building` and the like find
/// (MINDUSTRY.md §2.2), and `Rgba` what a colour is made of (§2.3).
pub const BUILTIN_STRUCTS: [(&str, &[(&str, Type)]); 2] = [
    (
        "Spot",
        &[
            ("found", Type::Bool),
            ("x", Type::Number),
            ("y", Type::Number),
            ("building", Type::Building),
        ],
    ),
    (
        "Rgba",
        &[
            ("r", Type::Number),
            ("g", Type::Number),
            ("b", Type::Number),
            ("a", Type::Number),
        ],
    ),
];

/// Which unit a radar picks, as MLOG's sort and order. The game sorts by the
/// *negated* distance, so order 1 is the nearest unit but the highest health
/// (MINDUSTRY.md W4).
pub const PICKS: [(&str, &str, u8); 10] = [
    ("Nearest", "distance", 1),
    ("Farthest", "distance", 0),
    ("HighestHealth", "health", 1),
    ("LowestHealth", "health", 0),
    ("HighestShield", "shield", 1),
    ("LowestShield", "shield", 0),
    ("HighestArmor", "armor", 1),
    ("LowestArmor", "armor", 0),
    ("HighestMaxHealth", "maxHealth", 1),
    ("LowestMaxHealth", "maxHealth", 0),
];

/// Predeclared enums (MINDUSTRY.md W4).
pub static BUILTIN_ENUMS: LazyLock<Vec<(&'static str, Vec<&'static str>)>> = LazyLock::new(|| {
    vec![
        (
            "UnitFilter",
            vec![
                "Any", "Enemy", "Ally", "Player", "Attacker", "Flying", "Boss", "Ground",
            ],
        ),
        ("Pick", PICKS.iter().map(|p| p.0).collect()),
        (
            "BlockGroup",
            vec![
                "Core",
                "Storage",
                "Generator",
                "Turret",
                "Factory",
                "Repair",
                "Battery",
                "Reactor",
                "Drill",
                "Shield",
            ],
        ),
        (
            "TextAlign",
            vec![
                "Center",
                "Top",
                "Bottom",
                "Left",
                "Right",
                "TopLeft",
                "TopRight",
                "BottomLeft",
                "BottomRight",
            ],
        ),
        // For world processors (MINDUSTRY.md W10).
        (
            "MessageKind",
            vec!["Announce", "Notify", "Toast", "Mission"],
        ),
        (
            "WorldRule",
            vec![
                "CurrentWaveTime",
                "Wave",
                "WaveSpacing",
                "EnemyCoreBuildRadius",
                "DropZoneRadius",
                "UnitCap",
                "AmbientLight",
                "SolarMultiplier",
                "DragMultiplier",
                "MusicVolume",
            ],
        ),
        (
            "WorldSwitch",
            vec![
                "WaveTimer",
                "Waves",
                "WaveSending",
                "AttackMode",
                "Lighting",
                "CanGameOver",
                "UnitLight",
                "PauseDisabled",
            ],
        ),
        (
            "TeamRule",
            vec![
                "BuildSpeed",
                "UnitHealth",
                "UnitBuildSpeed",
                "UnitMineSpeed",
                "UnitCost",
                "UnitDamage",
                "BlockHealth",
                "BlockDamage",
                "RtsMinWeight",
                "RtsMinSquad",
            ],
        ),
        (
            "EffectKind",
            vec![
                "Warn",
                "Cross",
                "PlaceBlock",
                "PlaceBlockSpark",
                "BreakBlock",
                "Spawn",
                "Trail",
                "BreakProp",
                "SmokeCloud",
                "Vapor",
                "Hit",
                "HitSquare",
                "ShootSmall",
                "ShootBig",
                "SmokeSmall",
                "SmokeBig",
                "SmokeColor",
                "SmokeSquare",
                "SmokeSquareBig",
                "Spark",
                "SparkBig",
                "SparkShoot",
                "SparkShootBig",
                "Drill",
                "DrillBig",
                "LightBlock",
                "Explosion",
                "SmokePuff",
                "SparkExplosion",
                "CrossExplosion",
                "Wave",
                "Bubble",
            ],
        ),
        (
            "MarkerKind",
            vec![
                "ShapeText",
                "Point",
                "Shape",
                "Text",
                "Line",
                "Texture",
                "Quad",
                "Light",
            ],
        ),
    ]
});

pub fn is_builtin_enum(name: &str) -> bool {
    BUILTIN_ENUMS.iter().any(|(n, _)| *n == name)
}

pub fn is_builtin_struct(name: &str) -> bool {
    BUILTIN_STRUCTS.iter().any(|(n, _)| *n == name)
}

/// The operation that reads a property of content.
pub const CONTENT_SENSOR: &str = "Content.sensor";

/// What `sensor` gives for each property (MINDUSTRY.md W3).
pub const PROPERTIES: [(&str, Type); 71] = {
    use Type::{Bool as B, Number as N};
    [
        ("totalItems", N),
        ("totalLiquids", N),
        ("totalPower", N),
        ("itemCapacity", N),
        ("liquidCapacity", N),
        ("powerCapacity", N),
        ("powerNetStored", N),
        ("powerNetCapacity", N),
        ("powerNetIn", N),
        ("powerNetOut", N),
        ("ammo", N),
        ("ammoCapacity", N),
        ("health", N),
        ("maxHealth", N),
        ("heat", N),
        ("efficiency", N),
        ("progress", N),
        ("timescale", N),
        ("rotation", N),
        ("x", N),
        ("y", N),
        ("shootX", N),
        ("shootY", N),
        ("size", N),
        ("range", N),
        ("mineX", N),
        ("mineY", N),
        ("flag", N),
        ("speed", N),
        ("payloadCount", N),
        ("totalPayload", N),
        ("payloadCapacity", N),
        ("shield", N),
        ("armor", N),
        ("velocityX", N),
        ("velocityY", N),
        ("buildX", N),
        ("buildY", N),
        ("memoryCapacity", N),
        ("displayWidth", N),
        ("displayHeight", N),
        ("bufferSize", N),
        ("operations", N),
        ("maxUnits", N),
        ("color", N),
        ("id", N),
        ("selectedRotation", N),
        ("pingX", N),
        ("pingY", N),
        ("bulletTime", N),
        ("bulletLifetime", N),
        ("cameraX", N),
        ("cameraY", N),
        ("cameraWidth", N),
        ("cameraHeight", N),
        ("dead", B),
        ("shooting", B),
        ("boosting", B),
        ("mining", B),
        ("enabled", B),
        ("controlled", B),
        ("flying", B),
        ("solid", B),
        ("firstItem", Type::Item),
        ("team", Type::Team),
        ("name", Type::Str),
        ("pingText", Type::Str),
        ("controller", Type::Building),
        ("building", Type::Building),
        ("breaking", Type::Building),
        ("selectedBlock", Type::Block),
    ]
};

/// The properties that a type of content has (MINDUSTRY.md W9).
pub fn content_properties(t: &Type) -> &'static [&'static str] {
    match t {
        Type::Item | Type::Liquid | Type::Team => &["id", "name", "color"],
        Type::UnitType => &[
            "id",
            "name",
            "size",
            "health",
            "maxHealth",
            "armor",
            "itemCapacity",
            "payloadCapacity",
            "range",
            "speed",
            "flying",
        ],
        Type::Block => &[
            "id",
            "name",
            "color",
            "size",
            "health",
            "maxHealth",
            "armor",
            "itemCapacity",
            "liquidCapacity",
            "powerCapacity",
            "solid",
        ],
        _ => &[],
    }
}

pub fn property(name: &str) -> Option<&'static Type> {
    static BY_NAME: LazyLock<IndexMap<&str, Type>> =
        LazyLock::new(|| PROPERTIES.into_iter().collect());
    BY_NAME.get(name)
}

/// The teams with a constant, by id (`Team.baseTeams`).
pub const TEAMS: [&str; 6] = ["derelict", "sharded", "crux", "malis", "green", "blue"];

/// The built-in constants, such as `@copper` and `@time`, and their types, in
/// the order of `constants.txt`.
pub static CONSTANTS: LazyLock<IndexMap<&'static str, Type>> = LazyLock::new(|| {
    let mut table = IndexMap::new();
    let mut current = Type::Error;
    for word in include_str!("constants.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .flat_map(str::split_whitespace)
    {
        if let Some(name) = word.strip_suffix(':') {
            current = Type::builtin(name).expect("constants.txt names built-in types");
        } else {
            table.insert(word, current.clone());
        }
    }
    table
});

/// Whether `lookup` gives the content `name`: not air, floors and the like,
/// which `constants.txt` lists from `air` on (MINDUSTRY.md §5.3).
pub fn is_indexed_content(name: &str) -> bool {
    let air = CONSTANTS.get_index_of("air");
    matches!(CONSTANTS.get_full(name), Some((at, _, t)) if t.is_content() && Some(at) < air)
}

/// Math functions and how many numbers each takes: MLOG's `op` of the same
/// name in most cases; angles in degrees (SEMANTICS.md S18).
pub const MATH_FUNCTIONS: [(&str, &[&str]); 23] = [
    ("min", &["a", "b"]),
    ("max", &["a", "b"]),
    ("angle", &["x", "y"]),
    ("hypot", &["x", "y"]),
    ("div_floor", &["a", "b"]),
    ("mod_floor", &["a", "b"]),
    ("angle_diff", &["a", "b"]),
    ("log_base", &["x", "base"]),
    ("noise", &["x", "y"]),
    ("abs", &["x"]),
    ("floor", &["x"]),
    ("ceil", &["x"]),
    ("round", &["x"]),
    ("sign", &["x"]),
    ("sqrt", &["x"]),
    ("sin", &["degrees"]),
    ("cos", &["degrees"]),
    ("tan", &["degrees"]),
    ("asin", &["x"]),
    ("acos", &["x"]),
    ("atan", &["x"]),
    ("log", &["x"]),
    ("log10", &["x"]),
];

/// The operation a math function computes.
pub fn math_operation(name: &str) -> Option<OpKind> {
    let (name, _) = MATH_FUNCTIONS.iter().find(|(f, _)| *f == name)?;
    Some(match *name {
        "hypot" => OpKind::Len,
        "div_floor" => OpKind::IDiv,
        "mod_floor" => OpKind::EMod,
        "angle_diff" => OpKind::AngleDiff,
        "log_base" => OpKind::LogN,
        _ => OpKind::parse(name).expect("an operation of MLOG"),
    })
}

/// The IR operation that gives the team with an id (MINDUSTRY.md W3).
pub const TEAM_OF: &str = "team";
/// The IR operations on an exposed variable, named by a string constant:
/// `v = mindustry expose.read("job")` and `mindustry expose.write("job", v)`
/// (MINDUSTRY.md W6). Code generation writes them as `set`s of the variable
/// itself.
pub const EXPOSED_READ: &str = "expose.read";
pub const EXPOSED_WRITE: &str = "expose.write";

/// Makes a color of its channels: a number, known where they are.
pub const PACK_COLOR: &str = "pack_color";

/// What an operation has to do with the world (MINDUSTRY.md §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touches {
    /// Its result depends on its operands only.
    Nothing,
    Reads,
    Writes,
}

/// An operation of the game.
#[derive(Debug)]
pub struct Operation {
    /// The IR name: `Building.sensor`, `Unit.move`, `ubind`.
    pub name: &'static str,
    pub receiver: Option<Type>,
    /// Each parameter's name, and the types that it takes: none for a text, which is what
    /// `print` takes (MINDUSTRY.md W13).
    pub params: Vec<(&'static str, Vec<Type>)>,
    /// How many of the last can be left out: they are `null` then.
    pub optional: usize,
    pub returns: Type,
    pub touches: Touches,
    /// Destinations beyond the result, which nothing reads.
    pub temps: usize,
    /// Whether the result is set before the operands are read, since with no
    /// unit MLOG leaves it as it was: it can't share a name with an operand
    /// (MINDUSTRY.md §5.4).
    pub starts: bool,
    /// Whether only a world processor can do it (MINDUSTRY.md W10).
    pub world: bool,
}

impl Operation {
    /// Its name in the source, without the module's before it.
    pub fn method(&self) -> &'static str {
        self.name.rsplit('.').next().expect("a name")
    }

    /// The type that a function is of, such as `Marker` (MINDUSTRY.md W11).
    pub fn owner(&self) -> Option<&'static str> {
        let is_function = self.receiver.is_none();
        let (owner, _) = self.name.split_once('.').filter(|_| is_function)?;
        Some(owner)
    }

    /// What a `for` loop over it does (MINDUSTRY.md W14): the operation that counts what
    /// there is, `None` for `@links`, and the one that gives each by its index.
    pub fn walk(&self) -> Option<(Option<&'static Operation>, &'static Operation)> {
        let (count, item) = match self.name {
            "links" => (None, "get_link"),
            "units_of" => (Some("count_units_of"), "fetch_unit_of"),
            "players_of" => (Some("count_players"), "fetch_player"),
            "cores_of" => (Some("count_cores"), "fetch_core"),
            "buildings_of" => (Some("count_buildings_of"), "fetch_building_of"),
            _ if !self.searches() => return None,
            name if name.starts_with("find_units") => (Some(name), "found_unit"),
            name => (Some(name), "found_building"),
        };
        let known = |name| operation(name).expect("an operation of the table");
        Some((count.map(known), known(item)))
    }

    /// Whether it is only for a `for` loop, not a value too.
    pub fn is_walked_only(&self) -> bool {
        !self.searches() && self.walk().is_some()
    }

    /// Whether it fills the processor's one list of what a search found.
    pub fn searches(&self) -> bool {
        self.name.starts_with("find_")
    }

    /// Whether a program can't call it: a block or a loop does.
    fn is_hidden(&self) -> bool {
        matches!(self.name, "ubind" | "found_unit" | "found_building")
    }

    /// Which argument is a text, if one is (MINDUSTRY.md W13).
    pub fn text(&self) -> Option<usize> {
        self.params.iter().position(|(_, types)| types.is_empty())
    }

    /// Whether it takes what was printed.
    pub fn takes_printed(&self) -> bool {
        self.text().is_some() || matches!(self.name, "Building.print_flush" | "Marker.set_locale")
    }

    /// Whether it prints, so that a text may have it as a part (MINDUSTRY.md W13).
    pub fn prints(&self) -> bool {
        matches!(self.name, "print_char" | "print_locale")
    }

    /// Whether its instruction has the receiver first. Drawing goes to the processor's
    /// one buffer: only sending that names the display (MINDUSTRY.md W12).
    pub fn has_receiver(&self) -> bool {
        match self.receiver {
            Some(Type::Canvas) => self.name == CANVAS_FLUSH,
            Some(_) => true,
            None => false,
        }
    }

    /// Its name as a program calls it: `Marker::new`, and `move` of a unit.
    pub fn path(&self) -> String {
        match self.owner() {
            Some(owner) => format!("{owner}::{}", self.method()),
            None => self.method().to_owned(),
        }
    }

    /// Its name in a message, on what a receiver of its type is mostly called: `d.print`.
    pub fn shown(&self) -> String {
        match self.receiver {
            Some(Type::Canvas) => format!("d.{}", self.method()),
            Some(Type::Marker) => format!("m.{}", self.method()),
            _ => self.path(),
        }
    }

    /// Whether it is a unit method that binds its receiver first
    /// (MINDUSTRY.md W5).
    pub fn binds(&self) -> bool {
        self.receiver == Some(Type::UnitRef) && self.touches == Touches::Writes && !self.world
    }

    /// Whether the game reads each number it is given with `LVar.num`, where
    /// `null` is 0 (OPTIMIZE.md O4).
    pub fn reads_numbers(&self) -> bool {
        matches!(
            self.name,
            "Unit.move"
                | "Unit.approach"
                | "Unit.pathfind"
                | "Unit.within"
                | "Unit.aim"
                | "Unit.mine"
                | "Building.aim"
                | "spawn_unit"
        )
    }

    /// Whether a building may be elsewhere after it: time passes, or a unit picks
    /// up or puts down a load (OPTIMIZE.md O25).
    pub fn moves_buildings(&self) -> bool {
        matches!(
            self.name,
            "wait" | "show_message" | "Unit.take_building" | "Unit.take_unit" | "Unit.drop_payload"
        )
    }

    fn returning(self, returns: Type) -> Operation {
        Operation { returns, ..self }
    }
}

/// What a building keeps for as long as it stays in its place (OPTIMIZE.md O25).
/// Not `@itemCapacity`: a core's grows with the containers next to it.
pub const FIXED: [&str; 7] = [
    "x",
    "y",
    "type",
    "size",
    "maxHealth",
    "liquidCapacity",
    "powerCapacity",
];

/// Content that a building holds, makes or is.
pub const CONTENT_TYPES: [Type; 4] = [Type::Item, Type::Liquid, Type::UnitType, Type::Block];

/// The types a parameter takes, by the letter the table below gives it.
fn param_types(letter: &str) -> Vec<Type> {
    let content = || CONTENT_TYPES.into_iter();
    vec![match letter {
        "n" => Type::Number,
        "b" => Type::Bool,
        "s" => Type::Str,
        "u" => Type::UnitRef,
        "B" => Type::Building,
        "k" => Type::Block,
        "T" => Type::Team,
        "S" => Type::StatusEffect,
        "w" => Type::Weather,
        "o" => Type::Sound,
        "i" => Type::Item,
        "t" => Type::UnitType,
        "F" => enumeration("UnitFilter"),
        "P" => enumeration("Pick"),
        "G" => enumeration("BlockGroup"),
        "A" => enumeration("TextAlign"),
        "M" => enumeration("MessageKind"),
        "R" => enumeration("WorldRule"),
        "W" => enumeration("WorldSwitch"),
        "Q" => enumeration("TeamRule"),
        "E" => enumeration("EffectKind"),
        "K" => enumeration("MarkerKind"),
        "tk" => return vec![Type::UnitType, Type::Block],
        "kt" => return vec![Type::Block, Type::UnitType],
        "nil" => return vec![Type::Number, Type::Item, Type::Liquid],
        "uB" => return vec![Type::UnitRef, Type::Building],
        "X" => return Vec::new(),
        "cs" => return content().chain([Type::Str]).collect(),
        "a" => return BUILTIN_TYPES.to_vec(),
        "c" => return content().collect(),
        "cB" => return content().chain([Type::Building]).collect(),
        "nc" => return [Type::Number].into_iter().chain(content()).collect(),
        _ => unreachable!("a letter of the table"),
    }]
}

/// Every operation, in the order completion lists them.
pub static OPERATIONS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
    let op = |name: &'static str, params: &'static str, returns: Type, touches| Operation {
        name,
        receiver: match name.split_once('.') {
            Some(("Building", _)) => Some(Type::Building),
            Some(("Content", _)) => Some(Type::Item),
            Some(("Unit", _)) => Some(Type::UnitRef),
            Some(("Canvas", _)) => Some(Type::Canvas),
            Some(("Marker", own)) if !matches!(own, "new" | "get") => Some(Type::Marker),
            _ => None,
        },
        params: params
            .split_whitespace()
            .map(|p| {
                let (name, letter) = p.split_once(':').expect("name:letter");
                (name, param_types(letter.trim_end_matches('?')))
            })
            .collect(),
        optional: params.matches('?').count(),
        returns,
        touches,
        temps: 0,
        starts: false,
        world: false,
    };
    let pure = |name, params, returns| op(name, params, returns, Touches::Nothing);
    let reads = |name, params, returns| op(name, params, returns, Touches::Reads);
    let gives = |name, params, returns| op(name, params, returns, Touches::Writes);
    let does = |name, params| op(name, params, Type::Unit, Touches::Writes);
    let spot = || Type::Struct("Spot".into());
    let filters = "filter1:F filter2:F filter3:F pick:P";
    let starts = |op| Operation { starts: true, ..op };
    // For world processors (§2.5). Those that start may leave their result as
    // it was, for want of a team or a screen.
    let world = [
        reads("get_block", "x:n y:n", Type::Block),
        reads("get_floor", "x:n y:n", Type::Block),
        reads("get_ore", "x:n y:n", Type::Block),
        reads("get_building", "x:n y:n", Type::Building),
        does("set_block", "x:n y:n block:k team:T rotation:n"),
        does("set_floor", "x:n y:n floor:k"),
        does("set_ore", "x:n y:n ore:k"),
        starts(gives(
            "spawn_unit",
            "type:t x:n y:n rotation:n team:T effect:b",
            Type::UnitRef,
        )),
        does(
            "spawn_bullet",
            "source:tk ammo:nil x:n y:n rotation:n team:T owner:uB damage:n speed:n life:n aim_x:n aim_y:n",
        ),
        does("apply_status", "unit:u status:S seconds:n"),
        does("clear_status", "unit:u status:S"),
        reads("weather_active", "weather:w", Type::Bool),
        does("set_weather", "weather:w on:b"),
        does("spawn_wave", "x:n y:n"),
        does("next_wave", ""),
        does("set_rule", "rule:R value:n"),
        does("switch_rule", "rule:W on:b"),
        does("set_team_rule", "rule:Q team:T value:n"),
        does("set_map_area", "x:n y:n w:n h:n"),
        does("ban", "content:kt"),
        does("unban", "content:kt"),
        does("show_message", "kind:M text:X seconds:n"),
        gives("try_show_message", "kind:M text:X seconds:n", Type::Bool),
        does("print_locale", "name:s"),
        does("pan_camera", "x:n y:n speed:n"),
        does("zoom_camera", "level:n"),
        does("shake_camera", "strength:n seconds:n"),
        does("end_cutscene", ""),
        starts(reads("cutscene_active", "", Type::Bool)),
        does("show_hud", "on:b"),
        starts(reads("hud_shown", "", Type::Bool)),
        does("show_effect", "effect:E x:n y:n size:n color:n"),
        does("show_block_fall", "x:n y:n block:k"),
        does(
            "explode",
            "team:T x:n y:n radius:n damage:n air:b ground:b pierce:b effect:b",
        ),
        does("set_rate", "instructions:n"),
        starts(reads("fetch_unit", "team:T i:n", Type::UnitRef)),
        starts(reads("fetch_unit_of", "team:T type:t i:n", Type::UnitRef)),
        starts(reads("fetch_player", "team:T i:n", Type::UnitRef)),
        starts(reads("fetch_core", "team:T i:n", Type::Building)),
        starts(reads("fetch_building", "team:T i:n", Type::Building)),
        starts(reads(
            "fetch_building_of",
            "team:T block:k i:n",
            Type::Building,
        )),
        starts(reads("count_units", "team:T", Type::Number)),
        starts(reads("count_units_of", "team:T type:t", Type::Number)),
        starts(reads("count_players", "team:T", Type::Number)),
        starts(reads("count_cores", "team:T", Type::Number)),
        starts(reads("count_buildings", "team:T", Type::Number)),
        starts(reads("count_buildings_of", "team:T block:k", Type::Number)),
        reads("units_of", "team:T type:t?", Type::Unit),
        reads("players_of", "team:T", Type::Unit),
        reads("cores_of", "team:T", Type::Unit),
        reads("buildings_of", "team:T block:k?", Type::Unit),
        gives("find_units", "team:T x:n y:n radius:n", Type::Number),
        gives("find_units_in", "team:T x:n y:n w:n h:n", Type::Number),
        reads("found_unit", "i:n", Type::UnitRef),
        gives("find_buildings", "team:T x:n y:n radius:n", Type::Number),
        gives("find_buildings_in", "team:T x:n y:n w:n h:n", Type::Number),
        reads("found_building", "i:n", Type::Building),
        reads("get_flag", "name:s", Type::Bool),
        does("set_flag", "name:s on:b"),
        does("Building.set_prop", "p:n value:n"),
        does("Unit.set_prop", "p:n value:n"),
        does("play_sound", "sound:o volume:n pitch:n pan:n"),
        does("play_sound_at", "sound:o x:n y:n volume:n pitch:n"),
        does("play_music", "name:s"),
        does("stop_music", ""),
        does("sync", "variable:a"),
        does("send_to_clients", "channel:s value:a reliable:b"),
        gives("Marker.new", "kind:K id:n x:n y:n", Type::Marker),
        pure("Marker.get", "id:n", Type::Marker),
        does("Marker.remove", ""),
        does("Marker.set_position", "x:n y:n"),
        does("Marker.set_end", "x:n y:n"),
        does("Marker.set_text", "text:X"),
        does("Marker.set_locale", "name:s"),
        does("Marker.set_color", "color:n"),
        does("Marker.set_radius", "radius:n"),
        does("Marker.set_stroke", "width:n"),
        does("Marker.set_outline", "on:b"),
        does("Marker.set_rotation", "angle:n"),
        does("Marker.set_shape", "sides:n fill:b outline:b"),
        does("Marker.set_arc", "start:n end:n"),
        does("Marker.set_font_size", "size:n"),
        does("Marker.set_text_height", "height:n"),
        does("Marker.set_text_align", "align:A"),
        does("Marker.set_line_align", "align:A"),
        does("Marker.set_label", "background:b outline:b"),
        does("Marker.set_texture", "image:cs"),
        does("Marker.set_size", "w:n h:n"),
        does("Marker.set_layer", "layer:n"),
        does("Marker.show", "on:b"),
        does("Marker.show_on_minimap", "on:b"),
        does("Marker.set_light", "on:b"),
        does("Marker.set_autoscale", "on:b"),
        does("Marker.set_quad_position", "corner:n x:n y:n"),
        does("Marker.set_quad_texture", "corner:n u:n v:n"),
        does("Marker.set_quad_color", "corner:n color:n"),
    ];
    let mut operations = vec![
        // Buildings (MINDUSTRY.md §2.1).
        reads("Building.sensor", "p:n", Type::Number),
        does("Building.print_flush", ""),
        does("Building.set_enabled", "on:b"),
        does("Building.aim", "x:n y:n fire:b"),
        does("Building.aim_unit", "unit:u fire:b"),
        does("Building.configure", "value:cB"),
        does("Building.set_color", "color:n"),
        reads("Building.config_item", "", Type::Item),
        reads("Building.config_liquid", "", Type::Liquid),
        reads("Building.config_unit", "", Type::UnitType),
        reads("Building.config_block", "", Type::Block),
        reads("Building.ammo_item", "", Type::Item),
        reads("Building.ammo_liquid", "", Type::Liquid),
        reads("Building.payload_unit", "", Type::UnitType),
        reads("Building.payload_block", "", Type::Block),
        reads("Building.read", "i:n", Type::Number),
        does("Building.write", "i:n v:n"),
        reads("Building.read_var", "name:s", Type::Number),
        does("Building.write_var", "name:s v:n"),
        reads("Building.radar", filters, Type::UnitRef),
        // Units (§2.2). Each but `sensor` binds its unit first (W5).
        reads("Unit.sensor", "p:n", Type::Number),
        does("Unit.move", "x:n y:n"),
        does("Unit.approach", "x:n y:n radius:n"),
        does("Unit.pathfind", "x:n y:n"),
        does("Unit.auto_pathfind", ""),
        does("Unit.stop", ""),
        does("Unit.idle", ""),
        does("Unit.boost", "on:b"),
        does("Unit.aim", "x:n y:n fire:b"),
        does("Unit.aim_unit", "unit:u fire:b"),
        does("Unit.drop_item", "to:B amount:n"),
        does("Unit.take_item", "source:B item:i amount:n"),
        does("Unit.clear_item", ""),
        gives("Unit.locate_ore", "ore:i", spot()),
        gives("Unit.locate_damaged", "", spot()),
        gives("Unit.locate_spawn", "", spot()),
        // With no unit bound, `getBlock` leaves its results unchanged, and
        // the unit may have died since its `ubind`: they start at null.
        Operation {
            temps: 2,
            starts: true,
            ..gives("Unit.get_block", "x:n y:n", Type::Block)
        },
        Operation {
            temps: 2,
            starts: true,
            ..gives("Unit.get_building", "x:n y:n", Type::Building)
        },
        Operation {
            temps: 2,
            starts: true,
            ..gives("Unit.get_floor", "x:n y:n", Type::Block)
        },
        does("Unit.build", "x:n y:n block:k rotation:n"),
        does("Unit.build_with", "x:n y:n block:k rotation:n config:cB"),
        does("Unit.deconstruct", "x:n y:n"),
        reads("Unit.payload_unit", "", Type::UnitType),
        reads("Unit.payload_block", "", Type::Block),
        does("Unit.enter_payload", ""),
        does("Unit.drop_payload", ""),
        does("Unit.take_unit", ""),
        does("Unit.take_building", ""),
        does("Unit.mine", "x:n y:n"),
        does("Unit.set_flag", "v:n"),
        does("Unit.unbind", ""),
        // With no unit bound, `within` leaves its result unchanged: it starts
        // at 0 so that it reads false. The result is 0 or 1, a bool as is.
        Operation {
            starts: true,
            ..gives("Unit.within", "x:n y:n radius:n", Type::Bool)
        },
        gives("Unit.radar", filters, Type::UnitRef),
        // `ulocate` gives the position at any distance, but another team's
        // building only near by: `building` is null otherwise.
        gives("Unit.locate_building", "group:G enemy:b", spot()),
        // Content (W9). It never changes.
        pure(CONTENT_SENSOR, "p:n", Type::Number),
        // Functions (§2.3).
        gives("ubind", "type:t", Type::UnitRef),
        reads("get_link", "i:n", Type::Building),
        reads("links", "", Type::Unit),
        does("wait", "seconds:n"),
        does("stop", "").returning(Type::Never),
        does("print_char", "char:nc"),
        pure("lookup_item", "id:n", Type::Item),
        pure("lookup_liquid", "id:n", Type::Liquid),
        pure("lookup_unit", "id:n", Type::UnitType),
        pure("lookup_block", "id:n", Type::Block),
        pure("lookup_team", "id:n", Type::Team),
        pure(PACK_COLOR, "r:n g:n b:n a:n", Type::Number),
        pure("unpack_color", "color:n", Type::Struct("Rgba".into())),
        does("Canvas.clear", "r:n g:n b:n"),
        does("Canvas.color", "r:n g:n b:n a:n"),
        does("Canvas.color_packed", "color:n"),
        does("Canvas.stroke", "width:n"),
        does("Canvas.line", "x:n y:n x2:n y2:n"),
        does("Canvas.rect", "x:n y:n w:n h:n"),
        does("Canvas.rect_outline", "x:n y:n w:n h:n"),
        does("Canvas.poly", "x:n y:n sides:n radius:n angle:n"),
        does("Canvas.poly_outline", "x:n y:n sides:n radius:n angle:n"),
        does("Canvas.triangle", "x:n y:n x2:n y2:n x3:n y3:n"),
        does("Canvas.image", "x:n y:n image:cB size:n angle:n"),
        does("Canvas.print", "x:n y:n text:X align:A"),
        does("Canvas.translate", "x:n y:n"),
        does("Canvas.scale", "x:n y:n"),
        does("Canvas.rotate", "angle:n"),
        does("Canvas.reset", ""),
        does(CANVAS_FLUSH, ""),
    ];
    operations.extend(world.map(|op| Operation { world: true, ..op }));
    operations
});

/// The properties that `set_prop` changes, by their receiver, with the types
/// each takes (MINDUSTRY.md W10).
pub fn settable(receiver: &Type) -> &'static [(&'static str, &'static [Type])] {
    const N: &[Type] = &[Type::Number];
    const TEAM: &[Type] = &[Type::Team];
    match receiver {
        Type::Building => &[("health", N), ("team", TEAM), ("totalPower", N)],
        Type::UnitRef => &[
            ("health", N),
            ("shield", N),
            ("armor", N),
            ("x", N),
            ("y", N),
            ("velocityX", N),
            ("velocityY", N),
            ("rotation", N),
            ("speed", N),
            ("flag", N),
            ("team", TEAM),
            ("payloadType", &[Type::UnitType, Type::Block]),
        ],
        _ => &[],
    }
}

/// The operation that sends what was drawn to a display, which the end of a `draw` block
/// does as well (MINDUSTRY.md W12).
pub const CANVAS_FLUSH: &str = "Canvas.flush";

/// The name of `set_prop`, whose first argument is a property.
pub const SET_PROP: &str = "set_prop";

/// The name of `sync`, and the IR operation that it is: it takes an exposed
/// variable, not a value (MINDUSTRY.md W10).
pub const SYNC: &str = "sync";

/// Whether only a world processor knows this built-in variable (MINDUSTRY.md
/// W10).
pub fn is_world_constant(name: &str) -> bool {
    name == "server" || name.starts_with("client")
}

/// Whether only a world processor can sense this property (MINDUSTRY.md W10).
pub fn is_world_property(name: &str) -> bool {
    name.starts_with("camera")
}

/// The operation with this IR name.
pub fn operation(name: &str) -> Option<&'static Operation> {
    static BY_NAME: LazyLock<IndexMap<&str, &Operation>> =
        LazyLock::new(|| OPERATIONS.iter().map(|op| (op.name, op)).collect());
    BY_NAME.get(name).copied()
}

/// The methods of a receiver's type.
pub fn methods(receiver: &Type) -> impl Iterator<Item = &'static Operation> {
    // Those of any content are listed as an item's.
    let listed = if receiver.is_content() {
        Type::Item
    } else {
        receiver.clone()
    };
    (OPERATIONS.iter()).filter(move |op| op.receiver.as_ref() == Some(&listed))
}

/// The method `name` of a receiver's type.
pub fn method(receiver: &Type, name: &str) -> Option<&'static Operation> {
    methods(receiver).find(|op| op.method() == name)
}

/// Operations called as functions, those of a type too.
pub fn functions() -> impl Iterator<Item = &'static Operation> {
    OPERATIONS
        .iter()
        .filter(|op| op.receiver.is_none() && !op.is_hidden())
}

/// The operation called as the function `name`, such as `wait` and `Marker::new`.
pub fn function(name: &str) -> Option<&'static Operation> {
    let of_type = name.contains("::").then(|| name.replacen("::", ".", 1));
    operation(of_type.as_deref().unwrap_or(name))
        .filter(|op| op.receiver.is_none() && !op.is_hidden())
}

/// MLOG's keyword for a built-in enum variant: `MaxHealth` is `maxHealth`.
pub fn keyword(variant: &str) -> Str {
    let mut text = variant.to_owned();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_lowercase();
    }
    text.into()
}

/// The end of the error for an unknown `name` of the given receiver: what it
/// is called now, if it is an operation, a function or an enum that was
/// renamed (MINDUSTRY.md W8).
pub fn renamed(name: &str, receiver: Option<&Type>) -> String {
    let new = match (receiver, name) {
        (Some(Type::Building), "printflush") => "'print_flush'",
        (Some(Type::Building), "drawflush" | "draw_flush") => {
            "the end of a block 'draw display1 as d { … }', which sends what it draws"
        }
        (Some(Type::Building), "enable") => "'set_enabled'",
        (Some(Type::Building), "shoot") | (Some(Type::UnitRef), "target") => "'aim'",
        (Some(Type::Building), "shoot_at") | (Some(Type::UnitRef), "target_unit") => "'aim_unit'",
        (Some(Type::UnitRef), "item_drop") => "'drop_item'",
        (Some(Type::UnitRef), "item_take") => "'take_item'",
        (Some(Type::UnitRef), "pay_drop") => "'drop_payload'",
        (Some(Type::UnitRef), "pay_take") => "'take_unit' or 'take_building'",
        (Some(Type::UnitRef), "flag") => "'set_flag'",
        (None, "found_unit") => "the variable of 'for u in find_units(…) { … }'",
        (None, "found_building") => "the variable of 'for b in find_buildings(…) { … }'",
        (None, "getlink") => "'get_link'",
        (None, "idiv") => "'div_floor'",
        (None, "len") => "'hypot'",
        (None, "Target") => "'UnitFilter'",
        (None, "Sort") => "'Pick', which gives the order too",
        (None, "Group") => "'BlockGroup'",
        (None, "@pi") => "'math::PI'",
        (None, "@e") => "'math::E'",
        (None, "@degToRad") => "'math::DEG_TO_RAD'",
        (None, "@radToDeg") => "'math::RAD_TO_DEG'",
        (None, name) => match moved(name) {
            Some(op) if op.receiver == Some(Type::Canvas) => {
                let name = op.shown();
                return format!("; it is now '{name}', inside 'draw display1 as d {{ … }}'");
            }
            Some(op) if op.receiver == Some(Type::Marker) => {
                let name = op.shown();
                return format!("; it is now '{name}', where 'm' is 'Marker::get(id)'");
            }
            Some(op) => return format!("; it is now '{}'", op.path()),
            None => return String::new(),
        },
        _ => return String::new(),
    };
    format!("; it is now {new}")
}

/// The operation that was the function `name`: `set_marker_end` and `set_quad_color`, now
/// of a `Marker` (MINDUSTRY.md W11), and `draw_rect`, now of a `Canvas` (W12).
fn moved(name: &str) -> Option<&'static Operation> {
    let new = if let Some(drawn) = name.strip_prefix("draw_") {
        let is_outline = drawn == "line_rect";
        format!("Canvas.{}", if is_outline { "rect_outline" } else { drawn })
    } else if name == "make_marker" {
        "Marker.new".to_owned()
    } else if name.contains("_marker") {
        format!("Marker.{}", name.replacen("_marker", "", 1))
    } else if name.starts_with("set_quad_") {
        format!("Marker.{name}")
    } else {
        return None;
    };
    operation(&new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_are_found_by_every_name() {
        assert_eq!(method(&Type::UnitRef, "move").unwrap().name, "Unit.move");
        assert!(method(&Type::Building, "move").is_none());
        assert_eq!(
            function("wait").unwrap().params,
            [("seconds", vec![Type::Number])]
        );
        assert!(function("ubind").is_none() && operation("ubind").is_some());
        assert!(operation("Unit.move").unwrap().binds());
        assert!(!operation("Unit.sensor").unwrap().binds());
    }

    #[test]
    fn constants_have_their_types() {
        assert_eq!(CONSTANTS["copper"], Type::Item);
        assert_eq!(CONSTANTS["unit"], Type::UnitRef);
        assert_eq!(CONSTANTS["mapw"], Type::Number);
        assert_eq!(property("name"), Some(&Type::Str));
        assert_eq!(&*keyword("MaxHealth"), "maxHealth");
    }
}
