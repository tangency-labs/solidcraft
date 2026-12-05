// Run-scoped proposals in receiver-to-light facet order. This never stores
// a verified path, visibility, radiance, or per-receiver material result.
struct DeltaLightCache {
    next: atomic<u32>,
    pairs: array<vec2<u32>>,
};
@group(0) @binding(8) var<storage, read_write> delta_light_cache: DeltaLightCache;

fn delta_cached_pair(i:u32)->vec2<u32> {
    return delta_light_cache.pairs[i];
}

fn delta_cache_ready()->bool {
    return atomicLoad(&delta_light_cache.next)>=DELTA_SCOUT_PER_ENDPOINT;
}

@compute @workgroup_size(64)
fn build_delta_light_cache() {
    // Every invocation claims one stable projection ordinal and writes
    // only its own slot. GPU scheduling cannot reorder later candidates.
    let i=atomicAdd(&delta_light_cache.next,1u);
    if i>=DELTA_SCOUT_PER_ENDPOINT {return;}
    let glass=camera.optical[0];
    let source=studio.lights[0].position.xyz;
    let footprint=delta_scout_footprint(glass.lo.xyz,glass.hi.xyz,source);
    var pair=vec2(MISS);
    if footprint.valid {
        let aim=delta_scout_projected(footprint,i);
        pair=delta_mesh_pair(source,aim,glass.attenuation_ior.w,glass.lo.w,MISS).yx;
    }
    delta_light_cache.pairs[i]=pair;
}
