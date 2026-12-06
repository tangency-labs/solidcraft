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
    io::{self, BufWriter},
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

// Before the exclusive link the stage is the only name this run owns. If
// cleanup itself fails, report it without hiding the original write/link error.
fn discard_owned_stage(temporary: &Path, cause: io::Error) -> io::Error {
    match fs::remove_file(temporary) {
        Ok(()) => cause,
        Err(cleanup) => io::Error::other(format!(
            "{cause}; could not remove stage {}: {cleanup}",
            temporary.display()
        )),
    }
}

fn publish_synced_stage(temporary: &Path, out: &Path, cancel: &CancelToken) -> io::Result<()> {
    #[cfg(unix)]
    let directory = {
        let parent = out
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        File::open(parent).map_err(|err| discard_owned_stage(temporary, err))?
    };
    // Observe cancellation immediately before the exclusive link. The
    // link is the commit boundary; after it, finish publication and never
    // treat a concurrent cancellation as rolling the complete master back.
    if cancel.is_cancelled() {
        return Err(discard_owned_stage(
            temporary,
            io::Error::new(io::ErrorKind::Interrupted, "EXR publication cancelled"),
        ));
    }
    fs::hard_link(temporary, out).map_err(|err| discard_owned_stage(temporary, err))?;

    #[cfg(unix)]
    let sync_directory = || directory.sync_all();
    // Other platforms preserve the synced file and exclusive link, with
    // no directory-durability claim.
    #[cfg(not(unix))]
    let sync_directory = || Ok(());
    finish_linked_publication(temporary, out, sync_directory)
}

fn finish_linked_publication(
    temporary: &Path,
    out: &Path,
    sync_directory: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    // The destination now exists and is complete. A subsequent error does
    // not undo it; tell callers to inspect it instead of blindly retrying.
    let published_error = |operation, err| {
        io::Error::other(format!(
            "{} was published as a complete EXR, but {operation} failed: {err}",
            out.display()
        ))
    };
    // Persist the final name before unlinking the staging name.
    sync_directory().map_err(|err| published_error("directory sync (stage retained)", err))?;
    fs::remove_file(temporary).map_err(|err| published_error("stage removal", err))?;
    sync_directory().map_err(|err| published_error("directory sync after stage removal", err))?;
    Ok(())
}

fn master(
    out: &Path,
    scene: &ProductScene,
    req: &ImageRequest,
    opt: JobOptions,
    plan: FilmPlan,
    raw_only: bool,
    cancel: &CancelToken,
) -> Result<(), Box<dyn Error>> {
    cancel.check()?;
    let temporary = out.with_extension("incomplete");
    // Reserve ownership before cleanup so an unrelated incomplete file
    // left by another run is never deleted on create_new failure.
    let file = File::options()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    let started = Instant::now();
    let result = (|| {
        let mut writer =
            ExrScanlineWriter::new(BufWriter::new(file), req.width, req.height, cancel.clone())?;
        let row = |i, p: &[[f32; 4]]| writer.write_row(i, p);
        if raw_only {
            render_tiled_linear_scanlines(scene, req, opt, plan, cancel, row)?;
        } else {
            render_linear_scanlines(scene, req, opt, plan, cancel, row)?;
        }
        writer.finish()?.get_ref().sync_all()?;
        Ok::<(), Box<dyn Error>>(())
    })();
    if let Err(cause) = result {
        return match fs::remove_file(&temporary) {
            Ok(()) => Err(cause),
            Err(cleanup) => Err(format!(
                "{cause}; could not remove stage {}: {cleanup}",
                temporary.display()
            )
            .into()),
        };
    }
    publish_synced_stage(&temporary, out, cancel)?;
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
    let publication_cancel = CancelToken::default();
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
            &publication_cancel,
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
        &publication_cancel,
    )?;
    let linear = fs::read(out.join("tiled-2x.exr"))?;
    assert_eq!(fs::read(independent)?, linear);
    let raw = out.join("raw-tiled-2x.exr");
    let plan = FilmPlan::with_tile(r.width, r.height, 2, [37, 31])?;
    master(&raw, &geometry, &r, opt, plan, true, &publication_cancel)?;
    assert_eq!(fs::read(&raw)?, linear);
    let occupied = out.join("reserved.exr");
    fs::write(
        occupied.with_extension("incomplete"),
        b"owned by another run",
    )?;
    assert!(
        master(
            &occupied,
            &geometry,
            &r,
            opt,
            plan,
            true,
            &publication_cancel
        )
        .is_err()
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct OutputDir(PathBuf);

    impl OutputDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "penumbra-exr-publish-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn stage(&self, data: &[u8]) -> PathBuf {
            let path = self.0.join("frame.incomplete");
            let mut file = File::options()
                .create_new(true)
                .write(true)
                .open(&path)
                .unwrap();
            file.write_all(data).unwrap();
            file.sync_all().unwrap();
            path
        }
    }

    impl Drop for OutputDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn synced_publication_preserves_the_complete_file_and_removes_stage() {
        let dir = OutputDir::new();
        let data = b"complete example";
        let stage = dir.stage(data);
        let out = dir.0.join("frame.exr");
        publish_synced_stage(&stage, &out, &CancelToken::default()).unwrap();
        assert_eq!(fs::read(out).unwrap(), data);
        assert!(!stage.exists());
    }

    #[test]
    fn publication_refuses_existing_destination_without_overwriting() {
        let dir = OutputDir::new();
        let stage = dir.stage(b"new");
        let out = dir.0.join("frame.exr");
        fs::write(&out, b"existing").unwrap();
        let error = publish_synced_stage(&stage, &out, &CancelToken::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(out).unwrap(), b"existing");
        assert!(!stage.exists());
    }

    #[test]
    fn pre_link_cancellation_cleans_only_owned_stage_and_does_not_publish() {
        for existing_destination in [false, true] {
            let dir = OutputDir::new();
            let stage = dir.stage(b"finished candidate");
            let out = dir.0.join("frame.exr");
            let unrelated = dir.0.join("other.incomplete");
            fs::write(&unrelated, b"other run").unwrap();
            if existing_destination {
                fs::write(&out, b"previous master").unwrap();
            }

            let cancel = CancelToken::default();
            cancel.cancel();
            let error = publish_synced_stage(&stage, &out, &cancel).unwrap_err();

            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
            assert!(!stage.exists());
            assert_eq!(fs::read(unrelated).unwrap(), b"other run");
            if existing_destination {
                assert_eq!(fs::read(out).unwrap(), b"previous master");
            } else {
                assert!(!out.exists());
            }
        }
    }

    #[test]
    fn directory_sync_failure_is_reported_without_discarding_the_published_file() {
        for failure_call in [1, 2] {
            let dir = OutputDir::new();
            let stage = dir.stage(b"complete");
            let out = dir.0.join("frame.exr");
            fs::hard_link(&stage, &out).unwrap();
            let calls = std::cell::Cell::new(0);
            let error = finish_linked_publication(&stage, &out, || {
                calls.set(calls.get() + 1);
                if calls.get() == failure_call {
                    Err(io::Error::other("injected directory error"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("was published as a complete EXR")
            );
            assert_eq!(calls.get(), failure_call);
            assert_eq!(stage.exists(), failure_call == 1);
            assert_eq!(fs::read(out).unwrap(), b"complete");
        }
    }
}
