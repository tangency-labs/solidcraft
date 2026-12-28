//! Isolated directional-light shadow oracle; no caustics or app registration.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
fn h32(i: u32) -> u32 {
    let a = (i ^ (i >> 16)).wrapping_mul(0x7feb352d);
    let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    b ^ (b >> 16)
}
fn jitter(seed: u32, pixel: u32, index: u32, axis: usize) -> f32 {
    let (mut d, mut bits, mut gray) = (0x80000000u32, 0u32, index ^ (index >> 1));
    while gray > 0 {
        if gray & 1 != 0 {
            bits ^= d;
        }
        gray >>= 1;
        d = if axis == 0 { d >> 1 } else { d ^ (d >> 1) };
    }
    let base = (0..4).fold(h32(seed ^ 0x534f424f) ^ pixel, |k, _| h32(k));
    let key = h32(base ^ if axis == 0 { 0x585f4158 } else { 0x595f4158 });
    let (mut prefix, mut shuffled) = (0u32, 0u32);
    for step in 0..23u32 {
        let digit = (bits >> (31 - step)) & 1;
        let hop = (step + 1).wrapping_mul(0x9e3779b9);
        let toggle = h32(key ^ h32(prefix ^ hop)) & 1;
        shuffled = (shuffled << 1) | (digit ^ toggle);
        prefix = (prefix << 1) | digit;
    }
    (2 * shuffled + 1) as f32 / 16777216.0
}
fn q(v: Vec3) -> Vec3 {
    Vec3::new(v.x as f32 as f64, v.y as f32 as f64, v.z as f32 as f64)
}
fn arr(v: Vec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}
fn v(p: [f32; 3]) -> Vec3 {
    Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}
fn add(mesh: &mut Mesh, tri: [Vec3; 3]) {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalized().unwrap();
    let i = mesh.positions.len() as u32;
    mesh.positions.extend(tri);
    mesh.normals.extend([n; 3]);
    mesh.triangles.push([i, i + 1, i + 2]);
    mesh.tri_face.push(0);
}
fn floor(col: [u8; 3], x: f64, y: f64, z: f64, e: f64) -> ProductMesh {
    let mut m = Mesh::default();
    let [a, b, c, d] = [[x - e, y - e, z], [x + e, y - e, z], [x + e, y + e, z], [x - e, y + e, z]].map(|p| Vec3::new(p[0], p[1], p[2]));
    add(&mut m, [a, b, c]);
    add(&mut m, [a, c, d]);
    ProductMesh { name: "receiver".into(), mesh: Arc::new(m), color: col, opacity: 1.0, transmission: None, surface: None, faces: Vec::new() }
}
fn cube(b: [[f64; 3]; 2], ior: f64, a: [f64; 3], on: bool) -> Result<ProductMesh, Box<dyn Error>> {
    let [[x, y, z], [xx, yy, zz]] = b;
    let ps =
        [[x, y, z], [xx, y, z], [xx, yy, z], [x, yy, z], [x, y, zz], [xx, y, zz], [xx, yy, zz], [x, yy, zz]].map(|p| Vec3::new(p[0], p[1], p[2]));
    let mut m = Mesh::default();
    for f in [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]] {
        let [a, b, c] = f.map(|i| ps[i]);
        let [ab, bc, ca] = [(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5];
        for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
            add(&mut m, t);
        }
    }
    let optics = Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?.with_shadow_transmission(on);
    Ok(ProductMesh {
        name: "closed 48-triangle cuboid".into(),
        mesh: Arc::new(m),
        color: [255; 3],
        opacity: 1.,
        transmission: Some(optics),
        surface: Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?),
        faces: Vec::new(),
    })
}
fn scene(meshes: Vec<ProductMesh>) -> ProductScene {
    let bounds = meshes.iter().fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    ProductScene { bounds, meshes }
}
fn capture(host: &ImageHost, ser: u64, s: ProductScene, r: &ImageRequest, p: JobOptions, out: &Path, tag: &str) -> Result<(), Box<dyn Error>> {
    let check = host.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = host.submit_prepared(JobId { session: 1, serial: ser, generation: 1 }, 1, check)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{} {:?}", tag, st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{tag}.exr")), frame.linear_exr().ok_or("no raw film")?)?;
    fs::write(out.join(format!("{tag}.png")), frame.png())?;
    Ok(())
}
const B: [[[f64; 3]; 2]; 2] = [[[8., -7., 30.], [17., 7., 34.]], [[14., -6., 50.], [26., 6., 57.]]];
const SIG: [[f64; 3]; 2] = [[0.015, 0.06, 0.14], [0.12, 0.05, 0.01]];
const LG: [f64; 3] = [0.35, 0.0, 0.93674969976];
fn slab(o: [f64; 3], d: [f64; 3], b: [[f64; 3]; 2]) -> Option<(f64, f64, usize, usize)> {
    let (mut lo, mut hi, mut a, mut z) = (0., f64::INFINITY, 0, 0);
    for k in 0..3 {
        if d[k].abs() < 1e-14 {
            if o[k] < b[0][k] || o[k] > b[1][k] {
                return None;
            }
            continue;
        }
        let p = (b[0][k] - o[k]) / d[k];
        let q = (b[1][k] - o[k]) / d[k];
        if p.min(q) > lo {
            lo = p.min(q);
            a = k;
        }
        if p.max(q) < hi {
            hi = p.max(q);
            z = k;
        }
    }
    (hi > lo).then_some((lo, hi, a, z))
}
fn fresnel(c: f64, n: f64) -> f64 {
    let t = (1. - (1. - c * c) / (n * n)).sqrt();
    let a = (c - n * t) / (c + n * t);
    let b = (n * c - t) / (n * c + t);
    0.5 * (a * a + b * b)
}
fn basis(r: &ImageRequest) -> (Vec3, [f32; 3], [f32; 3], [f32; 3]) {
    let (x, y, z) = r.camera.basis();
    let f = (r.camera.fov * 0.5).tan();
    (q(r.camera.eye()), arr(x * (f * r.width as f64 / r.height as f64)), arr(y * f), arr(z))
}
fn oracle(r: &ImageRequest, ior: [f64; 2], ext: [[f64; 3]; 2], on: [bool; 2], obstacle: bool, seed: u32) -> Value {
    let (eye, rx, uy, bz) = basis(r);
    let dir = q(Vec3::new(LG[0], LG[1], LG[2]).normalized().unwrap());
    let light = [dir.x, dir.y, dir.z];
    let direct = dir.z * 3. / std::f64::consts::PI;
    let mut checks = Vec::new();
    let mut two = 0;
    let mut sides = 0;
    let mut blocked = 0;
    let mut region = 0;
    for y in 0..r.height {
        for x in 0..r.width {
            let mut f = [0.; 3];
            let mut ok = true;
            for i in 0..8 {
                let at = y * r.width + x;
                let uf = (x as f32 + jitter(seed, at, i, 0)) / r.width as f32 * 2. - 1.;
                let vf = 1. - (y as f32 + jitter(seed, at, i, 1)) / r.height as f32 * 2.;
                let d = v(std::array::from_fn(|k| rx[k] * uf + uy[k] * vf - bz[k])).normalized().unwrap();
                if d.z >= 0. {
                    ok = false;
                    break;
                }
                let p = eye + d * (-eye.z / d.z);
                if p.x.abs() >= 15. || p.y.abs() >= 15. {
                    ok = false;
                    break;
                }
                let mut rgb = [direct; 3];
                let mut hit = 0;
                for k in 0..2 {
                    if let Some((a, z, ia, iz)) = slab([p.x, p.y, 0.], light, B[k]) {
                        if z - a < 1e-3 {
                            ok = false;
                            break;
                        }
                        sides += usize::from(ia != 2 || iz != 2);
                        hit += 1;
                        if !on[k] {
                            rgb = [0.; 3];
                            continue;
                        }
                        for c in 0..3 {
                            rgb[c] *=
                                ((1. - fresnel(light[ia].abs(), ior[k])) * (1. - fresnel(light[iz].abs(), ior[k]))) * (-ext[k][c] * (z - a)).exp();
                        }
                    }
                }
                if obstacle {
                    let t = 43. / light[2];
                    if (p.x + t * light[0] - 16.).abs() < 1.25 && p.y.abs() < 1.25 {
                        rgb = [0.; 3];
                        blocked += 1;
                    }
                }
                region += usize::from(hit > 0);
                two += usize::from(hit == 2);
                for k in 0..3 {
                    f[k] += rgb[k] / 8.;
                }
            }
            if ok {
                checks.push(json!([x, y, f]));
            }
        }
    }
    json!({"checkpoints":checks,"two_shell_samples":two,"side_interface_samples":sides,"opaque_blocked_samples":blocked,"hit_samples":region})
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    let out = Path::new(args.get(1).ok_or("output folder")?);
    fs::create_dir(out)?;
    let host = wavefront::straight_shadow_compatibility_benchmark_host()?;
    let old = wavefront::host()?;
    let r: ImageRequest = serde_json::from_value(json!({"width":77,"height":63,"transparent_background":false,
       "background":[0,0,0],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.35,"distance":55.0,"fov":0.18}}))?;
    let seed = 37;
    let p: JobOptions = serde_json::from_value(json!({"samples":8,"max_depth":3,"seed":seed,"linear_exr":true,
       "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":LG,"color":[1,1,1],"intensity":3.0}]}}))?;
    let rectangle: JobOptions = serde_json::from_value(json!({"samples":8,"max_depth":3,"seed":seed,"linear_exr":true,
       "lighting":{"environment":[0,0,0],"area_lights":[{"center":[0,0,100],"u":[0,20,0],"v":[20,0,0],"radiance":[1,1,1]}]}}))?;
    let dark: JobOptions = serde_json::from_value(json!({"samples":8,"max_depth":3,"seed":seed,"linear_exr":true,
       "lighting":{"environment":[1,1,1]}}))?;
    let mut guards = Vec::new();
    for (i, (tag, ior, sig, on, blocker)) in [
        ("off", [1., 1.], [[0.; 3]; 2], [false, false], false),
        ("unity", [1., 1.], [[0.; 3]; 2], [true, true], false),
        ("one-slot", [1., 1.], [[0.; 3]; 2], [true, false], false),
        ("beer", [1., 1.], SIG, [true, true], false),
        ("fresnel", [1.37, 1.56], SIG, [true, true], false),
        ("fresnel-off", [1.37, 1.56], SIG, [false, false], false),
        ("opaque-blocker", [1., 1.], SIG, [true, true], true),
    ]
    .into_iter()
    .enumerate()
    {
        let mut t = vec![floor([255; 3], 0., 0., 0., 18.), cube(B[0], ior[0], sig[0], on[0])?, cube(B[1], ior[1], sig[1], on[1])?];
        if blocker {
            t.push(floor([0; 3], 16., 0., 43., 1.25));
        }
        if tag == "unity" {
            for (h, o, needle) in
                [(&old, p, "straight transparent shadows"), (&host, rectangle, "directional only"), (&host, dark, "directional only")]
            {
                let msg =
                    h.prepare_submission(scene(t.clone()), r.clone(), o, None, CancelToken::default()).err().expect("bad arm accepted").to_string();
                assert!(msg.contains(needle), "{msg}");
                guards.push(msg);
            }
        }
        fs::write(out.join(format!("{tag}-oracle.json")), serde_json::to_vec(&oracle(&r, ior, sig, on, blocker, seed))?)?;
        if tag == "one-slot" {
            let mut rev = t.clone();
            rev.swap(1, 2);
            capture(&host, 50, scene(rev), &r, p, out, "one-slot-rev")?;
        }
        capture(&host, i as u64 + 1, scene(t), &r, p, out, tag)?;
    }
    fs::write(out.join("guards.json"), serde_json::to_vec(&guards)?)?;
    Ok(())
}
