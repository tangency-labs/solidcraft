
struct U {
    vp: mat4x4<f32>,
    back: vec4<f32>,   // xyz = toward the eye, w = 1 for linear output
    screen: vec4<f32>, // viewport width, height (px), one past the last motion slot that moves (0: none), silhouettes on (1)
    clip: array<vec4<f32>, 6>, // section planes: normal, d each, the first ones (zero normal: unused)
    cap: vec4<f32>,    // colour of the inside of cut bodies
    ana: vec4<f32>,    // surface analysis: mode and parameters
    pull: vec4<f32>,   // analysis direction
    acc_u: vec4<f32>,  // accessibility map axes (xyz, offset)
    acc_v: vec4<f32>,
    eye: vec4<f32>,    // eye position, w = 1 for perspective (0: orthographic, looking along -back)
    ao: vec4<f32>,     // x: radius in world units (zero: disabled), y: samples per pixel, z: viewport
                       // pixels per drawn pixel (`screen_px`)
    // analysis colours (`theme::AnalysisColors`): draft positive, between, negative; reachable,
    // blocked; curvature flat, middle, tight; thickness clip below-min (black), above-max (white)
    ana_c: array<vec4<f32>, 10>,
    ana_f: vec4<f32>,  // x = 1: stripe the negative draft and blocked faces
    depth: vec4<f32>,  // x = 1: reversed depth (1 near, 0 far); y, z: the faces' push (`FACE_BIAS`); w: the first motion slot that moves
    // Where the drawn geometry is moved in the world: identity, or a dragged component's move
    // from where its scene was built (`MovingLayer`)
    model: mat4x4<f32>,
    tint: vec4<f32>,   // xyz added to a whole hovered body's colour before lighting
    sel: vec4<f32>,    // xyz a whole selected body's colour before lighting
    // the section hatch colours by part (`crate::hatch`), the first the cap's own
    hatch: array<vec4<f32>, 3>,
    product_lights_meta: vec4<f32>, // explicit preview flag and bounded count
    product_lights: array<vec4<f32>,84>, // position/kind, radiance, axis/cone, attenuation
    inv_vp: mat4x4<f32>, // the inverse of `vp`: a pixel's point in the world from its depth
    plane_hatch: array<vec4<f32>, 6>, // each section plane's hatch: stripe phase pixel · xy (`section_hatch`)
    sky: vec4<f32>,    // xyz = world up; w = 1: shade in linear light with a sky fill (#7974)
};

/// A scene's point in the world (see `U.model`).
fn placed(p: vec3<f32>) -> vec3<f32> {
    return (u.model * vec4<f32>(p, 1.0)).xyz;
}

/// A scene's direction in the world (see `placed`).
fn turned(n: vec3<f32>) -> vec3<f32> {
    return (u.model * vec4<f32>(n, 0.0)).xyz;
}

fn reversed() -> bool {
    return u.depth.x > 0.5;
}

/// The depth steps a pipeline's surfaces are pushed away from the eye (negative: toward it) with
/// reversed depth, each 2⁻²³ of the vertex's own depth (`face_push` in view.rs). The GPU's
/// constant bias in a float buffer counts steps at the triangle's largest depth instead, so a
/// long triangle (one cut by the near plane, which is then 1) went back by a share of the depth
/// range where it was near the eye: millimetres, and a face behind it showed through (#21024).
override FACE_PUSH: f32 = 0.0;

/// Clip position `c` pushed by [`FACE_PUSH`]: its depth scaled, so every point of a triangle
/// goes back by steps of its own depth (as `pushed` does for a depth a shader writes).
fn face_pushed(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.xy, c.z * (1.0 - FACE_PUSH * 1.1920929e-7), c.w);
}

/// Clip-space depth measured the usual way (0 at the near plane, w at the far one), whichever
/// way the depth buffer runs.
fn near_z(c: vec4<f32>) -> f32 {
    return select(c.z, c.w - c.z, reversed());
}

@group(1) @binding(2) var acc_t: texture_2d<f32>;
@group(2) @binding(0) var ao_depth: texture_2d<u32>;
@group(2) @binding(1) var ao_map: texture_2d<f32>;
@group(2) @binding(2) var ao_normal: texture_2d<f32>;

/// How far past a plane `p` may lie and still be kept: the f32 rounding of positions, so a face
/// lying on a plane stays whole.
fn clip_slack(p: vec3<f32>, c: vec4<f32>) -> f32 {
    return 1e-5 * (1.0 + abs(c.w) + length(p));
}

/// Whether the section hides `p`: it lies on the positive side of any plane.
fn clipped(p: vec3<f32>) -> bool {
    if (!sectioned()) { return false; }
    for (var k = 0u; k < 6u; k++) {
        let c = u.clip[k];
        if (length(c.xyz) > 0.5 && dot(c.xyz, p) > c.w + clip_slack(p, c)) { return true; }
    }
    return false;
}

fn sectioned() -> bool {
    return length(u.clip[0].xyz) > 0.5;
}
@group(0) @binding(0) var<uniform> u: U;
// The scene's colours, 2048 entries to a row: an Rgba32Uint texture rather than a storage buffer,
// so the viewport draws on WebGL2 (which has no storage buffers) as well. Each entry is the
// colour's bytes, then 1 + the section hatch of the body it colours (0: the cap's own), then
// the bytes of the colour a section cuts that body in (0: the entry's own).
@group(0) @binding(1) var pal: texture_2d<u32>;

fn palette_entry(i: u32) -> vec2<u32> {
    return textureLoad(pal, vec2<i32>(i32(i & 2047u), i32(i >> 11u)), 0).xy;
}

/// The colour a section cuts what entry `i` (`e`) colours in, as `cap_color` reads it: the
/// colour's three bytes, the top byte clear.
fn cut_word(i: u32, e: vec2<u32>) -> u32 {
    let cut = textureLoad(pal, vec2<i32>(i32(i & 2047u), i32(i >> 11u)), 0).z;
    return select(cut, e.x, cut == 0u) & 0x00ffffffu;
}

// The rigid motions bodies are drawn moved by (`motions.rs`): three texels a slot, the rows of
// the motion less the identity (a zeroed slot moves nothing), 512 slots to a row. A palette
// entry names its body's slot above the hatch byte of its second word. A texture like the
// palette, so WebGL2 reads it in the vertex stage too.
@group(0) @binding(7) var motions: texture_2d<f32>;

/// The motion slot palette entry `e` names when it is one that moves this frame, else 0: only
/// a slot from `U.depth.w` up to `U.screen.z` has a motion to read, so a frame that moves
/// nothing, and every body outside that range, reads nothing more than it did.
fn motion_of(e: vec2<u32>) -> u32 {
    let s = (e.y >> 8u) & 0xffffu;
    let m = f32(s);
    if (m >= u.screen.z || m < u.depth.w) { return 0u; }
    return s;
}

/// A placement's motion: the slot `s` its own word names, else the one its entry `e` names
/// (`motion_of`). Copies of a part share their entries, not their motions.
fn placement_motion(s: u32, e: vec2<u32>) -> u32 {
    if (s == 0u) { return motion_of(e); }
    let m = f32(s);
    if (m >= u.screen.z || m < u.depth.w) { return 0u; }
    return s;
}

/// `motion_of` for palette index `c`, for a stage that does not read the entry otherwise.
fn motion_at(c: u32) -> u32 {
    if (u.screen.z < 0.5) { return 0u; }
    return motion_of(palette_entry(c));
}

/// Row `k` of motion `m`, less the identity.
fn motion_row(m: u32, k: i32) -> vec4<f32> {
    return textureLoad(motions, vec2<i32>(i32(m & 511u) * 3 + k, i32(m >> 9u)), 0);
}

/// A body's point moved by its motion `m`, then placed like the rest of its scene (`placed`).
fn placed_by(m: u32, p: vec3<f32>) -> vec3<f32> {
    if (m == 0u) { return placed(p); }
    let q = vec4<f32>(p, 1.0);
    return placed(p + vec3<f32>(dot(motion_row(m, 0), q), dot(motion_row(m, 1), q), dot(motion_row(m, 2), q)));
}

/// A body's direction turned by its motion `m`, then like the rest of its scene (`turned`).
fn turned_by(m: u32, n: vec3<f32>) -> vec3<f32> {
    if (m == 0u) { return turned(n); }
    return turned(n + vec3<f32>(dot(motion_row(m, 0).xyz, n), dot(motion_row(m, 1).xyz, n), dot(motion_row(m, 2).xyz, n)));
}

// The palette's PBR materials (`Material` in view.rs): for palette row r, texel row 4r holds each
// entry's linear base colour and a PBR flag, row 4r + 1 its metallic fraction, roughness and IOR,
// row 4r + 2 a point on its turn axis (w 1 when it has one) and row 4r + 3 the axis's direction
// (w a cone's half-angle about it, 0 for none).
@group(0) @binding(2) var pbr_materials: texture_2d<f32>;

/// Where palette entry `i`'s first material texel is.
fn material_at(i: u32) -> vec2<u32> {
    return vec2<u32>(i & 2047u, (i >> 11u) * 4u);
}

/// Palette entry `i`'s hatch word (`hatch`, under 256) with the entry's PBR finish packed above
/// it: metallic in bits 8-15, roughness in 16-23, bit 24 set when the entry has one (bit 25 is
/// `OUTLINE_FREE`). An entry
/// past the material texture has none (a load out of range is not defined).
fn finish_h(i: u32, hatch: u32) -> u32 {
    let at = material_at(i);
    if (at.y + 3u >= textureDimensions(pbr_materials).y || textureLoad(pbr_materials, at, 0).w < 0.5) { return hatch; }
    let p = clamp(textureLoad(pbr_materials, at + vec2<u32>(0u, 1u), 0).xy, vec2<f32>(0.0), vec2<f32>(1.0));
    let q = vec2<u32>(round(p * 255.0));
    return hatch | (q.x << 8u) | (q.y << 16u) | (1u << 24u);
}

/// Palette entry `i`'s turn axis in the scene's frame: a point on it (w 1 when the entry has one,
/// 2 for a sphere about it, 0 for none) and its direction.
struct Turn {
    at: vec4<f32>,
    along: vec3<f32>,
}

fn turn_of(i: u32) -> Turn {
    let at = material_at(i);
    if (at.y + 3u >= textureDimensions(pbr_materials).y) { return Turn(vec4<f32>(0.0), vec3<f32>(0.0)); }
    return Turn(textureLoad(pbr_materials, at + vec2<u32>(0u, 2u), 0), textureLoad(pbr_materials, at + vec2<u32>(0u, 3u), 0).xyz);
}

/// In a vertex's finish word (`TOut.h`): its face lies on a cone that nowhere turns away from the
/// eye, so no outline is drawn on it.
const OUTLINE_FREE: u32 = 0x2000000u;

/// `OUTLINE_FREE` for palette entry `i` (moved by `m`) when it lies on a cone seen from nearer its
/// axis than its side is, from either end: all of the cone's side then faces the eye, or all of it
/// faces away. The outline's guess from one pixel (`solid_shaded`) can't know that: behind a blunt
/// tip the lean changes fast, then levels out before the side turns away.
fn outline_free(i: u32, m: u32) -> u32 {
    let at = material_at(i);
    if (at.y + 3u >= textureDimensions(pbr_materials).y) { return 0u; }
    let cone = textureLoad(pbr_materials, at + vec2<u32>(0u, 3u), 0);
    let a = turned_by(m, cone.xyz);
    let len2 = dot(a, a);
    if (cone.w <= 0.0 || len2 < 1e-12) { return 0u; }
    let along = abs(dot(a, normalize(u.back.xyz))) / sqrt(len2);
    return select(0u, OUTLINE_FREE, along > cos(cone.w));
}

/// A palette entry's colour bytes as byte/255 (the old Unorm8x4 conversion, bit for bit).
fn unpack_color(v: u32) -> vec4<f32> {
    return vec4<f32>(f32(v & 255u), f32((v >> 8u) & 255u), f32((v >> 16u) & 255u), f32((v >> 24u) & 255u)) / 255.0;
}

/// The colour at palette entry `i`.
fn palette(i: u32) -> vec4<f32> {
    return unpack_color(palette_entry(i).x);
}

/// A display colour as the target wants it: decoded to linear light for an sRGB target, whose
/// encoding then gives the same bytes back.
fn out_color(c: vec4<f32>) -> vec4<f32> {
    if (u.back.w > 0.5) {
        return vec4<f32>(srgb_decode(c.rgb), c.a);
    }
    return c;
}

struct TOut {
    @invariant @builtin(position) pos: vec4<f32>,
    @location(0) n: vec3<f32>,
    @location(1) c: vec4<f32>,
    @location(2) wp: vec3<f32>,
    // Low byte: 1 + the section hatch of the body (0: the cap's own), from the palette; above
    // it the entry's PBR finish (`finish_h`).
    @location(3) @interpolate(flat) h: u32,
    // The vertex's value (`AnalysisMode::Values`), and 1 where the triangle has values (0 for
    // every vertex shader that gives none: a struct's fields start at zero).
    @location(4) v: f32,
    @location(5) @interpolate(flat) hv: u32,
    // The face's turn axis in the world (`turn_of`): a point on it, w 1 when it has one (2 for a
    // sphere about it; 0 for every vertex shader that gives none), and its direction.
    @location(6) @interpolate(flat) turn_at: vec4<f32>,
    @location(7) @interpolate(flat) turn_along: vec3<f32>,
    // The colour a section cuts the body in (`cut_word`), with `HOVER_FLAG` over it for a
    // placement of a hovered body.
    @location(8) @interpolate(flat) cut: u32,
};

/// A built triangle's vertex: its value word is an f32's bits, or all ones for none
/// (`NO_VALUE`).
@vertex
fn vs_tri(@location(0) local: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: u32, @location(3) value: u32) -> TOut {
    var o = tri_vertex(local, n, c);
    let none = value == 0xffffffffu;
    o.v = select(bitcast<f32>(value), 0.0, none);
    o.hv = select(1u, 0u, none);
    return o;
}

/// A vertex evaluated from a display plan on the GPU (no value).
@vertex
fn vs_tri_planned(@location(0) local: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: u32) -> TOut {
    return tri_vertex(local, n, c);
}

/// A triangle vertex at `local` with normal `n` in palette entry `c`, without a value.
fn tri_vertex(local: vec3<f32>, n: vec3<f32>, c: u32) -> TOut {
    var o: TOut;
    let e = palette_entry(c);
    let m = motion_of(e);
    let p = placed_by(m, local);
    o.pos = face_pushed(u.vp * vec4<f32>(p, 1.0));
    o.n = turned_by(m, n);
    o.c = unpack_color(e.x);
    o.h = finish_h(c, e.y & 255u) | outline_free(c, m);
    o.wp = p;
    let t = turn_of(c);
    o.turn_at = vec4<f32>(placed_by(m, t.at.xyz), t.at.w);
    o.turn_along = turned_by(m, t.along);
    o.cut = cut_word(c, e);
    return o;
}

/// The bit of a placement's palette word that marks the whole hovered body (`HOVER_FLAG` in
/// view.rs): never part of a palette index.
const HOVER_FLAG: u32 = 0x80000000u;

/// A placement's colour: its palette entry's, with the hover tint added (as `hover_color` adds
/// it) when its word carries `HOVER_FLAG`.
fn placement_color(word: u32, e: vec2<u32>) -> vec4<f32> {
    let c = unpack_color(e.x);
    if ((word & HOVER_FLAG) != 0u) { return vec4<f32>(c.rgb + u.tint.rgb, c.a); }
    return c;
}

/// Shared triangles (in their part's own frame) drawn at one placement: the rows of its rigid
/// move (`r0`..`r2`, a point's coordinates are their dot products with (p, 1)) and its colour,
/// then moved like the rest of its scene (`placed`: a dragged component's layer).
/// The vertex colour (location 2) is not read.
@vertex
fn vs_tri_inst(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(3) r0: vec4<f32>,
    @location(4) r1: vec4<f32>,
    @location(5) r2: vec4<f32>,
    @location(6) word: u32,
    @location(9) s: u32,
) -> TOut {
    let q = vec4<f32>(p, 1.0);
    let c = word & ~HOVER_FLAG;
    let e = palette_entry(c);
    let m = placement_motion(s, e);
    let wp = placed_by(m, vec3<f32>(dot(r0, q), dot(r1, q), dot(r2, q)));
    let pn = vec3<f32>(dot(r0.xyz, n), dot(r1.xyz, n), dot(r2.xyz, n));
    var o: TOut;
    o.pos = face_pushed(u.vp * vec4<f32>(wp, 1.0));
    o.n = turned_by(m, pn);
    o.c = placement_color(word, e);
    o.h = finish_h(c, e.y & 255u);
    o.cut = cut_word(c, e) | (word & HOVER_FLAG);
    o.wp = wp;
    // shortcut: no turn axis (a copy's brushing picks a world axis), since the palette's axis is
    // in the first copy's frame; move it from the definition's frame if copies of turned metal
    // parts need rings.
    return o;
}

/// A flat-shaded placement (`vs_tri_inst_flat`): its vertices are shared between triangles, so
/// the face's normal is the triangle's own plane, worked out per fragment. The fragment gets its
/// position from the eye (`rp`): small near what is looked at, so the plane comes out exact at
/// any zoom however far from the origin the part stands, and few values per vertex (a tiled GPU
/// stores every vertex's outputs: more of them cost more than the triangles' shared vertices
/// save).
struct FOut {
    @invariant @builtin(position) pos: vec4<f32>,
    @location(0) rp: vec3<f32>,
    @location(1) c: vec4<f32>,
    @location(2) @interpolate(flat) h: u32,
    @location(3) @interpolate(flat) cut: u32,
};

@vertex
fn vs_tri_inst_flat(
    @location(0) p: vec3<f32>,
    @location(3) r0: vec4<f32>,
    @location(4) r1: vec4<f32>,
    @location(5) r2: vec4<f32>,
    @location(6) word: u32,
    @location(9) s: u32,
) -> FOut {
    let q = vec4<f32>(p, 1.0);
    let c = word & ~HOVER_FLAG;
    let e = palette_entry(c);
    let wp = placed_by(placement_motion(s, e), vec3<f32>(dot(r0, q), dot(r1, q), dot(r2, q)));
    var o: FOut;
    o.pos = face_pushed(u.vp * vec4<f32>(wp, 1.0));
    o.rp = wp - u.eye.xyz;
    o.c = placement_color(word, e);
    o.h = finish_h(c, e.y & 255u);
    o.cut = cut_word(c, e) | (word & HOVER_FLAG);
    return o;
}

/// The fragment of a flat-shaded placement as the other triangles' fragments are: its normal
/// the outward normal of its triangle (toward the eye on a front face, away on a back face, as
/// the triangles are wound outward).
fn flat_fragment(i: FOut, front: bool) -> TOut {
    var n = cross(dpdx(i.rp), dpdy(i.rp));
    let toward = select(u.back.xyz, -i.rp, u.eye.w > 0.5);
    n = n * inverseSqrt(max(dot(n, n), 1e-30));
    if ((dot(n, toward) < 0.0) == front) { n = -n; }
    var o: TOut;
    o.pos = i.pos;
    o.n = n;
    o.c = i.c;
    o.h = i.h;
    o.cut = i.cut;
    o.wp = i.rp + u.eye.xyz;
    return o;
}

@fragment
fn fs_solid_flat(i: FOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = flat_fragment(i, front);
    let c = solid(t, front);
    return c;
}

/// `fs_solid_flat` while no section is shown (`solid_whole`).
@fragment
fn fs_solid_whole_flat(i: FOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = flat_fragment(i, front);
    let c = solid_whole(t, front);
    return c;
}

@fragment
fn fs_solid_cut_flat(i: FOut, @builtin(front_facing) front: bool) -> CutOut {
    let t = flat_fragment(i, front);
    var o: CutOut;
    o.depth = pushed(cap_depth(t.wp, t.pos.z));
    if (!past_entry(kept_span(t.wp))) { discard; }
    o.c = vec4<f32>(0.0);
    return o;
}

/// Weighted blended order-independent transparency (`view/oit.rs`): a see-through fragment's
/// colour, premultiplied and weighted by its alpha and nearness, into the accumulation target,
/// and its alpha into the revealage target (which keeps what is behind it by 1 - alpha).
struct Oit {
    @location(0) accum: vec4<f32>,
    @location(1) reveal: vec4<f32>,
};

fn oit(c: vec4<f32>, z: f32) -> Oit {
    let a = clamp(c.a, 0.0, 1.0);
    // Depth 0 near and 1 far, whichever way the buffer runs.
    let d = select(z, 1.0 - z, reversed());
    let w = clamp(a * max(1e-2, 3e3 * pow(1.0 - d, 3.0)), 1e-2, 3e3);
    var o: Oit;
    o.accum = vec4<f32>(c.rgb * a, a) * w;
    o.reveal = vec4<f32>(a);
    return o;
}

@fragment
fn fs_oit(i: TOut) -> Oit {
    if (clipped(i.wp)) { discard; }
    return oit(shade(i), i.pos.z);
}

@fragment
fn fs_oit_flat(i: FOut, @builtin(front_facing) front: bool) -> Oit {
    let t = flat_fragment(i, front);
    let o = oit(shade(t), t.pos.z);
    if (clipped(t.wp)) { discard; }
    return o;
}

/// A see-through flat-shaded placement (faded or glass), shaded like `fs_tri`.
@fragment
fn fs_tri_flat(i: FOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = flat_fragment(i, front);
    let c = shade(t);
    if (clipped(t.wp)) { discard; }
    return c;
}

@fragment
fn fs_ao_depth_flat(i: FOut, @builtin(front_facing) front: bool) -> AoDepth {
    let t = flat_fragment(i, front);
    return opaque_depth(t, front);
}


/// A perspective fragment may lie far off the centre ray. Use the direction
/// from the fragment to the eye; orthographic rays are still parallel.
fn viewing_direction(wp: vec3<f32>) -> vec3<f32> {
    let toward = select(u.back.xyz, u.eye.xyz - wp, u.eye.w > 0.5);
    return toward * inverseSqrt(max(dot(toward, toward), 1e-30));
}

/// Face the visible side of a surface for lighting and ambient occlusion.
fn lighting_facing(i: TOut, n: vec3<f32>) -> vec3<f32> {
    return select(n, -n, dot(n, viewing_direction(i.wp)) < 0.0);
}

/// Opaque model surfaces: cut by the section, the inside shows as a hatched cap.
@fragment
fn fs_solid(i: TOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = solid(i, front);
    return c;
}

/// `fs_solid` while no section is shown (`solid_whole`).
@fragment
fn fs_solid_whole(i: TOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = solid_whole(i, front);
    return c;
}

/// Faces where the section plane is outside every closed body (`Cut::rest`): a back face seen
/// there is the inside of an open body (a surface body, a solid with faces left out), lit as it
/// is without a section rather than hatched, since there is no cut face to show.
@fragment
fn fs_solid_open(i: TOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = solid(i, true);
    return c;
}

@fragment
fn fs_solid_open_flat(i: FOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = flat_fragment(i, front);
    let c = solid(t, true);
    return c;
}

struct CutOut {
    @location(0) c: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

/// The section cap's depth (`Cut::cap`; the inside seen through the cut, drawn on the far walls'
/// back faces where the stencil marks it) at the section plane rather than at the far wall, so
/// the cut face hides what lies inside the body instead of showing it like a pane of glass.
@fragment
fn fs_solid_cut(i: TOut, @builtin(front_facing) front: bool) -> CutOut {
    var o: CutOut;
    // Derivatives (in `pushed`) first, before the discard.
    o.depth = pushed(cap_depth(i.wp, i.pos.z));
    if (!past_entry(kept_span(i.wp))) { discard; }
    o.c = vec4<f32>(0.0);
    return o;
}

/// A depth the shader writes itself, pushed back like the faces the GPU pushes (`FACE_BIAS`,
/// which does not apply then): its own slope over `depth.z` pixels and `depth.y` depth steps.
fn pushed(z: f32) -> f32 {
    let slope = max(abs(dpdx(z)), abs(dpdy(z)));
    // One step: 2⁻²⁴ in a 24-bit buffer; a float buffer's steps follow the value (2⁻²³ of it).
    let step = select(1.0 / 16777216.0, abs(z) * 1.1920929e-7, reversed());
    let push = slope * u.depth.z + step * u.depth.y;
    return clamp(z - select(-push, push, reversed()), 0.0, 1.0);
}

fn view_ray(wp: vec3<f32>) -> vec3<f32> {
    if (u.eye.w > 0.5) { return wp - u.eye.xyz; }
    return -u.back.xyz;
}

/// The stretch `lo < t < hi` of the view ray `wp + view_ray(wp) * t` the section keeps (inside
/// every plane), and the plane `k` it comes in through (6: none).
struct Span {
    lo: f32,
    hi: f32,
    k: u32,
};

fn kept_span(wp: vec3<f32>) -> Span {
    let dir = view_ray(wp);
    var s = Span(-1e30, 1e30, 6u);
    for (var k = 0u; k < 6u; k++) {
        let c = u.clip[k];
        if (length(c.xyz) < 0.5) { continue; }
        // Kept: n·(wp + dir·t) <= d + slack, t·dn <= r.
        let dn = dot(c.xyz, dir);
        let r = c.w + clip_slack(wp, c) - dot(c.xyz, wp);
        if (abs(dn) < 1e-9) {
            if (r < 0.0) { return Span(1e30, -1e30, 6u); }
        } else if (dn > 0.0) {
            s.hi = min(s.hi, r / dn);
        } else if (r / dn > s.lo) {
            s.lo = r / dn;
            s.k = k;
        }
    }
    return s;
}

/// Whether the fragment lies past where its view ray comes into what the section keeps, that
/// point in front of the eye: the surfaces that say whether the point is inside a body (the cap).
fn past_entry(s: Span) -> bool {
    return s.k < 6u && s.lo < 0.0 && s.lo < s.hi && (u.eye.w < 0.5 || s.lo > -1.0);
}

/// Depth of the cut on the view ray through `wp` (a far wall seen through the cut), never
/// behind the wall itself (`z`): where the ray comes into what the section keeps.
fn cap_depth(wp: vec3<f32>, z: f32) -> f32 {
    let s = kept_span(wp);
    if (!past_entry(s)) { return z; }
    let c = u.vp * vec4<f32>(wp + view_ray(wp) * s.lo, 1.0);
    if (c.w <= 0.0) { return z; }
    if (reversed()) { return clamp(c.z / c.w, z, 1.0); }
    return clamp(c.z / c.w, 0.0, z);
}

/// The fragment at `pos` in the viewport's own pixels, for patterns spaced on the screen: a frame
/// drawn larger (Supersampling) or smaller and then scaled keeps their spacing.
fn screen_px(pos: vec4<f32>) -> vec2<f32> {
    return pos.xy * u.ao.z;
}

/// The cut face in its body's colour ("from component" colouring), tinted toward the cap colour
/// so it reads as a cut, hatched at the angle of the plane it lies on; by part, toward the body's
/// own hatch colour, a turned part's stripes a quarter turn round. With the hatch off (`u.cap.a`
/// 0), plain in the body's own colour. The body's, whatever colour the face drawn here has: which
/// far face that is changes with the view.
fn cap_color(i: TOut) -> vec4<f32> {
    var body_rgb = unpack_color(i.cut).rgb;
    if ((i.cut & HOVER_FLAG) != 0u) { body_rgb += u.tint.rgb; }
    if (u.cap.a < 0.5) { return out_color(vec4<f32>(body_rgb, 1.0)); }
    var tint = u.cap.rgb;
    var s = u.plane_hatch[min(kept_span(i.wp).k, 5u)].xy;
    if ((i.h & 255u) > 0u) {
        let k = (i.h & 255u) - 1u;
        tint = u.hatch[min(k >> 1u, 2u)].rgb;
        if ((k & 1u) == 1u) { s = vec2<f32>(-s.y, s.x); }
    }
    let base = mix(body_rgb, tint, 0.35);
    let h = fract(dot(screen_px(i.pos), s));
    return out_color(vec4<f32>(select(base, base * 0.6, h < 0.22), 1.0));
}

/// The section's crossing count (`Cut::count` in `view.rs`): each surface past where its view ray
/// comes into what the section keeps steps the stencil, back faces up and front faces down,
/// leaving whether that point (the cap) is inside a body. The colour is not written.
@fragment
fn fs_section_count(i: TOut) -> @location(0) vec4<f32> {
    if (!past_entry(kept_span(i.wp))) { discard; }
    return vec4<f32>(0.0);
}

@fragment
fn fs_section_count_flat(i: FOut) -> @location(0) vec4<f32> {
    if (!past_entry(kept_span(i.rp + u.eye.xyz))) { discard; }
    return vec4<f32>(0.0);
}

/// The cap where the count says the cut lies inside a body (`Cut::fill`): the nearest back face
/// past where the view ray comes into what the section keeps, in its cut colour. That face may be
/// hidden itself, where the material behind the cut reaches past another plane before its far
/// wall.
@fragment
fn fs_section_fill(i: TOut) -> CutOut {
    var o: CutOut;
    // Derivatives first, before the discard.
    o.depth = fill_depth(i.pos.z, i.h);
    if (!past_entry(kept_span(i.wp))) { discard; }
    o.c = cap_color(i);
    return o;
}

/// The depth `Cut::fill` picks the far wall by. Walls of two bodies in one plane (both bodies
/// stand on it) differ there only by rounding, which speckled the cut with both colours, so each
/// is set back by its body's hatch: the earlier one then wins over its whole area. At most a
/// tenth of a pixel's slope, and only the fill passes compare it: `Cut::cap` writes the final one.
fn fill_depth(z: f32, h: u32) -> f32 {
    let slope = max(abs(dpdx(z)), abs(dpdy(z)));
    let step = select(1.0 / 16777216.0, abs(z) * 1.1920929e-7, reversed());
    let push = f32(h & 255u) * (slope / 64.0 + step * 16.0);
    return clamp(z - select(-push, push, reversed()), 0.0, 1.0);
}

@fragment
fn fs_section_fill_flat(i: FOut, @builtin(front_facing) front: bool) -> CutOut {
    let t = flat_fragment(i, front);
    var o: CutOut;
    o.depth = fill_depth(t.pos.z, t.h);
    if (!past_entry(kept_span(t.wp))) { discard; }
    o.c = cap_color(t);
    return o;
}

fn solid(i: TOut, front: bool) -> vec4<f32> {
    // Derivatives first, in uniform control flow (browsers' WGSL compilers reject them after
    // a branch that returns; the whole shader module then fails and nothing is drawn).
    let k = curvature(i);
    let ndv = dot(normalize(i.n), viewing_direction(i.wp));
    let fw = fwidth(ndv);
    if (clipped(i.wp)) { discard; }
    return solid_shaded(i, front, k, ndv, fw);
}

/// `solid` while no section is shown, so with nothing to cut away: no `discard` in it. A GPU
/// that defers shading until it knows which fragment is nearest (Apple's hidden surface removal)
/// can't do so for a shader that may discard, and then shades every face under a pixel that
/// passes the depth test when drawn, back faces too, since these pipelines cull none.
fn solid_whole(i: TOut, front: bool) -> vec4<f32> {
    let k = curvature(i);
    let ndv = dot(normalize(i.n), viewing_direction(i.wp));
    let fw = fwidth(ndv);
    return solid_shaded(i, front, k, ndv, fw);
}

/// `solid` past its cut: `k`, `ndv` and `fw` its derivatives, taken before.
fn solid_shaded(i: TOut, front: bool, k: f32, ndv: f32, fw: f32) -> vec4<f32> {
    if (!front && sectioned()) { return cap_color(i); }
    // Under surface analysis a selected face shows the selection tint (the one-body highlight's
    // own pass draws it over the analysis); with every shown body selected, every face does.
    if (u.ana.x > 0.5 && length(i.n) > 0.5 && u.sel.w < 0.5) {
        if (u.ana.x > 7.5) {
            if (thickness_shaded(i)) {
                return analysis(i, k);
            }
        } else if (u.ana.x < 6.5 || overhanging(i)) {
            return analysis(i, k);
        }
    }
    // Every shown body is selected: an exact copy of what the highlight pipeline's one-body tint
    // computes (`fs_hl_selected`: `lit_color(i, 1.0, vec4(u.sel.rgb, i.c.a), false)`), so the two
    // tints agree instead of merely looking similar. One uniform, no per-body highlight entry.
    // A branch on a uniform, not `select()`, which would light every fragment twice.
    var c: vec4<f32>;
    if (u.sel.w > 0.5) {
        c = lit_color(i, 1.0, vec4<f32>(u.sel.rgb, i.c.a), false);
    } else {
        c = lit(i, occlusion(i));
    }
    // Silhouettes (styles with edges): where a curved surface turns away from the eye, a line
    // about 1.5 px wide, on the visible surface only (depth-correct).
    if (u.screen.w > 0.5 && length(i.n) > 0.5 && fw > 1e-6 && (i.h & OUTLINE_FREE) == 0u) {
        let a = 1.0 - smoothstep(fw * 0.8, fw * 2.0, abs(ndv));
        return vec4<f32>(mix(c.rgb, out_color(vec4<f32>(0.07, 0.08, 0.10, 1.0)).rgb, a * select(1.0, STUDIO_SILHOUETTE, in_studio())), c.a);
    }
    return c;
}

// A single-sample opaque depth map, independent of the window's MSAA and its UI offsets.
// Preserve the depth's bits in R32Uint: GLSL cannot textureLoad a depth texture,
// and float colour attachments are not available on every GL adapter.
struct AoDepth {
    @builtin(frag_depth) depth: f32,
    @location(0) value: u32,
    // The surface's normal (0..1 per axis), alpha 1 where the surface takes occlusion: not on a
    // section's cut face (a back face of a sectioned body), nor where nothing is drawn (cleared).
    @location(1) normal: vec4<f32>,
};

@fragment
fn fs_ao_depth(i: TOut, @builtin(front_facing) front: bool) -> AoDepth {
    return opaque_depth(i, front);
}

// The virtual ground preserves the viewport background; only contact occlusion is blended.
@fragment
fn fs_ground_ao(i: TOut) -> @location(0) vec4<f32> {
    if (clipped(i.wp)) { discard; }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0 - occlusion(i));
}

/// The AO prepass's depth of an opaque surface's fragment, at its own depth: a section's caps
/// neither cast nor take occlusion (a cap's depth on a back face behind a kept face would be a
/// wall in mid-air, darkening the faces beside the cut).
fn opaque_depth(i: TOut, front: bool) -> AoDepth {
    if (clipped(i.wp) || length(i.n) < 0.5) { discard; }
    let takes = select(0.0, 1.0, front || !sectioned());
    return AoDepth(i.pos.z, bitcast<u32>(i.pos.z), vec4<f32>(normalize(i.n) * 0.5 + 0.5, takes));
}

/// The term of the surface the prepass left at this pixel of the maps: its point in the world from
/// its depth, its normal from the normal map. A pixel with no surface, or a section's cut face,
/// has none. Worked out once per pixel over the maps, without drawing the triangles again.
@fragment
fn fs_ao_term_screen(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(pos.xy);
    let normal = textureLoad(ao_normal, c, 0);
    if (normal.a < 0.5) { return vec4<f32>(1.0); }
    let z = bitcast<f32>(textureLoad(ao_depth, c, 0).x);
    let uv = pos.xy / vec2<f32>(textureDimensions(ao_depth));
    let h = u.inv_vp * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, z, 1.0);
    if (abs(h.w) < 1e-30) { return vec4<f32>(1.0); }
    var t: TOut;
    t.pos = vec4<f32>(pos.xy, z, 1.0);
    t.n = normal.xyz * 2.0 - 1.0;
    t.wp = h.xyz / h.w;
    return vec4<f32>(occlusion_term(t));
}

@vertex
fn vs_ao_blur(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

/// The depth map at `p`, reading 0 near and 1 far whichever way the buffer runs.
fn map_depth(p: vec2<i32>) -> f32 {
    let at = clamp(p, vec2<i32>(0), vec2<i32>(textureDimensions(ao_depth)) - vec2<i32>(1));
    let d = bitcast<f32>(textureLoad(ao_depth, at, 0).x);
    return select(d, 1.0 - d, reversed());
}

/// The raw term (`ao_map` in this pass) averaged over a 4 x 4 window, which holds every turn of
/// [`ao_turn`]'s pattern once. A neighbour counts when it lies on this pixel's plane, the slope
/// taken from the nearer side across each axis, so no surface's shade crosses an edge.
@fragment
fn fs_ao_blur(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(pos.xy);
    let d = map_depth(c);
    if (d >= 1.0) { return vec4<f32>(1.0); }
    let left = d - map_depth(c + vec2<i32>(-1, 0));
    let right = map_depth(c + vec2<i32>(1, 0)) - d;
    let above = d - map_depth(c + vec2<i32>(0, -1));
    let below = map_depth(c + vec2<i32>(0, 1)) - d;
    let dx = select(right, left, abs(left) < abs(right));
    let dy = select(below, above, abs(above) < abs(below));
    let tolerance = 1.5 * (abs(dx) + abs(dy)) + 1e-6;
    let last = vec2<i32>(textureDimensions(ao_map)) - vec2<i32>(1);
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -2; y < 2; y = y + 1) {
        for (var x = -2; x < 2; x = x + 1) {
            let p = c + vec2<i32>(x, y);
            let s = map_depth(p);
            if (s < 1.0 && abs(s - (d + dx * f32(x) + dy * f32(y))) <= tolerance) {
                sum = sum + textureLoad(ao_map, clamp(p, vec2<i32>(0), last), 0).x;
                weight = weight + 1.0;
            }
        }
    }
    return vec4<f32>(sum / max(weight, 1.0));
}

/// A pixel's turn of the sample pattern: every 4 x 4 window holds each of 16 turns once.
fn ao_turn(pos: vec2<f32>) -> f32 {
    let x = u32(pos.x) & 3u;
    let y = u32(pos.y) & 3u;
    // WGSL won't mix shifts and `|` without parentheses; naga takes it, browsers refuse it (#11080).
    let v = (((x ^ y) & 1u) << 3u) | ((y & 1u) << 2u) | (((x ^ y) >> 1u) << 1u) | (y >> 1u);
    return (f32(v) + 0.5) / 16.0;
}

/// The lit pass's occlusion: the blurred term where this point falls in the map, whatever the
/// window's viewport offset and supersampling.
fn occlusion(i: TOut) -> f32 {
    let size = vec2<i32>(textureDimensions(ao_map));
    // The maps are 1 × 1 stand-ins until a frame draws into them (the product preview draws no
    // prepass, and AO off releases them): they tell nothing, so leave the surface unoccluded.
    if (u.ao.x <= 0.0 || length(i.n) < 0.5 || size.x < 2 || size.y < 2) { return 1.0; }
    let q = u.vp * vec4<f32>(i.wp, 1.0);
    if (q.w <= 0.0) { return 1.0; }
    let uv = vec2<f32>(q.x / q.w * 0.5 + 0.5, 0.5 - q.y / q.w * 0.5);
    return textureLoad(ao_map, clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1)), 0).x;
}

// Cosine-weighted hemisphere samples, the pattern turned by a different angle at each pixel.
// Projecting the sample and a point one radius toward the eye supplies a depth range in both
// orthographic and perspective views; distant foreground geometry cannot cast a dark halo onto
// a background surface.
fn occlusion_term(i: TOut) -> f32 {
    let radius = u.ao.x;
    if (radius <= 0.0 || length(i.n) < 0.5) { return 1.0; }
    let n = lighting_facing(i, normalize(i.n));
    let axis = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.z) > 0.9);
    let tangent = normalize(cross(axis, n));
    let bitangent = cross(n, tangent);
    let size = vec2<i32>(textureDimensions(ao_depth));
    // The map is a 1 × 1 stand-in until a frame draws into it (the product preview draws no
    // prepass): sampling it tells nothing, so leave the surface unoccluded.
    if (size.x < 2 || size.y < 2) { return 1.0; }
    // The same offsets at every pixel made each sample darken its own shifted copy of a nearby
    // part's outline: faint ghosts of the part where the radius is large on screen (#4167),
    // stepped bands along contacts where it is small (#3407). Turned, neighbouring pixels sample
    // different points, the copies break up into grain, and the blur takes the grain out (#9327).
    let turn = ao_turn(i.pos.xy);
    let t = tangent * cos(turn * 6.28318531) + bitangent * sin(turn * 6.28318531);
    let b = cross(n, t);
    // One comparison for both depth directions: depths read as 0 near / 1 far (mirrored when
    // the buffer runs reversed). The map is cleared to its far plane either way, so a texel
    // with nothing in it reads as 1 and the `d < 1.0` test below skips it.
    let flip = reversed();
    // Fewer samples while the view moves (#7165), spread over the same hemisphere. 32 is the
    // still picture's count, `AO_SAMPLES` in view.rs.
    let count = u32(clamp(u.ao.y, 1.0, 32.0));
    var blocked = 0.0;
    for (var j = 0u; j < count; j = j + 1u) {
        let f = (f32(j) + 0.5) / f32(count);
        let angle = f32(j) * 2.39996323;
        let direction = t * (cos(angle) * sqrt(f)) + b * (sin(angle) * sqrt(f)) + n * sqrt(1.0 - f);
        let reach = radius * (0.2 + 0.8 * fract(f32(j) * 0.61803399 + 0.5));
        let sample = i.wp + n * (radius * 0.025) + direction * reach;
        let q = u.vp * vec4<f32>(sample, 1.0);
        let near = u.vp * vec4<f32>(sample + u.back.xyz * radius, 1.0);
        if (q.w <= 0.0 || near.w <= 0.0) { continue; }
        let ndc = q.xyz / q.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) || ndc.z < 0.0 || ndc.z > 1.0) { continue; }
        let d0 = bitcast<f32>(textureLoad(ao_depth, vec2<i32>(uv * vec2<f32>(size)), 0).x);
        let zs = select(ndc.z, 1.0 - ndc.z, flip);
        let zn = select(near.z / near.w, 1.0 - near.z / near.w, flip);
        let d = select(d0, 1.0 - d0, flip);
        let span = max(zs - zn, 1e-7);
        let delta = (zs - d) / span;
        if (d < 1.0 && delta > 0.005 && delta < 1.0) {
            blocked = blocked + smoothstep(0.005, 0.15, delta) * (1.0 - smoothstep(0.5, 1.0, delta));
        }
    }
    return 1.0 - 0.85 * blocked / f32(count);
}

/// How fast the normal turns across the pixel (per mm).
fn curvature(i: TOut) -> f32 {
    let nn = normalize(i.n);
    let kx = length(dpdx(nn)) / max(length(dpdx(i.wp)), 1e-6);
    let ky = length(dpdy(nn)) / max(length(dpdy(i.wp)), 1e-6);
    return max(kx, ky);
}

/// Whether the outward surface slopes past the overhang limit and lies above the plate.
fn overhanging(i: TOut) -> bool {
    let direction = u.pull.xyz;
    let outward = normalize(i.n);
    let down = -dot(outward, direction);
    let along_plate = length(cross(outward, direction));
    // sin(actual angle - limit), with a few f32 ULPs for a normal exactly at the limit.
    let excess = down * u.ana.z - along_plate * u.ana.y;
    // Compare the projected point and the plate after rounding to f32 in world coordinates.
    // Only coordinates contributing to the projection matter, even for a far-off model.
    let plate = u.ana.w;
    let slack = max(1e-4, 4.7683716e-7 * (dot(abs(i.wp), abs(direction)) + abs(plate)));
    return excess > 4.7683716e-7 && dot(i.wp, direction) - plate > slack;
}

/// Whether Thickness Analysis (mode 8) colours this fragment instead of leaving the body's own
/// shading: triangles without values (unmeasured or excluded by `edge_margin`) keep body shading,
/// and in `focus` mode (`u.pull.y > 0.5`) only clipped out-of-range regions are coloured.
fn thickness_shaded(i: TOut) -> bool {
    if (i.hv == 0u) { return false; }
    if (u.pull.y <= 0.5) { return true; }
    let eps_min = 1e-5 * max(abs(u.ana.z), 1e-3);
    if (i.v > u.ana.z + eps_min) { return true; }
    let eps_max = 1e-5 * max(abs(u.ana.y), 1e-3);
    return u.pull.x > 0.5 && i.v < u.ana.y - eps_max;
}

/// Surface analysis colours, with `k` the surface's curvature worked out by the caller.
fn analysis(i: TOut, k: f32) -> vec4<f32> {
    let v = normalize(u.back.xyz);
    var n = normalize(i.n);
    if (dot(n, v) < 0.0) { n = -n; }
    let lit = 0.55 + 0.45 * max(dot(n, v), 0.0);
    if (u.ana.x < 1.5) {
        // The stripes are black and white, whichever way they are laid.
        var white = false;
        if (u.ana.w > 0.5) {
            // Isophotes: bands of equal angle between the surface and the light along `pull`. They
            // follow the normal alone, so they stay where they are as the view turns. Each band
            // lies evenly about its whole number, so `n` and `-n` (a face seen from behind) read
            // the same, and with a whole number of stripes a face square to the light or along it
            // lies in the middle of a band.
            let x = dot(n, u.pull.xyz) * u.ana.y * 0.5;
            // On the edge between two bands a flat face is white, whichever way rounding turns (#2153).
            white = abs(x - round(x)) < 0.5 * u.ana.z + 1e-4;
        } else {
            // Reflections of light bars along `pull` (upright, +Z, standing around the viewer by
            // default): the stripe follows the reflected ray's direction across the bars.
            let r = reflect(-v, n);
            var side = cross(v, u.pull.xyz);
            if (length(side) < 1e-3) { side = vec3<f32>(1.0, 0.0, 0.0); }
            let x = dot(r, normalize(side));
            // White for `ana.z` of each period (half: as `sin(x * stripes * pi) > 0` always drew it).
            let s = fract(x * u.ana.y * 0.5);
            // A face whose normal lies in the plane of the bars through the view (every horizontal
            // face, under upright bars) reflects straight ahead: its sideways part is zero, on the
            // edge between a black and a white stripe, and rounding picked one or the other from
            // frame to frame while the view turned (#2153). Straight ahead is white.
            white = s < u.ana.z || abs(x) < 1e-4;
        }
        let c = select(0.08, 0.95, white);
        return out_color(vec4<f32>(vec3<f32>(c), 1.0));
    }
    if (u.ana.x > 7.5) {
        // Thickness Analysis: negated thickness on the curvature ramp from `ana.y` (-thick_end)
        // to `ana.z` (-min), with out-of-range regions clipped and contrast-hatched in every mode.
        let eps_min = 1e-5 * max(abs(u.ana.z), 1e-3);
        if (i.v > u.ana.z + eps_min) {
            // Below `min`: black with always-on +45 degree light hatch.
            let c = clip_hatch(i, u.ana_c[8].rgb, u.ana_c[9].rgb, 1.0);
            return out_color(vec4<f32>(c, 1.0));
        }
        let eps_max = 1e-5 * max(abs(u.ana.y), 1e-3);
        if (u.pull.x > 0.5 && i.v < u.ana.y - eps_max) {
            // Above `max` (only when `max` is set): shaded white with always-on -45 degree dark hatch.
            let c = clip_hatch(i, u.ana_c[9].rgb, u.ana_c[8].rgb, -1.0);
            return out_color(vec4<f32>(c * lit, 1.0));
        }
        let t = clamp((i.v - u.ana.y) / max(u.ana.z - u.ana.y, 1e-12), 0.0, 1.0);
        return out_color(vec4<f32>(ramp(t) * lit, 1.0));
    }
    if (u.ana.x < 2.5 || u.ana.x > 6.5) {
        var c = u.ana_c[1].rgb;
        // Only over-limit pixels enter this branch for the overhang mode.
        var bad = true;
        if (u.ana.x < 2.5) {
            let a = degrees(asin(clamp(dot(normalize(i.n), normalize(u.pull.xyz)), -1.0, 1.0)));
            if (a >= u.ana.y) { c = u.ana_c[0].rgb; }
            bad = a <= -u.ana.y;
        }
        if (bad) { c = stripe(i, u.ana_c[2].rgb); }
        return out_color(vec4<f32>(c * lit, 1.0));
    }
    if (u.ana.x > 5.5) {
        // By the vertices' values, `ana.y` (flat) to `ana.z` (tight); a face without values by
        // how fast its normal turns, as the curvature map at a radius of 1 mm.
        var t = clamp(k, 0.0, 1.0);
        if (i.hv == 1u) { t = clamp((i.v - u.ana.y) / max(u.ana.z - u.ana.y, 1e-12), 0.0, 1.0); }
        return out_color(vec4<f32>(ramp(t) * lit, 1.0));
    }
    if (u.ana.x > 4.5) {
        // Reachable from the access direction: facing it and nothing above.
        let d = normalize(u.pull.xyz);
        let size = i32(u.ana.w);
        let px = vec2<i32>(floor(vec2<f32>(dot(i.wp, u.acc_u.xyz) + u.acc_u.w, dot(i.wp, u.acc_v.xyz) + u.acc_v.w) * u.ana.z));
        var top = -1e30;
        if (px.x >= 0 && px.y >= 0 && px.x < size && px.y < size) {
            top = textureLoad(acc_t, px, 0).x;
        }
        let cn = dot(normalize(i.n), d);
        let facing = cn > 0.02;
        // Slack of a pixel and a half, more on slopes (the map holds the pixel's highest point).
        let slack = u.ana.y * (1.0 + sqrt(max(1.0 - cn * cn, 0.0)) / max(cn, 0.05));
        let clear = dot(i.wp, d) >= top - slack;
        var c = u.ana_c[4].rgb;
        if (facing && clear) { c = u.ana_c[3].rgb; } else { c = stripe(i, c); }
        return out_color(vec4<f32>(c * lit, 1.0));
    }
    if (u.ana.x > 3.5) {
        // A studio around the model: sky above, a dark floor below, a bright horizon band and
        // two soft light panels, seen in a mirror.
        let r = reflect(-v, n);
        var c = mix(vec3<f32>(0.32, 0.34, 0.38), vec3<f32>(0.80, 0.86, 0.95), smoothstep(-0.05, 0.6, r.z));
        c = c + vec3<f32>(0.6) * exp(-abs(r.z) * 40.0);
        let side = atan2(r.y, r.x);
        c = c + vec3<f32>(0.9) * smoothstep(0.92, 0.98, cos(side * 2.0)) * smoothstep(0.1, 0.3, r.z) * smoothstep(0.8, 0.6, r.z);
        if (r.z < -0.02) {
            // The floor: lighter toward the horizon, with light-panel streaks along it.
            c = mix(vec3<f32>(0.55, 0.56, 0.60), vec3<f32>(0.20, 0.20, 0.22), clamp(-r.z * 1.6, 0.0, 1.0));
            c = c + vec3<f32>(0.35) * smoothstep(0.95, 0.99, cos(side * 3.0));
        }
        return out_color(vec4<f32>(min(c, vec3<f32>(1.0)), 1.0));
    }
    // Curvature from how fast the normal turns across the pixel.
    let t = clamp(k * u.ana.y, 0.0, 1.0);
    return out_color(vec4<f32>(ramp(t) * lit, 1.0));
}

/// The curvature colours' ramp at `t` (0 to 1): flat, through the middle colour, to tight.
fn ramp(t: f32) -> vec3<f32> {
    return select(mix(u.ana_c[6].rgb, u.ana_c[7].rgb, t * 2.0 - 1.0), mix(u.ana_c[5].rgb, u.ana_c[6].rgb, t * 2.0), t < 0.5);
}

/// A "bad" analysis face (negative draft, overhang, blocked): with the stripes on (colour vision modes), the
/// section cap's 45 degree hatch over it, so colour is not the only cue.
fn stripe(i: TOut, c: vec3<f32>) -> vec3<f32> {
    if (u.ana_f.x < 0.5) { return c; }
    let p = screen_px(i.pos);
    let h = fract((p.x + p.y) / 9.0);
    return select(c, c * 0.6, h < 0.22);
}

/// Always-on 45 degree contrast hatch for Thickness out-of-range regions: `dir = +1` (+45 deg,
/// light lines on black) for below `min`, and `dir = -1` (-45 deg, dark lines on white) for above
/// `max`. Mixing toward `contrast` keeps lines visible on pure black and pure white alike.
fn clip_hatch(i: TOut, base: vec3<f32>, contrast: vec3<f32>, dir: f32) -> vec3<f32> {
    let p = screen_px(i.pos);
    let h = fract((p.x + dir * p.y) / 9.0);
    return select(base, mix(base, contrast, 0.55), h < 0.22);
}

@fragment
fn fs_tri(i: TOut) -> @location(0) vec4<f32> {
    if (clipped(i.wp)) { discard; }
    return shade(i);
}

fn hover_color(i: TOut) -> vec4<f32> {
    if (clipped(i.wp)) { discard; }
    // An opaque body keeps its finish under the hover; a faded or see-through one stays plain.
    return lit_color(i, 1.0, vec4<f32>(i.c.rgb + u.tint.rgb, i.c.a), i.c.a > 0.99);
}

/// A hovered body or face, lit over the model in a lifted colour.
@fragment
fn fs_hl_hover(i: TOut) -> @location(0) vec4<f32> {
    return hover_color(i);
}

@fragment
fn fs_hl_hover_flat(i: FOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let t = flat_fragment(i, front);
    return hover_color(t);
}

/// A whole selected body, lit over the model from its own plan triangles in the selection colour.
@fragment
fn fs_hl_selected(i: TOut) -> @location(0) vec4<f32> {
    if (clipped(i.wp)) { discard; }
    // The selection colour stays flat and plain, so it reads the same on every finish.
    return lit_color(i, 1.0, vec4<f32>(u.sel.rgb, i.c.a), false);
}

/// Reference planes: shaded like `fs_tri`, but never cut by the section plane.
@fragment
fn fs_tri_all(i: TOut) -> @location(0) vec4<f32> {
    return shade(i);
}

/// See-through, faded and reference faces: lit as before, without a material finish.
fn shade(i: TOut) -> vec4<f32> {
    return lit_color(i, 1.0, i.c, false);
}

fn product_light_unit(v: vec3<f32>) -> vec3<f32> {
    let scale=max(max(abs(v.x),abs(v.y)),abs(v.z));
    if scale == 0.0 { return vec3<f32>(0.0,0.0,1.0); }
    return normalize(v/scale);
}

// Direction and incident radiance for an unshadowed analytic preview sample.
fn product_light_sample(k: u32, p: vec3<f32>) -> mat2x3<f32> {
    let source=u.product_lights[k*4u];
    let colour=u.product_lights[k*4u+1u];
    let axis=u.product_lights[k*4u+2u];
    let falloff=u.product_lights[k*4u+3u];
    var direction=product_light_unit(source.xyz);
    var weight=1.0;
    if source.w > 0.5 {
        let delta=source.xyz-p;
        let distance=max(length(delta),falloff.y);
        direction=product_light_unit(delta);
        weight=falloff.x/max(distance*distance,0.000001);
        if source.w == 2.0 {
            let cosine=dot(product_light_unit(axis.xyz),-direction);
            var cone=select(0.0,1.0,cosine>=colour.w);
            if axis.w-colour.w>0.000001 {cone=smoothstep(colour.w,axis.w,cosine);}
            weight *= cone;
        }
        if source.w == 3.0 {weight *= max(dot(product_light_unit(axis.xyz),-direction),0.0);}
    }
    return mat2x3<f32>(direction,colour.xyz*weight);
}

/// An opaque face, with its material finish where the viewport shows them.
fn lit(i: TOut, visibility: f32) -> vec4<f32> {
    return lit_color(i, visibility, i.c, true);
}

/// sRGB to linear light, exact, with the straight segment near black.
fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    return select(c / 12.92, pow((c + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4)), c > vec3<f32>(0.04045));
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let l = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(l * 12.92, 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055), l > vec3<f32>(0.0031308));
}

/// The studio light summed in linear light, encoded once (#7974): the key and the eye fill as in
/// [`lit_color`], over a sky fill that grows as the face turns up, and the 4% every dielectric
/// reflects of that sky (a little more toward grazing), so a near-black face keeps a gradient. The sky
/// and the fill are what ambient occlusion (`visibility`) takes away. sRGB out.
fn sky_lit(base: vec3<f32>, n: vec3<f32>, diff: f32, fill: f32, visibility: f32) -> vec3<f32> {
    let up = dot(n, normalize(u.sky.xyz)) * 0.5 + 0.5;
    let sky = mix(0.18, 0.42, up);
    // Schlick's rise toward grazing, tempered so mid-tones only gain a soft rim.
    let fresnel = 0.04 + 0.2 * pow(1.0 - fill, 5.0);
    let albedo = srgb_decode(base);
    // Scaled so light and mid-grey faces land near where the sRGB shading puts them.
    let light = albedo * (0.41 * diff + (0.66 * sky + 0.2 * fill) * visibility) + vec3<f32>(fresnel * sky * visibility);
    return srgb_encode(light);
}

/// Whether opaque faces get a material finish (`finished`): the modeling viewport sends the
/// world's up with bit 1 of `sky.w` set (Preferences › Graphics); the product preview sends
/// none. A headless picture sends bit 1 with bit 2, which finishes only the faces whose
/// appearance has a finish (see `only_finished`).
fn finishes() -> bool {
    return (u32(u.sky.w) & 2u) != 0u && dot(u.sky.xyz, u.sky.xyz) > 0.25;
}

/// Whether a face without a finish keeps the plain shading, the faces with one finished: a
/// headless picture (bit 2 of `sky.w`), whose picture must not change where the design's
/// appearance has no finish.
fn only_finished() -> bool {
    return (u32(u.sky.w) & 4u) != 0u;
}

/// Whether every opaque face is lit by the studio (the modeling viewport): shading tells the faces
/// apart, so the lines round them are drawn lighter than on plain shading.
fn in_studio() -> bool {
    return finishes() && !only_finished() && !classic();
}
/// The view is drawn in its classic look (bit 3 of `sky.w`): the classic studio is in the maps
/// (`Light::Classic` in environment.rs), a face without a material is satin plastic and edges are full.
fn classic() -> bool {
    return (u32(u.sky.w) & 8u) != 0u;
}
/// The model's own edges in the studio: this share of their width (under a pixel a line is drawn a
/// pixel wide and fainter, see `line_vertex`), and the silhouettes' strength.
const STUDIO_EDGE: f32 = 0.5;
const STUDIO_SILHOUETTE: f32 = 0.3;
/// The width that marks a model edge (`EDGE_WIDTH` in view.rs).
const MODEL_EDGE: f32 = 1.3;

/// What a face without a material of its own is made of in the studio: satin machined metal, in the
/// body's colour. Metallic and perceptual roughness as in glTF, and what it reflects head on.
const SATIN_METALLIC: f32 = 0.45;
const SATIN_ROUGHNESS: f32 = 0.34;
const SATIN_F0: f32 = 0.06;
/// The studio's exposure, before the tone map.
const STUDIO_EXPOSURE: f32 = 1.08;
/// Without perspective every point of a flat face has the same view direction and would reflect one
/// flat tone. For reflections only, the view leans outward by this much at the window's edges.
const STUDIO_SPREAD: f32 = 0.4;

// The studio finished faces are lit by (`Environment` in environment.rs), as is (exposure 1),
// prefiltered for image-based lighting (split-sum). Mip k of the specular map is the studio
// through a GGX lobe of perceptual roughness k / (mips - 1); the diffuse map is its
// cosine-weighted irradiance / π; the DFG table is the GGX environment BRDF's scale and bias.
@group(0) @binding(3) var studio_specular: texture_2d<f32>;
@group(0) @binding(4) var studio_diffuse: texture_2d<f32>;
@group(0) @binding(5) var studio_s: sampler;
@group(0) @binding(6) var studio_dfg: texture_2d<f32>;
/// The specular map's mips (`SPECULAR_LEVELS`; WebGL2 cannot ask a texture for its count).
const STUDIO_MIPS: f32 = 6.0;

/// Where the direction `d` (in the studio's frame, y up) lands on its equirectangular maps.
fn studio_uv(d: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(0.5 + atan2(d.x, -d.z) / 6.283185307179586, acos(clamp(d.y, -1.0, 1.0)) / 3.141592653589793);
}

/// The light a studio map holds along `d`. Its first and last rows lie half a texel from the poles,
/// and nearer than that the sampler holds them, so the light would depend on the longitude alone and
/// fan out from the pole (#40301). There it goes on across the pole, into the same row at the
/// opposite longitude: half of each at the pole, none of it from half a texel on. The classic look
/// keeps its light as it was.
fn studio_light(map: texture_2d<f32>, d: vec3<f32>, lod: f32) -> vec3<f32> {
    let at = studio_uv(d);
    // The two mips the sampler mixes have texels of their own size, so each has a blend of its own:
    // how far the nearer pole is in half texels of each, and what each takes from across it.
    let mip = floor(lod);
    let share = vec2<f32>(1.0 - (lod - mip), lod - mip);
    let off = min(at.y, 1.0 - at.y) * 2.0 * f32(textureDimensions(map).y) * exp2(-mip) * vec2<f32>(1.0, 0.5);
    let far = share * 0.5 * max(1.0 - off, vec2<f32>(0.0));
    let across = far.x + far.y;
    if (across <= 0.0 || classic()) { return textureSampleLevel(map, studio_s, at, lod).rgb; }
    let here = textureSampleLevel(map, studio_s, at, mip + (share.y - far.y) / (1.0 - across)).rgb;
    let opposite = textureSampleLevel(map, studio_s, at + vec2<f32>(0.5, 0.0), mip + far.y / across).rgb;
    return mix(here, opposite, across);
}

/// Khronos PBR Neutral tone mapping (KhronosGroup/ToneMapping, PBR_Neutral): base colours come
/// out as assigned under unit white light, highlights roll off toward white.
fn pbr_neutral(light: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    let x = min(light.r, min(light.g, light.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var c = light - offset;
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start_compression) { return c; }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    c *= new_peak / peak;
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(c, vec3<f32>(new_peak), g);
}

/// Khronos glTF Sample Renderer, getIBLGGXFresnel (Fdez-Agüera 2019): the split-sum's
/// environment BRDF with roughness-dependent Fresnel and multiple scattering.
fn ibl_ggx_fresnel(nv: f32, roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    // The table holds texel centres; clamping to them keeps the sampler's repeat from wrapping.
    let half_texel = 0.5 / vec2<f32>(textureDimensions(studio_dfg));
    let f_ab = textureSampleLevel(studio_dfg, studio_s, clamp(vec2<f32>(nv, roughness), half_texel, 1.0 - half_texel), 0.0).rg;
    let fr = max(vec3<f32>(1.0 - roughness), f0) - f0;
    let k_s = f0 + fr * pow(1.0 - nv, 5.0);
    let fss_ess = k_s * f_ab.x + f_ab.y;
    let ems = 1.0 - (f_ab.x + f_ab.y);
    let f_avg = f0 + (1.0 - f0) / 21.0;
    let fms_ems = ems * fss_ess * f_avg / (1.0 - f_avg * ems);
    return fss_ess + fms_ems;
}

/// A satin metal's brushing, worked out from the face and its turn axis (the viewport's meshes
/// carry no UVs or tangents). A face with a turn axis is turned: the grooves run around the axis,
/// rings on a round face and circles about the centre on a flat face across it. Elsewhere they run
/// around the world axis the normal is most across, so an upright cylinder still gets rings and a
/// flat face straight strokes. `across` points across the grooves, `grain` is -0.5..0.5 per
/// groove, `strength` is 0 off satin metals.
struct Brush {
    across: vec3<f32>,
    grain: f32,
    strength: f32,
}

/// Line widths (mm) of the three octaves, and their weights: hairlines, as an abrasive belt
/// leaves them, not bands.
const BRUSH_PERIODS: vec3<f32> = vec3<f32>(0.3, 0.12, 0.05);
const BRUSH_WEIGHTS: vec3<f32> = vec3<f32>(0.45, 0.35, 0.2);
/// How long a scratch runs before it fades, in its octave's line widths (the noise along a line
/// changes once per this much, so scratches come out about this long, some shorter).
const BRUSH_LENGTHS: vec3<f32> = vec3<f32>(45.0, 70.0, 110.0);
/// How much a line lightens or darkens the metal, roughens it, tilts its normal across the
/// grooves (what makes a scratch catch the light), and stretches the reflection along them.
const BRUSH_SHADE: f32 = 0.1;
const BRUSH_ROUGHNESS: f32 = 0.1;
const BRUSH_TILT: f32 = 0.12;
const BRUSH_ANISOTROPY: f32 = 0.55;
/// An octave fades out between these many pixels per line, so distant metal never shimmers.
const BRUSH_MIN_PX: vec2<f32> = vec2<f32>(1.0, 3.0);

fn brush_hash(x: f32) -> f32 {
    return fract(sin(x * 12.9898) * 43758.5453);
}

/// Smooth value noise on the line: 0..1, one random level per unit. With `cells` above zero it
/// repeats every `cells` units (a groove that closes on itself has no seam).
fn brush_noise(x: f32, cells: f32) -> f32 {
    let k = floor(x);
    let f = x - k;
    var k0 = k;
    var k1 = k + 1.0;
    if (cells > 0.0) {
        k0 = k0 - cells * floor(k0 / cells);
        k1 = k1 - cells * floor(k1 / cells);
    }
    return mix(brush_hash(k0), brush_hash(k1), f * f * (3.0 - 2.0 * f));
}

/// Where along the grooves a point is: a length (`closed` 0), or for grooves that close on
/// themselves the turn about the axis, 0..1, with `closed` 1 (`radius` is then the groove's
/// radius on a round face, or 0 when it is the groove's own radius, a flat face's circles).
struct Along {
    at: f32,
    closed: f32,
    radius: f32,
}

/// One groove's scratch, -0.5..0.5: a level of its own, shown along stretches where its noise
/// along the groove is high, so scratches start and stop.
fn scratch(groove: f32, seed: f32, period: f32, length: f32, along: Along) -> f32 {
    let level = brush_hash((groove + seed) * 1.618 + 0.5) - 0.5;
    let shift = brush_hash(groove + seed + 0.37);
    var shown = 0.0;
    if (along.closed > 0.5) {
        let radius = select(along.radius, (groove + 0.5) * period, along.radius <= 0.0);
        let cells = max(1.0, round(6.2831853 * radius / (period * length)));
        shown = brush_noise(along.at * cells + floor(shift * cells), cells);
    } else {
        shown = brush_noise(along.at / (period * length) + shift * 97.0, 0.0);
    }
    return level * smoothstep(0.35, 0.75, shown);
}

/// Pixels on screen per millimetre along `d` at `p`.
fn px_per_mm(p: vec3<f32>, d: vec3<f32>) -> f32 {
    let a = u.vp * vec4<f32>(p, 1.0);
    let b = u.vp * vec4<f32>(p + d, 1.0);
    return length((b.xy / b.w - a.xy / a.w) * 0.5 * u.screen.xy);
}

/// One octave of brushed-metal grain. Taken as fixed components rather than indexing `const vec3`
/// with a loop counter: Intel's Ivy Bridge OpenGL 4.0 driver (`ig7icd64.dll`) dereferences null in
/// `glLinkProgram` when a `const vec3` is indexed dynamically.
fn brush_octave(s: f32, px: f32, along: Along, period: f32, length: f32, weight: f32, seed: f32) -> f32 {
    let fade = smoothstep(BRUSH_MIN_PX.x, BRUSH_MIN_PX.y, px * period);
    if (fade <= 0.0) { return 0.0; }
    // Each line has its own scratch; a pixel between two blends them over a sharp step, so
    // lines read as lines, not as soft bands.
    let x = s / period;
    let g = floor(x);
    let w = smoothstep(0.3, 0.7, x - g);
    let line = mix(scratch(g, seed, period, length, along), scratch(g + 1.0, seed, period, length, along), w);
    return fade * weight * line;
}

fn brushing(p: vec3<f32>, n: vec3<f32>, metallic: f32, roughness: f32, turn_at: vec4<f32>, turn_along: vec3<f32>) -> Brush {
    // shortcut: no appearance says "brushed", so every metal between polished and blasted is; a
    // brushed flag in the look is the upgrade if polished-but-rough metals need to stay plain.
    let strength = smoothstep(0.5, 1.0, metallic) * smoothstep(0.18, 0.28, roughness) * (1.0 - smoothstep(0.6, 0.75, roughness));
    // Ties go to Z, then Y: an upright face's strokes run level, a flat face's along X.
    let m = abs(n) + vec3<f32>(2e-3, 1e-3, 0.0);
    var axis = vec3<f32>(0.0, 0.0, 1.0);
    if (m.y < m.z && m.y <= m.x) { axis = vec3<f32>(0.0, 1.0, 0.0); }
    if (m.x < m.z && m.x < m.y) { axis = vec3<f32>(1.0, 0.0, 0.0); }
    var across = cross(n, normalize(cross(n, axis)));
    var s = dot(p, across);
    var along = Along(dot(p, cross(across, n)), 0.0, 0.0);
    if (turn_at.w > 0.5 && dot(turn_along, turn_along) > 1e-12) {
        let a = normalize(turn_along);
        let r = p - turn_at.xyz;
        let radial = r - a * dot(r, a);
        let flat_across = radial - n * dot(radial, n);
        let round_across = a - n * dot(a, n);
        // The turn about the axis, 0..1, from a frame square to it.
        let e1 = normalize(cross(a, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(a.x) > 0.9)));
        let turn = atan2(dot(radial, cross(a, e1)), dot(radial, e1)) / 6.2831853 + 0.5;
        if (turn_at.w > 1.5 && dot(round_across, round_across) > 1e-8) {
            // A sphere: rings of latitude about the axis, spaced by the arc from the pole, so the
            // grooves run on without a jump where a cylinder's and a flat face's rules would meet.
            across = normalize(round_across);
            s = length(r) * acos(clamp(dot(r, a) / max(length(r), 1e-9), -1.0, 1.0));
            along = Along(turn, 1.0, length(radial));
        } else if (abs(dot(n, a)) > 0.7 && dot(flat_across, flat_across) > 1e-8) {
            // A face across the axis, faced on the lathe: circles about the centre.
            across = normalize(flat_across);
            s = length(radial);
            along = Along(turn, 1.0, 0.0);
        } else if (dot(round_across, round_across) > 1e-8) {
            // A face around the axis (a cylinder, cone or torus): rings along it.
            across = normalize(round_across);
            s = dot(r, a);
            along = Along(turn, 1.0, length(radial));
        }
    }
    let px = px_per_mm(p, across);
    let grain = brush_octave(s, px, along, BRUSH_PERIODS.x, BRUSH_LENGTHS.x, BRUSH_WEIGHTS.x, 0.0)
        + brush_octave(s, px, along, BRUSH_PERIODS.y, BRUSH_LENGTHS.y, BRUSH_WEIGHTS.y, 7919.0)
        + brush_octave(s, px, along, BRUSH_PERIODS.z, BRUSH_LENGTHS.z, BRUSH_WEIGHTS.z, 15838.0);
    return Brush(across, grain * 2.0 * strength, strength);
}

/// An opaque face with a material finish, lit by the studio (image-based, split-sum, as the
/// Khronos glTF Sample Renderer): the PBR appearance's metallic and roughness (`finish_h`), else
/// a plain dielectric of roughness 0.5 (a product choice: satin). The studio turns with
/// the viewer (its frame is the view's, kept level: `front` toward the eye), so whatever faces the
/// eye is lit the same from any orbit angle. Ambient occlusion (`visibility`) shades the diffuse
/// light and, by Lagarde's approximation, the specular (Filament). Khronos PBR Neutral, then
/// encoded as `lit_color` does.
fn finished(i: TOut, n: vec3<f32>, visibility: f32, base: vec4<f32>) -> vec4<f32> {
    let pbr = (i.h & 0x1000000u) != 0u;
    // Metal reflects by its colour and scatters nothing, so a dark one would lose what little light
    // it has: the darker the colour, the more it is paint.
    let own = srgb_decode(base.rgb);
    let light = smoothstep(0.02, 0.25, max(own.r, max(own.g, own.b)));
    let old = classic();
    let metallic = select(select(SATIN_METALLIC * light, 0.0, old), f32((i.h >> 8u) & 255u) / 255.0, pbr);
    let satin = select(select(SATIN_ROUGHNESS, 0.5, old), f32((i.h >> 16u) & 255u) / 255.0, pbr);
    let brush = brushing(i.wp, n, metallic, satin, i.turn_at, i.turn_along);
    let roughness = clamp(satin + BRUSH_ROUGHNESS * brush.grain, 0.045, 1.0);
    let a = roughness * roughness;
    // The view per pixel in perspective: a flat face then reflects a gradient, not one colour.
    let back = normalize(u.back.xyz);
    var v = back;
    // `seen` is the view reflections are looked up with, in a parallel view leaned outward
    // (`STUDIO_SPREAD`); Fresnel and occlusion keep the true view.
    var seen = v;
    if (u.eye.w > 0.5) {
        v = normalize(u.eye.xyz - i.wp);
        seen = v;
    } else {
        let at = u.vp * vec4<f32>(i.wp, 1.0);
        let right = normalize(vec3<f32>(u.vp[0].x, u.vp[1].x, u.vp[2].x));
        let above = normalize(vec3<f32>(u.vp[0].y, u.vp[1].y, u.vp[2].y));
        seen = normalize(back - select(STUDIO_SPREAD, 0.0, old) * (right * (at.x / at.w) + above * (at.y / at.w)));
    }
    let nv = clamp(dot(n, v), 0.0, 1.0);
    let up = normalize(u.sky.xyz);
    var front = back - up * dot(back, up);
    if (dot(front, front) < 1e-6) { front = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(up.x) > 0.9); }
    front = normalize(front);
    let side = cross(up, front);
    // Brushed metal reflects a streak across its grooves: Filament's bent normal for anisotropy
    // (getReflectedVector), along the grooves' cross direction.
    let streak = cross(brush.across, seen);
    // A scratch tilts the surface a little across the grooves, so it catches the light on its own.
    let scratched = normalize(n + brush.across * (BRUSH_TILT * brush.grain));
    let bent = normalize(mix(scratched, cross(streak, brush.across), BRUSH_ANISOTROPY * brush.strength));
    // Filament getSpecularDominantDirection, whose roughness is a (perceptual squared).
    let r = normalize(mix(reflect(-seen, bent), n, a * a));
    let rl = vec3<f32>(dot(r, side), dot(r, up), dot(r, front));
    let nl = vec3<f32>(dot(n, side), dot(n, up), dot(n, front));
    // Khronos getIBLRadianceGGX: lod = perceptual roughness × (mips - 1).
    let lod = roughness * (STUDIO_MIPS - 1.0);
    // Filament SpecularAO_Lagarde, whose roughness is a.
    let specular_ao = clamp(pow(nv + visibility, exp2(-16.0 * a - 1.0)) - 1.0 + visibility, 0.0, 1.0);
    let specular = studio_light(studio_specular, rl, lod) * specular_ao;
    let albedo = own * (1.0 + BRUSH_SHADE * brush.grain);
    let diffuse = studio_light(studio_diffuse, nl, 0.0) * albedo * visibility;
    // Khronos pbr.frag: a dielectric (F0 0.04, glTF's IOR 1.5) and a metal, mixed by metallic.
    let dielectric = mix(diffuse, specular, ibl_ggx_fresnel(nv, roughness, vec3<f32>(select(SATIN_F0, 0.04, pbr || old))));
    let metal = specular * ibl_ggx_fresnel(nv, roughness, albedo);
    let mapped = pbr_neutral(select(STUDIO_EXPOSURE, 1.0, old) * mix(dielectric, metal, metallic));
    if (u.back.w > 0.5) { return vec4<f32>(mapped, base.a); }
    return vec4<f32>(srgb_encode(mapped), base.a);
}

/// The view is lit evenly from three sides (bit 4 of `sky.w`, #31154), at the brightness in percent
/// that the bits from the eighth on hold.
fn even_light() -> bool {
    return (u32(u.sky.w) & 16u) != 0u;
}

/// The even light: a part of it from everywhere, and three lamps that turn with the view, one from
/// above on the left, one from the right and one from below. Their directions are to the right on the
/// screen, up on it and toward the eye. A face that can be seen looks toward the eye, so it gets
/// between about a half and all of its colour, whichever way the model is turned, and faces that
/// meet still differ, as each lamp has its own strength. No highlight, so no face turns white.
/// Pinned by `the_even_light_leaves_no_face_dark_or_washed_out` (view.rs), which reads these lines.
const EVEN_AROUND: f32 = 0.45;
const EVEN_LAMPS: array<vec4<f32>, 3> = array<vec4<f32>, 3>(
    vec4<f32>(-0.447, 0.537, 0.716, 0.46),
    vec4<f32>(0.704, 0.1, 0.704, 0.14),
    vec4<f32>(0.0, -0.814, 0.581, 0.14),
);

/// How much of its colour a face that looks along `n` shows in the even light. Ambient occlusion
/// (`visibility`) takes from the light that comes from everywhere.
fn evenly_lit(n: vec3<f32>, visibility: f32) -> f32 {
    // A perspective view drawn off the middle of its picture has a part of the view direction in the
    // first two rows. Without that part they are to the right and up again, wherever the view stands.
    // Pinned by `the_even_light_is_the_same_wherever_the_view_stands_in_the_picture` (view.rs).
    let back = normalize(u.back.xyz);
    let across = vec3<f32>(u.vp[0].x, u.vp[1].x, u.vp[2].x);
    let upward = vec3<f32>(u.vp[0].y, u.vp[1].y, u.vp[2].y);
    let right = normalize(across - back * dot(across, back));
    let above = normalize(upward - back * dot(upward, back));
    let seen = vec3<f32>(dot(n, right), dot(n, above), dot(n, back));
    let light = EVEN_AROUND * visibility
        + EVEN_LAMPS[0].w * max(dot(seen, EVEN_LAMPS[0].xyz), 0.0)
        + EVEN_LAMPS[1].w * max(dot(seen, EVEN_LAMPS[1].xyz), 0.0)
        + EVEN_LAMPS[2].w * max(dot(seen, EVEN_LAMPS[2].xyz), 0.0);
    // Up to 100 % the brightness scales the light. Above it the light is scaled where it is weak and
    // bends toward the whole colour without reaching past it, so bright faces still differ there.
    // Pinned by `a_bright_even_light_keeps_bright_faces_apart` (view.rs).
    let brightness = f32(u32(u.sky.w) >> 8u) / 100.0;
    if (brightness <= 1.0) {
        return light * brightness;
    }
    return 1.0 - pow(max(1.0 - light, 0.0), brightness);
}

/// [`lit`] in a colour of its own: a whole highlighted body is lit in its colour lifted by the
/// hover amount, or in the selection colour, from the model's own plan triangles. `finish`: an
/// opaque face, which takes its material finish (`finished`) where the viewport shows them.
fn lit_color(i: TOut, visibility: f32, base: vec4<f32>, finish: bool) -> vec4<f32> {
    // A zero normal marks flat colour (selection fills, translucent planes).
    if (length(i.n) < 0.5) {
        return out_color(base);
    }
    let v = normalize(u.back.xyz);
    let n = lighting_facing(i, normalize(i.n));
    if u.product_lights_meta.x>0.0 {
        var radiance=vec3<f32>(0.0);
        let albedo=srgb_decode(base.rgb);
        for (var k=0u;k<min(u32(u.product_lights_meta.y),21u);k+=1u) {
            if u.product_lights[k*4u].w == 4.0 {radiance+=albedo*u.product_lights[k*4u+1u].xyz/3.141592653589793;continue;}
            let sample=product_light_sample(k,i.wp);
            radiance+=albedo*sample[1]*(max(dot(n,sample[0]),0.0)/3.141592653589793);
        }
        let mapped=radiance/(vec3<f32>(1.0)+radiance);
        // A linear attachment takes linear light as it is; any other is encoded once, as the CPU
        // image is (decoding the encoded value again through `out_color` would flatten the dark end).
        if (u.back.w > 0.5) {
            return vec4<f32>(mapped,base.a);
        }
        let encoded=select(mapped*12.92,1.055*pow(mapped,vec3<f32>(1.0/2.4))-vec3<f32>(0.055),mapped>vec3<f32>(0.0031308));
        return vec4<f32>(encoded,base.a);
    }
    if (finish && finishes()) {
        // A face with a finish is shaded with it; a face without one keeps the plain shading
        // where only the faces with a finish are finished (a headless picture).
        if (!only_finished() || (i.h & 0x1000000u) != 0u) {
            return finished(i, n, visibility, base);
        }
    }
    if (even_light()) {
        return out_color(vec4<f32>(base.rgb * evenly_lit(n, visibility), base.a));
    }
    let key = normalize(v * 0.8 + vec3<f32>(-0.3, 0.2, 0.6));
    let diff = max(dot(n, key), 0.0);
    let fill = max(dot(n, v), 0.0);
    let h = normalize(key + v);
    let spec = pow(max(dot(n, h), 0.0), 40.0) * 0.25;
    if (u32(u.sky.w) & 1u) != 0u {
        return out_color(vec4<f32>(min(sky_lit(base.rgb, n, diff, fill, visibility) + vec3<f32>(spec), vec3<f32>(1.0)), base.a));
    }
    let k = 0.42 + 0.38 * diff + 0.25 * fill - (0.42 + 0.25 * fill) * (1.0 - visibility);
    return out_color(vec4<f32>(min(base.rgb * k + vec3<f32>(spec), vec3<f32>(1.0)), base.a));
}

// Lines, decals and ghosts are drawn at their own depth: opaque faces are pushed back by their
// slope instead (`FACE_BIAS`, #1434), so what lies on a face draws over it at any angle.

struct LOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) c: vec4<f32>,
    @location(1) wp: vec3<f32>,
};

/// A normal from its 12-bit octahedral form (`octahedral6` in view.rs); 0 is unknown (zero).
fn octahedral(q: u32) -> vec3<f32> {
    let qx = q & 63u;
    let qy = (q >> 6u) & 63u;
    if (qx == 0u || qy == 0u) { return vec3<f32>(0.0); }
    var x = f32(qx - 1u) / 31.0 - 1.0;
    var y = f32(qy - 1u) / 31.0 - 1.0;
    let z = 1.0 - abs(x) - abs(y);
    if (z < 0.0) {
        let ox = x;
        let oy = y;
        x = (1.0 - abs(oy)) * select(-1.0, 1.0, ox >= 0.0);
        y = (1.0 - abs(ox)) * select(-1.0, 1.0, oy >= 0.0);
    }
    return normalize(vec3<f32>(x, y, z));
}

/// How steeply the faces beside an edge are seen at `p`: the depth a face gains per pixel across
/// the edge, in pixels (tan of the angle between its normal and the view), the larger of the two;
/// 1 when neither is known. Capped, so a face seen exactly edge on does not lift the band far.
fn grazing(p: vec3<f32>, na: vec3<f32>, nb: vec3<f32>) -> f32 {
    var toward = normalize(u.back.xyz);
    if (u.eye.w > 0.5) { toward = normalize(u.eye.xyz - p); }
    var g = 1.0;
    for (var i = 0; i < 2; i++) {
        let n = select(nb, na, i == 0);
        if (dot(n, n) < 0.25) { continue; }
        let d = abs(dot(n, toward));
        g = max(g, sqrt(max(1.0 - d * d, 0.0)) / max(d, 0.02));
    }
    return min(g, 50.0);
}

/// Pixels per millimetre across the view at the world point `p` (clip position `c`); 0 at the eye.
fn pixels_per_mm(p: vec3<f32>, c: vec4<f32>, half: vec2<f32>) -> f32 {
    let b = normalize(u.back.xyz);
    var a = vec3<f32>(0.0, 0.0, 1.0);
    if (abs(b.z) > 0.9) { a = vec3<f32>(1.0, 0.0, 0.0); }
    let side = normalize(cross(b, a));
    let cs = u.vp * vec4<f32>(p + side, 1.0);
    if (cs.w <= 1e-6 || c.w <= 1e-6) { return 0.0; }
    return length((cs.xy / cs.w - c.xy / c.w) * half);
}

/// A cosmetic thread's strokes (`hatch_width` in view.rs) are this wide, in pixels.
const HATCH_WIDTH: f32 = 0.85;
/// Strokes this many pixels apart or more are drawn in full. Closer ones fade in proportion, so
/// together they cover the same share of the wall at every zoom instead of turning it black. They
/// fade to nothing only at 0: the faint pattern left on a far thread still tells it from a plain rod.
const HATCH_FULL: f32 = 4.0;
/// The strokes also fade as the thread's diameter goes from the first to the second, in pixels. The
/// second is where the scene leaves them out (`THIN_BODY_PX` in ui-egui): by then none shows.
const HATCH_LARGE: f32 = 10.0;
const HATCH_SMALL: f32 = 2.0;

/// Whether a width word is a thread stroke's (`hatch_width`).
fn is_hatch(word: u32) -> bool {
    return (word & 0xf0000000u) == 0x60000000u;
}

/// One of the lengths in a stroke's width word, in millimetres.
fn hatch_mm(bits: u32) -> f32 {
    return bitcast<f32>(((bits & 16383u) + 57856u) << 14u);
}

/// How strongly a line with this width word is drawn at `p` (clip position `c`): 1, or less for a
/// thread's stroke that is small on the screen. The line is `len` pixels long and drawn `wd` longer,
/// so where the facets of a wall are narrower than that, a stroke's pieces lie on each other: faded
/// ones count for their own length only.
fn hatch_fade(word: u32, p: vec3<f32>, c: vec4<f32>, len: f32, wd: f32, half: vec2<f32>) -> f32 {
    if (!is_hatch(word)) { return 1.0; }
    let ppm = pixels_per_mm(p, c, half);
    let apart = clamp(ppm * hatch_mm(word) / HATCH_FULL, 0.0, 1.0);
    let large = clamp((ppm * hatch_mm(word >> 14u) - HATCH_SMALL) / (HATCH_LARGE - HATCH_SMALL), 0.0, 1.0);
    return large * apart * mix(len / (len + wd), 1.0, apart);
}

/// Clip z of the world point `p` (clip position `c`) moved `px` pixels toward the eye: the front
/// of a thin cylinder around an edge, so the band drawn along it is not buried by a face next to
/// the edge seen at a grazing angle. Measured on the screen, it is the same at every zoom.
fn lifted_z(p: vec3<f32>, c: vec4<f32>, px: f32, half: vec2<f32>) -> f32 {
    let ppm = pixels_per_mm(p, c, half);
    if (ppm < 1e-9) { return c.z; }
    var toward = normalize(u.back.xyz);
    if (u.eye.w > 0.5) { toward = normalize(u.eye.xyz - p); }
    let q = u.vp * vec4<f32>(p + toward * (px / ppm), 1.0);
    if (q.w <= 1e-6) { return c.z; }
    // The same depth at the original w, so the band stays where it was on the screen.
    return q.z / q.w * c.w;
}

@vertex
fn vs_line(@builtin(vertex_index) vi: u32, @location(0) local_a: vec3<f32>, @location(1) local_b: vec3<f32>, @location(2) c: u32, @location(3) wbits: u32) -> LOut {
    return line_vertex(vi, local_a, local_b, c, wbits, motion_at(c));
}

/// A scene's own lines drawn again in another colour and width (a whole hovered body's edges,
/// `LitEdges`): the draw's first vertex carries them, as `6 * style + corner`, so the lines are
/// drawn from the buffer they are already in. `style`: the palette index from bit 8, a raised
/// line (`lifted_width`, no normals) at bit 7, and the width in eighths of a pixel below it.
@vertex
fn vs_line_lit(@builtin(vertex_index) vi: u32, @location(0) local_a: vec3<f32>, @location(1) local_b: vec3<f32>, @location(2) c: u32, @location(3) wbits: u32) -> LOut {
    let style = vi / 6u;
    let eighths = style & 127u;
    var w = bitcast<u32>(f32(eighths) / 8.0);
    if ((style & 128u) != 0u) { w = 0x80000000u | (eighths << 24u); }
    // Moved with the body whose line it is: the entry it was built with names the motion.
    return line_vertex_as(vi % 6u, local_a, local_b, style >> 8u, w, wbits, motion_at(c));
}

/// How far a face turns away from the eye before it hides an edge (`edge_sides::TURNED_AWAY`).
const TURNED_AWAY: f32 = 0.1;

/// Whether a width word is a model edge's with the faces beside it (`sided_width`).
fn is_sided(wbits: u32) -> bool {
    return (wbits & 0xf0000000u) == 0x70000000u;
}

/// Whether the faces beside an edge (`na`, `nb`; zero: not known) hide it from the eye: at an
/// inner corner when one turns away, else when both do. A face's normal turns away least at one of
/// the ends, so `a` and `b` tell for the whole edge.
fn edge_faces_behind(inner: bool, na: vec3<f32>, nb: vec3<f32>, a: vec3<f32>, b: vec3<f32>) -> bool {
    var ta = normalize(u.back.xyz);
    var tb = ta;
    if (u.eye.w > 0.5) {
        ta = normalize(u.eye.xyz - a);
        tb = normalize(u.eye.xyz - b);
    }
    let first = max(dot(na, ta), dot(na, tb)) < -TURNED_AWAY;
    let second = max(dot(nb, ta), dot(nb, tb)) < -TURNED_AWAY;
    return select(first && second, first || second, inner);
}

/// Whether the body hides its edge from `a` to `b`, with normals `na` and `nb` beside it (zero:
/// not known): at an inner corner when one of them turns away from the eye, else when both do. Only
/// where the edge's colour `c` says its body is drawn solid (`Palette::set_solid`), and with no
/// section, which opens it.
fn edge_behind(inner: bool, na: vec3<f32>, nb: vec3<f32>, a: vec3<f32>, b: vec3<f32>, c: u32) -> bool {
    if (sectioned() || (palette_entry(c).y & 0x80000000u) == 0u) { return false; }
    return edge_faces_behind(inner, na, nb, a, b);
}

/// A line's corner that draws nothing.
fn no_line() -> LOut {
    var o: LOut;
    o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    o.c = vec4<f32>(0.0);
    o.wp = vec3<f32>(0.0);
    return o;
}

/// A line from `local_a` to `local_b` in palette entry `c`, moved by motion `m` (0: none).
fn line_vertex(vi: u32, local_a: vec3<f32>, local_b: vec3<f32>, c: u32, wbits: u32, m: u32) -> LOut {
    return line_vertex_as(vi, local_a, local_b, c, wbits, wbits, m);
}

/// [`line_vertex`] for a line drawn in another width than its own: `own` is the width word it has in
/// the scene, which says whether it is a thread's stroke and fades.
fn line_vertex_as(vi: u32, local_a: vec3<f32>, local_b: vec3<f32>, c: u32, wbits: u32, own: u32, m: u32) -> LOut {
    let a = placed_by(m, local_a);
    let b = placed_by(m, local_b);
    let sided = is_sided(wbits);
    var pa = a;
    var pb = b;
    var ca = u.vp * vec4<f32>(a, 1.0);
    var cb = u.vp * vec4<f32>(b, 1.0);
    // An end behind the near plane (clip z < 0) has no screen point: its divide flips the
    // line or drops it whole (ground grid lines running past the eye at a low angle). Cut
    // the segment at the plane instead; clip space is linear in the world point.
    let za = near_z(ca);
    let zb = near_z(cb);
    if (za < 0.0 && zb > 0.0) {
        let k = za / (za - zb);
        ca = mix(ca, cb, k);
        pa = mix(a, b, k);
    } else if (zb < 0.0 && za > 0.0) {
        let k = zb / (zb - za);
        cb = mix(cb, ca, k);
        pb = mix(b, a, k);
    }
    let half = u.screen.xy * 0.5;
    let sa = ca.xy / max(ca.w, 1e-6) * half;
    let sb = cb.xy / max(cb.w, 1e-6) * half;
    var dir = sb - sa;
    let len = length(dir);
    // Intel OpenGL can miscompile vector/scalar division here (#8053). Scalar
    // quotients keep the same direction and the fallback for a point.
    if (len < 1e-6) { dir = vec2<f32>(1.0, 0.0); } else { dir = vec2<f32>(dir.x / len, dir.y / len); }
    let nrm = vec2<f32>(-dir.y, dir.x);
    // Two triangles: corners (t, side) = (0,-1), (1,-1), (1,1), (0,-1), (1,1), (0,1).
    // Kept as scalar selects instead of local arrays, and octahedral normals decoded once below,
    // so Intel Ivy Bridge OpenGL 4.0 (`ig7icd64.dll`) does not spill registers or corrupt
    // subsequent egui draws in the same frame.
    let t = select(0.0, 1.0, vi == 1u || vi == 2u || vi == 4u);
    let s = select(-1.0, 1.0, vi == 2u || vi == 4u || vi == 5u);
    let base = select(ca, cb, t > 0.5);
    // A line thinner than a pixel is drawn a pixel wide, faded by the width it lacks: a narrower
    // quad covers no pixel centre when it falls between two rows, so without multisampling thin
    // lines (the grid's) came and went as the view zoomed (#2823).
    // The top bit marks a lifted highlight (`GpuScene::lifted_line`, `lifted_width`); a plain
    // line's slot is its width as an f32, and a thread stroke's holds its sizes (`hatch_width`).
    let lifted = (wbits & 0x80000000u) != 0u;
    var wa = bitcast<f32>(wbits);
    if (lifted) { wa = f32((wbits >> 24u) & 127u) / 8.0; }
    if (sided) { wa = select(MODEL_EDGE, 1.2, (wbits & 0x02000000u) != 0u); }
    if (is_hatch(wbits)) { wa = HATCH_WIDTH; }
    // Shaded styles only (`screen.w`): a wireframe is nothing but its edges.
    if (wa == MODEL_EDGE && u.screen.w > 0.5 && in_studio()) { wa *= STUDIO_EDGE; }
    let wd = max(wa, 1.0);
    let off = nrm * s * wd * 0.5 + dir * (t * 2.0 - 1.0) * wd * 0.5;
    let entry = palette_entry(c);
    var z = base.z;
    var hide = false;
    if (sided || (lifted && base.w > 1e-6)) {
        let na = turned_by(m, octahedral(wbits & 4095u));
        let nb = turned_by(m, octahedral((wbits >> 12u) & 4095u));
        if (sided) {
            hide = !sectioned() && (entry.y & 0x80000000u) != 0u && edge_faces_behind((wbits & 0x01000000u) != 0u, na, nb, a, b);
        } else {
            let p = select(pa, pb, t > 0.5);
            let g = grazing(p, na, nb);
            z = lifted_z(p, base, wd * 0.5 * g + 1.0, half);
        }
    }
    var o: LOut;
    if (hide) {
        o = no_line();
    } else {
        let col = unpack_color(entry.x);
        o.pos = face_pushed(vec4<f32>(base.xy + off / half * base.w, z, base.w));
        o.wp = select(pa, pb, t > 0.5);
        o.c = vec4<f32>(col.rgb, col.a * (wa / wd) * hatch_fade(own, o.wp, base, len, wd, half));
    }
    return o;
}

@fragment
fn fs_line(i: LOut) -> @location(0) vec4<f32> {
    if (clipped(i.wp)) { discard; }
    return out_color(i.c);
}

struct IOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) a: f32,
    @location(2) wp: vec3<f32>,
};

@group(1) @binding(0) var img_t: texture_2d<f32>;
@group(1) @binding(1) var img_s: sampler;

@vertex
fn vs_img(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) a: f32, @location(3) s: u32) -> IOut {
    var o: IOut;
    // On a face it shows over it: the face is pushed back (`FACE_BIAS`). Moved with its body and
    // placed like its scene, as the face is (`placed_by`). The projected ground shadow is pushed
    // back further than the faces (`GROUND_BIAS`).
    let w = placed_by(placement_motion(s, vec2<u32>(0u)), p);
    o.pos = face_pushed(u.vp * vec4<f32>(w, 1.0));
    o.uv = uv;
    o.a = a;
    o.wp = w;
    return o;
}

@fragment
fn fs_img(i: IOut) -> @location(0) vec4<f32> {
    let c = textureSample(img_t, img_s, i.uv);
    if (clipped(i.wp)) { discard; }
    return out_color(vec4<f32>(c.rgb, c.a * i.a));
}

/// The model's edges' depth alone (`line_depth`): where an edge covers the whole pixel, cut by a
/// section as it is. A line thinner than a pixel (faded by the width it lacks) or a see-through one
/// leaves the rest of the pixel to the faces behind it, so it writes none.
@fragment
fn fs_line_depth(i: LOut) -> @location(0) vec4<f32> {
    if (clipped(i.wp) || i.c.a < 0.999) { discard; }
    return vec4<f32>(0.0);
}

/// Lines the section never cuts (the grid, highlights drawn on top).
@fragment
fn fs_line_all(i: LOut) -> @location(0) vec4<f32> {
    return out_color(i.c);
}

// A round ink segment on a depth plane. Its screen radius and depth are evaluated at the
// closest point along the projected centerline, including the two end caps.
struct InkOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) xy: vec2<f32>, // clip w is 1, so this interpolates linearly on WebGL2 too
    @location(1) @interpolate(flat) line: vec3<f32>, // screen length and the endpoint radii
    @location(2) @interpolate(flat) depth: vec4<f32>, // endpoint depths, then reciprocal w
    @location(3) @interpolate(flat) a: vec3<f32>,
    @location(4) @interpolate(flat) b: vec3<f32>,
    @location(5) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_ink(@builtin(vertex_index) vi: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>, @location(2) c: u32, @location(3) wbits: u32) -> InkOut {
    let width = bitcast<f32>(wbits);
    var pa = a;
    var pb = b;
    var ca = u.vp * vec4<f32>(a, 1.0);
    var cb = u.vp * vec4<f32>(b, 1.0);
    let za = near_z(ca);
    let zb = near_z(cb);
    if (za < 0.0 && zb >= 0.0) {
        let t = za / (za - zb);
        pa = mix(a, b, t);
        ca = mix(ca, cb, t);
    } else if (zb < 0.0 && za >= 0.0) {
        let t = zb / (zb - za);
        pb = mix(b, a, t);
        cb = mix(cb, ca, t);
    }
    let half = u.screen.xy * 0.5;
    let iw = 1.0 / max(vec2<f32>(ca.w, cb.w), vec2<f32>(1e-6));
    let sa = ca.xy * iw.x * half;
    let sb = cb.xy * iw.y * half;
    let delta = sb - sa;
    let length_px = length(delta);
    let dir = select(vec2<f32>(1.0, 0.0), delta / max(length_px, 1e-6), length_px > 1e-6);
    let nrm = vec2<f32>(-dir.y, dir.x);
    let radii = min(select(vec2<f32>(width), -width * iw, width < 0.0) * 0.5, vec2<f32>(512.0));
    let extent = max(max(radii.x, radii.y), 0.5);
    let right = array<f32, 6>(0.0, 1.0, 1.0, 0.0, 1.0, 0.0)[vi];
    let side = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0)[vi];
    let x = mix(-extent, length_px + extent, right);
    let y = side * extent;
    var out: InkOut;
    let p = sa + x * dir + y * nrm;
    out.pos = vec4<f32>(p / half, 0.5, 1.0);
    if (za < 0.0 && zb < 0.0) { out.pos = vec4<f32>(2.0, 2.0, 0.5, 1.0); }
    out.xy = vec2<f32>(x, y);
    out.line = vec3<f32>(length_px, radii);
    out.depth = vec4<f32>(ca.z * iw.x, cb.z * iw.y, iw);
    out.a = pa;
    out.b = pb;
    out.color = palette(c);
    return out;
}

struct InkPixel {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

fn ink_pixel(i: InkOut) -> InkPixel {
    let x = clamp(i.xy.x, 0.0, i.line.x);
    let closest_b = select((i.depth.y < i.depth.x), (i.depth.y > i.depth.x), reversed());
    let t = select(select(0.0, 1.0, closest_b), x / max(i.line.x, 1e-6), i.line.x > 1e-6);
    let radius = mix(i.line.y, i.line.z, t);
    let draw_radius = max(radius, 0.5);
    let alpha = i.color.a * (radius / draw_radius);
    if (alpha <= 0.0) { discard; }
    if (length(vec2<f32>(i.xy.x - x, i.xy.y)) > draw_radius) { discard; }
    let depth = mix(i.depth.x, i.depth.y, t);
    if (!(depth >= 0.0 && depth <= 1.0)) { discard; }
    let world_t = t * i.depth.w / mix(i.depth.z, i.depth.w, t);
    if (clipped(mix(i.a, i.b, world_t))) { discard; }
    let across = i.xy.y / draw_radius;
    var out: InkPixel;
    out.color = out_color(vec4<f32>(i.color.rgb * (1.0 - 0.20 * across * across), alpha));
    out.depth = depth;
    return out;
}

@fragment
fn fs_ink(i: InkOut) -> InkPixel {
    let pixel = ink_pixel(i);
    if (pixel.color.a < 1.0) { discard; }
    return pixel;
}

@fragment
fn fs_ink_fractional(i: InkOut) -> InkPixel {
    let pixel = ink_pixel(i);
    if (pixel.color.a >= 1.0) { discard; }
    return pixel;
}

@fragment
fn fs_ink_no_depth(i: InkOut) -> @location(0) vec4<f32> {
    return ink_pixel(i).color;
}

// Point clouds and their cells (`view/clouds.rs`): dots, segments as beads (or lines when they
// have no size) and triangles, from one record per element. The cloud's style colours them by
// their own colour, a ramp or a palette, and shows only those whose filtered values lie in its
// ranges or sets; values vary across an element, so a range cuts it where its value crosses an end.

struct Cloud {
    style: vec4<f32>,               // x: colour (0 own, 1 ramp, 2 palette), y: dot size (px), z, w: ramp range
    filters: array<vec4<f32>, 4>,   // x: kind (0 off, 1 range y…z, 2 whole values y + i for the bits i of w)
};
@group(1) @binding(3) var<uniform> cloud: Cloud;

struct CIn {
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
    @location(2) c: vec3<f32>,
    @location(8) before: vec3<f32>,
    @location(9) after: vec3<f32>,
    @location(3) v: vec3<f32>,
    @location(4) f0: vec3<f32>,
    @location(5) f1: vec3<f32>,
    @location(10) f2: vec3<f32>,
    @location(11) f3: vec3<f32>,
    @location(6) size: vec2<f32>,
    @location(7) rgb: vec4<f32>,
};

struct COut {
    @builtin(position) pos: vec4<f32>,
    @location(0) wp: vec3<f32>,
    @location(1) n: vec3<f32>,     // zero: not lit
    @location(2) v: f32,
    @location(3) f: vec4<f32>,
    @location(4) rgb: vec3<f32>,
    @location(5) at: vec2<f32>,    // a dot's place on its disc
    @location(6) @interpolate(flat) has: u32,
};

fn cloud_out(i: CIn, w: vec3<f32>, wp: vec3<f32>, pos: vec4<f32>, n: vec3<f32>) -> COut {
    var o: COut;
    o.pos = pos;
    o.wp = wp;
    o.n = n;
    o.v = dot(w, i.v);
    o.f = vec4<f32>(dot(w, i.f0), dot(w, i.f1), dot(w, i.f2), dot(w, i.f3));
    o.rgb = i.rgb.rgb;
    o.at = vec2<f32>(0.0);
    o.has = u32(round(i.rgb.a * 255.0));
    return o;
}

fn behind(c: vec4<f32>) -> bool {
    return near_z(c) < 0.0;
}

@vertex
fn vs_cloud_dot(@builtin(vertex_index) vi: u32, i: CIn) -> COut {
    var xs = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    var ys = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    let at = vec2<f32>(xs[vi], ys[vi]);
    let size = max(cloud.style.y, 1.0);
    let centre = u.vp * vec4<f32>(i.a, 1.0);
    var pos = vec4<f32>(centre.xy + at * size / u.screen.xy * centre.w, centre.z, centre.w);
    if (behind(centre)) { pos = vec4<f32>(0.0, 0.0, 0.0, -1.0); }
    var o = cloud_out(i, vec3<f32>(1.0, 0.0, 0.0), i.a, pos, vec3<f32>(0.0));
    // Dots under two pixels are squares: a disc that small loses its centre pixel.
    o.at = at * select(1.0, 0.0, size < 2.0);
    return o;
}

/// The least half-width of a segment on screen, in pixels.
const MIN_HALF_PX: f32 = 0.75;

/// The frame of a bead along `d`: along it, across it level, and up, its height axis.
fn bead_frame(d: vec3<f32>) -> mat3x3<f32> {
    var t = vec3<f32>(1.0, 0.0, 0.0);
    if (length(d) > 1e-9) { t = d / length(d); }
    var side = cross(vec3<f32>(0.0, 0.0, 1.0), t);
    if (length(side) < 1e-6) { side = vec3<f32>(1.0, 0.0, 0.0); }
    side = normalize(side);
    return mat3x3<f32>(t, side, cross(t, side));
}

/// Corner `j` (0…9) of a bead's cross-section, a stadium: its place across and up, and its
/// normal. Corners 0…4 go up the right half-disc, 5…9 down the left one, so 4–5 is the flat top
/// and 9–0 the flat bottom.
fn stadium(j: u32, size: vec2<f32>) -> vec4<f32> {
    let k = j % 10u;
    let right = k < 5u;
    let a = -1.5707963 + 0.7853982 * f32(k % 5u) + select(3.1415927, 0.0, right);
    let r = 0.5 * size.y;
    let flat_half = 0.5 * max(size.x - size.y, 0.0);
    return vec4<f32>(select(-flat_half, flat_half, right) + r * cos(a), r * sin(a), cos(a), sin(a));
}

/// Whether filter `f` keeps the value `v`.
fn cloud_keeps(f: vec4<f32>, v: f32) -> bool {
    if (f.x < 0.5) { return true; }
    if (f.x < 1.5) { return v >= f.y && v <= f.z; }
    let k = i32(round(v)) - i32(round(f.y));
    return k >= 0 && k < 32 && ((bitcast<u32>(f.w) >> u32(k)) & 1u) != 0u;
}

/// Whether filter `f` leaves out a whole element with values `v` at its corners: all on one
/// side of a range, or one value at every corner, not kept. A set of values with corners that
/// differ may keep part of the element: its fragments decide.
fn cloud_drops(f: vec4<f32>, v: vec3<f32>) -> bool {
    if (f.x > 1.5) { return all(v == vec3<f32>(v.x)) && !cloud_keeps(f, v.x); }
    return f.x > 0.5 && (all(v < vec3<f32>(f.y)) || all(v > vec3<f32>(f.z)));
}

/// Whether a filter leaves out the whole element.
fn filtered_out(i: CIn) -> bool {
    let has = u32(round(i.rgb.a * 255.0));
    let values = array<vec3<f32>, 4>(i.f0, i.f1, i.f2, i.f3);
    for (var k = 0u; k < 4u; k++) {
        if (((has >> k) & 1u) != 0u && cloud_drops(cloud.filters[k], values[k])) { return true; }
    }
    return false;
}

/// The part in front of the near plane of the segment between clip-space `a` and `b`, as
/// fractions of it from `a`; empty (first above second) when all of it is behind. Clip-space
/// coordinates are affine along a line, so the crossing is exact.
fn in_front(a: vec4<f32>, b: vec4<f32>) -> vec2<f32> {
    let za = near_z(a);
    let zb = near_z(b);
    if (za < 0.0 && zb < 0.0) { return vec2<f32>(1.0, 0.0); }
    let t = za / (za - zb);
    return vec2<f32>(select(0.0, t, za < 0.0), select(1.0, t, zb < 0.0));
}

@vertex
fn vs_cloud_segment(@builtin(vertex_index) vi: u32, i: CIn) -> COut {
    // Corner `vi % 10` of the cross-section at the start (`vi < 10`) or the end; the index
    // buffer joins them into the bead's sides.
    let pa = u.vp * vec4<f32>(i.a, 1.0);
    let pb = u.vp * vec4<f32>(i.b, 1.0);
    let part = in_front(pa, pb);
    if (filtered_out(i) || part.x > part.y) {
        return cloud_out(i, vec3<f32>(1.0, 0.0, 0.0), i.a, vec4<f32>(0.0, 0.0, 0.0, -1.0), vec3<f32>(0.0));
    }
    // Where the near plane cuts it, the bead ends there, square; its numbers are exact at `e`.
    let at_end = vi >= 10u;
    let e = select(part.x, part.y, at_end);
    let cut = e != select(0.0, 1.0, at_end);
    let f = bead_frame(i.b - i.a);
    let c = stadium(vi % 10u, i.size);
    let axis = mix(i.a, i.b, e);
    // Where it meets the next or the previous bead, the cross-section lies in the plane halfway
    // between their directions, stretched across to keep its width: both beads end on the same
    // section. A turn sharper than 120° ends square instead.
    let other = select(i.a - i.before, i.after - i.b, at_end);
    var across_dir = f[1];
    var stretch = 1.0;
    if (!cut && length(other) > 1e-9) {
        let g = bead_frame(other);
        let mid = f[1] + g[1];
        if (length(mid) > 1e-6 && dot(normalize(mid), f[1]) > 0.5) {
            across_dir = normalize(mid);
            stretch = 1.0 / dot(across_dir, f[1]);
        }
    }
    let wp = axis + across_dir * (c.x * stretch) + f[2] * c.y;
    let ca = u.vp * vec4<f32>(axis, 1.0);
    let cw = u.vp * vec4<f32>(wp, 1.0);
    let half = u.screen.xy * 0.5;
    var pos = cw;
    // At least a pixel and a half across: a bead seen from afar, or a line without size. A corner
    // behind the eye has no place on the screen and needs no widening: the rasteriser clips it.
    if (cw.w > 0.0) {
        let c0 = mix(pa, pb, part.x);
        let c1 = mix(pa, pb, part.y);
        let along = (c1.xy / c1.w - c0.xy / c0.w) * half;
        var across = vec2<f32>(-along.y, along.x);
        if (length(across) < 1e-6) { across = vec2<f32>(1.0, 0.0); }
        across = normalize(across);
        var px = (cw.xy / cw.w - ca.xy / ca.w) * half;
        if (length(px) < MIN_HALF_PX * abs(c.z)) {
            px = across * c.z * MIN_HALF_PX;
            pos = vec4<f32>((ca.xy / ca.w + px / half) * cw.w, cw.z, cw.w);
        }
    }
    let n = select(f[1] * c.z + f[2] * c.w, vec3<f32>(0.0), i.size.y <= 0.0);
    return cloud_out(i, vec3<f32>(1.0 - e, e, 0.0), wp, pos, n);
}

@vertex
fn vs_cloud_triangle(@builtin(vertex_index) vi: u32, i: CIn) -> COut {
    // Not `w[vi] = 1.0`: the Windows D3D12 shader compiler cannot write through a dynamic vector index.
    let w = vec3<f32>(f32(vi == 0u), f32(vi == 1u), f32(vi == 2u));
    let wp = i.a * w.x + i.b * w.y + i.c * w.z;
    var n = cross(i.b - i.a, i.c - i.a);
    if (length(n) > 0.0) { n = normalize(n); }
    // The true clip-space corner, even behind the eye: the rasteriser clips a triangle exactly.
    return cloud_out(i, w, wp, u.vp * vec4<f32>(wp, 1.0), n);
}

fn cloud_ramp(t: f32) -> vec3<f32> {
    var stops = array<vec3<f32>, 5>(
        vec3<f32>(40.0, 70.0, 200.0), vec3<f32>(30.0, 170.0, 230.0), vec3<f32>(60.0, 200.0, 90.0),
        vec3<f32>(240.0, 220.0, 60.0), vec3<f32>(230.0, 70.0, 50.0));
    let k = clamp(t, 0.0, 1.0) * 4.0;
    let j = min(u32(k), 3u);
    return mix(stops[j], stops[j + 1u], k - f32(j)) / 255.0;
}

fn cloud_palette(v: f32) -> vec3<f32> {
    var colours = array<vec3<f32>, 10>(
        vec3<f32>(240.0, 140.0, 40.0), vec3<f32>(245.0, 205.0, 65.0), vec3<f32>(230.0, 65.0, 65.0),
        vec3<f32>(165.0, 75.0, 190.0), vec3<f32>(65.0, 190.0, 115.0), vec3<f32>(75.0, 150.0, 220.0),
        vec3<f32>(240.0, 120.0, 180.0), vec3<f32>(140.0, 105.0, 75.0), vec3<f32>(120.0, 215.0, 215.0),
        vec3<f32>(190.0, 190.0, 80.0));
    if (v < -0.5) { return vec3<f32>(150.0, 160.0, 176.0) / 255.0; }
    return colours[u32(round(v)) % 10u] / 255.0;
}


@fragment
fn fs_cloud(o: COut) -> @location(0) vec4<f32> {
    var out = clipped(o.wp) || dot(o.at, o.at) > 1.0;
    for (var k = 0u; k < 4u; k++) {
        out = out || (((o.has >> k) & 1u) != 0u && !cloud_keeps(cloud.filters[k], o.f[k]));
    }
    if (out) { discard; }
    var c = o.rgb;
    let mode = cloud.style.x;
    if ((o.has & 16u) != 0u && mode > 1.5) {
        c = cloud_palette(o.v);
    } else if ((o.has & 16u) != 0u && mode > 0.5) {
        c = cloud_ramp((o.v - cloud.style.z) / max(cloud.style.w - cloud.style.z, 1e-12));
    }
    if (length(o.n) > 0.5) {
        c = c * (0.45 + 0.55 * abs(dot(normalize(o.n), normalize(u.back.xyz))));
    }
    return out_color(vec4<f32>(c, 1.0));
}
