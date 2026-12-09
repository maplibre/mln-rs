/// What every variant of the programs is compiled with
#[derive(Clone, Debug)]
pub struct ProgramParameters {
    pixel_ratio: f32,
}

impl ProgramParameters {
    #[must_use]
    pub fn new(pixel_ratio: f32) -> Self {
        ProgramParameters { pixel_ratio }
    }

    /// The value of `DEVICE_PIXEL_RATIO` as a float literal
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
        assert_eq!(ProgramParameters::new(1.0).pixel_ratio_literal(), "1.0");
        assert_eq!(ProgramParameters::new(2.5).pixel_ratio_literal(), "2.5");
        assert_eq!(ProgramParameters::new(3.0).pixel_ratio_literal(), "3.0");
    }
}
