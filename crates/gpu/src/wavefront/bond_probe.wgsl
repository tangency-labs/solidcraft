// Diagnostic geometry dispatch; not enabled for image paths.
struct BondProbeRay { origin:vec4<f32>, direction:vec4<f32> };
struct BondProbeResult { point:vec4<f32>, tag:vec4<u32>, reflected:vec4<f32>, rgb:vec4<f32>, reflected_origin:vec4<f32>, exit_tag:vec4<u32>, exit_direction:vec4<f32>, exit_weight:vec4<f32> };
// xy and zw contain the successive CCW corners of the F32 footprint.
struct BondProbeSupport { header:vec4<f32>, first:vec4<f32>, last:vec4<f32>, index_n:vec4<f32>, index_k:vec4<f32>, sigma:vec4<f32> };
@group(0) @binding(8) var<storage,read> bond_probe_rays:array<BondProbeRay>;
@group(0) @binding(9) var<storage,read_write> bond_probe_hits:array<BondProbeResult>;
@group(0) @binding(10) var<uniform> bond_probe_support:BondProbeSupport;

fn bond_project(p:vec3<f32>,axis:u32)->vec2<f32> {
    return vec2(p[(axis+1u)%3u],p[(axis+2u)%3u]);
}

// Sign of orient(a,b,c) at the analytic ray/plane crossing c, multiplied
// by the positive axial direction. No rounded hit-point projection or
// division participates in this decision.
fn bond_strict_side(a:vec2<f32>,b:vec2<f32>,o:vec2<f32>,d:vec2<f32>,
                    axial_origin:f32, plane:f32, speed:f32, outward:f32)->bool {
    let v=b-a;
    let u=o-a;
    let travel=(plane-axial_origin)*outward;
    let p0=v.x*u.y*speed;
    let p1=v.y*u.x*speed;
    let p2=v.x*d.y*travel;
    let p3=v.y*d.x*travel;
    // Above the roundoff envelope of axis subtraction, products and all
    // additions. The subnormal floor deliberately refuses tiny edges.
    // Difference error is relative to each exact subtraction of two
    // represented inputs; the summed magnitude accounts for cancellation.
    let magnitude=abs(p0)+abs(p1)+abs(p2)+abs(p3);
    return ((p0-p1)+(p2-p3))>max(1.0e-27,3.8e-6*magnitude);
}
fn bond_on_plane(t:Triangle,axis:u32,plane:f32)->bool {
    return t.a[axis]==plane && t.b[axis]==plane && t.c[axis]==plane;
}

fn bond_event(q:BondProbeRay,h:Hit)->u32 {
    let axis=u32(bond_probe_support.header.x);
    let plane=bond_probe_support.header.y;
    let outward=bond_probe_support.header.z;
    let start=q.origin[axis];
    let speed=q.direction[axis]*outward;
    // Admit the bounded strictly inside, outward ray lane. Rays with
    // grazing incidence, starting on/beyond the support or too far away
    // are not qualified by this diagnostic.
    let axial=(plane-start)*outward;
    if speed<0.125 || axial<=0.0 || axial>2.0 {return 0u;}
    let o=bond_project(q.origin.xyz,axis);
    let d=bond_project(q.direction.xyz,axis);
    let f=bond_probe_support.first;
    let l=bond_probe_support.last;
    if !(bond_strict_side(f.xy,f.zw,o,d,start,plane,speed,outward) &&
         bond_strict_side(f.zw,l.xy,o,d,start,plane,speed,outward) &&
         bond_strict_side(l.xy,l.zw,o,d,start,plane,speed,outward) &&
         bond_strict_side(l.zw,f.xy,o,d,start,plane,speed,outward)) {return 0u;}

    // Independently obtain the nearest hit of each certified occurrence,
    // from the same packed scene. Both must coincide with the unrestricted
    // closest hit. Merely seeing a carrier or plane is never enough.
    let g=trace_filtered(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0),1.0);
    let c=trace_filtered(q.origin.xyz,q.direction.xyz,FAR,false,1.0,MISS,vec3(0.0),2.0);
    if g.error!=0u || c.error!=0u ||
        g.index>=arrayLength(&triangles) || c.index>=arrayLength(&triangles) {return 0u;}
    let t=triangles[g.index];
    let k=triangles[c.index];
    let raw=triangles[h.index];
    if raw.a.w!=1.0 && raw.a.w!=2.0 {return 0u;}
    // Eligibility is published only on the glass primitive from the exact
    // host certificate. The carrier hit must also be on its support face.
    // A nonparallel ray to the identical retained plane has one exact ray
    // parameter. Do not compare F32 distances calculated by the two different
    // intersection predicates; compare the underlying packed supports.
    if t.nb.x!=1.0 || !bond_on_plane(t,axis,plane) ||
        !bond_on_plane(k,axis,plane) || !bond_on_plane(raw,axis,plane) {
        return 0u;
    }
    let a=bond_project(t.a.xyz,axis);
    let b=bond_project(t.b.xyz,axis);
    let c2=bond_project(t.c.xyz,axis);
    let ccw=bond_strict_side(a,b,o,d,start,plane,speed,outward) && bond_strict_side(b,c2,o,d,start,plane,speed,outward) && bond_strict_side(c2,a,o,d,start,plane,speed,outward);
    let cw=bond_strict_side(a,c2,o,d,start,plane,speed,outward) && bond_strict_side(c2,b,o,d,start,plane,speed,outward) && bond_strict_side(b,a,o,d,start,plane,speed,outward);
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
        bond_probe_hits[i]=BondProbeResult(vec4(0.0),vec4(0u,0u,h.error|1u,0u),vec4(0.0),vec4(0.0),vec4(0.0),vec4(0u),vec4(0.0),vec4(0.0));
        return;
    }
    let primitive=triangles[h.index];
    let p=q.origin.xyz+q.direction.xyz*h.distance;
    let event=bond_event(q,h);
    var reflected=vec4(0.0);
    var rgb=vec4(0.0);
    var reflected_origin=vec4(0.0);
    var exit_tag=vec4(0u);
    var exit_direction=vec4(0.0);
    var exit_weight=vec4(0.0);
    if event!=0u && bond_probe_support.header.w==1.0 {
        let axis=u32(bond_probe_support.header.x);
        let outward=bond_probe_support.header.z;
        var normal=vec3(0.0);
        normal[axis]=-outward;
        // Exact represented support plane, not the rounded intersection point.
        let segment=(bond_probe_support.header.y-q.origin[axis])/q.direction[axis];
        let index_n=bond_probe_support.index_n;
        let index_k=bond_probe_support.index_k;
        var seed=i+60361u;
        let uv=vec2(random(&seed),random(&seed));
        let draw=rough_conductor_draw(normal,-q.direction.xyz,index_k.w,index_n.w,index_n.xyz,index_k.xyz,uv);
        reflected=vec4(draw.direction,segment);
        rgb=vec4(draw.weight*homogeneous_attenuation(bond_probe_support.sigma.xyz,segment),0.0);
        if any(draw.weight>vec3(0.0)) {
            var start=q.origin.xyz+segment*q.direction.xyz;
            start[axis]=bond_probe_support.header.y;
            // Do not skip other bodies: a nearer opaque hit is an explicit
            // refusal here, not a glass exit. The carrier is outside the
            // support, and a point on the source plane is not a new bounce.
            let next=trace(start,draw.direction,FAR,false,1.0,MISS,vec3(0.0));
            reflected_origin=vec4(start,next.distance);
            exit_tag.z=next.error;
            if next.index<arrayLength(&triangles) {
                let t=triangles[next.index];
                exit_tag.x=u32(t.a.w);
                exit_tag.y=u32(t.na.x);
                if exit_tag.x==1u && next.error==0u {
                    let outward=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
                    if dot(outward,draw.direction)>0.0 {
                        // Deliberately include a zero draw to cover the
                        // below-critical Fresnel reflection branch. These
                        // are deterministic branch tests, not rate estimates.
                        let draw_u=select(random(&seed),0.0,i%5u==0u);
                        let boundary=smooth_interface(draw.direction,-outward,index_k.w,1.0,draw_u);
                        // Reflection stays in the glass. Transmission alone
                        // clears the medium, after absorption on the full leg.
                        exit_direction=vec4(boundary.direction,select(index_k.w,1.0,boundary.transmitted));
                        let incident=rgb.xyz*homogeneous_attenuation(bond_probe_support.sigma.xyz,next.distance);
                        exit_weight=vec4(incident*boundary.weight,draw_u);
                    }
                }
            }
        }
    }
    bond_probe_hits[i]=BondProbeResult(vec4(p,h.distance),
        vec4(u32(primitive.a.w),u32(primitive.na.x),h.error,event),reflected,rgb,reflected_origin,exit_tag,exit_direction,exit_weight);
}
