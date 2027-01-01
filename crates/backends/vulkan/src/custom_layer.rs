// What a custom layer's host gets of a Vulkan frame. The device's raw
// handles load its functions.

use ash::vk;

use crate::device::RawDevice;

/// The frame's command buffer outside the map's render pass, for a custom
/// layer's prerender.
///
/// Record work such as copies, compute dispatches and render passes of your
/// own, with the barriers that it needs; the map's render pass doesn't wait
/// for writes to your images. Don't end or submit `command_buffer`, and don't
/// submit to `device.queue` from a callback.
#[derive(Clone, Copy, Debug)]
pub struct CustomLayerEncoder {
    /// The device that the session renders on, to make objects with.
    pub device: RawDevice,
    /// Recording outside any render pass.
    pub command_buffer: vk::CommandBuffer,
}

/// The map's render pass at a custom layer's place in the style.
///
/// Record draws into `command_buffer` with pipelines made for `render_pass`,
/// `subpass` and `samples`, binding your own pipeline, descriptor sets,
/// buffers and push constants, and setting the dynamic state your pipelines
/// have. The map binds and sets again what its next draws need; your pipeline
/// layouts can differ from the map's. Record nothing that a render pass can't
/// hold, and don't end the render pass.
#[derive(Clone, Copy, Debug)]
pub struct CustomLayerPass {
    /// The device that the session renders on, to make objects with.
    pub device: RawDevice,
    pub command_buffer: vk::CommandBuffer,
    pub render_pass: vk::RenderPass,
    pub subpass: u32,
    pub samples: vk::SampleCountFlags,
    pub color_format: vk::Format,
    /// `UNDEFINED` when the pass has no depth-stencil attachment.
    pub depth_stencil_format: vk::Format,
    /// The size of the pass's attachments.
    pub extent: vk::Extent2D,
}

use ash::vk::Handle as _;

fn plugin_context(device: &RawDevice) -> mln_plugin::VulkanContextDescriptor {
    mln_plugin::VulkanContextDescriptor {
        instance: device.instance.as_raw() as *mut std::ffi::c_void,
        physical_device: device.physical_device.as_raw() as *mut std::ffi::c_void,
        device: device.device.as_raw() as *mut std::ffi::c_void,
        graphics_queue: device.queue.as_raw() as *mut std::ffi::c_void,
        graphics_queue_family_index: device.queue_family_index,
        get_instance_proc_addr: device.get_instance_proc_addr as *mut std::ffi::c_void,
        get_device_proc_addr: device.get_device_proc_addr as *mut std::ffi::c_void,
    }
}

impl mln_gfx::gpu::Commands for CustomLayerEncoder {
    fn plugin_stage(&self, _: f64) -> Option<mln_plugin::LendStage<'_>> {
        Some(mln_plugin::LendStage::BeforePasses {
            backend: mln_plugin::RenderBackend::Vulkan,
            encoder: mln_plugin::LendEncoder::Vulkan(mln_plugin::VulkanEncoder {
                context: plugin_context(&self.device),
                command_buffer: self.command_buffer.as_raw() as *mut std::ffi::c_void,
            }),
        })
    }
}

impl mln_gfx::gpu::Commands for CustomLayerPass {
    fn plugin_stage(&self, layer_depth: f64) -> Option<mln_plugin::LendStage<'_>> {
        Some(mln_plugin::LendStage::Pass {
            backend: mln_plugin::RenderBackend::Vulkan,
            pass: mln_plugin::LendPass::Vulkan(mln_plugin::VulkanPass {
                context: plugin_context(&self.device),
                command_buffer: self.command_buffer.as_raw() as *mut std::ffi::c_void,
                render_pass: self.render_pass.as_raw(),
                subpass: self.subpass,
                sample_count: self.samples.as_raw(),
                color_format: self.color_format.as_raw() as u32,
                depth_stencil_format: self.depth_stencil_format.as_raw() as u32,
            }),
            layer_depth,
        })
    }
}
