// Slug winding and antialiasing adapted from Eric Lengyel's reference
// shader (Copyright 2017 Eric Lengyel, MIT, see LICENSE-MIT-Slug).
// Each little-endian word occupies one unfiltered RGBA8 texel.
fn pathWord(origin: vec2i, i: u32) -> u32 {
    let xy: vec2i = origin + vec2i(i32(i & 31u), i32(i >> 5u));
    // Reconstruct two little-endian halfwords in parallel. At 2^23
    // the spacing of f32 values is one, so adding it rounds each
    // normalized byte pair into the low 16 bits of the mantissa.
    let bytes = textureLoad(texture_icon, xy, 0);
    let halves = bitcast<vec2u>(bytes.xz * 255.0 + bytes.yw * 65280.0 + 8388608.0);
    return (halves.x & 65535u) | (halves.y << 16u);
}

// Each group has prefix and suffix masks for twelve bands on each
// axis followed by two masks of non-flat curves. A ray tests one
// band and a half-plane, a halo tests a box. Up to four curves are
// cheaper to visit directly, so those paths have no masks.
fn pathBand(x: f32) -> u32 {
    return u32(clamp(x, 0.0, 11.0));
}

fn ray(origin: vec2i, base: u32, count: u32, bands: vec2f, p: vec2f, scale: f32, vertical: bool) -> vec2f {
    var winding: f32 = 0.0;
    var weight: f32 = 0.0;
    var nearWinding: f32 = 0.0;
    var farWinding: f32 = 0.0;
    var band: u32 = 24u + pathBand(p.y * bands.y);
    var forward: u32 = 12u + pathBand((p.x - 0.5 / scale) * bands.x);
    var nonflat: u32 = 49u;
    if (vertical) {
        nonflat = 48u;
        band = pathBand(p.x * bands.x);
        forward = 36u + pathBand((p.y - 0.5 / scale) * bands.y);
    }
    for (var group: u32 = 0u; group < count; group += 32u) {
        var mask: u32 = (1u << (count & 31u)) - 1u;
        if (count > 4u) {
            let words: u32 = base + 1u + 3u * count + (group >> 5u) * 50u;
            mask = pathWord(origin, words + band) & pathWord(origin, words + band + 12u) &
                   pathWord(origin, words + forward) & pathWord(origin, words + nonflat);
        }
        while (mask != 0u) {
            let first: u32 = base + 1u + 3u * (group + firstTrailingBit(mask));
            mask &= mask - 1u;
            var a: vec2f = unpack2x16float(pathWord(origin, first)) - p;
            var b: vec2f = unpack2x16float(pathWord(origin, first + 1u)) - p;
            var c: vec2f = unpack2x16float(pathWord(origin, first + 2u)) - p;
            if (vertical) { a = a.yx; b = b.yx; c = c.yx; }
            if (max(a.x, max(b.x, c.x)) * scale < -0.5) { continue; }

            // Determine eligibility from the signs before solving. Testing
            // rounded roots against [0,1] can lose crossings at shared ends.
            let signs: u32 = u32(a.y < 0.0) | (u32(b.y < 0.0) << 1u) | (u32(c.y < 0.0) << 2u);
            let code: u32 = (0x2e74u >> signs) & 257u;
            if (code == 0u) { continue; }
            let q: vec2f = (a - b) + (c - b);
            let r: vec2f = a - b;
            var t: vec2f = vec2f(0.0);
            if (abs(q.y) < 0.00001) {
                t = vec2f(0.5 * a.y / r.y);
            } else {
                let d: f32 = sqrt(max(0.0, r.y * r.y - q.y * a.y));
                t = (vec2f(r.y) + vec2f(-d, d)) / q.y;
            }
            let x: vec2f = ((q.x * t - vec2f(2.0 * r.x)) * t + vec2f(a.x)) * scale;
            if ((code & 1u) != 0u) {
                if (x.x > -0.5) { nearWinding += 1.0; }
                if (x.x > 0.5) { farWinding += 1.0; }
                winding += clamp(x.x + 0.5, 0.0, 1.0);
                weight = max(weight, 1.0 - 2.0 * abs(x.x));
            }
            if (code > 1u) {
                if (x.y > -0.5) { nearWinding -= 1.0; }
                if (x.y > 0.5) { farWinding -= 1.0; }
                winding -= clamp(x.y + 0.5, 0.0, 1.0);
                weight = max(weight, 1.0 - 2.0 * abs(x.y));
            }
        }
    }
    // Oppositely wound contours can share an edge. If both sides
    // are filled, their signed coverages must not cancel at the join.
    if (nearWinding * farWinding < 0.0) { return vec2f(nearWinding, 0.0); }
    return vec2f(winding, weight);
}

fn pathCoverage(origin: vec2i, base: u32, p: vec2f, scale: vec2f) -> f32 {
    let header: u32 = pathWord(origin, base);
    let count: u32 = header & 65535u;
    let bands: vec2f = vec2f(f32((header >> 16u) & 255u), f32(header >> 24u)) / 32.0;
    // Only the standalone outline starts at zero and fits inside
    // the twelve bands. COLR clips can extend beyond either edge.
    let edge = vec2f(0.5) / scale;
    if (base == 0u && (any(p < -edge) || any((p - edge) * bands > vec2f(12.0)))) { return 0.0; }
    let h: vec2f = ray(origin, base, count, bands, p, scale.x, false);
    let v: vec2f = ray(origin, base, count, bands, p, scale.y, true);
    let combined: f32 = abs(h.x * h.y - v.x * v.y) / max(h.y + v.y, 0.00001526);
    return min(1.0, max(combined, min(abs(h.x), abs(v.x))));
}

// Distance is needed only in the halo pass. Reject whole control boxes
// before approximating their curves by short chords.
fn pathHalo(origin: vec2i, p: vec2f, radius: f32, feather: f32, coverage: f32) -> f32 {
    if (coverage >= 1.0) { return 0.0; }
    let header: u32 = pathWord(origin, 0u);
    let count: u32 = header & 65535u;
    let bands: vec2f = vec2f(f32((header >> 16u) & 255u), f32(header >> 24u)) / 32.0;
    let reach: f32 = radius + feather;
    var best: f32 = reach * reach;
    for (var group: u32 = 0u; group < count; group += 32u) {
        var mask: u32 = (1u << (count & 31u)) - 1u;
        if (count > 4u) {
            let words: u32 = 1u + 3u * count + (group >> 5u) * 50u;
            mask = pathWord(origin, words + pathBand((p.x + reach) * bands.x)) &
                   pathWord(origin, words + 12u + pathBand((p.x - reach) * bands.x)) &
                   pathWord(origin, words + 24u + pathBand((p.y + reach) * bands.y)) &
                   pathWord(origin, words + 36u + pathBand((p.y - reach) * bands.y));
        }
        while (mask != 0u) {
            let k: u32 = 1u + 3u * (group + firstTrailingBit(mask));
            mask &= mask - 1u;
            let a: vec2f = unpack2x16float(pathWord(origin, k)) - p;
            let b: vec2f = unpack2x16float(pathWord(origin, k + 1u)) - p;
            let c: vec2f = unpack2x16float(pathWord(origin, k + 2u)) - p;
            let boxDist: vec2f = max(vec2f(0.0), max(min(a, min(b,c)), -max(a, max(b,c))));
            if (dot(boxDist, boxDist) >= best) { continue; }
            // A quadratic's consecutive chords differ by a constant vector.
            // Compute it once, then advance along the same subdivision by addition.
            let bend = a - 2.0*b + c;
            var steps: u32 = 1u;
            if (dot(c-b,c-b) > 0.0) {
                steps = u32(clamp(ceil(sqrt(8.0 * length(bend))), 1.0, 16.0));
            }
            let dt = 1.0 / f32(steps);
            let acceleration = 2.0 * bend * (dt * dt);
            var delta = 2.0 * (b - a) * dt + 0.5 * acceleration;
            var prev = a;
            for (var j: u32 = 0u; j < steps; j++) {
                let nearPt: vec2f = prev + delta * clamp(-dot(prev,delta) / max(dot(delta,delta), 1e-12), 0.0, 1.0);
                best = min(best, dot(nearPt,nearPt));
                prev += delta;
                delta += acceleration;
            }
            // Closer curves can only increase halo opacity, capped by the unfilled fraction.
            if (smoothstep(radius - feather, radius + feather, sqrt(best)) <= coverage) { return 1.0 - coverage; }
        }
    }
    return min(1.0 - coverage, 1.0 - smoothstep(radius - feather, radius + feather, sqrt(best)));
}

#ifdef COLOR_PAINT
fn linearChannel(c: f32) -> f32 {
    if (c <= 0.04045) { return c / 12.92; }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn encodeChannel(c: f32) -> f32 {
    if (c <= 0.0031308) { return 12.92 * c; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn paintColor(origin: vec2i, k: u32, tint: vec4f) -> vec4f {
    let param: u32 = pathWord(origin, k+1u);
    let alpha: f32 = abs(unpack2x16float(param).x);
    if ((param & 32768u) != 0u) { return tint * alpha; }
    let c: vec4f = unpack4x8unorm(pathWord(origin,k));
    return vec4f(linearChannel(c.r), linearChannel(c.g), linearChannel(c.b), 1.0) * (alpha * c.a);
}

fn numberAt(origin: vec2i, k: u32) -> f32 {
    return bitcast<f32>(pathWord(origin,k));
}

fn pathGradient(origin: vec2i, k: u32, end: u32, op: u32, extend: u32, p: vec2f, tint: vec4f) -> vec4f {
    let x: f32 = dot(p,vec2f(numberAt(origin,k), numberAt(origin,k+1u))) + numberAt(origin,k+2u);
    let y: f32 = dot(p,vec2f(numberAt(origin,k+3u), numberAt(origin,k+4u))) + numberAt(origin,k+5u);
    let q: vec2f = vec2f(x,y) - vec2f(numberAt(origin,k+6u), numberAt(origin,k+7u));
    let d: vec2f = vec2f(numberAt(origin,k+8u), numberAt(origin,k+9u));
    var t: f32 = 0.0;
    if (op == 6u) {
        if (dot(d,d) == 0.0 && end > k + 14u) { return vec4f(0.0); }
        t = dot(q,d) / max(dot(d,d),1e-12);
    } else if (op == 7u) {
        let r: f32 = numberAt(origin,k+10u);
        let dr: f32 = numberAt(origin,k+11u);
        let a: f32 = dot(d,d) - dr*dr;
        let b: f32 = dot(q,d) + r*dr;
        let c: f32 = dot(q,q) - r*r;
        if (abs(a) < 1e-6) {
            if (abs(b) < 1e-6) { return vec4f(0.0); }
            t = c / (2.0*b);
        } else {
            let disc: f32 = b*b - a*c;
            if (disc < 0.0) { return vec4f(0.0); }
            let u: f32 = (b + sqrt(disc)) / a;
            let v: f32 = (b - sqrt(disc)) / a;
            t = max(u,v);
            if (r + t*dr < 0.0) { t = min(u,v); }
        }
        if (r + t*dr < 0.0) { return vec4f(0.0); }
    } else {
        var angle: f32 = atan2(-q.y,q.x) * 57.29577951;
        if (angle < 0.0) { angle += 360.0; }
        if (abs(d.y) < 1e-6) {
            if (extend != 0u) { return vec4f(0.0); }
            if (angle >= d.x) { t = 1.0; }
        } else { t = (angle - d.x) / d.y; }
    }
    if (extend == 1u) { t = fract(t); }
    if (extend == 2u) { t = 1.0 - abs(2.0 * fract(t*0.5) - 1.0); }
    t = clamp(t,0.0,1.0);
    var prev: vec4f = paintColor(origin,k+12u,tint);
    var low: f32 = unpack2x16float(pathWord(origin,k+13u)).y;
    for (var i: u32 = k+14u; i < end; i+=2u) {
        let high: f32 = unpack2x16float(pathWord(origin,i+1u)).y;
        let next: vec4f = paintColor(origin,i,tint);
        if (t <= high) { return mix(prev,next,clamp((t-low)/max(high-low,1e-6),0.0,1.0)); }
        prev = next;
        low = high;
    }
    return prev;
}

fn pathLum(c: vec3f) -> f32 { return dot(c,vec3f(0.3,0.59,0.11)); }
fn pathMin(c: vec3f) -> f32 { return min(c.x,min(c.y,c.z)); }
fn pathSat(c: vec3f) -> f32 { return -pathMin(-c) - pathMin(c); }

fn pathBlend(mode: u32, b: f32, s: f32) -> f32 {
    if (mode == 13u) { return b+s-b*s; }
    if (mode == 14u || mode == 19u) {
        var v: f32 = b;
        if (mode == 19u) { v = s; }
        if (v <= 0.5) { return 2.0*b*s; }
        return 1.0 - 2.0*(1.0-b)*(1.0-s);
    }
    if (mode == 15u) { return min(b,s); }
    if (mode == 16u) { return max(b,s); }
    if (mode == 17u) { return min(1.0,b/max(1.0-s,1e-7)); }
    if (mode == 18u) { return 1.0-min(1.0,(1.0-b)/max(s,1e-7)); }
    if (mode == 20u) {
        if (s <= 0.5) { return b-(1.0-2.0*s)*b*(1.0-b); }
        var d: f32 = sqrt(b);
        if (b <= 0.25) { d = ((16.0*b-12.0)*b+4.0)*b; }
        return b+(2.0*s-1.0)*(d-b);
    }
    if (mode == 21u) { return abs(b-s); }
    if (mode == 22u) { return b+s-2.0*b*s; }
    return b*s;
}

fn pathComposite(mode: u32, s: vec4f, b: vec4f) -> vec4f {
    if (mode == 0u) { return vec4f(0.0); }
    if (mode == 1u) { return s; }
    if (mode == 2u) { return b; }
    if (mode == 3u || mode > 27u) { return s + b*(1.0-s.a); }
    if (mode == 4u) { return b + s*(1.0-b.a); }
    if (mode == 5u) { return s*b.a; }
    if (mode == 6u) { return b*s.a; }
    if (mode == 7u) { return s*(1.0-b.a); }
    if (mode == 8u) { return b*(1.0-s.a); }
    if (mode == 9u) { return s*b.a + b*(1.0-s.a); }
    if (mode == 10u) { return b*s.a + s*(1.0-b.a); }
    if (mode == 11u) { return s*(1.0-b.a) + b*(1.0-s.a); }
    if (mode == 12u) { return min(s+b,vec4f(1.0)); }
    let x: vec3f = b.rgb / max(b.a,1e-7);
    let y: vec3f = s.rgb / max(s.a,1e-7);
    var c: vec3f = y;
    if (mode < 24u) {
        c = vec3f(pathBlend(mode,x.r,y.r),pathBlend(mode,x.g,y.g),pathBlend(mode,x.b,y.b));
    } else {
        var l: f32 = pathLum(x);
        if (mode == 25u || mode == 27u) { c = x; }
        if (mode == 27u) { l = pathLum(y); }
        if (mode <= 25u) {
            var sat: f32 = pathSat(x);
            if (mode == 25u) { sat = pathSat(y); }
            c = (c-vec3f(pathMin(c))) * (sat/max(pathSat(c),1e-7));
        }
        c += vec3f(l-pathLum(c));
        let lo: f32 = pathMin(c);
        let hi: f32 = -pathMin(-c);
        if (lo < 0.0) { c = vec3f(l)+(c-vec3f(l))*(l/(l-lo)); }
        if (hi > 1.0) { c = vec3f(l)+(c-vec3f(l))*((1.0-l)/(hi-l)); }
    }
    return s*(1.0-b.a) + b*(1.0-s.a) + vec4f(c,1.0)*(s.a*b.a);
}

// Clips outside a group apply once, when compositing the isolated layer.
fn pathPaint(origin: vec2i, p: vec2f, scale: vec2f, color: vec4f) -> vec4f {
    let rgb: vec3f = color.rgb / max(color.a,1e-7);
    let tint: vec4f = vec4f(linearChannel(rgb.r),linearChannel(rgb.g),linearChannel(rgb.b),1.0)*color.a;
    var masks: array<f32,16>;
    var layers: array<vec4f,16>;
    var depth: u32 = 0u;
    var mask: f32 = 1.0;
    var dst: vec4f = vec4f(0.0);
    var pc: u32 = 0u;
    while (pc < 65408u) {
        let inst: u32 = pathWord(origin,pc);
        let op: u32 = inst & 255u;
        let arg: u32 = (inst >> 8u) & 255u;
        let end: u32 = inst >> 16u;
        if (op == 0u || end <= pc) { break; }
        if (op == 9u) {
            let coverage = pathCoverage(origin, pc + 3u, p, scale);
            let src = paintColor(origin, pc + 1u, tint) * (mask * coverage);
            dst = src + dst * (1.0 - src.a);
        } else if (op == 1u || op == 3u) {
            masks[depth] = mask;
            if (op == 1u) {
                mask *= pathCoverage(origin,pc+1u,p,scale);
            } else {
                layers[depth] = dst;
                dst = vec4f(0.0);
                mask = 1.0;
            }
            depth++;
        } else if (op == 2u || op == 4u) {
            depth--;
            mask = masks[depth];
            if (op == 4u) {
                let back: vec4f = layers[depth];
                dst = mix(back,pathComposite(arg,dst,back),mask);
            }
        } else if (mask > 0.0) {
            var src: vec4f = vec4f(0.0);
            if (op == 5u) { src = paintColor(origin,pc+1u,tint); }
            else { src = pathGradient(origin,pc+1u,end,op,arg,p,tint); }
            src *= mask;
            dst = src + dst*(1.0-src.a);
        }
        pc = end;
    }
    let c: vec3f = dst.rgb / max(dst.a,1e-7);
    return vec4f(encodeChannel(c.r),encodeChannel(c.g),encodeChannel(c.b),1.0)*dst.a;
}
#endif
