//! Isolated optical A/B for copy-only M2 repair candidates; never opens or changes a CAD design.
use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
fn add(m: &mut Mesh, tri: [Vec3; 3]) -> R<()> {
    let n = (tri[1] - tri[0])
        .cross(tri[2] - tri[0])
        .normalized()
        .ok_or("invalid witness triangle")?;
    let i = m.positions.len() as u32;
    m.positions.extend(tri);
    m.normals.extend([n; 3]);
    m.triangles.push([i, i + 1, i + 2]);
    m.tri_face.push(0);
    Ok(())
}
fn material(name: &str, m: Mesh, c: [u8; 3]) -> ProductMesh {
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color: c,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: Vec::new(),
    }
}
fn scene(path: &Path, ior: f64, absorb: [f64; 3]) -> R<ProductScene> {
    let data = fs::read(path)?;
    if data.len() != 8 + 50 * 36 || data.get(..8) != Some(b"PENCERT1") {
        return Err("unexpected M2 witness length".into());
    }
    let mut m = Mesh::default();
    for row in data[8..].chunks_exact(36) {
        let coord = |i: usize| {
            f64::from(f32::from_le_bytes(
                row[i * 4..i * 4 + 4].try_into().unwrap(),
            ))
        };
        add(
            &mut m,
            std::array::from_fn(|i| Vec3::new(coord(i * 3), coord(i * 3 + 1), coord(i * 3 + 2))),
        )?;
    }
    let mut glass = material("M2 optically certified copy", m, [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, ior)?);
    let [x, y, z] = absorb;
    glass.transmission =
        Some(Transmission::new(Vec3::new(x, y, z), None)?.with_shadow_transmission(true));
    let mut meshes = vec![glass];
    for (i, color) in [
        [26, 42, 62],
        [207, 175, 102],
        [44, 102, 105],
        [192, 199, 210],
        [88, 69, 117],
        [219, 185, 122],
        [30, 98, 124],
        [177, 81, 75],
        [192, 199, 210],
    ]
    .into_iter()
    .enumerate()
    {
        let x = i as f64 * 12. - 54.;
        let [a, b, c, d] = [
            [x, 15., -38.],
            [x + 12., 15., -38.],
            [x + 12., 15., 38.],
            [x, 15., 38.],
        ]
        .map(|p| Vec3::new(p[0], p[1], p[2]));
        let mut m = Mesh::default();
        add(&mut m, [a, b, c])?;
        add(&mut m, [a, c, d])?;
        meshes.push(material(&format!("witness {i}"), m, color));
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { meshes, bounds })
}
fn main() -> R<()> {
    let p = std::env::args_os().skip(1).collect::<Vec<_>>();
    if p.len() != 4 {
        return Err(
            "usage: penumbra_opus_filter_repair ORIGINAL.tri COPIES_DIR FILM.json NEW_OUT".into(),
        );
    }
    let output = Path::new(&p[3]);
    fs::create_dir(output)?;
    let spec: Value = serde_json::from_slice(&fs::read(&p[2])?)?;
    assert_eq!(spec["boundary"], "closed_mesh");
    assert_eq!(spec["shadow_transmission"], true);
    assert!(
        spec["thickness_mm"].as_f64().is_some_and(|x| x == 0.0) && spec["subsurface"].is_null()
    );
    let ior = spec["ior"].as_f64().ok_or("no authored IOR")?;
    let absorb = serde_json::from_value(spec["absorption_per_mm"].clone())?;
    let request: ImageRequest = serde_json::from_value(
        json!({"width":384,"height":248,"background":[18,23,31],
        "transparent_background":false,"camera":{"target":[0,0,0],"yaw":-0.18,"pitch":0.19,"distance":84,"fov":0.68}}),
    )?;
    let options: JobOptions = serde_json::from_value(
        json!({"samples":48,"seed":37,"max_depth":10,"linear_exr":true,
       "lighting":{"environment":[0.035,0.045,0.065],"directional_lights":[{"direction":[0.30,-0.90,0.32],"color":[1.0,0.96,0.87],"intensity":3.35}]}}),
    )?;
    let h = wavefront::straight_shadow_compatibility_benchmark_host()?;
    let rejected = h
        .prepare_submission(
            scene(Path::new(&p[0]), ior, absorb)?,
            request.clone(),
            options,
            None,
            CancelToken::default(),
        )
        .err()
        .ok_or("original self-contact was not refused")?;
    assert!(
        rejected
            .message
            .contains("self-intersection or non-topological contact"),
        "{rejected}"
    );
    let mut versions = Vec::new();
    for (n, mode) in ["rewired_original_vertices", "rewired_flat_cap"]
        .into_iter()
        .enumerate()
    {
        let model = scene(&Path::new(&p[1]).join(format!("{mode}.tri")), ior, absorb)?;
        let prep = h.prepare_submission(
            model,
            request.clone(),
            options,
            None,
            CancelToken::default(),
        )?;
        let job = h.submit_prepared(
            JobId {
                session: 2608,
                serial: n as u64 + 1,
                generation: 1,
            },
            1,
            prep,
        )?;
        let status = job.wait_timeout(Duration::from_secs(60))?;
        assert_eq!(
            status.progress.phase,
            Phase::Completed,
            "{mode}: {status:?}"
        );
        let frame = job.frame()?.ok_or("missing frame")?;
        let exr = frame.linear_exr().ok_or("missing master")?;
        fs::write(output.join(format!("{mode}.png")), frame.png())?;
        fs::write(output.join(format!("{mode}.exr")), exr)?;
        versions.push(exr.to_vec());
    }
    assert!(
        versions[0] != versions[1],
        "geometry proof did not distinguish the two copies"
    );
    println!("original refused; two copy-only optics images complete with same authored material");
    Ok(())
}
