//! Kept measurements in Measure and the Browser (from Properties too, #44982). Both show the same
//! records, selection and readings.
//!
//! The design saves what is measured, never the number, so the list measures again after every
//! change: `measurement.list` on a copy of the session, beside the window's thread, and only while
//! a list is open or a callout is shown. Until its answer is in, a row says it is updating and
//! never shows the number it had before. Every action is a `measurement.*` command, so undo takes it back like any other.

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
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_engine::{MEASUREMENTS_FOLDER, MeasureDrawing, NotKept, Reading, Sel, Session};
use solidcraft_ui_intent::form::{Accessory, Content, Control, Field, Readout, ReadoutAction};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind, measured_design};
use crate::measure_drawing;

/// What a list was measured in: the design ([`measured_design`]) with its parts where they showed,
/// as the results above the list are measured (an exploded view, a motion being previewed).
#[derive(Clone, PartialEq)]
struct Design {
    session: u64,
    model: (String, usize, u64),
    moves: BTreeMap<u64, Mat>,
    dragged: BTreeMap<u64, Mat>,
    poses: Option<Vec<PlacedPose>>,
}

impl Design {
    fn matches(&self, s: &Session) -> bool {
        self.session == s.uid
            && self.model == measured_design(s)
            && self.moves == s.pending_moves
            && &self.dragged == s.drag_moves()
            && self.poses == s.pending_poses
    }

    fn shown(s: &Session) -> Self {
        Design {
            session: s.uid,
            model: measured_design(s),
            moves: s.pending_moves.clone(),
            dragged: s.drag_moves().clone(),
            poses: s.pending_poses.clone(),
        }
    }
}

/// The kept measurements as they were measured last, and the measuring that runs.
#[derive(Default)]
pub struct Kept {
    measured: Option<Measured>,
    job: Option<Job>,
    /// A list or the callouts took the reply in this frame.
    requested: bool,
    /// A list was open in the last frame.
    listed: bool,
    /// The current row's resolved references, including every piece of a split face.
    lit: Option<(ObjectId, Vec<Sel>)>,
    /// Where each label was last in its view, so it waits there while its value is measured again.
    /// By its window and tile.
    places: HashMap<(egui::ViewportId, Option<u64>, ObjectId), Rect>,
    /// How many measurings were started.
    #[cfg(test)]
    runs: usize,
    /// A test holds this to keep a measuring from ending.
    #[cfg(test)]
    held: Arc<std::sync::Mutex<()>>,
}

struct Measured {
    design: Design,
    /// Each measurement by its id, as `measurement.list` gives it, or why they could not be measured.
    rows: Result<HashMap<ObjectId, Value>, String>,
    /// How the ones shown in the view are drawn, worked out once with their numbers. `None`: it
    /// has no drawing, such as a volume.
    drawings: HashMap<ObjectId, Option<MeasureDrawing>>,
}

/// A measuring beside the window. Dropped, it stops at its next check.
struct Job {
    design: Design,
    progress: Arc<Progress>,
    reply: Receiver<Result<(HashMap<ObjectId, Value>, HashMap<ObjectId, Option<MeasureDrawing>>), String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// What the list remembers while its Measure window is open.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    /// The measurement picked in the list.
    chosen: Option<Chosen>,
    /// What the last action said when it failed.
    error: String,
}

#[derive(Clone, Debug)]
struct Chosen {
    id: ObjectId,
    /// Only unsaved typing belongs to the editor. The saved name follows undo and redo.
    name: Option<String>,
    /// The window's picks when it was chosen: another pick is about something else. While it is
    /// picked again, the picks as they were in the last frame.
    beside: Vec<Sel>,
    /// The window's picks are to replace what it measures.
    picking: bool,
    /// The frame its buttons came up in: they stand under the list, which a short window ends with,
    /// so they are brought into view then, for each measurement chosen and each pick.
    shown: Option<u64>,
}

impl Chosen {
    fn new(kept: &KeptMeasurement, picks: &[Sel]) -> Self {
        Self { id: kept.id, name: None, beside: picks.to_vec(), picking: false, shown: None }
    }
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

/// Keep a value of Properties, and say in the status line under which name, or why not.
pub(crate) fn keep_value(app: &mut SolveApp, params: Value) {
    match change(app, "measurement.add", params) {
        Ok(row) => {
            let name = row["name"].as_str().unwrap_or_default();
            app.set_localized_status(tr!("measure.keep_done", name = name), false);
        }
        Err(e) => app.set_status(e, true),
    }
}

/// Keep what a Keep button was pressed for, under the name the command gives it.
pub(crate) fn keep(app: &mut SolveApp, d: &mut Dialog, params: Value) {
    let draft = &mut d.kept_measurements;
    draft.error.clear();
    // Kept to go on being seen: it shows in the view from now on.
    let mut params = params;
    if let Some(params) = params.as_object_mut() {
        params.insert("show_callout".into(), json!(true));
    }
    match change(app, "measurement.add", params) {
        Ok(row) => {
            let name = row["name"].as_str().unwrap_or_default();
            app.set_localized_status(tr!("measure.keep_done", name = name), false);
        }
        Err(e) => draft.error = e,
    }
}

/// Run a `measurement.*` command. It changes the list and nothing any measurement measures, so the
/// numbers in hand stay good and only its own row is new. Not so where one the design uses in
/// expressions is picked again: what uses it is built anew.
fn change(app: &mut SolveApp, command: &str, params: Value) -> Result<Value, String> {
    let rebuilds = !params["items"].is_null() && command == "measurement.edit" && !app.session.doc.measured_in_use().is_empty();
    let before = Design::shown(&app.session);
    let reply = app.run(command, params).map_err(|e| crate::friendly_error(command, &e))?;
    let now = Design::shown(&app.session);
    let deleted = reply.get("deleted").and_then(ObjectId::from_json);
    if let Some(id) = deleted
        && app.tree.picked_measurement == Some((app.session.uid, id))
    {
        app.tree.picked_measurement = None;
    }
    // A command may also have ended a move preview. In that case the old
    // positions are no longer the ones on screen, even for other rows.
    if before.model.0 != now.model.0 || before.moves != now.moves || before.dragged != now.dragged || before.poses != now.poses {
        return Ok(reply);
    }
    // Nothing Properties shows is another number now either: it need not measure again.
    if let Some(asked) = app.menu.props_of.as_mut().filter(|asked| !rebuilds && asked.design == before.model) {
        asked.design = now.model.clone();
    }
    let kept = &mut app.kept_measurements;
    if command == "measurement.callout"
        && let Some(job) = &mut kept.job
        && job.design == before
    {
        // Only presentation changed. The in-flight answers are still useful.
        job.design = now.clone();
    }
    if let Some(Measured { design, rows: Ok(rows), drawings }) = &mut kept.measured
        && *design == before
        && !rebuilds
    {
        if let Some(id) = id_of(&reply) {
            kept.lit = None;
            rows.insert(id, reply.clone());
            drawings.remove(&id);
        } else if let Some(id) = deleted {
            rows.remove(&id);
            drawings.remove(&id);
        }
        *design = now;
        draw_shown(app);
    }
    Ok(reply)
}

/// Work out the drawings still missing of the measured ones shown: of one that shows since it was
/// measured. A click's worth of work.
fn draw_shown(app: &mut SolveApp) {
    let Some(Measured { rows: Ok(rows), drawings, .. }) = &mut app.kept_measurements.measured else { return };
    for kept in app.session.doc.measurements.iter().filter(|m| m.show_callout) {
        if !drawings.contains_key(&kept.id)
            && let Some(row) = rows.get(&kept.id)
        {
            drawings.insert(kept.id, drawing_of(&app.session, row));
        }
    }
}

/// Show a kept measurement in the view, or hide it where it shows. It keeps its place.
pub(crate) fn toggle_shown(app: &mut SolveApp, id: ObjectId) {
    let Some(shown) = app.session.doc.measurements.iter().find(|m| m.id == id).map(|m| m.show_callout) else { return };
    if let Err(e) = change(app, "measurement.callout", json!({"measurement": id, "visible": !shown})) {
        app.set_localized_status(e, true);
    }
}

/// Keep the highlight out of the model selection, where Delete could act on the measured parts.
pub(crate) fn lit(app: &SolveApp) -> Option<&[Sel]> {
    let id = picked(app)?;
    if let Some(d) = &app.dialog
        && (!matches!(d.kind, Kind::Measure { .. }) || d.kept_measurements.chosen.as_ref().is_some_and(|c| c.picking))
    {
        return None;
    }
    let lit = app.kept_measurements.lit.as_ref().filter(|(on, _)| *on == id && current(app).is_some());
    Some(lit.map_or(&[], |(_, items)| items.as_slice()))
}

fn update_light(app: &mut SolveApp) -> bool {
    let selected = picked(app);
    if app.kept_measurements.lit.as_ref().map(|(id, _)| *id) == selected {
        return false;
    }
    let lit = selected.and_then(|id| {
        let row = current(app)?.rows.as_ref().ok()?.get(&id)?;
        let items = measured_items(row).iter().flat_map(|sel| crate::viewport::grouped_selection(&app.session, sel)).collect();
        Some((id, items))
    });
    let changed = app.kept_measurements.lit != lit;
    if changed {
        app.kept_measurements.lit = lit;
    }
    changed
}

fn visible(app: &SolveApp) -> bool {
    app.session.doc.measurements.iter().take(MAX_MEASUREMENTS).any(|m| m.show_callout)
        && !app.session.folder_hidden(MEASUREMENTS_FOLDER)
        && crate::sketch_view::active_sketch(app).is_none()
}

/// The lists, clipboard and callouts all use the same snapshot. A pending rebuild
/// can still have the old document and model revision.
fn current(app: &SolveApp) -> Option<&Measured> {
    app.kept_measurements.measured.as_ref().filter(|m| app.deferred.is_none() && m.design.matches(&app.session))
}

/// Closing one presentation must not cancel work another still needs: the two lists and the
/// callouts, which keep the reader alive when both lists are closed or folded.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    app.kept_measurements.requested = false;
    let listed = std::mem::take(&mut app.kept_measurements.listed);
    if visible(app) {
        if measure(app) {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    } else if !listed {
        app.kept_measurements.job = None;
    }
    if !listed {
        // A pick hidden in both views must not stay highlighted or receive Delete.
        app.tree.picked_measurement = None;
        app.kept_measurements.lit = None;
    } else if app.tree.picked_measurement.is_some() && picked(app).is_none() {
        app.tree.picked_measurement = None;
    }
}

/// [`measure`] for a list that is open in this frame.
fn measure_listed(app: &mut SolveApp) -> bool {
    app.kept_measurements.listed = true;
    measure(app)
}

/// A row in either view. None means the reply is pending, Null means no usable reading.
struct Record<'a, 'm> {
    kept: &'a KeptMeasurement,
    row: Option<&'m Value>,
    unique: bool,
}

impl Record<'_, '_> {
    fn value(&self, app: &SolveApp) -> String {
        self.row.map_or_else(|| tr!("measure.kept_updating").to_owned(), |row| value_text(app, row))
    }

    fn note(&self) -> Option<String> {
        if !self.unique {
            return Some(tr!("measure.duplicate_id").to_owned());
        }
        self.row?.get("why")?.as_str().map(crate::i18n::tr_diagnostic)
    }
}

/// Keep document order and one row per id. A hand-edited file can repeat an id:
/// commands address the first record while a map of replies would show the last.
fn records<'a, 'm>(measurements: &'a [KeptMeasurement], measured: Option<&'m Measured>) -> Vec<Record<'a, 'm>> {
    let mut positions = HashMap::new();
    let mut records: Vec<Record<'_, '_>> = Vec::with_capacity(measurements.len());
    for kept in measurements {
        let index = *positions.entry(kept.id).or_insert(records.len());
        if let Some(record) = records.get_mut(index) {
            record.unique = false;
            record.row = Some(&Value::Null);
        } else {
            let row = measured.map(|m| m.rows.as_ref().ok().and_then(|rows| rows.get(&kept.id)).unwrap_or(&Value::Null));
            records.push(Record { kept, row, unique: true });
        }
    }
    records
}

pub(crate) fn unique(app: &SolveApp, id: ObjectId) -> bool {
    app.session.doc.measurements.iter().filter(|m| m.id == id).take(2).count() == 1
}

/// Take a measuring that is in, and measure the design as it is now unless that is done or
/// running. Whether the numbers for it are still to come.
fn measure(app: &mut SolveApp) -> bool {
    if app.deferred.is_some() {
        app.kept_measurements.job = None;
        return true;
    }
    let kept = &mut app.kept_measurements;
    // Both views in one frame see the same reply, even if it arrives between them.
    if std::mem::replace(&mut kept.requested, true) && kept.job.is_some() {
        return true;
    }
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
                    let (rows, drawings) = match reply {
                        Ok(Ok((rows, drawings))) => (Ok(rows), drawings),
                        Ok(Err(why)) => (Err(why), HashMap::new()),
                        Err(_) => (Err(tr!("measure.kept_failed").to_owned()), HashMap::new()),
                    };
                    kept.lit = None;
                    kept.measured = Some(Measured { design: job.design.clone(), rows, drawings });
                }
            }
        }
        kept.job = None;
    }
    if kept.measured.as_ref().is_some_and(|m| m.design.matches(&app.session)) {
        draw_shown(app);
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
    let mut copy = crate::control_job::copy_session_for_read(&app.session, "measurement.list");
    let progress = Arc::new(Progress::default());
    let watched = progress.clone();
    let (tx, reply) = std::sync::mpsc::channel();
    #[cfg(test)]
    let held = app.kept_measurements.held.clone();
    #[cfg(test)]
    {
        app.kept_measurements.runs += 1;
    }
    let measure = move || {
        let list = solidcraft_engine::doc::progress::watch(watched, || {
            let rows = by_id(copy.execute("measurement.list", &json!({})).map_err(|e| e.to_string())?);
            let shown = copy.doc.measurements.iter().filter(|m| m.show_callout).take_while(|_| !solidcraft_engine::doc::progress::cancelled());
            let drawings = shown.filter_map(|m| Some((m.id, drawing_of(&copy, rows.get(&m.id)?)))).collect();
            Ok((rows, drawings))
        });
        #[cfg(test)]
        drop(held.lock());
        let _ = tx.send(list);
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
        app.kept_measurements.lit = None;
        app.kept_measurements.measured = Some(Measured { design, rows: Err(tr!("measure.kept_failed").to_owned()), drawings: HashMap::new() });
    }
}

/// A measured row's value in the design's units, marked where it was read off the display mesh, or
/// where the measurement stands: only one that was found and measured has a number.
fn value_text(app: &SolveApp, row: &Value) -> String {
    signed_text(app, row, "")
}

/// [`value_text`] with `sign`, such as a diameter's, before the number.
fn signed_text(app: &SolveApp, row: &Value, sign: &str) -> String {
    let number = |key: &str| row[key].as_f64();
    let value = match row["state"].as_str() {
        Some("ok") => number("mm")
            .map(|v| crate::prefs::show_mm(app, v, 1))
            .or_else(|| number("mm2").map(|v| crate::prefs::show_mm(app, v, 2)))
            .or_else(|| number("mm3").map(|v| crate::prefs::show_mm(app, v, 3)))
            .or_else(|| number("deg").map(|v| format!("{v:.3}°")))
            .or_else(|| number("g").map(|v| crate::prefs::show_mass(app, v)))
            .or_else(|| number("g_mm2").map(|v| inertia_text(app, v)))
            .or_else(|| parts_text(app, row)),
        Some("not_now") => return tr!("measure.kept_not_now").to_owned(),
        Some("lost") => return tr!("measure.kept_lost").to_owned(),
        _ => None,
    };
    match value.map(|value| format!("{sign}{value}")) {
        Some(value) if row["exact"].as_bool() == Some(false) => tr!("measure.kept_about", value = &value),
        Some(value) => value,
        None => tr!("measure.kept_unmeasured").to_owned(),
    }
}

/// A moment of inertia in g × the design's length unit squared.
fn inertia_text(app: &SolveApp, v: f64) -> String {
    let (k, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    format!("{} g·{unit}²", crate::design_properties::number_text(app, v * k * k))
}

/// A value of several numbers under its name, each as Properties shows it: the entries of an inertia
/// with their names (`Ixx`), any others in the order they have there. Their unit stands once, at the end.
fn parts_text(app: &SolveApp, row: &Value) -> Option<String> {
    let parts = row["parts"].as_array()?;
    let numbers: Vec<f64> = parts.iter().filter_map(|part| part["value"].as_f64()).collect();
    let (k, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let (scale, unit) = match parts.first()?["unit"].as_str()? {
        "mm" => (k, unit.to_owned()),
        "mm⁴" => (k * k * k * k, format!("{unit}⁴")),
        _ => (k * k, format!("g·{unit}²")),
    };
    let value = row["value"].as_str().unwrap_or_default();
    if matches!(value, "inertia" | "second_moments_of_area") {
        let largest = numbers.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let shown = |x: f64| crate::design_properties::number_text(app, crate::design_properties::tensor_entry(x, largest) * scale);
        let names = parts.iter().map(|part| part["part"].as_str().unwrap_or_default());
        let named: Vec<String> = names.zip(numbers).map(|(name, x)| format!("I{name} {}", shown(x))).collect();
        return Some(format!("{} {unit}", named.join(", ")));
    }
    let centre = value.starts_with("center_of_");
    let shown = |x: f64| if centre { crate::prefs::show_mm_bare(app, x) } else { crate::design_properties::number_text(app, x * scale) };
    Some(format!("({}) {unit}", numbers.into_iter().map(shown).collect::<Vec<_>>().join(", ")))
}

/// What a kept moment of inertia is about, so that two of them can't be mixed up.
fn about_note(app: &SolveApp, row: &Value) -> Option<String> {
    let about = row.get("about").filter(|a| a.is_object())?;
    let numbers = |key: &str, show: &dyn Fn(f64) -> String| {
        let all: Vec<String> = about[key].as_array().into_iter().flatten().filter_map(Value::as_f64).map(show).collect();
        format!("({})", all.join(", "))
    };
    let point = || numbers("at", &|v| crate::prefs::show_mm_bare(app, v));
    let name = about["name"].as_str().unwrap_or_default();
    Some(match about["type"].as_str()? {
        "center_of_mass" => tr!("measure.about_center_of_mass").to_owned(),
        "point" => tr!("measure.about_point", at = &point()),
        "axis" => tr!("measure.about_axis", at = &point(), along = &numbers("along", &|v| format!("{v:.4}"))),
        "item" if about["item"].as_str() == Some("face") => tr!("measure.about_face", body = name),
        "item" => tr!("measure.about_edge", body = name),
        _ => tr!("measure.about_named", name = name),
    })
}

/// What a measured row is in expressions: always for the one picked, and for any other one only
/// where that differs from the value beside its name, or something is wrong with it.
fn parameter_note(app: &SolveApp, row: &Value, chosen: bool) -> Option<String> {
    let parameter = &row["parameter"];
    let Some(name) = parameter["name"].as_str() else {
        let why = parameter["why"].as_str().filter(|_| chosen)?;
        return Some(tr!("measure.kept_no_parameter", why = &crate::i18n::tr_diagnostic(why)));
    };
    if let Some(why) = parameter["why"].as_str() {
        return Some(tr!("measure.kept_parameter_lost", name = name, why = &crate::i18n::tr_diagnostic(why)));
    }
    let after = parameter["after"].as_str()?;
    if let Some(values) = parameter["values"].as_array() {
        let names: Vec<&str> = values.iter().filter_map(|v| v["name"].as_str()).collect();
        let (names, parts) = (names.join(", "), row["parts"].as_array().map(Vec::as_slice).unwrap_or_default());
        let differs = |(part, v): (&Value, &Value)| {
            let (now, then) = (part["value"].as_f64()?, v["value"].as_f64()?);
            Some((now - then).abs() > 1e-9 * now.abs().max(1.0))
        };
        if parts.iter().zip(values).any(|pair| differs(pair) == Some(true)) {
            let mut there = row.clone();
            let slots = there["parts"].as_array_mut().into_iter().flatten().zip(values);
            slots.for_each(|(part, v)| part["value"] = v["value"].clone());
            let text = parts_text(app, &there)?;
            return Some(tr!("measure.kept_parameter_then", name = &names, step = after, value = &text));
        }
        return chosen.then(|| tr!("measure.kept_parameter", name = &names, step = after));
    }
    let value = parameter["value"].as_f64()?;
    let shown = ["mm", "deg", "mm2", "mm3", "g", "g_mm2"].into_iter().find_map(|unit| Some((unit, row[unit].as_f64()?)));
    let there = match shown {
        Some((unit, _)) => value_text(app, &json!({"state": "ok", unit: value})),
        // Nothing beside the name says what kind of number it is.
        None => return Some(tr!("measure.kept_parameter", name = name, step = after)),
    };
    if shown.is_some_and(|(_, now)| (now - value).abs() > 1e-9 * now.abs().max(1.0)) {
        return Some(tr!("measure.kept_parameter_then", name = name, step = after, value = &there));
    }
    chosen.then(|| tr!("measure.kept_parameter", name = name, step = after))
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

/// The value of an item that a kept one is; `None` for a distance and a volume.
fn reading_of(value: &str) -> Option<Reading> {
    Some(match value {
        "diameter" => Reading::Diameter,
        "radius" => Reading::Radius,
        "length" => Reading::Length,
        "angle" => Reading::Angle,
        "area" => Reading::Area,
        _ => return None,
    })
}

/// How a measured row is drawn in the view: as Measure draws the same value (#44972). `None` for
/// one that could not be measured, and for one that has no place on the model: a volume, a mass, an
/// inertia.
fn drawing_of(session: &Session, row: &Value) -> Option<MeasureDrawing> {
    if row["state"] != "ok" {
        return None;
    }
    let end = |key: &str| crate::dialogs::vec3_of(&row[key]);
    if let (Some(from), Some(to)) = (end("from"), end("to")) {
        return Some(MeasureDrawing::Span { from, to });
    }
    if matches!(row["value"].as_str(), Some("center_of_mass" | "center_of_volume")) {
        let at = row["parts"].as_array()?.iter().map(|part| part["value"].clone()).collect();
        return Some(MeasureDrawing::Point { at: crate::dialogs::vec3_of(&at)? });
    }
    session.measure_drawing(&measured_items(row), reading_of(row["value"].as_str()?)?)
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

/// The callout the button went down on last. egui names it as dragged only once it has moved.
#[derive(Clone, Copy, Default)]
struct PressedCallout(Option<egui::Id>);

/// Keep the pointer captured until release. A repeated Escape belongs to the
/// same drag, and release in the very frame of Escape must not save a move.
pub(crate) fn cancel_drag(ctx: &egui::Context) -> bool {
    let pressed = || {
        let PressedCallout(id) = ctx.data(|d| d.get_temp(egui::Id::NULL))?;
        id.filter(|id| ctx.read_response(*id).is_some_and(|r| r.is_pointer_button_down_on()))
    };
    let Some(id) = ctx.dragged_id().or_else(|| ctx.drag_stopped_id()).or_else(pressed) else { return false };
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
fn place_label(ui: &egui::Ui, id: egui::Id, travel: Rect, rect: &mut Rect) -> Option<[f32; 2]> {
    let r = crate::motion::handle(ui, *rect, id, egui::Sense::click_and_drag());
    if r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    // Global shortcuts run before this panel, even on the first frame of a drag.
    if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.data_mut(|d| {
            d.insert_temp(id, CalloutDrag::Pressed);
            d.insert_temp(egui::Id::NULL, PressedCallout(Some(id)));
        });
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

/// Whether a label shown in this view of `window` lies at `p`: what is under it is not what the
/// pointer means.
pub(crate) fn label_at(app: &SolveApp, window: egui::ViewportId, p: Pos2) -> bool {
    let view = (window, app.viewport.tile);
    visible(app) && app.kept_measurements.places.iter().any(|((of, tile, _), rect)| (*of, *tile) == view && rect.contains(p))
}

/// Each kept measurement shown is drawn as what it measures, its label beside it as in Measure
/// (#44972). One without a drawing (being measured, gone, a volume) keeps its label alone: where
/// it was, or in a column beside the part. Placed labels stay in the same part of the view when it
/// is resized. Moving the camera only projects the current points again, never touching the
/// measurement worker.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    if !visible(app) {
        return;
    }
    let view = proj.rect.intersect(painter.clip_rect());
    let content = crate::shell::content_rect(app, view).shrink(6.0);
    // Labels stay where they can be read and grabbed: beside the ribbon, the panels and the navigator.
    let bounds = crate::shell::label_space(app, view).shrink(6.0);
    let bounds = if bounds.is_positive() { bounds } else { content };
    if !bounds.is_positive() {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let model = measured_design(&app.session);
    let measured = current(app);
    // Every drawing first: no line runs over a label.
    let mut labels = Vec::new();
    let shown = app.session.doc.measurements.get(..MAX_MEASUREMENTS).unwrap_or(&app.session.doc.measurements);
    // A repeated id has no reading of its own, as in the lists.
    for Record { kept, unique, .. } in records(shown, measured).into_iter().filter(|r| r.kept.show_callout) {
        let row = measured.and_then(|m| m.rows.as_ref().ok()?.get(&kept.id)).filter(|_| unique);
        let sign = match reading_of(&kept.value) {
            Some(Reading::Diameter) => DIAMETER_SIGN,
            Some(Reading::Radius) => "R",
            _ => "",
        };
        let reading = match (measured, row) {
            (_, Some(row)) => signed_text(app, row, sign),
            (None, _) => tr!("measure.kept_updating").to_owned(),
            _ => tr!("measure.kept_unmeasured").to_owned(),
        };
        let text = tr!("measure.kept_callout", name = &kept.name, value = &reading);
        let wrap = crate::viewport::NOTE_WRAP_WIDTH.min((bounds.width() - 12.0).max(1.0));
        let galley = painter.layout(text, egui::FontId::proportional(t.font_small), t.text, wrap);
        let size = galley.size() + vec2(12.0, 8.0);
        let drawing = measured.and_then(|m| m.drawings.get(&kept.id)?.as_ref()).filter(|_| unique);
        let place = drawing.and_then(|drawing| measure_drawing::paint(painter, proj, drawing, size)).filter(|place| content.contains(place.at));
        labels.push((kept, row, galley, size, place));
    }
    let mut corner = bounds.lerp_inside([0.82, 0.12]);
    let mut width = 0.0_f32;
    let mut moved = None;
    let mut taken: Vec<Rect> = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Measure { labels, .. }) => labels.places().collect(),
        _ => Vec::new(),
    };
    // The command's window, and Properties, whose Keep shows a label while it is open.
    let windows: Vec<_> = app.viewport.dialog_rect.into_iter().chain(crate::design_properties::window_rect(app, ui.ctx())).collect();
    let travel_of = |size: egui::Vec2| Rect::from_min_max(bounds.min, (bounds.max - size).max(bounds.min));
    let saved = |kept: &KeptMeasurement, size| Some(Rect::from_min_size(travel_of(size).lerp_inside(kept.callout_position?), size));
    // The ones with a place of their own come first, wherever they are in the list.
    taken.extend(labels.iter().filter_map(|(kept, _, _, size, _)| saved(kept, *size)));
    let clear = |rect: Rect, taken: &[Rect]| {
        let rect = Rect::from_min_size(travel_of(rect.size()).clamp(rect.min), rect.size());
        // Under the open window rather than over another label where both cannot be.
        let place = |windows| crate::viewport_layout::clear_place(rect, bounds, windows, taken, 4.0);
        place(&windows).or_else(|| place(&[])).unwrap_or(rect)
    };
    let view = (ui.ctx().viewport_id(), app.viewport.tile);
    let mut places = HashMap::new();
    // Painted last: no line to a value runs over another label.
    let mut callouts = Vec::new();
    for (kept, row, galley, size, place) in labels {
        let travel = travel_of(size);
        let mut rect = saved(kept, size).unwrap_or_else(|| {
            let own = match (&place, measured, app.kept_measurements.places.get(&(view.0, view.1, kept.id))) {
                (Some(place), ..) => clear(place.beside, &taken),
                (None, None, Some(before)) => Rect::from_min_size(travel.clamp(before.min), size),
                _ => {
                    let mut slot = egui::Align2::RIGHT_TOP.anchor_size(corner, size);
                    if slot.bottom() > bounds.bottom() {
                        corner = egui::pos2(corner.x - width - 6.0, bounds.top());
                        slot = egui::Align2::RIGHT_TOP.anchor_size(corner, size);
                        width = 0.0;
                    }
                    width = width.max(slot.width());
                    corner = slot.right_bottom() + vec2(0.0, 4.0);
                    clear(slot, &taken)
                }
            };
            // Its own place stays reserved while it is dragged, so no other label jumps there.
            taken.push(own);
            own
        });
        let id = egui::Id::unique(("kept_callout", &model, app.viewport.tile, kept.id));
        if let Some(position) = place_label(ui, id, travel, &mut rect) {
            moved = Some((kept.id, position));
        }
        places.insert((view.0, view.1, kept.id), rect);
        crate::scenario::publish_target(&format!("measure:callout:{}", kept.id), rect);
        let outline = egui::Stroke::new(1.0, t.accent);
        let leader = match &place {
            Some(place) => {
                if place.leads || rect.min != place.beside.min {
                    painter.line_segment([place.at, rect.clamp(place.at)], egui::Stroke::new(1.0, t.manipulator));
                }
                None
            }
            None => row.and_then(|r| anchor(r, proj)).map(|at| [at, rect.clamp(at)]),
        };
        callouts.push((rect, galley, outline, leader));
    }
    for (rect, galley, outline, leader) in callouts {
        crate::viewport::draw_callout(painter, rect, galley, (t.panel, t.text), outline, leader);
    }
    app.kept_measurements.places.retain(|(of, tile, _), _| (*of, *tile) != view);
    app.kept_measurements.places.extend(places);
    if let Some((id, position)) = moved {
        if let Err(e) = change(app, "measurement.callout", json!({"measurement": id, "visible": true, "position": position})) {
            app.set_localized_status(e, true);
        }
        ui.ctx().request_repaint();
    }
}

/// One line of the list. `row`: the measurement measured in the design as it is now, once it is.
fn readout(app: &SolveApp, record: &Record<'_, '_>, chosen: bool) -> Readout {
    let kept = record.kept;
    let state = record.row.and_then(|row| row["state"].as_str());
    // Several numbers go under the name: beside it they would leave it no room.
    let several = record.row.filter(|row| row["parts"].is_array()).map(|row| value_text(app, row));
    Readout {
        key: format!("kept_{}", kept.id),
        name: kept.name.clone(),
        value: if several.is_some() { String::new() } else { record.value(app) },
        selected: record.unique.then_some(chosen),
        flagged: state == Some("lost"),
        action: record.unique.then(|| ReadoutAction {
            key: "delete",
            label: tr!("ui.delete").to_owned(),
            icon: Some("close"),
            help: tr!("measure.kept_delete", name = &kept.name),
            enabled: true,
        }),
        note: {
            // One that is not there now can still have been there at its step, and expressions read
            // it: said beside why it is lost.
            let why = record.note();
            let reads = |row: &&Value| why.is_none() || row["parameter"]["value"].is_number() || row["parameter"]["values"].is_array();
            let read = record.row.filter(reads).and_then(|row| parameter_note(app, row, chosen));
            let about = record.row.and_then(|row| about_note(app, row));
            let notes: Vec<String> = [several, about, why, read].into_iter().flatten().collect();
            (!notes.is_empty()).then(|| notes.join("\n"))
        },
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
            "component" => {
                let path: Vec<u64> = item["occurrence"].as_array()?.iter().filter_map(Value::as_u64).collect();
                (!path.is_empty()).then_some(Sel::Occurrence { path })
            }
            _ => None,
        }
    };
    row["items"].as_array().into_iter().flatten().filter_map(found).collect()
}

/// How many picks give `value`.
fn wanted(value: &str) -> std::ops::RangeInclusive<usize> {
    match value {
        "distance" | "center_distance" | "max_distance" => 2..=2,
        "angle" | "second_moments_of_area" => 1..=2,
        _ => 1..=1,
    }
}

/// A saved measurement is picked by id, never by its name, its position or its geometry.
fn picked(app: &SolveApp) -> Option<ObjectId> {
    let (session, id) = app.tree.picked_measurement?;
    (session == app.session.uid && crate::browser::no_other_selection(app) && unique(app, id)).then_some(id)
}

fn select(app: &mut SolveApp, id: ObjectId) {
    crate::browser::clear_for_row_pick(app);
    app.tree.picked_measurement = Some((app.session.uid, id));
}

const FOLDER: &str = "measurements";

/// F2 and Delete apply to a visible Browser pick, never to a tool's inputs.
pub(crate) fn editable(app: &SolveApp) -> Option<ObjectId> {
    picked(app).filter(|_| {
        app.dialog.is_none()
            && app.tool.is_none()
            && !crate::drawing_workspace::active(app)
            && !app.tree.search.on()
            && crate::browser::fold_open(app, FOLDER, false)
    })
}

pub(crate) fn delete_picked(app: &mut SolveApp) -> bool {
    let Some(id) = editable(app) else { return false };
    delete(app, id);
    true
}

/// A row menu can be opened on a different measurement from the one selected.
pub(crate) fn delete(app: &mut SolveApp, id: ObjectId) {
    if unique(app, id)
        && let Err(e) = change(app, "measurement.delete", json!({"measurement":id}))
    {
        app.set_localized_status(e, true);
    }
}

/// Open the existing name and Pick again controls, including when Kept was folded.
pub(crate) fn edit(app: &mut SolveApp, id: ObjectId) {
    if app.dialog.as_ref().is_some_and(|d| !matches!(d.kind, Kind::Measure { .. })) || !unique(app, id) {
        return;
    }
    select(app, id);
    if app.dialog.is_none() {
        app.start("inspect.measure");
    }
    if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Measure { .. })) {
        d.collapsed = false;
        d.kept_measurements.chosen = None;
    }
}

fn quantity(value: &str) -> &str {
    match value {
        "distance" => tr!("ui.distance"),
        "center_distance" => tr!("measure.center_distance"),
        "max_distance" => tr!("measure.farthest_distance"),
        "diameter" => tr!("ui.diameter"),
        "radius" => tr!("ui.radius"),
        "angle" => tr!("ui.angle"),
        "length" => tr!("ui.length"),
        "area" | "surface_area" => tr!("Area"),
        "volume" => tr!("Volume"),
        "mass" => tr!("Mass"),
        "center_of_mass" => tr!("Center of mass"),
        "center_of_volume" => tr!("ui.properties.center_of_volume"),
        "inertia" => tr!("ui.properties.inertia"),
        "principal_moments" => tr!("ui.properties.principal_moments"),
        "radii_of_gyration" => tr!("measure.radii_of_gyration"),
        "second_moments_of_area" => tr!("measure.area_moments"),
        _ => value,
    }
}

/// One folder for the design, including measurements of different placements of a part.
/// Keep it folded until requested so opening a design alone never starts a measurement.
pub(crate) fn browser_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    depth: usize,
) -> Option<(egui::Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, Status, class, is_open, node_row, toggle};
    let doc = app.session.doc.clone();
    if doc.measurements.is_empty() {
        return None;
    }
    let key = FOLDER;
    let open = is_open(app, key, false);
    // The folder's eye is its own: each measurement keeps its eye while the folder hides them all.
    let folder_shown = !app.session.folder_hidden(MEASUREMENTS_FOLDER);
    let hit = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: Some(folder_shown),
            handle: Some(key),
            icon: "folder",
            label: tr!("browser.measurements"),
            dim: !folder_shown,
            ..Default::default()
        },
    );
    if hit.fold || hit.clicked {
        toggle(app, key, false);
    }
    if hit.eye {
        crate::browser::toggle_folder(app, MEASUREMENTS_FOLDER);
    }
    if !is_open(app, key, false) {
        return None;
    }
    if measure_listed(app) {
        rows.ui().ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
    let selected = picked(app);
    let mut menu = None;
    let mut click = None;
    let mut eye = None;
    let measured = current(app);
    for record in records(&doc.measurements, measured) {
        let kept = record.kept;
        let key = format!("measurement:{}", kept.id);
        let value = record.value(app);
        let why = record.note().or_else(|| measured?.rows.as_ref().err().cloned());
        let tip = why.map(|warning| crate::ui_kit::StatusTip { head: kept.name.clone(), warning: Some(warning), ..Default::default() });
        let hit = node_row(
            rows,
            Spec { key: &key, item: record.unique, class: class::MEASUREMENT, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: record.unique.then_some(kept.show_callout),
                icon: "measure",
                label: &kept.name,
                name: true,
                handle: Some(&key),
                secondary: &value,
                subtitle: quantity(&kept.value),
                selected: selected == Some(kept.id),
                status: tip.as_ref().map(|_| Status::Warning),
                status_tip: tip.as_ref(),
                dim: !record.unique || !folder_shown || !kept.show_callout,
                ..Default::default()
            },
        );
        if !record.unique {
            continue;
        }
        if hit.eye {
            eye = Some(kept.id);
        }
        if hit.clicked {
            click = Some((kept.id, hit.double, hit.keyed));
        }
        if let Some(pos) = hit.secondary {
            menu = Some((pos, crate::context_menu::Target::Measurement { id: kept.id }));
        }
    }
    if let Some(id) = eye {
        toggle_shown(app, id);
        rows.ui().ctx().request_repaint();
    }
    if let Some((id, double, keyed)) = click
        && app.dialog.as_ref().is_none_or(|d| matches!(d.kind, Kind::Measure { .. }))
    {
        if double {
            edit(app, id);
        } else if selected == Some(id) && !keyed {
            app.tree.picked_measurement = None;
        } else {
            select(app, id);
        }
        rows.ui().ctx().request_repaint();
    }
    if update_light(app) {
        rows.ui().ctx().request_repaint();
    }
    menu
}

/// The design's kept measurements under the results: a click picks one and lights what it
/// measures, and the one picked can be renamed and picked again.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let count = app.session.doc.measurements.len();
    let mut draft = std::mem::take(&mut d.kept_measurements);
    let picks: Vec<Sel> = d.inputs.first().map(|input| input.items.clone()).unwrap_or_default();
    let selected = picked(app);
    let reveal = selected != draft.chosen.as_ref().map(|c| c.id);
    if reveal {
        draft.chosen = app.session.doc.measurements.iter().find(|m| Some(m.id) == selected).map(|m| Chosen::new(m, &picks));
        draft.error.clear();
    } else if draft.chosen.as_ref().is_some_and(|c| !c.picking && c.beside != picks) {
        draft.chosen = None;
        app.tree.picked_measurement = None;
    }
    let title = tr!("measure.kept_title", count = &count.to_string());
    let open = if reveal && selected.is_some() {
        host.show([Field::section("measure_kept", &title, true, Vec::new()).reveal(true)]);
        true
    } else {
        count > 0 && host.expanded("measure_kept", &title, true)
    };
    if open {
        list(app, d, host, &mut draft, &picks);
    }
    if update_light(app) {
        host.request_repaint();
    }
    if !draft.error.is_empty() {
        host.show([Field::content("measure_kept_error", Content::Error(&draft.error))]);
    }
    d.kept_measurements = draft;
}

fn list(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody, draft: &mut Draft, picks: &[Sel]) {
    if measure_listed(app) {
        host.request_frame_after(std::time::Duration::from_millis(30));
    }
    let measured = current(app);
    let known = measured.and_then(|m| m.rows.as_ref().ok());
    let picked = draft.chosen.as_ref().map(|c| c.id);
    let design = app.session.doc.clone();
    let records = records(&design.measurements, measured);
    let readouts = records.iter().map(|record| readout(app, record, picked == Some(record.kept.id))).collect();
    let chosen_row = records.iter().find(|r| r.unique && picked == Some(r.kept.id)).map(|r| (r.kept, r.row.cloned()));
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
    if let Some(e) = measured.and_then(|m| m.rows.as_ref().err()) {
        host.show([Field::content("measure_kept_failed", Content::Error(e))]);
    }

    let can_copy = known.is_some_and(|rows| rows.len() == design.measurements.len());
    let mut copy = false;
    host.show([Field::action("measure_kept_copy", tr!("measure.kept_copy"), can_copy, &mut copy).target("measure:kept_copy")]);
    let target = |i: usize| records.get(i).filter(|r| r.unique).map(|r| r.kept.id);
    let acted = acted.and_then(target);
    let clicked = clicked.and_then(target);

    if copy && let Some(text) = table(app) {
        crate::edit_clipboard::leave_text(app, text);
        app.set_localized_status(tr!("measure.kept_copied").to_owned(), false);
    }
    if let Some((kept, row)) = chosen_row {
        chosen_rows(app, d, host, draft, picks, kept, row.as_ref());
    }

    if let Some(id) = acted {
        draft.error.clear();
        if let Err(e) = change(app, "measurement.delete", json!({"measurement": id})) {
            draft.error = e;
        }
        host.request_repaint();
    } else if let Some(kept) = clicked.and_then(|id| design.measurements.iter().find(|m| m.id == id)) {
        draft.error.clear();
        let again = picked == Some(kept.id);
        if again {
            app.tree.picked_measurement = None;
            draft.chosen = None;
        } else {
            select(app, kept.id);
            draft.chosen = Some(Chosen::new(kept, picks));
        }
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
        let body = kept.items.iter().any(|item| matches!(item.kind.as_str(), "body" | "component"));
        let mut name = chosen.name.take().unwrap_or_else(|| kept.name.clone());
        let (mut rename, mut again) = (false, false);
        let enter = host.show([Field::text("measure_kept_name", solidcraft_ui_text::tr_label("Name"), &mut name, "").target("measure:kept_name")]);
        let renames = name.trim() != kept.name && KeptMeasurement::name_is_valid(name.trim());
        if body {
            host.show([Field::content("measure_kept_body", Content::Note(tr!("measure.kept_whole_body")))]);
        }
        let mut toggle = false;
        let label = if kept.show_callout { tr!("measure.kept_hide") } else { tr!("measure.kept_show") };
        host.show([Field::action("measure_kept_callout", label, true, &mut toggle).target("measure:kept_callout")]);
        if toggle {
            draft.error =
                change(app, "measurement.callout", json!({"measurement": kept.id, "visible": !kept.show_callout})).err().unwrap_or_default();
            chosen.name = (name != kept.name).then_some(name);
            // The buttons below are left out of this frame: they are brought into view again.
            chosen.shown = None;
            host.request_repaint();
            return;
        }
        let buttons = vec![
            ("measure:kept_rename", tr!("measure.kept_rename"), renames, &mut rename),
            ("measure:kept_pick_again", tr!("measure.kept_pick_again"), !body, &mut again),
        ];
        host.show_in_view([Field::control("measure_kept_actions", Control::Actions { buttons })], &mut chosen.shown);
        if (rename || enter) && renames {
            act = Some(json!({"measurement": kept.id, "name": name.trim()}));
        }
        chosen.name = (name != kept.name).then_some(name);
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
                } else {
                    chosen.name = None;
                }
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

#[cfg(test)]
pub(crate) fn runs(h: &crate::scenario::Harness) -> usize {
    h.app.kept_measurements.runs
}

/// How the kept measurement `id` is drawn in the view.
#[cfg(test)]
pub(crate) fn drawing(h: &crate::scenario::Harness, id: ObjectId) -> Option<MeasureDrawing> {
    current(&h.app)?.drawings.get(&id).cloned()?
}
