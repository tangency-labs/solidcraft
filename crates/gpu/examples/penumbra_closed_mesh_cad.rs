//! True retained-triangle optics on a concave SolidCraft extrusion.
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
    let output = std::env::args_os().nth(1).ok_or("usage: penumbra_closed_mesh_cad NEW_OUTPUT_DIR")?;
    fs::create_dir(&output)?;
    let out = fs::canonicalize(output)?;
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    scene.execute("sketch.create", &json!({"plane":"XY","name":"Re-entrant optical section"}))?;
    scene.execute("sketch.line", &json!({"points":[[0,0],[32,0],[32,10],[14,10],[14,24],[0,24]],"closed":true}))?;
    scene.execute("sketch.finish", &json!({}))?;
    scene.execute("solid.extrude", &json!({"distance":18, "body_name":"Stepped glass"}))?;
    let geometry = scene.execute("render.scene", &json!({}))?;
    let bodies = geometry["bodies"].as_array().ok_or("missing bodies")?;
    assert_eq!(bodies.len(), 1);
    let tris = bodies[0]["triangles"].as_u64().ok_or("missing triangles")?;
    assert!((13..=128).contains(&tris), "{geometry}");
    fs::write(out.join("geometry.json"), serde_json::to_vec_pretty(&geometry)?)?;
    let mut params = json!({
       "progressive":true,"experimental_executor":"wavefront_v2","samples":24,"max_depth":12,"seed":37,"linear_exr":true,
       "lighting":{"environment":[1,1,1]},
       "settings":{"width":65,"height":55,"camera":{"target":[16,12,9],"yaw":std::f64::consts::FRAC_PI_2,
           "pitch":0,"distance":90,"fov":0.34}},
       "raytrace":{"dielectrics":[{"body_index":0,"body_name":"Stepped glass","boundary":"closed_mesh","ior":1,
                                  "absorption_per_mm":[0,0,0],"thickness_mm":0}]}
    });
    capture(&mut scene, &params, &out, "clear")?;
    params["raytrace"]["dielectrics"][0]["absorption_per_mm"] = json!([0.038, 0.015, 0.004]);
    capture(&mut scene, &params, &out, "absorbing")?;
    let mut bad = params.clone();
    bad["raytrace"]["dielectrics"][0]["shadow_transmission"] = json!(true);
    refuse(&mut scene, &bad, "straight transparent shadows")?;
    let mut bad = params.clone();
    bad["settings"]["camera"]["distance"] = json!(5);
    refuse(&mut scene, &bad, "camera outside bounds")?;
    let mut bad = params.clone();
    bad["raytrace"]["dielectrics"][0]["ior"] = json!(1.52);
    bad["raytrace"]["dielectrics"][0]["model"] = json!({"roughness":0.25});
    refuse(&mut scene, &bad, "polished nondispersive glass")?;
    fs::write(out.join("oracle-parameters.json"), serde_json::to_vec_pretty(&params)?)?;
    scene.execute(
        "solid.box",
        &json!({"length":100,"width":100,"height":2,"corner":[-30,-35,-3],
        "body_name":"Slate stage","operation":"new"}),
    )?;
    scene.execute("appearance.assign", &json!({"bodies":["Slate stage"],"color":"#3f5276","opacity":1}))?;
    params["samples"] = json!(48);
    params["settings"] = json!({"width":256,"height":176,"camera":{
        "target":[13,12,7],"yaw":-0.77,"pitch":0.77,"distance":100,"fov":0.49}});
    params["lighting"] = json!({"environment":[0.15,0.2,0.27],"area_lights":[
         {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
         {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]},
         {"center":[40,-22,35],"u":[-16,0,0],"v":[0,1,7],"radiance":[2.0,3.8,5.6]}]});
    params["raytrace"]["dielectrics"][0]["ior"] = json!(1.52);
    params["raytrace"]["dielectrics"][0]["absorption_per_mm"] = json!([0.028, 0.004, 0.018]);
    capture(&mut scene, &params, &out, "closed-mesh")?;
    fs::write(out.join("parameters.json"), serde_json::to_vec_pretty(&params)?)?;
    fs::write(out.join("OPUS-Shape-Study.solidcraft"), solidcraft_io::write_design_container(&scene.doc)?)?;
    Ok(())
}
