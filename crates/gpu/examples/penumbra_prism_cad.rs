//! Real SolidCraft sketch/extrusion and matched central-ray prism scenes.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, time::Duration};

fn capture(s: &mut Session, params: &Value, out: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    let checked = s.execute("render.preflight", params)?;
    if checked["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err(format!("expected V2: {checked}").into());
    }
    let started = s.execute("render.start", params)?;
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let status = s.render_job_handle(id)?.wait_timeout(Duration::from_secs(180))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", status.error).into());
    }
    for format in ["png", "exr"] {
        s.execute("render.export", &json!({"job":id,"path":out.join(format!("{name}.{format}")),"format":format}))?;
    }
    fs::write(out.join(format!("{name}.json")), serde_json::to_vec_pretty(&s.execute("render.status", &json!({"job":id}))?)?)?;
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let output = std::env::args_os().nth(1).ok_or("usage: penumbra_prism_cad NEW_OUTPUT_DIR")?;
    fs::create_dir(&output)?;
    let out = fs::canonicalize(output)?;
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    let (sn, c) = (-19.0_f64).to_radians().sin_cos();
    let points = [[-20., 0.], [20., 0.], [0., 20. * 3_f64.sqrt()]].map(|[x, y]| [x * c - y * sn, x * sn + y * c]);
    scene.execute("sketch.create", &json!({"plane":"XY","name":"Equilateral optical section"}))?;
    scene.execute("sketch.line", &json!({"points":points,"closed":true}))?;
    scene.execute("sketch.finish", &json!({}))?;
    scene.execute("solid.extrude", &json!({"distance":24.0,"body_name":"Optical prism"}))?;
    let mut params = json!({
      "progressive":true,"experimental_executor":"wavefront_v2","samples":96,"max_depth":12,"seed":37,"linear_exr":true,
      "lighting":{"environment":[0.035,0.035,0.035],"area_lights":[
         {"center":[75.0,-45.02011032,12.0],"u":[0.0,0.7,0.0],"v":[0.0,0.0,-3.0],"radiance":[3.0,3.0,3.0]}
      ]},
      "settings":{"width":201,"height":117,"camera":{"target":[0.0,12.0,12.0],"yaw":std::f64::consts::FRAC_PI_2,"pitch":0.0,"distance":90.0,"fov":0.17},"background":[15,20,28]},
      "raytrace":{"dielectrics":[{"body_index":0,"body_name":"Optical prism","boundary":"closed_mesh","ior":1.52,"absorption_per_mm":[0.0,0.0,0.0],"thickness_mm":0}]}
    });
    let mut wrong = params.clone();
    wrong["raytrace"]["dielectrics"][0]["boundary"] = json!("closed_box");
    for command in ["render.preflight", "render.start"] {
        if scene.execute(command, &wrong).is_ok() {
            return Err(format!("{command} admitted prism as aligned box").into());
        }
    }
    capture(&mut scene, &params, &out, "prism-neutral")?;
    params["raytrace"]["dielectrics"][0]["model"] = json!({"dispersion":{"abbe_number":25.0}});
    capture(&mut scene, &params, &out, "prism-dispersive")?;
    fs::write(out.join("design.solidcraft"), solidcraft_io::write_design_container(&scene.doc)?)?;
    fs::write(out.join("parameters.json"), serde_json::to_vec_pretty(&params)?)?;
    Ok(())
}
