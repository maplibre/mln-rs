# mln-rs-ffi-runtime

The internal runtime that mln-rs's language adapters share, such as the C API in
[ffi/c](../c). It holds the rules that every binding needs, over the public Rust
API, so that each adapter keeps only what is particular to its language. Later
phases generate the bindings from this crate.

It is not published.
