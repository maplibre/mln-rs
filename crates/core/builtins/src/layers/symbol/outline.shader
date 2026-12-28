// Slug winding and antialiasing adapted from Eric Lengyel's reference
// shader (Copyright 2017 Eric Lengyel, MIT, see LICENSE-MIT-Slug).
// Each little-endian word occupies one unfiltered RGBA8 texel.
uint pathWord(PATH_PARAMS int2 origin, uint i) {
    int2 xy = origin + int2(int(i & 31u), int(i >> 5u));
    // Reconstruct two little-endian halfwords in parallel. At 2^23
    // the spacing of f32 values is one, so adding it rounds each
    // normalized byte pair into the low 16 bits of the mantissa.
    float4 bytes = PATH_LOAD(xy);
    uint2 halves = PATH_UINT2(bytes.xz * 255.0 + bytes.yw * 65280.0 + 8388608.0);
    return (halves.x & 65535u) | (halves.y << 16u);
}

// Each group has prefix and suffix masks for twelve bands on each
// axis followed by two masks of non-flat curves. A ray tests one
// band and a half-plane, a halo tests a box. Up to four curves are
// cheaper to visit directly, so those paths have no masks.
uint pathBand(float x) {
    return uint(clamp(x, 0.0, 11.0));
}

float2 ray(PATH_PARAMS int2 origin, uint base, uint count, float2 bands, float2 p, float scale, bool vertical) {
    float winding = 0.0;
    float weight = 0.0;
    float nearWinding = 0.0;
    float farWinding = 0.0;
    uint band = 24u + pathBand(p.y * bands.y);
    uint forward = 12u + pathBand((p.x - 0.5 / scale) * bands.x);
    uint nonflat = 49u;
    if (vertical) {
        nonflat = 48u;
        band = pathBand(p.x * bands.x);
        forward = 36u + pathBand((p.y - 0.5 / scale) * bands.y);
    }
    for (uint group = 0u; group < count; group += 32u) {
        uint mask = (1u << (count & 31u)) - 1u;
        if (count > 4u) {
            uint words = base + 1u + 3u * count + (group >> 5u) * 50u;
            mask = pathWord(PATH_ARGS origin, words + band) & pathWord(PATH_ARGS origin, words + band + 12u) &
                   pathWord(PATH_ARGS origin, words + forward) & pathWord(PATH_ARGS origin, words + nonflat);
        }
        while (mask != 0u) {
            uint first = base + 1u + 3u * (group + pathBit(mask));
            mask &= mask - 1u;
            float2 a = pathHalf(pathWord(PATH_ARGS origin, first)) - p;
            float2 b = pathHalf(pathWord(PATH_ARGS origin, first + 1u)) - p;
            float2 c = pathHalf(pathWord(PATH_ARGS origin, first + 2u)) - p;
            if (vertical) { a = a.yx; b = b.yx; c = c.yx; }
            if (max(a.x, max(b.x, c.x)) * scale < -0.5) { continue; }

            // Determine eligibility from the signs before solving. Testing
            // rounded roots against [0,1] can lose crossings at shared ends.
            uint signs = (a.y < 0.0 ? 1u : 0u) | ((b.y < 0.0 ? 1u : 0u) << 1u) | ((c.y < 0.0 ? 1u : 0u) << 2u);
            uint code = (0x2e74u >> signs) & 257u;
            if (code == 0u) { continue; }
            float2 q = (a - b) + (c - b);
            float2 r = a - b;
            float2 t = float2(0.0,0.0);
            if (abs(q.y) < 0.00001) {
                t = float2(0.5,0.5) * (a.y / r.y);
            } else {
                float d = sqrt(max(0.0, r.y * r.y - q.y * a.y));
                t = (r.yy + float2(-d, d)) / q.y;
            }
            float2 x = ((q.x * t - (2.0 * r.xx)) * t + a.xx) * scale;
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
    if (nearWinding * farWinding < 0.0) { return float2(nearWinding, 0.0); }
    return float2(winding, weight);
}

float pathCoverage(PATH_PARAMS int2 origin, uint base, float2 p, float2 scale) {
    uint header = pathWord(PATH_ARGS origin, base);
    uint count = header & 65535u;
    float2 bands = float2(float((header >> 16u) & 255u), float(header >> 24u)) / 32.0;
    // Only the standalone outline starts at zero and fits inside
    // the twelve bands. COLR clips can extend beyond either edge.
    float2 edge = float2(0.5, 0.5) / scale;
    if (base == 0u && (p.x < -edge.x || p.y < -edge.y ||
                       (p.x - edge.x) * bands.x > 12.0 || (p.y - edge.y) * bands.y > 12.0)) { return 0.0; }
    float2 h = ray(PATH_ARGS origin, base, count, bands, p, scale.x, false);
    float2 v = ray(PATH_ARGS origin, base, count, bands, p, scale.y, true);
    float combined = abs(h.x * h.y - v.x * v.y) / max(h.y + v.y, 0.00001526);
    return min(1.0, max(combined, min(abs(h.x), abs(v.x))));
}

// Distance is needed only in the halo pass. Reject whole control boxes
// before approximating their curves by short chords.
float pathHalo(PATH_PARAMS int2 origin, float2 p, float radius, float feather, float coverage) {
    if (coverage >= 1.0) { return 0.0; }
    uint header = pathWord(PATH_ARGS origin, 0u);
    uint count = header & 65535u;
    float2 bands = float2(float((header >> 16u) & 255u), float(header >> 24u)) / 32.0;
    float reach = radius + feather;
    float best = reach * reach;
    for (uint group = 0u; group < count; group += 32u) {
        uint mask = (1u << (count & 31u)) - 1u;
        if (count > 4u) {
            uint words = 1u + 3u * count + (group >> 5u) * 50u;
            mask = pathWord(PATH_ARGS origin, words + pathBand((p.x + reach) * bands.x)) &
                   pathWord(PATH_ARGS origin, words + 12u + pathBand((p.x - reach) * bands.x)) &
                   pathWord(PATH_ARGS origin, words + 24u + pathBand((p.y + reach) * bands.y)) &
                   pathWord(PATH_ARGS origin, words + 36u + pathBand((p.y - reach) * bands.y));
        }
        while (mask != 0u) {
            uint k = 1u + 3u * (group + pathBit(mask));
            mask &= mask - 1u;
            float2 a = pathHalf(pathWord(PATH_ARGS origin, k)) - p;
            float2 b = pathHalf(pathWord(PATH_ARGS origin, k + 1u)) - p;
            float2 c = pathHalf(pathWord(PATH_ARGS origin, k + 2u)) - p;
            float2 boxDist = max(float2(0.0,0.0), max(min(a, min(b,c)), -max(a, max(b,c))));
            if (dot(boxDist, boxDist) >= best) { continue; }
            // A quadratic's consecutive chords differ by a constant vector.
            // Compute it once, then advance along the same subdivision by addition.
            float2 bend = a - 2.0*b + c;
            uint steps = 1u;
            if (dot(c-b,c-b) > 0.0) {
                steps = uint(clamp(ceil(sqrt(8.0 * length(bend))), 1.0, 16.0));
            }
            float dt = 1.0 / float(steps);
            float2 acceleration = 2.0 * bend * (dt * dt);
            float2 delta = 2.0 * (b - a) * dt + 0.5 * acceleration;
            float2 prev = a;
            for (uint j = 0u; j < steps; j++) {
                float2 nearPt = prev + delta * clamp(-dot(prev,delta) / max(dot(delta,delta), 1e-12), 0.0, 1.0);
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
float linearChannel(float c) {
    if (c <= 0.04045) { return c / 12.92; }
    return pow((c + 0.055) / 1.055, 2.4);
}

float encodeChannel(float c) {
    if (c <= 0.0031308) { return 12.92 * c; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

float4 paintColor(PATH_PARAMS int2 origin, uint k, float4 tint) {
    uint param = pathWord(PATH_ARGS origin, k+1u);
    float alpha = abs(pathHalf(param).x);
    if ((param & 32768u) != 0u) { return tint * alpha; }
    float4 c = PATH_LOAD(origin + int2(int(k & 31u), int(k >> 5u)));
    return float4(linearChannel(c.r), linearChannel(c.g), linearChannel(c.b), 1.0) * (alpha * c.a);
}

float numberAt(PATH_PARAMS int2 origin, uint k) {
    return PATH_FLOAT(pathWord(PATH_ARGS origin,k));
}

float4 pathGradient(PATH_PARAMS int2 origin, uint k, uint end, uint op, uint extend, float2 p, float4 tint) {
    float x = dot(p,float2(numberAt(PATH_ARGS origin,k), numberAt(PATH_ARGS origin,k+1u))) + numberAt(PATH_ARGS origin,k+2u);
    float y = dot(p,float2(numberAt(PATH_ARGS origin,k+3u), numberAt(PATH_ARGS origin,k+4u))) + numberAt(PATH_ARGS origin,k+5u);
    float2 q = float2(x,y) - float2(numberAt(PATH_ARGS origin,k+6u), numberAt(PATH_ARGS origin,k+7u));
    float2 d = float2(numberAt(PATH_ARGS origin,k+8u), numberAt(PATH_ARGS origin,k+9u));
    float t = 0.0;
    if (op == 6u) {
        if (dot(d,d) == 0.0 && end > k + 14u) { return float4(0.0,0.0,0.0,0.0); }
        t = dot(q,d) / max(dot(d,d),1e-12);
    } else if (op == 7u) {
        float r = numberAt(PATH_ARGS origin,k+10u);
        float dr = numberAt(PATH_ARGS origin,k+11u);
        float a = dot(d,d) - dr*dr;
        float b = dot(q,d) + r*dr;
        float c = dot(q,q) - r*r;
        if (abs(a) < 1e-6) {
            if (abs(b) < 1e-6) { return float4(0.0,0.0,0.0,0.0); }
            t = c / (2.0*b);
        } else {
            float disc = b*b - a*c;
            if (disc < 0.0) { return float4(0.0,0.0,0.0,0.0); }
            float u = (b + sqrt(disc)) / a;
            float v = (b - sqrt(disc)) / a;
            t = max(u,v);
            if (r + t*dr < 0.0) { t = min(u,v); }
        }
        if (r + t*dr < 0.0) { return float4(0.0,0.0,0.0,0.0); }
    } else {
        float angle = atan2(-q.y,q.x) * 57.29577951;
        if (angle < 0.0) { angle += 360.0; }
        if (abs(d.y) < 1e-6) {
            if (extend != 0u) { return float4(0.0,0.0,0.0,0.0); }
            if (angle >= d.x) { t = 1.0; }
        } else { t = (angle - d.x) / d.y; }
    }
    if (extend == 1u) { t = fract(t); }
    if (extend == 2u) { t = 1.0 - abs(2.0 * fract(t*0.5) - 1.0); }
    t = clamp(t,0.0,1.0);
    float4 prev = paintColor(PATH_ARGS origin,k+12u,tint);
    float low = pathHalf(pathWord(PATH_ARGS origin,k+13u)).y;
    for (uint i = k+14u; i < end; i+=2u) {
        float high = pathHalf(pathWord(PATH_ARGS origin,i+1u)).y;
        float4 next = paintColor(PATH_ARGS origin,i,tint);
        if (t <= high) { return mix(prev,next,clamp((t-low)/max(high-low,1e-6),0.0,1.0)); }
        prev = next;
        low = high;
    }
    return prev;
}

float pathLum(float3 c) { return dot(c,float3(0.3,0.59,0.11)); }
float pathMin(float3 c) { return min(c.x,min(c.y,c.z)); }
float pathSat(float3 c) { return -pathMin(-c) - pathMin(c); }

float pathBlend(uint mode, float b, float s) {
    if (mode == 13u) { return b+s-b*s; }
    if (mode == 14u || mode == 19u) {
        float v = b;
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
        float d = sqrt(b);
        if (b <= 0.25) { d = ((16.0*b-12.0)*b+4.0)*b; }
        return b+(2.0*s-1.0)*(d-b);
    }
    if (mode == 21u) { return abs(b-s); }
    if (mode == 22u) { return b+s-2.0*b*s; }
    return b*s;
}

float4 pathComposite(uint mode, float4 s, float4 b) {
    if (mode == 0u) { return float4(0.0,0.0,0.0,0.0); }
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
    if (mode == 12u) { return min(s+b,float4(1.0,1.0,1.0,1.0)); }
    float3 x = b.rgb / max(b.a,1e-7);
    float3 y = s.rgb / max(s.a,1e-7);
    float3 c = y;
    if (mode < 24u) {
        c = float3(pathBlend(mode,x.r,y.r),pathBlend(mode,x.g,y.g),pathBlend(mode,x.b,y.b));
    } else {
        float l = pathLum(x);
        if (mode == 25u || mode == 27u) { c = x; }
        if (mode == 27u) { l = pathLum(y); }
        if (mode <= 25u) {
            float sat = pathSat(x);
            if (mode == 25u) { sat = pathSat(y); }
            c = (c-(float3(1.0,1.0,1.0) * (pathMin(c)))) * (sat/max(pathSat(c),1e-7));
        }
        c += (float3(1.0,1.0,1.0) * (l-pathLum(c)));
        float lo = pathMin(c);
        float hi = -pathMin(-c);
        if (lo < 0.0) { c = (float3(1.0,1.0,1.0) * (l))+(c-(float3(1.0,1.0,1.0) * (l)))*(l/(l-lo)); }
        if (hi > 1.0) { c = (float3(1.0,1.0,1.0) * (l))+(c-(float3(1.0,1.0,1.0) * (l)))*((1.0-l)/(hi-l)); }
    }
    return s*(1.0-b.a) + b*(1.0-s.a) + float4(c,1.0)*(s.a*b.a);
}

// Clips outside a group apply once, when compositing the isolated layer.
float4 pathPaint(PATH_PARAMS int2 origin, float2 p, float2 scale, float4 color) {
    float3 rgb = color.rgb / max(color.a,1e-7);
    float4 tint = float4(linearChannel(rgb.r),linearChannel(rgb.g),linearChannel(rgb.b),1.0)*color.a;
    float masks[16];
    float4 layers[16];
    uint depth = 0u;
    float mask = 1.0;
    float4 dst = float4(0.0,0.0,0.0,0.0);
    uint pc = 0u;
    while (pc < 65408u) {
        uint inst = pathWord(PATH_ARGS origin,pc);
        uint op = inst & 255u;
        uint arg = (inst >> 8u) & 255u;
        uint end = inst >> 16u;
        if (op == 0u || end <= pc) { break; }
        if (op == 9u) {
            float coverage = pathCoverage(PATH_ARGS origin, pc + 3u, p, scale);
            float4 src = paintColor(PATH_ARGS origin, pc + 1u, tint) * (mask * coverage);
            dst = src + dst * (1.0 - src.a);
        } else if (op == 1u || op == 3u) {
            masks[depth] = mask;
            if (op == 1u) {
                mask *= pathCoverage(PATH_ARGS origin,pc+1u,p,scale);
            } else {
                layers[depth] = dst;
                dst = float4(0.0,0.0,0.0,0.0);
                mask = 1.0;
            }
            depth++;
        } else if (op == 2u || op == 4u) {
            depth--;
            mask = masks[depth];
            if (op == 4u) {
                float4 backdrop = layers[depth];
                dst = mix(backdrop,pathComposite(arg,dst,backdrop),mask);
            }
        } else if (mask > 0.0) {
            float4 src = float4(0.0,0.0,0.0,0.0);
            if (op == 5u) { src = paintColor(PATH_ARGS origin,pc+1u,tint); }
            else { src = pathGradient(PATH_ARGS origin,pc+1u,end,op,arg,p,tint); }
            src *= mask;
            dst = src + dst*(1.0-src.a);
        }
        pc = end;
    }
    float3 c = dst.rgb / max(dst.a,1e-7);
    return float4(encodeChannel(c.r),encodeChannel(c.g),encodeChannel(c.b),1.0)*dst.a;
}
#endif
