// Trace-only receipt through the Wavefront BVH and its normal hit predicates.
struct BondProbeRay { origin:vec4<f32>, direction:vec4<f32> };
struct BondProbeResult { point:vec4<f32>, tag:vec4<u32> };
@group(0) @binding(8) var<storage,read> bond_probe_rays:array<BondProbeRay>;
@group(0) @binding(9) var<storage,read_write> bond_probe_hits:array<BondProbeResult>;

@compute @workgroup_size(64)
fn bond_probe(@builtin(global_invocation_id) id:vec3<u32>){
    let i=id.x;
    if i>=arrayLength(&bond_probe_rays){return;}
    let q=bond_probe_rays[i];
    let h=trace(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0));
    if h.index>=arrayLength(&triangles) {
        bond_probe_hits[i]=BondProbeResult(vec4(0.0),vec4(0u,0u,h.error|1u,0u));
        return;
    }
    let primitive=triangles[h.index];
    bond_probe_hits[i]=BondProbeResult(vec4(q.origin.xyz+q.direction.xyz*h.distance,h.distance),
        vec4(u32(primitive.a.w),u32(primitive.na.x),h.error,0u));
}
