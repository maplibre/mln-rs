//! `gpu_device.h`'s handles: the table of the GPU devices that callers hold,
//! and the GPU sync kinds of the render sessions' and frames' C types.
//! tools/binding-gen generates the functions (`exports::gpu_device`).

use ::mln_runtime::{Device, SyncKind, SyncKinds};
use mln_ffi_runtime::api::gpu_device::GpuDevice;

use crate::error::Error;
use crate::generated::types;
use crate::generated::types::{mln_gpu_device, mln_gpu_sync_kind_flags};
use crate::handles::{self, CObject, HandleKind, HandleTable};

static DEVICES: HandleTable<GpuDevice> = HandleTable::new(HandleKind::GpuDevice);

impl CObject for GpuDevice {
    type Entry = GpuDevice;

    fn table() -> &'static HandleTable<GpuDevice> {
        &DEVICES
    }

    fn object(entry: &GpuDevice) -> Self {
        entry.clone()
    }

    fn adopt(device: Self) -> Result<GpuDevice, Error> {
        Ok(device)
    }
}

/// The device that `device` names, or `None` for the null handle.
pub(crate) fn resolve(device: mln_gpu_device) -> Result<Option<Device>, Error> {
    Ok(handles::resolve_nullable::<GpuDevice>(device)?.map(|device| device.inner().clone()))
}

/// The `mln_gpu_sync_kind` of each kind.
pub(crate) const SYNC_KINDS: &[(SyncKind, u32, mln_gpu_sync_kind_flags)] = &[
    (SyncKind::CpuComplete, types::MLN_GPU_SYNC_KIND_CPU_COMPLETE, types::MLN_GPU_SYNC_KIND_FLAG_CPU_COMPLETE),
    (SyncKind::OpenGlFence, types::MLN_GPU_SYNC_KIND_OPEN_GL_FENCE, types::MLN_GPU_SYNC_KIND_FLAG_OPEN_GL_FENCE),
    (SyncKind::QueueOrder, types::MLN_GPU_SYNC_KIND_QUEUE_ORDER, types::MLN_GPU_SYNC_KIND_FLAG_QUEUE_ORDER),
    (
        SyncKind::VulkanTimelineSemaphore,
        types::MLN_GPU_SYNC_KIND_VULKAN_TIMELINE_SEMAPHORE,
        types::MLN_GPU_SYNC_KIND_FLAG_VULKAN_TIMELINE_SEMAPHORE,
    ),
    (SyncKind::SyncFd, types::MLN_GPU_SYNC_KIND_SYNC_FD, types::MLN_GPU_SYNC_KIND_FLAG_SYNC_FD),
    (
        SyncKind::MetalSharedEvent,
        types::MLN_GPU_SYNC_KIND_METAL_SHARED_EVENT,
        types::MLN_GPU_SYNC_KIND_FLAG_METAL_SHARED_EVENT,
    ),
    (SyncKind::D3d12Fence, types::MLN_GPU_SYNC_KIND_D3D12_FENCE, types::MLN_GPU_SYNC_KIND_FLAG_D3D12_FENCE),
];

/// The flags of `kinds`.
pub(crate) fn sync_flags(kinds: SyncKinds) -> mln_gpu_sync_kind_flags {
    SYNC_KINDS.iter().filter(|(kind, _, _)| kinds.contains(*kind)).fold(0, |flags, (_, _, flag)| flags | flag)
}

/// The kinds that `flags` names.
pub(crate) fn sync_kinds(flags: mln_gpu_sync_kind_flags) -> SyncKinds {
    SYNC_KINDS
        .iter()
        .filter(|(_, _, flag)| flags & flag != 0)
        .fold(SyncKinds::NONE, |kinds, (kind, _, _)| kinds.with(*kind))
}

/// The `mln_gpu_sync_kind` of `kind`.
pub(crate) fn sync_kind_value(kind: SyncKind) -> u32 {
    SYNC_KINDS.iter().find(|(known, _, _)| *known == kind).map_or(0, |(_, value, _)| *value)
}

/// The kind that a `mln_gpu_sync_kind` names.
pub(crate) fn sync_kind_of(value: u32) -> Option<SyncKind> {
    SYNC_KINDS.iter().find(|(_, known, _)| *known == value).map(|(kind, _, _)| *kind)
}

/// Releases `device`, as `mln_gpu_device_release()` does. Sessions on the
/// device hold it until they end.
pub(crate) fn release(device: mln_gpu_device) -> Result<(), Error> {
    handles::remove::<GpuDevice>(device).map(drop)
}
