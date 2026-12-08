//! Overrides `compiler_builtins`' weak `libm` symbols on `wasm32` with either
//! tiny pure-Wasm implementations or direct `Math.*` imports, removing ~22 KiB
//! of software floating-point tables and polynomial approximations from browser
//! builds.

use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(js_namespace = Math)]
extern "C" {
    #[wasm_bindgen(js_name = acos)]
    fn js_acos(x: f64) -> f64;
    #[wasm_bindgen(js_name = asin)]
    fn js_asin(x: f64) -> f64;
    #[wasm_bindgen(js_name = asinh)]
    fn js_asinh(x: f64) -> f64;
    #[wasm_bindgen(js_name = atan)]
    fn js_atan(x: f64) -> f64;
    #[wasm_bindgen(js_name = atan2)]
    fn js_atan2(y: f64, x: f64) -> f64;
    #[wasm_bindgen(js_name = cos)]
    fn js_cos(x: f64) -> f64;
    #[wasm_bindgen(js_name = cosh)]
    fn js_cosh(x: f64) -> f64;
    #[wasm_bindgen(js_name = exp)]
    fn js_exp(x: f64) -> f64;
    #[wasm_bindgen(js_name = expm1)]
    fn js_expm1(x: f64) -> f64;
    #[wasm_bindgen(js_name = hypot)]
    fn js_hypot(x: f64, y: f64) -> f64;
    #[wasm_bindgen(js_name = log)]
    fn js_log(x: f64) -> f64;
    #[wasm_bindgen(js_name = log1p)]
    fn js_log1p(x: f64) -> f64;
    #[wasm_bindgen(js_name = log2)]
    fn js_log2(x: f64) -> f64;
    #[wasm_bindgen(js_name = pow)]
    fn js_pow(x: f64, y: f64) -> f64;
    #[wasm_bindgen(js_name = sin)]
    fn js_sin(x: f64) -> f64;
    #[wasm_bindgen(js_name = sinh)]
    fn js_sinh(x: f64) -> f64;
    #[wasm_bindgen(js_name = tan)]
    fn js_tan(x: f64) -> f64;
    #[wasm_bindgen(js_name = tanh)]
    fn js_tanh(x: f64) -> f64;
}

// Pure-Wasm overrides (zero JS call overhead).

#[unsafe(no_mangle)]
extern "C" fn fmod(x: f64, y: f64) -> f64 {
    if !x.is_finite() || y == 0.0 || y.is_nan() {
        f64::NAN
    } else if y.is_infinite() {
        x
    } else {
        let r = x - (x / y).trunc() * y;
        if r == 0.0 { 0.0_f64.copysign(x) } else { r }
    }
}

#[unsafe(no_mangle)]
extern "C" fn fmodf(x: f32, y: f32) -> f32 {
    fmod(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn fma(a: f64, b: f64, c: f64) -> f64 {
    a * b + c
}

#[unsafe(no_mangle)]
extern "C" fn fmaf(a: f32, b: f32, c: f32) -> f32 {
    a * b + c
}

#[unsafe(no_mangle)]
extern "C" fn round(x: f64) -> f64 {
    let t = x.trunc();
    if (x - t).abs() >= 0.5 { t + 1.0_f64.copysign(x) } else { t }
}

#[unsafe(no_mangle)]
extern "C" fn roundf(x: f32) -> f32 {
    let t = x.trunc();
    if (x - t).abs() >= 0.5 { t + 1.0_f32.copysign(x) } else { t }
}

// `Math.*`-backed `f64` overrides and `f32` forwarders.

#[unsafe(no_mangle)]
extern "C" fn acos(x: f64) -> f64 {
    js_acos(x)
}

#[unsafe(no_mangle)]
extern "C" fn asin(x: f64) -> f64 {
    js_asin(x)
}

#[unsafe(no_mangle)]
extern "C" fn asinh(x: f64) -> f64 {
    js_asinh(x)
}

#[unsafe(no_mangle)]
extern "C" fn atan(x: f64) -> f64 {
    js_atan(x)
}

#[unsafe(no_mangle)]
extern "C" fn atanf(x: f32) -> f32 {
    js_atan(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn atan2(y: f64, x: f64) -> f64 {
    js_atan2(y, x)
}

#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    js_atan2(f64::from(y), f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn cos(x: f64) -> f64 {
    js_cos(x)
}

#[unsafe(no_mangle)]
extern "C" fn cosf(x: f32) -> f32 {
    js_cos(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn cosh(x: f64) -> f64 {
    js_cosh(x)
}

#[unsafe(no_mangle)]
extern "C" fn exp(x: f64) -> f64 {
    js_exp(x)
}

#[unsafe(no_mangle)]
extern "C" fn exp2(x: f64) -> f64 {
    js_pow(2.0, x)
}

#[unsafe(no_mangle)]
extern "C" fn exp2f(x: f32) -> f32 {
    js_pow(2.0, f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn expm1(x: f64) -> f64 {
    js_expm1(x)
}

#[unsafe(no_mangle)]
extern "C" fn hypot(x: f64, y: f64) -> f64 {
    js_hypot(x, y)
}

#[unsafe(no_mangle)]
extern "C" fn ldexp(x: f64, exp: i32) -> f64 {
    if exp > 1023 {
        x * js_pow(2.0, 1023.0) * js_pow(2.0, f64::from(exp - 1023))
    } else if exp < -1022 {
        x * js_pow(2.0, -1022.0) * js_pow(2.0, f64::from(exp + 1022))
    } else {
        x * js_pow(2.0, f64::from(exp))
    }
}

#[unsafe(no_mangle)]
extern "C" fn log(x: f64) -> f64 {
    js_log(x)
}

#[unsafe(no_mangle)]
extern "C" fn log1p(x: f64) -> f64 {
    js_log1p(x)
}

#[unsafe(no_mangle)]
extern "C" fn log2(x: f64) -> f64 {
    js_log2(x)
}

#[unsafe(no_mangle)]
extern "C" fn log2f(x: f32) -> f32 {
    js_log2(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn pow(x: f64, y: f64) -> f64 {
    js_pow(x, y)
}

#[unsafe(no_mangle)]
extern "C" fn powf(x: f32, y: f32) -> f32 {
    js_pow(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn sin(x: f64) -> f64 {
    js_sin(x)
}

#[unsafe(no_mangle)]
extern "C" fn sinf(x: f32) -> f32 {
    js_sin(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
extern "C" fn sinh(x: f64) -> f64 {
    js_sinh(x)
}

#[unsafe(no_mangle)]
extern "C" fn tan(x: f64) -> f64 {
    js_tan(x)
}

#[unsafe(no_mangle)]
extern "C" fn tanh(x: f64) -> f64 {
    js_tanh(x)
}
