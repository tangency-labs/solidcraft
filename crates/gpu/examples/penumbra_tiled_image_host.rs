//! ImageHost qualification of the native final tiled job; not the Opus scene.
use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront::{
    self, FilmPlan, render_linear_scanlines, render_tiled_linear_scanlines,
};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase, ThinLens,
        linear_exr::ExrScanlineWriter,
    },
};
use solidcraft_viewport::Camera;
use std::{
    error::Error,
    fs::{self, File},
    io::BufWriter,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn scene() -> ProductScene {
    let mesh = Mesh {
        positions: vec![
            Vec3::new(-38., -27., 0.),
            Vec3::new(37., -19., 0.),
            Vec3::new(-5., 35., 0.),
        ],
        normals: vec![Vec3::Z; 3],
        triangles: vec![[0, 1, 2]],
        tri_face: vec![0],
        ..Default::default()
    };
    ProductScene {
        bounds: mesh.bounds(),
        meshes: vec![ProductMesh {
            name: "Sloping edge".into(),
            mesh: Arc::new(mesh),
            color: [212, 104, 49],
            opacity: 1.0,
            surface: None,
            transmission: None,
            faces: Vec::new(),
        }],
    }
}
fn request(width: u32, height: u32) -> ImageRequest {
    ImageRequest {
        width,
        height,
        transparent_background: true,
        background: [30, 40, 50],
        camera: Camera {
            target: Vec3::ZERO,
            yaw: 0.23,
            pitch: 1.2,
            distance: 83.,
            fov: 0.9,
            ..Default::default()
        },
        studio_weights: None,
        environment: None,
        textures: None,
        raytrace: None,
        integrator: Default::default(),
    }
}

fn master(
    out: &Path,
    scene: &ProductScene,
    req: &ImageRequest,
    opt: JobOptions,
    plan: FilmPlan,
    raw_only: bool,
) -> Result<(), Box<dyn Error>> {
    let temporary = out.with_extension("incomplete");
    // Reserve ownership before cleanup so an unrelated incomplete file
    // left by another run is never deleted on create_new failure.
    let file = File::options()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let started = Instant::now();
    let result = (|| {
        let cancel = CancelToken::default();
        let mut writer =
            ExrScanlineWriter::new(BufWriter::new(file), req.width, req.height, cancel.clone())?;
        let row = |i, p: &[[f32; 4]]| writer.write_row(i, p);
        if raw_only {
            render_tiled_linear_scanlines(scene, req, opt, plan, &cancel, row)?;
        } else {
            render_linear_scanlines(scene, req, opt, plan, &cancel, row)?;
        }
        writer.finish()?.get_ref().sync_all()?;
        fs::hard_link(&temporary, out)?;
        Ok::<(), Box<dyn Error>>(())
    })();
    let _ = fs::remove_file(temporary);
    result?;
    println!(
        "{}: {:?} output, {:?} traced, {} tiles, {:.3}s",
        out.display(),
        plan.output_size(),
        plan.sampled_size(),
        plan.tile_count(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn hosted(
    h: &ImageHost,
    serial: u64,
    out: &Path,
    scene: &ProductScene,
    req: &ImageRequest,
    opt: JobOptions,
) -> Result<(), Box<dyn Error>> {
    let ready = h.prepare_submission(
        scene.clone(),
        req.clone(),
        opt,
        None,
        CancelToken::default(),
    )?;
    let j = h.submit_prepared(
        JobId {
            session: 2604,
            serial,
            generation: 1,
        },
        1,
        ready,
    )?;
    let st = j.wait_timeout(Duration::from_secs(110))?;
    assert_eq!(st.progress.phase, Phase::Completed, "{st:?}");
    let frame = j.frame()?.ok_or("missing hosted frame")?;
    fs::write(out.with_extension("png"), frame.png())?;
    fs::write(
        out.with_extension("exr"),
        frame.linear_exr().ok_or("missing hosted EXR")?,
    )?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if !(args.len() == 2
        || args.len() == 3 && (args[2] == "uhd" || args[2] == "raw-8k" || args[2] == "anchor"))
    {
        return Err("usage: penumbra_tiled_image_host OUT_DIR [uhd|raw-8k|anchor]".into());
    }
    let out = Path::new(&args[1]);
    fs::create_dir(out)?;
    let geometry = scene();
    if args.get(2).is_some_and(|v| v == "raw-8k") {
        let r = request(7680, 4320);
        let options = JobOptions {
            samples: 1,
            max_depth: 1,
            linear_exr: true,
            supersampling: 2,
            ..Default::default()
        };
        return master(
            &out.join("raw-8k-2x.exr"),
            &geometry,
            &r,
            options,
            FilmPlan::new(r.width, r.height, 2)?,
            true,
        );
    }
    let tiled = wavefront::tiled_final_host()?;
    if args.get(2).is_some_and(|v| v == "anchor") {
        assert!(
            wavefront::tiled_final_host_with_fixed_origin(Vec3::new(f64::NAN, 0., 0.)).is_err()
        );
        let fixed = wavefront::tiled_final_host_with_fixed_origin(Vec3::new(32., -16., 13.))?;
        let options = JobOptions {
            samples: 4,
            max_depth: 2,
            linear_exr: true,
            supersampling: 2,
            seed: 37,
            lighting: Some(serde_json::from_value(serde_json::json!({
                "environment":[0.04,0.07,0.10],
                "area_lights":[{"center":[-20.,10.,46.],"u":[12.,0.,0.],
                                "v":[0.,-13.,0.],"radiance":[12.,8.,5.]}]
            }))?),
            ..Default::default()
        };
        let mut r = request(287, 151);
        r.camera.yaw = 0.;
        r.camera.pitch = std::f64::consts::FRAC_PI_2;
        r.camera.fov = 0.;
        for (i, key, target) in [(1, "a", Vec3::ZERO), (2, "b", Vec3::new(7., -4., 0.))] {
            r.camera.target = target;
            hosted(
                &tiled,
                i,
                &out.join(format!("{key}-target")),
                &geometry,
                &r,
                options,
            )?;
            hosted(
                &fixed,
                i,
                &out.join(format!("{key}-fixed")),
                &geometry,
                &r,
                options,
            )?;
        }
        let bytes = |key: &str| fs::read(out.join(key));
        assert_ne!(
            bytes("a-fixed.png")?,
            bytes("b-fixed.png")?,
            "freezing trace origin also froze the camera"
        );
        return Ok(());
    }
    let standard = wavefront::host()?;
    let mut opt = JobOptions {
        samples: 4,
        max_depth: 2,
        seed: 37,
        linear_exr: true,
        lens: Some(ThinLens {
            aperture_radius_mm: 0.6,
            focus_distance_mm: 82.0,
        }),
        ..Default::default()
    };
    let r = request(287, 151);
    hosted(&standard, 1, &out.join("standard"), &geometry, &r, opt)?;
    hosted(&tiled, 1, &out.join("tiled-1x"), &geometry, &r, opt)?;
    for ext in ["png", "exr"] {
        assert!(
            fs::read(out.join(format!("standard.{ext}")))?
                == fs::read(out.join(format!("tiled-1x.{ext}")))?,
            "tiled 1x differs: {ext}"
        );
    }
    opt.supersampling = 2;
    hosted(&tiled, 2, &out.join("tiled-2x"), &geometry, &r, opt)?;
    let independent = out.join("streamed-2x.exr");
    master(
        &independent,
        &geometry,
        &r,
        opt,
        FilmPlan::with_tile(r.width, r.height, 2, [37, 31])?,
        false,
    )?;
    let linear = fs::read(out.join("tiled-2x.exr"))?;
    assert_eq!(fs::read(independent)?, linear);
    let raw = out.join("raw-tiled-2x.exr");
    let plan = FilmPlan::with_tile(r.width, r.height, 2, [37, 31])?;
    master(&raw, &geometry, &r, opt, plan, true)?;
    assert_eq!(fs::read(&raw)?, linear);
    let occupied = out.join("reserved.exr");
    fs::write(
        occupied.with_extension("incomplete"),
        b"owned by another run",
    )?;
    assert!(master(&occupied, &geometry, &r, opt, plan, true).is_err());
    assert_eq!(
        fs::read(occupied.with_extension("incomplete"))?,
        b"owned by another run"
    );
    assert!(!occupied.exists());
    let cancel = CancelToken::default();
    let mut rows = 0;
    let stopped = render_tiled_linear_scanlines(
        &geometry,
        &r,
        opt,
        FilmPlan::with_tile(r.width, r.height, 2, [37, 31])?,
        &cancel,
        |_, _| {
            rows += 1;
            cancel.cancel();
            Ok(())
        },
    );
    assert!(stopped.is_err() && rows == 1);
    let mut filtered = opt;
    filtered.denoise = true;
    let mut accessed = false;
    assert!(
        render_tiled_linear_scanlines(
            &geometry,
            &r,
            filtered,
            FilmPlan::new(r.width, r.height, 2)?,
            &CancelToken::default(),
            |_, _| {
                accessed = true;
                Ok(())
            }
        )
        .is_err()
    );
    assert!(!accessed);
    let mut invalid = opt;
    invalid.supersampling = 3;
    assert!(
        tiled
            .prepare_submission(
                geometry.clone(),
                r.clone(),
                invalid,
                None,
                CancelToken::default()
            )
            .is_err()
    );
    let mut interrupted = opt;
    interrupted.samples = 512;
    let prepared = tiled.prepare_submission(
        geometry.clone(),
        r.clone(),
        interrupted,
        None,
        CancelToken::default(),
    )?;
    let j = tiled.submit_prepared(
        JobId {
            session: 2604,
            serial: 4,
            generation: 1,
        },
        1,
        prepared,
    )?;
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        let p = j.status()?.progress;
        if p.phase == Phase::Running && p.done > 0 {
            break;
        }
        assert!(
            Instant::now() < until && !p.phase.terminal(),
            "tile run did not become cancellable: {p:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    j.cancel()?;
    let status = j.wait_timeout(Duration::from_secs(30))?;
    assert_eq!(status.progress.phase, Phase::Cancelled);
    assert!(j.frame()?.is_none() && status.linear_master.is_none() && status.preview.is_none());
    if args.len() == 3 {
        let r = request(3840, 2160);
        opt.samples = 1;
        opt.max_depth = 1;
        opt.lens = None;
        opt.supersampling = 1;
        let e = standard
            .prepare_submission(
                geometry.clone(),
                r.clone(),
                opt,
                None,
                CancelToken::default(),
            )
            .err()
            .ok_or("standard unexpectedly removed its UHD limit")?;
        assert!(e.to_string().contains("1024"), "{e:?}");
        hosted(&tiled, 3, &out.join("hosted-uhd"), &geometry, &r, opt)?;
    }
    println!(
        "tiled Host validated: irregular tile edges, 1x output identity and supersampled backing"
    );
    Ok(())
}
