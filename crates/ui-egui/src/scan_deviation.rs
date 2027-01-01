//! Scan Deviation in the window (#36509): a scan coloured by how far its vertices lie from a body,
//! the key of its colours, the numbers in its details card, and the distance at the vertex under
//! the pointer with the body's closest point. It is measured beside the window: [`tick`] starts a
//! worker ([`solidcraft_engine::Session::start_scan_deviation_job`]) whenever the map on has no
//! measurement of the two bodies as they stand, an operations row whose X, like Esc, stops it until
//! it is asked for again.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::{ScanMap, ScanStanding, ScanVertex, Sel, SurfaceAnalysis};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};
use solidcraft_ui_text::tr_by_id;

use crate::SolveApp;
use crate::operations::Outcome;
use crate::tool_form::Field;
use crate::ui_kit::{DetailSetting, DetailValue, Details};
use crate::viewport::{AnalysisLegend, Proj};

pub(crate) const COMMAND: &str = "inspect.scan_deviation";

/// The window's rows under its two picks.
pub(crate) fn fields<'a>(tolerance: &'a mut String, reverse: &'a mut bool) -> Vec<Field<'a>> {
    vec![
        Field::expr("tolerance", "Tolerance", tolerance, "").with_help(tr_by_id("ui.scan_deviation_tolerance_tip")),
        Field::toggle("reverse", "ui.scan_deviation_reverse", reverse).with_help(tr_by_id("ui.scan_deviation_reverse_tip")),
    ]
}

/// What the window gives the command, for [`crate::tools::REGISTRATIONS`]: its two picks and its rows.
pub(crate) fn definition() -> Result<Registration, String> {
    let id = |path: &str| NodeId::new(path).map_err(|e| format!("{path}: {e}"));
    let boundary = id("scan_deviation")?;
    let (mut tolerance, mut reverse) = (String::new(), false);
    let slot = GeometryPick {
        label: "",
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let (mut scan, mut body) = (PickOutcome::default(), PickOutcome::default());
    let mut rows = vec![
        Field::accessory("pick_0", Accessory::GeometryPick(&slot, &mut scan)),
        Field::accessory("pick_1", Accessory::GeometryPick(&slot, &mut body)),
    ];
    rows.extend(fields(&mut tolerance, &mut reverse));
    let system = |parameter: &'static str, reason: &'static str| Input { parameter: Some(parameter), route: Route::System { reason } };
    let inputs = [
        Input { parameter: Some("mesh"), route: Route::Pick(id("scan_deviation/pick_0")?) },
        Input {
            parameter: None,
            route: Route::PickGroup { field: id("scan_deviation/pick_1")?, role: id("scan_deviation/body")?, parameters: &["body", "faces[]"] },
        },
        Input {
            parameter: Some("tolerance"),
            route: Route::NonSpatial { field: id("scan_deviation/tolerance")?, reason: "the width of a band of distances, no place in the model" },
        },
        Input { parameter: Some("reverse"), route: Route::Panel(id("scan_deviation/reverse")?) },
        system("end", "where the colors end is set in the map's details, once its distances are known"),
        system("max_samples", "the window measures as many vertices as the command does without it"),
        system("clear", "the map's button and its details turn it off"),
    ];
    let mode = Mode::bind(id("measure")?, &boundary, &rows, &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary, modes: vec![mode], inventory: None })
}

/// A map measuring on a worker.
pub struct Measuring {
    pub(crate) job: solidcraft_engine::ScanDeviationJob,
    /// Names the operations-panel row, so a later measuring is not taken for this one.
    pub(crate) serial: u64,
    /// The session it measures for: one in another tab is not this one's.
    session: u64,
}

/// The operations-panel row's key for `m`.
pub(crate) fn key(m: &Measuring) -> String {
    format!("scan_deviation:{}", m.serial)
}

/// Start the measuring a map wants, take up a finished one, stop one of bodies that changed since,
/// and keep the window drawing while one runs.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let soon = || ctx.request_repaint_after(std::time::Duration::from_millis(100));
    if let Some(m) = &app.scan_measuring {
        let wanted = m.session == app.session.uid && m.job.wanted(&app.session);
        if wanted && !m.job.finished() {
            soon();
            return;
        }
        let Some(m) = app.scan_measuring.take() else { return };
        if !wanted {
            m.job.cancel(false);
        }
        let failed = match app.session.scan_deviation_standing() {
            Some(ScanStanding::Failed(why)) if wanted => Some(why),
            _ => None,
        };
        let outcome = match &failed {
            _ if m.job.progress.is_cancelled() => Outcome::Cancelled,
            Some(why) => Outcome::Failed(why.clone()),
            None => Outcome::Done,
        };
        crate::operations::ended(app, &key(&m), outcome);
        if let Some(why) = failed {
            app.set_status(why, true);
        }
        ctx.request_repaint();
    }
    #[cfg(test)]
    let job = app.session.start_scan_deviation_job_after(tests::held());
    #[cfg(not(test))]
    let job = app.session.start_scan_deviation_job();
    if let Some(job) = job {
        app.scan_measuring = Some(Measuring { job, serial: crate::operations::serial(), session: app.session.uid });
        soon();
    }
}

/// Stop a running measuring (Esc, or its row's X): the scan stays without colours until the map is
/// asked for again. `false` when none is running.
pub fn cancel(app: &SolveApp) -> bool {
    app.scan_measuring.as_ref().is_some_and(|m| !m.job.progress.is_cancelled() && m.job.cancel(true))
}

/// The map body `b` is coloured by, once it is measured.
pub(crate) fn map_of(app: &SolveApp, b: &str) -> Option<std::sync::Arc<ScanMap>> {
    app.session.scan_deviation_asked().filter(|asked| asked.mesh == b).and_then(|_| shown(app))
}

/// The map on, once it is measured and while the view shows the bodies it was measured on: a Motion
/// Study's step may show others under the same names.
pub(crate) fn shown(app: &SolveApp) -> Option<std::sync::Arc<ScanMap>> {
    if crate::dialogs_motion::preview_world(app).is_some() { None } else { app.session.scan_deviation_kept() }
}

/// The distance `mm` with its side, as the view labels it: "+0.31 mm", "−0.02 mm"; one without a
/// side, and zero, as it is.
fn labelled(app: &SolveApp, mm: f64, signed: bool) -> String {
    let size = crate::prefs::show_mm(app, mm.abs(), 1);
    if !signed || size == crate::prefs::show_mm(app, 0.0, 1) {
        size
    } else if mm > 0.0 {
        format!("+{size}")
    } else {
        format!("\u{2212}{size}")
    }
}

/// The key's rows, from the plus end down through the middle to the minus end, each step's near
/// and far distance; then what has no distance. Distances without a side have no minus end.
pub(crate) fn legend(app: &SolveApp) -> Option<AnalysisLegend> {
    let Some(SurfaceAnalysis::Deviation { tolerance, .. }) = app.session.analysis else { return None };
    let title = solidcraft_ui_text::tr_command(COMMAND, "Scan Deviation");
    let mut rows = Vec::new();
    if let Some(map) = shown(app) {
        let end = app.session.scan_deviation_end()?;
        let t = Tokens::get();
        let col = solidcraft_theme::srgb;
        let [low, middle, high] = t.analysis.curvature;
        let ramp = |step: i8| {
            let at = 2.0 * solidcraft_viewport::deviation_place(step) - 1.0;
            let to = if at < 0.0 { low } else { high };
            col(std::array::from_fn(|k| middle[k] + (to[k] - middle[k]) * at.abs()))
        };
        let measured = map.measured(tolerance);
        let steps = solidcraft_viewport::DEVIATION_STEPS as i8;
        let edge = |step: i8| tolerance + (end - tolerance) * f64::from(step) / f64::from(steps);
        let show = |mm: f64| labelled(app, mm, measured.signed);
        // Past an end that was set, the last colour goes on.
        let beyond = measured.max_abs_mm.is_some_and(|max| max > end * (1.0 + 1e-9));
        for step in (1..=steps).rev() {
            let text = if beyond && step == steps {
                format!("> {}", show(edge(step - 1)))
            } else {
                format!("{} … {}", show(edge(step - 1)), show(edge(step)))
            };
            rows.push((ramp(step), text, false));
        }
        let middle = crate::prefs::show_mm(app, tolerance, 1);
        rows.push((ramp(0), if measured.signed { format!("±{middle}") } else { format!("≤ {middle}") }, false));
        for step in (1..=steps).filter(|_| measured.signed) {
            let (near, far) = (show(-edge(step - 1)), show(-edge(step)));
            let text = if beyond && step == steps { format!("< {near}") } else { format!("{near} … {far}") };
            rows.push((ramp(-step), text, false));
        }
        let [skipped, failed] = map.gaps();
        if failed {
            rows.push((col(t.analysis.thickness_clip[0]), tr!("ui.scan_deviation_failed").to_owned(), true));
        }
        if skipped {
            rows.push((t.body, tr!("ui.scan_deviation_skipped").to_owned(), true));
        }
    }
    Some((title, None, rows))
}

/// The tolerance as the status row says it, or that the map is measuring, stopped or refused.
pub(crate) fn setting(app: &SolveApp, tolerance: f64) -> String {
    match app.session.scan_deviation_standing() {
        Some(ScanStanding::Measuring) => tr!("ui.scan_deviation_measuring").to_owned(),
        Some(ScanStanding::Stopped) => tr!("ui.scan_deviation_stopped").to_owned(),
        Some(ScanStanding::Failed(_)) => tr!("ui.scan_deviation_failed").to_owned(),
        Some(ScanStanding::Measured(_)) | None => format!("±{}", crate::prefs::show_mm(app, tolerance, 1)),
    }
}

/// `part` of the whole, in percent.
fn percent(part: f64) -> String {
    format!("{:.1}%", 100.0 * part)
}

/// The details card of the map on: its settings, and what was measured. The way back, from the body
/// to the scan, has rows of its own, and what the scan leaves out of the body is one of them.
pub(crate) fn describe(app: &SolveApp, tolerance: f64, end: Option<f64>, details: &mut Details) {
    let Some(asked) = app.session.scan_deviation_asked() else { return };
    let length = |v: f64| DetailValue::Length { value: v, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals };
    let field = |id: &str, label: &str, value: DetailValue| DetailSetting {
        id: id.into(),
        label: tr_by_id(label).to_owned(),
        value,
        enabled: true,
        stacked: false,
    };
    let standing = app.session.scan_deviation_standing();
    details.caption = Some(match &standing {
        Some(ScanStanding::Failed(why)) => why.clone(),
        Some(ScanStanding::Stopped) => tr!("ui.scan_deviation_stopped").to_owned(),
        Some(ScanStanding::Measuring) => tr!("ui.scan_deviation_measuring").to_owned(),
        Some(ScanStanding::Measured(_)) | None => match &asked.faces {
            Some(faces) => {
                msg!("ui.scan_deviation_caption_faces", mesh = &asked.mesh, count = &faces.len().to_string(), body = &asked.body).tr().to_string()
            }
            None => msg!("ui.scan_deviation_caption", mesh = &asked.mesh, body = &asked.body).tr().to_string(),
        },
    });
    details.settings.push(field("tolerance", "ui.scan_deviation_tolerance", length(tolerance)));
    // Off keeps the end as it is fitted now: there is none to keep before the first measurement.
    let shown = app.session.scan_deviation_end();
    if let Some(shown) = shown {
        details.settings.push(DetailSetting { enabled: end.is_some(), ..field("end", "ui.scan_deviation_end", length(shown)) });
    }
    details.settings.push(DetailSetting { enabled: shown.is_some(), ..field("fit", "ui.scan_deviation_fit", DetailValue::Check(end.is_none())) });
    details.settings.push(field("reverse", "ui.scan_deviation_reverse", DetailValue::Check(asked.reverse)));
    let Some(ScanStanding::Measured(map)) = standing else { return };
    let m = map.measured(tolerance);
    let mut row = |label: &str, value: Option<String>| details.readout.extend(value.map(|v| (label.to_owned(), v)));
    let mm = |v: Option<f64>| v.map(|v| crate::prefs::show_mm(app, v, 1));
    row(tr!("ui.scan_deviation_within"), m.within_tolerance_fraction.map(|f| format!("{} ({})", percent(f), m.within_tolerance)));
    row(tr!("ui.scan_deviation_mean"), mm(m.mean_abs_mm));
    row(tr!("ui.scan_deviation_rms"), mm(m.rms_mm));
    row(tr!("ui.scan_deviation_largest"), mm(m.max_abs_mm));
    row(tr!("ui.scan_deviation_sampled"), Some(format!("{} / {}", m.sampled, map.vertex_count())));
    row(tr!("ui.scan_deviation_failed"), Some(m.failed.to_string()));
    let Some(r) = &m.reverse else { return };
    row(tr!("ui.scan_deviation_not_scanned"), (r.area_mm2 > 0.0).then(|| percent(r.not_scanned_area_mm2 / r.area_mm2)));
    row(tr!("ui.scan_deviation_reverse_within"), r.within_tolerance_fraction.map(percent));
    row(tr!("ui.scan_deviation_reverse_mean"), mm(r.mean_abs_mm));
    row(tr!("ui.scan_deviation_reverse_rms"), mm(r.rms_mm));
    row(tr!("ui.scan_deviation_reverse_largest"), mm(r.max_abs_mm));
    if r.failed > 0 {
        row(tr!("ui.scan_deviation_reverse_failed"), Some(format!("{} / {}", r.failed, r.points)));
    }
}

/// A length in mm as a parameter: a bare number would be read in the design's unit.
fn mm(value: f64) -> Value {
    json!(format!("{value} mm"))
}

/// Whether the box of `d` that waits for a pick takes the scan (a mesh body) or what it is measured
/// to (any other); None in another dialog.
pub(crate) fn takes_mesh(d: &crate::dialogs::Dialog) -> Option<bool> {
    matches!(d.kind, crate::dialogs::Kind::ScanDeviation { .. }).then_some(d.active == 0)
}

/// [`takes_mesh`] of the open dialog, while it picks.
pub(crate) fn picking_mesh(app: &SolveApp) -> Option<bool> {
    app.dialog.as_ref().filter(|d| d.wants_picks()).and_then(takes_mesh)
}

/// Put `sel`, selected before the command, into the box that takes it: a mesh body is the scan, and a
/// CAD body, or faces of it, is what to measure to. Each box keeps to the first body it is given.
pub(crate) fn preselect(d: &mut crate::dialogs::Dialog, s: &solidcraft_engine::Session, sel: &Sel) {
    let bodies = match sel {
        Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => vec![body.to_string()],
        Sel::Occurrence { path } => s.occurrence_bodies(path, true).unwrap_or_default(),
        _ => Vec::new(),
    };
    for body in bodies {
        let mesh = crate::dialogs::is_mesh_body(s, &body);
        let Some(input) = d.inputs.get_mut(usize::from(!mesh)) else { continue };
        let fits = match input.items.first() {
            None => true,
            Some(Sel::Body { name: first } | Sel::Face { body: first, .. }) => !mesh && *first == body,
            Some(_) => false,
        };
        let pick = if matches!(sel, Sel::Face { .. }) && !mesh { sel.clone() } else { Sel::Body { name: body } };
        if fits && !input.items.contains(&pick) {
            input.items.push(pick);
        }
    }
}

/// The parameters the dialog's picks and values stand for: the scan, and the one body or the faces
/// of one body to measure to.
pub(crate) fn dialog_params(scan: &[Sel], to: &[Sel], tolerance: &str, reverse: bool) -> Result<Value, String> {
    let Some(Sel::Body { name: mesh }) = scan.first() else { return Err(tr!("ui.scan_deviation_need_mesh").to_owned()) };
    let mut p = json!({"mesh": mesh, "tolerance": tolerance, "reverse": reverse});
    let mut faces = Vec::new();
    for pick in to {
        let body = match pick {
            Sel::Body { name } => name,
            Sel::Face { body, index, .. } => {
                faces.push(*index);
                body
            }
            _ => continue,
        };
        if p.get("body").is_some_and(|b| b != body) {
            return Err(tr!("ui.scan_deviation_one_body").to_owned());
        }
        p["body"] = json!(body);
    }
    if p.get("body").is_none() {
        return Err(tr!("ui.scan_deviation_need_body").to_owned());
    }
    // The whole body picked too: every face, with a side to each distance.
    if !faces.is_empty() && !to.iter().any(|pick| matches!(pick, Sel::Body { .. })) {
        p["faces"] = json!(faces);
    }
    Ok(p)
}

/// The command that shows the map on with field `id` of its card set to `value`, everything else
/// as it is.
pub(crate) fn edit_params(app: &SolveApp, tolerance: f64, end: Option<f64>, id: &str, value: &DetailValue) -> Option<Value> {
    let asked = app.session.scan_deviation_asked()?;
    let number = match value {
        DetailValue::Length { value, .. } => Some(*value),
        _ => None,
    };
    let check = match value {
        DetailValue::Check(on) => Some(*on),
        _ => None,
    };
    let end = match id {
        "end" => Some(number?),
        "fit" if check? => None,
        "fit" => app.session.scan_deviation_end(),
        _ => end,
    };
    let mut p = json!({
        "mesh": asked.mesh,
        "body": asked.body,
        "tolerance": mm(if id == "tolerance" { number? } else { tolerance }),
        "max_samples": asked.max_samples,
        "reverse": if id == "reverse" { check? } else { asked.reverse },
    });
    if let Some(faces) = &asked.faces {
        p["faces"] = json!(faces);
    }
    if let Some(end) = end {
        p["end"] = mm(end);
    }
    Some(p)
}

/// What the pointer over the scan shows: its nearest vertex, and what was measured there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Probe {
    pub at: Vec3,
    pub vertex: ScanVertex,
}

/// The vertex under the pointer `ray`, while a map is on and measured. The body it is measured to is
/// drawn see-through, so the scan is found behind it; another body in front hides it.
pub(crate) fn probe(app: &SolveApp, ray: (Vec3, Vec3)) -> Option<Probe> {
    use crate::viewport::Hit;
    let asked = app.session.scan_deviation_asked().filter(|asked| app.body_drawn(&asked.mesh))?;
    if let Some(Hit::Face { body, .. } | Hit::Edge { body, .. }) = &app.viewport.hover
        && *body != asked.mesh
        && *body != asked.body
    {
        return None;
    }
    let (at, vertex) = shown(app)?.probe(ray.0, ray.1)?;
    Some(Probe { at, vertex })
}

/// The lines of a probe's tooltip: the distance and the two points, or why there is none.
pub(crate) fn probe_lines(app: &SolveApp, found: &Probe) -> Vec<String> {
    let signed = app.session.scan_deviation_kept().is_some_and(|m| m.signed());
    let point = |p: Vec3| [p.x, p.y, p.z].map(|v| crate::prefs::show_mm_bare(app, v)).join(", ");
    let scan = tr!("ui.scan_deviation_scan_point", point = &point(found.at)).to_string();
    match found.vertex {
        ScanVertex::Measured { distance, closest } => {
            vec![labelled(app, distance, signed), scan, tr!("ui.scan_deviation_body_point", point = &point(closest)).to_string()]
        }
        ScanVertex::Failed => vec![tr!("ui.scan_deviation_failed").to_owned(), scan],
        ScanVertex::Skipped => vec![tr!("ui.scan_deviation_skipped").to_owned(), scan],
    }
}

/// Show the probe under the pointer at `pos`: its tooltip, a dot on the vertex and a line to the
/// body's closest point.
pub(crate) fn show_probe(app: &SolveApp, response: &egui::Response, painter: &egui::Painter, proj: &Proj, pos: egui::Pos2) {
    let Some(found) = probe(app, proj.ray(pos)) else { return };
    let t = Tokens::get();
    if let Some(at) = proj.to_screen(found.at) {
        if let ScanVertex::Measured { closest, .. } = found.vertex
            && let Some(to) = proj.to_screen(closest)
        {
            painter.line_segment([at, to], egui::Stroke::new(1.5, t.accent));
            painter.circle_stroke(to, 5.0, egui::Stroke::new(1.5, t.accent));
        }
        painter.circle_filled(at, 3.0, t.accent);
        crate::scenario::publish_target("scan_deviation:probe", egui::Rect::from_center_size(at, egui::Vec2::splat(6.0)));
    }
    let mut lines = probe_lines(app, &found).into_iter();
    crate::ui_kit::Container::pointer_tooltip_ui(response, |ui| {
        ui.strong(lines.next().unwrap_or_default());
        for line in lines {
            ui.label(line);
        }
    });
}

/// Draw frames until the map on is measured beside the window.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(1);
    while h.app.scan_measuring.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
}

#[cfg(test)]
#[path = "scan_deviation_tests.rs"]
mod tests;
