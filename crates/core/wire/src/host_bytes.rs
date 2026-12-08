//! Bytes that stay in a JS `Uint8Array`, outside wasm memory.
//!
//! A tile worker's reply reaches the map's instance as JS arrays
//! ([`payload`](crate::payload)). The vertex and index arrays among them can
//! go from there to the GPU (`GPUQueue.writeBuffer`) without a copy in wasm
//! memory, and an encoded image to the browser's decoder; a reader that
//! needs the bytes themselves copies them in (`to_vec`, `to_pod_vec`). The
//! arrays that an instance sends start out as `HostBytes` too, copied out of
//! wasm memory once (`from_slice`).
//!
//! The buckets that hold them are `Send` and `Sync`, and a JS value is
//! neither, so a `HostBytes` is a key into a table of its thread. The
//! instance has only that thread.

/// Generational slab backed by a `const`-initializable `Vec`, avoiding
/// `LazyStorage` and `HashMap` monomorphizations for JS handle tables.
pub(crate) struct JsSlab<T> {
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
}

impl<T> JsSlab<T> {
    pub(crate) const fn new() -> Self {
        JsSlab { slots: Vec::new(), free: Vec::new() }
    }

    #[inline(never)]
    pub(crate) fn insert(&mut self, value: T) -> u64 {
        let (idx, generation) = if let Some(idx) = self.free.pop() {
            let slot = &mut self.slots[idx as usize];
            slot.0 = slot.0.wrapping_add(1);
            slot.1 = Some(value);
            (idx, slot.0)
        } else {
            let idx = self.slots.len() as u32;
            self.slots.push((0, Some(value)));
            (idx, 0)
        };
        (u64::from(generation) << 32) | u64::from(idx)
    }

    #[inline(never)]
    pub(crate) fn get(&self, key: u64) -> Option<&T> {
        let idx = key as u32 as usize;
        let generation = (key >> 32) as u32;
        let (slot_gen, slot_val) = self.slots.get(idx)?;
        (*slot_gen == generation).then_some(slot_val.as_ref()?)
    }

    #[inline(never)]
    pub(crate) fn remove(&mut self, key: u64) -> Option<T> {
        let idx = key as u32;
        let generation = (key >> 32) as u32;
        let slot = self.slots.get_mut(idx as usize)?;
        if slot.0 != generation {
            return None;
        }
        let value = slot.1.take()?;
        self.free.push(idx);
        Some(value)
    }
}

#[cfg(not(target_feature = "atomics"))]
pub(crate) struct SlabStore<T>(std::cell::UnsafeCell<JsSlab<T>>);

#[cfg(not(target_feature = "atomics"))]
#[expect(unsafe_code, reason = "wasm32 without atomics is single-threaded, avoiding thread_local! overhead")]
// SAFETY: `wasm32-unknown-unknown` without atomics has a single thread of
// execution, and `JsSlab` operations never invoke user callbacks while active.
unsafe impl<T> Sync for SlabStore<T> {}

#[cfg(not(target_feature = "atomics"))]
impl<T> SlabStore<T> {
    pub(crate) const fn new() -> Self {
        Self(std::cell::UnsafeCell::new(JsSlab::new()))
    }

    #[expect(unsafe_code, reason = "single-threaded wasm32 slab access")]
    pub(crate) fn insert(&self, value: T) -> u64 {
        // SAFETY: single-threaded wasm32; `JsSlab::insert` cannot re-enter.
        unsafe { (*self.0.get()).insert(value) }
    }

    #[expect(unsafe_code, reason = "single-threaded wasm32 slab access")]
    pub(crate) fn get_cloned(&self, key: u64) -> Option<T>
    where
        T: Clone,
    {
        // SAFETY: single-threaded wasm32; `JsSlab::get` + JS handle clone cannot re-enter.
        unsafe { (*self.0.get()).get(key).cloned() }
    }

    #[expect(unsafe_code, reason = "single-threaded wasm32 slab access")]
    pub(crate) fn remove(&self, key: u64) -> Option<T> {
        // SAFETY: single-threaded wasm32; `JsSlab::remove` cannot re-enter.
        unsafe { (*self.0.get()).remove(key) }
    }
}

#[cfg(not(target_feature = "atomics"))]
static ARRAYS: SlabStore<js_sys::Uint8Array> = SlabStore::new();

#[cfg(target_feature = "atomics")]
thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send JS Uint8Array table")]
    static ARRAYS: std::cell::RefCell<JsSlab<js_sys::Uint8Array>> = const { std::cell::RefCell::new(JsSlab::new()) };
}

/// A JS array's bytes, which live as long as this does.
pub struct HostBytes {
    key: u64,
    len: usize,
}

impl HostBytes {
    #[must_use]
    pub fn new(array: js_sys::Uint8Array) -> Self {
        let len = array.length() as usize;
        #[cfg(not(target_feature = "atomics"))]
        let key = ARRAYS.insert(array);
        #[cfg(target_feature = "atomics")]
        let key = ARRAYS.with(|arrays| arrays.borrow_mut().insert(array));
        HostBytes { key, len }
    }

    /// A copy of `bytes` in a new JS array, which a host can transfer.
    #[must_use]
    pub fn from_slice(bytes: &[u8]) -> Self {
        HostBytes::new(js_sys::Uint8Array::from(bytes))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The array, or `None` on a thread other than the one that made it.
    #[must_use]
    pub fn array(&self) -> Option<js_sys::Uint8Array> {
        #[cfg(not(target_feature = "atomics"))]
        let array = ARRAYS.get_cloned(self.key);
        #[cfg(target_feature = "atomics")]
        let array = ARRAYS.with(|arrays| arrays.borrow().get(self.key).cloned());
        debug_assert!(array.is_some(), "host bytes used on another thread");
        array
    }

    /// Takes the array out, to transfer it: `None` on a thread other than
    /// the one that made it.
    #[must_use]
    pub fn into_array(self) -> Option<js_sys::Uint8Array> {
        #[cfg(not(target_feature = "atomics"))]
        {
            ARRAYS.remove(self.key)
        }
        #[cfg(target_feature = "atomics")]
        {
            ARRAYS.with(|arrays| arrays.borrow_mut().remove(self.key))
        }
    }

    /// A copy of the bytes in wasm memory.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u8> {
        self.to_pod_vec()
    }

    /// A copy of the bytes in wasm memory, as plain values; `len` must be a
    /// whole number of them.
    #[must_use]
    pub fn to_pod_vec<T: bytemuck::Pod>(&self) -> Vec<T> {
        debug_assert!(self.len.is_multiple_of(size_of::<T>()));
        let mut values = vec![T::zeroed(); self.len / size_of::<T>()];
        if let Some(array) = self.array() {
            array.copy_to(bytemuck::cast_slice_mut(&mut values));
        }
        values
    }
}

impl Clone for HostBytes {
    /// Another key to the same array, whose bytes nothing changes.
    fn clone(&self) -> Self {
        self.array().map_or(HostBytes { key: u64::MAX, len: self.len }, HostBytes::new)
    }
}

impl Drop for HostBytes {
    fn drop(&mut self) {
        #[cfg(not(target_feature = "atomics"))]
        let _ = ARRAYS.remove(self.key);
        #[cfg(target_feature = "atomics")]
        // The table can be gone already when this drops as a thread exits.
        let _ = ARRAYS.try_with(|arrays| arrays.borrow_mut().remove(self.key));
    }
}

impl PartialEq for HostBytes {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.to_vec() == other.to_vec()
    }
}

impl Eq for HostBytes {}

impl std::fmt::Debug for HostBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            let _ = f;
            Ok(())
        }
        #[cfg(not(target_family = "wasm"))]
        f.debug_struct("HostBytes").field("len", &self.len).finish_non_exhaustive()
    }
}
