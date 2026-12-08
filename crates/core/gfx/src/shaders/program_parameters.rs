#[derive(Clone, Debug)]
pub struct ProgramParameters {
    // The order is that of the defines in the shaders' keys.
    defines: Vec<(String, String)>,
}

/// Formats a positive finite `f32` (such as a device pixel ratio) as a decimal
/// literal without pulling `core::num::imp::flt2dec` into `wasm32` builds.
#[cfg(any(target_family = "wasm", test))]
fn format_decimal_compact(value: f32) -> String {
    const SCALE: u64 = 1_000_000;
    let v = f64::from(value);
    if !v.is_finite() {
        return (if v.is_nan() {
            "NaN"
        } else if v.is_sign_negative() {
            "-inf"
        } else {
            "inf"
        })
        .to_owned();
    }
    // Scale by 10^6 (sufficient for all shader pixel ratios like 1.0, 1.25, 1.5, 2.625, 1.333333).
    let scaled = (v.abs() * (SCALE as f64) + 0.5) as u64;
    let mut whole = scaled / SCALE;
    let mut frac = (scaled % SCALE) as u32;
    let mut buf = [0u8; 32];
    let mut i = buf.len();
    if frac == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        for _ in 0..6 {
            let d = (frac % 10) as u8;
            frac /= 10;
            if d != 0 || i < buf.len() {
                i -= 1;
                buf[i] = b'0' + d;
            }
        }
    }
    i -= 1;
    buf[i] = b'.';
    loop {
        i -= 1;
        buf[i] = b'0' + (whole % 10) as u8;
        whole /= 10;
        if whole == 0 {
            break;
        }
    }
    if v.is_sign_negative() && v != 0.0 {
        i -= 1;
        buf[i] = b'-';
    }
    str::from_utf8(&buf[i..]).unwrap_or("1.0").to_owned()
}

/// The define value: the shortest digits, with a trailing ".0" for a whole
/// number. Only the shaders' keys hold it.
fn to_string_decimal(value: f32) -> String {
    #[cfg(target_family = "wasm")]
    {
        format_decimal_compact(value)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let v = f64::from(value);
        if v.is_finite() && v == v.trunc() { format!("{v:.1}") } else { format!("{v}") }
    }
}

impl ProgramParameters {
    #[must_use]
    pub fn new(pixel_ratio: f32) -> Self {
        let defines = vec![("DEVICE_PIXEL_RATIO".to_owned(), to_string_decimal(pixel_ratio))];
        ProgramParameters { defines }
    }

    /// Each define's name and value (empty for a bare name), in the shaders'
    /// keys' order.
    #[must_use]
    pub fn defines(&self) -> &[(String, String)] {
        &self.defines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel ratio is a float literal in the shaders, a whole one too.
    #[test]
    fn the_pixel_ratio_defines_a_float_literal() {
        for (pixel_ratio, value) in [(1.0, "1.0"), (2.5, "2.5"), (3.0, "3.0")] {
            let defines = ProgramParameters::new(pixel_ratio).defines().to_vec();
            assert_eq!(defines, [("DEVICE_PIXEL_RATIO".to_owned(), value.to_owned())], "{pixel_ratio}");
        }
        for (pixel_ratio, value) in
            [(0.5, "0.5"), (1.0, "1.0"), (1.25, "1.25"), (2.5, "2.5"), (2.625, "2.625"), (3.0, "3.0")]
        {
            assert_eq!(format_decimal_compact(pixel_ratio), value, "{pixel_ratio}");
        }
    }
}
