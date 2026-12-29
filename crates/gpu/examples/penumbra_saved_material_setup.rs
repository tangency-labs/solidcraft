//! End-to-end saved-job selection with actual CAD texture and coat resources.
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::{path, wavefront};
use solidcraft_render::job::{CancelToken, CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};
type R<T> = Result<T, Box<dyn Error>>;
const SHOT: &str = "Penumbra Material Library";
fn refuse(s: &mut Session, p: &Value, part: &str) -> R<()> {
    for c in ["render.preflight", "render.start"] {
        match s.execute(c, p) {
            Err(e) if e.to_string().contains(part) => (),
            other => return Err(format!("{c}: expected {part} refusal, got {other:?}").into()),
        }
    }
    Ok(())
}
fn select(s: &mut Session, p: &Value, id: &str) -> R<Value> {
    let v = s.execute("render.preflight", p)?;
    if v["resolved"]["executor"] != id {
        return Err(format!("expected {id}, got {v:?}").into());
    }
    Ok(v)
}
fn load(bytes: &[u8]) -> R<Session> {
    let mut s = Session::new(solidcraft_io::read_design(bytes)?);
    s.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    s.set_render_job_host(Some(CpuHost::cooperative()))?;
    Ok(s)
}
fn wood(input: &Path, out: &Path) -> R<()> {
    fs::create_dir(out)?;
    let mut s = load(&fs::read(input)?)?;
    let name = "Wood Cut Study";
    let inv = s.execute("render.scene", &json!({}))?;
    let bounds = &inv["bounds"];
    let mut c = [0.; 3];
    let mut extent = [0.; 3];
    for i in 0..3 {
        let lo = bounds["min"][i].as_f64().ok_or("no wood lower bound")?;
        let hi = bounds["max"][i].as_f64().ok_or("no wood upper bound")?;
        c[i] = (hi + lo) / 2.;
        extent[i] = hi - lo;
    }
    if !(500.0..=2500.0).contains(&extent[0]) || !(350.0..=1800.0).contains(&extent[1]) {
        return Err("wood demo expects a physical veneer board in millimetres".into());
    }
    let dist = (extent[1].max(extent[0] / 1.58) * 1.12) / 0.8;
    let z = c[2] + extent[2] * 0.5;
    let h = extent[0].max(extent[1]);
    s.execute(
        "render.settings.set",
        &json!({"name":name,"set":{"width":750,"height":475,"exposure_ev":0.0,
 "camera":{"target":[c[0],c[1],z],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":dist,"fov":0.0},
 "job":{"method":"gpu_path","options":{"samples":64,"max_depth":3,"seed":37,"linear_exr":true,
       "lighting":{"environment":[0.14,0.14,0.14],"area_lights":[
         {"center":[c[0]-h*0.17,c[1]+h*0.07,z+h*0.52],"u":[h*0.16,0,0],"v":[0,-h*0.17,0],"radiance":[4.1,3.8,3.5]},
         {"center":[c[0]+h*0.25,c[1]-h*0.17,z+h*0.42],"u":[h*0.17,0,0],"v":[0,-h*0.14,0],"radiance":[1.9,2.1,2.5]}]}}}}}),
    )?;
    let shot = s.execute("render.settings.get", &json!({"name":name}))?;
    assert_eq!(shot["setup"]["surfaces"].as_array().ok_or("wood scan not embedded")?.len(), 1);
    s.register_render_job_host(wavefront::host()?)?;
    let p = json!({"setup":name,"experimental_executor":"wavefront_v2"});
    let checked = select(&mut s, &p, wavefront::EXECUTOR_ID)?;
    let same = s.doc.clone();
    let mut capsule = prepare(s.scratch(), Kind::Start, p, CancelToken::default())?;
    let started = finish_retained(&mut s, &mut capsule)?;
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let h = s.render_job_handle(id)?;
    let st = h.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{:?}", st.error).into());
    }
    let f = h.frame()?.ok_or("missing frame")?;
    assert!(Arc::ptr_eq(&same, &s.doc));
    fs::write(out.join("oak-native.png"), f.png())?;
    fs::write(out.join("oak-native.exr"), f.linear_exr().ok_or("missing master")?)?;
    fs::write(
        out.join("wood-verified.json"),
        serde_json::to_vec_pretty(&json!({"saved_embedded_maps":checked["textures"],
         "native_wood_board_extent_mm":extent,"samples":checked["options"]["samples"],"document_unchanged":true}))?,
    )?;
    Ok(())
}
fn main() -> R<()> {
    solidcraft_engine_app::install();
    let a = std::env::args_os().collect::<Vec<_>>();
    if a.len() == 4 && a[1] == "--wood" {
        return wood(Path::new(&a[2]), Path::new(&a[3]));
    }
    if a.len() != 3 {
        return Err("usage: penumbra_saved_material_setup INPUT.sc NEW_OUT".into());
    }
    let out = Path::new(&a[2]);
    fs::create_dir(out)?;
    let mut saved = load(&fs::read(&a[1])?)?;
    let full = saved.execute("render.settings.get", &json!({"name":SHOT}))?["setup"].clone();
    assert_eq!(full["surfaces"].as_array().ok_or("missing saved surface bindings")?.len(), 3);
    assert_eq!(full["coats"].as_array().ok_or("missing saved coat")?.len(), 1);
    saved.execute(
        "render.settings.set",
        &json!({"name":SHOT,"set":{"width":368,"height":248,
   "camera":{"target":[0,0,2],"yaw":0.0,"pitch":std::f64::consts::FRAC_PI_2,"distance":69.,"fov":0.0},
   "job":{"method":"gpu_path","options":{"samples":24,"max_depth":3,"seed":121,"linear_exr":true,
     "lighting":{"environment":[0,0,0],"directional_lights":[{"direction":[0.58,0.58,0.57],"color":[1.,1.,1.],"intensity":3.0}]}}}}}),
    )?;
    let bytes = solidcraft_io::write_design_container(&saved.doc)?;
    fs::write(out.join("saved-material-shot.sc"), &bytes)?;
    let mut s = load(&bytes)?;
    let p = json!({"setup":SHOT,"experimental_executor":"wavefront_v2"});
    let legacy = json!({"setup":SHOT});
    let stronger = json!({"setup":SHOT,"experimental_executor":"wavefront_v2","samples":99});
    s.register_render_job_host(path::host()?)?;
    select(&mut s, &legacy, "gpu-path")?;
    refuse(&mut s, &p, "experimental Wavefront V2 image executor is not installed")?;
    refuse(&mut s, &stronger, "saved job already defines the active method")?;
    let raster = json!({"settings":{"width":64,"height":64,"job":{"method":"raster"}},"experimental_executor":"wavefront_v2"});
    refuse(&mut s, &raster, "saved job already defines the active method")?;
    let cpu = json!({"settings":{"width":64,"height":64,"job":{"method":"cpu_raytrace"}},"experimental_executor":"wavefront_v2"});
    refuse(&mut s, &cpu, "saved job already defines the active method")?;
    let v2 = wavefront::host()?;
    s.register_render_job_host(v2.clone())?;
    let mut lone = load(&bytes)?;
    lone.register_render_job_host(v2)?;
    refuse(&mut lone, &legacy, "saved gpu_path method requires an installed gpu-path executor")?;
    select(&mut lone, &p, wavefront::EXECUTOR_ID)?;
    let settings = s.execute("render.settings.get", &json!({"name":SHOT}))?["setup"].clone();
    let inline = json!({"settings":settings,"experimental_executor":"wavefront_v2"});
    let vi = select(&mut s, &inline, wavefront::EXECUTOR_ID)?;
    let vf = select(&mut s, &p, wavefront::EXECUTOR_ID)?;
    for k in ["request", "options", "textures", "coats"] {
        assert_eq!(vf[k], vi[k], "{k}");
    }
    assert_eq!(vf["options"]["samples"], 24);
    assert_eq!(vf["options"]["max_depth"], 3);
    assert_eq!(vf["options"]["seed"], 121);
    assert_eq!(vf["textures"]["bodies"], 3);
    assert_eq!(vf["coats"].as_array().unwrap().len(), 1);
    let mut no = load(&bytes)?;
    no.register_render_job_host(path::host()?)?;
    no.register_render_job_host(wavefront::host()?)?;
    let mut unsupported = inline.clone();
    unsupported["settings"]["job"]["options"]["denoise"] = json!(true);
    refuse(&mut no, &unsupported, "denoise requires the native gpu-path executor")?;
    let same = s.doc.clone();
    // The same preparation and retained submission path the workspace uses.
    let mut capsule = prepare(s.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let started = finish_retained(&mut s, &mut capsule)?;
    assert_eq!(started["resolved"]["executor"], wavefront::EXECUTOR_ID);
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let h = s.render_job_handle(id)?;
    let st = h.wait_timeout(Duration::from_secs(60))?;
    if st.progress.phase != Phase::Completed {
        return Err(format!("{:?}", st.error).into());
    }
    let f = h.frame()?.ok_or("no frame")?;
    let png = out.join("saved-penumbra.png");
    let exr = out.join("saved-penumbra.exr");
    s.execute("render.export", &json!({"job":id,"path":png}))?;
    s.execute("render.export", &json!({"job":id,"path":exr,"format":"exr"}))?;
    assert_eq!(fs::read(png)?, f.png());
    assert_eq!(fs::read(exr)?, f.linear_exr().ok_or("no raw master")?);
    assert!(Arc::ptr_eq(&same, &s.doc));
    let after = s.execute("render.settings.get", &json!({"name":SHOT}))?["setup"].clone();
    assert_eq!(inline["settings"], after);
    let before = s.execute("render.preflight", &legacy)?;
    assert_eq!(before["resolved"]["executor"], "gpu-path");
    fs::write(
        out.join("verified.json"),
        serde_json::to_vec_pretty(&json!({"settings_preserved":true,
   "native_image_and_exr_match_retained_frame":true,"saved_textures":3,"saved_coats":1,"samples":24,"seed":121,"max_depth":3,
   "legacy_default_kept":true,"refusals":6,"no_fallback":true}))?,
    )?;
    Ok(())
}
