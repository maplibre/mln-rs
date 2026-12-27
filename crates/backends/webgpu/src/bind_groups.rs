//! Deduplicating cache for WebGPU bind groups with bounded idle LRU eviction
//! and reverse-dependency invalidation on resource destruction.

use std::hash::{BuildHasher, Hash, Hasher};

use mln_gfx::util_hash::{HashMap, RandomState};

/// Maximum cached bind group entries before evicting an idle entry.
const MAX_CACHED_BIND_GROUPS: usize = 512;

struct CachedBindGroup<D, G> {
    hash: u64,
    layout: u32,
    data: Vec<u32>,
    group: G,
    last_used: u64,
    deps: Vec<D>,
}

/// Caches bind groups keyed by `(layout, packed_entries)` so repeated
/// `create_bindings` calls with identical layouts and resources reuse the
/// same `GPUBindGroup` handle.
///
/// Tracks reverse dependencies on every referenced resource (`D`) so
/// [`evict_dep`](Self::evict_dep) drops cached entries before their backing
/// buffers, textures, or samplers are destroyed.
pub(crate) struct BindGroupCache<D, G> {
    hasher: RandomState,
    tick: u64,
    live: usize,
    entries: Vec<Option<CachedBindGroup<D, G>>>,
    free: Vec<usize>,
    buckets: HashMap<u64, Vec<usize>>,
    dependents: HashMap<D, Vec<usize>>,
}

impl<D, G> Default for BindGroupCache<D, G> {
    fn default() -> Self {
        Self {
            hasher: RandomState::default(),
            tick: 0,
            live: 0,
            entries: Vec::new(),
            free: Vec::new(),
            buckets: HashMap::default(),
            dependents: HashMap::default(),
        }
    }
}

impl<D: Copy + Eq + Hash, G: Clone> BindGroupCache<D, G> {
    fn hash_key(&self, layout: u32, data: &[u32]) -> u64 {
        let mut state = self.hasher.build_hasher();
        layout.hash(&mut state);
        data.hash(&mut state);
        state.finish()
    }

    /// Returns a cached bind group matching `(layout, data)`, or invokes
    /// `create` to allocate and cache a new one tracked against `deps`.
    ///
    /// When the cache is at capacity, only entries where `is_idle` holds are
    /// evicted so live bindings with identical descriptors continue sharing
    /// the same handle.
    pub(crate) fn get_or_insert<F>(
        &mut self,
        layout: u32,
        data: &[u32],
        deps: &[D],
        is_idle: impl Fn(&G) -> bool,
        create: F,
    ) -> G
    where
        F: FnOnce() -> G,
    {
        let hash = self.hash_key(layout, data);
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let hit_slot = self.buckets.get(&hash).and_then(|slots| {
            slots.iter().copied().find(|&slot| {
                self.entries
                    .get(slot)
                    .and_then(Option::as_ref)
                    .is_some_and(|entry| entry.layout == layout && entry.data.as_slice() == data)
            })
        });
        if let Some(slot) = hit_slot
            && let Some(Some(entry)) = self.entries.get_mut(slot)
        {
            entry.last_used = tick;
            return entry.group.clone();
        }
        if self.live >= MAX_CACHED_BIND_GROUPS {
            self.evict_oldest_idle(&is_idle);
        }
        let group = create();
        let mut unique_deps = Vec::with_capacity(deps.len());
        for &dep in deps {
            if !unique_deps.contains(&dep) {
                unique_deps.push(dep);
            }
        }
        let slot = if let Some(slot) = self.free.pop() {
            slot
        } else {
            self.entries.push(None);
            self.entries.len() - 1
        };
        for &dep in &unique_deps {
            self.dependents.entry(dep).or_default().push(slot);
        }
        self.buckets.entry(hash).or_default().push(slot);
        self.live += 1;
        self.entries[slot] = Some(CachedBindGroup {
            hash,
            layout,
            data: data.to_vec(),
            group: group.clone(),
            last_used: tick,
            deps: unique_deps,
        });
        group
    }

    /// Evicts every cached bind group referencing `dep`.
    pub(crate) fn evict_dep(&mut self, dep: D) {
        let Some(slots) = self.dependents.remove(&dep) else {
            return;
        };
        for slot in slots {
            self.remove_slot(slot, Some(dep));
        }
    }

    fn evict_oldest_idle(&mut self, is_idle: &impl Fn(&G) -> bool) {
        let oldest = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(slot, entry)| {
                entry.as_ref().filter(|entry| is_idle(&entry.group)).map(|entry| (slot, entry.last_used))
            })
            .min_by_key(|&(_, last_used)| last_used)
            .map(|(slot, _)| slot);
        if let Some(slot) = oldest {
            self.remove_slot(slot, None);
        }
    }

    fn remove_slot(&mut self, slot: usize, skip_dep: Option<D>) {
        let Some(entry) = self.entries.get_mut(slot).and_then(Option::take) else {
            return;
        };
        self.live = self.live.saturating_sub(1);
        self.free.push(slot);
        if let Some(slots) = self.buckets.get_mut(&entry.hash) {
            slots.retain(|&s| s != slot);
            if slots.is_empty() {
                self.buckets.remove(&entry.hash);
            }
        }
        for dep in entry.deps {
            if Some(dep) == skip_dep {
                continue;
            }
            if let Some(slots) = self.dependents.get_mut(&dep) {
                slots.retain(|&s| s != slot);
                if slots.is_empty() {
                    self.dependents.remove(&dep);
                }
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.live
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn reuses_identical_layout_and_entries() {
        let mut cache = BindGroupCache::<u32, Rc<u32>>::default();
        let mut created = 0u32;
        let a = cache.get_or_insert(
            1,
            &[0, 0, 10, 0, 64],
            &[10],
            |g| Rc::strong_count(g) == 1,
            || {
                created += 1;
                Rc::new(created)
            },
        );
        let b = cache.get_or_insert(
            1,
            &[0, 0, 10, 0, 64],
            &[10],
            |g| Rc::strong_count(g) == 1,
            || {
                created += 1;
                Rc::new(created)
            },
        );
        assert_eq!(*a, *b);
        assert_eq!(created, 1);

        // Different layout does not collide with identical entries.
        let c = cache.get_or_insert(
            2,
            &[0, 0, 10, 0, 64],
            &[10],
            |g| Rc::strong_count(g) == 1,
            || {
                created += 1;
                Rc::new(created)
            },
        );
        assert_ne!(*a, *c);
        assert_eq!(created, 2);
    }

    #[test]
    fn evicts_dependents_on_resource_destroy() {
        let mut cache = BindGroupCache::<u32, Rc<u32>>::default();
        let mut created = 0u32;
        let a = cache.get_or_insert(
            1,
            &[0, 0, 10, 0, 64],
            &[10, 20],
            |g| Rc::strong_count(g) == 1,
            || {
                created += 1;
                Rc::new(created)
            },
        );
        drop(a);
        assert_eq!(cache.len(), 1);

        cache.evict_dep(20);
        assert_eq!(cache.len(), 0);

        let b = cache.get_or_insert(
            1,
            &[0, 0, 10, 0, 64],
            &[10, 20],
            |g| Rc::strong_count(g) == 1,
            || {
                created += 1;
                Rc::new(created)
            },
        );
        assert_eq!(*b, 2);
        assert_eq!(created, 2);
    }

    #[test]
    fn lru_evicts_only_idle_entries() {
        let mut cache = BindGroupCache::<u32, Rc<u32>>::default();
        let mut next = 0u32;
        let held = cache.get_or_insert(
            1,
            &[0],
            &[0],
            |g| Rc::strong_count(g) == 1,
            || {
                next += 1;
                Rc::new(next)
            },
        );
        // Fill remaining slots with idle entries (dropped immediately).
        for i in 1..MAX_CACHED_BIND_GROUPS as u32 {
            let _ = cache.get_or_insert(
                1,
                &[i],
                &[i],
                |g| Rc::strong_count(g) == 1,
                || {
                    next += 1;
                    Rc::new(next)
                },
            );
        }
        assert_eq!(cache.len(), MAX_CACHED_BIND_GROUPS);

        // Inserting one more evicts the oldest idle entry (i = 1), keeping `held` (i = 0).
        let _ = cache.get_or_insert(
            1,
            &[9999],
            &[9999],
            |g| Rc::strong_count(g) == 1,
            || {
                next += 1;
                Rc::new(next)
            },
        );
        assert_eq!(cache.len(), MAX_CACHED_BIND_GROUPS);

        let held_again = cache.get_or_insert(
            1,
            &[0],
            &[0],
            |g| Rc::strong_count(g) == 1,
            || {
                next += 1;
                Rc::new(next)
            },
        );
        assert_eq!(*held, *held_again);
    }
}
