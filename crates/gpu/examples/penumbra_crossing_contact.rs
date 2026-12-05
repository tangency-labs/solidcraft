//! Native optical ownership test for genuinely overlapping closed boxes.
use serde_json::json;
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
type R<T> = Result<T, Box<dyn Error>>;
fn cuboid(lo: [f64; 3], hi: [f64; 3], color: [u8; 3]) -> ProductMesh {
    let v = [
        (0, 0, 0),
        (1, 0, 0),
        (1, 1, 0),
        (0, 1, 0),
        (0, 0, 1),
        (1, 0, 1),
        (1, 1, 1),
        (0, 1, 1),
    ]
    .map(|(x, y, z)| {
        let [a, b, c] = std::array::from_fn(|i| if [x, y, z][i] == 0 { lo[i] } else { hi[i] });
        Vec3::new(a, b, c)
    });
    let mut m = Mesh::default();
    for f in [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ] {
        let p = f.map(|i| v[i]);
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap();
        let at = m.positions.len() as u32;
        m.positions.extend(p);
        m.normals.extend([n; 3]);
        m.triangles.push([at, at + 1, at + 2]);
        m.tri_face.push(0);
    }
    ProductMesh {
        name: "Synthetic aligned box".into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn scene(stop: Option<ProductMesh>, reverse: bool, ior: f64) -> R<ProductScene> {
    let mut g = cuboid([-4., -3., -4.], [4., 4., 4.], [0; 3]);
    g.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    g.transmission = Some(Transmission::new(Vec3::new(0.25, 0.5, 1.0), None)?);
    let mut meshes = vec![g];
    meshes.extend(stop);
    if reverse {
        meshes.reverse();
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
    let prep = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let task = h.submit_prepared(
        JobId {
            session: 2609,
            serial: n,
            generation: 1,
        },
        1,
        prep,
    )?;
    let st = task.wait_timeout(Duration::from_secs(75))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let res = task.frame()?.ok_or("missing frame")?;
    let exr = res.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{name}.exr")), exr)?;
    fs::write(out.join(format!("{name}.png")), res.png())?;
    Ok(exr.to_vec())
}
fn reject(h: &ImageHost, s: ProductScene, r: &ImageRequest, o: JobOptions, needle: &str) -> R<()> {
    let e = h
        .prepare_submission(s, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(e.message.contains(needle), "{e:?}");
    Ok(())
}
fn view(
    target: [f64; 3],
    yaw: f64,
    distance: f64,
    fov: f64,
    width: u32,
    height: u32,
) -> R<ImageRequest> {
    Ok(serde_json::from_value(
        json!({"width":width,"height":height,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":target,"yaw":yaw,"pitch":0.0,"distance":distance,"fov":fov}}),
    )?)
}

fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_crossing_contact NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let front = view([0.; 3], 0., 5., 0.001, 129, 95)?;
    let rear = view([0.; 3], std::f64::consts::PI, 8., 0.001, 129, 95)?;
    let oblique = view(
        [1.5, 0., 0.],
        0.5_f64.atan(),
        5. * 1.25_f64.sqrt(),
        0.001,
        129,
        95,
    )?;
    let overview = view([0.; 3], 0., 14., 0.8, 256, 184)?;
    let o: JobOptions = serde_json::from_value(
        json!({"samples":48,"seed":37,"max_depth":12,"linear_exr":true,
       "lighting":{"environment":[1.,1.,1.]}}),
    )?;
    let shape = cuboid([-2., 0., -2.], [2., 6., 2.], [0; 3]);
    let h = wavefront::crossing_reflector_benchmark_host()?;
    let a = wavefront::crossing_absorber_benchmark_host()?;
    let c = wavefront::crossing_conductor_benchmark_host()?;
    let old = wavefront::reflecting_contact_benchmark_host()?;
    reject(
        &old,
        scene(Some(shape.clone()), false, 1.)?,
        &front,
        o,
        "strict enclosure or one exact inset bonded face",
    )?;
    for (lo, hi) in [
        ([-2., 4., -2.], [2., 6., 2.]),  // bonded only
        ([-2., 0., -2.], [2., 2., 2.]),  // enclosed only
        ([-2., 0., -2.], [5., 6., 2.]),  // medial footprint goes out a second side
        ([-2., 3.9, -2.], [2., 6., 2.]), // too little overlap for this profile
    ] {
        reject(
            &h,
            scene(Some(cuboid(lo, hi, [0; 3])), false, 1.)?,
            &front,
            o,
            "one inset transverse slab cut",
        )?;
    }
    for (i, (label, r)) in [("front", &front), ("rear", &rear), ("oblique", &oblique)]
        .into_iter()
        .enumerate()
    {
        let n = 1 + i as u64 * 4;
        let x = capture(
            &h,
            out,
            n,
            label,
            scene(Some(shape.clone()), false, 1.)?,
            r,
            o,
        )?;
        let y = capture(
            &h,
            out,
            n + 1,
            &format!("{label}-reverse"),
            scene(Some(shape.clone()), true, 1.)?,
            r,
            o,
        )?;
        assert!(
            x == y,
            "exact transported result changed with body ordering: {label}"
        );
        capture(
            &a,
            out,
            n + 2,
            &format!("{label}-black"),
            scene(Some(shape.clone()), false, 1.)?,
            r,
            o,
        )?;
        capture(
            &c,
            out,
            n + 3,
            &format!("{label}-conductor"),
            scene(Some(shape.clone()), false, 1.)?,
            r,
            o,
        )?;
    }
    capture(
        &h,
        out,
        18,
        "front-refracting",
        scene(Some(shape.clone()), false, 1.48)?,
        &front,
        o,
    )?;
    for (i, (label, host)) in [
        ("overview", &h),
        ("overview-black", &a),
        ("overview-conductor", &c),
    ]
    .into_iter()
    .enumerate()
    {
        capture(
            host,
            out,
            20 + i as u64,
            label,
            scene(Some(shape.clone()), false, 1.)?,
            &overview,
            o,
        )?;
    }
    Ok(())
}
