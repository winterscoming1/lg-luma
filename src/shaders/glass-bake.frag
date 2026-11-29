uniform sampler2D u_glass_a;
varying PAINT_PRECISION float v_logical_y;
varying PAINT_PRECISION float v_logical_x;

// The interior of resting glass depends only on the backdrop and the position: computed once
// per backdrop and drawable size with the general paint shader's formula (paint.frag).
vec3 glass_sample(vec2 uv, float scattering) {
    uv = clamp(uv, vec2(0.5 / 960.0, 0.5 / 540.0), vec2(959.5 / 960.0, 539.5 / 540.0));
    vec2 sharp_uv = vec2(uv.x, uv.y * 0.5);
    vec2 soft_uv = sharp_uv + vec2(0.0, 0.5);
    vec3 sharp = texture2D(u_glass_a, sharp_uv).rgb;
    vec3 soft = texture2D(u_glass_a, soft_uv).rgb;
    return mix(sharp, soft, scattering);
}

// Lumen: 1 draws clear glass, 0 (the default) stock's smoked glass. Mixed in after stock's
// own shading, so stock's formula stays as it is.
uniform float u_glass_clear;
vec3 glass_clear_tint(vec3 backdrop) {
    float luminance = dot(backdrop, vec3(0.2126, 0.7152, 0.0722));
    // A light frost, with just enough adaptive absorption to keep white labels legible.
    vec3 frosted = mix(backdrop, vec3(1.0), 0.04);
    return mix(frosted, vec3(0.075), 0.08 + 0.36 * luminance);
}

void main() {
    vec3 backdrop = glass_sample(vec2(v_logical_x, v_logical_y) / vec2(1920.0, 1080.0), 0.88);
    float luminance = dot(backdrop, vec3(0.2126, 0.7152, 0.0722));
    vec3 color = mix(backdrop, vec3(0.075), 0.14 + 0.44 * luminance);
    gl_FragColor = vec4(mix(color, glass_clear_tint(backdrop), u_glass_clear), 1.0);
}
