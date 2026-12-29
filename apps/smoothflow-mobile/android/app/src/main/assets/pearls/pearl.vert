#version 300 es
// A pearl, the middle of a project, or You: one square, turned to the camera, the twin of the one in apps/smoothflow/Sources/PearlSpace/SpaceRenderer.swift.
precision highp float;
precision highp int;
uniform mat4 viewProj;
uniform mat4 view;
uniform vec4 cameraRight;
uniform vec4 cameraUp;
layout(location = 0) in vec4 posRadius;
layout(location = 1) in uvec4 meta; // shape (0 needs you, 1 in progress, 2 open, 3 finished, 4 project, 5 You), flags, seed
out vec2 localUV;
flat out vec3 viewCenter;
flat out float radius;
flat out uint shape;
flat out uint flags;
flat out uint seed;

void main() {
    vec2 corner = vec2(gl_VertexID % 2 == 0 ? -1.0 : 1.0, gl_VertexID < 2 ? -1.0 : 1.0);
    bool isSelected = (meta.y & 1u) != 0u;
    uint kind = meta.x;

    // Generous hearth billboard for You (`shape 5`), ringed pad for needsYou/projectCore/selected.
    float pad = 1.18;
    if (kind == 5u) pad = 3.55;
    else if (isSelected) pad = 1.62;
    else if (kind == 4u || kind == 0u) pad = 1.38;
    vec2 uv = corner * pad;

    float r = posRadius.w;
    vec3 worldPos = posRadius.xyz + (cameraRight.xyz * uv.x + cameraUp.xyz * uv.y) * r;
    viewCenter = (view * vec4(posRadius.xyz, 1.0)).xyz;

    gl_Position = viewProj * vec4(worldPos, 1.0);
    localUV = uv;
    radius = r;
    shape = kind;
    flags = meta.y;
    seed = meta.z;
}
