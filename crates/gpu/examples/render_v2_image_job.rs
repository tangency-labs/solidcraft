//! Opt-in end-to-end entry point: use the real SolidCraft command session, not fixture JSON.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::{path, wavefront};
use solidcraft_render::job::{CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, sync::Arc, time::Duration};

fn check_executor(session: &mut Session, params: &Value, expected: &str) -> Result<Value, Box<dyn Error>> {
    let checked = session.execute("render.preflight", params)?;
    if checked["resolved"]["executor"] != expected {
        return Err(format!("expected {expected}, got {checked}").into());
    }
    Ok(checked)
}

fn refuse(session: &mut Session, params: &Value, expected: &str) -> Result<String, Box<dyn Error>> {
    let mut messages = Vec::new();
    for command in ["render.preflight", "render.start"] {
        match session.execute(command, params) {
            Err(error) if error.to_string().contains(expected) => messages.push(error.to_string()),
            other => return Err(format!("{command} should refuse {params} with {expected:?}; got {other:?}").into()),
        }
    }
    Ok(messages.join("; "))
}

fn main() -> Result<(), Box<dyn Error>> {
    let output = std::env::args_os().nth(1).ok_or("usage: render_v2_image_job NEW_OUTPUT_DIR")?;
    let out = Path::new(&output);
    fs::create_dir(out)?;
    let v2 = wavefront::host()?;
    let mut session = Session::default();
    session.set_render_job_host(Some(CpuHost::cooperative()))?;
    session.execute("solid.box", &json!({"length":45,"width":32,"height":18,"body_name":"Wavefront box"}))?;
    session.execute("appearance.assign", &json!({"bodies":["Wavefront box"],"color":"#9d5736","opacity":1.0}))?;
    let saved = solidcraft_io::write_design_container(&session.doc)?;
    fs::write(out.join("example-design.solidcraft"), &saved)?;
    session = Session::new(solidcraft_io::read_design(&saved)?);
    session.set_render_job_host(Some(CpuHost::cooperative()))?;
    let plain = json!({"settings":{"width":128,"height":96}});
    let legacy = json!({"progressive":true,"samples":8,"settings":{"width":128,"height":96}});
    let saved_legacy = json!({"settings":{"width":128,"height":96,"job":{"method":"gpu_path"}}});
    let opt_in = json!({"progressive":true,"experimental_executor":"penumbra","samples":8,"settings":{"width":128,"height":96}});
    check_executor(&mut session, &plain, "cpu-product")?;
    session.register_render_job_host(path::host()?)?;
    check_executor(&mut session, &legacy, "gpu-path")?;
    let no_v2 = refuse(&mut session, &opt_in, "experimental Penumbra image executor is not installed")?;

    // A session with V2 but no legacy GPU cannot use V2 implicitly.
    let mut v2_only = Session::new(solidcraft_io::read_design(&saved)?);
    v2_only.set_render_job_host(Some(CpuHost::cooperative()))?;
    v2_only.register_render_job_host(v2.clone())?;
    check_executor(&mut v2_only, &opt_in, wavefront::EXECUTOR_ID)?;
    let saved_without_legacy = refuse(&mut v2_only, &saved_legacy, "saved gpu_path method requires an installed gpu-path executor")?;
    for command in ["render.preflight", "render.start"] {
        if v2_only.execute(command, &legacy).is_ok() {
            return Err(format!("{command} silently resolved an implicit request to V2").into());
        }
    }

    session.register_render_job_host(v2)?;
    let mut alias = opt_in.clone();
    alias["experimental_executor"] = json!("wavefront_v2");
    assert_eq!(wavefront::EXECUTOR_ID, "penumbra");
    check_executor(&mut session, &alias, "penumbra")?;

    check_executor(&mut session, &plain, "cpu-product")?;
    check_executor(&mut session, &legacy, "gpu-path")?;
    check_executor(&mut session, &saved_legacy, "gpu-path")?;
    let mut saved_v2 = saved_legacy;
    saved_v2["experimental_executor"] = json!("penumbra");
    check_executor(&mut session, &saved_v2, wavefront::EXECUTOR_ID)?;
    let mut saved_alias=saved_v2.clone();
    saved_alias["experimental_executor"] = json!("wavefront_v2");
    assert_eq!(
        check_executor(&mut session, &saved_alias, "penumbra")?["resolved"],
        check_executor(&mut session, &saved_v2, "penumbra")?["resolved"],
    );
    let mut wrong_form = saved_v2;
    wrong_form["samples"] = json!(16);
    refuse(&mut session, &wrong_form, "saved job already defines the active method")?;
    refuse(&mut session, &json!({"experimental_executor":"penumbra"}), "experimental_executor requires progressive rendering")?;
    refuse(&mut session, &json!({"progressive":true,"experimental_executor":"unrecognized"}), "unknown variant")?;
    let mut oversized = json!({"progressive":true,"samples":8,"settings":{"width":1100,"height":64}});
    check_executor(&mut session, &oversized, "gpu-path")?;
    oversized["experimental_executor"] = json!("penumbra");
    for command in ["render.preflight", "render.start"] {
        if session.execute(command, &oversized).is_ok() {
            return Err(format!("{command} silently fell back for an oversized V2 request").into());
        }
    }
    let mut unsupported = opt_in.clone();
    unsupported["denoise"] = json!(true);
    let refusal = refuse(&mut session, &unsupported, "denoise requires the native gpu-path executor")?;
    let params = json!({
        "progressive":true,"experimental_executor":"penumbra","samples":48,"max_depth":4,"seed":37,"linear_exr":true,
        "lighting":{"environment":[0.11,0.12,0.17],"area_lights":[
            {"center":[-36,-35,62],"u":[0,18,0],"v":[20,0,0],"radiance":[5.8,4.7,4.2]},
            {"center":[45,35,52],"u":[0,13,0],"v":[14,0,0],"radiance":[3.2,4.1,5.7]}
        ]},
        "settings":{"width":640,"height":460,"camera":{"target":[22.5,16.0,9.0],"yaw":-0.58,"pitch":0.55,"distance":102.0,"fov":0.52},"background":[29,34,44]}
    });
    let checked = check_executor(&mut session, &params, wavefront::EXECUTOR_ID)?;
    fs::write(out.join("preflight.json"), serde_json::to_vec_pretty(&checked)?)?;
    let original = session.doc.clone();
    let started = session.execute("render.start", &params)?;
    if started["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err(format!("preflight/start disagree: {started}").into());
    }
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let work = session.render_job_handle(id)?;
    let done = work.wait_timeout(Duration::from_secs(90))?;
    if done.progress.phase != Phase::Completed {
        return Err(format!("render did not complete: {:?}", done.error).into());
    }
    let status = session.execute("render.status", &json!({"job":id}))?;
    let png = out.join("solidcraft-v2-image-job.png");
    let exr = out.join("solidcraft-v2-image-job.exr");
    session.execute("render.export", &json!({"job":id,"path":png}))?;
    session.execute("render.export", &json!({"job":id,"path":exr,"format":"exr"}))?;
    let frame = work.frame()?.ok_or("completed job has no frame")?;
    if fs::read(&png)? != frame.png() || Some(fs::read(&exr)?.as_slice()) != frame.linear_exr() {
        return Err("export did not match retained frame/master".into());
    }
    if !Arc::ptr_eq(&original, &session.doc) {
        return Err("image work modified the CAD document".into());
    }
    let receipt: Value = json!({"status":status,"default_before_and_after":"cpu-product",
        "implicit_progressive_and_saved_gpu_path":"gpu-path","missing_v2":no_v2,"missing_saved_gpu_path":saved_without_legacy,
        "oversized_v2_refused_with_legacy_available":true,"implicit_v2_refused_without_legacy":true,"roundtrip_cad_document":true,"unsupported_denoising":refusal,"export_bytes_match_retained_frame":true,"document_unchanged":true});
    fs::write(out.join("verified.json"), serde_json::to_vec_pretty(&receipt)?)?;
    println!("{}", serde_json::to_string(&receipt)?);
    Ok(())
}
