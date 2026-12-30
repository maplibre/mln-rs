//! The Metal shaders: the engine's MSL, and the declarations of what each
//! program reads, which a program's MSL takes from the program.

#[cfg(feature = "builtin-shaders")]
mod declarations;
/// The engine's MSL.
#[cfg(feature = "builtin-shaders")]
#[rustfmt::skip]
pub(crate) mod prelude;
pub(crate) mod shader_source;

#[cfg(all(test, feature = "builtin-shaders"))]
mod msl_compile_test;
