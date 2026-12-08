//! [`VecMap`] and [`VecSet`]: ordered maps and sets kept as sorted vectors,
//! for small maps.
//!
//! They iterate in key order, as [`BTreeMap`](std::collections::BTreeMap)
//! and [`BTreeSet`](std::collections::BTreeSet) do, and have the part of
//! their API mln-rs uses. A `BTreeMap` is a lot of code for each key and
//! value type it is used with; these are a binary search over a slice and a
//! `Vec` insert or remove. The keys are a vector of their own, so the search
//! is one function for each key type, whatever the values. Insert and remove
//! move the entries after the position, so a map that grows large by inserts
//! in no particular order is still better off as a `BTreeMap`. An insert past
//! the last key is a push.

use std::borrow::Borrow;
use std::fmt;
use std::ops::Index;

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn vec_insert<T>(v: &mut Vec<T>, i: usize, item: T) {
    v.insert(i, item);
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn vec_remove<T>(v: &mut Vec<T>, i: usize) -> T {
    v.remove(i)
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn vec_remove_drop<T>(v: &mut Vec<T>, i: usize) {
    let _ = v.remove(i);
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn vec_search_or_insert<K: Ord>(keys: &mut Vec<K>, key: K) -> Result<usize, usize> {
    let res = search(keys, &key);
    if let Err(i) = res {
        vec_insert(keys, i, key);
    }
    res
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn vec_replace_or_insert<V>(values: &mut Vec<V>, pos: Result<usize, usize>, value: V) -> Option<V> {
    match pos {
        Ok(i) => Some(std::mem::replace(&mut values[i], value)),
        Err(i) => {
            vec_insert(values, i, value);
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
fn binary_search_idx(len: usize, cmp: &mut dyn FnMut(usize) -> std::cmp::Ordering) -> Result<usize, usize> {
    let mut size = len;
    let mut base = 0;
    while size > 1 {
        let half = size / 2;
        let mid = base + half;
        base = if cmp(mid) == std::cmp::Ordering::Greater { base } else { mid };
        size -= half;
    }
    if size == 0 {
        return Err(0);
    }
    match cmp(base) {
        std::cmp::Ordering::Equal => Ok(base),
        std::cmp::Ordering::Less => Err(base + 1),
        std::cmp::Ordering::Greater => Err(base),
    }
}

/// The position of `key` in the sorted `keys`, or where it would go.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn search<K: Borrow<Q>, Q: Ord + ?Sized>(keys: &[K], key: &Q) -> Result<usize, usize> {
    #[cfg(target_arch = "wasm32")]
    {
        binary_search_idx(keys.len(), &mut |i| keys[i].borrow().cmp(key))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // An insert past the last key is the common case of building a map in
        // order, so check that first.
        match keys.last() {
            None => return Err(0),
            Some(last) if last.borrow() < key => return Err(keys.len()),
            _ => {}
        }
        keys.binary_search_by(|k| k.borrow().cmp(key))
    }
}

/// An ordered map kept as sorted vectors of keys and of values (module docs).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct VecMap<K, V> {
    keys: Vec<K>,
    values: Vec<V>,
}

/// [`VecMap::iter`].
pub(crate) type Iter<'a, K, V> = std::iter::Zip<std::slice::Iter<'a, K>, std::slice::Iter<'a, V>>;
/// [`VecMap::iter_mut`].
pub(crate) type IterMut<'a, K, V> = std::iter::Zip<std::slice::Iter<'a, K>, std::slice::IterMut<'a, V>>;
/// [`VecMap::into_iter`].
pub type IntoIter<K, V> = std::iter::Zip<std::vec::IntoIter<K>, std::vec::IntoIter<V>>;

impl<K, V> Default for VecMap<K, V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for VecMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V> VecMap<K, V> {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        VecMap { keys: Vec::new(), values: Vec::new() }
    }

    #[must_use]
    pub(crate) fn from_sorted_unique(keys: Vec<K>, values: Vec<V>) -> Self {
        debug_assert_eq!(keys.len(), values.len());
        VecMap { keys, values }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn clear(&mut self) {
        self.keys.clear();
        self.values.clear();
    }

    pub fn iter(&self) -> Iter<'_, K, V> {
        self.keys.iter().zip(self.values.iter())
    }

    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        self.keys.iter().zip(self.values.iter_mut())
    }

    pub fn keys(&self) -> std::slice::Iter<'_, K> {
        self.keys.iter()
    }

    pub fn values(&self) -> std::slice::Iter<'_, V> {
        self.values.iter()
    }

    #[must_use]
    pub fn into_values(self) -> std::vec::IntoIter<V> {
        self.values.into_iter()
    }

    /// The entry at `index` in key order.
    #[must_use]
    pub fn get_index(&self, index: usize) -> Option<(&K, &V)> {
        Some((self.keys.get(index)?, self.values.get(index)?))
    }

    /// The entry at `index` in key order.
    pub fn get_index_mut(&mut self, index: usize) -> Option<(&K, &mut V)> {
        Some((self.keys.get(index)?, self.values.get_mut(index)?))
    }

    pub fn values_mut(&mut self) -> std::slice::IterMut<'_, V> {
        self.values.iter_mut()
    }

    /// Keeps the entries for which `f` returns true, visiting them in key
    /// order.
    pub fn retain(&mut self, mut f: impl FnMut(&K, &mut V) -> bool) {
        #[cfg(target_arch = "wasm32")]
        self.retain_dyn(&mut f);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut kept = 0;
            for i in 0..self.keys.len() {
                if f(&self.keys[i], &mut self.values[i]) {
                    self.keys.swap(kept, i);
                    self.values.swap(kept, i);
                    kept += 1;
                }
            }
            self.keys.truncate(kept);
            self.values.truncate(kept);
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn retain_dyn(&mut self, f: &mut dyn FnMut(&K, &mut V) -> bool) {
        let mut kept = 0;
        for i in 0..self.keys.len() {
            if f(&self.keys[i], &mut self.values[i]) {
                self.keys.swap(kept, i);
                self.values.swap(kept, i);
                kept += 1;
            }
        }
        self.keys.truncate(kept);
        self.values.truncate(kept);
    }
}

impl<K: Ord, V> VecMap<K, V> {
    fn search<Q: Ord + ?Sized>(&self, key: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q>,
    {
        search(&self.keys, key)
    }

    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.values.get(self.search(key).ok()?)
    }

    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        let i = self.search(key).ok()?;
        self.values.get_mut(i)
    }

    /// The position of `key`'s entry in key order, which stays its position
    /// until an entry is inserted or removed.
    #[inline]
    #[must_use]
    pub fn index_of<Q: Ord + ?Sized>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        self.search(key).ok()
    }

    #[inline]
    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.search(key).is_ok()
    }

    /// Like `BTreeMap::insert`, keeps the key already in the map when there
    /// is one.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        #[cfg(target_arch = "wasm32")]
        {
            let pos = vec_search_or_insert(&mut self.keys, key);
            vec_replace_or_insert(&mut self.values, pos, value)
        }
        #[cfg(not(target_arch = "wasm32"))]
        match self.search(&key) {
            Ok(i) => Some(std::mem::replace(&mut self.values[i], value)),
            Err(i) => {
                self.insert_at(i, key, value);
                None
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline)]
    fn insert_at(&mut self, i: usize, key: K, value: V) {
        #[cfg(target_arch = "wasm32")]
        {
            vec_insert(&mut self.keys, i, key);
            vec_insert(&mut self.values, i, value);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if i == self.keys.len() {
            self.keys.push(key);
            self.values.push(value);
        } else {
            self.keys.insert(i, key);
            self.values.insert(i, value);
        }
    }

    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        #[cfg(target_arch = "wasm32")]
        {
            let i = self.search(key).ok()?;
            vec_remove_drop(&mut self.keys, i);
            Some(vec_remove(&mut self.values, i))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.remove_entry(key).map(|(_, v)| v)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn remove_entry<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
    {
        let i = self.search(key).ok()?;
        Some((self.keys.remove(i), self.values.remove(i)))
    }

    /// The value of `key`, which is `value()`, under `key.to_owned()`, where
    /// the map has none. Unlike [`entry`](Self::entry), it makes an owned
    /// key only for an entry it inserts.
    pub fn get_or_insert_with<Q>(&mut self, key: &Q, value: impl FnOnce() -> V) -> &mut V
    where
        K: Borrow<Q>,
        Q: Ord + ToOwned<Owned = K> + ?Sized,
    {
        let i = match self.search(key) {
            Ok(i) => i,
            Err(i) => {
                self.insert_at(i, key.to_owned(), value());
                i
            }
        };
        &mut self.values[i]
    }

    pub fn entry(&mut self, key: K) -> Entry<'_, K, V> {
        match self.search(&key) {
            Ok(index) => Entry::Occupied(OccupiedEntry { map: self, index }),
            Err(index) => Entry::Vacant(VacantEntry { map: self, index, key }),
        }
    }
}

impl<K: Ord, V> Extend<(K, V)> for VecMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        let iter = iter.into_iter();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (additional, _) = iter.size_hint();
            self.keys.reserve(additional);
            self.values.reserve(additional);
        }
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

impl<'a, K: Ord + Copy, V: Copy> Extend<(&'a K, &'a V)> for VecMap<K, V> {
    fn extend<I: IntoIterator<Item = (&'a K, &'a V)>>(&mut self, iter: I) {
        self.extend(iter.into_iter().map(|(k, v)| (*k, *v)));
    }
}

/// [`VecMap::entry`].
pub enum Entry<'a, K, V> {
    Occupied(OccupiedEntry<'a, K, V>),
    Vacant(VacantEntry<'a, K, V>),
}

/// An [`Entry`] whose key is in the map.
pub struct OccupiedEntry<'a, K, V> {
    map: &'a mut VecMap<K, V>,
    index: usize,
}

/// An [`Entry`] whose key is not in the map.
pub struct VacantEntry<'a, K, V> {
    map: &'a mut VecMap<K, V>,
    index: usize,
    key: K,
}

impl<'a, K: Ord, V> Entry<'a, K, V> {
    pub fn or_insert_with(self, f: impl FnOnce() -> V) -> &'a mut V {
        match self {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(f()),
        }
    }

    pub fn or_insert(self, value: V) -> &'a mut V {
        self.or_insert_with(|| value)
    }

    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }
}

impl<'a, K: Ord, V> OccupiedEntry<'a, K, V> {
    pub(crate) fn get_mut(&mut self) -> &mut V {
        &mut self.map.values[self.index]
    }

    #[must_use]
    pub(crate) fn into_mut(self) -> &'a mut V {
        &mut self.map.values[self.index]
    }

    pub fn insert(&mut self, value: V) -> V {
        std::mem::replace(self.get_mut(), value)
    }
}

impl<'a, K: Ord, V> VacantEntry<'a, K, V> {
    pub fn insert(self, value: V) -> &'a mut V {
        self.map.insert_at(self.index, self.key, value);
        &mut self.map.values[self.index]
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for VecMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = VecMap::new();
        map.extend(iter);
        map
    }
}

impl<K: Ord, V, const N: usize> From<[(K, V); N]> for VecMap<K, V> {
    fn from(entries: [(K, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<K, V> IntoIterator for VecMap<K, V> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.keys.into_iter().zip(self.values)
    }
}

impl<'a, K, V> IntoIterator for &'a VecMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V> IntoIterator for &'a mut VecMap<K, V> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// Panics when `key` is not in the map, as `BTreeMap`'s `Index` does.
impl<K: Ord + Borrow<Q>, Q: Ord + ?Sized, V> Index<&Q> for VecMap<K, V> {
    type Output = V;

    /// Panics on a missing key, as `BTreeMap`'s `Index` does (with its
    /// message): the panic site those lookups had inside std, now here.
    #[expect(clippy::expect_used, reason = "Index::index's contract is to panic when the key is missing")]
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

impl<K: mln_wire::Wire + Ord, V: mln_wire::Wire> mln_wire::Wire for VecMap<K, V> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        mln_wire::write_seq(w, &self.keys);
        mln_wire::write_seq(w, &self.values);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let keys = mln_wire::read_seq::<K>(r)?;
        let values = mln_wire::read_seq::<V>(r)?;
        if keys.len() != values.len() || keys.windows(2).any(|w| w[0] >= w[1]) {
            return r.fail("invalid map");
        }
        Some(VecMap { keys, values })
    }
}

/// An ordered set kept as a sorted vector (module docs).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VecSet<T> {
    items: Vec<T>,
}

impl<T> Default for VecSet<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: fmt::Debug> fmt::Debug for VecSet<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<T> VecSet<T> {
    #[must_use]
    pub const fn new() -> Self {
        VecSet { items: Vec::new() }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }

    #[must_use]
    pub fn first(&self) -> Option<&T> {
        self.items.first()
    }

    pub fn retain(&mut self, f: impl FnMut(&T) -> bool) {
        self.items.retain(f);
    }
}

impl<T: Ord> VecSet<T> {
    pub fn contains<Q: Ord + ?Sized>(&self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        search(&self.items, value).is_ok()
    }

    /// Like `BTreeSet::insert`, keeps the item already in the set when there
    /// is one, and returns whether `value` was new.
    pub fn insert(&mut self, value: T) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            vec_search_or_insert(&mut self.items, value).is_err()
        }
        #[cfg(not(target_arch = "wasm32"))]
        match search(&self.items, &value) {
            Ok(_) => false,
            Err(i) if i == self.items.len() => {
                self.items.push(value);
                true
            }
            Err(i) => {
                self.items.insert(i, value);
                true
            }
        }
    }

    pub fn remove<Q: Ord + ?Sized>(&mut self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(i) = search(&self.items, value).ok() else { return false };
            vec_remove_drop(&mut self.items, i);
            true
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.take(value).is_some()
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take<Q: Ord + ?Sized>(&mut self, value: &Q) -> Option<T>
    where
        T: Borrow<Q>,
    {
        let i = search(&self.items, value).ok()?;
        Some(self.items.remove(i))
    }
}

impl<T: Ord> Extend<T> for VecSet<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for item in iter {
            self.insert(item);
        }
    }
}

impl<'a, T: Ord + Copy + 'a> Extend<&'a T> for VecSet<T> {
    fn extend<I: IntoIterator<Item = &'a T>>(&mut self, iter: I) {
        self.extend(iter.into_iter().copied());
    }
}

impl<T: Ord> FromIterator<T> for VecSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut set = VecSet::new();
        set.extend(iter);
        set
    }
}

impl<T: Ord, const N: usize> From<[T; N]> for VecSet<T> {
    fn from(items: [T; N]) -> Self {
        items.into_iter().collect()
    }
}

impl<T> IntoIterator for VecSet<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a VecSet<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: mln_wire::Wire + Ord> mln_wire::Wire for VecSet<T> {
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        mln_wire::write_seq(w, &self.items);
    }

    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        let items = mln_wire::read_seq::<T>(r)?;
        if items.windows(2).any(|w| w[0] >= w[1]) {
            return r.fail("invalid set");
        }
        Some(VecSet { items })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    // A small deterministic generator, so the tests need no dependency.
    fn keys(n: usize, seed: u64) -> Vec<u32> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % 64) as u32
            })
            .collect()
    }

    #[test]
    fn map_matches_btree_map() {
        for seed in 1..20 {
            let mut vec_map = VecMap::new();
            let mut btree_map = BTreeMap::new();
            for (i, k) in keys(200, seed).into_iter().enumerate() {
                match i % 5 {
                    0..=2 => assert_eq!(vec_map.insert(k, i), btree_map.insert(k, i)),
                    3 => assert_eq!(vec_map.remove(&k), btree_map.remove(&k)),
                    _ => {
                        *vec_map.entry(k).or_insert(0) += i;
                        *btree_map.entry(k).or_insert(0) += i;
                    }
                }
                assert_eq!(vec_map.get(&k), btree_map.get(&k));
            }
            assert!(vec_map.iter().eq(btree_map.iter()));
            vec_map.retain(|k, v| !(k + *v as u32).is_multiple_of(3));
            btree_map.retain(|k, v| !(k + *v as u32).is_multiple_of(3));
            vec_map.extend(keys(30, seed + 100).into_iter().map(|k| (k, 7)));
            btree_map.extend(keys(30, seed + 100).into_iter().map(|k| (k, 7)));
            assert!(vec_map.into_iter().eq(btree_map));
        }
    }

    #[test]
    fn set_matches_btree_set() {
        for seed in 1..20 {
            let mut vec_set = VecSet::new();
            let mut btree_set = BTreeSet::new();
            for (i, k) in keys(200, seed).into_iter().enumerate() {
                if i % 3 == 2 {
                    assert_eq!(vec_set.remove(&k), btree_set.remove(&k));
                } else {
                    assert_eq!(vec_set.insert(k), btree_set.insert(k));
                }
                assert_eq!(vec_set.contains(&k), btree_set.contains(&k));
            }
            assert!(vec_set.into_iter().eq(btree_set));
        }
    }

    #[test]
    fn get_or_insert_with_inserts_only_a_missing_key() {
        let mut map: VecMap<String, u32> = [("b".to_owned(), 2)].into();
        *map.get_or_insert_with("b", || unreachable!()) += 1;
        *map.get_or_insert_with("a", || 10) += 1;
        assert!(map.iter().eq([(&"a".to_owned(), &11), (&"b".to_owned(), &3)]));
    }

    #[test]
    fn index_finds_the_value() {
        let map: VecMap<String, u32> = [("a".to_owned(), 1), ("b".to_owned(), 2)].into();
        assert_eq!(map["a"], 1);
        assert_eq!(map["b"], 2);
    }

    #[test]
    #[should_panic(expected = "no entry found for key")]
    fn index_panics_on_a_missing_key() {
        let map: VecMap<String, u32> = [("a".to_owned(), 1)].into();
        let _ = map["c"];
    }

    #[test]
    fn insert_keeps_the_first_key() {
        // Keys that compare equal but differ: BTreeMap keeps the first.
        #[derive(Debug)]
        struct K(u32, &'static str);
        impl PartialEq for K {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }
        impl Eq for K {}
        impl PartialOrd for K {
            fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for K {
            fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                self.0.cmp(&other.0)
            }
        }
        let mut map = VecMap::new();
        map.insert(K(1, "first"), 1);
        assert_eq!(map.insert(K(1, "second"), 2), Some(1));
        assert_eq!(map.iter().next().map(|(k, v)| (k.1, *v)), Some(("first", 2)));
        let mut set = VecSet::new();
        assert!(set.insert(K(1, "first")));
        assert!(!set.insert(K(1, "second")));
        assert_eq!(set.iter().next().map(|k| k.1), Some("first"));
    }
}
