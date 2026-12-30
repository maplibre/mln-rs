//! Retain only the stage pairs a map uses. Paint specializations share
//! both the compressed modules and the cache entry.
use std::io::Read as _;
use std::sync::Arc;

use mln_gfx::gpu::{OnceCache, ShaderKey};
use mln_gfx::precompiled::{SPIRV_STYLE_PACK_MAGIC, decode_spirv_style_payload, spirv_pack, variant_hash};
#[cfg(feature = "builtin-shaders")]
use mln_gfx::shaders::program::PropertySet;
#[cfg(feature = "builtin-shaders")]
use mln_gfx::shaders::spirv::{payload, specializes_paint, variant};
use parking_lot::Mutex;
use spirv::{Capability, ExecutionModel, Op};

struct DecompressedStylePack {
    ptr: usize,
    len: usize,
    bytes: Arc<[u8]>,
}

#[cfg(feature = "builtin-shaders")]
static CACHE: OnceCache<ShaderKey, Stages> = OnceCache::new();
static STYLE_DECOMPRESSED: Mutex<Option<DecompressedStylePack>> = Mutex::new(None);
static STYLE_CACHE: OnceCache<(usize, usize, u128), Stages> = OnceCache::new();

#[derive(Debug)]
pub(crate) struct Stages {
    pub(crate) vertex: Vec<u32>,
    pub(crate) fragment: Vec<u32>,
    /// Whether these modules select paint uniforms via specialization constant 0.
    /// Built-in shader packs do; precompiled style packs bake `HAS_UNIFORM_u_*`
    /// directly into each variant.
    pub(crate) specializes_paint: bool,
}

pub(crate) fn load(key: &ShaderKey) -> Result<Arc<Stages>, String> {
    if let Some(pack) = spirv_pack()
        && let Some(stages) = load_from_style_pack(key, pack)?
    {
        return Ok(stages);
    }
    #[cfg(feature = "builtin-shaders")]
    {
        let specializes = specializes_paint(key);
        let cache_key = if specializes { key.clone().with_uniforms(PropertySet::default()) } else { key.clone() };
        CACHE.get_or_try_init(&cache_key, || {
            let pack = key.program().sources.spirv.ok_or("missing Vulkan shader pack")?;
            unpack(&cache_key, pack, specializes)
        })
    }
    #[cfg(not(feature = "builtin-shaders"))]
    {
        Err(format!("missing precompiled SPIR-V variant for {} (builtin-shaders disabled)", key.program().name))
    }
}

fn decompress_brotli(compressed: &[u8]) -> Result<Vec<u8>, String> {
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut decoded = Vec::new();
    brotli_decompressor::Decompressor::new(compressed, 16384)
        .take(LIMIT + 1)
        .read_to_end(&mut decoded)
        .map_err(|e| e.to_string())?;
    if decoded.len() > LIMIT as usize {
        return Err("Vulkan shader pack exceeds 64 MiB".into());
    }
    Ok(decoded)
}

fn decompress_style_pack(pack: &'static [u8]) -> Result<Arc<[u8]>, String> {
    let ptr = pack.as_ptr() as usize;
    let len = pack.len();
    {
        let guard = STYLE_DECOMPRESSED.lock();
        if let Some(cached) = guard.as_ref()
            && cached.ptr == ptr
            && cached.len == len
        {
            return Ok(Arc::clone(&cached.bytes));
        }
    }
    let compressed = pack.strip_prefix(SPIRV_STYLE_PACK_MAGIC).ok_or("unsupported Vulkan style shader pack magic")?;
    let bytes: Arc<[u8]> = Arc::from(decompress_brotli(compressed)?);
    *STYLE_DECOMPRESSED.lock() = Some(DecompressedStylePack { ptr, len, bytes: Arc::clone(&bytes) });
    Ok(bytes)
}

fn load_from_style_pack(key: &ShaderKey, pack: &'static [u8]) -> Result<Option<Arc<Stages>>, String> {
    let id = variant_hash(key);
    let decoded = decompress_style_pack(pack)?;
    let Some((v_bytes, f_bytes)) = decode_spirv_style_payload(&decoded, id).map_err(|e| format!("{e} for {key:?}"))?
    else {
        return Ok(None);
    };
    let cache_key = (pack.as_ptr() as usize, pack.len(), id);
    let stages = STYLE_CACHE.get_or_try_init(&cache_key, || {
        let to_words = |bytes: &[u8], model| -> Result<Vec<u32>, String> {
            let (chunks, tail) = bytes.as_chunks::<4>();
            if !tail.is_empty() {
                return Err(format!("incomplete SPIR-V word for {key:?}"));
            }
            let words: Vec<u32> = chunks.iter().copied().map(u32::from_le_bytes).collect();
            check_stage(&words, model).map_err(|e| format!("{e} for {key:?}"))?;
            Ok(words)
        };
        Ok(Stages {
            vertex: to_words(v_bytes, ExecutionModel::Vertex)?,
            fragment: to_words(f_bytes, ExecutionModel::Fragment)?,
            specializes_paint: false,
        })
    })?;
    Ok(Some(stages))
}

#[cfg(feature = "builtin-shaders")]
fn unpack(key: &ShaderKey, pack: &[u8], specializes_paint: bool) -> Result<Stages, String> {
    let compressed = payload(key.program(), pack)?;
    let decoded = decompress_brotli(compressed)?;
    decode(&decoded, variant(key), specializes_paint).map_err(|e| format!("{e} for {key:?}"))
}

/// A 128-bit variant key and two word ranges relative to the end of the
/// table. Several rows can share a stage.
#[cfg(feature = "builtin-shaders")]
fn decode(bytes: &[u8], id: [u8; 16], specializes_paint: bool) -> Result<Stages, &'static str> {
    let (words, tail) = bytes.as_chunks::<4>();
    if !tail.is_empty() {
        return Err("incomplete SPIR-V word");
    }
    let (&size, rest) = words.split_first().ok_or("empty SPIR-V pack")?;
    let (table, code) = rest.split_at_checked(u32::from_le_bytes(size) as usize).ok_or("invalid SPIR-V table")?;
    let (rows, tail) = table.as_chunks::<8>();
    if !tail.is_empty() {
        return Err("incomplete SPIR-V table");
    }
    let row = rows.iter().find(|row| row[..4].as_flattened() == id).ok_or("missing SPIR-V variant")?;
    let [_, _, _, _, v, nv, f, nf] = row.map(u32::from_le_bytes);
    let stage = |start: u32, len: u32, model| {
        let slice =
            code.get(start as usize..).and_then(|words| words.get(..len as usize)).ok_or("invalid SPIR-V range")?;
        let words: Vec<_> = slice.iter().copied().map(u32::from_le_bytes).collect();
        check_stage(&words, model)?;
        Ok::<_, &'static str>(words)
    };
    Ok(Stages {
        vertex: stage(v, nv, ExecutionModel::Vertex)?,
        fragment: stage(f, nf, ExecutionModel::Fragment)?,
        specializes_paint,
    })
}

/// The generator runs spirv-val. Check the module framing and target at
/// the boundary as well, including packs received through the plugin ABI.
fn check_stage(words: &[u32], model: ExecutionModel) -> Result<(), &'static str> {
    let [0x0723_0203, 0x0001_0000, _, bound, 0, body @ ..] = words else {
        return Err("expected SPIR-V 1.0");
    };
    if *bound == 0 {
        return Err("invalid SPIR-V id bound");
    }
    let mut body = body;
    let mut main = false;
    while let Some(&first) = body.first() {
        let n = (first >> 16) as usize;
        let (op, rest) = body.split_at_checked(n).filter(|_| n != 0).ok_or("invalid SPIR-V instruction length")?;
        let opcode = first & 0xffff;
        if opcode == Op::Extension as u32 {
            return Err("unexpected SPIR-V extension");
        }
        if opcode == Op::Capability as u32
            && !matches!(op, [_, cap] if *cap == Capability::Shader as u32 || *cap == Capability::ImageQuery as u32)
        {
            return Err("unsupported SPIR-V capability");
        }
        if opcode == Op::EntryPoint as u32 {
            if main || !matches!(op, [_, stage, _, 0x6e69_616d, 0, ..] if *stage == model as u32) {
                return Err("unexpected SPIR-V entry point");
            }
            main = true;
        }
        body = rest;
    }
    main.then_some(()).ok_or("missing SPIR-V entry point")
}

#[cfg(all(test, feature = "builtin-shaders"))]
mod tests {
    use super::*;

    #[test]
    fn corrupted_packs_are_rejected_before_decompression() {
        let program = mln_builtins::shaders::map_programs().next().unwrap();
        let key = ShaderKey::new(program);
        let mut pack = program.sources.spirv.unwrap().to_vec();
        pack.pop();
        assert!(unpack(&key, &pack, false).unwrap_err().contains("corrupt"));
        pack[3] += 1;
        assert!(unpack(&key, &pack, false).unwrap_err().contains("version"));
    }

    #[test]
    fn a_module_must_contain_main_for_the_requested_stage() {
        let program = mln_builtins::shaders::map_programs().next().unwrap();
        let stages = load(&ShaderKey::new(program)).unwrap();
        assert!(check_stage(&stages.vertex, ExecutionModel::Fragment).is_err());
        assert!(check_stage(&stages.vertex[..5], ExecutionModel::Vertex).is_err());
        let mut words = stages.vertex.clone();
        words[5] = 0;
        assert!(check_stage(&words, ExecutionModel::Vertex).is_err());
    }

    #[test]
    fn variant_keys_preserve_values_and_ignore_define_order() {
        let key = ShaderKey::new(mln_builtins::shaders::map_programs().next().unwrap());
        let fast = key.clone().with_named_define("MODE", "1").unwrap().with_named_define("FOG", "").unwrap();
        let fog = key.with_named_define("FOG", "").unwrap();
        assert_eq!(variant(&fast), variant(&fog.clone().with_named_define("MODE", "1").unwrap()));
        assert_ne!(variant(&fast), variant(&fog.with_named_define("MODE", "2").unwrap()));
    }
}
