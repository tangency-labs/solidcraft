// Isolated GPU re-entry gate. The host supplies verified hits; this does not
// prove closest-hit geometry or run the production shader. READY is consumed
// only after this compute submission has completed.
struct Key {
    job0:vec4<u32>, job1:vec4<u32>,
    scene0:vec4<u32>, scene1:vec4<u32>,
    camera0:vec4<u32>, camera1:vec4<u32>,
    sample:vec4<u32>, // global pixel x/y, sample, bounce
    claim:vec4<u32>, // request nonce and attempt, each paired u32
}
struct Reply { key:Key, value:vec4<u32> } // waiting slot, primitive, hit==1, reserved
struct Ready { phase:atomic<u32>, primitive:u32, reserved:vec2<u32> }
@group(0) @binding(0) var<storage,read> waiting:array<Key>;
@group(0) @binding(1) var<storage,read> replies:array<Reply>;
@group(0) @binding(2) var<storage,read_write> ready:array<Ready>;
@group(0) @binding(3) var<storage,read_write> verdicts:array<u32>;
@group(0) @binding(4) var<storage,read> max_primitive:u32;

fn same(a:Key,b:Key)->bool {
    return all(a.job0==b.job0) && all(a.job1==b.job1) &&
        all(a.scene0==b.scene0) && all(a.scene1==b.scene1) &&
        all(a.camera0==b.camera0) && all(a.camera1==b.camera1) &&
        all(a.sample==b.sample) && all(a.claim==b.claim);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    let i=id.x;
    if i>=arrayLength(&replies) || i>=arrayLength(&verdicts) {return;}
    let result=replies[i];
    let slot=result.value.x;
    if slot>=arrayLength(&waiting) || slot>=arrayLength(&ready) ||
       result.value.y>=max_primitive || result.value.z!=1u || result.value.w!=0u {
        verdicts[i]=2u; // malformed or no verified hit, no write to the ray
        return;
    }
    if !same(waiting[slot],result.key) {
        verdicts[i]=3u; // stale or different claim
        return;
    }
    loop {
        if atomicLoad(&ready[slot].phase)!=0u {
            verdicts[i]=4u; // an exact duplicate may not claim the same ray
            return;
        }
        let claim=atomicCompareExchangeWeak(&ready[slot].phase,0u,1u);
        if claim.exchanged {break;}
    }
    ready[slot].primitive=result.value.y;
    atomicStore(&ready[slot].phase,2u);
    verdicts[i]=1u;
}
