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
    glass_model::{Dispersion, GlassModel},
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
    all: &[(Vec3, Vec3, Vec3)],
    ior: f64,
    absorb: [f64; 3],
    seed: u32,
    env: [f64; 3],
    counts: &mut std::collections::BTreeMap<&str, usize>,
) -> Result<[f64; 4], Box<dyn Error>> {
    let (mut o, mut d, mut previous) = (o0, d0, usize::MAX);
    let (mut seen, mut inside, mut r) = (false, false, seed);
    let _ = pcg(&mut r);
    let _ = pcg(&mut r);
    let mut weight = [1.; 3];
    for depth in 0..12 {
        let mut nearest = None;
        let mut best = f64::INFINITY;
        for (i, &(a, e, f)) in all.iter().enumerate() {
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
                nearest = Some((i, e, f));
            }
        }
        let Some((id, e, f)) = nearest else {
            if inside {
                return Err(format!("oracle open path at depth {depth}, origin {o:?}, direction {d:?}").into());
            }
            return Ok(if seen { [weight[0] * env[0], weight[1] * env[1], weight[2] * env[2], 1.] } else { [0.; 4] });
        };
        seen = true;
        let outward = e.cross(f).normalized().unwrap();
        let entering = d.dot(outward) < 0.;
        if entering == inside {
            return Err(format!("oracle crossing order depth {depth}").into());
        }
        let n = if entering { outward } else { -outward };
        if inside {
            for k in 0..3 {
                weight[k] *= (-absorb[k] * best).exp();
            }
        }
        let (ni, nt) = if inside { (ior, 1.) } else { (1., ior) };
        let eta = ni / nt;
        let ci = (-d.dot(n)).clamp(0., 1.);
        let sine_sq = eta * eta * (1. - ci * ci);
        let draw = pcg(&mut r);
        let mut transit = None;
        if sine_sq >= 1. {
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
            d = ((d + n * ci) * eta - n * ct).normalized().unwrap();
            inside = !inside;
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
    body: &ProductMesh,
    request: &ImageRequest,
    seed: u32,
    samples: u32,
    absorption: [f64; 3],
    abbe: f64,
) -> Result<Value, Box<dyn Error>> {
    let c = &request.camera;
    let (r, u, b) = c.basis();
    let v = (0.5 * c.fov).tan();
    let r = quant(r * (v * f64::from(request.width) / f64::from(request.height)));
    let u = quant(u * v);
    let b = quant(b);
    let eye = as_v(quant(c.eye() - c.target));
    let positions: Vec<_> = body.mesh.positions.iter().map(|&p| as_v(quant(p - c.target))).collect();
    // Independent double precision brute Möller–Trumbore, not shader/BVH/robust plane tests.
    let all: Vec<_> = body
        .mesh
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            (a, b - a, c - a)
        })
        .collect();
    let mut checkpoints = Vec::new();
    let mut histogram = std::collections::BTreeMap::<&str, usize>::new();
    let env = [1., 0.5, 0.25];
    let begin = Instant::now();
    let inv_sq = |x: f64| 1. / (x * x);
    let wave = [656.2725, 587.5618, 486.1327];
    // From nD and (nF-nC)=(nD-1)/V; independent of GlassModel.
    let slope = (1.52 - 1.) / abbe / (inv_sq(wave[2]) - inv_sq(wave[0]));
    let iors = wave.map(|nm| (1.52 + slope * (inv_sq(nm) - inv_sq(wave[1]))) as f32 as f64);
    assert!(iors[0] < iors[1] && iors[1] < iors[2]);
    let mut bands = [0u32; 3];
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
                let lane = ((h32(pixel ^ seed ^ 0x4f505449) % 3 + i % 3) % 3) as usize;
                bands[lane] += 1;
                let rgba =
                    refracted(eye, d, &all, iors[lane], absorption, phase, env, &mut histogram).map_err(|e| format!("{x},{y} ordinal {i}: {e}"))?;
                refract[lane] += 3. * rgba[lane] / f64::from(samples);
                refract[3] += rgba[3] / f64::from(samples);
            }
            checkpoints.push(json!([x, y, refract]));
        }
    }
    Ok(json!({"seed":seed,"samples":samples,"width":request.width,"height":request.height,
              "checkpoints":checkpoints,"band_counts":bands,"representative_wavelengths_nm":wave,"band_indices":iors,"crossing_histogram":histogram,"oracle_ms":begin.elapsed().as_secs_f64()*1000.}))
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
    let mut serial = 0;
    let host = wavefront::dispersive_closed_mesh_benchmark_host()?;
    let old_host = wavefront::large_polished_glass_benchmark_host()?;
    let abbe = 22.0;
    let mut negatives = Vec::new();
    for (name, expected, slug, pitch, seed) in [
        ("Glass - clear calibration sphere", 3968, "sphere", 0.52, 37),
        ("Glass - smoked rounded toroid", 5120, "toroid-axis", 1.49, 37),
        ("Glass - smoked rounded toroid", 5120, "toroid-oblique", 0.26, 91),
    ] {
        let mut matches = rows.iter().enumerate().filter(|(_, r)| r["name"] == name);
        let (ordinal, row) = matches.next().ok_or("body lookup")?;
        assert!(matches.next().is_none());
        let target = &row["stable_target"];
        let mut optical = settings["setup"]["optics"].as_array().ok_or("setup")?.iter().filter(|q| q["target"] == *target);
        let old = optical.next().ok_or("original optical assignment")?;
        assert!(optical.next().is_none());
        let mut body = mesh.meshes[ordinal].clone();
        assert_eq!(body.mesh.triangles.len(), expected);
        let bounds = body.mesh.bounds();
        let c = (bounds.min + bounds.max) * 0.5;
        let q = bounds.max - bounds.min;
        let w = q.x.max(q.y).max(q.z);
        let req: ImageRequest = serde_json::from_value(json!({"width":77,"height":63,"transparent_background":false,
          "background":[0,0,0],"camera":{"target":[c.x,c.y,c.z],"yaw":-0.64,"pitch":pitch,"distance":2.35*w,"fov":0.52}}))?;
        let n = 9;
        let options: JobOptions = serde_json::from_value(json!({"samples":n,"max_depth":12,"seed":seed,
           "linear_exr":true,"lighting":{"environment":[1,0.5,0.25]}}))?;
        let absorption = [0.009, 0.021, 0.036];
        body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
        body.faces.clear();
        let report = analytic_samples(&body, &req, seed, n, absorption, abbe)?;
        fs::write(out.join(format!("{slug}-oracle.json")), serde_json::to_vec(&report)?)?;
        let e = absorption;
        let smooth = Transmission::new(Vec3::new(e[0], e[1], e[2]), None)?;
        let dispersion = GlassModel { dispersion: Some(Dispersion { abbe_number: abbe }), ..Default::default() };
        body.transmission = Some(smooth.with_model(dispersion)?);
        let dispersive_scene = ProductScene { bounds, meshes: vec![body.clone()] };
        let expect = |h: &ImageHost, x: ProductScene, opts: JobOptions, why: &str| {
            let err = h.prepare_submission(x, req.clone(), opts, None, CancelToken::default()).err().expect("expected explicit refusal").to_string();
            assert!(err.contains(why), "{err}");
            err
        };
        let mut bad = options;
        bad.samples = n - 1;
        negatives.push(expect(&host, dispersive_scene.clone(), bad, "divisible by three"));
        negatives.push(expect(&old_host, dispersive_scene.clone(), options, "polished nondispersive"));
        serial += 1;
        capture(&host, serial, dispersive_scene, &req, options, out, &format!("{slug}-refract"))?;
        body.transmission = Some(smooth);
        for (arm, h) in [("candidate-nondispersive", &host), ("old-nondispersive", &old_host)] {
            serial += 1;
            capture(h, serial, ProductScene { bounds, meshes: vec![body.clone()] }, &req, options, out, &format!("{slug}-{arm}"))?;
        }
        println!("{slug}: {} exact triangles, original target {:?}; oracle and both EXR arms saved", expected, old["target"]);
    }
    fs::write(out.join("negative-checks.json"), serde_json::to_vec_pretty(&negatives)?)?;
    assert_eq!(s.doc.to_json(), original);
    Ok(())
}
