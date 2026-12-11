//! Native opt-in CAD camera and certified receiver. The external optics pass
//! provides its fixed one-watt fixture map, not any saved project setting.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
#[cfg(target_os = "linux")]
use solidcraft_render::job::{CancelToken, ErrorCode, JobError};
use solidcraft_render::job::{CpuHost, JobId};
#[cfg(target_os = "linux")]
#[path = "penumbra_caustic_camera/oidn_preview_backend.rs"]
mod oidn_preview_backend;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::{error::Error, fs, sync::Arc, time::Duration};

#[cfg(target_os = "linux")]
fn write_preview_rgba(path: &Path, pixels: &[[f32; 4]]) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(fs::OpenOptions::new().write(true).create_new(true).open(path)?);
    for px in pixels {
        for c in px {
            out.write_all(&c.to_le_bytes())?;
        }
    }
    out.flush()
}

#[cfg(target_os = "linux")]
#[path = "penumbra_caustic_camera/matte_shadow.rs"]
mod matte_shadow;

#[cfg(target_os = "linux")]
fn filter_if_useful(
    preview: &wavefront::MatchedMattePreview,
    cancel: &CancelToken,
    executable: &Path,
) -> solidcraft_render::job::Result<Vec<[f32; 4]>> {
    cancel.check()?;
    if !matte_shadow::has_resolvable_rgb_variation(preview.master()) {
        return Ok(preview.master().to_vec());
    }
    preview.protected_derivative(cancel, |size, raw| {
        oidn_preview_backend::filter(executable, size, raw, || cancel.is_cancelled())
            .map_err(|e| JobError::new(ErrorCode::Internal, format!("OIDN preview failed: {e}")))
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let [flux, out] = args.as_slice() else {
        return Err("Usage: penumbra_caustic_camera MAP.f32 NEW_OUTPUT_DIR".into());
    };
    let bytes = fs::read(flux)?;
    if bytes.len() != 128 * 128 * 4 {
        return Err("invalid binary fixture map length".into());
    }
    let flux = bytes.as_chunks::<4>().0.iter().map(|p| f32::from_le_bytes(*p)).collect::<Vec<_>>();
    fs::create_dir(out)?;
    let out = fs::canonicalize(out)?;
    let mut scene = Session::default();
    scene.execute(
        "solid.box",
        &json!({
            "length":0.20,"width":0.42,"height":0.42,"corner":[14.34129,-0.21,-0.21],
            "body_name":"Penumbra receiver"
        }),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Penumbra receiver"],"color":"#d3d3d3","opacity":1.0}))?;
    let request: solidcraft_render::job::ImageRequest = serde_json::from_value(json!({
        "width": 208, "height": 208, "background": [0,0,0], "transparent_background": true,
        "camera": {"target":[14.34129,0.0,0.0],"yaw":std::f64::consts::FRAC_PI_2,
                   "pitch":0.0,"distance":0.65,"fov":0.0}
    }))?;
    let captured = solidcraft_engine::product_scene::extract(&scene)?;
    let guide = wavefront::capture_matte_guides(&captured, &request, Default::default(), &Default::default())?;
    let expected_hits = 168 * 168;
    assert_eq!(guide.len(), 208 * 208);
    assert_eq!(guide.iter().filter(|p| p.surface != 0).count(), expected_hits);
    assert!(guide.iter().filter(|p| p.surface != 0).all(|p| (p.depth - 0.65).abs() < 1e-5 && p.normal[0] < -0.99999 && p.surface == 1));
    let cancelled = solidcraft_render::job::CancelToken::default();
    cancelled.cancel();
    assert!(wavefront::capture_matte_guides(&captured, &request, Default::default(), &cancelled,).unwrap_err().to_string().contains("cancelled"));
    fs::write(
        out.join("guide.json"),
        serde_json::to_vec_pretty(&json!({
            "hit_count":expected_hits, "projection":"orthographic", "width":208, "height":208
        }))?,
    )?;
    let mat = solidcraft_render::job::JobOptions { samples: 4, max_depth: 2, ..Default::default() };
    let matched = wavefront::capture_matched_matte_preview(&captured, &request, mat, &Default::default())?;
    let immutable = matched.master().to_vec();
    let identity = matched.protected_derivative(&Default::default(), |size, raw| {
        assert_eq!(size, [208, 208]);
        Ok(raw.to_vec())
    })?;
    assert_eq!(identity, immutable);
    let separate = matched.protected_derivative(&Default::default(), |_, raw| Ok(vec![[0.8, 0.8, 0.8]; raw.len()]))?;
    assert!(separate.iter().zip(&immutable).all(|(p, q)| p[3].to_bits() == q[3].to_bits()));
    assert_eq!(matched.master(), immutable);
    assert_ne!(separate, immutable);
    fs::write(out.join("matched-preview.json"), b"{\"immutable_master\":true,\"coverage_bitwise\":true}\n")?;
    let saved = solidcraft_io::write_design_container(&scene.doc)?;
    fs::write(out.join("receiver.solidcraft"), &saved)?;
    for (name, flux) in [("control", vec![0.0; 128 * 128]), ("caustic", flux)] {
        let mut session = Session::new(solidcraft_io::read_design(&saved)?);
        session.set_render_job_host(Some(CpuHost::cooperative()))?;
        let fixture_host = wavefront::caustic_fixture_host(flux)?;
        session.register_render_job_host(fixture_host.clone())?;
        let ordinary = session.execute("render.preflight", &json!({"settings":{"width":128,"height":128}}))?;
        assert_eq!(ordinary["resolved"]["executor"], "cpu-product");
        let p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":48,
            "max_depth":2,"seed":37,"linear_exr":true,"transparent_background":true,"lighting":{"environment":[0.09,0.09,0.09]},
            "settings":{"width":208,"height":208,"camera":{"target":[14.34129,0.0,0.0],
            "yaw":std::f64::consts::FRAC_PI_2,"pitch":0.0,"distance":0.65,"fov":0.0}}});
        if name == "control" {
            let mut foreign = Session::new(solidcraft_io::read_design(&saved)?);
            foreign.set_render_job_host(Some(CpuHost::cooperative()))?;
            foreign.register_render_job_host(fixture_host)?;
            foreign.execute(
                "solid.box",
                &json!({
                    "length": 1.0, "width": 1.0, "height": 1.0,
                    "corner": [24.0, 0.0, 0.0], "operation": "new", "body_name": "Foreign geometry"
                }),
            )?;
            let wrong_side = {
                let mut request = p.clone();
                request["settings"]["camera"]["yaw"] = json!(-std::f64::consts::FRAC_PI_2);
                request
            };
            for command in ["render.preflight", "render.start"] {
                let foreign_error = foreign.execute(command, &p).expect_err("foreign geometry accepted");
                assert!(foreign_error.to_string().contains("does not admit multiple CAD bodies"));
                let side_error = session.execute(command, &wrong_side).expect_err("rear camera accepted");
                assert!(side_error.to_string().contains("front-side camera"));
            }
            assert!(wavefront::caustic_fixture_host(vec![f32::NAN; 128 * 128]).is_err());
        }
        let original = session.doc.clone();
        for command in ["render.preflight", "render.start"] {
            let checked = session.execute(command, &p)?;
            assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
            if command == "render.start" {
                let id: JobId = serde_json::from_value(checked["job"].clone())?;
                let work = session.render_job_handle(id)?;
                let _ = work.wait_timeout(Duration::from_secs(90))?;
                let frame = work.frame()?.ok_or("completed camera fixture has no frame")?;
                for (ext, fmt) in [("png", "png"), ("exr", "exr")] {
                    let dst = out.join(format!("{name}.{ext}"));
                    session.execute("render.export", &json!({"job":id,"path":dst,"format":fmt}))?;
                    let written = fs::read(&dst)?;
                    let reference = if ext == "exr" { frame.linear_exr() } else { Some(frame.png()) };
                    assert_eq!(Some(written.as_slice()), reference);
                }
                let status: Value = session.execute("render.status", &json!({"job":id}))?;
                fs::write(out.join(format!("{name}.json")), serde_json::to_vec_pretty(&status)?)?;
            }
        }
        assert!(Arc::ptr_eq(&original, &session.doc));
    }
    #[cfg(target_os = "linux")]
    if let Some(executable) = std::env::var_os("PENUMBRA_OIDN_PREVIEW_BIN") {
        let cancel = CancelToken::default();
        assert!(!matte_shadow::has_resolvable_rgb_variation(matched.master()), "flat control unexpectedly varies");
        let bypassed = filter_if_useful(&matched, &cancel, Path::new("/penumbra-test/does-not-exist"))?;
        assert_eq!(bypassed, immutable);
        fs::write(out.join("oidn-flat-bypass.json"), b"{\"backend_skipped\":true,\"master_exact\":true}\n")?;
        matte_shadow::run(Path::new(&executable), &out)?;
        let filtered = matched.protected_derivative(&cancel, |size, raw| {
            oidn_preview_backend::filter(Path::new(&executable), size, raw, || cancel.is_cancelled())
                .map_err(|e| JobError::new(ErrorCode::Internal, format!("OIDN preview failed: {e}")))
        })?;
        let changes = filtered.iter().zip(&immutable).filter(|(p, q)| p[..3] != q[..3]).count();
        assert_ne!(changes, 0, "OIDN did not change any preview pixel");
        assert!(filtered.iter().zip(&immutable).all(|(p, q)| p[3].to_bits() == q[3].to_bits()));
        assert_eq!(matched.master(), immutable);
        let mut reference_options = mat;
        reference_options.samples = 32;
        let reference = wavefront::capture_matched_matte_preview(&captured, &request, reference_options, &cancel)?;
        assert_eq!(reference.dimensions(), matched.dimensions());
        write_preview_rgba(&out.join("matte-raw-4spp.rgba32f"), &immutable)?;
        write_preview_rgba(&out.join("matte-oidn-4spp.rgba32f"), &filtered)?;
        write_preview_rgba(&out.join("matte-reference-32spp.rgba32f"), reference.master())?;
        fs::write(
            out.join("oidn-preview.json"),
            serde_json::to_vec_pretty(&json!({
                "immutable_master":true, "coverage_bitwise":true, "changed_rgb_pixels":changes,
                "backend":"OIDN CPU color-only, guarded derivative",
                "width":request.width, "height":request.height, "raw_samples":mat.samples,
                "reference_samples":reference_options.samples, "encoding":"little-endian premultiplied RGBA32F"
            }))?,
        )?;
    }
    Ok(())
}
