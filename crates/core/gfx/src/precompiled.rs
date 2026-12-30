//! Runtime tables of offline-compiled shader variants registered by a
//! generated style crate, keyed by [`variant_hash`].
//!
//! GPU backends consult these tables before falling back to their built-in
//! shader sources (when the backend's `builtin-shaders` feature is enabled).

use parking_lot::RwLock;

use crate::gpu::ShaderKey;

/// FNV-1a 128-bit offset basis.
const FNV_OFFSET_BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
/// FNV-1a 128-bit prime (`2^88 + 2^8 + 0x3b`).
const FNV_PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

/// Magic header for a Brotli-compressed precompiled Vulkan SPIR-V style pack.
pub const SPIRV_STYLE_PACK_MAGIC: &[u8; 4] = b"MLNS";

/// Size in bytes of one index row in a decompressed SPIR-V style pack:
/// `id: u128` + `v_off: u32` + `v_len: u32` + `f_off: u32` + `f_len: u32`.
const SPIRV_STYLE_ROW_BYTES: usize = 32;

/// A precompiled WGSL shader variant (already preprocessed and specialized).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrecompiledWgsl {
    pub id: u128,
    pub vertex: &'static str,
    pub fragment: &'static str,
}

/// A precompiled GLSL ES 3.00 shader variant (already composed and specialized).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrecompiledGlslEs {
    pub id: u128,
    pub vertex: &'static str,
    pub fragment: &'static str,
}

/// A precompiled MSL shader variant (already composed and specialized).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrecompiledMsl {
    pub id: u128,
    pub source: &'static str,
    pub vertex_fn: &'static str,
    pub fragment_fn: &'static str,
    pub fast_math: bool,
}

static WGSL_TABLE: RwLock<&'static [PrecompiledWgsl]> = RwLock::new(&[]);
static GLSL_ES_TABLE: RwLock<&'static [PrecompiledGlslEs]> = RwLock::new(&[]);
static MSL_TABLE: RwLock<&'static [PrecompiledMsl]> = RwLock::new(&[]);
static SPIRV_PACK: RwLock<Option<&'static [u8]>> = RwLock::new(None);

fn fnv1a_update(mut hash: u128, bytes: &[u8]) -> u128 {
    for &byte in bytes {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// The canonical sort order of a define (`NAME` or `NAME=value`), matching
/// [`ShaderKey::define_values`].
fn define_text<'a>(name: &'a str, value: &'a str) -> impl Iterator<Item = u8> + 'a {
    let equals = if value.is_empty() { "" } else { "=" };
    name.bytes().chain(equals.bytes()).chain(value.bytes())
}

fn hash_canonical<'a>(program_name: &str, defines: impl IntoIterator<Item = (&'a str, &'a str)>) -> u128 {
    let mut hash = FNV_OFFSET_BASIS;
    hash = fnv1a_update(hash, program_name.as_bytes());
    hash = fnv1a_update(hash, b"\0");
    for (name, value) in defines {
        hash = fnv1a_update(hash, name.as_bytes());
        hash = fnv1a_update(hash, b"=");
        hash = fnv1a_update(hash, value.as_bytes());
        hash = fnv1a_update(hash, b"\n");
    }
    hash
}

/// Deterministic FNV-1a 128-bit hash of a shader variant from its program name
/// and `(name, value)` defines.
///
/// Produces the exact same hash as [`variant_hash`] for the same program and
/// define set, independent of input define order.
#[must_use]
pub fn hash_variant_parts(program_name: &str, defines: &[(&str, &str)]) -> u128 {
    let already_canonical = defines.windows(2).all(|pair| {
        let (a_name, a_val) = pair[0];
        let (b_name, b_val) = pair[1];
        define_text(a_name, a_val).cmp(define_text(b_name, b_val)).is_lt()
    });
    if already_canonical {
        return hash_canonical(program_name, defines.iter().copied());
    }
    let mut sorted = defines.to_vec();
    sorted.sort_by(|&(a_name, a_val), &(b_name, b_val)| define_text(a_name, a_val).cmp(define_text(b_name, b_val)));
    sorted.dedup();
    hash_canonical(program_name, sorted)
}

/// Deterministic FNV-1a 128-bit hash of `key`, hashing `key.program().name`,
/// `"\0"`, and each `(name, value)` in [`ShaderKey::define_values`] as
/// `name=value\n`.
#[must_use]
pub fn variant_hash(key: &ShaderKey) -> u128 {
    let defines = key.define_values();
    hash_canonical(key.program().name, defines.iter().map(|(name, value)| (name.as_ref(), value.as_ref())))
}

/// Registers the active table of precompiled WGSL variants, replacing any
/// previously registered table.
pub fn register_wgsl(table: &'static [PrecompiledWgsl]) {
    *WGSL_TABLE.write() = table;
}

/// Looks up a precompiled WGSL variant for `key`.
#[must_use]
pub fn lookup_wgsl(key: &ShaderKey) -> Option<PrecompiledWgsl> {
    let table = *WGSL_TABLE.read();
    if table.is_empty() {
        return None;
    }
    let id = variant_hash(key);
    table.iter().find(|entry| entry.id == id).copied()
}

/// Registers the active table of precompiled GLSL ES variants, replacing any
/// previously registered table.
pub fn register_glsl_es(table: &'static [PrecompiledGlslEs]) {
    *GLSL_ES_TABLE.write() = table;
}

/// Looks up a precompiled GLSL ES variant for `key`.
#[must_use]
pub fn lookup_glsl_es(key: &ShaderKey) -> Option<PrecompiledGlslEs> {
    let table = *GLSL_ES_TABLE.read();
    if table.is_empty() {
        return None;
    }
    let id = variant_hash(key);
    table.iter().find(|entry| entry.id == id).copied()
}

/// Registers the active table of precompiled MSL variants, replacing any
/// previously registered table.
pub fn register_msl(table: &'static [PrecompiledMsl]) {
    *MSL_TABLE.write() = table;
}

/// Looks up a precompiled MSL variant for `key`.
#[must_use]
pub fn lookup_msl(key: &ShaderKey) -> Option<PrecompiledMsl> {
    let table = *MSL_TABLE.read();
    if table.is_empty() {
        return None;
    }
    let id = variant_hash(key);
    table.iter().find(|entry| entry.id == id).copied()
}

/// Registers the active precompiled Vulkan SPIR-V style pack, replacing any
/// previously registered pack. Passing an empty slice clears the pack.
pub fn register_spirv_pack(pack: &'static [u8]) {
    *SPIRV_PACK.write() = (!pack.is_empty()).then_some(pack);
}

/// Returns the currently registered precompiled Vulkan SPIR-V style pack, if
/// any.
#[must_use]
pub fn spirv_pack() -> Option<&'static [u8]> {
    *SPIRV_PACK.read()
}

/// Encodes the uncompressed payload of a SPIR-V style pack:
/// `[count: u32, (id: u128, v_off: u32, v_len: u32, f_off: u32, f_len: u32)*, spirv_bytes...]`
/// (all little-endian, offsets relative to the start of `spirv_bytes`).
///
/// Offline tools Brotli-compress this payload after [`SPIRV_STYLE_PACK_MAGIC`].
pub fn encode_spirv_style_payload(entries: &[(u128, &[u8], &[u8])]) -> Result<Vec<u8>, &'static str> {
    let count = u32::try_from(entries.len()).map_err(|_| "too many SPIR-V style pack entries")?;
    let mut data_len: usize = 0;
    for &(_, vertex, fragment) in entries {
        if !vertex.len().is_multiple_of(4) || !fragment.len().is_multiple_of(4) {
            return Err("SPIR-V stage byte length is not a multiple of 4");
        }
        data_len = data_len
            .checked_add(vertex.len())
            .and_then(|n| n.checked_add(fragment.len()))
            .ok_or("SPIR-V style pack payload size overflow")?;
    }
    let _ = u32::try_from(data_len).map_err(|_| "SPIR-V style pack payload exceeds u32")?;
    let table_len = entries
        .len()
        .checked_mul(SPIRV_STYLE_ROW_BYTES)
        .and_then(|n| n.checked_add(4))
        .ok_or("SPIR-V style pack table size overflow")?;
    let total = table_len.checked_add(data_len).ok_or("SPIR-V style pack size overflow")?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset: u32 = 0;
    for &(id, vertex, fragment) in entries {
        let v_off = offset;
        let v_len = u32::try_from(vertex.len()).map_err(|_| "SPIR-V vertex stage exceeds u32")?;
        offset = offset.checked_add(v_len).ok_or("SPIR-V style pack offset overflow")?;
        let f_off = offset;
        let f_len = u32::try_from(fragment.len()).map_err(|_| "SPIR-V fragment stage exceeds u32")?;
        offset = offset.checked_add(f_len).ok_or("SPIR-V style pack offset overflow")?;
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&v_off.to_le_bytes());
        out.extend_from_slice(&v_len.to_le_bytes());
        out.extend_from_slice(&f_off.to_le_bytes());
        out.extend_from_slice(&f_len.to_le_bytes());
    }
    for &(_, vertex, fragment) in entries {
        out.extend_from_slice(vertex);
        out.extend_from_slice(fragment);
    }
    Ok(out)
}

/// Borrowed `(vertex, fragment)` SPIR-V byte slices decoded from a style pack.
pub type SpirvStageBytes<'a> = (&'a [u8], &'a [u8]);

/// Decodes the vertex and fragment SPIR-V byte slices for `id` from a
/// decompressed SPIR-V style pack payload.
///
/// Returns `Ok(None)` when the payload is well-formed but does not contain
/// `id`, and `Err` when the payload framing or range is invalid.
pub fn decode_spirv_style_payload(bytes: &[u8], id: u128) -> Result<Option<SpirvStageBytes<'_>>, &'static str> {
    let (&count_bytes, rest) = bytes.split_first_chunk::<4>().ok_or("empty SPIR-V style pack")?;
    let count = u32::from_le_bytes(count_bytes) as usize;
    let table_bytes = count.checked_mul(SPIRV_STYLE_ROW_BYTES).ok_or("SPIR-V style pack table overflow")?;
    let (table, code) = rest.split_at_checked(table_bytes).ok_or("truncated SPIR-V style pack table")?;
    let (rows, _) = table.as_chunks::<SPIRV_STYLE_ROW_BYTES>();
    let Some(row) = rows.iter().find(|row| {
        let Some((row_id, _)) = row.split_first_chunk::<16>() else {
            return false;
        };
        u128::from_le_bytes(*row_id) == id
    }) else {
        return Ok(None);
    };
    let read_u32 = |at: usize| -> Result<u32, &'static str> {
        let slice = row.get(at..at + 4).ok_or("truncated SPIR-V style pack row")?;
        let chunk: [u8; 4] = slice.try_into().map_err(|_| "truncated SPIR-V style pack row")?;
        Ok(u32::from_le_bytes(chunk))
    };
    let v_off = read_u32(16)? as usize;
    let v_len = read_u32(20)? as usize;
    let f_off = read_u32(24)? as usize;
    let f_len = read_u32(28)? as usize;
    if !v_len.is_multiple_of(4) || !f_len.is_multiple_of(4) {
        return Err("incomplete SPIR-V word in style pack");
    }
    let slice_range = |off: usize, len: usize| -> Result<&[u8], &'static str> {
        code.get(off..).and_then(|s| s.get(..len)).ok_or("invalid SPIR-V style pack range")
    };
    let vertex = slice_range(v_off, v_len)?;
    let fragment = slice_range(f_off, f_len)?;
    Ok(Some((vertex, fragment)))
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;

    use super::*;
    use crate::projection_variant::ProjectionVariant;
    use crate::shaders::program::{Program, Projection, Property, PropertySet};
    use crate::shaders::source::Sources;

    // Serialize tests that touch global registration tables.
    static TABLE_TEST_LOCK: Mutex<()> = Mutex::new(());

    const TEST_PROGRAM: Program = Program {
        name: "test_fill",
        buffers: &[],
        paint_params: None,
        projection: Projection::None,
        clip_layer_depth: false,
        attributes: &[],
        instance_attributes: &[],
        textures: &[],
        properties: &[Property::new("color"), Property::new("opacity")],
        defines: &[],
        sources: Sources::NONE,
    };

    #[test]
    fn fnv1a_128_offset_basis_matches_spec() {
        // Official FNV-1a 128-bit test vector: offset basis is FNV-0 of the
        // chongo string; empty input returns offset basis.
        let mut h: u128 = 0;
        for &b in b"chongo <Landon Curt Noll> /\\../\\" {
            h = h.wrapping_mul(FNV_PRIME);
            h ^= u128::from(b);
        }
        assert_eq!(h, FNV_OFFSET_BASIS);
        assert_eq!(fnv1a_update(FNV_OFFSET_BASIS, b""), FNV_OFFSET_BASIS);
    }

    #[test]
    fn variant_hash_matches_hash_variant_parts_and_ignores_define_order() {
        let uniforms = PropertySet::of(&TEST_PROGRAM, |p| p.name == "color");
        let key = ShaderKey::variant(&TEST_PROGRAM, ProjectionVariant::Globe, uniforms)
            .with_named_define("MODE", "2")
            .unwrap()
            .with_named_define("FOG", "")
            .unwrap();
        let expected = variant_hash(&key);

        let parts_sorted = hash_variant_parts(
            "test_fill",
            &[("FOG", ""), ("HAS_UNIFORM_u_color", ""), ("MODE", "2"), ("PROJECTION_GLOBE", "")],
        );
        let parts_unsorted = hash_variant_parts(
            "test_fill",
            &[("PROJECTION_GLOBE", ""), ("MODE", "2"), ("FOG", ""), ("HAS_UNIFORM_u_color", "")],
        );
        assert_eq!(expected, parts_sorted);
        assert_eq!(expected, parts_unsorted);

        // Changing program name or define value produces a distinct hash.
        assert_ne!(
            expected,
            hash_variant_parts(
                "other_fill",
                &[("FOG", ""), ("HAS_UNIFORM_u_color", ""), ("MODE", "2"), ("PROJECTION_GLOBE", "")]
            )
        );
        assert_ne!(
            expected,
            hash_variant_parts(
                "test_fill",
                &[("FOG", ""), ("HAS_UNIFORM_u_color", ""), ("MODE", "3"), ("PROJECTION_GLOBE", "")]
            )
        );
    }

    #[test]
    fn tables_register_lookup_and_swap_cleanly() {
        let _guard = TABLE_TEST_LOCK.lock();
        let key = ShaderKey::new(&TEST_PROGRAM);
        let id = variant_hash(&key);

        register_wgsl(&[]);
        assert_eq!(lookup_wgsl(&key), None);
        let wgsl: &'static [PrecompiledWgsl] =
            Box::leak(Box::new([PrecompiledWgsl { id, vertex: "vs", fragment: "fs" }]));
        register_wgsl(wgsl);
        assert_eq!(lookup_wgsl(&key), Some(PrecompiledWgsl { id, vertex: "vs", fragment: "fs" }));
        register_wgsl(&[]);
        assert_eq!(lookup_wgsl(&key), None);

        register_glsl_es(&[]);
        assert_eq!(lookup_glsl_es(&key), None);
        let glsl: &'static [PrecompiledGlslEs] =
            Box::leak(Box::new([PrecompiledGlslEs { id, vertex: "vs_gl", fragment: "fs_gl" }]));
        register_glsl_es(glsl);
        assert_eq!(lookup_glsl_es(&key), Some(PrecompiledGlslEs { id, vertex: "vs_gl", fragment: "fs_gl" }));
        register_glsl_es(&[]);
        assert_eq!(lookup_glsl_es(&key), None);

        register_msl(&[]);
        assert_eq!(lookup_msl(&key), None);
        let msl: &'static [PrecompiledMsl] = Box::leak(Box::new([PrecompiledMsl {
            id,
            source: "msl_src",
            vertex_fn: "vmain",
            fragment_fn: "fmain",
            fast_math: true,
        }]));
        register_msl(msl);
        assert_eq!(
            lookup_msl(&key),
            Some(PrecompiledMsl { id, source: "msl_src", vertex_fn: "vmain", fragment_fn: "fmain", fast_math: true })
        );
        register_msl(&[]);
        assert_eq!(lookup_msl(&key), None);

        register_spirv_pack(&[]);
        assert_eq!(spirv_pack(), None);
        register_spirv_pack(b"MLNS1234");
        assert_eq!(spirv_pack(), Some(&b"MLNS1234"[..]));
        register_spirv_pack(&[]);
        assert_eq!(spirv_pack(), None);
    }

    #[test]
    fn spirv_style_payload_roundtrips_and_rejects_corruption() {
        let v1 = [0x03, 0x02, 0x23, 0x07, 0x00, 0x00, 0x01, 0x00];
        let f1 = [0x03, 0x02, 0x23, 0x07, 0x01, 0x00, 0x01, 0x00];
        let v2 = [0x03, 0x02, 0x23, 0x07, 0x02, 0x00, 0x01, 0x00];
        let f2 = [0x03, 0x02, 0x23, 0x07, 0x03, 0x00, 0x01, 0x00];

        let payload = encode_spirv_style_payload(&[(11, &v1, &f1), (22, &v2, &f2)]).unwrap();
        assert_eq!(decode_spirv_style_payload(&payload, 11).unwrap(), Some((&v1[..], &f1[..])));
        assert_eq!(decode_spirv_style_payload(&payload, 22).unwrap(), Some((&v2[..], &f2[..])));
        assert_eq!(decode_spirv_style_payload(&payload, 99).unwrap(), None);

        // Truncated payloads and unaligned lengths are rejected without panicking.
        assert!(decode_spirv_style_payload(&[], 11).is_err());
        assert!(decode_spirv_style_payload(&payload[..10], 11).is_err());
        assert!(decode_spirv_style_payload(&payload[..payload.len() - 1], 22).is_err());
        assert!(encode_spirv_style_payload(&[(1, &[0u8; 3], &f1)]).is_err());
    }
}
