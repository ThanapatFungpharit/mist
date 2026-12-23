//! Sets of small numbers, such as the ids of an arena's items.

/// A set of numbers, one bit each. Iterates in increasing order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BitSet {
    words: Vec<u64>,
}

impl BitSet {
    pub fn new() -> Self {
        BitSet::default()
    }

    /// An empty set with room for the numbers below `size`.
    pub fn with_capacity(size: usize) -> Self {
        BitSet {
            words: Vec::with_capacity(size.div_ceil(64)),
        }
    }

    pub fn contains(&self, n: usize) -> bool {
        self.words
            .get(n / 64)
            .is_some_and(|w| w >> (n % 64) & 1 == 1)
    }

    /// Whether it wasn't there yet.
    pub fn insert(&mut self, n: usize) -> bool {
        if n / 64 >= self.words.len() {
            self.words.resize(n / 64 + 1, 0);
        }
        let word = &mut self.words[n / 64];
        let old = *word;
        *word |= 1 << (n % 64);
        *word != old
    }

    /// Whether it was there.
    pub fn remove(&mut self, n: usize) -> bool {
        let Some(word) = self.words.get_mut(n / 64) else {
            return false;
        };
        let old = *word;
        *word &= !(1 << (n % 64));
        let changed = *word != old;
        self.trim();
        changed
    }

    pub fn clear(&mut self) {
        self.words.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn len(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// Adds every number of `other`. Whether that changed the set.
    pub fn union_with(&mut self, other: &BitSet) -> bool {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        let mut changed = false;
        for (w, &o) in self.words.iter_mut().zip(&other.words) {
            changed |= o & !*w != 0;
            *w |= o;
        }
        changed
    }

    /// Keeps only the numbers `other` has too.
    pub fn intersect_with(&mut self, other: &BitSet) {
        self.words.truncate(other.words.len());
        for (w, &o) in self.words.iter_mut().zip(&other.words) {
            *w &= o;
        }
        self.trim();
    }

    /// Drops the numbers that `other` has.
    pub fn subtract(&mut self, other: &BitSet) {
        for (w, &o) in self.words.iter_mut().zip(&other.words) {
            *w &= !o;
        }
        self.trim();
    }

    pub fn is_subset(&self, other: &BitSet) -> bool {
        self.words.len() <= other.words.len()
            && self
                .words
                .iter()
                .zip(&other.words)
                .all(|(w, o)| w & !o == 0)
    }

    pub fn is_disjoint(&self, other: &BitSet) -> bool {
        self.words.iter().zip(&other.words).all(|(w, o)| w & o == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(k, &word)| {
            let mut left = word;
            std::iter::from_fn(move || {
                (left != 0).then(|| {
                    let bit = left.trailing_zeros() as usize;
                    left &= left - 1;
                    k * 64 + bit
                })
            })
        })
    }

    /// No zero word at the end: equal sets are equal words.
    fn trim(&mut self) {
        while self.words.last() == Some(&0) {
            self.words.pop();
        }
    }
}

impl Extend<usize> for BitSet {
    fn extend<I: IntoIterator<Item = usize>>(&mut self, items: I) {
        for n in items {
            self.insert(n);
        }
    }
}

impl FromIterator<usize> for BitSet {
    fn from_iter<I: IntoIterator<Item = usize>>(items: I) -> Self {
        let mut set = BitSet::new();
        set.extend(items);
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behaves_as_a_set() {
        let mut a: BitSet = [1, 64, 200].into_iter().collect();
        let b: BitSet = [1, 65].into_iter().collect();
        assert!(!a.insert(64) && a.insert(3));
        assert_eq!(a.iter().collect::<Vec<_>>(), [1, 3, 64, 200]);
        assert_eq!(a.len(), 4);
        assert!(a.remove(200) && !a.remove(200) && !a.contains(200));
        assert_eq!(a, [64, 3, 1].into_iter().collect());

        let mut both = a.clone();
        both.intersect_with(&b);
        assert_eq!(both, [1].into_iter().collect());
        assert!(both.is_subset(&a) && !a.is_subset(&b));
        let mut either = a.clone();
        assert!(either.union_with(&b) && !either.union_with(&a));
        either.subtract(&a);
        assert_eq!(either, [65].into_iter().collect());
        assert!(either.is_disjoint(&a));
        either.remove(65);
        assert!(either.is_empty() && either == BitSet::new());
    }
}
