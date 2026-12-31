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

/// The text for `name`, with its example, if it has one.
pub fn shown(table: Table, name: &str) -> String {
    match (of(table, name), of(EXAMPLES, name)) {
        (text, "") => text.to_owned(),
        (text, example) => format!("{text}\n\n```mist\n{example}\n```"),
    }
}

/// The form of a keyword and what it does. Some are names elsewhere (GRAMMAR.md D46).
pub fn keyword(word: &str) -> Option<(&'static str, &'static str)> {
    let mut words = KEYWORDS.iter();
    let (_, form, text) = words.find(|(w, ..)| *w == word)?;
    Some((form, text))
}

/// The modules of the library.
pub const MODULES: Table = &[
    (
        "math",
        "Constants for calculations, such as `math::PI`. It needs no import.",
    ),
    (
        "std/vector",
        "`Vector2`, a place on the map or a way to one, with its operators. Units and buildings \
         take one for a position: `u.move(&home)`.",
    ),
];

const AIM: &str = "Aims at a position, in tiles, and shoots while `fire` is true.";

const AIM_UNIT: &str = "Aims at a unit, ahead of its movement, and shoots while `fire` is true.";

pub const TYPES: Table = &[
    (
        "number",
        "A number, with or without a fraction. Whole ones are exact up to `number::MAX_INT`, \
         and `number::HUGE` is larger than any that it is compared with.",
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
        "Canvas",
        "What a `draw` block draws on. A display has 80 by 80 pixels, a large one 176 by 176, and \
         (0, 0) is at the bottom left. A function that takes a `Canvas` can only be called with \
         that of a `draw` block.",
    ),
    (
        "Marker",
        "A marker on the map, which is its number: `Marker::new` makes one, and `Marker::get` \
         gives the one with a number. Only for world processors.",
    ),
    (
        "Array",
        "`N` elements of type `T`. Its length is part of its type.",
    ),
    (
        "Vec",
        "Up to `CAP` elements of type `T`, with their number in `len`: `Vec::new()` \
         makes an empty one, `push` and `pop` add and take the last.",
    ),
    (
        "Map",
        "Up to `CAP` values of type `V`, each by a key of type `K`, with their number in `len`: \
         `Map::new()` makes an empty one, `set` and `get` write and read a value.",
    ),
    (
        "Option",
        "A value of type `T`, or none: `Option::Some(x)` or `Option::None`.",
    ),
    (
        "Range",
        "The numbers from `start` up to `end`, which isn't one of them: `0..10`.",
    ),
    (
        "Result",
        "A value of type `T`, or what went wrong, of type `E`: `Result::Ok(x)` or \
         `Result::Err(e)`.",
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
    (
        "StatusEffect",
        "A status effect of units, such as `@status-wet`.",
    ),
    ("Weather", "A kind of weather, such as `@rain`."),
    ("Sound", "A sound of the game, such as `@sfx-shoot`."),
    ("MessageKind", "How `show_message` shows a message."),
    (
        "WorldRule",
        "A rule of the game that is a number, for `set_rule`.",
    ),
    (
        "WorldSwitch",
        "A rule of the game that is on or off, for `switch_rule`.",
    ),
    ("TeamRule", "A rule of one team, for `set_team_rule`."),
    ("EffectKind", "What `show_effect` shows."),
    (
        "MarkerKind",
        "What a marker of the map looks like, for `Marker::new`.",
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
    ("BlockGroup.Drill", "Drills."),
    ("BlockGroup.Shield", "Buildings with a shield."),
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
    (
        "MessageKind.Announce",
        "In large letters in the middle of the screen.",
    ),
    ("MessageKind.Notify", "In the corner, with an icon."),
    ("MessageKind.Toast", "At the top of the screen."),
    (
        "MessageKind.Mission",
        "As the objective, until it is changed. Its time isn't used.",
    ),
    ("WorldRule.CurrentWaveTime", "Seconds until the next wave."),
    ("WorldRule.Wave", "The number of the current wave."),
    ("WorldRule.WaveSpacing", "Seconds between waves."),
    (
        "WorldRule.EnemyCoreBuildRadius",
        "How near an enemy core nobody can build, in tiles.",
    ),
    (
        "WorldRule.DropZoneRadius",
        "How far from its spawn a wave kills ground units, in tiles.",
    ),
    (
        "WorldRule.UnitCap",
        "How many units of a type a team can have, besides what cores give.",
    ),
    ("WorldRule.AmbientLight", "The color of the dark, packed."),
    (
        "WorldRule.SolarMultiplier",
        "What solar panels give, times this.",
    ),
    (
        "WorldRule.DragMultiplier",
        "How fast units slow down, times this.",
    ),
    (
        "WorldRule.MusicVolume",
        "How loud the music is, from 0 to 1.",
    ),
    (
        "WorldSwitch.WaveTimer",
        "Whether the time to the next wave counts down.",
    ),
    ("WorldSwitch.Waves", "Whether there are waves."),
    (
        "WorldSwitch.WaveSending",
        "Whether players can call the next wave.",
    ),
    (
        "WorldSwitch.AttackMode",
        "Whether destroying the enemy cores wins.",
    ),
    (
        "WorldSwitch.Lighting",
        "Whether the map is dark where nothing gives light.",
    ),
    ("WorldSwitch.CanGameOver", "Whether the game can be lost."),
    ("WorldSwitch.UnitLight", "Whether units give light."),
    (
        "WorldSwitch.PauseDisabled",
        "Whether players can't pause the game.",
    ),
    ("TeamRule.BuildSpeed", "How fast units build, times this."),
    (
        "TeamRule.UnitHealth",
        "How little damage units take, times this.",
    ),
    (
        "TeamRule.UnitBuildSpeed",
        "How fast factories make units, times this.",
    ),
    ("TeamRule.UnitMineSpeed", "How fast units mine, times this."),
    ("TeamRule.UnitCost", "What units cost, times this."),
    ("TeamRule.UnitDamage", "The damage of units, times this."),
    (
        "TeamRule.BlockHealth",
        "How little damage buildings take, times this.",
    ),
    ("TeamRule.BlockDamage", "The damage of turrets, times this."),
    (
        "TeamRule.RtsMinWeight",
        "How strong a target the team's own commander attacks.",
    ),
    (
        "TeamRule.RtsMinSquad",
        "How many units the team's own commander sends at least.",
    ),
    ("EffectKind.Warn", "The effect `warn`."),
    ("EffectKind.Cross", "The effect `cross`."),
    (
        "EffectKind.PlaceBlock",
        "The effect `placeBlock`: its `size` matters.",
    ),
    (
        "EffectKind.PlaceBlockSpark",
        "The effect `placeBlockSpark`.",
    ),
    (
        "EffectKind.BreakBlock",
        "The effect `breakBlock`: its `size` matters.",
    ),
    ("EffectKind.Spawn", "The effect `spawn`."),
    (
        "EffectKind.Trail",
        "The effect `trail`: its `size` matters.",
    ),
    (
        "EffectKind.BreakProp",
        "The effect `breakProp`: its `size` matters.",
    ),
    ("EffectKind.SmokeCloud", "The effect `smokeCloud`."),
    ("EffectKind.Vapor", "The effect `vapor`."),
    ("EffectKind.Hit", "The effect `hit`."),
    ("EffectKind.HitSquare", "The effect `hitSquare`."),
    (
        "EffectKind.ShootSmall",
        "The effect `shootSmall`: `size` is its rotation.",
    ),
    (
        "EffectKind.ShootBig",
        "The effect `shootBig`: `size` is its rotation.",
    ),
    (
        "EffectKind.SmokeSmall",
        "The effect `smokeSmall`: `size` is its rotation.",
    ),
    (
        "EffectKind.SmokeBig",
        "The effect `smokeBig`: `size` is its rotation.",
    ),
    (
        "EffectKind.SmokeColor",
        "The effect `smokeColor`: `size` is its rotation.",
    ),
    (
        "EffectKind.SmokeSquare",
        "The effect `smokeSquare`: `size` is its rotation.",
    ),
    (
        "EffectKind.SmokeSquareBig",
        "The effect `smokeSquareBig`: `size` is its rotation.",
    ),
    ("EffectKind.Spark", "The effect `spark`."),
    ("EffectKind.SparkBig", "The effect `sparkBig`."),
    (
        "EffectKind.SparkShoot",
        "The effect `sparkShoot`: `size` is its rotation.",
    ),
    (
        "EffectKind.SparkShootBig",
        "The effect `sparkShootBig`: `size` is its rotation.",
    ),
    ("EffectKind.Drill", "The effect `drill`."),
    ("EffectKind.DrillBig", "The effect `drillBig`."),
    (
        "EffectKind.LightBlock",
        "The effect `lightBlock`: its `size` matters.",
    ),
    (
        "EffectKind.Explosion",
        "The effect `explosion`: its `size` matters.",
    ),
    ("EffectKind.SmokePuff", "The effect `smokePuff`."),
    ("EffectKind.SparkExplosion", "The effect `sparkExplosion`."),
    (
        "EffectKind.CrossExplosion",
        "The effect `crossExplosion`: its `size` matters.",
    ),
    ("EffectKind.Wave", "The effect `wave`: its `size` matters."),
    ("EffectKind.Bubble", "The effect `bubble`."),
    ("MarkerKind.ShapeText", "A polygon with a text."),
    ("MarkerKind.Point", "A point."),
    ("MarkerKind.Shape", "A polygon."),
    ("MarkerKind.Text", "A text."),
    ("MarkerKind.Line", "A line."),
    ("MarkerKind.Texture", "An image."),
    ("MarkerKind.Quad", "An image with four free corners."),
    ("MarkerKind.Light", "A light."),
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
        "The direction of the vector (`x`, `y`), in degrees from 0 to 360: 0 is right and 90 up.",
    ),
    (
        "hypot",
        "The length of the vector (`x`, `y`): the distance between two points, given \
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
    ("log_base", "The logarithm of `x` to a base."),
    (
        "noise",
        "Simplex noise at the point (`x`, `y`), from -1 to 1: near points give near values.",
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
    (
        "atan",
        "The arc tangent, in degrees from -90 to 90. For the direction of a vector, use `angle`.",
    ),
    ("log", "The natural logarithm."),
    ("log10", "The base-10 logarithm."),
    (
        "get_link",
        "The building linked to this processor at an index from 0, or `null` past the \
         last. `@links` is how many there are, and `for b in links()` goes over them.",
    ),
    (
        "links",
        "What a `for` loop goes over: the buildings linked to this processor.",
    ),
    ("wait", "Pauses the program for a number of seconds."),
    ("stop", "Stops the program for good: it doesn't start over."),
    (
        "print_char",
        "Adds the character with a code to the text buffer, or the icon of an item, a liquid, a unit or a block. It can be a part of a text, as in `f\"{print_char(@copper)} {n}\"`.",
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
        "Canvas.clear",
        "Fills the display with a color, each part from 0 to 255.",
    ),
    (
        "Canvas.color",
        "Sets the color of what is drawn next, each part from 0 to 255.",
    ),
    (
        "Canvas.color_packed",
        "Sets the color of what is drawn next, from a number such as `pack_color` gives.",
    ),
    ("Canvas.stroke", "Sets the width of the lines drawn next."),
    (
        "Canvas.line",
        "Draws a line from (`x`, `y`) to (`x2`, `y2`).",
    ),
    ("Canvas.rect", "Draws a filled rectangle."),
    ("Canvas.rect_outline", "Draws the outline of a rectangle."),
    (
        "Canvas.poly",
        "Draws a filled regular polygon around (`x`, `y`), turned by `angle` degrees.",
    ),
    (
        "Canvas.poly_outline",
        "Draws the outline of a regular polygon around (`x`, `y`), turned by `angle` degrees.",
    ),
    ("Canvas.triangle", "Draws a filled triangle."),
    (
        "Canvas.image",
        "Draws the icon of content, or what another display shows, around (`x`, `y`), turned by `angle` degrees.",
    ),
    (
        "Canvas.print",
        "Draws the text buffer at (`x`, `y`) and empties it.",
    ),
    (
        "Canvas.translate",
        "Moves the origin of what is drawn next, on top of earlier moves.",
    ),
    (
        "Canvas.scale",
        "Scales what is drawn next, on top of earlier scales.",
    ),
    (
        "Canvas.rotate",
        "Turns what is drawn next around the origin by `angle` degrees, on top of earlier turns.",
    ),
    (
        "Canvas.reset",
        "Undoes every `translate`, `scale` and `rotate`.",
    ),
    (
        "Canvas.flush",
        "Shows what is drawn so far, as the end of the `draw` block does. The game drops what goes \
         past 256 commands: call this in between.",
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
    (
        "get_block",
        "The block on a tile, `@air` if there is none, or `null` outside the map.",
    ),
    (
        "get_floor",
        "The floor of a tile, or `null` outside the map.",
    ),
    (
        "get_ore",
        "The ore or other overlay of a tile, `@air` if there is none, or `null` outside the map.",
    ),
    (
        "get_building",
        "The building on a tile, or `null` if there is none.",
    ),
    (
        "set_block",
        "Puts a block of a team on a tile; `@air` removes what is there. The rotation goes from 0, right, to 3, down.",
    ),
    ("set_floor", "Changes the floor of a tile."),
    ("set_ore", "Changes the ore of a tile; `@air` removes it."),
    (
        "spawn_unit",
        "Makes a unit and gives it, or `null` if the team can have no more of that type. With `effect`, it appears as a wave does.",
    ),
    (
        "spawn_bullet",
        "Shoots what a unit type or turret shoots. `ammo` is the number of the unit's weapon, or the item or liquid in the turret. `speed` and `life` multiply the bullet's own; a `damage` of -1 keeps it.",
    ),
    ("apply_status", "Gives a unit a status effect for a time."),
    ("clear_status", "Ends a status effect of a unit."),
    ("weather_active", "Whether it is that weather now."),
    ("set_weather", "Starts or ends a weather."),
    (
        "spawn_wave",
        "Makes the current wave's units at a position. The wave's number stays.",
    ),
    ("next_wave", "Skips to the next wave, as the button does."),
    ("set_rule", "Changes a rule of the game that is a number."),
    ("switch_rule", "Switches a rule of the game on or off."),
    (
        "set_team_rule",
        "Changes a rule of one team, most of them a multiplier.",
    ),
    ("set_map_area", "Limits the map to a rectangle."),
    ("ban", "Forbids a block or a type of unit."),
    ("unban", "Allows a block or a type of unit again."),
    (
        "show_message",
        "Shows a text to every player, once no other message is in the way.",
    ),
    (
        "try_show_message",
        "Shows a text to every player, unless another message is in the way. Whether it did.",
    ),
    (
        "print_locale",
        "Adds a text of the map's locale bundle to the text buffer, in the player's language. It can be a part of a text, as in `f\"{print_locale(NAME)}!\"`.",
    ),
    (
        "pan_camera",
        "Takes the players' cameras and moves them to a position. A `speed` of 1 is at once.",
    ),
    (
        "zoom_camera",
        "Takes the players' cameras and zooms them, from 0, far, to 1, near.",
    ),
    ("shake_camera", "Shakes the players' screens."),
    ("end_cutscene", "Gives the cameras back to the players."),
    ("cutscene_active", "Whether a cutscene holds the camera."),
    ("show_hud", "Shows or hides the players' interface."),
    ("hud_shown", "Whether the players' interface is shown."),
    (
        "show_effect",
        "Shows an effect. `size` is its rotation instead for those that have one, as in `EffectKind::ShootBig`; `color` is packed, as by `pack_color`.",
    ),
    ("show_block_fall", "Shows a block falling onto a position."),
    (
        "explode",
        "Hurts what is within `radius` tiles, at most 100, except the team's own. `pierce` ignores armor.",
    ),
    (
        "set_rate",
        "Sets how many instructions this processor runs in a tick, at most 1,000.",
    ),
    (
        "fetch_unit",
        "A team's unit by its index from 0, or `null` past the last.",
    ),
    (
        "fetch_unit_of",
        "A team's unit of a type by its index from 0, or `null` past the last.",
    ),
    (
        "fetch_player",
        "The unit of a team's player by index from 0, or `null` past the last.",
    ),
    (
        "fetch_core",
        "A team's core by its index from 0, or `null` past the last.",
    ),
    (
        "fetch_building",
        "A team's building by its index from 0, or `null` past the last.",
    ),
    (
        "fetch_building_of",
        "A team's building of a block by its index from 0, or `null` past the last.",
    ),
    ("count_units", "How many units a team has."),
    ("count_units_of", "How many units of a type a team has."),
    ("count_players", "How many players a team has."),
    ("count_cores", "How many cores a team has."),
    ("count_buildings", "How many buildings a team has."),
    (
        "count_buildings_of",
        "How many buildings of a block a team has.",
    ),
    (
        "units_of",
        "What a `for` loop goes over: a team's units, or only those of a type.",
    ),
    (
        "players_of",
        "What a `for` loop goes over: the units of a team's players.",
    ),
    ("cores_of", "What a `for` loop goes over: a team's cores."),
    (
        "buildings_of",
        "What a `for` loop goes over: a team's buildings, or only those of a block.",
    ),
    (
        "find_units",
        "Finds a team's units in a circle, or every team's with `null`. A `for` loop goes over them; elsewhere it gives how many there are.",
    ),
    (
        "find_units_in",
        "Finds a team's units in a rectangle from its lower left corner, or every team's with `null`. A `for` loop goes over them; elsewhere it gives how many there are.",
    ),
    (
        "find_buildings",
        "Finds a team's buildings in a circle, or every team's with `null`. A `for` loop goes over them; elsewhere it gives how many there are.",
    ),
    (
        "find_buildings_in",
        "Finds a team's buildings in a rectangle from its lower left corner, or every team's with `null`. A `for` loop goes over them; elsewhere it gives how many there are.",
    ),
    (
        "get_flag",
        "Whether a flag of the map is set. Objectives and other world processors see the same flags.",
    ),
    ("set_flag", "Sets or clears a flag of the map."),
    (
        "Building.set_prop",
        "Changes a property of a building: `@health`, `@team` or `@totalPower`, or the amount it holds of an item or liquid.",
    ),
    (
        "Unit.set_prop",
        "Changes a property of a unit, bound or not, such as `@health`, `@x` or `@team`, the amount it holds of an item, or with `@payloadType` what it carries.",
    ),
    (
        "play_sound",
        "Plays a sound for every player. A `pan` of -1 is left, 1 right.",
    ),
    ("play_sound_at", "Plays a sound at a position."),
    (
        "play_music",
        "Plays a music of the game or the map, in place of what plays now.",
    ),
    ("stop_music", "Stops the music."),
    (
        "sync",
        "Sends an exposed variable's value to every player's game, at most 20 times a second. A world processor runs in each, and some of what it reads differs.",
    ),
    (
        "send_to_clients",
        "Sends a value to the players' games, for a mod to receive.",
    ),
    (
        "Marker.new",
        "Makes a marker on the map with the number `id`, in place of the one that had it.",
    ),
    (
        "Marker.get",
        "The marker with the number `id`, which was made before or by another processor.",
    ),
    ("Marker.remove", "Removes a marker."),
    ("Marker.set_position", "Moves a marker."),
    ("Marker.set_end", "Moves the second end of a line marker."),
    ("Marker.set_text", "Changes a marker's text."),
    (
        "Marker.set_locale",
        "Makes a marker's text the one of the map's locale bundle that has this name, in each player's language.",
    ),
    (
        "Marker.set_color",
        "Changes a marker's color, packed as by `pack_color`.",
    ),
    ("Marker.set_radius", "Changes a marker's radius."),
    (
        "Marker.set_stroke",
        "Changes how thick a marker's lines are.",
    ),
    (
        "Marker.set_outline",
        "Whether a line marker has an outline.",
    ),
    ("Marker.set_rotation", "Turns a marker, in degrees."),
    ("Marker.set_shape", "Changes the polygon of a shape marker."),
    (
        "Marker.set_arc",
        "Draws only part of a shape marker, between two angles.",
    ),
    (
        "Marker.set_font_size",
        "Changes the size of a marker's text.",
    ),
    (
        "Marker.set_text_height",
        "Changes how far above its position a marker's text is.",
    ),
    (
        "Marker.set_text_align",
        "Changes which part of a marker's text is at its position.",
    ),
    (
        "Marker.set_line_align",
        "Changes how the lines of a marker's text are aligned.",
    ),
    (
        "Marker.set_label",
        "Whether a marker's text has a background and an outline.",
    ),
    (
        "Marker.set_texture",
        "Changes the image of a texture or quad marker: content, or a name.",
    ),
    ("Marker.set_size", "Changes the size of a texture marker."),
    (
        "Marker.set_layer",
        "Changes what a marker is drawn above and below.",
    ),
    ("Marker.show", "Whether a marker is drawn in the world."),
    (
        "Marker.show_on_minimap",
        "Whether a marker is drawn on the minimap.",
    ),
    (
        "Marker.set_light",
        "Whether a marker gives light, on a map with lighting.",
    ),
    (
        "Marker.set_autoscale",
        "Whether a marker keeps its size on the screen when a player zooms.",
    ),
    (
        "Marker.set_quad_position",
        "Moves a corner, from 0 to 3, of a quad marker.",
    ),
    (
        "Marker.set_quad_texture",
        "Which point of the image, from 0 to 1, a corner of a quad marker shows.",
    ),
    (
        "Marker.set_quad_color",
        "Changes the color of a corner of a quad marker.",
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
    (
        "clientTeam",
        "The id of the team of the player whose game this is. Only for world processors.",
    ),
    (
        "server",
        "Whether this is the server, or a game without others. Only for world processors.",
    ),
    (
        "client",
        "Whether this is the game of a player on a server. Only for world processors.",
    ),
    (
        "clientMobile",
        "Whether the player is on a phone or a tablet. Only for world processors.",
    ),
    (
        "clientMusicPlaying",
        "Whether music plays. Only for world processors.",
    ),
    (
        "clientLocale",
        "The player's language, such as `\"en\"`. Only for world processors.",
    ),
    (
        "clientName",
        "The player's name. Only for world processors.",
    ),
    (
        "clientCurrentMusic",
        "The name of the music that plays, or `null`. Only for world processors.",
    ),
    (
        "clientUnit",
        "The player's unit. Only for world processors.",
    ),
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
    ("pingText", "Text of a unit's player's ping, or `null`."),
    ("bulletTime", "Ticks that a bullet has lived."),
    ("bulletLifetime", "Ticks that a bullet lives in all."),
    (
        "cameraX",
        "X position of the camera of a unit's player. World processors only.",
    ),
    (
        "cameraY",
        "Y position of the camera of a unit's player. World processors only.",
    ),
    (
        "cameraWidth",
        "Width of the view of a unit's player. World processors only.",
    ),
    (
        "cameraHeight",
        "Height of the view of a unit's player. World processors only.",
    ),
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
    ("for", "for ${1:i} in ${2:0..10} {\n    $0\n}"),
    ("func", "func ${1:name}($2) {\n    $0\n}"),
    ("if", "if ${1:condition} {\n    $0\n}"),
    ("loop", "loop {\n    $0\n}"),
    ("match", "match ${1:value} {\n    $0\n}"),
    ("overload", "overload func ${1:name}(self$2) {\n    $0\n}"),
    (
        "operator",
        "operator ${1:+}(&self, ${2:other}: &Self) -> Self {\n    $0\n}",
    ),
    ("release", "release {\n    $0\n}"),
    ("repeat", "repeat {\n    $0\n} until ${1:condition};"),
    ("step", "step ${1:2} {\n    $0\n}"),
    ("struct", "struct ${1:Name} {\n    $0\n}"),
    ("draw", "draw ${1:display1} as ${2:d} {\n    $0\n}"),
    ("ubind", "ubind ${1:@poly} as ${2:u} {\n    $0\n}"),
    ("unsafe", "unsafe {\n    $0\n}"),
    ("while", "while ${1:condition} {\n    $0\n}"),
];

/// How to use some of the functions, methods and types. Each is a whole program, and prints
/// what a comment after a `print` says; a test runs them.
pub const EXAMPLES: Table = &[
    (
        "print",
        r#"link message = message1;
print("Links: ", @links, "\n");
message.print_flush();"#,
    ),
    (
        "number",
        r#"enum Mode { Idle, Busy }
print(number(Mode::Busy)); // 1"#,
    ),
    (
        "copy",
        r#"let a = [1, 2];
let mut b = copy(&a);
b[0] = 5;
print(a[0]); // 1"#,
    ),
    ("rand", r#"let die = floor(rand(6)) + 1; // from 1 to 6"#),
    ("angle", r#"print(angle(0, 1)); // 90"#),
    ("hypot", r#"print(hypot(3, 4)); // 5"#),
    ("angle_diff", r#"print(angle_diff(350, 10)); // 20"#),
    ("log_base", r#"print(log_base(8, 2)); // 3"#),
    ("sin", r#"print(sin(90)); // 1"#),
    (
        "get_link",
        r#"let first = get_link(0);
if first != null { print(first.sensor(@type)); }"#,
    ),
    (
        "links",
        r#"for b in links() {
    if b.sensor(@type) == @conveyor { b.set_enabled(true); }
}"#,
    ),
    (
        "units_of",
        r#"processors { main: world }
for u in units_of(@crux, @dagger) {
    u.set_prop(@health, 100);
}"#,
    ),
    (
        "find_units",
        r#"processors { main: world }
for u in find_units(@crux, 50, 50, 10) {
    apply_status(u, @status-burning, 3);
}"#,
    ),
    (
        "find_buildings",
        r#"processors { main: world }
for b in find_buildings(@sharded, 50, 50, 10) {
    b.set_prop(@health, 100);
}"#,
    ),
    (
        "show_message",
        r#"processors { main: world }
show_message(MessageKind::Announce, f"Wave {@waveNumber}", 3);"#,
    ),
    (
        "Marker.new",
        r#"processors { main: world }
let goal = Marker::new(MarkerKind::ShapeText, 1, 50, 50);
goal.set_text("Build here");
goal.set_radius(4);"#,
    ),
    ("wait", r#"wait(0.5); // half a second"#),
    (
        "lookup_item",
        r#"link vault = vault1;
for i in 0..@itemCount {
    print(lookup_item(i), " ", vault.sensor(lookup_item(i)), "\n");
}"#,
    ),
    (
        "pack_color",
        r#"link illuminator = illuminator1;
illuminator.set_color(pack_color(1, 0, 0, 1)); // red"#,
    ),
    (
        "unpack_color",
        r#"link illuminator = illuminator1;
let color = unpack_color(illuminator.sensor(@color));
print(color.r);"#,
    ),
    (
        "Canvas.rect",
        r#"link display = display1;
draw display as d {
    d.clear(0, 0, 0);
    d.color(255, 0, 0, 255);
    d.rect(10, 10, 60, 40);
}"#,
    ),
    (
        "Canvas.poly",
        r#"link display = display1;
draw display as d {
    d.poly(40, 40, 6, 30, 0); // a hexagon
}"#,
    ),
    (
        "Canvas.print",
        r#"link display = display1;
draw display as d {
    d.print(40, 40, f"Links: {@links}", TextAlign::Center);
}"#,
    ),
    (
        "Canvas.flush",
        r#"link display = display1;
draw display as d {
    for x in 0..80 {
        for y in 0..80 step 8 { d.rect(x, y, 1, 4); }
        d.flush();
    }
}"#,
    ),
    (
        "Building.sensor",
        r#"link vault = vault1;
let copper = vault.sensor(@copper);
let health = vault.sensor(@health);"#,
    ),
    (
        "Building.print_flush",
        r#"link message = message1;
print("Hello");
message.print_flush();"#,
    ),
    (
        "Building.set_enabled",
        r#"link conveyor = conveyor1;
link vault = vault1;
conveyor.set_enabled(vault.sensor(@copper) < 500);"#,
    ),
    (
        "Building.aim_unit",
        r#"link ripple = ripple1;
let enemy = ripple.radar(UnitFilter::Enemy, UnitFilter::Ground, UnitFilter::Any, Pick::Nearest);
ripple.aim_unit(enemy, enemy != null);"#,
    ),
    (
        "Building.configure",
        r#"link sorter = sorter1;
sorter.configure(@titanium);"#,
    ),
    (
        "Building.read",
        r#"link cell = cell1;
let runs = cell.read(0);
cell.write(0, runs + 1);"#,
    ),
    (
        "Building.write",
        r#"link cell = cell1;
let runs = cell.read(0);
cell.write(0, runs + 1);"#,
    ),
    (
        "Building.radar",
        r#"link ripple = ripple1;
let enemy = ripple.radar(UnitFilter::Enemy, UnitFilter::Ground, UnitFilter::Any, Pick::Nearest);
if enemy != null { print(enemy.sensor(@health)); }"#,
    ),
    (
        "Unit.sensor",
        r#"ubind @poly as u {
    if u.sensor(@health) < 100 { u.move(@thisx, @thisy); }
}"#,
    ),
    (
        "Unit.move",
        r#"ubind @poly as u { u.move(@thisx, @thisy); }"#,
    ),
    (
        "Unit.approach",
        r#"ubind @poly as u { u.approach(@thisx, @thisy, 5); }"#,
    ),
    (
        "Unit.take_item",
        r#"link vault = vault1;
ubind @mega as u {
    if u.within(vault.sensor(@x), vault.sensor(@y), 5) { u.take_item(vault, @copper, 20); }
}"#,
    ),
    (
        "Unit.drop_item",
        r#"link vault = vault1;
ubind @mega as u {
    if u.within(vault.sensor(@x), vault.sensor(@y), 5) { u.drop_item(vault, 20); }
}"#,
    ),
    (
        "Unit.mine",
        r#"ubind @mono as u {
    let ore = u.locate_ore(@copper);
    if ore.found {
        u.approach(ore.x, ore.y, 2);
        u.mine(ore.x, ore.y);
    }
}"#,
    ),
    (
        "Unit.set_flag",
        r#"ubind @flare as u {
    if u.sensor(@flag) == 0 { u.set_flag(7); }
}"#,
    ),
    (
        "Unit.within",
        r#"ubind @poly as u {
    if not u.within(@thisx, @thisy, 5) { u.move(@thisx, @thisy); }
}"#,
    ),
    (
        "Unit.locate_building",
        r#"ubind @poly as u {
    let core = u.locate_building(BlockGroup::Core, false);
    if core.found { u.move(core.x, core.y); }
}"#,
    ),
    (
        "Unit.locate_ore",
        r#"ubind @mono as u {
    let ore = u.locate_ore(@copper);
    if ore.found { u.move(ore.x, ore.y); }
}"#,
    ),
    (
        "Unit.build",
        r#"ubind @poly as u { u.build(@thisx + 2, @thisy, @router, 0); }"#,
    ),
    (
        "Array",
        r#"let costs = [5, 7, 11];
let mut seen: Array<bool, 8> = [false; 8];
print(costs[1], " ", costs.len); // 7 3"#,
    ),
    (
        "Vec",
        r#"let mut found: Vec<number, 16> = Vec::new();
found.push(3);
print(found[0], " ", found.len); // 3 1"#,
    ),
    (
        "Map",
        r#"let mut stock: Map<Item, number, 8> = Map::new();
stock.set(@copper, 5);
print(stock.get_or(@copper, 0)); // 5"#,
    ),
    (
        "Option",
        r#"let best = Option::Some(4);
if let Option::Some(x) = best { print(x); } // 4"#,
    ),
    (
        "Result",
        r#"func half(x: number) -> Result<number, str> {
    if x % 2 == 0 { Result::Ok(x / 2) } else { Result::Err("odd") }
}
match half(3) {
    Result::Ok(x) => print(x),
    Result::Err(why) => print(why), // odd
}"#,
    ),
    ("Range", r#"for i in 0..3 { print(i); } // 012"#),
    (
        "Spot",
        r#"ubind @mono as u {
    let ore = u.locate_ore(@copper);
    if ore.found { u.move(ore.x, ore.y); }
}"#,
    ),
];

/// The keywords, the form of each and what it does.
pub const KEYWORDS: &[(&str, &str, &str)] = &[
    (
        "and",
        "a and b",
        "True if both are. The right side runs only if the left is true.",
    ),
    (
        "as",
        "ubind @poly as u { … }",
        "Names the unit that a `ubind` block binds, or gives an imported module another name.",
    ),
    (
        "break",
        "break;",
        "Leaves the loop. `break x;` makes `x` the value of a `loop`, and `break outer;` leaves the loop with that label.",
    ),
    (
        "const",
        "const NAME = value;",
        "A value known when the program is compiled, which every function sees. It costs nothing to use.",
    ),
    (
        "continue",
        "continue;",
        "Goes on with the next run of the loop.",
    ),
    (
        "else",
        "if condition { … } else { … }",
        "What runs otherwise: when the condition is false, a pattern doesn't match, or `ubind` finds no unit.",
    ),
    (
        "enum",
        "enum Mode { Idle, Busy(number) }",
        "A type that is one of several variants, which may hold values. `match` tells them apart.",
    ),
    (
        "export",
        "export func name() { … }",
        "Lets programs that import this file use the declaration.",
    ),
    ("false", "false", "The `bool` that isn't true."),
    (
        "for",
        "for i in 0..10 { … }",
        "Runs the block for each number of a range, or each element of an array. `0..10` ends at 9, `0..=10` at 10.",
    ),
    (
        "func",
        "func name(x: number) -> number { … }",
        "Declares a function. Its last expression without a `;` is the result.",
    ),
    (
        "if",
        "if condition { … } else { … }",
        "Runs a block if a `bool` is true. It can be a value: `let x = if a { 1 } else { 2 };`.",
    ),
    (
        "impl",
        "impl Type { … }",
        "Gives a type functions and constants: `func size(&self)` is called as `x.size()`.",
    ),
    (
        "import",
        "import lib/shapes;",
        "Makes what another file exports available as `shapes::name`.",
    ),
    (
        "in",
        "for i in 0..10 { … }",
        "What a `for` goes through: a range, an array, or a type with `next`.",
    ),
    (
        "let",
        "let x = value;",
        "Declares a variable. Write `let mut` for one that changes.",
    ),
    (
        "match",
        "match value { 1 => { … } _ => { … } }",
        "Runs the arm of the first pattern that fits. The arms must cover every value, and `_` fits any.",
    ),
    (
        "mut",
        "let mut x = 0;",
        "Lets a variable change, or, in `&mut x`, a function change it.",
    ),
    ("not", "not a", "True if `a` is false."),
    (
        "null",
        "null",
        "No unit, building or other content. Compare with it: `if u != null { … }`.",
    ),
    (
        "or",
        "a or b",
        "True if one of them is. The right side runs only if the left is false.",
    ),
    (
        "repeat",
        "repeat { … } until condition;",
        "Runs the block once, then again until the condition is true.",
    ),
    (
        "return",
        "return value;",
        "Leaves the function, with its result if it has one.",
    ),
    (
        "struct",
        "struct Point { x: number, y: number }",
        "A type with named fields: `Point { x: 1, y: 2 }` makes one.",
    ),
    ("true", "true", "The `bool` that isn't false."),
    (
        "ubind",
        "ubind @poly as u { … } else { … }",
        "Binds the next unit of a type and runs the block, where `u` can be commanded. `else` runs if there is none.",
    ),
    (
        "unsafe",
        "unsafe { … }",
        "Leaves out the checks that indices are in range, which is faster. With an index that isn't, anything may happen.",
    ),
    (
        "until",
        "repeat { … } until condition;",
        "Ends a `repeat` once the condition is true.",
    ),
    (
        "while",
        "while condition { … }",
        "Runs the block as long as the condition is true.",
    ),
    (
        "loop",
        "loop { … }",
        "Runs the block again and again, until `break`.",
    ),
    (
        "draw",
        "draw display1 as d { … }",
        "Draws on a display: `d` has what can be drawn, and the end of the block shows it.",
    ),
    (
        "operator",
        "operator +(&self, other: &Self) -> Self { … }",
        "In an `impl` block, what an operator does with values of the type: `a + b`. Without `self`, the type is on the right.",
    ),
    (
        "overload",
        "overload func name(self) { … }",
        "In an `impl` block, another version of a function that the type has already. A call takes the version added last that takes its arguments.",
    ),
    ("type", "type Name = number;", "Another name for a type."),
    (
        "trait",
        "trait Shape { func area(&self) -> number; }",
        "Functions that a type must have, so that generic functions can call them.",
    ),
    (
        "link",
        "link name = message1;",
        "Gives a linked block a name of your own.",
    ),
    (
        "expose",
        "expose name: number;",
        "A variable that other processors can read and write, through `remote`.",
    ),
    (
        "remote",
        "remote worker = processor1 { job: number }",
        "Another processor, with the variables that its program exposes: `worker.job`.",
    ),
    (
        "processors",
        "processors { main: logic, processor1: logic }",
        "Which processors the program runs on. With several, the compiler shares out the work.",
    ),
    (
        "step",
        "for i in 0..10 step 2 { … }",
        "How much a `for` adds each time. It counts down with a number below 0.",
    ),
    (
        "release",
        "ubind @poly as u release { … }",
        "Gives the unit back to the game when the block ends.",
    ),
];
