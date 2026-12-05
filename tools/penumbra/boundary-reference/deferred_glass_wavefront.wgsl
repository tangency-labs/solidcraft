// Isolated automatic interval gate for closed-glass qualification.
// No edit to the ordinary wavefront profile or its binding layout.
const GLASS_SLOT_CAP: u32 = 2u;
const GLASS_CERTIFY_ALL: bool = false;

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
    proved: u32, // 1 owned glass exit, 2 nominated absorber, 3 nominated mirror, 4 exit after that mirror; 5 physical first exit, 6 rough controlled conductor (mixed diagnostics only)
    source_hi: vec4<f32>, // w: signed travel low word
    source_lo: vec4<f32>, // w: nonnegative travel radius
    source_radius: vec3<f32>,
    capture_low: u32,
    hit_hi: vec4<f32>, // w: separately proved physical travel in mm for mode 2
    hit_lo: vec4<f32>,
    hit_radius: vec3<f32>,
    capture_high: u32,
};
struct GlassHandoff {
    epoch: u32,
    count_limit: u32,
    overflow: atomic<u32>,
    inventory_limit: u32, // 0 selects the old nominal-only control
    pending: array<ParkedGlass,GLASS_SLOT_CAP>,
    answers: array<GlassAnswer,GLASS_SLOT_CAP>,
    carry_radius: array<vec4<f32>,GLASS_SLOT_CAP>, // survives clearing the bounce reply
    support_source: array<vec4<u32>,GLASS_SLOT_CAP>, // exact slot, medium bits, sample, previous epoch
};
@group(0) @binding(8) var<storage, read_write> glass_handoff: GlassHandoff;

fn inside_candidate_proof(t: Triangle, ray: Ray, radius: vec3<f32>) -> vec4<f32> {
    return evaluate(WordLane(vec4(0u),vec4(bitcast<vec3<u32>>(ray.o.xyz),0u),
        vec4(bitcast<vec3<u32>>(ray.transport_low.xyz),0u),vec4(bitcast<vec3<u32>>(radius),0u),
        vec4(bitcast<vec3<u32>>(ray.d.xyz),0u),vec4(bitcast<vec3<u32>>(t.a.xyz),0u),
        vec4(bitcast<vec3<u32>>(t.b.xyz),0u),vec4(bitcast<vec3<u32>>(t.c.xyz),0u)));
}

const INVENTORY_TREE: u32 = 0x80000000u;
const INVENTORY_BAD_LAYOUT: u32 = 5u;
const INVENTORY_NODE_BUDGET: u32 = 6u;
const INVENTORY_STACK_BUDGET: u32 = 7u;

fn supported_inventory_vector(v: vec3<f32>) -> bool {
    // A flusher can compare subnormal words as zero before valid().
    return !subnormal(bitcast<vec3<u32>>(v)) && valid(v);
}

struct InventorySweep {
    spans: V,
    usable: bool,
};

fn swept_axis(hi: f32, lo: f32, radius: f32, d: f32, upper: f32) -> vec2<f32> {
    let origin = iadd(iadd(vec2(hi), vec2(lo)), vec2(-radius, radius));
    return iadd(origin, imul(vec2(d), vec2(0.0, upper)));
}

fn inventory_sweep(ray: Ray, radius: vec3<f32>, upper: f32) -> InventorySweep {
    let hi = ray.o.xyz;
    let lo = ray.transport_low.xyz;
    let d = ray.d.xyz;
    if !(supported_inventory_vector(hi) && supported_inventory_vector(lo) &&
         supported_inventory_vector(radius) && all(radius >= vec3(0.0)) &&
         supported_inventory_vector(d) && upper > 0.0 && upper < 1e12) {
        return InventorySweep(vconst(vec3(0.0)),false);
    }
    return InventorySweep(V(swept_axis(hi.x,lo.x,radius.x,d.x,upper),
                            swept_axis(hi.y,lo.y,radius.y,d.y,upper),
                            swept_axis(hi.z,lo.z,radius.z,d.z,upper)),true);
}

fn inventory_separated(s: InventorySweep, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    if !(s.usable && supported_inventory_vector(lo) &&
         supported_inventory_vector(hi) && all(lo <= hi)) { return false; }
    let lower = vec3(s.spans.x.x,s.spans.y.x,s.spans.z.x);
    let upper = vec3(s.spans.x.y,s.spans.y.y,s.spans.z.y);
    // Strict separation only: exact contact must survive on every axis.
    return any(upper < lo) || any(lower > hi);
}

fn inventory_facet_reason(k: u32, ray: Ray, nominal: u32, upper: f32,
                          radius: vec3<f32>, sweep: InventorySweep) -> u32 {
    if k == nominal { return 0u; }
    let t = triangles[k];
    if supported_inventory_vector(t.a.xyz) && supported_inventory_vector(t.b.xyz) &&
       supported_inventory_vector(t.c.xyz) &&
       inventory_separated(sweep,min(t.a.xyz,min(t.b.xyz,t.c.xyz)),
                           max(t.a.xyz,max(t.b.xyz,t.c.xyz))) { return 0u; }
    let proof = inside_candidate_proof(t,ray,radius);
    if proof.x == 0.0 || (proof.x == 1.0 && proof.z > upper) { return 0u; }
    // A source ID by itself does not consume any zero or positive hit.
    return select(3u,4u,k == ray.state.y);
}

fn glass_inventory_reason(ray: Ray, nominal: u32, upper: f32, radius: vec3<f32>) -> u32 {
    let sweep = inventory_sweep(ray,radius,upper);
    var reason = 0u;
    for (var k = 0u; k < arrayLength(&triangles); k++) {
        let candidate = inventory_facet_reason(k,ray,nominal,upper,radius,sweep);
        if candidate == 3u { return candidate; }
        reason = max(reason,candidate);
    }
    return reason;
}

// The qualification host certifies the exact immutable tree and triangle
// bytes before supplying this flag. Structural safeguards here prevent an
// incomplete bounded walk from claiming all candidates were considered.
fn glass_tree_reason(ray: Ray, nominal: u32, upper: f32, radius: vec3<f32>,
                     budget: u32) -> u32 {
    let sweep = inventory_sweep(ray,radius,upper);
    var stack: array<u32,16>;
    var size = 1u;
    stack[0] = 0u;
    var visits = 0u;
    var reason = 0u;
    let node_count = arrayLength(&nodes);
    let facet_count = arrayLength(&triangles);
    while size > 0u {
        size -= 1u;
        let index = stack[size];
        if index >= node_count { return INVENTORY_BAD_LAYOUT; }
        if visits >= budget { return INVENTORY_NODE_BUDGET; }
        visits += 1u;
        let node = nodes[index];
        if inventory_separated(sweep,node.lo,node.hi) { continue; }
        if node.count == 0u {
            // Increasing child indices prevent self edges and cycles.
            if node.start <= index || node.start >= node_count ||
               node_count - node.start < 2u { return INVENTORY_BAD_LAYOUT; }
            if size > 14u { return INVENTORY_STACK_BUDGET; }
            stack[size] = node.start + 1u;
            stack[size+1u] = node.start;
            size += 2u;
        } else {
            if node.count > 4u || node.start >= facet_count ||
               node.count > facet_count - node.start { return INVENTORY_BAD_LAYOUT; }
            for (var i = 0u; i < node.count; i++) {
                let candidate = inventory_facet_reason(node.start+i,ray,nominal,upper,radius,sweep);
                if candidate == 3u { return candidate; }
                reason = max(reason,candidate);
            }
        }
    }
    return reason;
}

fn is_current_support_source(i: u32, ray: Ray) -> bool {
    if i >= GLASS_SLOT_CAP || glass_handoff.epoch == 0u { return false; }
    let previous = glass_handoff.support_source[i];
    return previous.w > 0u && previous.w == glass_handoff.epoch - 1u &&
        previous.x == ray.state.y && previous.y == bitcast<u32>(ray.medium.w) &&
        previous.z == camera.dims.w;
}

fn glass_wait(i: u32, ray: Ray, hit: Hit) -> bool {
    if ray.medium.w <= 0.0 { return false; }
    var reason = 2u;
    if i >= GLASS_SLOT_CAP { atomicOr(&glass_handoff.overflow,1u); return true; }
    let bound = glass_handoff.inventory_limit;
    let use_tree = (bound & INVENTORY_TREE) != 0u;
    let budget = bound & ~INVENTORY_TREE;
    if (use_tree && (budget == 0u || budget > 512u)) ||
       (!use_tree && bound != 0u && (bound > 16u || arrayLength(&triangles) > bound)) {
        atomicOr(&glass_handoff.overflow,2u);
        return true;
    }
    let after_support = is_current_support_source(i,ray);
    if after_support { reason = 8u; } // prove the next positive event despite nominal classification
    if !GLASS_CERTIFY_ALL && !after_support && hit.error == 0u && hit.index < arrayLength(&triangles) {
        let t = triangles[hit.index];
        if t.a.w == ray.medium.w && t.glass.w > 0.0 && t.brush.x > 0.0 {
            let proof = inside_candidate_proof(t,ray,glass_handoff.carry_radius[i].xyz);
            reason = 1u;
            if proof.x == 1.0 && proof.y == 0.0 &&
               proof.z <= hit.distance && hit.distance <= proof.w {
                if bound == 0u { return false; }
                let radius = glass_handoff.carry_radius[i].xyz;
                if use_tree {
                    reason = glass_tree_reason(ray,hit.index,proof.w,radius,budget);
                    if reason >= INVENTORY_BAD_LAYOUT {
                        // Flags 2 / 4 / 8 distinguish malformed layout,
                        // exhausted visits, and exhausted live stack.
                        atomicOr(&glass_handoff.overflow,2u << (reason - INVENTORY_BAD_LAYOUT));
                        return true;
                    }
                } else {
                    reason = glass_inventory_reason(ray,hit.index,proof.w,radius);
                }
                if reason == 0u { return false; }
            }
        }
    }
    // The qualification preset sets a static slot bound. Let submission fail
    // on an invalid capacity rather than allowing a deferred path to shade.
    if i >= min(glass_handoff.count_limit,GLASS_SLOT_CAP) {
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
    if i >= min(glass_handoff.count_limit,GLASS_SLOT_CAP) { return false; }
    return glass_handoff.pending[i].state == 2u &&
           glass_handoff.answers[i].primitive == primitive;
}

fn deferred_owned_attenuation(i: u32, primitive: u32, sigma: vec3<f32>, incoming: vec3<f32>,
                             normal: vec3<f32>) -> vec3<f32> {
    if !deferred_exit_ready(i,primitive) { return normal; }
    let answer = glass_handoff.answers[i];
    if answer.proved == 4u || answer.proved == 5u {
        return incoming * homogeneous_attenuation(sigma,answer.hit_hi.w);
    }
    // Existing ordinary glass diagnostic uses the signed correction to its
    // original parameter attenuation, unchanged for backwards controls.
    return normal * exp(-sigma * answer.source_hi.w);
}

fn deferred_exit_anchor(i: u32, primitive: u32, normal: ShellPoint) -> ShellPoint {
    if i >= GLASS_SLOT_CAP { return normal; }
    if !deferred_exit_ready(i,primitive) {
        glass_handoff.carry_radius[i] = vec4(0.0);
        return normal;
    }
    let a = glass_handoff.answers[i];
    glass_handoff.carry_radius[i] = vec4(a.hit_radius,0.0);
    if a.proved == 4u || a.proved == 5u {
        glass_handoff.support_source[i] = vec4(0u);
        glass_handoff.pending[i].state = 0u;
    }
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

fn valid_rough_capture(t: Triangle, incident_media: f32) -> bool {
    let n_alpha = camera.optical[0].planes[2];
    let k = camera.optical[0].planes[3];
    // The diagnostic's reserved aging vec4 is not used by shading.
    // These are capture-local IDs, mapped from the nominated roles.
    let pair = camera.aging[38].xy;
    return pair.x > 0.0 && pair.y > 0.0 && pair.x != pair.y &&
           incident_media == pair.x && t.a.w == pair.y &&
           all(n_alpha.xyz >= vec3(.01)) && all(n_alpha.xyz <= vec3(12.0)) &&
           all(k.xyz >= vec3(.01)) && all(k.xyz <= vec3(20.0)) && k.w == 0.0 &&
           n_alpha.w >= .01 && n_alpha.w <= 1.0 && n_alpha.w == t.b.w;
}

fn valid_glass_answer(i: u32) -> bool {
    let parked = glass_handoff.pending[i];
    let answer = glass_handoff.answers[i];
    let physical_first_exit = GLASS_CERTIFY_ALL && answer.proved == 5u;
    let rough_support = GLASS_CERTIFY_ALL && answer.proved == 6u;
    if (GLASS_CERTIFY_ALL && any(vec2(answer.capture_low,answer.capture_high) != camera.optical_upper.zw)) ||
       parked.state != 1u || answer.proved < 1u || (answer.proved > 4u && !physical_first_exit && !rough_support) ||
       answer.epoch != parked.epoch || parked.epoch != glass_handoff.epoch ||
       answer.sample != parked.sample || answer.sample != camera.dims.w ||
       answer.pixel != parked.pixel || answer.pixel != full_film_index(full_film_xy(i)) ||
       answer.source != parked.source || answer.owner_bits != parked.owner_bits ||
       answer.primitive == answer.source || answer.primitive >= arrayLength(&triangles) ||
       answer.source >= arrayLength(&triangles) ||
       !(answer.t > 0.0 && answer.t < FAR) ||
       !finite_words(answer.source_hi) || !finite_words(answer.source_lo) ||
       !finite_words(answer.hit_hi) || !finite_words(answer.hit_lo) ||
       !finite_words(vec4(answer.source_radius,0.0)) || !finite_words(vec4(answer.hit_radius,0.0)) ||
       any(answer.source_radius < vec3(0.0)) || any(answer.hit_radius < vec3(0.0)) ||
       !glass_split_normalized(answer.source_hi.xyz,answer.source_lo.xyz,answer.source_radius.xyz) ||
       !glass_split_normalized(answer.hit_hi.xyz,answer.hit_lo.xyz,answer.hit_radius.xyz) ||
       answer.source_lo.w < 0.0 ||
       !glass_split_normalized(vec3(answer.t),vec3(answer.source_hi.w),vec3(answer.source_lo.w)) ||
       abs(answer.source_hi.w) + answer.source_lo.w >= answer.t { return false; }
    let ray = rays[i];
    if ray.state.y != parked.source || bitcast<u32>(ray.medium.w) != parked.owner_bits ||
       !(ray.medium.w > 0.0) || ray.state.w != 0u { return false; }
    let t = triangles[answer.primitive];
    let facing = dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),ray.d.xyz);
    if answer.proved == 1u || answer.proved == 4u || physical_first_exit {
        if t.glass.w <= 0.0 || t.brush.x <= 0.0 || t.a.w != ray.medium.w || facing <= 0.0 {
            return false;
        }
    } else {
        if any(t.glass != vec4(0.0)) || any(t.brush != vec4(0.0)) ||
           t.a.w == ray.medium.w || t.a.w <= 0.0 || facing >= 0.0 ||
           any(t.color.xyz != vec3(0.0)) || t.color.w != 0.0 ||
           (rough_support && !valid_rough_capture(t,ray.medium.w)) { return false; }
    }
    if answer.proved == 1u {
        if answer.hit_hi.w != 0.0 { return false; }
    } else {
        if !(answer.hit_hi.w > 0.0 && answer.hit_hi.w < 1e6) { return false; }
        // Metric sanity, not the authority for distance. The host proves the
        // physical norm of the exact signed parameter independently.
        let approximate = (answer.t + answer.source_hi.w) * length(ray.d.xyz);
        if !(abs(approximate-answer.hit_hi.w) <= 2e-6*approximate) { return false; }
    }
    let source = triangles[answer.source];
    if answer.proved == 4u {
        if parked.reason != 8u || !is_current_support_source(i,ray) ||
           any(source.glass != vec4(0.0)) || source.a.w == ray.medium.w ||
           dot(cross(source.b.xyz-source.a.xyz,source.c.xyz-source.a.xyz),ray.d.xyz) <= 0.0 {
            return false;
        }
    } else {
        if parked.reason == 8u || source.glass.w <= 0.0 || source.brush.x <= 0.0 ||
           source.a.w != ray.medium.w { return false; }
    }
    return glass_geometry_agrees(answer,ray.d.xyz,source,t);
}

@compute @workgroup_size(1)
fn resume_glass() {
    if atomicLoad(&glass_handoff.overflow) != 0u { return; }
    // All or nothing: accepting only a prefix must not mutate any Ray.
    for (var i = 0u; i < glass_handoff.count_limit; i++) {
        if i >= GLASS_SLOT_CAP { return; }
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


fn deferred_support(i: u32, ray: Ray) -> bool {
    if !deferred_exit_ready(i,ray.state.y) { return false; }
    let a = glass_handoff.answers[i];
    if a.proved != 2u && a.proved != 3u && a.proved != 6u { return false; }
    var stopped = ray;
    stopped.weight = vec4(ray.weight.xyz * homogeneous_attenuation(ray.medium.xyz,a.hit_hi.w),ray.weight.w);
    glass_handoff.pending[i].state = 0u;
    if a.proved == 3u || a.proved == 6u {
        let t = triangles[ray.state.y];
        let normal = normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
        let incident_ior = triangles[a.source].glass.w;
        // Explicit controlled optical constants, not inferred from the
        // actual support's artistic F0 or registered as a material.
        let n = vec3(.24,.42,.71);
        let k = vec3(3.2,2.4,1.8);
        var direction = reflect(ray.d.xyz,normal);
        var energy = vec3(0.0);
        if a.proved == 6u {
            // Reuse the ordinary conductor sampler and the same two
            // material planes as the explicit inset-bond executor. The
            // event reply names geometry and travel, not the material.
            var rng = ray.state.x;
            let u = random(&rng);
            let v = random(&rng);
            let n_alpha = camera.optical[0].planes[2];
            let material_k = camera.optical[0].planes[3].xyz;
            let rough = rough_conductor_draw(normal,-ray.d.xyz,incident_ior,n_alpha.w,n_alpha.xyz,material_k,vec2(u,v));
            stopped.state.x = rng;
            direction = rough.direction;
            energy = rough.weight;
        } else {
            energy = conductor_reflectance(-dot(ray.d.xyz,normal),incident_ior,n,k);
        }
        stopped.weight = vec4(stopped.weight.xyz * energy,stopped.weight.w);
        stopped.o = vec4(a.hit_hi.xyz,ray.o.w);
        stopped.transport_low = vec4(a.hit_lo.xyz,0.0);
        if all(energy == vec3(0.0)) {
            // Below-horizon draw: a null event, not a resampling request.
            rays[i] = stopped;
            return true;
        }
        stopped.d = vec4(direction,1.0);
        glass_handoff.carry_radius[i] = vec4(a.hit_radius,0.0);
        glass_handoff.support_source[i] = vec4(ray.state.y,bitcast<u32>(ray.medium.w),
                                                 camera.dims.w,glass_handoff.epoch);
        let q = atomicAdd(&outgoing.size,1u);
        if q < arrayLength(&outgoing.ids) { outgoing.ids[q] = i; }
        else { stopped.state.w |= 2u; }
    }
    // A black fixture (mode 2) terminates without an enqueue or emission.
    // The test mirror does not invoke ordinary opaque NEE or change medium.
    rays[i] = stopped;
    return true;
}
