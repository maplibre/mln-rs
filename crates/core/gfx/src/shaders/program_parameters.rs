/// What every variant of the programs is compiled with: the device pixel
/// ratio (`DEVICE_PIXEL_RATIO`).
#[derive(Clone, Debug)]
pub struct ProgramParameters {
    pixel_ratio: f32,
}

impl ProgramParameters {
    #[must_use]
    pub fn new(pixel_ratio: f32) -> Self {
        ProgramParameters { pixel_ratio }
    }

    /// The value of `DEVICE_PIXEL_RATIO`, a float literal: the shortest
    /// digits, with a trailing ".0" for a whole number.
    #[must_use]
    pub fn pixel_ratio_literal(&self) -> String {
        let v = f64::from(self.pixel_ratio);
        if v.is_finite() && v == v.trunc() { format!("{v:.1}") } else { format!("{v}") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel ratio is a float literal in the shaders, a whole one too.
    #[test]
    fn the_pixel_ratio_defines_a_float_literal() {
        for (pixel_ratio, value) in [(1.0, "1.0"), (2.5, "2.5"), (3.0, "3.0")] {
            assert_eq!(ProgramParameters::new(pixel_ratio).pixel_ratio_literal(), value, "{pixel_ratio}");
        }
    }
}
