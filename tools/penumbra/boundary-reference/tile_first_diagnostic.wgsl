// Requires native_sample_audit from tile_sample_audit.wgsl.
// The first nonzero flags fix an ordinal forever; it is not a bounce index.
fn native_sample_audit_first(previous:vec4<f32>, submitted:u32, ray_flags:u32, rgba:vec4<f32>)->vec4<f32> {
    var new_audit=native_sample_audit(previous,submitted,ray_flags,rgba);
    new_audit.w=previous.w;
    if previous.w==0.0 && (new_audit.y!=0.0 || new_audit.z!=0.0) {
        new_audit.w=f32(submitted+1u);
    }
    return new_audit;
}
