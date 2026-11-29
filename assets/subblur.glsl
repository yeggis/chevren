//!PARAM active
//!DESC blur on/off
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0

//!PARAM band_top
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
0.7

//!PARAM band_bottom
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 1
1.0

//!PARAM radius
//!TYPE DYNAMIC float
//!MINIMUM 0
//!MAXIMUM 40
12

//!HOOK MAIN
//!BIND HOOKED
//!SAVE BLURH
//!DESC band blur horizontal
vec4 hook() {
    vec2 p = HOOKED_pos;
    if (active < 0.5 || p.y < band_top || p.y > band_bottom || radius < 0.5)
        return HOOKED_texOff(0);
    vec4 s = vec4(0.0);
    const int N = 12;
    float step_px = radius / float(N);
    for (int i = -N; i <= N; i++)
        s += HOOKED_tex(p + vec2(float(i) * step_px * HOOKED_pt.x, 0.0));
    return s / float(2 * N + 1);
}

//!HOOK MAIN
//!BIND HOOKED
//!BIND BLURH
//!DESC band blur vertical
vec4 hook() {
    vec2 p = HOOKED_pos;
    if (active < 0.5 || p.y < band_top || p.y > band_bottom || radius < 0.5)
        return HOOKED_texOff(0);
    vec4 s = vec4(0.0);
    const int N = 12;
    float step_px = radius / float(N);
    for (int i = -N; i <= N; i++)
        s += BLURH_tex(p + vec2(0.0, float(i) * step_px * HOOKED_pt.y));
    return s / float(2 * N + 1);
}
