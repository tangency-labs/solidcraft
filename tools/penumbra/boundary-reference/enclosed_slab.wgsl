// Reference conservative AABB probe. This is not integrated into traversal.
struct Words {
    base:vec4<u32>,
    hi:vec4<u32>,
    lo:vec4<u32>,
    radius:vec4<u32>,
    direction:vec4<u32>,
    lower:vec4<u32>,
    upper:vec4<u32>,
};
struct BoxLane {
    base:vec3<f32>, hi:vec3<f32>, lo:vec3<f32>,
    radius:vec3<f32>, direction:vec3<f32>, lower:vec3<f32>, upper:vec3<f32>,
};
@group(0) @binding(0) var<storage, read> inputs:array<Words>;
@group(0) @binding(1) var<storage, read_write> outputs:array<vec4<f32>>;

const MIN_NORMAL:f32=1.1754943508222875e-38;
fn down(x:f32)->f32 {
    if abs(x)<=MIN_NORMAL {return -2.0*MIN_NORMAL;}
    let v=bitcast<u32>(x);
    if x>0.0 {return bitcast<f32>(v-4u);}
    return bitcast<f32>(v+4u);
}
fn up(x:f32)->f32 {return -down(-x);}
fn encl(lo:f32,hi:f32)->vec2<f32>{return vec2(down(lo),up(hi));}
fn iadd(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{return encl(a.x+b.x,a.y+b.y);}
fn isub(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{return encl(a.x-b.y,a.y-b.x);}

fn safe(v:vec3<f32>,cap:f32)->bool {
    return all(abs(v)<=vec3(cap));
}
fn ignored_subnormal(x:u32)->bool {
    let v=x&0x7fffffffu;
    return v!=0u && v<0x00800000u;
}
fn in_range(s:BoxLane)->bool {
    if !(safe(s.base.xyz,1e6) && safe(s.hi.xyz,1e6) &&
         safe(s.lo.xyz,1e6) && safe(s.radius.xyz,1e6) &&
         safe(s.lower.xyz,1e6) && safe(s.upper.xyz,1e6) &&
         safe(s.direction.xyz,2.0)) {return false;}
    if any(s.radius.xyz<vec3(0.0)) || any(s.lower.xyz>s.upper.xyz) ||
       all(s.direction.xyz==vec3(0.0)) {return false;}
    for(var i=0u;i<3u;i+=1u) {
        if s.direction[i]!=0.0 && abs(s.direction[i])<1e-22 {return false;}
    }
    return true;
}
fn classify(w:Words)->vec4<f32> {
    for(var i=0u;i<3u;i+=1u) {
        // Inspect retained bits before f32 arithmetic, so a flush-to-zero
        // device cannot silently discard a subnormal residual or slope.
        if ignored_subnormal(w.base[i]) || ignored_subnormal(w.hi[i]) ||
           ignored_subnormal(w.lo[i]) || ignored_subnormal(w.radius[i]) ||
           ignored_subnormal(w.lower[i]) || ignored_subnormal(w.upper[i]) ||
           ignored_subnormal(w.direction[i]) {return vec4(2.0,0.0,0.0,0.0);}
    }
    let s=BoxLane(bitcast<vec3<f32>>(w.base.xyz),bitcast<vec3<f32>>(w.hi.xyz),
                  bitcast<vec3<f32>>(w.lo.xyz),bitcast<vec3<f32>>(w.radius.xyz),
                  bitcast<vec3<f32>>(w.direction.xyz),bitcast<vec3<f32>>(w.lower.xyz),
                  bitcast<vec3<f32>>(w.upper.xyz));
    if !in_range(s) {return vec4(2.0,0.0,0.0,0.0);}
    var near=0.0;
    var far=1e30;
    for(var i=0u;i<3u;i+=1u) {
        let local=iadd(iadd(vec2(s.hi[i]),vec2(s.lo[i])),
                       vec2(-s.radius[i],s.radius[i]));
        let lower=isub(vec2(s.lower[i]),vec2(s.base[i]));
        let upper=isub(vec2(s.upper[i]),vec2(s.base[i]));
        let d=s.direction[i];
        if d==0.0 {
            if local.y<lower.x || local.x>upper.y {return vec4(0.0);}
            continue;
        }
        let a=isub(lower,local);
        let b=isub(upper,local);
        // d is an exact retained normal word. Only enclose the endpoints
        // needed for a lower entry bound and an upper exit bound.
        let t0=select(b.y/d,a.x/d,d>0.0);
        let t1=select(a.x/d,b.y/d,d>0.0);
        near=max(near,down(t0));
        far=min(far,up(t1));
        if near>far {return vec4(0.0);}
    }
    // Candidate only; not a certified hit in the mesh.
    return vec4(1.0,near,far,0.0);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&inputs) {return;}
    outputs[id.x]=classify(inputs[id.x]);
}
