// Standalone qualification gate. No production binding or geometry admission.
// The host owns the immutable Pending buffer, including the complete exact
// certificate translated to conservative ordered ticks on the same ray.
struct Pending {
    key: vec4<u32>,        // submission, geometry generation, ray, retry nonce
    source: vec4<u32>,     // previous owner, facet, side=1 (inward), active medium
    targets: vec4<u32>,    // glass owner/facet, opaque owner/facet
    intervals: vec4<u32>,  // [opaque lower, opaque upper, glass lower, glass upper]
};
struct Receipt {
    key: vec4<u32>,
    source: vec4<u32>,
    event: vec4<u32>,      // [kind, next owner, next facet, facing] (1=entry, 2=exit)
};
@group(0) @binding(0) var<storage, read> pending: array<Pending>;
@group(0) @binding(1) var<storage, read> receipts: array<Receipt>;
@group(0) @binding(2) var<storage, read_write> claims: array<vec4<u32>>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&claims) { return; }
    // Always clear invalid/stale results; each invocation owns its one slot.
    claims[i] = vec4(0u);
    if i >= arrayLength(&pending) || i >= arrayLength(&receipts) { return; }
    let p = pending[i];
    let r = receipts[i];
    if any(p.key == vec4(0u)) || any(p.key != r.key) || any(p.source != r.source) {
        return;
    }
    if p.source.x == 0u || p.source.y == 0u || p.source.z != 1u ||
       p.source.x != p.source.w || p.targets.x != p.source.w ||
       p.targets.z == 0u || p.targets.z == p.targets.x ||
       p.targets.y == 0u || p.targets.w == 0u || p.targets.y == p.source.y ||
       p.targets.w == p.source.y || p.targets.y == p.targets.w {
        return;
    }
    let d = p.intervals;
    if d.x == 0u || d.z == 0u || d.x > d.y || d.z > d.w { return; }
    if d.y < d.z && all(r.event == vec4(1u, p.targets.z, p.targets.w, 1u)) {
        // True opaque entry before glass exit; a reflection stays in glass.
        claims[i] = vec4(1u, p.source.w, p.targets.z, p.targets.w);
    } else if d.w < d.x && all(r.event == vec4(2u, p.targets.x, p.targets.y, 2u)) {
        // Glass exit before opaque entry; transmission becomes exterior.
        claims[i] = vec4(2u, 0u, p.targets.x, p.targets.y);
    }
}
