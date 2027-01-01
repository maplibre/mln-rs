//! The hash maps and sets of mln-rs.
//!
//! Uses [`rustc_hash::FxBuildHasher`], a zero-sized non-cryptographic hasher
//! shared across all targets and crates so maps carry no per-instance seed and
//! avoid inlining a wide sponge into every monomorphized table operation.

/// The [`BuildHasher`](std::hash::BuildHasher) of [`HashMap`] and [`HashSet`].
pub type HashState = rustc_hash::FxBuildHasher;

/// A [`std::collections::HashMap`] with mln-rs's hasher. Create one with
/// `default()`, or `with_capacity_and_hasher(n, HashState::default())`.
#[expect(clippy::disallowed_types, reason = "the one place that names it")]
pub type HashMap<K, V> = std::collections::HashMap<K, V, HashState>;

/// A [`std::collections::HashSet`] with mln-rs's hasher. Create one with
/// `default()`, or `with_capacity_and_hasher(n, HashState::default())`.
#[expect(clippy::disallowed_types, reason = "the one place that names it")]
pub type HashSet<T> = std::collections::HashSet<T, HashState>;

/// A 64-bit hash of `bytes` that is the same for the same bytes throughout the
/// process, to tell whether data changed without keeping a copy of it.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    // 64-bit multiplicative mix over 8-byte words so 32-bit targets (wasm32,
    // armv7, i686) still get a full 64-bit digest.
    const K: u64 = 0xf135_7aea_2e62_a9c5;
    let mut hash = (bytes.len() as u64).wrapping_mul(K);
    let (chunks, rem) = bytes.as_chunks::<8>();
    for chunk in chunks {
        hash = hash.wrapping_add(u64::from_le_bytes(*chunk)).wrapping_mul(K);
    }
    if !rem.is_empty() {
        let mut tail = [0u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        hash = hash.wrapping_add(u64::from_le_bytes(tail)).wrapping_mul(K);
    }
    hash.rotate_left(26) ^ hash
}

#[cfg(test)]
mod tests {
    use super::hash_bytes;

    #[test]
    fn hash_bytes_is_deterministic_and_sensitive_to_length_and_tail() {
        assert_eq!(hash_bytes(b"tile payload"), hash_bytes(b"tile payload"));
        assert_ne!(hash_bytes(b""), hash_bytes(&[0]));
        assert_ne!(hash_bytes(&[0]), hash_bytes(&[0, 0]));
        assert_ne!(hash_bytes(b"abcdefgh"), hash_bytes(b"abcdefgi"));
        assert_ne!(hash_bytes(b"abcdefgh1"), hash_bytes(b"abcdefgh2"));
        assert_ne!(hash_bytes(b"abcdefgh1"), hash_bytes(b"abcdefgh1\0"));
    }
}
