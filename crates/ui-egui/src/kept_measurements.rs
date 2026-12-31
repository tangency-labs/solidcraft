//! Kept measurements in the Measure window (#39287): the Keep button on its results, and the list
//! of what the design keeps (from Properties too, #44982), measured in the design as it is now.
//!
//! The design saves what is measured, never the number, so the list measures again after every
//! change: `measurement.list` on a copy of the session, beside the window's thread, and only while
//! the list is open. Until its answer is in, a row says it is updating and never shows the number
//! it had before. Every action is a `measurement.*` command, so undo takes it back like any other.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use serde::Deserialize as _;
use serde_json::{Value, json};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::joints::PlacedPose;
use solidcraft_engine::doc::measurements::KeptMeasurement;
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

/// Keep a value of Properties, and say in the status line under which name, or why not. Whether it
/// is kept.
pub(crate) fn keep_value(app: &mut SolveApp, params: Value) -> bool {
    match change(app, "measurement.add", params) {
        Ok(row) => {
            let name = row["name"].as_str().unwrap_or_default();
            app.set_localized_status(tr!("measure.keep_done", name = name), false);
            true
        }
        Err(e) => {
            app.set_status(e, true);
            false
        }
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
/// numbers in hand stay good and only its own row is new. Not so where one the design uses in
/// expressions is picked again: what uses it is built anew.
fn change(app: &mut SolveApp, command: &str, params: Value) -> Result<Value, String> {
    let rebuilds = !params["items"].is_null() && command == "measurement.edit" && !app.session.doc.measured_in_use().is_empty();
    let before = Design::shown(&app.session);
    let reply = app.run(command, params).map_err(|e| crate::friendly_error(command, &e))?;
    let now = Design::shown(&app.session);
    if let Some(Measured { design, rows: Ok(rows) }) = &mut app.kept_measurements.measured
        && *design == before
        && !rebuilds
    {
        if let Some(id) = id_of(&reply) {
            rows.insert(id, reply.clone());
        }
        *design = now;
    }
    Ok(reply)
}

/// What the view lights in place of the window's picks: the faces, edges and bodies of the
/// measurement picked in the list. `None`: none is picked.
pub(crate) fn lit(app: &SolveApp) -> Option<&[Sel]> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Measure { .. }))?;
    d.kept_measurements.chosen.as_ref().filter(|chosen| !chosen.picking)?;
    Some(&app.kept_measurements.lit)
}

/// Each frame: a measuring nobody waits for any more stops, as Measure was closed.
pub(crate) fn tick(app: &mut SolveApp) {
    if app.kept_measurements.job.is_some() && !app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Measure { .. }) && !d.collapsed) {
        app.kept_measurements.job = None;
    }
}

/// Take a measuring that is in, and measure the design as it is now unless that is done or
/// running. Whether the numbers for it are still to come.
fn measure(app: &mut SolveApp) -> bool {
    let now = Design::shown(&app.session);
    let kept = &mut app.kept_measurements;
    if let Some(job) = &kept.job {
        match job.reply.try_recv() {
            Err(TryRecvError::Empty) => {
                // One measuring at a time: the next one starts once this one has stopped.
                if job.design != now {
                    job.progress.cancel();
                }
                return true;
            }
            reply => {
                // One that was stopped says nothing, even where an undo brought its design back.
                if job.design == now && !job.progress.is_cancelled() {
                    let rows = match reply {
                        Ok(reply) => reply.map(by_id),
                        Err(_) => Err(tr!("measure.kept_failed").to_owned()),
                    };
                    kept.measured = Some(Measured { design: now.clone(), rows });
                }
            }
        }
        kept.job = None;
    }
    if kept.measured.as_ref().is_some_and(|m| m.design == now) {
        return false;
    }
    // A change still computing: the design it gives is the one to measure.
    if app.deferred.is_none() {
        start(app, now);
    }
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
            .or_else(|| number("deg").map(|v| format!("{v:.3}°")))
            .or_else(|| number("g").map(|v| crate::prefs::show_mass(app, v)))
            .or_else(|| number("g_mm2").map(|v| inertia_text(app, v))),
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

/// One line of the list. `row`: the measurement measured in the design as it is now, once it is.
fn readout(app: &SolveApp, kept: &KeptMeasurement, row: Option<&Value>, chosen: bool) -> Readout {
    let state = row.and_then(|row| row["state"].as_str());
    // Several numbers go under the name: beside it they would leave it no room.
    let several = row.and_then(|row| {
        let numbers = parts_text(app, row)?;
        Some(if row["exact"].as_bool() == Some(false) { tr!("measure.kept_about", value = &numbers) } else { numbers })
    });
    Readout {
        key: format!("kept_{}", kept.id),
        name: kept.name.clone(),
        value: match row {
            None => tr!("measure.kept_updating").to_owned(),
            Some(_) if several.is_some() => String::new(),
            Some(row) => value_text(app, row),
        },
        selected: Some(chosen),
        flagged: state == Some("lost"),
        action: Some(ReadoutAction {
            key: "delete",
            label: tr!("ui.delete").to_owned(),
            icon: Some("close"),
            help: tr!("measure.kept_delete", name = &kept.name),
            enabled: true,
        }),
        note: row.and_then(|row| {
            let why = row["why"].as_str().map(crate::i18n::tr_diagnostic);
            // One that is not there now can still have been there at its step.
            let notes = [several, about_note(app, row), why.or_else(|| parameter_note(app, row, chosen))];
            let notes: Vec<String> = notes.into_iter().flatten().collect();
            (!notes.is_empty()).then(|| notes.join("\n"))
        }),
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

/// The design's kept measurements under the results: a click picks one and lights what it
/// measures, and the one picked can be renamed and picked again.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let count = app.session.doc.measurements.len();
    let mut draft = std::mem::take(&mut d.kept_measurements);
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
        app.kept_measurements.job = None;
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
    let now = Design::shown(&app.session);
    let measured = app.kept_measurements.measured.as_ref().filter(|m| m.design == now);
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
    let items = next.and_then(shown).map(measured_items).unwrap_or_default();
    let lit: Vec<Sel> = items.iter().flat_map(|sel| crate::viewport::grouped_selection(&app.session, sel)).collect();
    if app.kept_measurements.lit != lit {
        app.kept_measurements.lit = lit;
        // The view was painted before the list.
        host.request_repaint();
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
        let body = kept.items.iter().any(|item| matches!(item.kind.as_str(), "body" | "component"));
        let name = chosen.name.trim();
        let renames = name != kept.name && KeptMeasurement::name_is_valid(name);
        let (mut rename, mut again) = (false, false);
        let enter =
            host.show([Field::text("measure_kept_name", solidcraft_ui_text::tr_label("Name"), &mut chosen.name, "").target("measure:kept_name")]);
        if body {
            host.show([Field::content("measure_kept_body", Content::Note(tr!("measure.kept_whole_body")))]);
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
