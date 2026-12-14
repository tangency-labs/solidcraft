struct HdrTexel {
    rgb: vec3<f32>, pdf: f32, threshold: f32, alternate: u32, pad: vec2<u32>,
};
struct HdrMap {
    header: vec4<u32>,
    transform: vec4<f32>, // cos(rotation), sin(rotation), intensity, reserved
    entries: array<HdrTexel>,
};
@group(0) @binding(HDR_BINDING) var<storage,read> hdr_map: HdrMap;

fn evaluate_hdr(direction:vec3<f32>)->vec3<f32> {
    let a=hdr_map.transform.x;
    let b=hdr_map.transform.y;
    let d=vec3<f32>(a*direction.x+b*direction.y,-b*direction.x+a*direction.y,direction.z);
    // atan2(0,0) is undefined at the poles. Use the seam longitude there.
    var phi=0.0;
    if d.x!=0.0 || d.y!=0.0 { phi=atan2(d.y,d.x); }
    if phi<0.0 {phi+=2.0*PI;}
    let dims=hdr_map.header.xy;
    let x=min(u32(phi*f32(dims.x)/(2.0*PI)),dims.x-1u);
    let y=min(u32(acos(clamp(d.z,-1.0,1.0))*f32(dims.y)/PI),dims.y-1u);
    return hdr_map.entries[y*dims.x+x].rgb*hdr_map.transform.z;
}

fn sample_hdr(rng:ptr<function,u32>)->HdrDraw {
    let dims=hdr_map.header.xy;
    let count=hdr_map.header.z;
    let first=min(u32(random(rng)*f32(count)),count-1u);
    let proposal=hdr_map.entries[first];
    let i=select(proposal.alternate,first,random(rng)<proposal.threshold);
    let texel=hdr_map.entries[i];
    let row=i/dims.x;
    let col=i%dims.x;
    let z=mix(cos(PI*f32(row)/f32(dims.y)),cos(PI*f32(row+1u)/f32(dims.y)),random(rng));
    let phi=2.0*PI*(f32(col)+random(rng))/f32(dims.x);
    let r=sqrt(max(0.0,1.0-z*z));
    let d=vec3<f32>(r*cos(phi),r*sin(phi),z);
    let a=hdr_map.transform.x;
    let b=hdr_map.transform.y;
    return HdrDraw(vec3<f32>(a*d.x-b*d.y,b*d.x+a*d.y,d.z),texel.rgb*hdr_map.transform.z,texel.pdf);
}
