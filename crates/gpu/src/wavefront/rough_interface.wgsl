// Isotropic single-scatter GGX visible-normal glass. Positive alpha = roughness².
// Directions here point away from the boundary except incident d. n points to
// the incident medium. The radiance Jacobian is not the transmission PDF.
const GLASS_PI: f32 = 3.141592653589793;
struct RoughGlassSample {
    direction: vec3<f32>,
    weight: f32,
    pdf: f32,
    crosses: bool,
};
fn glass_vndf(v: vec3<f32>, n: vec3<f32>, a: f32, u: vec2<f32>) -> vec3<f32> {
    let tangent = normalize(cross(select(vec3(1.0,0.0,0.0), vec3(0.0,0.0,1.0), abs(n.z)<0.9), n));
    let bitangent = cross(n,tangent);
    let st = normalize(vec3(a*dot(v,tangent),a*dot(v,bitangent),dot(v,n)));
    var side = vec3(1.0,0.0,0.0);
    if dot(st.xy,st.xy)>0.0 {
        side = normalize(vec3(-st.y,st.x,0.0));
    }
    let vertical = cross(st,side);
    let r = sqrt(u.x);
    let t = 2.0*GLASS_PI*u.y;
    let x = r*cos(t);
    let y = mix(sqrt(max(0.0,1.0-x*x)), r*sin(t), 0.5*(1.0+st.z));
    let h = side*x+vertical*y+st*sqrt(max(0.0,1.0-x*x-y*y));
    let m = normalize(vec3(a*h.xy,max(0.0,h.z)));
    return normalize(tangent*m.x+bitangent*m.y+n*m.z);
}
fn glass_smith_root(c: f32, a: f32) -> f32 {
    return sqrt(c*c+a*a*max(0.0,(1.0-c)*(1.0+c)));
}
fn glass_smith_ratio(cv: f32, cl: f32, a: f32) -> f32 {
    let sv=glass_smith_root(cv,a);
    let sl=glass_smith_root(cl,a);
    return cl*(cv+sv)/(sv*cl+sl*cv);
}
fn glass_vndf_pdf(v: vec3<f32>, n: vec3<f32>, m: vec3<f32>, a: f32) -> f32 {
    let orth=cross(m,n);
    let q=a*dot(m,n);
    let inv=a/(dot(orth,orth)+q*q);
    return inv*inv*2.0*dot(v,m)/(GLASS_PI*(dot(v,n)+glass_smith_root(dot(v,n),a)));
}
fn glass_change_of_measure(v: vec3<f32>, l: vec3<f32>, m: vec3<f32>, ni: f32, nt: f32, eta_event: bool) -> f32 {
    let vm=dot(v,m);
    if !eta_event {return 1.0/(4.0*vm);}
    let lm=dot(l,m);
    let denom=ni*vm+nt*lm;
    if denom==0.0 {return 0.0;}
    return nt*nt*abs(lm)/(denom*denom);
}
fn rough_interface(d: vec3<f32>, n: vec3<f32>, ni: f32, nt: f32, a: f32, u: vec3<f32>) -> RoughGlassSample {
    let v=-d;
    let cv=dot(v,n);
    let zero=RoughGlassSample(vec3(0.0),0.0,0.0,false);
    if cv<=0.0 {return zero;}
    let m=glass_vndf(v,n,a,u.xy);
    if dot(v,m)<=0.0 {return zero;}
    let s=smooth_interface(d,m,ni,nt,u.z);
    let cl=dot(s.direction,n);
    if (s.transmitted && cl>=0.0) || (!s.transmitted && cl<=0.0) {return zero;}
    let p=select(s.reflectance,1.0-s.reflectance,s.transmitted);
    let pdf=p*glass_vndf_pdf(v,n,m,a)*glass_change_of_measure(v,s.direction,m,ni,nt,s.transmitted);
    return RoughGlassSample(s.direction,s.weight*glass_smith_ratio(cv,abs(cl),a),pdf,s.transmitted);
}
// Independent outgoing-direction evaluation of projected radiance and pdf.
// No solid-angle density for the matched-index or delta case.
fn rough_glass_eval(d: vec3<f32>, l: vec3<f32>, n: vec3<f32>, ni: f32, nt: f32, a: f32) -> vec2<f32> {
    let v=-d;
    let cv=dot(v,n);
    let cl=dot(l,n);
    if cv<=0.0 || cl==0.0 || ni==nt || a<=0.0 {return vec2(0.0);}
    let transmit=cl<0.0;
    let vector=select(v+l,ni*v+nt*l,transmit);
    if dot(vector,vector)<=1e-20 {return vec2(0.0);}
    let raw=normalize(vector);
    let m=select(raw,-raw,dot(raw,n)<0.0);
    let vm=dot(v,m);
    let lm=dot(l,m);
    if vm<=0.0 || (transmit && lm>=0.0) || (!transmit && lm<=0.0) {return vec2(0.0);}
    let f=smooth_interface(d,m,ni,nt,0.5).reflectance;
    let probability=select(f,1.0-f,transmit);
    let jac=glass_change_of_measure(v,l,m,ni,nt,transmit);
    let pdf=probability*glass_vndf_pdf(v,n,m,a)*jac;
    let eta=ni/nt;
    let radiance=select(1.0,eta*eta,transmit);
    return vec2(pdf*radiance*glass_smith_ratio(cv,abs(cl),a),pdf);
}
