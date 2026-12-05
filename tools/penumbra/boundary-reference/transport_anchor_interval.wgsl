// Scope: certify only a selected retained-F32 triangle against an incident ray.
// Requires the interval functions from enclosed_triangle.wgsl (no bindings).
// This is not a complete candidate enumeration or history/medium certificate.
fn transport_probe_front_interval(t:Triangle, o:vec3<f32>, low:vec3<f32>,
                                  d:vec3<f32>, recorded:f32, end:f32)->vec4<f32> {
    let source=WordLane(vec4(0u),vec4(bitcast<vec3<u32>>(o),0u),
                        vec4(bitcast<vec3<u32>>(low),0u),vec4(0u),
                        vec4(bitcast<vec3<u32>>(d),0u),vec4(bitcast<vec3<u32>>(t.a.xyz),0u),
                        vec4(bitcast<vec3<u32>>(t.b.xyz),0u),vec4(bitcast<vec3<u32>>(t.c.xyz),0u));
    let proof=evaluate(source);
    if proof.x==1.0 && proof.y==1.0 &&
       proof.z<=recorded && recorded<=proof.w && proof.w<end {
        return proof;
    }
    return DEFER;
}
