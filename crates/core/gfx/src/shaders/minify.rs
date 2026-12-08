//! Compile-time shader source minification for GLSL and WGSL.
//!
//! Strips comments, indentation, blank lines, and redundant horizontal
//! whitespace at compile time while keeping preprocessor directives (`#...`)
//! on their own lines with their token boundaries intact.

const fn is_horiz_space(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\r'
}

const fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

const fn is_ident_or_num(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
}

/// Minification mode controlling language-specific compile-time reductions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MinifyMode {
    /// Generic GLSL / WGSL whitespace and comment stripping plus directive normalization.
    Generic,
    /// GLSL ES (`mln_gl`): also strips `MLN_LOC(...)`, unwraps `MLN_ELEM(id)` -> `id`,
    /// evaluates `#ifdef MLN_GL` / `#ifndef MLN_GL` with `MLN_GL` defined, shortens
    /// float literals, and compacts internal prelude identifiers.
    GlslEs,
    /// GLSL ES vertex stage (`mln_gl`): [`GlslEs`](Self::GlslEs) plus strips
    /// redundant `highp` qualifiers on float/vector/matrix types (`precision highp float`
    /// is set in the vertex prelude).
    GlslEsVertex,
    /// WGSL (`mln_webgpu`): also replaces verbose vector/matrix types (`vec4<f32>`,
    /// `mat4x4<f32>`, etc.) with WGSL 1.0 predeclared type aliases (`vec4f`, `mat4x4f`),
    /// shortens float literals, and compacts internal prelude/stage identifiers.
    Wgsl,
}

impl MinifyMode {
    const fn is_glsl_es(self) -> bool {
        matches!(self, Self::GlslEs | Self::GlslEsVertex)
    }
}

const fn is_ident_start_char(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn starts_with(src: &[u8], i: usize, pat: &[u8]) -> bool {
    if i + pat.len() > src.len() {
        return false;
    }
    let mut k = 0;
    while k < pat.len() {
        if src[i + k] != pat[k] {
            return false;
        }
        k += 1;
    }
    true
}

const fn bytes_eq(src: &[u8], start: usize, end: usize, pat: &[u8]) -> bool {
    if end - start != pat.len() {
        return false;
    }
    let mut k = 0;
    while k < pat.len() {
        if src[start + k] != pat[k] {
            return false;
        }
        k += 1;
    }
    true
}

/// Matches a WGSL verbose vector/matrix type at `src[i..]`, returning
/// `(matched_byte_len, replacement_alias)` if found.
const fn match_wgsl_alias(src: &[u8], i: usize) -> Option<(usize, &'static [u8])> {
    const TABLE: &[(&[u8], &[u8])] = &[
        (b"vec2<f32>", b"vec2f"),
        (b"vec3<f32>", b"vec3f"),
        (b"vec4<f32>", b"vec4f"),
        (b"vec2<i32>", b"vec2i"),
        (b"vec3<i32>", b"vec3i"),
        (b"vec4<i32>", b"vec4i"),
        (b"vec2<u32>", b"vec2u"),
        (b"vec3<u32>", b"vec3u"),
        (b"vec4<u32>", b"vec4u"),
        (b"mat2x2<f32>", b"mat2x2f"),
        (b"mat3x3<f32>", b"mat3x3f"),
        (b"mat4x4<f32>", b"mat4x4f"),
    ];
    let mut k = 0;
    while k < TABLE.len() {
        let (pat, rep) = TABLE[k];
        if starts_with(src, i, pat) {
            return Some((pat.len(), rep));
        }
        k += 1;
    }
    None
}

/// Maps internal prelude / stage identifiers (not part of the plugin shader
/// contract) to short 2-character names, applied consistently to both the
/// backend preludes and built-in shader sources.
const fn match_internal_ident(src: &[u8], start: usize, end: usize, mode: MinifyMode) -> Option<&'static [u8]> {
    const COMMON: &[(&[u8], &[u8])] = &[
        (b"projectTileWithPoles", b"_a"),
        (b"projectLineThickness", b"_b"),
        (b"circumferenceRatioAtTileY", b"_c"),
        (b"antimeridianClipX", b"_e"),
        (b"clippedAtAntimeridian", b"_f"),
        (b"applyLayerDepth", b"_g"),
        (b"globeExpm1", b"_h"),
        (b"globeAtan", b"_i"),
        (b"globeTan", b"_j"),
        (b"globeTurn", b"_k"),
        (b"globeComputeClippingZ", b"_l"),
        (b"globeElevate", b"_m"),
        (b"GLOBE_RADIUS", b"_n"),
        (b"GLOBE_ANCHOR", b"_o"),
        (b"GLOBE_PI", b"_p"),
        (b"unpack_float", b"_q"),
        (b"decode_color", b"_r"),
        (b"unpack_opacity", b"_s"),
        (b"get_pattern_pos", b"_t"),
        (b"atlas_pos", b"_u"),
        (b"pat_uv", b"_v"),
        (b"fill_pat_mix", b"_w"),
        (b"round_corner", b"_x"),
        (b"screen_pos", b"_y"),
        (b"outline_corner", b"_z"),
        (b"OutlineCorner", b"_A"),
        (b"line_geom", b"_B"),
        (b"LineGeom", b"_C"),
        (b"line_vertex_geom", b"_D"),
        (b"line_dist", b"_E"),
        (b"line_sdf_uv", b"_G"),
        (b"line_alpha", b"_H"),
        (b"line_sdf_a", b"_I"),
        (b"line_pat_uv", b"_J"),
        (b"symbol_project", b"_K"),
        (b"symbol_fade_op", b"_L"),
        (b"symbol_sdf_shade", b"_M"),
        (b"wall_normal", b"_N"),
        (b"fe_wall", b"_O"),
        (b"fe_wall_geom", b"_P"),
        (b"FeWall", b"_Q"),
        (b"fe_shade", b"_R"),
        (b"fe_light_at", b"_S"),
        (b"fe_light_of", b"_T"),
        (b"fe_lighting_of", b"_U"),
        (b"tile_clip_rect", b"_W"),
        (b"tile_clipped", b"_X"),
        (b"mln_ground_depth_opacity", b"_Y"),
        (b"ground_visibility_tex", b"_Z"),
        (b"LINE_NORMAL_SCALE", b"_0"),
        (b"LN_GEOM", b"_2"),
        (b"SY_PROJ", b"_3"),
    ];
    const WGSL_ONLY: &[(&[u8], &[u8])] =
        &[(b"projectTile", b"_4"), (b"VertexOutput", b"_V"), (b"FragmentInput", b"_F")];
    let id_len = end - start;
    if id_len < 6 {
        return None;
    }
    let first = src[start];
    let mut k = 0;
    while k < COMMON.len() {
        let (pat, rep) = COMMON[k];
        if pat.len() == id_len && pat[0] == first && bytes_eq(src, start, end, pat) {
            return Some(rep);
        }
        k += 1;
    }
    if matches!(mode, MinifyMode::Wgsl) {
        let mut j = 0;
        while j < WGSL_ONLY.len() {
            let (pat, rep) = WGSL_ONLY[j];
            if pat.len() == id_len && pat[0] == first && bytes_eq(src, start, end, pat) {
                return Some(rep);
            }
            j += 1;
        }
    }
    None
}

/// Returns whether `src[i..]` is a redundant `highp ` qualifier in a GLSL ES
/// vertex shader (followed by a float/vec/mat type and not preceded by
/// `precision`).
const fn is_redundant_vertex_highp(src: &[u8], i: usize) -> Option<usize> {
    const FLOAT_TYPES: &[&[u8]] = &[b"float", b"vec2", b"vec3", b"vec4", b"mat2", b"mat3", b"mat4"];
    if !starts_with(src, i, b"highp") {
        return None;
    }
    let mut p = i + 5;
    if p >= src.len() || !is_horiz_space(src[p]) {
        return None;
    }
    while p < src.len() && is_horiz_space(src[p]) {
        p += 1;
    }
    // Check that we are not in `precision highp float;`.
    let mut b = i;
    while b > 0 && is_horiz_space(src[b - 1]) {
        b -= 1;
    }
    if b >= 9 && bytes_eq(src, b - 9, b, b"precision") && (b == 9 || !is_ident_char(src[b - 10])) {
        return None;
    }
    let mut k = 0;
    while k < FLOAT_TYPES.len() {
        let ty = FLOAT_TYPES[k];
        if starts_with(src, p, ty) && (p + ty.len() == src.len() || !is_ident_char(src[p + ty.len()])) {
            return Some(p);
        }
        k += 1;
    }
    None
}

/// Returns whether `src[i]` is the macro name immediately after `#define `.
const fn is_after_define(src: &[u8], i: usize) -> bool {
    let mut b = i;
    while b > 0 && is_horiz_space(src[b - 1]) {
        b -= 1;
    }
    b >= 7 && bytes_eq(src, b - 7, b, b"#define") && (b == 7 || src[b - 8] == b'\n')
}

/// Checks for a float literal at `src[i..]` that can be shortened:
/// - `<digits>.0` -> `<digits>.` (e.g. `0.0` -> `0.`, `1.0` -> `1.`, `255.0` -> `255.`)
/// - `0.<frac>` -> `.<frac>` (e.g. `0.5` -> `.5`, `0.01` -> `.01`)
///
/// Returns `Some((emit_start, emit_end, next_i))` when a shortening applies.
const fn shorten_float_literal(src: &[u8], i: usize) -> Option<(usize, usize, usize)> {
    let len = src.len();
    if i >= len || !src[i].is_ascii_digit() {
        return None;
    }
    if i > 0 && (is_ident_char(src[i - 1]) || src[i - 1] == b'.') {
        return None;
    }
    let mut p = i;
    while p < len && src[p].is_ascii_digit() {
        p += 1;
    }
    if p >= len || src[p] != b'.' {
        return None;
    }
    let dot = p;
    p += 1;
    let frac_start = p;
    while p < len && src[p].is_ascii_digit() {
        p += 1;
    }
    let frac_end = p;
    if frac_end == frac_start {
        return None;
    }
    // Leave exponents/suffixes (`1.0e5`, `1.0f`, `0.5h`) untouched.
    if frac_end < len && (is_ident_char(src[frac_end]) || src[frac_end] == b'.') {
        return None;
    }
    // `<digits>.0` (all fractional digits are '0') -> `<digits>.`
    let mut all_zero = true;
    let mut k = frac_start;
    while k < frac_end {
        if src[k] != b'0' {
            all_zero = false;
            break;
        }
        k += 1;
    }
    if all_zero {
        return Some((i, dot + 1, frac_end));
    }
    // `0.<nonzero>` -> `.<nonzero>`
    if dot == i + 1 && src[i] == b'0' {
        return Some((dot, frac_end, frac_end));
    }
    None
}

/// Parses a single-identifier `#ifdef`/`#ifndef`/`#if defined(...)`/`#if !defined(...)`
/// directive in `src[start..line_end]` (where `start` points after `#`).
/// Returns `(is_ifndef, ident_start, ident_end)` if it is a pure single-symbol test.
const fn parse_simple_if(src: &[u8], start: usize, line_end: usize) -> Option<(bool, usize, usize)> {
    let mut p = start;
    while p < line_end && is_horiz_space(src[p]) {
        p += 1;
    }
    // Check `#ifdef IDENT` or `#ifndef IDENT`
    let (neg, kw_len) = if starts_with(src, p, b"ifdef") && (p + 5 == line_end || is_horiz_space(src[p + 5])) {
        (false, 5)
    } else if starts_with(src, p, b"ifndef") && (p + 6 == line_end || is_horiz_space(src[p + 6])) {
        (true, 6)
    } else if starts_with(src, p, b"if")
        && p + 2 < line_end
        && (is_horiz_space(src[p + 2]) || src[p + 2] == b'(' || src[p + 2] == b'!')
    {
        p += 2;
        while p < line_end && is_horiz_space(src[p]) {
            p += 1;
        }
        let neg = if p < line_end && src[p] == b'!' {
            p += 1;
            while p < line_end && is_horiz_space(src[p]) {
                p += 1;
            }
            true
        } else {
            false
        };
        if !starts_with(src, p, b"defined") {
            return None;
        }
        p += 7;
        while p < line_end && is_horiz_space(src[p]) {
            p += 1;
        }
        if p >= line_end || src[p] != b'(' {
            return None;
        }
        p += 1;
        while p < line_end && is_horiz_space(src[p]) {
            p += 1;
        }
        let id_start = p;
        while p < line_end && is_ident_char(src[p]) {
            p += 1;
        }
        let id_end = p;
        if id_end == id_start {
            return None;
        }
        while p < line_end && is_horiz_space(src[p]) {
            p += 1;
        }
        if p >= line_end || src[p] != b')' {
            return None;
        }
        p += 1;
        while p < line_end && is_horiz_space(src[p]) {
            p += 1;
        }
        if p != line_end {
            return None;
        }
        return Some((neg, id_start, id_end));
    } else {
        return None;
    };

    p += kw_len;
    while p < line_end && is_horiz_space(src[p]) {
        p += 1;
    }
    let id_start = p;
    while p < line_end && is_ident_char(src[p]) {
        p += 1;
    }
    let id_end = p;
    if id_end == id_start {
        return None;
    }
    while p < line_end && is_horiz_space(src[p]) {
        p += 1;
    }
    if p != line_end {
        return None;
    }
    Some((neg, id_start, id_end))
}

/// Checks if the directive word after `#` in `src[start..line_end]` equals `kw`.
const fn directive_is(src: &[u8], start: usize, line_end: usize, kw: &[u8]) -> bool {
    let mut p = start;
    while p < line_end && is_horiz_space(src[p]) {
        p += 1;
    }
    if !starts_with(src, p, kw) {
        return false;
    }
    let after = p + kw.len();
    after == line_end || !is_ident_char(src[after])
}

/// Finds the end of the current line, stopping before `\n` or an inline `//` comment.
const fn directive_code_end(src: &[u8], start: usize) -> (usize, usize) {
    let len = src.len();
    let mut p = start;
    let mut code_end = len;
    while p < len && src[p] != b'\n' {
        if code_end == len && src[p] == b'/' && p + 1 < len && src[p + 1] == b'/' {
            code_end = p;
        }
        p += 1;
    }
    if code_end == len {
        code_end = p;
    }
    (code_end, p)
}

/// Delimiters that never combine with any adjacent character into a multi-char
/// operator in GLSL or WGSL.
const fn is_safe_delim(b: u8) -> bool {
    matches!(b, b'{' | b'}' | b'(' | b')' | b'[' | b']' | b';' | b',')
}

/// Operator punctuation that can safely lose surrounding spaces when adjacent
/// to an identifier, number, or safe delimiter, but must keep space between
/// two operator characters (e.g. `a - -b`, `a / *`, `vec2<vec2<f32> >`).
const fn is_op_punct(b: u8) -> bool {
    matches!(b, b'=' | b'+' | b'-' | b'*' | b'/' | b'<' | b'>' | b'!' | b'&' | b'|' | b'^' | b'%' | b'?' | b':')
}

/// Whether a space between `prev` and `next` on a non-preprocessor line can be
/// omitted without changing tokenization in GLSL or WGSL.
const fn can_omit_space(prev: u8, next: u8) -> bool {
    if is_safe_delim(prev) || is_safe_delim(next) {
        return true;
    }
    if is_op_punct(prev) && is_ident_or_num(next) {
        return true;
    }
    if is_ident_or_num(prev) && is_op_punct(next) {
        return true;
    }
    false
}

/// Conditional frame kinds tracked when evaluating `MLN_GL` in `MinifyMode::GlslEs`.
const FRAME_PASS: u8 = 0;
const FRAME_MLN_TRUE: u8 = 1;
const FRAME_MLN_FALSE: u8 = 2;

const fn emit_byte(out: &mut Option<&mut [u8]>, w: &mut usize, b: u8) {
    if let Some(buf) = out {
        buf[*w] = b;
    }
    *w += 1;
}

const fn emit_slice(out: &mut Option<&mut [u8]>, w: &mut usize, bytes: &[u8]) {
    let mut k = 0;
    while k < bytes.len() {
        emit_byte(out, w, bytes[k]);
        k += 1;
    }
}

const fn emit_range(out: &mut Option<&mut [u8]>, w: &mut usize, src: &[u8], start: usize, end: usize) {
    let mut k = start;
    while k < end {
        emit_byte(out, w, src[k]);
        k += 1;
    }
}

/// Minifies `src` into `out` (when `out` is `Some`), returning the exact
/// minified byte length.
const fn minify_pass(src: &[u8], mut out: Option<&mut [u8]>, mode: MinifyMode) -> usize {
    let len = src.len();
    let mut i = 0;
    let mut w = 0;
    let mut at_line_start = true;
    let mut in_directive = false;
    let mut pending_space = false;
    let mut last_byte: u8 = 0;

    // Conditional stack for `MLN_GL` evaluation in `MinifyMode::GlslEs`.
    let mut frame_kind = [0u8; 32];
    let mut frame_parent_active = [true; 32];
    let mut depth: usize = 0;
    let mut active = true;

    while i < len {
        let b = src[i];

        // Line comment: skip until newline (keep newline handling below).
        if b == b'/' && i + 1 < len && src[i + 1] == b'/' {
            i += 2;
            while i < len && src[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment: skip until `*/`; treat as whitespace separator.
        if b == b'/' && i + 1 < len && src[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(src[i] == b'*' && src[i + 1] == b'/') {
                if src[i] == b'\n' {
                    at_line_start = true;
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            if active && w > 0 && last_byte != b'\n' {
                pending_space = true;
            }
            continue;
        }

        // Newline: keep after preprocessor directives; otherwise collapse into
        // token-separating whitespace so non-directive lines pack together.
        if b == b'\n' {
            if active {
                if in_directive {
                    let continued = last_byte == b'\\';
                    emit_byte(&mut out, &mut w, b'\n');
                    last_byte = b'\n';
                    in_directive = continued;
                    pending_space = false;
                } else if w > 0 && last_byte != b'\n' {
                    pending_space = true;
                }
            } else {
                in_directive = false;
            }
            at_line_start = true;
            i += 1;
            continue;
        }

        // Horizontal whitespace: trim at line start/end, collapse inside lines.
        if is_horiz_space(b) {
            if active {
                if in_directive {
                    if !at_line_start {
                        pending_space = true;
                    }
                } else if w > 0 && last_byte != b'\n' {
                    pending_space = true;
                }
            }
            i += 1;
            continue;
        }

        // Preprocessor directive line.
        if at_line_start && b == b'#' {
            let (code_end, line_end) = directive_code_end(src, i + 1);
            let next_i = if line_end < len { line_end + 1 } else { len };

            if mode.is_glsl_es() {
                if let Some((neg, id_s, id_e)) = parse_simple_if(src, i + 1, code_end) {
                    if bytes_eq(src, id_s, id_e, b"MLN_GL") {
                        assert!(depth < frame_kind.len(), "shader #if nesting too deep");
                        frame_kind[depth] = if neg { FRAME_MLN_FALSE } else { FRAME_MLN_TRUE };
                        frame_parent_active[depth] = active;
                        depth += 1;
                        active = active && !neg;
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                    assert!(depth < frame_kind.len(), "shader #if nesting too deep");
                    frame_kind[depth] = FRAME_PASS;
                    frame_parent_active[depth] = active;
                    depth += 1;
                    if !active {
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                    if w > 0 && last_byte != b'\n' {
                        emit_byte(&mut out, &mut w, b'\n');
                    }
                    emit_slice(&mut out, &mut w, if neg { b"#ifndef " } else { b"#ifdef " });
                    emit_range(&mut out, &mut w, src, id_s, id_e);
                    emit_byte(&mut out, &mut w, b'\n');
                    last_byte = b'\n';
                    pending_space = false;
                    at_line_start = true;
                    i = next_i;
                    continue;
                }
                if directive_is(src, i + 1, code_end, b"if") {
                    assert!(depth < frame_kind.len(), "shader #if nesting too deep");
                    frame_kind[depth] = FRAME_PASS;
                    frame_parent_active[depth] = active;
                    depth += 1;
                    if !active {
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                } else if directive_is(src, i + 1, code_end, b"else") && depth > 0 {
                    let k = frame_kind[depth - 1];
                    if k != FRAME_PASS {
                        active = frame_parent_active[depth - 1] && (k == FRAME_MLN_FALSE);
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                    if !active {
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                } else if directive_is(src, i + 1, code_end, b"endif") && depth > 0 {
                    depth -= 1;
                    let k = frame_kind[depth];
                    let was_active = active;
                    active = frame_parent_active[depth];
                    if k != FRAME_PASS || !was_active {
                        i = next_i;
                        at_line_start = true;
                        continue;
                    }
                } else if !active {
                    i = next_i;
                    at_line_start = true;
                    continue;
                }
            } else if let Some((neg, id_s, id_e)) = parse_simple_if(src, i + 1, code_end) {
                if w > 0 && last_byte != b'\n' {
                    emit_byte(&mut out, &mut w, b'\n');
                }
                emit_slice(&mut out, &mut w, if neg { b"#ifndef " } else { b"#ifdef " });
                emit_range(&mut out, &mut w, src, id_s, id_e);
                emit_byte(&mut out, &mut w, b'\n');
                last_byte = b'\n';
                pending_space = false;
                at_line_start = true;
                i = next_i;
                continue;
            }

            if w > 0 && last_byte != b'\n' {
                emit_byte(&mut out, &mut w, b'\n');
            }
            in_directive = true;
            at_line_start = false;
            pending_space = false;
            emit_byte(&mut out, &mut w, b);
            last_byte = b;
            i += 1;
            continue;
        }

        if !active {
            at_line_start = false;
            i += 1;
            continue;
        }

        // Language-specific token compactions.
        if !matches!(mode, MinifyMode::Generic) {
            let at_ident_start = (i == 0 || !is_ident_char(src[i - 1])) && is_ident_start_char(b);
            if at_ident_start && mode.is_glsl_es() {
                if !in_directive && starts_with(src, i, b"MLN_LOC(") {
                    let mut p = i + 8;
                    while p < len && src[p] != b')' {
                        p += 1;
                    }
                    if p < len {
                        at_line_start = false;
                        i = p + 1;
                        continue;
                    }
                } else if starts_with(src, i, b"MLN_ELEM(") && !(in_directive && is_after_define(src, i)) {
                    let mut p = i + 9;
                    while p < len && is_horiz_space(src[p]) {
                        p += 1;
                    }
                    let id_s = p;
                    while p < len && is_ident_char(src[p]) {
                        p += 1;
                    }
                    let id_e = p;
                    while p < len && is_horiz_space(src[p]) {
                        p += 1;
                    }
                    if id_e > id_s && p < len && src[p] == b')' {
                        at_line_start = false;
                        if pending_space {
                            let omit = !in_directive && can_omit_space(last_byte, src[id_s]);
                            if !omit && w > 0 && last_byte != b'\n' {
                                emit_byte(&mut out, &mut w, b' ');
                            }
                            pending_space = false;
                        }
                        emit_range(&mut out, &mut w, src, id_s, id_e);
                        last_byte = src[id_e - 1];
                        i = p + 1;
                        continue;
                    }
                } else if !in_directive
                    && matches!(mode, MinifyMode::GlslEsVertex)
                    && let Some(next_i) = is_redundant_vertex_highp(src, i)
                {
                    at_line_start = false;
                    i = next_i;
                    continue;
                }
            } else if !in_directive
                && at_ident_start
                && matches!(mode, MinifyMode::Wgsl)
                && let Some((matched, rep)) = match_wgsl_alias(src, i)
            {
                at_line_start = false;
                if pending_space {
                    let omit = can_omit_space(last_byte, rep[0]);
                    if !omit && w > 0 && last_byte != b'\n' {
                        emit_byte(&mut out, &mut w, b' ');
                    }
                    pending_space = false;
                }
                emit_slice(&mut out, &mut w, rep);
                last_byte = rep[rep.len() - 1];
                i += matched;
                continue;
            }

            // Internal prelude / stage identifier compaction (not preceded by `.`).
            if at_ident_start && (i == 0 || src[i - 1] != b'.') {
                let mut id_end = i + 1;
                while id_end < len && is_ident_char(src[id_end]) {
                    id_end += 1;
                }
                if let Some(rep) = match_internal_ident(src, i, id_end, mode) {
                    at_line_start = false;
                    if pending_space {
                        let omit = !in_directive && can_omit_space(last_byte, rep[0]);
                        if !omit && w > 0 && last_byte != b'\n' {
                            emit_byte(&mut out, &mut w, b' ');
                        }
                        pending_space = false;
                    }
                    emit_slice(&mut out, &mut w, rep);
                    last_byte = rep[rep.len() - 1];
                    i = id_end;
                    continue;
                }
            }

            // Float literal shortening outside directives (`1.0` -> `1.`, `0.5` -> `.5`).
        }
        if !in_directive
            && b.is_ascii_digit()
            && let Some((emit_s, emit_e, next_i)) = shorten_float_literal(src, i)
        {
            at_line_start = false;
            if pending_space {
                let omit = can_omit_space(last_byte, src[emit_s]);
                if !omit && w > 0 && last_byte != b'\n' {
                    emit_byte(&mut out, &mut w, b' ');
                }
                pending_space = false;
            }
            emit_range(&mut out, &mut w, src, emit_s, emit_e);
            last_byte = src[emit_e - 1];
            i = next_i;
            continue;
        }

        // Normal non-whitespace token byte.
        at_line_start = false;
        if pending_space {
            let omit = !in_directive && can_omit_space(last_byte, b);
            if !omit && w > 0 && last_byte != b'\n' {
                emit_byte(&mut out, &mut w, b' ');
            }
            pending_space = false;
        }

        emit_byte(&mut out, &mut w, b);
        last_byte = b;
        i += 1;
    }

    // Ensure a trailing newline when non-empty so concatenated chunks stay on
    // separate lines (important for preprocessor directives).
    if w > 0 && last_byte != b'\n' {
        emit_byte(&mut out, &mut w, b'\n');
    }

    w
}

/// Exact byte length of `minify_with(src, mode)`.
#[must_use]
pub const fn minified_len_with(src: &str, mode: MinifyMode) -> usize {
    minify_pass(src.as_bytes(), None, mode)
}

/// Minifies `src` with `mode` into a fixed-size byte buffer of length
/// `N = minified_len_with(src, mode)`.
#[must_use]
pub const fn minify_with<const N: usize>(src: &str, mode: MinifyMode) -> [u8; N] {
    let mut buf = [0u8; N];
    let written = minify_pass(src.as_bytes(), Some(&mut buf), mode);
    assert!(written == N, "minified shader length mismatch");
    buf
}

/// Exact byte length of `minify(src)`.
#[must_use]
pub const fn minified_len(src: &str) -> usize {
    minified_len_with(src, MinifyMode::Generic)
}

/// Minifies `src` into a fixed-size byte buffer of length `N = minified_len(src)`.
#[must_use]
pub const fn minify<const N: usize>(src: &str) -> [u8; N] {
    minify_with::<N>(src, MinifyMode::Generic)
}

#[doc(hidden)]
#[must_use]
pub const fn minified_opt_len_with(src: Option<&str>, mode: MinifyMode) -> usize {
    match src {
        Some(s) => minified_len_with(s, mode),
        None => 0,
    }
}

#[doc(hidden)]
#[must_use]
pub const fn minify_opt_with<const N: usize>(src: Option<&str>, mode: MinifyMode) -> [u8; N] {
    match src {
        Some(s) => minify_with::<N>(s, mode),
        None => [0u8; N],
    }
}

#[doc(hidden)]
#[must_use]
pub const fn minified_opt_len(src: Option<&str>) -> usize {
    minified_opt_len_with(src, MinifyMode::Generic)
}

#[doc(hidden)]
#[must_use]
pub const fn minify_opt<const N: usize>(src: Option<&str>) -> [u8; N] {
    minify_opt_with::<N>(src, MinifyMode::Generic)
}

/// Minifies one or more concatenated shader string literals at compile time.
///
/// The raw text is evaluated during const-eval and omitted from the final
/// binary's data segment; only the minified `&'static str` is embedded.
#[macro_export]
macro_rules! shader {
    ($s:expr $(,)?) => {{
        const __RAW: &str = $s;
        const __LEN: usize = $crate::shaders::minify::minified_len(__RAW);
        const __BUF: [u8; __LEN] = $crate::shaders::minify::minify::<__LEN>(__RAW);
        const __STR: &str = match ::core::str::from_utf8(&__BUF) {
            ::core::result::Result::Ok(s) => s,
            ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
        };
        __STR
    }};
    ($($part:expr),+ $(,)?) => {
        $crate::shader!(::core::concat!($($part),+))
    };
}

/// Minifies one or more concatenated GLSL ES shader string literals at compile
/// time, additionally stripping `MLN_LOC(...)`, unwrapping `MLN_ELEM(...)`,
/// and evaluating `MLN_GL` branches.
#[macro_export]
macro_rules! shader_es {
    ($s:expr $(,)?) => {{
        const __RAW: &str = $s;
        const __LEN: usize =
            $crate::shaders::minify::minified_len_with(__RAW, $crate::shaders::minify::MinifyMode::GlslEs);
        const __BUF: [u8; __LEN] =
            $crate::shaders::minify::minify_with::<__LEN>(__RAW, $crate::shaders::minify::MinifyMode::GlslEs);
        const __STR: &str = match ::core::str::from_utf8(&__BUF) {
            ::core::result::Result::Ok(s) => s,
            ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
        };
        __STR
    }};
    ($($part:expr),+ $(,)?) => {
        $crate::shader_es!(::core::concat!($($part),+))
    };
}

/// Minifies one or more concatenated GLSL ES vertex shader string literals at
/// compile time, additionally stripping redundant `highp` qualifiers on float,
/// vector, and matrix types.
#[macro_export]
macro_rules! shader_es_vertex {
    ($s:expr $(,)?) => {{
        const __RAW: &str = $s;
        const __LEN: usize =
            $crate::shaders::minify::minified_len_with(__RAW, $crate::shaders::minify::MinifyMode::GlslEsVertex);
        const __BUF: [u8; __LEN] =
            $crate::shaders::minify::minify_with::<__LEN>(__RAW, $crate::shaders::minify::MinifyMode::GlslEsVertex);
        const __STR: &str = match ::core::str::from_utf8(&__BUF) {
            ::core::result::Result::Ok(s) => s,
            ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
        };
        __STR
    }};
    ($($part:expr),+ $(,)?) => {
        $crate::shader_es_vertex!(::core::concat!($($part),+))
    };
}

/// Minifies one or more concatenated WGSL shader string literals at compile
/// time, replacing verbose vector/matrix types with WGSL 1.0 aliases.
#[macro_export]
macro_rules! shader_wgsl {
    ($s:expr $(,)?) => {{
        const __RAW: &str = $s;
        const __LEN: usize =
            $crate::shaders::minify::minified_len_with(__RAW, $crate::shaders::minify::MinifyMode::Wgsl);
        const __BUF: [u8; __LEN] =
            $crate::shaders::minify::minify_with::<__LEN>(__RAW, $crate::shaders::minify::MinifyMode::Wgsl);
        const __STR: &str = match ::core::str::from_utf8(&__BUF) {
            ::core::result::Result::Ok(s) => s,
            ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
        };
        __STR
    }};
    ($($part:expr),+ $(,)?) => {
        $crate::shader_wgsl!(::core::concat!($($part),+))
    };
}

/// Minifies an `Option<&'static str>` shader source at compile time.
#[macro_export]
macro_rules! shader_opt {
    ($s:expr $(,)?) => {{
        const __RAW: ::core::option::Option<&str> = $s;
        const __LEN: usize = $crate::shaders::minify::minified_opt_len(__RAW);
        const __BUF: [u8; __LEN] = $crate::shaders::minify::minify_opt::<__LEN>(__RAW);
        const __STR: ::core::option::Option<&str> = match __RAW {
            ::core::option::Option::Some(_) => match ::core::str::from_utf8(&__BUF) {
                ::core::result::Result::Ok(s) => ::core::option::Option::Some(s),
                ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
            },
            ::core::option::Option::None => ::core::option::Option::None,
        };
        __STR
    }};
}

/// Minifies an `Option<&'static str>` WGSL shader source at compile time.
#[macro_export]
macro_rules! shader_wgsl_opt {
    ($s:expr $(,)?) => {{
        const __RAW: ::core::option::Option<&str> = $s;
        const __LEN: usize =
            $crate::shaders::minify::minified_opt_len_with(__RAW, $crate::shaders::minify::MinifyMode::Wgsl);
        const __BUF: [u8; __LEN] =
            $crate::shaders::minify::minify_opt_with::<__LEN>(__RAW, $crate::shaders::minify::MinifyMode::Wgsl);
        const __STR: ::core::option::Option<&str> = match __RAW {
            ::core::option::Option::Some(_) => match ::core::str::from_utf8(&__BUF) {
                ::core::result::Result::Ok(s) => ::core::option::Option::Some(s),
                ::core::result::Result::Err(_) => ::core::panic!("minified shader is not valid UTF-8"),
            },
            ::core::option::Option::None => ::core::option::Option::None,
        };
        __STR
    }};
}

/// Constructs a [`GlslSource`](crate::shaders::source::GlslSource) with
/// compile-time minified stage sources.
#[macro_export]
macro_rules! glsl_source {
    (vertex: $v:expr, fragment: $f:expr $(,)?) => {
        $crate::shaders::source::GlslSource { vertex: $crate::shader!($v), fragment: $crate::shader!($f) }
    };
}

/// Defines a `GlslSource` and `GlslEsSource` pair from shared shader bodies.
///
/// `GlslSource` (for Vulkan/D3D12) prepends the requested helper snippets so
/// each stage is self-contained for `mln_glsl`. `GlslEsSource` (for
/// OpenGL/WebGL2) omits those snippets because `mln_gl`'s prelude already
/// defines them, and applies GLSL ES minification (`shader_es!`).
#[macro_export]
macro_rules! glsl_es_pair {
    (
        $name:ident, $es_name:ident,
        vertex: $v:expr,
        fragment: $f:expr,
        declarations: $d:expr $(,)?
    ) => {
        pub(crate) const $name: $crate::shaders::source::GlslSource =
            $crate::shaders::source::GlslSource { vertex: $crate::shader!($v), fragment: $crate::shader!($f) };
        pub(crate) const $es_name: $crate::shaders::source::GlslEsSource = $crate::shaders::source::GlslEsSource {
            vertex: $crate::shader_es_vertex!($v),
            fragment: $crate::shader_es!($f),
            declarations: $d,
        };
    };
    (
        $name:ident, $es_name:ident,
        vertex_helpers: $vh:expr,
        vertex: $v:expr,
        fragment_helpers: $fh:expr,
        fragment: $f:expr,
        declarations: $d:expr $(,)?
    ) => {
        pub(crate) const $name: $crate::shaders::source::GlslSource = $crate::shaders::source::GlslSource {
            vertex: $crate::shader!(::core::concat!($vh, $v)),
            fragment: $crate::shader!(::core::concat!($fh, $f)),
        };
        pub(crate) const $es_name: $crate::shaders::source::GlslEsSource = $crate::shaders::source::GlslEsSource {
            vertex: $crate::shader_es_vertex!($v),
            fragment: $crate::shader_es!($f),
            declarations: $d,
        };
    };
    (
        $name:ident, $es_name:ident,
        vertex_helpers: $vh:expr,
        vertex: $v:expr,
        fragment_const: $f:expr,
        fragment_es_const: $fes:expr,
        declarations: $d:expr $(,)?
    ) => {
        pub(crate) const $name: $crate::shaders::source::GlslSource =
            $crate::shaders::source::GlslSource { vertex: $crate::shader!(::core::concat!($vh, $v)), fragment: $f };
        pub(crate) const $es_name: $crate::shaders::source::GlslEsSource = $crate::shaders::source::GlslEsSource {
            vertex: $crate::shader_es_vertex!($v),
            fragment: $fes,
            declarations: $d,
        };
    };
}

/// Constructs a [`WgslSource`](crate::shaders::source::WgslSource) with
/// compile-time minified stage sources.
#[macro_export]
macro_rules! wgsl_source {
    (vertex: $v:expr, fragment: $f:expr, prelude: $p:expr $(,)?) => {
        $crate::shaders::source::WgslSource {
            vertex: $crate::shader_wgsl_opt!($v),
            fragment: $crate::shader_wgsl_opt!($f),
            prelude: $crate::shader_wgsl_opt!($p),
        }
    };
    (prelude: $p:expr, vertex: $v:expr, fragment: $f:expr $(,)?) => {
        $crate::shaders::source::WgslSource {
            vertex: $crate::shader_wgsl_opt!($v),
            fragment: $crate::shader_wgsl_opt!($f),
            prelude: $crate::shader_wgsl_opt!($p),
        }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_comments_and_whitespace_but_preserves_directives() {
        const OUT: &str = shader!(
            r"
            // Leading comment
            #if defined(PROJECTION_GLOBE) // inline comment
            #if !defined(HAS_UNIFORM_u_color)
            #define FOO (1 + 2)
            /* block
               comment */
            float lum(vec3 c) {
                return dot(c, vec3(0.3, 0.59, 0.11));
            }
            float sub(float a, float b) {
                return a - -b;
            }
            #endif
            #endif
            "
        );
        assert_eq!(
            OUT,
            "#ifdef PROJECTION_GLOBE\n#ifndef HAS_UNIFORM_u_color\n#define FOO (1 + 2)\nfloat lum(vec3 c){return dot(c,vec3(.3,.59,.11));}float sub(float a,float b){return a- -b;}\n#endif\n#endif\n"
        );
    }

    #[test]
    fn glsl_es_strips_locations_elems_and_vulkan_branches() {
        const OUT: &str = shader_es!(
            r"
            MLN_LOC(0) out vec2 v_pos;
            #if !defined(HAS_UNIFORM_u_color)
            MLN_LOC(1) out vec4 v_color;
            #endif
            void main() {
                float r = MLN_ELEM(drawableVector).ratio;
            #ifndef MLN_GL
                const Drawable d = MLN_ELEM(drawableVector);
                #ifdef EXTRA
                d.x;
                #endif
            #endif
            #ifdef MLN_GL
                v_pos = vec2(r);
            #else
                v_pos = vec2(-r);
            #endif
            }
            "
        );
        assert_eq!(
            OUT,
            "out vec2 v_pos;\n#ifndef HAS_UNIFORM_u_color\nout vec4 v_color;\n#endif\nvoid main(){float r=drawableVector.ratio;v_pos=vec2(r);}\n"
        );
    }

    #[test]
    fn wgsl_compacts_vector_and_matrix_type_aliases() {
        const OUT: &str = shader_wgsl!(
            r"
            @vertex
            fn vs_main(in: VertexInput) -> VertexOutput {
                var out: VertexOutput;
                let m: mat4x4<f32> = drawable.matrix;
                out.pos = vec4<f32>(vec2<f32>(in.a_pos), 0.0, 1.0);
                let i: vec2<i32> = vec2<i32>(1, 2);
                let u: vec4<u32> = vec4<u32>(0u);
                return out;
            }
            "
        );
        assert_eq!(
            OUT,
            "@vertex fn vs_main(in:VertexInput)->_V{var out:_V;let m:mat4x4f=drawable.matrix;out.pos=vec4f(vec2f(in.a_pos),0.,1.);let i:vec2i=vec2i(1,2);let u:vec4u=vec4u(0u);return out;}\n"
        );
    }

    #[test]
    fn glsl_es_vertex_strips_redundant_highp_and_compacts_internals() {
        const OUT: &str = shader_es_vertex!(
            r"
            precision highp float;
            highp vec2 round_corner(highp vec2 p, highp uint b) {
                return p + vec2(0.5, 1.0) * float(b) + 0.0;
            }
            "
        );
        assert_eq!(OUT, "precision highp float;vec2 _x(vec2 p,highp uint b){return p+vec2(.5,1.)*float(b)+0.;}\n");
    }
}
