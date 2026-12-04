//! The binding model of mln-rs: what ffi/runtime's binding surface is, as
//! data that every language's emitter reads.
//!
//! - [`schema`]: the types of api.json, which tools/binding-gen extracts
//!   from ffi/runtime/src/api and every emitter reads.
//! - [`frontend`]: the parser of one annotated item, which turns a `syn`
//!   item under an `#[ffi::*]` attribute into model items, or into errors at
//!   the spans that cause them. ffi/macros validates each item with it as the
//!   crate compiles, and tools/binding-gen lowers each item with it, so both
//!   accept the same items.
//! - [`naming`]: the names that the model and its emitters derive from Rust
//!   names.
//! - [`c`]: the C projection, the names of the C API, which the extractor
//!   records in the model.
//! - [`index`]: the model's items by id, and the targets of its intra-doc
//!   links.
//!
//! The front-end checks what one item shows. What needs several items, such
//! as whether a reference names a type of the surface, tools/binding-gen
//! checks.

pub mod c;
pub mod frontend;
pub mod index;
pub mod naming;
pub mod schema;
