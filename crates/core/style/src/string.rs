// Number formatting and parsing, Unicode case conversion, and the longest
// number prefix of a string.
//
// On `wasm32`, rare non-ASCII case conversions and non-trivial float parsing
// and formatting delegate to the browser's JS builtins (`js-sys`) so the Wasm
// binary does not link `core::unicode::unicode_data`, `core::num::dec2flt`, or
// `core::num::flt2dec`'s lookup tables.

/// Locale-independent Unicode uppercase conversion (matching
/// `str::to_uppercase`).
#[must_use]
pub fn to_uppercase(s: &str) -> String {
    #[cfg(not(target_family = "wasm"))]
    {
        s.to_uppercase()
    }
    #[cfg(target_family = "wasm")]
    {
        if s.is_ascii() { s.to_ascii_uppercase() } else { String::from(js_sys::JsString::from(s).to_upper_case()) }
    }
}

/// Locale-independent Unicode lowercase conversion (matching
/// `str::to_lowercase`).
#[must_use]
pub fn to_lowercase(s: &str) -> String {
    #[cfg(not(target_family = "wasm"))]
    {
        s.to_lowercase()
    }
    #[cfg(target_family = "wasm")]
    {
        if s.is_ascii() { s.to_ascii_lowercase() } else { String::from(js_sys::JsString::from(s).to_lower_case()) }
    }
}

/// `value` as JavaScript's `Number.prototype.toString()` writes it: the
/// shortest digits that read back as `value`, positional from `1e-6` up to
/// `1e21` and with an exponent outside that range (`1e+21`, `1.5e-7`). `-0`
/// is `"0"`; NaN and infinities are `"NaN"`, `"Infinity"` and `"-Infinity"`.
/// When two shortest forms are equally close to `value`, the last digit can
/// differ from JavaScript's, which picks the even one.
#[must_use]
pub fn to_string_double(value: f64) -> String {
    #[cfg(not(target_family = "wasm"))]
    {
        if value == 0.0 {
            "0".into()
        } else if (1e-6..1e21).contains(&value.abs()) {
            // `Display` writes the shortest round-trip digits without an exponent.
            value.to_string()
        } else if value.is_finite() {
            // `LowerExp` writes the same digits as "1.5e-7" or "1e21".
            let s = format!("{value:e}");
            if s.contains("e-") { s } else { s.replacen('e', "e+", 1) }
        } else if value.is_nan() {
            "NaN".into()
        } else if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    }
    #[cfg(target_family = "wasm")]
    {
        if value == 0.0 {
            return "0".into();
        }
        // Fast path for exact safe integers (-2^53 < value < 2^53) without
        // crossing the JS boundary or pulling `flt2dec` / `core::fmt`.
        if value.is_finite() && value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
            let n = value as i64;
            let mut buf = [0u8; 21];
            let mut i = buf.len();
            let mut mag = n.unsigned_abs();
            loop {
                i -= 1;
                buf[i] = b'0' + (mag % 10) as u8;
                mag /= 10;
                if mag == 0 {
                    break;
                }
            }
            if n < 0 {
                i -= 1;
                buf[i] = b'-';
            }
            return std::str::from_utf8(&buf[i..]).unwrap_or("0").to_owned();
        }
        js_sys::Number::from(value).to_string_with_radix(10).map(String::from).unwrap_or_default()
    }
}

/// Outcome of validating and fast-path parsing a float string matching
/// `str::parse::<f64>()`'s grammar.
#[cfg(any(target_family = "wasm", test))]
#[derive(Debug, PartialEq)]
enum FastFloat {
    Invalid,
    Value(f64),
    Fallback,
}

/// Validates `s` against Rust's `f64::from_str` grammar and resolves special
/// values and exact <=15-digit decimals in Rust.
#[cfg(any(target_family = "wasm", test))]
fn parse_f64_fast(s: &str) -> FastFloat {
    let bytes = s.as_bytes();
    let mut p = 0usize;
    let negative = match bytes.first() {
        Some(b'-') => {
            p = 1;
            true
        }
        Some(b'+') => {
            p = 1;
            false
        }
        _ => false,
    };
    let rest = &bytes[p..];
    if rest.is_empty() {
        return FastFloat::Invalid;
    }
    if rest.eq_ignore_ascii_case(b"inf") || rest.eq_ignore_ascii_case(b"infinity") {
        return FastFloat::Value(if negative { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if rest.eq_ignore_ascii_case(b"nan") {
        return FastFloat::Value(if negative { -f64::NAN } else { f64::NAN });
    }
    let mut mantissa = 0u64;
    let mut sig_digits = 0usize;
    let mut scan_digits = |p: &mut usize| -> usize {
        let mut count = 0usize;
        while let Some(&b @ b'0'..=b'9') = bytes.get(*p) {
            if mantissa != 0 || b != b'0' {
                if sig_digits < 16 {
                    mantissa = mantissa * 10 + u64::from(b - b'0');
                }
                sig_digits += 1;
            }
            count += 1;
            *p += 1;
        }
        count
    };
    let int_digits = scan_digits(&mut p);
    let mut frac_digits = 0usize;
    if bytes.get(p) == Some(&b'.') {
        p += 1;
        frac_digits = scan_digits(&mut p);
    }
    if int_digits + frac_digits == 0 {
        return FastFloat::Invalid;
    }
    let mut has_exp = false;
    if matches!(bytes.get(p), Some(b'e' | b'E')) {
        has_exp = true;
        p += 1;
        if matches!(bytes.get(p), Some(b'+' | b'-')) {
            p += 1;
        }
        let exp_start = p;
        while matches!(bytes.get(p), Some(b'0'..=b'9')) {
            p += 1;
        }
        if p == exp_start {
            return FastFloat::Invalid;
        }
    }
    if p != bytes.len() {
        return FastFloat::Invalid;
    }
    if !has_exp {
        if mantissa == 0 {
            return FastFloat::Value(if negative { -0.0 } else { 0.0 });
        }
        if sig_digits <= 15 && frac_digits <= 15 {
            let mut scale = 1.0f64;
            for _ in 0..frac_digits {
                scale *= 10.0;
            }
            let val = (mantissa as f64) / scale;
            return FastFloat::Value(if negative { -val } else { val });
        }
    }
    FastFloat::Fallback
}

/// Parses a decimal floating-point number (plus `inf`, `infinity`, and `nan`
/// case-insensitively), matching `str::parse::<f64>()`'s grammar and IEEE-754
/// rounding.
#[must_use]
pub fn parse_f64(s: &str) -> Option<f64> {
    #[cfg(not(target_family = "wasm"))]
    {
        s.parse::<f64>().ok()
    }
    #[cfg(target_family = "wasm")]
    {
        match parse_f64_fast(s) {
            FastFloat::Invalid => None,
            FastFloat::Value(v) => Some(v),
            FastFloat::Fallback => Some(js_sys::parse_float(s)),
        }
    }
}

/// `value` as the `f64` with the same shortest decimal digits, so that an
/// `f32` of `0.3` reads back as `0.3`.
#[must_use]
pub(crate) fn shortest_f32_as_f64(value: f32) -> f64 {
    #[cfg(not(target_family = "wasm"))]
    {
        value.to_string().parse().unwrap_or_else(|_| f64::from(value))
    }
    #[cfg(target_family = "wasm")]
    {
        let d = f64::from(value);
        if !value.is_finite() || (value.fract() == 0.0 && value.abs() < 16_777_216.0) {
            return d;
        }
        // `f64::from(value)` is exact, so the shortest `toPrecision(p)`
        // (1 <= p <= 9) that rounds back to `value` as `f32` yields the same
        // shortest decimal digits without linking `flt2dec::<f32>`.
        let num = js_sys::Number::from(d);
        for precision in 1..=9 {
            if let Ok(s) = num.to_precision(precision) {
                let parsed = js_sys::parse_float(&String::from(s));
                if parsed as f32 == value {
                    return parsed;
                }
            }
        }
        d
    }
}

/// The longest prefix of `s`, after leading whitespace, that is a number
/// `str::parse::<f32>` and `<f64>` accept: an optional sign, then decimal
/// digits with an optional `.` and exponent, or `inf`, `infinity` or `nan` in
/// any case. Empty when `s` doesn't start with one.
#[must_use]
pub fn float_prefix(s: &str) -> &str {
    let s = s.trim_start();
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    for word in ["infinity", "inf", "nan"] {
        if b.get(end..end + word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word.as_bytes())) {
            return &s[..end + word.len()];
        }
    }
    let int = digits(end);
    end += int;
    if b.get(end) == Some(&b'.') {
        let frac = digits(end + 1);
        if int + frac == 0 {
            return "";
        }
        end += 1 + frac;
    } else if int == 0 {
        return "";
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exp = digits(end + 1 + sign);
        if exp > 0 {
            end += 1 + sign + exp;
        }
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_print_as_javascript_prints_them() {
        for (value, printed) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.5, "1.5"),
            (-10.0, "-10"),
            (255.0, "255"),
            (0.1, "0.1"),
            (32_768.01, "32768.01"),
            (-32_768.123_456_789, "-32768.123456789"),
            (std::f64::consts::PI, "3.141592653589793"),
            (12_340_000_000.0, "12340000000"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (0.000_001, "0.000001"),
            (5.32e-5, "0.0000532"),
            (1e-7, "1e-7"),
            (123.456e-10, "1.23456e-8"),
            (5.32e-40, "5.32e-40"),
            (-1.5e300, "-1.5e+300"),
            (5e-324, "5e-324"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(to_string_double(value), printed, "{value:e}");
        }
    }

    #[test]
    fn float_prefix_is_the_longest_number_at_the_start() {
        assert_eq!(float_prefix(" -1.5e+3x"), "-1.5e+3");
        assert_eq!(float_prefix("6.02e-23"), "6.02e-23");
        assert_eq!(float_prefix(".5"), ".5");
        assert_eq!(float_prefix("5."), "5.");
        assert_eq!(float_prefix("5.e2"), "5.e2");
        assert_eq!(float_prefix("1e"), "1");
        assert_eq!(float_prefix("1e+"), "1");
        assert_eq!(float_prefix("50%"), "50");
        assert_eq!(float_prefix("INFINITY!"), "INFINITY");
        assert_eq!(float_prefix("+infx"), "+inf");
        assert_eq!(float_prefix("nan(1)"), "nan");
        // Hexadecimal is not parsed: "0x10" reads as 0.
        assert_eq!(float_prefix("0x10"), "0");
        for none in ["", ".", "-", "+.", "e5", "x1", "in"] {
            assert_eq!(float_prefix(none), "", "{none:?}");
        }
    }

    #[test]
    fn parse_f64_fast_matches_std_parse_grammar_and_rounding() {
        for s in [
            "0",
            "-0",
            "+0",
            "-0.0",
            "0.000000000000001",
            "-0.00000000000000000000",
            "000000000000000000.5",
            "12",
            "+.5",
            "5.",
            "-122.4194155",
            "999999999999999",
            "0.123456789012345",
            "inf",
            "-INF",
            "+Infinity",
            "NaN",
            "-nan",
        ] {
            let expected: f64 = s.parse().unwrap();
            let FastFloat::Value(actual) = parse_f64_fast(s) else {
                panic!("expected fast path for {s:?}");
            };
            if expected.is_nan() {
                assert!(actual.is_nan() && actual.is_sign_negative() == expected.is_sign_negative(), "{s:?}");
            } else {
                assert_eq!(actual.to_bits(), expected.to_bits(), "{s:?}");
            }
        }
        for s in [
            "1e2",
            "5.e2",
            ".1e-4",
            "1e400",
            "-1e-400",
            "1000000000000000",
            "0.0000000000000001",
            "3.141592653589793238",
        ] {
            assert_eq!(parse_f64_fast(s), FastFloat::Fallback, "{s:?}");
            assert!(s.parse::<f64>().is_ok(), "{s:?}");
        }
        for bad in [
            "", "+", "-", ".", "+.", "-.", "1e", "1e+", "1e-", "1.2.3", "--1", "+-1", "12px", " 1", "1 ", "1_000",
            "0x10", "in", "nan(1)",
        ] {
            assert_eq!(parse_f64_fast(bad), FastFloat::Invalid, "{bad:?}");
            assert!(bad.parse::<f64>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn case_conversion_handles_ascii_and_unicode() {
        for (input, upper, lower) in
            [("Hello", "HELLO", "hello"), ("straße", "STRASSE", "straße"), ("ὈΔΥΣΣΕΎΣ", "ὈΔΥΣΣΕΎΣ", "ὀδυσσεύς")]
        {
            assert_eq!(to_uppercase(input), upper);
            assert_eq!(to_lowercase(input), lower);
        }
    }
}
