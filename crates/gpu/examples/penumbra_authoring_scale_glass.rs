//! Isolated witness for one source optical shell, never a full authored scene.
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
use std::{
    error::Error,
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
type R<T> = Result<T, Box<dyn Error>>;
const FACES: usize = 89_600;
fn tri(m: &mut Mesh, t: [Vec3; 3]) -> R<()> {
    let n = (t[1] - t[0])
        .cross(t[2] - t[0])
        .normalized()
        .ok_or("invalid input triangle")?;
    let at = m.positions.len() as u32;
    m.positions.extend(t);
    m.normals.extend([n; 3]);
    m.triangles.push([at, at + 1, at + 2]);
    m.tri_face.push(0);
    Ok(())
}
fn mesh(name: &str, m: Mesh, c: [u8; 3]) -> ProductMesh {
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color: c,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn source(data: &[u8], optics: &Value) -> R<ProductScene> {
    if data.len() != 8 + FACES * 36 || data.get(..8) != Some(b"PENCERT1") {
        return Err("unexpected authored shell payload".into());
    }
    if optics["boundary"] != "closed_mesh"
        || optics["shadow_transmission"] != true
        || !optics["model"].is_null()
        || !optics["subsurface"].is_null()
        || optics["thickness_mm"].as_f64() != Some(0.)
    {
        return Err("unsupported source optics; fields may not be omitted".into());
    }
    let mut m = Mesh::default();
    for row in data[8..].chunks_exact(36) {
        let v = |i: usize| {
            f64::from(f32::from_le_bytes(
                row[i * 4..i * 4 + 4].try_into().unwrap(),
            ))
        };
        tri(
            &mut m,
            std::array::from_fn(|i| Vec3::new(v(i * 3), v(i * 3 + 1), v(i * 3 + 2))),
        )?;
    }
    let [x, y, z]: [f64; 3] = serde_json::from_value(optics["absorption_per_mm"].clone())?;
    let ior = optics["ior"].as_f64().ok_or("no authored IOR")?;
    let mut body = mesh("Authored large optical shell", m, [64, 68, 72]);
    body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    body.transmission =
        Some(Transmission::new(Vec3::new(x, y, z), None)?.with_shadow_transmission(true));
    let mut meshes = vec![body];
    for (i, color) in [
        [35, 57, 79],
        [205, 161, 96],
        [46, 104, 111],
        [185, 197, 200],
        [111, 79, 123],
        [219, 175, 101],
        [41, 76, 108],
    ]
    .into_iter()
    .enumerate()
    {
        let x = 50. * i as f64 - 175.;
        let [a, b, c, d] = [
            [x, 77., -145.],
            [x + 50., 77., -145.],
            [x + 50., 77., 145.],
            [x, 77., 145.],
        ]
        .map(|[a, b, c]| Vec3::new(a, b, c));
        let mut m = Mesh::default();
        tri(&mut m, [a, b, c])?;
        tri(&mut m, [a, c, d])?;
        meshes.push(mesh(&format!("Witness stripe {i}"), m, color));
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn capture(
    h: &ImageHost,
    out: &Path,
    n: u64,
    name: &str,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let begin = Instant::now();
    let pre = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let prepare_s = begin.elapsed().as_secs_f64();
    let j = h.submit_prepared(
        JobId {
            session: 2609,
            serial: n,
            generation: 1,
        },
        1,
        pre,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let res = j.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    println!(
        "{name}: prepare {:.3}s total {:.3}s",
        prepare_s,
        begin.elapsed().as_secs_f64()
    );
    Ok(exr.to_vec())
}
fn main() -> R<()> {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.len() != 3 {
        return Err(
            "usage: penumbra_authoring_scale_glass SOURCE.tri SOURCE_OPTICS.json NEW_OUT".into(),
        );
    }
    let out = Path::new(&a[2]);
    fs::create_dir(out)?;
    let data = fs::read(&a[0])?;
    let s = source(&data, &serde_json::from_slice(&fs::read(&a[1])?)?)?;
    let r: ImageRequest = serde_json::from_value(
        json!({"width":384,"height":248,"background":[18,23,31],
        "transparent_background":false,"camera":{"target":[0,0,0],"yaw":-0.18,"pitch":0.19,"distance":415,"fov":0.69}}),
    )?;
    let o: JobOptions = serde_json::from_value(
        json!({"samples":24,"seed":37,"max_depth":12,"linear_exr":true,
       "lighting":{"environment":[0.055,0.075,0.100],"directional_lights":[{"direction":[0.30,-0.90,0.32],"color":[1.0,0.96,0.87],"intensity":3.35}]}}),
    )?;
    let old = wavefront::straight_shadow_compatibility_benchmark_host()?;
    let error = old
        .prepare_submission(s.clone(), r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("small-shell host unexpectedly admitted large original")?;
    assert!(
        error.message.contains("geometry") || error.message.contains("5120"),
        "{error}"
    );
    let h = wavefront::authored_large_glass_benchmark_host()?;
    let a = capture(&h, out, 1, "authored-shell", s.clone(), &r, o)?;
    let mut off = s;
    off.meshes[0].transmission = off.meshes[0]
        .transmission
        .map(|x| x.with_shadow_transmission(false));
    let b = capture(&h, out, 2, "shadow-flag-control", off, &r, o)?;
    assert!(
        a != b,
        "authored shadow request did not affect the native witness"
    );
    println!(
        "unchanged source geometry; same authored IOR and extinction; directional compatibility only"
    );
    Ok(())
}
