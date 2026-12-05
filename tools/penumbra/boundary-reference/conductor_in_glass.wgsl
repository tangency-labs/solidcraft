// Qualification kernel. No contact discovery, authored optical database,
// rough BSDF, or promotion to the default renderer.
struct Request {
    indices: vec4<f32>, // incident dielectric n, absolute metal n and k, cosine
    chord: vec4<f32>,   // dielectric absorption /mm, incident travel in mm
};
struct Receipt {
    interface_power: vec4<f32>, // Rs, As, Rp, Ap
    chord_power: vec4<f32>,  // reflected, metal heat, dielectric heat, admitted
};
@group(0) @binding(0) var<storage, read> requests:array<Request>;
@group(0) @binding(1) var<storage, read_write> receipts:array<Receipt>;

fn bounded(x:f32,lo:f32,hi:f32)->bool {return x>=lo && x<=hi;}

fn evaluate(input:Request)->Receipt {
    let v=input.indices;
    let c=v.w;
    let chord=input.chord.xy;
    let reject=Receipt(vec4(0.0),vec4(0.0));
    if !bounded(v.x,1.0,10.0) || !bounded(v.y,1e-5,1e3) ||
       !bounded(v.z,1e-5,1e3) || !bounded(c,0.0,1.0) ||
       !bounded(chord.x,0.0,1e6) || !bounded(chord.y,0.0,1e6) {
        return reject;
    }
    let tau=chord.x*chord.y;
    let attenuation=exp(-tau);
    let heat=select(1.0-attenuation,tau*(1.0+tau*(-0.5+tau/6.0)),tau<0.015);
    // Evaluate the limiting value explicitly. Do not divide by the
    // incident angle cosine or turn grazing into a medium transition.
    if c==0.0 {
        return Receipt(vec4(1.0,0.0,1.0,0.0),vec4(attenuation,0.0,heat,1.0));
    }
    let n=v.y/v.x;
    let k=v.z/v.x;
    let z=vec2((n-k)*(n+k),2.0*n*k);
    let g=vec2(z.x-(1.0-c)*(1.0+c),z.y);
    let h=length(g);
    let large=sqrt(0.5*(h+abs(g.x)));
    let small=g.y/(2.0*large);
    let q=select(vec2(small,large),vec2(large,small),g.x>=0.0);
    if !(q.x>0.0 && q.y>0.0) {return reject;}

    let sv=vec2(c,0.0)-q;
    let sw=vec2(c,0.0)+q;
    let pv=z*c-q;
    let pw=z*c+q;
    let sd=dot(sw,sw);
    let pd=dot(pw,pw);
    let r=vec2(dot(sv,sv)/sd,dot(pv,pv)/pd);
    // Direct absorbed flux; no subtraction of 1-R near grazing.
    // Re(z*conj(q)) = q.re * (|q|^2 + sin(theta_i)^2), a
    // nonnegative identity even for nearly lossless optical constants.
    let absorbed=vec2(4.0*c*q.x/sd,4.0*c*q.x*(h+(1.0-c)*(1.0+c))/pd);
    if !all(r>=vec2(0.0)) || !all(r<=vec2(1.00001)) ||
       !all(absorbed>=vec2(0.0)) || !all(absorbed<=vec2(1.00001)) ||
       !all(abs(r+absorbed-vec2(1.0))<vec2(0.00001)) {return reject;}
    let rp=0.5*(r.x+r.y);
    let ap=0.5*(absorbed.x+absorbed.y);
    return Receipt(vec4(r.x,absorbed.x,r.y,absorbed.y),vec4(attenuation*rp,attenuation*ap,heat,1.0));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&requests) || id.x>=arrayLength(&receipts) {return;}
    receipts[id.x]=evaluate(requests[id.x]);
}
