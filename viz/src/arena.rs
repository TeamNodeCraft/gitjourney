//! gitFighter's renderer: gitjourney_core::fighter::Game drawn with wgpu (WebGPU, or WebGL2).
//!
//! Each frame the game builds its scene (boxes, spheres, cylinders and quads, each with a transform,
//! a colour and a material) and this draws it: one instanced draw per pass and mesh, opaque first,
//! then the blended (the polished floor over the fighters' reflections, shadows, glass), then the
//! additive glows. The shader lights each room physically (GGX/Smith/Schlick, its key light,
//! ambient and point lights, reflections blurred by roughness), with procedural material maps
//! (roughness, bumps, cavities) and ambient occlusion, paints the sky, and tone-maps (ACES).
//! 4× multisampled. Each room's still, far scenery (its walls, ceiling, skyline, sky) is baked
//! once into a cube from the middle of the stage (colour, and distance in alpha) and drawn as a
//! skybox: each pixel's ray marched against the stored distances, so it keeps its perspective as
//! the camera moves, its depth written so the rest goes in front or behind; shiny things reflect
//! it. What moves, and what's near the fighters, is drawn as itself every frame.
//!
//! The page (www/fighter.js) makes an Arena with `create_arena(canvas)`, feeds it the history
//! with `add_commit`, starts a fight, and calls `frame(dt)` from requestAnimationFrame; the HUD
//! (bars, names, announcer) is HTML over the canvas, from `hud()`.

use gitjourney_core::fighter::{invert, Env, Game, Hud, Kind, Part, SkinVert, Toss, BONE_TOTAL, MAX_FIGHTERS, MESHES, ROOMS, WORLD_AT};
use wasm_bindgen::prelude::*;

const SHADER: &str = r#"
struct U {
    vp: mat4x4<f32>,
    eye: vec4<f32>,
    fog: vec4<f32>,
    key_dir: vec4<f32>,
    key: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    lights: array<vec4<f32>, 8>,
    light_cols: array<vec4<f32>, 8>,
    occ: array<vec4<f32>, 16>,
    stage: vec4<f32>,
    /// the baked world (the skybox): x 1 while baking it (the colour out unfinished, linear, its
    /// distance in alpha), y how bright it's drawn, z 1 once there is one; w 1 while there's a pass
    /// after (each solid pixel's distance in alpha)
    bake: vec4<f32>,
    /// the camera's view-projection inverted, and where the world was baked from
    ivp: mat4x4<f32>,
    cap: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
/// the baked world: the room's still, far scenery seen from u.cap, its colour (linear) and in
/// alpha how far away it is (far: the sky)
@group(0) @binding(1) var world_cube: texture_cube<f32>;
@group(0) @binding(2) var world_samp: sampler;

/// where a ray from o along d meets the baked world (and how far it is from u.cap there): the
/// cube's stored distances searched along the ray, each step the point on the ray as far from
/// u.cap as the cube says the world is in that point's direction (exact for a wall; close
/// enough for the things standing about)
fn world_hit(o: vec3<f32>, d: vec3<f32>, steps: i32) -> vec4<f32> {
    let oc = o - u.cap.xyz;
    let b = dot(d, oc);
    let c0 = dot(oc, oc);
    var q = d;
    var t = 0.0;
    var dd = 0.0;
    for (var k = 0; k < steps; k++) {
        dd = textureSampleLevel(world_cube, world_samp, q, 0.0).a;
        t = -b + sqrt(max(b * b - c0 + dd * dd, 0.0));
        let p = oc + d * t;
        q = p / max(length(p), 0.0001);
    }
    return vec4<f32>(u.cap.xyz + oc + d * t, dd);
}

/// whether a point (from u.cap) lies beyond the baked world in its direction, and by how much
fn world_past(p: vec3<f32>) -> f32 {
    let l = length(p);
    return l - textureSampleLevel(world_cube, world_samp, p / max(l, 0.0001), 0.0).a;
}

/// where a ray from o along d first meets the baked world, marched: steps growing along it
/// (the world runs from a few metres to the horizon) until a step goes from in front of it to
/// beyond it, then halved in between; true depth edges stay sharp, nothing smears behind a near
/// thing. Never meeting it: the sky (w 1e4).
fn world_trace(o: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let oc = o - u.cap.xyz;
    var t0 = 0.0;
    var before = world_past(oc) < 0.0;
    var t1 = 0.25;
    for (var k = 0; k < 40; k++) {
        let past = world_past(oc + d * t1);
        if (past >= 0.0 && before) {
            for (var j = 0; j < 7; j++) {
                let tm = 0.5 * (t0 + t1);
                if (world_past(oc + d * tm) >= 0.0) { t1 = tm; } else { t0 = tm; }
            }
            return vec4<f32>(u.cap.xyz + oc + d * t1, 0.0);
        }
        before = past < 0.0;
        t0 = t1;
        t1 = t1 * 1.22 + 0.1;
    }
    return vec4<f32>(u.cap.xyz + oc + d * 1.0e4, 1.0e4);
}

struct VI {
    @location(0) pos: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) m0: vec4<f32>,
    @location(3) m1: vec4<f32>,
    @location(4) m2: vec4<f32>,
    @location(5) m3: vec4<f32>,
    @location(6) color: vec4<f32>,
    @location(7) p: vec4<f32>,
};
struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) w: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) p: vec4<f32>,
    @location(4) l: vec3<f32>,
    /// (the surface's normal in its own space: a fabric's pattern is laid on by it)
    @location(5) bn: vec3<f32>,
    /// (ambient occlusion baked into a body's vertex: 1 open, 0 closed in)
    @location(6) ao: f32,
    /// (facial hair: on skin, the stubble's density and the hair's colour; on a beard's shell, its
    /// density, layer and thickness; see core's SkinVert)
    @location(7) hair: vec4<f32>,
};

@vertex
fn vs(i: VI) -> VO {
    let m = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    // (lit, skin and metal parts: p.w narrows a cylinder toward its bottom; a limb tapering)
    var pos = i.pos;
    if (i.p.y < 0.5 || i.p.y > 5.5) {
        let k = 1.0 - i.p.w * (0.5 - pos.y);
        pos = vec3<f32>(pos.x * k, pos.y, pos.z * k);
    }
    let w = m * vec4<f32>(pos, 1.0);
    // (normals by the cofactor matrix: right for stretched spheres and mirrored reflections)
    let c0 = i.m0.xyz; let c1 = i.m1.xyz; let c2 = i.m2.xyz;
    let cof = mat3x3<f32>(cross(c1, c2), cross(c2, c0), cross(c0, c1));
    let det = dot(c0, cross(c1, c2));
    var o: VO;
    o.pos = u.vp * w;
    o.w = w.xyz;
    o.n = cof * i.nor * select(-1.0, 1.0, det >= 0.0);
    o.color = i.color;
    o.p = i.p;
    o.l = pos;
    o.bn = i.nor;
    o.ao = 1.0;
    o.hair = vec4<f32>(0.0);
    return o;
}

// the skinned bodies: each vertex follows up to four bones (their pose × their bind pose⁻¹)
@group(1) @binding(0) var<uniform> bones: array<mat4x4<f32>, 128>;
// (the fighter's slot its corrective shapes' activations come in: core's CORR_SLOT)
const CORR_SLOT: i32 = 24;
// (and the flesh's: core's FLESH_SLOT)
const FLESH_SLOT: i32 = 25;

struct SI {
    @location(0) pos: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) col: vec4<f32>,
    @location(3) bi: vec4<f32>,
    @location(4) bw: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) color: vec4<f32>,
    @location(10) p: vec4<f32>,
    @location(11) corr: vec4<f32>,
    @location(12) fold: vec4<f32>,
    @location(13) hair: vec4<f32>,
};

@vertex
fn vs_skin(i: SI) -> VO {
    let base = i32(i.p.w + 0.5);
    // (its corrective blend shape: its move in the bind pose, times how far the joint that drives
    // it is bent, sent in the fighter's corrective slot (CORR_SLOT))
    var act = bones[base + CORR_SLOT];
    let dr = i32(floor(i.corr.w + 0.5));
    var a = 0.0;
    if (dr >= 0 && dr < 16) { a = act[u32(dr) / 4u][u32(dr) % 4u]; }
    var p0 = i.pos + i.corr.xyz * a;
    // the flesh (its fold, see core's SkinVert; how far each bend is gone, its FLESH_SLOT and the
    // correctives' drivers): the bend's inside creased in, the flesh either side of the crease
    // rolled out against it, the fatter the more and the wider; then the fat jiggling, the belly's
    // and each thigh's, as much as it carries
    let fl = bones[base + FLESH_SLOT];
    let fat = i.fold.x;
    let fcode = i32(floor(i.fold.y + 0.5));
    var crease = 0.0;
    if (fcode > 0) {
        var a_in = 0.0;
        var a_out = 0.0;
        if (fcode == 1) { a_in = fl[0][0]; a_out = fl[0][1]; }
        else if (fcode == 2) { a_in = fl[0][2]; a_out = fl[0][3]; }
        else if (fcode == 3) { a_in = act[0][0]; }
        else if (fcode == 4) { a_in = act[0][1]; }
        else if (fcode == 5) { a_in = act[1][0]; }
        else if (fcode == 6) { a_in = act[1][1]; }
        else if (fcode == 7) { a_in = act[1][2]; }
        else if (fcode == 8) { a_in = act[1][3]; }
        let side = i.fold.w;
        let bent = select(a_out * max(-side, 0.0), a_in * max(side, 0.0), side >= 0.0);
        let z = i.fold.z;
        let cw = 0.012 + 0.012 * fat;
        crease = exp(-(z * z) / (cw * cw)) * bent;
        let rz = abs(z) - (0.028 + 0.03 * fat);
        let rw = 0.02 + 0.022 * fat;
        let roll = exp(-(rz * rz) / (rw * rw)) * bent * (0.003 + 0.026 * fat);
        p0 = p0 + i.nor * (roll - crease * (0.004 + 0.012 * fat));
    }
    if (fat > 0.001) {
        var wb = 0.0;
        var wl = 0.0;
        var wr = 0.0;
        let ids = array<f32, 4>(i.bi.x, i.bi.y, i.bi.z, i.bi.w);
        let ws = array<f32, 4>(i.bw.x, i.bw.y, i.bw.z, i.bw.w);
        for (var k = 0; k < 4; k++) {
            let b = i32(ids[k] + 0.5);
            if (b == 0 || b == 1 || b == 22) { wb += ws[k]; }
            else if (b == 3) { wl += ws[k]; }
            else if (b == 6) { wr += ws[k]; }
        }
        p0 = p0 + (fl[1].xyz * wb + fl[2].xyz * wl + fl[3].xyz * wr) * fat;
    }
    // dual-quaternion skinning: the bones' rotations blended as rotations (each bone's unit dual
    // quaternion, core's dual_quat; each taken the same way round as the first), so a joint turned
    // far keeps its volume; then the fighter's scale
    let b0 = bones[base + i32(i.bi.x + 0.5)];
    let b1 = bones[base + i32(i.bi.y + 0.5)];
    let b2 = bones[base + i32(i.bi.z + 0.5)];
    let b3 = bones[base + i32(i.bi.w + 0.5)];
    let s1 = select(-1.0, 1.0, dot(b0[0], b1[0]) >= 0.0);
    let s2 = select(-1.0, 1.0, dot(b0[0], b2[0]) >= 0.0);
    let s3 = select(-1.0, 1.0, dot(b0[0], b3[0]) >= 0.0);
    var qr = b0[0] * i.bw.x + b1[0] * (i.bw.y * s1) + b2[0] * (i.bw.z * s2) + b3[0] * (i.bw.w * s3);
    var qd = b0[1] * i.bw.x + b1[1] * (i.bw.y * s1) + b2[1] * (i.bw.z * s2) + b3[1] * (i.bw.w * s3);
    let ql = max(length(qr), 1e-6);
    qr = qr / ql;
    qd = qd / ql;
    let rotated = p0 + 2.0 * cross(qr.xyz, cross(qr.xyz, p0) + qr.w * p0);
    let moved = 2.0 * (qr.w * qd.xyz - qd.w * qr.xyz + cross(qr.xyz, qd.xyz));
    let lp = vec4<f32>((rotated + moved) * b0[2].x, 1.0);
    let ln = i.nor + 2.0 * cross(qr.xyz, cross(qr.xyz, i.nor) + qr.w * i.nor);
    let m = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    let w = m * lp;
    let c0 = i.m0.xyz; let c1 = i.m1.xyz; let c2 = i.m2.xyz;
    let cof = mat3x3<f32>(cross(c1, c2), cross(c2, c0), cross(c0, c1));
    let det = dot(c0, cross(c1, c2));
    var o: VO;
    o.pos = u.vp * w;
    o.w = w.xyz;
    o.n = cof * ln * select(-1.0, 1.0, det >= 0.0);
    o.color = vec4<f32>(i.col.rgb * i.color.rgb, 1.0);
    // (the vertex's material: cloth, skin, hair, shiny cloth, wool; its occlusion in the fraction)
    let code = floor(i.col.a + 0.001);
    o.ao = (1.0 - clamp((i.col.a - code) * 2.0, 0.0, 1.0)) * (1.0 - 0.45 * clamp(crease, 0.0, 1.0));
    var mode = 0.0;
    var spec = 0.06;
    if (code > 0.5 && code < 1.5) { mode = 6.0; spec = 0.4; }
    else if (code > 1.5 && code < 2.5) { mode = 8.0; spec = 0.5; }
    else if (code > 2.5 && code < 3.5) { spec = 0.45; }
    else if (code > 3.5 && code < 4.5) { spec = 0.08; }
    else if (code > 4.5 && code < 5.5) { spec = 0.12; }
    else if (code > 5.5 && code < 6.5) { spec = 0.04; }
    else if (code > 6.5) { spec = 0.07; }
    // (fabrics: mode 9, the fabric in p.w)
    if (code < 0.5 || code > 2.5) { mode = 9.0; }
    o.p = vec4<f32>(i.p.x, mode, spec, code);
    // (the bind pose's position and normal: the pattern stays on the cloth as it moves)
    o.l = i.pos;
    o.bn = i.nor;
    o.hair = i.hair;
    return o;
}

fn hash2(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p); let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash2(i), hash2(i + vec2<f32>(1.0, 0.0)), s.x), mix(hash2(i + vec2<f32>(0.0, 1.0)), hash2(i + vec2<f32>(1.0, 1.0)), s.x), s.y);
}
fn hsv(h: f32) -> vec3<f32> {
    return clamp(abs(fract(h + vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
}
fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}
fn finish(c: vec3<f32>) -> vec3<f32> {
    return pow(aces(c), vec3<f32>(1.0 / 2.2));
}
/// lines `width` wide every `period` along x: 1 on a line, anti-aliased with `fw`
fn lines(x: f32, period: f32, width: f32, fw: f32) -> f32 {
    let d = abs(fract(x / period + 0.5) - 0.5) * period;
    return 1.0 - smoothstep(width * 0.5, width * 0.5 + fw * 1.5, d);
}

const PI: f32 = 3.14159265;

/// the ambient light from above and below, by the way a surface faces
fn hemi(n: vec3<f32>) -> vec3<f32> {
    return mix(u.ground.rgb, u.sky.rgb, n.y * 0.5 + 0.5);
}

/// what a surface reflects in direction r, blurred by its roughness: the room's ground and sky,
/// a bright horizon, the key light (chrome is contrast: dark below the horizon, bright above)
fn envr(r: vec3<f32>, rough: f32) -> vec3<f32> {
    let b = rough * rough;
    let up = smoothstep(-0.04 - b * 0.6, 0.12 + b * 0.6, r.y);
    // (the room itself, as a reflection sees it: its walls and ceiling lit by the key light and
    // the lamps, about as bright as a grey wall under them)
    var lamps = vec3<f32>(0.0);
    for (var i = 0; i < 8; i++) {
        lamps += u.light_cols[i].rgb * u.light_cols[i].w;
    }
    let room = (u.key.rgb * 0.5 + lamps * 0.12 + hemi(r)) * 0.45;
    var e = mix(u.ground.rgb * 0.6 + room * 0.35, u.sky.rgb * 3.5 + u.fog.rgb * 1.5 + room + vec3<f32>(0.03), up);
    e += vec3<f32>(0.5) * exp(-abs(r.y - 0.14) * mix(30.0, 3.0, b)) * (1.0 - b * 0.8);
    let p = mix(30.0, 2.0, b);
    e += u.key.rgb * pow(max(dot(r, u.key_dir.xyz), 0.0), p) * 3.0 * (p + 2.0) / 32.0;
    return mix(e, hemi(r) * 1.2, b * 0.7);
}

/// the split-sum's scale and bias for the ambient's specular (Karis's fit)
fn env_brdf(f0: vec3<f32>, rough: f32, nv: f32) -> vec3<f32> {
    let r = rough * vec4<f32>(-1.0, -0.0275, -0.572, 0.022) + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

/// one light on a surface: Lambert (wrapped a little: soft light) and Cook-Torrance (GGX's
/// distribution, Smith's shadowing, Schlick's Fresnel); rad is the light's radiance (π folded in)
fn light(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, rad: vec3<f32>, diff: vec3<f32>, f0: vec3<f32>, a: f32, nv: f32, wrap: f32) -> vec3<f32> {
    let nlr = dot(n, l);
    let nl = max(nlr, 0.0);
    let wl = max((nlr + wrap) / (1.0 + wrap), 0.0);
    let h = normalize(l + v);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let a2 = a * a;
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let k = a * 0.5;
    let vis = 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k));
    return rad * ((vec3<f32>(1.0) - f) * diff * wl + d * vis * f * PI * nl);
}

/// a surface lit physically: its base colour, roughness, metalness, reflectance head-on (a
/// dielectric's), occlusion and how far its diffuse wraps; the key light, the point lights, the
/// ambient (diffuse from the sky and ground, specular from envr) shut out where it's occluded
fn pbr(w: vec3<f32>, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>, rough_in: f32, metal: f32, f0d: f32, ao: f32, wrap: f32) -> vec3<f32> {
    let rough = clamp(rough_in, 0.04, 1.0);
    let f0 = mix(vec3<f32>(f0d), albedo, metal);
    let diff = albedo * (1.0 - metal);
    // (lights are points: too sharp a highlight from one would sparkle)
    let a = max(rough, 0.12) * max(rough, 0.12);
    let nv = max(dot(n, v), 0.001);
    // (no shadow maps: the occlusion stands in for the small shadows under the direct light too)
    let dao = mix(1.0, ao, 0.6);
    var c = light(n, v, u.key_dir.xyz, u.key.rgb, diff, f0, a, nv, wrap) * dao;
    for (var i = 0; i < 8; i++) {
        let lc = u.light_cols[i];
        if (lc.w <= 0.0001) { continue; }
        let lp = u.lights[i];
        let d = lp.xyz - w;
        let r = max(lp.w, 0.001);
        let d2 = dot(d, d);
        if (d2 >= r * r) { continue; }
        let dist = sqrt(d2);
        let t = 1.0 - dist / r;
        let att = t * t * lc.w;
        c += light(n, v, d / max(dist, 0.0001), lc.rgb * att, diff, f0, a, nv, wrap) * dao;
    }
    let fe = env_brdf(f0, rough, nv);
    // (specular occlusion, Lagarde's: a crevice hides reflections too, more so the rougher)
    let so = clamp(pow(nv + ao, exp2(-16.0 * rough - 1.0)) - 1.0 + ao, 0.0, 1.0);
    c += diff * hemi(n) * (vec3<f32>(1.0) - fe) * ao;
    // (the room's lamps in the reflection too, blurred by the roughness: skip on very matte surfaces)
    let r = reflect(-v, n);
    var le = envr(r, rough);
    if (rough < 0.88 || metal > 0.05) {
        let pw = mix(90.0, 3.0, rough * rough);
        let pscale = (pw + 2.0) * 0.0625;
        for (var i = 0; i < 8; i++) {
            let lc = u.light_cols[i];
            if (lc.w <= 0.0001) { continue; }
            let lp = u.lights[i];
            let d = lp.xyz - w;
            let rad = max(lp.w * 3.0, 0.001);
            let d2 = dot(d, d);
            if (d2 >= rad * rad) { continue; }
            let dist = sqrt(d2);
            let rd = dot(r, d / max(dist, 0.0001));
            if (rd <= 0.0) { continue; }
            let fall = 1.0 - dist / rad;
            le += lc.rgb * lc.w * fall * fall * pow(rd, pw) * pscale;
        }
    }
    c += le * fe * so;
    return c;
}

/// one light on skin: its diffuse wrapping past the shadow's line further in red than in green
/// and blue (light scattered under the skin comes out round the edge, warm), and its highlight
/// two soft lobes, a broad one and a faint tighter one (skin's sheen: never a gloss)
fn skin_one(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, rad: vec3<f32>, albedo: vec3<f32>, nv: f32, pores: f32) -> vec3<f32> {
    let nlr = dot(n, l);
    // Natural subtle subsurface scatter without overly rosy/makeup-like red blush
    let wrap = vec3<f32>(0.34, 0.21, 0.16);
    let diff = max((vec3<f32>(nlr) + wrap) / (vec3<f32>(1.0) + wrap), vec3<f32>(0.0));
    let nl = max(nlr, 0.0);
    let h = normalize(l + v);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let f = 0.028 + 0.972 * pow(1.0 - vh, 5.0);
    var spec = 0.0;
    for (var k = 0; k < 2; k++) {
        let rough = select(0.72 + 0.12 * pores, 0.46 + 0.09 * pores, k == 1);
        let a = rough * rough;
        let a2 = a * a;
        let dd = nh * nh * (a2 - 1.0) + 1.0;
        let d = a2 / (PI * dd * dd);
        let kk = a * 0.5;
        let vis = 0.25 / ((nv * (1.0 - kk) + kk) * (nl * (1.0 - kk) + kk));
        spec += d * vis * f * PI * nl * select(0.85, 0.15, k == 1);
    }
    return rad * (albedo * diff * (1.0 - f) + vec3<f32>(spec * 0.48));
}

/// skin lit: the key light and the room's lights (skin_one), and the room round it, its
/// reflection faint and blurred (skin is matte); shut out where it's occluded
fn skin(w: vec3<f32>, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>, ao: f32, pores: f32) -> vec3<f32> {
    let nv = max(dot(n, v), 0.001);
    let dao = mix(1.0, ao, 0.6);
    var c = skin_one(n, v, u.key_dir.xyz, u.key.rgb, albedo, nv, pores) * dao;
    for (var i = 0; i < 8; i++) {
        let lc = u.light_cols[i];
        if (lc.w <= 0.0001) { continue; }
        let lp = u.lights[i];
        let d = lp.xyz - w;
        let r = max(lp.w, 0.001);
        let d2 = dot(d, d);
        if (d2 >= r * r) { continue; }
        let dist = sqrt(d2);
        let t = 1.0 - dist / r;
        c += skin_one(n, v, d / max(dist, 0.0001), lc.rgb * (t * t * lc.w), albedo, nv, pores) * dao;
    }
    let rough = 0.72;
    let fe = env_brdf(vec3<f32>(0.028), rough, nv);
    c += albedo * hemi(n) * (vec3<f32>(1.0) - fe) * ao;
    c += envr(reflect(-v, n), rough) * fe * 0.35 * ao;
    return c;
}

/// Fast analytic sphere occlusion with squared-distance early-out (no acos/atan/3x sqrt per pixel).
fn sphere_occ(p: vec3<f32>, n: vec3<f32>, s: vec4<f32>) -> f32 {
    if (s.w <= 0.0) { return 0.0; }
    let di = s.xyz - p;
    let d2 = dot(di, di);
    let r2 = s.w * s.w;
    if (d2 > r2 * 32.0) { return 0.0; }
    let inv_l = inverseSqrt(max(d2, 1e-6));
    let nl = dot(n, di * inv_l);
    let inv_h = min(s.w * inv_l, 0.99);
    let wrap = max((nl + inv_h) / (1.0 + inv_h), 0.0);
    return clamp(wrap * inv_h * inv_h, 0.0, 1.0);
}
/// the fighters' occlusion of a point (the floor under them, a wall behind)
fn fighters_ao(p: vec3<f32>, n: vec3<f32>) -> f32 {
    var ao = 1.0;
    for (var i = 0; i < 16; i++) {
        ao *= 1.0 - sphere_occ(p, n, u.occ[i]) * 0.9;
    }
    return ao;
}

/// a floor's height (its relief: boards' gaps, grout, holes, a concrete's pits), for its bumps
fn floor_h(q: vec2<f32>, variant: f32, fw: f32) -> f32 {
    if (variant < 0.5) {
        let row = floor(q.y / 0.3);
        let off = hash2(vec2<f32>(row, 3.0)) * 2.0;
        let gap = max(lines(q.y, 0.3, 0.012, fw), lines(q.x + off, 1.8, 0.012, fw));
        return -gap * 0.6 + sin(q.x * 18.0 + noise(q * vec2<f32>(1.5, 12.0)) * 6.0) * 0.02;
    } else if (variant < 1.5) {
        return -max(lines(q.x, 0.8, 0.03, fw), lines(q.y, 0.8, 0.03, fw)) * 0.5 + noise(q * 30.0) * 0.03;
    } else if (variant < 2.5) {
        return -max(lines(q.x, 0.6, 0.02, fw), lines(q.y, 0.6, 0.02, fw)) * 0.6;
    } else if (variant < 3.5) {
        return noise(q * 7.0) * 0.12 + noise(q * 31.0) * 0.06 - smoothstep(0.85, 0.95, noise(q * 13.0)) * 0.1;
    } else if (variant < 4.5) {
        return hash2(floor(q * 90.0)) * 0.08 + noise(q * 25.0) * 0.08;
    } else if (variant > 5.5) {
        // (canvas: its weave, and the give of the boards under it)
        return (sin(q.x * 300.0) * sin(q.y * 300.0)) * 0.02 * (1.0 - smoothstep(0.004, 0.01, fw)) + noise(q * 4.0) * 0.04;
    }
    return 0.0;
}
/// a wall's height (mortar set back, boards' joints, panels' bevels)
fn wall_h(a: vec2<f32>, variant: f32, fw: f32) -> f32 {
    if (variant > 0.5 && variant < 1.5) {
        let row = floor(a.y / 0.16);
        let bx = a.x / 0.42 + row * 0.5;
        let mortar = max(lines(a.y, 0.16, 0.014, fw), lines(bx * 0.42, 0.42, 0.014, fw));
        return -mortar * 0.6 + noise(a * 22.0) * 0.08;
    } else if (variant < 2.5) {
        return -lines(a.x, 0.22, 0.01, fw) * 0.5 + sin(a.y * 30.0 + noise(a * 4.0) * 5.0) * 0.01;
    } else if (variant < 3.5) {
        return noise(a * 30.0) * 0.04 + noise(a * 90.0) * 0.02;
    } else if (variant < 4.5) {
        let f = fract(a / 0.7);
        let edge = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
        return smoothstep(0.0, 0.08, edge) * 0.4 + noise(a * 60.0) * 0.05;
    }
    return 0.0;
}

fn fogged(c: vec3<f32>, dist: f32) -> vec3<f32> {
    return mix(c, u.fog.rgb, 1.0 - exp(-dist / max(u.fog.w, 1.0) * 1.2));
}

fn sky(d: vec3<f32>, variant: f32) -> vec3<f32> {
    let h = d.y;
    let t = u.ground.w;
    var c: vec3<f32>;
    if (variant > 2.5) {
        // a bright, slightly too perfect day: blue overhead, hazy at the horizon, soft clouds
        c = mix(vec3<f32>(0.62, 0.72, 0.85), vec3<f32>(0.16, 0.36, 0.78), smoothstep(-0.02, 0.45, h));
        let cl = noise(vec2<f32>(d.x * 4.0 + t * 0.004, h * 10.0)) * 0.7 + noise(vec2<f32>(d.x * 11.0, h * 26.0)) * 0.3;
        c = mix(c, vec3<f32>(0.92, 0.94, 0.97), smoothstep(0.55, 0.75, cl) * smoothstep(0.03, 0.15, h) * 0.85);
        let sd = max(dot(d, normalize(vec3<f32>(-0.6, 0.5, -1.0))), 0.0);
        c += vec3<f32>(1.0, 0.95, 0.85) * pow(sd, 60.0) * 0.6;
        return c;
    }
    if (variant < 0.5) {
        // dusk
        c = mix(vec3<f32>(1.0, 0.42, 0.18), vec3<f32>(0.42, 0.12, 0.3), smoothstep(-0.02, 0.22, h));
        c = mix(c, vec3<f32>(0.035, 0.03, 0.1), smoothstep(0.18, 0.6, h));
        let sd = max(dot(d, normalize(vec3<f32>(0.15, 0.05, -1.0))), 0.0);
        c += vec3<f32>(1.0, 0.65, 0.35) * pow(sd, 600.0) * 12.0 + vec3<f32>(1.0, 0.4, 0.2) * pow(sd, 10.0) * 0.5;
        let cl = noise(vec2<f32>(d.x * 7.0 + t * 0.01, h * 28.0));
        c = mix(c, vec3<f32>(0.22, 0.07, 0.13), smoothstep(0.55, 0.8, cl) * smoothstep(0.02, 0.12, h) * 0.7);
    } else {
        // night, the moon
        c = mix(vec3<f32>(0.018, 0.022, 0.055), vec3<f32>(0.002, 0.003, 0.012), smoothstep(-0.05, 0.4, h));
        // (the bedroom's moon sits in its window)
        let moon = select(vec3<f32>(-0.25, 0.3, -1.0), vec3<f32>(-0.1, 0.15, -1.0), variant > 1.5);
        let md = max(dot(d, normalize(moon)), 0.0);
        c += vec3<f32>(1.0, 0.95, 0.8) * smoothstep(0.5, 0.7, pow(md, 1500.0)) * 1.8 + vec3<f32>(0.3, 0.35, 0.6) * pow(md, 60.0) * 0.18;
    }
    let star = step(0.996, hash2(floor(d.xy * 420.0))) * smoothstep(0.15, 0.5, h);
    c += vec3<f32>(star) * (0.6 + 0.4 * sin(t * 3.0 + hash2(floor(d.xy * 420.0)) * 30.0));
    return c;
}

@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    return shade(i);
}
/// the solid things: while the picture goes through a pass after (depth of field, a cracked lens),
/// how far away each pixel is, in alpha (as d / (d + 4): 4 m a half), for it to read
@fragment
fn fs_opaque(i: VO) -> @location(0) vec4<f32> {
    let c = shade(i);
    if (u.bake.w > 0.5) {
        let d = length(u.eye.xyz - i.w);
        return vec4<f32>(c.rgb, d / (d + 4.0));
    }
    return c;
}

fn shade(i: VO) -> vec4<f32> {
    let mode = i.p.y;
    let variant = i.p.w;
    // (derivatives before any branching)
    let fq = fwidth(i.w.xz);
    let fwq = max(fq.x, fq.y);
    let fwa = max(length(fwidth(i.w.xy)), length(fwidth(i.w.zy)));
    let fwl = length(fwidth(i.l));
    // (how fast the normal turns across a pixel: a highlight on a curve finer than that is
    // widened rather than left to sparkle)
    let nfw = length(fwidth(i.n));
    let v = normalize(u.eye.xyz - i.w);
    let dist = length(u.eye.xyz - i.w);
    var n = normalize(i.n);
    if (dot(n, v) < 0.0) { n = -n; }

    if (mode > 3.5 && mode < 4.5) {
        let sk = sky(normalize(i.w - u.eye.xyz), variant);
        if (u.bake.x > 0.5) { return vec4<f32>(sk, 1.0e4); }
        return vec4<f32>(finish(sk), 1.0);
    }
    if (mode > 2.5 && mode < 3.5) {
        // a soft disc: glows (added) and shadows (blended)
        let k = 1.0 - clamp(length(i.l.xy) * 2.0, 0.0, 1.0);
        return vec4<f32>(pow(i.color.rgb, vec3<f32>(1.0 / 2.2)), i.color.a * k * k * (3.0 - 2.0 * k));
    }
    if (mode > 1.5 && mode < 2.5) {
        if (u.bake.x > 0.5) { return vec4<f32>(i.color.rgb, dist); }
        return vec4<f32>(finish(fogged(i.color.rgb, dist * 0.5)), i.color.a);
    }
    var albedo = i.color.rgb;
    var spec = i.p.z;
    var extra = vec3<f32>(0.0);
    // the surface's material maps: roughness (from the part's shininess unless a pattern says
    // otherwise), metalness, occlusion (baked, cavities, the fighters' bodies nearby)
    var rough = clamp(1.0 - sqrt(max(spec, 0.0)) * 0.85, 0.12, 0.95);
    var metallic = 0.0;
    var ao = i.ao;
    if (mode > 0.5 && mode < 1.5) {
        // floors, in world x and z
        let q = i.w.xz;
        // (relief: 3-sample forward differences instead of 5-sample central; skipped far away)
        let e = 0.004;
        let h0 = floor_h(q, variant, fwq);
        if (n.y > 0.5 && dist < 14.0) {
            let hx = floor_h(q + vec2<f32>(e, 0.0), variant, fwq) - h0;
            let hz = floor_h(q + vec2<f32>(0.0, e), variant, fwq) - h0;
            n = normalize(n + vec3<f32>(-hx, 0.0, -hz) * (0.012 / e));
        }
        ao *= clamp(1.0 + h0 * 0.8, 0.35, 1.0) * fighters_ao(i.w, n);
        if (variant < 0.5) {
            // varnished boards: glossy, the grain duller, the gaps raw
            rough = 0.32 + 0.25 * noise(q * vec2<f32>(2.0, 18.0)) + 0.5 * max(-h0, 0.0);
        } else if (variant < 1.5) {
            rough = 0.45 + 0.2 * noise(q * 3.0) + 0.4 * max(-h0, 0.0);
        } else if (variant < 2.5) {
            // the raised floor's steel tiles
            rough = 0.38 + 0.15 * noise(q * 9.0);
            metallic = 0.6;
        } else if (variant < 3.5) {
            // concrete: dry and rough, its stains wet and glossy
            rough = mix(0.88, 0.3, smoothstep(0.62, 0.8, noise(q * 0.35 + 9.0)));
        } else if (variant < 4.5) {
            rough = 1.0; // carpet
        } else if (variant > 5.5) {
            rough = 0.88; // canvas
        } else {
            rough = 0.06; // black glass
        }
        if (variant < 0.5) {
            // boards: rows along x, joints staggered
            let row = floor(q.y / 0.3);
            let off = hash2(vec2<f32>(row, 3.0)) * 2.0;
            let board = floor((q.x + off) / 1.8);
            let tint = 0.75 + 0.5 * hash2(vec2<f32>(row, board));
            let grain = 0.85 + 0.15 * sin(q.x * 18.0 + noise(q * vec2<f32>(1.5, 12.0)) * 6.0);
            let gap = max(lines(q.y, 0.3, 0.012, fwq), lines(q.x + off, 1.8, 0.012, fwq));
            albedo = albedo * tint * grain * (1.0 - 0.75 * gap);
        } else if (variant < 1.5) {
            let cell = floor(q / 0.8);
            albedo = albedo * (0.7 + 0.5 * hash2(cell)) * (1.0 - 0.7 * max(lines(q.x, 0.8, 0.03, fwq), lines(q.y, 0.8, 0.03, fwq)));
        } else if (variant < 2.5) {
            // raised floor tiles, some perforated
            let cell = floor(q / 0.6);
            let f = fract(q / 0.6);
            let holes = step(0.6, hash2(cell)) * step(0.55, fract(f.x * 8.0)) * step(0.55, fract(f.y * 8.0)) * step(0.08, f.x) * step(f.x, 0.92) * step(0.08, f.y) * step(f.y, 0.92);
            albedo = albedo * (0.9 + 0.2 * hash2(cell)) * (1.0 - 0.8 * max(lines(q.x, 0.6, 0.02, fwq), lines(q.y, 0.6, 0.02, fwq))) * (1.0 - 0.6 * holes);
        } else if (variant < 3.5) {
            let m = noise(q * 1.3) * 0.6 + noise(q * 7.0) * 0.4;
            let stain = smoothstep(0.62, 0.8, noise(q * 0.35 + 9.0));
            albedo = albedo * (0.75 + 0.45 * m) * (1.0 - 0.4 * stain) * (1.0 - 0.5 * max(lines(q.x, 3.0, 0.02, fwq), lines(q.y, 3.0, 0.02, fwq)));
            spec = spec * (0.5 + stain);
        } else if (variant < 4.5) {
            albedo = albedo * (0.8 + 0.35 * hash2(floor(q * 90.0))) * (0.9 + 0.2 * noise(q * 2.0));
        } else if (variant > 5.5) {
            // a ring's canvas: worn pale cloth, scuffed darker where they've fought, a centre mark
            let wear = noise(q * 1.7) * 0.6 + noise(q * 6.0) * 0.4;
            let scuff = smoothstep(0.55, 0.8, noise(q * 0.9 + 4.0)) * (1.0 - smoothstep(1.5, 3.2, length(q)));
            let mark = 1.0 - smoothstep(0.02, 0.02 + fwq * 1.5, abs(length(q) - 1.2));
            albedo = albedo * (0.9 + 0.12 * wear) * (1.0 - 0.25 * scuff);
            albedo = mix(albedo, vec3<f32>(0.1, 0.18, 0.6), mark * 0.7);
        } else {
            // black glass with an RGB grid
            let g = max(lines(q.x, 1.0, 0.02, fwq), lines(q.y, 1.0, 0.02, fwq));
            extra = hsv(q.x * 0.07 + q.y * 0.03 - u.ground.w * 0.1) * g * 0.6 * exp(-abs(q.y + 1.0) * 0.15);
        }
    } else if (mode > 4.5 && mode < 5.5) {
        // walls: their pattern in the plane they face
        var a: vec2<f32>;
        var tx: vec3<f32>;
        var ty: vec3<f32>;
        if (abs(n.z) > 0.5) { a = i.w.xy; tx = vec3<f32>(1.0, 0.0, 0.0); ty = vec3<f32>(0.0, 1.0, 0.0); }
        else if (abs(n.x) > 0.5) { a = i.w.zy; tx = vec3<f32>(0.0, 0.0, 1.0); ty = vec3<f32>(0.0, 1.0, 0.0); }
        else { a = i.w.xz; tx = vec3<f32>(1.0, 0.0, 0.0); ty = vec3<f32>(0.0, 0.0, 1.0); }
        let fw = fwa;
        let e = 0.004;
        let h0 = wall_h(a, variant, fw);
        if (dist < 14.0) {
            let hx = wall_h(a + vec2<f32>(e, 0.0), variant, fw) - h0;
            let hy = wall_h(a + vec2<f32>(0.0, e), variant, fw) - h0;
            n = normalize(n - (tx * hx + ty * hy) * (0.012 / e));
        }
        ao *= clamp(1.0 + h0 * 0.8, 0.4, 1.0) * fighters_ao(i.w, n);
        if (variant > 0.5 && variant < 1.5) { rough = 0.92; }
        else if (variant < 2.5) { rough = 0.55 + 0.2 * noise(a * vec2<f32>(4.0, 30.0)); }
        else if (variant < 3.5) { rough = 0.9; }
        else if (variant < 4.5) { rough = 1.0; }
        if (variant < 0.5) {
            // a town's lit windows
            if (abs(n.y) < 0.5) {
                let cell = floor(a / vec2<f32>(0.5, 0.6));
                let f = fract(a / vec2<f32>(0.5, 0.6));
                let win = step(0.25, f.x) * step(f.x, 0.75) * step(0.3, f.y) * step(f.y, 0.8);
                let on = step(0.62, hash2(cell + floor(i.w.z)));
                extra = vec3<f32>(1.0, 0.7, 0.35) * win * on * (0.7 + 0.6 * hash2(cell * 1.7));
            }
        } else if (variant < 1.5) {
            // brick
            let row = floor(a.y / 0.16);
            let bx = a.x / 0.42 + row * 0.5;
            let mortar = max(lines(a.y, 0.16, 0.014, fw), lines(bx * 0.42, 0.42, 0.014, fw));
            albedo = mix(albedo * (0.7 + 0.5 * hash2(vec2<f32>(floor(bx), row))) * (0.85 + 0.3 * noise(a * 9.0)), vec3<f32>(0.12, 0.11, 0.1), mortar);
        } else if (variant < 2.5) {
            let board = floor(a.x / 0.22);
            albedo = albedo * (0.8 + 0.35 * hash2(vec2<f32>(board, 1.0))) * (0.9 + 0.1 * sin(a.y * 30.0 + noise(a * 4.0) * 5.0)) * (1.0 - 0.6 * lines(a.x, 0.22, 0.01, fw));
        } else if (variant < 3.5) {
            albedo = albedo * (0.92 + 0.12 * noise(a * 3.0) + 0.05 * noise(a * 40.0));
        } else if (variant > 4.5) {
            // daytime office towers: a grid of dark glass in pale frames (on the sides; flat roofs)
            if (abs(n.y) < 0.5) {
                let f = fract(a / vec2<f32>(0.6, 0.75));
                let win = step(0.18, f.x) * step(f.x, 0.82) * step(0.22, f.y) * step(f.y, 0.85);
                let glass = mix(vec3<f32>(0.16, 0.22, 0.3), vec3<f32>(0.4, 0.5, 0.62), hash2(floor(a / vec2<f32>(0.6, 0.75))) * 0.5);
                albedo = mix(albedo, glass, win);
                spec = spec + win * 0.8;
                rough = mix(rough, 0.05, win);
            }
        } else {
            // acoustic panels
            let f = fract(a / 0.7);
            let edge = 1.0 - smoothstep(0.0, 0.08, min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y)));
            albedo = albedo * (1.0 + 0.4 * hash2(floor(a / 0.7))) * (1.0 - 0.6 * edge);
        }
    }
    var sheen = 0.0;
    if (mode > 8.5) {
        // fabric: its weave (faded out where it would be finer than a pixel), folds, mottling
        let code = i.p.w;
        let fine = 1.0 - smoothstep(0.004, 0.01, fwl);
        var weave = 0.0;
        var fleck = 0.0;
        if (fine > 0.005) {
            let an = pow(abs(normalize(i.bn)), vec3<f32>(4.0));
            let wsum = an.x + an.y + an.z + 1e-5;
            for (var ax = 0; ax < 3; ax++) {
                var uv: vec2<f32>;
                var wgt: f32;
                if (ax == 0) { uv = i.l.zy; wgt = an.x; } else if (ax == 1) { uv = i.l.xz; wgt = an.y; } else { uv = i.l.xy; wgt = an.z; }
                var f = 0.0;
                var fl = 0.0;
                if (code < 0.5) {
                    f = sin(uv.x * 620.0) * sin(uv.y * 620.0) * 0.6 + (noise(vec2<f32>(uv.x * 30.0, uv.y * 220.0)) - 0.5) * 0.7;
                } else if (code > 4.5 && code < 5.5) {
                    f = sin((uv.x * 2.2 + uv.y) * 420.0);
                    fl = step(0.9, hash2(floor(uv * vec2<f32>(320.0, 110.0))));
                } else if (code > 6.5) {
                    f = sin((uv.x + uv.y) * 520.0) * 0.8;
                } else if (code > 5.5) {
                    f = sin(uv.x * 520.0) * 0.75 + sin(uv.y * 900.0 + abs(sin(uv.x * 260.0)) * 3.0) * 0.25;
                } else if (code > 3.5) {
                    let band = select(-1.0, 1.0, fract(uv.x * 22.0) < 0.5);
                    f = sin((uv.x * band + uv.y) * 420.0) * 0.7;
                }
                weave += f * wgt;
                fleck += fl * wgt;
            }
            weave /= wsum;
            fleck /= wsum;
        }
        // (soft folds & subtle mottling — no harsh dark contour bands)
        let fold = noise(vec2<f32>(i.l.x * 13.0 + i.l.y * 4.0, i.l.z * 13.0 + i.l.y * 9.0)) * 0.65 + noise(vec2<f32>(i.l.y * 30.0, i.l.x * 22.0 + i.l.z * 22.0)) * 0.35;
        let mottle = noise(i.l.xy * 70.0 + i.l.zz * 50.0);
        var k = (0.95 + 0.10 * fold) * (0.97 + 0.06 * mottle) * (1.0 + 0.09 * weave * fine);
        if (code > 4.5 && code < 5.5) {
            // (denim fades where it's worn: the fronts of the thighs, the knees)
            let wear = smoothstep(0.45, 0.85, noise(vec2<f32>(i.l.y * 7.0, i.l.z * 7.0 + i.l.x * 3.0)));
            albedo = mix(albedo, albedo * 1.6 + vec3<f32>(0.04, 0.05, 0.08), wear * 0.4);
            albedo = mix(albedo, vec3<f32>(0.75, 0.76, 0.78), fleck * 0.10 * fine);
        }
        albedo = albedo * k;
        n = normalize(n + (vec3<f32>(noise(i.l.xy * 26.0), noise(i.l.yz * 26.0), noise(i.l.zx * 26.0)) - 0.5) * 0.11);
        // (each fabric's roughness; gentle weave micro-occlusion)
        if (code > 2.5 && code < 3.5) {
            sheen = 1.0; // (satin, nylon: a sheen along the cloth)
            rough = 0.34;
        } else if (code > 4.5 && code < 5.5) {
            rough = 0.82;
        } else if (code > 6.5) {
            rough = 0.78;
        } else {
            rough = 0.92;
        }
        ao *= 1.0 - 0.06 * max(-weave, 0.0) * fine;
    }
    var c: vec3<f32>;
    if (mode > 7.5 && mode < 8.5 && i.hair.w < -0.5) {
        // a beard's shell (shell texturing): each hair a ~1 mm cell of the skin under it, found from
        // this layer's height back down its normal; drawn on this layer if it grows this long. The
        // layer at the skin solid where the beard's dense, so the skin doesn't show through it
        let t = i.hair.y;
        let root = i.l - normalize(i.bn) * (t * i.hair.z);
        let cell = floor(root * 900.0);
        let h1 = fract(sin(dot(cell, vec3<f32>(127.1, 311.7, 74.7))) * 43758.5453);
        let h2 = fract(sin(dot(cell, vec3<f32>(269.5, 183.3, 246.1))) * 43758.5453);
        // (no layer forced solid: sparse follicles at low density let skin show naturally through
        // the upper cheek fade all the way down to 0% coverage, with zero hard triangle edge)
        let dens = clamp(i.hair.x, 0.0, 1.0);
        let grows = h1 < 0.82 * dens;
        let long = h2 * (0.35 + 0.75 * dens) + 0.14 * smoothstep(0.0, 0.35, dens) > t;
        if (!(grows && long)) {
            discard;
        }
        // lit as hair is (Marschner's lobes, as real-time hair approximates them): the colour a
        // beard shows is its fibres' after light has scattered between many of them, brighter and
        // more saturated than one fibre's (left out, hair reads black); its diffuse wrapping round;
        // light through it glowing when it's backlit; a white highlight off the fibres' surface and
        // a broader one tinted by them. Each hair its own tone, now and then a lighter or a grey one
        let h3 = fract(sin(dot(cell, vec3<f32>(419.2, 371.9, 168.3))) * 43758.5453);
        var fibre = albedo * (0.8 + 0.4 * h3);
        if (h3 > 0.94) { fibre = mix(fibre, vec3<f32>(0.32, 0.31, 0.3), 0.6); }
        let ms = pow(max(fibre, vec3<f32>(0.004)), vec3<f32>(0.72)) * (0.88 + 0.12 * t);
        let hao = mix(1.0, ao, 0.5);
        c = pbr(i.w, n, v, ms, 0.7, 0.0, 0.04, hao, 0.6);
        let l = u.key_dir.xyz;
        c += u.key.rgb * ms * pow(max(dot(-l, v), 0.0), 3.0) * 0.55 * (0.35 + 0.65 * t) * hao;
        let along = normalize(vec3<f32>(0.0, -1.0, 0.0) - n * -n.y + vec3<f32>(0.0001, 0.0, 0.0));
        let hk = normalize(l + v);
        let th1 = dot(along, hk) - 0.08;
        let th2 = dot(along, hk) + 0.12;
        c += u.key.rgb * (pow(sqrt(max(1.0 - th1 * th1, 0.0)), 70.0) * 0.22 + pow(sqrt(max(1.0 - th2 * th2, 0.0)), 18.0) * 0.3 * ms * 3.0) * hao * (0.4 + 0.6 * t);
        albedo = ms;
    } else if (mode > 7.5 && mode < 8.5) {
        // hair: fine multi-frequency strands down its fall, subtle strand micro-normal, and Kajiya-Kay sheen
        let ang = atan2(i.l.z, i.l.x);
        let streak = noise(vec2<f32>(ang * 64.0 + i.l.y * 4.0, i.l.y * 7.0)) * 0.55
            + noise(vec2<f32>(ang * 180.0, i.l.y * 14.0)) * 0.45;
        let hair_albedo = albedo * (0.58 + 0.68 * streak);
        let hair_n = normalize(n + vec3<f32>(streak - 0.5, 0.0, 0.5 - streak) * 0.14);
        c = pbr(i.w, hair_n, v, hair_albedo, 0.56, 0.0, 0.046, ao, 0.3);
        let along = normalize(vec3<f32>(0.0, 1.0, 0.0) - hair_n * hair_n.y + vec3<f32>(0.0001, 0.0, 0.0));
        let hk = normalize(u.key_dir.xyz + v);
        let th = dot(along, hk);
        let sheen = pow(sqrt(max(1.0 - th * th, 0.0)), 64.0);
        c += u.key.rgb * sheen * 0.44 * (hair_albedo + vec3<f32>(0.12)) * (0.65 + 0.65 * streak) * ao;
        albedo = hair_albedo;
    } else if (mode > 5.5 && mode < 6.5) {
        // skin: matte, with natural micro-texture and subtle warm subsurface scattering
        let pores = noise(i.l.xy * 260.0 + i.l.zz * 190.0);
        let skin_n = normalize(n + (vec3<f32>(noise(i.l.xy * 180.0), noise(i.l.yz * 180.0), noise(i.l.zx * 180.0)) - 0.5) * 0.06);
        if (i.hair.x > 0.002) {
            // stubble, the skin's own texture: a shadow of the hair's colour, and its follicles,
            // fine dots of it, the denser the more of them
            let f = noise(i.l.xy * 1500.0 + i.l.zz * 1100.0) * 0.6 + noise(i.l.yz * 2300.0 + i.l.xx * 900.0) * 0.4;
            let dots = smoothstep(0.52 - 0.12 * i.hair.x, 0.72, f);
            let k = clamp(i.hair.x * (0.3 + 0.7 * dots), 0.0, 1.0);
            albedo = mix(albedo, i.hair.yzw * 0.5, k * 0.85);
        }
        c = skin(i.w, skin_n, v, albedo, ao, pores);
    } else if (mode > 6.5 && mode < 7.5) {
        // metal: its colour is its reflection; finer polish the shinier, brushed and scuffed
        let brush = noise(vec2<f32>(i.l.x * 6.0 + i.l.z * 6.0, i.l.y * 160.0)) * 0.6 + noise(i.l.xy * 45.0 + i.l.zz * 30.0) * 0.4;
        let mrough = clamp(0.34 - spec * 0.13, 0.13, 0.45) * (0.8 + 0.4 * brush);
        c = pbr(i.w, n, v, albedo, sqrt(mrough * mrough + min(nfw * nfw * 0.5, 0.2)), 1.0, 0.04, ao, 0.0);
    } else {
        c = pbr(i.w, n, v, albedo, sqrt(rough * rough + min(nfw * nfw * 0.5, 0.2)), metallic, 0.04, ao, 0.25);
    }
    if (sheen > 0.0) {
        let along = normalize(vec3<f32>(0.0, 1.0, 0.0) - n * n.y + vec3<f32>(0.0001, 0.0, 0.0));
        let hk = normalize(u.key_dir.xyz + v);
        let th = dot(along, hk);
        c += u.key.rgb * pow(sqrt(max(1.0 - th * th, 0.0)), 24.0) * 0.35 * (albedo + vec3<f32>(0.2)) * ao;
    }
    if (mode > 8.5) {
        // (cloth's sheen: fibres catch light at grazing angles)
        c += albedo * hemi(n) * pow(1.0 - max(dot(n, v), 0.0), 4.0) * 0.35 * ao;
    }
    // (a hit's flash)
    c += albedo * u.key_dir.w;
    c += albedo * i.p.x + extra;
    if (u.bake.x > 0.5) {
        // (baking the world: its own light only, the stage and fog put on as it's drawn)
        return vec4<f32>(c, dist);
    }
    // the stage: the fighters in a wide pool of soft light, the room darker beyond it (u.stage)
    let fl = vec2<f32>(i.w.x - u.stage.x, i.w.z - u.stage.y);
    let pool = 1.0 - smoothstep(0.45, 1.0, length(fl) / max(u.stage.z, 0.1));
    c = c * mix(1.0 - 0.62 * u.stage.w, 1.0, pool) + albedo * vec3<f32>(1.0, 0.94, 0.86) * pool * (0.07 + 0.07 * max(n.y, 0.0));
    c = fogged(c, dist);
    var a = i.color.a;
    if (a < 1.0 && mode < 0.5) {
        // glass: more opaque at grazing angles
        a = mix(a, 0.85, pow(1.0 - max(dot(n, v), 0.0), 4.0));
    }
    return vec4<f32>(finish(c), a);
}

// the baked world, drawn behind everything as a skybox: a triangle over the whole screen, each
// pixel the world where its ray meets it (its depth too, so what's drawn after goes in front of
// it or behind it as it should), under the stage's pool of light and the fog
struct WO {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};
@vertex
fn vs_world(@builtin(vertex_index) k: u32) -> WO {
    let xy = vec2<f32>(f32((k << 1u) & 2u) * 2.0 - 1.0, f32(k & 2u) * 2.0 - 1.0);
    var o: WO;
    o.pos = vec4<f32>(xy, 1.0, 1.0);
    o.ndc = xy;
    return o;
}
struct WF {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn fs_world(i: WO) -> WF {
    let far = u.ivp * vec4<f32>(i.ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - u.eye.xyz);
    let h = world_trace(u.eye.xyz, d);
    let s = textureSampleLevel(world_cube, world_samp, normalize(h.xyz - u.cap.xyz), 0.0);
    var c = s.rgb * u.bake.y;
    var o: WF;
    o.depth = 0.99999;
    if (h.w < 5000.0 && s.a < 5000.0) {
        // (a hit's flash; the stage's pool, the room darker beyond it; the fog)
        c += c * u.key_dir.w * 0.8;
        let fl = vec2<f32>(h.x - u.stage.x, h.z - u.stage.y);
        let pool = 1.0 - smoothstep(0.45, 1.0, length(fl) / max(u.stage.z, 0.1));
        c = c * mix(1.0 - 0.62 * u.stage.w, 1.0, pool);
        c = fogged(c, length(h.xyz - u.eye.xyz));
        let cl = u.vp * vec4<f32>(h.xyz, 1.0);
        o.depth = clamp(cl.z / cl.w, 0.0, 0.99999);
    }
    o.color = vec4<f32>(finish(c), 1.0);
    return o;
}
"#;


/// The camera's lens after someone's been thrown into it: the frame (drawn first into a texture)
/// seen through a pane of shattered glass. Laminated glass breaks like a spider's web: cracks
/// running out from the hit, jagged, some to the edge of the picture, joined by rings that run
/// straight across from one to the next; each piece between them tilted a little its own way, so
/// what's behind it is shifted (its colours a little apart, as a prism does) and catches the light
/// its own amount; light scattered in the cracks themselves, bright lines with a dark rim; at the
/// hit, the glass crushed white and a hole. At first a flash, the cracks racing out, and
/// splinters flying.
const LENS_SHADER: &str = r#"
struct L {
    /// where it was hit (x from -aspect to aspect, y -1 bottom to 1 top), seconds since, pattern
    a: vec4<f32>,
    /// the aspect, a pixel in those units, the time
    b: vec4<f32>,
    /// depth of field: how far away it's sharp (m), the blur (pixels) for 1/distance off it by 1,
    /// the most blur (pixels)
    c: vec4<f32>,
};
@group(0) @binding(0) var<uniform> l: L;
@group(0) @binding(1) var frame_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

const TAU: f32 = 6.2831853;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_lens(@builtin(vertex_index) k: u32) -> VO {
    let xy = vec2<f32>(f32((k << 1u) & 2u) * 2.0 - 1.0, f32(k & 2u) * 2.0 - 1.0);
    var o: VO;
    o.pos = vec4<f32>(xy, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return o;
}

fn h1(x: f32) -> f32 {
    return fract(sin(x * 127.1 + l.a.w * 311.7) * 43758.5453);
}
fn h2(p: vec2<f32>) -> vec2<f32> {
    let q = vec2<f32>(dot(p, vec2<f32>(127.1, 311.7)), dot(p, vec2<f32>(269.5, 183.3))) + l.a.w * 57.3;
    return fract(sin(q) * 43758.5453);
}
fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = h2(i).x;
    let b = h2(i + vec2<f32>(1.0, 0.0)).x;
    let c = h2(i + vec2<f32>(0.0, 1.0)).x;
    let d = h2(i + vec2<f32>(1.0, 1.0)).x;
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
/// how far p is from the nearest edge between cells of a Voronoi pattern (the crushed glass), and
/// the cell's own random value
fn voronoi(p: vec2<f32>) -> vec2<f32> {
    let i = floor(p);
    let f = fract(p);
    var best = vec2<f32>(0.0);
    var d1 = 9.0;
    var mr = vec2<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let g = vec2<f32>(f32(x), f32(y));
            let r = g + h2(i + g) - f;
            let d = dot(r, r);
            if (d < d1) {
                d1 = d;
                mr = r;
                best = i + g;
            }
        }
    }
    var e = 9.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let g = vec2<f32>(f32(x), f32(y));
            let r = g + h2(floor(p) + g) - f;
            if (dot(r - mr, r - mr) > 1e-5) {
                e = min(e, dot(0.5 * (mr + r), normalize(r - mr)));
            }
        }
    }
    return vec2<f32>(e, h2(best).y);
}
/// the frame at uv, its colours split a little apart by `off` (in uv), as through a prism
fn seen(uv: vec2<f32>, off: vec2<f32>, split: f32) -> vec3<f32> {
    let r = textureSampleLevel(frame_tex, samp, clamp(uv + off * (1.0 + split), vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).r;
    let g = textureSampleLevel(frame_tex, samp, clamp(uv + off, vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).g;
    let b = textureSampleLevel(frame_tex, samp, clamp(uv + off * (1.0 - split), vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).b;
    return vec3<f32>(r, g, b);
}

/// how far away a pixel is, from its alpha (see the main shader's fs_opaque)
fn dist_of(a: f32) -> f32 {
    return 4.0 * a / max(1.0 - a, 1e-3);
}
/// how blurred something that far away is (its circle of confusion, in pixels)
fn coc(d: f32) -> f32 {
    return min(l.c.y * abs(1.0 / max(l.c.x, 0.05) - 1.0 / max(d, 0.05)), l.c.z);
}

/// Depth of field, as a camera lens opened wide gives it: what's nearer or farther than the focus
/// blurred, the more so the farther off it. Each pixel gathers the pixels round it, out along a
/// spiral as far as the most blur, taking each that's blurred enough to reach it (a sharp thing
/// behind isn't smeared over what's in front of it; a blurred thing in front spreads over it).
@fragment
fn fs_dof(i: VO) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(frame_tex));
    let px = 1.0 / dims;
    let c0 = textureSampleLevel(frame_tex, samp, i.uv, 0.0);
    let d0 = dist_of(c0.a);
    let size0 = coc(d0);
    var col = c0.rgb;
    var tot = 1.0;
    var radius = 0.7;
    var ang = 0.0;
    // (the spiral's steps spread so it reaches the most blur in about forty samples, however
    // large: at a retina screen's size, eighty, a pixel, was too many for the frame)
    let step = max(1.4, l.c.z * l.c.z / 80.0);
    for (var k = 0; k < 44; k++) {
        if (radius >= l.c.z) {
            break;
        }
        let tc = i.uv + vec2<f32>(cos(ang), sin(ang)) * px * radius;
        let sm = textureSampleLevel(frame_tex, samp, tc, 0.0);
        let ds = dist_of(sm.a);
        var ss = coc(ds);
        if (ds > d0) {
            ss = clamp(ss, 0.0, size0 * 2.0);
        }
        let m = smoothstep(radius - 0.5, radius + 0.5, ss);
        col += mix(col / tot, sm.rgb, m);
        tot += 1.0;
        radius += step / radius;
        ang += 2.39996323;
    }
    return vec4<f32>(col / tot, 1.0);
}

/// A frame as it is (a kept frame, put on screen).
@fragment
fn fs_copy(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(frame_tex, samp, i.uv, 0.0).rgb, 1.0);
}
/// A kept frame over the picture, l.c.w of it: a cross-fade from one shot to the next.
@fragment
fn fs_fade(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(frame_tex, samp, i.uv, 0.0).rgb, l.c.w);
}

/// Several octaves of noise: the wander of a crack, big swerves and fine zigzags.
fn fbm(p: vec2<f32>) -> f32 {
    var s = 0.0;
    var a = 0.5;
    var q = p;
    for (var k = 0; k < 4; k++) {
        s += a * vnoise(q);
        q = q * 2.03 + vec2<f32>(17.1, 9.4);
        a *= 0.5;
    }
    return s;
}
/// p, from the picture's units (x -aspect..aspect, y up) to the frame's uv
fn to_uv(d: vec2<f32>, asp: f32) -> vec2<f32> {
    return vec2<f32>(d.x / (2.0 * asp), -d.y * 0.5);
}

/// The lens, shattered, as a hit leaves real glass: from the point of impact a crushed, frosted
/// crater with a hole in it, a dense web of hairline cracks round that, then radial cracks running
/// out, jagged at every scale and forking as they go, joined by concentric cracks straight across
/// from one to the next, closer together near the hit. Each crack is a thin bright core (light
/// scattered in the break), a band where what's behind is refracted across it, doubled, its
/// colours split, and a dark rim; it glints where its face meets the light, and near the hit is
/// feathered with little hackle fractures. Every piece between shifts the picture its own way and
/// catches the light its own amount; glass dust lies round the hit, and the broken glass hazes the
/// light. At first a flash, the cracks racing out, and splinters flying.
@fragment
fn fs_lens(i: VO) -> @location(0) vec4<f32> {
    let asp = l.b.x;
    let px = l.b.y;
    let since = l.a.z;
    let p = vec2<f32>((i.uv.x * 2.0 - 1.0) * asp, 1.0 - i.uv.y * 2.0);
    let dv = p - l.a.xy;
    let r = max(length(dv), 1e-5);
    let th = atan2(dv.y, dv.x);
    let radial = dv / r;
    let tangent = vec2<f32>(-radial.y, radial.x);
    // (the cracks race out from the hit, slowing)
    let reach = 4.5 * (1.0 - exp(-since * 9.0));
    let fade_in = clamp(since / 0.05, 0.0, 1.0);
    // (where light comes from, to glint on the cracks facing it)
    let light = normalize(vec2<f32>(-0.55, 0.83));

    // ---- the radial cracks: N, unevenly spaced, each wandering and zigzagging as it runs out
    let n = 12.0 + floor(h1(1.0) * 7.0);
    var u = th / TAU + 0.5;
    u += 0.045 * sin(TAU * u * 2.0 + h1(2.0) * TAU) + 0.015 * sin(TAU * u * 3.0 + h1(3.0) * TAU);
    // (the big swerves smooth; the fine ones straight runs between sharp kinks, as glass breaks,
    // the same few pixels wide however far out)
    let wander = (fbm(vec2<f32>(r * 3.0, 0.0) + radial * 1.2) - 0.5) * 0.45;
    let seg = r * 45.0;
    let k0 = floor(seg);
    let zig = mix(vnoise(vec2<f32>(k0, th * 4.0)), vnoise(vec2<f32>(k0 + 1.0, th * 4.0)), seg - k0) - 0.5;
    let a = u * n + wander * min(r * 6.0, 1.0) + zig * px * 9.0 * n / (TAU * r);
    let sector = floor(a);
    let f = a - sector;
    let arc = TAU * r / n;
    let near_side = select(sector + 1.0, sector, f < 0.5);
    let ray_i = near_side - n * floor(near_side / n);
    let s_i = sector - n * floor(sector / n);
    let len_of = 0.35 + h1(ray_i * 7.0 + 3.0) * 2.6;
    // (each crack's distance and the way across it, the nearest kept: d, its normal, how deep)
    var d = 9.0;
    var nrm = tangent;
    var deep = 1.0;
    var id = ray_i;
    if (r < min(len_of, reach)) {
        d = min(f, 1.0 - f) * arc;
        deep = 1.0 - 0.6 * smoothstep(0.0, len_of, r);
    }
    // ---- forks: in some sectors a crack splits off a ray part way out and runs off at an angle
    let fork_at = 0.06 + h1(s_i * 3.7 + 11.0) * 0.5;
    if (h1(s_i * 5.3 + 12.0) < 0.65 && r > fork_at && r < reach) {
        let side = select(0.12, 0.88, h1(s_i * 2.9 + 13.0) < 0.5);
        let drift = (r - fork_at) * (0.8 + h1(s_i * 4.1 + 14.0) * 1.4) * select(1.0, -1.0, side > 0.5);
        let fpos = side + drift + (vnoise(vec2<f32>(r * 60.0, s_i)) - 0.5) * 0.05;
        let fork_len = 0.12 + h1(s_i * 6.1 + 15.0) * 0.5;
        if (fpos > 0.02 && fpos < 0.98 && r < fork_at + fork_len) {
            let df = abs(f - fpos) * arc;
            if (df < d) {
                d = df;
                nrm = tangent;
                deep = 0.55;
                id = s_i + 40.0;
            }
        }
    }
    // ---- the concentric cracks: straight across a sector from one ray to the next, closer near
    // the hit, not in every sector; and which piece of glass this is, between them
    let span = min(0.35 + h1(s_i * 7.0 + 3.0) * 2.6, 0.35 + h1(((s_i + 1.0) - n * floor((s_i + 1.0) / n)) * 7.0 + 3.0) * 2.6);
    let half = 0.5 * TAU / n;
    let local = (f - 0.5) * TAU / n;
    var ring = 0.0;
    var crushed = 0.0;
    for (var k = 0; k < 8; k++) {
        let kf = f32(k);
        let rk = select(0.04 * pow(1.65, kf), 0.065, k == 0) * (0.8 + 0.4 * h1(s_i * 13.0 + kf * 3.1));
        if (k > 0 && h1(s_i * 17.0 + kf * 5.7) < 0.35) {
            continue;
        }
        if (rk > span * 0.9 || rk > reach) {
            continue;
        }
        // (a little ragged, less so the farther out: the outer ones near enough straight across)
        let jag = ((vnoise(vec2<f32>(th * 40.0, kf * 3.0)) - 0.5) * 0.05 + (fbm(vec2<f32>(th * 6.0, kf * 7.0)) - 0.5) * 0.06) / (1.0 + kf * 0.6);
        let rc = rk * cos(half) / cos(local) * (1.0 + jag);
        let dr = abs(r - rc) * cos(local);
        if (dr < d) {
            d = dr;
            nrm = radial;
            deep = 0.8 - kf * 0.07;
            id = s_i * 9.0 + kf;
        }
        if (r > rc) {
            ring = kf + 1.0;
        }
        if (k == 0) {
            // (the crater: its own ragged edge, a little inside the first ring)
            let edge_r = rc * (0.75 + 0.35 * fbm(radial * 4.0 + 3.0));
            crushed = 1.0 - smoothstep(edge_r * 0.8, edge_r, r);
        }
    }
    // ---- the web of hairline cracks round the hit: fine, dense near it, thinning out
    let web_r = 0.16 + 0.1 * h1(21.0);
    var web = 0.0;
    if (r < web_r * 1.3 && r < reach) {
        let wp = vec2<f32>(log(r + 0.01) * 9.0, (th / TAU) * n * 2.0) + (fbm(p * 30.0) - 0.5) * 0.8;
        let vo = voronoi(wp);
        let dw = vo.x * r / 3.0;
        web = 1.0 - smoothstep(web_r * 0.5, web_r * 1.3, r);
        if (dw < d && h2(vec2<f32>(vo.y * 77.0, 5.0)).x < 0.7 * web + 0.2) {
            d = dw;
            nrm = normalize(tangent + radial * (vo.y - 0.5));
            deep = 0.35;
            id = 90.0 + vo.y * 50.0;
        }
    }
    // (glass the cracks haven't reached yet is still one piece)
    let cracked = 1.0 - smoothstep(reach * 0.85, reach, r);
    let piece = vec2<f32>(s_i, ring);
    let rnd = h2(piece * 1.37 + 0.5);

    // ---- each piece tilted: what's behind it shifted, most near the hit
    let tilt = (rnd - 0.5) * (0.008 + 0.035 * exp(-r * 4.0)) * cracked;
    var off = to_uv(tilt, asp);
    // (the crushed crater: tiny pieces, each its own way)
    var crumb = 9.0;
    var crumb_rnd = vec2<f32>(0.5);
    if (crushed > 0.0) {
        let vo = voronoi(p * 90.0 + (fbm(p * 12.0) - 0.5) * 2.0);
        crumb = vo.x / 90.0;
        crumb_rnd = h2(vec2<f32>(vo.y * 91.0, 3.0));
        off += to_uv((crumb_rnd - 0.5) * 0.025, asp) * crushed;
    }
    // ---- the crack itself: its core, the band refracting across it, its dark rim
    let hackle = 1.0 + 2.2 * smoothstep(0.72, 1.0, vnoise(vec2<f32>(r * 260.0, id * 3.1))) * exp(-r * 5.0);
    let band = px * (1.3 + 3.0 * exp(-r * 3.5)) * (0.6 + 0.6 * deep) * hackle;
    let t = d / band;
    let in_band = (1.0 - smoothstep(0.55, 1.0, t)) * fade_in * cracked;
    // (across the break the picture's displaced, a step one way then the other, its colours split)
    let across = to_uv(nrm * band * 1.6 * (0.5 - t), asp);
    var c = seen(i.uv, off, 0.2 + 0.05 * cracked);
    let refr = seen(i.uv, off + across, 2.5);
    c = mix(c, refr * 1.05, in_band * 0.75);
    // (the dark rim, light lost at the break's edge by total internal reflection)
    let rim = smoothstep(0.45, 0.9, t) * (1.0 - smoothstep(1.0, 2.4, t)) * fade_in * cracked;
    c *= 1.0 - rim * 0.4 * deep;
    // (the core: light scattered in the break, glinting where its face meets the light, a little
    // rainbow in it)
    // (at least a pixel wide, so the fainter cracks still show as hairlines)
    let core_w = max(px * 0.9, band * 0.3);
    let core = (1.0 - smoothstep(core_w * 0.35, core_w, d)) * fade_in * cracked;
    let facing = pow(abs(dot(nrm, light)), 3.0);
    // (glints in short bright runs, where the break's face catches the light)
    let glint = smoothstep(0.62, 0.9, vnoise(vec2<f32>(r * 45.0 + id * 1.7, id))) * facing;
    let hue = vnoise(vec2<f32>(r * 9.0, id * 2.3));
    let rainbow = 0.5 + 0.5 * cos(TAU * (hue + vec3<f32>(0.0, 0.33, 0.67)));
    let bright = 0.55 + 0.3 * deep + 0.9 * glint;
    c = mix(c, vec3<f32>(0.9, 0.93, 0.97) * bright + rainbow * 0.18 * glint, core * (0.6 + 0.3 * deep));

    // ---- each piece catches the light its own amount, a sheen sloping across it
    // (the slope a gentle gradient, the same size far out as near: not growing with the distance)
    let slope = clamp(dot(radial * min(r, 0.4) / 0.4, rnd - 0.5), -0.5, 0.5);
    let sheen = ((rnd.y - 0.4) * 0.05 + slope * 0.035) * cracked;
    c += vec3<f32>(sheen * 0.95, sheen, sheen * 1.08);

    // ---- the crushed crater: frosted white, blurred behind, its crumbs' edges bright
    if (crushed > 0.0) {
        var blur = vec3<f32>(0.0);
        for (var k = 0; k < 8; k++) {
            let ang = f32(k) / 8.0 * TAU;
            blur += seen(i.uv, off + vec2<f32>(cos(ang), sin(ang)) * 0.008, 0.5);
        }
        let frost = blur / 8.0 * 0.55 + vec3<f32>(0.36, 0.37, 0.4) + (crumb_rnd.x - 0.5) * 0.16;
        c = mix(c, frost, crushed * 0.9);
        let cl = (1.0 - smoothstep(0.0, px * 1.6, crumb)) * crushed;
        c = mix(c, vec3<f32>(0.96, 0.97, 1.0), cl * (0.45 + 0.4 * crumb_rnd.y));
    }
    // ---- the hole where it went through: dark, ragged, a bright broken edge round it
    let hole_r = 0.02 * (0.65 + 0.7 * fbm(radial * 3.0 + 7.0));
    let hole = 1.0 - smoothstep(hole_r - px, hole_r + px, r);
    let hole_edge = (1.0 - smoothstep(0.0, px * 2.5, abs(r - hole_r))) * (1.0 - hole);
    c = mix(c, c * 0.12, hole);
    c = mix(c, vec3<f32>(1.0), hole_edge * 0.85);

    // ---- glass dust round the hit: specks catching the light
    let cell = floor(p / (px * 3.0));
    let sp = h2(cell * 0.73 + 31.0);
    let dust_k = exp(-r * 6.0) * 0.9 + 0.03;
    if (sp.x > 1.0 - 0.02 * dust_k * cracked) {
        c = mix(c, vec3<f32>(1.0), 0.5 + 0.5 * sp.y);
    }
    // ---- the light scattered by the broken glass: a milky haze, strongest round the hit
    let lum = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    let haze = (0.05 + 0.18 * exp(-r * 3.0) + 0.12 * web) * cracked;
    c = mix(c, vec3<f32>(0.62, 0.65, 0.7) * (0.5 + lum), haze * 0.5);

    // ---- splinters flying off it, glinting, and the flash of it
    if (since < 0.6) {
        for (var k = 0; k < 28; k++) {
            let kf = f32(k);
            let ang = h1(kf * 3.3 + 40.0) * TAU;
            let spd = 0.8 + h1(kf * 5.1 + 41.0) * 3.2;
            let q = l.a.xy + vec2<f32>(cos(ang), sin(ang)) * spd * since - vec2<f32>(0.0, 2.5 * since * since);
            let size = px * (1.5 + h1(kf * 7.7 + 42.0) * 3.0);
            let s = 1.0 - smoothstep(size * 0.3, size, length(p - q));
            c = mix(c, vec3<f32>(1.0), s * (1.0 - since / 0.6));
        }
    }
    if (since < 0.3) {
        let k = 1.0 - since / 0.3;
        c = mix(c, vec3<f32>(1.0, 0.98, 0.95), k * k * (0.55 + 0.45 * exp(-r * 2.0)));
    }
    return vec4<f32>(c, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct Uniforms {
    vp: [f32; 16],
    eye: [f32; 4],
    env: Env,
    bake: [f32; 4],
    ivp: [f32; 16],
    cap: [f32; 4],
}

/// The baked world's cube: each face this many pixels across.
const WORLD_SIZE: u32 = 1024;
const WORLD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A cube face's view-projection from `c` (90° each way, depth 0 at `near`, 1 at `far`), laid out
/// as the cube is sampled: face k is +x, -x, +y, -y, +z, -z; across it `s`, down it `t`.
fn face_vp(k: usize, c: [f32; 3], near: f32, far: f32) -> [f32; 16] {
    // (the face's axis, and the directions its s and t run)
    let (ma, sc, tc): ([f32; 3], [f32; 3], [f32; 3]) = match k {
        0 => ([1., 0., 0.], [0., 0., -1.], [0., -1., 0.]),
        1 => ([-1., 0., 0.], [0., 0., 1.], [0., -1., 0.]),
        2 => ([0., 1., 0.], [1., 0., 0.], [0., 0., 1.]),
        3 => ([0., -1., 0.], [1., 0., 0.], [0., 0., -1.]),
        4 => ([0., 0., 1.], [1., 0., 0.], [0., -1., 0.]),
        _ => ([0., 0., -1.], [-1., 0., 0.], [0., -1., 0.]),
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b) = (far / (far - near), -far * near / (far - near));
    // (rows: x = s, y = -t (the top row is t = -1), z by depth, w the distance along the axis)
    let rows = [
        [sc[0], sc[1], sc[2], -dot(sc, c)],
        [-tc[0], -tc[1], -tc[2], dot(tc, c)],
        [ma[0] * a, ma[1] * a, ma[2] * a, -dot(ma, c) * a + b],
        [ma[0], ma[1], ma[2], -dot(ma, c)],
    ];
    let mut m = [0f32; 16];
    for (r, row) in rows.iter().enumerate() {
        for (col, v) in row.iter().enumerate() {
            m[col * 4 + r] = *v;
        }
    }
    m
}

/// The baked world on the GPU (its cube bound in the main bind group): a view of each face to bake into, the bake's depth,
/// uniforms and bind group, the pipelines baking and drawing it, the world's parts, and which
/// world is in it (the scene's world_key; 0 none yet).
struct World {
    faces: Vec<wgpu::TextureView>,
    depth: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    bake_pipeline: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    parts: wgpu::Buffer,
    capacity: usize,
    key: u32,
}

fn bytes_of<T: Copy>(v: &[T]) -> &[u8] {
    // (T is a #[repr(C)] struct of f32s here: no padding, any bit pattern valid)
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

/// The meshes, one after another in one vertex buffer: (position, normal) per vertex.
/// Cube and quad are 1 across, the sphere and cylinder 1 across and 1 tall, all centred.
fn meshes() -> (Vec<[f32; 6]>, [(u32, u32); MESHES]) {
    let mut v: Vec<[f32; 6]> = Vec::new();
    let mut ranges = [(0u32, 0u32); MESHES];
    // cube
    let start = v.len();
    for n in [[1.0f32, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let (a, b) = if n[0] != 0.0 { ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]) } else if n[1] != 0.0 { ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]) } else { ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]) };
        let corner = |s: f32, t: f32| [0.5 * (n[0] + s * a[0] + t * b[0]), 0.5 * (n[1] + s * a[1] + t * b[1]), 0.5 * (n[2] + s * a[2] + t * b[2]), n[0], n[1], n[2]];
        for (s, t) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            v.push(corner(s, t));
        }
    }
    ranges[0] = (start as u32, (v.len() - start) as u32);
    // sphere (10x18 = 360 tris, silky smooth with per-pixel PBR normals, 46% fewer verts than 14x24)
    let start = v.len();
    let (lat, lon) = (10, 18);
    let pt = |i: usize, j: usize| {
        let th = i as f32 / lat as f32 * std::f32::consts::PI;
        let ph = j as f32 / lon as f32 * std::f32::consts::TAU;
        let n = [th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin()];
        [n[0] * 0.5, n[1] * 0.5, n[2] * 0.5, n[0], n[1], n[2]]
    };
    for i in 0..lat {
        for j in 0..lon {
            let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
            v.extend([a, b, c, a, c, d]);
        }
    }
    ranges[1] = (start as u32, (v.len() - start) as u32);
    // quad, in x and y, facing +z
    let start = v.len();
    for (s, t) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
        v.push([s, t, 0.0, 0.0, 0.0, 1.0]);
    }
    ranges[2] = (start as u32, (v.len() - start) as u32);
    // cylinder, standing on y, with caps (16 segments: smooth with per-pixel normals, 33% fewer verts)
    let start = v.len();
    let seg = 16;
    for j in 0..seg {
        let a0 = j as f32 / seg as f32 * std::f32::consts::TAU;
        let a1 = (j + 1) as f32 / seg as f32 * std::f32::consts::TAU;
        let (c0, s0, c1, s1) = (a0.cos(), a0.sin(), a1.cos(), a1.sin());
        let side = |c: f32, s: f32, y: f32| [c * 0.5, y, s * 0.5, c, 0.0, s];
        v.extend([side(c0, s0, -0.5), side(c1, s1, -0.5), side(c1, s1, 0.5), side(c0, s0, -0.5), side(c1, s1, 0.5), side(c0, s0, 0.5)]);
        for (y, ny) in [(0.5f32, 1.0f32), (-0.5, -1.0)] {
            v.extend([[0.0, y, 0.0, 0.0, ny, 0.0], [c0 * 0.5, y, s0 * 0.5, 0.0, ny, 0.0], [c1 * 0.5, y, s1 * 0.5, 0.0, ny, 0.0]]);
        }
    }
    ranges[3] = (start as u32, (v.len() - start) as u32);
    (v, ranges)
}

struct Targets {
    size: (u32, u32),
    color: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    /// the frame, drawn here first while the lens is cracked, and the lens pass's bind group
    /// reading it
    frame: wgpu::TextureView,
    lens_group: wgpu::BindGroup,
    /// a second, for two passes after (depth of field, then the lens), and the group reading it
    frame2: wgpu::TextureView,
    lens_group2: wgpu::BindGroup,
    /// a shot's last frame, kept to cross-fade from, and the group reading it
    held: wgpu::TextureView,
    held_group: wgpu::BindGroup,
}

/// The cracked lens's pass: drawn over the whole picture, reading the frame.
struct Lens {
    pipeline: wgpu::RenderPipeline,
    dof_pipeline: wgpu::RenderPipeline,
    /// a kept frame put on screen as it is, and over the picture (a cross-fade)
    copy_pipeline: wgpu::RenderPipeline,
    fade_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

/// The fight and the GPU state that draws it.
#[wasm_bindgen]
pub struct Arena {
    game: Game,
    /// the baked world, the skybox (none where the GPU can't bake one: the room drawn as it is)
    world: Option<World>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipelines: [wgpu::RenderPipeline; 3],
    /// the skinned bodies: their pipeline, the bones' buffer and bind group, each fighter's body
    /// on the GPU (its look's key, vertices, triangles), and their draws' instances
    skin_pipeline: wgpu::RenderPipeline,
    bones: wgpu::Buffer,
    bones_group: wgpu::BindGroup,
    skin_gpu: [Option<(u64, wgpu::Buffer, wgpu::Buffer, u32)>; MAX_FIGHTERS],
    /// each fighter's simulated cloth: its vertex and index buffers (rewritten every frame), their
    /// sizes, the triangles' count this frame
    cloth_gpu: [Option<(wgpu::Buffer, wgpu::Buffer, usize, usize, u32)>; MAX_FIGHTERS],
    skin_instances: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    mesh_ranges: [(u32, u32); MESHES],
    instances: wgpu::Buffer,
    capacity: usize,
    samples: u32,
    targets: Option<Targets>,
    lens: Lens,
    backend: &'static str,
    dpr: f32,
    problem: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

/// The skinned draws a frame: each fighter's body and cloth, each drawn and reflected.
const SKIN_DRAWS: usize = 4 * MAX_FIGHTERS;
/// The bones the shader's array holds (BONE_TOTAL of them used; a round size).
const BONES_IN_SHADER: usize = 128;
const _: () = assert!(BONE_TOTAL <= BONES_IN_SHADER);
// (the shader's CORR_SLOT)
const _: () = assert!(gitjourney_core::fighter::CORR_SLOT == 24 && gitjourney_core::fighter::FLESH_SLOT == 25);

fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("parts"),
        size: (capacity * std::mem::size_of::<Part>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Before an arena's made: whether it's for a phone or a slow GPU (no multisampling, and the
/// scene drawn lite: see `Arena::set_lite`). The page decides (www/fighter.js).
#[wasm_bindgen]
pub fn set_low_power(on: bool) {
    LOW_POWER.store(on, std::sync::atomic::Ordering::Relaxed);
}
static LOW_POWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets up wgpu on `canvas` (WebGPU, else WebGL2) and returns an Arena.
#[wasm_bindgen]
pub async fn create_arena(canvas: web_sys::HtmlCanvasElement) -> Result<Arena, JsValue> {
    let (width, height) = (canvas.width().max(1), canvas.height().max(1));
    let instance = wgpu::util::new_instance_with_webgpu_detection(&wgpu::InstanceDescriptor { backends: wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL, ..Default::default() }).await;
    let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).map_err(js_err)?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter: false, compatible_surface: Some(&surface) })
        .await
        .ok_or_else(|| JsValue::from_str("no WebGPU or WebGL2 adapter in this browser"))?;
    let backend = match adapter.get_info().backend {
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        wgpu::Backend::Gl => "WebGL2",
        _ => "GPU",
    };
    let (device, queue) = adapter
        .request_device(
            &wgpu::DeviceDescriptor {
                label: Some("gitFighter"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        )
        .await
        .map_err(js_err)?;
    let problem = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    {
        let p = problem.clone();
        device.on_uncaptured_error(Box::new(move |e| {
            let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_none() {
                *p = Some(format!("GPU error: {e}"));
            }
        }));
        let p = problem.clone();
        device.set_device_lost_callback(move |reason, message| {
            *p.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("GPU device lost ({reason:?}): {message}"));
        });
    }
    let caps = surface.get_capabilities(&adapter);
    // (a non-sRGB target: the shader does its own gamma)
    let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) { wgpu::CompositeAlphaMode::Opaque } else { caps.alpha_modes[0] };
    let config = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format, width, height, present_mode: wgpu::PresentMode::Fifo, desired_maximum_frame_latency: 2, alpha_mode, view_formats: vec![] };
    surface.configure(&device, &config);
    let depth_format = wgpu::TextureFormat::Depth24Plus;
    let samples = {
        let ok = |f: wgpu::TextureFormat| adapter.get_texture_format_features(f).flags.sample_count_supported(4);
        if ok(format) && ok(depth_format) && !LOW_POWER.load(std::sync::atomic::Ordering::Relaxed) { 4 } else { 1 }
    };

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("gitFighter"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
    let uniforms = device.create_buffer(&wgpu::BufferDescriptor { label: Some("uniforms"), size: std::mem::size_of::<Uniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("uniforms"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::Cube, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
        ],
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("world"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
    let cube_tex = |size: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages, label: &str| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let cube_view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::Cube), ..Default::default() });
    // (a stand-in cube while there's no world baked, and while baking one: a pass can't read what
    // it draws into)
    let blank = cube_view(&cube_tex(1, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::TEXTURE_BINDING, "no world"));
    let group = |buf: &wgpu::Buffer, cube: &wgpu::TextureView, label: &str| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(cube) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        })
    };
    // Reverted baked cubemap skybox: draw the real 3D room geometry directly every frame.
    let _ = adapter;
    let world_tex: Option<wgpu::Texture> = None;
    let bind_group = group(&uniforms, world_tex.as_ref().map(cube_view).as_ref().unwrap_or(&blank), "uniforms");
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("gitFighter"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
    let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    let part_attrs = wgpu::vertex_attr_array![2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4];
    let pipeline_for = |blend: Option<wgpu::BlendState>, depth_write: bool, label: &str, format: wgpu::TextureFormat, samples: u32, fs: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout { array_stride: 24, step_mode: wgpu::VertexStepMode::Vertex, attributes: &vertex_attrs },
                    wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Part>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &part_attrs },
                ],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: depth_format, depth_write_enabled: depth_write, depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: Default::default() }),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            // (the see-through and glowing things leave alpha alone: the solid things' distances)
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: if blend.is_some() { wgpu::ColorWrites::COLOR } else { wgpu::ColorWrites::ALL } })] }),
            multiview: None,
            cache: None,
        })
    };
    let pipeline = |blend: Option<wgpu::BlendState>, depth_write: bool, label: &str| pipeline_for(blend, depth_write, label, format, samples, if blend.is_some() { "fs" } else { "fs_opaque" });
    let additive = wgpu::BlendState {
        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
    };
    let pipelines = [pipeline(None, true, "opaque"), pipeline(Some(wgpu::BlendState::ALPHA_BLENDING), false, "blended"), pipeline(Some(additive), false, "glows")];
    // the skinned bodies' pipeline: bones in a second bind group
    let bones = device.create_buffer(&wgpu::BufferDescriptor { label: Some("bones"), size: (BONES_IN_SHADER * 64) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let bones_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bones"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        }],
    });
    let bones_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("bones"), layout: &bones_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: bones.as_entire_binding() }] });
    let skin_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("skin"), bind_group_layouts: &[&layout, &bones_layout], push_constant_ranges: &[] });
    let skin_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 11 => Float32x4, 12 => Float32x4, 13 => Float32x4];
    let skin_part_attrs = wgpu::vertex_attr_array![5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4];
    let skin_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("skin"),
        layout: Some(&skin_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_skin"),
            compilation_options: Default::default(),
            buffers: &[
                wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<SkinVert>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &skin_attrs },
                wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Part>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &skin_part_attrs },
            ],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState { format: depth_format, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::LessEqual, stencil: Default::default(), bias: Default::default() }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_opaque"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
        multiview: None,
        cache: None,
    });
    let skin_instances = instance_buffer(&device, SKIN_DRAWS);
    let (verts, mesh_ranges) = meshes();
    let vertices = device.create_buffer(&wgpu::BufferDescriptor { label: Some("meshes"), size: (verts.len() * 24) as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    queue.write_buffer(&vertices, 0, bytes_of(&verts));
    let capacity = 4096;
    let instances = instance_buffer(&device, capacity);
    // the baked world: its cube, the bake's own uniforms (the stand-in cube bound), the pipelines
    // baking it (no multisampling, into the half-float cube) and drawing it (the skybox)
    let world = world_tex.map(|tex| {
        let faces = (0..6)
            .map(|k| tex.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2), base_array_layer: k, array_layer_count: Some(1), ..Default::default() }))
            .collect();
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("world depth"),
                size: wgpu::Extent3d { width: WORLD_SIZE, height: WORLD_SIZE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: depth_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let bake_uniforms = device.create_buffer(&wgpu::BufferDescriptor { label: Some("world uniforms"), size: std::mem::size_of::<Uniforms>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("world"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_world"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState { format: depth_format, depth_write_enabled: true, depth_compare: wgpu::CompareFunction::Always, stencil: Default::default(), bias: Default::default() }),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_world"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None,
            cache: None,
        });
        World {
            faces,
            depth,
            bind_group: group(&bake_uniforms, &blank, "world uniforms"),
            uniforms: bake_uniforms,
            bake_pipeline: pipeline_for(None, true, "world bake", WORLD_FORMAT, 1, "fs"),
            sky_pipeline,
            parts: instance_buffer(&device, 1024),
            capacity: 1024,
            key: 0,
        }
    });
    let lens = {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("lens"), source: wgpu::ShaderSource::Wgsl(LENS_SHADER.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lens"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lens"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let post = |label: &str, fs: &str, blend: Option<wgpu::BlendState>| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_lens"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None,
            cache: None,
        });
        let dof_pipeline = post("depth of field", "fs_dof", None);
        let copy_pipeline = post("copy", "fs_copy", None);
        let fade_pipeline = post("cross-fade", "fs_fade", Some(wgpu::BlendState::ALPHA_BLENDING));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lens"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_lens"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_lens"), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor { label: Some("lens"), size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("lens"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Lens { pipeline, dof_pipeline, copy_pipeline, fade_pipeline, layout, uniforms, sampler }
    };
    let mut game = Game::new();
    game.scene.bake_world = world.is_some();
    Ok(Arena { game, world, surface, device, queue, config, pipelines, skin_pipeline, bones, bones_group, skin_gpu: Default::default(), cloth_gpu: Default::default(), skin_instances, uniforms, bind_group, vertices, mesh_ranges, instances, capacity, samples, targets: None, lens, backend, dpr: 1.0, problem })
}

#[wasm_bindgen]
impl Arena {
    pub fn backend(&self) -> String {
        self.backend.to_string()
    }
    /// A lost device or a GPU error, once there has been one.
    pub fn gpu_problem(&self) -> Option<String> {
        self.problem.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// The canvas's size in device pixels, and the device pixel ratio.
    pub fn resize(&mut self, width: u32, height: u32, dpr: f32) {
        self.dpr = dpr.max(0.5);
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != (self.config.width, self.config.height) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Forgets the history (another repository).
    pub fn reset(&mut self) {
        let (room, speed) = (self.game.room, self.game.speed);
        self.game = Game::new();
        self.game.room = room;
        self.game.speed = speed;
        self.game.scene.bake_world = self.world.is_some();
    }
    /// A commit, oldest first: its subject, whether it was rebased (older than the commit before it),
    /// `paths` separated by '\n', `actions` one per path (0 added, 1 modified, 2 removed).
    pub fn add_commit(&mut self, ts: f64, author: &str, msg: &str, rebased: bool, paths: &str, actions: &[u8]) {
        let changes: Vec<(&str, u8)> = paths.split('\n').zip(actions.iter().copied().chain(std::iter::repeat(1))).collect();
        self.game.add_commit_full(ts, author, msg, rebased, &changes);
    }
    pub fn commit_count(&self) -> u32 {
        self.game.hist.len() as u32
    }
    /// The whole history is in.
    pub fn set_done(&mut self, done: bool) {
        self.game.set_done(done);
    }
    /// The leaderboard so far: "name\tcommits" lines, most first.
    pub fn roster(&self, limit: u32) -> String {
        self.game.hist.roster(limit as usize).iter().map(|(n, c)| format!("{n}\t{c}")).collect::<Vec<_>>().join("\n")
    }
    pub fn start(&mut self, p1: &str, p2: &str) -> bool {
        self.game.start(p1, p2)
    }
    pub fn stop(&mut self) {
        self.game.stop();
    }
    /// Whether a contributor fights as the elite endoskeleton here (an AI or a bot near the top).
    pub fn is_elite(&self, name: &str) -> bool {
        self.game.look_of(name, 0).elite
    }
    /// The fights found in the history so far, one a line: index, first striker, the other, start
    /// and end (Unix seconds), exchanges, each side's hits, commits it spans, its files ('|'-separated).
    pub fn fights(&mut self) -> String {
        let n = self.game.fights().len();
        let mut out = String::with_capacity(n * 80);
        for (i, e) in self.game.episodes.iter().enumerate() {
            let files: Vec<&str> = e.files.iter().map(|&(p, _)| self.game.hist_path(p)).collect();
            out.push_str(&format!(
                "{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                self.game.hist.author(e.a), self.game.hist.author(e.b), e.start, e.end, e.exchanges, e.hits[0], e.hits[1], e.until - e.from, files.join("|")
            ));
        }
        out
    }
    /// Replays fight `i` (an index from `fights()`).
    pub fn start_fight(&mut self, i: u32) -> bool {
        self.game.start_episode(i as usize)
    }
    /// The arena's battles in the history: one a line, tab-separated: index, the cast (`|`
    /// between them, most involved first), how many took part in all, start, end (unix seconds),
    /// exchanges, each of the cast's hits (`|`), commits in its stretch, the files most fought over
    /// (`|`).
    pub fn battles(&mut self) -> String {
        let n = self.game.battles().len();
        let mut out = String::with_capacity(n * 100);
        for (i, b) in self.game.battles.iter().enumerate() {
            let cast: Vec<&str> = b.cast.iter().map(|&a| self.game.hist.author(a)).collect();
            let hits: Vec<String> = b.hits.iter().map(|h| h.to_string()).collect();
            let files: Vec<&str> = b.files.iter().map(|&(p, _)| self.game.hist_path(p)).collect();
            out.push_str(&format!("{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", cast.join("|"), b.authors, b.start, b.end, b.exchanges, hits.join("|"), b.until - b.from, files.join("|")));
        }
        out
    }
    /// Replays battle `i` (an index from `battles()`) in the arena.
    pub fn start_battle(&mut self, i: u32) -> bool {
        self.game.start_battle(i as usize)
    }
    /// The fighters in the fight now (their names, one a line): two, or the arena's cast.
    pub fn cast(&self) -> String {
        self.game.fight().map(|f| f.fighters.iter().map(|&a| self.game.hist.author(a)).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }
    /// Shows two players in the arena before their fight: each contributor's own fighter.
    pub fn preview(&mut self, p1: &str, p2: &str) {
        self.game.preview(p1, p2);
    }
    pub fn set_playing(&mut self, on: bool) {
        if on && self.game.at_final_end() {
            self.game.seek(0);
        }
        self.game.playing = on;
    }
    pub fn playing(&self) -> bool {
        self.game.playing
    }
    pub fn seek(&mut self, i: u32) {
        self.game.seek(i as usize);
    }
    /// To `s` seconds into move `i` (a best moment's picture).
    pub fn seek_at(&mut self, i: u32, s: f64) {
        self.game.seek_at(i as usize, s);
    }
    /// A best moment replaying, moves `from` to `to` (the lens cracks only by a throw in it, and
    /// is whole once it's over); `to` below `from`: none.
    /// The pre-fight intro playing (the camera circling the two as they square up), or not.
    pub fn set_intro(&mut self, on: bool) {
        if on && !self.game.intro {
            self.game.intro_t = 0.0;
        }
        self.game.intro = on;
    }
    /// When the intro's wide shot begins (seconds in): the page's tale of the tape comes in then.
    pub fn intro_wide() -> f32 {
        gitjourney_core::fighter::INTRO_WIDE
    }
    pub fn set_replay(&mut self, from: u32, to: u32) {
        self.game.replay = (to >= from).then_some((from as usize, to as usize));
    }
    /// To the end of the fight as it's come in (back from a best moment).
    pub fn seek_end(&mut self) {
        self.game.seek_end();
    }
    /// How fast the fight plays: 1, or slower for a best moment's slow motion.
    pub fn set_speed(&mut self, speed: f64) {
        self.game.speed = speed.clamp(0.1, 1.0);
    }
    /// The fight's best moments, to see again in slow motion, as JSON (see Game::highlights).
    pub fn highlights(&self, n: u32) -> String {
        self.game.highlights(n as usize)
    }
    /// Sets `name`'s body on MakeHuman's sliders, in place of their own (made again at once if
    /// they're on show): age in years (25 to 90), then gender (0 female, 1 male), muscle, weight
    /// and height (0..1, 0.5 average), and the ethnic mix's shares (African, Asian, Caucasian).
    #[allow(clippy::too_many_arguments)]
    pub fn set_body_shape(&mut self, name: &str, age: f32, gender: f32, muscle: f32, weight: f32, height: f32, african: f32, asian: f32, caucasian: f32) {
        let shape = gitjourney_core::fighter::BodyShape { age, gender, muscle, weight, height, african, asian, caucasian, face: 0 };
        self.game.set_body_shape(name, Some(shape));
    }
    /// Makes `name`'s body for slot `k` ahead of their fight (see Game::prepare_body).
    pub fn prepare_body(&mut self, name: &str, k: usize) {
        self.game.prepare_body(name, k);
    }
    /// Gives `name` their own body back.
    pub fn clear_body_shape(&mut self, name: &str) {
        self.game.set_body_shape(name, None);
    }
    /// `name`'s body on MakeHuman's sliders, as JSON: { age, gender, muscle, weight, height,
    /// african, asian, caucasian }.
    pub fn body_shape(&self, name: &str) -> String {
        let b = self.game.look_of(name, 0).body;
        format!(
            r#"{{"age":{},"gender":{},"muscle":{},"weight":{},"height":{},"african":{},"asian":{},"caucasian":{}}}"#,
            b.age, b.gender, b.muscle, b.weight, b.height, b.african, b.asian, b.caucasian
        )
    }
    /// Drawn lite (a phone, a slow GPU): no depth of field, two of the room's lamps, no reflection
    /// of the fighters in the floor. The page turns it on when frames are slow.
    pub fn set_lite(&mut self, on: bool) {
        self.game.scene.lite = on;
    }
    pub fn lite(&self) -> bool {
        self.game.scene.lite
    }
    /// The room: an index into `rooms()`.
    pub fn set_room(&mut self, i: u32) {
        self.game.room = (i as usize).min(ROOMS.len() - 1);
    }
    pub fn rooms(&self) -> String {
        ROOMS.join("\n")
    }
    /// Turns the camera by a drag of `dx` CSS pixels; `reset_view` puts it back.
    pub fn orbit(&mut self, dx: f32) {
        self.game.orbit(dx);
    }
    pub fn reset_view(&mut self) {
        self.game.reset_view();
    }

    /// The moment, for the page's HUD: [move index, moves, seconds into it, its length, kind (0
    /// round, 1 charge, 2 punch, 3 kick, 4 sweep, 5 special, 6 super, 7 final, 8 rebase, 9 force
    /// push, 10 revert, 11 undo, 12 hotfix, 13 fumble), who moves, files
    /// overwritten, damage, blocked, K.O., perfect, the round, winner (-1 a draw), decided by (1 rounds, 2 health left, 0 points),
    /// commit index (-1 none), ts, over, waiting, then the state as shown: hp ×2, score ×2,
    /// meter ×2, rounds ×2, round, commits ×2; … 66: a squash throw's landing (see below)].
    pub fn hud(&self) -> Vec<f64> {
        Self::hud_array(self.game.hud())
    }
    /// Move `i`'s HUD (the same layout), as it stands once it has landed: the whole fight can be
    /// read ahead of time, for the commentary (www/fighter-commentary.js).
    pub fn move_hud(&self, i: u32) -> Vec<f64> {
        Self::hud_array(self.game.hud_at(i as usize))
    }
    /// A moment's HUD, as the array the page reads (see hud).
    fn hud_array(h: Hud<'_>) -> Vec<f64> {
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        let mut o = Vec::with_capacity(32);
        match h.mv {
            Some(m) => o.extend([
                h.index as f64, h.count as f64, h.s, m.dur(), m.kind as u8 as f64, m.w as f64, m.n as f64, m.dmg as f64, b(m.block), b(m.ko), b(m.perfect), m.round as f64, m.winner as f64, if m.by_rounds { 1.0 } else if m.by_health { 2.0 } else { 0.0 },
                if m.commit == u32::MAX { -1.0 } else { m.commit as f64 }, m.ts,
            ]),
            None => o.extend([0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, -1.0, 0.0, -1.0, f64::NAN]),
        }
        o.extend([b(h.over), b(h.waiting)]);
        let s = h.st;
        o.extend([s.hp[0] as f64, s.hp[1] as f64, s.score[0] as f64, s.score[1] as f64, s.meter[0] as f64, s.meter[1] as f64, s.rounds[0] as f64, s.rounds[1] as f64, s.round as f64, s.commits[0] as f64, s.commits[1] as f64]);
        // (then the move's heal (negative: a fumble's cost), its place in a combo, and how a blocked
        // blow was got out of the way of: 1 ducked, 2 jumped)
        o.extend([h.mv.map_or(0.0, |m| m.heal as f64), h.mv.map_or(1.0, |m| m.combo as f64), h.mv.map_or(0.0, |m| m.evade as f64)]);
        // (then the files each holds, and the most they've held this round: their health)
        o.extend([s.held[0] as f64, s.held[1] as f64, s.peak[0] as f64, s.peak[1] as f64]);
        // (then the arena's (36 on): how many fight, then each one's health, files held and the
        // most held, whether they're out, eliminations, commits, score; then the move's target)
        o.push(s.n as f64);
        for k in 0..MAX_FIGHTERS {
            o.extend([s.hp[k] as f64, s.held[k] as f64, s.peak[k] as f64, if s.out[k] { 1.0 } else { 0.0 }, s.rounds[k] as f64, s.commits[k] as f64, s.score[k] as f64]);
        }
        o.push(h.mv.map_or(1.0, |m| m.t as f64));
        // (66: a squash throw that lands: 0 none, 1 into the wall, 2 into the floor, 3 at the camera)
        o.push(match h.toss {
            None => 0.0,
            Some(Toss::Wall) => 1.0,
            Some(Toss::Ground) => 2.0,
            Some(Toss::Camera) => 3.0,
        });
        o
    }
    /// Each fighter's numbers for the end card, in git's terms, as JSON: [{commits, overwrites, …}, {…}].
    pub fn final_stats(&self) -> String {
        let Some(f) = self.game.fight() else { return "[]".into() };
        let one = |s: &gitjourney_core::fighter::Stats| {
            format!(
                r#"{{"commits":{},"overwrites":{},"files":{},"deleted":{},"wipeOuts":{},"held":{},"stake":{},"editWar":{},"fastestReply":{},"bestStreak":{},"forcePushes":{},"rebases":{},"reverts":{},"undos":{},"hotfixes":{},"typoFixes":{}}}"#,
                s.commits, s.overwrites, s.files, s.deleted, s.wipe_outs, s.held, s.stake, s.edit_war, s.fastest_reply, s.best_streak, s.force_pushes, s.rebases, s.reverts, s.undos, s.hotfixes, s.typo_fixes
            )
        };
        format!("[{}]", f.stats().iter().map(one).collect::<Vec<_>>().join(","))
    }
    /// Each fighter's background as the fight began, as JSON: [{commits, total, days, firstTs,
    /// lastTs, atTs, rank, authors, added, area, file}, …] (times in seconds, null if none).
    pub fn backgrounds(&self) -> String {
        let num = |v: f64| if v.is_finite() { format!("{v}") } else { "null".into() };
        let text = |v: &str| format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""));
        let one = |b: &gitjourney_core::fighter::Background| {
            format!(
                r#"{{"commits":{},"total":{},"days":{},"firstTs":{},"lastTs":{},"atTs":{},"rank":{},"authors":{},"added":{},"area":{},"file":{}}}"#,
                b.commits, b.total, b.days, num(b.first_ts), num(b.last_ts), num(b.at_ts), b.rank, b.authors, b.added, text(&b.area), text(&b.file)
            )
        };
        format!("[{}]", self.game.backgrounds().iter().map(one).collect::<Vec<_>>().join(","))
    }
    /// Move `i`'s overwritten files (the first few), '\n'-separated.
    pub fn move_files(&self, i: u32) -> String {
        let Some(f) = self.game.fight() else { return String::new() };
        f.moves.get(i as usize).map(|m| m.files.iter().map(|&p| self.game.hist_path(p)).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }
    /// The damage number: [x, y] in CSS pixels, its age (0..1; above 1, none), the damage.
    pub fn damage(&self) -> Vec<f32> {
        let d = self.game.scene.dmg;
        let (w, h) = (self.config.width as f32 / self.dpr, self.config.height as f32 / self.dpr);
        vec![(d[0] * 0.5 + 0.5) * w, (0.5 - d[1] * 0.5) * h, d[2], d[3]]
    }
    pub fn part_count(&self) -> u32 {
        self.game.scene.parts.len() as u32
    }

    /// Advances `dt` real seconds and draws.
    pub fn frame(&mut self, dt: f32) -> Result<(), JsValue> {
        self.game.advance(dt as f64);
        let asp = self.config.width as f32 / self.config.height.max(1) as f32;
        self.game.build(asp);
        let scene = &self.game.scene;
        let cap = [WORLD_AT[0], WORLD_AT[1], WORLD_AT[2], 1.0];
        // the world, baked again when it changes (another room): each face of the cube drawn from
        // WORLD_AT, in the room's own light (no fighters, no flash, no stage: those go on as it's
        // drawn), a pass and a submit a face (each its own uniforms)
        let sky = match self.world.as_mut() {
            Some(w) if scene.world_key != 0 => {
                if w.key != scene.world_key {
                    if scene.world.len() > w.capacity {
                        w.capacity = scene.world.len().next_power_of_two();
                        w.parts = instance_buffer(&self.device, w.capacity);
                    }
                    if !scene.world.is_empty() {
                        self.queue.write_buffer(&w.parts, 0, bytes_of(&scene.world));
                    }
                    let mut env = scene.world_env;
                    env.occ = [[0.0; 4]; 16];
                    env.stage = [0.0; 4];
                    env.key_dir[3] = 0.0;
                    let fog = env.fog;
                    for (k, face) in w.faces.iter().enumerate() {
                        let u = Uniforms { vp: face_vp(k, WORLD_AT, 0.05, 2000.0), eye: cap, env, bake: [1.0, 1.0, 0.0, 0.0], ivp: [0.0; 16], cap };
                        self.queue.write_buffer(&w.uniforms, 0, bytes_of(&[u]));
                        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("world bake") });
                        {
                            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                label: Some("world bake"),
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: face,
                                    resolve_target: None,
                                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: fog[0] as f64, g: fog[1] as f64, b: fog[2] as f64, a: 1.0e4 }), store: wgpu::StoreOp::Store },
                                })],
                                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                    view: &w.depth,
                                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                                    stencil_ops: None,
                                }),
                                timestamp_writes: None,
                                occlusion_query_set: None,
                            });
                            pass.set_pipeline(&w.bake_pipeline);
                            pass.set_bind_group(0, &w.bind_group, &[]);
                            pass.set_vertex_buffer(0, self.vertices.slice(..));
                            pass.set_vertex_buffer(1, w.parts.slice(..));
                            for (mesh, &(first, count)) in scene.world_ranges.iter().enumerate() {
                                if count > 0 {
                                    let (v0, vn) = self.mesh_ranges[mesh];
                                    pass.draw(v0..v0 + vn, first..first + count);
                                }
                            }
                        }
                        self.queue.submit(Some(encoder.finish()));
                    }
                    w.key = scene.world_key;
                }
                Some(&w.sky_pipeline)
            }
            _ => None,
        };
        let u = Uniforms { vp: scene.vp, eye: [scene.eye[0], scene.eye[1], scene.eye[2], 1.0], env: scene.env, bake: [0.0, scene.world_gain, if sky.is_some() { 1.0 } else { 0.0 }, if scene.lens[3] > 0.0 || scene.dof[1] > 0.0 { 1.0 } else { 0.0 }], ivp: invert(&scene.vp), cap };
        self.queue.write_buffer(&self.uniforms, 0, bytes_of(&[u]));
        if scene.parts.len() > self.capacity {
            self.capacity = scene.parts.len().next_power_of_two();
            std::mem::replace(&mut self.instances, instance_buffer(&self.device, self.capacity)).destroy();
        }
        if !scene.parts.is_empty() {
            self.queue.write_buffer(&self.instances, 0, bytes_of(&scene.parts));
        }
        // the skinned bodies: each fighter's uploaded when their look changes; the bones and the
        // draws every frame
        for k in 0..MAX_FIGHTERS {
            match &scene.skin_meshes[k] {
                // (a body's buffers, when it's gone or made again, destroyed: not left for the
                // garbage collector, which may be a long time coming)
                None => {
                    if let Some(g) = self.skin_gpu[k].take() {
                        g.1.destroy();
                        g.2.destroy();
                    }
                }
                Some(mesh) if self.skin_gpu[k].as_ref().map(|g| g.0) != Some(mesh.key) => {
                    if let Some(g) = self.skin_gpu[k].take() {
                        g.1.destroy();
                        g.2.destroy();
                    }
                    let vb = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("body"), size: (mesh.verts.len() * std::mem::size_of::<SkinVert>()).max(4) as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    self.queue.write_buffer(&vb, 0, bytes_of(&mesh.verts));
                    let ib = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("body triangles"), size: ((mesh.indices.len() * 4 + 3) & !3).max(4) as u64, usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                    self.queue.write_buffer(&ib, 0, bytes_of(&mesh.indices));
                    self.skin_gpu[k] = Some((mesh.key, vb, ib, mesh.indices.len() as u32));
                }
                _ => {}
            }
        }
        for k in 0..MAX_FIGHTERS {
            let (verts, idx) = &scene.cloth[k];
            if idx.is_empty() {
                if let Some(c) = self.cloth_gpu[k].as_mut() {
                    c.4 = 0;
                }
                continue;
            }
            let need = (verts.len(), idx.len());
            if self.cloth_gpu[k].as_ref().is_none_or(|c| c.2 < need.0 || c.3 < need.1) {
                let vb = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("cloth"), size: (need.0 * 2 * std::mem::size_of::<SkinVert>()) as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                let ib = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("cloth triangles"), size: (need.1 * 2 * 4) as u64, usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                if let Some(old) = self.cloth_gpu[k].replace((vb, ib, need.0 * 2, need.1 * 2, 0)) {
                    old.0.destroy();
                    old.1.destroy();
                }
            }
            let c = self.cloth_gpu[k].as_mut().expect("made above");
            self.queue.write_buffer(&c.0, 0, bytes_of(verts));
            self.queue.write_buffer(&c.1, 0, bytes_of(idx));
            c.4 = idx.len() as u32;
        }
        if scene.bones.len() >= BONE_TOTAL {
            self.queue.write_buffer(&self.bones, 0, bytes_of(&scene.bones[..BONE_TOTAL]));
        }
        let mut skin_parts = [Part { m: [0.0; 16], color: [0.0; 4], p: [0.0; 4] }; SKIN_DRAWS];
        let skin_n = scene.skins.len().min(SKIN_DRAWS);
        for j in 0..skin_n {
            skin_parts[j] = scene.skins[j].1;
        }
        if skin_n > 0 {
            self.queue.write_buffer(&self.skin_instances, 0, bytes_of(&skin_parts[..skin_n]));
        }
        let size = (self.config.width, self.config.height);
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            let tex = |format: wgpu::TextureFormat, label: &str| {
                self.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: self.samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let color = (self.samples > 1).then(|| tex(self.config.format, "msaa"));
            let frame_tex = |label: &str| {
                self.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: self.config.format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            let reading = |v: &wgpu::TextureView| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("post"),
                    layout: &self.lens.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: self.lens.uniforms.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(v) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.lens.sampler) },
                    ],
                })
            };
            let (frame, frame2) = (frame_tex("frame"), frame_tex("frame, again"));
            let (lens_group, lens_group2) = (reading(&frame), reading(&frame2));
            let held = frame_tex("kept frame");
            let held_group = reading(&held);
            self.targets = Some(Targets { size, color, depth: tex(wgpu::TextureFormat::Depth24Plus, "depth"), frame, lens_group, frame2, lens_group2, held, held_group });
        }
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                match self.surface.get_current_texture() {
                    Ok(f) => f,
                    Err(e) => {
                        *self.problem.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("the drawing surface was lost: {e}"));
                        return Ok(());
                    }
                }
            }
            Err(e) => return Err(js_err(e)),
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let targets = self.targets.as_ref().expect("made above");
        let fog = scene.env.fog;
        // (the clear colour through the shader's tone curve, roughly)
        let clear = |c: f32| (c.max(0.0) as f64).powf(1.0 / 2.2) * 0.8;
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        // (the lens cracked: the frame drawn into a texture first, then seen through the glass)
        // (and an instant replay's depth of field: first, if both)
        let cracked = scene.lens[3] > 0.0;
        let dof = scene.dof[1] > 0.0;
        // (a cross-fade: this frame kept, a shot's last, drawn into the kept frame and from there to
        // the screen; or a kept frame faded out over this one)
        let keep = scene.fade[1] > 0.0;
        let fade = scene.fade[0] > 0.0;
        if cracked || dof || fade {
            let l = scene.lens;
            let asp = size.0 as f32 / size.1.max(1) as f32;
            // (the blur in pixels as the scene gives it for 1080 high, for the picture as it is)
            let k = size.1 as f32 / 1080.0;
            let d = scene.dof;
            let u: [f32; 12] = [l[0], l[1], l[2], l[3], asp, 2.0 / size.1.max(1) as f32, scene.time, 0.0, d[0], d[1] * k, (d[2] * k).max(1.0), scene.fade[0].clamp(0.0, 1.0)];
            self.queue.write_buffer(&self.lens.uniforms, 0, bytes_of(&u));
        }
        let fin = if keep { &targets.held } else { &view };
        let out = if cracked || dof { &targets.frame } else { fin };
        {
            let (view_, resolve) = match &targets.color {
                Some(ms) => (ms, Some(out)),
                None => (out, None),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("arena"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: view_,
                    resolve_target: resolve,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: clear(fog[0]), g: clear(fog[1]), b: clear(fog[2]), a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.bind_group, &[]);
            if let Some(sky) = sky {
                // (the baked world first, behind it all)
                pass.set_pipeline(sky);
                pass.draw(0..3, 0..1);
            }
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.set_vertex_buffer(1, self.instances.slice(..));
            for (k, pipeline) in self.pipelines.iter().enumerate() {
                pass.set_pipeline(pipeline);
                // (blended: the floor and the flat things first, as they lie under the rest)
                let order: [usize; MESHES] = if k == 1 { [2, 0, 1, 3] } else { [0, 1, 2, 3] };
                for mesh in order {
                    let (first, count) = scene.ranges[k][mesh];
                    if count == 0 {
                        continue;
                    }
                    let (v0, vn) = self.mesh_ranges[mesh];
                    pass.draw(v0..v0 + vn, first..first + count);
                }
                if k == 0 && skin_n > 0 {
                    // (the skinned bodies, among the opaque things)
                    pass.set_pipeline(&self.skin_pipeline);
                    pass.set_bind_group(1, &self.bones_group, &[]);
                    pass.set_vertex_buffer(1, self.skin_instances.slice(..));
                    for (j, (slot, _)) in scene.skins.iter().take(SKIN_DRAWS).enumerate() {
                        let buffers = if *slot < MAX_FIGHTERS {
                            self.skin_gpu[*slot].as_ref().map(|g| (&g.1, &g.2, g.3))
                        } else {
                            self.cloth_gpu[*slot - MAX_FIGHTERS].as_ref().map(|g| (&g.0, &g.1, g.4))
                        };
                        if let Some((vb, ib, n)) = buffers {
                            if n > 0 {
                                pass.set_vertex_buffer(0, vb.slice(..));
                                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                                pass.draw_indexed(0..n, 0, j as u32..j as u32 + 1);
                            }
                        }
                    }
                    pass.set_vertex_buffer(0, self.vertices.slice(..));
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                }
            }
        }
        let mut post = |pipeline: &wgpu::RenderPipeline, from: &wgpu::BindGroup, to: &wgpu::TextureView, label: &str| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: to, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, from, &[]);
            pass.draw(0..3, 0..1);
        };
        if dof {
            post(&self.lens.dof_pipeline, &targets.lens_group, if cracked { &targets.frame2 } else { fin }, "depth of field");
        }
        if cracked {
            post(&self.lens.pipeline, if dof { &targets.lens_group2 } else { &targets.lens_group }, fin, "lens");
        }
        if keep {
            post(&self.lens.copy_pipeline, &targets.held_group, &view, "kept frame");
        }
        if fade && !keep {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cross-fade"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.lens.fade_pipeline);
            pass.set_bind_group(0, &targets.held_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}

/// Whether a contributor (by git name) is an AI or a bot: it fights as a robot.
/// MakeHuman's baked body (www/fighter-body.bin, see scripts/bake_makehuman.py): the human
/// fighters are made from it from now on (their bodies made again as they're next drawn).
#[wasm_bindgen]
pub fn set_human_base(bytes: &[u8]) -> Result<(), JsValue> {
    gitjourney_core::fighter::set_human_base(bytes).map_err(|e| JsValue::from_str(&e))
}

/// The announcer saying `text`, as mono samples at `voice_rate()` (made here, the same everywhere).
#[wasm_bindgen]
pub fn speak(text: &str) -> Vec<f32> {
    gitjourney_core::voice::speak(text)
}

/// A crowd cheering, `secs` long, the same for the same `seed`, at `voice_rate()`.
#[wasm_bindgen]
pub fn crowd(secs: f32, seed: u32) -> Vec<f32> {
    gitjourney_core::voice::crowd(secs, seed)
}

/// The voice's and the crowd's samples a second.
#[wasm_bindgen]
pub fn voice_rate() -> f32 {
    gitjourney_core::voice::RATE
}

#[wasm_bindgen]
pub fn is_bot(name: &str) -> bool {
    gitjourney_core::fighter::is_bot(name)
}

/// Whether a contributor is an "Agent …": they fight in a black suit and sunglasses.
#[wasm_bindgen]
pub fn is_agent(name: &str) -> bool {
    gitjourney_core::fighter::is_agent(name)
}

/// (Kind is in the HUD as its number; this keeps the numbering checked at compile time.)
const _: () = assert!(Kind::Final as u8 == 7 && Kind::Fumble as u8 == 13);
