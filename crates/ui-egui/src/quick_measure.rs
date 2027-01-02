//! Quick measurement (#7000): what the selection measures, in the view's bottom right corner above
//! History, so a simple size needs no Measure tool. It shows a few of the rows the Measure panel has
//! for the same picks ([`measurement_rows::quick`]): one item's size; two items' distance and angle,
//! two edges' or sketch curves' total length as well (#6560); how several holes are spaced; several other
//! edges' or faces' count and total length or area; the area inside edges that make a closed flat loop
//! (#37717). A whole body, which the panel doesn't pick, gives its volume or its distance.
//! Computed off the window thread from a copy of the session ([`measurement_rows::measure`]) whenever
//! the selection or the design changes, one at a time: the one before is told to stop first. Nothing
//! shows while it computes, or for a selection with nothing to measure. With the Measure tool open it shows what the panel measured, and asks for a pick
//! while there is none. A click copies the readout; on the distance between two points or centres it
//! copies their X, Y and Z distances and opens or closes them (#24308), the Measure tool's ΔX, ΔY and
//! ΔZ, drawn in the view as the Measure tool draws them.

use std::borrow::Cow;

use crate::dialogs::{Dialog, Kind};
use crate::ui_kit::BackingTooltipExt as _;
use serde_json::Value;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::progress::{self, Progress};

use crate::SolveApp;
use crate::measured::Measured;
use crate::measurement_rows::{self, AXIS_OFFSETS, Row};

/// What a selection and design were measured as, and the measurement once it is in.
#[derive(Default)]
pub struct QuickMeasure {
    /// The selection and design the measurement is for.
    key: Option<Key>,
    job: Option<Job>,
    /// The measurement before, told to stop and not ended yet: the next one waits for it.
    ending: Option<Job>,
    result: Option<Value>,
    /// The X, Y and Z distances are open (a click on the readout of a distance opens them).
    details: bool,
    /// Where the open X, Y and Z labels in the view were dragged, as the Measure tool's are.
    pub(crate) labels: crate::canvas::MeasureLabels,
}

/// A measurement on its thread. Dropped, it is told to stop.
struct Job {
    done: std::sync::mpsc::Receiver<Value>,
    progress: std::sync::Arc<Progress>,
}

impl Job {
    /// Has its thread ended, whatever it measured?
    fn ended(&self) -> bool {
        !matches!(self.done.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    selection: Vec<Sel>,
    document_id: String,
    doc: usize,
    model_revision: u64,
    /// The section and where it cuts the parts, for a selection that holds a cut face.
    cuts: Option<crate::cut_face::CutBy>,
}

impl QuickMeasure {
    /// Forget the measurement, and tell one that still computes to stop.
    fn clear(&mut self) {
        let ending = self.job.take().or_else(|| self.ending.take()).filter(|job| !job.ended());
        if let Some(job) = &ending {
            job.progress.cancel();
        }
        *self = QuickMeasure { ending, ..QuickMeasure::default() };
    }

    /// The readout as shown: each line a label and its value.
    #[cfg(test)]
    pub(crate) fn lines(&self, app: &SolveApp) -> Vec<(String, String)> {
        self.rows(app).into_iter().map(|(label, value)| (label, value.shown)).collect()
    }

    /// The readout's lines: each a label and its value.
    fn rows(&self, app: &SolveApp) -> Vec<(String, Measured)> {
        self.measured(app).map(|r| rows(app, &r, self.details)).unwrap_or_default()
    }

    /// The measurement on show: the open Measure tool's, else the selection's.
    fn measured<'a>(&'a self, app: &'a SolveApp) -> Option<Cow<'a, Value>> {
        if !wanted(app) {
            return None;
        }
        match measure_tool(app) {
            Some(tool) => in_panel(tool),
            None => self.result.as_ref().map(Cow::Borrowed),
        }
    }

    /// The measurement whose X, Y and Z distances are open, for the view to draw them.
    pub(crate) fn details(&self) -> Option<&Value> {
        self.result.as_ref().filter(|r| self.details && has_offsets(r))
    }
}

/// Does the measurement have X, Y and Z distances to open: one between two definite points?
fn has_offsets(r: &Value) -> bool {
    measurement_rows::quick(r, true).iter().any(Row::is_offset)
}

/// Is the readout wanted at all: the preference, and a design shown.
fn wanted(app: &SolveApp) -> bool {
    app.preferences.quick_measure && !app.home.open && !crate::render_workspace::active(app)
}

/// The open Measure tool.
fn measure_tool(app: &SolveApp) -> Option<&Dialog> {
    app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Measure { .. }))
}

/// What the Measure tool's panel shows the rows of: its Loop area mode leaves out how round edges are
/// spaced.
fn in_panel(tool: &Dialog) -> Option<Cow<'_, Value>> {
    let Kind::Measure { result: Some(result), enclosed, .. } = &tool.kind else { return None };
    let mut result = Cow::Borrowed(result);
    if *enclosed
        && result["spacing"].is_object()
        && let Some(r) = result.to_mut().as_object_mut()
    {
        r.remove("spacing");
    }
    Some(result)
}

/// Is the Measure tool waiting for its first pick?
fn nothing_picked(app: &SolveApp) -> bool {
    measure_tool(app).is_some_and(|tool| tool.inputs.first().is_none_or(|input| input.items.is_empty()))
}

/// Can `sel` be measured here? A sketch's curves, points and regions are, open or only shown, and
/// so are origin and construction planes, axes and points, which the Measure tool measures too: a
/// point and a plane give the distance square to the plane. A whole body, picked in the Browser or
/// the view, gives its volume alone and its distance to another item.
fn measurable(sel: &Sel) -> bool {
    matches!(
        sel,
        Sel::Edge { .. }
            | Sel::Face { .. }
            | Sel::CutFace { .. }
            | Sel::CutEdge { .. }
            | Sel::CutVertex { .. }
            | Sel::Vertex { .. }
            | Sel::SketchCurve { .. }
            | Sel::SketchPoint { .. }
            | Sel::ExternalSketchCurve { .. }
            | Sel::ExternalSketchPoint { .. }
            | Sel::Profile { .. }
            | Sel::Plane { .. }
            | Sel::Axis { .. }
            | Sel::ConstructionPoint { .. }
            | Sel::Body { .. }
    )
}

/// Each frame: start measuring a selection that changed, take a measurement that is in. The Measure tool
/// measures its own picks.
pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let selection: Vec<Sel> = app.session.selection.iter().filter(|s| measurable(s)).cloned().collect();
    if !wanted(app) || measure_tool(app).is_some() || selection.is_empty() || selection.len() != app.session.selection.len() {
        app.quick_measure.clear();
        return;
    }
    let key = Key {
        cuts: crate::cut_face::cut_by(&app.session, &selection),
        selection,
        document_id: app.session.document_id.clone(),
        doc: std::sync::Arc::as_ptr(&app.session.doc) as usize,
        model_revision: app.session.model_revision(),
    };
    if app.quick_measure.key.as_ref() != Some(&key) {
        // A cut face is measured once the view has found it ([`crate::cut_face::poll`]): while a
        // preview moves its part, not every frame starts a cut of its own.
        let found = !crate::cut_face::awaited(app, &key.selection);
        app.quick_measure.clear();
        if app.quick_measure.ending.is_some() {
            // Asked again next frame, for what is selected then.
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        } else if found {
            app.quick_measure.job = start(app, &key);
            app.quick_measure.key = Some(key);
        }
    }
    if let Some(job) = &app.quick_measure.job {
        match job.done.try_recv() {
            Ok(result) => {
                app.quick_measure.result = Some(result);
                app.quick_measure.job = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(30)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => app.quick_measure.job = None,
        }
    }
}

/// Measure the selection of `key` on a copy of the session, off the window thread.
fn start(app: &SolveApp, key: &Key) -> Option<Job> {
    let mut session = app.session.scratch();
    // A cut face is measured where the section on show cuts, on the parts where they show.
    if key.cuts.is_some() {
        session.cut_as(&app.session);
        session.pending_poses.clone_from(&app.session.pending_poses);
        session.drag_preview.clone_from(&app.session.drag_preview);
    }
    let selection = key.selection.clone();
    let (tx, done) = std::sync::mpsc::channel();
    let progress = std::sync::Arc::new(Progress::default());
    let watching = progress.clone();
    let measure = move || {
        let _ = tx.send(progress::watch(watching, || measurement_rows::measure(&session, &selection)));
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        solidcraft_engine::kernel::kernel_thread("quick measure").spawn(measure).ok()?;
    }
    #[cfg(target_arch = "wasm32")]
    measure();
    Some(Job { done, progress })
}

/// Edges and sketch curves alone, whose lengths add up.
pub(crate) fn length_selection(selection: &[Sel]) -> bool {
    selection.iter().all(|s| matches!(s, Sel::Edge { .. } | Sel::CutEdge { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }))
}

/// The readout's rows for a measurement: the few of the Measure panel's that [`measurement_rows::quick`]
/// picks out, with the X, Y and Z distances when they are open (`offsets`).
fn rows(app: &SolveApp, r: &Value, offsets: bool) -> Vec<(String, Measured)> {
    let approximate = measurement_rows::approximate_note(r).is_some();
    let shown = |row: Row| {
        let value = row.value.measured(app);
        let least = matches!(row.key, "distance" | "distance_mm");
        (row.name, if approximate && least { value.with(|text| format!("≈ {text}")) } else { value })
    };
    measurement_rows::quick(r, offsets).into_iter().map(shown).collect()
}

/// The text a click on the readout copies: a line for each row, with its value in full.
fn copied(rows: &[(String, Measured)]) -> String {
    rows.iter().map(|(label, value)| format!("{label} {}", value.copied).trim_end().to_owned()).collect::<Vec<_>>().join("\n")
}

/// The readout in the bottom right corner of the view, above History, kept clear of `taken` (the
/// panels and cards over the view, the navigation bar): left of one standing along the right edge,
/// above any other. Returns where it is.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, view: egui::Rect, taken: &[egui::Rect]) -> Option<egui::Rect> {
    let mut rows = app.quick_measure.rows(app);
    // Ticked in the panel before anything is picked, the readout still comes up where it will be.
    let waiting = wanted(app) && nothing_picked(app);
    if waiting {
        rows = vec![(tr!("measure.quick_nothing").to_owned(), Measured::default())];
    }
    if rows.is_empty() || !view.is_finite() || !view.is_positive() {
        return None;
    }
    let t = solidcraft_theme::Tokens::get();
    let painter = ui.painter().clone();
    let font = egui::FontId::proportional(t.font_label);
    let pad = egui::vec2(t.space_8, t.space_4);
    let gap = if waiting { 0.0 } else { t.space_8 };
    // The X, Y and Z rows in the colours of their paths in the view.
    let axes = [t.axis_x, t.axis_y, t.axis_z];
    let label_color = |label: &str| {
        AXIS_OFFSETS.iter().position(|axis| *axis == label).and_then(|i| axes.get(i)).map_or(t.text_dim, |c| c.lerp_to_gamma(t.text, 0.25))
    };
    let galleys: Vec<_> = rows
        .iter()
        .map(|(label, value)| {
            let color = label_color(label);
            (painter.layout_no_wrap(label.clone(), font.clone(), color), painter.layout_no_wrap(value.shown.clone(), font.clone(), t.text))
        })
        .collect();
    let label_w = galleys.iter().map(|(l, _)| l.size().x).fold(0.0, f32::max);
    let value_w = galleys.iter().map(|(_, v)| v.size().x).fold(0.0, f32::max);
    let row_h = galleys.iter().map(|(l, v)| l.size().y.max(v.size().y)).fold(0.0, f32::max);
    let size = egui::vec2(pad.x * 2.0 + label_w + gap + value_w, pad.y * 2.0 + row_h * galleys.len() as f32);
    let mut r = egui::Rect::from_min_size(view.right_bottom() - size - egui::vec2(t.space_8, t.space_8), size);
    // Each step clears one rectangle, so this ends after at most two moves per one.
    for _ in 0..=2 * taken.len() {
        let Some(o) = taken.iter().find(|o| o.expand(t.space_4).intersects(r)) else { break };
        r = if o.height() > view.height() * 0.5 {
            r.translate(egui::vec2(o.left() - t.space_8 - r.right(), 0.0))
        } else {
            r.translate(egui::vec2(0.0, o.top() - t.space_8 - r.bottom()))
        };
    }
    if !view.contains_rect(r) {
        return None;
    }
    // The Measure tool draws the X, Y and Z distances itself.
    let pair = measure_tool(app).is_none() && app.quick_measure.result.as_ref().is_some_and(has_offsets);
    // With X, Y and Z distances a click copies them as well, whether it opens or closes them, so that the
    // tooltip always has every value on show and all that the click copies.
    let all = if pair { app.quick_measure.measured(app).map(|r| self::rows(app, &r, true)) } else { None };
    let text = copied(all.as_ref().unwrap_or(&rows));
    let response = ui.interact(r, egui::Id::unique("sc_quick_measure"), egui::Sense::click());
    let response = if waiting {
        response
    } else {
        let tip = if pair { tr!("measure.quick_copy_xyz") } else { tr!("measure.quick_copy") };
        let note = app.quick_measure.measured(app).and_then(|r| measurement_rows::approximate_note(&r));
        response.backing_on_hover_text(note.into_iter().chain([text.clone(), tip.to_string()]).collect::<Vec<_>>().join("\n"))
    };
    crate::scenario::publish_rect("measure:quick", r);
    painter.rect_filled(r, t.radius_sm, if response.hovered() && !waiting { t.hover } else { t.overlay });
    painter.rect_stroke(r, t.radius_sm, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    for (i, (label, value)) in galleys.into_iter().enumerate() {
        let y = r.top() + pad.y + row_h * i as f32;
        painter.galley(egui::pos2(r.left() + pad.x, y), label, t.text_dim);
        painter.galley(egui::pos2(r.right() - pad.x - value.size().x, y), value, t.text);
    }
    if response.clicked() && !waiting {
        if pair {
            app.quick_measure.details = !app.quick_measure.details;
            app.quick_measure.labels = Default::default();
        }
        ui.ctx().copy_text(text);
        app.set_status(tr!("measure.quick_copied"), false);
    }
    Some(r)
}

/// Stands a measurement that never ends by itself in for the one that computes: its signal, and
/// what ends it.
#[cfg(test)]
pub(crate) fn hold(app: &mut SolveApp) -> (std::sync::Arc<Progress>, std::sync::mpsc::Sender<Value>) {
    let (tx, done) = std::sync::mpsc::channel();
    let progress = std::sync::Arc::new(Progress::default());
    app.quick_measure.result = None;
    app.quick_measure.job = Some(Job { done, progress: progress.clone() });
    (progress, tx)
}

/// What `selection` measures on the calling thread, watched by `progress`.
#[cfg(test)]
pub(crate) fn measured(app: &SolveApp, selection: &[Sel], progress: std::sync::Arc<Progress>) -> Option<Value> {
    let session = app.session.scratch();
    Some(progress::watch(progress, || measurement_rows::measure(&session, selection)))
}

#[cfg(test)]
pub(crate) fn computes(app: &SolveApp) -> bool {
    app.quick_measure.job.is_some()
}
