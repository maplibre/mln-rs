//! Steady-state `wgpu::RenderBundle` caching for contiguous draw runs.
//!
//! Consecutive draws within one render pass that share WebGPU dynamic state
//! (`viewport` depth range, `scissor`, `stencil_reference`, `blend_constant`)
//! form a draw run. After a run of at least [`MIN_BUNDLE_DRAWS`] draws repeats
//! once (2-hit promotion hysteresis), it is recorded into a `wgpu::RenderBundle`
//! and replayed with a single `execute_bundles` call on subsequent frames.
//!
//! Cached bundles track reverse dependencies on every `PipelineId`,
//! `BindingsId`, and `GeometryId` they reference so `WebGpu::destroy` evicts
//! invalidated bundles immediately rather than retaining GPU resources.

use std::hash::{BuildHasher, Hash, Hasher};

use mln_gfx::gpu::{BindingsId, Draw, GeometryId, PipelineId, ResourceId};
use mln_gfx::util_hash::RandomState;

/// Minimum draws in a constant-dynamic-state run before bundling pays off.
/// WebGPU is primarily targeted at browsers, where JS/IPC encoding overhead
/// makes even 2-draw runs worthwhile once steady-state.
pub(crate) const MIN_BUNDLE_DRAWS: usize = 2;

/// Maximum cached `wgpu::RenderBundle` entries before LRU eviction.
const MAX_CACHED_BUNDLES: usize = 256;

/// Maximum run hashes remembered for 2-hit promotion hysteresis.
const MAX_SEEN_HASHES: usize = 512;

/// Attachment formats a cached render bundle is compatible with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BundleFormats<F> {
    pub(crate) color: Option<F>,
    pub(crate) depth_stencil: Option<F>,
}

/// The non-dynamic state of a single draw call inside a bundle run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BundleDraw {
    pub(crate) pipeline: PipelineId,
    pub(crate) bindings: BindingsId,
    pub(crate) geometry: GeometryId,
    pub(crate) first_index: u32,
    pub(crate) index_count: u32,
    pub(crate) base_vertex: u16,
    pub(crate) first_instance: u32,
    pub(crate) instance_count: u32,
    pub(crate) global_index: u32,
}

impl From<&Draw> for BundleDraw {
    fn from(draw: &Draw) -> Self {
        BundleDraw {
            pipeline: draw.pipeline,
            bindings: draw.bindings,
            geometry: draw.geometry,
            first_index: draw.first_index,
            index_count: draw.index_count,
            base_vertex: draw.base_vertex,
            first_instance: draw.first_instance,
            instance_count: draw.instance_count,
            global_index: draw.global_index,
        }
    }
}

struct CachedBundle<F, B> {
    hash: u64,
    formats: BundleFormats<F>,
    draws: Vec<BundleDraw>,
    bundle: B,
    last_used: u32,
}

impl<F, B> CachedBundle<F, B> {
    fn references(&self, resource: ResourceId) -> bool {
        match resource {
            ResourceId::Pipeline(id) => self.draws.iter().any(|d| d.pipeline == id),
            ResourceId::Bindings(id) => self.draws.iter().any(|d| d.bindings == id),
            ResourceId::Geometry(id) => self.draws.iter().any(|d| d.geometry == id),
            _ => false,
        }
    }
}

/// Result of looking up a draw run in [`BundleCache`].
pub(crate) enum Lookup<'a, B> {
    /// Cached bundle ready for `execute_bundles`.
    Hit(&'a B),
    /// First time this run was seen; draw directly without recording a bundle.
    FirstSight,
    /// Run has repeated; caller should record a render bundle and pass
    /// it to [`BundleCache::insert`].
    Promote { hash: u64 },
}

/// Bounded LRU cache of render bundles with 2-hit promotion hysteresis
/// and dependency eviction on resource destruction.
pub(crate) struct BundleCache<F, B> {
    hasher: RandomState,
    tick: u32,
    entries: Vec<CachedBundle<F, B>>,
    seen: Vec<u64>,
    seen_next: usize,
    #[cfg(not(target_family = "wasm"))]
    disabled: bool,
    #[cfg(test)]
    pub(crate) hits: usize,
    #[cfg(test)]
    pub(crate) promotions: usize,
}

impl<F, B> Default for BundleCache<F, B> {
    fn default() -> Self {
        Self {
            #[cfg_attr(
                target_family = "wasm",
                expect(clippy::default_constructed_unit_structs, reason = "RandomState is non-unit on native")
            )]
            hasher: RandomState::default(),
            tick: 0,
            entries: Vec::new(),
            seen: Vec::new(),
            seen_next: 0,
            #[cfg(not(target_family = "wasm"))]
            disabled: false,
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            promotions: 0,
        }
    }
}

impl<F: Copy + Eq + Hash, B> BundleCache<F, B> {
    fn hash_run(&self, formats: BundleFormats<F>, draws: &[BundleDraw]) -> u64 {
        let mut state = self.hasher.build_hasher();
        formats.hash(&mut state);
        draws.hash(&mut state);
        state.finish()
    }

    /// Disables further bundle caching for this `WebGpu` instance and drops
    /// cached bundles, used after a native `wgpu` bundle recording panic so
    /// repeated runs do not retry promotion and leak registry entries.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn disable(&mut self) {
        self.disabled = true;
        self.clear();
    }

    /// Looks up `(formats, draws)` without heap allocation on a cache hit.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn lookup(&mut self, formats: BundleFormats<F>, draws: &[BundleDraw]) -> Lookup<'_, B> {
        #[cfg(not(target_family = "wasm"))]
        if self.disabled {
            return Lookup::FirstSight;
        }
        let hash = self.hash_run(formats, draws);
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        if let Some(entry) =
            self.entries.iter_mut().find(|e| e.hash == hash && e.formats == formats && e.draws.as_slice() == draws)
        {
            entry.last_used = tick;
            #[cfg(test)]
            {
                self.hits += 1;
            }
            Lookup::Hit(&entry.bundle)
        } else if self.seen.contains(&hash) {
            Lookup::Promote { hash }
        } else {
            if self.seen.len() < MAX_SEEN_HASHES {
                self.seen.push(hash);
            } else {
                self.seen[self.seen_next] = hash;
                self.seen_next = (self.seen_next + 1) % MAX_SEEN_HASHES;
            }
            Lookup::FirstSight
        }
    }

    /// Stores a newly recorded bundle for `(formats, draws)` under `hash` and
    /// returns a reference to it for immediate `execute_bundles`.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn insert(&mut self, hash: u64, formats: BundleFormats<F>, draws: &[BundleDraw], bundle: B) -> &B {
        if self.entries.len() >= MAX_CACHED_BUNDLES {
            let mut oldest = 0;
            for i in 1..self.entries.len() {
                if self.entries[i].last_used < self.entries[oldest].last_used {
                    oldest = i;
                }
            }
            self.entries.swap_remove(oldest);
        }
        #[cfg(test)]
        {
            self.promotions += 1;
        }
        self.entries.push(CachedBundle { hash, formats, draws: draws.to_vec(), bundle, last_used: self.tick });
        &self.entries[self.entries.len() - 1].bundle
    }

    /// Evicts every cached bundle that references `resource`.
    pub(crate) fn evict_resource(&mut self, resource: ResourceId) {
        if matches!(resource, ResourceId::Pipeline(_) | ResourceId::Bindings(_) | ResourceId::Geometry(_)) {
            let mut i = self.entries.len();
            while i > 0 {
                i -= 1;
                if self.entries[i].references(resource) {
                    self.entries.swap_remove(i);
                }
            }
        }
    }

    /// Drops every cached bundle (e.g. when the global index table buffer grows).
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.seen.clear();
        self.seen_next = 0;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}
