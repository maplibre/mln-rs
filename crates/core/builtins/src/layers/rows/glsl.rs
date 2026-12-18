macro_rules! texture_rows {
    () => {
        r"
#define ROW_QUAD(i) texelFetch(u_feature_rows, ivec2((i) & 1023u, (i) >> 10u), 0)
"
    };
}

macro_rules! buffer_rows {
    () => {
        r"
#define ROW_QUAD(i) vec4(featureRows.words[4u*(i)], featureRows.words[4u*(i)+1u], featureRows.words[4u*(i)+2u], featureRows.words[4u*(i)+3u])
"
    };
}

pub(crate) use buffer_rows;
pub(crate) use texture_rows;
