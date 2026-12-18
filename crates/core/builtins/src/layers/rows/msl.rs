macro_rules! texture_rows {
    () => {
        r"
#define ROWS texture2d<float, access::read>
#define ROW_DATA feature_rows
float4 row_quad(ROWS rows, uint i) {
    return rows.read(uint2(i & 1023u, i >> 10u));
}
"
    };
}

macro_rules! buffer_rows {
    () => {
        r"
#define ROWS device const float*
#define ROW_DATA featureRows
float4 row_quad(ROWS rows, uint i) {
    return float4(rows[4*i], rows[4*i+1], rows[4*i+2], rows[4*i+3]);
}
"
    };
}

pub(crate) use buffer_rows;
pub(crate) use texture_rows;
