// Isolated deferred queue producer for the 168-byte exterior host wire record.
// Geometry/camera words are supplied by the owning submission. They are
// identity, not proof that the reported ray has an authenticated source.
struct Stamp {
    scope0:vec4<u32>, scope1:vec4<u32>,
    geom0:vec4<u32>, geom1:vec4<u32>,
    camera0:vec4<u32>, camera1:vec4<u32>,
    window:vec4<u32>, // global sampled x/y, width/height
    limits:vec4<u32>, // samples, depth, reserved, reserved
}
struct RayWords {
    address:vec4<u32>, // local pixel, sample, bounce, source/medium flags
    hi:vec4<u32>, lo:vec4<u32>, direction:vec4<u32>,
    range:vec4<u32>, // optional endpoint bits, reserved
}
struct Output {
    count:atomic<u32>,
    refused:atomic<u32>,
    overflow:atomic<u32>,
    reserved:u32,
    data:array<u32>,
}
@group(0) @binding(0) var<storage,read> stamp:Stamp;
@group(0) @binding(1) var<storage,read> rays:array<RayWords>;
@group(0) @binding(2) var<storage,read_write> output:Output;
const WORDS:u32=42u;

fn valid_finite(x:vec3<u32>)->bool {
    return all((x&vec3(0x7fffffffu))<vec3(0x7f800000u));
}

fn reserve_slot(capacity:u32)->u32 {
    loop {
        let n=atomicLoad(&output.count);
        if n>=capacity {
            atomicAdd(&output.overflow,1u);
            return 0xffffffffu;
        }
        let claim=atomicCompareExchangeWeak(&output.count,n,n+1u);
        if claim.exchanged {return n;}
    }
    return 0xffffffffu;
}

fn write3(p:u32,v:vec3<u32>) {
    output.data[p]=v.x;
    output.data[p+1u]=v.y;
    output.data[p+2u]=v.z;
}
fn write4(p:u32,v:vec4<u32>) {
    write3(p,v.xyz);
    output.data[p+3u]=v.w;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>) {
    if id.x>=arrayLength(&rays) {return;}
    let r=rays[id.x];
    let w=stamp.window.z;
    let h=stamp.window.w;
    if w==0u || h==0u || w>0xffffffffu/h {
        atomicAdd(&output.refused,1u);
        return;
    }
    let dx=r.address.x%w;
    let dy=r.address.x/w;
    if r.address.x>=w*h || r.address.y>=stamp.limits.x || r.address.z>=stamp.limits.y ||
       r.address.w!=0u || stamp.limits.z!=0u || stamp.limits.w!=0u ||
       dx>0xffffffffu-stamp.window.x || dy>0xffffffffu-stamp.window.y ||
       !valid_finite(r.hi.xyz) || !valid_finite(r.lo.xyz) || !valid_finite(r.direction.xyz) ||
       all((r.direction.xyz&vec3(0x7fffffffu))==vec3(0u)) ||
       r.range.x>=0x7f800000u || any(r.range.yzw!=vec3(0u)) {
        atomicAdd(&output.refused,1u);
        return;
    }
    let s=reserve_slot(arrayLength(&output.data)/WORDS);
    if s==0xffffffffu {return;}
    let p=s*WORDS;
    output.data[p]=0x444e4550u;   // PEND
    output.data[p+1u]=0x31305246u; // FR01
    write4(p+2u,stamp.scope0);
    write4(p+6u,stamp.scope1);
    write4(p+10u,vec4(stamp.window.x+dx,stamp.window.y+dy,r.address.y,r.address.z));
    write4(p+14u,stamp.geom0);
    write4(p+18u,stamp.geom1);
    write4(p+22u,stamp.camera0);
    write4(p+26u,stamp.camera1);
    write3(p+30u,r.hi.xyz);
    write3(p+33u,r.lo.xyz);
    write4(p+36u,vec4(r.direction.xyz,r.range.x));
    output.data[p+40u]=0u;
    output.data[p+41u]=0u;
}
