#version 300 es
// A pearl as a small solid of its own, met by a ray for every point, the twin of the one in apps/smoothflow/Sources/PearlSpace/SpaceRenderer.swift.
precision highp float;
precision highp int;
uniform mat4 proj;
uniform vec4 cameraPosMode;
uniform vec4 fogColor;
uniform vec4 colNeedsYou;
uniform vec4 colInProgress;
uniform vec4 colOpen;
uniform vec4 colClosed;
uniform vec4 colProjectCore;
uniform vec4 colYouCore;
uniform vec4 colYouGlow;
uniform vec4 colCoral;
in vec2 localUV;
flat in vec3 viewCenter;
flat in float radius;
flat in uint shape;
flat in uint flags;
flat in uint seed;
out vec4 color;

vec3 rotXY(vec3 p, float ax, float ay) {
    float cx = cos(ax), sx = sin(ax);
    vec3 q = vec3(p.x, p.y * cx - p.z * sx, p.y * sx + p.z * cx);
    float cy = cos(ay), sy = sin(ay);
    return vec3(q.x * cy + q.z * sy, q.y, -q.x * sy + q.z * cy);
}

float sdTorus(vec3 p, vec2 t) {
    vec2 q = vec2(length(p.xz) - t.x, p.y);
    return length(q) - t.y;
}

// Smooth subtraction for organic carved grooves without sharp machine edges.
float opSmoothSubtract(float dSub, float dBase, float k) {
    float h = clamp(0.5 - 0.5 * (dBase + dSub) / k, 0.0, 1.0);
    return mix(dBase, -dSub, h) + k * h * (1.0 - h);
}

vec3 seedTriple(uint seed) {
    float x = float(seed & 0x3FFu) / 511.5 - 1.0;
    float y = float((seed >> 10) & 0x3FFu) / 511.5 - 1.0;
    float z = float((seed >> 20) & 0x3FFu) / 511.5 - 1.0;
    return vec3(x, y, z);
}

float mapBody(vec3 p, uint shape, vec3 rnd) {
    // Gentle per-pearl organic baroque proportions so no two pearls look factory-identical.
    vec3 baroque = vec3(1.0 + rnd.x * 0.06, 1.0 + rnd.y * 0.055, 1.0 + rnd.z * 0.05);

    if (shape == 0u) {
        // Needs you (explicitly asking): luminous amber baroque pearl cradled by a tilted collar ring.
        vec3 q = rotXY(p, rnd.x * 0.35, rnd.y * 0.5);
        float orb = (length(q / baroque) - 0.82) * 0.92;
        float ring = sdTorus(rotXY(p, 0.58 + rnd.z * 0.15, 0.38), vec2(1.12, 0.085));
        return min(orb, ring);
    } else if (shape == 1u) {
        // In progress: plump, full-bodied, high-lustre round South Sea pearl.
        vec3 q = rotXY(p, rnd.x * 0.6, rnd.y * 0.8);
        return (length(q / baroque) - 0.96) * 0.94;
    } else if (shape == 2u) {
        // Open: quiet satin baroque pearl with a delicate carved equatorial seam (NOT a doughnut!).
        vec3 q = rotXY(p, 0.42 + rnd.x * 0.28, rnd.y * 0.7);
        float orb = (length(q / (baroque * vec3(0.95, 1.03, 0.95))) - 0.90) * 0.92;
        float seam = sdTorus(q, vec2(0.92, 0.125));
        return opSmoothSubtract(seam, orb, 0.065);
    } else if (shape == 3u) {
        // Finished: closed, calm, seamless oblate river-stone pearl.
        vec3 q = rotXY(p, 0.36 + rnd.x * 0.25, rnd.y * 0.6);
        vec3 s = baroque * vec3(0.96, 0.68, 0.96);
        return (length(q / s) - 0.88) * 0.68;
    } else if (shape == 4u) {
        // Project core: sculpted ringed planetoid at the heart of every project sphere.
        float core = length(p) - 0.72;
        float ring = sdTorus(rotXY(p, 0.42, 0.30), vec2(1.12, 0.105));
        return min(core, ring);
    } else {
        // You at the centre: luminous mother-of-pearl core inside twin gimbal rings + horizon halo.
        float core = length(p) - 0.66;
        float ringA = sdTorus(rotXY(p, 0.50, 0.34), vec2(1.12, 0.082));
        float ringB = sdTorus(rotXY(p, -0.84, 0.62), vec2(1.12, 0.082));
        float outer = sdTorus(rotXY(p, 1.18, 0.12), vec2(1.42, 0.048));
        return min(min(core, outer), min(ringA, ringB));
    }
}

vec3 calcNormal(vec3 p, uint shape, vec3 rnd) {
    const float e = 0.012;
    vec2 k = vec2(1.0, -1.0);
    return normalize(
        k.xyy * mapBody(p + k.xyy * e, shape, rnd) +
        k.yyx * mapBody(p + k.yyx * e, shape, rnd) +
        k.yxy * mapBody(p + k.yxy * e, shape, rnd) +
        k.xxx * mapBody(p + k.xxx * e, shape, rnd)
    );
}

void main() {
    bool isSelected = (flags & 1u) != 0u;
    bool isMatch    = (flags & 4u) != 0u;
    bool isDimmed   = (flags & 8u) != 0u;
    bool isP0       = (flags & 16u) != 0u;
    bool isDark     = cameraPosMode.w > 0.5;

    float dist2D = length(localUV);
    float camDist = max(0.5, -viewCenter.z);
    vec3 rnd = seedTriple(seed);

    float solidBound = (shape == 5u) ? 1.56 : ((shape == 4u || shape == 0u) ? 1.32 : 1.12);
    if (shape != 5u && !isSelected && dist2D > solidBound) { discard; }

    float startZ = (shape >= 4u || shape == 0u) ? 1.85 : 1.45;
    vec3 ro = vec3(localUV, startZ);
    vec3 rd = vec3(0.0, 0.0, -1.0);

    bool hit = false;
    float t = 0.0;
    if (dist2D <= solidBound) {
        int steps = (shape >= 4u || shape == 0u) ? 22 : ((shape == 2u) ? 18 : 14);
        for (int i = 0; i < steps; ++i) {
            float d = mapBody(ro + rd * t, shape, rnd);
            if (d < 0.007) { hit = true; break; }
            t += d;
            if (t > startZ * 2.15) { break; }
        }
    }

    // Non-solid halo elements:
    //  - Commanding luminous hearth + compass rings behind You (`shape 5`) so the eye starts there.
    //  - Crisp coral selection ring around selected pearl or tapped project core.
    if (!hit) {
        if (shape == 5u && !isDimmed) {
            float glowAlpha = 0.0;
            vec3 glowCol = colYouGlow.rgb;
            if (isDark) {
                // Warm observatory hearth radiance + delicate concentric astrolabe compass circles.
                float radial = exp(-dist2D * 1.18) * 0.42;
                float ring1 = (1.0 - smoothstep(0.015, 0.048, abs(dist2D - 1.92))) * 0.34;
                float ring2 = (1.0 - smoothstep(0.012, 0.042, abs(dist2D - 2.68))) * 0.18;
                glowAlpha = (radial + ring1 + ring2) * (1.0 - smoothstep(2.75, 3.52, dist2D));
            } else {
                // Sunlit ceramic compass medallion: refined architectural concentric ink circles + warm vignette.
                float wash = exp(-dist2D * 1.35) * 0.14;
                float ring1 = (1.0 - smoothstep(0.015, 0.046, abs(dist2D - 1.92))) * 0.36;
                float ring2 = (1.0 - smoothstep(0.012, 0.040, abs(dist2D - 2.68))) * 0.20;
                glowAlpha = (wash + ring1 + ring2) * (1.0 - smoothstep(2.75, 3.52, dist2D));
            }
            if (glowAlpha > 0.008) {
                color = vec4(glowCol, glowAlpha);
                // Background depth so the aura never occludes foreground tethers or spheres.
                gl_FragDepth = 0.9990;
                return;
            }
        }
        if (isSelected) {
            float ringR = (shape == 4u || shape == 0u) ? 1.40 : 1.26;
            float ring = 1.0 - smoothstep(0.038, 0.085, abs(dist2D - ringR));
            if (ring > 0.02) {
                vec4 clip = proj * vec4(viewCenter.xy, viewCenter.z, 1.0);
                color = vec4(colCoral.rgb, ring * 0.92);
                gl_FragDepth = clip.z / clip.w * 0.5 + 0.5;
                return;
            }
        }
        discard;
    }

    vec3 pLocal = ro + rd * t;
    vec3 n = calcNormal(pLocal, shape, rnd);

    // Subtle close-up organic nacre surface depth (soft natural growth undulation, fades cleanly at distance).
    float detailFade = 1.0 - smoothstep(14.0, 44.0, camDist);
    if (detailFade > 0.01 && shape <= 3u) {
        vec3 gp = pLocal * 4.4 + rnd * 7.5;
        vec3 micro = vec3(
            cos(gp.x) * sin(gp.y * 1.15),
            sin(gp.y) * cos(gp.z * 1.15),
            cos(gp.z) * sin(gp.x * 1.15)
        );
        n = normalize(n + micro * (0.040 * detailFade));
    }

    // Base material colour + subtle per-pearl natural nacre orient shift (rose-cream / champagne / silver).
    vec3 baseCol;
    if (shape == 0u) baseCol = colNeedsYou.rgb;
    else if (shape == 1u) baseCol = colInProgress.rgb;
    else if (shape == 2u) baseCol = colOpen.rgb;
    else if (shape == 3u) baseCol = colClosed.rgb;
    else if (shape == 4u) baseCol = colProjectCore.rgb;
    else baseCol = colYouCore.rgb;

    if (shape <= 3u) {
        vec3 orient = vec3(rnd.x * 0.048, rnd.y * 0.026, -rnd.x * 0.036);
        baseCol = clamp(baseCol + orient * (shape == 3u ? 0.55 : 1.0), 0.04, 0.98);
    }

    // Subtle natural seam shadow inside the equatorial cleft of open pearls so state reads cleanly without colour.
    float seamShade = 1.0;
    if (shape == 2u) {
        vec3 q = rotXY(pLocal, 0.42 + rnd.x * 0.28, rnd.y * 0.7);
        float eqBand = 1.0 - smoothstep(0.05, 0.19, abs(q.y));
        seamShade = 1.0 - eqBand * (isDark ? 0.36 : 0.42);
    }

    // Dignified non-amber sheen band for Priority 0 live pearls so importance reads subtly.
    float p0Band = 0.0;
    if (isP0 && shape <= 2u) {
        vec3 q = rotXY(pLocal, 0.32, 0.25);
        p0Band = 1.0 - smoothstep(0.03, 0.095, abs(q.y));
    }

    // Pearl lighting: wrapped subsurface translucency + soft broad nacre sheen + crisp wet specular pinpoint.
    vec3 keyDir = normalize(vec3(-0.42, 0.72, 0.55));
    vec3 fillDir = normalize(vec3(0.58, -0.32, 0.44));
    vec3 viewDir = vec3(0.0, 0.0, 1.0);

    float ndlRaw = dot(n, keyDir);
    float wrapDiff = clamp((ndlRaw + 0.46) / 1.46, 0.0, 1.0);
    float fill = max(dot(n, fillDir), 0.0);
    vec3 halfV = normalize(keyDir + viewDir);
    float ndh = max(dot(n, halfV), 0.0);
    float fresnel = pow(clamp(1.0 - dot(n, viewDir), 0.0, 1.0), 2.3);

    // Lustre hierarchy: in-progress & You gleam deepest; open is quiet satin; finished is calm velvet matte.
    float broadSheen = pow(ndh, (shape == 3u) ? 9.0 : 14.0);
    float wetPinpoint = pow(ndh, (shape == 1u || shape == 5u) ? 84.0 : ((shape == 0u || shape == 4u) ? 62.0 : 38.0));

    vec3 nacreHighlight = mix(vec3(1.0, 0.97, 0.92), vec3(0.96, 0.98, 1.0), clamp(rnd.z * 0.5 + 0.5, 0.0, 1.0));
    vec3 col;

    if (isDark) {
        float ambient = (shape == 5u) ? 0.40 : ((shape == 3u) ? 0.25 : ((shape == 2u) ? 0.27 : 0.32));
        float diffWeight = (shape == 5u) ? 0.56 : ((shape == 2u) ? 0.58 : ((shape == 3u) ? 0.52 : 0.66));
        float sheenW = (shape == 1u) ? 0.28 : ((shape == 5u) ? 0.24 : ((shape == 0u || shape == 4u) ? 0.26 : ((shape == 2u) ? 0.16 : 0.09)));
        float pinW   = (shape == 1u) ? 0.46 : ((shape == 5u) ? 0.42 : ((shape == 0u || shape == 4u) ? 0.44 : ((shape == 2u) ? 0.20 : 0.08)));

        col = baseCol * (ambient + wrapDiff * diffWeight + fill * 0.18) * seamShade;
        col += mix(baseCol, nacreHighlight, 0.52) * (broadSheen * sheenW);
        col += nacreHighlight * (wetPinpoint * pinW);

        // Soft translucent nacre orient at grazing angles (stronger on active pearls & You, restrained on open/closed).
        float rimBoost = (shape == 5u) ? 0.34 : ((shape == 1u) ? 0.28 : ((shape == 0u) ? 0.34 : ((shape == 4u) ? 0.26 : ((shape == 2u) ? 0.14 : 0.06))));
        col += mix(baseCol, nacreHighlight, 0.35) * fresnel * rimBoost;
        if (shape == 1u || shape == 0u) {
            col += baseCol * 0.07;
        } else if (shape == 5u) {
            col += baseCol * 0.05;
        }
        if (p0Band > 0.01) {
            col = mix(col, nacreHighlight * 0.92, p0Band * 0.38);
        }
    } else {
        // Sunlit ceramic & pearl studio: soft creamy daylight wrap + glossy wet pinpoint + tactile dark-edge rim.
        float ambient = (shape == 3u) ? 0.58 : ((shape == 2u) ? 0.52 : ((shape == 5u) ? 0.42 : 0.46));
        float diffWeight = (shape == 2u) ? 0.48 : 0.56;
        float sheenW = (shape == 1u || shape == 5u) ? 0.34 : ((shape == 0u || shape == 4u) ? 0.28 : ((shape == 2u) ? 0.18 : 0.10));
        float pinW   = (shape == 1u || shape == 5u) ? 0.68 : ((shape == 0u || shape == 4u) ? 0.52 : ((shape == 2u) ? 0.24 : 0.12));

        col = baseCol * (ambient + wrapDiff * diffWeight + fill * 0.16) * seamShade;
        col += mix(baseCol, nacreHighlight, 0.65) * (broadSheen * sheenW);
        col += vec3(1.0, 0.99, 0.97) * (wetPinpoint * pinW);

        float edgeShade = (shape == 3u) ? 0.16 : ((shape == 2u) ? 0.22 : 0.26);
        col *= (1.0 - fresnel * edgeShade);
        if (p0Band > 0.01) {
            col = mix(col, vec3(0.96, 0.94, 0.90), p0Band * 0.34);
        }
    }

    if (isSelected) {
        col = mix(col, colCoral.rgb, 0.16);
    } else if (isMatch) {
        col = mix(col, vec3(1.0, 0.98, 0.93), isDark ? 0.15 : 0.09);
    }

    if (isDimmed) {
        col = mix(col, fogColor.rgb, isDark ? 0.72 : 0.68);
    }

    float fog = clamp(1.0 - exp(-pow(camDist / fogColor.w, 1.85)), 0.0, 0.88);
    col = mix(col, fogColor.rgb, fog * ((isSelected || isMatch || shape == 5u) ? 0.25 : 1.0));

    vec3 hitView = viewCenter + vec3(pLocal.xy, pLocal.z) * radius;
    vec4 clip = proj * vec4(hitView, 1.0);
    float outDepth = clamp(clip.z / clip.w * 0.5 + 0.5, 0.0, 0.9999);

    color = vec4(col, 1.0);
    gl_FragDepth = outDepth;
    return;
}
