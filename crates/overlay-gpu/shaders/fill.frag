#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"
#include "vinyl.glsl"

// Fills one cell of a path with exact area coverage: the winding carried in from the left of the cell, plus
// each of the cell's segments' share of this pixel, worked out analytically. Then the clips (the same sum,
// for each clip path's own grid), the paint, and the blend.

layout(set = 1, binding = 0) uniform sampler2D tex;
layout(location = 0) flat in uint v_inst;

#ifdef DUAL
layout(location = 0, index = 0) out vec4 o0;
layout(location = 0, index = 1) out vec4 o1;
#else
layout(location = 0) out vec4 o0;
#endif

const float TAU = 6.28318530718;

// ∫ clamp(1 - u, 0, 1) du.
float G(float u) {
    return u <= 0.0 ? u : (u >= 1.0 ? 0.5 : u - 0.5 * u * u);
}

// How much of pixel `p` (its top-left corner) lies right of segment `s`, signed by the segment's direction.
float seg_area(vec4 s, vec2 p) {
    vec2 a = s.xy, b = s.zw;
    float dir = 1.0;
    if (a.y > b.y) {
        a = s.zw;
        b = s.xy;
        dir = -1.0;
    }
    float ya = max(a.y, p.y), yb = min(b.y, p.y + 1.0);
    if (yb <= ya) {
        return 0.0;
    }
    float k = (b.x - a.x) / (b.y - a.y);
    float ua = a.x + k * (ya - a.y) - p.x;
    float ub = a.x + k * (yb - a.y) - p.x;
    float lo = min(ua, ub), hi = max(ua, ub);
    float h = yb - ya;
    float area;
    if (hi <= 0.0) {
        area = h;
    } else if (lo >= 1.0) {
        area = 0.0;
    } else if (hi - lo < 1e-5) {
        area = h * clamp(1.0 - 0.5 * (lo + hi), 0.0, 1.0);
    } else {
        area = h * (G(hi) - G(lo)) / (hi - lo);
    }
    return dir * area;
}

float winding(uint ci, uint row, vec2 p) {
    Cell c = cells[ci];
    float w = c.backdrop == NONE ? 0.0 : wf(c.backdrop + row);
#ifdef INK
    if (c.rows != NONE) {
        uint activeEdges = words[c.rows + row];
        while (activeEdges != 0u) {
            uint i = uint(findLSB(activeEdges));
            w += seg_area(segs[c.seg_off + i], p);
            activeEdges &= activeEdges - 1u;
        }
        return w;
    }
#endif
    for (uint i = 0u; i < c.seg_count; i++) {
        w += seg_area(segs[c.seg_off + i], p);
    }
    return w;
}

float rule(float w, bool even_odd) {
    if (even_odd) {
        float t = mod(abs(w), 2.0);
        return t > 1.0 ? 2.0 - t : t;
    }
    return min(abs(w), 1.0);
}

// The product of the clips' coverage. Each clip: grid origin x, y, width and height in pixels, first
// cell, flags (bit 0: even-odd, bit 1: inverted). Outside its area a clip's shape covers nothing.
float clip_cov(uint off, uint n, vec2 p) {
    float cov = 1.0;
    for (uint k = 0u; k < n; k++) {
        uint e = off + k * 6u;
        ivec2 o = ivec2(int(words[e]), int(words[e + 1u]));
        uint w = words[e + 2u], h = words[e + 3u], first = words[e + 4u], flags = words[e + 5u];
        uint cols = (w + CELL_W - 1u) / CELL_W;
        ivec2 d = ivec2(p) - o;
        float v = 0.0;
        if (d.x >= 0 && d.y >= 0 && uint(d.x) < w && uint(d.y) < h) {
            uint col = uint(d.x) / CELL_W, row = uint(d.y) / CELL_H;
            v = rule(winding(first + row * cols + col, uint(d.y) % CELL_H, p), (flags & 1u) != 0u);
        }
        if ((flags & 2u) != 0u) {
            v = 1.0 - v;
        }
        cov *= v;
    }
    return cov;
}

// Stops are five floats: offset, then straight r, g, b, a. Interpolated straight, then premultiplied.
vec4 gradient(uint off, uint n, float t) {
    if (n == 0u) {
        return vec4(0.0);
    }
    vec4 c = vec4(wf(off + 1u), wf(off + 2u), wf(off + 3u), wf(off + 4u));
    if (t > wf(off)) {
        for (uint i = 1u; i < n; i++) {
            uint s = off + i * 5u;
            float o1 = wf(s), o0 = wf(s - 5u);
            vec4 c1 = vec4(wf(s + 1u), wf(s + 2u), wf(s + 3u), wf(s + 4u));
            if (t <= o1) {
                c = mix(c, c1, clamp((t - o0) / max(o1 - o0, 1e-9), 0.0, 1.0));
                break;
            }
            c = c1;
        }
    }
    return vec4(c.rgb * c.a, c.a);
}

vec4 paint(Draw D, vec2 at) {
    vec2 q = vec2(D.m0.x * at.x + D.m0.z * at.y + D.m1.x, D.m0.y * at.x + D.m0.w * at.y + D.m1.y);
    uint kind = D.k.x;
    if (kind == K_SOLID) {
        return D.color;
    }
    if (kind == K_IMAGE) {
        return texture(tex, q) * D.color.a;
    }
    if (kind == K_MASK) {
        vec4 mask = texture(tex, q);
        return D.color * (D.k.z != 0u ? mask.r : mask.a);
    }
    if (kind == K_VINYL) {
        vec4 detail = vinyl_detail(D.c.z, q, D.m0.xy);
        if (D.k.z != 0u) return detail;
        return vinyl_light(D.c.z + 3u, q, detail.rgb) * D.color.a;
    }
    float t;
    if (kind == K_LINEAR) {
        t = dot(q - D.p.xy, D.p.zw);
    } else if (kind == K_RADIAL) {
        t = (length(q - D.p.xy) - D.p.z) * D.p.w;
    } else {
        vec2 d = q - D.p.xy;
        float a = (d.x == 0.0 && d.y == 0.0) ? 0.0 : atan(d.y, d.x);
        t = mod(a - D.p.z, TAU) / TAU;
    }
    return gradient(D.k.z, D.k.w, clamp(t, 0.0, 1.0)) * D.color.a;
}

void main() {
    Inst I = insts[v_inst];
    Draw D = draws[I.draw];
    vec2 p = floor(gl_FragCoord.xy) + vec2(pc.origin);
    float shape = 1.0;
    if (I.cell != NONE) {
        shape = rule(winding(I.cell, uint(int(p.y) - I.origin.y), p), (D.k.y & 1u) != 0u);
    }
#ifdef INK
    // No clip masks or material evaluation for solid monochrome paths. Duplicate
    // alpha in G for storage and A for hardware source-over blending.
    if (shape <= 0.0) discard;
    o0 = D.color.raaa * shape;
#else
    float clip = clip_cov(D.c.x, D.c.y, p);
    uint blend = D.c.w;
    vec4 s = paint(D, p + 0.5);
    if (blend == B_DEST_IN) {
        // Keeps what's underneath only where the shape is; inside the clip, the rest is cleared.
        o0 = vec4(0.0, 0.0, 0.0, 1.0 - clip + clip * s.a * shape);
#ifdef DUAL
        o1 = vec4(0.0);
#endif
        return;
    }
    float cov = shape * clip;
    if (cov <= 0.0) {
        discard;
    }
    o0 = s * cov;
#ifdef DUAL
    if (blend == B_MULTIPLY) {
        o1 = vec4(s.rgb * cov + 1.0 - s.a * cov, 1.0 - s.a * cov);
    } else {
        o1 = vec4(1.0 - cov);
    }
#endif
#endif
}
