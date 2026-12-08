//! Resource ids that only the map that made them takes.

use std::marker::PhantomData;
#[cfg(target_family = "wasm")]
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(not(target_family = "wasm"))]
use slotmap::{DefaultKey, Key as _, KeyData};

use super::GpuError;

/// What an id is made of: its slot and the slot's version, and a tag of the
/// [`SlotMap`] that made it.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdData {
    slot: KeyData,
    map: u32,
}

/// What an id is made of on `wasm32`: a single non-zero `u64` packing
/// `(map: 16 | version: 24 | index: 24)` so every `*Id` and `Option<*Id>` fits
/// in one 8-byte Wasm `i64` register.
///
/// Valid allocated ids have `version >= 1` (hence non-zero); [`Default`] uses
/// `raw = 1` (`version == 0`), which [`SlotMeta::check`] always rejects.
#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct IdData(NonZeroU64);

#[cfg(target_family = "wasm")]
impl Default for IdData {
    fn default() -> Self {
        Self(NonZeroU64::MIN)
    }
}

#[cfg(target_family = "wasm")]
impl IdData {
    fn pack(map: u16, version: u32, index: u32) -> Self {
        let raw = (u64::from(map) << 48) | (u64::from(version & 0xFF_FFFF) << 24) | u64::from(index & 0xFF_FFFF);
        Self(NonZeroU64::new(raw).unwrap_or(NonZeroU64::MIN))
    }
}

/// An id that a [`SlotMap`] hands out.
pub trait Id: Copy {
    /// The resource kind name used in [`GpuError::UnknownId`] and
    /// [`GpuError::InUse`].
    const KIND: &'static str;

    fn from_data(data: IdData) -> Self;
    fn data(self) -> IdData;
}

macro_rules! ids {
    ($($(#[$attribute:meta])* $name:ident => $kind:literal;)*) => {$(
        $(#[$attribute])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(IdData);

        impl Id for $name {
            const KIND: &'static str = $kind;

            fn from_data(data: IdData) -> $name {
                $name(data)
            }

            fn data(self) -> IdData {
                self.0
            }
        }
    )*};
}

ids! {
    /// A buffer a [`Gpu`](super::Gpu) owns.
    BufferId => "buffer";
    /// A texture a [`Gpu`](super::Gpu) owns.
    TextureId => "texture";
    /// A sampler a [`Gpu`](super::Gpu) owns.
    SamplerId => "sampler";
    /// A compiled program a [`Gpu`](super::Gpu) owns.
    ShaderId => "shader";
    /// A render pipeline a [`Gpu`](super::Gpu) owns.
    PipelineId => "pipeline";
    /// The buffers and textures a shader's draws bind, which a [`Gpu`](super::Gpu) owns.
    BindingsId => "bindings";
    /// The vertex and index buffers draws read, which a [`Gpu`](super::Gpu) owns.
    GeometryId => "geometry";
    /// A copy of a texture's texels out of a [`Gpu`](super::Gpu), which [`take_readback`](super::Gpu::take_readback) reads.
    ReadbackId => "readback";
}

/// Any id, which [`Gpu::destroy`](super::Gpu::destroy) takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceId {
    Buffer(BufferId),
    Texture(TextureId),
    Sampler(SamplerId),
    Shader(ShaderId),
    Pipeline(PipelineId),
    Bindings(BindingsId),
    Geometry(GeometryId),
    Readback(ReadbackId),
}

impl ResourceId {
    /// The resource kind name used in [`GpuError::UnknownId`] and
    /// [`GpuError::InUse`].
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            ResourceId::Buffer(_) => BufferId::KIND,
            ResourceId::Texture(_) => TextureId::KIND,
            ResourceId::Sampler(_) => SamplerId::KIND,
            ResourceId::Shader(_) => ShaderId::KIND,
            ResourceId::Pipeline(_) => PipelineId::KIND,
            ResourceId::Bindings(_) => BindingsId::KIND,
            ResourceId::Geometry(_) => GeometryId::KIND,
            ResourceId::Readback(_) => ReadbackId::KIND,
        }
    }
}

macro_rules! resource_ids {
    ($($name:ident($id:ident),)*) => {$(
        impl From<$id> for ResourceId {
            fn from(id: $id) -> ResourceId {
                ResourceId::$name(id)
            }
        }
    )*};
}

resource_ids! {
    Buffer(BufferId),
    Texture(TextureId),
    Sampler(SamplerId),
    Shader(ShaderId),
    Pipeline(PipelineId),
    Bindings(BindingsId),
    Geometry(GeometryId),
    Readback(ReadbackId),
}

fn next_map_tag() -> u32 {
    static NEXT_MAP: AtomicU32 = AtomicU32::new(0);
    NEXT_MAP.fetch_add(1, Ordering::Relaxed)
}

/// A [`slotmap::SlotMap`] wrapper that tags keys with a per-map identifier.
///
/// Lookups using a key from a different `SlotMap` instance return `None`, behaving the same as removed keys.
/// [`Gpu`](super::Gpu) stores each resource type in its own `SlotMap` so that passing an ID from another backend fails with [`GpuError::UnknownId`](super::GpuError::UnknownId).
#[cfg(not(target_family = "wasm"))]
pub struct SlotMap<K, V> {
    map: slotmap::SlotMap<DefaultKey, V>,
    tag: u32,
    key: PhantomData<fn(K) -> K>,
}

#[cfg(not(target_family = "wasm"))]
impl<K: Id, V> SlotMap<K, V> {
    /// An empty map, with a tag of its own.
    #[must_use]
    pub fn with_key() -> SlotMap<K, V> {
        let map = slotmap::SlotMap::with_key();
        SlotMap { map, tag: next_map_tag(), key: PhantomData }
    }

    /// The slot of `key`, if this map made it.
    fn slot(&self, key: K) -> Option<DefaultKey> {
        let data = key.data();
        (data.map == self.tag).then(|| data.slot.into())
    }

    pub fn insert(&mut self, value: V) -> K {
        let slot = self.map.insert(value);
        K::from_data(IdData { slot: slot.data(), map: self.tag })
    }

    pub fn get(&self, key: K) -> Option<&V> {
        self.map.get(self.slot(key)?)
    }

    pub fn get_mut(&mut self, key: K) -> Option<&mut V> {
        let slot = self.slot(key)?;
        self.map.get_mut(slot)
    }

    /// The entry for `key`, or [`GpuError::UnknownId`] naming `K::KIND`.
    pub fn require(&self, key: K) -> Result<&V, GpuError> {
        self.get(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    /// The mutable entry for `key`, or [`GpuError::UnknownId`] naming `K::KIND`.
    pub fn require_mut(&mut self, key: K) -> Result<&mut V, GpuError> {
        self.get_mut(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    /// Fails with [`GpuError::UnknownId`] if `key` isn't in this map.
    pub fn check(&self, key: K) -> Result<(), GpuError> {
        if self.contains_key(key) { Ok(()) } else { Err(GpuError::UnknownId(K::KIND)) }
    }

    pub fn contains_key(&self, key: K) -> bool {
        self.get(key).is_some()
    }

    pub fn remove(&mut self, key: K) -> Option<V> {
        let slot = self.slot(key)?;
        self.map.remove(slot)
    }

    /// Removes and returns the entry for `key`, or [`GpuError::UnknownId`]
    /// naming `K::KIND`.
    pub fn take(&mut self, key: K) -> Result<V, GpuError> {
        self.remove(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    /// Removes every entry, and returns them.
    pub fn drain(&mut self) -> impl Iterator<Item = (K, V)> + '_ {
        let tag = self.tag;
        self.map.drain().map(move |(slot, value)| (K::from_data(IdData { slot: slot.data(), map: tag }), value))
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.map.values()
    }
}

/// Non-generic generational metadata shared across every `SlotMap<K, V>` on
/// `wasm32` so slot allocation, tag/version checks, and free-list updates
/// compile once rather than per GPU resource type.
#[cfg(target_family = "wasm")]
struct SlotMeta {
    versions: Vec<u32>,
    free: Vec<u32>,
    len: usize,
    tag: u16,
}

#[cfg(target_family = "wasm")]
impl SlotMeta {
    #[inline(never)]
    fn new() -> Self {
        Self { versions: Vec::new(), free: Vec::new(), len: 0, tag: next_map_tag() as u16 }
    }

    #[inline(never)]
    fn alloc(&mut self) -> (usize, bool, IdData) {
        self.len += 1;
        let (index, reused, version) = if let Some(index) = self.free.pop() {
            let version = self.versions.get(index as usize).copied().unwrap_or(1);
            (index, true, version)
        } else {
            let index = self.versions.len() as u32;
            self.versions.push(1);
            (index, false, 1)
        };
        (index as usize, reused, IdData::pack(self.tag, version, index))
    }

    #[inline(never)]
    fn check(&self, data: IdData) -> Option<usize> {
        let raw = data.0.get();
        let tag = (raw >> 48) as u16;
        let version = ((raw >> 24) as u32) & 0xFF_FFFF;
        if tag != self.tag || version == 0 {
            return None;
        }
        let index = (raw as u32 & 0xFF_FFFF) as usize;
        (*self.versions.get(index)? == version).then_some(index)
    }

    #[inline(never)]
    fn free(&mut self, data: IdData) -> Option<usize> {
        let index = self.check(data)?;
        if let Some(v) = self.versions.get_mut(index) {
            let next = (*v + 1) & 0xFF_FFFF;
            *v = if next == 0 { 1 } else { next };
        }
        self.free.push(index as u32);
        self.len -= 1;
        Some(index)
    }

    #[inline(never)]
    fn reset(&mut self) -> (u16, Vec<u32>) {
        let tag = self.tag;
        self.tag = next_map_tag() as u16;
        self.len = 0;
        self.free.clear();
        (tag, std::mem::take(&mut self.versions))
    }
}

/// Compact generational slab used on `wasm32` to avoid monomorphizing
/// `slotmap::SlotMap` per GPU resource type.
#[cfg(target_family = "wasm")]
pub struct SlotMap<K, V> {
    meta: SlotMeta,
    values: Vec<Option<V>>,
    key: PhantomData<fn(K) -> K>,
}

#[cfg(target_family = "wasm")]
impl<K: Id, V> SlotMap<K, V> {
    #[must_use]
    pub fn with_key() -> SlotMap<K, V> {
        SlotMap { meta: SlotMeta::new(), values: Vec::new(), key: PhantomData }
    }

    pub fn insert(&mut self, value: V) -> K {
        let (index, reused, data) = self.meta.alloc();
        if reused {
            if let Some(slot) = self.values.get_mut(index) {
                *slot = Some(value);
            }
        } else {
            self.values.push(Some(value));
        }
        K::from_data(data)
    }

    pub fn get(&self, key: K) -> Option<&V> {
        let index = self.meta.check(key.data())?;
        self.values.get(index)?.as_ref()
    }

    pub fn get_mut(&mut self, key: K) -> Option<&mut V> {
        let index = self.meta.check(key.data())?;
        self.values.get_mut(index)?.as_mut()
    }

    pub fn require(&self, key: K) -> Result<&V, GpuError> {
        self.get(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    pub fn require_mut(&mut self, key: K) -> Result<&mut V, GpuError> {
        self.get_mut(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    pub fn check(&self, key: K) -> Result<(), GpuError> {
        if self.contains_key(key) { Ok(()) } else { Err(GpuError::UnknownId(K::KIND)) }
    }

    pub fn contains_key(&self, key: K) -> bool {
        self.meta.check(key.data()).is_some()
    }

    pub fn remove(&mut self, key: K) -> Option<V> {
        let index = self.meta.free(key.data())?;
        self.values.get_mut(index)?.take()
    }

    pub fn take(&mut self, key: K) -> Result<V, GpuError> {
        self.remove(key).ok_or(GpuError::UnknownId(K::KIND))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.meta.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.meta.len == 0
    }

    pub fn clear(&mut self) {
        let _ = self.meta.reset();
        self.values.clear();
    }

    pub fn drain(&mut self) -> Drain<'_, K, V> {
        let (tag, versions) = self.meta.reset();
        Drain { iter: self.values.drain(..), versions, index: 0, tag, key: PhantomData }
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.values.iter().filter_map(Option::as_ref)
    }
}

#[cfg(target_family = "wasm")]
pub struct Drain<'a, K, V> {
    iter: std::vec::Drain<'a, Option<V>>,
    versions: Vec<u32>,
    index: u32,
    tag: u16,
    key: PhantomData<fn(K) -> K>,
}

#[cfg(target_family = "wasm")]
impl<K: Id, V> Iterator for Drain<'_, K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        for value in self.iter.by_ref() {
            let index = self.index;
            self.index += 1;
            if let Some(value) = value {
                let version = self.versions.get(index as usize).copied().unwrap_or(1);
                return Some((K::from_data(IdData::pack(self.tag, version, index)), value));
            }
        }
        None
    }
}

impl<K: Id, V> Default for SlotMap<K, V> {
    fn default() -> SlotMap<K, V> {
        SlotMap::with_key()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_finds_only_its_own_ids() {
        let mut first: SlotMap<BufferId, &str> = SlotMap::with_key();
        let mut second: SlotMap<BufferId, &str> = SlotMap::with_key();
        let a = first.insert("a");
        let b = second.insert("b");
        assert_eq!(first.get(a), Some(&"a"));
        assert_eq!(first.get(b), None, "the first slot of another map");
        assert_eq!(second.remove(a), None);
        assert_eq!(second.get(b), Some(&"b"));
        assert_eq!(first.get(BufferId::default()), None);
        assert_eq!(first.remove(a), Some("a"));
        assert_eq!(first.get(a), None);
    }
}
