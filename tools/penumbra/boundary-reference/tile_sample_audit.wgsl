// Qualification-only lane. One invocation owns one pixel across passes.
// This lane is separate from RGBA and any presentation/coverage guide.
fn native_sample_audit(previous:vec4<f32>, submitted:u32, ray_flags:u32, rgba:vec4<f32>)->vec4<f32> {
    let bad_sample=previous.x!=f32(submitted);
    let finite=all(abs(rgba)<=vec4(3.4028234e38));
    let bad_alpha=finite && (rgba.w<0.0 || rgba.w>1.0);
    let value_bits=u32(!finite) | (u32(bad_alpha)<<1u) |
                   (u32(bad_sample)<<2u) | (u32(finite && any(rgba.xyz<vec3(0.0)))<<3u);
    return vec4(previous.x+1.0, f32(u32(previous.y)|ray_flags), f32(u32(previous.z)|value_bits), 0.0);
}
