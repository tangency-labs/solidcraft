//! Physical finite rectangle transport through a closed glass mesh.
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

type R<T> = Result<T, Box<dyn Error>>;
const W: usize = 264;
const H: usize = 40;

fn body(name: &str, faces: impl IntoIterator<Item = [Vec3; 3]>, color: [u8; 3]) -> ProductMesh {
    let mut m = Mesh::default();
    for row in faces {
        let n = (row[1] - row[0])
            .cross(row[2] - row[0])
            .normalized()
            .unwrap();
        let k = m.positions.len() as u32;
        m.positions.extend(row);
        m.normals.extend([n; 3]);
        m.triangles.push([k, k + 1, k + 2]);
        m.tri_face.push(0);
    }
    ProductMesh {
        name: name.into(),
        mesh: Arc::new(m),
        color,
        opacity: 1.,
        surface: None,
        transmission: None,
        faces: Vec::new(),
    }
}
fn scene(receiver: u8, shadow: bool) -> R<ProductScene> {
    let [a, b, c, d, e, f, g, h] = [
        [-6., -6., -1.],
        [6., -6., -1.],
        [6., 6., -1.],
        [-6., 6., -1.],
        [-6., -6., 1.],
        [6., -6., 1.],
        [6., 6., 1.],
        [-6., 6., 1.],
    ]
    .map(|[x, y, z]| Vec3::new(x, y, z));
    let faces = [
        [a, c, b],
        [a, d, c],
        [e, f, g],
        [e, g, h],
        [a, b, f],
        [a, f, e],
        [b, c, g],
        [b, g, f],
        [c, d, h],
        [c, h, g],
        [d, a, e],
        [d, e, h],
    ];
    let subdivided = faces.into_iter().flat_map(|[a, b, c]| {
        let [ab, bc, ca] = [(a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5];
        [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ca, ab, bc]]
    });
    let mut glass = body("Closed optical slab mesh", subdivided, [0; 3]);
    glass.surface = Some(OpaqueSurface::new(Vec3::ZERO, 0., 0.5, 1.52)?);
    glass.transmission = Some(
        Transmission::new(Vec3::new(0.06, 0.12, 0.20), None)?.with_shadow_transmission(shadow),
    );
    let [a, b, c, d] = [
        [-5., -5., -4.],
        [5., -5., -4.],
        [5., 5., -4.],
        [-5., 5., -4.],
    ]
    .map(|[x, y, z]| Vec3::new(x, y, z));
    let matte = body("Receiver", [[a, b, c], [a, c, d]], [receiver; 3]);
    let meshes = vec![glass, matte];
    let bounds = meshes
        .iter()
        .fold(Aabb3::EMPTY, |b, m| b.union(&m.mesh.bounds()));
    Ok(ProductScene { bounds, meshes })
}
fn options(light: Value) -> R<JobOptions> {
    Ok(serde_json::from_value(
        json!({"samples":128,"seed":1221,"max_depth":12,"linear_exr":true,"lighting":light}),
    )?)
}
fn submit(
    host: &ImageHost,
    out: &Path,
    label: &str,
    serial: u64,
    scene: ProductScene,
    r: &ImageRequest,
    o: JobOptions,
) -> R<Vec<u8>> {
    let prepared = host.prepare_submission(scene, r.clone(), o, None, CancelToken::default())?;
    let job = host.submit_prepared(
        JobId {
            session: 29061,
            serial,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let st = job.wait_timeout(Duration::from_secs(120))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{label}: {st:?}");
    let frame = job.frame()?.ok_or("missing rectangle transport output")?;
    let master = frame.linear_exr().ok_or("missing linear master")?;
    fs::write(out.join(format!("{label}.exr")), master)?;
    fs::write(out.join(format!("{label}.png")), frame.png())?;
    Ok(master.to_vec())
}
fn mean_rgb(master: &[u8]) -> [f64; 3] {
    // Uncompressed A,B,G,R scanlines from solidcraft-render. Read last
    // H fixed-size chunks in their writer order and verify each row header.
    let stride = 8 + 16 * W;
    let start = master.len() - H * stride;
    let mut sum = [0.; 3];
    for (y, row) in master[start..].chunks_exact(stride).enumerate() {
        let word = |i| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        assert_eq!((word(0) as usize, word(4) as usize), (y, 16 * W));
        for (c, total) in sum.iter_mut().enumerate() {
            for x in 0..W {
                let v = f32::from_bits(word(8 + (3 - c) * 4 * W + 4 * x));
                assert!(v.is_finite() && v >= 0.);
                *total += f64::from(v);
            }
        }
    }
    sum.map(|v| v / (W * H) as f64)
}
fn refused(host: &ImageHost, r: &ImageRequest, o: JobOptions) -> R<String> {
    Ok(host
        .prepare_submission(
            scene(180, true)?,
            r.clone(),
            o,
            None,
            CancelToken::default(),
        )
        .err()
        .ok_or("unsupported fixture was admitted")?
        .message)
}

fn main() -> R<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if !matches!(args.len(), 1 | 2) {
        return Err("usage: penumbra_tiled_rectangular_glass OUT_DIR [SAVED_SETUP_JSON]".into());
    }
    let out = Path::new(&args[0]);
    fs::create_dir(out)?;
    let r: ImageRequest = serde_json::from_value(json!({
        "width":W,"height":H,"background":[0,0,0],"transparent_background":false,
        "camera":{"target":[0,0,0],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":22.0,"fov":0.022}
    }))?;
    let lighting = |scale| {
        json!({"environment":[0,0,0],"area_lights":[{
            "center":[0,0,7],"u":[4,0,0],"v":[0,-4,0],
            "radiance":[scale,scale,scale]
        }]})
    };
    let o = options(lighting(3.0))?;
    let host = wavefront::tiled_final_host_with_rectangular_glass()?;
    let old = wavefront::tiled_final_strict_host()?;
    assert!(refused(&old, &r, o)?.contains("directional only"));
    let mut mixed = lighting(3.0);
    mixed["punctual_lights"] = json!([{"position_mm":[0,0,8],
        "color":[1.,1.,1.],"intensity":1.,"reference_distance_mm":1.,"minimum_distance_mm":0.1}]);
    assert!(refused(&host, &r, options(mixed)?)?.contains("1 point/spot"));
    let authored = submit(
        &host,
        out,
        "refracted-rectangle",
        1,
        scene(196, true)?,
        &r,
        o,
    )?;
    let resilient = wavefront::tiled_final_host()?;
    let ordinary = submit(&resilient, out, "resilient-separated", 9, scene(196, true)?, &r, o)?;
    assert_eq!(authored, ordinary, "resilience must not change disjoint finite-light optics");
    let no_flag = submit(
        &host,
        out,
        "plain-bsdf-control",
        2,
        scene(196, false)?,
        &r,
        o,
    )?;
    assert_eq!(
        authored, no_flag,
        "area-light transport changed when the saved flag selected the same physical estimator"
    );
    let dark = submit(
        &host,
        out,
        "black-receiver-control",
        3,
        scene(0, true)?,
        &r,
        o,
    )?;
    let bright = submit(
        &host,
        out,
        "twice-the-source",
        4,
        scene(196, true)?,
        &r,
        options(lighting(6.0))?,
    )?;
    let off = submit(
        &host,
        out,
        "zero-source",
        5,
        scene(196, true)?,
        &r,
        options(lighting(0.0))?,
    )?;
    let (a, b, c) = (mean_rgb(&authored), mean_rgb(&dark), mean_rgb(&bright));
    let transmitted = std::array::from_fn::<_, 3, _>(|i| a[i] - b[i]);
    assert!(
        transmitted[0] > transmitted[1] && transmitted[1] > transmitted[2] && transmitted[2] > 0.02,
        "receiver did not measure its expected transmitted and spectrally absorbed contribution: {transmitted:?}"
    );
    assert_eq!(mean_rgb(&off), [0.; 3]);
    for i in 0..3 {
        assert!((c[i] - 2. * a[i]).abs() < 1e-6);
    }
    println!("RECTANGULAR_GLASS_PASS mean_transmitted={transmitted:?} linear_response=true");
    if let Some(path) = args.get(1) {
        let saved: Value = serde_json::from_slice(&fs::read(path)?)?;
        let lighting = saved
            .pointer("/setup/job/options/lighting")
            .ok_or("saved shot has no lighting")?;
        let n = lighting["punctual_lights"]
            .as_array()
            .ok_or("saved rig has no delta inventory")?
            .len();
        let error = refused(&host, &r, options(lighting.clone())?)?;
        assert!(error.contains(&format!("{n} point/spot")), "{error}");
        println!("SAVED_RIG_UNCHANGED delta_emitters={n}");
    }
    Ok(())
}
