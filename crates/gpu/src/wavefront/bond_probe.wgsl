// Diagnostic geometry dispatch; not enabled for image paths.
struct BondProbeRay { origin:vec4<f32>, direction:vec4<f32> };
struct BondProbeResult { point:vec4<f32>, tag:vec4<u32> };
// xy and zw contain the successive CCW corners of the F32 footprint.
struct BondProbeSupport { header:vec4<f32>, first:vec4<f32>, last:vec4<f32> };
@group(0) @binding(8) var<storage,read> bond_probe_rays:array<BondProbeRay>;
@group(0) @binding(9) var<storage,read_write> bond_probe_hits:array<BondProbeResult>;
@group(0) @binding(10) var<uniform> bond_probe_support:BondProbeSupport;

fn bond_strict_side(a:vec2<f32>,b:vec2<f32>,p:vec2<f32>)->bool {
    let v=b-a;
    let u=p-a;
    let pos=v.x*u.y;
    let neg=v.y*u.x;
    // Refuse the rounding envelope, including exact edges. Normal-range
    // Float32 inputs are bounded by the retained CPU geometry certificate.
    return pos-neg > max(1.0e-30,1.0e-6*(abs(pos)+abs(neg)));
}

fn bond_project(p:vec3<f32>,axis:u32)->vec2<f32> {
    return vec2(p[(axis+1u)%3u],p[(axis+2u)%3u]);
}

fn bond_on_plane(t:Triangle,axis:u32,plane:f32)->bool {
    return t.a[axis]==plane && t.b[axis]==plane && t.c[axis]==plane;
}

fn bond_event(q:BondProbeRay,h:Hit,p:vec3<f32>)->u32 {
    let axis=u32(bond_probe_support.header.x);
    let plane=bond_probe_support.header.y;
    let moving_out=bond_probe_support.header.z;
    // Only the retained normal-incidence lane. No projection of off-plane
    // points, fuzzy distances, UV interpolation, or presumed oblique support.
    if p[axis]!=plane || q.direction[axis]!=moving_out ||
        any(bond_project(q.direction.xyz,axis)!=vec2(0.0)) {return 0u;}
    let v=bond_project(p,axis);
    let f=bond_probe_support.first;
    let l=bond_probe_support.last;
    if !(bond_strict_side(f.xy,f.zw,v) && bond_strict_side(f.zw,l.xy,v) &&
         bond_strict_side(l.xy,l.zw,v) && bond_strict_side(l.zw,f.xy,v)) {return 0u;}

    // Independently obtain the nearest hit of each certified occurrence,
    // from the same packed scene. Both must coincide with the unrestricted
    // closest hit. Merely seeing a carrier or plane is never enough.
    let g=trace_filtered(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0),1.0);
    let c=trace_filtered(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0),2.0);
    if g.error!=0u || c.error!=0u ||
        g.index>=arrayLength(&triangles) || c.index>=arrayLength(&triangles) {return 0u;}
    let t=triangles[g.index];
    let k=triangles[c.index];
    // Eligibility is published only on the glass primitive from the exact
    // host certificate. The carrier hit must also be on its support face.
    // Normal incidence on the identical retained plane has one exact ray
    // parameter. Do not compare F32 distances calculated by the two different
    // intersection predicates; compare the underlying packed supports.
    if t.nb.x!=1.0 || !bond_on_plane(t,axis,plane) ||
        !bond_on_plane(k,axis,plane) || !bond_on_plane(triangles[h.index],axis,plane) {
        return 0u;
    }
    let a=bond_project(t.a.xyz,axis);
    let b=bond_project(t.b.xyz,axis);
    let d=bond_project(t.c.xyz,axis);
    let ccw=bond_strict_side(a,b,v) && bond_strict_side(b,d,v) && bond_strict_side(d,a,v);
    let cw=bond_strict_side(a,d,v) && bond_strict_side(d,b,v) && bond_strict_side(b,a,v);
    if !(ccw || cw) {return 0u;}
    return u32(t.na.x);
}

@compute @workgroup_size(64)
fn bond_probe(@builtin(global_invocation_id) id:vec3<u32>){
    let i=id.x;
    if i>=arrayLength(&bond_probe_rays){return;}
    let q=bond_probe_rays[i];
    let h=trace(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0));
    if h.index>=arrayLength(&triangles) {
        bond_probe_hits[i]=BondProbeResult(vec4(0.0),vec4(0u,0u,h.error|1u,0u));
        return;
    }
    let primitive=triangles[h.index];
    let p=q.origin.xyz+q.direction.xyz*h.distance;
    let event=bond_event(q,h,p);
    bond_probe_hits[i]=BondProbeResult(vec4(p,h.distance),
        vec4(u32(primitive.a.w),u32(primitive.na.x),h.error,event));
}
