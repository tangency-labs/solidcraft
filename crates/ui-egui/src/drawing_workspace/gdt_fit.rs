//! What the frame panel says when the type chosen doesn't fit what the frame is on (#36558): the
//! reasons `drawing.gdt.choices` gives for the pick, in the user's language. They only inform: every
//! type stays open and the frame is made as before.
//!
//! The answer is asked for once for each pick, type and set of datums, and again when the design or
//! the drawing changes. A view of another configuration is read on a copy of the design that has to
//! be evaluated, so that answer comes from a thread beside the window and shows when it is there.

use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_view::ViewSessions;

use super::gdt::{Draft, Kind, word};
use crate::SolveApp;

const CHOICES: &str = "drawing.gdt.choices";

/// What the answer was asked of.
#[derive(Clone, PartialEq)]
struct Asked {
    session: u64,
    drawing: Option<u64>,
    revision: u64,
    params: Value,
}

/// The last answer, or the thread that is working on it.
pub(super) struct Fit {
    asked: Asked,
    answer: Answer,
}

enum Answer {
    /// None when the pick can't be read, which the frame's own refusal says.
    Read(Option<Value>),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Reading(Receiver<Option<Value>>),
}

/// What `draft` is asked about: its pick in its view, or what the frame it edits is on.
fn params(draft: &Draft) -> Option<Value> {
    if draft.kind != Kind::Frame {
        return None;
    }
    let mut params = match (draft.pick(), draft.edited()) {
        (Some((view, controls)), _) => json!({"view": ids::encode(view), "controls": controls}),
        (None, Some(frame)) => json!({"frame": ids::encode(frame)}),
        (None, None) => return None,
    };
    params["characteristic"] = json!(word(draft.characteristic));
    params["datums"] = draft.named_datums().map(|letters| json!({"letters": letters})).collect();
    Some(params)
}

/// Whether answering for `view` evaluates a copy of the design: for the view itself, or for one a
/// datum feature is on.
fn evaluates(s: &Session, view: Option<u64>) -> bool {
    let Ok(d) = s.drawing(CHOICES) else { return false };
    let sessions = ViewSessions::new(s);
    let mut views = view.into_iter().chain(d.datum_features.iter().map(|datum| datum.view));
    views.any(|view| d.resolve_view(view).is_ok_and(|view| sessions.choice(&view).evaluates()))
}

/// The reasons to show for `draft`, one a line; none while the answer is still being worked out.
pub(super) fn reasons(app: &mut SolveApp, ctx: &egui::Context, draft: &Draft) -> Vec<String> {
    let Some(params) = params(draft) else {
        app.drawing_workspace.gdt_fit = None;
        return Vec::new();
    };
    let s = &app.session;
    let asked = Asked { session: s.uid, drawing: s.open_drawing, revision: s.revision, params };
    let mut fit = app.drawing_workspace.gdt_fit.take();
    if let Some(Fit { answer, .. }) = &mut fit
        && let Answer::Reading(reading) = answer
    {
        match reading.try_recv() {
            Ok(read) => *answer = Answer::Read(read),
            Err(TryRecvError::Disconnected) => *answer = Answer::Read(None),
            // One copy is worked on at a time: a newer question waits for it.
            Err(TryRecvError::Empty) => {
                app.drawing_workspace.gdt_fit = fit;
                return Vec::new();
            }
        }
    }
    let fit = match fit {
        Some(fit) if fit.asked == asked => fit,
        _ => Fit { answer: ask(app, ctx, draft.view(), &asked.params), asked },
    };
    let said = if let Answer::Read(Some(reply)) = &fit.answer { said(reply, draft) } else { Vec::new() };
    app.drawing_workspace.gdt_fit = Some(fit);
    said
}

/// Asks the engine, beside the window when the answer needs an evaluation.
fn ask(app: &mut SolveApp, ctx: &egui::Context, view: Option<u64>, params: &Value) -> Answer {
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() && evaluates(&app.session, view) {
        let (mut copy, params, ctx) = (app.session.scratch(), params.clone(), ctx.clone());
        let (tx, reading) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("frame reasons".into()).spawn(move || {
            let _ = tx.send(copy.execute(CHOICES, &params).ok());
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            return Answer::Reading(reading);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, view, evaluates);
    Answer::Read(app.session.execute(CHOICES, params).ok())
}

/// What `reply` says against the type and zone `draft` has, by the rule each reason is named by.
fn said(reply: &Value, draft: &Draft) -> Vec<String> {
    let named = |list: &str, name: &str| -> Value {
        let found = reply[list].as_array().and_then(|all| all.iter().find(|choice| choice["name"] == name));
        found.cloned().unwrap_or(Value::Null)
    };
    let characteristic = word(draft.characteristic);
    let own = named("characteristics", characteristic);
    let mut out: Vec<String> = Vec::new();
    if reply.get("unclear").is_some() && own.get("unchecked").is_some() {
        out.push(tr!("ui.drawing_gdt.fit_unclear").to_owned());
    }
    let zone = if draft.diameter_zone() { named("options", "diameter") } else { Value::Null };
    for rule in [&own["rule"], &zone["rule"]].into_iter().filter_map(Value::as_str) {
        out.extend(by_rule(rule, characteristic).map(str::to_owned));
    }
    let frames = reply["model_frames"].as_array().map(Vec::as_slice).unwrap_or_default();
    if let Some(frame) = frames.iter().find(|frame| frame["characteristic"] == characteristic && frame["other_standard"] == true) {
        let name = |standard: &Value| if standard == "iso" { tr!("ui.drawing_gdt.standard_iso") } else { tr!("ui.drawing_gdt.standard_asme") };
        out.push(tr!("ui.drawing_gdt.fit_other_standard", model = name(&frame["standard"]), drawing = name(&reply["standard"])));
    }
    out
}

/// The reason rule `rule` has against `characteristic`.
fn by_rule(rule: &str, characteristic: &str) -> Option<&'static str> {
    Some(match (rule, characteristic) {
        ("shape_mismatch", "straightness") => tr!("ui.drawing_gdt.fit_straightness"),
        ("shape_mismatch", "flatness") => tr!("ui.drawing_gdt.fit_flatness"),
        ("shape_mismatch", "roundness") => tr!("ui.drawing_gdt.fit_roundness"),
        ("shape_mismatch", "cylindricity") => tr!("ui.drawing_gdt.fit_cylindricity"),
        ("self_datum", _) => tr!("ui.drawing_gdt.fit_self_datum"),
        ("angle_mismatch", "parallelism") => tr!("ui.drawing_gdt.fit_parallelism"),
        ("angle_mismatch", "perpendicularity") => tr!("ui.drawing_gdt.fit_perpendicularity"),
        ("no_datum_axis", _) => tr!("ui.drawing_gdt.fit_no_datum_axis"),
        ("zone_shape", _) => tr!("ui.drawing_gdt.fit_zone_shape"),
        _ => return None,
    })
}
