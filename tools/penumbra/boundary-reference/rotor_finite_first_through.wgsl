// Qualification only; the runner prepends verbatim production declarations
// and compensated shell, smooth interface and Beer routines.
struct RotorRay { origin: vec4<f32>, direction: vec4<f32> };
struct RotorRecord { path: vec4<f32>, landing: vec4<f32>, outgoing: vec4<f32>, internal: vec4<f32> };
struct RotorHit { t: f32, index: u32 };
@group(0) @binding(0) var<storage, read> rotor_faces: array<Triangle>;
@group(0) @binding(1) var<storage, read> rotor_rays: array<RotorRay>;
@group(0) @binding(2) var<storage, read_write> rotor_results: array<RotorRecord>;
const NONE: u32 = 0xffffffffu;
fn horizon(p: ShellPoint, d: vec3<f32>) -> f32 {
    if d.y <= 0.0 { return 1e20; }
    let distance = ((SCREEN_Y-p.hi.y)-p.lo.y)/d.y;
    return select(1e20,distance,distance>0.0);
}
// A virtual source-side detector observes only the outgoing reflected
// branch. It never gives a hit bound to the incoming light transport.
fn receiver_horizon(p: ShellPoint, d: vec3<f32>) -> f32 {
    if !ROTOR_RETURN_SCREEN { return horizon(p,d); }
    if d.y >= 0.0 { return 1e20; }
    let distance = ((ROTOR_RETURN_Y-p.hi.y)-p.lo.y)/d.y;
    return select(1e20,distance,distance>0.0);
}
fn rotor_nearest(o: ShellPoint,d: vec3<f32>,end: f32,source: u32) -> RotorHit {
    var hit=RotorHit(end,NONE);
    for (var k=0u;k<arrayLength(&rotor_faces);k++) {
        // After the owned entry/exit this is a single straight segment.
        // A non-coplanar ray cannot re-hit the same triangle again; this
        // does not grant permission to discard any *other* candidate.
        if k==source { continue; }
        let t=shell_precise_triangle_distance(rotor_faces[k],o.hi,d,o.lo,hit.t);
        if t < hit.t { hit=RotorHit(t,k); }
    }
    return hit;
}
fn normal(t: Triangle) -> vec3<f32> {
    return normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
}
fn at(p: ShellPoint,d: vec3<f32>,t: f32) -> vec3<f32> {
    return p.hi+(p.lo+d*t);
}
fn inside_screen(v: vec3<f32>) -> bool {
    return v.x>=SCREEN_X0 && v.x<SCREEN_X1 && v.z>=SCREEN_Z0 && v.z<SCREEN_Z1;
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&rotor_rays) { return; }
    let input=rotor_rays[id.x];
    let o=ShellPoint(input.origin.xyz,vec3(0.0));
    let d=input.direction.xyz;
    let receiver=horizon(o,d);
    let first=rotor_nearest(o,d,receiver,NONE);
    var result=RotorRecord(vec4(0.0,-1.0,-1.0,0.0),vec4(0.0),vec4(0.0),vec4(-1.0,0.0,0.0,0.0));
    if first.index==NONE {
        let light=at(o,d,receiver);
        result.landing=vec4(light,select(0.0,1.0,inside_screen(light)));
        rotor_results[id.x]=result;return;
    }
    result.path=vec4(1.0,f32(first.index),-1.0,first.t);
    let enter_face=rotor_faces[first.index];
    let ni=normal(enter_face);
    if dot(d,ni)>=0.0 { rotor_results[id.x]=result;return; }
    let entry=smooth_interface(d,ni,1.0,ROTOR_IOR,1.0);
    if !entry.transmitted { rotor_results[id.x]=result;return; }
    let inside=shell_precise_refine_origin(enter_face,o.hi,d,first.t,at(o,d,first.t),o.lo);
    let second=rotor_nearest(inside,entry.direction,horizon(inside,entry.direction),first.index);
    result.path.x=2.0;
    if second.index==NONE { rotor_results[id.x]=result;return; }
    let exit_face=rotor_faces[second.index];
    let no=normal(exit_face);
    result.path.z=f32(second.index);
    if dot(entry.direction,no)<=0.0 { rotor_results[id.x]=result;return; }
    var path_length=second.t;
    var reflect_fraction=1.0;
    var exit_face_index=second.index;
    var inside_dir=entry.direction;
    var exit_normal=no;
    var outside=shell_precise_refine_origin(exit_face,inside.hi,entry.direction,second.t,
        at(inside,entry.direction,second.t),inside.lo);
    if ROTOR_REFLECT {
        // Explicit forced reflection of the second interface, including TIR.
        // Energy uses physical Fresnel; this is not a stochastic branch draw.
        let turn=smooth_interface(entry.direction,-no,ROTOR_IOR,1.0,0.0);
        result.internal.z=turn.reflectance;
        result.outgoing.w=second.t;
        if turn.transmitted { rotor_results[id.x]=result;return; }
        reflect_fraction=turn.reflectance;
        let third=rotor_nearest(outside,turn.direction,horizon(outside,turn.direction),second.index);
        if third.index==NONE { rotor_results[id.x]=result;return; }
        result.internal=vec4(f32(third.index),third.t,reflect_fraction,0.0);
        let final_face=rotor_faces[third.index];
        exit_normal=normal(final_face);
        if dot(turn.direction,exit_normal)<=0.0 { rotor_results[id.x]=result;return; }
        path_length+=third.t;
        exit_face_index=third.index;
        inside_dir=turn.direction;
        outside=shell_precise_refine_origin(final_face,outside.hi,inside_dir,third.t,
            at(outside,inside_dir,third.t),outside.lo);
    }
    let exit=smooth_interface(inside_dir,-exit_normal,ROTOR_IOR,1.0,1.0);
    result.outgoing=vec4(exit.direction,second.t);
    result.path.x=3.0;
    if !exit.transmitted { rotor_results[id.x]=result;return; }
    result.path.x=4.0;
    let end=receiver_horizon(outside,exit.direction);
    if end>=1e20 { rotor_results[id.x]=result;return; }
    let next=rotor_nearest(outside,exit.direction,end,exit_face_index);
    if next.index!=NONE { result.path.x=6.0;rotor_results[id.x]=result;return; }
    let landing=at(outside,exit.direction,end);
    if inside_screen(landing) {
        result.path.x=5.0;
        // A photon-flux branch weight has no radiance eta^2 factor.
        let flux=(1.0-entry.reflectance)*reflect_fraction*(1.0-exit.reflectance)*
            homogeneous_attenuation(vec3(ROTOR_SIGMA),path_length).x;
        result.landing=vec4(landing,flux);
    }
    rotor_results[id.x]=result;
}

// The bounded witness grid is produced on the device, with one lane per
// receiver bin, two separate emitters, and deterministic ray-index order.
// This is an isolated qualification, not an unbounded production splat.
const BIN_SIDE: u32 = 16u;
@group(0) @binding(3) var<storage, read_write> rotor_bins: array<vec4<f32>>;
@compute @workgroup_size(64)
fn deposits(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= BIN_SIDE*BIN_SIDE { return; }
    var bin = vec4<f32>(0.0);
    for (var k=0u; k<arrayLength(&rotor_rays); k++) {
        let rec=rotor_results[k];
        if rec.path.x!=5.0 || !inside_screen(rec.landing.xyz) { continue; }
        let iu=u32((rec.landing.x-SCREEN_X0)/(SCREEN_X1-SCREEN_X0)*f32(BIN_SIDE));
        let iv=u32((rec.landing.z-SCREEN_Z0)/(SCREEN_Z1-SCREEN_Z0)*f32(BIN_SIDE));
        if iu>=BIN_SIDE || iv>=BIN_SIDE || iu+iv*BIN_SIDE!=id.x { continue; }
        let ray=rotor_rays[k];
        let watts=ray.direction.w*rec.landing.w;
        if ray.origin.w==0.0 {
            bin.x+=watts; bin.z+=1.0;
        } else if ray.origin.w==1.0 {
            bin.y+=watts; bin.w+=1.0;
        }
    }
    rotor_bins[id.x]=bin;
}
