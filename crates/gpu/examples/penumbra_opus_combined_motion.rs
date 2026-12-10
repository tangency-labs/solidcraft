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
    let argv: Vec<_> = std::env::args_os().collect();
    if argv.len() != 5 {
        return Err("usage: sequence DESIGN.sc FLUX_ROOT NEW_OUT all|quick".into());
    }
    let bytes = fs::read(&argv[1])?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("CAD document is too large".into());
    }
    let mut solved = Session::new(solidcraft_io::read_design(&bytes)?);
    let request = |v: f64| -> Result<ImageRequest, serde_json::Error> {
        serde_json::from_value(json!({"width":408,"height":312,"transparent_background":false,
          "background":[16,20,29],"camera":{"target":[58,-35,104],"yaw":0.30+v*0.10,"pitch":0.15-v*0.045,"distance":230.,"fov":0.65}}))
    };
    let p: JobOptions = serde_json::from_value(json!({"samples":48,"seed":37,"max_depth":12,"linear_exr":true,"exposure_ev":13.6,
        "lighting":{"environment":[0,0,0]}}))?;
    let inp = Path::new(&argv[2]);
    let out = Path::new(&argv[3]);
    fs::create_dir(out)?;
    let steps: Vec<(u32, i8)> = match argv[4].to_str() {
        Some("all") => vec![(0, 0), (6, 6), (12, 0), (18, -6), (24, 0)],
        Some("quick") => vec![(0, 0), (6, 6), (24, 0)],
        _ => return Err("unknown evaluation profile".into()),
    };
    let mut failures = Vec::new();
    let mut neg = 0;
    for (step, yaw) in steps {
        let r = request(f64::from(yaw) / 6.)?;
        solved.execute("motion.play", &json!({"study":"OPUS IV Audit - glass rotor","step":step}))?;
        let mut authored = product_scene::extract_where(&solved, |m| m.name == "Rotor - twelve facet convex glass")?;
        assert_eq!(authored.meshes.len(), 1);
        let mut rotor = authored.meshes.pop().unwrap();
        rotor.color = [255; 3];
        rotor.opacity = 1.;
        rotor.surface = Some(OpaqueSurface::new(Vec3::new(0., 0., 0.), 0., 0.5, 1.52)?);
        rotor.transmission = Some(Transmission::new(Vec3::new(0.0008, 0.0008, 0.0008), None)?);
        rotor.faces.clear();
        let mut scene = make_receiver(-18.)?;
        scene.bounds = scene.bounds.union(&rotor.mesh.bounds());
        scene.meshes.push(rotor);
        for (i, key) in ["low", "reference"].iter().enumerate() {
            let flux = map(&inp.join(format!("pose-{step:02}/angle-{yaw:+}-{key}-total.f32")))?;
            if i == 0 {
                assert!(wavefront::opus_combined_flux_host(flux.clone(), step, 2).is_err());
                neg += 1;
                if step == 6 || step == 18 {
                    let stale_yaw = -yaw;
                    assert!(wavefront::opus_combined_flux_host(flux.clone(), step, stale_yaw).is_err());
                    let wrong_step = if step == 6 { 18 } else { 6 };
                    let other = map(&inp.join(format!("pose-{wrong_step:02}/angle-{stale_yaw:+}-{key}-total.f32")))?;
                    assert!(wavefront::opus_combined_flux_host(other, step, yaw).is_err());
                    neg += 2;
                }
            }
            let h = wavefront::opus_combined_flux_host(flux, step, yaw)?;
            if let Err(e) = render(&h, out, &format!("pose-{step:02}-{key}"), u64::from(step) * 2 + i as u64 + 1, scene.clone(), &r, p) {
                failures.push(json!({"step":step,"arm":key,"detail":e.to_string()}));
            }
        }
        println!("native pose {step:02}");
    }
    fs::write(out.join("failures.json"), serde_json::to_vec_pretty(&failures)?)?;
    fs::write(out.join("negative-count.txt"), neg.to_string())?;
    if !failures.is_empty() {
        return Err(format!("{} native failures", failures.len()).into());
    }
    Ok(())
}
