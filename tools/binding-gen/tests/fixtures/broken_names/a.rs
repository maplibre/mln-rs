//! The first module.

/// A record that another module names too.
#[ffi::record]
pub struct Twin {
    pub a: u32,
}

/// Resets the first module; [`reset`] is this one.
#[ffi::export]
pub fn reset() {}

/// A batch, whose lists of statuses and of one status have no plural to count
/// by.
#[ffi::record]
pub struct Batch {
    pub statuses: Vec<u32>,
    pub status: Vec<u32>,
    #[ffi(c_count = "stretch_x_count")]
    pub stretch_x: Vec<f32>,
}

/// Settings whose name has no plural to name their mask by.
#[ffi::options]
pub struct CameraConfig {
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
}

/// Settings that name their mask.
#[ffi::options(c_mask = "lens_config")]
pub struct LensConfig {
    #[ffi(bit = 0)]
    pub zoom: Option<f64>,
}

/// An expression.
#[ffi::object]
#[derive(Clone)]
pub struct Expression(Arc<Inner>);

#[ffi::export]
impl Expression {
    /// Compares the expression with another, which C would name like it.
    pub fn compare(&self, expression: Json) -> bool {}
}
