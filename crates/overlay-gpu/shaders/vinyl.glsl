// The record's vinyl, per pixel: the GPU twin of `overlay-draw/src/scene/vinyl/surface.rs` (read that for
// the why). The radius table is box-filtered over exactly the band of radius the pixel covers, by
// differencing running sums interpolated between samples, so rings finer than a pixel blend instead of
// flickering. The spokes are worked out exactly per pixel instead of from a table of directions.

const uint VINYL_CH = 6u;
const uint V_GROOVED = 0u;
const uint V_RINGS = 1u;
const uint V_SHEEN = 2u;
const uint V_GAP = 3u;
const uint V_BEAD = 4u;
const uint V_LEAD = 5u;

float vinyl_sum(uint table, uint n, float x, uint ch) {
    x = clamp(x, 0.0, float(n - 1u));
    uint i = min(uint(x), n - 2u);
    float f = x - float(i);
    float a = wf(table + i * VINYL_CH + ch);
    float b = wf(table + (i + 1u) * VINYL_CH + ch);
    return mix(a, b, f);
}

// The average of channel `ch` over radii lo..hi (points).
float vinyl_avg(uint table, uint n, float per_pt, float lo, float hi, uint ch) {
    float a = lo * per_pt, b = hi * per_pt;
    return (vinyl_sum(table, n, b, ch) - vinyl_sum(table, n, a, ch)) / max(b - a, 1e-4);
}

// `q` is the pixel centre in the record's space (points, y down); `step` is how far one pixel moves in it.
vec4 vinyl_detail(uint m, vec2 q, vec2 step) {
    uint table = words[m];
    uint n = words[m + 1u];
    float per_pt = wf(m + 2u);
    float r = wf(m + 3u);
    bool picture = words[m + 10u] != 0u;
    float rho = max(length(q), 1e-3);
    float foot = max(length(step), 1.0 / per_pt) * 0.5;
    float lo = rho - foot, hi = rho + foot;
    float grooves = vinyl_avg(table, n, per_pt, lo, hi, V_GROOVED);
    float sheen = vinyl_avg(table, n, per_pt, lo, hi, V_SHEEN);
    float lead = vinyl_avg(table, n, per_pt, lo, hi, V_LEAD);
    float rings = vinyl_avg(table, n, per_pt, lo, hi, V_RINGS) * 0.65;
    float bead = vinyl_avg(table, n, per_pt, lo, hi, V_BEAD);
    float gap = vinyl_avg(table, n, per_pt, lo, hi, V_GAP);

    // Keep coverage in alpha for filtering across the silhouette. The bead
    // and grooved bands are separated by smooth vinyl, so they can share
    // a signed channel. All three coefficients filter with the same mips.
    float black = (0.085 - 0.035 * min(rho / r, 1.0)) * (1.0 - 0.3 * gap);
    float base = rings + (picture ? 0.0 : black * (1.0 - bead));
    return vec4(0.22 * grooves + 1.7 * sheen + 0.55 * lead, base, min(grooves, 1.0) - bead, 1.0);
}

// m points to the radii and light parameters, shared with direct fills.
vec4 vinyl_light(uint m, vec2 q, vec3 detail) {
    float r = wf(m);
    float rz = wf(m + 1u);
    vec3 lc = vec3(wf(m + 2u), wf(m + 3u), wf(m + 4u));
    float ambient = wf(m + 5u);
    float inten = wf(m + 6u);
    bool picture = words[m + 7u] != 0u;
    vec2 gloss_at = vec2(wf(m + 8u), wf(m + 9u));
    float gloss = wf(m + 10u);
    vec2 h = vec2(wf(m + 11u), wf(m + 12u));
    vec2 hdir = vec2(wf(m + 13u), wf(m + 14u));
    vec2 ldir = vec2(wf(m + 15u), wf(m + 16u));

    float rho = max(length(q), 1e-3);
    float grooves = max(detail.z, 0.0);
    float bead = max(-detail.z, 0.0);
    vec2 rd = q / rho;

    // The spoke: grooves glint where they run square to the light. Narrow core, softer glow.
    vec2 tg = vec2(-rd.y, rd.x);
    float a = dot(h, tg);
    float glow = exp(-a * a * 30.0);
    float core = pow(glow, 14.0);
    float sidef = 0.62 + 0.38 * max(dot(rd, hdir), 0.0);
    float s0 = (0.9 * core + 0.26 * glow) * sidef * inten;
    float s1 = s0 * (1.0 - core * 0.5);
    float lit = max(dot(rd, ldir), 0.0);
    float glow_v = 0.07 * glow * inten;
    float fringe_k = 0.05 * glow * (1.0 - core) * sign(a);
    float bead_v = 0.16 + 0.18 * lit * lit * inten;

    // Grooves wiggle with the music, so the glint along the spoke is a little uneven.
    float wobble = 1.0 + 0.16 * sin(9.0 * rd.x + 13.0 * rd.y + rho * 0.9);
    float room = 0.018 * clamp(1.0 - q.y / rz, 0.0, 2.0) * (1.0 + 1.5 * pow(rho / rz, 6.0));

    float spoke = s0 + s1 * (wobble - 1.0);
    float catch_ = spoke * detail.x;

    // Smooth vinyl mirrors the light softly; grooves scatter most of it.
    vec2 g = q - gloss_at;
    float wide = exp(-dot(g, g) * 0.8 / (r * r * 0.64));
    float w2 = wide * wide;
    float blob = gloss * (0.20 * w2 * w2 + 0.05 * wide);
    float smooth_ = 1.0 - min(grooves, 1.0);
    float room_k = 0.6 + 0.4 * ambient;
    float reflect_ = blob * (0.7 + 0.9 * smooth_) + glow_v + room * room_k * (0.5 + 0.8 * smooth_);

    // The light is nearly white where it is strongest; elsewhere its own colour shows more.
    float warm = 0.3 + 0.3 * (1.0 - core);
    vec3 c = 1.0 + (lc - 1.0) * warm;
    float light = catch_ + reflect_;
    // A faint rainbow where the glow fades: the grooves split light like a grating.
    float fringe = fringe_k * min(catch_, 1.0);
    vec3 add = light * c + detail.y + vec3(fringe, 0.0, -fringe);

    if (picture) {
        // Clear vinyl over the print: a smoky coat, the grooves and the light on top.
        float coat = 0.18 + 0.16 * min(rho / r, 1.0);
        coat = coat * (1.0 - bead) + bead;
        vec3 rgb = bead_v * bead + add * 0.85;
        coat = min(max(coat, max(rgb.r, max(rgb.g, rgb.b))), 1.0);
        return vec4(rgb, coat);
    }
    return vec4(bead_v * bead + add, 1.0);
}
