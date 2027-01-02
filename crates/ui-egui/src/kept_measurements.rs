//! Kept measurements in the Measure window (#39287): the Keep button on its results, and the list
//! of what the design keeps, measured in the design as it is now.
//!
//! The design saves what is measured, never the number, so the list measures again after every
//! change: `measurement.list` on a copy of the session, beside the window's thread, and only while
//! the list is open or a callout is shown. Until its answer is in, a row says it is updating and never shows the number
//! it had before. Every action is a `measurement.*` command, so undo takes it back like any other.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{Pos2, Rect, vec2};
use serde::Deserialize as _;
use serde_json::{Value, json};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::joints::PlacedPose;
use solidcraft_engine::doc::measurements::{KeptMeasurement, MAX_MEASUREMENTS};
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::{NotKept, Sel, Session};
use solidcraft_ui_intent::form::{Accessory, Content, Control, Field, Readout, ReadoutAction};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind, measured_design};

/// What a list was measured in: the design ([`measured_design`]) with its parts where they showed,
/// as the results above the list are measured (an exploded view, a motion being previewed).
#[derive(Clone, PartialEq)]
struct Design {
    model: (String, usize, u64),
    moves: BTreeMap<u64, Mat>,
    dragged: BTreeMap<u64, Mat>,
    poses: Option<Vec<PlacedPose>>,
}

impl Design {
    fn matches(&self, s: &Session) -> bool {
        self.model == measured_design(s) && self.moves == s.pending_moves && &self.dragged == s.drag_moves() && self.poses == s.pending_poses
    }

    fn shown(s: &Session) -> Self {
        Design { model: measured_design(s), moves: s.pending_moves.clone(), dragged: s.drag_moves().clone(), poses: s.pending_poses.clone() }
    }
}

/// The kept measurements as they were measured last, and the measuring that runs.
#[derive(Default)]
pub struct Kept {
    measured: Option<Measured>,
    job: Option<Job>,
    /// The faces, edges and bodies of the measurement picked in the list, lit in the view.
    lit: Vec<Sel>,
    /// A test holds this to keep a measuring from ending.
    #[cfg(test)]
    held: Arc<std::sync::Mutex<()>>,
}

struct Measured {
    design: Design,
    /// Each measurement by its id, as `measurement.list` gives it, or why they could not be measured.
    rows: Result<HashMap<ObjectId, Value>, String>,
}

/// A measuring beside the window. Dropped, it stops at its next check.
struct Job {
    design: Design,
    progress: Arc<Progress>,
    reply: Receiver<Result<Value, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// What the list remembers while its Measure window is open.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    /// Numbered measurement ids are local to the open document.
    document: String,
    /// The measurement picked in the list.
    chosen: Option<Chosen>,
    /// What the last action said when it failed.
    error: String,
}

#[derive(Clone, Debug)]
struct Chosen {
    id: ObjectId,
    /// The name being typed.
    name: String,
    /// The window's picks when it was chosen: another pick is about something else. While it is
    /// picked again, the picks as they were in the last frame.
    beside: Vec<Sel>,
    /// The window's picks are to replace what it measures.
    picking: bool,
    /// The frame its buttons came up in: they stand under the list, which a short window ends with,
    /// so they are brought into view then, for each measurement chosen and each pick.
    shown: Option<u64>,
}

/// The picks a result in the Measure window is of, for the Keep buttons of its values.
pub(crate) struct Keep<'a> {
    app: &'a SolveApp,
    picks: &'a [Sel],
}

impl<'a> Keep<'a> {
    /// `items`: how many things the result measures.
    pub(crate) fn new(app: &'a SolveApp, picks: &'a [Sel], items: usize) -> Self {
        // Two pieces of one rim are measured as one thing.
        let picks = if items == 1 { picks.get(..1) } else { Some(picks).filter(|p| p.len() == items) };
        Keep { app, picks: picks.unwrap_or_default() }
    }

    /// The picks a value is of: one item's own size, or a value of all of them.
    fn of(&self, item: Option<usize>) -> &'a [Sel] {
        match item {
            Some(i) => self.picks.get(i..=i).unwrap_or_default(),
            None => self.picks,
        }
    }

    /// The Keep button of a value of `item` (of all the picks: `None`), off where the design can't
    /// find a pick again.
    pub(crate) fn action(&self, item: Option<usize>) -> Option<ReadoutAction> {
        let picks = self.of(item);
        if picks.is_empty() {
            return None;
        }
        let refused = picks.iter().find_map(|pick| self.app.session.measurement_refusal(pick));
        Some(ReadoutAction {
            key: "keep",
            label: tr!("measure.keep").to_owned(),
            icon: None,
            help: refused.map_or(tr!("measure.keep_help"), not_kept).to_owned(),
            enabled: refused.is_none(),
        })
    }

    /// `measurement.add`'s parameters for `value` of `item`.
    pub(crate) fn params(&self, value: &str, item: Option<usize>) -> Option<Value> {
        Some(json!({"value": value, "items": items(self.app, self.of(item)).ok()?}))
    }
}

/// `picks` as the items of `measurement.add`.
fn items(app: &SolveApp, picks: &[Sel]) -> Result<Vec<Value>, NotKept> {
    picks.iter().map(|pick| app.session.measurement_item(pick)).collect()
}

/// Why the Keep button is off.
fn not_kept(why: NotKept) -> &'static str {
    match why {
        NotKept::Point => tr!("measure.keep_no_point"),
        NotKept::Sketch => tr!("measure.keep_no_sketch"),
        NotKept::Construction => tr!("measure.keep_no_construction"),
        NotKept::Mesh => tr!("measure.keep_no_mesh"),
        NotKept::CutFace => tr!("measure.keep_no_cut_face"),
    }
}

/// Keep what a Keep button was pressed for, under the name the command gives it.
pub(crate) fn keep(app: &mut SolveApp, d: &mut Dialog, params: Value) {
    let draft = &mut d.kept_measurements;
    draft.error.clear();
    match change(app, "measurement.add", params) {
        Ok(row) => {
            let name = row["name"].as_str().unwrap_or_default();
            app.set_localized_status(tr!("measure.keep_done", name = name), false);
        }
        Err(e) => draft.error = e,
    }
}

/// Run a `measurement.*` command. It changes the list and nothing any measurement measures, so the
/// numbers in hand stay good and only its own row is new.
fn change(app: &mut SolveApp, command: &str, params: Value) -> Result<Value, String> {
    let before = Design::shown(&app.session);
    let reply = app.run(command, params).map_err(|e| crate::friendly_error(command, &e))?;
    let now = Design::shown(&app.session);
    // A command may also have ended a move preview. In that case the old
    // positions are no longer the ones on screen, even for other rows.
    if before.model.0 != now.model.0 || before.moves != now.moves || before.dragged != now.dragged || before.poses != now.poses {
        return Ok(reply);
    }
    let kept = &mut app.kept_measurements;
    if command == "measurement.callout"
        && let Some(job) = &mut kept.job
        && job.design == before
    {
        // Only presentation changed. The in-flight answers are still useful.
        job.design = now.clone();
    }
    if let Some(Measured { design, rows: Ok(rows) }) = &mut kept.measured
        && *design == before
    {
        if let Some(id) = id_of(&reply) {
            rows.insert(id, reply.clone());
        } else if let Some(id) = reply.get("deleted").and_then(ObjectId::from_json) {
            rows.remove(&id);
        }
        *design = now;
    }
    Ok(reply)
}

/// What the view lights in place of the window's picks: the faces, edges and bodies of the
/// measurement picked in the list. `None`: none is picked.
pub(crate) fn lit(app: &SolveApp) -> Option<&[Sel]> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Measure { .. }))?;
    d.kept_measurements.chosen.as_ref().filter(|chosen| !chosen.picking && d.kept_measurements.document == app.session.document_id)?;
    current(app)?;
    Some(&app.kept_measurements.lit)
}

fn visible(app: &SolveApp) -> bool {
    app.session.doc.measurements.iter().take(MAX_MEASUREMENTS).any(|m| m.show_callout) && crate::sketch_view::active_sketch(app).is_none()
}

/// The list, clipboard and callouts all use the same snapshot. A pending rebuild
/// can still have the old document and model revision.
fn current(app: &SolveApp) -> Option<&Measured> {
    app.kept_measurements.measured.as_ref().filter(|m| app.deferred.is_none() && m.design.matches(&app.session))
}

/// Callouts keep the existing reader alive when Measure is closed or folded.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if visible(app) {
        if measure(app) {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    } else if !app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Measure { .. }) && !d.collapsed) {
        app.kept_measurements.job = None;
    }
}

/// Take a measuring that is in, and measure the design as it is now unless that is done or
/// running. Whether the numbers for it are still to come.
fn measure(app: &mut SolveApp) -> bool {
    if app.deferred.is_some() {
        app.kept_measurements.job = None;
        return true;
    }
    let kept = &mut app.kept_measurements;
    if let Some(job) = &kept.job {
        match job.reply.try_recv() {
            Err(TryRecvError::Empty) => {
                // One measuring at a time: the next one starts once this one has stopped.
                if !job.design.matches(&app.session) {
                    job.progress.cancel();
                }
                return true;
            }
            reply => {
                // One that was stopped says nothing, even where an undo brought its design back.
                if job.design.matches(&app.session) && !job.progress.is_cancelled() {
                    let rows = match reply {
                        Ok(reply) => reply.map(by_id),
                        Err(_) => Err(tr!("measure.kept_failed").to_owned()),
                    };
                    kept.measured = Some(Measured { design: job.design.clone(), rows });
                }
            }
        }
        kept.job = None;
    }
    if kept.measured.as_ref().is_some_and(|m| m.design.matches(&app.session)) {
        return false;
    }
    start(app, Design::shown(&app.session));
    true
}

fn id_of(row: &Value) -> Option<ObjectId> {
    ObjectId::deserialize(row.get("id")?).ok()
}

fn by_id(list: Value) -> HashMap<ObjectId, Value> {
    let Value::Object(mut list) = list else { return HashMap::new() };
    let Some(Value::Array(rows)) = list.remove("measurements") else { return HashMap::new() };
    rows.into_iter().filter_map(|row| Some((id_of(&row)?, row))).collect()
}

/// Measure on a copy of the session, off the window's thread (the web has no threads: here).
fn start(app: &mut SolveApp, design: Design) {
    let mut copy = crate::control_job::copy_session_for_read(&app.session, "measurement.list", &Value::Null);
    let progress = Arc::new(Progress::default());
    let watched = progress.clone();
    let (tx, reply) = std::sync::mpsc::channel();
    #[cfg(test)]
    let held = app.kept_measurements.held.clone();
    let measure = move || {
        let list = solidcraft_engine::doc::progress::watch(watched, || copy.execute("measurement.list", &json!({})));
        #[cfg(test)]
        drop(held.lock());
        let _ = tx.send(list.map_err(|e| e.to_string()));
    };
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::thread::Builder::new().name("kept measurements".into()).spawn(measure).is_ok();
    #[cfg(target_arch = "wasm32")]
    let started = {
        measure();
        true
    };
    if started {
        app.kept_measurements.job = Some(Job { design, progress, reply });
    } else {
        app.kept_measurements.measured = Some(Measured { design, rows: Err(tr!("measure.kept_failed").to_owned()) });
    }
}

/// A measured row's value in the design's units, marked where it was read off the display mesh, or
/// where the measurement stands: only one that was found and measured has a number.
fn value_text(app: &SolveApp, row: &Value) -> String {
    let number = |key: &str| row[key].as_f64();
    let value = match row["state"].as_str() {
        Some("ok") => number("mm")
            .map(|v| crate::prefs::show_mm(app, v, 1))
            .or_else(|| number("mm2").map(|v| crate::prefs::show_mm(app, v, 2)))
            .or_else(|| number("mm3").map(|v| crate::prefs::show_mm(app, v, 3)))
            .or_else(|| number("deg").map(|v| format!("{v:.3}°"))),
        Some("not_now") => return tr!("measure.kept_not_now").to_owned(),
        Some("lost") => return tr!("measure.kept_lost").to_owned(),
        _ => None,
    };
    match value {
        Some(value) if row["exact"].as_bool() == Some(false) => tr!("measure.kept_about", value = &value),
        Some(value) => value,
        None => tr!("measure.kept_unmeasured").to_owned(),
    }
}

/// Tab-separated for pasting into a spreadsheet. Keep the same display units,
/// approximation marks and unavailable states as the on-screen readings.
pub(crate) fn table(app: &SolveApp) -> Option<String> {
    let rows = current(app)?.rows.as_ref().ok()?;
    let mut lines = vec![format!("ID\t{}\t{}", tr!("Name"), tr!("Value"))];
    for kept in &app.session.doc.measurements {
        let row = rows.get(&kept.id)?;
        let name = solidcraft_engine::doc::csv::field(&kept.name.replace(['\t', '\n', '\r'], " "));
        lines.push(format!("{}\t{name}\t{}", kept.id, value_text(app, row)));
    }
    Some(lines.join("\n"))
}

/// Only project the points supplied by the current reading. The stored pick is
/// local to its body, and may refer to a different placement by now.
fn anchor(row: &Value, proj: &crate::viewport::Proj) -> Option<Pos2> {
    if row["state"] != "ok" {
        return None;
    }
    let at =
        crate::dialogs::vec3_of(&row["from"]).or_else(|| row["items"].as_array()?.iter().find_map(|item| crate::dialogs::vec3_of(&item["at"])))?;
    proj.to_screen(at).filter(|p| p.is_finite() && proj.rect.contains(*p))
}

#[derive(Clone, Copy, Default)]
enum CalloutDrag {
    #[default]
    Pressed,
    Moving(egui::Vec2),
    Cancelled,
}

/// Keep the pointer captured until release. A repeated Escape belongs to the
/// same drag, and release in the very frame of Escape must not save a move.
pub(crate) fn cancel_drag(ctx: &egui::Context) -> bool {
    let Some(id) = ctx.dragged_id().or_else(|| ctx.drag_stopped_id()) else { return false };
    ctx.data_mut(|d| {
        if d.get_temp::<CalloutDrag>(id).is_none() {
            return false;
        }
        d.insert_temp(id, CalloutDrag::Cancelled);
        true
    })
}

/// Drag in view coordinates. Preview only until release, so a drag is one undo.
/// The grab belongs to this document, revision, tile and measurement.
fn place(ui: &egui::Ui, id: egui::Id, travel: Rect, rect: &mut Rect) -> Option<[f32; 2]> {
    let r = crate::motion::handle(ui, *rect, id, egui::Sense::click_and_drag());
    if r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    // Global shortcuts run before this panel, even on the first frame of a drag.
    if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.data_mut(|d| d.insert_temp(id, CalloutDrag::Pressed));
    }
    let drag = if r.drag_stopped() || r.clicked() {
        ui.data_mut(|d| d.remove_temp::<CalloutDrag>(id))
    } else if !r.dragged() || ui.data(|d| matches!(d.get_temp::<CalloutDrag>(id), Some(CalloutDrag::Cancelled))) {
        return None;
    } else {
        crate::motion::grab(ui, id, &r, |p| Some(CalloutDrag::Moving(rect.min - p)))
    };
    let CalloutDrag::Moving(offset) = drag? else { return None };
    let at = r.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.interact_pos())).filter(|p| p.is_finite())? + offset;
    *rect = Rect::from_min_size(travel.clamp(at), rect.size());
    (r.drag_stopped() && ui.input(|i| i.pointer.primary_released())).then(|| {
        let unit = Rect::from_min_size(Pos2::ZERO, egui::Vec2::splat(1.0));
        egui::emath::RectTransform::from_to(travel, unit).transform_pos_clamped(rect.min).into()
    })
}

/// Unplaced callouts fill columns beside the part. Placed ones stay in the
/// same part of the view when it is resized. Moving the camera only projects
/// the current points again, never touching the measurement worker.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if !visible(app) {
        return;
    }
    let bounds = crate::shell::free_workspace_rect(app, proj.rect.intersect(painter.clip_rect())).shrink(6.0);
    if !bounds.is_positive() {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let model = measured_design(&app.session);
    let mut corner = bounds.lerp_inside([0.82, 0.12]);
    let mut width = 0.0_f32;
    let mut moved = None;
    let measured = current(app);
    for kept in app.session.doc.measurements.iter().take(MAX_MEASUREMENTS).filter(|m| m.show_callout) {
        let row = measured.and_then(|m| m.rows.as_ref().ok()?.get(&kept.id));
        let reading = match (measured, row) {
            (_, Some(row)) => value_text(app, row),
            (None, _) => tr!("measure.kept_updating").to_owned(),
            _ => tr!("measure.kept_unmeasured").to_owned(),
        };
        let text = tr!("measure.kept_callout", name = &kept.name, value = &reading);
        let wrap = crate::viewport::NOTE_WRAP_WIDTH.min((bounds.width() - 12.0).max(1.0));
        let galley = painter.layout(text, egui::FontId::proportional(t.font_small), t.text, wrap);
        let size = galley.size() + vec2(12.0, 8.0);
        let travel = Rect::from_min_max(bounds.min, (bounds.max - size).max(bounds.min));
        // Reserve the original slot even after a drag so its neighbour
        // does not jump under the pointer when the button is released.
        let mut slot = egui::Align2::RIGHT_TOP.anchor_size(corner, size);
        if slot.bottom() > bounds.bottom() {
            corner = egui::pos2(corner.x - width - 6.0, bounds.top());
            slot = egui::Align2::RIGHT_TOP.anchor_size(corner, size);
            width = 0.0;
        }
        width = width.max(slot.width());
        corner = slot.right_bottom() + vec2(0.0, 4.0);
        // A position read from a file can bypass the command's range check.
        // Fall back to the column before interpolation can overflow.
        let placed = kept.callout_position.filter(|xy| xy.iter().all(|v| (0.0..=1.0).contains(v)));
        let min = placed.map_or(slot.min, |at| travel.lerp_inside(at));
        let mut rect = Rect::from_min_size(travel.clamp(min), size);
        let id = egui::Id::unique(("kept_callout", &model, app.viewport.tile, kept.id));
        if let Some(position) = place(ui, id, travel, &mut rect) {
            moved = Some((kept.id, position));
        }
        crate::scenario::publish_target(&format!("measure:callout:{}", kept.id), rect);
        let leader = row.and_then(|r| anchor(r, proj)).map(|at| [at, rect.clamp(at)]);
        let outline = egui::Stroke::new(1.0, t.accent);
        crate::viewport::draw_callout(painter, rect, galley, (t.panel, t.text), outline, leader);
    }
    if let Some((id, position)) = moved {
        if let Err(e) = change(app, "measurement.callout", json!({"measurement": id, "visible": true, "position": position})) {
            app.set_localized_status(e, true);
        }
        ui.ctx().request_repaint();
    }
}

/// One line of the list. `row`: the measurement measured in the design as it is now, once it is.
fn readout(app: &SolveApp, kept: &KeptMeasurement, row: Option<&Value>, chosen: bool) -> Readout {
    let state = row.and_then(|row| row["state"].as_str());
    Readout {
        key: format!("kept_{}", kept.id),
        name: kept.name.clone(),
        value: row.map_or_else(|| tr!("measure.kept_updating").to_owned(), |row| value_text(app, row)),
        selected: Some(chosen),
        flagged: state == Some("lost"),
        action: Some(ReadoutAction {
            key: "delete",
            label: tr!("ui.delete").to_owned(),
            icon: Some("close"),
            help: tr!("measure.kept_delete", name = &kept.name),
            enabled: true,
        }),
        note: row.and_then(|row| row["why"].as_str()).map(crate::i18n::tr_diagnostic),
        ..Default::default()
    }
}

/// The faces, edges and bodies a measured row names, every piece of a split one.
fn measured_items(row: &Value) -> Vec<Sel> {
    let found = |item: &Value| {
        let body = item["body"].as_str()?.to_owned();
        if item["state"].as_str() != Some("ok") {
            return None;
        }
        let place = || Some((usize::try_from(item["index"].as_u64()?).ok()?, crate::dialogs::vec3_of(&item["at"])?));
        match item["type"].as_str()? {
            "face" => place().map(|(index, point)| Sel::Face { body, index, point }),
            "edge" => place().map(|(index, point)| Sel::Edge { body, index, point }),
            "body" => Some(Sel::Body { name: body }),
            _ => None,
        }
    };
    row["items"].as_array().into_iter().flatten().filter_map(found).collect()
}

/// How many picks give `value`.
fn wanted(value: &str) -> std::ops::RangeInclusive<usize> {
    match value {
        "distance" | "center_distance" | "max_distance" => 2..=2,
        "angle" => 1..=2,
        _ => 1..=1,
    }
}

/// The design's kept measurements under the results: a click picks one and lights what it
/// measures, and the one picked can be renamed and picked again.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let count = app.session.doc.measurements.len();
    let mut draft = std::mem::take(&mut d.kept_measurements);
    if draft.document != app.session.document_id {
        draft = Draft { document: app.session.document_id.clone(), ..Default::default() };
    }
    if !app.session.doc.measurements.iter().any(|m| draft.chosen.as_ref().is_some_and(|c| c.id == m.id)) {
        draft.chosen = None;
    }
    let picks: Vec<Sel> = d.inputs.first().map(|input| input.items.clone()).unwrap_or_default();
    if draft.chosen.as_ref().is_some_and(|c| !c.picking && c.beside != picks) {
        draft.chosen = None;
    }
    let open = count > 0 && host.expanded("measure_kept", &tr!("measure.kept_title", count = &count.to_string()), true);
    if open {
        list(app, d, host, &mut draft, &picks);
    } else {
        if !visible(app) {
            app.kept_measurements.job = None;
        }
        draft.chosen = None;
    }
    if !draft.error.is_empty() {
        host.show([Field::content("measure_kept_error", Content::Error(&draft.error))]);
    }
    d.kept_measurements = draft;
}

fn list(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody, draft: &mut Draft, picks: &[Sel]) {
    if measure(app) {
        host.request_frame_after(std::time::Duration::from_millis(30));
    }
    let measured = current(app);
    let known = measured.and_then(|m| m.rows.as_ref().ok());
    let failed = measured.and_then(|m| m.rows.as_ref().err()).cloned();
    let picked = draft.chosen.as_ref().map(|c| c.id);
    let design = app.session.doc.clone();
    let unmeasured = failed.as_ref().map(|_| json!({"state": "unchecked"}));
    let shown = |kept: &KeptMeasurement| known.and_then(|rows| rows.get(&kept.id)).or(unmeasured.as_ref());
    let readouts = design.measurements.iter().map(|kept| readout(app, kept, shown(kept), picked == Some(kept.id))).collect();
    let chosen_row = design.measurements.iter().find(|kept| picked == Some(kept.id)).map(|kept| (kept, shown(kept).cloned()));
    let (mut clicked, mut hovered, mut acted) = (None, None, None);
    host.show([Field::accessory(
        "measure_kept_rows",
        Accessory::Readouts {
            namespace: "measure",
            secondary_label: None,
            wrapped: false,
            rows: readouts,
            chosen: &mut clicked,
            hovered: &mut hovered,
            acted: &mut acted,
        },
    )]);
    if let Some(e) = &failed {
        host.show([Field::content("measure_kept_failed", Content::Error(e))]);
    }

    // The row just clicked counts already: the view is painted before the list in the next frame.
    let next = match clicked.filter(|_| acted.is_none()).and_then(|i| design.measurements.get(i)) {
        Some(kept) => Some(kept).filter(|kept| picked != Some(kept.id)),
        None => chosen_row.as_ref().map(|(kept, _)| *kept),
    };
    let can_copy = known.is_some_and(|rows| rows.len() == design.measurements.len());
    let items = next.and_then(shown).map(measured_items).unwrap_or_default();
    let lit: Vec<Sel> = items.iter().flat_map(|sel| crate::viewport::grouped_selection(&app.session, sel)).collect();
    if app.kept_measurements.lit != lit {
        app.kept_measurements.lit = lit;
        // The view was painted before the list.
        host.request_repaint();
    }
    let mut copy = false;
    host.show([Field::action("measure_kept_copy", tr!("measure.kept_copy"), can_copy, &mut copy).target("measure:kept_copy")]);
    if copy && let Some(text) = table(app) {
        crate::edit_clipboard::leave_text(app, text);
        app.set_localized_status(tr!("measure.kept_copied").to_owned(), false);
    }
    if let Some((kept, row)) = chosen_row {
        chosen_rows(app, d, host, draft, picks, kept, row.as_ref());
    }

    if let Some(kept) = acted.and_then(|i| design.measurements.get(i)) {
        draft.error.clear();
        if let Err(e) = change(app, "measurement.delete", json!({"measurement": kept.id})) {
            draft.error = e;
        }
        host.request_repaint();
    } else if let Some(kept) = clicked.and_then(|i| design.measurements.get(i)) {
        draft.error.clear();
        let again = picked == Some(kept.id);
        draft.chosen = (!again).then(|| Chosen { id: kept.id, name: kept.name.clone(), beside: picks.to_vec(), picking: false, shown: None });
        host.request_repaint();
    }
}

/// Under the list, for the measurement picked in it: its name to change, and Pick Again.
fn chosen_rows(
    app: &mut SolveApp,
    d: &mut Dialog,
    host: &mut impl ToolBody,
    draft: &mut Draft,
    picks: &[Sel],
    kept: &KeptMeasurement,
    row: Option<&Value>,
) {
    let Some(chosen) = &mut draft.chosen else { return };
    let mut act = None;
    if chosen.picking {
        // The results above change with each pick and push the buttons along.
        if chosen.beside != picks {
            (chosen.beside, chosen.shown) = (picks.to_vec(), None);
        }
        let two = *wanted(&kept.value).start() == 2;
        let hint = if two { tr!("measure.kept_pick_two", name = &kept.name) } else { tr!("measure.kept_pick_one", name = &kept.name) };
        let refused = picks.iter().find_map(|pick| app.session.measurement_refusal(pick)).map(not_kept);
        let ready = refused.is_none() && wanted(&kept.value).contains(&picks.len());
        let (mut take, mut cancel) = (false, false);
        host.show([Field::hint("measure_kept_pick", &hint)]);
        if let Some(why) = refused {
            host.show([Field::content("measure_kept_refused", Content::Note(why))]);
        }
        let buttons =
            vec![("measure:kept_use", tr!("measure.kept_use"), ready, &mut take), ("measure:kept_cancel", tr!("ui.cancel"), true, &mut cancel)];
        host.show_in_view([Field::control("measure_kept_picking", Control::Actions { buttons })], &mut chosen.shown);
        if take && let Ok(items) = items(app, picks) {
            act = Some(json!({"measurement": kept.id, "items": items}));
        }
        if cancel {
            (chosen.picking, chosen.shown) = (false, None);
            chosen.beside = picks.to_vec();
            host.request_repaint();
        }
    } else {
        // Measure picks no whole bodies.
        let body = kept.items.iter().any(|item| item.kind == "body");
        let name = chosen.name.trim();
        let renames = name != kept.name && KeptMeasurement::name_is_valid(name);
        let (mut rename, mut again) = (false, false);
        let enter =
            host.show([Field::text("measure_kept_name", solidcraft_ui_text::tr_label("Name"), &mut chosen.name, "").target("measure:kept_name")]);
        if body {
            host.show([Field::content("measure_kept_body", Content::Note(tr!("measure.kept_whole_body")))]);
        }
        let mut toggle = false;
        let label = if kept.show_callout { tr!("measure.kept_hide") } else { tr!("measure.kept_show") };
        host.show([Field::action("measure_kept_callout", label, true, &mut toggle).target("measure:kept_callout")]);
        if toggle {
            draft.error =
                change(app, "measurement.callout", json!({"measurement": kept.id, "visible": !kept.show_callout})).err().unwrap_or_default();
            host.request_repaint();
            return;
        }
        let buttons = vec![
            ("measure:kept_rename", tr!("measure.kept_rename"), renames, &mut rename),
            ("measure:kept_pick_again", tr!("measure.kept_pick_again"), !body, &mut again),
        ];
        host.show_in_view([Field::control("measure_kept_actions", Control::Actions { buttons })], &mut chosen.shown);
        if rename || (enter && renames) {
            act = Some(json!({"measurement": kept.id, "name": chosen.name.trim()}));
        }
        if again {
            (chosen.picking, chosen.shown) = (true, None);
            draft.error.clear();
            // What is still there stays picked when something else is missing.
            let found = row.map(measured_items).unwrap_or_default();
            crate::dialogs::clear_input(d, 0);
            if found.len() < kept.items.len() {
                for sel in found {
                    d.pick(&app.session, sel);
                }
            }
            host.request_repaint();
            return;
        }
    }
    if let Some(params) = act {
        match change(app, "measurement.edit", params) {
            Ok(_) => {
                draft.error.clear();
                if chosen.picking {
                    (chosen.picking, chosen.shown) = (false, None);
                }
                chosen.name = chosen.name.trim().to_owned();
                chosen.beside = picks.to_vec();
            }
            Err(e) => draft.error = e,
        }
        host.request_repaint();
    }
}

/// Draw frames until the list is measured in the design as it is now.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(2);
    while h.app.kept_measurements.job.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
    h.frames(1);
}

/// Keep every measuring from ending until the returned lock is dropped.
#[cfg(test)]
pub(crate) fn hold(h: &crate::scenario::Harness) -> Arc<std::sync::Mutex<()>> {
    h.app.kept_measurements.held.clone()
}

/// The measurement picked in the list.
#[cfg(test)]
pub(crate) fn chosen(h: &crate::scenario::Harness) -> Option<ObjectId> {
    h.app.dialog.as_ref()?.kept_measurements.chosen.as_ref().map(|c| c.id)
}

/// Whether a measuring runs.
#[cfg(test)]
pub(crate) fn measuring(h: &crate::scenario::Harness) -> bool {
    h.app.kept_measurements.job.is_some()
}
