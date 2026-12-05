// Private partial qualification instrumentation. This is not a general
// proof of all renderer addresses or a production buffer binding.
struct NativeBoundsLane {
    epoch: u32,
    seen: atomic<u32>,
    faults: atomic<u32>,
    reserved: u32,
};
@group(0) @binding(12) var<storage, read_write> bounds_audit: NativeBoundsLane;

const NATIVE_BOUNDS_PRIMARY:u32 = 1u;
const NATIVE_BOUNDS_INCOMING:u32 = 2u;
const NATIVE_BOUNDS_RAY:u32 = 4u;
const NATIVE_BOUNDS_BVH_NODE:u32 = 8u;
const NATIVE_BOUNDS_BVH_LEAF:u32 = 16u;
const NATIVE_BOUNDS_BVH_CHILD:u32 = 32u;
const NATIVE_BOUNDS_ACCUMULATE:u32 = 64u;
const NATIVE_BOUNDS_FILM_GUIDE:u32 = 128u;

const NATIVE_BOUNDS_LIGHT_COUNT:u32 = 256u;
const NATIVE_BOUNDS_LIGHT_INDEX:u32 = 512u;

const NATIVE_BOUNDS_SHADE_TRI:u32 = 1024u;
const NATIVE_BOUNDS_SHADOW_TRI:u32 = 2048u;

// The upper ID range is reserved for tagged non-triangle hits. It cannot
// be used as a triangle address even if a future allocation grew that far.
fn native_bounds_mesh_id(id:u32, physical_count:u32, tagged_base:u32)->bool {
    return id<physical_count && id<tagged_base;
}

fn native_bounds_studio_count(value:f32) -> bool {
    // Reject NaN, infinity, negative, fractional or excess values before
    // conversion and before this value controls the dynamic light loops.
    return value>=0.0 && value<=16.0 && floor(value)==value;
}

fn native_bounds_span(start:u32, count:u32, length:u32) -> bool {
    if start>length {return false;}
    return count<=length-start;
}

fn native_bounds_check(scope:u32, ok:bool) -> bool {
    atomicOr(&bounds_audit.seen, scope);
    if !ok {atomicOr(&bounds_audit.faults, scope);}
    return ok;
}

fn native_bounds_pixels(w:u32,h:u32,cap:u32)->bool{
    if w==0u || h==0u {return false;}
    // No wrapping multiplication, even for malformed uniform data.
    return w<=cap/h;
}
