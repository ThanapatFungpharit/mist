//! The Mindustry operations Mist offers (MINDUSTRY.md): one table, read by the
//! checker, lowering, the interpreter and code generation, which writes each
//! as MLOG (`codegen`).

use std::sync::LazyLock;

use indexmap::IndexMap;

use super::types::Type;
use crate::mlog::OpKind;
use crate::syntax::tokens::Str;

fn enumeration(name: &str) -> Type {
    Type::Enum(name.into())
}

/// Predeclared structs: `Spot` is what `locate_building`, `locate_ore` and
/// `locate_damaged` find (MINDUSTRY.md §2.2).
pub const BUILTIN_STRUCTS: [(&str, &[(&str, Type)]); 1] = [(
    "Spot",
    &[
        ("found", Type::Bool),
        ("x", Type::Number),
        ("y", Type::Number),
        ("building", Type::Building),
    ],
)];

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

/// What `sensor` gives for each property (MINDUSTRY.md W3).
pub const PROPERTIES: [(&str, Type); 39] = {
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
        ("dead", B),
        ("shooting", B),
        ("boosting", B),
        ("mining", B),
        ("enabled", B),
        ("controlled", B),
        ("firstItem", Type::Item),
        ("team", Type::Team),
        ("name", Type::Str),
    ]
};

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

/// Math functions and how many numbers each takes: MLOG's `op` of the same
/// name, but for `hypot` (`len`) and `div_floor` (`idiv`); angles in degrees
/// (SEMANTICS.md S18).
pub const MATH_FUNCTIONS: [(&str, usize); 17] = [
    ("min", 2),
    ("max", 2),
    ("angle", 2),
    ("hypot", 2),
    ("div_floor", 2),
    ("abs", 1),
    ("floor", 1),
    ("ceil", 1),
    ("sqrt", 1),
    ("sin", 1),
    ("cos", 1),
    ("tan", 1),
    ("asin", 1),
    ("acos", 1),
    ("atan", 1),
    ("log", 1),
    ("log10", 1),
];

/// The operation a math function computes.
pub fn math_operation(name: &str) -> Option<OpKind> {
    let (name, _) = MATH_FUNCTIONS.iter().find(|(f, _)| *f == name)?;
    Some(match *name {
        "hypot" => OpKind::Len,
        "div_floor" => OpKind::IDiv,
        _ => OpKind::parse(name).expect("an operation of MLOG"),
    })
}

/// Built-ins that are numbers, as the game holds them: Java floats
/// (`arc.math.Mathf`), widened to doubles (SEMANTICS.md S4).
pub fn math_constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" => 3.141_592_741_012_573_2,
        "e" => 2.718_281_745_910_644_5,
        "degToRad" => 0.017_453_292_384_743_69,
        "radToDeg" => 57.295_776_367_187_5,
        _ => return None,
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

/// An operation of the game.
#[derive(Debug)]
pub struct Operation {
    /// The IR name: `Building.sensor`, `Unit.move`, `ubind`.
    pub name: &'static str,
    pub receiver: Option<Type>,
    pub params: Vec<(&'static str, Type)>,
    pub returns: Type,
    /// Whether it changes the world (MINDUSTRY.md §5); otherwise it reads.
    pub writes: bool,
    /// Destinations beyond the result, which nothing reads.
    pub temps: usize,
    /// Whether the result is set before the operands are read, since with no
    /// unit MLOG leaves it as it was: it can't share a name with an operand
    /// (MINDUSTRY.md §5.4).
    pub starts: bool,
}

impl Operation {
    /// Its name in the source.
    pub fn method(&self) -> &'static str {
        self.name.rsplit('.').next().expect("a name")
    }

    /// Whether it is a unit method that binds its receiver first
    /// (MINDUSTRY.md W5).
    pub fn binds(&self) -> bool {
        self.receiver == Some(Type::UnitRef) && self.name != "Unit.sensor"
    }
}

/// A parameter's type, by the letter the table below gives it.
fn param_type(letter: &str) -> Type {
    match letter {
        "n" => Type::Number,
        "b" => Type::Bool,
        "s" => Type::Str,
        "u" => Type::UnitRef,
        "B" => Type::Building,
        "k" => Type::Block,
        "i" => Type::Item,
        "t" => Type::UnitType,
        "F" => enumeration("UnitFilter"),
        "P" => enumeration("Pick"),
        "G" => enumeration("BlockGroup"),
        _ => unreachable!("a letter of the table"),
    }
}

/// Every operation, in the order completion lists them.
pub static OPERATIONS: LazyLock<Vec<Operation>> = LazyLock::new(|| {
    let op = |name: &'static str, params: &'static str, returns: Type, writes: bool| Operation {
        name,
        receiver: match name.split_once('.') {
            Some(("Building", _)) => Some(Type::Building),
            Some(_) => Some(Type::UnitRef),
            None => None,
        },
        params: params
            .split_whitespace()
            .map(|p| {
                let (name, letter) = p.split_once(':').expect("name:letter");
                (name, param_type(letter))
            })
            .collect(),
        returns,
        writes,
        temps: 0,
        starts: false,
    };
    let reads = |name, params, returns| op(name, params, returns, false);
    let gives = |name, params, returns| op(name, params, returns, true);
    let does = |name, params| op(name, params, Type::Unit, true);
    let spot = || Type::Struct("Spot".into());
    let filters = "filter1:F filter2:F filter3:F pick:P";
    vec![
        // Buildings (MINDUSTRY.md §2.1).
        reads("Building.sensor", "p:n", Type::Number),
        does("Building.print_flush", ""),
        does("Building.draw_flush", ""),
        does("Building.set_enabled", "on:b"),
        does("Building.aim", "x:n y:n fire:b"),
        does("Building.aim_unit", "unit:u fire:b"),
        does("Building.configure", "item:i"),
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
        does("Unit.stop", ""),
        does("Unit.idle", ""),
        does("Unit.boost", "on:b"),
        does("Unit.aim", "x:n y:n fire:b"),
        does("Unit.aim_unit", "unit:u fire:b"),
        does("Unit.drop_item", "to:B amount:n"),
        does("Unit.take_item", "source:B item:i amount:n"),
        gives("Unit.locate_ore", "ore:i", spot()),
        gives("Unit.locate_damaged", "", spot()),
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
        does("Unit.build", "x:n y:n block:k rotation:n"),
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
        // Functions (§2.3).
        gives("ubind", "type:t", Type::UnitRef),
        reads("get_link", "i:n", Type::Building),
        does("wait", "seconds:n"),
        does("draw_clear", "r:n g:n b:n"),
        does("draw_color", "r:n g:n b:n a:n"),
        does("draw_stroke", "width:n"),
        does("draw_line", "x:n y:n x2:n y2:n"),
        does("draw_rect", "x:n y:n w:n h:n"),
        does("draw_rect_outline", "x:n y:n w:n h:n"),
        does("draw_poly", "x:n y:n sides:n radius:n angle:n"),
        does("draw_triangle", "x:n y:n x2:n y2:n x3:n y3:n"),
    ]
});

/// The operation with this IR name.
pub fn operation(name: &str) -> Option<&'static Operation> {
    static BY_NAME: LazyLock<IndexMap<&str, &Operation>> =
        LazyLock::new(|| OPERATIONS.iter().map(|op| (op.name, op)).collect());
    BY_NAME.get(name).copied()
}

/// The method `name` of a receiver's type.
pub fn method(receiver: &Type, name: &str) -> Option<&'static Operation> {
    OPERATIONS
        .iter()
        .find(|op| op.receiver.as_ref() == Some(receiver) && op.method() == name)
}

/// Operations called as functions. `ubind` is a block (MINDUSTRY.md W5).
pub fn functions() -> impl Iterator<Item = &'static Operation> {
    OPERATIONS
        .iter()
        .filter(|op| op.receiver.is_none() && op.name != "ubind")
}

/// The operation called as the function `name`.
pub fn function(name: &str) -> Option<&'static Operation> {
    operation(name).filter(|op| op.receiver.is_none() && op.name != "ubind")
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
        (Some(Type::Building), "drawflush") => "'draw_flush'",
        (Some(Type::Building), "enable") => "'set_enabled'",
        (Some(Type::Building), "shoot") | (Some(Type::UnitRef), "target") => "'aim'",
        (Some(Type::Building), "shoot_at") | (Some(Type::UnitRef), "target_unit") => "'aim_unit'",
        (Some(Type::UnitRef), "item_drop") => "'drop_item'",
        (Some(Type::UnitRef), "item_take") => "'take_item'",
        (Some(Type::UnitRef), "pay_drop") => "'drop_payload'",
        (Some(Type::UnitRef), "pay_take") => "'take_unit' or 'take_building'",
        (Some(Type::UnitRef), "flag") => "'set_flag'",
        (None, "getlink") => "'get_link'",
        (None, "draw_line_rect") => "'draw_rect_outline'",
        (None, "idiv") => "'div_floor'",
        (None, "len") => "'hypot'",
        (None, "Target") => "'UnitFilter'",
        (None, "Sort") => "'Pick', which gives the order too",
        (None, "Group") => "'BlockGroup'",
        _ => return String::new(),
    };
    format!("; it is now {new}")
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
            [("seconds", Type::Number)]
        );
        assert!(function("ubind").is_none() && operation("ubind").is_some());
        assert!(operation("Unit.move").unwrap().binds());
        assert!(!operation("Unit.sensor").unwrap().binds());
    }

    #[test]
    fn constants_have_their_types() {
        assert_eq!(CONSTANTS["copper"], Type::Item);
        assert_eq!(CONSTANTS["unit"], Type::UnitRef);
        assert_eq!(CONSTANTS["pi"], Type::Number);
        assert_eq!(property("name"), Some(&Type::Str));
        assert_eq!(&*keyword("MaxHealth"), "maxHealth");
    }
}
