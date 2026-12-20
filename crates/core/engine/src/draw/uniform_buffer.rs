use mln_gfx::gpu::{BufferUsage, Gpu};
use mln_gfx::shaders::bindings::{BlockBinding, PerBlock};

use crate::draw::buffer::Buffer;
use crate::draw::resources::Device;

/// Uniform and storage buffers by id, which their array owns: the owner of
/// the array drops the bindings made of a buffer that it replaces.
#[derive(Default)]
pub(crate) struct UniformBufferArray {
    buffers: PerBlock<Option<Buffer>>,
    /// Last bytes written to each uniform or storage slot, so unchanged
    /// per-layer and per-draw blocks skip redundant GPU writes on moving frames.
    cached_bytes: Vec<(BlockBinding, Vec<u8>)>,
    /// Failure epoch that `cached_bytes` is valid for.
    write_failure_epoch: u64,
    epoch: u64,
}

impl UniformBufferArray {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A number for the array's buffers: 0 until one is made, and whenever
    /// one is made, replaced or lost to a failed write, one that no other
    /// array of its device has had. Bindings of the array's buffers made at
    /// one epoch bind them while it lasts.
    #[must_use]
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The buffer `id`, if the array has one.
    pub(crate) fn get(&self, id: BlockBinding) -> Option<&Buffer> {
        self.buffers[id].as_ref()
    }

    /// Writes `data` to the uniform buffer `id`, first making one if there
    /// is none or `data` doesn't fit in it. Returns whether it replaced one,
    /// whose bindings the array's owner then drops.
    #[must_use]
    pub(crate) fn write_pod<T: bytemuck::Pod>(
        &mut self,
        gpu: &mut dyn Gpu,
        id: BlockBinding,
        data: &T,
        device: &mut Device,
    ) -> bool {
        self.write(gpu, id, bytemuck::bytes_of(data), false, device)
    }

    /// Writes `data`, the bytes of a block, to the uniform buffer `id`, as
    /// [`write_pod`](Self::write_pod) does.
    #[must_use]
    pub(crate) fn write_uniform(
        &mut self,
        gpu: &mut dyn Gpu,
        id: BlockBinding,
        data: &[u8],
        device: &mut Device,
    ) -> bool {
        self.write(gpu, id, data, false, device)
    }

    /// Writes `data` to the storage buffer `id`, as
    /// [`write_pod`](Self::write_pod) does.
    pub(crate) fn write_storage(
        &mut self,
        gpu: &mut dyn Gpu,
        id: BlockBinding,
        data: &[u8],
        device: &mut Device,
    ) -> bool {
        self.write(gpu, id, data, true, device)
    }

    fn write(&mut self, gpu: &mut dyn Gpu, id: BlockBinding, data: &[u8], storage: bool, device: &mut Device) -> bool {
        let usage = if storage { BufferUsage::Storage } else { BufferUsage::Uniform };
        let failure_epoch = device.write_failure_epoch();
        if self.write_failure_epoch != failure_epoch {
            self.cached_bytes.clear();
            self.write_failure_epoch = failure_epoch;
        }
        if self.buffers[id].as_ref().is_some_and(|b| b.usage() == usage && b.size() >= data.len())
            && self.cached_bytes.iter().any(|(slot, bytes)| *slot == id && bytes.as_slice() == data)
        {
            return false;
        }
        let slot = &mut self.buffers[id];
        let before = slot.as_ref().map(Buffer::id);
        let replaced = device.write_uniforms(gpu, slot, data, storage);
        if slot.as_ref().map(Buffer::id) != before {
            self.epoch = device.next_uniform_epoch();
        }
        if !device.failed() && slot.is_some() {
            if let Some((_, bytes)) = self.cached_bytes.iter_mut().find(|(k, _)| *k == id) {
                bytes.clear();
                bytes.extend_from_slice(data);
                if bytes.capacity() > data.len().saturating_mul(4).max(4096) {
                    bytes.shrink_to(data.len());
                }
            } else {
                self.cached_bytes.push((id, data.to_vec()));
            }
        } else {
            self.cached_bytes.retain(|(k, _)| *k != id);
        }
        replaced
    }
}

#[cfg(test)]
mod tests {
    use mln_gfx::shaders::bindings::{PAINT_PARAMS_ID, PROJECTION_ID};

    use super::*;
    use crate::tests::with_context;

    #[test]
    fn unchanged_uniform_and_storage_writes_are_skipped_until_data_usage_size_or_failure_changes() {
        with_context(|gpu, context| {
            let mut array = UniformBufferArray::new();
            let data = [1u8, 2, 3, 4, 5, 6, 7, 8];
            let changed = [9u8, 2, 3, 4, 5, 6, 7, 8];

            let _ = array.write_uniform(gpu, PAINT_PARAMS_ID, &data, context.device());
            assert_eq!(context.device().stats.num_uniform_updates, 1);

            // Identical uniform write is skipped.
            let _ = array.write_uniform(gpu, PAINT_PARAMS_ID, &data, context.device());
            assert_eq!(context.device().stats.num_uniform_updates, 1);

            // Different bytes write again.
            let _ = array.write_uniform(gpu, PAINT_PARAMS_ID, &changed, context.device());
            assert_eq!(context.device().stats.num_uniform_updates, 2);

            // Invalidating after a failed submission forces a rewrite of the same bytes.
            context.write_dynamic_vertices_again();
            let _ = array.write_uniform(gpu, PAINT_PARAMS_ID, &changed, context.device());
            assert_eq!(context.device().stats.num_uniform_updates, 3);

            // Switching usage from uniform to storage with identical bytes replaces the buffer and writes.
            let epoch_before = array.epoch();
            assert!(array.write_storage(gpu, PAINT_PARAMS_ID, &changed, context.device()));
            assert_ne!(array.epoch(), epoch_before);
            assert_eq!(context.device().stats.num_uniform_updates, 4);

            // Identical storage write is skipped.
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &changed, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 4);

            // Changed storage bytes write in place without replacing the buffer.
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &data, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 5);
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &data, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 5);

            // Growing past buffer capacity replaces the storage buffer and caches the new bytes.
            let larger = [7u8; 32];
            let epoch_before_grow = array.epoch();
            assert!(array.write_storage(gpu, PAINT_PARAMS_ID, &larger, context.device()));
            assert_ne!(array.epoch(), epoch_before_grow);
            assert_eq!(context.device().stats.num_uniform_updates, 6);
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &larger, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 6);

            // Shrinking writes the shorter slice, skips repeats, and writes again if grown back.
            let shorter = [7u8; 16];
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &shorter, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 7);
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &shorter, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 7);
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &larger, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 8);

            // Failure invalidation forces a rewrite of identical storage bytes too.
            context.write_dynamic_vertices_again();
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &larger, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 9);

            // Separate slots cache independently.
            assert!(!array.write_storage(gpu, PROJECTION_ID, &data, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 10);
            assert!(!array.write_storage(gpu, PROJECTION_ID, &data, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 10);
            assert!(!array.write_storage(gpu, PAINT_PARAMS_ID, &larger, context.device()));
            assert_eq!(context.device().stats.num_uniform_updates, 10);
        });
    }
}
