macro_rules! texture_rows {
    () => {
        r"
fn row_quad(i: u32) -> vec4<f32> {
    return textureLoad(feature_rows, vec2<u32>(i & 1023u, i >> 10u), 0);
}
"
    };
}

macro_rules! buffer_rows {
    () => {
        r"
fn row_quad(i: u32) -> vec4<f32> {
    return vec4<f32>(featureRows[4u*i], featureRows[4u*i+1u], featureRows[4u*i+2u], featureRows[4u*i+3u]);
}
"
    };
}

pub(crate) use buffer_rows;
pub(crate) use texture_rows;
