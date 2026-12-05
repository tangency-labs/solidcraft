// Isolated automatic interval gate for a two-path closed-glass qualification.
// No edit to the ordinary wavefront profile or its binding layout.
struct ParkedGlass {
    state: u32, // 0 ordinary, 1 awaiting exact, 2 ready
    epoch: u32,
    sample: u32,
    pixel: u32,
    source: u32,
    owner_bits: u32,
    nominal: u32,
    reason: u32, // 1 nominal uncertainty, 2 miss/non-mesh, 3 rival, 4 unproved source
};
struct GlassAnswer {
    epoch: u32,
    sample: u32,
    pixel: u32,
    source: u32,
    owner_bits: u32,
    primitive: u32,
    t: f32,
    proved: u32,
    source_hi: vec4<f32>, // w: signed travel low word
    source_lo: vec4<f32>, // w: nonnegative travel radius
    source_radius: vec4<f32>,
    hit_hi: vec4<f32>,
    hit_lo: vec4<f32>,
    hit_radius: vec4<f32>,
};
struct GlassHandoff {
    epoch: u32,
    count_limit: u32,
    overflow: atomic<u32>,
    inventory_limit: u32, // 0 selects the old nominal-only control
    pending: array<ParkedGlass,2>,
    answers: array<GlassAnswer,2>,
    carry_radius: array<vec4<f32>,2>, // survives clearing the bounce reply
};
@group(0) @binding(8) var<storage, read_write> glass_handoff: GlassHandoff;

fn inside_candidate_proof(t: Triangle, ray: Ray, radius: vec3<f32>) -> vec4<f32> {
    return evaluate(WordLane(vec4(0u),vec4(bitcast<vec3<u32>>(ray.o.xyz),0u),
        vec4(bitcast<vec3<u32>>(ray.transport_low.xyz),0u),vec4(bitcast<vec3<u32>>(radius),0u),
        vec4(bitcast<vec3<u32>>(ray.d.xyz),0u),vec4(bitcast<vec3<u32>>(t.a.xyz),0u),
        vec4(bitcast<vec3<u32>>(t.b.xyz),0u),vec4(bitcast<vec3<u32>>(t.c.xyz),0u)));
}

fn inventory_separates_on_axis(hi: f32, lo: f32, radius: f32, d: f32,
                               a: f32, b: f32, c: f32, upper: f32) -> bool {
    // All coordinates are checked before using this interval. A projection
    // can exclude a facet only on strict separation; touching survives.
    let origin = iadd(iadd(vec2(hi), vec2(lo)), vec2(-radius, radius));
    let swept = iadd(origin, imul(vec2(d), vec2(0.0, upper)));
    return swept.y < min(a,min(b,c)) || swept.x > max(a,max(b,c));
}

fn inventory_bounds_miss(t: Triangle, ray: Ray, radius: vec3<f32>, upper: f32) -> bool {
    let hi = ray.o.xyz;
    let lo = ray.transport_low.xyz;
    let d = ray.d.xyz;
    if !(valid(hi) && valid(lo) && valid(radius) && all(radius >= vec3(0.0)) &&
         valid(d) && valid(t.a.xyz) && valid(t.b.xyz) && valid(t.c.xyz)) { return false; }
    // A flusher can compare subnormal words as zero before valid(); do not
    // let that establish authority to exclude any part of the geometry.
    if subnormal(bitcast<vec3<u32>>(hi)) || subnormal(bitcast<vec3<u32>>(lo)) ||
       subnormal(bitcast<vec3<u32>>(radius)) || subnormal(bitcast<vec3<u32>>(d)) ||
       subnormal(bitcast<vec3<u32>>(t.a.xyz)) || subnormal(bitcast<vec3<u32>>(t.b.xyz)) ||
       subnormal(bitcast<vec3<u32>>(t.c.xyz)) { return false; }
    for (var axis = 0u; axis < 3u; axis++) {
        if inventory_separates_on_axis(hi[axis],lo[axis],radius[axis],d[axis],
                                       t.a[axis],t.b[axis],t.c[axis],upper) { return true; }
    }
    return false;
}

// Walk every triangle in this small immutable fixture, not a caller mask
// or the nominal BVH leaf alone. Source identity is only diagnostic here:
// it never grants permission to skip an uncertain or positive source hit.
fn glass_inventory_reason(ray: Ray, nominal: u32, upper: f32, radius: vec3<f32>) -> u32 {
    var source_unproved = false;
    for (var k = 0u; k < arrayLength(&triangles); k++) {
        if k == nominal { continue; }
        let facet = triangles[k];
        if inventory_bounds_miss(facet,ray,radius,upper) { continue; }
        let proof = inside_candidate_proof(facet,ray,radius);
        // Only a proved miss or strictly later lower bound can be discarded.
        if proof.x == 0.0 || (proof.x == 1.0 && proof.z > upper) { continue; }
        if k != ray.state.y { return 3u; }
        source_unproved = true;
    }
    return select(0u, 4u, source_unproved);
}

fn glass_wait(i: u32, ray: Ray, hit: Hit) -> bool {
    if ray.medium.w <= 0.0 { return false; }
    var reason = 2u;
    if i >= 2u { atomicOr(&glass_handoff.overflow,1u); return true; }
    let bound = glass_handoff.inventory_limit;
    if bound != 0u && (bound > 16u || arrayLength(&triangles) > bound) {
        atomicOr(&glass_handoff.overflow,2u);
        return true;
    }
    if hit.error == 0u && hit.index < arrayLength(&triangles) {
        let t = triangles[hit.index];
        if t.a.w == ray.medium.w && t.glass.w > 0.0 && t.brush.x > 0.0 {
            let proof = inside_candidate_proof(t,ray,glass_handoff.carry_radius[i].xyz);
            reason = 1u;
            if proof.x == 1.0 && proof.y == 0.0 &&
               proof.z <= hit.distance && hit.distance <= proof.w {
                if bound == 0u { return false; }
                reason = glass_inventory_reason(ray, hit.index, proof.w, glass_handoff.carry_radius[i].xyz);
                if reason == 0u { return false; }
            }
        }
    }
    // This fixture is deliberately bounded to two slots. Let submission fail
    // on an invalid capacity rather than allowing a deferred path to shade.
    if i >= min(glass_handoff.count_limit,2u) {
        atomicOr(&glass_handoff.overflow,1u);
        return true;
    }
    glass_handoff.pending[i] = ParkedGlass(1u,glass_handoff.epoch,camera.dims.w,
        full_film_index(full_film_xy(i)),ray.state.y,bitcast<u32>(ray.medium.w),hit.index,reason);
    return true;
}

fn finite_words(words: vec4<f32>) -> bool {
    return all(abs(words) <= vec4(1e6));
}

fn glass_split_normalized(hi: vec3<f32>, lo: vec3<f32>, r: vec3<f32>) -> bool {
    // Conservatively allow a few F32 ULPs and a normal-number floor. This is
    // a wire shape check, not authority to replace any geometry information.
    let floor_pad = vec3(4.0 * MIN_NORMAL);
    return all(abs(lo) <= 8e-7 * abs(hi) + floor_pad) &&
           all(r <= 8e-7 * abs(lo) + floor_pad);
}

fn deferred_exit_ready(i: u32, primitive: u32) -> bool {
    if i >= min(glass_handoff.count_limit,2u) { return false; }
    return glass_handoff.pending[i].state == 2u &&
           glass_handoff.answers[i].primitive == primitive;
}

fn deferred_exit_attenuation(i: u32, primitive: u32, sigma: vec3<f32>) -> vec3<f32> {
    if !deferred_exit_ready(i,primitive) { return vec3(1.0); }
    // Signed low term corrects travel already accounted for by normal shading.
    // The CPU certificate separately bounds the unrepresented remainder.
    return exp(-sigma * glass_handoff.answers[i].source_hi.w);
}

fn deferred_exit_anchor(i: u32, primitive: u32, normal: ShellPoint) -> ShellPoint {
    if i >= 2u { return normal; }
    if !deferred_exit_ready(i,primitive) {
        glass_handoff.carry_radius[i] = vec4(0.0);
        return normal;
    }
    let a = glass_handoff.answers[i];
    glass_handoff.carry_radius[i] = a.hit_radius;
    return ShellPoint(a.hit_hi.xyz,a.hit_lo.xyz);
}

fn glass_enclosed_point(hi: vec3<f32>, lo: vec3<f32>, r: vec3<f32>) -> V {
    let residual = V(vec2(-r.x,r.x),vec2(-r.y,r.y),vec2(-r.z,r.z));
    return vadd(vadd(vconst(hi),vconst(lo)),residual);
}

fn glass_span_overlap(a: vec2<f32>, b: vec2<f32>) -> bool {
    return a.x <= b.y && b.x <= a.y;
}

fn glass_plane_covers(p: V, t: Triangle) -> bool {
    let a = vconst(t.a.xyz);
    let p0 = vsub(p,a);
    let n = vcross(vsub(vconst(t.b.xyz),a),vsub(vconst(t.c.xyz),a));
    let offset = vdot(n,p0);
    return offset.x <= 0.0 && offset.y >= 0.0;
}

fn glass_geometry_agrees(a: GlassAnswer, direction: vec3<f32>, source: Triangle, exit_face: Triangle) -> bool {
    let origin = glass_enclosed_point(a.source_hi.xyz,a.source_lo.xyz,a.source_radius.xyz);
    let point = glass_enclosed_point(a.hit_hi.xyz,a.hit_lo.xyz,a.hit_radius.xyz);
    let span = iadd(iadd(vec2(a.t),vec2(a.source_hi.w)),vec2(-a.source_lo.w,a.source_lo.w));
    let displacement = V(imul(vec2(direction.x),span),imul(vec2(direction.y),span),imul(vec2(direction.z),span));
    let expected = vadd(origin,displacement);
    // A conservative consistency guard, not a proof of geometry provenance,
    // a first hit, or physical contact. Those are checked by the CPU.
    return glass_span_overlap(expected.x,point.x) &&
           glass_span_overlap(expected.y,point.y) &&
           glass_span_overlap(expected.z,point.z) &&
           glass_plane_covers(origin,source) && glass_plane_covers(point,exit_face);
}

fn valid_glass_answer(i: u32) -> bool {
    let parked = glass_handoff.pending[i];
    let answer = glass_handoff.answers[i];
    if parked.state != 1u || answer.proved != 1u ||
       answer.epoch != parked.epoch || parked.epoch != glass_handoff.epoch ||
       answer.sample != parked.sample || answer.sample != camera.dims.w ||
       answer.pixel != parked.pixel || answer.pixel != full_film_index(full_film_xy(i)) ||
       answer.source != parked.source || answer.owner_bits != parked.owner_bits ||
       answer.primitive == answer.source || answer.primitive >= arrayLength(&triangles) ||
       answer.source >= arrayLength(&triangles) ||
       !(answer.t > 0.0 && answer.t < FAR) ||
       !finite_words(answer.source_hi) || !finite_words(answer.source_lo) ||
       !finite_words(answer.hit_hi) || !finite_words(answer.hit_lo) ||
       !finite_words(answer.source_radius) || !finite_words(answer.hit_radius) ||
       any(answer.source_radius < vec4(0.0)) || any(answer.hit_radius < vec4(0.0)) ||
       !glass_split_normalized(answer.source_hi.xyz,answer.source_lo.xyz,answer.source_radius.xyz) ||
       !glass_split_normalized(answer.hit_hi.xyz,answer.hit_lo.xyz,answer.hit_radius.xyz) ||
       answer.source_lo.w < 0.0 ||
       !glass_split_normalized(vec3(answer.t),vec3(answer.source_hi.w),vec3(answer.source_lo.w)) ||
       abs(answer.source_hi.w) + answer.source_lo.w >= answer.t { return false; }
    let ray = rays[i];
    if ray.state.y != parked.source || bitcast<u32>(ray.medium.w) != parked.owner_bits ||
       !(ray.medium.w > 0.0) || ray.state.w != 0u { return false; }
    let t = triangles[answer.primitive];
    if t.glass.w <= 0.0 || t.brush.x <= 0.0 || t.a.w != ray.medium.w ||
       dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),ray.d.xyz) <= 0.0 { return false; }
    let source = triangles[answer.source];
    return source.glass.w > 0.0 && source.brush.x > 0.0 &&
           source.a.w == ray.medium.w && glass_geometry_agrees(answer,ray.d.xyz,source,t);
}

@compute @workgroup_size(1)
fn resume_glass() {
    if atomicLoad(&glass_handoff.overflow) != 0u { return; }
    // All or nothing: accepting only a prefix must not mutate any Ray.
    for (var i = 0u; i < glass_handoff.count_limit; i++) {
        if i >= 2u { return; }
        if glass_handoff.pending[i].state == 1u && !valid_glass_answer(i) { return; }
    }
    for (var i = 0u; i < glass_handoff.count_limit; i++) {
        if glass_handoff.pending[i].state != 1u { continue; }
        let answer = glass_handoff.answers[i];
        var ray = rays[i];
        ray.o = vec4(answer.source_hi.xyz,ray.o.w);
        ray.transport_low = vec4(answer.source_lo.xyz,0.0);
        ray = install_intersection(ray,Hit(answer.t,answer.primitive,0u));
        ray.hit = vec4(answer.hit_hi.xyz,answer.t);
        rays[i] = ray;
        glass_handoff.pending[i].state = 2u;
    }
}
