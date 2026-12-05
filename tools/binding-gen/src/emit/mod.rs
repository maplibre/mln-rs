//! The emitters, each of which writes one language's binding from the model
//! alone.

pub(crate) mod adapter;
pub mod c;
pub(crate) mod c_abi;
pub mod cpp;
pub mod dart;
pub mod dotnet;
pub mod go;
pub mod gobject;
pub mod kotlin;
pub mod python;
pub mod swift;
pub(crate) mod text;
pub mod typescript;
pub mod zig;
