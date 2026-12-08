//! Sorted vector tables for the users and groups.
//!
//! A manager holds a few accounts and groups. A `BTreeMap` or `BTreeSet`
//! instantiates its node split, merge and rebalance code for each key and
//! value type, and allocates a node for 11 entries at the first insertion.
//! A sorted vector with binary search uses less flash and RAM at this size.
//! See [Core #1083](https://github.com/xila-project/core/issues/1083).

use alloc::vec::Vec;

/// Map sorted by key.
pub(super) struct Table<K, V>(Vec<(K, V)>);

impl<K: Ord + Copy, V> Table<K, V> {
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    fn position(&self, key: K) -> Result<usize, usize> {
        self.0.binary_search_by_key(&key, |&(entry, _)| entry)
    }

    pub(super) fn contains_key(&self, key: &K) -> bool {
        self.position(*key).is_ok()
    }

    pub(super) fn get(&self, key: &K) -> Option<&V> {
        let index = self.position(*key).ok()?;
        Some(&self.0[index].1)
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let index = self.position(*key).ok()?;
        Some(&mut self.0[index].1)
    }

    /// Add the entry, or replace the value of the entry with the same key and
    /// return the previous value.
    pub(super) fn insert(&mut self, key: K, value: V) -> Option<V> {
        match self.position(key) {
            Ok(index) => Some(core::mem::replace(&mut self.0[index].1, value)),
            Err(index) => {
                self.0.insert(index, (key, value));
                None
            }
        }
    }

    pub(super) fn remove(&mut self, key: &K) -> Option<V> {
        let index = self.position(*key).ok()?;
        Some(self.0.remove(index).1)
    }

    /// Iterate over the entries in ascending key order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.0.iter().map(|(key, value)| (key, value))
    }

    #[cfg(feature = "user_management")]
    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().map(|(_, value)| value)
    }

    /// Iterate over the values in ascending key order.
    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, value)| value)
    }
}

/// Set of keys in ascending order, without duplicates.
#[derive(Clone)]
pub(super) struct Set<K>(Vec<K>);

impl<K: Ord + Copy> Set<K> {
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    /// Build a set from keys in any order by binary-search insertion. This
    /// avoids linking `core::slice::sort` and its stack scratch buffer.
    pub(super) fn from_slice(keys: &[K]) -> Self {
        let mut set = Self(Vec::with_capacity(keys.len()));
        for &key in keys {
            set.insert(key);
        }
        set
    }

    pub(super) fn contains(&self, key: &K) -> bool {
        self.0.binary_search(key).is_ok()
    }

    /// Add a key. Nothing changes if the set already contains it.
    pub(super) fn insert(&mut self, key: K) {
        if let Err(index) = self.0.binary_search(&key) {
            self.0.insert(index, key);
        }
    }

    #[cfg(feature = "user_management")]
    pub(super) fn remove(&mut self, key: &K) {
        if let Ok(index) = self.0.binary_search(key) {
            self.0.remove(index);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Return the keys in ascending order.
    pub(super) fn into_vec(self) -> Vec<K> {
        self.0
    }
}
