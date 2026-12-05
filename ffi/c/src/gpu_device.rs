//! `gpu_device.h`'s handles: the table of the GPU devices that callers hold.
//! tools/binding-gen generates the functions (`exports::gpu_device`).

use mln_ffi_runtime::api::gpu_device::GpuDevice;

use crate::error::Error;
use crate::generated::types::mln_gpu_device;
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

    fn adopt(device: Self) -> GpuDevice {
        device
    }
}

/// Releases `device`, as `mln_gpu_device_release()` does. Sessions on the
/// device hold it until they end.
pub(crate) fn release(device: mln_gpu_device) -> Result<(), Error> {
    handles::remove::<GpuDevice>(device).map(drop)
}
