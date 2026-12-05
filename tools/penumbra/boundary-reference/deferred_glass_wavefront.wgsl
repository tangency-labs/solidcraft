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
    reason: u32, // 1 uncertain interval, 2 interior miss/non-mesh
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
};
struct GlassHandoff {
    epoch: u32,
    count_limit: u32,
    overflow: atomic<u32>,
    reserved: u32,
    pending: array<ParkedGlass,2>,
    answers: array<GlassAnswer,2>,
};
@group(0) @binding(8) var<storage, read_write> glass_handoff: GlassHandoff;

fn inside_candidate_proof(t: Triangle, ray: Ray) -> vec4<f32> {
    return evaluate(WordLane(vec4(0u),vec4(bitcast<vec3<u32>>(ray.o.xyz),0u),
        vec4(bitcast<vec3<u32>>(ray.transport_low.xyz),0u),vec4(0u),
        vec4(bitcast<vec3<u32>>(ray.d.xyz),0u),vec4(bitcast<vec3<u32>>(t.a.xyz),0u),
        vec4(bitcast<vec3<u32>>(t.b.xyz),0u),vec4(bitcast<vec3<u32>>(t.c.xyz),0u)));
}

fn glass_wait(i: u32, ray: Ray, hit: Hit) -> bool {
    if ray.medium.w <= 0.0 { return false; }
    var reason = 2u;
    if hit.error == 0u && hit.index < arrayLength(&triangles) {
        let t = triangles[hit.index];
        if t.a.w == ray.medium.w && t.glass.w > 0.0 && t.brush.x > 0.0 {
            let proof = inside_candidate_proof(t,ray);
            if proof.x == 1.0 && proof.y == 0.0 &&
               proof.z <= hit.distance && hit.distance <= proof.w { return false; }
            reason = 1u;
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

fn valid_glass_answer(i: u32) -> bool {
    let parked = glass_handoff.pending[i];
    let answer = glass_handoff.answers[i];
    if parked.state != 1u || answer.proved != 1u ||
       answer.epoch != parked.epoch || parked.epoch != glass_handoff.epoch ||
       answer.sample != parked.sample || answer.sample != camera.dims.w ||
       answer.pixel != parked.pixel || answer.pixel != full_film_index(full_film_xy(i)) ||
       answer.source != parked.source || answer.owner_bits != parked.owner_bits ||
       answer.primitive == answer.source || answer.primitive >= arrayLength(&triangles) ||
       !(answer.t > 0.0 && answer.t < FAR) { return false; }
    let ray = rays[i];
    if ray.state.y != parked.source || bitcast<u32>(ray.medium.w) != parked.owner_bits ||
       !(ray.medium.w > 0.0) || ray.state.w != 0u { return false; }
    let t = triangles[answer.primitive];
    if t.glass.w <= 0.0 || t.brush.x <= 0.0 || t.a.w != ray.medium.w ||
       dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),ray.d.xyz) <= 0.0 { return false; }
    return true;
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
        rays[i] = install_intersection(rays[i],Hit(answer.t,answer.primitive,0u));
        glass_handoff.pending[i].state = 2u;
    }
}
