//! The GPU memory of a `D3d12Gpu`: gpu-allocator's heaps, which textures and
//! large buffers are placed in, and TLSF-suballocated buffer pages that small
//! buffers share, as a placed buffer takes 64 KiB at least.
//!
//! Upload memory is committed in D3D12's upload heap instead, whose CPU page
//! property the adapter picks. gpu-allocator's upload heaps are
//! write-combined on every adapter, but on a cache-coherent UMA adapter,
//! WARP above all, shaders read uniform and storage buffers through the
//! CPU, and write-combined memory makes each of those reads miss its caches.
//!
//! The `Gpu` gives memory back through [`Memory::free_buffer`] and
//! [`Memory::free_texture`] once the GPU's work with it has finished.

use gpu_allocator::d3d12::{
    Allocator, AllocatorCreateDesc, ID3D12DeviceVersion, Resource, ResourceCategory, ResourceCreateDesc,
    ResourceStateOrBarrierLayout, ResourceType,
};
use gpu_allocator::{AllocationSizes, AllocatorDebugSettings, MemoryLocation};
use mln_gfx::gpu::{GpuError, GpuImage, Tlsf, TlsfAllocation};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_UPLOAD, D3D12_MEMORY_POOL_UNKNOWN, D3D12_RANGE, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATES, D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12Device, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

use crate::log_target;

/// The range of a mapping that the CPU reads none of.
pub(crate) static NO_RANGE: D3D12_RANGE = D3D12_RANGE { Begin: 0, End: 0 };

/// D3D12's upload heap, whose CPU page property the adapter picks.
static UPLOAD_HEAP: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES {
    Type: D3D12_HEAP_TYPE_UPLOAD,
    CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
    CreationNodeMask: 0,
    VisibleNodeMask: 0,
};

/// Backing page sizes for small sub-allocated buffers.
const DEVICE_BUFFER_PAGE: u64 = 1 << 20;
const HOST_BUFFER_PAGE: u64 = 256 << 10;

/// The memory locations of buffers, by index.
const LOCATIONS: [MemoryLocation; 3] = [MemoryLocation::GpuOnly, MemoryLocation::CpuToGpu, MemoryLocation::GpuToCpu];

fn location_index(location: MemoryLocation) -> usize {
    LOCATIONS.iter().position(|&known| known == location).unwrap_or(0)
}

const fn page_size_for(location: MemoryLocation) -> u64 {
    match location {
        MemoryLocation::GpuOnly => DEVICE_BUFFER_PAGE,
        _ => HOST_BUFFER_PAGE,
    }
}

/// Required alignment for sub-allocated buffers in `location`:
/// - 512 B for readback (`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`)
/// - 256 B for upload (`D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`) and
///   device buffers (covers CBV/SRV views too)
const fn buffer_alignment(location: MemoryLocation) -> u64 {
    match location {
        MemoryLocation::GpuToCpu => 512,
        _ => 256,
    }
}

fn allocation_error(what: &str) -> impl Fn(gpu_allocator::AllocationError) -> GpuError + '_ {
    move |error| GpuError::Invalid(format!("allocating {what}: {error}"))
}

/// The description of a buffer of `size` bytes.
#[must_use]
pub(crate) fn buffer_desc(size: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    }
}

/// What memory came from.
enum Owner {
    /// Sub-allocated inside a small-buffer page of a location.
    Page { location: usize, page: usize, sub: TlsfAllocation },
    /// A resource of gpu-allocator's.
    Resource(Resource),
}

/// A buffer's memory: a range of a resource, mapped where the CPU writes or
/// reads it, which [`Memory::free_buffer`] gives back.
pub(crate) struct BufferMemory {
    pub(crate) resource: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) size: u64,
    /// The CPU's address of `offset` in upload memory, null elsewhere.
    mapped: *mut u8,
    owner: Owner,
}

impl BufferMemory {
    /// The GPU address of the start of the range.
    pub(crate) fn address(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.resource.GetGPUVirtualAddress() + self.offset }
    }

    /// The bytes of the range, in upload memory.
    ///
    /// # Safety
    ///
    /// No GPU work that runs while the slice lives reads them.
    pub(crate) unsafe fn bytes_mut(&mut self) -> &mut [u8] {
        debug_assert!(!self.mapped.is_null());
        // SAFETY: the mapping covers the range, as long as the memory lives.
        unsafe { std::slice::from_raw_parts_mut(self.mapped, self.size as usize) }
    }

    /// The bytes of the range, in upload memory.
    #[cfg(test)]
    pub(crate) fn read(&self) -> Vec<u8> {
        assert!(!self.mapped.is_null(), "a read of memory the CPU doesn't reach");
        // SAFETY: the mapping covers the range; the tests read it with no
        // work in flight.
        unsafe { std::slice::from_raw_parts(self.mapped, self.size as usize).to_vec() }
    }

    /// Zeroes the entire mapped upload range in place without allocating.
    ///
    /// # Safety
    ///
    /// No GPU work that runs during the call reads these bytes, and nothing
    /// else writes them.
    pub(crate) unsafe fn zero(&self) {
        if self.mapped.is_null() {
            debug_assert!(!self.mapped.is_null(), "zeroing non-upload memory");
            return;
        }
        // SAFETY: `self.mapped` points to `self.size` writable bytes.
        unsafe { std::ptr::write_bytes(self.mapped, 0, self.size as usize) };
    }

    /// Copies `data` to `at` bytes into the range, in upload memory.
    ///
    /// # Safety
    ///
    /// No GPU work that runs during the call reads those bytes, and nothing
    /// else writes them.
    pub(crate) unsafe fn write(&self, at: usize, data: &[u8]) {
        let in_bounds =
            !self.mapped.is_null() && at.checked_add(data.len()).is_some_and(|end| end <= self.size as usize);
        debug_assert!(in_bounds, "a write past upload memory");
        if !in_bounds {
            tracing::error!(
                target: log_target::RENDER,
                at,
                len = data.len(),
                size = self.size,
                "upload memory write out of bounds"
            );
            return;
        }
        // SAFETY: the bytes are inside the mapping, which lives as long as
        // the memory, and the caller keeps them from the GPU.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.mapped.add(at), data.len()) };
    }
}

/// A texture's resource: placed in gpu-allocator's heaps, which
/// [`Memory::free_texture`] gives back, or the host's.
pub(crate) struct TextureMemory {
    pub(crate) resource: ID3D12Resource,
    /// gpu-allocator's resource, `None` for the host's.
    owner: Option<Owner>,
    /// What the resource's producer lent with it, such as the video frame
    /// it holds, which drops with the memory.
    keep_alive: Option<GpuImage>,
}

impl TextureMemory {
    /// The resource of a texture the host made, which stays the host's.
    pub(crate) fn imported(resource: ID3D12Resource) -> TextureMemory {
        TextureMemory { resource, owner: None, keep_alive: None }
    }

    /// The resource of a video frame, which holds `keep_alive` until the
    /// memory is freed.
    pub(crate) fn of_frame(resource: ID3D12Resource, keep_alive: GpuImage) -> TextureMemory {
        TextureMemory { resource, owner: None, keep_alive: Some(keep_alive) }
    }

    /// Whether this memory belongs to an imported video frame plane.
    pub(crate) fn is_video_plane(&self) -> bool {
        self.keep_alive.is_some()
    }
}

/// A placed or committed buffer that small buffers share via [`Tlsf`].
struct BufferPage {
    resource: Resource,
    mapped: *mut u8,
    tlsf: Tlsf,
}

/// The sub-allocated buffer pages of one memory location.
#[derive(Default)]
struct BufferPages {
    pages: Vec<Option<BufferPage>>,
    current: usize,
}

impl BufferPages {
    #[cfg(test)]
    fn page_count(&self) -> usize {
        self.pages.iter().flatten().count()
    }
}

/// A `D3d12Gpu`'s allocator and small-buffer pages.
pub(crate) struct Memory {
    allocator: Allocator,
    buffer_pages: [BufferPages; LOCATIONS.len()],
}

impl Memory {
    pub(crate) fn new(device: &ID3D12Device) -> Result<Memory, GpuError> {
        const MB: u64 = 1024 * 1024;
        let allocator = Allocator::new(&AllocatorCreateDesc {
            device: ID3D12DeviceVersion::Device(device.clone()),
            debug_settings: AllocatorDebugSettings::default(),
            allocation_sizes: AllocationSizes::new(16 * MB, 8 * MB)
                .with_max_device_memblock_size(256 * MB)
                .with_max_host_memblock_size(64 * MB),
        })
        .map_err(allocation_error("the allocator"))?;
        Ok(Memory { allocator, buffer_pages: Default::default() })
    }

    /// A resource of `desc` in `state`, placed in a heap of `location`, or
    /// committed in D3D12's upload heap for upload memory.
    fn place(
        &mut self,
        name: &str,
        location: MemoryLocation,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<Resource, GpuError> {
        let upload = ResourceType::Committed { heap_properties: &UPLOAD_HEAP, heap_flags: D3D12_HEAP_FLAG_NONE };
        self.allocator
            .create_resource(&ResourceCreateDesc {
                name,
                memory_location: location,
                resource_category: ResourceCategory::from(desc),
                resource_desc: desc,
                castable_formats: &[],
                clear_value: None,
                initial_state_or_layout: ResourceStateOrBarrierLayout::ResourceState(state),
                resource_type: if location == MemoryLocation::CpuToGpu { &upload } else { &ResourceType::Placed },
            })
            .map_err(allocation_error(name))
    }

    /// A buffer of `desc` placed in `location`, with its address as [`map`]
    /// gives it. A failed map frees the buffer.
    fn place_mapped(
        &mut self,
        name: &str,
        location: MemoryLocation,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<(Resource, *mut u8), GpuError> {
        let resource = self.place(name, location, desc, state)?;
        match map(resource.resource(), location) {
            Ok(mapped) => Ok((resource, mapped)),
            Err(error) => {
                if let Err(free) = self.allocator.free_resource(resource) {
                    tracing::error!(target: log_target::RENDER, error = %free, "freeing GPU memory failed");
                }
                Err(error)
            }
        }
    }

    /// `size` bytes of a buffer in `location`, mapped unless only the GPU
    /// reaches it: sub-allocated in a buffer page for small buffers, or a
    /// standalone buffer above `page_size / 4`.
    pub(crate) fn buffer(&mut self, location: MemoryLocation, size: u64) -> Result<BufferMemory, GpuError> {
        let alignment = buffer_alignment(location);
        let size = size.max(alignment).next_multiple_of(alignment);
        let page_size = page_size_for(location);
        // Upload memory starts in the state that reads it, readback memory in
        // the state that copies to it.
        let state = match location {
            MemoryLocation::CpuToGpu => D3D12_RESOURCE_STATE_GENERIC_READ,
            MemoryLocation::GpuToCpu => D3D12_RESOURCE_STATE_COPY_DEST,
            _ => D3D12_RESOURCE_STATE_COMMON,
        };
        if size > page_size / 4 {
            let (resource, mapped) = self.place_mapped("buffer", location, &buffer_desc(size), state)?;
            return Ok(BufferMemory {
                resource: resource.resource().clone(),
                offset: 0,
                size,
                mapped,
                owner: Owner::Resource(resource),
            });
        }

        let loc_idx = location_index(location);
        let pages = &mut self.buffer_pages[loc_idx];
        for n in std::iter::once(pages.current).chain(0..pages.pages.len()) {
            let Some(Some(page)) = pages.pages.get_mut(n) else {
                continue;
            };
            if let Some(sub) = page.tlsf.allocate(size, alignment) {
                let offset = sub.offset;
                let resource = page.resource.resource().clone();
                let mapped = mapped_at(page.mapped, offset);
                pages.current = n;
                return Ok(BufferMemory {
                    resource,
                    offset,
                    size,
                    mapped,
                    owner: Owner::Page { location: loc_idx, page: n, sub },
                });
            }
        }

        let (resource, mapped) = self.place_mapped("buffer page", location, &buffer_desc(page_size), state)?;
        let mut tlsf = Tlsf::new(page_size);
        let Some(sub) = tlsf.allocate(size, alignment) else {
            if let Err(free) = self.allocator.free_resource(resource) {
                tracing::error!(target: log_target::RENDER, error = %free, "freeing GPU memory failed");
            }
            return Err(GpuError::Invalid(format!("{size} bytes does not fit in a {page_size}-byte buffer page")));
        };
        let offset = sub.offset;
        let ret_resource = resource.resource().clone();
        let ret_mapped = mapped_at(mapped, offset);
        let page = BufferPage { resource, mapped, tlsf };
        let pages = &mut self.buffer_pages[loc_idx];
        let n = pages.pages.iter().position(Option::is_none).unwrap_or(pages.pages.len());
        match pages.pages.get_mut(n) {
            Some(slot) => *slot = Some(page),
            None => pages.pages.push(Some(page)),
        }
        pages.current = n;
        Ok(BufferMemory {
            resource: ret_resource,
            offset,
            size,
            mapped: ret_mapped,
            owner: Owner::Page { location: loc_idx, page: n, sub },
        })
    }

    /// A texture of `desc`, in `state`: with the 4 KiB alignment of a small
    /// texture where it can have it, a texture of `bytes` up to 64 KiB that
    /// isn't a render target.
    pub(crate) fn texture(
        &mut self,
        device: &ID3D12Device,
        desc: &D3D12_RESOURCE_DESC,
        bytes: u64,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<TextureMemory, GpuError> {
        let mut desc = *desc;
        let target = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        if (desc.Flags & target).0 == 0 && bytes <= u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT) {
            desc.Alignment = u64::from(D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT);
            // SAFETY: a plain query.
            let info = unsafe { device.GetResourceAllocationInfo(0, std::slice::from_ref(&desc)) };
            if info.Alignment != desc.Alignment {
                desc.Alignment = 0;
            }
        }
        let resource = self.place("texture", MemoryLocation::GpuOnly, &desc, state)?;
        Ok(TextureMemory {
            resource: resource.resource().clone(),
            owner: Some(Owner::Resource(resource)),
            keep_alive: None,
        })
    }

    /// How many live buffer pages exist across every location.
    #[cfg(test)]
    pub(crate) fn slab_pages(&self) -> usize {
        self.buffer_pages.iter().map(BufferPages::page_count).sum()
    }

    /// Takes back `memory`, which no work that hasn't finished uses.
    pub(crate) fn free_buffer(&mut self, memory: BufferMemory) {
        let BufferMemory { resource, owner, .. } = memory;
        drop(resource);
        self.free(owner);
    }

    /// Takes back `memory`, which no work that hasn't finished uses, unless
    /// it is the host's.
    pub(crate) fn free_texture(&mut self, memory: TextureMemory) {
        let TextureMemory { resource, owner, keep_alive } = memory;
        drop(resource);
        drop(keep_alive);
        if let Some(owner) = owner {
            self.free(owner);
        }
    }

    fn free(&mut self, owner: Owner) {
        match owner {
            Owner::Page { location, page: page_idx, sub } => {
                let mut dropped = None;
                let pages = &mut self.buffer_pages[location];
                if let Some(Some(page)) = pages.pages.get_mut(page_idx) {
                    page.tlsf.free(sub);
                    if page.tlsf.is_empty() {
                        // Keep one empty page warm per location; release any
                        // surplus empty pages back to gpu-allocator.
                        let empty_count = pages.pages.iter().flatten().filter(|p| p.tlsf.is_empty()).count();
                        if empty_count > 1
                            && let Some(page) = pages.pages[page_idx].take()
                        {
                            dropped = Some(page.resource);
                            while matches!(pages.pages.last(), Some(None)) {
                                pages.pages.pop();
                            }
                        }
                    }
                }
                if let Some(resource) = dropped
                    && let Err(error) = self.allocator.free_resource(resource)
                {
                    tracing::error!(target: log_target::RENDER, error = %error, "freeing GPU memory failed");
                }
            }
            Owner::Resource(resource) => {
                if let Err(error) = self.allocator.free_resource(resource) {
                    tracing::error!(target: log_target::RENDER, error = %error, "freeing GPU memory failed");
                }
            }
        }
    }
}

impl Drop for Memory {
    /// Frees the buffer pages before the allocator goes. The `Gpu` has freed
    /// everything else of its memory.
    fn drop(&mut self) {
        for pages in &mut self.buffer_pages {
            for page in pages.pages.drain(..).flatten() {
                let _ = self.allocator.free_resource(page.resource);
            }
        }
    }
}

#[inline]
fn mapped_at(base: *mut u8, offset: u64) -> *mut u8 {
    if base.is_null() {
        std::ptr::null_mut()
    } else {
        // SAFETY: `offset` is inside the mapped page.
        unsafe { base.add(offset as usize) }
    }
}

/// The CPU's address of `resource` in upload memory, which stays mapped as
/// long as it lives; null elsewhere: readback memory is mapped for each
/// read, with the range the CPU reads.
fn map(resource: &ID3D12Resource, location: MemoryLocation) -> Result<*mut u8, GpuError> {
    if location != MemoryLocation::CpuToGpu {
        return Ok(std::ptr::null_mut());
    }
    let mut data = std::ptr::null_mut();
    // SAFETY: a buffer in upload memory, which the CPU only writes.
    unsafe { resource.Map(0, Some(&raw const NO_RANGE), Some(&raw mut data)) }
        .map_err(|error| GpuError::Invalid(format!("mapping a buffer: {error}")))?;
    Ok(data.cast())
}
