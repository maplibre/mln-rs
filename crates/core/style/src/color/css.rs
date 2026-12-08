// CSS color strings, in the syntaxes that the style spec's colors take.

use super::{Vector3, display_p3_to_srgb, oklab_via_oklch_to_srgb, oklch_to_srgb};

/// The straight red, green, blue and alpha of a CSS color string: named
/// colors, `transparent`, hex with its `#`, `rgb()`, `rgba()`, `hsl()`,
/// `hsla()`, `oklch()`, `oklab()` and `color(display-p3 ...)`. Red, green and
/// blue are outside 0..1 for a color outside sRGB.
pub(super) fn parse(text: &str) -> Option<(Vector3, f64)> {
    let text = text.trim_ascii().to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }
    if text == "transparent" {
        return Some(([0.0; 3], 0.0));
    }
    if let Some(arguments) = text.strip_suffix(')') {
        let (function, arguments) = arguments.split_once('(')?;
        return match function {
            "rgb" | "rgba" => parse_rgb(arguments),
            "hsl" | "hsla" => parse_hsl(arguments),
            "oklch" => {
                let [l, c, h, alpha] = css_components(arguments, [1.0, 0.4, 1.0], true)?;
                Some((oklch_to_srgb(l.clamp(0.0, 1.0), c.max(0.0), (h % 360.0).to_radians()), alpha.clamp(0.0, 1.0)))
            }
            "oklab" => {
                let [l, a, b, alpha] = css_components(arguments, [1.0, 0.4, 0.4], false)?;
                Some((oklab_via_oklch_to_srgb(l.clamp(0.0, 1.0), a, b), alpha.clamp(0.0, 1.0)))
            }
            "color" => {
                // color() reads only Display P3.
                let p3 = arguments.trim_ascii_start().strip_prefix("display-p3")?;
                if !p3.as_bytes().first().is_some_and(u8::is_ascii_whitespace) {
                    return None;
                }
                let [r, g, b, alpha] = css_components(p3, [1.0; 3], false)?;
                Some((display_p3_to_srgb([r, g, b]), alpha.clamp(0.0, 1.0)))
            }
            _ => None,
        };
    }
    let [r, g, b] = lookup_named_color(&text)?;
    Some(([f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0], 1.0))
}

fn lookup_named_color(name: &str) -> Option<[u8; 3]> {
    let bytes = name.as_bytes();
    let grey = bytes.strip_suffix(b"grey");
    let i = NAMED_COLOR_NAMES.as_bytes().split(|&b| b == 0).position(|candidate| {
        candidate == bytes || grey.is_some_and(|prefix| candidate.strip_suffix(b"gray") == Some(prefix))
    })?;
    NAMED_COLOR_RGB.get(i).copied()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// 3, 4, 6 or 8 hex digits: red, green, blue and an optional alpha.
fn parse_hex(hex: &str) -> Option<(Vector3, f64)> {
    let bytes = hex.as_bytes();
    let digits = match bytes.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut channels = [1.0; 4];
    let count = bytes.len() / digits;
    for (i, slot) in channels[..count].iter_mut().enumerate() {
        let base = i * digits;
        // A single digit stands for itself twice: f is ff.
        let value = if digits == 1 {
            hex_nibble(bytes[base])? * 17
        } else {
            hex_nibble(bytes[base])? * 16 + hex_nibble(bytes[base + 1])?
        };
        *slot = f64::from(value) / 255.0;
    }
    Some(([channels[0], channels[1], channels[2]], channels[3]))
}

// rgb() and hsl() read each number as the longest run of `[\de.+-]`, and
// fail when the run as a whole isn't a number.

/// A value of `rgb()` or `hsl()`, and the unit after it.
#[inline(never)]
fn legacy_value(text: &str) -> Option<(f64, &str)> {
    let end = text
        .bytes()
        .position(|b| !(b.is_ascii_digit() || matches!(b, b'e' | b'.' | b'+' | b'-')))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at_checked(end)?;
    Some((crate::string::parse_f64(number)?, unit))
}

/// The alpha of `rgb()` or `hsl()`, a number or a percentage, 1 when it's
/// left out.
fn legacy_alpha(alpha: Option<&str>) -> Option<f64> {
    let Some(alpha) = alpha else { return Some(1.0) };
    let alpha = match legacy_value(alpha)? {
        (alpha, "") => alpha,
        (alpha, "%") => alpha / 100.0,
        _ => return None,
    };
    Some(alpha.clamp(0.0, 1.0))
}

/// The arguments of `rgb()` and `hsl()`: three values and an optional alpha,
/// either all separated by spaces with the alpha after a slash, or all by
/// commas.
#[inline(never)]
fn legacy_arguments(arguments: &str) -> Option<([&str; 3], Option<&str>)> {
    let mut rest = arguments.trim_ascii_start();
    let mut values = [""; 4];
    let mut separators = [b' '; 3];
    let mut count = 0;
    loop {
        let end = rest.bytes().position(|b| b.is_ascii_whitespace() || matches!(b, b',' | b'/')).unwrap_or(rest.len());
        let (head, after) = rest.split_at_checked(end)?;
        *values.get_mut(count)? = head;
        count += 1;
        let trimmed = after.trim_ascii_start();
        if trimmed.is_empty() {
            break;
        }
        rest = match trimmed.as_bytes().first() {
            Some(&b @ (b',' | b'/')) => {
                *separators.get_mut(count - 1)? = b;
                trimmed.get(1..)?.trim_ascii_start()
            }
            _ if trimmed.len() < after.len() => trimmed,
            _ => return None,
        };
    }
    let [first, second, third, alpha] = values;
    match (count, separators) {
        (3, [b' ', b' ', _] | [b',', b',', _]) => Some(([first, second, third], None)),
        (4, [b' ', b' ', b'/'] | [b',', b',', b',']) => Some(([first, second, third], Some(alpha))),
        _ => None,
    }
}

/// `rgb()`'s arguments: red, green and blue all numbers 0..255 or all
/// percentages, clamped.
fn parse_rgb(arguments: &str) -> Option<(Vector3, f64)> {
    let (values, alpha) = legacy_arguments(arguments)?;
    let mut rgb = [0.0; 3];
    let mut units = [""; 3];
    for i in 0..3 {
        (rgb[i], units[i]) = legacy_value(values[i])?;
    }
    let max = match units {
        ["", "", ""] => 255.0,
        ["%", "%", "%"] => 100.0,
        _ => return None,
    };
    for c in &mut rgb {
        *c = (*c / max).clamp(0.0, 1.0);
    }
    Some((rgb, legacy_alpha(alpha)?))
}

/// `hsl()`'s arguments: a hue in degrees, with or without `deg`, and the
/// saturation and lightness as percentages, clamped.
fn parse_hsl(arguments: &str) -> Option<(Vector3, f64)> {
    let ([hue, saturation, lightness], alpha) = legacy_arguments(arguments)?;
    let (hue, "" | "deg") = legacy_value(hue)? else { return None };
    let (saturation, "%") = legacy_value(saturation)? else { return None };
    let (lightness, "%") = legacy_value(lightness)? else { return None };
    // Deviation: an infinite hue is no angle. The spec reads it, as NaN
    // channels.
    if !hue.is_finite() {
        return None;
    }
    Some((hsl_to_srgb(hue, saturation.clamp(0.0, 100.0), lightness.clamp(0.0, 100.0)), legacy_alpha(alpha)?))
}

/// CSS Color 4's HSL to sRGB, the saturation and lightness 0..100.
fn hsl_to_srgb(hue: f64, saturation: f64, lightness: f64) -> Vector3 {
    let hue = hue % 360.0;
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    let (s, l) = (saturation / 100.0, lightness / 100.0);
    let a = s * l.min(1.0 - l);
    let mut rgb = [0.0; 3];
    let offsets = [0.0, 8.0, 4.0];
    for i in 0..3 {
        let k = (offsets[i] + hue / 30.0) % 12.0;
        rgb[i] = l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
    }
    rgb
}

// CSS Color 4's oklch(), oklab() and color(display-p3 ...): space-separated
// numbers, percentages and `none` (0), an optional alpha after a slash, and
// the hue's angle units.

fn count_digits(bytes: &[u8], mut i: usize) -> usize {
    let start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i - start
}

/// `[+-]?(\d+(\.\d+)?|\.\d+)(e[+-]?\d+)?` at the start of `text`, and what
/// follows it.
#[inline(never)]
fn css_number(text: &str) -> Option<(f64, &str)> {
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = count_digits(bytes, end);
    end += whole;
    if bytes.get(end) == Some(&b'.') {
        let fraction = count_digits(bytes, end + 1);
        if fraction == 0 {
            return None;
        }
        end += 1 + fraction;
    } else if whole == 0 {
        return None;
    }
    if bytes.get(end) == Some(&b'e') {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = count_digits(bytes, end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    let (num, rest) = text.split_at_checked(end)?;
    Some((crate::string::parse_f64(num)?, rest))
}

/// A component: `none` is 0, a percentage that share of `percent`, and with
/// `angle` an angle in degrees, its unit's turns wrapped.
fn css_component(text: &str, percent: f64, angle: bool) -> Option<f64> {
    if text == "none" {
        return Some(0.0);
    }
    let (value, unit) = css_number(text)?;
    let degrees_per_unit = match unit {
        "" => return Some(value),
        "%" if !angle => return Some(value / 100.0 * percent),
        "deg" if angle => 1.0,
        "grad" if angle => 0.9,
        "rad" if angle => 180.0 / std::f64::consts::PI,
        "turn" if angle => 360.0,
        _ => return None,
    };
    Some(value % (360.0 / degrees_per_unit) * degrees_per_unit)
}

/// The finite components of a function's arguments `a b c [/ alpha]`, a
/// percentage of each channel a share of `percents`, the third an angle when
/// `angle`. An alpha left out is 1.
#[inline(never)]
fn css_components(arguments: &str, percents: [f64; 3], angle: bool) -> Option<[f64; 4]> {
    let (channels, alpha) = match arguments.split_once('/') {
        Some((channels, alpha)) => (channels, Some(alpha.trim_ascii())),
        None => (arguments, None),
    };
    let mut channels = channels.split_ascii_whitespace();
    let mut components = [0.0; 4];
    for i in 0..3 {
        components[i] = css_component(channels.next()?, percents[i], angle && i == 2)?;
    }
    if channels.next().is_some() {
        return None;
    }
    components[3] = match alpha {
        Some(alpha) if alpha.as_bytes().iter().any(u8::is_ascii_whitespace) => return None,
        Some(alpha) => css_component(alpha, 1.0, false)?,
        None => 1.0,
    };
    components.iter().all(|c| c.is_finite()).then_some(components)
}

/// Packs CSS named colors into a single NUL-delimited name string and a flat
/// RGB byte table so the binary carries no pointer/length table for the 148
/// entries.
macro_rules! named_colors {
    ($(($name:literal, $rgb:expr)),* $(,)?) => {
        const NAMED_COLOR_NAMES: &str = concat!($($name, "\0",)*);
        const NAMED_COLOR_RGB: &[[u8; 3]] = &[$($rgb,)*];
    };
}

// CSS Color 4's named colors (<https://drafts.csswg.org/css-color-4/#named-colors>),
// sorted by name.
named_colors![
    ("aliceblue", [240, 248, 255]),
    ("antiquewhite", [250, 235, 215]),
    ("aqua", [0, 255, 255]),
    ("aquamarine", [127, 255, 212]),
    ("azure", [240, 255, 255]),
    ("beige", [245, 245, 220]),
    ("bisque", [255, 228, 196]),
    ("black", [0, 0, 0]),
    ("blanchedalmond", [255, 235, 205]),
    ("blue", [0, 0, 255]),
    ("blueviolet", [138, 43, 226]),
    ("brown", [165, 42, 42]),
    ("burlywood", [222, 184, 135]),
    ("cadetblue", [95, 158, 160]),
    ("chartreuse", [127, 255, 0]),
    ("chocolate", [210, 105, 30]),
    ("coral", [255, 127, 80]),
    ("cornflowerblue", [100, 149, 237]),
    ("cornsilk", [255, 248, 220]),
    ("crimson", [220, 20, 60]),
    ("cyan", [0, 255, 255]),
    ("darkblue", [0, 0, 139]),
    ("darkcyan", [0, 139, 139]),
    ("darkgoldenrod", [184, 134, 11]),
    ("darkgray", [169, 169, 169]),
    ("darkgreen", [0, 100, 0]),
    ("darkkhaki", [189, 183, 107]),
    ("darkmagenta", [139, 0, 139]),
    ("darkolivegreen", [85, 107, 47]),
    ("darkorange", [255, 140, 0]),
    ("darkorchid", [153, 50, 204]),
    ("darkred", [139, 0, 0]),
    ("darksalmon", [233, 150, 122]),
    ("darkseagreen", [143, 188, 143]),
    ("darkslateblue", [72, 61, 139]),
    ("darkslategray", [47, 79, 79]),
    ("darkturquoise", [0, 206, 209]),
    ("darkviolet", [148, 0, 211]),
    ("deeppink", [255, 20, 147]),
    ("deepskyblue", [0, 191, 255]),
    ("dimgray", [105, 105, 105]),
    ("dodgerblue", [30, 144, 255]),
    ("firebrick", [178, 34, 34]),
    ("floralwhite", [255, 250, 240]),
    ("forestgreen", [34, 139, 34]),
    ("fuchsia", [255, 0, 255]),
    ("gainsboro", [220, 220, 220]),
    ("ghostwhite", [248, 248, 255]),
    ("gold", [255, 215, 0]),
    ("goldenrod", [218, 165, 32]),
    ("gray", [128, 128, 128]),
    ("green", [0, 128, 0]),
    ("greenyellow", [173, 255, 47]),
    ("honeydew", [240, 255, 240]),
    ("hotpink", [255, 105, 180]),
    ("indianred", [205, 92, 92]),
    ("indigo", [75, 0, 130]),
    ("ivory", [255, 255, 240]),
    ("khaki", [240, 230, 140]),
    ("lavender", [230, 230, 250]),
    ("lavenderblush", [255, 240, 245]),
    ("lawngreen", [124, 252, 0]),
    ("lemonchiffon", [255, 250, 205]),
    ("lightblue", [173, 216, 230]),
    ("lightcoral", [240, 128, 128]),
    ("lightcyan", [224, 255, 255]),
    ("lightgoldenrodyellow", [250, 250, 210]),
    ("lightgray", [211, 211, 211]),
    ("lightgreen", [144, 238, 144]),
    ("lightpink", [255, 182, 193]),
    ("lightsalmon", [255, 160, 122]),
    ("lightseagreen", [32, 178, 170]),
    ("lightskyblue", [135, 206, 250]),
    ("lightslategray", [119, 136, 153]),
    ("lightsteelblue", [176, 196, 222]),
    ("lightyellow", [255, 255, 224]),
    ("lime", [0, 255, 0]),
    ("limegreen", [50, 205, 50]),
    ("linen", [250, 240, 230]),
    ("magenta", [255, 0, 255]),
    ("maroon", [128, 0, 0]),
    ("mediumaquamarine", [102, 205, 170]),
    ("mediumblue", [0, 0, 205]),
    ("mediumorchid", [186, 85, 211]),
    ("mediumpurple", [147, 112, 219]),
    ("mediumseagreen", [60, 179, 113]),
    ("mediumslateblue", [123, 104, 238]),
    ("mediumspringgreen", [0, 250, 154]),
    ("mediumturquoise", [72, 209, 204]),
    ("mediumvioletred", [199, 21, 133]),
    ("midnightblue", [25, 25, 112]),
    ("mintcream", [245, 255, 250]),
    ("mistyrose", [255, 228, 225]),
    ("moccasin", [255, 228, 181]),
    ("navajowhite", [255, 222, 173]),
    ("navy", [0, 0, 128]),
    ("oldlace", [253, 245, 230]),
    ("olive", [128, 128, 0]),
    ("olivedrab", [107, 142, 35]),
    ("orange", [255, 165, 0]),
    ("orangered", [255, 69, 0]),
    ("orchid", [218, 112, 214]),
    ("palegoldenrod", [238, 232, 170]),
    ("palegreen", [152, 251, 152]),
    ("paleturquoise", [175, 238, 238]),
    ("palevioletred", [219, 112, 147]),
    ("papayawhip", [255, 239, 213]),
    ("peachpuff", [255, 218, 185]),
    ("peru", [205, 133, 63]),
    ("pink", [255, 192, 203]),
    ("plum", [221, 160, 221]),
    ("powderblue", [176, 224, 230]),
    ("purple", [128, 0, 128]),
    ("rebeccapurple", [102, 51, 153]),
    ("red", [255, 0, 0]),
    ("rosybrown", [188, 143, 143]),
    ("royalblue", [65, 105, 225]),
    ("saddlebrown", [139, 69, 19]),
    ("salmon", [250, 128, 114]),
    ("sandybrown", [244, 164, 96]),
    ("seagreen", [46, 139, 87]),
    ("seashell", [255, 245, 238]),
    ("sienna", [160, 82, 45]),
    ("silver", [192, 192, 192]),
    ("skyblue", [135, 206, 235]),
    ("slateblue", [106, 90, 205]),
    ("slategray", [112, 128, 144]),
    ("snow", [255, 250, 250]),
    ("springgreen", [0, 255, 127]),
    ("steelblue", [70, 130, 180]),
    ("tan", [210, 180, 140]),
    ("teal", [0, 128, 128]),
    ("thistle", [216, 191, 216]),
    ("tomato", [255, 99, 71]),
    ("turquoise", [64, 224, 208]),
    ("violet", [238, 130, 238]),
    ("wheat", [245, 222, 179]),
    ("white", [255, 255, 255]),
    ("whitesmoke", [245, 245, 245]),
    ("yellow", [255, 255, 0]),
    ("yellowgreen", [154, 205, 50]),
];

#[cfg(test)]
mod tests;
