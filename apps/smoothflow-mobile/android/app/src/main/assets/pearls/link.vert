#version 300 es
// What connects projects and pearls: a ribbon in an arch, 18 pieces long, the twin of the one in apps/smoothflow/Sources/PearlSpace/SpaceRenderer.swift.
precision highp float;
precision highp int;
uniform mat4 viewProj;
uniform vec4 cameraPosMode;
uniform vec4 cameraUp;
layout(location = 0) in vec4 fromPos; // w: how high the arch goes
layout(location = 1) in vec4 toPos;   // w: its width
layout(location = 2) in uvec4 meta;   // flags, kind (0 between projects, 1 blocks, 2 part of, 3 related, 4 follows, 5 duplicate)
out vec2 uv;                          // along it, and across from -1 to 1
out float vCamDist;
out float vMinEndDist;                // from the camera to the nearer of its two pearls
flat out uint flags;
flat out uint vKind;

void main() {
    vec3 p0 = fromPos.xyz;
    vec3 p2 = toPos.xyz;
    vec3 p1 = (p0 + p2) * 0.5 + vec3(0.0, fromPos.w, 0.0);

    int seg = gl_VertexID / 2;
    float side = (gl_VertexID % 2 == 0) ? -1.0 : 1.0;
    float t = float(seg) / 18.0;
    float omt = 1.0 - t;

    vec3 center = omt * omt * p0 + 2.0 * omt * t * p1 + t * t * p2;
    vec3 tangent = normalize(2.0 * omt * (p1 - p0) + 2.0 * t * (p2 - p1) + vec3(1e-4));
    vec3 toCam = normalize(cameraPosMode.xyz - center);
    vec3 perp = cross(tangent, toCam);
    float pl = length(perp);
    perp = (pl > 1e-4) ? (perp / pl) : cameraUp.xyz;

    float camDist = length(cameraPosMode.xyz - center);
    float minEndDist = min(length(p0 - cameraPosMode.xyz), length(p2 - cameraPosMode.xyz));
    uint kind = meta.y;

    // Top-level tethers radiate proudly from You (slightly thicker near You, tapering smoothly outward).
    bool isTopTether = (meta.x & 64u) != 0u;
    float taper = (kind == 0u) ? (isTopTether ? mix(1.30, 0.85, t) : 1.0) : mix(0.75, 1.25, t);
    float pixelFloor = camDist * ((kind == 0u) ? 0.0024 : 0.0010);
    float nearCap = camDist * ((kind == 0u) ? 0.022 : 0.011);
    float halfW = min(max(toPos.w * taper, pixelFloor), max(pixelFloor, nearCap));

    vec3 worldPos = center + perp * (side * halfW);
    gl_Position = viewProj * vec4(worldPos, 1.0);
    uv = vec2(t, side);
    vCamDist = camDist;
    vMinEndDist = minEndDist;
    flags = meta.x;
    vKind = kind;
}
