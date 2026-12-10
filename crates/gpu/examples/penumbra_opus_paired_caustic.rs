//! Native CAD rotor and receiver sharing a calibrated directional flux pass.
use serde_json::json;
use solidcraft_engine::{Session, product_scene};
use solidcraft_gpu::wavefront;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, ImageHost, ImageRequest, JobId, JobOptions, Phase},
};
use std::{error::Error, fs, path::Path, time::Duration};
fn map(p: &Path) -> Result<Vec<f32>, Box<dyn Error>> {
    let bytes = fs::read(p)?;
    if bytes.len() != 128 * 128 * 4 {
        return Err("wrong map size".into());
    }
    Ok(bytes.as_chunks::<4>().0.iter().map(|p| f32::from_le_bytes(*p)).collect())
}
fn make_receiver(y: f64) -> Result<ProductScene, Box<dyn Error>> {
    let mut scene = Session::default();
    scene.execute(
        "solid.box",
        &json!({
            "length":128,"width":0.2,"height":128,"corner":[-6.,y,40.],"body_name":"Opus rotor directional receiver"
        }),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Opus rotor directional receiver"],"color":"#ffffff","opacity":1}))?;
    Ok(product_scene::extract(&scene)?)
}
fn render(h: &ImageHost, out: &Path, key: &str, i: u64, s: ProductScene, r: &ImageRequest, p: JobOptions) -> Result<(), Box<dyn Error>> {
    let prepared = h.prepare_submission(s, r.clone(), p, None, CancelToken::default())?;
    let task = h.submit_prepared(JobId { session: 50, serial: i, generation: 1 }, 1, prepared)?;
    let st = task.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{key} {:?}", st.error).into());
    }
    let frame = task.frame()?.ok_or("no frame")?;
    fs::write(out.join(format!("{key}.png")), frame.png())?;
    fs::write(out.join(format!("{key}.exr")), frame.linear_exr().ok_or("no master")?)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_geom::MeshGeom;
    use solidcraft_kernel_api::Vec3;
    use solidcraft_render::transmission::Transmission;
    use solidcraft_viewport::surface::OpaqueSurface;
    use std::sync::Arc;
    let argv: Vec<_> = std::env::args_os().collect();
    if argv.len() != 5 {
        return Err("usage: pair MOTION.sc FLUX_DIRECTORY NEW_OUTPUT_DIRECTORY STEP".into());
    }
    let step: u32 = argv[4].to_str().ok_or("step is not UTF-8")?.parse()?;
    let (inp, out) = (Path::new(&argv[2]), Path::new(&argv[3]));
    fs::create_dir(out)?;
    let anim = fs::read(&argv[1])?;
    if anim.len() > 64 * 1024 * 1024 {
        return Err("motion document too large".into());
    }
    let mut solved = Session::new(solidcraft_io::read_design(&anim)?);
    solved.execute("motion.play", &json!({"study":"OPUS IV Audit - glass rotor","step":step}))?;
    let mut authored = product_scene::extract_where(&solved, |m| m.name == "Rotor - twelve facet convex glass")?;
    assert_eq!(authored.meshes.len(), 1);
    let mut rotor = authored.meshes.pop().unwrap();
    rotor.color = [255; 3];
    rotor.opacity = 1.;
    rotor.surface = Some(OpaqueSurface::new(Vec3::new(0., 0., 0.), 0., 0.5, 1.52)?);
    rotor.transmission = Some(Transmission::new(Vec3::new(0.0008, 0.0008, 0.0008), None)?);
    rotor.faces.clear();
    let mut real = make_receiver(-18.)?;
    real.bounds = real.bounds.union(&rotor.mesh.bounds());
    real.meshes.push(rotor);
    let request = |yaw: f64, pitch: f64| -> Result<ImageRequest, serde_json::Error> {
        serde_json::from_value(json!({"width":408,"height":312,"transparent_background":false,
          "background":[16,20,29],"camera":{"target":[58,-35,104],"yaw":yaw,"pitch":pitch,"distance":230.,"fov":0.65}}))
    };
    let r = request(0.30, 0.15)?;
    let r2 = request(-0.4, 0.27)?;
    let p: JobOptions = serde_json::from_value(json!({"samples":48,"seed":37,"max_depth":12,"linear_exr":true,"exposure_ev":13.6,
       "lighting":{"environment":[0,0,0]}}))?;
    let read = |s: &str| map(&inp.join(format!("-18-{s}.f32")));
    let d = read("glass-direct")?;
    let t = read("glass-total")?;
    let z = vec![0.; 128 * 128];
    let h = wavefront::opus_rotor_motion_flux_host(t.clone(), step)?;
    let wrong_step = if step == 6 { 12 } else { 6 };
    assert!(wavefront::opus_rotor_motion_flux_host(t.clone(), wrong_step).is_err());
    assert!(wavefront::opus_rotor_motion_flux_host(z.clone(), 7).is_err());
    let wrong_h = wavefront::opus_rotor_motion_flux_host(z.clone(), wrong_step)?;
    let deny = |scene: ProductScene, req: &ImageRequest, opts: JobOptions, expected: &str| {
        let error =
            h.prepare_submission(scene, req.clone(), opts, None, CancelToken::default()).err().expect("expected explicit refusal").to_string();
        assert!(error.contains(expected), "{error}");
        error
    };
    let invalid_pose =
        wrong_h.prepare_submission(real.clone(), r.clone(), p, None, CancelToken::default()).err().expect("expected wrong-pose refusal").to_string();
    assert!(invalid_pose.contains("no longer matches flux geometry"), "{invalid_pose}");
    drop(wrong_h);
    let mut neg = vec![invalid_pose];
    let mut moved = real.clone();
    Arc::make_mut(&mut moved.meshes[1].mesh).positions[0].x += 0.1;
    neg.push(deny(moved, &r, p, "no longer matches flux geometry"));
    let mut material = real.clone();
    material.meshes[1].transmission = Some(Transmission::new(Vec3::new(0.001, 0.001, 0.001), None)?);
    neg.push(deny(material, &r, p, "requires the calibrated rotor"));
    let mut wrong_order = real.clone();
    wrong_order.meshes.swap(0, 1);
    neg.push(deny(wrong_order, &r, p, "requires the calibrated rotor"));
    let mut unlit = p;
    unlit.lighting = None;
    neg.push(deny(real.clone(), &r, unlit, "owns all lighting"));
    let mut atlas = t.clone();
    atlas[123] += 1e-8;
    assert!(wavefront::opus_rotor_motion_flux_host(atlas, step).is_err());
    fs::write(out.join("negative-checks.json"), serde_json::to_vec_pretty(&neg)?)?;
    render(&h, out, "full", 1, real.clone(), &r, p)?;
    render(&h, out, "full-replay", 2, real.clone(), &r, p)?;
    render(&h, out, "alternate", 3, real.clone(), &r2, p)?;
    drop(h);
    let h = wavefront::opus_rotor_motion_flux_host(d, step)?;
    render(&h, out, "without-caustics", 4, real.clone(), &r, p)?;
    drop(h);
    let h = wavefront::opus_rotor_motion_flux_host(z, step)?;
    render(&h, out, "zero", 5, real, &r, p)?;
    Ok(())
}
