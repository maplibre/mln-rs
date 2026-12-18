pub(crate) const TEXTURE_ROWS: &str = r"
#define ROWS Texture2D<float4>
#define ROW_DATA feature_rows_texture
float4 row_quad(ROWS rows, uint i) {
    return rows.Load(int3(i & 1023u, i >> 10u, 0));
}
";

pub(crate) const BUFFER_ROWS: &str = r"
#define ROWS StructuredBuffer<float>
#define ROW_DATA featureRows
float4 row_quad(ROWS rows, uint i) {
    return float4(rows[4*i], rows[4*i+1], rows[4*i+2], rows[4*i+3]);
}
";
