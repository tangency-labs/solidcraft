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
        return Err("usage: sequence DESIGN.sc FLUX_AND_BUDGET_ROOT NEW_OUT all".into());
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
        Some("all") => vec![(0, 0), (6, 6), (18, -6)],
        _ => return Err("unknown evaluation profile".into()),
    };
    let mut failures = Vec::new();
    let mut run = 0;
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
        let flux = map(&inp.join(format!("pose-{step:02}/angle-{yaw:+}-reference-total.f32")))?;
        let path = inp.join(format!("pose-{step:02}.budget"));
        let budget = fs::read(path)?;
        let mut wrong = budget.clone();
        wrong.swap(0, 1);
        wrong[2] = 16;
        assert!(wavefront::opus_combined_adaptive_host(flux.clone(), step, yaw, wrong).is_err());
        let h = wavefront::opus_combined_adaptive_host(flux, step, yaw, budget)?;
        let mut incorrect = p;
        incorrect.samples = 96;
        incorrect.seed = 431;
        assert!(h.prepare_submission(scene.clone(), r.clone(), incorrect, None, CancelToken::default()).is_err());
        for (arm, n, seed) in [("adaptive", 96, 587), ("b-adaptive", 96, 1091)] {
            let mut opt = p;
            opt.samples = n;
            opt.seed = seed;
            run += 1;
            if let Err(e) = render(&h, out, &format!("pose-{step:02}-{arm}"), run, scene.clone(), &r, opt) {
                failures.push(json!({"step":step,"arm":arm,"detail":e.to_string()}));
            }
        }
    }
    fs::write(out.join("failures.json"), serde_json::to_vec_pretty(&failures)?)?;
    if !failures.is_empty() {
        return Err(format!("{} adaptive pilot jobs failed", failures.len()).into());
    }
    Ok(())
}
