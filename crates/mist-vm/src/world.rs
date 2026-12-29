//! A stand-in for the game world, shared by the reference interpreter and the
//! MLOG emulator (MINDUSTRY.md §5.1).
//!
//! It runs the MLOG instructions that touch the world, given as tokens. An
//! instruction that changes the world is logged, with the values of its
//! operands; one that reads it gives a stand-in made from its operands.
//! Memory blocks hold any value, and processors hold variables by name.

use std::cell::RefCell;
use std::rc::Rc;

use mist::content::Content;
use mist::intern::Name;
use mist::mlog::Value;
use mist::mlog::text::draw_operands;
use mist::semantics::Type;
use mist::semantics::catalog::{CONSTANTS, TEAMS, content_properties, property};
use rustc_hash::{FxHashMap, FxHashSet};

/// Another processor, whose variables `read` and `write` reach by name.
pub trait Processor {
    fn read(&self, name: Name) -> Value;
    fn write(&mut self, name: Name, value: Value);
}

/// A processor that only holds what is written to it.
impl Processor for FxHashMap<Name, Value> {
    fn read(&self, name: Name) -> Value {
        self.get(&name).copied().unwrap_or_default()
    }

    fn write(&mut self, name: Name, value: Value) {
        self.insert(name, value);
    }
}

pub struct World {
    /// The unit bound to the processor: `@unit`.
    pub bound: Value,
    pub log: Vec<String>,
    pub memory: FxHashMap<Name, Vec<Value>>,
    /// Other processors, by block name.
    pub processors: FxHashMap<Name, Rc<RefCell<dyn Processor>>>,
    /// How many blocks are linked: `getlink` past them is `null`.
    pub links: usize,
    /// When off, `ubind` of a unit type binds `null`, as when no unit of that
    /// type exists (`LExecutor.UnitBindI`).
    pub units_exist: bool,
    /// When set, such as `@conveyor`, every building is that block, unless a
    /// `build` replaced it: so tests take a program's paths for one kind of
    /// block.
    pub block: Option<Name>,
    /// Blocks built, by position, while `block` is set.
    built: FxHashMap<(String, String), Value>,
    /// The log's length after the last `wait`, and its total seconds.
    waited: Option<(usize, f64)>,
    /// The flags of the map that are set (MINDUSTRY.md W10).
    flags: FxHashSet<Name>,
    /// What the last `query` looked for.
    found: Name,
}

pub(crate) fn object(text: impl Into<String>) -> Value {
    Value::Object(Name::new(text.into()))
}

/// The block a building value stands for: `<cell1>` is `cell1`.
pub fn block_name(x: Value) -> Option<Name> {
    let text = x.object()?.as_str();
    let name = text.strip_prefix('<')?.strip_suffix('>')?;
    Some(Name::new(name))
}

/// `lookup team`: the team with an id, `null` past the last one.
pub fn team(id: Value) -> Value {
    match usize::try_from(id.integer()) {
        Ok(k) if k < TEAMS.len() => object(format!("@{}", TEAMS[k])),
        Ok(k) if k < 256 => object(format!("@team#{k}")),
        _ => Value::Null,
    }
}

fn team_id(name: &str) -> Option<usize> {
    if let Some(number) = name.strip_prefix("@team#") {
        return number.parse().ok();
    }
    TEAMS.iter().position(|t| name.strip_prefix('@') == Some(t))
}

/// The `lookup` index of content (`getLogicId`), such as `@copper`.
pub(crate) fn content_id(thing: Name, content: &Content) -> Option<Value> {
    let name = Name::new(thing.as_str().strip_prefix('@')?);
    let index = (content.values()).find_map(|names| names.iter().position(|n| *n == name))?;
    Some(Value::Number(index as f64))
}

/// `lookup`: the content of a category with an index, or `null`.
pub(crate) fn lookup(category: &str, index: Value, content: &Content) -> Value {
    if category == "team" {
        return team(index);
    }
    let names = content.get(&Name::new(category));
    usize::try_from(index.integer())
        .ok()
        .and_then(|k| names?.get(k))
        .map_or(Value::Null, |name| object(format!("@{name}")))
}

/// Whether the game senses `property` of the type of `thing`, content. Without
/// its type, of any.
fn has_property(thing: Name, property: &str) -> bool {
    let types = [
        Type::Item,
        Type::Liquid,
        Type::UnitType,
        Type::Block,
        Type::Team,
    ];
    match CONSTANTS.get(&thing[1..]) {
        Some(t) => content_properties(t).contains(&property),
        None => types
            .iter()
            .any(|t| content_properties(t).contains(&property)),
    }
}

impl Default for World {
    fn default() -> World {
        World {
            bound: object("<unit>"),
            log: Vec::new(),
            memory: FxHashMap::default(),
            processors: FxHashMap::default(),
            links: 16,
            units_exist: true,
            block: None,
            built: FxHashMap::default(),
            waited: None,
            flags: FxHashSet::default(),
            found: "unit".into(),
        }
    }
}

impl World {
    /// `sensor @type`: a stand-in's name without its number, or `block` for a
    /// building.
    fn type_of(&self, thing: Name) -> Result<Value, String> {
        let name = thing.trim_matches(['<', '>']);
        if let Some(place) = name.strip_prefix("building ") {
            let Some((x, y)) = place.split_once(' ') else {
                return Err(format!("no building is '{thing}'"));
            };
            return Ok(self.block_at(x, y));
        }
        Ok(match self.block {
            Some(block) if Value::Object(thing) != self.bound => Value::Object(block),
            _ => {
                let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
                object(format!("@{kind}"))
            }
        })
    }

    fn block_at(&self, x: &str, y: &str) -> Value {
        if let Some(built) = self.built.get(&(x.to_owned(), y.to_owned())) {
            return *built;
        }
        match self.block {
            Some(block) => Value::Object(block),
            None => object(format!("<block {x} {y}>")),
        }
    }

    fn cells(&mut self, block: Name) -> &mut Vec<Value> {
        let capacity = if block.starts_with("bank") { 512 } else { 64 };
        self.memory
            .entry(block)
            .or_insert_with(|| vec![Value::Number(0.0); capacity])
    }

    fn is_processor(&self, block: Name) -> bool {
        self.processors.contains_key(&block) || block.starts_with("processor")
    }

    fn read(&mut self, block: Name, address: Value) -> Value {
        if self.is_processor(block) {
            // A number gives what it links, which isn't modelled.
            return match (self.processors.get(&block), address) {
                (Some(processor), Value::Object(name)) => processor.borrow().read(name),
                _ => Value::Null,
            };
        }
        usize::try_from(address.integer())
            .ok()
            .and_then(|k| self.cells(block).get(k).copied())
            .unwrap_or_default()
    }

    fn write(&mut self, value: Value, block: Name, address: Value) {
        if self.is_processor(block) {
            // Only variables can be written.
            if let Value::Object(name) = address {
                self.processors
                    .entry(block)
                    .or_insert_with(|| Rc::new(RefCell::new(FxHashMap::default())))
                    .borrow_mut()
                    .write(name, value);
            }
            return;
        }
        let cell = usize::try_from(address.integer())
            .ok()
            .and_then(|k| self.cells(block).get_mut(k));
        if let Some(cell) = cell {
            // Memory keeps null and every other value (STORAGE.md §8.4).
            *cell = value;
        }
    }

    /// What was logged since the last time, for the log of another processor.
    pub(crate) fn take_log(&mut self) -> Vec<String> {
        self.waited = None;
        std::mem::take(&mut self.log)
    }

    /// Logs a `wait`. Waits with nothing logged between them are one wait of
    /// their total, a time of 0 or less counting as 0: merging them changes
    /// the time waited by less than a tick each (CODEGEN.md G10).
    pub(crate) fn wait(&mut self, seconds: f64) {
        let mut seconds = seconds.max(0.0);
        if let Some((at, before)) = self.waited
            && at == self.log.len()
        {
            seconds += before;
            self.log.pop();
        }
        self.log
            .push(format!("wait {}", Value::Number(seconds).show()));
        self.waited = Some((self.log.len(), seconds));
    }

    /// Runs one instruction that touches the world, given what its tokens
    /// hold. Returns what it writes to which variables. An error says why it
    /// can't run: it isn't such an instruction, or does what isn't modelled.
    pub fn execute(
        &mut self,
        t: &[Name],
        get: impl Fn(Name) -> Value,
    ) -> Result<Vec<(Name, Value)>, String> {
        let shown =
            |tokens: &[Name]| -> Vec<String> { tokens.iter().map(|x| get(*x).show()).collect() };
        let logged = |start: &[&str], tokens: &[Name]| -> String {
            let mut parts: Vec<String> = start.iter().map(|s| (*s).to_owned()).collect();
            parts.extend(shown(tokens));
            parts.join(" ")
        };
        // Numbers that the game reads with `LVar.num`: null is 0.
        let numbers = |tokens: &[Name]| -> String {
            let read = tokens.iter().map(|x| match get(*x) {
                Value::Null => "0".to_owned(),
                x => x.show(),
            });
            read.collect::<Vec<_>>().join(" ")
        };
        let has_unit = self.bound != Value::Null;
        let mut out = Vec::new();
        match (t[0].as_str(), t.get(1).map_or("", |x| x.as_str())) {
            ("ubind", _) => {
                let mut x = get(t[1]);
                if let Some(kind) = x.object().and_then(|x| x.as_str().strip_prefix('@')) {
                    // The next unit of that type, if there is one.
                    x = if self.units_exist {
                        object(format!("<{kind}>"))
                    } else {
                        Value::Null
                    };
                }
                self.bound = x;
            }
            ("ucontrol", "getBlock") => {
                // The block at a position: a stand-in made from it.
                if has_unit {
                    let (x, y) = (get(t[2]).show(), get(t[3]).show());
                    out.push((t[4], self.block_at(&x, &y)));
                    out.push((t[5], object(format!("<building {x} {y}>"))));
                    out.push((t[6], object("@stone")));
                }
            }
            ("ucontrol", "within") => {
                // With no unit, MLOG leaves the result as it was; code
                // generation sets it to 0 first (MINDUSTRY.md §5.4).
                if has_unit {
                    out.push((t[5], Value::Number(1.0)));
                }
            }
            ("ucontrol", action @ ("move" | "approach" | "pathfind" | "target" | "mine")) => {
                let unit = self.bound.show();
                self.log
                    .push(format!("ucontrol {action} {unit} {}", numbers(&t[2..])));
            }
            ("ucontrol", action) => {
                let line = logged(&["ucontrol", action, &self.bound.show()], &t[2..]);
                self.log.push(line);
                if action == "build" && has_unit && self.block.is_some() {
                    let at = (get(t[2]).show(), get(t[3]).show());
                    self.built.insert(at, get(t[4]));
                }
            }
            ("uradar", _) => {
                let found = if has_unit {
                    object(format!("<uradar {}>", self.bound.show()))
                } else {
                    Value::Null
                };
                out.push((t[t.len() - 1], found));
            }
            ("radar", _) => {
                let base = get(t[5]);
                let found = match (base, block_name(base)) {
                    (Value::Null, _) => Value::Null,
                    (_, Some(name)) => object(format!("<radar {name}>")),
                    (_, None) => object(format!("<radar {}>", base.show())),
                };
                out.push((t[t.len() - 1], found));
            }
            ("ulocate", find) => {
                // With no unit, only `found` is set (LExecutor.ULocateI).
                out.push((t[7], Value::Number(f64::from(u8::from(has_unit)))));
                if has_unit {
                    out.push((t[5], Value::Number(1.0)));
                    out.push((t[6], Value::Number(1.0)));
                    // For ore, what is built on it: nothing here.
                    let place = match find {
                        "ore" => Value::Null,
                        "building" => object(format!("<{}>", t[2])),
                        _ => object(format!("<{find}>")),
                    };
                    out.push((t[8], place));
                }
            }
            // How many the last `query` found.
            ("sensor", _) if t[2] == "@queries" => out.push((t[1], Value::Number(2.0))),
            ("sensor", _) => {
                let property = if t[3].starts_with('@') {
                    Some(t[3])
                } else {
                    get(t[3]).object()
                };
                let sensed = match property {
                    Some(property) => self.sense(get(t[2]), &property)?,
                    None => Value::Null,
                };
                out.push((t[1], sensed));
            }
            ("getlink", _) => {
                let k = get(t[2]).integer();
                let linked = usize::try_from(k).is_ok_and(|k| k < self.links);
                let link = object(format!("<link{k}>"));
                out.push((t[1], if linked { link } else { Value::Null }));
            }
            ("control", "shoot") => {
                let block = get(t[2]).show();
                self.log
                    .push(format!("control shoot {block} {}", numbers(&t[3..])));
            }
            ("control", action) => self.log.push(logged(&["control", action], &t[2..])),
            ("wait", _) => self.wait(get(t[1]).number()),
            ("printflush" | "drawflush", _) => self.log.push(logged(&[&t[0]], &t[1..])),
            ("draw", kind) => {
                let count = draw_operands(kind).unwrap_or(t.len());
                let read = &t[2..t.len().min(2 + count)];
                // A triangle with every corner at 0 draws nothing: so are the
                // declarations (CODEGEN.md G6).
                let nothing = |x: &Name| matches!(get(*x), Value::Null | Value::Number(0.0));
                if kind != "triangle" || !read.iter().all(nothing) {
                    self.log.push(logged(&["draw", kind], read));
                }
            }
            // A target that holds no building gives nothing
            // (`LExecutor.ReadI`).
            // What the last `query` found: two of them.
            ("read", _) if t[2] == "@queries" => {
                let i = get(t[3]).integer();
                let found = (0..2)
                    .contains(&i)
                    .then(|| object(format!("<{} {i}>", self.found)));
                out.push((t[1], found.unwrap_or_default()));
            }
            ("read", _) => {
                let value = match block_name(get(t[2])) {
                    Some(block) => self.read(block, get(t[3])),
                    None => Value::Null,
                };
                out.push((t[1], value));
            }
            ("write", _) => {
                if let Some(block) = block_name(get(t[2])) {
                    self.write(get(t[1]), block, get(t[3]));
                }
            }
            // World processors (MINDUSTRY.md W10): stand-ins for what they read,
            // and the log of what they do.
            ("getblock", layer) => {
                let (x, y) = (get(t[3]).show(), get(t[4]).show());
                let found = match layer {
                    "building" => object(format!("<building {x} {y}>")),
                    "block" => self.block_at(&x, &y),
                    _ => object("@stone"),
                };
                out.push((t[2], found));
            }
            ("fetch", kind) => {
                let given: Vec<String> = shown(&t[3..]);
                // Without a team, the result stays as it was.
                if get(t[3]) != Value::Null {
                    let found = if kind.ends_with("Count") {
                        Value::Number(2.0)
                    } else if usize::try_from(get(t[4]).integer()).is_ok_and(|i| i < 2) {
                        object(format!("<{kind} {}>", given.join(" ")))
                    } else {
                        Value::Null
                    };
                    out.push((t[2], found));
                }
            }
            ("spawn", _) => {
                let (kind, at) = (get(t[1]).show(), numbers(&t[2..5]));
                let rest = logged(&[], &[&t[5..6], &t[7..]].concat());
                self.log.push(format!("spawn {kind} {at} {rest}"));
                if get(t[1]) != Value::Null && get(t[5]) != Value::Null {
                    out.push((t[6], object("<spawned>")));
                }
            }
            ("weathersense", _) => out.push((t[1], Value::Number(1.0))),
            ("getflag", _) => {
                let flag = match get(t[2]) {
                    Value::Object(name) => {
                        Value::Number(f64::from(u8::from(self.flags.contains(&name))))
                    }
                    _ => Value::Null,
                };
                out.push((t[1], flag));
            }
            ("setflag", _) => {
                self.log.push(logged(&["setflag"], &t[1..]));
                if let Value::Object(name) = get(t[1]) {
                    if get(t[2]).number() == 0.0 {
                        self.flags.remove(&name);
                    } else {
                        self.flags.insert(name);
                    }
                }
            }
            ("message", kind) => {
                self.log.push(logged(&["message", kind], &t[2..3]));
                if t[3] != "@wait" {
                    out.push((t[3], Value::Number(1.0)));
                }
            }
            ("cutscene", "active" | "getHud") => out.push((t[2], Value::Number(1.0))),
            ("query", shape) => {
                self.log.push(logged(&["query", shape, &t[2]], &t[3..]));
                self.found = t[2];
            }
            (
                "setblock" | "setrule" | "cutscene" | "effect" | "status" | "playsound"
                | "makemarker" | "setmarker",
                kind,
            ) => self.log.push(logged(&[&t[0], kind], &t[2..])),
            (
                "bullet" | "weatherset" | "spawnwave" | "explosion" | "setrate" | "setprop"
                | "playmusic" | "sync" | "clientdata",
                _,
            ) => self.log.push(logged(&[&t[0]], &t[1..])),
            _ => return Err("the emulator doesn't model this instruction".to_owned()),
        }
        Ok(out)
    }

    fn sense(&self, thing: Value, wanted: &str) -> Result<Value, String> {
        let one = Value::Number(1.0);
        let Some(name) = thing.object() else {
            // Nothing to sense, null or a number, is dead (LExecutor.SenseI).
            return Ok(if wanted == "@dead" { one } else { Value::Null });
        };
        let is_content = name.starts_with('@');
        if !is_content && !name.starts_with('<') {
            // A string has a length and nothing else.
            return Ok(match wanted {
                "@size" | "@bufferSize" => Value::Number(name.chars().count() as f64),
                _ => Value::Null,
            });
        }
        let Some(plain) = wanted.strip_prefix('@') else {
            return Err(format!("'{wanted}' can't be sensed"));
        };
        Ok(match wanted {
            "@id" => match team_id(&name) {
                Some(id) => Value::Number(id as f64),
                // What `lookup` doesn't know, such as @air: the game's table
                // of ids starts as zeros (GlobalVars). The emulator finds the
                // ids of the rest. Only content has one.
                None if is_content || name.starts_with("<block ") => Value::Number(0.0),
                None => Value::Null,
            },
            "@name" if is_content => object(&name[1..]),
            _ if is_content => {
                // What a block costs, or a property: a stand-in.
                let is_cost = CONSTANTS.get(plain) == Some(&Type::Item)
                    && CONSTANTS.get(&name[1..]) == Some(&Type::Block);
                if is_cost || has_property(name, plain) {
                    one
                } else {
                    Value::Null
                }
            }
            "@dead" => Value::Number(0.0), // what exists is alive
            "@type" => self.type_of(name)?,
            "@config" | "@currentAmmoType" => object("@copper"),
            "@payloadType" => object("@dagger"),
            _ => match property(plain) {
                Some(Type::Item) => object("@copper"),
                // A name: null but for a player's unit (MINDUSTRY.md W3).
                Some(Type::Str) => Value::Null,
                // A number, a bool, a team's id (BuildingComp.sense), or an
                // amount of an item or liquid.
                Some(Type::Number | Type::Bool | Type::Team) | None => one,
                Some(Type::Building) => object(format!("<{plain}>")),
                Some(Type::Block) => object("@conveyor"),
                Some(other) => return Err(format!("no stand-in for a {other}")),
            },
        })
    }
}
