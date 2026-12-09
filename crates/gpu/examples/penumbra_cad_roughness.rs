//! Native CAD control trial: change only the optical finish of a cylinder.
use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CpuHost, JobId};
use std::{error::Error, fs, time::Duration};

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let output = std::env::args_os().nth(1).ok_or("Usage: penumbra_cad_roughness NEW_OUTPUT_DIR")?;
    fs::create_dir(&output)?;
    let output = fs::canonicalize(output)?;
    let mut cad = Session::default();
    cad.execute("solid.cylinder", &json!({"radius":5.0,"height":14.0,"base":[0.,0.,0.],"axis":"Z","body_name":"Reflectance coupon"}))?;
    let geometry = solidcraft_io::write_design_container(&cad.doc)?;
    let host = wavefront::host()?;
    for (finish, roughness) in [("polished", 0.15), ("satin", 0.48)] {
        let mut cad = Session::new(solidcraft_io::read_design(&geometry)?);
        cad.execute(
            "appearance.assign",
            &json!({"bodies":["Reflectance coupon"],"color":"#d6d6d6","pbr":{"metallic":1.0,"roughness":roughness,"dielectric_ior":1.5}}),
        )?;
        let saved = solidcraft_io::write_design_container(&cad.doc)?;
        fs::write(output.join(format!("{finish}.solidcraft")), &saved)?;
        for (illumination, lights) in
            [("light", json!([{"center":[-19.,0.,7.],"u":[0.,1.3,0.],"v":[0.,0.,5.],"radiance":[24.,24.,24.]}])), ("dark", json!([]))]
        {
            let key = format!("{finish}-{illumination}");
            let mut session = Session::new(solidcraft_io::read_design(&saved)?);
            session.set_render_job_host(Some(CpuHost::cooperative()))?;
            session.register_render_job_host(host.clone())?;
            let document = session.doc.clone();
            let req = json!({"progressive":true,"experimental_executor":"wavefront_v2","linear_exr":true,"transparent_background":true,
                "samples":256,"max_depth":3,"seed":37,"lighting":{"environment":[0.12,0.12,0.12],"area_lights":lights},
                "settings":{"width":208,"height":208,"camera":{"target":[0.,0.,7.],"yaw":std::f64::consts::FRAC_PI_2,"pitch":0.0,"distance":31.0,"fov":0.0}}});
            let pre = session.execute("render.preflight", &req)?;
            if pre["resolved"]["executor"] != wavefront::EXECUTOR_ID {
                return Err("wrong executor".into());
            }
            let started = session.execute("render.start", &req)?;
            let id: JobId = serde_json::from_value(started["job"].clone())?;
            let work = session.render_job_handle(id)?;
            let _ = work.wait_timeout(Duration::from_secs(120))?;
            let frame = work.frame()?.ok_or("missing frame")?;
            for (ext, bytes) in [("png", frame.png()), ("exr", frame.linear_exr().ok_or("missing linear master")?)] {
                let target = output.join(format!("{key}.{ext}"));
                session.execute("render.export", &json!({"job":id,"path":target,"format":ext}))?;
                if fs::read(target)? != bytes {
                    return Err("export differs from retained frame".into());
                }
            }
            if !std::sync::Arc::ptr_eq(&document, &session.doc) {
                return Err("render changed CAD design".into());
            }
            fs::write(output.join(format!("{key}.json")), serde_json::to_vec_pretty(&session.execute("render.status", &json!({"job":id}))?)?)?;
        }
    }
    Ok(())
}
