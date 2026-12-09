// Zero-roughness interface between homogeneous, non-magnetic dielectrics.
// d is unit length and points at the interface; n faces the incident medium.
// IOR and per-mm linear absorption are validated before dispatch.
struct SmoothInterface {
    direction: vec3<f32>,
    weight: f32, // f*|cos(out)| / discrete branch probability
    reflectance: f32,
    transmitted: bool,
};
fn smooth_interface(d: vec3<f32>, n: vec3<f32>, ni: f32, nt: f32, u: f32) -> SmoothInterface {
    if ni == nt {
        return SmoothInterface(d, 1.0, 0.0, true);
    }
    let eta = ni / nt;
    let ci = clamp(-dot(d, n), 0.0, 1.0);
    let st2 = eta * eta * max(0.0, (1.0 - ci) * (1.0 + ci));
    if st2 >= 1.0 {
        return SmoothInterface(normalize(reflect(d, n)), 1.0, 1.0, false);
    }
    let ct = sqrt(1.0 - st2);
    let rs = (ni * ci - nt * ct) / (ni * ci + nt * ct);
    let rp = (nt * ci - ni * ct) / (nt * ci + ni * ct);
    let f = clamp(0.5 * (rs * rs + rp * rp), 0.0, 1.0);
    if u < f {
        return SmoothInterface(normalize(reflect(d, n)), 1.0, f, false);
    }
    let tangential = d + ci * n;
    return SmoothInterface(normalize(eta * tangential - ct * n), eta * eta, f, true);
}
fn homogeneous_attenuation(extinction_per_mm: vec3<f32>, distance_mm: f32) -> vec3<f32> {
    return exp(-extinction_per_mm * max(0.0, distance_mm));
}
