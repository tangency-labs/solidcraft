// Isolated conservative shader reference, not the renderer's default.
struct Lane { hi:vec4<f32>, lo:vec4<f32>, d:vec4<f32>, a:vec4<f32>, b:vec4<f32>, c:vec4<f32> };
struct V { x:vec2<f32>, y:vec2<f32>, z:vec2<f32> };
@group(0) @binding(0) var<storage, read> inputs:array<Lane>;
@group(0) @binding(1) var<storage, read_write> outputs:array<vec4<f32>>;

const MIN_NORMAL:f32=1.1754943508222875e-38;
fn down(x:f32)->f32 {
    if abs(x)<=MIN_NORMAL {return -2.0*MIN_NORMAL;}
    let v=bitcast<u32>(x);
    if x>0.0 {return bitcast<f32>(v-4u);}
    return bitcast<f32>(v+4u);
}
fn up(x:f32)->f32 {return -down(-x);}
fn encl(lo:f32,high:f32)->vec2<f32>{return vec2(down(lo),up(high));}
fn iadd(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{return encl(a.x+b.x,a.y+b.y);}
fn isub(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{return encl(a.x-b.y,a.y-b.x);}
fn imul(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
 let u=a.x*b.x; let v=a.x*b.y; let w=a.y*b.x; let z=a.y*b.y;
 return encl(min(min(u,v),min(w,z)),max(max(u,v),max(w,z)));
}
fn vconst(a:vec3<f32>)->V {
 return V(vec2(a.x),vec2(a.y),vec2(a.z));
}
fn vadd(a:V,b:V)->V{return V(iadd(a.x,b.x),iadd(a.y,b.y),iadd(a.z,b.z));}
fn vsub(a:V,b:V)->V{return V(isub(a.x,b.x),isub(a.y,b.y),isub(a.z,b.z));}
fn vdot(a:V,b:V)->vec2<f32>{return iadd(iadd(imul(a.x,b.x),imul(a.y,b.y)),imul(a.z,b.z));}
fn vcross(a:V,b:V)->V {
 return V(isub(imul(a.y,b.z),imul(a.z,b.y)),isub(imul(a.z,b.x),imul(a.x,b.z)),isub(imul(a.x,b.y),imul(a.y,b.x)));
}
fn oriented(a:vec2<f32>,entry:bool)->vec2<f32>{return select(-a.yx,a,entry);}
fn valid(v:vec3<f32>)->bool {
 // Restrict algebra to a bounded normal-number input lattice.
 return all(abs(v)<=vec3(1e6)) && all((abs(v)>=vec3(1e-22)) | (v==vec3(0)));
}
const DEFER:vec4<f32>=vec4(2.0,0.0,0.0,0.0);
fn evaluate(s:Lane)->vec4<f32>{
 if !(valid(s.hi.xyz)&&valid(s.lo.xyz)&&valid(s.d.xyz)&&valid(s.a.xyz)&&valid(s.b.xyz)&&valid(s.c.xyz)) {return DEFER;}
 if all(s.d.xyz==vec3(0)) || any(abs(s.d.xyz)>vec3(2.0)) {return DEFER;}
 let a=vconst(s.a.xyz); let d=vconst(s.d.xyz);
 let rel=vadd(vsub(vconst(s.hi.xyz),a),vconst(s.lo.xyz)); // origin in primitive coordinates
 let e=vsub(vconst(s.b.xyz),a); let f=vsub(vconst(s.c.xyz),a);
 let p=vcross(d,f); let q=vcross(rel,e);
 let raw=vdot(e,p);
 if raw.x<=0.0 && raw.y>=0.0 {return DEFER;}
 let entry=raw.x>0.0;
 let det=oriented(raw,entry);
 let u=oriented(vdot(rel,p),entry); let v=oriented(vdot(d,q),entry);
 let w=isub(det,iadd(u,v)); let t=oriented(vdot(f,q),entry);
 if min(min(u.y,v.y),min(w.y,t.y))<0.0 {return vec4(0.0);}
 if min(min(u.x,v.x),min(w.x,t.x))<=0.0 {return DEFER;}
 // Both sides are strictly positive. Bound both endpoint ratios;
 // decline extremely ill-conditioned values without branching on NaNs.
 if det.x<1e-25 || t.y>det.x*1e12 {return DEFER;}
 let travel=encl(t.x/det.y,t.y/det.x);
 if !(travel.x>0.0 && travel.y<1e12) {return DEFER;}
 return vec4(1.0,select(0.0,1.0,entry),travel);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
 if id.x>=arrayLength(&inputs){return;}
 outputs[id.x]=evaluate(inputs[id.x]);
}

@compute @workgroup_size(64)
fn order_pairs(@builtin(global_invocation_id) id:vec3<u32>){
 if id.x>=arrayLength(&outputs){return;}
 let i=id.x*2u;
 let a=evaluate(inputs[i]); let b=evaluate(inputs[i+1u]);
 var decision=3.0;
 if a.x==1.0 && b.x==1.0 {
    if a.w<b.z {decision=1.0;}
    else if b.w<a.z {decision=2.0;}
 }
 outputs[id.x]=vec4(decision,a.x,b.x,0.0);
}
