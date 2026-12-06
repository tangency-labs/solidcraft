// A self-contained Cartesian forward count. The double-precision inverse
// branch integration lives in refractive_fold_reference.py.
const IOR: f32 = 1.52;
const SOURCE_COUNT: u32 = 24u;
const ANGULAR_COUNT: u32 = 8192u;
const PIXELS: u32 = 73u;
const FOV: f32 = 0.85;
struct RayReply { bin: u32, power: f32 }
@group(0) @binding(0) var<storage, read_write> rays: array<RayReply>;

fn dielectric_power(c: f32, t: f32, ni: f32, nt: f32) -> vec2f {
    let s = (ni*c-nt*t)/(ni*c+nt*t);
    let p = (nt*c-ni*t)/(nt*c+ni*t);
    let amp = vec2f(s,p);
    return 1.0 - amp*amp;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= SOURCE_COUNT*ANGULAR_COUNT { return; }
    let source = vec2f(-0.16 + 0.32*(f32(id.x/ANGULAR_COUNT)+0.5)/f32(SOURCE_COUNT),3.0);
    let center = -normalize(source);
    let across = vec2f(-center.y,center.x);
    let b = -0.95 + 1.9*(f32(id.x%ANGULAR_COUNT)+0.5)/f32(ANGULAR_COUNT);
    let deviation = b / length(source);
    let d = sqrt(1.0-deviation*deviation)*center + deviation*across;
    let projection = dot(source,d);
    let discriminant = projection*projection - (dot(source,source)-1.0);
    let p = source + (-projection-sqrt(discriminant))*d;
    let into = refract(d,p,1.0/IOR);
    let chord = -2.0*dot(p,into);
    let q = p+chord*into;
    let out = refract(into,-q,IOR);
    let pair = dielectric_power(-dot(d,p),-dot(into,p),1.0,IOR)
             * dielectric_power(dot(into,q),dot(out,q),IOR,1.0);
    let power = (pair.x + pair.y)*0.5*exp(-0.20*chord);
    if discriminant <= 0.0 || !(chord>0.0) || !(out.y<0.0) {
        rays[id.x] = RayReply(PIXELS+2u,0.0);
        return;
    }
    let masked_x = q.x+(-1.22-q.y)*out.x/out.y;
    let screen_x = q.x+(-1.55-q.y)*out.x/out.y;
    var bin = PIXELS+1u;
    if masked_x >= 0.18 && masked_x <= 0.24 {
        bin = PIXELS;
    } else if screen_x >= -FOV && screen_x < FOV {
        bin = min(PIXELS-1u, u32((screen_x+FOV)/(2.0*FOV)*f32(PIXELS)));
    }
    rays[id.x] = RayReply(bin,power);
}
