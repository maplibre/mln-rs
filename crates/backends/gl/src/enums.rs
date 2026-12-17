// The GL enums of the renderer's types.

use mln_gfx::gfx_types::{AttributeDataType, DrawModeType};
use mln_gfx::types::{
    ColorBlendEquationType, ColorBlendFactorType, CompareFunction, CullFaceSideType, CullFaceWindingType,
    StencilOpType, TextureFilterType, TextureWrapType,
};

use crate::types::gl;

#[must_use]
pub(crate) fn draw_mode(value: DrawModeType) -> u32 {
    match value {
        DrawModeType::Points => gl::POINTS,
        DrawModeType::Lines => gl::LINES,
        DrawModeType::LineLoop => gl::LINE_LOOP,
        DrawModeType::LineStrip => gl::LINE_STRIP,
        DrawModeType::Triangles => gl::TRIANGLES,
        DrawModeType::TriangleStrip => gl::TRIANGLE_STRIP,
        DrawModeType::TriangleFan => gl::TRIANGLE_FAN,
    }
}

#[must_use]
pub(crate) fn color_blend_equation(value: ColorBlendEquationType) -> u32 {
    match value {
        ColorBlendEquationType::Add => gl::FUNC_ADD,
        ColorBlendEquationType::Subtract => gl::FUNC_SUBTRACT,
        ColorBlendEquationType::ReverseSubtract => gl::FUNC_REVERSE_SUBTRACT,
        ColorBlendEquationType::Max => gl::MAX,
    }
}

#[must_use]
pub(crate) fn color_blend_factor(value: ColorBlendFactorType) -> u32 {
    match value {
        ColorBlendFactorType::Zero => gl::ZERO,
        ColorBlendFactorType::One => gl::ONE,
        ColorBlendFactorType::SrcColor => gl::SRC_COLOR,
        ColorBlendFactorType::OneMinusSrcColor => gl::ONE_MINUS_SRC_COLOR,
        ColorBlendFactorType::DstColor => gl::DST_COLOR,
        ColorBlendFactorType::OneMinusDstColor => gl::ONE_MINUS_DST_COLOR,
        ColorBlendFactorType::SrcAlpha => gl::SRC_ALPHA,
        ColorBlendFactorType::OneMinusSrcAlpha => gl::ONE_MINUS_SRC_ALPHA,
        ColorBlendFactorType::DstAlpha => gl::DST_ALPHA,
        ColorBlendFactorType::OneMinusDstAlpha => gl::ONE_MINUS_DST_ALPHA,
        ColorBlendFactorType::ConstantColor => gl::CONSTANT_COLOR,
        ColorBlendFactorType::OneMinusConstantColor => gl::ONE_MINUS_CONSTANT_COLOR,
        ColorBlendFactorType::ConstantAlpha => gl::CONSTANT_ALPHA,
        ColorBlendFactorType::OneMinusConstantAlpha => gl::ONE_MINUS_CONSTANT_ALPHA,
        ColorBlendFactorType::SrcAlphaSaturate => gl::SRC_ALPHA_SATURATE,
    }
}

#[must_use]
pub(crate) fn compare_function(value: CompareFunction) -> u32 {
    match value {
        CompareFunction::Never => gl::NEVER,
        CompareFunction::Less => gl::LESS,
        CompareFunction::Equal => gl::EQUAL,
        CompareFunction::LessEqual => gl::LEQUAL,
        CompareFunction::Greater => gl::GREATER,
        CompareFunction::NotEqual => gl::NOTEQUAL,
        CompareFunction::GreaterEqual => gl::GEQUAL,
        CompareFunction::Always => gl::ALWAYS,
    }
}

#[must_use]
pub(crate) fn stencil_op(value: StencilOpType) -> u32 {
    match value {
        StencilOpType::Zero => gl::ZERO,
        StencilOpType::Keep => gl::KEEP,
        StencilOpType::Replace => gl::REPLACE,
        StencilOpType::Increment => gl::INCR,
        StencilOpType::Decrement => gl::DECR,
        StencilOpType::Invert => gl::INVERT,
        StencilOpType::IncrementWrap => gl::INCR_WRAP,
        StencilOpType::DecrementWrap => gl::DECR_WRAP,
    }
}

#[must_use]
pub(crate) fn cull_face_side(value: CullFaceSideType) -> u32 {
    match value {
        CullFaceSideType::Front => gl::FRONT,
        CullFaceSideType::Back => gl::BACK,
        CullFaceSideType::FrontAndBack => gl::FRONT_AND_BACK,
    }
}

#[must_use]
pub(crate) fn cull_face_winding(value: CullFaceWindingType) -> u32 {
    match value {
        CullFaceWindingType::Clockwise => gl::CW,
        CullFaceWindingType::CounterClockwise => gl::CCW,
    }
}

#[must_use]
pub(crate) fn texture_filter(value: TextureFilterType) -> i32 {
    match value {
        TextureFilterType::Nearest => gl::NEAREST as i32,
        TextureFilterType::Linear => gl::LINEAR as i32,
    }
}

#[must_use]
pub(crate) fn texture_wrap(value: TextureWrapType) -> i32 {
    match value {
        TextureWrapType::Clamp => gl::CLAMP_TO_EDGE as i32,
        TextureWrapType::Repeat => gl::REPEAT as i32,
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
    use AttributeDataType as A;
    let (components, kind, normalized) = match value {
        A::Byte => (1, gl::BYTE, false),
        A::Byte2 => (2, gl::BYTE, false),
        A::Byte3 => (3, gl::BYTE, false),
        A::Byte4 => (4, gl::BYTE, false),
        A::UByte => (1, gl::UNSIGNED_BYTE, false),
        A::UByte2 => (2, gl::UNSIGNED_BYTE, false),
        A::UByte3 => (3, gl::UNSIGNED_BYTE, false),
        A::UByte4 => (4, gl::UNSIGNED_BYTE, false),
        A::UByte4Normalized => (4, gl::UNSIGNED_BYTE, true),
        A::Short => (1, gl::SHORT, false),
        A::Short2 => (2, gl::SHORT, false),
        A::Short3 => (3, gl::SHORT, false),
        A::Short4 => (4, gl::SHORT, false),
        A::UShort => (1, gl::UNSIGNED_SHORT, false),
        A::UShort2 => (2, gl::UNSIGNED_SHORT, false),
        A::UShort3 => (3, gl::UNSIGNED_SHORT, false),
        A::UShort4 => (4, gl::UNSIGNED_SHORT, false),
        A::Int => (1, gl::INT, false),
        A::Int2 => (2, gl::INT, false),
        A::Int3 => (3, gl::INT, false),
        A::Int4 => (4, gl::INT, false),
        A::UInt => (1, gl::UNSIGNED_INT, false),
        A::UInt2 => (2, gl::UNSIGNED_INT, false),
        A::UInt3 => (3, gl::UNSIGNED_INT, false),
        A::UInt4 => (4, gl::UNSIGNED_INT, false),
        A::Float => (1, gl::FLOAT, false),
        A::Float2 => (2, gl::FLOAT, false),
        A::Float3 => (3, gl::FLOAT, false),
        A::Float4 => (4, gl::FLOAT, false),
    };
    AttributeFormat { components, kind, normalized }
}
