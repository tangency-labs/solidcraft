//! Measured first-through point/spot witness in the registered tiled engine.
use serde_json::json;
use solidcraft_geom::{Aabb3, Mesh, MeshGeom, Vec3Geom};
use solidcraft_gpu::wavefront::{self, CurvedContactPair, RoughBondConductor};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::surface::OpaqueSurface;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const W: usize = 264;
const H: usize = 24;

fn subdivide([a, b, c]: [Vec3; 3]) -> [[Vec3; 3]; 4] {
    let (u, v, w) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
    [[a, u, w], [u, b, v], [w, v, c], [w, u, v]]
}
fn slab(mesh: bool) -> Vec<[Vec3; 3]> {
    let v = [
        [-18., -18., -3.],
        [18., -18., -3.],
        [18., 18., -3.],
        [-18., 18., -3.],
        [-18., -18., 3.],
        [18., -18., 3.],
        [18., 18., 3.],
        [-18., 18., 3.],
    ]
    .map(|[a, b, c]| Vec3::new(a, b, c));
    let faces = [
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
    ]
    .map(|r| r.map(|i| v[i]));
    if mesh {
        faces.into_iter().flat_map(subdivide).collect()
    } else {
        faces.to_vec()
    }
}
fn round() -> Vec<[Vec3; 3]> {
    let project = |p: Vec3| p.normalized().unwrap() * 14.;
    let mut faces = Vec::new();
    for x in [-1., 1.] {
        for y in [-1., 1.] {
            for z in [-1., 1.] {
                let c = [Vec3::X * x, Vec3::Y * y, Vec3::Z * z];
                for mut t in subdivide(c).map(|row| row.map(project)) {
                    if (t[1] - t[0]).cross(t[2] - t[0]).dot(t[0]) < 0. {
                        t.swap(1, 2);
                    }
                    faces.push(t);
                }
            }
        }
    }
    faces
}
fn plane(z: f64, half: f64) -> [[Vec3; 3]; 2] {
    let [a, b, c, d] = [[-half, -half], [half, -half], [half, half], [-half, half]]
        .map(|[x, y]| Vec3::new(x, y, z));
    [[a, b, c], [a, c, d]]
}
fn body(name: &str, faces: impl IntoIterator<Item = [Vec3; 3]>, color: [u8; 3]) -> ProductMesh {
    let mut mesh = Mesh::default();
    for t in faces {
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalized().unwrap();
        let k = mesh.positions.len() as u32;
        mesh.positions.extend(t);
        mesh.normals.extend([n; 3]);
        mesh.triangles.push([k, k + 1, k + 2]);
        mesh.tri_face.push(0);
    }
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(mesh),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: vec![],
    }
}
fn scene(kind: u32, blocker: Option<f64>, reverse: bool) -> R<ProductScene> {
    let mut glass = body(
        "Optical object",
        if kind == 2 { round() } else { slab(kind == 1) },
        [0; 3],
    );
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.012, 0.023, 0.034), None)?.with_shadow_transmission(true),
    );
    let mut meshes = vec![glass, body("Measured receiver", plane(-22., 9.), [200; 3])];
    if reverse {
        meshes.reverse();
    }
    if let Some(z) = blocker {
        meshes.push(body("Opaque screen", plane(z, 17.), [0; 3]));
    }
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { bounds, meshes })
}
fn options(spot: Option<[f64; 3]>) -> R<JobOptions> {
    let mut light = json!({"position_mm":[2.0,1.1,28.0],"color":[1.0,0.8,0.6],
        "intensity":54.0,"reference_distance_mm":4.0,"minimum_distance_mm":0.1});
    if let Some(axis) = spot {
        light["cone"] = json!({"emitted_axis":axis,"inner_half_angle_radians":0.1,"outer_half_angle_radians":0.4});
    }
    Ok(serde_json::from_value(
        json!({"seed":473,"samples":2,"max_depth":6,"linear_exr":true,
         "lighting":{"environment":[0,0,0],"punctual_lights":[light]}}),
    )?)
}
fn submit(
    h: &ImageHost,
    out: &Path,
    label: &str,
    i: u64,
    s: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prepared = h.prepare_submission(s, r.clone(), o, None, CancelToken::default())?;
    let j = h.submit_prepared(
        JobId {
            session: 29067,
            serial: i,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{label}: {:?}", st.error).into());
    }
    let frame = j.frame()?.ok_or("missing native witness frame")?;
    let exr = frame.linear_exr().ok_or("missing native witness EXR")?;
    fs::write(out.join(format!("{label}.exr")), exr)?;
    fs::write(out.join(format!("{label}.png")), frame.png())?;
    Ok(exr.to_vec())
}
fn inspect(exr: &[u8]) -> ([f64; 3], usize) {
    // All files in the witness are uncompressed A/B/G/R scanlines.
    let stride = 8 + W * 16;
    let mut sum = [0.; 3];
    let mut positives = 0;
    for (y, row) in exr[exr.len() - H * stride..]
        .chunks_exact(stride)
        .enumerate()
    {
        let word = |i| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        assert_eq!((word(0) as usize, word(4) as usize), (y, W * 16));
        for x in 0..W {
            assert_eq!(f32::from_bits(word(8 + x * 4)), 1.);
            for (c, total) in sum.iter_mut().enumerate() {
                let v = f32::from_bits(word(8 + ((3 - c) * W + x) * 4));
                assert!(v.is_finite() && v >= 0.);
                *total += f64::from(v);
                if c == 0 && v > 0. {
                    positives += 1;
                }
            }
        }
    }
    (sum.map(|n| n / (W * H) as f64), positives)
}

fn retained_faces(path: &Path) -> R<Vec<[Vec3; 3]>> {
    if !(44..=8 + 8192 * 36).contains(&fs::metadata(path)?.len()) {
        return Err("unbounded retained mesh".into());
    }
    let raw = fs::read(path)?;
    if !raw.starts_with(b"PENCERT1") || !(raw.len() - 8).is_multiple_of(36) {
        return Err("invalid retained mesh packet".into());
    }
    raw[8..]
        .chunks_exact(36)
        .map(|row| {
            let p = |i: usize| {
                let at = |j| f32::from_le_bytes(row[j..j + 4].try_into().unwrap()) as f64;
                Vec3::new(at(i), at(i + 4), at(i + 8))
            };
            let face = [p(0), p(12), p(24)];
            if face
                .iter()
                .any(|v| ![v.x, v.y, v.z].into_iter().all(f64::is_finite))
            {
                return Err("nonfinite retained geometry".into());
            }
            Ok(face)
        })
        .collect()
}

fn run_retained(out: &Path, args: &[std::ffi::OsString]) -> R<()> {
    let config = std::path::Path::new(&args[3]);
    if fs::metadata(config)?.len() > 4096 {
        return Err("unbounded retained point witness".into());
    }
    let probe: serde_json::Value = serde_json::from_slice(&fs::read(config)?)?;
    let receiver: [f64; 3] = serde_json::from_value(probe["receiver"].clone())?;
    if !receiver.into_iter().all(f64::is_finite) {
        return Err("nonfinite receiver".into());
    }
    let center = Vec3::new(receiver[0], receiver[1], receiver[2]);
    let gfaces = retained_faces(Path::new(&args[1]))?;
    let mfaces = retained_faces(Path::new(&args[2]))?;
    let mut glass = body("Retained closed glass", gfaces, [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.54)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.012, 0.009, 0.006), None)?.with_shadow_transmission(true),
    );
    let mut metal = body("Retained metal support", mfaces, [158, 160, 169]);
    let finish = OpaqueSurface::new(Vec3::new(0.52, 0.53, 0.55), 1., 0.53, 1.5)?;
    metal.surface = Some(finish);
    let matte = body(
        "Measured receiver",
        plane(0., 2.).map(|row| row.map(|p| p + center)),
        [210; 3],
    );
    let pair = CurvedContactPair {
        glass_name: glass.name.clone(),
        support_name: metal.name.clone(),
        conductor: RoughBondConductor::from_bulk_finish(
            finish,
            [2.7541554, 2.6111236, 2.3442123],
            [3.8322072, 3.6022472, 3.1544778],
        )?,
    };
    let meshes = vec![glass, metal, matte];
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    let s = ProductScene { bounds, meshes };
    let r: ImageRequest = serde_json::from_value(json!({
        "width":W,"height":H,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":receiver,"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.007}
    }))?;
    let o: JobOptions = serde_json::from_value(
        json!({"seed":473,"samples":1,"max_depth":6,"linear_exr":true,
        "lighting":{"environment":[0,0,0],"punctual_lights":[probe["light"].clone()]}}),
    )?;
    let host = wavefront::tiled_delta_mesh_witness_host(
        "Measured receiver".into(),
        Some(pair),
        probe["scout"]
            .as_array()
            .map(|_| serde_json::from_value::<[f64; 3]>(probe["scout"].clone()))
            .transpose()?
            .map(|[x, y, z]| Vec3::new(x, y, z)),
    )?;
    let master = submit(&host, out, "retained-authored-point", 1, s.clone(), &r, o)?;
    let (rgb, visible) = inspect(&master);
    println!(
        "RETAINED_NATIVE_DELTA visible_pixels={visible}/{} mean_rgb={rgb:?}",
        W * H
    );
    if visible == 0 || rgb[0] <= 0. {
        return Err("no retained, native refracted path found in the bounded witness".into());
    }
    let mut reversed = s;
    reversed.meshes.reverse();
    let reverse = submit(
        &host,
        out,
        "retained-authored-point-reversed",
        2,
        reversed,
        &r,
        o,
    )?;
    assert_eq!(
        master, reverse,
        "retained delta receipt depends on body packing order"
    );
    Ok(())
}

fn main() -> R<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !matches!(args.len(), 1 | 4) {
        return Err(
            "usage: penumbra_tiled_delta_mesh OUT_DIR [GLASS_PACKET SUPPORT_PACKET RECEIVER_JSON]"
                .into(),
        );
    }
    let out = Path::new(&args[0]);
    fs::create_dir(out)?;
    if args.len() == 4 {
        return run_retained(out, &args);
    }
    let r: ImageRequest = serde_json::from_value(json!({
        "width":W,"height":H,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[3.1,2.1,-22.0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,
                  "distance":2.5,"fov":0.033}
    }))?;
    let h = wavefront::tiled_delta_mesh_witness_host("Measured receiver".into(), None, None)?;
    let old = wavefront::tiled_final_host_with_rectangular_glass()?;
    let point = options(None)?;
    assert!(
        old.prepare_submission(
            scene(2, None, false)?,
            r.clone(),
            point,
            None,
            CancelToken::default()
        )
        .err()
        .ok_or("ordinary renderer admitted mesh delta")?
        .message
        .contains("point/spot")
    );
    let analytic = wavefront::finite_slab_transmission_benchmark_host()?;
    let a = submit(
        &analytic,
        out,
        "analytic-slab",
        1,
        scene(0, None, false)?,
        &r,
        point,
    )?;
    let v = submit(
        &h,
        out,
        "discovered-slab",
        2,
        scene(1, None, false)?,
        &r,
        point,
    )?;
    let (am, ac) = inspect(&a);
    let (vm, vc) = inspect(&v);
    assert_eq!(ac, W * H);
    assert!(vc >= W * H - 2, "missed declared glass mesh paths: {vc}");
    let discrepancy = am
        .into_iter()
        .zip(vm)
        .map(|(x, y)| (x - y).abs())
        .fold(0., f64::max);
    assert!(
        discrepancy < 5e-5,
        "planar witness differs from analytic {am:?} vs {vm:?}"
    );

    let c = submit(
        &h,
        out,
        "discovered-curved",
        3,
        scene(2, None, false)?,
        &r,
        point,
    )?;
    let reverse = submit(
        &h,
        out,
        "reversed-curved",
        4,
        scene(2, None, true)?,
        &r,
        point,
    )?;
    assert_eq!(c, reverse);
    let (cm, cc) = inspect(&c);
    assert!(
        cc > W * H * 8 / 10 && cm[0] > 0.001,
        "no reliable curved witness {cc} {cm:?}"
    );

    let blocked = submit(
        &h,
        out,
        "blocked-curved",
        5,
        scene(2, Some(-17.), false)?,
        &r,
        point,
    )?;
    assert_eq!(inspect(&blocked), ([0.; 3], 0));
    let caustic_blocked = submit(
        &h,
        out,
        "blocked-after-glass",
        8,
        scene(2, Some(17.), false)?,
        &r,
        point,
    )?;
    assert_eq!(inspect(&caustic_blocked), ([0.; 3], 0));
    assert!(
        h.prepare_submission(
            scene(2, Some(0.), false)?,
            r.clone(),
            point,
            None,
            CancelToken::default()
        )
        .err()
        .ok_or("an unknown opaque body was allowed inside the glass")?
        .message
        .contains("overlapping")
    );
    let outside = submit(
        &h,
        out,
        "spot-outside",
        6,
        scene(2, None, false)?,
        &r,
        options(Some([1., 0., 0.]))?,
    )?;
    assert_eq!(inspect(&outside), ([0.; 3], 0));
    let inside = submit(
        &h,
        out,
        "spot-inside",
        7,
        scene(2, None, false)?,
        &r,
        options(Some([0., 0., -1.]))?,
    )?;
    assert!(inspect(&inside).0[0] > 0.001);
    println!(
        "TILED_DELTA_MESH_PASS slab_pixels={vc} curved_pixels={cc} planar_mean_error={discrepancy:.9e} blocked_and_outside=0 curved_mean_rgb={cm:?}"
    );
    Ok(())
}
