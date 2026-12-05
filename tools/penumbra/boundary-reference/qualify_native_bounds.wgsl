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

const NATIVE_BOUNDS_QUEUE_APPEND:u32 = 4096u;
const NATIVE_BOUNDS_QUEUE_REFUSED:u32 = 0xffffffffu;
const NATIVE_BOUNDS_OPTICAL_SLOT:u32 = 8192u;
const NATIVE_BOUNDS_OPTICAL_FACE:u32 = 16384u;
fn native_bounds_optical_slot(slot:u32, slot_count:u32) -> bool {
    return slot_count<=50u && slot<slot_count;
}
fn native_bounds_optical_face(face:u32, prism:bool) -> bool {
    return face<select(6u,5u,prism);
}
const NATIVE_BOUNDS_HDR_GRID:u32 = 32768u;
const NATIVE_BOUNDS_HDR_ENTRY:u32 = 65536u;
fn native_bounds_hdr_grid(w:u32,h:u32,declared:u32,storage_count:u32)->bool {
    if !native_bounds_pixels(w,h,storage_count) {return false;}
    return declared==w*h;
}
fn native_bounds_hdr_pair(first:u32,alternate:u32,count:u32)->bool {
    return first<count && alternate<count;
}
fn native_bounds_append_eligible(index:u32, capacity:u32) -> bool {
    return index<capacity;
}

// Reserve before indexing. A refused reservation does not mutate size;
// in particular UINT_MAX cannot wrap to an apparently empty queue.
fn native_bounds_reserve_outgoing() -> u32 {
    let capacity=arrayLength(&outgoing.ids);
    atomicOr(&bounds_audit.seen,NATIVE_BOUNDS_QUEUE_APPEND);
    loop {
        let current=atomicLoad(&outgoing.size);
        if !native_bounds_append_eligible(current,capacity) {
            atomicOr(&bounds_audit.faults,NATIVE_BOUNDS_QUEUE_APPEND);
            return NATIVE_BOUNDS_QUEUE_REFUSED;
        }
        let outcome=atomicCompareExchangeWeak(&outgoing.size,current,current+1u);
        if outcome.exchanged {return current;}
    }
    return NATIVE_BOUNDS_QUEUE_REFUSED;
}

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
