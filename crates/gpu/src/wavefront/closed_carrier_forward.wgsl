fn certified_closed_carrier_front(a:vec3<f32>,b:vec3<f32>,c:vec3<f32>,d:vec3<f32>)->bool {
    let v=b-a;
    let u=c-a;
    let v0=abs(v);let u0=abs(u);
    let products=v0.yzx*u0.zxy+v0.zxy*u0.yzx;
    let scale=dot(products,abs(d));
    // Bound subtraction, cross and dot roundoff without normalizing the
    // normal or widening a geometric contact tolerance. Inputs outside
    // the tested normal-number domain cannot authorize a front.
    if !(scale>=1e-20 && scale<=1e18) || any(abs(d)>vec3(2.0)) {return false;}
    let det=dot(cross(v,u),d);
    return det<-(64.0*1.1920929e-7*scale);
}
