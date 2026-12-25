//! What each built-in name does, in a sentence or two of Markdown, for hover,
//! completion and signature help (LSP.md L7). The meaning is MINDUSTRY.md's
//! and SEMANTICS.md's; a test checks that no built-in lacks one.

pub type Table = &'static [(&'static str, &'static str)];

/// The text for `name`, or `""`.
pub fn of(table: Table, name: &str) -> &'static str {
    table
        .iter()
        .find(|(n, _)| *n == name)
        .map_or("", |(_, text)| text)
}

const SENSOR: &str = "Reads a property, such as `@health`, or the amount held of an item or liquid, such as \
 `@copper`. The type of the result depends on which.";

const RADAR: &str = "Finds the units in range that pass all three filters and gives the one `pick` names, or \
 `null` if there is none.";

const AIM: &str = "Aims at a position, in tiles, and shoots while `fire` is true.";

const AIM_UNIT: &str = "Aims at a unit, ahead of its movement, and shoots while `fire` is true.";

pub const TYPES: Table = &[
    (
        "number",
        "A 64-bit floating-point number, MLOG's only kind of number.",
    ),
    ("bool", "`true` or `false`."),
    (
        "str",
        "A text. It can be printed and compared, not taken apart.",
    ),
    ("Item", "A kind of item, such as `@copper`."),
    ("Liquid", "A kind of liquid, such as `@water`."),
    (
        "UnitType",
        "A kind of unit, such as `@poly`. A particular unit is a `Unit`.",
    ),
    (
        "Block",
        "A kind of block, such as `@router`. A placed one is a `Building`.",
    ),
    ("Team", "A team, such as `@sharded`."),
    (
        "Unit",
        "A particular unit, such as the one a `ubind` block binds, or `null`.",
    ),
    (
        "Building",
        "A particular building, such as a linked block, or `null`.",
    ),
    (
        "Array",
        "`N` elements of type `T`. Its length is part of its type.",
    ),
    (
        "Spot",
        "A place on the map, in tiles, as `locate_building`, `locate_ore` and \
         `locate_damaged` give it. Test `found` before using it.",
    ),
    (
        "Rgba",
        "What a color is made of, each part from 0 to 1, as `unpack_color` gives it.",
    ),
    (
        "TextAlign",
        "Where a text is relative to the position it is drawn at.",
    ),
    (
        "UnitFilter",
        "Which units a radar looks for. A unit must pass all three filters.",
    ),
    ("Pick", "Which of the units it finds a radar gives."),
    (
        "BlockGroup",
        "The group of buildings `locate_building` looks for.",
    ),
];

/// The fields of built-in structs and the variants of built-in enums.
pub const MEMBERS: Table = &[
    (
        "Array.len",
        "How many elements it has. It is known when the program is compiled.",
    ),
    (
        "Spot.found",
        "Whether anything was found. If not, the other fields mean nothing.",
    ),
    ("Spot.x", "X position, in tiles."),
    ("Spot.y", "Y position, in tiles."),
    (
        "Spot.building",
        "The building there. It is `null` for another team's building that is far from \
         the unit, and for ore with nothing built on it.",
    ),
    ("Rgba.r", "How red it is, from 0 to 1."),
    ("Rgba.g", "How green it is, from 0 to 1."),
    ("Rgba.b", "How blue it is, from 0 to 1."),
    ("Rgba.a", "How opaque it is, from 0 to 1."),
    ("UnitFilter.Any", "Any unit: a filter that isn't needed."),
    ("UnitFilter.Enemy", "Units of an enemy team."),
    ("UnitFilter.Ally", "Units of the same team."),
    ("UnitFilter.Player", "Units a player controls."),
    ("UnitFilter.Attacker", "Units with a weapon."),
    ("UnitFilter.Flying", "Flying units."),
    ("UnitFilter.Boss", "Guardian units."),
    ("UnitFilter.Ground", "Ground units."),
    ("Pick.Nearest", "The nearest unit."),
    ("Pick.Farthest", "The farthest unit in range."),
    ("Pick.HighestHealth", "The unit with the most health."),
    ("Pick.LowestHealth", "The unit with the least health."),
    ("Pick.HighestShield", "The unit with the most shield."),
    ("Pick.LowestShield", "The unit with the least shield."),
    ("Pick.HighestArmor", "The unit with the most armor."),
    ("Pick.LowestArmor", "The unit with the least armor."),
    (
        "Pick.HighestMaxHealth",
        "The unit with the highest maximum health.",
    ),
    (
        "Pick.LowestMaxHealth",
        "The unit with the lowest maximum health.",
    ),
    ("BlockGroup.Core", "Cores."),
    ("BlockGroup.Storage", "Storage buildings, such as vaults."),
    ("BlockGroup.Generator", "Buildings that generate power."),
    ("BlockGroup.Turret", "Turrets."),
    (
        "BlockGroup.Factory",
        "Buildings that turn resources into others.",
    ),
    ("BlockGroup.Repair", "Repair points."),
    ("BlockGroup.Battery", "Batteries."),
    ("BlockGroup.Reactor", "Thorium and impact reactors."),
    ("TextAlign.Center", "The text's middle is at the position."),
    (
        "TextAlign.Top",
        "The middle of the text's top edge is at the position.",
    ),
    (
        "TextAlign.Bottom",
        "The middle of the text's bottom edge is at the position.",
    ),
    (
        "TextAlign.Left",
        "The middle of the text's left edge is at the position.",
    ),
    (
        "TextAlign.Right",
        "The middle of the text's right edge is at the position.",
    ),
    (
        "TextAlign.TopLeft",
        "The text's top left corner is at the position.",
    ),
    (
        "TextAlign.TopRight",
        "The text's top right corner is at the position.",
    ),
    (
        "TextAlign.BottomLeft",
        "The text's bottom left corner is at the position.",
    ),
    (
        "TextAlign.BottomRight",
        "The text's bottom right corner is at the position.",
    ),
];

/// Functions by name, and methods as `Building.sensor`.
pub const FUNCTIONS: Table = &[
    (
        "print",
        "Adds values to the text buffer, one after another. `print_flush` on a message \
         block shows the text.",
    ),
    (
        "number",
        "The number that stands for an enum's variant, or 1 for `true` and 0 for `false`.",
    ),
    (
        "copy",
        "A copy of what a reference refers to, such as a struct or an array: `copy(&p)` \
         leaves `p` as it is, where using `p` by value would move it.",
    ),
    (
        "rand",
        "A random number from 0 up to, not including, `max`, with a fraction. \
         `floor(rand(6))` is a whole number from 0 to 5.",
    ),
    ("min", "The smaller of two numbers."),
    ("max", "The larger of two numbers."),
    (
        "angle",
        "The direction of the vector (`a`, `b`), in degrees from 0 to 360.",
    ),
    (
        "hypot",
        "The length of the vector (`a`, `b`): the distance between two points, given \
         their differences in x and y.",
    ),
    (
        "div_floor",
        "`a / b` rounded down, so `div_floor(-7, 2)` is -4.",
    ),
    (
        "mod_floor",
        "What is left of `div_floor(a, b)`: it has the sign of `b`, so `mod_floor(-1, 4)` is 3, where `-1 % 4` is -1.",
    ),
    (
        "angle_diff",
        "The angle between two directions, in degrees from 0 to 180.",
    ),
    ("log_base", "The logarithm of `a` to the base `b`."),
    (
        "noise",
        "Simplex noise at the point (`a`, `b`), from -1 to 1: near points give near values.",
    ),
    ("abs", "The number without its sign."),
    ("floor", "The number rounded down."),
    ("ceil", "The number rounded up."),
    ("round", "The nearest whole number; halves are rounded up."),
    ("sign", "1 for a number above 0, -1 for one below, 0 for 0."),
    ("sqrt", "The square root, or `null` for a negative number."),
    ("sin", "The sine of an angle in degrees."),
    ("cos", "The cosine of an angle in degrees."),
    ("tan", "The tangent of an angle in degrees."),
    ("asin", "The arc sine, in degrees."),
    ("acos", "The arc cosine, in degrees."),
    ("atan", "The arc tangent, in degrees."),
    ("log", "The natural logarithm."),
    ("log10", "The base-10 logarithm."),
    (
        "get_link",
        "The building linked to this processor at an index from 0, or `null` past the \
         last. `@links` is how many there are.",
    ),
    ("wait", "Pauses the program for a number of seconds."),
    ("stop", "Stops the program for good: it doesn't start over."),
    (
        "print_char",
        "Adds the character with a code to the text buffer, or the icon of an item, a liquid, a unit or a block.",
    ),
    (
        "lookup_item",
        "The item with an index, from 0 to `@itemCount - 1`, or `null` outside it. `sensor(@id)` gives an item's index.",
    ),
    (
        "lookup_liquid",
        "The liquid with an index, from 0 to `@liquidCount - 1`, or `null` outside it.",
    ),
    (
        "lookup_unit",
        "The kind of unit with an index, from 0 to `@unitCount - 1`, or `null` outside it.",
    ),
    (
        "lookup_block",
        "The kind of block with an index, from 0 to `@blockCount - 1`, or `null` outside it.",
    ),
    (
        "lookup_team",
        "The team with an index, from 0 to 255, or `null` outside it.",
    ),
    (
        "pack_color",
        "A color as one number, from its parts, each from 0 to 1. Colors can't be compared with `==`.",
    ),
    (
        "unpack_color",
        "The parts of a color that is one number, each from 0 to 1.",
    ),
    (
        "draw_clear",
        "Fills the display with a color, each part from 0 to 255.",
    ),
    (
        "draw_color",
        "Sets the color of what is drawn next, each part from 0 to 255.",
    ),
    (
        "draw_color_packed",
        "Sets the color of what is drawn next, from a number such as `pack_color` gives.",
    ),
    ("draw_stroke", "Sets the width of the lines drawn next."),
    ("draw_line", "Draws a line from (`x`, `y`) to (`x2`, `y2`)."),
    ("draw_rect", "Draws a filled rectangle."),
    ("draw_rect_outline", "Draws the outline of a rectangle."),
    (
        "draw_poly",
        "Draws a filled regular polygon around (`x`, `y`), turned by `angle` degrees.",
    ),
    (
        "draw_poly_outline",
        "Draws the outline of a regular polygon around (`x`, `y`), turned by `angle` degrees.",
    ),
    ("draw_triangle", "Draws a filled triangle."),
    (
        "draw_image",
        "Draws the icon of content, or what another display shows, around (`x`, `y`), turned by `angle` degrees.",
    ),
    (
        "draw_print",
        "Draws the text buffer at (`x`, `y`) and empties it.",
    ),
    (
        "draw_translate",
        "Moves the origin of what is drawn next, on top of earlier moves.",
    ),
    (
        "draw_scale",
        "Scales what is drawn next, on top of earlier scales.",
    ),
    (
        "draw_rotate",
        "Turns what is drawn next around the origin by `angle` degrees, on top of earlier turns.",
    ),
    (
        "draw_reset",
        "Undoes every `draw_translate`, `draw_scale` and `draw_rotate`.",
    ),
    (
        "Content.sensor",
        "Reads a property that every such thing has, such as `@health` of a kind of unit, or how much of an item it takes to build a block. The type of the result depends on which.",
    ),
    ("Building.sensor", SENSOR),
    (
        "Building.print_flush",
        "Moves the text buffer to this message block and empties the buffer.",
    ),
    (
        "Building.draw_flush",
        "Sends what was drawn to this display.",
    ),
    ("Building.set_enabled", "Turns the building on or off."),
    ("Building.aim", AIM),
    ("Building.aim_unit", AIM_UNIT),
    (
        "Building.configure",
        "Sets the building's item, such as a sorter's.",
    ),
    (
        "Building.set_color",
        "Sets an illuminator's color, from a number such as `pack_color` gives.",
    ),
    (
        "Building.config_item",
        "The item the building is set to, such as a sorter's, or `null`. Test it if it may be set to something else.",
    ),
    (
        "Building.config_liquid",
        "The liquid the building is set to, or `null`.",
    ),
    (
        "Building.config_unit",
        "The kind of unit the building is set to make, or `null`.",
    ),
    (
        "Building.config_block",
        "The kind of block the building is set to make, or `null`.",
    ),
    (
        "Building.ammo_item",
        "The item an item turret fires next, or `null`.",
    ),
    (
        "Building.ammo_liquid",
        "The liquid a liquid turret fires, or `null`.",
    ),
    (
        "Building.payload_unit",
        "The kind of unit in the building, if it holds a unit, or `null`.",
    ),
    (
        "Building.payload_block",
        "The kind of block in the building, if it holds a building, or `null`.",
    ),
    (
        "Building.read",
        "Reads the number at an address of a memory block, from 0.",
    ),
    (
        "Building.write",
        "Writes the number `v` at the address `i` of a memory block.",
    ),
    (
        "Building.read_var",
        "Reads another processor's variable by name. A `remote` declaration gives its \
         variables types.",
    ),
    (
        "Building.write_var",
        "Writes another processor's variable by name. It does nothing if that program has \
         no such variable.",
    ),
    ("Building.radar", RADAR),
    ("Unit.sensor", SENSOR),
    (
        "Unit.move",
        "Moves the unit to a position, in tiles. It returns at once: call it again until \
         the unit is there.",
    ),
    (
        "Unit.approach",
        "Moves the unit to within `radius` tiles of a position.",
    ),
    (
        "Unit.pathfind",
        "Moves the unit to a position, finding a way around obstacles.",
    ),
    (
        "Unit.auto_pathfind",
        "Moves the unit towards the enemy's core, as units of a wave go.",
    ),
    ("Unit.stop", "Stops moving, mining and building."),
    (
        "Unit.idle",
        "Stops moving. The unit goes on mining or building.",
    ),
    (
        "Unit.boost",
        "Starts or stops boosting: hovering over obstacles, for units that can.",
    ),
    ("Unit.aim", AIM),
    ("Unit.aim_unit", AIM_UNIT),
    (
        "Unit.drop_item",
        "Drops up to `amount` of the unit's items into a building near it.",
    ),
    (
        "Unit.take_item",
        "Takes up to `amount` of an item from a building near the unit.",
    ),
    ("Unit.clear_item", "Throws away the items the unit carries."),
    (
        "Unit.drop_payload",
        "Drops the last unit or building picked up.",
    ),
    (
        "Unit.payload_unit",
        "The kind of unit it picked up last, if that is a unit, or `null`.",
    ),
    (
        "Unit.payload_block",
        "The kind of building it picked up last, if that is a building, or `null`.",
    ),
    (
        "Unit.enter_payload",
        "Enters the building below, such as a reconstructor.",
    ),
    ("Unit.take_unit", "Picks up a unit on the ground below."),
    ("Unit.take_building", "Picks up the building below."),
    (
        "Unit.mine",
        "Mines the ore at a position near the unit, in tiles.",
    ),
    (
        "Unit.set_flag",
        "Stores a number on the unit, which `sensor(@flag)` reads, on any processor.",
    ),
    (
        "Unit.unbind",
        "Gives up control: the unit goes back to its own behavior.",
    ),
    (
        "Unit.within",
        "Whether the unit is within `radius` tiles of a position.",
    ),
    ("Unit.radar", RADAR),
    (
        "Unit.locate_building",
        "Finds a building of a group, an enemy's or one's own, anywhere on the map. An \
         enemy's `building` is `null` until the unit is near it.",
    ),
    (
        "Unit.locate_ore",
        "Finds a deposit of an ore anywhere on the map.",
    ),
    (
        "Unit.locate_damaged",
        "Finds a damaged building of one's own team anywhere on the map.",
    ),
    (
        "Unit.locate_spawn",
        "Finds where enemies come from anywhere on the map: a ground spawn, or an enemy's core.",
    ),
    (
        "Unit.get_block",
        "The kind of block at a position, in tiles, or `null` when the unit is too far \
         from it.",
    ),
    (
        "Unit.get_building",
        "The building at a position, in tiles, or `null` when there is none or the unit \
         is too far from it.",
    ),
    (
        "Unit.get_floor",
        "The ore at a position, in tiles, or else its floor, or `null` when the unit is too far from it.",
    ),
    (
        "Unit.build",
        "Builds a block at a position near the unit, facing `rotation`: 0 right, 1 up, 2 \
         left, 3 down. It takes time: call it until it is done.",
    ),
    (
        "Unit.build_with",
        "Builds as `build` does, and sets what is built to an item, a liquid, a kind of unit or block, as `configure` does, or to that of a building.",
    ),
    (
        "Unit.deconstruct",
        "Takes down the building at a position near the unit. It takes time: call it until it is done.",
    ),
];

/// The `@` names that aren't content.
pub const VARIABLES: Table = &[
    ("this", "The processor running this program."),
    ("thisx", "X position of this processor, in tiles."),
    ("thisy", "Y position of this processor, in tiles."),
    ("unit", "The unit bound to this processor, or `null`."),
    ("links", "How many blocks are linked to this processor."),
    (
        "ipt",
        "This processor's speed, in instructions per tick (60 ticks a second).",
    ),
    ("time", "Playtime of the save, in milliseconds."),
    ("tick", "Playtime of the save, in ticks (60 a second)."),
    ("second", "Playtime of the save, in seconds."),
    ("minute", "Playtime of the save, in minutes."),
    ("waveNumber", "The current wave, if waves are enabled."),
    ("waveTime", "Seconds until the next wave."),
    ("mapw", "Width of the map, in tiles."),
    ("maph", "Height of the map, in tiles."),
    ("blockCount", "How many kinds of block the game has."),
    ("unitCount", "How many kinds of unit the game has."),
    ("itemCount", "How many kinds of item the game has."),
    ("liquidCount", "How many kinds of liquid the game has."),
    ("pi", "The constant pi, 3.14159…."),
    ("e", "The constant e, 2.71828…."),
    ("degToRad", "Multiply degrees by this to get radians."),
    ("radToDeg", "Multiply radians by this to get degrees."),
];

/// What `sensor` reads.
pub const PROPERTIES: Table = &[
    ("totalItems", "How many items it holds, of all kinds."),
    ("totalLiquids", "How much liquid it holds, of all kinds."),
    (
        "totalPower",
        "The power stored in a block that stores power; for others, how full its buffer \
         is, from 0 to 1.",
    ),
    ("itemCapacity", "The most items it can hold."),
    ("liquidCapacity", "The most liquid it can hold."),
    ("powerCapacity", "The most power it can store."),
    (
        "powerNetStored",
        "Power stored in the whole connected grid.",
    ),
    (
        "powerNetCapacity",
        "The most power the whole connected grid can store.",
    ),
    (
        "powerNetIn",
        "Power entering the connected grid, per second.",
    ),
    (
        "powerNetOut",
        "Power leaving the connected grid, per second.",
    ),
    ("ammo", "A turret's ammo."),
    ("ammoCapacity", "The most ammo a turret can hold."),
    ("health", "Current health."),
    ("maxHealth", "Maximum health."),
    ("heat", "Heat of a turret that uses heat, from 0 to 1."),
    (
        "efficiency",
        "How well the building runs, where 1 is normal.",
    ),
    (
        "progress",
        "Progress of production, reloading or construction, from 0 to 1.",
    ),
    (
        "timescale",
        "How fast time runs for the building, where 1 is normal.",
    ),
    (
        "rotation",
        "The angle a unit or turret faces, in degrees; for most other buildings, 0 to 3.",
    ),
    ("x", "X position, in tiles."),
    ("y", "Y position, in tiles."),
    ("shootX", "X position it aims at."),
    ("shootY", "Y position it aims at."),
    ("size", "Size of a unit or building."),
    ("range", "Range of a unit or turret, in tiles."),
    ("mineX", "X position a unit is mining at, or -1."),
    ("mineY", "Y position a unit is mining at, or -1."),
    ("flag", "The number `set_flag` stored on the unit."),
    ("speed", "Top speed of a unit, in tiles per second."),
    ("payloadCount", "How many payloads it carries."),
    (
        "totalPayload",
        "How much room a unit's payloads take, in blocks.",
    ),
    (
        "payloadCapacity",
        "How much room a unit has for payloads, in blocks.",
    ),
    ("shield", "A unit's shield, or that of a force projector."),
    ("armor", "How much of each hit is taken off."),
    (
        "velocityX",
        "How fast a unit moves in x, in tiles per second.",
    ),
    (
        "velocityY",
        "How fast a unit moves in y, in tiles per second.",
    ),
    ("buildX", "X position a unit is building at, or -1."),
    ("buildY", "Y position a unit is building at, or -1."),
    ("memoryCapacity", "How many numbers a memory block holds."),
    ("displayWidth", "Width of a display, in pixels."),
    ("displayHeight", "Height of a display, in pixels."),
    (
        "bufferSize",
        "How long the text of a message block is, or how many commands a display has waiting.",
    ),
    ("operations", "How many times a display was drawn to."),
    (
        "maxUnits",
        "The most units of each kind that a core's team may have.",
    ),
    (
        "color",
        "The color of its team, or an illuminator's own, as one number: see `unpack_color`.",
    ),
    (
        "id",
        "The index of content, which `lookup_item` and the like take.",
    ),
    (
        "selectedRotation",
        "Which way the block faces that a unit's player is placing, 0 to 3.",
    ),
    ("pingX", "X position a unit's player points at, or `null`."),
    ("pingY", "Y position a unit's player points at, or `null`."),
    (
        "dead",
        "Whether the unit or building is gone. True for `null` too.",
    ),
    ("shooting", "Whether it is shooting."),
    (
        "boosting",
        "Whether a unit is boosting or flying over terrain.",
    ),
    ("mining", "Whether a unit is mining."),
    ("enabled", "Whether the building is on."),
    ("flying", "Whether a unit is flying."),
    ("solid", "Whether a building is in the way of ground units."),
    (
        "controlled",
        "Whether a processor, a player or a player's command controls it.",
    ),
    (
        "firstItem",
        "The first item it holds, or `null` if it is empty.",
    ),
    ("team", "Its team."),
    (
        "controller",
        "The processor that controls a unit. Without one it is the unit itself, and `null` for a dead one.",
    ),
    ("building", "What a unit is building, or `null`."),
    ("breaking", "What a unit is taking down, or `null`."),
    (
        "selectedBlock",
        "The kind of block a unit's player is placing, or `null`.",
    ),
    (
        "name",
        "The name of the player controlling a unit, otherwise `null`.",
    ),
    (
        "type",
        "Its kind: a `Block` for a building, a `UnitType` for a unit.",
    ),
];

/// The rest of a construct after its keyword, in the protocol's snippet
/// syntax.
pub const SNIPPETS: Table = &[
    ("const", "const ${1:NAME} = ${2:value};"),
    ("enum", "enum ${1:Name} {\n    $0\n}"),
    ("expose", "expose ${1:name}: ${2:number};"),
    ("for", "for ${1:i} in ${2:0..10} do {\n    $0\n}"),
    ("func", "func ${1:name}($2) {\n    $0\n}"),
    ("if", "if ${1:condition} then {\n    $0\n}"),
    ("match", "match ${1:value} {\n    $0\n}"),
    ("repeat", "repeat {\n    $0\n} until ${1:condition};"),
    ("struct", "struct ${1:Name} {\n    $0\n}"),
    ("ubind", "ubind ${1:@poly} as ${2:u} {\n    $0\n}"),
    ("unsafe", "unsafe {\n    $0\n}"),
    ("while", "while ${1:condition} do {\n    $0\n}"),
];
