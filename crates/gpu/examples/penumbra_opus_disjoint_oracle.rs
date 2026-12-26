//! Differential numeric probe of native large original Opus retained boundaries.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::{MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{
    error::Error,
    fs,
    path::Path,
    time::{Duration, Instant},
};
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
fn quant(v: Vec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}
fn as_v(p: [f32; 3]) -> Vec3 {
    Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}

fn pcg(r: &mut u32) -> f64 {
    *r = r.wrapping_mul(747796405).wrapping_add(2891336453);
    let w = ((*r >> ((*r >> 28) + 4)) ^ *r).wrapping_mul(277803737);
    f64::from(((w >> 22) ^ w) >> 8) / 16777216.0
}
fn refracted(
    o0: Vec3,
    d0: Vec3,
    all: &[(Vec3, Vec3, Vec3, usize)],
    mats: &[(f64, [f64; 3])],
    seed: u32,
    env: [f64; 3],
    counts: &mut std::collections::BTreeMap<&str, usize>,
) -> Result<[f64; 4], Box<dyn Error>> {
    let (mut o, mut d, mut previous) = (o0, d0, usize::MAX);
    let mut seen = false;
    let mut inside = None;
    let mut r = seed;
    let mut entered = [false; 2];
    let _ = pcg(&mut r);
    let _ = pcg(&mut r);
    let mut weight = [1.; 3];
    for depth in 0..12 {
        let mut nearest = None;
        let mut best = f64::INFINITY;
        for (i, &(a, e, f, owner)) in all.iter().enumerate() {
            if i == previous {
                continue;
            }
            let p = d.cross(f);
            let det = e.dot(p);
            if det.abs() < 1e-11 {
                continue;
            }
            let to = o - a;
            let u = to.dot(p) / det;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = to.cross(e);
            let v = d.dot(q) / det;
            if v < 0. || u + v > 1. {
                continue;
            }
            let t = f.dot(q) / det;
            if t > 1e-9 && t < best {
                best = t;
                nearest = Some((i, e, f, owner));
            }
        }
        let Some((id, e, f, owner)) = nearest else {
            if inside.is_some() {
                return Err(format!("oracle open path at depth {depth}, origin {o:?}, direction {d:?}").into());
            }
            if entered[0] && entered[1] {
                *counts.entry("visited_both").or_default() += 1;
            }
            return Ok(if seen { [weight[0] * env[0], weight[1] * env[1], weight[2] * env[2], 1.] } else { [0.; 4] });
        };
        seen = true;
        let outward = e.cross(f).normalized().unwrap();
        let entering = d.dot(outward) < 0.;
        if (entering && inside.is_some()) || (!entering && inside != Some(owner)) {
            return Err(format!("oracle crossing order depth {depth}").into());
        }
        let n = if entering { outward } else { -outward };
        let (ior, absorb) = mats[owner];
        let ior = ior as f32 as f64;
        if inside.is_some() {
            for k in 0..3 {
                weight[k] *= (-absorb[k] * best).exp();
            }
        }
        let (ni, nt) = if inside.is_some() { (ior, 1.) } else { (1., ior) };
        let eta = ni / nt;
        let ci = (-d.dot(n)).clamp(0., 1.);
        let sine_sq = eta * eta * (1. - ci * ci);
        let draw = pcg(&mut r);
        let mut transit = None;
        if ni == nt {
            // Unit IOR is transparent even at very grazing positive cosine.
            transit = Some(ci);
        } else if sine_sq >= 1. {
            *counts.entry("total_internal_reflection").or_default() += 1;
        } else {
            let ct = (1. - sine_sq).sqrt();
            let a = (ni * ci - nt * ct) / (ni * ci + nt * ct);
            let b = (nt * ci - ni * ct) / (nt * ci + ni * ct);
            let reflectance = (a * a + b * b) * 0.5;
            if draw >= reflectance {
                transit = Some(ct);
            } else {
                *counts.entry("fresnel_reflection").or_default() += 1;
            }
        }
        o += d * best;
        if let Some(ct) = transit {
            if ni != nt {
                d = ((d + n * ci) * eta - n * ct).normalized().unwrap();
            }
            inside = if entering {
                entered[owner] = true;
                Some(owner)
            } else {
                None
            };
            for x in &mut weight {
                *x *= eta * eta;
            }
            *counts.entry("transmission").or_default() += 1;
        } else {
            d = (d + n * (2. * ci)).normalized().unwrap();
        }
        previous = id;
    }
    *counts.entry("depth_truncated").or_default() += 1;
    Ok([0., 0., 0., 1.])
}

fn analytic_samples(
    bodies: &[ProductMesh],
    request: &ImageRequest,
    seed: u32,
    samples: u32,
    mats: &[(f64, [f64; 3])],
) -> Result<Value, Box<dyn Error>> {
    let c = &request.camera;
    let (r, u, b) = c.basis();
    let v = (0.5 * c.fov).tan();
    let r = quant(r * (v * f64::from(request.width) / f64::from(request.height)));
    let u = quant(u * v);
    let b = quant(b);
    let eye = as_v(quant(c.eye() - c.target));
    let mut all = Vec::new();
    for (owner, body) in bodies.iter().enumerate() {
        let positions: Vec<_> = body.mesh.positions.iter().map(|&p| as_v(quant(p - c.target))).collect();
        all.extend(body.mesh.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            (a, b - a, c - a, owner)
        }));
    }
    let mut checkpoints = Vec::new();
    let mut histogram = std::collections::BTreeMap::<&str, usize>::new();
    let env = [1., 0.5, 0.25];
    let begin = Instant::now();
    for y in 0..request.height {
        for x in 0..request.width {
            if (x + y) % 5 != 0 && !(x == request.width / 2 && y == request.height / 2) {
                continue;
            }
            let pixel = y * request.width + x;
            let mut refract = [0.; 4];
            for i in 0..samples {
                let uf = (x as f32 + jitter(seed, pixel, i, 0)) / request.width as f32 * 2. - 1.;
                let vf = 1. - (y as f32 + jitter(seed, pixel, i, 1)) / request.height as f32 * 2.;
                let d = as_v(std::array::from_fn(|k| r[k] * uf + u[k] * vf - b[k])).normalized().unwrap();
                let phase = pixel ^ seed ^ i.wrapping_mul(0x9e3779b9);
                let rgba = refracted(eye, d, &all, mats, phase, env, &mut histogram).map_err(|e| format!("{x},{y} ordinal {i}: {e}"))?;
                for k in 0..4 {
                    refract[k] += rgba[k] / f64::from(samples);
                }
            }
            checkpoints.push(json!([x, y, refract]));
        }
    }
    Ok(json!({"seed":seed,"samples":samples,"width":request.width,"height":request.height,
              "checkpoints":checkpoints,"crossing_histogram":histogram,"oracle_ms":begin.elapsed().as_secs_f64()*1000.}))
}

fn capture(
    host: &ImageHost,
    serial: u64,
    scene: ProductScene,
    request: &ImageRequest,
    o: JobOptions,
    out: &Path,
    key: &str,
) -> Result<(), Box<dyn Error>> {
    let check = host.prepare_submission(scene, request.clone(), o, None, CancelToken::default())?;
    let result = host.submit_prepared(JobId { session: 1, serial, generation: 1 }, 1, check)?;
    let st = result.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} failed {:?}", st.error).into());
    }
    let frame = result.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no linear EXR")?)?;
    Ok(())
}
fn bounds_for(ms: &[ProductMesh]) -> solidcraft_geom::Aabb3 {
    ms.iter().fold(solidcraft_geom::Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()))
}
fn solid_scene(ms: Vec<ProductMesh>) -> ProductScene {
    ProductScene { bounds: bounds_for(&ms), meshes: ms }
}
fn translate(body: &mut ProductMesh, to: Vec3) {
    let b = body.mesh.bounds();
    let shift = to - (b.min + b.max) * 0.5;
    let m = std::sync::Arc::make_mut(&mut body.mesh);
    for p in &mut m.positions {
        *p += shift;
    }
}
fn material(body: &mut ProductMesh, ior: f64, a: [f64; 3], proxy: bool) -> Result<(), Box<dyn Error>> {
    body.faces.clear();
    body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    body.transmission = Some(Transmission::new(Vec3::new(a[0], a[1], a[2]), None)?.with_shadow_transmission(proxy));
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: probe recovered-design master-setup output".into());
    }
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    let mut s = Session::new(solidcraft_io::read_design(&fs::read(&a[1])?)?);
    let original = s.doc.to_json();
    let inv = s.execute("render.scene", &json!({}))?;
    let mesh = product_scene::extract(&s)?;
    let rows = inv["bodies"].as_array().ok_or("inventory")?;
    let settings: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(rows.len(), 511);
    let mut bodies = Vec::new();
    let mut authored = Vec::new();
    let mut source = Vec::new();
    for (n, y) in [("Glass - clear calibration sphere", -46.), ("S2 - amber solid ellipsoid", 46.)] {
        let mut matches = rows.iter().enumerate().filter(|(_, r)| r["name"] == n);
        let (i, row) = matches.next().ok_or("body lookup")?;
        assert!(matches.next().is_none());
        let target = &row["stable_target"];
        let mut optics = settings["setup"]["optics"].as_array().ok_or("setup")?.iter().filter(|q| q["target"] == *target);
        let old = optics.next().ok_or("original optical assignment")?;
        assert!(optics.next().is_none());
        let mut body = mesh.meshes[i].clone();
        assert_eq!(body.mesh.triangles.len(), 3968);
        let ior = old["optics"]["ior"].as_f64().ok_or("author ior")?;
        let e: [f64; 3] = serde_json::from_value(old["optics"]["absorption_per_mm"].clone())?;
        assert_eq!(old["optics"]["shadow_transmission"], true);
        source.push(json!({"target":target,"original_proxy":true,"author_ior":ior,"author_extinction":e,"numerical_capture_center":[0.,y,0.]}));
        authored.push((ior, e));
        translate(&mut body, Vec3::new(0., y, 0.));
        bodies.push(body);
    }
    let req: ImageRequest = serde_json::from_value(json!({"width":77,"height":63,"transparent_background":false,
          "background":[0,0,0],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":195.0,"fov":0.32}}))?;
    let n = 8;
    let seed = 38;
    let options: JobOptions = serde_json::from_value(json!({"samples":n,"max_depth":12,"seed":seed,
           "linear_exr":true,"lighting":{"environment":[1,0.5,0.25]}}))?;
    let new_host = wavefront::disjoint_polished_glass_benchmark_host()?;
    let single = wavefront::large_polished_glass_benchmark_host()?;
    let mut guards = Vec::new();
    let denied = |host: &ImageHost, label: &str, b: Vec<ProductMesh>, expected: &str| {
        let e =
            host.prepare_submission(solid_scene(b), req.clone(), options, None, CancelToken::default()).err().expect("expected refused").to_string();
        assert!(e.contains(expected), "{label}: {e}");
        json!([label, e])
    };
    let mut serial = 0;
    for (tag, mats) in [
        ("unity", vec![(1., [0.; 3]), (1., [0.; 3])]),
        ("only-first", vec![(1., [0.021, 0.003, 0.012]), (1., [0.; 3])]),
        ("only-second", vec![(1., [0.; 3]), (1., [0.006, 0.017, 0.031])]),
        ("both-beer", vec![(1., [0.021, 0.003, 0.012]), (1., [0.006, 0.017, 0.031])]),
        ("original-ior", authored.clone()),
    ] {
        for (body, &(ior, e)) in bodies.iter_mut().zip(&mats) {
            material(body, ior, e, false)?;
        }
        if tag == "original-ior" {
            guards.push(denied(&single, "old-large profile", bodies.clone(), "exactly one optical"));
            guards.push(denied(&new_host, "one shell", bodies[..1].to_vec(), "exactly two optical"));
            let mut third = bodies.clone();
            let i = rows.iter().position(|r| r["name"] == "Glass - blue rear jewel").ok_or("third body")?;
            let mut c = mesh.meshes[i].clone();
            assert_eq!(c.mesh.triangles.len(), 100);
            material(&mut c, 1.42, [0.01; 3], false)?;
            third.push(c);
            guards.push(denied(&new_host, "three shells", third, "exactly two optical"));
            let mut overlap = bodies.clone();
            translate(&mut overlap[1], Vec3::new(0., -44., 0.));
            guards.push(denied(&new_host, "overlap", overlap, "touching or overlapping"));
            let mut proxy = bodies.clone();
            material(&mut proxy[1], mats[1].0, mats[1].1, true)?;
            guards.push(denied(&new_host, "straight-shadow proxy", proxy, "straight transparent shadows"));
        }
        let report = analytic_samples(&bodies, &req, seed, n, &mats)?;
        fs::write(out.join(format!("{tag}-oracle.json")), serde_json::to_vec(&report)?)?;
        serial += 1;
        capture(&new_host, serial, solid_scene(bodies.clone()), &req, options, out, tag)?;
        if tag == "original-ior" {
            let reversed = bodies.iter().cloned().rev().collect();
            serial += 1;
            capture(&new_host, serial, solid_scene(reversed), &req, options, out, "original-ior-reversed")?;
        }
    }
    assert_eq!(s.doc.to_json(), original);
    fs::write(out.join("guards-and-sources.json"), serde_json::to_vec_pretty(&json!({"guards":guards,"source":source}))?)?;
    Ok(())
}
