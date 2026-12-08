//! Compact `DMat4` helpers.
//!
//! On `wasm32`, `glam`'s inline `DMat4` operations expand to hundreds of bytes
//! of scalar `f64` instructions at every call site. Outlining the heavy ops and
//! specializing affine post-multiplications avoids duplicating matrix code
//! across the camera modules while staying inline on native targets.

use glam::{DMat4, DVec3, DVec4};

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul(a: &DMat4, b: &DMat4) -> DMat4 {
    *a * *b
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_try_inverse(m: &DMat4) -> Option<DMat4> {
    m.try_inverse()
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_project_point3(m: &DMat4, p: DVec3) -> DVec3 {
    m.project_point3(p)
}

#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_vec4(m: &DMat4, v: DVec4) -> DVec4 {
    *m * v
}

/// Returns `m * DMat4::from_translation(t)`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_translation(mut m: DMat4, t: DVec3) -> DMat4 {
    m.w_axis = m.x_axis * t.x + m.y_axis * t.y + m.z_axis * t.z + m.w_axis;
    m
}

/// Returns `m * DMat4::from_scale(s)`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_scale(mut m: DMat4, s: DVec3) -> DMat4 {
    m.x_axis *= s.x;
    m.y_axis *= s.y;
    m.z_axis *= s.z;
    m
}

/// Returns `m * DMat4::from_rotation_x(angle)`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_rot_x(mut m: DMat4, angle: f64) -> DMat4 {
    let (s, c) = angle.sin_cos();
    let y = m.y_axis * c + m.z_axis * s;
    let z = -m.y_axis * s + m.z_axis * c;
    m.y_axis = y;
    m.z_axis = z;
    m
}

/// Returns `m * DMat4::from_rotation_y(angle)`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_rot_y(mut m: DMat4, angle: f64) -> DMat4 {
    let (s, c) = angle.sin_cos();
    let x = m.x_axis * c - m.z_axis * s;
    let z = m.x_axis * s + m.z_axis * c;
    m.x_axis = x;
    m.z_axis = z;
    m
}

/// Returns `m * DMat4::from_rotation_z(angle)`.
#[cfg_attr(target_family = "wasm", inline(never))]
pub(crate) fn dmat4_mul_rot_z(mut m: DMat4, angle: f64) -> DMat4 {
    let (s, c) = angle.sin_cos();
    let x = m.x_axis * c + m.y_axis * s;
    let y = -m.x_axis * s + m.y_axis * c;
    m.x_axis = x;
    m.y_axis = y;
    m
}
