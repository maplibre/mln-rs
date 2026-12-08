//! The hash maps of gfx and the backends, and the combination of hashes that
//! their cache keys use.

// The hashes are only used as cache keys (pipelines, shader names), so no
// value needs to stay the same between builds.

/// Combines an already-hashed `v` into `seed`, as boost does:
/// `seed ^= v + 0x9e3779b9 + (seed << 6) + (seed >> 2)`.
pub fn hash_combine(seed: &mut u64, v: u64) {
    *seed ^= v.wrapping_add(0x9e37_79b9).wrapping_add(*seed << 6).wrapping_add(*seed >> 2);
}

/// Folds `hash_combine` over `values`, from seed 0.
#[must_use]
pub fn hash(values: &[u64]) -> u64 {
    let mut seed = 0u64;
    for &v in values {
        hash_combine(&mut seed, v);
    }
    seed
}

/// The hasher of [`HashMap`] and [`HashSet`]: foldhash's, seeded for each
/// process. The benchmarks' builds (`tools/bench/profile.toml`) set the
/// `mln_bench_fixed_hash` cfg, which gives every map the same seed, so that a
/// benchmark does the same work every run.
#[cfg(all(not(mln_bench_fixed_hash), not(target_family = "wasm")))]
pub type RandomState = foldhash::fast::RandomState;

#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct RandomState;

#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
pub struct CompactHasher(u64);

#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
impl std::hash::BuildHasher for RandomState {
    type Hasher = CompactHasher;

    #[inline]
    fn build_hasher(&self) -> CompactHasher {
        CompactHasher(0x517c_c1b7_2722_0a95)
    }
}

#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
impl std::hash::Hasher for CompactHasher {
    #[inline(never)]
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ (h >> 33)
    }

    #[inline(never)]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.write_u64(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut arr = [0u8; 8];
            arr[..rem.len()].copy_from_slice(rem);
            self.write_u64(u64::from_le_bytes(arr));
        }
        self.write_u64(bytes.len() as u64);
    }

    #[inline(never)]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }

    fn write_u16(&mut self, i: u16) {
        self.write_u64(u64::from(i));
    }

    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }

    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }

    fn write_i8(&mut self, i: i8) {
        self.write_u64(i as u64);
    }

    fn write_i16(&mut self, i: i16) {
        self.write_u64(i as u64);
    }

    fn write_i32(&mut self, i: i32) {
        self.write_u64(i as u64);
    }

    fn write_i64(&mut self, i: i64) {
        self.write_u64(i as u64);
    }

    fn write_isize(&mut self, i: isize) {
        self.write_u64(i as u64);
    }
}

#[cfg(mln_bench_fixed_hash)]
pub type RandomState = foldhash::fast::FixedState;

/// A [`std::collections::HashMap`] with [`RandomState`] on native targets, or a
/// compact open-addressing map backed by one non-generic index table on
/// `wasm32` to avoid monomorphizing `hashbrown`'s `RawTable` per `(K, V)`.
#[cfg(not(target_family = "wasm"))]
#[expect(clippy::disallowed_types, reason = "the alias that names it")]
pub type HashMap<K, V> = std::collections::HashMap<K, V, RandomState>;

/// A [`std::collections::HashSet`] with [`RandomState`] on native targets, or a
/// compact open-addressing set on `wasm32`.
#[cfg(not(target_family = "wasm"))]
#[expect(clippy::disallowed_types, reason = "the alias that names it")]
pub type HashSet<T> = std::collections::HashSet<T, RandomState>;

#[cfg(target_family = "wasm")]
pub use wasm_map::{Entry, HashMap, HashSet};

#[cfg(target_family = "wasm")]
mod wasm_map {
    use std::borrow::Borrow;
    use std::hash::{BuildHasher, Hash};

    use super::RandomState;

    const EMPTY: u8 = 0x00;
    const TOMBSTONE: u8 = 0x01;

    #[inline]
    fn h2(hash: u64) -> u8 {
        ((hash >> 57) as u8) | 0x80
    }

    #[derive(Default)]
    struct RawIndexTable {
        ctrl: Vec<u8>,
        slots: Vec<u32>,
        hashes: Vec<u64>,
        tombstones: usize,
    }

    impl RawIndexTable {
        #[inline(never)]
        fn clear(&mut self) {
            self.ctrl.fill(EMPTY);
            self.hashes.clear();
            self.tombstones = 0;
        }

        #[inline(never)]
        fn find(&self, hash: u64, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
            let cap = self.ctrl.len();
            if cap == 0 {
                return None;
            }
            let mask = cap - 1;
            let tag = h2(hash);
            let mut idx = (hash as usize) & mask;
            loop {
                let c = self.ctrl[idx];
                if c == EMPTY {
                    return None;
                }
                if c == tag {
                    let entry_idx = self.slots[idx] as usize;
                    if self.hashes[entry_idx] == hash && eq(entry_idx) {
                        return Some(entry_idx);
                    }
                }
                idx = (idx + 1) & mask;
            }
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

        #[inline(never)]
        fn insert_new(&mut self, hash: u64) -> usize {
            let len = self.hashes.len();
            let cap = self.ctrl.len();
            if (len + self.tombstones + 1) * 4 >= cap * 3 {
                let needed = ((len + 1) * 4 / 3 + 1).max(8).next_power_of_two();
                let new_cap = if needed > cap { needed } else { cap.max(8) };
                self.rebuild_with_cap(new_cap);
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
            self.slots[idx] = len as u32;
            self.hashes.push(hash);
            len
        }

        #[inline(never)]
        fn remove_at(&mut self, hash: u64, eq: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
            let cap = self.ctrl.len();
            if cap == 0 {
                return None;
            }
            let mask = cap - 1;
            let tag = h2(hash);
            let mut idx = (hash as usize) & mask;
            let entry_idx = loop {
                let c = self.ctrl[idx];
                if c == EMPTY {
                    return None;
                }
                if c == tag {
                    let e = self.slots[idx] as usize;
                    if self.hashes[e] == hash && eq(e) {
                        self.ctrl[idx] = TOMBSTONE;
                        self.tombstones += 1;
                        break e;
                    }
                }
                idx = (idx + 1) & mask;
            };
            let last = self.hashes.len() - 1;
            self.hashes.swap_remove(entry_idx);
            if entry_idx != last {
                let moved_hash = self.hashes[entry_idx];
                let moved_tag = h2(moved_hash);
                let mut m = (moved_hash as usize) & mask;
                loop {
                    if self.ctrl[m] == moved_tag && self.slots[m] as usize == last {
                        self.slots[m] = entry_idx as u32;
                        break;
                    }
                    m = (m + 1) & mask;
                }
            }
            Some(entry_idx)
        }
    }

    pub struct HashMap<K, V> {
        table: RawIndexTable,
        keys: Vec<K>,
        values: Vec<V>,
        hasher: RandomState,
    }

    impl<K, V> Default for HashMap<K, V> {
        fn default() -> Self {
            Self { table: RawIndexTable::default(), keys: Vec::new(), values: Vec::new(), hasher: RandomState }
        }
    }

    impl<K, V> HashMap<K, V> {
        pub fn clear(&mut self) {
            self.table.clear();
            self.keys.clear();
            self.values.clear();
        }
    }

    impl<K: Eq + Hash, V> HashMap<K, V> {
        fn find_idx<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<usize>
        where
            K: Borrow<Q>,
        {
            let hash = self.hasher.hash_one(key);
            self.table.find(hash, &mut |i| self.keys[i].borrow() == key)
        }

        pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&V>
        where
            K: Borrow<Q>,
        {
            self.find_idx(key).map(|i| &self.values[i])
        }

        pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
        where
            K: Borrow<Q>,
        {
            self.find_idx(key).map(|i| &mut self.values[i])
        }

        pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
        where
            K: Borrow<Q>,
        {
            self.find_idx(key).is_some()
        }

        pub fn insert(&mut self, key: K, value: V) -> Option<V> {
            let hash = self.hasher.hash_one(&key);
            if let Some(i) = self.table.find(hash, &mut |i| self.keys[i] == key) {
                return Some(std::mem::replace(&mut self.values[i], value));
            }
            self.table.insert_new(hash);
            self.keys.push(key);
            self.values.push(value);
            None
        }

        pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
        where
            K: Borrow<Q>,
        {
            let hash = self.hasher.hash_one(key);
            let i = self.table.remove_at(hash, &mut |i| self.keys[i].borrow() == key)?;
            self.keys.swap_remove(i);
            Some(self.values.swap_remove(i))
        }

        pub fn entry(&mut self, key: K) -> Entry<'_, K, V> {
            let hash = self.hasher.hash_one(&key);
            if let Some(index) = self.table.find(hash, &mut |i| self.keys[i] == key) {
                Entry::Occupied { map: self, index }
            } else {
                Entry::Vacant { map: self, key, hash }
            }
        }
    }

    pub enum Entry<'a, K, V> {
        Occupied { map: &'a mut HashMap<K, V>, index: usize },
        Vacant { map: &'a mut HashMap<K, V>, key: K, hash: u64 },
    }

    impl<'a, K, V> Entry<'a, K, V> {
        pub fn or_insert_with<F: FnOnce() -> V>(self, default: F) -> &'a mut V {
            match self {
                Entry::Occupied { map, index } => &mut map.values[index],
                Entry::Vacant { map, key, hash } => {
                    let idx = map.table.insert_new(hash);
                    map.keys.push(key);
                    map.values.push(default());
                    &mut map.values[idx]
                }
            }
        }

        pub fn or_default(self) -> &'a mut V
        where
            V: Default,
        {
            self.or_insert_with(V::default)
        }
    }

    impl<K: Eq + Hash, V> FromIterator<(K, V)> for HashMap<K, V> {
        fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
            let mut map = Self::default();
            for (k, v) in iter {
                map.insert(k, v);
            }
            map
        }
    }

    pub struct HashSet<T> {
        map: HashMap<T, ()>,
    }

    impl<T> Default for HashSet<T> {
        fn default() -> Self {
            Self { map: HashMap::default() }
        }
    }

    impl<T> HashSet<T> {
        pub fn clear(&mut self) {
            self.map.clear();
        }
    }

    impl<T: Eq + Hash> HashSet<T> {
        pub fn contains<Q: Hash + Eq + ?Sized>(&self, value: &Q) -> bool
        where
            T: Borrow<Q>,
        {
            self.map.contains_key(value)
        }

        pub fn insert(&mut self, value: T) -> bool {
            self.map.insert(value, ()).is_none()
        }

        pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, value: &Q) -> bool
        where
            T: Borrow<Q>,
        {
            self.map.remove(value).is_some()
        }
    }
}
