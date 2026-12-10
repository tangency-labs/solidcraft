//! Directional-shadow validation on an actual reposed Opus toroid.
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
type Tri = (Vec3, Vec3, Vec3, Vec3);
fn pcg(r: &mut u32) -> f32 {
    *r = r.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((*r >> ((*r >> 28) + 4)) ^ *r).wrapping_mul(277803737);
    (((w >> 22) ^ w) >> 8) as f32 / 16777216.0
}
fn nearest(ts: &[Tri], o: Vec3, d: Vec3, limit: f64, excluded: usize) -> Option<(f64, Vec3, usize)> {
    let (mut closest, mut hit) = (limit, None);
    for (i, &(p, a, b, n)) in ts.iter().enumerate() {
        if i == excluded {
            continue;
        }
        let h = d.cross(b);
        let det = a.dot(h);
        if det.abs() < 1e-12 {
            continue;
        }
        let off = o - p;
        let u = off.dot(h) / det;
        if !(0. ..=1.).contains(&u) {
            continue;
        }
        let k = off.cross(a);
        let v = d.dot(k) / det;
        if v < 0. || u + v > 1. {
            continue;
        }
        let z = b.dot(k) / det;
        if z > 1e-5 && z < closest {
            closest = z;
            hit = Some((z, n, i));
        }
    }
    hit
}
type StraightTri = (Vec3, Vec3, Vec3, Vec3, f64, f64);
fn straight_intersections(precalc: &[StraightTri], o: Vec3, sunlight: Vec3) -> Vec<(f64, f64)> {
    let mut hits = Vec::with_capacity(4);
    for &(a, e, g, p, inv, cos) in precalc {
        let from = o - a;
        let b = from.dot(p) * inv;
        if !(0. ..=1.).contains(&b) {
            continue;
        }
        let s = from.cross(e);
        let c = sunlight.dot(s) * inv;
        if c < 0. || b + c > 1. {
            continue;
        }
        let hit = g.dot(s) * inv;
        if hit > 0. {
            hits.push((hit, cos));
        }
    }
    hits.sort_by(|a, b| f64::total_cmp(&a.0, &b.0));
    hits
}
fn reflected_receiver(ts: &[Tri], o: Vec3, ior: f64, at: u32, seed: u32, ordinal: u32) -> Option<Vec3> {
    let mut rng = at ^ seed ^ ordinal.wrapping_mul(0x9e3779b9);
    pcg(&mut rng);
    pcg(&mut rng);
    let radius = pcg(&mut rng).sqrt();
    let angle = 2.0_f32 * std::f32::consts::PI * pcg(&mut rng);
    let d = v([radius * angle.cos(), radius * angle.sin(), (1. - radius * radius).sqrt()]).normalized().unwrap();
    let first = nearest(ts, o, d, 1000., usize::MAX)?;
    let normal = first.1;
    let cos = -d.dot(normal);
    if cos <= 0. || f64::from(pcg(&mut rng)) >= fresnel(cos.min(1.), ior) {
        return None;
    }
    let p = o + d * first.0;
    let dr = d + normal * (2. * cos);
    if dr.z >= 0. {
        return None;
    }
    let dist = -p.z / dr.z;
    let mut receiver = p + dr * dist;
    if receiver.x.abs() >= 100. || receiver.y.abs() >= 100. || nearest(ts, p, dr, dist, first.2).is_some() {
        return None;
    }
    receiver.z = 4e-5;
    Some(receiver)
}

fn toroid_oracle(r: &ImageRequest, body: &ProductMesh, ior: f64, ext: [f64; 3], direction: [f64; 3], seed: u32) -> Value {
    let (eye, rx, uy, bz) = basis(r);
    let sunlight = q(Vec3::new(direction[0], direction[1], direction[2]).normalized().unwrap());
    let direct = 3. * sunlight.z / std::f64::consts::PI;
    let px: Vec<_> = body.mesh.positions.iter().map(|&p| q(p)).collect();
    let t: Vec<Tri> = body
        .mesh
        .triangles
        .iter()
        .map(|f| {
            let [a, b, c] = f.map(|i| px[i as usize]);
            let e = b - a;
            let g = c - a;
            (a, e, g, e.cross(g).normalized().unwrap())
        })
        .collect();
    // Independent triangle scan, no Penumbra BVH, private uniform, or plane tags.
    let precalc: Vec<_> = t
        .iter()
        .filter_map(|&(a, e, g, n)| {
            let p = sunlight.cross(g);
            let det = e.dot(p);
            (det.abs() > 1e-12).then_some((a, e, g, p, 1. / det, n.dot(sunlight)))
        })
        .collect();
    let mut checkpoints = Vec::new();
    let (mut reflections, mut reflections_with_proxy) = (0u32, 0u32);
    let mut counts = std::collections::BTreeMap::<usize, usize>::new();
    let (mut thin, mut grazing) = (f64::INFINITY, 1.0f64);
    for y in 0..r.height {
        for x in 0..r.width {
            if (x + y) % 3 != 0 && (x != r.width / 2 || y != r.height / 2) {
                continue;
            }
            let (mut open, mut closed) = ([0.; 3], [0.; 3]);
            let mut just_off = 0.;
            let mut hist = Vec::new();
            let mut valid = true;
            for i in 0..8 {
                let at = y * r.width + x;
                let uf = (x as f32 + jitter(seed, at, i, 0)) / r.width as f32 * 2. - 1.;
                let vf = 1. - (y as f32 + jitter(seed, at, i, 1)) / r.height as f32 * 2.;
                let d = v(std::array::from_fn(|k| rx[k] * uf + uy[k] * vf - bz[k])).normalized().unwrap();
                if d.z >= 0. {
                    valid = false;
                    break;
                }
                let mut o = eye + d * (-eye.z / d.z);
                o.z = 0.;
                if o.x.abs() >= 94. || o.y.abs() >= 94. {
                    valid = false;
                    break;
                }
                o.z = 4e-5;
                let hits = straight_intersections(&precalc, o, sunlight);
                if !hits.len().is_multiple_of(2)
                    || hits.windows(2).any(|p| p[1].0 - p[0].0 < 1e-7)
                    || hits.as_chunks::<2>().0.iter().any(|p| p[0].1 >= -1e-7 || p[1].1 <= 1e-7)
                {
                    valid = false;
                    break;
                }
                let mut len = 0.0;
                let mut vis = 1.0;
                for h in hits.as_chunks::<2>().0 {
                    let chord = h[1].0 - h[0].0;
                    len += chord;
                    thin = thin.min(chord);
                    grazing = grazing.min(h[0].1.abs()).min(h[1].1.abs());
                    vis *= (1. - fresnel(h[0].1.abs(), ior)) * (1. - fresnel(h[1].1.abs(), ior));
                }
                hist.push(hits.len());
                if hits.is_empty() {
                    just_off += direct / 8.;
                }
                if let Some(second) = reflected_receiver(&t, o, ior, at, seed, i) {
                    let hits2 = straight_intersections(&precalc, second, sunlight);
                    if !hits2.len().is_multiple_of(2) || hits2.as_chunks::<2>().0.iter().any(|p| p[0].1 >= -1e-7 || p[1].1 <= 1e-7) {
                        valid = false;
                        break;
                    }
                    reflections += 1;
                    if hits2.is_empty() {
                        just_off += direct / 8.;
                        for v in &mut open {
                            *v += direct / 8.;
                        }
                    } else {
                        reflections_with_proxy += 1;
                        let len = hits2.as_chunks::<2>().0.iter().map(|p| p[1].0 - p[0].0).sum::<f64>();
                        let tr = hits2.iter().map(|p| 1. - fresnel(p.1.abs(), ior)).product::<f64>();
                        for c in 0..3 {
                            open[c] += direct * tr * (-ext[c] * len).exp() / 8.;
                        }
                    }
                }
                for c in 0..3 {
                    open[c] += direct * vis * (-ext[c] * len).exp() / 8.;
                    closed[c] += direct * (-ext[c] * len).exp() / 8.;
                }
            }
            if valid {
                for n in hist {
                    *counts.entry(n).or_default() += 1;
                }
                checkpoints.push(json!([x, y, open, closed, [just_off, just_off, just_off]]));
            }
        }
    }
    json!({"checkpoints":checkpoints,"crossing_histogram":counts,"minimum_chord_mm":thin,"minimum_incident_cosine":grazing,"reflections_returning":reflections,"reflections_with_proxy":reflections_with_proxy})
}
fn set_optics(body: &mut ProductMesh, ior: f64, a: [f64; 3], on: bool) -> Result<(), Box<dyn Error>> {
    body.faces.clear();
    body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    body.transmission = Some(Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?.with_shadow_transmission(on));
    Ok(())
}
fn staged(body: &ProductMesh, axis: bool, light: [f64; 3]) -> ProductMesh {
    let mut b = body.clone();
    let bounds = b.mesh.bounds();
    let center = (bounds.min + bounds.max) * 0.5;
    let m = Arc::make_mut(&mut b.mesh);
    for p in &mut m.positions {
        let q = *p - center;
        let rot = if axis { Vec3::new(q.x, -q.z, q.y) } else { q };
        *p = rot + Vec3::new(92. * light[0] / light[2], 92. * light[1] / light[2], 92.);
    }
    if axis {
        for n in &mut m.normals {
            *n = Vec3::new(n.x, -n.z, n.y);
        }
    }
    b
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let args: Vec<_> = std::env::args_os().collect();
    let out = Path::new(args.get(3).ok_or("output folder")?);
    fs::create_dir(out)?;
    let mut s = solidcraft_engine::Session::new(solidcraft_io::read_design(&fs::read(&args[1])?)?);
    let frozen = s.doc.to_json();
    let inv = s.execute("render.scene", &json!({}))?;
    let geom = solidcraft_engine::product_scene::extract(&s)?;
    let rows = inv["bodies"].as_array().ok_or("inventory")?;
    let (i, row) = rows.iter().enumerate().find(|(_, r)| r["name"] == "Glass - smoked rounded toroid").ok_or("original toroid")?;
    assert_eq!(geom.meshes[i].mesh.triangles.len(), 5120);
    let master: Value = serde_json::from_slice(&fs::read(&args[2])?)?;
    let original = master["setup"]["optics"].as_array().unwrap().iter().find(|x| x["target"] == row["stable_target"]).ok_or("optics")?;
    let ior = original["optics"]["ior"].as_f64().unwrap();
    let extinction: [f64; 3] = serde_json::from_value(original["optics"]["absorption_per_mm"].clone())?;
    assert_eq!(original["optics"]["shadow_transmission"], true);
    let host = wavefront::straight_shadow_compatibility_benchmark_host()?;
    let r: ImageRequest = serde_json::from_value(json!({"width":77,"height":63,"transparent_background":false,
          "background":[0,0,0],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.90,"distance":60.0,"fov":0.71}}))?;
    let mut seq = 1;
    for (tag, axis, dir, seed) in [("across", false, [0.174, 0.049, 0.984], 37u32), ("axis", true, [0.036, 0.021, 0.999], 113u32)] {
        let mut ring = staged(&geom.meshes[i], axis, dir);
        let b = ring.mesh.bounds();
        assert!(b.min.z > r.camera.eye().z);
        let o: JobOptions = serde_json::from_value(json!({"samples":8,"max_depth":3,"seed":seed,"linear_exr":true,
                "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":dir,"color":[1,1,1],"intensity":3.0}]}}))?;
        let calc = toroid_oracle(&r, &ring, ior, extinction, dir, seed);
        if axis {
            assert!(calc["crossing_histogram"]["0"].as_u64().unwrap() > 500);
        } else {
            assert!(calc["crossing_histogram"]["4"].as_u64().unwrap() > 50);
        }
        fs::write(out.join(format!("{tag}-ref.json")), serde_json::to_vec(&calc)?)?;
        for (arm, n, e, on) in [("beer", 1.0, extinction, true), ("author", ior, extinction, true), ("author-off", ior, extinction, false)] {
            set_optics(&mut ring, n, e, on)?;
            capture(&host, seq, scene(vec![floor([255; 3], 0., 0., 0., 100.), ring.clone()]), &r, o, out, &format!("{tag}-{arm}"))?;
            seq += 1;
        }
    }
    if args.get(4).is_some_and(|x| x == "--studio") {
        let dir = [0.42, 0.25, 0.872];
        let mut ring = staged(&geom.meshes[i], true, dir);
        let b = ring.mesh.bounds();
        let c = (b.min + b.max) * 0.5;
        let rot = std::f64::consts::PI / 6.;
        for p in &mut Arc::make_mut(&mut ring.mesh).positions {
            let q = *p - c;
            *p = Vec3::new(q.x, q.y * rot.cos() - q.z * rot.sin(), q.y * rot.sin() + q.z * rot.cos()) + Vec3::new(12., 2., 62.);
        }
        let r: ImageRequest = serde_json::from_value(json!({"width":480,"height":272,"transparent_background":false,
          "background":[13,17,29],"camera":{"target":[-5,0,38],"yaw":-0.60,"pitch":0.55,"distance":175.0,"fov":0.62}}))?;
        let o: JobOptions = serde_json::from_value(json!({"samples":48,"max_depth":8,"seed":37,"linear_exr":true,
                "exposure_ev":0.35,"lighting":{"environment":[0.18,0.21,0.30],
                "directional_lights":[{"direction":dir,"color":[1.0,0.92,0.80],"intensity":3.5}]}}))?;
        for (on, label) in [(true, "studio-shadow-on"), (false, "studio-shadow-off")] {
            set_optics(&mut ring, ior, extinction, on)?;
            capture(&host, seq, scene(vec![floor([113, 129, 151], 0., 0., 0., 75.), ring.clone()]), &r, o, out, label)?;
            seq += 1;
        }
    }
    fs::write(
        out.join("provenance.json"),
        serde_json::to_vec(&json!({"target":row["stable_target"],"optics":original["optics"],"geometry_only_rigidly_reposed":true}))?,
    )?;
    assert_eq!(s.doc.to_json(), frozen);
    Ok(())
}
