//! Native contact reflection and normal-incidence return energy witness.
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
    let mut g = cuboid([-24., -8., -16.], [24., 8., 16.], [0; 3]);
    g.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    g.transmission = Some(Transmission::new(Vec3::new(0.025, 0.015, 0.005), None)?);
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
fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_reflecting_contact NEW_OUTPUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let wide: ImageRequest = serde_json::from_value(
        json!({"width":256,"height":184,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":84.0,"fov":0.69}}),
    )?;
    let narrow: ImageRequest = serde_json::from_value(
        json!({"width":129,"height":95,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":84.0,"fov":0.008}}),
    )?;
    let o: JobOptions = serde_json::from_value(
        json!({"samples":48,"seed":37,"max_depth":12,"linear_exr":true,
       "lighting":{"environment":[0.85,0.88,0.92]}}),
    )?;
    let enclosed = cuboid([-7., -2., -5.], [7., 2., 5.], [0; 3]);
    let bonded = cuboid([-7., 8., -5.], [7., 12., 5.], [0; 3]);
    let h = wavefront::reflecting_contact_benchmark_host()?;
    let conductor = wavefront::conducting_contact_benchmark_host()?;
    let oblique: ImageRequest = serde_json::from_value(
        json!({"width":129,"height":95,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":0.30,"pitch":0.0,"distance":84.0,"fov":0.001}}),
    )?;
    let reverse_view: ImageRequest = serde_json::from_value(
        json!({"width":129,"height":95,"transparent_background":false,
       "background":[24,29,39],"camera":{"target":[0,0,0],"yaw":std::f64::consts::PI,"pitch":0.0,"distance":84.0,"fov":0.001}}),
    )?;

    let absorber = wavefront::absorbing_contact_benchmark_host()?;
    let standard = wavefront::host()?;
    reject(
        &standard,
        scene(Some(bonded.clone()), false, 1.48)?,
        &wide,
        o,
        "touching or overlapping",
    )?;
    reject(
        &h,
        scene(
            Some(cuboid([-7., 7., -5.], [7., 12., 5.], [0; 3])),
            false,
            1.48,
        )?,
        &wide,
        o,
        "strict enclosure or one exact inset bonded face",
    )?;
    reject(
        &h,
        scene(
            Some(cuboid([-7., 8., -5.], [7., 12., 5.], [3; 3])),
            false,
            1.48,
        )?,
        &wide,
        o,
        "ideal-black",
    )?;
    for (i, (label, stop)) in [("enclosed", enclosed), ("bonded", bonded)]
        .into_iter()
        .enumerate()
    {
        let n = 1 + i as u64 * 4;
        let a = capture(
            &h,
            out,
            n,
            label,
            scene(Some(stop.clone()), false, 1.48)?,
            &wide,
            o,
        )?;
        let b = capture(
            &h,
            out,
            n + 1,
            &format!("{label}-reverse"),
            scene(Some(stop.clone()), true, 1.48)?,
            &wide,
            o,
        )?;
        let c = capture(
            &absorber,
            out,
            n + 2,
            &format!("{label}-black"),
            scene(Some(stop.clone()), false, 1.48)?,
            &wide,
            o,
        )?;
        assert!(
            a == b && a != c,
            "contact reflection is missing or capture order sensitive"
        );
        capture(
            &h,
            out,
            n + 3,
            &format!("{label}-normal-reference"),
            scene(Some(stop.clone()), false, 1.)?,
            &narrow,
            o,
        )?;
        let n = 20 + i as u64 * 8;
        let a = capture(
            &conductor,
            out,
            n,
            &format!("{label}-conductor"),
            scene(Some(stop.clone()), false, 1.48)?,
            &wide,
            o,
        )?;
        let b = capture(
            &conductor,
            out,
            n + 1,
            &format!("{label}-conductor-reverse"),
            scene(Some(stop.clone()), true, 1.48)?,
            &wide,
            o,
        )?;
        assert!(
            a == b && a != c,
            "conductor reflection must be present and capture-order independent"
        );
        capture(
            &conductor,
            out,
            n + 2,
            &format!("{label}-conductor-normal"),
            scene(Some(stop.clone()), false, 1.)?,
            &narrow,
            o,
        )?;
        capture(
            &conductor,
            out,
            n + 3,
            &format!("{label}-conductor-oblique"),
            scene(Some(stop.clone()), false, 1.)?,
            &oblique,
            o,
        )?;
        capture(
            &conductor,
            out,
            n + 4,
            &format!("{label}-conductor-relative"),
            scene(Some(stop.clone()), false, 1.48)?,
            &narrow,
            o,
        )?;
        if label == "bonded" {
            capture(
                &conductor,
                out,
                n + 5,
                "bonded-conductor-exterior",
                scene(Some(stop), false, 1.48)?,
                &reverse_view,
                o,
            )?;
        }
    }
    Ok(())
}
