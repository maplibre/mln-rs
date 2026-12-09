use super::{Color, ColorSpace};

/// Any color: finite straight channels and an alpha within 0..=1.
fn any_color() -> Color {
    let (r, g, b, a): (f32, f32, f32, f32) = kani::any();
    kani::assume(r.is_finite() && g.is_finite() && b.is_finite() && (0.0..=1.0).contains(&a));
    Color::rgba(r, g, b, a)
}

/// Blending two colors in RGB, at any point along the way or past either
/// end, as an easing that overshoots gives, has an alpha within 0..=1. (Past
/// 1e100, the channels' blend overflows to infinities whose sum is NaN.)
#[kani::proof]
fn an_rgb_blend_has_an_alpha_within_0_and_1() {
    let (from, to) = (any_color(), any_color());
    let t: f64 = kani::any();
    kani::assume(t.abs() <= 1e100);
    let blend = Color::interpolate(&from, &to, t, ColorSpace::Rgb);
    assert!((0.0..=1.0).contains(&blend.alpha()));
}
