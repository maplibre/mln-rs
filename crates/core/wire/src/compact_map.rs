//! Compact open-addressing hash map and set backed by a single non-generic
//! index table, a key-only index layer, and value-only `Vec` helpers, so Wasm
//! builds share compiled code per `K` and per `V` rather than per `(K, V)`.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{BuildHasher, Hash};
use std::ops::Index;

const EMPTY: u8 = 0x00;
const TOMBSTONE: u8 = 0x01;
const NOT_FOUND: usize = usize::MAX;

#[inline]
fn h2(hash: u64) -> u8 {
    ((hash >> 57) as u8) | 0x80
}

trait EqEntry {
    fn eq_at(&self, i: usize) -> bool;
}

/// Non-generic open-addressing index table storing each dense entry's cached
/// 64-bit hash so growth, rehashing, and swap-remove relocation require zero
/// generic callbacks.
#[derive(Default)]
struct RawIndexTable {
    ctrl: Vec<u8>,
    slots: Vec<u32>,
    hashes: Vec<u64>,
    tombstones: usize,
}

impl Clone for RawIndexTable {
    #[inline(never)]
    fn clone(&self) -> Self {
        RawIndexTable {
            ctrl: self.ctrl.clone(),
            slots: self.slots.clone(),
            hashes: self.hashes.clone(),
            tombstones: self.tombstones,
        }
    }
}

impl RawIndexTable {
    #[inline(never)]
    fn clear(&mut self) {
        self.ctrl.fill(EMPTY);
        self.hashes.clear();
        self.tombstones = 0;
    }

    #[inline(never)]
    fn reset(&mut self) {
        *self = RawIndexTable::default();
    }

    #[inline(never)]
    fn find(&self, hash: u64, eq: &dyn EqEntry) -> usize {
        let cap = self.ctrl.len();
        if cap == 0 {
            return NOT_FOUND;
        }
        let mask = cap - 1;
        let tag = h2(hash);
        let mut idx = (hash as usize) & mask;
        loop {
            let c = self.ctrl[idx];
            if c == EMPTY {
                return NOT_FOUND;
            }
            if c == tag {
                let entry_idx = self.slots[idx] as usize;
                if self.hashes[entry_idx] == hash && eq.eq_at(entry_idx) {
                    return entry_idx;
                }
            }
            idx = (idx + 1) & mask;
        }
    }

    #[inline(never)]
    fn find_slot_bucket(&self, hash: u64, target: u32) -> usize {
        let cap = self.ctrl.len();
        if cap == 0 {
            return NOT_FOUND;
        }
        let mask = cap - 1;
        let tag = h2(hash);
        let mut idx = (hash as usize) & mask;
        loop {
            let c = self.ctrl[idx];
            if c == EMPTY {
                return NOT_FOUND;
            }
            if c == tag && self.slots[idx] == target {
                return idx;
            }
            idx = (idx + 1) & mask;
        }
    }

    #[inline(never)]
    fn grow(&mut self, min_entries: usize) {
        let needed = (min_entries.saturating_mul(4) / 3).saturating_add(1).max(8);
        let new_cap = needed.next_power_of_two();
        self.rebuild_with_cap(new_cap);
    }

    #[inline(never)]
    fn rebuild(&mut self) {
        let live = self.hashes.len();
        if live == 0 {
            self.ctrl.fill(EMPTY);
            self.tombstones = 0;
            return;
        }
        let cap = self.ctrl.len().max((live.saturating_mul(4) / 3).saturating_add(1).max(8).next_power_of_two());
        self.rebuild_with_cap(cap);
    }

    #[inline(never)]
    fn rebuild_with_cap(&mut self, new_cap: usize) {
        if self.ctrl.len() == new_cap {
            self.ctrl.fill(EMPTY);
        } else {
            self.ctrl = vec![EMPTY; new_cap];
            self.slots = vec![0; new_cap];
        }
        self.tombstones = 0;
        let mask = new_cap - 1;
        for (entry_idx, &hash) in self.hashes.iter().enumerate() {
            let tag = h2(hash);
            let mut idx = (hash as usize) & mask;
            while self.ctrl[idx] != EMPTY {
                idx = (idx + 1) & mask;
            }
            self.ctrl[idx] = tag;
            self.slots[idx] = entry_idx as u32;
        }
    }

    /// Inserts a known-unique entry and returns its index.
    #[inline(never)]
    fn insert_unique(&mut self, hash: u64) -> usize {
        let live = self.hashes.len();
        let cap = self.ctrl.len();
        if cap == 0 || (live + 1 + self.tombstones) * 8 > cap * 7 {
            self.grow(live + 1);
        }
        let mask = self.ctrl.len() - 1;
        let mut idx = (hash as usize) & mask;
        while self.ctrl[idx] >= 0x80 {
            idx = (idx + 1) & mask;
        }
        if self.ctrl[idx] == TOMBSTONE {
            self.tombstones -= 1;
        }
        self.ctrl[idx] = h2(hash);
        self.slots[idx] = live as u32;
        self.hashes.push(hash);
        live
    }

    /// Removes a known `entry_idx` and relocates the last entry into its slot.
    #[inline(never)]
    fn remove_entry_index(&mut self, entry_idx: usize) {
        let hash = self.hashes[entry_idx];
        let bucket = self.find_slot_bucket(hash, entry_idx as u32);
        if bucket != NOT_FOUND {
            self.ctrl[bucket] = TOMBSTONE;
            self.tombstones += 1;
        }
        let old_last = self.hashes.len() - 1;
        self.hashes.swap_remove(entry_idx);
        if entry_idx < self.hashes.len() {
            let moved_hash = self.hashes[entry_idx];
            let bucket = self.find_slot_bucket(moved_hash, old_last as u32);
            if bucket != NOT_FOUND {
                self.slots[bucket] = entry_idx as u32;
            }
        }
    }

    #[inline(never)]
    fn finish_retain(&mut self, before: usize) {
        if self.hashes.len() != before {
            self.rebuild();
        }
    }

    #[inline(never)]
    fn reserve(&mut self, additional: usize) {
        let target = self.hashes.len().saturating_add(additional);
        if target == 0 {
            return;
        }
        self.hashes.reserve(additional);
        let cap = self.ctrl.len();
        if cap == 0 || (target + self.tombstones) * 8 > cap * 7 {
            self.grow(target);
        }
    }
}

/// Value-only `Vec` operations shared across all `HashMap<K, V, S>` with the
/// same `V`, avoiding duplicating `Vec::push` / `Vec::swap_remove` per `(K, V)`.
#[cfg_attr(target_family = "wasm", inline(never))]
fn vec_push_mut<T>(v: &mut Vec<T>, item: T) -> &mut T {
    let idx = v.len();
    v.push(item);
    &mut v[idx]
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn vec_insert_or_replace<T>(v: &mut Vec<T>, idx: usize, item: T) -> Option<T> {
    if idx == NOT_FOUND {
        vec_push_mut(v, item);
        None
    } else {
        Some(std::mem::replace(&mut v[idx], item))
    }
}

#[cfg_attr(target_family = "wasm", inline(never))]
fn vec_swap_remove<T>(v: &mut Vec<T>, idx: usize) -> T {
    v.swap_remove(idx)
}

#[inline]
fn vec_try_swap_remove<T>(v: &mut Vec<T>, idx: usize) -> Option<T> {
    (idx != NOT_FOUND).then(|| vec_swap_remove(v, idx))
}

#[inline]
fn vec_swap_remove_drop<T>(v: &mut Vec<T>, idx: usize) {
    let _ = vec_swap_remove(v, idx);
}

struct EqCtx<'a, K, Q: ?Sized> {
    keys: &'a [K],
    key: &'a Q,
}

impl<K, Q> EqEntry for EqCtx<'_, K, Q>
where
    K: Borrow<Q>,
    Q: Eq + ?Sized,
{
    fn eq_at(&self, i: usize) -> bool {
        self.keys.get(i).is_some_and(|k| k.borrow() == self.key)
    }
}

/// Key-only half of [`HashMap`] and backing storage of [`HashSet`].
///
/// Keeping keys separate from values lets every `HashMap<K, V, S>` and
/// `HashSet<K, S>` share one compiled set of hashing, equality, probing,
/// insertion, and removal routines per `(K, S)` rather than per `(K, V, S)`.
struct KeyIndex<K, S> {
    keys: Vec<K>,
    table: RawIndexTable,
    hash_builder: S,
}

impl<K: Clone, S: Clone> Clone for KeyIndex<K, S> {
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn clone(&self) -> Self {
        KeyIndex { keys: self.keys.clone(), table: self.table.clone(), hash_builder: self.hash_builder.clone() }
    }
}

impl<K, S: Default> Default for KeyIndex<K, S> {
    fn default() -> Self {
        Self::with_hasher(S::default())
    }
}

impl<K, S> KeyIndex<K, S> {
    fn with_hasher(hash_builder: S) -> Self {
        KeyIndex { keys: Vec::new(), table: RawIndexTable::default(), hash_builder }
    }

    fn with_capacity_and_hasher(capacity: usize, hash_builder: S) -> Self {
        KeyIndex { keys: Vec::with_capacity(capacity), table: RawIndexTable::default(), hash_builder }
    }

    fn clear(&mut self) {
        self.keys.clear();
        self.table.clear();
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn swap_remove_key_and_hash(&mut self, i: usize) {
        vec_swap_remove_drop(&mut self.keys, i);
        self.table.hashes.swap_remove(i);
    }
}

impl<K: Eq + Hash, S: BuildHasher> KeyIndex<K, S> {
    #[cfg_attr(target_family = "wasm", inline(never))]
    fn reserve(&mut self, additional: usize) {
        self.keys.reserve(additional);
        self.table.reserve(additional);
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn shrink_to_fit(&mut self) {
        self.keys.shrink_to_fit();
        if self.keys.is_empty() {
            self.table.reset();
        }
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn find_with_hash<Q: Hash + Eq + ?Sized>(&self, key: &Q, out_hash: Option<&mut u64>) -> usize
    where
        K: Borrow<Q>,
    {
        let hash = self.hash_builder.hash_one(key);
        if let Some(out) = out_hash {
            *out = hash;
        }
        let ctx = EqCtx { keys: &self.keys, key };
        self.table.find(hash, &ctx)
    }

    #[inline]
    fn find_idx<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> usize
    where
        K: Borrow<Q>,
    {
        self.find_with_hash(key, None)
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn find_or_insert(&mut self, key: K) -> usize {
        let mut hash = 0;
        let existing = self.find_with_hash(&key, Some(&mut hash));
        if existing == NOT_FOUND {
            self.insert_unique(hash, key);
        }
        existing
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn replace(&mut self, key: K) -> Option<K> {
        let mut hash = 0;
        let existing = self.find_with_hash(&key, Some(&mut hash));
        if existing == NOT_FOUND {
            self.insert_unique(hash, key);
            None
        } else {
            Some(std::mem::replace(&mut self.keys[existing], key))
        }
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn insert_unique(&mut self, hash: u64, key: K) -> usize {
        let idx = self.table.insert_unique(hash);
        vec_push_mut(&mut self.keys, key);
        idx
    }

    #[inline]
    fn remove_idx<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> usize
    where
        K: Borrow<Q>,
    {
        let entry_idx = self.find_idx(key);
        if entry_idx != NOT_FOUND {
            self.remove_entry_index_drop(entry_idx);
        }
        entry_idx
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn remove_entry_index_drop(&mut self, entry_idx: usize) {
        self.table.remove_entry_index(entry_idx);
        vec_swap_remove_drop(&mut self.keys, entry_idx);
    }

    #[inline]
    fn remove_entry<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<(usize, K)>
    where
        K: Borrow<Q>,
    {
        let entry_idx = self.find_idx(key);
        if entry_idx == NOT_FOUND {
            return None;
        }
        Some((entry_idx, self.remove_entry_index(entry_idx)))
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn remove_entry_index(&mut self, entry_idx: usize) -> K {
        self.table.remove_entry_index(entry_idx);
        vec_swap_remove(&mut self.keys, entry_idx)
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn retain_dyn(&mut self, f: &mut dyn FnMut(&K) -> bool) {
        let before = self.keys.len();
        let mut i = 0;
        while let Some(k) = self.keys.get(i) {
            if f(k) {
                i += 1;
            } else {
                self.swap_remove_key_and_hash(i);
            }
        }
        self.table.finish_retain(before);
    }
}

/// Compact open-addressing hash map with parallel dense key and value vectors.
#[derive(Clone)]
pub struct HashMap<K, V, S> {
    index: KeyIndex<K, S>,
    values: Vec<V>,
}

impl<K, V, S: Default> Default for HashMap<K, V, S> {
    fn default() -> Self {
        Self::with_hasher(S::default())
    }
}

impl<K, V, S> HashMap<K, V, S> {
    #[must_use]
    pub fn with_hasher(hash_builder: S) -> Self {
        HashMap { index: KeyIndex::with_hasher(hash_builder), values: Vec::new() }
    }

    #[must_use]
    pub fn with_capacity_and_hasher(capacity: usize, hash_builder: S) -> Self {
        HashMap {
            index: KeyIndex::with_capacity_and_hasher(capacity, hash_builder),
            values: Vec::with_capacity(capacity),
        }
    }

    #[must_use]
    pub fn new() -> Self
    where
        S: Default,
    {
        Self::default()
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self
    where
        S: Default,
    {
        Self::with_capacity_and_hasher(capacity, S::default())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.index.keys.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.keys.is_empty()
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.index.keys.capacity().min(self.values.capacity())
    }

    #[must_use]
    pub fn hasher(&self) -> &S {
        &self.index.hash_builder
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.values.clear();
    }

    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter { keys: self.index.keys.iter(), values: self.values.iter() }
    }

    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut { keys: self.index.keys.iter(), values: self.values.iter_mut() }
    }

    pub fn keys(&self) -> std::slice::Iter<'_, K> {
        self.index.keys.iter()
    }

    pub fn into_keys(self) -> std::vec::IntoIter<K> {
        self.index.keys.into_iter()
    }

    pub fn values(&self) -> std::slice::Iter<'_, V> {
        self.values.iter()
    }

    pub fn values_mut(&mut self) -> std::slice::IterMut<'_, V> {
        self.values.iter_mut()
    }

    pub fn into_values(self) -> std::vec::IntoIter<V> {
        self.values.into_iter()
    }

    pub fn drain(&mut self) -> Drain<'_, K, V> {
        self.index.table.clear();
        Drain { keys: self.index.keys.drain(..), values: self.values.drain(..) }
    }
}

impl<K: Eq + Hash, V, S: BuildHasher> HashMap<K, V, S> {
    pub fn reserve(&mut self, additional: usize) {
        self.index.reserve(additional);
        self.values.reserve(additional);
    }

    pub fn shrink_to_fit(&mut self) {
        self.index.shrink_to_fit();
        self.values.shrink_to_fit();
    }

    #[must_use]
    pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.index.find_idx(key) != NOT_FOUND
    }

    #[must_use]
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.values.get(self.index.find_idx(key))
    }

    #[must_use]
    pub fn get_key_value<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
    {
        let i = self.index.find_idx(key);
        Some((self.index.keys.get(i)?, self.values.get(i)?))
    }

    #[must_use]
    pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        self.values.get_mut(self.index.find_idx(key))
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let existing = self.index.find_or_insert(key);
        vec_insert_or_replace(&mut self.values, existing, value)
    }

    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let idx = self.index.remove_idx(key);
        vec_try_swap_remove(&mut self.values, idx)
    }

    pub fn remove_entry<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
    {
        let (idx, key) = self.index.remove_entry(key)?;
        Some((key, vec_swap_remove(&mut self.values, idx)))
    }

    pub fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, mut f: F) {
        self.retain_dyn(&mut f);
    }

    #[cfg_attr(target_family = "wasm", inline(never))]
    fn retain_dyn(&mut self, f: &mut dyn FnMut(&K, &mut V) -> bool) {
        let before = self.values.len();
        let mut i = 0;
        while i < self.values.len() {
            if f(&self.index.keys[i], &mut self.values[i]) {
                i += 1;
            } else {
                self.index.swap_remove_key_and_hash(i);
                vec_swap_remove_drop(&mut self.values, i);
            }
        }
        self.index.table.finish_retain(before);
    }

    pub fn entry(&mut self, key: K) -> Entry<'_, K, V, S> {
        let mut hash = 0;
        let found = self.index.find_with_hash(&key, Some(&mut hash));
        if found == NOT_FOUND {
            Entry::Vacant(VacantEntry { map: self, key, hash })
        } else {
            Entry::Occupied(OccupiedEntry { map: self, entry_idx: found })
        }
    }
}

pub enum Entry<'a, K, V, S> {
    Occupied(OccupiedEntry<'a, K, V, S>),
    Vacant(VacantEntry<'a, K, V, S>),
}

pub struct OccupiedEntry<'a, K, V, S> {
    map: &'a mut HashMap<K, V, S>,
    entry_idx: usize,
}

pub struct VacantEntry<'a, K, V, S> {
    map: &'a mut HashMap<K, V, S>,
    key: K,
    hash: u64,
}

impl<'a, K: Eq + Hash, V, S: BuildHasher> Entry<'a, K, V, S> {
    pub fn or_insert(self, default: V) -> &'a mut V {
        match self {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(default),
        }
    }

    pub fn or_insert_with<F: FnOnce() -> V>(self, default: F) -> &'a mut V {
        match self {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(default()),
        }
    }

    pub fn or_insert_with_key<F: FnOnce(&K) -> V>(self, default: F) -> &'a mut V {
        match self {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let value = default(e.key());
                e.insert(value)
            }
        }
    }

    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    #[must_use]
    pub fn and_modify<F: FnOnce(&mut V)>(mut self, f: F) -> Self {
        if let Entry::Occupied(ref mut e) = self {
            f(e.get_mut());
        }
        self
    }

    pub fn insert_entry(self, value: V) -> OccupiedEntry<'a, K, V, S> {
        match self {
            Entry::Occupied(mut e) => {
                e.insert(value);
                e
            }
            Entry::Vacant(e) => e.insert_entry(value),
        }
    }

    #[must_use]
    pub fn key(&self) -> &K {
        match self {
            Entry::Occupied(e) => e.key(),
            Entry::Vacant(e) => e.key(),
        }
    }
}

impl<'a, K: Eq + Hash, V, S: BuildHasher> OccupiedEntry<'a, K, V, S> {
    #[must_use]
    pub fn key(&self) -> &K {
        &self.map.index.keys[self.entry_idx]
    }

    #[must_use]
    pub fn get(&self) -> &V {
        &self.map.values[self.entry_idx]
    }

    #[must_use]
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.map.values[self.entry_idx]
    }

    #[must_use]
    pub fn into_mut(self) -> &'a mut V {
        &mut self.map.values[self.entry_idx]
    }

    pub fn insert(&mut self, value: V) -> V {
        std::mem::replace(&mut self.map.values[self.entry_idx], value)
    }

    #[must_use]
    pub fn remove(self) -> V {
        self.remove_entry().1
    }

    #[must_use]
    pub fn remove_entry(self) -> (K, V) {
        let key = self.map.index.remove_entry_index(self.entry_idx);
        let value = vec_swap_remove(&mut self.map.values, self.entry_idx);
        (key, value)
    }
}

impl<'a, K: Eq + Hash, V, S: BuildHasher> VacantEntry<'a, K, V, S> {
    #[must_use]
    pub fn key(&self) -> &K {
        &self.key
    }

    pub fn into_key(self) -> K {
        self.key
    }

    pub fn insert(self, value: V) -> &'a mut V {
        self.map.index.insert_unique(self.hash, self.key);
        vec_push_mut(&mut self.map.values, value)
    }

    pub fn insert_entry(self, value: V) -> OccupiedEntry<'a, K, V, S> {
        let idx = self.map.index.insert_unique(self.hash, self.key);
        vec_push_mut(&mut self.map.values, value);
        OccupiedEntry { map: self.map, entry_idx: idx }
    }
}

impl<K: Eq + Hash, V: PartialEq, S: BuildHasher> PartialEq for HashMap<K, V, S> {
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl<K: Eq + Hash, V: Eq, S: BuildHasher> Eq for HashMap<K, V, S> {}

impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for HashMap<K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V, Q, S> Index<&Q> for HashMap<K, V, S>
where
    K: Eq + Hash + Borrow<Q>,
    Q: Eq + Hash + ?Sized,
    S: BuildHasher,
{
    type Output = V;

    #[expect(clippy::expect_used, reason = "matches std::collections::HashMap::index contract")]
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

impl<K: Eq + Hash, V, S: BuildHasher + Default> FromIterator<(K, V)> for HashMap<K, V, S> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        let mut map = Self::default();
        map.extend(iter);
        map
    }
}

impl<K: Eq + Hash, V, S: BuildHasher + Default, const N: usize> From<[(K, V); N]> for HashMap<K, V, S> {
    fn from(arr: [(K, V); N]) -> Self {
        arr.into_iter().collect()
    }
}

impl<K: Eq + Hash, V, S: BuildHasher> Extend<(K, V)> for HashMap<K, V, S> {
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, iter: T) {
        let iter = iter.into_iter();
        #[cfg(not(target_family = "wasm"))]
        {
            let (lower, _) = iter.size_hint();
            if lower > 0 {
                self.reserve(lower);
            }
        }
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

impl<'a, K: Eq + Hash + Copy + 'a, V: Copy + 'a, S: BuildHasher> Extend<(&'a K, &'a V)> for HashMap<K, V, S> {
    fn extend<T: IntoIterator<Item = (&'a K, &'a V)>>(&mut self, iter: T) {
        for (&k, &v) in iter {
            self.insert(k, v);
        }
    }
}

pub struct Iter<'a, K, V> {
    keys: std::slice::Iter<'a, K>,
    values: std::slice::Iter<'a, V>,
}
impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Iter { keys: self.keys.clone(), values: self.values.clone() }
    }
}
impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        Some((self.keys.next()?, self.values.next()?))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.keys.size_hint()
    }
}
impl<K, V> ExactSizeIterator for Iter<'_, K, V> {}

pub struct IterMut<'a, K, V> {
    keys: std::slice::Iter<'a, K>,
    values: std::slice::IterMut<'a, V>,
}
impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);
    fn next(&mut self) -> Option<Self::Item> {
        Some((self.keys.next()?, self.values.next()?))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.keys.size_hint()
    }
}
impl<K, V> ExactSizeIterator for IterMut<'_, K, V> {}

pub struct IntoIter<K, V> {
    keys: std::vec::IntoIter<K>,
    values: std::vec::IntoIter<V>,
}
impl<K, V> Iterator for IntoIter<K, V> {
    type Item = (K, V);
    fn next(&mut self) -> Option<Self::Item> {
        Some((self.keys.next()?, self.values.next()?))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.keys.size_hint()
    }
}
impl<K, V> ExactSizeIterator for IntoIter<K, V> {}

pub struct Drain<'a, K, V> {
    keys: std::vec::Drain<'a, K>,
    values: std::vec::Drain<'a, V>,
}
impl<K, V> Iterator for Drain<'_, K, V> {
    type Item = (K, V);
    fn next(&mut self) -> Option<Self::Item> {
        Some((self.keys.next()?, self.values.next()?))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.keys.size_hint()
    }
}
impl<K, V> ExactSizeIterator for Drain<'_, K, V> {}

impl<K, V, S> IntoIterator for HashMap<K, V, S> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;
    fn into_iter(self) -> Self::IntoIter {
        IntoIter { keys: self.index.keys.into_iter(), values: self.values.into_iter() }
    }
}

impl<'a, K, V, S> IntoIterator for &'a HashMap<K, V, S> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V, S> IntoIterator for &'a mut HashMap<K, V, S> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<K: crate::Wire + Eq + Hash, V: crate::Wire, S: BuildHasher + Default> crate::Wire for HashMap<K, V, S> {
    fn write(&self, w: &mut crate::Writer<'_>) {
        crate::write_len(w, self.len());
        for (key, value) in self {
            key.write(w);
            value.write(w);
        }
    }

    fn read(r: &mut crate::Reader<'_>) -> Option<Self> {
        let len = r.length()?;
        #[cfg(target_family = "wasm")]
        let mut map = HashMap::default();
        #[cfg(not(target_family = "wasm"))]
        let mut map = HashMap::with_capacity_and_hasher(len.min(r.rest().len()), S::default());
        for _ in 0..len {
            let key = K::read(r)?;
            map.insert(key, V::read(r)?);
        }
        Some(map)
    }
}

/// Compact open-addressing hash set backed directly by `KeyIndex<T, S>`,
/// sharing compiled key operations with every [`HashMap<T, V, S>`].
#[derive(Clone)]
pub struct HashSet<T, S> {
    index: KeyIndex<T, S>,
}

impl<T, S: Default> Default for HashSet<T, S> {
    fn default() -> Self {
        HashSet { index: KeyIndex::default() }
    }
}

impl<T, S> HashSet<T, S> {
    #[must_use]
    pub fn with_hasher(hash_builder: S) -> Self {
        HashSet { index: KeyIndex::with_hasher(hash_builder) }
    }

    #[must_use]
    pub fn with_capacity_and_hasher(capacity: usize, hash_builder: S) -> Self {
        HashSet { index: KeyIndex::with_capacity_and_hasher(capacity, hash_builder) }
    }

    #[must_use]
    pub fn new() -> Self
    where
        S: Default,
    {
        Self::default()
    }

    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self
    where
        S: Default,
    {
        Self::with_capacity_and_hasher(capacity, S::default())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.index.keys.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.keys.is_empty()
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.index.keys.capacity()
    }

    pub fn clear(&mut self) {
        self.index.clear();
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.index.keys.iter()
    }

    pub fn drain(&mut self) -> std::vec::Drain<'_, T> {
        self.index.table.clear();
        self.index.keys.drain(..)
    }
}

impl<T: Eq + Hash, S: BuildHasher> HashSet<T, S> {
    pub fn reserve(&mut self, additional: usize) {
        self.index.reserve(additional);
    }

    pub fn shrink_to_fit(&mut self) {
        self.index.shrink_to_fit();
    }

    #[must_use]
    pub fn contains<Q: Hash + Eq + ?Sized>(&self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        self.index.find_idx(value) != NOT_FOUND
    }

    #[must_use]
    pub fn get<Q: Hash + Eq + ?Sized>(&self, value: &Q) -> Option<&T>
    where
        T: Borrow<Q>,
    {
        self.index.keys.get(self.index.find_idx(value))
    }

    pub fn insert(&mut self, value: T) -> bool {
        self.index.find_or_insert(value) == NOT_FOUND
    }

    pub fn replace(&mut self, value: T) -> Option<T> {
        self.index.replace(value)
    }

    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, value: &Q) -> bool
    where
        T: Borrow<Q>,
    {
        self.index.remove_idx(value) != NOT_FOUND
    }

    pub fn take<Q: Hash + Eq + ?Sized>(&mut self, value: &Q) -> Option<T>
    where
        T: Borrow<Q>,
    {
        self.index.remove_entry(value).map(|(_, k)| k)
    }

    pub fn retain<F: FnMut(&T) -> bool>(&mut self, mut f: F) {
        self.index.retain_dyn(&mut f);
    }

    #[must_use]
    pub fn is_disjoint(&self, other: &Self) -> bool {
        if self.len() <= other.len() {
            self.iter().all(|v| !other.contains(v))
        } else {
            other.iter().all(|v| !self.contains(v))
        }
    }

    pub fn difference<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a T> {
        self.iter().filter(move |v| !other.contains(*v))
    }

    pub fn intersection<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a T> {
        self.iter().filter(move |v| other.contains(*v))
    }
}

impl<T: Eq + Hash, S: BuildHasher> PartialEq for HashSet<T, S> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|v| other.contains(v))
    }
}

impl<T: Eq + Hash, S: BuildHasher> Eq for HashSet<T, S> {}

impl<T: fmt::Debug, S> fmt::Debug for HashSet<T, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<T: Eq + Hash, S: BuildHasher + Default> FromIterator<T> for HashSet<T, S> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut set = Self::default();
        set.extend(iter);
        set
    }
}

impl<T: Eq + Hash, S: BuildHasher + Default, const N: usize> From<[T; N]> for HashSet<T, S> {
    fn from(arr: [T; N]) -> Self {
        arr.into_iter().collect()
    }
}

impl<T: Eq + Hash, S: BuildHasher> Extend<T> for HashSet<T, S> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        let iter = iter.into_iter();
        #[cfg(not(target_family = "wasm"))]
        {
            let (lower, _) = iter.size_hint();
            if lower > 0 {
                self.reserve(lower);
            }
        }
        for v in iter {
            self.insert(v);
        }
    }
}

impl<'a, T: Eq + Hash + Copy + 'a, S: BuildHasher> Extend<&'a T> for HashSet<T, S> {
    fn extend<I: IntoIterator<Item = &'a T>>(&mut self, iter: I) {
        for &v in iter {
            self.insert(v);
        }
    }
}

impl<T, S> IntoIterator for HashSet<T, S> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.index.keys.into_iter()
    }
}

impl<'a, T, S> IntoIterator for &'a HashSet<T, S> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: crate::Wire + Eq + Hash, S: BuildHasher + Default> crate::Wire for HashSet<T, S> {
    fn write(&self, w: &mut crate::Writer<'_>) {
        crate::write_len(w, self.len());
        for item in self {
            item.write(w);
        }
    }

    fn read(r: &mut crate::Reader<'_>) -> Option<Self> {
        let len = r.length()?;
        #[cfg(target_family = "wasm")]
        let mut set = HashSet::default();
        #[cfg(not(target_family = "wasm"))]
        let mut set = HashSet::with_capacity_and_hasher(len.min(r.rest().len()), S::default());
        for _ in 0..len {
            set.insert(T::read(r)?);
        }
        Some(set)
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, HashMap, HashSet};

    type Map<K, V> = HashMap<K, V, foldhash::fast::FixedState>;
    type Set<T> = HashSet<T, foldhash::fast::FixedState>;

    #[test]
    fn insert_lookup_overwrite_remove_and_grow() {
        let mut map = Map::default();
        for i in 0..500u32 {
            assert_eq!(map.insert(i, i * 10), None);
        }
        assert_eq!(map.len(), 500);
        for i in 0..500u32 {
            assert_eq!(map.get(&i), Some(&(i * 10)));
        }
        for i in (0..500u32).step_by(2) {
            assert_eq!(map.remove(&i), Some(i * 10));
        }
        assert_eq!(map.len(), 250);
        for i in 0..500u32 {
            if i % 2 == 0 {
                assert_eq!(map.get(&i), None);
            } else {
                assert_eq!(map.get(&i), Some(&(i * 10)));
            }
        }
        for i in 0..1000u32 {
            let expected = if i < 500 && i % 2 == 1 { Some(i * 10) } else { None };
            assert_eq!(map.insert(i, i + 1), expected);
        }
        assert_eq!(map.len(), 1000);
        for i in 0..1000u32 {
            assert_eq!(map.get(&i), Some(&(i + 1)));
        }
    }

    #[test]
    fn entry_retain_drain_and_set_ops() {
        let mut map = Map::<String, i32>::default();
        *map.entry("a".into()).or_insert(1) += 2;
        assert_eq!(map.get("a"), Some(&3));
        if let Entry::Occupied(mut e) = map.entry("a".into()) {
            assert_eq!(e.insert(10), 3);
            assert_eq!(e.remove(), 10);
        }
        assert!(map.is_empty());

        for i in 0..40 {
            map.insert(format!("k{i}"), i);
        }
        map.retain(|_, v| *v % 3 == 0);
        assert_eq!(map.len(), 14);
        for i in 0..40 {
            assert_eq!(map.contains_key(&format!("k{i}")), i % 3 == 0);
            if i % 3 == 0 {
                assert_eq!(map.get(&format!("k{i}")), Some(&i));
            }
        }
        let cloned = map.clone();
        assert_eq!(cloned, map);
        let drained: Vec<_> = map.drain().collect();
        assert_eq!(drained.len(), 14);
        assert!(map.is_empty());
        assert_eq!(map.get("k0"), None);

        let mut set: Set<i32> = (0..100).collect();
        assert_eq!(set.len(), 100);
        assert!(set.remove(&42));
        assert!(!set.remove(&42));
        assert!(!set.contains(&42));
        assert!(set.contains(&99));
        assert_eq!(set.replace(99), Some(99));
        assert_eq!(set.replace(100), None);
        set.retain(|&v| v % 10 == 0);
        assert_eq!(set.len(), 11);
    }
}
