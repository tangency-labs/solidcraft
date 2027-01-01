// Direct visibility: one bounded scan chunk + one ordered event, never a
// complete crossing loop in one invocation. Appended only to marked host.
// Input geometry and rays are packed binary32; uncertainty is a diagnostic.
const SHEET_SCAN_CHUNK:u32=64u;
const SS_MAX:f32=3.402823e38;
const SS_MIN:f32=1.17549435e-38;
struct SheetShadowQuery { ids:vec4<u32>, range:vec4<f32> };
struct SheetShadowStep { weight:vec3<f32>, cursor:f32, previous:u32, status:u32, error:u32 };
fn sheet_shadow_query()->SheetShadowQuery {
    return SheetShadowQuery(vec4<u32>(0u,MISS,0u,0u),vec4<f32>(SS_MAX,SS_MAX,SS_MAX,0.0));
}
// Closed interval with invalid sentinel. Arithmetic proof applies only to
// packed primitives; host must separately validate geometry and ray domain.
// Widen every scalar operation by eight representable ULPs (also cover
// flushed tiny magnitudes). Reject overflow/nonfinite. No arbitrary t EPS.
fn ss_finite(x:f32)->bool {return abs(x)<=SS_MAX;}
fn ss_valid(a:vec2<f32>)->bool {return a.x<=a.y && ss_finite(a.x) && ss_finite(a.y);}
fn ss_bad()->vec2<f32> {return vec2(1.0,-1.0);}
fn ss_widen(x:f32)->vec2<f32> {
    if !ss_finite(x) {return ss_bad();}
    if abs(x)<2.0*SS_MIN {return vec2(-2.0*SS_MIN,2.0*SS_MIN);}
    let u=bitcast<u32>(abs(x));
    if u>0x7f7ffff7u {return ss_bad();}
    let lo=bitcast<f32>(u-8u);
    let hi=bitcast<f32>(u+8u);
    return select(vec2(lo,hi),vec2(-hi,-lo),x<0.0);
}
fn ss_point(x:f32)->vec2<f32> {
    if !ss_finite(x) {return ss_bad();}
    // Exact packed zero/normal; if hardware flushes subnormal input, its
    // true value is within the sign-independent minimum-normal envelope.
    if abs(x)<SS_MIN {return vec2(-SS_MIN,SS_MIN);}
    return vec2(x);
}
fn ss_add(a:vec2<f32>,b:vec2<f32>)->vec2<f32> {
    if !ss_valid(a)||!ss_valid(b) {return ss_bad();}
    let x=ss_widen(a.x+b.x);let y=ss_widen(a.y+b.y);
    if !ss_valid(x)||!ss_valid(y) {return ss_bad();}
    return vec2(x.x,y.y);
}
fn ss_sub(a:vec2<f32>,b:vec2<f32>)->vec2<f32> {return ss_add(a,-b.yx);}
fn ss_mul(a:vec2<f32>,b:vec2<f32>)->vec2<f32> {
    if !ss_valid(a)||!ss_valid(b) {return ss_bad();}
    let p=ss_widen(a.x*b.x);let q=ss_widen(a.x*b.y);
    let r=ss_widen(a.y*b.x);let s=ss_widen(a.y*b.y);
    if !ss_valid(p)||!ss_valid(q)||!ss_valid(r)||!ss_valid(s) {return ss_bad();}
    return vec2(min(min(p.x,q.x),min(r.x,s.x)),max(max(p.y,q.y),max(r.y,s.y)));
}
fn ss_div(a:vec2<f32>,b:vec2<f32>)->vec2<f32> {
    if !ss_valid(a)||!ss_valid(b)||(b.x<=0.0 && b.y>=0.0) {return ss_bad();}
    let p=ss_widen(a.x/b.x);let q=ss_widen(a.x/b.y);
    let r=ss_widen(a.y/b.x);let s=ss_widen(a.y/b.y);
    if !ss_valid(p)||!ss_valid(q)||!ss_valid(r)||!ss_valid(s) {return ss_bad();}
    return vec2(min(min(p.x,q.x),min(r.x,s.x)),max(max(p.y,q.y),max(r.y,s.y)));
}
alias SheetInterval3=array<vec2<f32>,3>;
fn ss_v(x:vec3<f32>)->SheetInterval3 {return SheetInterval3(ss_point(x.x),ss_point(x.y),ss_point(x.z));}
fn ss_vsub(a:SheetInterval3,b:SheetInterval3)->SheetInterval3 {
    return SheetInterval3(ss_sub(a[0],b[0]),ss_sub(a[1],b[1]),ss_sub(a[2],b[2]));
}
fn ss_cross(a:SheetInterval3,b:SheetInterval3)->SheetInterval3 {
    return SheetInterval3(ss_sub(ss_mul(a[1],b[2]),ss_mul(a[2],b[1])),
        ss_sub(ss_mul(a[2],b[0]),ss_mul(a[0],b[2])),ss_sub(ss_mul(a[0],b[1]),ss_mul(a[1],b[0])));
}
fn ss_dot(a:SheetInterval3,b:SheetInterval3)->vec2<f32> {
    return ss_add(ss_add(ss_mul(a[0],b[0]),ss_mul(a[1],b[1])),ss_mul(a[2],b[2]));
}
fn ss_finite3(x:vec3<f32>)->bool {return all(abs(x)<=vec3(SS_MAX));}
// Conservative triangle AABB slab test. Invalid arithmetic is NOT a miss;
// keep that axis unpruned. Ray parameter is absolute from frozen origin.
fn ss_bounds(t:Triangle,o:vec3<f32>,d:vec3<f32>,limit:f32)->vec2<f32> {
    return ss_box(min(t.a.xyz,min(t.b.xyz,t.c.xyz)),max(t.a.xyz,max(t.b.xyz,t.c.xyz)),o,d,limit);
}
fn ss_box(lo:vec3<f32>,hi:vec3<f32>,o:vec3<f32>,d:vec3<f32>,limit:f32)->vec2<f32> {
    var near=0.0;var far=limit;
    for(var k=0u;k<3u;k++){
        if d[k]==0.0 {
            // Zero direction is exact only in the admitted normal-or-zero
            // ray domain. Envelop tiny coordinates to cover FTZ.
            let p=ss_point(o[k]);let a=ss_point(lo[k]);let b=ss_point(hi[k]);
            if p.y<a.x || p.x>b.y {return ss_bad();}
        } else {
            let a=ss_div(ss_sub(ss_point(lo[k]),ss_point(o[k])),ss_point(d[k]));
            let b=ss_div(ss_sub(ss_point(hi[k]),ss_point(o[k])),ss_point(d[k]));
            if ss_valid(a)&&ss_valid(b) {
                near=max(near,min(a.x,b.x));far=min(far,max(a.y,b.y));
                if far<near {return ss_bad();}
            }
        }
    }
    return vec2(near,far);
}
// kind: 0 definitely misses segment, 1 strict certified interior candidate,
// 2 unresolved possible contact. For kind 2, lower is conservative bound.
struct SheetCandidate { kind:u32, lo:f32, hi:f32, t:f32 };
// Sign of d · ((a-o) × (b-o)), evaluated without rounding the hit
// position. Called only if the ordinary interval test straddles an edge.
// Expand the three cyclic products before subtracting the origin.
// Each of the 18 signed terms has a 72-bit integer significand. A 48-bit
// difference of binary exponents leaves 8 carry bits in 128 (18 < 256).
// Return zero only for an exact tie. Two denotes unsupported arithmetic.
fn ss_edge_sign(d:vec3<f32>,a:vec3<f32>,b:vec3<f32>,o:vec3<f32>)->i32 {
    let v=array<vec3<u32>,3>(bitcast<vec3<u32>>(a),bitcast<vec3<u32>>(b),bitcast<vec3<u32>>(o));
    let dir=bitcast<vec3<u32>>(d);
    var low=1024u;
    var high=0u;
    var digits:array<i32,16>;
    for(var phase=0u;phase<2u;phase++) {
        for(var term=0u;term<18u;term++) {
            let axis=(term/2u)%3u;
            let row=term/6u;
            let j=(axis+1u+(term&1u))%3u;
            let k=(axis+2u-(term&1u))%3u;
            let bits=vec3(dir[axis],v[row][j],v[(row+1u)%3u][k]);
            let mag=bits&vec3(0x7fffffffu);
            if any(mag==vec3(0u)) {continue;}
            let e=mag>>vec3(23u);
            if any(e==vec3(0u))||any(e==vec3(255u)) {return 2;}
            let power=e.x+e.y+e.z;
            if phase==0u {
                low=min(low,power);high=max(high,power);
                continue;
            }
            let shift=power-low;
            let negative=((bits.x^bits.y^bits.z)>>31u)^(term&1u);
            let multiplier=select(1,-1,negative!=0u);
            let m=(mag&vec3(0x7fffffu))|vec3(0x800000u);
            // Three base-256 digits per factor. At most seven byte
            // products per coefficient, so all arithmetic fits in u32.
            var product:array<u32,9>;
            for(var x=0u;x<3u;x++){
                for(var y=0u;y<3u;y++){
                    let xy=((m.x>>(8u*x))&255u)*((m.y>>(8u*y))&255u);
                    for(var z=0u;z<3u;z++){
                        product[x+y+z]+=xy*((m.z>>(8u*z))&255u);
                    }
                }
            }
            var carry=0u;
            for(var i=0u;i<9u;i++){
                let p=product[i]+carry;
                digits[i+shift/8u]+=multiplier*i32((p&255u)<<(shift%8u));
                carry=p>>8u;
            }
        }
        if high<low {return 0;}
        if high-low>48u {return 2;}
    }
    var nonzero=false;
    for(var i=0u;i<15u;i++){
        nonzero=nonzero||((digits[i]&255)!=0);
        digits[i+1u]+=digits[i]>>8u;
    }
    if digits[15]<0 {return -1;}
    return select(0,1,nonzero||digits[15]>0);
}
fn ss_candidate(t:Triangle,o:vec3<f32>,d:vec3<f32>,limit:f32)->SheetCandidate {
    let bad=SheetCandidate(2u,0.0,limit,0.0);
    if !ss_finite3(t.a.xyz)||!ss_finite3(t.b.xyz)||!ss_finite3(t.c.xyz) {return bad;}
    let bounds_hit=ss_bounds(t,o,d,limit);
    if !ss_valid(bounds_hit) {return SheetCandidate(0u,FAR,FAR,0.0);}
    let uncertain=SheetCandidate(2u,bounds_hit.x,bounds_hit.y,0.0);
    let a=ss_vsub(ss_v(t.b.xyz),ss_v(t.a.xyz));
    let b=ss_vsub(ss_v(t.c.xyz),ss_v(t.a.xyz));
    let dv=ss_v(d);let p=ss_cross(dv,b);
    let det=ss_dot(a,p);
    if !ss_valid(det)||(det.x<=0.0 && det.y>=0.0) {return uncertain;}
    let v=ss_vsub(ss_v(o),ss_v(t.a.xyz));let q=ss_cross(v,a);
    let u=ss_div(ss_dot(v,p),det);let w=ss_div(ss_dot(dv,q),det);
    let from_end=ss_sub(vec2(1.0),ss_add(u,w));
    if !ss_valid(u)||!ss_valid(w)||!ss_valid(from_end) {return uncertain;}
    if u.y<0.0 || w.y<0.0 || from_end.y<0.0 {return SheetCandidate(0u,FAR,FAR,0.0);}
    let travel=ss_div(ss_dot(b,q),det);
    if !ss_valid(travel) {return uncertain;}
    if travel.y<0.0 || travel.x>limit {return SheetCandidate(0u,FAR,FAR,0.0);}
    // Intersect conservative geometry and AABB intervals for tighter bound.
    let low=max(travel.x,bounds_hit.x);let high=min(travel.y,bounds_hit.y);
    if high<low {return uncertain;} // inconsistent proof, never disappear
    // Opposite barycentrics for AB, BC, CA are w, 1-u-w, u.
    // Require strict interior except for a single certified internal seam.
    if min(u.x,min(w.x,from_end.x))<=0.0 {
        let vertices=array(t.a.xyz,t.b.xyz,t.c.xyz);
        let lower=vec3(w.x,from_end.x,u.x);
        let direction=select(-1,1,det.x>0.0);
        var seam=0;
        for(var edge=0u;edge<3u;edge++) {
            if lower[edge]>0.0 {continue;}
            let orientation=ss_edge_sign(d,vertices[(edge+1u)%3u],vertices[edge],o);
            if orientation==2 {return uncertain;}
            if orientation*direction<0 {return SheetCandidate(0u,FAR,FAR,0.0);}
            if orientation==0 {
                if seam!=0 || t.glass.w>=0.0 || t.brush.w!=1.0 || abs(t.brush[edge])!=1.0 {return uncertain;}
                seam=i32(t.brush[edge]);
            }
        }
        if seam<0 {return SheetCandidate(0u,FAR,FAR,0.0);}
    }
    if travel.x<=0.0||travel.y>=limit {
        return SheetCandidate(2u,low,high,0.0);
    }
    let h=low+(high-low)*0.5;
    if !(h>=low && h<=high && h>0.0 && h<limit) {return uncertain;}
    return SheetCandidate(1u,low,high,h);
}
// The immutable packed median tree stores both child slots adjacently,
// not a preorder escape index. Recover subtree packed-triangle ranges
// from the exact n/2 split at each level, starting at the pending cursor.
// Skips only a whole box proven disjoint from the original ray segment.
// Never skip a previous-primitive replay check; never prune by closest
// point, uncertain ties or the optical cursor. Returns (next,error).
fn ss_advance(next:u32,previous:u32,o:vec3<f32>,d:vec3<f32>,limit:f32)->vec2<u32> {
    let n=arrayLength(&triangles);
    var at=0u;var first=0u;var count=n;
    // The host's n/2 median tree over u32 nonempty primitives has depth
    // <=32. Every successful step advances >=1 packed triangle.
    for(var step=0u;step<32u;step++) {
        if at>=arrayLength(&nodes)||count==0u||next<first||next-first>=count {
            return vec2(next,1u);
        }
        let node=nodes[at];
        if !ss_finite3(node.lo)||!ss_finite3(node.hi)||any(node.lo>node.hi) {
            return vec2(next,1u);
        }
        if count<=4u {
            if node.start!=first||node.count!=count {return vec2(next,1u);}
        } else if node.count!=0u||node.start>=arrayLength(&nodes)||arrayLength(&nodes)-node.start<2u {
            return vec2(next,1u);
        }
        let contains_previous=previous>=first && previous-first<count;
        if !contains_previous && !ss_valid(ss_box(node.lo,node.hi,o,d,limit)) {
            return vec2(first+count,0u);
        }
        if count<=4u {
            return vec2(next,0u); // primitive still requires unchanged candidate
        }
        let left=count/2u;
        if next-first<left {at=node.start;count=left;}
        else {at=node.start+1u;first+=left;count-=left;}
    }
    return vec2(next,1u);
}
fn sheet_shadow_scan(in_q:SheetShadowQuery,o:vec3<f32>,d:vec3<f32>,limit:f32,cursor:f32,source:u32,previous:u32)->SheetShadowQuery {
    var q=in_q;
    let n=arrayLength(&triangles);
    if q.ids.z!=0u {return q;}
    if camera.optical_meta.x!=0u || !ss_finite3(o)||!ss_finite3(d)||!ss_finite(limit)||!(limit>0.0&&limit<=FAR)
        || !(cursor>=0.0 && cursor<limit) || abs(dot(d,d)-1.0)>9.5367431640625e-7
        || q.ids.x>n || source>=n || (previous!=MISS&&previous>=n) {
        q.ids.z=3u;q.ids.w=SHEET_UNSUPPORTED_ERROR;return q;
    }
    // Packed normal-or-zero directions only. Test bits so subnormals do not
    // get silently interpreted as zero by arithmetic on a flushing adapter.
    for(var k=0u;k<3u;k++){
        let bits=bitcast<u32>(d[k])&0x7fffffffu;
        if bits>0u&&bits<0x00800000u {q.ids.z=3u;q.ids.w=SHEET_GEOMETRY_ERROR;return q;}
    }
    for(var j=0u;j<SHEET_SCAN_CHUNK && q.ids.x<n;j++){
        let i=q.ids.x;
        let next=ss_advance(i,previous,o,d,limit);
        if next.y!=0u||next.x<i||next.x>n {
            q.ids.z=3u;q.ids.w=SHEET_GEOMETRY_ERROR;return q;
        }
        if next.x>i {q.ids.x=next.x;continue;}
        q.ids.x=i+1u;
        if i==source {continue;} // existing certified outward source exclusion
        let hit=ss_candidate(triangles[i],o,d,limit);
        if hit.kind==0u {continue;}
        if i==previous {
            if hit.kind!=1u||hit.hi!=cursor {q.ids.z=3u;q.ids.w=SHEET_GEOMETRY_ERROR;return q;}
            continue;
        }
        if hit.hi<cursor {continue;}
        if hit.kind!=1u||hit.lo<=cursor {
            q.range.z=min(q.range.z,max(cursor,hit.lo));continue;
        }
        if q.ids.y==MISS||hit.lo<q.range.x {
            if q.ids.y!=MISS {q.range.z=min(q.range.z,q.range.x);}
            q.ids.y=i;q.range.x=hit.lo;q.range.y=hit.hi;q.range.w=hit.t;
        } else {q.range.z=min(q.range.z,hit.lo);}
    }
    return q;
}
// Weighted output, never independent T then source. Normalized mantissas
// prevent tiny attenuation or a polarization factor from underflowing
// before it acts on bright finite source. Subnormal nonzero results are
// explicit numerical failures; values strictly below half minsub round zero.
struct SheetScaled { value:f32, ok:bool };
fn ss_scaled(source:f32,passage:f32,den1:f32,den2:f32,depth:f32,half_term:bool)->SheetScaled {
    if !ss_finite(source)||source<0.0||!ss_finite(passage)||passage<=0.0
       || !ss_finite(den1)||!ss_finite(den2)||den1<=0.0||den2<=0.0|| !(depth>=0.0) {
        return SheetScaled(0.0,false);
    }
    if source==0.0 {return SheetScaled(0.0,(bitcast<u32>(source)&0x7fffffffu)==0u);}
    if source<SS_MIN||passage<SS_MIN||den1<SS_MIN||den2<SS_MIN {return SheetScaled(0.0,false);}
    // Beyond 300 base-2 attenuation exponents, even maximum source
    // multiplied by physical passage<=1 cannot reach half minsub.
    let e=-depth*1.4426950408889634;
    if e < -300.0 {return SheetScaled(0.0,true);}
    if !ss_finite(e) {return SheetScaled(0.0,false);}
    let base=floor(e);
    let s=frexp(source);let p=frexp(passage);let f=frexp(den1);let g=frexp(den2);
    let m=frexp(s.fract*p.fract*p.fract/(f.fract*g.fract)*exp2(e-base));
    let power=s.exp+2*p.exp-f.exp-g.exp+i32(base)+m.exp-select(0,1,half_term);
    // Each half must be below quarter minsub before its zero can be
    // combined with another such half without rounding the pair up.
    if power < select(-149,-150,half_term) {return SheetScaled(0.0,true);}
    if power < -125 || power > 128 {return SheetScaled(0.0,false);}
    let value=ldexp(m.fract,power);
    return SheetScaled(value,ss_finite(value)&&value>=SS_MIN);
}
struct SheetWeight { rgb:vec3<f32>, ok:bool };
fn ss_weight(t:Triangle,h:vec3<f32>,d:vec3<f32>,weighted:vec3<f32>)->SheetWeight {
    let bad=SheetWeight(vec3(0.0),false);
    let eta=-t.glass.w;let tau=t.glass.xyz;
    if !(eta>=1.0&&eta<=3.0)||!ss_finite3(tau)||any(tau<vec3(0.0))||!ss_finite3(weighted)||any(weighted<vec3(0.0)) {return bad;}
    let frame=thin_sheet_frame(t,h,d);
    // Marked transport uses geometric normal as agreed with the caller.
    let ci=clamp(-dot(frame.ng,d),0.0,1.0);
    if !(dot(frame.ng,frame.ng)>0.0&&-dot(frame.ng,d)>0.0&&ci>0.0) {return bad;}
    var out=vec3(0.0);
    if eta==1.0 {
        for(var channel=0u;channel<3u;channel++){
            let v=ss_scaled(weighted[channel],1.0,1.0,1.0,tau[channel]/ci,false);
            if !v.ok {return bad;}out[channel]=v.value;
        }
    } else {
        let optical=thin_sheet_optics(ci,eta);
        if !(optical.ct>0.0&&optical.s.passage>0.0&&optical.p.passage>0.0) {return bad;}
        for(var channel=0u;channel<3u;channel++){
            let depth=tau[channel]/optical.ct;let a=exp(-depth);
            let s=ss_scaled(weighted[channel],optical.s.passage,optical.s.passage+optical.s.r*(1.0-a),1.0+optical.s.r*a,depth,true);
            let p=ss_scaled(weighted[channel],optical.p.passage,optical.p.passage+optical.p.r*(1.0-a),1.0+optical.p.r*a,depth,true);
            if !s.ok||!p.ok {return bad;}out[channel]=s.value+p.value;
        }
    }
    // Physical transmission<=1. Do not clamp a computed result. If
    // rounding/implementation exceeds the input, refuse instead.
    if !ss_finite3(out)||any(out>weighted) {return bad;}
    return SheetWeight(out,true);
}
fn sheet_shadow_commit(q:SheetShadowQuery,o:vec3<f32>,d:vec3<f32>,limit:f32,cursor:f32,previous:u32,remaining:u32,weighted:vec3<f32>)->SheetShadowStep {
    let failed=SheetShadowStep(vec3(0.0),cursor,previous,3u,SHEET_GEOMETRY_ERROR);
    if q.ids.z!=0u {return SheetShadowStep(vec3(0.0),cursor,previous,3u,q.ids.w);}
    if q.ids.x!=arrayLength(&triangles)||!ss_finite3(weighted)||any(weighted<vec3(0.0)) {return failed;}
    if q.ids.y==MISS {
        if q.range.z<=limit {return failed;}
        return SheetShadowStep(weighted,cursor,previous,0u,0u);
    }
    if q.ids.y>=arrayLength(&triangles)||!(q.range.x>cursor&&q.range.y>=q.range.x&&q.range.y<limit&&q.range.z>q.range.y) {return failed;}
    let t=triangles[q.ids.y];
    if t.glass.w>0.0 {return SheetShadowStep(vec3(0.0),cursor,previous,3u,SHEET_UNSUPPORTED_ERROR);}
    if t.glass.w==0.0||(t.glass.w<0.0&&t.brush.w==0.0) {return SheetShadowStep(vec3(0.0),cursor,previous,2u,0u);}
    if t.brush.w!=1.0||remaining==0u||q.ids.y==previous {return failed;}
    let v=ss_weight(t,o+d*q.range.w,d,weighted);
    if !v.ok {return failed;}
    return SheetShadowStep(v.rgb,q.range.y,q.ids.y,1u,0u);
}
