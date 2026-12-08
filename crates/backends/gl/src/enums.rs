// The GL enums of the renderer's types.

use mln_gfx::gfx_types::AttributeDataType;
#[cfg(not(target_arch = "wasm32"))]
use mln_gfx::gfx_types::DrawModeType;
#[cfg(not(target_arch = "wasm32"))]
use mln_gfx::types::{
    ColorBlendEquationType, ColorBlendFactorType, CompareFunction, CullFaceSideType, CullFaceWindingType,
    StencilOpType, TextureFilterType, TextureWrapType,
};

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn draw_mode(value: DrawModeType) -> u32 {
    const TABLE: [u32; 7] = [
        glow::POINTS,
        glow::LINES,
        glow::LINE_LOOP,
        glow::LINE_STRIP,
        glow::TRIANGLES,
        glow::TRIANGLE_STRIP,
        glow::TRIANGLE_FAN,
    ];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn color_blend_equation(value: ColorBlendEquationType) -> u32 {
    const TABLE: [u32; 3] = [glow::FUNC_ADD, glow::FUNC_SUBTRACT, glow::FUNC_REVERSE_SUBTRACT];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn color_blend_factor(value: ColorBlendFactorType) -> u32 {
    const TABLE: [u32; 15] = [
        glow::ZERO,
        glow::ONE,
        glow::SRC_COLOR,
        glow::ONE_MINUS_SRC_COLOR,
        glow::SRC_ALPHA,
        glow::ONE_MINUS_SRC_ALPHA,
        glow::DST_ALPHA,
        glow::ONE_MINUS_DST_ALPHA,
        glow::DST_COLOR,
        glow::ONE_MINUS_DST_COLOR,
        glow::SRC_ALPHA_SATURATE,
        glow::CONSTANT_COLOR,
        glow::ONE_MINUS_CONSTANT_COLOR,
        glow::CONSTANT_ALPHA,
        glow::ONE_MINUS_CONSTANT_ALPHA,
    ];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn compare_function(value: CompareFunction) -> u32 {
    const TABLE: [u32; 8] =
        [glow::NEVER, glow::LESS, glow::EQUAL, glow::LEQUAL, glow::GREATER, glow::NOTEQUAL, glow::GEQUAL, glow::ALWAYS];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn stencil_op(value: StencilOpType) -> u32 {
    const TABLE: [u32; 8] =
        [glow::ZERO, glow::KEEP, glow::REPLACE, glow::INCR, glow::DECR, glow::INVERT, glow::INCR_WRAP, glow::DECR_WRAP];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn cull_face_side(value: CullFaceSideType) -> u32 {
    const TABLE: [u32; 3] = [glow::FRONT, glow::BACK, glow::FRONT_AND_BACK];
    TABLE[value as usize]
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn cull_face_winding(value: CullFaceWindingType) -> u32 {
    match value {
        CullFaceWindingType::Clockwise => glow::CW,
        CullFaceWindingType::CounterClockwise => glow::CCW,
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn texture_filter(value: TextureFilterType) -> i32 {
    match value {
        TextureFilterType::Nearest => glow::NEAREST as i32,
        TextureFilterType::Linear => glow::LINEAR as i32,
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub(crate) fn texture_wrap(value: TextureWrapType) -> i32 {
    match value {
        TextureWrapType::Clamp => glow::CLAMP_TO_EDGE as i32,
        TextureWrapType::Repeat => glow::REPEAT as i32,
    }
}

/// How `glVertexAttribPointer` reads an attribute of `value`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AttributeFormat {
    pub(crate) components: i32,
    pub(crate) kind: u32,
    pub(crate) normalized: bool,
}

#[must_use]
pub(crate) fn attribute_format(value: AttributeDataType) -> AttributeFormat {
    const KINDS: [u32; 7] = [
        0x1400, // GL_BYTE
        0x1401, // GL_UNSIGNED_BYTE
        0x1402, // GL_SHORT
        0x1403, // GL_UNSIGNED_SHORT
        0x1404, // GL_INT
        0x1405, // GL_UNSIGNED_INT
        0x1406, // GL_FLOAT
    ];
    if value == AttributeDataType::UByte4Normalized {
        return AttributeFormat { components: 4, kind: 0x1401, normalized: true };
    }
    let idx = value as usize;
    AttributeFormat { components: (idx % 4) as i32 + 1, kind: KINDS[idx / 4], normalized: false }
}
