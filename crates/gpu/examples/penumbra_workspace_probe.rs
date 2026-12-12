//! Headless qualification of the native Workspace Check/Start ownership path.
//! Does not register or change a shipping UI or saved recipe.
#[path = "penumbra_workspace_probe/render_plan.rs"]
#[allow(dead_code)]
mod render_plan;
use render_plan::*;
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, CpuHost, JobId, Phase};
use std::{
    error::Error,
    fs,
    time::{Duration, Instant},
};

fn request(plan: Plan, settings: &Value) -> Result<Value, &'static str> {
    // This first adapter consumes qualified opaque one-shot settings only;
    // feature-aware material, denoise and fallback bindings are not inferred.
    if plan.producer != Producer::Penumbra || !plan.keep_raw || plan.filtered_derivative || plan.requested != Features::NONE {
        return Err("unsupported opaque workspace adapter plan");
    }
    let mut settings = settings.clone();
    let obj = settings.as_object_mut().ok_or("intended workspace settings must be an object")?;
    obj.insert("width".to_owned(), json!(plan.size[0]));
    obj.insert("height".to_owned(), json!(plan.size[1]));
    Ok(json!({
        "settings":settings,"progressive":true,"experimental_executor":"wavefront_v2",
        "linear_exr":true,"samples":plan.samples,"max_depth":plan.bounces,"seed":37
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let output = std::env::args_os().nth(1).ok_or("usage: penumbra_workspace_probe NEW_OUTPUT_DIR")?;
    fs::create_dir(&output)?;
    let out = fs::canonicalize(output)?;
    let mut scene = Session::default();
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    scene.register_render_job_host(wavefront::host()?)?;
    scene.execute("solid.box", &json!({"length":28,"width":20,"height":14,"body_name":"Workspace test coupon"}))?;
    let recipe = Recipe {
        quality: Quality::Studio,
        size: [192, 144],
        required: Features::NONE,
        manual: Manual { samples: Some(36), bounces: None },
        allow_qualified_cpu: false,
        // Fixture handles use the live document/revision. The complete captures
        // and source equality are owned by the real preparation/finish code.
        snapshot: Snapshot { document: scene.uid, geometry: scene.revision, transforms: 0, material_bindings: 0, lights: 0, camera: 0 },
    };
    let caps = Caps {
        producer: Producer::Penumbra,
        max_side: 1024,
        max_pixels: 524288,
        max_samples: 512,
        max_bounces: 16,
        features: Features::NONE,
        raw_linear: true,
    };
    let plan = resolve(recipe, Some(caps), None).map_err(|e| format!("{e:?}"))?;
    let settings = json!({"camera":{"target":[14.0,10.0,7.0],"yaw":-0.64,"pitch":0.51,"distance":76.0,"fov":0.51},"background":[15,20,28]});
    let params = request(plan, &settings)?;
    let run = |s: Session, k, t| prepare(s, k, params.clone(), t);
    let mut checked = run(scene.scratch(), Kind::Check, CancelToken::default())?;
    let preflight = finish_retained(&mut scene, &mut checked)?;
    if preflight["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err(format!("wrong executor: {preflight}").into());
    }
    if finish_retained(&mut scene, &mut checked).is_ok() {
        return Err("duplicate Check was accepted".into());
    }

    // Work can be cancelled after preparation but before commit.
    let token = CancelToken::default();
    let mut cancelled = run(scene.scratch(), Kind::Start, token.clone())?;
    token.cancel();
    if finish_retained(&mut scene, &mut cancelled).is_ok() {
        return Err("cancelled preparation was submitted".into());
    }

    let mut valid = run(scene.scratch(), Kind::Start, CancelToken::default())?;
    let mut stale = run(scene.scratch(), Kind::Start, CancelToken::default())?;
    let started = finish_retained(&mut scene, &mut valid)?;
    if finish_retained(&mut scene, &mut valid).is_ok() {
        return Err("duplicate Start was accepted".into());
    }
    let id: JobId = serde_json::from_value(started["job"].clone())?;
    let handle = scene.render_job_handle(id)?;
    let limit = Instant::now() + Duration::from_secs(60);
    let mut checkpoints = Vec::new();
    while Instant::now() < limit {
        if let Some(preview) = handle.preview()? {
            let count = preview.info.samples_per_pixel;
            if !checkpoints.contains(&count) {
                if handle.frame()?.is_some() {
                    return Err("provisional image appeared in final slot".into());
                }
                checkpoints.push(count);
                fs::write(out.join(format!("preview-{count}spp.png")), preview.png())?;
            }
        }
        if handle.status()?.progress.phase.terminal() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let status = handle.wait_timeout(Duration::from_secs(1))?;
    if checkpoints != [3, 12] || handle.preview()?.is_some() {
        return Err(format!("invalid preview lifecycle: {checkpoints:?}, status: {status:?}").into());
    }
    if status.progress.phase != Phase::Completed {
        return Err(format!("probe failed: {:?}", status.error).into());
    }
    for format in ["png", "exr"] {
        scene.execute("render.export", &json!({"job":id,"path":out.join(format!("workspace.{format}")),"format":format}))?;
    }
    let status = scene.execute("render.status", &json!({"job":id}))?;
    scene.execute("solid.box", &json!({"length":4,"width":4,"height":4,"corner":[40,40,40],"body_name":"Scene changed","operation":"new"}))?;
    match finish_retained(&mut scene, &mut stale) {
        Err(err) if err.to_string().contains("source changed") => (),
        other => return Err(format!("expected stale CAD refusal: {other:?}").into()),
    }
    let result = json!({"status":status,"admitted":{"width":plan.size[0],"height":plan.size[1],"samples":plan.samples,"bounces":plan.bounces},
        "preview_samples":checkpoints,"stale_rejected":true,"cancelled_rejected":true,"duplicate_check_rejected":true,"duplicate_start_rejected":true});
    fs::write(out.join("verified-workspace.json"), serde_json::to_vec_pretty(&result)?)?;
    Ok(())
}
