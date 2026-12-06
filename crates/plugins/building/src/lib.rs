//! The `org.maplibre.building` layer plugin: a 3D roofed buildings layer for
//! `mln-rs` supporting OSM `roof:shape` taxonomy, terrain elevation, globe
//! projection, depth-sorted 3D hit testing, and `fill-extrusion` lighting
//! parity.
//!
//! Built solely on [`mln_plugin`], [`BuildingPlugin`] registers identically on
//! an in-process `mln_engine::RegistryBuilder` (`add_layer_plugin`) and on a C
//! Plugin ABI host (`mln_plugin_c::RegistryBuilder::register_layer`).

#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(not(test), warn(clippy::unreachable, clippy::print_stdout, clippy::print_stderr))]

mod geometry;
mod glsl;
mod layer;
mod mesh;
mod msl;
mod program;
mod query;
mod roof;
mod wgsl;

pub use layer::{BuildingInstance, BuildingPlugin, BuildingTileResources, LAYER_TYPE};
