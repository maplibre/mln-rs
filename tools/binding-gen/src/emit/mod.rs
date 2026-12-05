//! The emitters, each of which writes one language's binding from the model
//! alone.

pub mod c;
pub(crate) mod c_abi;
pub mod cpp;
pub mod go;
pub mod dotnet;
pub mod python;
pub mod swift;
pub(crate) mod text;
pub mod zig;
