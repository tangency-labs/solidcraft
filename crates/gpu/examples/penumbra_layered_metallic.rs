//! Small public fixture for the opt-in authored isotropic metallic/coat lane.
//! Native masters use a fixed directional emitter and one surface bounce,
//! so the corresponding pure closures provide a linear direct-light oracle.
//! The separate `--sky` mode witnesses continuation into a uniform sky.
use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    FaceAppearance, ProductMesh, ProductScene,
    job::{ImageHost, ImageRequest, JobId, JobOptions, Phase},
    transmission::Transmission,
};
use solidcraft_viewport::{Camera, clear_coat::ClearCoat, surface::OpaqueSurface};
use std::{
    error::Error,
    f64::consts::{PI, TAU},
    fs,
    path::Path,
    sync::Arc,
    time::Duration,
};
type R<T> = Result<T, Box<dyn Error>>;

fn scene(mesh: Mesh, surface: OpaqueSurface, face_override: bool) -> ProductScene {
    let faces = if face_override {
        vec![FaceAppearance {
            face: 0,
            color: [128; 3],
            opacity: 1.0,
            surface: Some(surface),
            transmission: None,
        }]
    } else {
        Vec::new()
    };
    ProductScene {
        bounds: mesh.bounds(),
        meshes: vec![ProductMesh {
            name: "Generic hand-finished coupon".into(),
            mesh: Arc::new(mesh),
            color: [128; 3],
            opacity: 1.0,
            surface: (!face_override).then_some(surface),
            transmission: None,
            faces,
        }],
    }
}

fn sphere() -> Mesh {
    let mut m = Mesh::default();
    let (wedges, rings) = (32_u32, 16_u32);
    for j in 0..=rings {
        let th = PI * f64::from(j) / f64::from(rings);
        for i in 0..wedges {
            let ph = TAU * f64::from(i) / f64::from(wedges);
            let d = Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos());
            m.normals.push(d);
            m.positions.push(d * 10.);
        }
    }
    for j in 0..rings {
        for i in 0..wedges {
            let a = j * wedges + i;
            let b = j * wedges + (i + 1) % wedges;
            let c = a + wedges;
            let d = b + wedges;
            if j > 0 {
                m.triangles.push([a, c, b]);
                m.tri_face.push(0);
            }
            if j + 1 < rings {
                m.triangles.push([b, c, d]);
                m.tri_face.push(0);
            }
        }
    }
    m
}

fn box_mesh() -> Mesh {
    Mesh {
        positions: [
            [-5., -4., -2.],
            [5., -4., -2.],
            [5., 4., -2.],
            [-5., 4., -2.],
            [-5., -4., 2.],
            [5., -4., 2.],
            [5., 4., 2.],
            [-5., 4., 2.],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z))
        .to_vec(),
        triangles: vec![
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
        ],
        tri_face: vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5],
        ..Default::default()
    }
}

fn surface(m: f64, coat: Option<ClearCoat>) -> R<OpaqueSurface> {
    let surface = OpaqueSurface::new(Vec3::new(0.73, 0.41, 0.17), m, 0.46, 1.52)?;
    Ok(coat.map_or(surface, |layer| surface.with_clear_coat(layer)))
}

fn capture(
    host: &ImageHost,
    name: &str,
    scene: ProductScene,
    req: &ImageRequest,
    opts: JobOptions,
    serial: u64,
    out: &Path,
) -> R<()> {
    let job = host.submit_with_options(
        JobId {
            session: 2741,
            serial,
            generation: 1,
        },
        1,
        scene,
        req.clone(),
        opts,
    )?;
    let result = job.wait_timeout(Duration::from_secs(30))?;
    if result.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", result.error).into());
    }
    let frame = job.frame()?.ok_or("missing native frame")?;
    fs::write(
        out.join(format!("{name}.exr")),
        frame.linear_exr().ok_or("missing master")?,
    )?;
    fs::write(out.join(format!("{name}.png")), frame.png())?;
    Ok(())
}

fn main() -> R<()> {
    let mut args = std::env::args_os().skip(1);
    let out = args
        .next()
        .ok_or("usage: penumbra_layered_metallic NEW_DIR [--sky]")?;
    let sky = match args.next() {
        None => false,
        Some(flag) if flag == "--sky" && args.next().is_none() => true,
        Some(_) => return Err("unrecognized witness mode".into()),
    };
    let out = Path::new(&out);
    fs::create_dir(out)?;
    let req = ImageRequest {
        width: 96,
        height: 72,
        transparent_background: true,
        background: [0; 3],
        studio_weights: None,
        environment: None,
        textures: None,
        integrator: Default::default(),
        raytrace: None,
        camera: Camera {
            target: Vec3::ZERO,
            yaw: 0.11,
            pitch: 1.04,
            distance: 76.,
            fov: 0.62,
            ..Default::default()
        },
    };
    let opts: JobOptions = serde_json::from_value(serde_json::json!({
        "samples":16, "max_depth":1, "seed":2627, "linear_exr":true,
        "lighting":{"environment":[0,0,0],"directional_lights":[
            {"direction":[0.27,0.24,0.93],"color":[1.,1.,1.],"intensity":1.0}
        ]}
    }))?;
    let ordinary = wavefront::tiled_final_host()?;
    let layered = wavefront::tiled_final_host_with_layered_metallic()?;
    let advertises = |host: &ImageHost, name: &str| -> R<bool> {
        let d = serde_json::to_value(host.descriptor()?)?;
        Ok(d["profiles"].as_array().is_some_and(|profiles| {
            profiles.iter().any(|p| {
                p["features"]
                    .as_array()
                    .is_some_and(|features| features.iter().any(|f| f.as_str() == Some(name)))
            })
        }))
    };
    assert!(advertises(&layered, "pbr")?);
    assert!(!advertises(&layered, "refraction")?);
    assert!(advertises(&ordinary, "refraction")?);

    let active_coat = ClearCoat::new(0.67, 0.32, 1.49)?;
    let zero_coat = ClearCoat::new(0.0, 0.32, 1.49)?;
    let mesh = sphere();

    let intermediate = scene(mesh.clone(), surface(0.5, Some(active_coat))?, false);
    let prepared = |host: &ImageHost, scene: ProductScene, options| {
        host.prepare_submission(
            scene,
            req.clone(),
            options,
            None,
            solidcraft_render::job::CancelToken::default(),
        )
    };
    assert!(
        prepared(&ordinary, intermediate.clone(), opts).is_err(),
        "ordinary host implicitly admitted a mixed finish"
    );
    drop(prepared(&layered, intermediate, opts)?);

    // A real, closed dielectric control is accepted by the stock optical
    // path. The newly admitted scalar opaque material does not turn a mixed
    // metallic glass request into implicit pure glass or pure metal.
    let mut glass = scene(box_mesh(), surface(0., None)?, false);
    glass.meshes[0].transmission = Some(Transmission::new(Vec3::ZERO, None)?);
    let optical = JobOptions {
        max_depth: 4,
        ..opts
    };
    let optical_view = ImageRequest {
        transparent_background: false,
        ..req.clone()
    };
    drop(ordinary.prepare_submission(
        glass.clone(),
        optical_view.clone(),
        optical,
        None,
        solidcraft_render::job::CancelToken::default(),
    )?);
    glass.meshes[0].surface = Some(surface(0.5, None)?);
    assert!(
        layered
            .prepare_submission(
                glass,
                optical_view,
                optical,
                None,
                solidcraft_render::job::CancelToken::default(),
            )
            .is_err(),
        "mixed optical material was silently accepted"
    );

    assert!(
        prepared(
            &layered,
            scene(mesh.clone(), surface(0.5, Some(active_coat))?, false),
            JobOptions {
                metal_energy_compensation: true,
                ..opts
            },
        )
        .is_err(),
        "layered qualification silently admitted metal compensation"
    );

    if sky {
        let sky_options: JobOptions = serde_json::from_value(serde_json::json!({
            "samples":128, "max_depth":2, "seed":2627, "linear_exr":true,
            "lighting":{"environment":[1,1,1]}
        }))?;
        for (i, (family, coat)) in [("uncoated", None), ("coated", Some(active_coat))]
            .into_iter()
            .enumerate()
        {
            for (j, weight) in [0, 50, 100].into_iter().enumerate() {
                capture(
                    &layered,
                    &format!("sky-{family}-{weight:03}"),
                    scene(
                        mesh.clone(),
                        surface(f64::from(weight) / 100., coat)?,
                        false,
                    ),
                    &req,
                    sky_options,
                    (3 * i + j) as u64 + 1,
                    out,
                )?;
            }
        }
        capture(
            &layered,
            "sky-depth-one",
            scene(mesh, surface(0.5, Some(active_coat))?, false),
            &req,
            JobOptions {
                max_depth: 1,
                ..sky_options
            },
            7,
            out,
        )?;
        return Ok(());
    }

    let mut serial = 0;
    for (family, coat) in [("uncoated", None), ("coated", Some(active_coat))] {
        for (code, m) in [(0, 0.), (20, 0.2), (50, 0.5), (80, 0.8), (100, 1.)] {
            serial += 1;
            let s = scene(mesh.clone(), surface(m, coat)?, false);
            capture(
                &layered,
                &format!("{family}-{code:03}"),
                s.clone(),
                &req,
                opts,
                serial,
                out,
            )?;
            if code == 0 || code == 100 {
                serial += 1;
                capture(
                    &ordinary,
                    &format!("{family}-{code:03}-stock"),
                    s,
                    &req,
                    opts,
                    serial,
                    out,
                )?;
            }
        }
    }
    capture(
        &layered,
        "uncoated-050-zero-coat",
        scene(mesh.clone(), surface(0.5, Some(zero_coat))?, false),
        &req,
        opts,
        serial + 1,
        out,
    )?;
    capture(
        &layered,
        "coated-050-per-face",
        scene(mesh, surface(0.5, Some(active_coat))?, true),
        &req,
        opts,
        serial + 2,
        out,
    )?;
    Ok(())
}
