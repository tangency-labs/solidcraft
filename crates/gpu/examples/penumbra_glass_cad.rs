//! Candidate smooth glass scene. Worked jobs use the experimental image host only.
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
    let status = s.render_job_handle(id)?.wait_timeout(Duration::from_secs(120))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{name}: {:?}", status.error).into());
    }
    s.execute("render.export", &json!({"job":id,"path":out.join(format!("{name}.png")),"format":"png"}))?;
    s.execute("render.export", &json!({"job":id,"path":out.join(format!("{name}.exr")),"format":"exr"}))?;
    fs::write(out.join(format!("{name}.json")), serde_json::to_vec_pretty(&s.execute("render.status", &json!({"job":id}))?)?)?;
    Ok(())
}
fn refuse(s: &mut Session, params: &Value, expected: &str) -> Result<(), Box<dyn Error>> {
    for command in ["render.preflight", "render.start"] {
        match s.execute(command, params) {
            Err(e) if e.to_string().contains(expected) => {}
            other => return Err(format!("{command} expected {expected:?}; got {other:?}").into()),
        }
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let output = std::env::args_os().nth(1).ok_or("usage: render_v2_glass_box NEW_OUTPUT_DIR")?;
    let out = Path::new(&output);
    fs::create_dir(out)?;
    let root = fs::canonicalize(out)?;
    let out = root.as_path();
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    scene.execute("solid.box", &json!({"length":45,"width":32,"height":18,"body_name":"Optical solid"}))?;
    let mut params = json!({
      "progressive":true,"experimental_executor":"wavefront_v2","samples":48,"max_depth":8,"seed":37,"linear_exr":true,
      "lighting":{"environment":[1.0,1.0,1.0]},
      "settings":{"width":65,"height":65,"camera":{"target":[22.5,16.0,9.0],"yaw":0.0,"pitch":0.0,"distance":85.0,"fov":0.25},"background":[15,20,28]},
      "raytrace":{"dielectrics":[{"body_index":0,"body_name":"Optical solid","boundary":"closed_box","ior":1.0,"absorption_per_mm":[0.0,0.0,0.0],"thickness_mm":0}]}
    });
    capture(&mut scene, &params, out, "matched-clear")?;
    params["raytrace"]["dielectrics"][0]["absorption_per_mm"] = json!([0.03, 0.015, 0.0]);
    capture(&mut scene, &params, out, "matched-absorbing")?;
    let mut unsupported = params.clone();
    unsupported["raytrace"]["dielectrics"][0]["model"] = json!({"roughness":0.2});
    refuse(&mut scene, &unsupported, "at least 1.06 in every band")?;
    unsupported["raytrace"]["dielectrics"][0]["ior"] = json!(1.5);
    unsupported["raytrace"]["dielectrics"][0]["model"] = json!({"roughness":0.95});
    refuse(&mut scene, &unsupported, "roughness 0.08..0.70")?;
    unsupported["raytrace"]["dielectrics"][0]["model"] = json!({"thin_film":{"ior":1.4,"thickness_nm":300.0}});
    refuse(&mut scene, &unsupported, "thin-film coatings")?;
    unsupported["raytrace"]["dielectrics"][0]["model"] = json!({"dispersion":{"abbe_number":24.0}});
    unsupported["samples"] = json!(47);
    refuse(&mut scene, &unsupported, "sample count divisible by three")?;
    let mut inside = params.clone();
    inside["settings"]["camera"]["distance"] = json!(2.0);
    refuse(&mut scene, &inside, "camera outside")?;
    scene.execute("solid.box", &json!({"length":160,"width":160,"height":2,"corner":[-57,-64,-3],"body_name":"Studio plinth"}))?;
    scene.execute("appearance.assign", &json!({"bodies":["Studio plinth"],"color":"#3f5276","opacity":1.0}))?;
    let mut visual = json!({
      "progressive":true,"experimental_executor":"wavefront_v2","samples":48,"max_depth":12,"seed":37,"linear_exr":true,
      "lighting":{"environment":[0.13,0.19,0.26],"area_lights":[
         {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
         {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]},
         {"center":[40,-22,35],"u":[-16,0,0],"v":[0,1,7],"radiance":[2.0,3.8,5.6]}
      ]},
      "settings":{"width":192,"height":144,"camera":{"target":[22.5,16.0,7.0],"yaw":-0.58,"pitch":0.57,"distance":114.0,"fov":0.52},"background":[15,20,28]},
      "raytrace":{"dielectrics":[{"body_index":0,"body_name":"Optical solid","boundary":"closed_box","ior":1.5,"absorption_per_mm":[0.024,0.006,0.0015],"thickness_mm":0}]}
    });
    capture(&mut scene, &visual, out, "glass-tinted")?;
    visual["raytrace"]["dielectrics"][0]["absorption_per_mm"] = json!([0, 0, 0]);
    capture(&mut scene, &visual, out, "glass-clear")?;
    visual["raytrace"]["dielectrics"][0]["model"] = json!({"roughness":0.25});
    capture(&mut scene, &visual, out, "glass-rough")?;

    // Neutral high-contrast shapes let the colour shift show against geometry,
    // instead of attributing inherited coloured lights to dispersion.
    for j in 0..5 {
        let name = format!("Dispersion bar {j}");
        scene.execute(
            "solid.box",
            &json!({
                "length":1.0,"width":0.8,"height":24.0,"corner":[7.0+7.0*f64::from(j),43.0,0.0],
                "body_name":name,"operation":"new"
            }),
        )?;
        scene.execute("appearance.assign", &json!({"bodies":[name],"color":"#f2f2f2","opacity":1.0}))?;
    }
    visual["settings"]["camera"] = json!({"target":[22.5,16.0,7.0],"yaw":-0.55,"pitch":0.12,"distance":103.0,"fov":0.42});
    visual["lighting"] = json!({"environment":[0.12,0.12,0.12],"area_lights":[
        {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.0,5.0,5.0]},
        {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.0,3.0,3.0]}
    ]});
    visual["raytrace"]["dielectrics"][0]["model"] = json!({"roughness":0.0});
    capture(&mut scene, &visual, out, "glass-neutral-pattern")?;
    visual["raytrace"]["dielectrics"][0]["model"] = json!({"dispersion":{"abbe_number":14.0}});
    capture(&mut scene, &visual, out, "glass-dispersive-pattern")?;

    fs::write(out.join("design.solidcraft"), solidcraft_io::write_design_container(&scene.doc)?)?;
    Ok(())
}
