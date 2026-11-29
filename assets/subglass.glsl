// chevren glass subtitle box: rounded rectangle with backdrop blur, tint and
// a hairline border, drawn in the video frame behind libass's subtitle text.
// All box coordinates are fractions of the video frame (0,0 = top left);
// `radius` and `blur` are in px of a 720-px-high frame and scale with the
// real video height. `active` = 0 passes every pixel through untouched.

//!PARAM active
//!DESC box on/off
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0

//!PARAM box_x0
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.3

//!PARAM box_x1
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.7

//!PARAM box_y0
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.85

//!PARAM box_y1
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.95

//!PARAM radius
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 200
15

//!PARAM blur
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 200
24

//!PARAM tint_r
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0

//!PARAM tint_g
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0

//!PARAM tint_b
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0

//!PARAM tint_a
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.45

//!PARAM border_a
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.15

//!HOOK MAIN
//!BIND HOOKED
//!SAVE GLASSH
//!DESC glass blur horizontal
vec4 hook() {
    vec2 p = HOOKED_pos;
    float bl = blur * HOOKED_size.y / 720.0;
    // Only the box (taller by the blur radius, wider by 2 px) is ever read.
    if (active < 0.5 || bl < 0.5
        || p.x < box_x0 - 2.0 * HOOKED_pt.x || p.x > box_x1 + 2.0 * HOOKED_pt.x
        || p.y < box_y0 - bl * HOOKED_pt.y - HOOKED_pt.y
        || p.y > box_y1 + bl * HOOKED_pt.y + HOOKED_pt.y)
        return HOOKED_texOff(0);
    const int N = 12;
    vec4 s = vec4(0.0);
    float wsum = 0.0;
    for (int i = -N; i <= N; i++) {
        float t = float(i) / float(N);
        float w = exp(-3.125 * t * t); // sigma = radius / 2.5
        s += w * HOOKED_tex(p + vec2(t * bl * HOOKED_pt.x, 0.0));
        wsum += w;
    }
    return s / wsum;
}

//!HOOK MAIN
//!BIND HOOKED
//!BIND GLASSH
//!DESC glass box
vec4 hook() {
    vec4 orig = HOOKED_texOff(0);
    if (active < 0.5)
        return orig;
    vec2 size = HOOKED_size;
    vec2 px = HOOKED_pos * size;
    vec2 c = vec2(box_x0 + box_x1, box_y0 + box_y1) * 0.5 * size;
    vec2 hs = vec2(box_x1 - box_x0, box_y1 - box_y0) * 0.5 * size;
    float r = min(radius * size.y / 720.0, min(hs.x, hs.y));
    // Signed distance to the rounded rectangle (negative inside).
    vec2 q = abs(px - c) - hs + r;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
    float mask = clamp(0.5 - d, 0.0, 1.0); // ~1 px anti-aliasing
    if (mask <= 0.0)
        return orig;
    float bl = blur * size.y / 720.0;
    vec3 bg = orig.rgb;
    if (bl >= 0.5) {
        const int N = 12;
        vec4 s = vec4(0.0);
        float wsum = 0.0;
        for (int i = -N; i <= N; i++) {
            float t = float(i) / float(N);
            float w = exp(-3.125 * t * t);
            s += w * GLASSH_tex(HOOKED_pos + vec2(0.0, t * bl * HOOKED_pt.y));
            wsum += w;
        }
        bg = (s / wsum).rgb;
    }
    vec3 col = mix(bg, vec3(tint_r, tint_g, tint_b), tint_a);
    // 1 px border just inside the edge.
    float ring = clamp(d + 1.5, 0.0, 1.0);
    col = mix(col, vec3(1.0), border_a * ring);
    return vec4(mix(orig.rgb, col, mask), orig.a);
}
