//! The hash maps and sets of mln-rs.
//!
//! Their keys include layer IDs, source IDs and feature properties from
//! styles and tiles off the network, so the hasher has to resist keys crafted
//! to collide. foldhash's `RandomState` seeds each process from its address
//! space layout and the clock, and hashes short keys much faster than std's
//! default hasher. In the browser's wasm32-unknown-unknown, where there is no
//! clock or address randomization to read, its seed comes from addresses
//! alone, as std's does there.

/// The [`BuildHasher`](std::hash::BuildHasher) of [`HashMap`] and [`HashSet`].
#[cfg(all(not(mln_bench_fixed_hash), not(target_family = "wasm")))]
pub type RandomState = foldhash::fast::RandomState;

/// Compact non-inlined wrapper around `foldhash::fast::RandomState` for Wasm,
/// shared with `mln_wire` so `HashMap` / `KeyIndex` share one hasher type.
#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
pub type RandomState = mln_wire::CompactRandomState;

#[cfg(all(not(mln_bench_fixed_hash), target_family = "wasm"))]
pub type CompactHasher = mln_wire::CompactHasher;

/// The benchmarks' builds (`tools/bench/profile.toml`) set the
/// `mln_bench_fixed_hash` cfg, which gives every map the same seed, so that
/// each process hashes alike and a benchmark does the same work every run.
#[cfg(mln_bench_fixed_hash)]
pub type RandomState = foldhash::fast::FixedState;

/// Whether [`RandomState`] has a fixed seed, as in the benchmarks' builds.
#[doc(hidden)]
pub const SEED_IS_FIXED: bool = cfg!(mln_bench_fixed_hash);

/// A [`std::collections::HashMap`] with mln-rs's hasher on native targets, or
/// a compact type-erased open-addressing map on `wasm32` to avoid
/// monomorphizing `SwissTable` probing and rehashing across every `(K, V)` pair.
#[cfg(not(target_family = "wasm"))]
#[expect(clippy::disallowed_types, reason = "the one place that names it")]
pub type HashMap<K, V> = std::collections::HashMap<K, V, RandomState>;

#[cfg(target_family = "wasm")]
pub type HashMap<K, V> = mln_wire::compact_map::HashMap<K, V, RandomState>;

/// A [`std::collections::HashSet`] with mln-rs's hasher on native targets, or
/// a compact type-erased open-addressing set on `wasm32`.
#[cfg(not(target_family = "wasm"))]
#[expect(clippy::disallowed_types, reason = "the one place that names it")]
pub type HashSet<T> = std::collections::HashSet<T, RandomState>;

#[cfg(target_family = "wasm")]
pub type HashSet<T> = mln_wire::compact_map::HashSet<T, RandomState>;

#[cfg(not(target_family = "wasm"))]
pub use std::collections::hash_map::Entry;

#[cfg(target_family = "wasm")]
pub use mln_wire::compact_map::Entry;

/// A hash of `bytes` that is the same for the same bytes throughout the
/// process, to tell whether data changed without keeping a copy of it.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::BuildHasher;
    #[cfg(all(target_family = "wasm", not(mln_bench_fixed_hash)))]
    {
        mln_wire::CompactRandomState.hash_one(bytes)
    }
    #[cfg(all(target_family = "wasm", mln_bench_fixed_hash))]
    {
        foldhash::fast::FixedState::with_seed(0).hash_one(bytes)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        foldhash::quality::FixedState::default().hash_one(bytes)
    }
}
