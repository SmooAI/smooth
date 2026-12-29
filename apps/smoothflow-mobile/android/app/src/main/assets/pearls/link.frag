#version 300 es
// What connects projects and pearls, the twin of the one in apps/smoothflow/Sources/PearlSpace/SpaceRenderer.swift.
precision highp float;
precision highp int;
uniform vec4 cameraPosMode;
uniform vec4 fogColor;
uniform vec4 colCoral;
uniform vec4 colLinkProject;
uniform vec4 colLinkActive;
uniform vec4 colLinkClosed;
uniform vec4 colLinkSelected;
uniform vec4 colLinkUrgent;
in vec2 uv;
in float vCamDist;
in float vMinEndDist;
flat in uint flags;
flat in uint vKind;
out vec4 color;

void main() {
    float edge = 1.0 - smoothstep(0.42, 1.0, abs(uv.y));
    if (edge < 0.02) { discard; }

    bool isLive      = (flags & 1u) != 0u;
    bool isUrgent    = (flags & 2u) != 0u;
    bool isSelected  = (flags & 4u) != 0u;
    bool isMatch     = (flags & 8u) != 0u;
    bool isDimmed    = (flags & 16u) != 0u;
    bool isCross     = (flags & 32u) != 0u;
    bool isTopTether = (flags & 64u) != 0u;
    bool isDark      = cameraPosMode.w > 0.5;

    // Distinct line patterns by kind so relationships read without colour.
    if (vKind == 3u) {
        float freq = isCross ? 22.0 : 12.0;
        if (fract(uv.x * freq) > 0.54) { discard; }
    } else if (vKind == 5u) {
        if (fract(uv.x * 20.0) > 0.34) { discard; }
    }

    vec3 baseCol = colLinkClosed.rgb;
    float alpha = 0.0;

    if (vKind == 0u) {
        // Structural project tethers (You -> top-level project, parent -> child project)
        baseCol = isSelected ? mix(colLinkProject.rgb, colCoral.rgb, 0.35) : colLinkProject.rgb;
        alpha = isTopTether ? (isDark ? 0.78 : 0.72) : (isDark ? 0.50 : 0.46);
        if (isSelected) { alpha = max(alpha, 0.72); }
        else if (isDimmed) { alpha *= 0.28; }
    } else {
        // Proximity scoping: close up, ONLY show links belonging to the pearls right near you
        // so the inside of a dense sphere stays clean and never turns into a grey haze.
        float nearPearlVis = 1.0 - smoothstep(11.0, 20.5, vMinEndDist);
        float farOverviewVis = smoothstep(55.0, 120.0, vCamDist);

        if (vKind == 1u) {
            // `blocks` ("Waits for"): visible right near you, or softly as key live arches from project/far distance.
            baseCol = isUrgent ? colLinkUrgent.rgb : (isLive ? colLinkActive.rgb : colLinkClosed.rgb);
            float baseA = isUrgent ? 0.62 : (isLive ? 0.42 : 0.14);
            float midA = isUrgent ? 0.48 : (isLive ? 0.24 : 0.0);
            alpha = max(baseA * nearPearlVis, midA * farOverviewVis);
        } else if (vKind == 3u && isCross) {
            // Cross-sphere `related` bridges: whisper-soft from far away + clear if attached to a nearby pearl.
            baseCol = colLinkActive.rgb;
            float farCross = (isLive ? (isDark ? 0.08 : 0.095) : (isDark ? 0.03 : 0.04)) * farOverviewVis;
            alpha = max(farCross, (isLive ? 0.32 : 0.12) * nearPearlVis);
        } else {
            // `part-of`, `follows`, same-sphere `related`, `duplicate`:
            // strictly scoped to pearls right next to you unless selected/matched!
            baseCol = isLive ? colLinkActive.rgb : colLinkClosed.rgb;
            float closeA = (vKind == 2u) ? (isLive ? 0.24 : 0.08) : (isLive ? 0.30 : 0.10);
            alpha = closeA * nearPearlVis;
        }

        if (isMatch) {
            baseCol = colLinkActive.rgb;
            alpha = max(alpha, 0.54);
        }
        if (isSelected) {
            baseCol = (vKind == 1u) ? colLinkSelected.rgb : mix(colLinkSelected.rgb, colLinkActive.rgb, 0.24);
            alpha = 0.90;
        } else if (isDimmed) {
            // When focused on one pearl or search, clear unrelated threads completely so the focus sings.
            alpha *= 0.05;
        }
    }

    if (alpha < 0.015) { discard; }

    float dirBoost = (vKind == 0u) ? (isTopTether ? mix(1.16, 0.92, uv.x) : 1.0) : mix(0.84, 1.14, uv.x);
    vec3 col = baseCol * dirBoost;

    float endFade = (vKind == 0u)
        ? smoothstep(0.0, 0.03, uv.x) * (1.0 - smoothstep(0.97, 1.0, uv.x))
        : smoothstep(0.0, 0.06, uv.x) * (1.0 - smoothstep(0.94, 1.0, uv.x));
    float fog = clamp(1.0 - exp(-pow(vCamDist / (fogColor.w * 0.98), 1.85)), 0.0, 0.88);
    col = mix(col, fogColor.rgb, fog * ((vKind == 0u || isSelected) ? 0.40 : 0.90));

    float finalAlpha = alpha * edge * endFade * (1.0 - fog * ((vKind == 0u || isSelected) ? 0.35 : 0.85));
    if (finalAlpha < 0.01) { discard; }
    color = vec4(col, finalAlpha);
}
