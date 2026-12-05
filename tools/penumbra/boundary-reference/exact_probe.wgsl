// Standalone exact dyadic fallback probe, not the renderer's default.
// A nonzero value is sign times a finite base-65536 digit array times
// 65536^base. No floating operations precede the binary32 decode.
struct Lane { hi:vec4<u32>, lo:vec4<u32>, d:vec4<u32>, a:vec4<u32>, b:vec4<u32>, c:vec4<u32> };
@group(0) @binding(0) var<storage, read> inputs:array<Lane>;
@group(0) @binding(1) var<storage, read_write> outputs:array<vec4<f32>>;

const N:i32=24;
const MASK:u32=65535u;
struct Int { digits:array<u32,24>, base:i32, len:i32, sign:i32 };
struct V { x:Int,y:Int,z:Int };
struct Hit { mode:u32, entry:bool, num:Int, den:Int };

fn uncertain()->Int { var x:Int; x.len=-1; return x; }
fn normalize(x:Int)->Int {
    var y=x;
    loop {
        if y.len<=0 || y.digits[y.len-1]!=0u {break;}
        y.len-=1;
    }
    if y.len==0 {y.sign=0;}
    return y;
}
fn decode(bits:u32)->Int {
    let e=(bits>>23u)&255u;
    if e==255u {return uncertain();}
    var x:Int;
    let m=(bits&8388607u) | select(8388608u,0u,e==0u);
    if m==0u {return x;}
    let exp=select(i32(e)-150,-149,e==0u);
    x.base=(exp-((exp%16+16)%16))/16;
    let shift=u32(exp-16*x.base);
    let lo=m<<shift;
    x.digits[0]=lo&MASK;
    x.digits[1]=(lo>>16u)&MASK;
    if shift!=0u {x.digits[2]=(m>>(32u-shift))&MASK;}
    x.sign=select(1,-1,(bits>>31u)!=0u);
    x.len=3;
    return normalize(x);
}
fn digit(a:Int,i:i32)->u32 {
    let k=i-a.base;
    if k<0 || k>=a.len {return 0u;}
    return a.digits[k];
}
fn magnitude(a:Int,b:Int)->i32 {
    let ae=a.base+a.len; let be=b.base+b.len;
    if ae!=be {return select(-1,1,ae>be);}
    var i=ae-1;
    loop {
        if i<min(a.base,b.base) {break;}
        let x=digit(a,i); let y=digit(b,i);
        if x!=y {return select(-1,1,x>y);}
        i-=1;
    }
    return 0;
}
fn neg(a:Int)->Int {var b=a;b.sign=-b.sign;return b;}
fn add(a:Int,b:Int)->Int {
    if min(a.len,b.len)<0 {return uncertain();}
    if a.sign==0 {return b;}
    if b.sign==0 {return a;}
    let lo=min(a.base,b.base);
    let hi=max(a.base+a.len,b.base+b.len);
    if hi-lo>N {return uncertain();}
    var c:Int; c.base=lo; c.len=hi-lo;
    if a.sign==b.sign {
        var carry=0u;
        for(var i=lo;i<hi;i+=1) {
            let t=digit(a,i)+digit(b,i)+carry;
            c.digits[i-lo]=t&MASK; carry=t>>16u;
        }
        if carry!=0u {
            if c.len==N {return uncertain();}
            c.digits[c.len]=carry; c.len+=1;
        }
        c.sign=a.sign;
        return c;
    }
    let order=magnitude(a,b);
    let direction=select(-1,1,order>=0);
    var borrow=0;
    for(var i=lo;i<hi;i+=1) {
        let t=direction*(i32(digit(a,i))-i32(digit(b,i)))-borrow;
        borrow=select(0,1,t<0);
        c.digits[i-lo]=u32(t+borrow*65536);
    }
    c.sign=a.sign*direction;
    return normalize(c);
}
fn sub(a:Int,b:Int)->Int {return add(a,neg(b));}
fn mul(a:Int,b:Int)->Int {
    if min(a.len,b.len)<0 {return uncertain();}
    var c:Int;
    if a.sign*b.sign==0 {return c;}
    if a.len+b.len>N {return uncertain();}
    c.base=a.base+b.base; c.len=a.len+b.len; c.sign=a.sign*b.sign;
    for(var i=0;i<a.len;i+=1) {
        var carry=0u;
        for(var j=0;j<b.len;j+=1) {
            // Sum <= 65535^2 + 65535 + 65535 == UINT_MAX.
            let k=i+j;
            let t=a.digits[i]*b.digits[j]+c.digits[k]+carry;
            c.digits[k]=t&MASK; carry=t>>16u;
        }
        c.digits[i+b.len]=carry;
    }
    return normalize(c);
}
fn exact(u:vec3<u32>)->V {
    return V(decode(u.x),decode(u.y),decode(u.z));
}
fn vadd(a:V,b:V)->V {return V(add(a.x,b.x),add(a.y,b.y),add(a.z,b.z));}
fn vsub(a:V,b:V)->V {return V(sub(a.x,b.x),sub(a.y,b.y),sub(a.z,b.z));}
fn idot(a:V,b:V)->Int {return add(add(mul(a.x,b.x),mul(a.y,b.y)),mul(a.z,b.z));}
fn icross(a:V,b:V)->V {
    return V(sub(mul(a.y,b.z),mul(a.z,b.y)),sub(mul(a.z,b.x),mul(a.x,b.z)),sub(mul(a.x,b.y),mul(a.y,b.x)));
}
fn sided(a:Int,s:i32)->Int {var b=a;b.sign*=s;return b;}
fn evaluate(l:Lane)->Hit {
    var out:Hit; out.mode=2u;
    let a=exact(l.a.xyz);
    let r=vadd(vsub(exact(l.hi.xyz),a),exact(l.lo.xyz));
    let e=vsub(exact(l.b.xyz),a);let f=vsub(exact(l.c.xyz),a);let d=exact(l.d.xyz);
    let p=icross(d,f);let q=icross(r,e);
    let den=idot(e,p);
    if den.len<0 || den.sign==0 {return out;}
    let u=sided(idot(r,p),den.sign);let v=sided(idot(d,q),den.sign);
    let det=sided(den,den.sign);
    let w=sub(sub(det,u),v);
    let t=sided(idot(f,q),den.sign);
    if min(min(u.len,v.len),min(w.len,t.len))<0 {return out;}
    let side=min(min(u.sign,v.sign),min(w.sign,t.sign));
    if side<0 {out.mode=0u;return out;}
    // Edge/origin events need explicit ownership; don't force a triangle.
    if side==0 {return out;}
    return Hit(1u,den.sign>0,t,det);
}
@compute @workgroup_size(8)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&inputs) {return;}
    let a=evaluate(inputs[id.x]);
    outputs[id.x]=vec4(f32(a.mode),select(0.0,1.0,a.entry),0.0,0.0);
}
@compute @workgroup_size(8)
fn order_pairs(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&outputs) {return;}
    let k=2u*id.x;
    let a=evaluate(inputs[k]);let b=evaluate(inputs[k+1u]);
    var choice=3.0;
    if a.mode==1u && b.mode==0u {choice=1.0;}
    else if a.mode==0u && b.mode==1u {choice=2.0;}
    else if a.mode==1u && b.mode==1u {
        let diff=sub(mul(a.num,b.den),mul(b.num,a.den));
        if diff.len>=0 && diff.sign!=0 {choice=select(2.0,1.0,diff.sign<0);}
    }
    outputs[id.x]=vec4(choice,f32(a.mode),f32(b.mode),0.0);
}
