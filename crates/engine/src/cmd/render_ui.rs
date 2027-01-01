//! Transient Render view requests and explicit refusals for planned interactions.
use super::CommandSpec;
use crate::schema::appearance::{AppearancePaintParams, AppearancePaintResult, AppearancePickUpParams, AppearancePickUpResult};
use crate::schema::render_jobs::Job;
use crate::schema::render_lights::{MuteParams, SoloParams};
use crate::schema::{
    TypedContract, output_schema_for,
    render_ui::{
        BatchParams, BatchResult, CheckReport, CloseResultParams, CompareDivider, CompareParams, CompareSide, OutputSize, RESULT_VIEW_FORMS,
        ResultIndex, ResultViewName, ResultViewParams, ResultViewResult,
    },
};
use crate::{Result, Session, params::bad};
use serde_json::{Value, json};

const SOLO: crate::schema::TypedContract<SoloParams> = crate::schema::TypedContract::new();
const MUTE: crate::schema::TypedContract<MuteParams> = crate::schema::TypedContract::new();
const PAINT: TypedContract<AppearancePaintParams> = TypedContract::new();
const PICK_UP: TypedContract<AppearancePickUpParams> = TypedContract::new();

fn solo(_: &mut crate::Session, params: &serde_json::Value) -> crate::Result<serde_json::Value> {
    let command = "render.lights.solo";
    if !params.is_object() {
        return Err(crate::params::bad(command, "expected an object"));
    }
    let input: SoloParams = serde_json::from_value(params.clone()).map_err(|e| crate::params::bad(command, e.to_string()))?;
    if input.solo && input.id.is_none() {
        return Err(crate::params::bad(command, "solo requires a light id"));
    }
    if let Some(id) = &input.id {
        crate::render_lights::parse_id(id).map_err(|e| crate::params::bad(command, e))?;
    }
    serde_json::to_value(input).map_err(|e| crate::params::bad(command, e.to_string()))
}

fn mute(_: &mut crate::Session, params: &serde_json::Value) -> crate::Result<serde_json::Value> {
    let command = "render.lights.mute";
    if !params.is_object() {
        return Err(crate::params::bad(command, "expected an object"));
    }
    let input: MuteParams = serde_json::from_value(params.clone()).map_err(|e| crate::params::bad(command, e.to_string()))?;
    crate::render_lights::parse_id(&input.id).map_err(|e| crate::params::bad(command, e))?;
    serde_json::to_value(input).map_err(|e| crate::params::bad(command, e.to_string()))
}
const RESULT_INDEX: TypedContract<ResultIndex> = TypedContract::new();
const RESULT_VIEW: TypedContract<ResultViewParams> = TypedContract::new();
const CLOSE_RESULT: TypedContract<CloseResultParams> = TypedContract::new();
const OUTPUT_SIZE: TypedContract<OutputSize> = TypedContract::new();
const COMPARE: TypedContract<CompareParams> = TypedContract::new();
const DIVIDER: TypedContract<CompareDivider> = TypedContract::new();
const BATCH: TypedContract<BatchParams> = TypedContract::new();

const CHECK_REPORT: TypedContract<CheckReport> = TypedContract::new();

/// `reply` as the command's own JSON: the reply type is what its output schema describes, so the
/// two cannot drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("render.preflight.copy", "Copy Render Check Report", crate::checked!("render.preflight.copy", copy_check))
        .icon("copy")
        .contract(&CHECK_REPORT)
        .output(output_schema_for::<CheckReport>)
        .noundo()
        .doc_only()
        .params("text: nonempty report, at most 65536 bytes. Validated clipboard request; headless echo only, never renders or edits a design."),
    CommandSpec::new("render.result.select", "Select Render Result", crate::checked!("render.result.select", select_result))
        .icon("render_image").noundo().doc_only()
        .enabled(results_ready)
        .contract(&RESULT_INDEX).output(output_schema_for::<ResultIndex>)
        .params("index: integer 0..7, oldest first; must be retained. Selects a completed result as transient per-document view state; echoes index."),
    CommandSpec::new("render.result.discard", "Discard Render Result", crate::checked!("render.result.discard", discard_result))
        .icon("delete").noundo().doc_only()
        .enabled(results_ready)
        .contract(&RESULT_INDEX).output(output_schema_for::<ResultIndex>)
        .params("index: integer 0..7, oldest first; must be retained. Drops only that transient result, selecting the newest remaining result if necessary; echoes index."),
    CommandSpec::new("render.output.size", "Set Render Output Size", crate::checked!("render.output.size", output_size))
        .icon("settings")
        .contract(&OUTPUT_SIZE)
        .output(output_schema_for::<OutputSize>)
        .noundo()
        .doc_only()
        .params("width, height: 1..16384; custom?: bool. Validated Render output draft request; headless echo only, no design edits or job. The UI separately limits new selections to 8192 per side, 33554432 output pixels and the selected rendering profile."),
    CommandSpec::new("render.result.view", "View Render Image", crate::checked!("render.result.view", result_view))
        .icon("render_image")
        .noundo()
        .doc_only()
        .contract(&RESULT_VIEW)
        .output(output_schema_for::<ResultViewResult>)
        .params("view: model|image|fit|actual|denoise_mask. Guide-mask view requires a selected completed result captured with denoising diagnostics. Validated result canvas request; headless echo only, never starts a job."),
    CommandSpec::new("render.result.close", "Close Render Image", crate::checked!("render.result.close", close_result))
        .icon("close")
        .key("Escape")
        .noundo()
        .doc_only()
        .contract(&CLOSE_RESULT)
        .output(output_schema_for::<ResultViewResult>)
        .params("No parameters. Return to Model Preview; headless echo only, never cancels a job."),
    CommandSpec::new("appearance.paint", "Paint Appearance", crate::checked!("appearance.paint", super::inspect::appearance_gestures::paint))
        .icon("appearance").key("B").noundo()
        .contract(&PAINT).output(output_schema_for::<AppearancePaintResult>)
        .params("appearance or color/name/opacity/pbr: appearance.assign look parameters; validates and returns look for ui.start paint. done?: true ends the UI tool. Programmatic calls never open UI."),
    CommandSpec::new("appearance.pick_up", "Pick Up Appearance", crate::checked!("appearance.pick_up", super::inspect::appearance_gestures::pick_up))
        .icon("select").key("I").noundo()
        .contract(&PICK_UP).output(output_schema_for::<AppearancePickUpResult>)
        .params("target?: appearance.chain target; returns its resolved look, or requests the UI sampling tool when omitted. Programmatic calls never open UI."),

    CommandSpec::new("render.lights.solo","Solo Light",crate::checked!("render.lights.solo",solo))
        .noundo().doc_only().icon("render_scene").at("RENDER SCENE","LIGHTS")
        .contract(&SOLO).output(crate::schema::output_schema_for::<SoloParams>)
        .params("id?: kind:slot light address; solo:bool. Enabling requires an id; false clears solo. Validates and echoes per-document UI view state. Never saves settings, evaluates geometry, opens an editor or changes history."),
    CommandSpec::new("render.lights.mute","Mute Light",crate::checked!("render.lights.mute",mute))
        .noundo().doc_only().icon("render_scene").at("RENDER SCENE","LIGHTS")
        .contract(&MUTE).output(crate::schema::output_schema_for::<MuteParams>)
        .params("id: kind:slot light address; mute:bool. Validates and echoes per-document UI view state, applied to live preview and captured render copies only. Never changes saved settings or history."),
    CommandSpec::new("render.compare", "Compare Images", crate::checked!("render.compare", compare))
        .icon("compare").noundo().doc_only().at("RENDER", "RESULT")
        .enabled(results_ready)
        .contract(&COMPARE).output(output_schema_for::<CompareParams>)
        .params("left, right: live or retained result index 0..7 (oldest first), distinct and retained; OR off:true. Validated per-document comparison view request; headless echo, no rendering or design/history change."),
    CommandSpec::new("render.compare.divider", "Move Render Comparison Divider", crate::checked!("render.compare.divider", divider))
        .icon("compare").noundo().doc_only()
        .contract(&DIVIDER).output(output_schema_for::<CompareDivider>)
        .params("position: finite number, clamped to 0.05..0.95. Transient comparison divider request; headless echo only."),
    CommandSpec::new("render.batch", "Render All Shots", crate::checked!("render.batch", batch))
        .icon("render_image").noundo().doc_only().at("RENDER", "BATCH")
        .enabled(|s| s.render_batch_ready())
        .contract(&BATCH).output(output_schema_for::<BatchResult>)
        .params("request?: render.start parameters, shared across all saved shots except camera. Alternatively saved_settings:true requires a saved GPU path job for each shot on Penumbra without a shared request. finish_variants:true queues the assigned shot and variant pairs with saved settings instead. Default: first saved setup in name order. Captures up to 32 shot cameras and queues sequentially through render.start; returns {queued:n}. Refuses active renders, no shots or stale geometry. render.status (also with {}) and the UI tick advance the queue; Cancel on the active job drops waiting shots. No design/history/revision change."),
];

fn copy_check(_: &mut Session, params: &Value) -> Result<Value> {
    let report: CheckReport = serde_json::from_value(params.clone()).map_err(|e| bad("render.preflight.copy", e.to_string()))?;
    if report.text.is_empty() || report.text.len() > 65536 {
        return Err(bad("render.preflight.copy", "report must contain 1..65536 bytes"));
    }
    Ok(json!({"text":report.text}))
}

fn compare(s: &mut Session, params: &Value) -> Result<Value> {
    let input: CompareParams = serde_json::from_value(params.clone()).map_err(|e| bad("render.compare", e.to_string()))?;
    match input {
        CompareParams::Off(off) if off.off => {
            s.render_jobs.set_comparison(None);
            Ok(json!({"off":true}))
        }
        CompareParams::Pair(pair) => {
            if pair.left == pair.right {
                return Err(bad("render.compare", "comparison sides must differ"));
            }
            let results = s.render_retained_results()?;
            for side in [pair.left, pair.right] {
                if let CompareSide::Result(index) = side
                    && (index > 7 || results.get(index as usize).is_none())
                {
                    return Err(bad("render.compare", "retained result index is out of bounds"));
                }
            }
            let resolve = |side| match side {
                CompareSide::Live(_) => None,
                CompareSide::Result(index) => results.get(index as usize).map(|result| result.frame.job),
            };
            s.render_jobs.set_comparison(Some([resolve(pair.left), resolve(pair.right)]));
            Ok(json!({"left":pair.left,"right":pair.right}))
        }
        _ => Err(bad("render.compare", "off must be true")),
    }
}

fn divider(_: &mut Session, params: &Value) -> Result<Value> {
    let input: CompareDivider = serde_json::from_value(params.clone()).map_err(|e| bad("render.compare.divider", e.to_string()))?;
    if !input.position.is_finite() {
        return Err(bad("render.compare.divider", "position must be finite"));
    }
    Ok(json!({"position":input.position.clamp(0.05,0.95)}))
}

pub(crate) type Shots = std::collections::BTreeMap<String, solidcraft_doc::render_settings::RenderSetup>;

/// Only count assignments on the window thread. Expansion and target checks run
/// with the same immutable document as the first saved request.
pub(crate) fn batch_size(s: &Session, input: &Value) -> Result<usize> {
    if input.get("finish_variants") != Some(&Value::Bool(true)) {
        return Ok(s.doc.render.setups.len());
    }
    let count = s.doc.render.variants.values().map(|v| v.shots.len()).sum();
    if !(1..=32).contains(&count) {
        return Err(bad("render.batch", "assign between 1 and 32 shot and finish pairs"));
    }
    Ok(count)
}

pub(crate) fn variant_shots(s: &Session, input: &Value) -> Result<Option<Shots>> {
    if input.get("finish_variants") != Some(&Value::Bool(true)) {
        return Ok(None);
    }
    batch_size(s, input)?;
    let mut shots = Shots::new();
    let scene = crate::product_scene::extract(s)?;
    for (name, variant) in &s.doc.render.variants {
        if variant.shots.is_empty() {
            continue;
        }
        super::render::variants::resolve(s, &scene, &variant.finishes, "render.batch")?;
        for shot in &variant.shots {
            let mut setup = s.doc.render.setups.get(shot).ok_or_else(|| bad("render.batch", "assigned shot disappeared"))?.clone();
            setup.finishes.clone_from(&variant.finishes);
            setup.validate().map_err(|e| bad("render.batch", e.to_string()))?;
            let label = format!("{shot} · {name}");
            solidcraft_doc::render_settings::RenderSettings::validate_name(&label).map_err(|e| bad("render.batch", e.to_string()))?;
            if shots.insert(label, setup).is_some() {
                return Err(bad("render.batch", "ambiguous shot and finish pair"));
            }
        }
    }
    Ok(Some(shots))
}

/// Make only one transient saved request at a time, in the same order as
/// the camera rows. Both native passes use the same immutable document.
pub(crate) fn saved_batch_rows<'a>(
    s: &'a Session,
    cancel: &'a solidcraft_render::job::CancelToken,
) -> impl ExactSizeIterator<Item = Result<Value>> + 'a {
    batch_rows(&s.doc.render.setups, false, cancel)
}

pub(crate) fn batch_rows<'a>(
    shots: &'a Shots,
    variants: bool,
    cancel: &'a solidcraft_render::job::CancelToken,
) -> impl ExactSizeIterator<Item = Result<Value>> + 'a {
    shots.iter().map(move |(name, setup)| {
        cancel.check().map_err(crate::render_jobs::job_error)?;
        let refusal = |why: &str| bad("render.batch", format!("shot {name}: {why}"));
        if variants && !matches!(setup.job, Some(solidcraft_doc::render_settings::RenderJob::GpuPath { .. })) {
            return Ok(json!({"settings":setup}));
        }
        let Some(solidcraft_doc::render_settings::RenderJob::GpuPath { options, .. }) = &setup.job else {
            return Err(refusal("save GPU path settings before rendering this batch"));
        };
        setup.validate().map_err(|why| refusal(&why.to_string()))?;
        // Saved rows explicitly select Wavefront V2. Reject these native gpu-path
        // controls while visiting every row, before the first host submission.
        if options.denoise {
            return Err(refusal("denoise requires the native gpu-path executor"));
        }
        if options.clamp_indirect.is_some() {
            return Err(refusal("clamp_indirect requires the native gpu-path executor"));
        }
        Ok(json!({"settings":setup,"experimental_executor":"wavefront_v2"}))
    })
}

/// None selects saved rows. The default still shares the first saved setup.
pub(crate) fn shared_batch_request(s: &Session, params: &Value) -> Result<Option<Value>> {
    let input: BatchParams = serde_json::from_value(params.clone()).map_err(|e| bad("render.batch", e.to_string()))?;
    s.render_batch_ready().map_err(|reason| bad("render.batch", reason))?;
    if s.model.is_stale() {
        return Err(bad("render.batch", "finish the modelling gesture before rendering shots"));
    }
    for name in s.doc.render.setups.keys() {
        solidcraft_doc::render_settings::RenderSettings::validate_name(name).map_err(|error| bad("render.batch", error.to_string()))?;
    }
    if input.finish_variants {
        if input.request.is_some() || input.saved_settings {
            return Err(bad("render.batch", "finish_variants uses each shot's saved settings and takes no other options"));
        }
        return Ok(None);
    }
    if input.saved_settings {
        if input.request.is_some() {
            return Err(bad("render.batch", "choose either request or saved_settings"));
        }
        return Ok(None);
    }
    let common = if let Some(request) = input.request {
        Value::Object(request.into_iter().collect())
    } else {
        let setup = s.doc.render.setups.values().next().ok_or_else(|| bad("render.batch", "no saved shots"))?;
        json!({"settings":setup})
    };
    let mut request = common.as_object().cloned().ok_or_else(|| bad("render.batch", "request must be an object"))?;
    let settings = if let Some(name) = request.get("setup") {
        let name = name.as_str().ok_or_else(|| bad("render.batch", "setup must be a saved name"))?;
        if request.contains_key("settings") {
            return Err(bad("render.batch", "choose either setup or settings"));
        }
        s.doc.render.setups.get(name).cloned().ok_or_else(|| bad("render.batch", "unknown saved setup"))?
    } else if let Some(settings) = request.get("settings") {
        serde_json::from_value(settings.clone()).map_err(|e| bad("render.batch", e.to_string()))?
    } else {
        s.doc.render.setups.values().next().cloned().ok_or_else(|| bad("render.batch", "no saved shots"))?
    };
    request.remove("setup");
    // A batch never replaces an active job; malformed replace values must still refuse.
    if request.get("replace").is_some_and(|value| value != &json!(false)) {
        return Err(bad("render.batch", "replace must be false or omitted"));
    }
    request.insert("settings".into(), json!(settings));
    Ok(Some(Value::Object(request)))
}

fn batch(s: &mut Session, params: &Value) -> Result<Value> {
    let common = shared_batch_request(s, params)?;
    let expanded = variant_shots(s, params)?;
    let setups = expanded.as_ref().unwrap_or(&s.doc.render.setups);
    let requests = match common {
        Some(common) => {
            let shared = std::sync::Arc::new(common);
            vec![shared; s.doc.render.setups.len()]
        }
        None if expanded.is_some() => {
            batch_rows(setups, true, &Default::default()).map(|row| row.map(std::sync::Arc::new)).collect::<Result<Vec<_>>>()?
        }
        None => saved_batch_rows(s, &Default::default()).map(|row| row.map(std::sync::Arc::new)).collect::<Result<Vec<_>>>()?,
    };
    let shots = setups
        .iter()
        .zip(requests)
        .map(|((name, shot), request)| crate::render_jobs::BatchShot { name: name.clone(), camera: shot.camera, request })
        .collect();
    let queued = s.start_render_batch(shots)?;
    Ok(json!({"queued":queued}))
}

fn results_ready(s: &Session) -> std::result::Result<(), String> {
    if s.render_jobs.has_results() { Ok(()) } else { Err("no completed render results are retained".into()) }
}

fn indexed_result(s: &mut Session, params: &Value, command: &str, discard: bool) -> Result<Value> {
    let input: ResultIndex = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    if input.index > 7 {
        return Err(bad(command, "index must be in 0..7"));
    }
    s.render_jobs.result_index(input.index as usize, discard).map_err(crate::render_jobs::job_error)?;
    Ok(json!({"index":input.index}))
}

fn select_result(s: &mut Session, params: &Value) -> Result<Value> {
    indexed_result(s, params, "render.result.select", false)
}

fn discard_result(s: &mut Session, params: &Value) -> Result<Value> {
    indexed_result(s, params, "render.result.discard", true)
}

#[cfg(test)]
#[test]
fn render_lights_remaining_planned_commands_refuse_without_mutation() {
    use serde_json::{Value, json};
    assert!(super::find_command("appearance.replace").is_some_and(|command| command.planned.is_none()));
    let mut session = crate::Session::default();
    session.execute("render.settings.set", &json!({"name":"Studio","set":{"width":800}})).unwrap();
    session.execute("render.settings.set", &json!({"name":"Studio","set":{"width":900}})).unwrap();
    session.execute("edit.undo", &json!({})).unwrap();
    let document = session.doc.clone();
    let before = (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty());
    for command in COMMANDS {
        if command.planned.is_none() {
            continue;
        }
        assert!(!command.info(&session).enabled);
        for params in [json!({}), Value::Null, json!([]), json!({"target":1e300,"name":"hostile"})] {
            let error = session.execute(command.id, &params).unwrap_err().to_string();
            assert!(error.contains("not supported yet"), "{error}");
            assert!(std::sync::Arc::ptr_eq(&document, &session.doc));
            assert_eq!(before, (session.undo.len(), session.redo.len(), session.revision, session.evaluations, session.is_dirty()));
        }
    }
}

fn output_size(_: &mut Session, params: &Value) -> Result<Value> {
    let input: OutputSize = serde_json::from_value(params.clone()).map_err(|e| bad("render.output.size", e.to_string()))?;
    if !(1..=16384).contains(&input.width) || !(1..=16384).contains(&input.height) {
        return Err(bad("render.output.size", "dimensions must be in 1..16384"));
    }
    serde_json::to_value(input).map_err(|e| bad("render.output.size", e.to_string()))
}
fn result_view(s: &mut Session, params: &Value) -> Result<Value> {
    let input: ResultViewParams = serde_json::from_value(params.clone()).map_err(|e| bad("render.result.view", e.to_string()))?;
    let view = ResultViewName::parse(&input.view).ok_or_else(|| bad("render.result.view", RESULT_VIEW_FORMS))?;
    if view == ResultViewName::DenoiseMask {
        s.render_jobs.collect().map_err(crate::render_jobs::job_error)?;
        let job = s.render_selected_result().ok_or_else(|| bad("render.result.view", "no completed result is selected"))?;
        let frame = s.render_jobs.frame(job).map_err(crate::render_jobs::job_error)?;
        if frame.denoise_mask_png().is_none() {
            return Err(bad("render.result.view", "the selected result has no denoising guide mask"));
        }
        s.render_jobs.set_comparison(None);
        return reply("render.result.view", ResultViewResult { view, job: Some(Job(job)) });
    }
    if view == ResultViewName::Model {
        s.render_jobs.set_comparison(None);
    }
    reply("render.result.view", ResultViewResult { view, job: None })
}
fn close_result(s: &mut Session, params: &Value) -> Result<Value> {
    if !params.as_object().is_some_and(|p| p.is_empty()) {
        return Err(bad("render.result.close", "expected no parameters"));
    }
    s.render_jobs.set_comparison(None);
    reply("render.result.close", ResultViewResult { view: ResultViewName::Model, job: None })
}

#[cfg(test)]
#[test]
fn output_viewer_requests_are_validated_headless_echoes() {
    let mut s = Session::default();
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.evaluations);
    // Headless requests keep the established per-side range. They allocate no
    // image; the UI and actual renderer independently enforce their envelopes.
    for size in [
        json!({"width":1280,"height":720}),
        json!({"width":1920,"height":1080}),
        json!({"width":7680,"height":4320}),
        json!({"width":16384,"height":1}),
        json!({"width":1,"height":16384}),
        json!({"width":16384,"height":16384}),
    ] {
        assert_eq!(s.execute("render.output.size", &size).unwrap(), size);
    }
    let custom = json!({"width":1920,"height":1080,"custom":true});
    assert_eq!(s.execute("render.output.size", &custom).unwrap(), custom);
    assert!(s.execute("render.output.size", &json!({"width":1920,"height":1080,"custom":"yes"})).is_err());
    for view in ["model", "image", "fit", "actual"] {
        let request = json!({"view":view});
        assert_eq!(s.execute("render.result.view", &request).unwrap(), request);
    }
    assert!(s.execute("render.result.view", &json!({"view":"denoise_mask"})).is_err());
    assert_eq!(s.execute("render.result.close", &json!({})).unwrap(), json!({"view":"model"}));
    for request in [
        json!(null),
        json!({}),
        json!({"width":0,"height":1}),
        json!({"width":1,"height":0}),
        json!({"width":16385,"height":1}),
        json!({"width":1,"height":16385}),
        json!({"width":u64::MAX,"height":1}),
        json!({"width":1,"height":1,"extra":true}),
    ] {
        assert!(s.execute("render.output.size", &request).is_err());
    }
    for request in [json!(null), json!({"view":"unknown"}), json!({"view":"image","extra":true})] {
        assert!(s.execute("render.result.view", &request).is_err());
        // Session normalizes null parameters to an empty object for no-argument commands.
        if request.is_object() {
            assert!(s.execute("render.result.close", &request).is_err());
        }
    }
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.evaluations));
}

#[cfg(test)]
#[test]
fn output_sections_copy_report_validates_without_design_history_or_job_changes() {
    let mut s = Session::default();
    let doc = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty());
    let report = json!({"text":"Check\n✓ Size is within the renderer limit"});
    assert_eq!(s.execute("render.preflight.copy", &report).unwrap(), report);
    for request in [json!({}), json!({"text":""}), json!({"text":true}), json!({"text":"check","job":1}), json!({"text":"x".repeat(65537)})] {
        assert!(s.execute("render.preflight.copy", &request).is_err());
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
}

#[cfg(test)]
fn complete_result(s: &mut Session, shot: &str) -> solidcraft_render::job::JobId {
    let reply = s.execute("render.start", &json!({"setup":shot})).unwrap();
    let job = serde_json::from_value(reply["job"].clone()).unwrap();
    let host = s.render_job_host().unwrap().clone();
    for _ in 0..1000 {
        host.pump(4096).unwrap();
        if s.execute("render.status", &json!({"job":job})).unwrap()["progress"]["phase"] == "completed" {
            return job;
        }
    }
    panic!("bounded result fixture did not complete");
}

#[cfg(test)]
#[test]
fn retained_results_cap_order_metadata_and_selection_never_edit_a_design() {
    let mut s = Session::default();
    s.set_render_job_host(Some(solidcraft_render::job::CpuHost::cooperative())).unwrap();
    s.execute("render.settings.set", &json!({"name":"Hero","set":{"width":16,"height":8}})).unwrap();
    s.execute("render.settings.set", &json!({"name":"Hero","set":{"width":32}})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.redo.len(), 1, "view commands must preserve an available redo step");
    let document = s.doc.clone();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty());
    let jobs: Vec<_> = (0..10).map(|_| complete_result(&mut s, "Hero")).collect();
    let results = s.render_retained_results().unwrap();
    assert_eq!(results.len(), 8);
    assert_eq!(results.iter().map(|result| result.frame.job).collect::<Vec<_>>(), jobs[2..]);
    for result in &results {
        assert_eq!(result.shot.as_deref(), Some("Hero"));
        assert_eq!((result.frame.width, result.frame.height), (16, 8));
        assert!(result.seconds.is_finite() && result.seconds >= 0.0);
        assert_eq!(result.frame.scene_generation, s.revision);
        assert!(!result.stale);
    }
    assert!(s.render_job_handle(jobs[0]).is_err());
    assert!(s.render_job_handle(jobs[1]).is_err());
    assert_eq!(s.render_selected_result(), Some(jobs[9]));
    assert_eq!(s.execute("render.result.select", &json!({"index":0})).unwrap(), json!({"index":0}));
    assert_eq!(s.render_selected_result(), Some(jobs[2]));
    assert_eq!(s.execute("render.result.copy", &json!({})).unwrap()["frame"]["job"], json!(jobs[2]));
    assert_eq!(s.execute("render.result.pin", &json!({})).unwrap()["frame"]["job"], json!(jobs[2]));
    s.execute("render.result.discard", &json!({"index":0})).unwrap();
    assert_eq!(s.render_selected_result(), Some(jobs[9]));
    assert!(s.render_job_handle(jobs[2]).is_err());
    s.execute("render.result.select", &json!({"index":2})).unwrap();
    s.execute("render.result.discard", &json!({"index":0})).unwrap();
    assert_eq!(s.render_selected_result(), Some(jobs[5]), "discarding an earlier row preserves the selected identity");
    while !s.render_retained_results().unwrap().is_empty() {
        s.execute("render.result.discard", &json!({"index":0})).unwrap();
    }
    assert!(s.render_selected_result().is_none());
    assert!(s.execute("render.result.copy", &json!({})).is_err());
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
}

#[cfg(test)]
#[test]
fn retained_result_requests_refuse_hostile_and_missing_indices_atomically() {
    let mut s = Session::default();
    s.set_render_job_host(Some(solidcraft_render::job::CpuHost::cooperative())).unwrap();
    s.execute("render.settings.set", &json!({"name":"Front","set":{"width":8,"height":8}})).unwrap();
    let job = complete_result(&mut s, "Front");
    let document = s.doc.clone();
    let before = (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty());
    let retained = s.render_job_host().unwrap().admitted_bytes();
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        for command in ["render.result.select", "render.result.discard"] {
            let spec = super::find_command(command).unwrap();
            assert!(spec.contract.is_some() && spec.output.is_some());
            for request in [
                json!(null),
                json!([]),
                json!({}),
                json!({"index":-1}),
                json!({"index":0.5}),
                json!({"index":1e300}),
                json!({"index":u64::MAX}),
                json!({"index":"0"}),
                json!({"index":null}),
                json!({"index":true}),
                json!({"index":1}),
                json!({"index":8}),
                json!({"index":0,"extra":true}),
            ] {
                assert!(s.execute(command, &request).is_err(), "{command}: {request}");
                assert_eq!(s.render_retained_results().unwrap().len(), 1);
                assert_eq!(s.render_selected_result(), Some(job));
                assert_eq!(s.render_job_host().unwrap().admitted_bytes(), retained);
                assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
                assert_eq!(before, (s.undo.len(), s.redo.len(), s.revision, s.evaluations, s.is_dirty()));
            }
        }
    }
    s.execute("render.settings.set", &json!({"name":"Front","set":{"width":16}})).unwrap();
    assert!(s.render_retained_results().unwrap()[0].stale);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.render_retained_results().unwrap()[0].stale, "undo does not recapture pixels");
    assert_eq!(s.render_retained_results().unwrap()[0].frame.scene_generation, before.2);
    let mut other = Session::default();
    assert!(other.render_retained_results().unwrap().is_empty());
    assert!(other.execute("render.result.select", &json!({"index":0})).is_err());
    assert!(other.render_job_handle(job).is_err());
}

#[cfg(test)]
#[test]
fn render_results_compare_validates_both_sides_and_clamps_only_finite_dividers_without_mutation() {
    let mut s = Session::default();
    s.set_render_job_host(Some(solidcraft_render::job::CpuHost::cooperative())).unwrap();
    s.execute("render.settings.set", &json!({"name":"Hero","set":{"width":8,"height":8}})).unwrap();
    complete_result(&mut s, "Hero");
    complete_result(&mut s, "Hero");
    s.execute("render.settings.set", &json!({"name":"Hero","set":{"width":16}})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty());
    let selected = s.selection.clone();
    for mode in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        s.param_check = mode;
        for request in [json!({"left":"live","right":0}), json!({"left":1,"right":0}), json!({"left":0,"right":"live"}), json!({"off":true})] {
            assert_eq!(s.execute("render.compare", &request).unwrap(), request);
        }
        for request in [
            json!({}),
            json!([]),
            json!({"off":false}),
            json!({"off":true,"left":0}),
            json!({"left":"live","right":"live"}),
            json!({"left":0,"right":0}),
            json!({"left":"unknown","right":0}),
            json!({"left":"live","right":2}),
            json!({"left":8,"right":0}),
            json!({"left":-1,"right":0}),
            json!({"left":0.5,"right":0}),
            json!({"left":1e300,"right":"live"}),
            json!({"left":null,"right":0}),
            json!({"left":"0","right":1}),
            json!({"left":true,"right":0}),
            json!({"left":"live","right":0,"extra":true}),
        ] {
            assert!(s.execute("render.compare", &request).is_err(), "{request}");
        }
        for (position, expected) in [(-1e300, 0.05), (0.0, 0.05), (0.25, 0.25), (1.0, 0.95), (1e300, 0.95)] {
            assert_eq!(s.execute("render.compare.divider", &json!({"position":position})).unwrap(), json!({"position":expected}));
        }
        for request in [json!({}), json!({"position":null}), json!({"position":"NaN"}), json!({"position":true}), json!({"position":0.5,"extra":1})] {
            assert!(s.execute("render.compare.divider", &request).is_err());
        }
        assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
        assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
        assert_eq!(s.selection, selected);
        assert_eq!(s.render_retained_results().unwrap().len(), 2);
    }
    let mut empty = Session::default();
    assert!(empty.execute("render.compare", &json!({"left":"live","right":0})).is_err());
    assert!(empty.execute("render.compare", &json!({"off":true})).is_err());
    for id in ["render.compare", "render.compare.divider", "render.batch"] {
        let command = super::find_command(id).unwrap();
        assert!(command.contract.is_some() && command.output.is_some() && command.planned.is_none());
        assert!(!command.undoable && !command.reads_model);
    }
}

#[cfg(test)]
fn batch_fixture(count: usize) -> Session {
    let mut s = Session::default();
    s.set_render_job_host(Some(solidcraft_render::job::CpuHost::cooperative())).unwrap();
    for index in 0..count {
        let camera = solidcraft_viewport::Camera { yaw: index as f64 * 0.2, roll: index as f64 * 0.01, ..Default::default() };
        s.execute("render.settings.set", &json!({"name":format!("Shot {index:02}"),"set":{"camera":camera,"width":8+index,"height":8}})).unwrap();
    }
    s
}

#[cfg(test)]
#[test]
fn render_results_batch_saved_settings_keep_each_funded_snapshot() {
    use crate::render_preparation::batch_payload;
    let mut s = batch_fixture(2);
    for (name, width, seed) in [("Shot 00", 64, 10), ("Shot 01", 96, 20)] {
        s.execute(
            "render.settings.set",
            &json!({"name":name,"set":{"mode":"final","width":width,"height":64,"job":{"method":"gpu_path","options":{"samples":2,"seed":seed,"max_depth":4}}}}),
        )
        .unwrap();
    }
    let original = s.doc.clone();
    let token = solidcraft_render::job::CancelToken::default();
    let common = shared_batch_request(&s, &json!({})).unwrap();
    assert_eq!(common, Some(json!({"settings":original.render.setups["Shot 00"]})));
    assert_eq!(common, shared_batch_request(&s, &json!({"saved_settings":false})).unwrap());
    assert!(shared_batch_request(&s, &json!({"saved_settings":true})).unwrap().is_none());
    let (first, counts) = batch_payload::count_rows(saved_batch_rows(&s, &token), &token).unwrap();
    let arena = batch_payload::Payload::from_rows(saved_batch_rows(&s, &token), counts, &token).unwrap();
    assert_eq!(first, arena.shot(0, &token).unwrap());
    assert_eq!(arena.heap_bytes().unwrap(), counts.bytes().unwrap());
    s.execute("render.settings.set", &json!({"name":"Shot 01","set":{"width":128}})).unwrap();
    for (i, setup) in original.render.setups.values().enumerate() {
        assert_eq!(arena.shot(i, &token).unwrap(), json!({"settings":setup,"experimental_executor":"wavefront_v2"}));
    }
    assert!(arena.shot(2, &token).is_err());
    token.cancel();
    assert!(arena.shot(1, &token).is_err());
    assert!(batch_payload::count_rows(saved_batch_rows(&s, &token), &token).is_err());
}

#[cfg(test)]
#[test]
fn render_results_batch_saved_settings_refuse_incompatible_second_shot_before_dispatch() {
    for (key, value) in [("denoise", json!(true)), ("clamp_indirect", json!(4.0))] {
        let mut s = batch_fixture(2);
        let mut options = json!({"samples":16,"max_depth":4});
        for name in ["Shot 00", "Shot 01"] {
            if name == "Shot 01" {
                options[key] = value.clone();
            }
            s.execute("render.settings.set", &json!({"name":name,"set":{"mode":"final","job":{"method":"gpu_path","options":options}}})).unwrap();
        }
        let original = s.doc.clone();
        let err = s.execute("render.batch", &json!({"saved_settings":true})).unwrap_err().to_string();
        assert!(err.contains("Shot 01") && err.contains(key), "{err}");
        assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (0, 0));
        assert!(std::sync::Arc::ptr_eq(&original, &s.doc));
    }
}

#[cfg(test)]
#[test]
fn render_results_batch_saved_settings_reject_incomplete_or_conflicting_input_before_enqueue() {
    let mut s = batch_fixture(2);
    s.execute("render.settings.set", &json!({"name":"Shot 00","set":{"job":{"method":"gpu_path","options":{"samples":2,"max_depth":4}}}})).unwrap();
    s.param_check = crate::schema::ParamCheck::Strict;
    let original = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.is_dirty());
    let err = s.execute("render.batch", &json!({"saved_settings":true})).unwrap_err();
    assert!(err.to_string().contains("Shot 01"), "{err}");
    let err = s.execute("render.batch", &json!({"saved_settings":true,"request":{}})).unwrap_err();
    assert!(err.to_string().contains("choose either"), "{err}");
    assert!(s.execute("render.batch", &json!({"saved_settings":"yes"})).is_err());
    assert!(std::sync::Arc::ptr_eq(&original, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.is_dirty()));
    assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (0, 0));
}

#[cfg(test)]
#[test]
fn render_results_batch_is_sequential_uses_snapshot_cameras_and_one_setup_without_design_or_history_changes() {
    let mut s = batch_fixture(3);
    s.execute("render.settings.set", &json!({"name":"Shot 00","set":{"width":64}})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty());
    let cameras: Vec<_> = s.doc.render.setups.values().map(|setup| setup.camera).collect();
    s.param_check = crate::schema::ParamCheck::Strict;
    assert_eq!(
        s.execute("render.batch", &json!({"request":{"settings":{"width":12,"height":10,"background":[7,8,9]}}})).unwrap(),
        json!({"queued":3})
    );
    assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (1, 2));
    assert!(s.execute("render.batch", &json!({})).is_err());
    let host = s.render_job_host().unwrap().clone();
    let mut jobs = Vec::new();
    for (index, camera) in cameras.iter().enumerate() {
        let queue = s.render_queue_state();
        assert_eq!((queue.running, queue.waiting), (1, 2 - index));
        let job = queue.job.unwrap();
        let status = s.render_job_handle(job).unwrap().status().unwrap();
        assert_eq!(status.request.camera, *camera);
        assert_eq!((status.request.width, status.request.height, status.request.background), (12, 10, [7, 8, 9]));
        assert_eq!(queue.shot, Some(format!("Shot {index:02}")));
        jobs.push(job);
        for _ in 0..100 {
            if !host.pump(4096).unwrap() {
                break;
            }
        }
        let reply = s.execute("render.status", &json!({"job":job})).unwrap();
        assert_eq!(reply["progress"]["phase"], "completed");
    }
    assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (0, 0));
    assert!(s.render_queue_state().job.is_none());
    let results = s.render_retained_results().unwrap();
    assert_eq!(results.iter().map(|result| result.frame.job).collect::<Vec<_>>(), jobs);
    assert_eq!(results.iter().map(|result| result.shot.clone().unwrap()).collect::<Vec<_>>(), ["Shot 00", "Shot 01", "Shot 02"]);
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
}

#[cfg(test)]
#[test]
fn render_results_batch_caps_at_32_and_cancel_discards_every_waiting_shot() {
    let mut s = batch_fixture(32);
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty());
    assert_eq!(s.execute("render.batch", &json!({})).unwrap(), json!({"queued":32}));
    let queue = s.render_queue_state();
    assert_eq!((queue.running, queue.waiting), (1, 31));
    let job = queue.job.unwrap();
    assert!(s.execute("render.start", &json!({"settings":{"width":8,"height":8}})).is_err());
    s.execute("render.cancel", &json!({})).unwrap();
    assert_eq!(s.render_queue_state().waiting, 0);
    assert!(s.render_queue_state().job.is_none());
    s.render_job_host().unwrap().pump(4096).unwrap();
    assert!(s.render_job_handle(job).unwrap().frame().unwrap().is_none());
    for _ in 0..3 {
        assert_eq!(s.execute("render.status", &json!({})).unwrap()["queue"]["waiting"], 0);
    }
    assert!(s.render_retained_results().unwrap().is_empty());
    let next = s.execute("render.start", &json!({"settings":{"width":8,"height":8}})).unwrap();
    assert_eq!(next["job"]["serial"], 2, "Cancel must not start any waiting shot");
    s.execute("render.cancel", &json!({"job":next["job"]})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
    std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut s.doc).render).setups.insert("Over limit".into(), Default::default());
    assert!(s.execute("render.batch", &json!({})).unwrap_err().to_string().contains("32"));
    assert_eq!(s.render_queue_state().waiting, 0);
}

#[cfg(test)]
#[test]
fn render_results_batch_refuses_missing_shots_busy_hostile_and_failed_requests_without_queuing() {
    let mut empty = batch_fixture(0);
    assert!(empty.execute("render.batch", &json!({})).is_err());
    let mut s = batch_fixture(2);
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty());
    for request in [
        json!([]),
        json!({"request":1e300}),
        json!({"request":[]}),
        json!({"request":{"bogus":true}}),
        json!({"request":{"replace":true}}),
        json!({"request":{"settings":{"width":0}}}),
        json!({"extra":true}),
    ] {
        assert!(s.execute("render.batch", &request).is_err(), "{request}");
        assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (0, 0));
        assert!(s.render_queue_state().job.is_none());
    }
    let job = s.execute("render.start", &json!({"settings":{"width":8,"height":8}})).unwrap()["job"].clone();
    assert!(s.execute("render.batch", &json!({})).is_err());
    assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (1, 0));
    s.execute("render.cancel", &json!({"job":job})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
    s.set_render_job_host(None).unwrap();
    assert!(s.execute("render.batch", &json!({})).is_err());
    assert_eq!((s.render_queue_state().running, s.render_queue_state().waiting), (0, 0));
    assert!(s.render_queue_state().error.is_some());
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations, s.is_dirty()));
}

#[cfg(test)]
#[test]
fn render_results_batch_cameras_and_common_setup_are_captured_before_later_shot_edits() {
    let mut s = batch_fixture(2);
    let original = s.doc.render.setups.get("Shot 01").unwrap().camera;
    s.execute("render.batch", &json!({"request":{"setup":"Shot 00"}})).unwrap();
    let first = s.render_queue_state().job.unwrap();
    let changed = solidcraft_viewport::Camera { yaw: 2.0, ..Default::default() };
    s.execute("render.settings.set", &json!({"name":"Shot 01","set":{"camera":changed}})).unwrap();
    s.execute("render.settings.set", &json!({"name":"Shot 00","set":{"width":64}})).unwrap();
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
    let host = s.render_job_host().unwrap().clone();
    for _ in 0..100 {
        if !host.pump(4096).unwrap() {
            break;
        }
    }
    let reply = s.execute("render.status", &json!({})).unwrap();
    let next: solidcraft_render::job::JobId = serde_json::from_value(reply["queue"]["job"].clone()).unwrap();
    assert_ne!(next, first);
    let request = s.render_job_handle(next).unwrap().status().unwrap().request;
    assert_eq!(request.camera, original);
    assert_eq!(request.width, 8);
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
    s.execute("render.cancel", &json!({"job":next})).unwrap();
}

#[cfg(test)]
#[test]
fn render_results_compare_keeps_copy_on_the_visible_result_until_a_source_is_evicted() {
    let mut s = batch_fixture(1);
    let first = complete_result(&mut s, "Shot 00");
    complete_result(&mut s, "Shot 00");
    s.execute("render.compare", &json!({"left":"live","right":0})).unwrap();
    assert_eq!(s.render_comparison(), Some([None, Some(first)]));
    assert_eq!(s.render_selected_result(), Some(first));
    let document = s.doc.clone();
    let before = (s.revision, s.undo.len(), s.redo.len(), s.evaluations);
    let mut newest = first;
    for index in 0..7 {
        newest = complete_result(&mut s, "Shot 00");
        if index < 6 {
            assert_eq!(s.execute("render.result.copy", &json!({})).unwrap()["frame"]["job"], json!(first));
            assert_eq!(s.render_comparison(), Some([None, Some(first)]));
        }
    }
    assert!(s.render_comparison().is_none());
    assert_eq!(s.render_selected_result(), Some(newest));
    assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
    assert_eq!(before, (s.revision, s.undo.len(), s.redo.len(), s.evaluations));
}

#[cfg(test)]
fn variant_edit(s: &mut Session, name: &str, edit: Value) -> Result<Value> {
    s.execute("render.variant.edit", &json!({"name":name,"edit":edit,"expected_revision":s.revision}))
}

#[cfg(test)]
#[test]
fn finish_variants_render_four_distinct_images_and_follow_the_rebuilt_design() {
    let mut s = batch_fixture(2);
    let part = s.execute("component.create", &json!({"name":"Housing"})).unwrap();
    s.execute("solid.box", &json!({"body_name":"Panel","length":20,"width":15,"height":10})).unwrap();
    s.execute("material.assign", &json!({"bodies":["Panel"],"material":"Copper"})).unwrap();
    s.execute("appearance.assign", &json!({"body":"Panel","faces":[[10,7,10]],"appearance":"ABS - Red"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("occurrence.copy", &json!({"component":part["component"],"translate":[30,0,0]})).unwrap();
    s.execute("render.camera.fit", &json!({})).unwrap();
    let mut camera = s.render_camera.unwrap();
    for (name, yaw) in [("Shot 00", 0.5), ("Shot 01", 1.3)] {
        camera.yaw = yaw;
        s.execute("render.settings.set", &json!({"name":name,"set":{"camera":camera,"width":96,"height":72}})).unwrap();
    }
    let scene = s.execute("render.scene", &json!({})).unwrap();
    let bodies = scene["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2);
    let row = &bodies[1];
    let target = &row["stable_target"];
    assert_ne!(target, bodies[0].get("stable_target").unwrap());
    let mass = s.execute("component.properties", &json!({})).unwrap();
    let before = s.doc.clone();
    s.param_check = crate::schema::ParamCheck::Strict;
    variant_edit(&mut s, "Bare", json!({"op":"create"})).unwrap();
    variant_edit(&mut s, "Bare", json!({"op":"assign","shots":["Shot 00","Shot 01"]})).unwrap();
    variant_edit(&mut s, "Blue", json!({"op":"duplicate","source":"Bare"})).unwrap();
    let paint = json!({"op":"paint","target":target,"body":row["name"],"finish":"Blue paint","color":[0,0,245],"keep_faces":true});
    variant_edit(&mut s, "Blue", paint.clone()).unwrap();
    assert_eq!(before.render.setups, s.doc.render.setups);
    assert_eq!(before.materials, s.doc.materials);
    assert_eq!(mass, s.execute("component.properties", &json!({})).unwrap());
    let saved = s.doc.clone();
    let undo = s.undo.len();
    let jobs = s.execute("render.batch", &json!({"finish_variants":true})).unwrap();
    assert_eq!(jobs, json!({"queued":4}));
    let host = s.render_job_host().unwrap().clone();
    let mut images = Vec::new();
    for shot in ["Shot 00", "Shot 01"] {
        for variant in ["Bare", "Blue"] {
            let queue = s.render_queue_state();
            assert_eq!(queue.shot, Some(format!("{shot} · {variant}")));
            let job = queue.job.unwrap();
            let handle = s.render_job_handle(job).unwrap();
            assert_eq!(handle.status().unwrap().request.camera, saved.render.setups[shot].camera);
            for _ in 0..100 {
                if !host.pump(4096).unwrap() {
                    break;
                }
            }
            let png = handle.frame().unwrap().unwrap().png().to_vec();
            assert!(png.starts_with(b"\x89PNG"));
            assert!(!images.contains(&png), "{shot} {variant} repeated another image");
            let path = std::env::temp_dir().join(format!("solidcraft-variants-{}-{}-{shot}-{variant}.png", std::process::id(), job.session));
            s.execute("render.export", &json!({"job":job,"path":path})).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), png);
            std::fs::remove_file(path).unwrap();
            images.push(png);
            let status = s.execute("render.status", &json!({"job":job})).unwrap();
            assert_eq!(status["progress"]["phase"], "completed");
        }
    }
    for left in [0, 2] {
        let pair = json!({"left":left,"right":left+1});
        assert_eq!(s.execute("render.compare", &pair).unwrap(), pair);
    }
    assert_eq!(s.doc, saved);
    assert_eq!(s.undo.len(), undo);
    let stale = s.revision;
    s.execute("material.assign", &json!({"bodies":["Panel"],"material":"Steel"})).unwrap();
    assert!(s.execute("render.variant.edit", &json!({"name":"Blue","edit":paint,"expected_revision":stale})).is_err());
    let loaded = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
    let mut s = Session::opened(loaded, None);
    assert_eq!(s.doc.render, saved.render);
    let scene = crate::product_scene::extract(&s).unwrap();
    assert_eq!(scene.meshes[0].color, [158, 164, 172]);
    let capture = |s: &Session| {
        let mut captured = scene.clone();
        let rows = &s.doc.render.variants["Blue"].finishes;
        super::render::variants::apply(s, &mut captured, rows, "render.start").unwrap();
        captured
    };
    let blue = capture(&s);
    assert_eq!(blue.meshes[1].color, [0, 0, 245]);
    assert_eq!(blue.meshes[0].color, scene.meshes[0].color);
    assert!(!blue.meshes[1].faces.is_empty());
    assert_eq!(blue.meshes[1].faces, scene.meshes[1].faces);
    let mut repaint = paint;
    repaint["keep_faces"] = json!(false);
    variant_edit(&mut s, "Blue", repaint).unwrap();
    assert!(capture(&s).meshes[1].faces.is_empty());
    variant_edit(&mut s, "Blue", json!({"op":"reset"})).unwrap();
    assert_eq!(capture(&s).meshes[1].color, [158, 164, 172]);
    assert_eq!(capture(&s).meshes[1].faces, scene.meshes[1].faces);
    assert_eq!(s.doc.render.variants["Blue"].shots.len(), 2);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(capture(&s).meshes[1].color, [0, 0, 245]);
}

#[cfg(test)]
#[test]
fn finish_variants_refuse_missing_ambiguous_and_stale_bindings_before_dispatch() {
    let mut s = batch_fixture(1);
    s.execute("solid.box", &json!({"body_name":"Panel","length":10,"width":5,"height":2})).unwrap();
    let row = s.execute("render.scene", &json!({})).unwrap()["bodies"][0].clone();
    variant_edit(&mut s, "A", json!({"op":"create"})).unwrap();
    variant_edit(&mut s, "A", json!({"op":"assign","shots":["Shot 00"]})).unwrap();
    let paint =
        json!({"op":"paint","target":row["stable_target"],"body":"Panel","finish":"Matte","color":[80,90,100],"pbr":[0.0,0.6,1.5],"keep_faces":true});
    variant_edit(&mut s, "A", paint.clone()).unwrap();
    let saved = s.doc.clone();
    for (field, wrong) in [("body", json!("different")), ("pbr", json!([2, 0, 1.5])), ("finish", json!(""))] {
        let mut changed = paint.clone();
        changed[field] = wrong;
        assert!(variant_edit(&mut s, "A", changed).is_err());
    }
    for op in [json!({"op":"create"}), json!({"op":"assign","shots":["bad"]}), json!({"op":"assign","shots":["Shot 00","Shot 00"]})] {
        assert!(variant_edit(&mut s, "A", op).is_err());
    }
    assert_eq!(s.doc, saved);
    let mut scene = crate::product_scene::extract(&s).unwrap();
    let rows = &saved.render.variants["A"].finishes;
    scene.meshes.push(scene.meshes[0].clone());
    assert!(super::render::variants::resolve(&s, &scene, rows, "render.batch").is_err());
    scene.meshes.clear();
    assert!(super::render::variants::resolve(&s, &scene, rows, "render.batch").is_err());
    s.execute("render.shot.rename", &json!({"name":"Shot 00","new_name":"Front","expected_revision":s.revision})).unwrap();
    assert_eq!(s.doc.render.variants["A"].shots, ["Front"]);
    let mut bad = serde_json::to_value(&*s.doc.render).unwrap();
    bad["variants"]["A"]["finishes"][0]["target"]["feature"] = json!(999999);
    s.doc_mut().render = std::sync::Arc::new(serde_json::from_value(bad).unwrap());
    assert!(s.execute("render.batch", &json!({"finish_variants":true})).is_err());
    assert!(s.render_queue_state().job.is_none());
    variant_edit(&mut s, "A", json!({"op":"reset"})).unwrap();
    s.execute("render.shot.remove", &json!({"name":"Front","expected_revision":s.revision})).unwrap();
    assert!(s.doc.render.variants["A"].shots.is_empty());
}

#[cfg(test)]
#[test]
fn finish_variants_lock_shot_settings_and_require_an_unambiguous_batch() {
    let mut s = batch_fixture(2);
    s.execute("solid.box", &json!({"body_name":"Body","length":1,"width":2,"height":3})).unwrap();
    s.execute("render.settings.set", &json!({"name":"Shot 01","set":{"exposure_ev":1.25}})).unwrap();
    let target = s.execute("render.scene", &json!({})).unwrap()["bodies"][0]["stable_target"].clone();
    let batch = json!({"finish_variants":true});
    variant_edit(&mut s, "Design", json!({"op":"create"})).unwrap();
    assert!(s.execute("render.batch", &batch).is_err());
    variant_edit(&mut s, "Design", json!({"op":"assign","shots":["Shot 00","Shot 01"]})).unwrap();
    variant_edit(&mut s, "Matte", json!({"op":"duplicate","source":"Design"})).unwrap();
    variant_edit(&mut s, "Matte", json!({"op":"paint","target":target,"body":"Body","finish":"Grey","color":[90,91,92],"keep_faces":true})).unwrap();
    let saved = s.doc.clone();
    let revision = s.revision;
    let list = s.execute("render.variant.list", &json!({})).unwrap();
    assert_eq!(list["variants"], serde_json::to_value(&saved.render.variants).unwrap());
    assert_eq!(s.revision, revision);
    for input in [json!({"finish_variants":true,"request":{}}), json!({"finish_variants":true,"saved_settings":true})] {
        assert!(s.execute("render.batch", &input).is_err());
    }
    let expanded = variant_shots(&s, &batch).unwrap().unwrap();
    assert_eq!(expanded.len(), 4);
    for (name, shot) in &saved.render.setups {
        let design = &expanded[&format!("{name} · Design")];
        let mut matte = expanded[&format!("{name} · Matte")].clone();
        assert_eq!(matte.finishes, saved.render.variants["Matte"].finishes);
        matte.finishes.clear();
        assert_eq!(&matte, design);
        assert_eq!(design, shot);
    }
    variant_edit(&mut s, "Matte", json!({"op":"inherit","target":target})).unwrap();
    assert!(s.doc.render.variants["Matte"].finishes.is_empty());
    assert_eq!(expanded["Shot 00 · Matte"].finishes.len(), 1);
    variant_edit(&mut s, "Matte", json!({"op":"delete"})).unwrap();
    assert!(!s.doc.render.variants.contains_key("Matte"));
    for i in 1..=16 {
        variant_edit(&mut s, &format!("Set {i}"), json!({"op":"duplicate","source":"Design"})).unwrap();
    }
    assert!(s.execute("render.batch", &batch).is_err());
    assert!(s.render_queue_state().job.is_none());
}
