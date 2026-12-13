// Exact dyadic cold path on one private arena. Only live limbs are cleared;
// passing one pointer avoids compiler materialization of nested arrays.
const XRADIX:u32=32768u;
const XM:u32=32767u;
const XL:u32=114u;
struct XInt { limbs:array<u32,114>, n:u32, flags:u32 }
alias XArena=array<XInt,32>;
struct XTri { a:vec3<u32>, b:vec3<u32>, c:vec3<u32> }
struct XQuery { first:XTri, second:XTri, hi:vec3<u32>, lo:vec3<u32>, direction:vec3<u32> }

fn xread(a:ptr<function,XArena>,x:u32,i:u32)->u32 {
    if i>=(*a)[x].n {return 0u;}
    return (*a)[x].limbs[i];
}
fn xclear(a:ptr<function,XArena>,x:u32,f:u32) {
    (*a)[x].n=0u;(*a)[x].flags=f;
}
fn xtrim(a:ptr<function,XArena>,x:u32) {
    var n=(*a)[x].n;
    while n>0u {
        if (*a)[x].limbs[n-1u]!=0u {break;}
        n-=1u;
    }
    (*a)[x].n=n;
    if n==0u {(*a)[x].flags&=2u;}
}
fn xabs_cmp(a:ptr<function,XArena>,x:u32,y:u32)->i32 {
    let n=(*a)[x].n;let m=(*a)[y].n;
    if n!=m {return select(-1,1,n>m);}
    var j=n;
    while j>0u {
        j-=1u;
        let v=(*a)[x].limbs[j];let w=(*a)[y].limbs[j];
        if v!=w {return select(-1,1,v>w);}
    }
    return 0;
}
fn xneg(a:ptr<function,XArena>,x:u32) {
    if (*a)[x].n!=0u {(*a)[x].flags^=1u;}
}
// Outputs are distinct from inputs. Bit 0 is sign; bit 1 is invalid.
fn xadd(a:ptr<function,XArena>,x:u32,y:u32,z:u32,sub:bool) {
    let xf=(*a)[x].flags;let yf=(*a)[y].flags^u32(sub && (*a)[y].n!=0u);
    if ((xf|yf)&2u)!=0u {xclear(a,z,2u);return;}
    let n=(*a)[x].n;let m=(*a)[y].n;
    if xf==yf {
        let nout=max(n,m);
        var carry=0u;
        for(var i=0u;i<nout;i++){
            let v=xread(a,x,i)+xread(a,y,i)+carry;
            (*a)[z].limbs[i]=v&XM;
            carry=v>>15u;
        }
        (*a)[z].n=nout;(*a)[z].flags=xf;
        if carry!=0u {
            if nout>=XL {xclear(a,z,2u);return;}
            (*a)[z].limbs[nout]=carry;(*a)[z].n=nout+1u;
        }
        return;
    }
    let order=xabs_cmp(a,x,y);
    if order==0 {xclear(a,z,0u);return;}
    let big=select(y,x,order>0);let little=select(x,y,order>0);
    let len=(*a)[big].n;
    var borrow=0u;
    for(var i=0u;i<len;i++){
        let left=(*a)[big].limbs[i];let right=xread(a,little,i)+borrow;
        borrow=u32(left<right);
        (*a)[z].limbs[i]=(XRADIX+left-right)&XM;
    }
    if borrow!=0u {xclear(a,z,2u);return;}
    (*a)[z].n=len;(*a)[z].flags=select(yf,xf,order>0);
    xtrim(a,z);
}
fn xmul(a:ptr<function,XArena>,x:u32,y:u32,z:u32) {
    let flags=(*a)[x].flags|(*a)[y].flags;
    if (flags&2u)!=0u {xclear(a,z,2u);return;}
    let n=(*a)[x].n;let m=(*a)[y].n;
    if n==0u||m==0u {xclear(a,z,0u);return;}
    let total=n+m;
    if total>XL {xclear(a,z,2u);return;}
    for(var j=0u;j<total;j++){(*a)[z].limbs[j]=0u;}
    for(var i=0u;i<n;i++){
        let lhs=(*a)[x].limbs[i];
        var carry=0u;
        for(var j=0u;j<m;j++){
            let v=(*a)[z].limbs[i+j]+lhs*(*a)[y].limbs[j]+carry;
            (*a)[z].limbs[i+j]=v&XM;carry=v>>15u;
        }
        (*a)[z].limbs[i+m]=carry;
    }
    (*a)[z].n=total;(*a)[z].flags=((*a)[x].flags^(*a)[y].flags)&1u;
    xtrim(a,z);
}
fn xfloat_parts(raw:u32)->vec3<u32> {
    let exponent=(raw>>23u)&255u;
    let mantissa=(raw&0x7fffffu)|select(0u,0x800000u,exponent!=0u);
    return vec3(mantissa,max(exponent,1u)-1u,exponent);
}
fn xmin_anchor(raw:u32,anchor:u32)->u32 {
    let p=xfloat_parts(raw);
    if p.x==0u {return anchor;}
    return min(anchor,p.y+firstTrailingBit(p.x));
}
fn xvalue(a:ptr<function,XArena>,z:u32,raw:u32,anchor:u32) {
    let p=xfloat_parts(raw);
    xclear(a,z,0u);
    if p.z==255u {xclear(a,z,2u);return;}
    for(var i=0u;i<24u;i++){
        if ((p.x>>i)&1u)==0u {continue;}
        if p.y+i<anchor {xclear(a,z,2u);return;}
        let bit=p.y+i-anchor; let k=bit/15u;
        if k>=XL {xclear(a,z,2u);return;}
        var n=(*a)[z].n;
        while n<=k {(*a)[z].limbs[n]=0u;n+=1u;}
        (*a)[z].n=n;
        (*a)[z].limbs[k]|=1u<<(bit%15u);
    }
    (*a)[z].flags=u32((*a)[z].n!=0u && raw>>31u!=0u);
}
fn xdot(a:ptr<function,XArena>,x:u32,y:u32,out:u32) {
    xmul(a,x,y,30u);xmul(a,x+1u,y+1u,31u);
    xadd(a,30u,31u,29u,false);xmul(a,x+2u,y+2u,30u);
    xadd(a,29u,30u,out,false);
}
fn xcross(a:ptr<function,XArena>,x:u32,y:u32,out:u32) {
    for(var k=0u;k<3u;k++){
        let i=(k+1u)%3u;let j=(k+2u)%3u;
        xmul(a,x+i,y+j,30u);xmul(a,x+j,y+i,31u);
        xadd(a,30u,31u,out+k,true);
    }
}
fn xtriangle(a:ptr<function,XArena>,t:XTri,anchor:u32,num:u32,den:u32)->u32 {
    for(var k=0u;k<3u;k++){
        xvalue(a,28u,t.a[k],anchor);xvalue(a,30u,t.b[k],anchor);xvalue(a,31u,t.c[k],anchor);
        xadd(a,30u,28u,6u+k,true);xadd(a,31u,28u,9u+k,true);xadd(a,k,28u,12u+k,true);
    }
    xcross(a,3u,9u,15u);xcross(a,12u,6u,18u);
    xdot(a,6u,15u,den);xdot(a,12u,15u,25u);xdot(a,3u,18u,26u);xdot(a,9u,18u,num);
    if (((*a)[den].flags|(*a)[num].flags|(*a)[25u].flags|(*a)[26u].flags)&2u)!=0u {return 4u;}
    if (*a)[den].n==0u {return 0u;}
    if ((*a)[den].flags&1u)!=0u {xneg(a,den);xneg(a,num);xneg(a,25u);xneg(a,26u);}
    xadd(a,25u,26u,27u,false);
    if ((*a)[27u].flags&2u)!=0u {return 4u;}
    if (((*a)[num].flags|(*a)[25u].flags|(*a)[26u].flags)&1u)!=0u || xabs_cmp(a,27u,den)>0 {return 0u;}
    return 1u;
}
fn exact_event_order(q:XQuery)->u32 {
    var s=277u;
    for(var i=0u;i<3u;i++){
        s=xmin_anchor(q.first.a[i],s);s=xmin_anchor(q.first.b[i],s);s=xmin_anchor(q.first.c[i],s);
        s=xmin_anchor(q.second.a[i],s);s=xmin_anchor(q.second.b[i],s);s=xmin_anchor(q.second.c[i],s);
        s=xmin_anchor(q.hi[i],s);s=xmin_anchor(q.lo[i],s);s=xmin_anchor(q.direction[i],s);
    }
    var arena:XArena;
    for(var i=0u;i<3u;i++){
        xvalue(&arena,30u,q.hi[i],s);xvalue(&arena,31u,q.lo[i],s);xadd(&arena,30u,31u,i,false);
        xvalue(&arena,3u+i,q.direction[i],s);
    }
    let g=xtriangle(&arena,q.first,s,21u,22u);let m=xtriangle(&arena,q.second,s,23u,24u);
    if g==4u||m==4u {return 4u;}
    if g==0u||m==0u {return g+2u*m;}
    xmul(&arena,21u,24u,25u);xmul(&arena,23u,22u,26u);
    if ((arena[25u].flags|arena[26u].flags)&2u)!=0u {return 4u;}
    let order=xabs_cmp(&arena,25u,26u);
    if order==0 {return 3u;}
    return select(2u,1u,order<0);
}
// Private fast filter only: prove an ordering or leave it to the exact queue.
// The f32 boundaries are expanded after each elementary operation; bit-level
// conversions constrain reassociation and preserve directed guard margins.
// If an adapter flushes a subnormal, widen through zero and min-normal.
const INORMAL:f32=1.1754943508222875e-38;
struct XI { lo:f32, hi:f32, valid:bool }
struct IHit { num:XI, den:XI, candidate:u32 }
fn ix(raw:u32)->XI{
    let mag=raw&0x7fffffffu;
    if mag>=0x7f800000u {return XI(0,0,false);}
    if mag>0u && mag<0x00800000u {
        return XI(select(0,-INORMAL,raw>>31u!=0u),select(INORMAL,0,raw>>31u!=0u),true);
    }
    let v=bitcast<f32>(raw);
    return XI(v,v,true);
}
fn ix_expand(lo:f32,hi:f32)->XI{
    let a=bitcast<u32>(lo);let b=bitcast<u32>(hi);
    let am=a&0x7fffffffu;let bm=b&0x7fffffffu;
    if max(am,bm)>=0x7f7ffffeu { return XI(0,0,false); }
    // Two ULP guard around normal arithmetic, with extra FTZ coverage.
    var l=-INORMAL;var h=INORMAL;
    if am>0x00800002u {l=bitcast<f32>(select(a-2u,a+2u,a>>31u!=0u));}
    if bm>0x00800002u {h=bitcast<f32>(select(b+2u,b-2u,b>>31u!=0u));}
    return XI(l,h,true);
}
fn iz(v:XI)->bool{return v.lo==0 && v.hi==0;}
fn ineg(v:XI)->XI{return XI(-v.hi,-v.lo,v.valid);}
fn iadd(a:XI,b:XI)->XI{
    if !a.valid || !b.valid {return XI(0,0,false);}
    if iz(a) {return b;}
    if iz(b) {return a;}
    return ix_expand(a.lo+b.lo,a.hi+b.hi);
}
fn isub(a:XI,b:XI)->XI{return iadd(a,ineg(b));}
fn imul(a:XI,b:XI)->XI{
    if !a.valid || !b.valid {return XI(0,0,false);}
    if iz(a) || iz(b) {return XI(0,0,true);}
    let u=vec4(a.lo*b.lo,a.lo*b.hi,a.hi*b.lo,a.hi*b.hi);
    for(var i=0u;i<4u;i++){
        if (bitcast<u32>(u[i])&0x7fffffffu)>=0x7f800000u {return XI(0,0,false);}
    }
    return ix_expand(min(min(u.x,u.y),min(u.z,u.w)),max(max(u.x,u.y),max(u.z,u.w)));
}
fn iv(p:vec3<u32>)->array<XI,3>{return array<XI,3>(ix(p.x),ix(p.y),ix(p.z));}
fn ivadd(a:array<XI,3>,b:array<XI,3>)->array<XI,3>{return array<XI,3>(iadd(a[0],b[0]),iadd(a[1],b[1]),iadd(a[2],b[2]));}
fn ivsub(a:array<XI,3>,b:array<XI,3>)->array<XI,3>{return array<XI,3>(isub(a[0],b[0]),isub(a[1],b[1]),isub(a[2],b[2]));}
fn idot(a:array<XI,3>,b:array<XI,3>)->XI{
    return iadd(iadd(imul(a[0],b[0]),imul(a[1],b[1])),imul(a[2],b[2]));
}
fn icross(a:array<XI,3>,b:array<XI,3>)->array<XI,3>{
    return array<XI,3>(
        isub(imul(a[1],b[2]),imul(a[2],b[1])),
        isub(imul(a[2],b[0]),imul(a[0],b[2])),
        isub(imul(a[0],b[1]),imul(a[1],b[0]))
    );
}
fn itri(t:XTri,o:array<XI,3>,d:array<XI,3>)->IHit {
    let a=iv(t.a);let e=ivsub(iv(t.b),a);let f=ivsub(iv(t.c),a);
    let s=ivsub(o,a);let p=icross(d,f);let v=icross(s,e);
    var den=idot(e,p);var num=idot(f,v);var u=idot(s,p);var w=idot(d,v);
    if !den.valid || !num.valid || !u.valid || !w.valid {return IHit(num,den,4u);}
    if iz(den) {return IHit(num,den,0u);}
    if den.hi<0 {den=ineg(den);num=ineg(num);u=ineg(u);w=ineg(w);}
    if den.lo<=0 {return IHit(num,den,4u);}
    let remain=isub(den,iadd(u,w));
    if !remain.valid {return IHit(num,den,4u);}
    if min(min(remain.hi,num.hi),min(u.hi,w.hi))<0 {return IHit(num,den,0u);}
    if min(min(remain.lo,num.lo),min(u.lo,w.lo))>=0 {return IHit(num,den,1u);}
    return IHit(num,den,4u);
}
fn interval_event_order(q:XQuery)->u32 {
    let o=ivadd(iv(q.hi),iv(q.lo));let d=iv(q.direction);
    let x=itri(q.first,o,d);let y=itri(q.second,o,d);
    if x.candidate==4u || y.candidate==4u {return 4u;}
    if x.candidate==0u || y.candidate==0u {return x.candidate+2u*y.candidate;}
    let v=isub(imul(x.num,y.den),imul(y.num,x.den));
    if !v.valid {return 4u;}
    if v.hi<0 {return 1u;}
    if v.lo>0 {return 2u;}
    return 4u;
}
const PBOUND:u32=0x48000000u;
const PREPLAY:u32=4u;
fn ppeak(t:XTri)->vec3<u32> {
    return max(max(t.a & vec3<u32>(0x7fffffffu),t.b & vec3<u32>(0x7fffffffu)),t.c & vec3<u32>(0x7fffffffu));
}
fn pmax3(v:vec3<u32>)->u32 {return max(v.x,max(v.y,v.z));}
fn pspace_peak(q:XQuery)->u32 {
    return pmax3(max(max(ppeak(q.first),ppeak(q.second)),q.hi & vec3<u32>(0x7fffffffu)));
}
fn pxyz_peak(q:XQuery)->u32 {return max(pspace_peak(q),pmax3(q.lo & vec3<u32>(0x7fffffffu)));}
fn pd_peak(q:XQuery)->u32 {return pmax3(q.direction & vec3<u32>(0x7fffffffu));}
fn bounded_order(q:XQuery)->u32 {
    if max(pxyz_peak(q),pd_peak(q))>PBOUND {return PREPLAY;}
    return interval_event_order(q);
}
// Finite and nonzero: actual highest set-bit power of the represented dyadic.
fn pe(raw:u32)->i32 {
    let a=raw & 0x7fffffffu;
    if a>=0x00800000u {return i32(a>>23u)-127;}
    return -118-i32(countLeadingZeros(a));
}
// Return all-ones sentinel when an exact normal binary32 encoding is impossible.
fn pscaled(raw:u32,shift:i32)->u32 {
    let a=raw & 0x7fffffffu;
    if a==0u {return raw;}
    let exp=pe(raw)+shift;
    if exp< -126 || exp>127 {return 0xffffffffu;}
    var frac=a & 0x007fffffu;
    if a<0x00800000u {frac=(a<<(countLeadingZeros(a)-8u)) & 0x007fffffu;}
    return (raw & 0x80000000u) | (u32(exp+127)<<23u) | frac;
}
fn pv(v:vec3<u32>,shift:i32)->vec3<u32> {
    return vec3<u32>(pscaled(v.x,shift),pscaled(v.y,shift),pscaled(v.z,shift));
}
fn pt(t:XTri,shift:i32)->XTri {return XTri(pv(t.a,shift),pv(t.b,shift),pv(t.c,shift));}
fn normalized_order(q:XQuery)->u32 {
    let xyz=pxyz_peak(q);let d=pd_peak(q);
    if max(xyz,d)>=0x7f800000u || d==0u {return PREPLAY;}
    var sx=0;
    if xyz>0u {sx=-pe(xyz)-1;}
    let sd=-pe(d)-1;
    let r=XQuery(pt(q.first,sx),pt(q.second,sx),pv(q.hi,sx),pv(q.lo,sx),pv(q.direction,sd));
    // Sentinel detected by the RAW bound before arithmetic.
    return bounded_order(r);
}
@group(0) @binding(0) var<storage, read> queries:array<XQuery>;
@group(0) @binding(1) var<storage, read_write> results:array<vec2<u32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>) {
  if id.x >= min(arrayLength(&queries),arrayLength(&results)) {return;}
  let q=queries[id.x];
  results[id.x]=vec2<u32>(normalized_order(q),exact_event_order(q));
}
