// Standalone homogeneous-medium fixture after a CPU-certified ownership gate.
// Independent immutable buffers carry preparation and face identity. Not a
// shipping shader, and does not infer a medium from nearest-hit distance.
struct PreparedLeg {
    key: vec4<u32>,
    face: vec4<u32>,        // source owner, source facet, destination owner/facet
    physical: vec4<u32>,    // lower/upper/canonical distance mm bits; mode
    sigma_bits: vec4<u32>,  // RGB inverse mm; owner in w
};
struct FaceReceipt {
    key: vec4<u32>,
    face: vec4<u32>,
    physical: vec4<u32>,    // canonical distance, mode, old medium, reflected medium
};
@group(0) @binding(0) var<storage, read> legs: array<PreparedLeg>;
@group(0) @binding(1) var<storage, read> receipts: array<FaceReceipt>;
@group(0) @binding(2) var<storage, read_write> delivered: array<vec4<u32>>;

fn finite(v: u32) -> bool { return (v & 0x7f800000u) != 0x7f800000u; }

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&delivered) { return; }
    delivered[i] = vec4(0u);
    if i >= arrayLength(&legs) || i >= arrayLength(&receipts) { return; }
    let p = legs[i];
    let r = receipts[i];
    if any(p.key == vec4(0u)) || any(p.key != r.key) || any(p.face != r.face) ||
       any(p.face == vec4(0u)) || p.face.y == p.face.w ||
       p.sigma_bits.w != p.face.x { return; }
    let mode = p.physical.w;
    // 1: opaque reflection in glass. 2: glass exit transmission.
    if (mode == 1u && p.face.x == p.face.z) ||
       (mode == 2u && p.face.x != p.face.z) || (mode != 1u && mode != 2u) { return; }
    let next_medium = select(0u, p.face.x, mode == 1u);
    if any(r.physical != vec4(p.physical.z, mode, p.face.x, next_medium)) { return; }
    let lo = bitcast<f32>(p.physical.x);
    let hi = bitcast<f32>(p.physical.y);
    let mm = bitcast<f32>(p.physical.z);
    let sigma = bitcast<vec3<f32>>(p.sigma_bits.xyz);
    if !finite(p.physical.x) || !finite(p.physical.y) || !finite(p.physical.z) ||
       !(lo > 0.0 && lo <= mm && mm <= hi) ||
       any(sigma < vec3(0.0)) || !finite(p.sigma_bits.x) || !finite(p.sigma_bits.y) ||
       !finite(p.sigma_bits.z) { return; }
    let tau = sigma * mm;
    // Extreme optical depth belongs to a separately qualified numerical lane.
    if any(tau > vec3(80.0)) { return; }
    delivered[i] = vec4(bitcast<vec3<u32>>(exp(-tau)),mode);
}
