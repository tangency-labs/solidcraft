//! Native qualification for the final film path. The geometry is procedural, not Opus.
use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront::{self, FilmPlan, render_linear_scanlines};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        CancelToken, ImageRequest, JobId, JobOptions, Phase, ThinLens,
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
) -> Result<(), Box<dyn Error>> {
    let temporary = out.with_extension("incomplete");
    let started = Instant::now();
    let result = (|| {
        let file = File::options()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        let cancel = CancelToken::default();
        let mut writer =
            ExrScanlineWriter::new(BufWriter::new(file), req.width, req.height, cancel.clone())?;
        render_linear_scanlines(scene, req, opt, plan, &cancel, |i, p| {
            writer.write_row(i, p)
        })?;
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
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let out = args
        .next()
        .ok_or("usage: penumbra_high_resolution NEW_DIR [4k|8k]")?;
    let mode = args.next();
    let out = Path::new(&out);
    fs::create_dir(out)?;
    let scene = scene();
    let mut o = JobOptions {
        samples: 8,
        max_depth: 2,
        seed: 37,
        linear_exr: true,
        ..Default::default()
    };
    if let Some(mode) = mode {
        let (w, h) = match mode.to_str() {
            Some("4k") => (3840, 2160),
            Some("8k") => (7680, 4320),
            _ => return Err("unsupported image size; expected 4k or 8k".into()),
        };
        o.samples = 1;
        o.max_depth = 1;
        o.supersampling = 2;
        return master(
            &out.join("native-2x.exr"),
            &scene,
            &request(w, h),
            o,
            FilmPlan::new(w, h, 2)?,
        );
    }
    o.lens = Some(ThinLens {
        aperture_radius_mm: 0.6,
        focus_distance_mm: 82.0,
    });
    let r = request(87, 49);
    let host = wavefront::host()?;
    for (serial, (w, h, k)) in [(87, 49, "1x"), (174, 98, "sampled-grid")]
        .into_iter()
        .enumerate()
    {
        let j = host.submit_with_options(
            JobId {
                session: 2604,
                serial: serial as u64 + 1,
                generation: 1,
            },
            1,
            scene.clone(),
            request(w, h),
            o,
        )?;
        let status = j.wait_timeout(Duration::from_secs(30))?;
        assert_eq!(status.progress.phase, Phase::Completed, "{status:?}");
        let frame = j.frame()?.ok_or("missing frame")?;
        fs::write(
            out.join(format!("mono-{k}.exr")),
            frame.linear_exr().ok_or("missing linear master")?,
        )?;
        master(
            &out.join(format!("tiled-{k}.exr")),
            &scene,
            &request(w, h),
            o,
            FilmPlan::with_tile(w, h, 1, [31, 17])?,
        )?;
        assert_eq!(
            fs::read(out.join(format!("mono-{k}.exr")))?,
            fs::read(out.join(format!("tiled-{k}.exr")))?
        );
    }
    o.supersampling = 2;
    master(
        &out.join("tiled-2x.exr"),
        &scene,
        &r,
        o,
        FilmPlan::with_tile(87, 49, 2, [31, 17])?,
    )?;
    let denied = render_linear_scanlines(
        &scene,
        &r,
        o,
        FilmPlan::new(87, 49, 1)?,
        &CancelToken::default(),
        |_, _| panic!("early refusal published rows"),
    );
    assert!(denied.is_err());
    let cancel = CancelToken::default();
    let mut seen = 0;
    let stopped = render_linear_scanlines(
        &scene,
        &r,
        o,
        FilmPlan::with_tile(87, 49, 2, [31, 17])?,
        &cancel,
        |y, _| {
            assert_eq!(y, 0);
            seen += 1;
            cancel.cancel();
            Ok(())
        },
    );
    assert_eq!(seen, 1);
    assert_eq!(
        stopped.unwrap_err().code,
        solidcraft_render::job::ErrorCode::Cancelled
    );
    Ok(())
}
