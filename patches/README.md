# Patched dependencies

Copies of crates.io packages with a fix that their upstream hasn't released,
which `[patch.crates-io]` in the root Cargo.toml puts in place of the
published package. Each copy is the published package's library and license,
with its change. They aren't part of the workspace, and the formatter
(.config/dprint.jsonc) leaves them as upstream formats them.

Once a release has the fix, update to it and delete the copy and its
`[patch.crates-io]` line. maplibre/mln-rs#263 tracks each fix upstream.

- `fsst-rs`: on 32-bit targets, where `u64` aligns to 4 bytes, its hash table
  entry was 12 bytes and failed the crate's assertion that it is 16. The copy
  aligns the entry to 8 bytes.
- `mlt-core`: on `wasm32`, replaces the monomorphized decoder/encoder stack,
  SIMD Morton expansion, FastPFor, `bitvec`, and large `MltError` enum with a
  compact Tag01 MLT decoder (`wasm_decoder.rs`), keeping the unmodified
  upstream crate on native targets.
- `unicode-bidi`: replaces the 18 KiB `(char, char, BidiClass)` range table and
  768 B `bidi_pairs_table` with a compact ASCII + block-1024 SoA RLE table and
  `[(u16, i8)]` pairs table, and replaces `BracketPair::sort_by_key` with
  insertion sort to avoid pulling in `core::slice::sort::stable`.
- `unicode-linebreak`: replaces the 18.7 KiB `BREAK_PROP_TRIE_*` arrays with a
  compact ASCII + block-256 SoA RLE table, and replaces the multi-layer
  `linebreaks` iterator combinator chain with a concrete `Linebreaks` struct.
- `unicode-properties`: replaces the 41.6 KiB `(char, char, GeneralCategory)`
  range table with a compact ASCII + block-256 SoA RLE table.
