// Append ONLY to the explicit, marked planar sheet shader, following
// sheet_shadow_query/scan/commit helper definitions. Ordinary shader keeps
// its exact binding layout and shadow entry. No texture, HDR, aging or
// closed-volume coexistence in this first admitted hard-sun subset.
// Header cleared by the host before each scan/commit dispatch; active
// continuation lanes store the same value 1 (no overflow or sum required).
struct SheetShadowQueries { pending:atomic<u32>, records:array<SheetShadowQuery> };
@group(0) @binding(8) var<storage,read_write> sheet_shadow_queries:SheetShadowQueries;

// Frozen origin/direction/limit are the same NEE segment as ordinary shade.
// After opaque shade the hit record is dead until the next intersect; use
// hit.xy encodes previous primitive, hit.zw encodes crossed marked bodies.
// Split u32 into exact finite 16-bit halves; no NaN or subnormal bitcast.
// shadow.w is the cursor along the original line. Never move ray.o/d,
// mutate medium, change PDFs/RNG, or round an independent transmittance
// product before applying it to the actual weighted NEE contribution.
fn sheet_shadow_halves(v:u32)->vec2<f32> {
    return vec2(f32(v&65535u),f32(v>>16u));
}
fn sheet_shadow_unhalves(v:vec2<f32>)->u32 {
    return u32(v.x)|(u32(v.y)<<16u);
}
fn sheet_shadow_hit_valid(hit:vec4<f32>)->bool {
    return all(hit>=vec4(0.0)) && all(hit<=vec4(65535.0)) && all(hit==floor(hit));
}
fn sheet_shadow_dispatch_valid(ray:Ray)->bool {
    return camera.optical_upper.w>0u &&
        all(camera.optical_meta==vec4(0u)) && all(camera.optical_upper.xyz==vec3(0u)) &&
        !HDR_ENABLED && !AGING_ENABLED && camera.back.w==0.0 &&
        camera.sun.w==0.0 && camera.sun_rgb.w==0.0 &&
        all(camera.environment.xyz==vec3(0.0)) &&
        all(camera.sun_rgb.xyz>=vec3(0.0)) && all(camera.sun_rgb.xyz<=vec3(3.402823e38)) &&
        any(camera.sun_rgb.xyz>vec3(0.0)) &&
        abs(dot(camera.sun.xyz,camera.sun.xyz)-1.0)<=9.5367431640625e-7 &&
        all(ray.medium==vec4(0.0)) &&
        all(ray.shadow_segment.xyz==camera.sun.xyz) && ray.shadow_segment.w==FAR &&
        all(ray.shadow.xyz>=vec3(0.0)) && all(ray.shadow.xyz<=vec3(3.402823e38)) &&
        ray.state.y<arrayLength(&triangles);
}

@compute @workgroup_size(64)
fn shadow_sheet_scan(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x]; var ray=rays[i];
    if ray.state.z==0u {return;}
    if i>=arrayLength(&sheet_shadow_queries.records) || !sheet_shadow_dispatch_valid(ray) ||
        (ray.state.z!=1u && ray.state.z!=2u) {
        ray.state.w|=SHEET_UNSUPPORTED_ERROR;ray.state.z=0u;rays[i]=ray;return;
    }
    if ray.state.w!=0u {ray.state.z=0u;rays[i]=ray;return;}
    if ray.state.z==1u {
        // Only first scan per opaque shade. All later chunks and events
        // continue the same query or the explicit commit reset below.
        ray.shadow.w=0.0;
        ray.hit=vec4(sheet_shadow_halves(MISS),sheet_shadow_halves(0u));
        sheet_shadow_queries.records[i]=sheet_shadow_query();
        ray.state.z=2u;
    }
    if !sheet_shadow_hit_valid(ray.hit) {
        ray.state.w|=SHEET_GEOMETRY_ERROR;ray.state.z=0u;rays[i]=ray;return;
    }
    let previous=sheet_shadow_unhalves(ray.hit.xy);
    sheet_shadow_queries.records[i]=sheet_shadow_scan(sheet_shadow_queries.records[i],ray.o.xyz,
        ray.shadow_segment.xyz,ray.shadow_segment.w,ray.shadow.w,ray.state.y,previous);
    let query=sheet_shadow_queries.records[i];
    if query.ids.z==0u && query.ids.x<arrayLength(&triangles) {atomicStore(&sheet_shadow_queries.pending,1u);}
    rays[i]=ray;
}

@compute @workgroup_size(64)
fn shadow_sheet_commit(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x];var ray=rays[i];
    if ray.state.z==0u {return;}
    if i>=arrayLength(&sheet_shadow_queries.records) || ray.state.z!=2u || !sheet_shadow_dispatch_valid(ray) {
        ray.state.w|=SHEET_UNSUPPORTED_ERROR;ray.state.z=0u;rays[i]=ray;return;
    }
    if ray.state.w!=0u {ray.state.z=0u;rays[i]=ray;return;}
    if !sheet_shadow_hit_valid(ray.hit) {
        ray.state.w|=SHEET_GEOMETRY_ERROR;ray.state.z=0u;rays[i]=ray;return;
    }
    let crossed=sheet_shadow_unhalves(ray.hit.zw);
    let previous=sheet_shadow_unhalves(ray.hit.xy);
    if crossed>camera.optical_upper.w {
        ray.state.w|=SHEET_GEOMETRY_ERROR;ray.state.z=0u;rays[i]=ray;return;
    }
    let step=sheet_shadow_commit(sheet_shadow_queries.records[i],ray.o.xyz,
        ray.shadow_segment.xyz,ray.shadow_segment.w,ray.shadow.w,previous,
        camera.optical_upper.w-crossed,ray.shadow.xyz);
    if step.status==0u && step.error==0u {
        let value=ray.value.xyz+step.weight;
        if all(value>=vec3(0.0)) && all(value<=vec3(3.402823e38)) {
            ray.value=vec4(value,ray.value.w);
        } else {ray.state.w|=SHEET_GEOMETRY_ERROR;}
        ray.state.z=0u;
    } else if step.status==1u && step.error==0u {
        if crossed==camera.optical_upper.w || !(step.cursor>ray.shadow.w) ||
            step.previous==previous || step.previous>=arrayLength(&triangles) {
            ray.state.w|=SHEET_GEOMETRY_ERROR;ray.state.z=0u;rays[i]=ray;return;
        }
        ray.shadow=vec4(step.weight,step.cursor);
        ray.hit=vec4(sheet_shadow_halves(step.previous),sheet_shadow_halves(crossed+1u));
        sheet_shadow_queries.records[i]=sheet_shadow_query();
        atomicStore(&sheet_shadow_queries.pending,1u);
    } else if step.status==2u && step.error==0u {
        ray.state.z=0u; // physical blocker; no light contribution
    } else {
        ray.state.w|=select(SHEET_GEOMETRY_ERROR,step.error,step.error!=0u);
        ray.state.z=0u;
    }
    rays[i]=ray;
}

// Host runs ceil(T/64) scan steps then commit, for B+1 event passes,
// where B is the exact number of certified planar marked occurrences.
// Last pass may only prove clear or blocked, not another crossing.
// Never let an incomplete query be silently reset by the next shade.
@compute @workgroup_size(64)
fn shadow_sheet_finish(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x]; var ray=rays[i];
    if ray.state.z!=0u {ray.state.w|=SHEET_GEOMETRY_ERROR;ray.state.z=0u;}
    rays[i]=ray;
}
