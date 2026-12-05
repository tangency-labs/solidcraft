// Diagnostic only. Relies on the native compensated arithmetic helpers.
// Produces an unbiased two-word incident anchor. The selected primitive,
// conservative interior proof and global first-event authority are caller
// responsibilities: strict signs here are a numerical check, not a certificate.
struct TransportProbeAnchor {
    hi: vec3<f32>,
    lo: vec3<f32>,
    travel: vec2<f32>,
    valid: bool,
}

fn transport_probe_quotient(n:vec2<f32>, d:vec2<f32>)->vec2<f32> {
    let a=n.x/d.x;
    let r=shell_precise_dp_sub(n,shell_precise_dp_mul(d,vec2(a,0.0)));
    let q=shell_precise_dp_sum(a,r.x/d.x);
    let b=shell_precise_dp_sub(n,shell_precise_dp_mul(d,q));
    return shell_precise_dp_add(q,vec2(b.x/d.x,0.0));
}

fn transport_probe_anchor(t:Triangle, o:vec3<f32>, low:vec3<f32>,
                          direction:vec3<f32>, end:f32)->TransportProbeAnchor {
    let bad=TransportProbeAnchor(vec3(0.0),vec3(0.0),vec2(0.0),false);
    var e:array<vec2<f32>,3>;
    var f:array<vec2<f32>,3>;
    var s:array<vec2<f32>,3>;
    var d:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        e[k]=shell_precise_dp_sum(t.b[k],-t.a[k]);
        f[k]=shell_precise_dp_sum(t.c[k],-t.a[k]);
        s[k]=shell_precise_dp_sub(vec2(o[k],low[k]),vec2(t.a[k],0.0));
        d[k]=vec2(direction[k],0.0);
    }
    let p=shell_precise_dp_cross(d,f);
    let q=shell_precise_dp_cross(s,e);
    let det=shell_precise_dp_dot(e,p);
    let u=shell_precise_dp_dot(s,p);
    let v=shell_precise_dp_dot(d,q);
    let w=shell_precise_dp_sub(det,shell_precise_dp_add(u,v));
    let sign=select(-1.0,1.0,det.x>0.0);
    if det.x==0.0 || !(min(sign*u.x,min(sign*v.x,sign*w.x))>0.0) {return bad;}
    let travel=transport_probe_quotient(shell_precise_dp_dot(f,q),det);
    if !(travel.x>0.0 && travel.x<end) {return bad;}
    var hi=vec3(0.0);
    var lo=vec3(0.0);
    for(var k=0u;k<3u;k++){
        // Keep the triangle-local starting point and the short sum separate.
        let local=shell_precise_dp_add(s[k],shell_precise_dp_mul(d[k],travel));
        let world=shell_precise_dp_add(vec2(t.a[k],0.0),local);
        hi[k]=world.x;
        lo[k]=world.y;
    }
    if !all(abs(hi)<=vec3(3.4028234e38)) || !all(abs(lo)<=vec3(3.4028234e38)) {return bad;}
    return TransportProbeAnchor(hi,lo,travel,true);
}
