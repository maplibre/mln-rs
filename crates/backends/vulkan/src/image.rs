//! Host-allocated and engine-allocated Vulkan images published as dynamic
//! style images or image source frames.

use std::any::Any;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use mln_gfx::gpu::GpuImageSource;
use mln_gfx::{Error, ExportKind, ExportedImage, Size};
use parking_lot::Mutex;

use crate::device::Device;
use crate::exported_target;

/// Producer-ready synchronization attached to a [`VulkanImage`].
pub(crate) enum VulkanReady {
    /// A Vulkan timeline semaphore (`Some(value)`) or binary semaphore (`None`).
    Semaphore { semaphore: vk::Semaphore, value: Option<u64> },
    /// A Linux/Android sync file descriptor imported on first GPU copy.
    #[cfg(unix)]
    SyncFd(OwnedFd),
}

/// A host or engine-allocated 2D RGBA8 Vulkan image held through the last
/// submission that copies it.
pub struct VulkanImage {
    pub(crate) device: vk::Device,
    pub(crate) image: vk::Image,
    pub(crate) size: Size,
    pub(crate) layout: vk::ImageLayout,
    pub(crate) ready: Mutex<Option<VulkanReady>>,
    release: Option<(Device, vk::Semaphore, u64)>,
    release_armed: AtomicBool,
    _owner: Arc<dyn Any + Send + Sync>,
}

// SAFETY: Vulkan handles are opaque identifiers; all GPU reads follow the
// producer's synchronization and only the producer mutates pixels outside use.
unsafe impl Send for VulkanImage {}
// SAFETY: `ready` is guarded by a mutex and all consumers only read `image`.
unsafe impl Sync for VulkanImage {}

impl GpuImageSource for VulkanImage {}

impl VulkanImage {
    /// Imports the top level of a host image in `TRANSFER_SRC_OPTIMAL`.
    ///
    /// # Safety
    /// `image` must be a single-sample 2D `R8G8B8A8_UNORM` image of `size`
    /// made on `device` with `TRANSFER_SRC` usage, owned by its graphics queue
    /// family and ready for transfer reads in `TRANSFER_SRC_OPTIMAL` (or the
    /// layout set via [`Self::with_layout`]). Keep the allocation and its
    /// contents intact until `owner` drops or the release semaphore signals.
    pub unsafe fn new(device: &Device, image: vk::Image, size: Size, owner: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            device: device.ash_device().handle(),
            image,
            size,
            layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            ready: Mutex::new(None),
            release: None,
            release_armed: AtomicBool::new(false),
            _owner: owner,
        }
    }

    /// Declares the `VkImageLayout` that the host left `image` in before
    /// publication; the copy transitions it to `TRANSFER_SRC_OPTIMAL` and back
    /// when different.
    #[must_use]
    pub fn with_layout(mut self, layout: vk::ImageLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Waits on a Vulkan timeline semaphore (`Some(value)`) or binary semaphore
    /// (`None`) at the `TRANSFER` stage before copying from this image.
    ///
    /// # Safety
    /// `semaphore` must belong to the same `VkDevice` and remain valid until
    /// the copy submission finishes (or the image drops).
    pub unsafe fn wait_semaphore(&mut self, semaphore: vk::Semaphore, value: Option<u64>) {
        *self.ready.get_mut() = Some(VulkanReady::Semaphore { semaphore, value });
    }

    /// Imports and waits on a producer sync file descriptor before copying.
    #[cfg(unix)]
    pub fn wait_sync_fd(&mut self, fd: OwnedFd) {
        *self.ready.get_mut() = Some(VulkanReady::SyncFd(fd));
    }

    /// Signals a timeline semaphore on the host once no renderer can read this
    /// image again (after the last GPU copy finishes, or immediately when
    /// skipped, superseded, rejected, or cleared on device loss).
    ///
    /// # Safety
    /// `semaphore` must be a live timeline `VkSemaphore` on `device` until it
    /// reaches `value`.
    pub unsafe fn signal_release(&mut self, device: &Device, semaphore: vk::Semaphore, value: u64) {
        self.release = Some((device.clone(), semaphore, value));
        self.release_armed.store(true, Ordering::Release);
    }

    /// Cancels a previously armed [`Self::signal_release`] so dropping this
    /// image will not signal the semaphore.
    pub fn cancel_release(&self) {
        self.release_armed.store(false, Ordering::Release);
    }

    /// Takes back an unconsumed producer sync fd (e.g. if publishing failed
    /// synchronously before the renderer received the frame).
    #[cfg(unix)]
    pub fn take_ready_sync_fd(&self) -> Option<OwnedFd> {
        let mut ready = self.ready.lock();
        if matches!(&*ready, Some(VulkanReady::SyncFd(_)))
            && let Some(VulkanReady::SyncFd(fd)) = ready.take()
        {
            return Some(fd);
        }
        None
    }
}

impl Drop for VulkanImage {
    fn drop(&mut self) {
        if self.release_armed.load(Ordering::Acquire)
            && let Some((device, semaphore, value)) = &self.release
        {
            let info = vk::SemaphoreSignalInfo::default().semaphore(*semaphore).value(*value);
            // SAFETY: caller's contract on the timeline semaphore lifetime, and
            // `device` keeps the underlying `VkDevice` alive through this drop.
            let _ = unsafe { device.ash_device().signal_semaphore(&info) };
        }
    }
}

/// An engine-allocated writable RGBA8 2D Vulkan texture (optionally exported
/// for cross-API sharing), backing `mln_gpu_texture`.
pub struct AllocatedImage {
    size: Size,
    layout: vk::ImageLayout,
    storage: Arc<OwnedVkImage>,
}

struct OwnedVkImage {
    image: vk::Image,
    view: vk::ImageView,
    memory: vk::DeviceMemory,
    export: Option<ExportedImage>,
    #[cfg(target_os = "android")]
    _buffer: Option<crate::android_hardware_buffer::HardwareBuffer>,
    /// Kept inside `OwnedVkImage` so the `VkDevice` always outlives the
    /// image, view, and memory freed in `Drop`.
    device: Device,
}

// SAFETY: `OwnedVkImage` owns immutable Vulkan handles destroyed on final drop.
unsafe impl Send for OwnedVkImage {}
// SAFETY: read-only access to handles after creation.
unsafe impl Sync for OwnedVkImage {}

impl Drop for OwnedVkImage {
    fn drop(&mut self) {
        let vk_device = self.device.ash_device();
        // SAFETY: these objects belong exclusively to this allocation,
        // `self.device` keeps `VkDevice` alive until after `Drop::drop`
        // returns, and every GPU submission that copied from it holds an
        // Arc clone until its fence completes.
        unsafe {
            if self.view != vk::ImageView::null() {
                vk_device.destroy_image_view(self.view, None);
            }
            if self.image != vk::Image::null() {
                vk_device.destroy_image(self.image, None);
            }
            if self.memory != vk::DeviceMemory::null() {
                vk_device.free_memory(self.memory, None);
            }
        }
    }
}

impl AllocatedImage {
    /// Allocates a renderable, sampleable, copyable `R8G8B8A8_UNORM` 2D image
    /// on `device`. When `export` is `Some`, exports its memory in that kind
    /// (`OpaqueFd`, `DmaBuf`, or `AndroidHardwareBuffer`).
    pub fn allocate(
        device: &Device,
        size: Size,
        export: Option<ExportKind>,
        android_usage: u64,
        dma_buf_formats: &[mln_gfx::DmaBufFormat],
    ) -> Result<Self, Error> {
        if size.is_empty() {
            return Err(Error::invalid_argument("Vulkan image dimensions must be positive"));
        }
        // SAFETY: plain physical device query.
        let max_side =
            unsafe { device.shared.instance().get_physical_device_properties(device.shared.physical_device()) }
                .limits
                .max_image_dimension2_d;
        if size.width > max_side || size.height > max_side {
            return Err(Error::invalid_argument("Vulkan image dimensions exceed device limit"));
        }
        match export {
            None => Self::allocate_native(device, size),
            Some(kind) => Self::allocate_exported(device, size, kind, android_usage, dma_buf_formats),
        }
    }

    fn allocate_native(device: &Device, size: Size) -> Result<Self, Error> {
        let vk_device = device.ash_device().clone();
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D { width: size.width, height: size.height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: valid create info for `vk_device`.
        let image = unsafe { vk_device.create_image(&info, None) }
            .map_err(|e| Error::failed(format!("Creating a Vulkan image failed: {e}")))?;
        let mut owned = OwnedVkImage {
            image,
            view: vk::ImageView::null(),
            memory: vk::DeviceMemory::null(),
            export: None,
            #[cfg(target_os = "android")]
            _buffer: None,
            device: device.clone(),
        };
        // SAFETY: `image` belongs to `vk_device`.
        let reqs = unsafe { vk_device.get_image_memory_requirements(image) };
        // SAFETY: plain physical device query.
        let types =
            unsafe { device.shared.instance().get_physical_device_memory_properties(device.shared.physical_device()) };
        let mem_type = exported_target::memory_type(reqs.memory_type_bits, &types, false)
            .ok_or_else(|| Error::failed("No Vulkan memory type supports the allocated image"))?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(reqs.size)
            .memory_type_index(mem_type)
            .push_next(&mut dedicated);
        // SAFETY: valid allocate info.
        owned.memory = unsafe { vk_device.allocate_memory(&alloc, None) }
            .map_err(|e| Error::failed(format!("Allocating Vulkan image memory failed: {e}")))?;
        // SAFETY: freshly created unbound image and dedicated memory.
        unsafe { vk_device.bind_image_memory(image, owned.memory, 0) }
            .map_err(|e| Error::failed(format!("Binding Vulkan image memory failed: {e}")))?;
        owned.view = create_rgba_view(&vk_device, image)?;
        Ok(Self { size, layout: vk::ImageLayout::GENERAL, storage: Arc::new(owned) })
    }

    fn allocate_exported(
        device: &Device,
        size: Size,
        kind: ExportKind,
        android_usage: u64,
        dma_buf_formats: &[mln_gfx::DmaBufFormat],
    ) -> Result<Self, Error> {
        let exported = exported_target::allocate_rgba8_dynamic(device, size, kind, android_usage, dma_buf_formats)?;
        let owned = OwnedVkImage {
            image: exported.image,
            view: exported.view,
            memory: exported.memory,
            export: Some(exported.export),
            #[cfg(target_os = "android")]
            _buffer: exported.buffer,
            device: device.clone(),
        };
        Ok(Self { size, layout: vk::ImageLayout::GENERAL, storage: Arc::new(owned) })
    }

    /// Creates a publishable [`VulkanImage`] referencing this allocation.
    #[must_use]
    pub fn as_frame(&self, owner: Option<Arc<dyn Any + Send + Sync>>) -> VulkanImage {
        let storage = Arc::clone(&self.storage);
        let keep: Arc<dyn Any + Send + Sync> = match owner {
            Some(extra) => Arc::new((storage, extra)),
            None => storage,
        };
        // SAFETY: `storage` keeps the `VkImage`, its memory, and the `VkDevice`
        // alive through the last GPU copy, and it was created with
        // `TRANSFER_SRC` + `R8G8B8A8_UNORM`.
        unsafe { VulkanImage::new(&self.storage.device, self.storage.image, self.size, keep) }.with_layout(self.layout)
    }

    #[must_use]
    pub fn device(&self) -> &Device {
        &self.storage.device
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn image(&self) -> vk::Image {
        self.storage.image
    }

    #[must_use]
    pub fn image_view(&self) -> vk::ImageView {
        self.storage.view
    }

    #[must_use]
    pub fn layout(&self) -> vk::ImageLayout {
        self.layout
    }

    #[must_use]
    pub fn export(&self) -> Option<&ExportedImage> {
        self.storage.export.as_ref()
    }
}

fn create_rgba_view(device: &ash::Device, image: vk::Image) -> Result<vk::ImageView, Error> {
    let info = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    // SAFETY: `image` is bound to its memory with `R8G8B8A8_UNORM`.
    unsafe { device.create_image_view(&info, None) }
        .map_err(|e| Error::failed(format!("Creating a Vulkan image view failed: {e}")))
}

/// Temporarily imports an Android `AHardwareBuffer*` as a `VkImage` +
/// `VkDeviceMemory` for a single GPU copy submission.
#[cfg(target_os = "android")]
pub(crate) fn import_android_hardware_buffer(
    device: &Device,
    ahb: &mln_gfx::gpu::AndroidHardwareBufferImage,
) -> Result<(vk::Image, vk::DeviceMemory), mln_gfx::gpu::GpuError> {
    use mln_gfx::gpu::GpuError;

    let loader = device
        .shared
        .android_hardware_buffer()
        .ok_or_else(|| GpuError::Unsupported("the Vulkan device imports no Android hardware buffers".into()))?;
    let vk_device = device.ash_device();
    let size = ahb.size();
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::ANDROID_HARDWARE_BUFFER_ANDROID);
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D { width: size.width, height: size.height, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut external);
    // SAFETY: valid external image create info on a device with the extension.
    let image = unsafe { vk_device.create_image(&info, None) }
        .map_err(|e| GpuError::Invalid(format!("creating AHardwareBuffer VkImage failed: {e}")))?;

    let mut props = vk::AndroidHardwareBufferPropertiesANDROID::default();
    let ahb_ptr = ahb.buffer() as *mut std::ffi::c_void;
    // SAFETY: `ahb` holds a live `AHardwareBuffer*`.
    if let Err(e) = unsafe { loader.get_android_hardware_buffer_properties(ahb_ptr, &mut props) } {
        // SAFETY: freshly created unused image.
        unsafe { vk_device.destroy_image(image, None) };
        return Err(GpuError::Invalid(format!("reading AHardwareBuffer properties failed: {e}")));
    }
    // SAFETY: plain physical device query.
    let types =
        unsafe { device.shared.instance().get_physical_device_memory_properties(device.shared.physical_device()) };
    let Some(mem_type) = exported_target::memory_type(props.memory_type_bits, &types, false) else {
        // SAFETY: freshly created unused image.
        unsafe { vk_device.destroy_image(image, None) };
        return Err(GpuError::Invalid("no Vulkan memory type supports this AHardwareBuffer".into()));
    };
    let mut import = vk::ImportAndroidHardwareBufferInfoANDROID::default().buffer(ahb_ptr);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(props.allocation_size)
        .memory_type_index(mem_type)
        .push_next(&mut import)
        .push_next(&mut dedicated);
    // SAFETY: valid import info for a live AHardwareBuffer.
    let memory = match unsafe { vk_device.allocate_memory(&allocate, None) } {
        Ok(mem) => mem,
        Err(e) => {
            // SAFETY: freshly created unused image.
            unsafe { vk_device.destroy_image(image, None) };
            return Err(GpuError::Invalid(format!("importing AHardwareBuffer memory failed: {e}")));
        }
    };
    // SAFETY: binding freshly imported memory to freshly created image.
    if let Err(e) = unsafe { vk_device.bind_image_memory(image, memory, 0) } {
        // SAFETY: nothing uses either object yet.
        unsafe {
            vk_device.destroy_image(image, None);
            vk_device.free_memory(memory, None);
        }
        return Err(GpuError::Invalid(format!("binding AHardwareBuffer memory failed: {e}")));
    }
    Ok((image, memory))
}
