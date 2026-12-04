//! The options that callers give a GeoJSON source.

use std::sync::Arc;

use mln_runtime::GeoJsonSourceOptions;
use mln_style::error::Error;
use mln_style::expression::Functions;

use crate::parse_thread;

/// Checks the cluster properties of `options` against `functions` on the
/// parse thread, so that a caller can reject them before it adds the
/// source.
///
/// # Errors
///
/// An invalid argument for cluster properties that aren't a
/// `clusterProperties` object. A failure when the parse thread can't run it.
pub fn check_cluster_properties(options: &GeoJsonSourceOptions, functions: &Arc<Functions>) -> Result<(), Error> {
    if options.cluster_properties.is_none() {
        return Ok(());
    }
    let (options, functions) = (options.clone(), Arc::clone(functions));
    parse_thread::run(move || options.check_cluster_properties(&functions))?
}
