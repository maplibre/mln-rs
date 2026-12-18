//! A layer chooses the vertex prelude for its row storage. Fixed rows
//! use a whole texel. Variable rows select their fields by offset.

use mln_engine::layer::binders::{InterleavedVertexBuffer, PaintPropertyBinderBase};
use mln_gfx::shaders::source::VertexPrelude;

mod glsl;
mod hlsl;
mod msl;
mod wgsl;

pub(crate) const TEXTURE: VertexPrelude = VertexPrelude::new(wgsl::TEXTURE, msl::TEXTURE, hlsl::TEXTURE, glsl::TEXTURE);
pub(crate) const BUFFER: VertexPrelude = VertexPrelude::new(wgsl::BUFFER, msl::BUFFER, hlsl::BUFFER, glsl::BUFFER);
pub(crate) const FIXED_TEXTURE: VertexPrelude =
    VertexPrelude::new(wgsl::FIXED_TEXTURE, msl::FIXED_TEXTURE, hlsl::FIXED_TEXTURE, glsl::FIXED_TEXTURE);
pub(crate) const FIXED_BUFFER: VertexPrelude =
    VertexPrelude::new(wgsl::FIXED_BUFFER, msl::FIXED_BUFFER, hlsl::FIXED_BUFFER, glsl::FIXED_BUFFER);

/// A nibble for the stride, then one per field in shader order. Each
/// unit is one scalar's stops, one float for source rows and two otherwise.
pub(crate) fn layout<const N: usize>(
    rows: &InterleavedVertexBuffer,
    source_only: bool,
    fields: &[(&dyn PaintPropertyBinderBase, usize); N],
) -> u32 {
    const { assert!(N <= 7) };
    let unit = if source_only { 4 } else { 8 };
    let mut packed = (rows.stride / unit as usize) as u32;
    for (i, (binder, attribute)) in fields.iter().enumerate() {
        let offset = binder.attribute(rows, *attribute).map_or(0, |(_, bytes)| bytes / unit);
        packed |= offset << (4 * (i + 1));
    }
    packed
}
