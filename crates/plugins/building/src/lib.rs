//! The `org.maplibre.building` layer plugin for `mln-rs`.
//!
//! Renders 3D roofed buildings from polygon features of a geometry source,
//! supporting the OpenStreetMap Simple 3D Buildings (S3DB) roof shapes,
//! `fill-extrusion`-parity directional lighting, 3D depth volume rendering,
//! terrain standing, globe projection, and 3D roof hit testing.
//!
//! Built solely on [`mln_plugin`], [`BuildingPlugin`] registers identically on
//! an in-process `mln_engine::RegistryBuilder` (`add_layer_plugin`) and on a C
//! Plugin ABI host (`mln_plugin_c::RegistryBuilder::register_layer`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

mod glsl;
mod layer;
mod msl;
mod program;
mod query;
mod roof;
mod wgsl;

pub use layer::{BuildingInstance, BuildingPlugin, BuildingTileResources, LAYER_TYPE};
