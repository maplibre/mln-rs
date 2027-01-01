// What a custom layer's host gets of a D3D12 frame.

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_DESCRIPTOR_HANDLE, ID3D12Device, ID3D12GraphicsCommandList};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

/// The frame's command list outside the map's passes, for a custom layer's
/// prerender.
///
/// Record work such as copies and passes of your own, with the barriers
/// that it needs, and leave the resources you use in the states you found
/// them in. Don't close or execute `command_list`. The map sets its own
/// descriptor heaps and root signature again after the call.
pub struct CustomLayerEncoder {
    /// The device that the session renders on, to make objects with.
    pub device: ID3D12Device,
    pub command_list: ID3D12GraphicsCommandList,
}

/// The map's render pass at a custom layer's place in the style, begun on
/// `command_list` with `BeginRenderPass`.
///
/// Set your own pipeline state, root signature, descriptor heaps, vertex
/// and index buffers, topology, viewport, scissor rectangle and stencil
/// reference, with pipelines of `color_format`, `depth_stencil_format` and
/// `sample_count`, and draw. Record nothing that a render pass can't hold,
/// such as barriers, copies or other render targets, and don't end the pass.
/// The map sets what its next draws need again.
pub struct CustomLayerPass {
    pub device: ID3D12Device,
    pub command_list: ID3D12GraphicsCommandList,
    /// The views of the pass's color and depth-stencil attachments.
    pub render_target: D3D12_CPU_DESCRIPTOR_HANDLE,
    pub color_format: DXGI_FORMAT,
    /// `None` and `DXGI_FORMAT_UNKNOWN` when the pass has no depth-stencil
    /// attachment.
    pub depth_stencil: Option<D3D12_CPU_DESCRIPTOR_HANDLE>,
    pub depth_stencil_format: DXGI_FORMAT,
    /// Samples per pixel of the pass's attachments (`1` when not multisampled).
    pub sample_count: u32,
}

use windows::core::Interface as _;

impl mln_gfx::gpu::Commands for CustomLayerEncoder {
    fn plugin_stage(&self, _: f64) -> Option<mln_plugin::LendStage<'_>> {
        Some(mln_plugin::LendStage::BeforePasses {
            backend: mln_plugin::RenderBackend::D3d12,
            encoder: mln_plugin::LendEncoder::D3d12(mln_plugin::D3d12Encoder {
                device: self.device.as_raw(),
                command_list: self.command_list.as_raw(),
            }),
        })
    }
}

impl mln_gfx::gpu::Commands for CustomLayerPass {
    fn plugin_stage(&self, layer_depth: f64) -> Option<mln_plugin::LendStage<'_>> {
        Some(mln_plugin::LendStage::Pass {
            backend: mln_plugin::RenderBackend::D3d12,
            pass: mln_plugin::LendPass::D3d12(mln_plugin::D3d12Pass {
                device: self.device.as_raw(),
                command_list: self.command_list.as_raw(),
                render_target_view: self.render_target.ptr as u64,
                color_format: self.color_format.0 as u32,
                depth_stencil_view: self.depth_stencil.map_or(0, |v| v.ptr as u64),
                depth_stencil_format: self.depth_stencil_format.0 as u32,
                sample_count: self.sample_count,
            }),
            layer_depth,
        })
    }
}
