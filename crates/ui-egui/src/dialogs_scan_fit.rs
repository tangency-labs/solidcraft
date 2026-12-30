//! Align Scan by the closest fit (#14355): a scan that already lies near its place is fitted to a
//! mesh or a point cloud that stays. The search runs beside the window ([`tick`]) once Fit is
//! pressed, and Stop, closing the window or any change of what it goes by calls it off. The
//! preview and OK read what it found; neither ever starts one.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as Quantity;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::schema::scan_align::{ScanAlignResult, ScanRefineStop};
use solidcraft_engine::{ScanRefineJob, Sel, Session};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_scan_align::{Method, ScanAlignForm, cache_key, sel_point};
use crate::selection::{BODIES, CLOUD_POINTS, SNAP_POINTS, SelInput, VERTICES};
use crate::tool_form::{Control, Field};

/// The pick box of what the scan is fitted to.
pub(crate) const REFERENCE: &str = "scan_align.fit_to";
/// The pick box of the places on the scan to go by.
pub(crate) const NEAR: &str = "scan_align.fit_near";
/// The pick box of the places on the scan to leave out.
pub(crate) const NOT_NEAR: &str = "scan_align.fit_not_near";

/// What the window asks of [`tick`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    Start,
    Stop,
}

/// What is typed for the closest fit, and how far it is.
#[derive(Clone, Debug, Default)]
pub(crate) struct FitDraft {
    /// How far round the picked places the scan counts or not.
    radius: String,
    /// The largest distance of a pair; blank for the command's own.
    distance: String,
    /// The share left out, in percent; blank for the command's own.
    leave_out: String,
    pub(crate) ask: Option<Ask>,
    /// A search is running.
    pub(crate) running: bool,
    /// Why the last search could not begin, and for which state of the window.
    failed: Option<(u64, String)>,
}

#[cfg(test)]
impl FitDraft {
    pub(crate) fn set_distance(&mut self, text: &str) {
        self.distance = text.into();
    }
}

/// A search running for an open Align Scan window.
pub(crate) struct Fitting {
    job: ScanRefineJob,
    /// The state of the window it answers.
    key: u64,
}

/// The pick boxes, shown under Align By.
pub(crate) fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new(REFERENCE, BODIES | CLOUD_POINTS, false).tip("scan_align.fit_to_tip").follows_control(),
        SelInput::new(NEAR, CLOUD_POINTS | VERTICES | SNAP_POINTS, true).tip("scan_align.fit_near_tip").follows_control(),
        SelInput::new(NOT_NEAR, CLOUD_POINTS | VERTICES | SNAP_POINTS, true).tip("scan_align.fit_not_near_tip").follows_control(),
    ]
}

/// Whether a place on the scan is being picked: the view then shows the scan where it is.
pub(crate) fn picking(d: &Dialog) -> bool {
    d.active_input().is_some_and(|i| i.label == NEAR || i.label == NOT_NEAR)
}

/// Whether clicks go through a cloud: the scan that moves lies about on the mesh or cloud to pick
/// for it, and would be hit first.
pub(crate) fn lets_through(app: &SolveApp, cloud: ObjectId) -> bool {
    app.dialog.as_ref().is_some_and(|d| {
        matches!(&d.kind, Kind::ScanAlign(form) if form.target_cloud == Some(cloud)) && d.active_input().is_some_and(|i| i.label == REFERENCE)
    })
}

/// Why a click may not give the active box `sel`, as a message id. `moves`: whether it lies on the
/// scan picked, or on `true` anything that goes along with it.
pub(crate) fn refused(s: &Session, label: &str, sel: &Sel, moves: impl Fn(bool) -> bool) -> Option<&'static str> {
    match label {
        REFERENCE if moves(true) => Some("scan_align.err_on_scan"),
        REFERENCE => {
            let solid = |name: &String| crate::open_meshing::session_world(s).body(name).is_some_and(|b| !b.body.is_mesh());
            matches!(sel, Sel::Body { name } if solid(name)).then_some("scan_align.err_solid")
        }
        NEAR | NOT_NEAR if !moves(false) => Some("scan_align.err_not_on_scan"),
        _ => None,
    }
}

fn items<'a>(d: &'a Dialog, label: &str) -> &'a [Sel] {
    d.inputs.iter().find(|i| i.label == label).map_or(&[], |i| i.items.as_slice())
}

/// The places picked in a box, where they are now.
fn places(app: &SolveApp, d: &Dialog, label: &str) -> Vec<[f64; 3]> {
    let now = |sel: &Sel| match sel {
        Sel::PointCloudPoint { cloud, index, .. } => {
            app.session.doc.point_clouds.iter().find(|c| c.id == *cloud)?.world_point(*index).map(|p| [p.x, p.y, p.z])
        }
        _ => sel_point(app, sel),
    };
    items(d, label).iter().filter_map(now).collect()
}

/// The radius when none is typed, in mm.
const RADIUS: f64 = 10.0;

fn radius(app: &SolveApp, draft: &FitDraft) -> Result<f64, String> {
    crate::length_input::eval_optional(&app.session.doc, &draft.radius, Quantity::Length)
        .unwrap_or(Ok(RADIUS))
        .map_err(|e| format!("{}: {e}", tr!("scan_align.fit_radius")))
}

/// The command's `refine`, or what is still missing.
pub(crate) fn params(app: &SolveApp, d: &Dialog, form: &ScanAlignForm, p: &mut Value) -> Result<(), String> {
    let mut refine = match items(d, REFERENCE).first() {
        Some(Sel::Body { name }) => json!({"mesh": name}),
        Some(Sel::PointCloudPoint { cloud, .. }) => json!({"cloud": cloud}),
        _ => return Err(tr!("scan_align.err_need_reference").to_string()),
    };
    let doc = &app.session.doc;
    if let Some(distance) = crate::length_input::eval_optional(doc, &form.fit.distance, Quantity::Length) {
        refine["max_distance"] = json!(distance.map_err(|e| format!("{}: {e}", tr!("scan_align.fit_distance")))?);
    }
    let typed = form.fit.leave_out.trim().trim_end_matches('%').trim_end();
    if !typed.is_empty() {
        let percent = doc.eval(typed, Quantity::Unitless).ok().filter(|x| (0.0..=90.0).contains(x));
        refine["leave_out"] = json!(percent.ok_or_else(|| tr!("scan_align.err_leave_out").to_string())? / 100.0);
    }
    let (near, not_near) = (places(app, d, NEAR), places(app, d, NOT_NEAR));
    if !(near.is_empty() && not_near.is_empty()) {
        refine["near"] = json!(near);
        refine["not_near"] = json!(not_near);
        refine["radius"] = json!(radius(app, &form.fit)?);
    }
    p["refine"] = refine;
    Ok(())
}

/// Everything typed here that the answer hangs on, for the preview's key.
pub(crate) fn key(draft: &FitDraft) -> String {
    format!("{:?}", (&draft.radius, &draft.distance, &draft.leave_out))
}

/// The move as found, or what to do to have one. Never searches.
pub(crate) fn found(app: &SolveApp, params: &Value) -> Result<ScanAlignResult, String> {
    if !app.session.has_scan_refinement(params) {
        return Err(tr!("scan_align.fit_press").to_string());
    }
    solidcraft_engine::preview_scan_align(&app.session, params).map_err(|e| e.to_string())
}

/// Why OK can't apply `sol`: a search that found no single place.
pub(crate) fn no_place(sol: &ScanAlignResult) -> Option<String> {
    let info = sol.refine.as_ref()?;
    match info.stopped {
        ScanRefineStop::Settled | ScanRefineStop::StepLimit => None,
        ScanRefineStop::LittleOverlap => {
            Some(tr!("scan_align.fit_little", matched = &info.after.matched.to_string(), samples = &info.samples.to_string()))
        }
        ScanRefineStop::Undetermined => Some(tr!("scan_align.fit_undetermined").to_string()),
    }
}

/// The closest fit's part of the window, under Align By and its pick boxes.
pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    crate::dialogs_scan_align::refresh_preview(app, d);
    let by_place = !(items(d, NEAR).is_empty() && items(d, NOT_NEAR).is_empty());
    let Kind::ScanAlign(form) = &d.kind else { return };
    let key = cache_key(app, d, form);
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    let draft = &mut form.fit;
    let shown = |mm: f64| crate::length_input::model_drag(&app.session.doc, mm, 0.001, 3);

    if by_place {
        let hint = shown(RADIUS);
        host.show([Field::positive("scan_align_fit_radius", tr!("scan_align.fit_radius"), &mut draft.radius, &hint)
            .with_help(tr!("scan_align.fit_radius_tip"))]);
    }

    let ready = matches!(&form.cached, Some((_, Ok(_))))
        || form.cached.as_ref().is_some_and(|(_, r)| matches!(r, Err(e) if e == tr!("scan_align.fit_press")));
    let (mut start, mut stop) = (false, false);
    host.show([Field::control(
        "scan_align_fit_actions",
        Control::Actions {
            buttons: vec![
                ("scan_align_fit_start", tr!("scan_align.fit_start"), ready && !draft.running, &mut start),
                ("scan_align_fit_stop", tr!("scan_align.fit_stop"), draft.running, &mut stop),
            ],
        },
    )]);
    if start {
        draft.ask = Some(Ask::Start);
    } else if stop {
        draft.ask = Some(Ask::Stop);
    }
    if start || stop {
        host.request_repaint();
    }
    // The answer comes right under Fit, in sight, and the settings few change below it.
    let failed = draft.failed.as_ref().filter(|(at, _)| *at == key);
    match (form.cached.as_ref().map(|(_, r)| r), failed) {
        _ if draft.running => _ = host.show([Field::status("scan_align.fit_working", tr!("scan_align.fit_working"))]),
        (_, Some((_, why))) => _ = host.show([Field::warning("fit_failed", why)]),
        (Some(Ok(sol)), _) => outcome(host, sol, &shown),
        (Some(Err(why)), _) if ready => _ = host.show([Field::hint("scan_align.fit_press", why)]),
        (Some(Err(why)), _) => _ = host.show([Field::warning("preview_error", why)]),
        (None, _) => {}
    }
    let settings = vec![
        Field::positive("scan_align_fit_distance", tr!("scan_align.fit_distance"), &mut draft.distance, tr!("scan_align.fit_distance_auto"))
            .with_help(tr!("scan_align.fit_distance_tip")),
        Field::expr("scan_align_fit_leave_out", tr!("scan_align.fit_leave_out"), &mut draft.leave_out, "10")
            .with_quantity(solidcraft_ui_intent::form::Quantity::Unitless)
            .with_help(tr!("scan_align.fit_leave_out_tip")),
    ];
    host.show([Field::section("scan_align_fit_options", "Options", false, settings)]);
}

/// How well the scan fits now and before, why the search ended, and where the scan goes.
fn outcome(host: &mut impl ToolBody, sol: &ScanAlignResult, shown: &dyn Fn(f64) -> String) {
    let Some(info) = &sol.refine else { return };
    let steps = info.steps.to_string();
    if let Some(why) = no_place(sol) {
        host.show([Field::warning("scan_align.fit_ended", &why)]);
        return;
    }
    let rms = tr!("scan_align.fit_rms", before = &shown(info.before.rms_mm), after = &shown(info.after.rms_mm));
    let matched = tr!(
        "scan_align.fit_matched",
        matched = &info.after.matched.to_string(),
        samples = &info.samples.to_string(),
        distance = &shown(info.max_distance_mm),
        before = &info.before.matched.to_string(),
        used = &info.used.to_string()
    );
    let (limit, settled) = (tr!("scan_align.fit_step_limit", steps = &steps), tr!("scan_align.fit_settled", steps = &steps));
    let ended = match info.stopped {
        ScanRefineStop::StepLimit => Field::warning("scan_align.fit_ended", &limit),
        _ => Field::hint("scan_align.fit_ended", &settled),
    };
    host.show([
        Field::hint("scan_align.fit_rms", &rms).with_help(tr!("scan_align.fit_rms_tip")),
        ended,
        Field::hint("scan_align.fit_matched", &matched),
        Field::hint("scan_align.motion", &crate::dialogs_scan_pairs::motion(sol, shown)),
    ]);
}

/// Start, stop and take up the search of the open window.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let fitting = app.scan_fitting.take();
    // Most frames have no such window.
    let Some(mut d) = app.dialog.take_if(|d| matches!(&d.kind, Kind::ScanAlign(f) if f.method == Method::Fit)) else {
        if let Some(fitting) = fitting {
            fitting.job.cancel();
        }
        return;
    };
    app.scan_fitting = advance(app, &mut d, fitting);
    let running = app.scan_fitting.is_some();
    if let Kind::ScanAlign(form) = &mut d.kind {
        if form.fit.running != running {
            ctx.request_repaint();
        }
        form.fit.running = running;
    }
    app.dialog = Some(d);
    if running {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

fn advance(app: &mut SolveApp, d: &mut Dialog, fitting: Option<Fitting>) -> Option<Fitting> {
    let Kind::ScanAlign(form) = &mut d.kind else { return None };
    let ask = form.fit.ask.take();
    let Kind::ScanAlign(form) = &d.kind else { return None };
    let key = cache_key(app, d, form);
    // What it goes by has changed, or it is no longer wanted.
    let fitting = fitting.filter(|f| {
        let wanted = f.key == key && ask.is_none();
        if !wanted {
            f.job.cancel();
        }
        wanted
    });
    let failed = |d: &mut Dialog, why: String| {
        if let Kind::ScanAlign(form) = &mut d.kind {
            form.fit.failed = Some((key, why));
        }
    };
    if let Some(fitting) = fitting {
        if !fitting.job.finished() {
            return Some(fitting);
        }
        match app.session.keep_scan_refinement(&fitting.job) {
            Ok(_) => {}
            Err(why) => failed(d, why.to_string()),
        }
        if let Kind::ScanAlign(form) = &mut d.kind {
            form.cached = None;
        }
        return None;
    }
    if ask != Some(Ask::Start) {
        return None;
    }
    // From here the view shows the scan in its new place.
    if picking(d)
        && let Some(at) = d.inputs.iter().position(|i| i.label == REFERENCE)
    {
        d.active = at;
    }
    let Kind::ScanAlign(form) = &d.kind else { return None };
    let started =
        crate::dialogs_scan_align::build_params(app, d, form, true).and_then(|p| app.session.start_scan_refinement(&p).map_err(|e| e.to_string()));
    match started {
        Ok(job) => Some(Fitting { job, key }),
        Err(why) => {
            failed(d, why);
            None
        }
    }
}

/// The places that keep the scan in or leave it out, as the view marks them.
pub(crate) struct Mark {
    pub at: Vec3,
    pub radius: f64,
    pub left_out: bool,
}

/// The picked places, where the scan is shown now.
pub(crate) fn marks(app: &SolveApp, d: &Dialog, form: &ScanAlignForm) -> Vec<Mark> {
    let Ok(radius) = radius(app, &form.fit) else { return Vec::new() };
    let moved = match &form.cached {
        Some((_, Ok(sol))) if !picking(d) => Some(sol.world_transform),
        _ => None,
    };
    let place = |[x, y, z]: [f64; 3]| {
        let p = Vec3::new(x, y, z);
        moved.map_or(p, |m| solidcraft_engine::doc::apply_point(&m, p))
    };
    [(NEAR, false), (NOT_NEAR, true)]
        .into_iter()
        .flat_map(|(label, left_out)| places(app, d, label).into_iter().map(move |p| (p, left_out)))
        .map(|(p, left_out)| Mark { at: place(p), radius, left_out })
        .collect()
}
