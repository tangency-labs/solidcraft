//! Native Tiled Final ownership and fixed-origin parity regression.

use solidcraft_geom::{Mesh, MeshGeom};
use solidcraft_gpu::wavefront;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{CancelToken, ErrorCode, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use solidcraft_viewport::Camera;
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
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
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--dispatch-audit")
    {
        return dispatch_audit();
    }
    lease()?;
    let v = std::env::args_os().nth(1).ok_or("missing output")?;
    let out = Path::new(&v);
    fs::create_dir(out)?;
    let geometry = scene();
    let tiled = wavefront::tiled_final_host()?;
    assert!(wavefront::tiled_final_host_with_fixed_origin(Vec3::new(f64::NAN, 0., 0.)).is_err());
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

    Ok(())
}

fn lease() -> Result<(), Box<dyn Error>> {
    let host = wavefront::tiled_final_host()?;
    let another = wavefront::tiled_final_host()?;
    let scene = scene();
    let options = JobOptions {
        samples: 4,
        max_depth: 2,
        linear_exr: true,
        ..Default::default()
    };
    let req = request(3840, 2160);
    let initial = host.admitted_bytes();
    let token = CancelToken::default();
    let mut slot =
        Some(host.prepare_submission(scene.clone(), req.clone(), options, None, token.clone())?);
    let held = host.admitted_bytes();
    assert!(held > initial);
    let id = |serial| JobId {
        session: 1735,
        serial,
        generation: 1,
    };
    assert_eq!(
        another
            .try_submit_prepared(id(1), 1, &mut slot)
            .err()
            .ok_or("wrong owner admitted")?
            .code,
        ErrorCode::WrongOwner
    );
    assert_eq!(host.admitted_bytes(), held);
    token.cancel();
    assert_eq!(
        host.try_submit_prepared(id(1), 1, &mut slot)
            .err()
            .ok_or("cancelled job admitted")?
            .code,
        ErrorCode::Cancelled
    );
    assert!(slot.is_some());
    drop(slot);
    assert_eq!(host.admitted_bytes(), initial);
    // Hold independently prepared capsules until admission refuses. None of
    // these 4K slots are submitted. The same bytes must retire exactly.
    let mut slots = Vec::new();
    let mut refused = false;
    for _ in 0..14 {
        match host.prepare_submission(
            scene.clone(),
            req.clone(),
            options,
            None,
            CancelToken::default(),
        ) {
            Ok(slot) => slots.push(slot),
            Err(error) => {
                assert_eq!(error.code, ErrorCode::LimitExceeded, "{error:?}");
                refused = true;
                break;
            }
        }
        assert!(host.admitted_bytes() <= host.pool_limit_bytes());
    }
    assert!(refused && slots.len() >= 2);
    let peak = host.admitted_bytes();
    drop(slots);
    assert_eq!(host.admitted_bytes(), initial);
    // Separately queue a small independent job and retire a replacement;
    // terminal signals are not treated as work-release signals.
    let r = request(640, 384);
    let options = JobOptions {
        samples: 48,
        max_depth: 2,
        linear_exr: true,
        ..options
    };
    let first = host.prepare_submission(
        scene.clone(),
        r.clone(),
        options,
        None,
        CancelToken::default(),
    )?;
    let second = host.prepare_submission(scene, r, options, None, CancelToken::default())?;
    let survivor = host.submit_prepared(id(2), 18, first)?;
    let cancelled = host.submit_prepared(id(3), 19, second)?;
    cancelled.cancel()?;
    assert_eq!(
        cancelled
            .wait_timeout(Duration::from_secs(30))?
            .progress
            .phase,
        Phase::Cancelled
    );
    assert!(cancelled.frame()?.is_none());
    assert_eq!(
        survivor
            .wait_timeout(Duration::from_secs(60))?
            .progress
            .phase,
        Phase::Completed
    );
    for _ in 0..5000 {
        if survivor.work_released() && cancelled.work_released() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(survivor.work_released() && cancelled.work_released());
    drop(survivor);
    drop(cancelled);
    assert_eq!(host.admitted_bytes(), initial);
    println!(
        "budget_bytes={peak} one_prepared_bytes={held} retired_bytes={} wrong_owner_and_cancellation=pass",
        host.admitted_bytes()
    );
    Ok(())
}

fn dispatch_audit() -> Result<(), Box<dyn Error>> {
    let (observed, audit) = wavefront::tiled_final_host_with_dispatch_audit()?;
    let normal = wavefront::tiled_final_host()?;
    let scene = scene();
    let request = request(271, 29);
    let options = JobOptions {
        samples: 3,
        max_depth: 3,
        linear_exr: true,
        supersampling: 2,
        seed: 747,
        lighting: Some(serde_json::from_value(serde_json::json!({
            "environment":[0.04,0.07,0.10],
            "area_lights":[{"center":[-20.,10.,46.],"u":[12.,0.,0.],
                            "v":[0.,-13.,0.],"radiance":[12.,8.,5.]}]
        }))?),
        ..Default::default()
    };
    let id = JobId {
        session: 28110,
        serial: 7,
        generation: 88,
    };
    let ready = observed.prepare_submission(
        scene.clone(),
        request.clone(),
        options,
        None,
        CancelToken::default(),
    )?;
    assert!(audit.latest().is_none(), "preflight ran no native pass");
    let checked = observed.submit_prepared(id, 318, ready)?;
    let checked_status = checked.wait_timeout(Duration::from_secs(40))?;
    assert_eq!(
        checked_status.progress.phase,
        Phase::Completed,
        "{checked_status:?}"
    );
    let last = audit.latest().ok_or("missing native dispatch capture")?;
    assert_eq!(last.identity.job, id);
    assert_eq!(last.identity.scene_generation, 318);
    assert_eq!(last.ordinal, 2);
    assert_eq!(last.film_window, [542, 58, 512, 0]);

    let plain = normal.submit_with_options(id, 318, scene.clone(), request.clone(), options)?;
    let plain_status = plain.wait_timeout(Duration::from_secs(40))?;
    assert_eq!(
        plain_status.progress.phase,
        Phase::Completed,
        "{plain_status:?}"
    );
    let a = checked.frame()?.ok_or("missing instrumented output")?;
    let b = plain.frame()?.ok_or("missing uninstrumented output")?;
    assert_eq!(a.png(), b.png());
    let a_raw = a.linear_exr().ok_or("missing instrumented EXR")?;
    assert_eq!(a_raw, b.linear_exr().ok_or("missing uninstrumented EXR")?);
    let replacement_id = JobId { serial: 8, ..id };
    let replacement = observed.submit_with_options(replacement_id, 319, scene, request, options)?;
    let next_status = replacement.wait_timeout(Duration::from_secs(40))?;
    assert_eq!(
        next_status.progress.phase,
        Phase::Completed,
        "{next_status:?}"
    );
    let next = audit.latest().ok_or("missing replacement capture")?;
    assert_eq!(next.identity.job, replacement_id);
    assert_eq!(next.identity.scene_generation, 319);
    assert_eq!(next.film_window, last.film_window);
    assert_eq!(next.ordinal, last.ordinal);
    assert_ne!(
        last.capture, next.capture,
        "one job reused another launch's reply scope"
    );
    assert_eq!(
        replacement
            .frame()?
            .ok_or("missing replacement output")?
            .linear_exr(),
        Some(a_raw)
    );
    println!(
        "DISPATCH_AUDIT_PASS identity=exact sampled_window={:?} pass={} png_bytes={} exr_bytes={}",
        last.film_window,
        last.ordinal,
        a.png().len(),
        a_raw.len()
    );
    Ok(())
}
