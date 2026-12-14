// A procedural appearance: one parameterised pattern (a field of rings, bands or noise, bent by
// layered noise, coloured through stops, with up to three overlaid detail layers and a fibre
// relief). Wood, marble or brushed metal are parameter sets of it; nothing here knows a material.
//
// The record (`procedure_texel(slot, k + 1)`):
//   0-2   the map from world mm to pattern space, rows (x is the pattern's direction)
//   3     seed, field (0 noise, 1 rings about x, 2 bands along z), period mm, edge (0 soft, 1 sharp)
//   4     stretch along the direction, jitter of the periods, relief depth mm, fibre size mm
//   5-6   two warps: amount mm, size mm, stretch
//   7-10  four colour stops: rgb, position 0..1
//   11-16 three layers, two texels each: rgb, strength; size mm, stretch, cover, groove
//   17    roughness at the field's start and end

fn pat(slot: u32, k: u32) -> vec4<f32> {
    return procedure_texel(slot, k + 1u);
}

fn pat_hash(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    var h = (bitcast<u32>(x) * 0x8da6b343u) ^ (bitcast<u32>(y) * 0xd8163841u) ^ (bitcast<u32>(z) * 0xcb1ab31fu) ^ seed;
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

fn pat_noise(p: vec3<f32>, seed: u32) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let x = i32(i.x);
    let y = i32(i.y);
    let z = i32(i.z);
    let x00 = mix(pat_hash(x, y, z, seed), pat_hash(x + 1, y, z, seed), u.x);
    let x10 = mix(pat_hash(x, y + 1, z, seed), pat_hash(x + 1, y + 1, z, seed), u.x);
    let x01 = mix(pat_hash(x, y, z + 1, seed), pat_hash(x + 1, y, z + 1, seed), u.x);
    let x11 = mix(pat_hash(x, y + 1, z + 1, seed), pat_hash(x + 1, y + 1, z + 1, seed), u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

// A point scaled so that noise has features `size` mm across and `stretch` times longer along x.
fn pat_scaled(q: vec3<f32>, size: f32, stretch: f32) -> vec3<f32> {
    let s = max(size, 1e-4);
    return vec3<f32>(q.x / (s * max(stretch, 1e-4)), q.y / s, q.z / s);
}

// How much of a feature `size` mm across a pixel `fp` mm across still shows (1: all, 0: its mean).
fn pat_seen(fp: f32, size: f32) -> f32 {
    return clamp(1.6 - 2.0 * fp / max(size, 1e-4), 0.0, 1.0);
}

fn pat_smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn pat_point(slot: u32, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(pat(slot, 0u), q), dot(pat(slot, 1u), q), dot(pat(slot, 2u), q));
}

fn pat_step(slot: u32, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(pat(slot, 0u).xyz, v), dot(pat(slot, 1u).xyz, v), dot(pat(slot, 2u).xyz, v));
}

// The fibre relief's height (0..1) at the pattern point `q`: three bands of noise, long along
// the direction, each fading before a pixel is too coarse to carry it.
fn pat_height(q: vec3<f32>, seed: u32, fp: f32, size: f32, stretch: f32) -> f32 {
    var h = 0.0;
    h += 0.45 * pat_seen(fp, size * 3.3) * pat_noise(pat_scaled(q, size * 3.3, stretch), seed ^ 0x51u);
    h += 0.30 * pat_seen(fp, size * 1.25) * pat_noise(pat_scaled(q, size * 1.25, stretch), seed ^ 0x52u);
    h += 0.25 * pat_seen(fp, size * 0.45) * pat_noise(pat_scaled(q, size * 0.45, stretch), seed ^ 0x53u);
    return h;
}

// The pattern's colour (rgb) and roughness (a) at the pattern point `q`, seen by a pixel `fp` mm
// across.
fn pat_color(slot: u32, q: vec3<f32>, fp: f32) -> vec4<f32> {
    let head = pat(slot, 3u);
    let shape = pat(slot, 4u);
    let seed = u32(head.x);
    let field = u32(head.y);
    let period = max(head.z, 1e-3);
    let edge = head.w;
    var w = q;
    for (var k = 0u; k < 2u; k += 1u) {
        let warp = pat(slot, 5u + k);
        if (warp.x > 0.0) {
            let at = pat_scaled(q, warp.y, warp.z);
            w.y += warp.x * 2.0 * (pat_noise(at, seed ^ (0x11u + k)) - 0.5);
            w.z += warp.x * 2.0 * (pat_noise(at + vec3<f32>(17.3, 5.1, 9.7), seed ^ (0x21u + k)) - 0.5);
        }
    }
    var v = 0.0;
    if (field == 0u) {
        v = pat_noise(pat_scaled(w, period, shape.x), seed ^ 0x31u);
        v = mix(0.5, v, pat_seen(fp, period));
    } else {
        var t = w.z / period;
        if (field == 1u) { t = length(w.yz) / period; }
        t += shape.y * 1.5 * (pat_noise(vec3<f32>(t * 0.31, 0.5, 0.5), seed ^ 0x32u) - 0.5);
        let phase = fract(t);
        let soft = 0.5 - 0.5 * cos(6.283185307179586 * phase);
        // Sharp: the value climbs late in each period and drops at its end, over a pixel.
        let start = 0.85 * edge;
        let wrap = clamp(fp / period, 0.02, 0.5);
        let saw = pat_smooth(start, 0.95, phase) * (1.0 - pat_smooth(1.0 - wrap, 1.0, phase));
        let mean = 0.5 * (1.0 - start);
        v = mix(mean, mix(soft, saw, edge), pat_seen(fp, period));
    }
    var c = pat(slot, 7u).rgb;
    for (var k = 1u; k < 4u; k += 1u) {
        let a = pat(slot, 6u + k);
        let b = pat(slot, 7u + k);
        c = mix(c, b.rgb, clamp((v - a.w) / max(b.w - a.w, 1e-4), 0.0, 1.0));
    }
    for (var k = 0u; k < 3u; k += 1u) {
        let ink = pat(slot, 11u + 2u * k);
        let form = pat(slot, 12u + 2u * k);
        if (ink.w > 0.0) {
            let n = pat_noise(pat_scaled(w, form.x, form.y), seed ^ (0x41u + k));
            // Smooth noise gathers about its middle: the threshold runs from 0.85 (bare) to 0.15 (full).
            let low = mix(0.85, 0.15, form.z);
            let m = pat_smooth(low, low + 0.12, n) * ink.w * pat_seen(fp, form.x);
            c = mix(c, ink.rgb, m);
        }
    }
    let rough = pat(slot, 17u);
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), mix(rough.x, rough.y, v));
}

struct PatternSurface {
    c: vec4<f32>,
    n: vec3<f32>,
}

// The pattern on a surface: its colour and roughness, and the normal its fibre relief leaves.
// `dx` and `dy` are the pixel's steps on the surface (mm), `n0` the surface's unit normal and
// `back` the direction to the eye.
fn pattern_surface(slot: u32, p: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, n0: vec3<f32>, back: vec3<f32>) -> PatternSurface {
    let q = pat_point(slot, p);
    let gx = pat_step(slot, dx);
    let gy = pat_step(slot, dy);
    let fp = max(length(gx), length(gy));
    var s: PatternSurface;
    s.c = pat_color(slot, q, fp);
    s.n = n0;
    let shape = pat(slot, 4u);
    if (shape.z > 0.0 && shape.w > 0.0) {
        let seed = u32(pat(slot, 3u).x);
        var t1 = dx - n0 * dot(dx, n0);
        t1 = t1 / max(length(t1), 1e-9);
        let t2 = cross(n0, t1);
        let e = max(0.6 * max(length(dx), length(dy)), 0.04);
        let h0 = pat_height(q, seed, fp, shape.w, shape.x);
        let h1 = pat_height(q + pat_step(slot, t1 * e), seed, fp, shape.w, shape.x);
        let h2 = pat_height(q + pat_step(slot, t2 * e), seed, fp, shape.w, shape.x);
        let grad = ((h1 - h0) * t1 + (h2 - h0) * t2) / e;
        s.n = normalize(n0 - shape.z * grad);
        // Grooves sit in their own shade, and a low light from the side picks the relief out
        // without changing the face's overall tone.
        let l = normalize(back * 0.35 + vec3<f32>(-0.55, 0.35, 0.55));
        let shade = mix(0.82, 1.08, clamp(h0 * 1.4, 0.0, 1.0)) * clamp(1.0 + (dot(s.n, l) - dot(n0, l)), 0.6, 1.4);
        s.c = vec4<f32>(clamp(s.c.rgb * shade, vec3<f32>(0.0), vec3<f32>(1.0)), s.c.a);
    }
    return s;
}
