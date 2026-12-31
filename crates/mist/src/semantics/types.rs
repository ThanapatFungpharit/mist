//! Semantic types (SEMANTICS.md §2).

use std::fmt;
use std::sync::Arc;

use crate::syntax::tokens::Str;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Number,
    Bool,
    Str,
    /// `()`.
    Unit,
    Item,
    Liquid,
    UnitType,
    Block,
    Team,
    /// A status effect of units, such as `@status-wet` (MINDUSTRY.md W10).
    StatusEffect,
    Weather,
    Sound,
    /// `Unit`: a unit of the game.
    UnitRef,
    Building,
    /// What a `draw` block draws on (MINDUSTRY.md W12).
    Canvas,
    /// A marker on the map, which is its number (MINDUSTRY.md W11).
    Marker,
    /// The type of `null` alone (SEMANTICS.md S16).
    Null,
    /// The type of `@health` and the other properties `sensor` reads.
    Property,
    Array(Arc<Type>, u64),
    Ref {
        inner: Arc<Type>,
        mutable: bool,
    },
    Struct(Str),
    Enum(Str),
    /// A parameter that is a function: which one is part of its type (SEMANTICS.md
    /// S32).
    Closure(Str),
    /// The type of an expression that already produced an error. It is
    /// compatible with every type, so one mistake is reported once
    /// (SEMANTICS.md S15).
    Error,
    /// The type of code that never finishes normally (`return`, `break`,
    /// `continue`). It fits any expected type (SEMANTICS.md §3.3).
    Never,
    /// The type of an element reference, which only the intermediate
    /// representation has (IR.md I4).
    ElemRef,
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Type::Number => "number",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Unit => "()",
            Type::Item => "Item",
            Type::Liquid => "Liquid",
            Type::UnitType => "UnitType",
            Type::Block => "Block",
            Type::Team => "Team",
            Type::StatusEffect => "StatusEffect",
            Type::Weather => "Weather",
            Type::Sound => "Sound",
            Type::UnitRef => "Unit",
            Type::Building => "Building",
            Type::Canvas => "Canvas",
            Type::Marker => "Marker",
            Type::Null => "null",
            Type::Property => "Property",
            Type::Array(element, size) => return write!(f, "Array<{element}, {size}>"),
            Type::Ref { inner, mutable } => {
                return write!(f, "{}{inner}", if *mutable { "&mut " } else { "&" });
            }
            Type::Struct(name) | Type::Enum(name) | Type::Closure(name) => name,
            Type::Error => "{error}",
            Type::Never => "!",
            Type::ElemRef => "elemref",
        })
    }
}

/// The types with a name of their own in every program.
pub const BUILTIN_TYPES: [Type; 15] = [
    Type::Number,
    Type::Bool,
    Type::Str,
    Type::Item,
    Type::Liquid,
    Type::UnitType,
    Type::Block,
    Type::Team,
    Type::StatusEffect,
    Type::Weather,
    Type::Sound,
    Type::UnitRef,
    Type::Building,
    Type::Canvas,
    Type::Marker,
];

impl Type {
    pub fn builtin(name: &str) -> Option<Type> {
        BUILTIN_TYPES.into_iter().find(|t| t.to_string() == name)
    }

    pub fn is_content(&self) -> bool {
        matches!(
            self,
            Type::Item | Type::Liquid | Type::UnitType | Type::Block | Type::Team
        )
    }

    /// What has a constant for each value, such as `@copper` and `@rain`.
    pub fn is_named(&self) -> bool {
        self.is_content() || matches!(self, Type::StatusEffect | Type::Weather | Type::Sound)
    }

    /// What an exposed or remote variable can hold (MINDUSTRY.md W6).
    pub fn is_shared(&self) -> bool {
        self.is_named()
            || matches!(
                self,
                Type::Number | Type::Bool | Type::Str | Type::UnitRef | Type::Building
            )
    }

    /// Copy types are copied on use; structs and arrays move (SEMANTICS.md
    /// S12).
    pub fn is_copy(&self) -> bool {
        !matches!(self, Type::Struct(_) | Type::Array(..))
    }

    /// Types that `==` and `!=` accept (SEMANTICS.md S5).
    pub fn is_equatable(&self) -> bool {
        self.is_shared() || matches!(self, Type::Enum(_) | Type::Marker)
    }

    /// Types that hold `null` (SEMANTICS.md S19).
    pub fn is_nullable(&self) -> bool {
        self.is_named() || matches!(self, Type::UnitRef | Type::Building)
    }

    /// Error and never types fit any expected type.
    pub fn is_lenient(&self) -> bool {
        matches!(self, Type::Error | Type::Never)
    }

    /// The length of an array, or of the one a reference refers to: `a.len`
    /// (SEMANTICS.md S22).
    pub fn array_len(&self) -> Option<u64> {
        match self.referent() {
            Type::Array(_, size) => Some(*size),
            _ => None,
        }
    }

    /// What a reference refers to, and any other type itself.
    pub fn referent(&self) -> &Type {
        match self {
            Type::Ref { inner, .. } => inner,
            t => t,
        }
    }
}
