//! Interned text: the names and tokens of the back end.
//!
//! The same text is kept once for the life of the process, so a [`Name`] is
//! copied, compared and hashed as a pointer, from any thread.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{BuildHasher, Hash, Hasher};
use std::ops::Deref;
use std::sync::{LazyLock, Mutex, PoisonError};

use rustc_hash::{FxBuildHasher, FxHashSet};

const SHARDS: usize = 32;

/// The texts kept so far. Several sets, so that threads seldom wait for each
/// other.
static TEXTS: LazyLock<[Mutex<FxHashSet<&'static str>>; SHARDS]> =
    LazyLock::new(|| std::array::from_fn(|_| Mutex::default()));

#[derive(Clone, Copy)]
pub struct Name(&'static str);

impl Name {
    pub fn new<'a>(text: impl Into<Cow<'a, str>>) -> Name {
        let text = text.into();
        let shard = FxBuildHasher.hash_one(&*text) as usize >> 7 & (SHARDS - 1);
        let mut kept = TEXTS[shard].lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = kept.get(&*text) {
            return Name(known);
        }
        let text: &'static str = Box::leak(text.into_owned().into_boxed_str());
        kept.insert(text);
        Name(text)
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }
}

impl Default for Name {
    fn default() -> Name {
        static EMPTY: LazyLock<Name> = LazyLock::new(|| Name::new(""));
        *EMPTY
    }
}

impl Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        self.0
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for Name {}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.as_ptr().hash(state);
    }
}

/// By text, so that an order never depends on which name came first.
impl Ord for Name {
    fn cmp(&self, other: &Name) -> Ordering {
        if self == other {
            Ordering::Equal
        } else {
            self.0.cmp(other.0)
        }
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Name) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.0)
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Name {
        Name::new(text)
    }
}

impl From<String> for Name {
    fn from(text: String) -> Name {
        Name::new(text)
    }
}

#[cfg(test)]
mod tests {
    use super::Name;

    #[test]
    fn equal_texts_are_one_name() {
        let made = String::from("_v") + "12";
        assert_eq!(Name::new("_v12"), Name::new(made));
        assert_ne!(Name::new("_v12"), Name::new("_v1"));
        assert_eq!(Name::new(""), Name::default());
        assert!(Name::new("a") < Name::new("b"));
    }
}
