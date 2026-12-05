// Isolated interval triangle predicate for an enclosed continuation origin.
struct WordLane {
    base:vec4<u32>, hi:vec4<u32>, lo:vec4<u32>, radius:vec4<u32>,
    d:vec4<u32>, a:vec4<u32>, b:vec4<u32>, c:vec4<u32>,
};
struct Lane {
    base:vec3<f32>, hi:vec3<f32>, lo:vec3<f32>, radius:vec3<f32>,
    d:vec3<f32>, a:vec3<f32>, b:vec3<f32>, c:vec3<f32>,
};
struct V { x:vec2<f32>, y:vec2<f32>, z:vec2<f32> };
@group(0) @binding(0) var<storage, read> inputs:array<WordLane>;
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
fn subnormal(w:vec3<u32>)->bool {
    let v=w&vec3(0x7fffffffu);
    return any((v!=vec3(0u)) & (v<vec3(0x00800000u)));
}
fn evaluate(src:WordLane)->vec4<f32>{
 if subnormal(src.base.xyz)||subnormal(src.hi.xyz)||subnormal(src.lo.xyz)||subnormal(src.radius.xyz)||
    subnormal(src.d.xyz)||subnormal(src.a.xyz)||subnormal(src.b.xyz)||subnormal(src.c.xyz) {return DEFER;}
 let s=Lane(bitcast<vec3<f32>>(src.base.xyz),bitcast<vec3<f32>>(src.hi.xyz),
            bitcast<vec3<f32>>(src.lo.xyz),bitcast<vec3<f32>>(src.radius.xyz),bitcast<vec3<f32>>(src.d.xyz),
            bitcast<vec3<f32>>(src.a.xyz),bitcast<vec3<f32>>(src.b.xyz),bitcast<vec3<f32>>(src.c.xyz));
 if !(valid(s.base.xyz)&&all(s.radius>=vec3(0.0))&&all(s.radius<=vec3(1e6))&&valid(s.hi.xyz)&&valid(s.lo.xyz)&&valid(s.d.xyz)&&valid(s.a.xyz)&&valid(s.b.xyz)&&valid(s.c.xyz)) {return DEFER;}
 if all(s.d.xyz==vec3(0)) || any(abs(s.d.xyz)>vec3(2.0)) {return DEFER;}
 let a=vconst(s.a.xyz); let d=vconst(s.d.xyz);
 let rem=V(vec2(-s.radius.x,s.radius.x),vec2(-s.radius.y,s.radius.y),vec2(-s.radius.z,s.radius.z));
 // Subtract anchor and primitive base before folding in the small words.
 let center=vadd(vadd(vsub(vconst(s.base.xyz),a),vconst(s.hi.xyz)),vconst(s.lo.xyz));
 let rel=vadd(center,rem);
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

// Bounded fast-path packet over eight candidate slots. The producer must
// have conservatively enumerated the complete candidate set before setting
// complete bit. Absent slots are padding, not certified primitive misses.
// This returns candidate lanes, never changes a ray's medium or origin.
@compute @workgroup_size(64)
fn select_packet(@builtin(global_invocation_id) id:vec3<u32>){
 let first=id.x*8u;
 if first+7u>=arrayLength(&inputs){return;}
 // First lane's padding carries the packet header.
 let present=inputs[first].base.w;
 let header=inputs[first].hi.w;
 // header: low byte output capacity, bit 8 enumeration complete.
 // output: (status, viable mask, fast slot or -1, candidate count).
 // status 0 miss, 1 fast candidate, 2 refine, 3 overflow, 4 invalid.
 let reject=vec4(4.0,0.0,-1.0,0.0);
 if present>255u || header>264u || (header&255u)>8u {
   outputs[id.x]=reject; return;
 }
 if (header&256u)==0u {outputs[id.x]=vec4(3.0,0.0,-1.0,0.0);return;}
 var certificates:array<vec4<f32>,8>;
 var upper=1e13;
 for(var i=0u;i<8u;i++){
   if (present&(1u<<i))==0u {continue;}
   let lane=inputs[first+i];
   // Candidate order is meaningful only along one continuation.
   if any(lane.base.xyz!=inputs[first].base.xyz) ||
      any(lane.hi.xyz!=inputs[first].hi.xyz) ||
      any(lane.lo.xyz!=inputs[first].lo.xyz) ||
      any(lane.radius.xyz!=inputs[first].radius.xyz) ||
      any(lane.d.xyz!=inputs[first].d.xyz) {outputs[id.x]=reject;return;}
   let c=evaluate(lane);
   certificates[i]=c;
   if c.x==1.0 {upper=min(upper,c.w);}
 }
 var mask=0u;
 var sole_hit=-1.0;
 for(var i=0u;i<8u;i++){
   if (present&(1u<<i))==0u {continue;}
   let c=certificates[i];
   // Strict order: equality survives, and a deferred primitive with no
   // certified near bound can never be discarded by a farther hit.
   if c.x==2.0 || (c.x==1.0 && c.z<=upper) {
     mask|=1u<<i;
     if c.x==1.0 {sole_hit=f32(i);}
   }
 }
 let count=countOneBits(mask);
 if count==0u {outputs[id.x]=vec4(0.0,0.0,-1.0,0.0);return;}
 if count==1u && sole_hit>=0.0 {outputs[id.x]=vec4(1.0,f32(mask),sole_hit,1.0);return;}
 if count>(header&255u) {outputs[id.x]=vec4(3.0,0.0,-1.0,f32(count));return;}
 outputs[id.x]=vec4(2.0,f32(mask),-1.0,f32(count));
}
