//! Native synthetic capacity/coverage check: authored Opus is not a test asset.
use solidcraft_geom::{Aabb3, Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        CancelToken, ImageRequest, JobId, JobOptions, Phase,
        textures::{BaseColorMode, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    },
    texture_input::MapRole,
};
use solidcraft_viewport::Camera;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

const BODIES: usize = 511;
const TRIANGLES: usize = 729_874;
fn fixture(count: usize) -> ProductScene {
    assert_eq!(count % 2, 0);
    let quads = count / 2;
    let mut bounds = Aabb3::EMPTY;
    let meshes = (0..BODIES)
        .map(|id| {
            let q = quads / BODIES + usize::from(id < quads % BODIES);
            let x = f64::from((id % 31) as u32) * 20.0 - 300.0;
            let y = f64::from((id / 31) as u32) * 20.0 - 160.0;
            let x_cells: usize = 30;
            let y_cells = q.div_ceil(x_cells);
            let positions: Vec<_> = (0..=y_cells)
                .flat_map(|j| {
                    (0..=x_cells).map(move |i| {
                        Vec3::new(
                            x + (i as f64 / x_cells as f64 - 0.5) * 15.0,
                            y + (j as f64 / y_cells as f64 - 0.5) * 15.0,
                            0.0,
                        )
                    })
                })
                .collect();
            let triangles: Vec<_> = (0..q)
                .flat_map(|i| {
                    let at = ((i / x_cells) * (x_cells + 1) + i % x_cells) as u32;
                    let step = (x_cells + 1) as u32;
                    [[at, at + 1, at + step + 1], [at, at + step + 1, at + step]]
                })
                .collect();
            let mesh = Mesh {
                normals: vec![Vec3::Z; positions.len()],
                tri_face: vec![0; triangles.len()],
                positions,
                triangles,
                ..Default::default()
            };
            bounds = bounds.union(&mesh.bounds());
            ProductMesh {
                name: format!("Synthetic tile {id}"),
                mesh: Arc::new(mesh),
                color: [
                    72 + (17 * id % 155) as u8,
                    92 + (9 * id % 130) as u8,
                    134 + (19 * id % 110) as u8,
                ],
                opacity: 1.0,
                surface: None,
                transmission: None,
                faces: Vec::new(),
            }
        })
        .collect();
    ProductScene { bounds, meshes }
}
fn request() -> ImageRequest {
    ImageRequest {
        width: 513,
        height: 289,
        transparent_background: true,
        background: [0; 3],
        camera: Camera {
            target: Vec3::ZERO,
            yaw: 0.,
            pitch: std::f64::consts::FRAC_PI_2,
            distance: 480.,
            fov: 0.,
            ..Default::default()
        },
        studio_weights: None,
        environment: None,
        textures: None,
        raytrace: None,
        integrator: Default::default(),
    }
}
fn maps(count: usize, base_rgba: u8) -> Result<Arc<RuntimeTextures>, Box<dyn Error>> {
    use image::ImageEncoder;
    let mut assets = Vec::new();
    for i in 0..74u8 {
        let rgba = [base_rgba, i + 40, 255 - 2 * i, 255];
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(
            &rgba.repeat(512 * 512),
            512,
            512,
            image::ExtendedColorType::Rgba8,
        )?;
        assets.push(TextureMap::new(bytes, MapRole::BaseColor)?);
    }
    let bindings = (0..count)
        .map(|id| TextureBinding {
            body_index: id,
            body_name: format!("Synthetic tile {id}"),
            frame: PlanarFrame {
                origin: [0.; 3],
                u: [20., 0., 0.],
                v: [0., 20., 0.],
            },
            normal_strength: 1.,
            base_color: Some(assets[id % 74].clone()),
            normal: None,
            roughness: None,
            metallic: None,
            base_color_mode: BaseColorMode::Replace,
            flip_v: false,
        })
        .collect();
    Ok(Arc::new(RuntimeTextures::new(bindings)?))
}

fn device_budget_probe(output: &Path) -> Result<(), Box<dyn Error>> {
    const DENSE: usize = 1_320_000;
    const OVER_NEGOTIATION: usize = 1_900_000;
    let r = ImageRequest {
        width: 97,
        height: 61,
        ..request()
    };
    let opts = JobOptions {
        samples: 1,
        max_depth: 2,
        linear_exr: true,
        seed: 37,
        ..Default::default()
    };
    let dense = fixture(DENSE);
    let fixed = wavefront::tiled_final_host()?;
    let fixed_rejection = fixed
        .admit(&dense, &r, opts)
        .expect_err("fixed control admitted 1.32M");
    assert!(
        fixed_rejection
            .message
            .contains("1320000 triangles > 1250000"),
        "{fixed_rejection}"
    );
    drop(fixed);
    let host = wavefront::tiled_final_host_with_device_geometry_budget()?;
    let over = fixture(OVER_NEGOTIATION);
    let rejected = host
        .admit(&over, &r, opts)
        .expect_err("exceeded negotiation ceiling");
    assert!(
        rejected
            .message
            .contains("device and working-memory budget"),
        "{rejected}"
    );
    println!("over-budget: {rejected}");
    drop(over);
    let a = match host.admit(&dense, &r, opts) {
        Ok(a) => a,
        Err(e) if e.message.contains("device and working-memory budget") => {
            println!("adapter's binding budget refused dense fixture: {e}");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    assert_eq!(a.triangles, DENSE as u64);
    println!(
        "native dense admission: {} triangles; {} estimated bytes",
        a.triangles, a.estimated_total_bytes
    );
    let prepared = host.prepare_submission(dense, r, opts, None, CancelToken::default())?;
    let job = host.submit_prepared(
        JobId {
            session: 2604,
            serial: 40,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let st = job.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let frame = job.frame()?.ok_or("missing device-budget frame")?;
    fs::create_dir(output)?;
    fs::write(output.join("device-budget.png"), frame.png())?;
    fs::write(
        output.join("device-budget.exr"),
        frame.linear_exr().ok_or("missing device-budget EXR")?,
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    if let Some(output) = std::env::args_os().nth(2) {
        if std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--device-budget-probe"))
        {
            return device_budget_probe(Path::new(&output));
        }
    }
    let output = std::env::args_os()
        .nth(1)
        .ok_or("usage: penumbra_tiled_scene_capacity OUT_DIR")?;
    let output = Path::new(&output);
    fs::create_dir(output)?;
    let host = wavefront::tiled_final_host()?;
    let ordinary = wavefront::host()?;
    let opts = JobOptions {
        samples: 2,
        max_depth: 16,
        seed: 37,
        linear_exr: true,
        ..Default::default()
    };
    let r = request();
    let scene = fixture(TRIANGLES);
    assert_eq!(scene.meshes.len(), BODIES);
    assert_eq!(
        scene
            .meshes
            .iter()
            .map(|b| b.mesh.triangles.len())
            .sum::<usize>(),
        TRIANGLES
    );
    let error = ordinary
        .prepare_submission(scene.clone(), r.clone(), opts, None, CancelToken::default())
        .err()
        .ok_or("ordinary path unexpectedly admitted oversized geometry")?;
    assert!(
        error
            .to_string()
            .contains("geometry is empty or over its admission bound")
    );
    let p = host.prepare_submission(scene, r.clone(), opts, None, CancelToken::default())?;
    let a = p.admission();
    assert_eq!(a.triangles, TRIANGLES as u64);
    let j = host.submit_prepared(
        JobId {
            session: 2604,
            serial: 1,
            generation: 1,
        },
        1,
        p,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let frame = j.frame()?.ok_or("missing frame")?;
    fs::write(output.join("large.png"), frame.png())?;
    fs::write(
        output.join("large.exr"),
        frame.linear_exr().ok_or("missing EXR")?,
    )?;
    drop(frame);
    drop(j);
    let mut mapped = r.clone();
    mapped.textures = Some(maps(104, 244)?);
    let p = host.prepare_submission(
        fixture(TRIANGLES),
        mapped.clone(),
        opts,
        None,
        CancelToken::default(),
    )?;
    assert_eq!(p.admission().triangles, TRIANGLES as u64);
    let j = host.submit_prepared(
        JobId {
            session: 2604,
            serial: 2,
            generation: 1,
        },
        1,
        p,
    )?;
    let st = j.wait_timeout(Duration::from_secs(90))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let frame = j.frame()?.ok_or("missing mapped frame")?;
    fs::write(output.join("large-mapped.png"), frame.png())?;
    fs::write(
        output.join("large-mapped.exr"),
        frame.linear_exr().ok_or("missing mapped EXR")?,
    )?;
    drop(frame);
    drop(j);
    mapped.textures = Some(maps(105, 244)?);
    let rejected = host
        .prepare_submission(
            fixture(TRIANGLES),
            mapped,
            opts,
            None,
            CancelToken::default(),
        )
        .err()
        .ok_or("105 bindings should refuse")?;
    assert!(
        rejected.to_string().contains("at most 104 body bindings"),
        "{rejected:?}"
    );
    const FINAL_MAX: usize = 1_250_000;
    let mut high_res = r.clone();
    high_res.width = 7680;
    high_res.height = 4320;
    let high_opts = JobOptions {
        supersampling: 2,
        ..opts
    };
    let mut dense = fixture(FINAL_MAX);
    let count = match host.admit(&dense, &high_res, high_opts) {
        Ok(_) => FINAL_MAX,
        Err(e)
            if e.to_string()
                .contains("exceed the device binding envelope:") =>
        {
            println!("Portable adapter correctly refused high-tier geometry: {e}");
            dense = fixture(800_000);
            800_000
        }
        Err(e) => return Err(e.into()),
    };
    let upper = host.prepare_submission(
        dense.clone(),
        high_res.clone(),
        high_opts,
        None,
        CancelToken::default(),
    )?;
    let high = upper.admission();
    assert_eq!(high.triangles, count as u64);
    drop(upper);
    let (dense_request, dense_options) = if std::env::var_os("PENUMBRA_CAPACITY_8K").is_some() {
        (high_res, high_opts)
    } else if std::env::var_os("PENUMBRA_CAPACITY_4K").is_some() {
        (
            ImageRequest {
                width: 3840,
                height: 2160,
                ..r.clone()
            },
            opts,
        )
    } else {
        (r.clone(), opts)
    };
    let dense_render = host.prepare_submission(
        dense,
        dense_request,
        dense_options,
        None,
        CancelToken::default(),
    )?;
    let j = host.submit_prepared(
        JobId {
            session: 2604,
            serial: 3,
            generation: 1,
        },
        1,
        dense_render,
    )?;
    let st = j.wait_timeout(Duration::from_secs(240))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let frame = j.frame()?.ok_or("missing dense frame")?;
    fs::write(output.join("dense.png"), frame.png())?;
    fs::write(
        output.join("dense.exr"),
        frame.linear_exr().ok_or("missing dense EXR")?,
    )?;
    drop(frame);
    drop(j);
    let over = host
        .prepare_submission(
            fixture(FINAL_MAX + 2),
            r,
            opts,
            None,
            CancelToken::default(),
        )
        .err()
        .ok_or("tiled geometry ceiling disappeared")?;
    assert!(
        over.to_string().contains("1250002 triangles > 1250000"),
        "{over:?}"
    );
    println!(
        "8K 2x preflight: {} triangles; {} B planned work",
        high.triangles, high.estimated_total_bytes
    );
    println!("exact instance count {BODIES}; geometry {}", a.triangles);
    println!("peak admitted work bytes: {}", a.estimated_total_bytes);
    Ok(())
}
