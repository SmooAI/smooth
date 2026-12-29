#version 300 es
// The backdrop, the twin of the one in apps/smoothflow/Sources/PearlSpace/SpaceRenderer.swift.
precision highp float;
precision highp int;
uniform vec4 cameraPosMode;
uniform vec4 skyTop;
uniform vec4 skyHorizon;
uniform vec4 skyBottom;
in vec2 uv;
out vec4 color;

void main() {
    float y = clamp(uv.y, 0.0, 1.0);
    vec3 col;
    if (y > 0.44) {
        float t = smoothstep(0.44, 1.0, y);
        col = mix(skyHorizon.rgb, skyTop.rgb, t);
    } else {
        float t = 1.0 - smoothstep(0.0, 0.44, y);
        col = mix(skyHorizon.rgb, skyBottom.rgb, t);
    }
    vec2 d = uv - vec2(0.5, 0.48);
    float vig = dot(d, d);
    float isDark = cameraPosMode.w;
    col *= mix(1.0 - vig * 0.08, 1.0 - vig * 0.24, isDark);
    color = vec4(col, 1.0);
}
