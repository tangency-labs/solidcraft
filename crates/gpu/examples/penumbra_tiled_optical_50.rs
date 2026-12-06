//! Fifty disjoint optical bodies through the native tiled final ImageHost.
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
const WIDTH: u32 = 287;
const HEIGHT: u32 = 151;

fn tri(m: &mut Mesh, t: [Vec3; 3]) {
    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized().unwrap();
    let at = m.positions.len() as u32;
    m.positions.extend(t);
    m.normals.extend([n; 3]);
    m.triangles.push([at, at + 1, at + 2]);
    m.tri_face.push(0);
}
fn center(i: usize) -> Vec3 {
    Vec3::new((i % 10) as f64 * 14. - 63., (i / 10) as f64 * 14. - 28., 0.)
}
fn body(i: usize, mesh: bool, modified: bool, overlap: bool, high_shadow: bool) -> R<ProductMesh> {
    let pos = if overlap && i == 49 {
        center(48)
    } else {
        center(i)
    };
    let points = [
        [-4., -4., -2.],
        [4., -4., -2.],
        [4., 4., -2.],
        [-4., 4., -2.],
        [-4., -4., 2.],
        [4., -4., 2.],
        [4., 4., 2.],
        [-4., 4., 2.],
    ]
    .map(|[a, b, c]| pos + Vec3::new(a, b, c));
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
        let [a, b, c] = f.map(|j| points[j]);
        if mesh {
            let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
            for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                tri(&mut m, t);
            }
        } else {
            tri(&mut m, [a, b, c]);
        }
    }
    let absorption = Vec3::new(if modified && i == 49 { 0.6 } else { 0.035 }, 0.06, 0.11);
    Ok(ProductMesh {
        name: format!("Glass witness {i:02}"),
        mesh: Arc::new(m),
        color: [180; 3],
        opacity: 1.,
        surface: Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.0)?),
        transmission: Some(
            Transmission::new(absorption, None)?.with_shadow_transmission(high_shadow && i == 49),
        ),
        faces: vec![],
    })
}
fn scene(
    n: usize,
    mesh: bool,
    modified: bool,
    reverse: bool,
    overlap: bool,
    high_shadow: bool,
) -> R<ProductScene> {
    let mut m = Mesh::default();
    let [a, b, c, d] = [
        [-80., -41., -10.],
        [80., -41., -10.],
        [80., 41., -10.],
        [-80., 41., -10.],
    ]
    .map(|[a, b, c]| Vec3::new(a, b, c));
    tri(&mut m, [a, b, c]);
    tri(&mut m, [a, c, d]);
    let mut meshes = (0..n)
        .map(|i| body(i, mesh, modified, overlap, high_shadow))
        .collect::<R<Vec<_>>>()?;
    if reverse {
        meshes.reverse();
    }
    meshes.push(ProductMesh {
        name: "Matte receiver".into(),
        mesh: Arc::new(m),
        color: [212, 210, 204],
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    });
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}

/// Controlled similarity transform: positions and pinhole/ortho camera
/// distance scale together, while Beer coefficients scale inversely.
fn dispersed(scale: f64, modified: bool, reverse: bool) -> R<ProductScene> {
    let mut scene = scene(50, true, modified, reverse, false, false)?;
    let mut bounds = Aabb3::EMPTY;
    for mesh in &mut scene.meshes {
        for p in &mut Arc::make_mut(&mut mesh.mesh).positions {
            *p = *p * scale;
        }
        if let Some(t) = mesh.transmission {
            mesh.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
            mesh.transmission = Some(Transmission::new(t.extinction() * scale.recip(), None)?);
        }
        bounds = bounds.union(&mesh.mesh.bounds());
    }
    scene.bounds = bounds;
    Ok(scene)
}

fn render(
    h: &ImageHost,
    out: &Path,
    name: &str,
    id: u64,
    scene: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<()> {
    let p = h.prepare_submission(scene, r.clone(), o, None, CancelToken::default())?;
    let j = h.submit_prepared(
        JobId {
            session: 2609,
            serial: id,
            generation: 1,
        },
        1,
        p,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{name}: {st:?}");
    let f = j.frame()?.ok_or("missing frame")?;
    fs::write(out.join(format!("{name}.png")), f.png())?;
    fs::write(
        out.join(format!("{name}.exr")),
        f.linear_exr().ok_or("missing EXR")?,
    )?;
    Ok(())
}
fn refuse(h: &ImageHost, scene: ProductScene, r: &ImageRequest, o: JobOptions, msg: &str) -> R<()> {
    let error = h
        .prepare_submission(scene, r.clone(), o, None, CancelToken::default())
        .err()
        .ok_or("unexpected admission")?;
    assert!(error.to_string().contains(msg), "{error:?}");
    Ok(())
}
fn main() -> R<()> {
    let arg = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_tiled_optical_50 OUT_DIR")?;
    let out = Path::new(&arg);
    fs::create_dir(out)?;
    let host = wavefront::tiled_final_strict_host()?;
    let standard = wavefront::host()?;
    let r: ImageRequest = serde_json::from_value(json!({
        "width":WIDTH,"height":HEIGHT,"transparent_background":false,"background":[18,20,22],
        "camera":{"target":[0,0,0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":100.0,"fov":0.0},
    }))?;
    let o: JobOptions = serde_json::from_value(json!({
        "samples":4,"seed":37,"max_depth":12,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.6,0.0,0.8],"color":[1.,1.,1.],"intensity":1.0}]}
    }))?;
    refuse(
        &standard,
        scene(50, false, false, false, false, false)?,
        &r,
        o,
        "at most four",
    )?;
    refuse(
        &host,
        scene(51, true, false, false, false, false)?,
        &r,
        o,
        "at most 50",
    )?;
    refuse(
        &host,
        scene(50, true, false, false, true, false)?,
        &r,
        o,
        "rejects touching or overlapping surfaces (render.scene indices: optical body 48, other body 49)",
    )?;
    let mut finite = serde_json::to_value(o)?;
    finite["lighting"] = json!({"environment":[0,0,0],"area_lights":[{"center":[0,0,90],
        "u":[15,0,0],"v":[0,15,0],"radiance":[3.0,3.0,3.0]}]});
    refuse(
        &host,
        scene(50, true, false, false, false, true)?,
        &r,
        serde_json::from_value(finite)?,
        "directional only",
    )?;
    for (name, id, tessellated, modified, reverse, shadow) in [
        ("analytic", 1, false, false, false, false),
        ("analytic-last-tint", 2, false, true, false, false),
        ("analytic-reversed", 3, false, false, true, false),
        ("mesh-shadow-off", 4, true, false, false, false),
        ("mesh-only-last-shadow", 5, true, false, false, true),
        ("mesh-only-last-shadow-reversed", 6, true, false, true, true),
    ] {
        render(
            &host,
            out,
            name,
            id,
            scene(50, tessellated, modified, reverse, false, shadow)?,
            &r,
            o,
        )?;
    }
    let mut angled = r.clone();
    angled.camera.pitch = 1.48;
    let mut longer = o;
    longer.samples = 24;
    for (id, name, changed) in [
        (7, "actual-index-angled", false),
        (8, "actual-index-last-tint", true),
    ] {
        let mut scene = scene(50, false, changed, false, false, false)?;
        for body in &mut scene.meshes[..50] {
            body.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
        }
        render(&host, out, name, id, scene, &angled, longer)?;
    }
    let area_options = |center: [f64; 3]| -> R<JobOptions> {
        let mut v = serde_json::to_value(o)?;
        v["lighting"] = json!({"environment":[0.10,0.10,0.10],"area_lights":[{
            "center":center,"u":[12.,12.,0.],"v":[0.,0.,10.],"radiance":[3.,3.,3.]
        }]});
        Ok(serde_json::from_value(v)?)
    };
    render(
        &host,
        out,
        "rectangle-plane-clear",
        13,
        scene(1, true, false, false, false, false)?,
        &r,
        area_options([-53., -38., 0.])?,
    )?;
    refuse(
        &host,
        scene(1, true, false, false, false, false)?,
        &r,
        area_options([-63., -28., 0.])?,
        "finite emitter bounds disjoint",
    )?;
    let mut far = angled.clone();
    far.camera.distance *= 16.;
    for (id, name, scale, changed, reverse, request) in [
        (9, "distributed-control", 1., false, false, &angled),
        (10, "distributed-50", 16., false, false, &far),
        (11, "distributed-50-reversed", 16., false, true, &far),
        (12, "distributed-50-last-tint", 16., true, false, &far),
    ] {
        render(
            &host,
            out,
            name,
            id,
            dispersed(scale, changed, reverse)?,
            request,
            longer,
        )?;
    }
    refuse(
        &host,
        dispersed(64., false, false)?,
        &far,
        longer,
        "bounded camera-relative shell",
    )?;
    println!(
        "50 disjoint optical bodies, analytic event range, high-only mask, and guarded negatives completed"
    );
    Ok(())
}
