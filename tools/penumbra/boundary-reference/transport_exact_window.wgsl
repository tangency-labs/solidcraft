// Exact retained binary32 interval test. Compose after the shared exact-probe
// arithmetic (before its main); it neither proves candidate completeness nor
// accepts a zero/coplanar source, even if an input happens to be the last face.
fn exact_window(l:Lane)->vec4<f32> {
    let end=decode(l.hi.w);
    if end.len<0 || end.sign<=0 {return vec4(2.0,0.0,0.0,0.0);}
    let h=evaluate(l);
    if h.mode!=1u {return vec4(f32(h.mode),0.0,0.0,0.0);}
    let scaled=mul(h.den,end);
    if scaled.len<0 || scaled.sign<=0 {return vec4(2.0,0.0,0.0,0.0);}
    // t < end without forming a floating quotient; an exact endpoint is out.
    let order=magnitude(h.num,scaled);
    if order>=0 {return vec4(3.0,0.0,select(0.0,1.0,order==0),0.0);}
    return vec4(1.0,select(0.0,1.0,h.entry),0.0,0.0);
}
@compute @workgroup_size(8)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&inputs){return;}
    outputs[id.x]=exact_window(inputs[id.x]);
}
