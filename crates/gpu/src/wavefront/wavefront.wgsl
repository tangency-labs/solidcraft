// Experimental bounded wavefront renderer: linear emissive, matte and RGB GGX conductor surfaces.
struct OpticalVolume {
    optics: vec4<f32>, // band IORs at C, d, F and GGX roughness squared
    lo: vec4<f32>, // aligned minimum and capture-local occurrence
    hi: vec4<f32>, // w selects certified prism
    attenuation_ior: vec4<f32>, // per-mm RGB extinction and scalar IOR
    planes: array<vec4<f32>, 5>, // outward unit normal and local plane offset
};
struct Camera {
    eye: vec4<f32>, right: vec4<f32>, up: vec4<f32>, back: vec4<f32>,
    sun: vec4<f32>, sun_rgb: vec4<f32>, environment: vec4<f32>,
    dims: vec4<u32>, // width, height, seed, ordinal
    optical_meta: vec4<u32>, // count, dispersion, number of mesh shells, low straight-shadow slot mask
    optical: array<OpticalVolume, 50>,
    film_window: vec4<u32>, // full sampled width/height, tile x/y
    aging: array<vec4<f32>,40>,
    optical_upper: vec4<u32>, // high shadow slots, tiled-mesh tag, curved slot, delta shell mask

};
const HDR_ENABLED: bool = false;
const AGING_ENABLED: bool = false;
const RESILIENT_OPTICS: bool = false;
struct Triangle {
    a: vec4<f32>, b: vec4<f32>, c: vec4<f32>,
    color: vec4<f32>, // w is emitted radiance multiplier
    brush: vec4<f32>, // positive w: direction, negative w: turned center; abs(w) is cross roughness squared
    na: vec4<f32>, nb: vec4<f32>, nc: vec4<f32>, // authored opaque corners; na.w holds dielectric F0
    glass: vec4<f32>, // if w>0: RGB extinction and IOR. Else xyz stores an opaque coat
};
struct Node { lo: vec3<f32>, start: u32, hi: vec3<f32>, count: u32 };
struct HdrDraw { direction: vec3<f32>, radiance: vec3<f32>, pdf: f32 };
struct Ray {
    o: vec4<f32>, d: vec4<f32>, weight: vec4<f32>, value: vec4<f32>,
    hit: vec4<f32>, shadow: vec4<f32>,
    shadow_segment: vec4<f32>, // shadow direction and limit only
    shadow_origin: vec4<f32>, // offset used only by the optional NEE ray
    transport_low: vec4<f32>, // low components for continued geometry traversal
    state: vec4<u32>, // RNG, intersected triangle, pending shadow, diagnostic
    medium: vec4<f32>, // RGB extinction per mm and occupied occurrence
};
struct Light {
    position: vec4<f32>, // w is zero for points, positive area for rectangles
    rgb: vec4<f32>,
    u: vec4<f32>,
    v: vec4<f32>,
};
struct Studio { lights: array<Light,16>, energy: array<vec4<f32>,545> };
struct Queue { size: atomic<u32>, ids: array<u32> };
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(2) var<storage, read> nodes: array<Node>;
@group(0) @binding(3) var<storage, read_write> rays: array<Ray>;
@group(0) @binding(4) var<storage, read_write> incoming: Queue;
@group(0) @binding(5) var<storage, read_write> outgoing: Queue;
@group(0) @binding(6) var<storage, read_write> film: array<vec4<f32>>;
@group(0) @binding(7) var<uniform> studio: Studio;
// PENUMBRA_FIXTURE_BINDING
// PENUMBRA_TEXTURE_BINDING
const MISS: u32 = 0xffffffffu;
const EMITTER: u32 = 0xfffffffeu;
const GLASS_SIDE_BASE: u32 = 0xfffffe00u;
const EPS: f32 = 1e-5;
const PI: f32 = 3.141592653589793;
const FAR: f32 = 1e30;
const IMPORTANCE_LIGHTS: bool = false;
const OCCLUSION_LIGHTS: bool = false;
struct LightChoice { index:u32, inverse_pmf:f32 }
fn choose_studio_light(hit:vec3<f32>,shadow_origin:vec3<f32>,primitive:u32,n:u32,draw:f32)->LightChoice {
    let uniform=LightChoice(min(u32(draw*f32(n)),n-1u),f32(n));
    if !IMPORTANCE_LIGHTS || n<=1u {return uniform;}
    var proxy:array<f32,16>;
    var total=0.0;
    var dominant=0u;
    var dominant_weight=0.0;
    for(var i=0u;i<n;i++){
        let e=studio.lights[i];
        let displacement=e.position.xyz-hit;
        let area=max(0.0,e.position.w);
        let peak=max(e.rgb.x,max(e.rgb.y,e.rgb.z));
        let geometry=max(1e-12,dot(displacement,displacement)+0.25*area);
        // A point has radiant intensity rather than emitting area.
        let w=select(peak*e.v.x/max(e.u.w,geometry),peak*area/geometry,area>0.0);
        proxy[i]=w;
        total+=w;
        if w>dominant_weight {dominant=i;dominant_weight=w;}
    }
    if !(total>0.0) {return uniform;}
    if OCCLUSION_LIGHTS && dominant_weight>0.60*total && camera.optical_meta.x==0u {
        // One deterministic hint before drawing the light. It changes only
        // proposal weights: the real sampled position still gets an exact
        // visibility ray and the full inverse PMF, retaining uniform support.
        let p=studio.lights[dominant];
        var likely_covered=true;
        // Test the center first; if that is occluded, require all four
        // inset corners. A penumbra must not be mistaken for a closed box.
        // Can still miss narrow apertures; never zero the original support.
        for (var k=0u;k<5u;k++){
            var target_pos=p.position.xyz;
            if k>0u && p.position.w>0.0 {
                let corner=k-1u;
                let u=select(-0.88,0.88,(corner&1u)!=0u);
                let v=select(-0.88,0.88,(corner&2u)!=0u);
                target_pos+=p.u.xyz*u+p.v.xyz*v;
            }
            let segment=target_pos-shadow_origin;
            let dist=length(segment);
            if dist<=2.0*EPS {likely_covered=false;break;}
            let probe=trace(shadow_origin,segment/dist,dist-EPS,true,0.0,primitive,vec3(0.0));
            if probe.error!=0u || probe.index==MISS {likely_covered=false;break;}
        }
        if likely_covered {
            let new_weight=dominant_weight*0.0625;
            proxy[dominant]=new_weight;
            total=(total-dominant_weight)+new_weight;
        }
    }
    // Mixed uniform support keeps dim, occluded or very distant lights
    // sampled, while still concentrating most samples on strong panels.
    let floor=0.125/f32(n);
    let scale=0.875/total;
    var cdf=0.0;
    var index=0u;
    var pmf=0.0;
    for(var i=0u;i<n;i++){
        index=i;
        pmf=floor+scale*proxy[i];
        cdf+=pmf;
        if draw<cdf {break;}
    }
    return LightChoice(index,1.0/pmf);
}


fn random(state: ptr<function,u32>) -> f32 {
    *state = (*state)*747796405u+2891336453u;
    let word=((*state >> ((*state>>28u)+4u)) ^ *state)*277803737u;
    return f32(((word>>22u)^word)>>8u)/16777216.0;
}
// Owen-scrambled 2D Sobol camera coordinates. Transport retains its own PCG
// stream and always consumes the legacy camera draws before branching.
fn hash32(input: u32) -> u32 {
    let a=(input^(input>>16u))*0x7feb352du;
    let b=(a^(a>>15u))*0x846ca68bu;
    return b^(b>>16u);
}
fn hash_pair(input: vec2<u32>) -> vec2<u32> {
    let a=(input^(input>>vec2<u32>(16u)))*0x7feb352du;
    let b=(a^(a>>vec2<u32>(15u)))*0x846ca68bu;
    return b^(b>>vec2<u32>(16u));
}
fn camera_sobol(seed:u32,pixel:u32,ordinal:u32)->vec2<f32> {
    var gray=ordinal^(ordinal>>1u);
    var direction=vec2<u32>(0x80000000u);
    var bits=vec2<u32>(0u);
    while gray>0u {
        if (gray&1u)!=0u {bits^=direction;}
        gray>>=1u;
        direction=vec2(direction.x>>1u,direction.y^(direction.y>>1u));
    }
    let key=hash32(hash32(hash32(hash32(hash32(seed^0x534f424fu)^pixel))));
    let axes=hash_pair(vec2<u32>(key)^vec2<u32>(0x585f4158u,0x595f4158u));
    var prefix=vec2<u32>(0);var digits=vec2<u32>(0);
    for(var step=0u;step<23u;step++) {
        let bit=(bits>>vec2<u32>(31u-step))&vec2<u32>(1u);
        let flip=hash_pair(axes^hash_pair(prefix^vec2<u32>((step+1u)*0x9e3779b9u)))&vec2<u32>(1u);
        digits=(digits<<vec2<u32>(1u))|(bit^flip);
        prefix=(prefix<<vec2<u32>(1u))|bit;
    }
    return vec2<f32>(2u*digits+vec2<u32>(1u))/16777216.0;
}
// Shirley–Chiu concentric square-to-disk map, preserving uniform pupil area.
fn pupil_disk(uv:vec2<f32>) -> vec2<f32> {
    let a=2.0*uv-vec2<f32>(1.0);
    if all(a==vec2<f32>(0.0)) {return vec2<f32>(0.0);}
    var r=a.y;
    var angle=0.0;
    if abs(a.x)>abs(a.y) {
        r=a.x;
        angle=(PI*0.25)*(a.y/a.x);
    } else {
        angle=PI*0.5-(PI*0.25)*(a.x/a.y);
    }
    return r*vec2(cos(angle),sin(angle));
}
fn box_hit(node: Node, o: vec3<f32>, d: vec3<f32>, end: f32, near_shell:bool, has_shell:bool) -> bool {
    var near=select(EPS,0.0,near_shell); var far=end;
    // The projected shell predicate and the BVH slab test round
    // differently at grazing edges. Keep the candidate box conservative,
    // including the primary ray, without moving any triangle or hit point.
    let a=max(max(abs(node.lo),abs(node.hi)),abs(o));
    let pad=select(0.0,8e-7*max(1.0,max(a.x,max(a.y,a.z))),has_shell);
    for (var k=0u;k<3u;k++) {
        if d[k] == 0.0 {
            if o[k]<node.lo[k]-pad || o[k]>node.hi[k]+pad { return false; }
        } else {
            let a=(node.lo[k]-pad-o[k])/d[k]; let b=(node.hi[k]+pad-o[k])/d[k];
            near=max(near,min(a,b));far=min(far,max(a,b));
            if far<near { return false; }
        }
    }
    return true;
}
fn triangle_hit(t: Triangle,o: vec3<f32>,d: vec3<f32>,end: f32) -> f32 {
    let a=t.b.xyz-t.a.xyz;let b=t.c.xyz-t.a.xyz;
    let p=cross(d,b); let det=dot(a,p);
    if abs(det)<1e-12 {return end;}
    let v=o-t.a.xyz;let u=dot(v,p)/det;
    if u<0.0 || u>1.0 {return end;}
    let q=cross(v,a);let w=dot(d,q)/det;
    if w<0.0 || u+w>1.0 {return end;}
    let dist=dot(b,q)/det;
    return select(end,dist,dist>EPS && dist<end);
}
struct Hit { distance: f32, index:u32, error:u32 };
const IDEAL_ABSORBER: u32 = 0xfffffffdu;
const IDEAL_REFLECTOR_BASE: u32 = 0xfffffff0u;
fn inside_ideal_contact_entry(slot:u32,o:vec3<f32>,d:vec3<f32>,stop:Hit)->Hit {
    let exit=stop.distance;
    let lo=camera.optical[slot].planes[0];
    let hi=camera.optical[slot].planes[1].xyz;
    let miss=Hit(exit,MISS,0u);
    if camera.optical[slot].hi.w!=0.0 || lo.w<1.0 {return miss;}
    var near=-FAR;
    var far=FAR;
    var entry_face=0u;
    for (var k=0u;k<3u;k++) {
        if abs(d[k])<1.0e-12 {
            if o[k]<=lo[k] || o[k]>=hi[k] {return miss;}
        } else {
            let a=(lo[k]-o[k])/d[k];
            let b=(hi[k]-o[k])/d[k];
            let entry=min(a,b);
            if entry>near {
                near=entry;
                entry_face=2u*k+u32(d[k]<0.0);
            }
            far=min(far,max(a,b));
        }
    }
    // A certified bonded backing shares identical packed plane coordinates,
    // so the repeated slab arithmetic gives the same distance at the tie.
    let crossing=camera.optical[slot].planes[4].w>0.0;
    if crossing && near>=0.0 && near<far && exit<FAR {
        // Different surfaces have no certified coincident-face priority.
        // Do not guess the ordering when their hit distances are unresolved.
        let margin=32.0*1.1920929e-7*max(1.0,max(abs(near),abs(exit)));
        if abs(near-exit)<=margin {
            // Compare packed rational face parameters before we assign the
            // material entry. Compare exact integer cross-products on the
            // packed inputs, without an epsilon or division at the seam.
            if stop.index<GLASS_SIDE_BASE || stop.index>=IDEAL_REFLECTOR_BASE {
                return Hit(exit,MISS,16u);
            }
            let af=entry_face;
            let gf=(stop.index-GLASS_SIDE_BASE)%6u;
            let ax=af/2u;
            let gx=gf/2u;
            let ap=select(lo[ax],hi[ax],(af&1u)!=0u);
            let gp=select(camera.optical[slot].lo[gx],camera.optical[slot].hi[gx],(gf&1u)!=0u);
            let ordering=packed_plane_order(ap,o[ax],d[ax],gp,o[gx],d[gx]);
            if ordering==0 || ordering==PLANE_ORDER_UNRESOLVED {return Hit(exit,MISS,16u);}
            if ordering<0 {return Hit(near,select(IDEAL_ABSORBER,IDEAL_REFLECTOR_BASE+entry_face,lo.w>=2.0),0u);}
            return miss;
        }
    }
    if near>=0.0 && near<far && near<=exit {
        return Hit(near,select(IDEAL_ABSORBER,IDEAL_REFLECTOR_BASE+entry_face,lo.w>=2.0),0u);
    }
    return miss;
}
// Unpolarized conductor power reflectance using the relative complex
// index. Use the normal component sqrt(m*m - sin_i^2), algebraically
// equivalent to complex Snell + the two Fresnel amplitude equations.
fn contact_fresnel(cos_i:f32,eta:f32,k:f32)->f32 {
    let c=clamp(cos_i,0.0,1.0);
    let z=vec2(eta*eta-k*k,2.0*eta*k);
    let x=z.x-(1.0-c*c);
    let r=length(vec2(x,z.y));
    let large=sqrt(0.5*(r+abs(x)));
    let small=0.5*z.y/large;
    let gamma=select(vec2(small,large),vec2(large,small),x>=0.0);
    let v=vec2(c,0.0)-gamma;
    let w=vec2(c,0.0)+gamma;
    let u=z*c-gamma;
    let t=z*c+gamma;
    return clamp(0.5*(dot(v,v)/dot(w,w)+dot(u,u)/dot(t,t)),0.0,1.0);
}
fn conductor_reflectance(cos_i:f32,incident_ior:f32,absolute_n:vec3<f32>,absolute_k:vec3<f32>)->vec3<f32> {
    let n=absolute_n/incident_ior;
    let k=absolute_k/incident_ior;
    return vec3(contact_fresnel(cos_i,n.x,k.x),contact_fresnel(cos_i,n.y,k.y),contact_fresnel(cos_i,n.z,k.z));
}
fn contact_reflectance(cos_i:f32,incident_ior:f32)->vec3<f32> {
    let a=camera.optical[0].planes[2].xyz;
    if camera.optical[0].planes[0].w==2.0 {return a;}
    return conductor_reflectance(cos_i,incident_ior,a,camera.optical[0].planes[3].xyz);
}
// Convex slab clipping for an explicit, certified five-plane prism.
fn prism_boundary(o:vec3<f32>,d:vec3<f32>,end:f32,inside:bool,slot:u32)->Hit {
    let miss=Hit(end,MISS,0u);
    var near=-FAR;
    var far=FAR;
    var near_side=0u;
    var far_side=0u;
    for (var k=0u;k<5u;k++) {
        let p=camera.optical[slot].planes[k];
        let separation=p.w-dot(o,p.xyz);
        let incidence=dot(d,p.xyz);
        if abs(incidence)<1.0e-12 {
            if separation < 0.0 && !inside {return miss;}
            continue;
        }
        let t=separation/incidence;
        if incidence<0.0 && t>near {near=t;near_side=k;}
        if incidence>0.0 && t<far {far=t;far_side=k;}
    }
    if inside {
        // F32 rounding at a neighbouring plane may give a tiny negative
        // distance. Only allow the geometric residual, not a lost medium.
        let p=camera.optical[slot].planes[far_side];
        let tolerance=8.0e-7*max(1.0,abs(p.w)+dot(abs(o),abs(p.xyz)));
        if far<end && dot(p.xyz,d)>0.0 && far*dot(p.xyz,d)>=-tolerance {
            return Hit(max(0.0,far),GLASS_SIDE_BASE+6u*slot+far_side,0u);
        }
    } else if near>EPS && near<far && near<end {
        return Hit(near,GLASS_SIDE_BASE+6u*slot+near_side,0u);
    }
    return miss;
}
// A certified aligned box is an analytic boundary. Triangle seams can let one
// rare path escape from the occupied volume or hit a neighbouring face first.
fn glass_boundary(o:vec3<f32>,d:vec3<f32>,end:f32,inside:bool,slot:u32)->Hit {
    var result=Hit(end,MISS,0u);
    if camera.optical[slot].hi.w>0.0 {return prism_boundary(o,d,end,inside,slot);}
    var near=-FAR;
    var far=FAR;
    var near_side=0u;
    var far_side=0u;
    for (var k=0u;k<3u;k++) {
        let lo=camera.optical[slot].lo[k];
        let hi=camera.optical[slot].hi[k];
        if abs(d[k])<1.0e-12 {
            if o[k]<lo || o[k]>hi {return result;}
        } else {
            let a=(lo-o[k])/d[k];
            let b=(hi-o[k])/d[k];
            let n=min(a,b);let f=max(a,b);
            let dir=u32(d[k]<0.0);
            if n>near {near=n;near_side=2u*k+dir;}
            if f<far {far=f;far_side=2u*k+1u-dir;}
        }
    }
    if inside {
        if far>=0.0 && far<end {result=Hit(far,GLASS_SIDE_BASE+6u*slot+far_side,0u);}
    } else if near>EPS && near<far && near<end {
        result=Hit(near,GLASS_SIDE_BASE+6u*slot+near_side,0u);
    }
    return result;
}
// Shared-edge projected intersection for the exact F32 uploaded shell.
fn shell_triangle_hit(t:Triangle,o:vec3<f32>,d:vec3<f32>,end:f32,near_shell:bool,inside:bool,origin_low:vec3<f32>)->f32 {
    let xy=select(0u,1u,abs(d.y)>abs(d.x));
    let kz=select(xy,2u,abs(d.z)>abs(d[xy]));
    let kx=(kz+1u)%3u;
    let ky=(kx+1u)%3u;
    let sx=d[kx]/d[kz]; let sy=d[ky]/d[kz];
    let a=t.a.xyz-o; let b=t.b.xyz-o; let c=t.c.xyz-o;
    let ax=a[kx]-sx*a[kz]; let ay=a[ky]-sy*a[kz];
    let bx=b[kx]-sx*b[kz]; let by=b[ky]-sy*b[kz];
    let cx=c[kx]-sx*c[kz]; let cy=c[ky]-sy*c[kz];
    let u=bx*cy-by*cx; let v=cx*ay-cy*ax; let w=ax*by-ay*bx;
    let det=u+v+w;
    let edge_scale=max(abs(u),max(abs(v),abs(w)));
    let edge_margin=min(abs(u),min(abs(v),abs(w)));
    let carried=any(origin_low!=vec3(0.0));
    var dist=end;
    if camera.optical_upper.y!=0u {
        // The projected terms subtract two distant O(scene) terms. The edge
        // uncertainty is absolute in the centered coordinates, not only a
        // relative fraction of the small projected cross products.
        let world=max(max(abs(t.a.xyz),max(abs(t.b.xyz),abs(t.c.xyz))),abs(o));
        let magnitude=max(1.0,max(world.x,max(world.y,world.z)));
        let projection_error=9.6e-7*magnitude;
        let projected=max(max(abs(ax),abs(ay)),max(max(abs(bx),abs(by)),max(abs(cx),abs(cy))));
        let edge_error=4.0*projection_error*(projected+projection_error)+8.0e-6*edge_scale;
        let use_compensated=carried || det==0.0 || edge_margin<=edge_error;
        dist=end;
        if use_compensated {
            dist=shell_precise_triangle_distance(t,o,d,origin_low,end);
        } else {
            if min(u,min(v,w))<0.0 && max(u,max(v,w))>0.0 {return end;}
            dist=(u*a[kz]+v*b[kz]+w*c[kz])/(det*d[kz]);
        }
    } else {
        if det==0.0 && !carried {return end;}
        if !carried {
            if edge_margin<=8.0e-6*edge_scale {
                if shell_precise_triangle_distance(t,o,d,vec3(0.0),end)>=end {return end;}
            } else if min(u,min(v,w))<0.0 && max(u,max(v,w))>0.0 {return end;}
        }
        if carried {dist=shell_precise_triangle_distance(t,o,d,origin_low,end);}
        else {dist=(u*a[kz]+v*b[kz]+w*c[kz])/(det*d[kz]);}
    }
    if dist>EPS && dist<end {return dist;}
    if near_shell && dist>=0.0 && dist<end {
        let orientation=dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),d);
        if select((orientation < 0.0),(orientation > 0.0),inside) {return dist;}
    }
    return end;
}
// Only the registered, host-certified curved pair may enable this lane.
fn curved_contact_slot() -> u32 {
    let encoded = camera.optical_upper.z;
    if encoded == 0u || encoded > 50u || encoded > camera.optical_meta.x {return 50u;}
    let slot = encoded - 1u;
    if camera.optical[slot].hi.w < 0.0 && camera.optical[slot].planes[4].w == 2.0 {
        return slot;
    }
    return 50u;
}

fn trace(o:vec3<f32>, d:vec3<f32>, end:f32, any:bool, medium:f32, excluded:u32, origin_low:vec3<f32>) -> Hit {
    return trace_filtered(o,d,end,any,medium,excluded,origin_low,0.0);
}
fn trace_filtered(o:vec3<f32>, d:vec3<f32>, end:f32, any:bool, medium:f32, excluded:u32, origin_low:vec3<f32>, only:f32) -> Hit {
    var result=Hit(end,MISS,0u);
    for (var slot=0u; slot<camera.optical_meta.x; slot++) {
        if camera.optical[slot].hi.w<0.0 || (only!=0.0 && camera.optical[slot].lo.w!=only) {continue;}
        // With disjoint supports, an interior ray must first exit its own volume.
        if medium>0.0 && camera.optical[slot].lo.w!=medium {continue;}
        let hit=glass_boundary(o,d,result.distance,medium>0.0,slot);
        if hit.index!=MISS {result=hit;}
        if (medium>0.0 && hit.index!=MISS) || (camera.optical[slot].planes[4].w>0.0 && camera.optical[slot].hi.w==0.0) {
            let contact=inside_ideal_contact_entry(slot,o,d,result);
            if contact.error!=0u {return Hit(result.distance,result.index,contact.error);}
            if contact.index!=MISS {result=contact;}
        }
        if any && result.index!=MISS {return result;}
    }
    let mesh_scene=camera.optical_meta.z>0u;
    let curved_slot=curved_contact_slot();
    var curved_glass=0.0;
    var curved_support=0.0;
    if curved_slot<50u && only==0.0 {
        curved_glass=camera.optical[curved_slot].lo.w;
        curved_support=camera.optical[curved_slot].planes[4].x;
    }

    var previous_plane=0.0;
    var previous_shell=0.0;
    if mesh_scene && excluded<arrayLength(&triangles) {
        let prev=triangles[excluded];
        if prev.glass.w>0.0 && prev.brush.x>0.0 {
            previous_plane=prev.brush.x;
            previous_shell=prev.a.w;
        }
    }
    let from_curved_support=curved_support>0.0 && excluded<arrayLength(&triangles) &&
        triangles[excluded].a.w==curved_support;
    let near_shell=previous_shell>0.0 || from_curved_support;
    var best_shell=0.0;
    var best_orientation=false;
    var stack: array<u32,32>; var count=1u;stack[0]=0u;
    while count>0u {
        count--; let node=nodes[stack[count]];
        let contact_pad=select(0.0,3.8e-6*max(1.0,result.distance),curved_support>0.0 && result.index<arrayLength(&triangles));
        let pad=max(contact_pad,select(0.0,4.8e-7*max(1.0,result.distance),best_shell>0.0));
        if !box_hit(node,o,d,min(end,result.distance+pad),near_shell,mesh_scene) {continue;}
        if node.count>0u {
            for(var i=0u;i<node.count;i++) {
                let index=node.start+i;
                let t=triangles[index];
                if only!=0.0 && t.a.w!=only {continue;}
                let sheet=t.glass.w>=1.0 && t.brush.x<0.0;
                let shell=camera.optical_meta.x>0u && t.glass.w>0.0 && !sheet;
                var dist=result.distance;
                var take=false;
                var orientation=false;
                var compares_contact=false;
                if curved_support>0.0 && result.index<arrayLength(&triangles) {
                    let best_occurrence=triangles[result.index].a.w;
                    compares_contact=(best_occurrence==curved_glass && t.a.w==curved_support)
                        || (best_occurrence==curved_support && t.a.w==curved_glass);
                }
                let contact_bound=min(end,result.distance+select(0.0,contact_pad,compares_contact));
                if shell {
                    if t.brush.x<=0.0 || index==excluded || (medium>0.0 && medium!=t.a.w) {continue;}
                    // Plane IDs are local to a shell. At an exit in air the
                    // next hit can have the same plane number on another body.
                    let same_previous=t.a.w==previous_shell;
                    if same_previous && t.brush.x==previous_plane {continue;}
                    let same_best=t.a.w==best_shell;
                    // True grazing chords can be shorter than one F32 travel
                    // distance ULP. Compare both contenders before trusting
                    // BVH visitation order. This never repairs a lone wrong
                    // crossing or overrides an opaque hit.
                    let tie=4.8e-7*max(1.0,result.distance);
                    let limit=max(contact_bound,min(end,result.distance+select(0.0,tie,same_best)));
                    let side=dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),d);
                    orientation=select((side<0.0),(side>0.0),medium>0.0);
                    if t.a.w==curved_glass {
                        dist=shell_precise_triangle_distance(t,o,d,origin_low,limit);
                        if dist<=EPS && !((same_previous || from_curved_support) && orientation && dist>0.0) {continue;}
                    } else {
                        dist=shell_triangle_hit(t,o,d,limit,same_previous,medium>0.0,origin_low);
                    }
                    if dist>=limit {continue;}
                    let ambiguous=same_best && abs(dist-result.distance)<=tie && orientation!=best_orientation;
                    take=select(dist<result.distance,orientation,ambiguous);
                } else {
                    // A ray leaving a planar primitive cannot visit that
                    // same triangle again without an intervening bounce.
                    // Reconstructing the hit from a distant F32 camera
                    // can put its origin behind the source despite EPS.
                    // Exclude only the previous triangle, never its body
                    // or adjacent surfaces; primary visibility passes MISS.
                    if index==excluded || (t.color.w<0.0 && (medium>0.0 || camera.optical[0].planes[4].w>0.0)) {continue;}
                    if curved_support>0.0 && t.a.w==curved_support {
                        if medium>0.0 && medium!=curved_glass {continue;}
                        let orientation=dot(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz),d);
                        if orientation>=0.0 {continue;}
                        dist=shell_precise_triangle_distance(t,o,d,origin_low,contact_bound);
                        if dist>=contact_bound || dist<=0.0 {continue;}
                    } else {
                        dist=triangle_hit(t,o,d,result.distance);
                    }
                    take=dist<result.distance;
                }
                if compares_contact && dist<contact_bound && abs(dist-result.distance)<=contact_pad {
                    let first=precise_curved_parameter(t,o,d,origin_low);
                    let best=precise_curved_parameter(triangles[result.index],o,d,origin_low);
                    let diff=shell_precise_dp_sub(first,best);
                    let separation=diff.x+diff.y;
                    let residual=1e-10*max(1.0,max(abs(first.x),abs(best.x)));
                    if !(first.x>0.0 && best.x>0.0 && abs(separation)>residual) {
                        return Hit(result.distance,MISS,16u);
                    }
                    take=separation<0.0;
                }
                if take {
                    result=Hit(dist,index,0u);
                    if any {return result;}
                    best_shell=select(0.0,t.a.w,shell);
                    best_orientation=orientation;
                }
            }
        } else {
            if count+2u>32u {return Hit(FAR,MISS,1u);}
            stack[count]=node.start;stack[count+1u]=node.start+1u;count+=2u;
        }
    }
    return result;
}
fn cosine_direction(n:vec3<f32>,rng:ptr<function,u32>) -> vec3<f32> {
    let r=sqrt(random(rng));let a=2.0*PI*random(rng);
    let tangent=normalize(cross(select(vec3<f32>(0,1,0),vec3<f32>(0,0,1),abs(n.z)<0.8),n));
    return normalize(tangent*(r*cos(a))+cross(n,tangent)*(r*sin(a))+n*sqrt(1.0-r*r));
}

// GGX conductor: RGB normal-incidence reflectance, Schlick Fresnel, independent Smith masking.
// Spherical-cap VNDF sampling: Dupuy and Benyoub (2023), doi:10.1111/cgf.14867.
fn schlick(f0:vec3<f32>,vh:f32)->vec3<f32> {
    let a=1.0-clamp(vh,0.0,1.0);
    let b=a*a;
    return f0+(vec3<f32>(1.0)-f0)*b*b*a;
}
fn smith_root(c:f32,a:f32)->f32 {
    return sqrt(c*c+(1.0-c*c)*a*a);
}
fn ggx_direct(n:vec3<f32>,v:vec3<f32>,l:vec3<f32>,f0:vec3<f32>,a:f32)->vec3<f32> {
    let nv=clamp(dot(n,v),0.0,1.0);
    let nl=clamp(dot(n,l),0.0,1.0);
    let h_sum=v+l;
    if nv<=0.0 || nl<=0.0 || dot(h_sum,h_sum)<1e-12 {return vec3<f32>(0.0);}
    let h=normalize(h_sum);
    let nh=clamp(dot(n,h),0.0,1.0);
    let orth=cross(n,h);
    let denom=dot(orth,orth)+(a*nh)*(a*nh);
    let distr=(a/denom)*(a/denom)/PI;
    // f_r times cos(theta_l). Using G1(v)/nv directly avoids a division by nv.
    return schlick(f0,dot(v,h))*distr*(nl/((nv+smith_root(nv,a))*(nl+smith_root(nl,a))));
}
struct SurfaceFrame {
    n: vec3<f32>, t: vec3<f32>, b: vec3<f32>, a: vec2<f32>,
}
fn make_ggx_frame(n:vec3<f32>,a:f32,brush:vec4<f32>,hit:vec3<f32>)->SurfaceFrame {
    let candidate = brush.xyz-n*dot(n,brush.xyz);
    var tangent=normalize(cross(select(vec3<f32>(0,1,0),vec3<f32>(0,0,1),abs(n.z)<0.8),n));
    var ay=a;
    // When the brush axis is normal to the surface, there is no defined grain.
    if brush.w>0.0 && dot(candidate,candidate)>1e-8 {
        tangent=normalize(candidate);
        ay=brush.w;
    } else if brush.w<0.0 {
        // Camera-relative coordinates in millimetres. Fade anisotropy at
        // the rotation axis, where no unique concentric direction exists.
        let radial=hit-brush.xyz;
        let edge=cross(n,radial);
        let radius=length(edge);
        if radius>0.00001 {
            tangent=edge/radius;
            ay=mix(a,-brush.w,smoothstep(0.05,0.25,radius));
        }
    }
    return SurfaceFrame(n,tangent,cross(n,tangent),vec2(a,ay));
}
fn in_frame(f:SurfaceFrame,x:vec3<f32>)->vec3<f32> {
    return vec3(dot(f.t,x),dot(f.b,x),dot(f.n,x));
}
fn anisotropic_smith_root(f:SurfaceFrame,w:vec3<f32>)->f32 {
    if f.a.x==f.a.y {return smith_root(clamp(dot(f.n,w),0.0,1.0),f.a.x);}
    let u=in_frame(f,w);
    return length(vec3(u.xy*f.a,u.z));
}
fn eval_conductor(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,f0:vec3<f32>)->vec3<f32> {
    if f.a.x==f.a.y {return ggx_direct(f.n,v,l,f0,f.a.x);}
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let nl=clamp(dot(f.n,l),0.0,1.0);
    let h_sum=v+l;
    if nv<=0.0 || nl<=0.0 || dot(h_sum,h_sum)<1e-12 {return vec3<f32>(0.0);}
    let h=normalize(h_sum);
    let h_local=in_frame(f,h);
    let q=vec3(h_local.xy/f.a,h_local.z);
    let hn2=dot(q,q);
    let distr=1.0/(PI*f.a.x*f.a.y*hn2*hn2);
    return schlick(f0,dot(v,h))*distr*(nl/((nv+anisotropic_smith_root(f,v))*(nl+anisotropic_smith_root(f,l))));
}
// Energy compensation for isotropic single-scatter GGX (Kulla and Conty).
fn energy_at(i:u32)->f32 {
    return studio.energy[i/4u][i%4u];
}
fn ggx_energy(r:f32,cosine:f32)->vec2<f32> {
    let rr=clamp((r-0.2)*40.0,0.0,32.0);
    let tt=sqrt(clamp(cosine,0.0,1.0))*64.0;
    let i=min(u32(rr),31u);
    let j=min(u32(tt),63u);
    let a=66u*i;
    let b=a+66u;
    let e0=mix(energy_at(a+j),energy_at(a+j+1u),tt-f32(j));
    let e1=mix(energy_at(b+j),energy_at(b+j+1u),tt-f32(j));
    return mix(vec2(e0,energy_at(a+65u)),vec2(e1,energy_at(b+65u)),rr-f32(i));
}
fn ggx_multiple(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,f0:vec3<f32>,blend:f32)->vec3<f32> {
    if blend==0.0 {return vec3<f32>(0.0);}
    let nl=max(0.0,dot(f.n,l));
    let nv=max(0.0,dot(f.n,v));
    if nl==0.0 || nv==0.0 {return vec3<f32>(0.0);}
    let r=sqrt(f.a.x);
    let ev=ggx_energy(r,nv);
    let el=ggx_energy(r,nl).x;
    let ea=ev.y;
    let favg=f0+(vec3<f32>(1.0)-f0)/21.0;
    let fms=favg*favg*ea/(vec3<f32>(1.0)-favg*(1.0-ea));
    return fms*(blend*nl*(1.0-ev.x)*(1.0-el)/(PI*max(1.0-ea,1e-6)));
}
fn ggx_pdf_iso(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>)->f32 {
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let hs=v+l;
    if nv==0.0 || dot(f.n,l)<=0.0 || dot(hs,hs)<1e-12 {return 0.0;}
    let h=normalize(hs);
    let x=cross(f.n,h);
    let q=f.a.x*clamp(dot(f.n,h),0.0,1.0);
    let d=dot(x,x)+q*q;
    let p=f.a.x/d;
    return (p*p)/(PI*2.0*(nv+smith_root(nv,f.a.x)));
}

fn ggx_half_normal(f:SurfaceFrame,v:vec3<f32>,uv:vec2<f32>)->vec3<f32> {
    let w=in_frame(f,v);
    let stretched=normalize(vec3<f32>(f.a*w.xy,max(0.0,w.z)));
    let z=1.0-uv.x*(1.0+stretched.z);
    let r=sqrt(max(0.0,1.0-z*z));
    let phi=2.0*PI*uv.y;
    let vh=stretched+vec3<f32>(r*cos(phi),r*sin(phi),z);
    // Finite precision may hit the zero-measure cap boundary; choose n there.
    let m=vec3<f32>(vh.xy*f.a,max(0.0,vh.z));
    if dot(m,m)<1e-20 {return f.n;}
    return normalize(f.t*m.x+f.b*m.y+f.n*m.z);
}

// Synthetic explicit-index single-scatter GGX conductor. The visible-normal
// proposal cancels D*G1(v)/(4*n.v) in f*cos/pdf, leaving F*G1(l).
// An outgoing direction below the macroscopic support is a zero-weight
// sample; resampling it without renormalizing would bias the estimator.
struct RoughContactDraw { direction:vec3<f32>, weight:vec3<f32> };
fn rough_conductor_draw(n:vec3<f32>,v:vec3<f32>,incident_ior:f32,a:f32,
                        absolute_n:vec3<f32>,absolute_k:vec3<f32>,uv:vec2<f32>)->RoughContactDraw {
    let f=make_ggx_frame(n,a,vec4(0.0),vec3(0.0));
    let h=ggx_half_normal(f,v,uv);
    let vh=dot(v,h);
    let direction=reflect(-v,h);
    let nl=dot(n,direction);
    if vh<=0.0 || nl<=0.0 {return RoughContactDraw(vec3(0.0),vec3(0.0));}
    let g1=2.0*nl/(nl+smith_root(nl,a));
    return RoughContactDraw(direction,g1*conductor_reflectance(vh,incident_ior,absolute_n,absolute_k));
}
// The VNDF pdf (ggx_pdf_iso) times RoughContactDraw.weight reduces to
// this f*cos. Use the same single scatter and absolute optical constants
// for next-event evaluation and continuation at the certified support.
fn eval_curved_conductor(n:vec3<f32>,v:vec3<f32>,l:vec3<f32>,
                         incident_ior:f32,model:vec4<f32>,absolute_k:vec3<f32>)->vec3<f32> {
    let nv=clamp(dot(n,v),0.0,1.0);
    let nl=clamp(dot(n,l),0.0,1.0);
    let hs=v+l;
    if nv<=0.0 || nl<=0.0 || dot(hs,hs)<1e-12 {return vec3(0.0);}
    let h=normalize(hs);
    let orth=cross(n,h);
    let a=model.w;
    let q=a*clamp(dot(n,h),0.0,1.0);
    let normalized=a/(dot(orth,orth)+q*q);
    let g=nl/((nv+smith_root(nv,a))*(nl+smith_root(nl,a)));
    return conductor_reflectance(dot(v,h),incident_ior,model.xyz,absolute_k)*(normalized*normalized/PI)*g;
}
fn rough_contact(n:vec3<f32>,v:vec3<f32>,incident_ior:f32,rng:ptr<function,u32>)->RoughContactDraw {
    let material=camera.optical[0].planes[2];
    let uv=vec2(random(rng),random(rng));
    return rough_conductor_draw(n,v,incident_ior,material.w,material.xyz,camera.optical[0].planes[3].xyz,uv);
}

// Compatibility opaque dielectric (not glass): Schlick GGX and a
// Lambert substrate attenuated at both interfaces. This returns f * cos.
fn eval_opaque_dielectric(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,color:vec3<f32>,f0:f32)->vec3<f32> {
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let nl=clamp(dot(f.n,l),0.0,1.0);
    if nv<=0.0 || nl<=0.0 {return vec3<f32>(0.0);}
    let f0_rgb=vec3<f32>(f0);
    let ingress=1.0-schlick(f0_rgb,nl).x;
    let egress=1.0-schlick(f0_rgb,nv).x;
    return eval_conductor(f,v,l,f0_rgb)+color*(ingress*egress*nl/PI);
}
struct DielectricSample { direction:vec3<f32>, weight:vec3<f32> }
fn sample_opaque_dielectric(f:SurfaceFrame,v:vec3<f32>,color:vec3<f32>,f0:f32,rng:ptr<function,u32>)->DielectricSample {
    // Commensurate proposals for a full BSDF evaluation. VNDF directions
    // below the horizon carry zero and are not redrawn or renormalized.
    var l=vec3<f32>(0.0);
    if random(rng)<0.5 {
        l=cosine_direction(f.n,rng);
    } else {
        let h=ggx_half_normal(f,v,vec2(random(rng),random(rng)));
        l=reflect(-v,h);
    }
    let nl=max(0.0,dot(f.n,l));
    let pdf=0.5*(nl/PI+ggx_pdf_iso(f,v,l));
    var weight=vec3<f32>(0.0);
    if pdf>0.0 {
        weight=eval_opaque_dielectric(f,v,l,color,f0)/pdf;
    }
    return DielectricSample(l,weight);
}

// Bounded compatibility clearcoat; outside this ISA the record remains opaque.
fn coat_directional_bound(f0:f32,c:f32)->f32 {
    let v=clamp(c,0.0,1.0);
    return schlick(vec3<f32>(f0),v/sqrt(2.0*(1.0+sqrt(max(0.0,1.0-v*v))))).x;
}
fn eval_coated_dielectric(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,color:vec3<f32>,f0:f32,layer:vec3<f32>)->vec3<f32>{
    let base=eval_opaque_dielectric(f,v,l,color,f0);
    if layer.x==0.0 || layer.z==0.0 {return base;}
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let nl=clamp(dot(f.n,l),0.0,1.0);
    if nv==0.0 || nl==0.0 {return vec3<f32>(0.0);}
    let attenuation=(1.0-layer.x*coat_directional_bound(layer.z,nv))*(1.0-layer.x*coat_directional_bound(layer.z,nl));
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    return base*attenuation+layer.x*eval_conductor(coat,v,l,vec3<f32>(layer.z));
}
fn sample_coated_dielectric(f:SurfaceFrame,v:vec3<f32>,color:vec3<f32>,f0:f32,layer:vec3<f32>,rng:ptr<function,u32>)->DielectricSample{
    if layer.x==0.0 || layer.z==0.0 {return sample_opaque_dielectric(f,v,color,f0,rng);}
    let p=layer.x*0.5;
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    let x=random(rng);
    var l=vec3<f32>(0.0);
    if x < p {
        l=reflect(-v,ggx_half_normal(coat,v,vec2(random(rng),random(rng))));
    } else if x < p+(1.0-p)*0.5 {
        l=cosine_direction(f.n,rng);
    } else {
        l=reflect(-v,ggx_half_normal(f,v,vec2(random(rng),random(rng))));
    }
    let pdf=(1.0-p)*0.5*(max(0.0,dot(f.n,l))/PI+ggx_pdf_iso(f,v,l))+p*ggx_pdf_iso(coat,v,l);
    var weight=vec3<f32>(0.0);
    if pdf>0.0 {weight=eval_coated_dielectric(f,v,l,color,f0,layer)/pdf;}
    return DielectricSample(l,weight);
}

fn eval_coated_opaque(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,color:vec3<f32>,f0:f32,layer:vec3<f32>,ms:f32)->vec3<f32> {
    if f0>0.0 {return eval_coated_dielectric(f,v,l,color,f0,layer);}
    let base=eval_conductor(f,v,l,color)+ggx_multiple(f,v,l,color,ms);
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let nl=clamp(dot(f.n,l),0.0,1.0);
    if nv==0.0 || nl==0.0 {return vec3<f32>(0.0);}
    let attenuation=(1.0-layer.x*coat_directional_bound(layer.z,nv))*(1.0-layer.x*coat_directional_bound(layer.z,nl));
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    return base*attenuation+layer.x*eval_conductor(coat,v,l,vec3<f32>(layer.z));
}

fn sample_coated_opaque(f:SurfaceFrame,v:vec3<f32>,color:vec3<f32>,f0:f32,layer:vec3<f32>,ms:f32,rng:ptr<function,u32>)->DielectricSample {
    if f0>0.0 {return sample_coated_dielectric(f,v,color,f0,layer,rng);}
    let p=layer.x*0.5;
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    var pms=0.0;
    if ms>0.0 {pms=ms*clamp(1.0-ggx_energy(sqrt(f.a.x),max(0.0,dot(f.n,v))).x,0.03,0.80);}
    let x=random(rng);
    var l=vec3<f32>(0.0);
    if x<p {
        l=reflect(-v,ggx_half_normal(coat,v,vec2(random(rng),random(rng))));
    } else if x<p+(1.0-p)*pms {
        l=cosine_direction(f.n,rng);
    } else {
        l=reflect(-v,ggx_half_normal(f,v,vec2(random(rng),random(rng))));
    }
    let base_pdf=mix(ggx_pdf_iso(f,v,l),max(0.0,dot(f.n,l))/PI,pms);
    let pdf=(1.0-p)*base_pdf+p*ggx_pdf_iso(coat,v,l);
    var weight=vec3<f32>(0.0);
    if pdf>0.0 {weight=eval_coated_opaque(f,v,l,color,f0,layer,ms)/pdf;}
    return DielectricSample(l,weight);
}

// Authored scalar metallic mix. The isotropic optional coat is applied
// once to a linear mixture of the validated opaque substrate endpoints.
fn eval_layered_metallic(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,color:vec3<f32>,
                         f0:f32,metallic:f32,layer:vec3<f32>)->vec3<f32> {
    let base=mix(eval_opaque_dielectric(f,v,l,color,f0),eval_conductor(f,v,l,color),metallic);
    if layer.x==0.0 || layer.z==0.0 {return base;}
    let nv=clamp(dot(f.n,v),0.0,1.0);
    let nl=clamp(dot(f.n,l),0.0,1.0);
    if nv==0.0 || nl==0.0 {return vec3(0.0);}
    let attenuation=(1.0-layer.x*coat_directional_bound(layer.z,nv))*(1.0-layer.x*coat_directional_bound(layer.z,nl));
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    return base*attenuation+layer.x*eval_conductor(coat,v,l,vec3<f32>(layer.z));
}

fn sample_layered_metallic(f:SurfaceFrame,v:vec3<f32>,color:vec3<f32>,f0:f32,
                           metallic:f32,layer:vec3<f32>,rng:ptr<function,u32>)->DielectricSample {
    let pcoat=layer.x*0.5;
    let pdiff=(1.0-pcoat)*(1.0-metallic)*0.5;
    let pbase=1.0-pcoat-pdiff;
    let coat=SurfaceFrame(f.n,f.t,f.b,vec2(layer.y));
    let x=random(rng);
    var l=vec3(0.0);
    if x<pcoat {
        l=reflect(-v,ggx_half_normal(coat,v,vec2(random(rng),random(rng))));
    } else if x<pcoat+pdiff {
        l=cosine_direction(f.n,rng);
    } else {
        l=reflect(-v,ggx_half_normal(f,v,vec2(random(rng),random(rng))));
    }
    let nl=max(0.0,dot(f.n,l));
    var pdf=pdiff*nl/PI+pbase*ggx_pdf_iso(f,v,l);
    if pcoat>0.0 {pdf+=pcoat*ggx_pdf_iso(coat,v,l);}
    var weight=vec3(0.0);
    if pdf>0.0 {weight=eval_layered_metallic(f,v,l,color,f0,metallic,layer)/pdf;}
    return DielectricSample(l,weight);
}

// Direct proposal for one chosen analytic rectangle only. Analytic panels do not
// exist in the transport BVH; the continuation estimator never counts this endpoint.
fn hit_analytic_rect(origin:vec3<f32>,d:vec3<f32>,light:Light)->vec4<f32> {
    let light_n=normalize(cross(light.u.xyz,light.v.xyz));
    let dn=dot(light_n,d);
    if dn>=-1e-6 {return vec4<f32>(0.0);}
    let distance=dot(light.position.xyz-origin,light_n)/dn;
    if distance<=8.0*EPS {return vec4<f32>(0.0);}
    let p=origin+d*distance;
    let c=p-light.position.xyz;
    let u=dot(light.u.xyz,c)/dot(light.u.xyz,light.u.xyz);
    let v=dot(light.v.xyz,c)/dot(light.v.xyz,light.v.xyz);
    return vec4(p,select(0.0,1.0,abs(u)<=1.0 && abs(v)<=1.0));
}

// Only delta continuations carry a second origin word here. Evaluate the
// aperture in panel-local coordinates before rounding the world-space hit,
// and keep the ray parameter in the same units as the geometry trace.
fn hit_split_analytic_rect(origin:vec3<f32>,low:vec3<f32>,d:vec3<f32>,light:Light)->vec4<f32> {
    let light_n=normalize(cross(light.u.xyz,light.v.xyz));
    let dn=dot(light_n,d);
    if dn>=-1e-6 {return vec4(0.0,0.0,0.0,FAR);}
    var local:array<vec2<f32>,3>;
    var normal:array<vec2<f32>,3>;
    var u_axis:array<vec2<f32>,3>;
    var v_axis:array<vec2<f32>,3>;
    for (var k=0u;k<3u;k++) {
        local[k]=shell_precise_dp_sub(vec2(origin[k],low[k]),vec2(light.position[k],0.0));
        normal[k]=vec2(light_n[k],0.0);
        u_axis[k]=vec2(light.u[k],0.0);
        v_axis[k]=vec2(light.v[k],0.0);
    }
    let numerator=-shell_precise_dp_dot(local,normal);
    let hi=numerator.x/dn;
    let rem=shell_precise_dp_sub(numerator,shell_precise_dp_mul(vec2(dn,0.0),vec2(hi,0.0)));
    let travel=shell_precise_dp_sum(hi,(rem.x+rem.y)/dn);
    if !(travel.x>8.0*EPS && travel.x<FAR) {return vec4(0.0,0.0,0.0,FAR);}
    for (var k=0u;k<3u;k++) {
        local[k]=shell_precise_dp_add(local[k],shell_precise_dp_mul(vec2(d[k],0.0),travel));
    }
    let u=shell_precise_dp_dot(u_axis,local);
    let v=shell_precise_dp_dot(v_axis,local);
    let u_max=shell_precise_dp_dot(u_axis,u_axis);
    let v_max=shell_precise_dp_dot(v_axis,v_axis);
    if shell_precise_dp_sub(u,u_max).x>0.0 || shell_precise_dp_sub(-u,u_max).x>0.0
        || shell_precise_dp_sub(v,v_max).x>0.0 || shell_precise_dp_sub(-v,v_max).x>0.0 {
        return vec4(0.0,0.0,0.0,FAR);
    }
    return vec4(curved_point(origin,low,d,travel).hi,travel.x);
}

fn dispersive() -> bool { return (camera.optical_meta.y&1u)!=0u; }
fn full_film_xy(tile_pixel: u32) -> vec2<u32> {
    return vec2(tile_pixel%camera.dims.x,tile_pixel/camera.dims.x)+camera.film_window.zw;
}
fn full_film_index(xy: vec2<u32>) -> u32 {
    return xy.y*camera.film_window.x+xy.x;
}
fn camera_band(tile_pixel: u32) -> u32 {
    // Primary and shade share the full sampled raster, even in clipped tiles.
    // One fixed band per path; each three-sample batch includes all bands.
    let pixel=full_film_index(full_film_xy(tile_pixel));
    return (hash32(pixel ^ camera.dims.z ^ 0x4f505449u) % 3u + camera.dims.w % 3u) % 3u;
}

@compute @workgroup_size(64)
fn primary(@builtin(global_invocation_id) id: vec3<u32>) {
    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}
    let xy=full_film_xy(i);
    let global_pixel=full_film_index(xy);
    var rng=global_pixel^camera.dims.z^(camera.dims.w*0x9e3779b9u);
    var offsets=vec2<f32>(random(&rng),random(&rng));
    if camera.right.w>0.0 {offsets=camera_sobol(camera.dims.z,global_pixel,camera.dims.w);}
    let uv=vec2<f32>((f32(xy.x)+offsets.x)/f32(camera.film_window.x)*2.0-1.0,
                    1.0-(f32(xy.y)+offsets.y)/f32(camera.film_window.y)*2.0);
    let offset=camera.right.xyz*uv.x+camera.up.xyz*uv.y;
    var o=camera.eye.xyz+offset;
    var d=-camera.back.xyz;
    if camera.eye.w>0.0 {
        o=camera.eye.xyz;
        let pinhole=offset-camera.back.xyz;
        d=normalize(pinhole);
        let radius=camera.sun_rgb.w;
        if radius>0.0 {
            var lens_rng=hash32(global_pixel^hash32(camera.dims.z)^hash32(camera.dims.w^0x4c454e53u));
            let disk=pupil_disk(vec2(random(&lens_rng),random(&lens_rng)))*radius;
            let aperture=normalize(camera.right.xyz)*disk.x+normalize(camera.up.xyz)*disk.y;
            o+=aperture;
            d=normalize(pinhole*camera.up.w-aperture);
        }
    }
    var initial=vec4(1.0);
    if dispersive() {
        let lane=camera_band(i);
        initial=vec4(0.0,0.0,0.0,1.0);
        initial[lane]=3.0;
    }
    rays[i]=Ray(vec4(o,0),vec4(d,0),initial,vec4(0),vec4(0),vec4(0),vec4(0),vec4(0),vec4(0),vec4(rng,MISS,0,0),vec4(0));
    incoming.ids[i]=i;
    if i==0u {atomicStore(&incoming.size,camera.dims.x*camera.dims.y);}
}
fn install_intersection(incoming_ray: Ray, h: Hit) -> Ray {
    var ray=incoming_ray;
    ray.state.y=h.index; ray.state.w|=h.error; ray.hit.w=h.distance;
    if DELTA_MESH_WITNESS {
        ray.shadow=vec4(0.0);
        ray.shadow_origin=vec4(0.0);
        ray.shadow_segment=vec4(0.0);
    }
    if h.index!=MISS {ray.hit=vec4(ray.o.xyz+ray.d.xyz*h.distance,h.distance);}
    // The diffuse/rough continuations already account for directly visible
    // studio lights by NEE/MIS. Only delta continuations may see rectangles here.
    if ray.d.w>0.0 && ray.medium.w==0.0 {
        for (var k=0u;k<u32(camera.back.w);k++) {
            let light=studio.lights[k];
            if light.position.w<=0.0 {continue;}
            var rect=vec4(0.0,0.0,0.0,FAR);
            let low=ray.transport_low.xyz;
            if any(low!=vec3(0.0)) {
                rect=hit_split_analytic_rect(ray.o.xyz,low,ray.d.xyz,light);
            } else {
                // Preserve the established no-low path, including its rounding.
                let legacy=hit_analytic_rect(ray.o.xyz,ray.d.xyz,light);
                if legacy.w>0.0 {rect=vec4(legacy.xyz,dot(legacy.xyz-ray.o.xyz,ray.d.xyz));}
            }
            if rect.w<ray.hit.w {
                ray.state.y=EMITTER;
                ray.hit=rect;
                ray.shadow=vec4(light.rgb.xyz,0);
            }
        }
    }
    return ray;
}
@compute @workgroup_size(64)
fn intersect(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x]; let ray=rays[i];
    // PENUMBRA_DEFERRED_INTERSECT
    let low=ray.transport_low.xyz;
    let h=trace(ray.o.xyz,ray.d.xyz,FAR,false,ray.medium.w,ray.state.y,low);
    // PENUMBRA_DEFERRED_CLASSIFY
    rays[i]=install_intersection(ray,h);
}
// Compensated F32 pairs for reconstructing a rounded-outside hit on a
// certified triangle. This does not move the ray through the interface.
// Signed ordering of two axial packed plane hits. No float multiply,
// subtraction, or division participates in the comparison. A zero is an
// exact tie on these packed inputs, not evidence of an authored bond.
const PLANE_ORDER_UNRESOLVED:i32=2;
fn plane_mantissa_product(l:u32,r:u32)->vec2<u32>{
    let al=l&4095u; let ah=l>>12u;
    let bl=r&4095u; let bh=r>>12u;
    let cross_term=al*bh+ah*bl;
    let lower=al*bl+((cross_term&4095u)<<12u);
    let higher=ah*bh+(cross_term>>12u)+(lower>>24u);
    return vec2((lower&0xffffffu)|((higher&255u)<<24u),higher>>8u);
}
fn plane_shift_product(m:vec2<u32>,shift:u32)->vec4<u32>{
    let base=shift/32u;
    let r=shift%32u;
    var words=vec4(0u);
    if r==0u {
        words[base]=m.x; words[base+1u]=m.y;
    } else {
        words[base]=m.x<<r;
        words[base+1u]=(m.x>>(32u-r))|(m.y<<r);
        if base+2u<4u {words[base+2u]=m.y>>(32u-r);}
    }
    return words;
}
fn plane_add_words(a:vec4<u32>,b:vec4<u32>)->vec4<u32>{
    var c=vec4(0u);
    var carry=0u;
    for(var i=0u;i<4u;i++){
        let s=a[i]+b[i];
        c[i]=s+carry;
        carry=u32(s<a[i] || c[i]<s);
    }
    return c;
}
fn packed_plane_order(ap:f32,ao:f32,ad:f32,gp:f32,go:f32,gd:f32)->i32{
    let coords=bitcast<vec4<u32>>(vec4(ap,ao,gp,go));
    let directions=bitcast<vec2<u32>>(vec2(ad,gd));
    let ce=(coords>>vec4(23u))&vec4(255u);
    let de=(directions>>vec2(23u))&vec2(255u);
    let occupied=(coords&vec4(0x7fffffffu))!=vec4(0u);
    if any((ce==vec4(0u)) & occupied) || any(ce==vec4(255u))
        || any(de==vec2(0u)) || any(de==vec2(255u)) {return PLANE_ORDER_UNRESOLVED;}
    if !any(occupied) {return 0;}
    let exp=ce+de.yyxx;
    let lower=select(vec4(512u),exp,occupied);
    let upper=select(vec4(0u),exp,occupied);
    let base=min(min(lower.x,lower.y),min(lower.z,lower.w));
    // Four products each have at most 48 bits. A spread of 76
    // keeps both sign accumulators strictly below 2^126.
    if max(max(upper.x,upper.y),max(upper.z,upper.w))-base>76u {
        return PLANE_ORDER_UNRESOLVED;
    }
    let dm=(directions&vec2(0x7fffffu))|vec2(0x800000u);
    let cm=(coords&vec4(0x7fffffu))|vec4(0x800000u);
    let negatives=(coords>>vec4(31u))^(directions.xxyy>>vec4(31u))^vec4(0u,1u,1u,0u);
    let other=dm.yyxx;
    var pos=vec4(0u);
    var neg=vec4(0u);
    for(var i=0u;i<4u;i++){
        if !occupied[i] {continue;}
        let m=plane_shift_product(plane_mantissa_product(cm[i],other[i]),exp[i]-base);
        if negatives[i]==0u {pos=plane_add_words(pos,m);}
        else {neg=plane_add_words(neg,m);}
    }
    for(var i=4u;i>0u;i--){
        if pos[i-1u]!=neg[i-1u] {return select(-1,1,pos[i-1u]>neg[i-1u]);}
    }
    return 0;
}

fn shell_dp_sum(a:f32,b:f32)->vec2<f32>{
    let s=a+b;
    let back=s-a;
    return vec2(s,(a-(s-back))+(b-back));
}
fn shell_dp_add(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    let s=shell_dp_sum(a.x,b.x);
    return shell_dp_sum(s.x,s.y+(a.y+b.y));
}
fn shell_dp_sub(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    return shell_dp_add(a,-b);
}
fn shell_dp_mul(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    let p=a.x*b.x;
    return shell_dp_sum(p,fma(a.x,b.x,-p)+(a.x*b.y+a.y*b.x));
}
fn shell_dp_dot(a:array<vec2<f32>,3>,b:array<vec2<f32>,3>)->vec2<f32>{
    return shell_dp_add(shell_dp_add(shell_dp_mul(a[0],b[0]),shell_dp_mul(a[1],b[1])),shell_dp_mul(a[2],b[2]));
}
fn shell_refine_origin(t:Triangle,o:vec3<f32>,d:vec3<f32>,distance:f32,snapped:vec3<f32>)->vec3<f32>{
    let a=t.a.xyz;
    let b=t.b.xyz;
    let c=t.c.xyz;
    let face=cross(b-a,c-a);
    let sides=vec3(dot(cross(b-a,snapped-a),face),
                   dot(cross(c-b,snapped-b),face),
                   dot(cross(a-c,snapped-c),face));
    if min(sides.x,min(sides.y,sides.z))>=0.0 {return snapped;}
    var ab:array<vec2<f32>,3>;
    var ac:array<vec2<f32>,3>;
    var start:array<vec2<f32>,3>;
    var ray:array<vec2<f32>,3>;
    var point:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        ab[k]=shell_dp_sum(b[k],-a[k]);
        ac[k]=shell_dp_sum(c[k],-a[k]);
        ray[k]=vec2(d[k],0.0);
        point[k]=shell_dp_add(vec2(o[k],0.0),shell_dp_mul(ray[k],vec2(distance,0.0)));
        start[k]=shell_dp_sub(point[k],vec2(a[k],0.0));
    }
    var n:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        let i=(k+1u)%3u;
        let j=(k+2u)%3u;
        n[k]=shell_dp_sub(shell_dp_mul(ab[i],ac[j]),shell_dp_mul(ab[j],ac[i]));
    }
    let denominator=shell_dp_dot(ray,n).x;
    if denominator==0.0 {return snapped;}
    let correction=-shell_dp_dot(start,n).x/denominator;
    // A refinement is only valid near the reported hit. Never move a distant
    // or ill-conditioned ray to a different crossing and never clamp distance.
    if !(abs(correction)<=4.8e-7*max(1.0,distance)) {return snapped;}
    var result=vec3(0.0);
    for(var k=0u;k<3u;k++){
        result[k]=shell_dp_add(point[k],shell_dp_mul(ray[k],vec2(correction,0.0))).x;
    }
    return result;
}
fn shell_precise_sum_integer_word(x:f32,base:u32)->u32 {
    let bits=bitcast<u32>(x);
    let exp=(bits>>23u)&255u;
    let mantissa=(bits&0x7fffffu)|select(0u,0x800000u,exp!=0u);
    let at=max(exp,1u)-base;
    let shifted=mantissa<<at;
    return select(shifted,0u-shifted,(bits>>31u)!=0u);
}
fn shell_precise_dp_sum(a:f32,b:f32)->vec2<f32>{
    let s=a+b;
    // Explicit integer residual. Retaining (s - a) in floating-point code
    // is not portable under shader reassociation.
    if s==a {return vec2(s,b);}
    if s==b {return vec2(s,a);}
    if s==0.0 {return vec2(s,0.0);}
    let ea=max((bitcast<u32>(a)>>23u)&255u,1u);
    let eb=max((bitcast<u32>(b)>>23u)&255u,1u);
    let es=max((bitcast<u32>(s)>>23u)&255u,1u);
    let base=min(ea,eb);
    // Opposite-sign cancellation to a smaller exponent is exact.
    // These finite, bounded geometry inputs do not span >=31 bins
    // unless the rounded result already equals the larger input.
    if es<base || max(es,max(ea,eb))-base>=31u || es==255u {
        return vec2(s,0.0);
    }
    let low=shell_precise_sum_integer_word(a,base)+shell_precise_sum_integer_word(b,base)-shell_precise_sum_integer_word(s,base);
    return vec2(s,ldexp(f32(bitcast<i32>(low)),i32(base)-150));
}

fn shell_precise_dp_add(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    let s=shell_precise_dp_sum(a.x,b.x);
    return shell_precise_dp_sum(s.x,s.y+(a.y+b.y));
}
fn shell_precise_dp_sub(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    return shell_precise_dp_add(a,-b);
}

fn shell_precise_split(a:f32)->vec2<f32>{
    let upper=bitcast<f32>(bitcast<u32>(a)&0xfffff000u);
    return vec2(upper,a-upper);
}
fn shell_precise_dp_mul(a:vec2<f32>,b:vec2<f32>)->vec2<f32>{
    // Split the 24-bit significands into <=12-bit terms. The leading
    // product is exact and the residual does not depend on fused fma.
    let x=shell_precise_split(a.x);
    let y=shell_precise_split(b.x);
    let p=a.x*b.x;
    let tail=x.y*y.y-(((p-x.x*y.x)-x.y*y.x)-x.x*y.y);
    return shell_precise_dp_sum(p,tail+(a.x*b.y+a.y*b.x));
}

fn shell_precise_dp_dot(a:array<vec2<f32>,3>,b:array<vec2<f32>,3>)->vec2<f32>{
    return shell_precise_dp_add(shell_precise_dp_add(shell_precise_dp_mul(a[0],b[0]),shell_precise_dp_mul(a[1],b[1])),shell_precise_dp_mul(a[2],b[2]));
}
fn shell_precise_dp_cross(a:array<vec2<f32>,3>,b:array<vec2<f32>,3>)->array<vec2<f32>,3>{
    var c:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        let i=(k+1u)%3u;
        let j=(k+2u)%3u;
        c[k]=shell_precise_dp_sub(shell_precise_dp_mul(a[i],b[j]),shell_precise_dp_mul(a[j],b[i]));
    }
    return c;
}
fn shell_precise_triangle_distance(t:Triangle,o:vec3<f32>,d:vec3<f32>,origin_low:vec3<f32>,end:f32)->f32 {
    var e:array<vec2<f32>,3>;
    var f:array<vec2<f32>,3>;
    var s:array<vec2<f32>,3>;
    var v:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        e[k]=shell_precise_dp_sum(t.b[k],-t.a[k]);
        f[k]=shell_precise_dp_sum(t.c[k],-t.a[k]);
        s[k]=shell_precise_dp_sub(vec2(o[k],origin_low[k]),vec2(t.a[k],0.0));
        v[k]=vec2(d[k],0.0);
    }
    let p=shell_precise_dp_cross(v,f);
    let q=shell_precise_dp_cross(s,e);
    let det=shell_precise_dp_dot(e,p);
    let u=shell_precise_dp_dot(s,p);
    let vv=shell_precise_dp_dot(v,q);
    let w=shell_precise_dp_sub(det,shell_precise_dp_add(u,vv));
    if det.x==0.0 {return end;}
    let sign=select(-1.0,1.0,det.x>0.0);
    if sign*u.x<0.0 || sign*vv.x<0.0 || sign*w.x<0.0 {return end;}
    let result=shell_precise_dp_dot(f,q).x/det.x;
    return select(end,result,result>=0.0 && result<end);
}
// Recompare the represented facet planes only after both candidates pass
// their primitive tests. Carry the division remainder for close ordering;
// unresolved simultaneous events remain errors, never body-order ties.
fn precise_curved_parameter(t:Triangle,o:vec3<f32>,d:vec3<f32>,low:vec3<f32>)->vec2<f32>{
    var ab:array<vec2<f32>,3>;
    var ac:array<vec2<f32>,3>;
    var offset:array<vec2<f32>,3>;
    var ray:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        ab[k]=shell_precise_dp_sum(t.b[k],-t.a[k]);
        ac[k]=shell_precise_dp_sum(t.c[k],-t.a[k]);
        offset[k]=shell_precise_dp_sub(vec2(t.a[k],0.0),vec2(o[k],low[k]));
        ray[k]=vec2(d[k],0.0);
    }
    let n=shell_precise_dp_cross(ab,ac);
    let num=shell_precise_dp_dot(offset,n);
    let den=shell_precise_dp_dot(ray,n);
    if den.x==0.0 {return vec2(0.0);}
    let hi=num.x/den.x;
    let rem=shell_precise_dp_sub(num,shell_precise_dp_mul(den,vec2(hi,0.0)));
    return shell_precise_dp_sum(hi,(rem.x+rem.y)/den.x);
}
struct ShellPoint { hi:vec3<f32>,lo:vec3<f32> }
fn curved_point(o:vec3<f32>,low:vec3<f32>,d:vec3<f32>,travel:vec2<f32>)->ShellPoint {
    var point=ShellPoint(vec3(0.0),vec3(0.0));
    for (var k=0u;k<3u;k++){
        let cell=shell_precise_dp_add(vec2(o[k],low[k]),shell_precise_dp_mul(vec2(d[k],0.0),travel));
        point.hi[k]=cell.x;point.lo[k]=cell.y;
    }
    return point;
}

fn shell_precise_refine_origin(t:Triangle,o:vec3<f32>,d:vec3<f32>,distance:f32,snapped:vec3<f32>,origin_low:vec3<f32>,entering:bool)->ShellPoint{
    let a=t.a.xyz;
    let b=t.b.xyz;
    let c=t.c.xyz;
    let face=cross(b-a,c-a);
    let sides=vec3(dot(cross(b-a,snapped-a),face),
                   dot(cross(c-b,snapped-b),face),
                   dot(cross(a-c,snapped-c),face));
    // A close but nominally positive barycentric coordinate does not
    // rule out adjacent-facet self-intersection at F32 precision.
    let near_edge=3.2e-5*dot(face,face);
    let nearest_edge=min(sides.x,min(sides.y,sides.z));
    // Barycentric margin does not bound the error along the incident ray.
    // In particular a grazing first hit may lie far inside the projected
    // triangle while the F32 hit is off along the surface. Recompute the
    // split ray/plane entry even when the point projects well inside.
    if !entering && abs(nearest_edge)>near_edge {
        return ShellPoint(shell_refine_origin(t,o,d,distance,snapped),vec3(0.0));
    }
    var ab:array<vec2<f32>,3>;
    var ac:array<vec2<f32>,3>;
    var start:array<vec2<f32>,3>;
    var ray:array<vec2<f32>,3>;
    var point:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        ab[k]=shell_precise_dp_sum(b[k],-a[k]);
        ac[k]=shell_precise_dp_sum(c[k],-a[k]);
        ray[k]=vec2(d[k],0.0);
        point[k]=shell_precise_dp_add(vec2(o[k],origin_low[k]),shell_precise_dp_mul(ray[k],vec2(distance,0.0)));
        start[k]=shell_precise_dp_sub(point[k],vec2(a[k],0.0));
    }
    var n:array<vec2<f32>,3>;
    for(var k=0u;k<3u;k++){
        let i=(k+1u)%3u;
        let j=(k+2u)%3u;
        n[k]=shell_precise_dp_sub(shell_precise_dp_mul(ab[i],ac[j]),shell_precise_dp_mul(ab[j],ac[i]));
    }
    let denominator=shell_precise_dp_dot(ray,n).x;
    if denominator==0.0 {return ShellPoint(snapped,vec3(0.0));}
    let correction=-shell_precise_dp_dot(start,n).x/denominator;
    // A refinement is only valid near the reported hit. Never move a distant
    // or ill-conditioned ray to a different crossing and never clamp distance.
    let origin_extent=max(abs(o.x),max(abs(o.y),abs(o.z)));
    let envelope=4.8e-7*max(1.0,distance)+1.2e-7*origin_extent;
    let cosine=abs(denominator)/length(face);
    // Compare the residual perpendicular to the actual primitive. At
    // grazing incidence, a few coordinate ULPs are more ray-distance
    // ULPs. The longitudinal cap still forbids switching crossings.
    if !(abs(correction)<=8.0*envelope && abs(correction)*cosine<=envelope) {
        return ShellPoint(snapped,vec3(0.0));
    }
    var result=ShellPoint(vec3(0.0),vec3(0.0));
    for(var k=0u;k<3u;k++){
        let cell=shell_precise_dp_add(point[k],shell_precise_dp_mul(ray[k],vec2(correction,0.0)));
        result.hi[k]=cell.x;
        result.lo[k]=cell.y;
    }
    return result;
}


// BEGIN PENUMBRA DELTA CONNECTION
// Stationary length through two nominated retained glass facets. The
// caller owns facet enumeration and segment visibility. The native slab
// caller has a geometric certificate for those two plane crossings.
struct DeltaFrame { p:vec3<f32>, axes:mat2x3<f32>, normal:vec3<f32>, width:f32, span:vec2<f32> };
struct DeltaState {
    loss:f32, grad:vec4<f32>, h:mat4x4<f32>,
    x:vec3<f32>, y:vec3<f32>, u:vec3<f32>, v:vec3<f32>, w:vec3<f32>, lengths:vec3<f32>,
};
struct DeltaSolve { valid:bool, x:vec4<f32> };
struct DeltaFactor { valid:bool, rows:array<vec4<f32>,4> };
struct DeltaConnection { valid:bool, entry:vec3<f32>, exit:vec3<f32>,
    u:vec3<f32>, w:vec3<f32>, chord:f32, geometry:f32, transmission:f32 };

fn delta_frame(a:vec3<f32>,b:vec3<f32>,c:vec3<f32>) -> DeltaFrame {
    let edge=b-a;
    let width=length(edge);
    let u=edge/max(width,1e-10);
    let nn=cross(u,c-a);
    let norm=length(nn);
    let n=nn/max(norm,1e-10);
    let v=cross(n,u);
    return DeltaFrame(a,mat2x3(u,v),n,width,vec2(dot(c-a,u),norm));
}
fn delta_project(d:vec3<f32>,l:f32,x:vec3<f32>,y:vec3<f32>)->f32 {
    return (dot(x,y)-dot(x,d)*dot(y,d))/l;
}
fn delta_state(a:DeltaFrame,b:DeltaFrame,end:vec3<f32>,eta:f32,z:vec4<f32>)->DeltaState {
    let x=a.p+a.axes*z.xy;
    let y=b.p+b.axes*z.zw;
    let raw0=x;
    let raw1=y-x;
    let raw2=end-y;
    let l=vec3(length(raw0),length(raw1),length(raw2));
    let safe=max(l,vec3(1e-9));
    let u=raw0/safe.x;
    let v=raw1/safe.y;
    let w=raw2/safe.z;
    let z3=vec3(0.0);
    let d0=array(a.axes[0],a.axes[1],z3,z3);
    let d1=array(-a.axes[0],-a.axes[1],b.axes[0],b.axes[1]);
    let d2=array(z3,z3,-b.axes[0],-b.axes[1]);
    var h:mat4x4<f32>;
    var g:vec4<f32>;
    for (var c=0u;c<4u;c++){
        g[c]=dot(d0[c],u)+eta*dot(d1[c],v)+dot(d2[c],w);
        for (var r=0u;r<4u;r++){
            h[c][r]=delta_project(u,safe.x,d0[c],d0[r])+eta*delta_project(v,safe.y,d1[c],d1[r])
                      +delta_project(w,safe.z,d2[c],d2[r]);
        }
    }
    return DeltaState(l.x+eta*l.y+l.z,g,h,x,y,u,v,w,l);
}

fn delta_factor(h:mat4x4<f32>)->DeltaFactor{
    var factor:array<vec4<f32>,4>;
    let invalid=DeltaFactor(false,factor);
    let scale=max(max(h[0][0],h[1][1]),max(h[2][2],h[3][3]));
    if !(scale>0.0 && scale<1e6) {return invalid;}
    for(var r=0u;r<4u;r++){
        for(var c=0u;c<=r;c++){
            var cell=h[c][r];
            for(var k=0u;k<c;k++){cell-=factor[r][k]*factor[c][k];}
            if r==c {
                if !(cell>1e-6*scale){return invalid;}
                factor[r][c]=sqrt(cell);
            } else {
                factor[r][c]=cell/factor[c][c];
            }
        }
    }
    return DeltaFactor(true,factor);
}
fn delta_solve(factor:DeltaFactor,rhs:vec4<f32>)->DeltaSolve{
    if !factor.valid {return DeltaSolve(false,vec4(0.0));}
    let rows=factor.rows;
    var y:vec4<f32>;
    for(var r=0u;r<4u;r++){
        var v=rhs[r];
        for(var k=0u;k<r;k++){v-=rows[r][k]*y[k];}
        y[r]=v/rows[r][r];
    }
    var x:vec4<f32>;
    for(var i=0u;i<4u;i++){
        let r=3u-i;
        var v=y[r];
        for(var k=r+1u;k<4u;k++){v-=rows[k][r]*x[k];}
        x[r]=v/rows[r][r];
    }
    return DeltaSolve(all(abs(x)<vec4(1e7)), x);
}

fn delta_seed(f:DeltaFrame,end:vec3<f32>,guess:f32)->vec2<f32> {
    let d=dot(end,f.normal);
    var t=guess;
    if abs(d)>1e-10 {t=clamp(dot(f.p,f.normal)/d,0.0,1.0);}
    let difference=end*t-f.p;
    return vec2(dot(f.axes[0],difference),dot(f.axes[1],difference));
}
fn delta_within(f:DeltaFrame,p:vec2<f32>)->bool {
    let v=p.y/f.span.y;
    let u=(p.x-v*f.span.x)/f.width;
    return min(u,min(v,1.0-u-v))>2e-6;
}
fn delta_tangent(d:vec3<f32>)->mat2x3<f32>{
    let axis=select(vec3(0.0,0.0,1.0),vec3(0.0,1.0,0.0),abs(d.z)>0.8);
    let x=normalize(cross(d,axis));
    return mat2x3(x,cross(d,x));
}
fn delta_fresnel(ci:f32,ct:f32,n1:f32,n2:f32)->vec2<f32>{
    let r=vec2((n1*ci-n2*ct)/(n1*ci+n2*ct),(n2*ci-n1*ct)/(n2*ci+n1*ct));
    return vec2(1.0)-r*r;
}
fn delta_connection(a:DeltaFrame,b:DeltaFrame,end:vec3<f32>,eta:f32)->DeltaConnection{
    let invalid=DeltaConnection(false,vec3(0.0),vec3(0.0),vec3(0.0),vec3(0.0),0.0,0.0,0.0);
    if !(a.width>1e-6 && b.width>1e-6 && a.span.y>1e-6 && b.span.y>1e-6 &&
         eta>=1.0 && eta<=3.0 && dot(-a.p,a.normal)>1e-6 && dot(end-b.p,b.normal)>1e-6) {
        return invalid;
    }
    var z=vec4(delta_seed(a,end,0.33333333),delta_seed(b,end,0.66666667));
    var state=delta_state(a,b,end,eta,z);
    for(var iteration=0u;iteration<20u;iteration++){
        let residual=dot(state.grad,state.grad);
        if residual<=3.6e-13 {break;}
        let step=delta_solve(delta_factor(state.h),state.grad);
        if !step.valid {return invalid;}
        var accepted=false;
        var f=1.0;
        for(var attempt=0u;attempt<12u;attempt++){
            let next=z-f*step.x;
            let candidate=delta_state(a,b,end,eta,next);
            if all(candidate.lengths>vec3(1e-6)) && (candidate.loss<=state.loss-1e-4*f*dot(state.grad,step.x) ||
                (candidate.loss<=state.loss+2e-7*state.loss && dot(candidate.grad,candidate.grad)<0.25*residual)) {
                z=next;state=candidate;accepted=true;break;
            }
            f*=0.5;
        }
        if !accepted {break;}
    }
    if !(dot(state.grad,state.grad)<=1.6e-11 && all(state.lengths>vec3(1e-6)) &&
         delta_within(a,z.xy) && delta_within(b,z.zw)) {return invalid;}
    let ci=dot(-state.u,a.normal);
    let cg=dot(-state.v,a.normal);
    let eg=dot(state.v,b.normal);
    let eo=dot(state.w,b.normal);
    if min(min(ci,cg),min(eg,eo))<=1e-6 {return invalid;}
    let receiver=delta_tangent(state.u);
    let source=delta_tangent(state.w);
    var measure:mat2x2<f32>;
    let last_factor=delta_factor(state.h);
    for(var c=0u;c<2u;c++){
        let rhs=vec4(0.0,0.0, delta_project(state.w,state.lengths.z,b.axes[0],source[c]),
                     delta_project(state.w,state.lengths.z,b.axes[1],source[c]));
        let d=delta_solve(last_factor,rhs);
        if !d.valid {return invalid;}
        let offset=a.axes*d.x.xy;
        measure[c]=vec2(dot(receiver[0],offset),dot(receiver[1],offset))/state.lengths.x;
    }
    let jac=abs(determinant(measure));
    if !(jac>1e-14 && jac<1e6){return invalid;}
    let ts=delta_fresnel(ci,cg,1.0,eta);
    let te=delta_fresnel(eg,eo,eta,1.0);
    let i=cross(state.v,a.normal);
    let j=cross(state.v,b.normal);
    let denom=dot(i,i)*dot(j,j);
    let power=select(1.0,clamp(dot(i,j)*dot(i,j)/max(denom,1e-16),0.0,1.0),denom>1e-16);
    return DeltaConnection(true,state.x,state.y,state.u,state.w,state.lengths.y,jac,
        0.5*dot(te,mix(ts.yx,ts,power)));
}
// END PENUMBRA DELTA CONNECTION

// Single transmitted Snell path between the strictly parallel receiver
// and finite source planes. Bounds prove that all segment endpoints and
// interfaces are in the slab's supported transverse footprint.
fn finite_slab_irradiance(p:vec3<f32>, rng:ptr<function,u32>)->vec3<f32> {
    let n=u32(camera.back.w);
    var index=0u;
    if n>1u { index=min(u32(random(rng)*f32(n)),n-1u); }
    let light=studio.lights[index];
    let rect=light.position.w>0.0;
    var e=light.position.xyz;
    if rect {
        let sample_pos=vec2(random(rng),random(rng))*2.0-1.0;
        e+=sample_pos.x*light.u.xyz+sample_pos.y*light.v.xyz;
    }
    let glass=camera.optical[0];
    let thickness=glass.hi.z-glass.lo.z;
    let eta=glass.attenuation_ior.w;
    if !rect {
        // The certified parallel slab makes the plane-pair search exact:
        // both bends are in the projected segment joining the endpoints.
        // A virtual triangle spans the whole bounds without a diagonal seam;
        // the solved points must still lie on the finite physical slab.
        let ext=glass.hi.xy-glass.lo.xy;
        let edge=glass.lo.xy-ext-p.xy;
        let region_u=vec3(5.0*ext.x,0.0,0.0);
        let region_v=vec3(0.0,5.0*ext.y,0.0);
        let a=vec3(edge,glass.lo.z-p.z);
        let b=vec3(edge,glass.hi.z-p.z);
        let path=delta_connection(delta_frame(a,a+region_v,a+region_u),
                                  delta_frame(b,b+region_u,b+region_v),e-p,eta);
        let q0=path.entry.xy+p.xy;
        let q1=path.exit.xy+p.xy;
        if !path.valid || any(q0<=glass.lo.xy) || any(q1<=glass.lo.xy) ||
            any(q0>=glass.hi.xy) || any(q1>=glass.hi.xy) {return vec3(-1.0);}
        let cone=select(1.0,smoothstep(light.v.y,light.v.z,dot(light.u.xyz,-path.w)),light.v.w>0.0);
        let incident=light.v.x*cone*path.geometry*path.u.z*path.transmission;
        return light.rgb.xyz*(f32(n)*incident)*homogeneous_attenuation(glass.attenuation_ior.xyz,path.chord);
    }
    let span=e.z-p.z;
    let air=span-thickness;
    let lateral=e.xy-p.xy;
    let rho=length(lateral);
    var lo=0.0;
    var hi=0.99999994;
    if rho>0.0 {
        for (var j=0u;j<28u;j++) {
            let mid=(lo+hi)*0.5;
            let sg=mid/eta;
            let dx=air*mid/sqrt((1.0-mid)*(1.0+mid))
                +thickness*sg/sqrt((1.0-sg)*(1.0+sg));
            if dx<rho {lo=mid;} else {hi=mid;}
        }
    }
    let s=select(0.0,(lo+hi)*0.5,rho>0.0);
    let c=sqrt((1.0-s)*(1.0+s));
    let sg=s/eta;
    let cg=sqrt((1.0-sg)*(1.0+sg));
    let derivative=air/(c*c*c)+thickness/(eta*cg*cg*cg);
    var area_to_solid=1.0/(derivative*derivative);
    if rho>1.0e-4 {area_to_solid=s/(rho*c*derivative);}
    let rs=(c-eta*cg)/(c+eta*cg);
    let rp=(eta*c-cg)/(eta*c+cg);
    let ts=1.0-rs*rs;
    let tp=1.0-rp*rp;
    let surface_pass=(ts*ts+tp*tp)*0.5;
    let sample_weight=area_to_solid*c*light.position.w;
    return light.rgb.xyz*(f32(n)*sample_weight)*surface_pass*homogeneous_attenuation(glass.attenuation_ior.xyz,thickness/cg);
}

// Compensated continuation is separate from outward orientation. For
// explicitly certified closed opaque carriers, an unresolved determinant
// or a back face must not become an ordinary two-sided opaque bounce.
const BOUND_CONTACT_CARRIERS: bool = false;
// Keep the isolated source-connection solver out of the ordinary tile
// pipeline. Only the certified slab host enables this specialization.
const FINITE_THROUGH_SLAB: bool = false;
const DELTA_MESH_WITNESS: bool = false;

fn delta_mesh_face(index:u32)->Triangle {
    // All callers prove the tagged hit is a valid mesh index first.
    return triangles[index];
}

fn delta_tie_limit(distance:f32)->f32{
    return distance+4.8e-7*max(1.0,distance);
}
fn delta_candidate_limit(best:Hit,end:f32)->f32{
    if best.index==MISS {return end;}
    let inclusive=delta_tie_limit(best.distance);
    if inclusive>=end {return end;}
    // Primitive traversal is half-open. Include the last float in the
    // ambiguity interval without ever including the real leg endpoint.
    return min(end,bitcast<f32>(bitcast<u32>(inclusive)+1u));
}

// Mesh-only witness traversal over the same native BVH. Do not inline the
// general 50-volume/analytic-contact tracer into every leg of the Newton
// witness. Invalid or competing surfaces are not treated as transparent.
fn delta_mesh_trace(o:vec3<f32>,d:vec3<f32>,low:vec3<f32>,end:f32,excluded:u32)->Hit {
    var nearest=Hit(end,MISS,0u);
    var stack:array<u32,32>;stack[0]=0u;var count=1u;
    var competing=FAR;
    var best_owner=0.0;
    var best_plane=0.0;
    var source_owner=0.0;
    var source_plane=0.0;
    if excluded<arrayLength(&triangles) {
        let source=delta_mesh_face(excluded);
        source_owner=source.a.w;
        if source.glass.w>0.0 {source_plane=source.brush.x;}
    }
    while count>0u {
        count--;let ni=stack[count];
        if ni>=arrayLength(&nodes) {return Hit(FAR,MISS,1u);}
        let node=nodes[ni];
        let limit=delta_candidate_limit(nearest,end);
        if !box_hit(node,o,d,limit,true,true){continue;}
        if node.count==0u {
            if count+2u>32u || node.start>=arrayLength(&nodes)-1u {return Hit(FAR,MISS,1u);}
            stack[count] = node.start;
            stack[count+1u] = node.start+1u;
            count += 2u;
            continue;
        }
        let stored=arrayLength(&triangles);
        if node.start>=stored || node.count>stored-node.start {return Hit(FAR,MISS,1u);}
        for(var i=0u;i<node.count;i++){
            let id=node.start+i;
            if id==excluded {continue;}
            let tri=delta_mesh_face(id);
            if source_plane>0.0 && tri.a.w==source_owner && tri.brush.x==source_plane {continue;}
            // Visit close competitors regardless of BVH leaf order. A tie
            // on a shared coplanar glass plane can represent one surface;
            // other unresolved simultaneous events never count as clear.
            let stop=delta_candidate_limit(nearest,end);
            let travel=shell_precise_triangle_distance(tri,o,d,low,stop);
            if !(travel>=0.0 && travel<stop) {continue;}
            // Only the consumed primitive and its proved owned glass
            // plane were excluded above. An unrelated hit at zero
            // cannot be assigned a side, even if a later hit is valid.
            if travel==0.0 {return Hit(0.0,MISS,16u);}
            let plane=select(0.0,tri.brush.x,tri.glass.w>0.0);
            let same=nearest.index!=MISS && best_owner==tri.a.w && best_plane>0.0 && best_plane==plane;
            if travel<nearest.distance {
                // If this becomes a different nearest boundary, the
                // preceding winner is its nearest distinct competitor.
                if !same && nearest.index!=MISS {competing=nearest.distance;}
                nearest=Hit(travel,id,0u);
                best_owner=tri.a.w;
                best_plane=plane;
            } else if !same {
                competing=min(competing,travel);
            }
        }
    }
    // Decide after the final nearest depth is known. A historical
    // near tie can be outside this final interval.
    if nearest.index!=MISS && competing<=delta_tie_limit(nearest.distance) {
        return Hit(nearest.distance,MISS,16u);
    }
    return nearest;
}

fn delta_mesh_anchor(o:vec3<f32>,d:vec3<f32>,low:vec3<f32>, t:Triangle, travel:f32)->ShellPoint {
    return shell_precise_refine_origin(t,o,d,travel,o+d*travel,low,true);
}

fn delta_checked_leg(o:vec3<f32>,low:vec3<f32>,end:vec3<f32>,medium:f32,
                     consumed:u32,expected:u32)->Hit {
    let v=(end-o)-low;
    let dist=length(v);
    if !(dist>1e-5 && dist<1e5){return Hit(FAR,MISS,16u);}
    let tolerance=8e-6*max(1.0,dist);
    let next=delta_mesh_trace(o,v/dist,low,dist+tolerance,consumed);
    if next.error!=0u || next.index!=expected || abs(next.distance-dist)>tolerance || (medium>0.0 && delta_mesh_face(expected).a.w!=medium) {
        return Hit(FAR,MISS,16u);
    }
    return next;
}

fn delta_mesh_visible(receiver:vec3<f32>,source_point:vec3<f32>,path:DeltaConnection,owner:f32,
                      receiver_tri:u32,entry:u32,exit:u32)->bool {
    if !path.valid {return false;}
    let x=receiver+path.entry;
    let y=receiver+path.exit;
    let first=delta_checked_leg(receiver,vec3(0.0),x,0.0,receiver_tri,entry);
    if first.error!=0u {return false;}
    // Re-anchor each witnessed intersection from the live traversed ray;
    // never step through the interface by applying an opaque offset.
    let toward_x=normalize(x-receiver);
    let hit_x=delta_mesh_anchor(receiver,toward_x,vec3(0.0),delta_mesh_face(entry),first.distance);
    let second=delta_checked_leg(hit_x.hi,hit_x.lo,y,owner,entry,exit);
    if second.error!=0u {return false;}
    let toward_y=normalize((y-hit_x.hi)-hit_x.lo);
    let hit_y=delta_mesh_anchor(hit_x.hi,toward_y,hit_x.lo,delta_mesh_face(exit),second.distance);
    let last_leg=(source_point-hit_y.hi)-hit_y.lo;
    let distance=length(last_leg);
    if !(distance>1e-5 && distance<1e5){return false;}
    let last=delta_mesh_trace(hit_y.hi,last_leg/distance,hit_y.lo,distance,exit);
    return last.index==MISS && last.error==0u;
}

fn delta_mesh_pair(origin:vec3<f32>,aim:vec3<f32>,ior:f32,owner:f32,excluded:u32)->vec2<u32> {
    let toward=aim-origin;
    if !(dot(toward,toward)>1e-10) {return vec2(MISS);}
    let d=normalize(toward);
    let first=delta_mesh_trace(origin,d,vec3(0.0),FAR,excluded);
    if first.error!=0u || first.index>=arrayLength(&triangles) {return vec2(MISS);}
    let first_face=delta_mesh_face(first.index);
    if first_face.a.w!=owner || first_face.glass.w<1.0 {return vec2(MISS);}
    let normal=normalize(cross(first_face.b.xyz-first_face.a.xyz,first_face.c.xyz-first_face.a.xyz));
    if dot(d,normal)>=-1e-6 {return vec2(MISS);}
    let b=smooth_interface(d,normal,1.0,ior,1.0);
    if !b.transmitted {return vec2(MISS);}
    let anchor=delta_mesh_anchor(origin,d,vec3(0.0),first_face,first.distance);
    let second=delta_mesh_trace(anchor.hi,b.direction,anchor.lo,FAR,first.index);
    if second.error!=0u || second.index>=arrayLength(&triangles) || second.index==first.index {return vec2(MISS);}
    let second_face=delta_mesh_face(second.index);
    if second_face.a.w!=owner || second_face.glass.w<1.0 {return vec2(MISS);}
    return vec2(first.index,second.index);
}

fn delta_mesh_verify_pair(receiver:vec3<f32>,source:vec3<f32>,ior:f32,owner:f32,
                          receiver_tri:u32,pair:vec2<u32>)->DeltaConnection {
    let invalid=DeltaConnection(false,vec3(0.0),vec3(0.0),vec3(0.0),vec3(0.0),0.0,0.0,0.0);
    if any(pair>=vec2(arrayLength(&triangles))) {return invalid;}
    let entry=pair.x;
    let exit=pair.y;
    let a=delta_mesh_face(entry);
    let z=delta_mesh_face(exit);
    let path=delta_connection(
        delta_frame(a.a.xyz-receiver,a.b.xyz-receiver,a.c.xyz-receiver),
        delta_frame(z.a.xyz-receiver,z.b.xyz-receiver,z.c.xyz-receiver),
        source-receiver,ior);
    if !delta_mesh_visible(receiver,source,path,owner,receiver_tri,entry,exit) {return invalid;}
    return path;
}

// Aim at a bounded low-discrepancy sample of the shell's projected box
// from the light, not a fixed XY plane (which can miss whole sidewalls).
// This only proposes facets; each accepted path still needs the exact same
// Snell solve and three visibility checks as the original witness.
struct DeltaScoutFootprint {
    low: vec2<f32>,
    high: vec2<f32>,
    axes: vec2<u32>,
    center: vec3<f32>,
    valid: bool,
};

fn delta_scout_footprint(lo:vec3<f32>,hi:vec3<f32>,light:vec3<f32>)->DeltaScoutFootprint {
    let center=(lo+hi)*0.5;
    let offset=light-center;
    let outside=max(abs(offset)-(hi-lo)*0.5,vec3(0.0));
    var normal=0u;
    if outside.y>outside.x { normal=1u; }
    if outside.z>outside[normal] { normal=2u; }
    let axes=vec2((normal+1u)%3u,(normal+2u)%3u);
    var result=DeltaScoutFootprint(vec2(FAR),vec2(-FAR),axes,center,outside[normal]>1e-5);
    if !result.valid {return result;}
    for(var i=0u;i<8u;i++){
        let corner=select(lo,hi,(vec3(i)&vec3(1u,2u,4u))!=vec3(0u));
        let ratio=-offset[normal]/(corner[normal]-light[normal]);
        let projected=light+(corner-light)*ratio;
        let uv=vec2(projected[axes.x],projected[axes.y]);
        result.low=min(result.low,uv);
        result.high=max(result.high,uv);
    }
    return result;
}

fn delta_scout_projected(footprint:DeltaScoutFootprint,i:u32)->vec3<f32> {
    let u=fract(vec2(0.5)+f32(i)*vec2(0.754877666,0.569840296));
    let xy=mix(footprint.low,footprint.high,u);
    var aim=footprint.center;
    aim[footprint.axes.x]=xy.x;
    aim[footprint.axes.y]=xy.y;
    return aim;
}

// Opt-in witness only. Between intersection and shade, shadow contains
// accumulated punctual irradiance and a completion bit in w. shadow_origin.xzw
// are the exact small integer shell lower bound, emitter, and candidate cursors. Shade then
// resumes ownership. No receiver result or cursor is shared with another path.
const DELTA_LIGHT_CACHE_ENABLED: bool = false;
const DELTA_SCOUT_STRIDE: u32 = 0u;
const DELTA_SCOUT_PER_ENDPOINT: u32 = 0u;

// PENUMBRA_DELTA_LIGHT_CACHE
fn delta_cached_pair(i:u32)->vec2<u32> {return vec2(MISS);}
fn delta_cache_ready()->bool {return true;}

fn delta_receiver_normal(t:Triangle)->vec3<f32> {
    return normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
}
// Must match the packed triangle lane in core.rs.
const DELTA_RECEIVER_TAG:f32=-2.0;
fn is_delta_receiver(t:Triangle,view:vec3<f32>)->bool {
    return t.nc.w==DELTA_RECEIVER_TAG && dot(delta_receiver_normal(t),view)>0.0;
}

@compute @workgroup_size(64)
fn scout_delta_mesh(@builtin(global_invocation_id) id: vec3<u32>) {
    if !DELTA_MESH_WITNESS || id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x];
    var ray=rays[i];
    let receiver=ray.state.y;
    if ray.shadow.w==1.0 || ray.medium.w!=0.0 || ray.state.w!=0u
        || receiver>=arrayLength(&triangles) {return;}
    let receiver_face=triangles[receiver];
    if !is_delta_receiver(receiver_face,-ray.d.xyz) {return;}
    let receiver_normal=delta_receiver_normal(receiver_face);
    let shell_from=u32(ray.shadow_origin.x);
    let distinct=(camera.optical_upper.w&0x80000000u)!=0u;
    let shell_mask=camera.optical_upper.w&0x7fffffffu;
    let shell=shell_from+firstTrailingBit(shell_mask>>shell_from);
    let glass=camera.optical[shell];
    let light_index=u32(ray.shadow_origin.z);
    let lamp=studio.lights[light_index];
    let last_light=light_index+1u==u32(camera.back.w);
    // Rectangular luminaires are handled by ordinary NEE and by paths
    // whose last scatter was delta. They are never point-like scouts.
    if lamp.position.w>0.0 || !(lamp.v.x>0.0) || !any(lamp.rgb.xyz>vec3(0.0)) {
        ray.shadow_origin=vec4(0.0,0.0,f32(light_index+1u),0.0);
        ray.shadow_segment=vec4(0.0);
        if last_light {ray.shadow.w=1.0;} else {atomicStore(&outgoing.size,1u);}
        rays[i]=ray;return;
    }
    let p=ray.hit.xyz;
    let source=lamp.position.xyz;
    let center=(glass.lo.xyz+glass.hi.xyz)*0.5;
    let span=glass.hi.xy-glass.lo.xy;
    let seeded=glass.planes[0].w==1.0;
    let reserved=1u+u32(seeded);
    let fast_count=9u+reserved;
    let source_box=delta_scout_footprint(glass.lo.xyz,glass.hi.xyz,source);
    let receiver_box=delta_scout_footprint(glass.lo.xyz,glass.hi.xyz,p);
    let from_source=select(0u,DELTA_SCOUT_PER_ENDPOINT,source_box.valid);
    let total=fast_count+from_source+select(0u,DELTA_SCOUT_PER_ENDPOINT,receiver_box.valid);
    let start=u32(ray.shadow_origin.w);
    // The first window uses only live fast seeds until an unresolved
    // receiver requests the optional prepass. Ordinary/solved paths do
    // not have to pay to build a table that they never consult.
    let available=select(fast_count,total,delta_cache_ready());
    let end=min(start+DELTA_SCOUT_STRIDE,available);
    var found=false;
    for(var j=start;j<end;j++){
        let at=max(j,reserved)-reserved;
        let coordinate=vec2(f32(at%3u),f32(at/3u))-vec2(1.0);
        var aim=select(center+vec3(coordinate*span*0.22,0.0),p,j==0u);
        if seeded && j==1u {aim=glass.planes[0].xyz;}
        var pair=vec2(MISS);
        if j<fast_count {
            pair=delta_mesh_pair(source,aim,glass.attenuation_ior.w,glass.lo.w,MISS).yx;
        } else if j<fast_count+from_source {
            if DELTA_LIGHT_CACHE_ENABLED {
                pair=delta_cached_pair(j-fast_count);
            } else {
                aim=delta_scout_projected(source_box,j-fast_count);
                pair=delta_mesh_pair(source,aim,glass.attenuation_ior.w,glass.lo.w,MISS).yx;
            }
        } else {
            aim=delta_scout_projected(receiver_box,j-fast_count-from_source);
            pair=delta_mesh_pair(p,aim,glass.attenuation_ior.w,glass.lo.w,receiver);
        }
        // Facets are packed below 2^24, so their encoded +1 IDs are exact.
        // For fixed endpoints the optical-length functional on these two
        // planar interiors is convex, and strictly so at a non-grazing
        // stationary path. A repeated ordered pair is not another branch.
        let key=vec2<f32>(pair+vec2(1u));
        if distinct && (all(key==ray.shadow_segment.xy) || all(key==ray.shadow_segment.zw)) {continue;}
        let path=delta_mesh_verify_pair(p,source,glass.attenuation_ior.w,glass.lo.w,receiver,pair);
        if !path.valid {continue;}
        let cone=select(1.0,smoothstep(lamp.v.y,lamp.v.z,dot(lamp.u.xyz,-path.w)),lamp.v.w>0.0);
        let receiver_cosine=max(0.0,dot(receiver_normal,path.u));
        // Geometric validity alone is insufficient: a narrower spotlight
        // can illuminate another stationary path but not this one.
        if !(cone>0.0 && receiver_cosine>0.0) {continue;}
        let rgb=lamp.rgb.xyz*(lamp.v.x*cone*path.geometry*receiver_cosine*path.transmission);
        let irradiance=rgb*homogeneous_attenuation(glass.attenuation_ior.xyz,path.chord);
        if !any(irradiance>vec3(0.0)) {continue;}
        if distinct {
            if ray.shadow_segment.x==0.0 {
                ray.shadow_segment=vec4(key,vec2(0.0));
            } else if ray.shadow_segment.z==0.0 {
                ray.shadow_segment=vec4(ray.shadow_segment.xy,key);
            } else {
                // Refuse to export a known-truncated energy sum.
                ray.state.w|=32u;
                rays[i]=ray;
                return;
            }
        }
        ray.shadow=vec4(ray.shadow.xyz+irradiance,0.0);
        if !distinct {found=true;break;}
    }
    if found || end==total {
        ray.shadow_segment=vec4(0.0);
        if shell_mask>>(shell+1u)!=0u {
            ray.shadow_origin=vec4(f32(shell+1u),0.0,f32(light_index),0.0);
        } else {
            ray.shadow_origin=vec4(0.0,0.0,f32(light_index+1u),0.0);
            if last_light {ray.shadow.w=1.0;}
        }
    } else {
        ray.shadow_origin.w=f32(end);
    }
    // During this pre-shade pass the cleared outgoing header is a work
    // flag, not a ray count. The host clears it before normal shading.
    if ray.shadow.w==0.0 {atomicStore(&outgoing.size,1u);}
    rays[i]=ray;
}

@compute @workgroup_size(64)
fn shade(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x];var ray=rays[i];ray.state.z=0u;
    let low=ray.transport_low.xyz;
    ray.shadow_segment=vec4(0.0);
    ray.shadow_origin=vec4(0.0);
    ray.transport_low=vec4(0.0);
    if ray.state.y==EMITTER {
        ray.value=vec4(ray.value.xyz+ray.weight.xyz*ray.shadow.xyz,ray.value.w);
        rays[i]=ray;return;
    }
    if ray.state.y==MISS {
        if ray.medium.w>0.0 {
            // No known exit: absorb only this continuation. Never inject
            // environment radiance or clear an unrelated traversal error.
            if !RESILIENT_OPTICS {ray.state.w|=4u;}
            rays[i]=ray;return;
        }
        if ray.value.w>0.0 || camera.environment.w==0.0 {
            if HDR_ENABLED {
                // Lambert already saw the entire HDR source through NEE; a
                // continuation may still see geometry, but not count escape twice.
                if ray.weight.w>0.0 {ray.value=vec4(ray.value.xyz+ray.weight.xyz*evaluate_hdr(ray.d.xyz),ray.value.w);}
            } else {
                ray.value=vec4(ray.value.xyz+ray.weight.xyz*camera.environment.xyz,ray.value.w);
            }
        }
        rays[i]=ray;return;
    }
    if ray.state.y==IDEAL_ABSORBER {
        if ray.medium.w==0.0 {
            if camera.optical[0].planes[4].w==0.0 {ray.state.w|=16u;}
            if ray.value.w==0.0 {ray.o.w=camera.optical[0].planes[4].x;ray.value.w=1.0;}
        } else if ray.value.w==0.0 {ray.state.w|=16u;}
        // This typed BRDF returns no reflected or emitted energy. Only the
        // certified first opaque event terminates; other interior hits
        // still fail closed below. No fictitious glass-to-air bounce.
        ray.weight=vec4(ray.weight.xyz*homogeneous_attenuation(ray.medium.xyz,ray.hit.w),ray.weight.w);
        rays[i]=ray;return;
    }
    if ray.state.y>=IDEAL_REFLECTOR_BASE && ray.state.y<IDEAL_REFLECTOR_BASE+6u {
        let inside=ray.medium.w>0.0;
        if (inside && ray.value.w==0.0) || (!inside && camera.optical[0].planes[4].w==0.0) || camera.optical[0].planes[0].w<2.0 {
            ray.state.w|=16u;rays[i]=ray;return;
        }
        if ray.value.w==0.0 {ray.o.w=camera.optical[0].planes[4].x;ray.value.w=1.0;}
        let face=ray.state.y-IDEAL_REFLECTOR_BASE;
        let axis=face/2u;
        let high=(face&1u)!=0u;
        var origin=ray.hit.xyz;
        origin[axis]=select(camera.optical[0].planes[0][axis],camera.optical[0].planes[1][axis],high);
        var reflected=ray.d.xyz;
        reflected[axis]=-reflected[axis];
        let incident_ior=select(1.0,camera.optical[0].attenuation_ior.w,inside);
        var returned=vec3(0.0);
        if camera.optical[0].planes[0].w==4.0 {
            var n=vec3(0.0);
            n[axis]=select(-1.0,1.0,high);
            var rng=ray.state.x;
            let draw=rough_contact(n,-ray.d.xyz,incident_ior,&rng);
            ray.state.x=rng;
            if all(draw.weight==vec3(0.0)) {rays[i]=ray;return;}
            reflected=draw.direction;
            returned=draw.weight;
        } else {
            returned=contact_reflectance(abs(reflected[axis]),incident_ior);
        }
        ray.o=vec4(origin,ray.o.w);
        ray.d=vec4(reflected,1.0);
        // Keep the incident dielectric. Beer accounts for this leg and
        // subsequent tracing integrates the separate reflected leg.
        ray.weight=vec4(ray.weight.xyz*homogeneous_attenuation(ray.medium.xyz,ray.hit.w)*returned,ray.weight.w);
        let q=atomicAdd(&outgoing.size,1u);
        if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
        rays[i]=ray;return;
    }
    let analytic_hit=ray.state.y>=GLASS_SIDE_BASE;
    // Do not dereference a reserved hit ID. A certified box uses the uniform;
    // the triangulated compatibility lane is restricted to standalone probes.
    var glass=vec4(0.0);
    var occurrence=0.0;
    var n0=vec3(0.0);
    var glass_face=0u;
    var slot=0u;
    var optics=vec4(0.0);
    var mesh_boundary=false;
    if analytic_hit {
        let optical_hit=ray.state.y-GLASS_SIDE_BASE;
        slot=optical_hit/6u;
        glass_face=optical_hit%6u;
        optics=camera.optical[slot].optics;
        if camera.optical[slot].hi.w>0.0 {
            n0=camera.optical[slot].planes[glass_face].xyz;
        } else {
            n0[glass_face/2u]=select(-1.0,1.0,(glass_face&1u)!=0u);
        }
        glass=camera.optical[slot].attenuation_ior;
        occurrence=camera.optical[slot].lo.w;
    } else {
        let t=triangles[ray.state.y];
        glass=t.glass;
        occurrence=t.a.w;
        if glass.w>0.0 {
            n0=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
            mesh_boundary=t.brush.x>0.0;
            if mesh_boundary && camera.optical_meta.y!=0u {
                // In the opt-in profile there is exactly one certified mesh.
                // Its occurrence still has to match the supplied optical data.
                for (var k=0u;k<camera.optical_meta.x;k++) {
                    if camera.optical[k].lo.w==occurrence && camera.optical[k].hi.w<0.0 {
                        optics=camera.optical[k].optics;
                    }
                }
            }
        }
    }
    let primary_hit=ray.value.w==0.0;
    if primary_hit {ray.o.w=occurrence;}
    ray.value.w=1.0;
    if !analytic_hit && glass.w>=1.0 && triangles[ray.state.y].brush.x<0.0 {
        // Conservative, lossless thin dielectric proxy. Unresolved closed
        // shells no longer own a medium. Each facet is treated as a sheet;
        // it reflects or transmits straight, without bulk absorption or
        // angular refraction. Its direct-light shadow is still opaque.
        let against=select(-n0,n0,dot(ray.d.xyz,n0)<0.0);
        var rng=ray.state.x;
        let f=smooth_interface(ray.d.xyz,against,1.0,glass.w,0.5).reflectance;
        let reflectance=(2.0*f)/(1.0+f);
        let reflects=random(&rng)<reflectance && ray.medium.w==0.0;
        let direction=select(ray.d.xyz,reflect(ray.d.xyz,against),reflects);
        ray.state.x=rng;
        ray.d=vec4(direction,1.0);
        ray.weight=vec4(ray.weight.xyz*homogeneous_attenuation(ray.medium.xyz,ray.hit.w),ray.weight.w);
        ray.o=vec4(ray.hit.xyz+direction*(8.0*EPS),ray.o.w);
        let q=atomicAdd(&outgoing.size,1u);
        if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
        rays[i]=ray;return;
    }
    if glass.w>0.0 {
        let entering=select(dot(ray.d.xyz,n0)<0.0,ray.medium.w==0.0,analytic_hit);
        if (entering && ray.medium.w!=0.0) || (!entering && ray.medium.w!=occurrence) {
            if !RESILIENT_OPTICS {ray.state.w|=8u;}
            rays[i]=ray;return;
        }
        let n=select(-n0,n0,entering);
        let n_glass=select(glass.w,optics[camera_band(i)],optics.x!=optics.z);
        let ni=select(n_glass,1.0,entering);
        let nt=select(1.0,n_glass,entering);
        var w=ray.weight.xyz*homogeneous_attenuation(ray.medium.xyz,ray.hit.w);
        // PENUMBRA_DEFERRED_GLASS_ATTENUATION
        var rng=ray.state.x;
        var direction=vec3(0.0);
        var weight=0.0;
        var crosses=false;
        if optics.w>0.0 {
            let u=random(&rng);
            let v=random(&rng);
            let branch=random(&rng);
            let rough=rough_interface(ray.d.xyz,n,ni,nt,optics.w,vec3(u,v,branch));
            direction=rough.direction;
            weight=rough.weight;
            crosses=rough.crosses;
        } else {
            let polished_glass=smooth_interface(ray.d.xyz,n,ni,nt,random(&rng));
            direction=polished_glass.direction;
            weight=polished_glass.weight;
            crosses=polished_glass.transmitted;
        }
        let incident=ray.d.xyz;
        ray.state.x=rng;
        ray.d=vec4(direction,1.0);
        ray.weight=vec4(w*weight,1.0);
        if analytic_hit && camera.optical[slot].hi.w>0.0 {
            let plane=camera.optical[slot].planes[glass_face];
            let pivot=abs(plane.xyz);
            let xy=select(0u,1u,pivot.y>pivot.x);
            let k=select(xy,2u,pivot.z>pivot[xy]);
            var p=ray.hit.xyz;
            p[k]=0.0;
            p[k]=(plane.w-dot(p,plane.xyz))/plane[k];
            ray.o=vec4(p,ray.o.w);
        } else if analytic_hit {
            var snapped=clamp(ray.hit.xyz,camera.optical[slot].lo.xyz,camera.optical[slot].hi.xyz);
            snapped[glass_face/2u]=select(camera.optical[slot].lo[glass_face/2u],camera.optical[slot].hi[glass_face/2u],(glass_face&1u)!=0u);
            ray.o=vec4(snapped,ray.o.w);
        } else if mesh_boundary {
            // Snap the intersection onto the actual primitive and exclude that
            // primitive for the next crossing. Do not lose absorption distance
            // by nudging the origin an arbitrary amount through the glass.
            let p0=triangles[ray.state.y].a.xyz;
            let abs_n=abs(n0);
            let xy=select(0u,1u,abs_n.y>abs_n.x);
            let k=select(xy,2u,abs_n.z>abs_n[xy]);
            var delta=ray.hit.xyz-p0;
            delta[k]=0.0;
            delta[k]=-dot(delta,n0)/n0[k];
            let contact_slot=curved_contact_slot();
            let contact_shell=contact_slot<50u && camera.optical[contact_slot].lo.w==occurrence;
            var origin=ShellPoint(vec3(0.0),vec3(0.0));
            if contact_shell {
                let travel=precise_curved_parameter(triangles[ray.state.y],ray.o.xyz,incident,low);
                if !(travel.x>=0.0 && abs(travel.x-ray.hit.w)<=3.8e-6*max(1.0,ray.hit.w)) {
                    ray.state.w|=16u;rays[i]=ray;return;
                }
                origin=curved_point(ray.o.xyz,low,incident,travel);
            } else {
                origin=shell_precise_refine_origin(triangles[ray.state.y],ray.o.xyz,incident,ray.hit.w,p0+delta,low,entering);
            }
            // PENUMBRA_DEFERRED_GLASS_ANCHOR
            ray.o=vec4(origin.hi,ray.o.w);
            ray.transport_low=vec4(origin.lo,0.0);
        } else {
            ray.o=vec4(ray.hit.xyz+select(n,-n,crosses)*(8.0*EPS),ray.o.w);
        }
        if crosses {
            ray.medium=select(vec4(0.0),vec4(glass.xyz,occurrence),entering);
        }
        if any(ray.weight.xyz>vec3<f32>(0.0)) {
            let q=atomicAdd(&outgoing.size,1u);
            if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
        }
        rays[i]=ray;return;
    }
    // PENUMBRA_DEFERRED_OPAQUE
    let t=triangles[ray.state.y];
    if ray.medium.w>0.0 {
        let slot=curved_contact_slot();
        if slot>=50u || camera.optical[slot].lo.w!=ray.medium.w ||
            camera.optical[slot].planes[4].x!=t.a.w {
            if !RESILIENT_OPTICS {ray.state.w|=16u;}
            rays[i]=ray;return;
        }
        let model=camera.optical[slot].planes[2];
        let normal=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
        if dot(normal,ray.d.xyz)>=0.0 || t.b.w!=model.w || any(t.glass!=vec4(0.0)) {
            ray.state.w|=16u;rays[i]=ray;return;
        }
        var rng=ray.state.x;
        let uv=vec2(random(&rng),random(&rng));
        let incident=ray.d.xyz;
        let eta=camera.optical[slot].attenuation_ior.w;
        let draw=rough_conductor_draw(normal,-incident,eta,model.w,model.xyz,camera.optical[slot].planes[3].xyz,uv);
        ray.state.x=rng;
        ray.weight=vec4(ray.weight.xyz*homogeneous_attenuation(ray.medium.xyz,ray.hit.w*length(incident))*draw.weight,ray.weight.w);
        if any(draw.weight>vec3(0.0)) {
            let travel=precise_curved_parameter(t,ray.o.xyz,incident,low);
            if !(travel.x>0.0 && abs(travel.x-ray.hit.w)<=3.8e-6*max(1.0,ray.hit.w)) {
                ray.state.w|=16u;rays[i]=ray;return;
            }
            let point=curved_point(ray.o.xyz,low,incident,travel);
            ray.o=vec4(point.hi,ray.o.w);
            ray.transport_low=vec4(point.lo,0.0);
            ray.d=vec4(draw.direction,1.0);
            let q=atomicAdd(&outgoing.size,1u);
            if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
        }
        rays[i]=ray;return;
    }
    if DELTA_MESH_WITNESS && is_delta_receiver(t,-ray.d.xyz) {
        let direct=ray.shadow.xyz;
        ray.value=vec4(ray.value.xyz+ray.weight.xyz*t.color.xyz*(direct/PI),ray.value.w);
        ray.shadow=vec4(0.0);
        // Keep the original punctual-only measuring route terminal. In a
        // mixed source rig, a normal Lambert continuation may also reach
        // rectangular emitters *after* a delta event. Standard direct NEE
        // still checks an opaque visibility segment; the scout deposits
        // only separately verified paths through two glass interfaces.
        var has_panel=false;
        for(var light=0u;light<u32(camera.back.w);light++){
            has_panel=has_panel || studio.lights[light].position.w>0.0;
        }
        if !has_panel {rays[i]=ray;return;}
    }
    if FINITE_THROUGH_SLAB && (camera.optical_meta.y&4u)!=0u {
        // This fixture only evaluates the first transmitted direct path.
        // No opaque bounce or multiply-reflected slab path is counted.
        var direct_rng=hash32(ray.state.x ^ 0x534c4142u);
        let e=finite_slab_irradiance(ray.hit.xyz,&direct_rng);
        if any(e<vec3(0.0)) {ray.state.w|=16u;rays[i]=ray;return;}
        ray.value=vec4(ray.value.xyz+ray.weight.xyz*t.color.xyz*(e/PI),ray.value.w);
        rays[i]=ray;return;
    }
    if t.color.w>0.0 {
        ray.value=vec4(ray.value.xyz+ray.weight.xyz*t.color.xyz*t.color.w,ray.value.w);
        rays[i]=ray;return;
    }
    if BOUND_CONTACT_CARRIERS && t.nc.w!=0.0 &&
       !certified_closed_carrier_front(t.a.xyz,t.b.xyz,t.c.xyz,ray.d.xyz) {
        ray.state.w|=16u;rays[i]=ray;return;
    }
    let unflipped=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
    let back=dot(unflipped,ray.d.xyz)>0.0;
    let ng=select(unflipped,-unflipped,back);
    if t.color.w <= -2.0 {
        if camera.optical[0].planes[0].w<2.0 {ray.state.w|=16u;rays[i]=ray;return;}
        let abs_n=abs(ng);
        let xy=select(0u,1u,abs_n.y>abs_n.x);
        let axis=select(xy,2u,abs_n.z>abs_n[xy]);
        var origin=ray.hit.xyz;
        origin[axis]=t.a[axis];
        var reflected=ray.d.xyz;
        reflected[axis]=-reflected[axis];
        var returned=vec3(0.0);
        if camera.optical[0].planes[0].w==4.0 {
            var rng=ray.state.x;
            let draw=rough_contact(ng,-ray.d.xyz,1.0,&rng);
            ray.state.x=rng;
            if all(draw.weight==vec3(0.0)) {rays[i]=ray;return;}
            reflected=draw.direction;
            returned=draw.weight;
        } else {
            returned=contact_reflectance(abs(reflected[axis]),1.0);
        }
        ray.o=vec4(origin,ray.o.w);
        ray.d=vec4(reflected,1.0);
        ray.weight=vec4(ray.weight.xyz*returned,ray.weight.w);
        let q=atomicAdd(&outgoing.size,1u);
        if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
        rays[i]=ray;return;
    }
    let exterior_contact=curved_contact_slot();
    let on_contact_support=exterior_contact<50u && t.a.w==camera.optical[exterior_contact].planes[4].x;
    var contact_model=vec4(0.0);
    var contact_k=vec3(0.0);
    if on_contact_support {
        contact_model=camera.optical[exterior_contact].planes[2];
        contact_k=camera.optical[exterior_contact].planes[3].xyz;
        if t.b.w!=contact_model.w || any(t.glass!=vec4(0.0)) {
            ray.state.w|=16u;rays[i]=ray;return;
        }
    }
    var n=ng;
    // The certified support uses its native geometric normal in both media.
    var use_normals=!on_contact_support && dot(t.na.xyz,t.na.xyz)>0.0;
    if use_normals {
        let a=t.b.xyz-t.a.xyz;
        let b=t.c.xyz-t.a.xyz;
        let q=ray.hit.xyz-t.a.xyz;
        let plane=cross(a,b);
        let ia=dot(cross(q,b),plane)/dot(plane,plane);
        let ib=dot(cross(a,q),plane)/dot(plane,plane);
        let w=max(vec3(1.0-ia-ib,ia,ib),vec3(0.0));
        let m=t.na.xyz*w.x+t.nb.xyz*w.y+t.nc.xyz*w.z;
        if dot(m,m)>1e-12 {
            let normal=normalize(m);
            let ns=select(normal,-normal,back);
            if dot(ns,-ray.d.xyz)>0.0 && dot(ns,ng)>0.0 { n=ns; }
        }
    }
    let incoming_weight=ray.weight.xyz;
    var ggx=t.b.w;
    let dielectric_f0=t.na.w;
    let opaque_dielectric=dielectric_f0>0.0;
    let authored_mix=t.glass.w<0.0;
    let legacy_metallic=select(0.0,1.0,ggx>0.0 && !opaque_dielectric);
    var metallic=select(legacy_metallic,-t.glass.w,authored_mix);
    var albedo=t.color.xyz;
    let v=-ray.d.xyz;
    // PENUMBRA_TEXTURE_SHADE
    var evaluated_coat=t.glass.xyz;
    var aged=false;
    if AGING_ENABLED {
        let closure=weathered_material(ray.hit.xyz,unflipped,t.a.w,t.nb.w>0.0,albedo,metallic,ggx,evaluated_coat);
        if closure.applied {
            aged=true;
            albedo=closure.color;
            metallic=closure.metallic;
            let roughness=max(0.02,closure.roughness);
            ggx=roughness*roughness;
            evaluated_coat=closure.coat;
        }
    }
    let opaque_coat=t.glass.w==0.0 && evaluated_coat.x>0.0;
    let weather_f0=select(0.04,dielectric_f0,opaque_dielectric);
    // PENUMBRA_FIXTURE_SHADE
    // Authored mixed lobes have their own sampler. Keep the legacy mixed
    // selector's random draw out of that path, even after scalar resolution.
    let mixed_metal=!authored_mix && metallic>0.0 && metallic<1.0;
    // Keep endpoint programs and RNG draws unchanged. The conductor and
    // Lambert terms share the final authored normal and geometry gates.
    if metallic==0.0 && !opaque_dielectric && !aged {ggx=0.0;}
    let ms_blend=select(0.0,smoothstep(0.20,0.30,sqrt(ggx)),t.c.w>0.0);
    var ggx_frame=SurfaceFrame(n,n,n,vec2<f32>(0));
    // Build the microfacet frame AFTER the normal map. The world-space
    // machining U is projected into the perturbed tangent plane so evaluation
    // and both sampling paths use the same local axes.
    if ggx>0.0 {ggx_frame=make_ggx_frame(n,ggx,t.brush,ray.hit.xyz);}
    if ggx==0.0 {ray.weight=vec4(incoming_weight*albedo,1);}
    var to_scene=ray.hit.xyz+ng*(4.0*EPS);
    if on_contact_support {
        // A genuine glass-to-air gap can be smaller than the general
        // opaque offset. Keep this certified support on its own plane;
        // advancing by an epsilon could teleport a ray inside the glass.
        let travel=precise_curved_parameter(t,ray.o.xyz,ray.d.xyz,low);
        if !(travel.x>0.0 && abs(travel.x-ray.hit.w)<=3.8e-6*max(1.0,ray.hit.w)) {
            ray.state.w|=16u;rays[i]=ray;return;
        }
        let point=curved_point(ray.o.xyz,low,ray.d.xyz,travel);
        to_scene=point.hi;
        ray.transport_low=vec4(point.lo,0.0);
    }
    ray.o=vec4(to_scene,ray.o.w);
    ray.shadow_origin=vec4(to_scene,0.0);
    let count=u32(camera.back.w);
    // Until glossy HDRI MIS is qualified, only the Lambert closure owns NEE
    // and excludes an immediate environment escape from its continuation.
    let hdr_lambert_nee=HDR_ENABLED && ggx==0.0 && !authored_mix;
    let analytic=count>0u || any(camera.sun_rgb.xyz>vec3<f32>(0));
    var hdri_rng=hash32(ray.state.x ^ 0x48445249u);
    let sample_map=hdr_lambert_nee && (!analytic || random(&hdri_rng)<0.5);
    let inv_source=select(1.0,2.0,hdr_lambert_nee && analytic);
    if sample_map {
        let pick=sample_hdr(&hdri_rng);
        let c=max(0.0,dot(n,pick.direction));
        if c>0.0 && pick.pdf>0.0 && (!use_normals || dot(ng,pick.direction)>0.0) {
            ray.shadow_segment=vec4(pick.direction,FAR);
            ray.shadow=vec4(ray.weight.xyz*pick.radiance*(inv_source*c/(PI*pick.pdf)),0);
            ray.state.z=1u;
        }
    } else if count>0u {
        // Independent PCG stream; transport dimensions and the legacy branch are unchanged.
        var direct_rng=hash32(ray.state.x ^ 0x4c494748u);
        let draw=random(&direct_rng);
        let pick=choose_studio_light(ray.hit.xyz,to_scene,ray.state.y,count,draw);
        let light=studio.lights[pick.index];
        let area=light.position.w;
        let ab=vec2<f32>(random(&direct_rng),random(&direct_rng))*2.0-1.0;
        var destination=vec4(light.position.xyz+light.u.xyz*ab.x+light.v.xyz*ab.y,1.0);
        if area<=0.0 {destination=vec4(light.position.xyz,1.0);}
        var proposal_weight=0.0;
        var proposal_frame=ggx_frame;
        var glossy_weight=0.0;
        // A narrow coat proposal shares the uniform panel's support. It is
        // sampled only when the mirror direction lands on the chosen panel.
        // Leave the previous pure glossy-conductor lane and its RNG intact.
        if opaque_coat && evaluated_coat.y<=0.0625 {
            proposal_frame=SurfaceFrame(ggx_frame.n,ggx_frame.t,ggx_frame.b,vec2(t.glass.y));
            glossy_weight=t.glass.x*0.5;
        } else if !opaque_dielectric && !mixed_metal && ggx>0.0 && ggx<=0.0625 && t.brush.w==0.0 && ms_blend==0.0 {
            glossy_weight=0.5;
        }
        // The optional glossy proposal is still defined at an unsplit
        // origin. Keep the support on uniform area sampling until the
        // proposal and its density share the same exact endpoint origin.
        if !on_contact_support && glossy_weight>0.0 && light.rgb.w>0.0 && area>0.0 {
            let ideal=reflect(-v,n);
            if dot(ideal,n)>0.0 && hit_analytic_rect(ray.hit.xyz,ideal,light).w>0.0 {
                proposal_weight=glossy_weight;
                if random(&direct_rng)<proposal_weight {
                    let h=ggx_half_normal(proposal_frame,v,vec2(random(&direct_rng),random(&direct_rng)));
                    let l=reflect(-v,h);
                    destination=hit_analytic_rect(ray.hit.xyz,l,light);
                }
            }
        }
        // The visibility traversal starts at the split origin. Form its
        // physical displacement without rounding that origin back to one word.
        let segment=(destination.xyz-to_scene)-ray.transport_low.xyz;
        let delta=select(destination.xyz-ray.hit.xyz,segment,on_contact_support);
        let r2=dot(delta,delta);
        if destination.w>0.0 && r2>64.0*EPS*EPS && any(light.rgb.xyz>vec3<f32>(0)) {
            let omega=delta*inverseSqrt(r2);
            let cs=max(0.0,dot(n,omega));
            var geometry=1.0/r2;
            if area>0.0 {
                let light_normal=normalize(cross(light.u.xyz,light.v.xyz));
                geometry*=area*max(0.0,dot(light_normal,-omega));
            } else {
                // Inverse square at the authored reference distance. Near
                // samples and outside-spot samples contribute exactly zero.
                let cone=select(1.0,smoothstep(light.v.y,light.v.z,dot(light.u.xyz,-omega)),light.v.w>0.0);
                geometry=select(0.0,geometry*light.v.x*cone,r2>=light.u.w);
            }
            if cs>0.0 && geometry>0.0 && (!use_normals || dot(ng,omega)>0.0) {
                if proposal_weight>0.0 {
                    // geometry = 1/p_area. Use 1/((1-w)p_area+w*p_VNDF),
                    // independent of which proposal produced this endpoint.
                    geometry/=mix(1.0,ggx_pdf_iso(proposal_frame,v,omega)*geometry,proposal_weight);
                }
                // Inverse selection PMF. Rectangles are non-geometric emitters
                // sampled only here; no overlap with BRDF sampling of the emitter.
                let end=length(segment);
                if end>2.0*EPS {
                    ray.shadow_segment=vec4(segment/end,end-EPS);
                    if on_contact_support {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*eval_curved_conductor(n,v,omega,1.0,contact_model,contact_k)*(pick.inverse_pmf*geometry),0);
                    } else if authored_mix {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*eval_layered_metallic(ggx_frame,v,omega,albedo,dielectric_f0,metallic,evaluated_coat)*(pick.inverse_pmf*geometry),0);
                    } else if aged {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*evaluate_weathered(ggx_frame,v,omega,albedo,metallic,weather_f0,evaluated_coat,ms_blend)*(pick.inverse_pmf*geometry),0);
                    } else if opaque_coat {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*eval_coated_opaque(ggx_frame,v,omega,albedo,dielectric_f0,t.glass.xyz,ms_blend)*(pick.inverse_pmf*geometry),0);
                    } else if opaque_dielectric {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*eval_opaque_dielectric(ggx_frame,v,omega,albedo,dielectric_f0)*(pick.inverse_pmf*geometry),0);
                    } else if mixed_metal {
                        let diffuse=albedo*(cs/PI);
                        let specular=eval_conductor(ggx_frame,v,omega,albedo)+ggx_multiple(ggx_frame,v,omega,albedo,ms_blend);
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*mix(diffuse,specular,metallic)*(pick.inverse_pmf*geometry),0);
                    } else if ggx>0.0 {
                        ray.shadow=vec4(incoming_weight*light.rgb.xyz*(eval_conductor(ggx_frame,v,omega,albedo)+ggx_multiple(ggx_frame,v,omega,albedo,ms_blend))*(pick.inverse_pmf*geometry),0);
                    } else {
                        ray.shadow=vec4(ray.weight.xyz*light.rgb.xyz*(pick.inverse_pmf*geometry*cs/PI),0);
                    }
                    ray.state.z=1u;
                }
            }
        }
    } else {
        let cos_sun=max(0.0,dot(n,camera.sun.xyz));
        if cos_sun>0.0 && (!use_normals || dot(ng,camera.sun.xyz)>0.0) && any(camera.sun_rgb.xyz>vec3<f32>(0)) {
            ray.shadow_segment=vec4(camera.sun.xyz,FAR);
            if on_contact_support {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*eval_curved_conductor(n,v,camera.sun.xyz,1.0,contact_model,contact_k),0);
            } else if authored_mix {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*eval_layered_metallic(ggx_frame,v,camera.sun.xyz,albedo,dielectric_f0,metallic,evaluated_coat),0);
            } else if aged {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*evaluate_weathered(ggx_frame,v,camera.sun.xyz,albedo,metallic,weather_f0,evaluated_coat,ms_blend),0);
            } else if opaque_coat {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*eval_coated_opaque(ggx_frame,v,camera.sun.xyz,albedo,dielectric_f0,t.glass.xyz,ms_blend),0);
            } else if opaque_dielectric {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*eval_opaque_dielectric(ggx_frame,v,camera.sun.xyz,albedo,dielectric_f0),0);
            } else if mixed_metal {
                let diffuse=albedo*(cos_sun/PI);
                let specular=eval_conductor(ggx_frame,v,camera.sun.xyz,albedo)+ggx_multiple(ggx_frame,v,camera.sun.xyz,albedo,ms_blend);
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*mix(diffuse,specular,metallic),0);
            } else if ggx>0.0 {
                ray.shadow=vec4(incoming_weight*camera.sun_rgb.xyz*(eval_conductor(ggx_frame,v,camera.sun.xyz,albedo)+ggx_multiple(ggx_frame,v,camera.sun.xyz,albedo,ms_blend)),0);
            } else {
                ray.shadow=vec4(ray.weight.xyz*camera.sun_rgb.xyz*(cos_sun/PI),0);
            }
            ray.state.z=1u;
        }
    }
    if hdr_lambert_nee && !sample_map && ray.state.z==1u {ray.shadow=vec4(ray.shadow.xyz*inv_source,0);}
    var rng=ray.state.x;
    var sample_conductor=select(ggx>0.0,metallic==1.0,aged);
    if mixed_metal {
        // Sample the weighted sum by selecting a closure with its own weight
        // as probability. The selected closure's coefficient cancels its
        // selection PDF; its internal directional PDF remains unchanged.
        sample_conductor=random(&rng)<metallic;
    }
    if on_contact_support {
        let uv=vec2(random(&rng),random(&rng));
        let draw=rough_conductor_draw(n,v,1.0,contact_model.w,contact_model.xyz,contact_k,uv);
        ray.d=vec4(draw.direction,0.0);
        ray.weight=vec4(incoming_weight*draw.weight,1.0);
    } else if authored_mix {
        let draw=sample_layered_metallic(ggx_frame,v,albedo,dielectric_f0,metallic,evaluated_coat,&rng);
        ray.d=vec4(draw.direction,0.0);
        ray.weight=vec4(incoming_weight*draw.weight,1.0);
    } else if aged {
        let draw=sample_weathered(ggx_frame,v,albedo,sample_conductor,weather_f0,evaluated_coat,ms_blend,&rng);
        ray.d=vec4(draw.direction,0.0);
        ray.weight=vec4(incoming_weight*draw.weight,1.0);
    } else if opaque_coat {
        let draw=sample_coated_opaque(ggx_frame,v,albedo,dielectric_f0,t.glass.xyz,ms_blend,&rng);
        ray.d=vec4(draw.direction,0.0);
        ray.weight=vec4(incoming_weight*draw.weight,1.0);
    } else if opaque_dielectric {
        let draw=sample_opaque_dielectric(ggx_frame,v,albedo,dielectric_f0,&rng);
        ray.d=vec4(draw.direction,0.0);
        ray.weight=vec4(incoming_weight*draw.weight,1.0);
    } else if sample_conductor {
        if ms_blend>0.0 {
            let ev=ggx_energy(sqrt(ggx),max(0.0,dot(n,v))).x;
            let p=ms_blend*clamp(1.0-ev,0.03,0.80);
            var l=vec3<f32>(0.0);
            if random(&rng)<p {
                l=cosine_direction(n,&rng);
            } else {
                let h=ggx_half_normal(ggx_frame,v,vec2(random(&rng),random(&rng)));
                l=reflect(-v,h);
            }
            let nl=max(0.0,dot(n,l));
            let pdf=mix(ggx_pdf_iso(ggx_frame,v,l),nl/PI,p);
            var weight=vec3<f32>(0.0);
            if pdf>0.0 {
                weight=(eval_conductor(ggx_frame,v,l,albedo)+ggx_multiple(ggx_frame,v,l,albedo,ms_blend))/pdf;
            }
            ray.d=vec4(l,0);
            ray.weight=vec4(incoming_weight*weight,1);
        } else {
            let h=ggx_half_normal(ggx_frame,v,vec2(random(&rng),random(&rng)));
            let l=reflect(-v,h);
            let nl=clamp(dot(n,l),0.0,1.0);
            // PDFs cancel analytically: f*cos/(D*G1(v)/(4*nv)) = F*G1(l).
            // Samples below the geometric horizon contribute zero, without resampling.
            ray.d=vec4(l,0);
            let g1=select(0.0,2.0*nl/(nl+anisotropic_smith_root(ggx_frame,l)),nl>0.0);
            ray.weight=vec4(incoming_weight*schlick(albedo,dot(v,h))*g1,1);
        }
    } else {
        if mixed_metal {ray.weight=vec4(incoming_weight*albedo,1);}
        ray.d=vec4(cosine_direction(n,&rng),0);
    }
    if hdr_lambert_nee {ray.weight.w=0.0;}
    ray.state.x=rng;
    if (!use_normals || dot(ng,ray.d.xyz)>0.0) && any(ray.weight.xyz>vec3<f32>(0)) {
        let q=atomicAdd(&outgoing.size,1u);
        if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}
    }
    rays[i]=ray;
}
struct ShadowVisibility { transmission: vec3<f32>, error: u32 };
fn straight_shadow_visibility(origin:vec3<f32>, d:vec3<f32>, limit:f32, source:u32) -> ShadowVisibility {
    let blocked=ShadowVisibility(vec3<f32>(0.0),0u);
    var result=vec3<f32>(1.0);
    var o=origin;
    var remaining=limit;
    var medium=0.0;
    var excluded=source;
    // The branch is nonphysical by design: fixed ray, external-angle
    // reciprocal interface Fresnel, unshifted Beer chords, no extra RNG.
    for (var cross_index=0u; cross_index<=100u; cross_index++) {
        let h=trace(o,d,remaining,false,medium,excluded,vec3(0.0));
        if h.error!=0u {return ShadowVisibility(vec3<f32>(0.0),h.error);}
        if h.index==MISS {
            if medium!=0.0 {return blocked;}
            return ShadowVisibility(result,0u);
        }
        if cross_index==100u || h.index>=arrayLength(&triangles) {return blocked;}
        let t=triangles[h.index];
        if t.glass.w<1.0 || t.brush.x<=0.0 {return blocked;}
        var marked=false;
        for(var slot=0u;slot<camera.optical_meta.x;slot++) {
            if camera.optical[slot].lo.w==t.a.w {
                let word=select(camera.optical_meta.w,camera.optical_upper.x,slot>=32u);
                marked=(word & (1u<<(slot%32u)))!=0u;
            }
        }
        if !marked {return blocked;}
        let face=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
        let orientation=dot(face,d);
        let entering=orientation<0.0;
        if abs(orientation)<=1e-7 || (entering && medium!=0.0) ||
            (!entering && medium!=t.a.w) {return blocked;}
        let against=select(-face,face,entering);
        result*=1.0-smooth_interface(d,against,1.0,t.glass.w,0.5).reflectance;
        if entering {
            medium=t.a.w;
        } else {
            result*=homogeneous_attenuation(t.glass.xyz,h.distance);
            medium=0.0;
        }
        if !any(result>vec3<f32>(0.0)) {return blocked;}
        // No arbitrary offset, so a thin but valid chord remains measurable.
        // trace already suppresses only the last plane within this shell.
        o+=d*h.distance;
        remaining-=h.distance;
        excluded=h.index;
    }
    return blocked;
}

@compute @workgroup_size(64)
fn shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x];var ray=rays[i];
    if ray.state.z==0u {return;}
    // Only opaque shade schedules a shadow ray. The same source
    // triangle cannot occlude its outward segment, but any other
    // triangle (even on the same captured body) still can.
    if (camera.optical_meta.w|camera.optical_upper.x)!=0u {
        let visibility=straight_shadow_visibility(ray.shadow_origin.xyz,ray.shadow_segment.xyz,ray.shadow_segment.w,ray.state.y);
        ray.state.w|=visibility.error;
        ray.value=vec4(ray.value.xyz+ray.shadow.xyz*visibility.transmission,ray.value.w);
    } else {
        var low=vec3(0.0);
        let contact=curved_contact_slot();
        if contact<50u && ray.state.y<arrayLength(&triangles) &&
            triangles[ray.state.y].a.w==camera.optical[contact].planes[4].x {
            low=ray.transport_low.xyz;
        }
        let h=trace(ray.shadow_origin.xyz,ray.shadow_segment.xyz,ray.shadow_segment.w,true,0.0,ray.state.y,low);ray.state.w|=h.error;
        if h.index==MISS && h.error==0u {ray.value=vec4(ray.value.xyz+ray.shadow.xyz,ray.value.w);}
    }
    rays[i]=ray;
}
@compute @workgroup_size(64)
fn accumulate(@builtin(global_invocation_id) id: vec3<u32>) {
    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}
    let ray=rays[i];
    if any(film[i]<vec4<f32>(0)) {return;}
    if ray.state.w!=0u {film[i]=vec4(-f32(ray.state.w),ray.o.xyz);return;}
    film[i]+=vec4(ray.value.xyz,select(1.0,ray.value.w,camera.environment.w>0.0));
    if camera.sun.w>0.0 && ray.o.w==camera.sun.w && ray.value.w>0.0 {
        film[camera.dims.x*camera.dims.y+i]+=vec4<f32>(1.0,0.0,0.0,0.0);
    }
}
