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

fn analytic_samples(body: &ProductMesh, request: &ImageRequest, seed: u32, samples: u32, absorption: [f64; 3]) -> Result<Value, Box<dyn Error>> {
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
    let mut histogram = std::collections::BTreeMap::<usize, usize>::new();
    let env = [1., 0.5, 0.25];
    let begin = Instant::now();
    for y in 0..request.height {
        for x in 0..request.width {
            if (x + y) % 3 != 0 && !(x == request.width / 2 && y == request.height / 2) {
                continue;
            }
            let pixel = y * request.width + x;
            let mut plain = [0.; 4];
            let mut beer = [0.; 4];
            for i in 0..samples {
                let uf = (x as f32 + jitter(seed, pixel, i, 0)) / request.width as f32 * 2. - 1.;
                let vf = 1. - (y as f32 + jitter(seed, pixel, i, 1)) / request.height as f32 * 2.;
                let d = as_v(std::array::from_fn(|k| r[k] * uf + u[k] * vf - b[k])).normalized().unwrap();
                let mut hits = Vec::new();
                for &(a, e, f) in &all {
                    let p = d.cross(f);
                    let det = e.dot(p);
                    if det.abs() < 1e-11 {
                        continue;
                    }
                    let to = eye - a;
                    let uu = to.dot(p) / det;
                    if !(0.0..=1.0).contains(&uu) {
                        continue;
                    }
                    let q = to.cross(e);
                    let vv = d.dot(q) / det;
                    if vv < 0. || uu + vv > 1. {
                        continue;
                    }
                    let t = f.dot(q) / det;
                    if t > 0. {
                        hits.push(t);
                    }
                }
                hits.sort_by(f64::total_cmp);
                hits.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
                if hits.len() % 2 != 0 {
                    return Err(format!("oracle parity at {x},{y} sample {i}: {:?}", hits).into());
                }
                *histogram.entry(hits.len()).or_default() += 1;
                if hits.is_empty() {
                    continue;
                }
                let distance: f64 = hits.as_chunks::<2>().0.iter().map(|p| p[1] - p[0]).sum();
                for k in 0..3 {
                    plain[k] += env[k] / f64::from(samples);
                    beer[k] += env[k] * (-absorption[k] * distance).exp() / f64::from(samples);
                }
                plain[3] += 1. / f64::from(samples);
                beer[3] += 1. / f64::from(samples);
            }
            checkpoints.push(json!([x, y, plain, beer]));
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
    let host = wavefront::large_polished_glass_benchmark_host()?;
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
        let n = 8;
        let options: JobOptions = serde_json::from_value(json!({"samples":n,"max_depth":12,"seed":seed,
           "linear_exr":true,"lighting":{"environment":[1,0.5,0.25]}}))?;
        let absorption = [0.009, 0.021, 0.036];
        body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.0)?);
        body.faces.clear();
        let report = analytic_samples(&body, &req, seed, n, absorption)?;
        fs::write(out.join(format!("{slug}-oracle.json")), serde_json::to_vec(&report)?)?;
        for (arm, e) in [("unity", [0., 0., 0.]), ("beer", absorption)] {
            body.transmission = Some(Transmission::new(Vec3::new(e[0], e[1], e[2]), None)?);
            serial += 1;
            capture(&host, serial, ProductScene { bounds, meshes: vec![body.clone()] }, &req, options, out, &format!("{slug}-{arm}"))?;
        }
        println!("{slug}: {} exact triangles, original target {:?}; oracle and both EXR arms saved", expected, old["target"]);
    }
    assert_eq!(s.doc.to_json(), original);
    Ok(())
}
