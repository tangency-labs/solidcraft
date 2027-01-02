//! Quick measurement (#7000): what the selection measures, in the view's bottom right corner above
//! History, so a simple size needs no Measure tool. One item gives the Measure tool's rows (an
//! edge's length, ⌀ and R for a round one, a face's area and perimeter, a point's position, a
//! body's volume); two give their distance and angle, two edges or sketch curves their total length
//! as well (#6560); several edges or several faces their count and total length or area. A whole
//! circle picked as the pieces of its rim is one edge.
//! Computed off the window thread from a copy of the session ([`Session::measure_items`]) whenever
//! the selection or the design changes, one at a time: the one before is told to stop first. Nothing
//! shows while it computes, or for a selection with nothing to measure. A click copies the readout;
//! on two items' distance it also opens or closes their X, Y and Z distances (#24308), the Measure
//! tool's ΔX, ΔY and ΔZ, drawn in the view as the Measure tool draws them.

use crate::ui_kit::BackingTooltipExt as _;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::progress::{self, Progress};
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_ui_text::tr_by_id;

use crate::SolveApp;

/// Items summed into a total, at most.
const MAX_SUMMED: usize = 200;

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
    done: std::sync::mpsc::Receiver<Option<Value>>,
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
    pub(crate) fn lines(&self, app: &SolveApp) -> Vec<(String, String)> {
        let Some(r) = &self.result else { return Vec::new() };
        let mut rows = lines(app, r);
        if self.details
            && let Some((a, b)) = ends(r)
        {
            for (label, value) in crate::dialogs::AXIS_OFFSETS.into_iter().zip(crate::dialogs::axis_offsets(a, b)) {
                rows.push((label.to_string(), crate::prefs::show_mm(app, value, 1)));
            }
        }
        rows
    }

    /// The measurement whose X, Y and Z distances are open, for the view to draw them.
    pub(crate) fn details(&self) -> Option<&Value> {
        self.result.as_ref().filter(|r| self.details && ends(r).is_some())
    }
}

/// The two ends of a measured pair's distance, as the Measure tool shows it first; none for one
/// item or a total.
fn ends(r: &Value) -> Option<(solidcraft_kernel::api::Vec3, solidcraft_kernel::api::Vec3)> {
    if r["items"].as_array().is_none_or(|items| items.len() != 2) {
        return None;
    }
    crate::dialogs::shown_distance(r, None).map(|(_, _, a, b)| (a, b))
}

/// Is the readout wanted at all: the preference, a design shown, no Measure tool saying the same.
fn wanted(app: &SolveApp) -> bool {
    app.preferences.quick_measure
        && !app.home.open
        && !crate::render_workspace::active(app)
        && !app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Measure { .. }))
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

/// Each frame: start measuring a selection that changed, take a measurement that is in.
pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let selection: Vec<Sel> = app.session.selection.iter().filter(|s| measurable(s)).cloned().collect();
    if !wanted(app) || selection.is_empty() || selection.len() != app.session.selection.len() {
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
                app.quick_measure.result = result;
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
        let _ = tx.send(progress::watch(watching, || measure(&session, &selection)));
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        solidcraft_engine::kernel::kernel_thread("quick measure").spawn(measure).ok()?;
    }
    #[cfg(target_arch = "wasm32")]
    measure();
    Some(Job { done, progress })
}

/// One or two items as the Measure tool measures them; more, their count and total length (edges
/// and sketch curves) or area (faces and sketch regions). Two edges or sketch curves also give
/// their total length, beside their distance and angle (#6560), and edges that make a closed flat
/// loop the area inside (#37717). A whole circle picked as the
/// pieces of its rim is one edge: alone it measures as that circle, among others it counts once.
/// `None`: nothing to show.
fn measure(session: &solidcraft_engine::Session, selection: &[Sel]) -> Option<Value> {
    let lengths = length_selection(selection);
    if selection.len() <= 2 {
        if selection.len() == 2 && lengths {
            let edges = distinct_edges(session, selection)?;
            if let [(only, _)] = edges.as_slice() {
                // Both halves of one circle's rim: the circle itself.
                let r = session.measure_items(std::slice::from_ref(*only));
                return r.get("error").is_none().then_some(r);
            }
            let mut r = session.measure_items(selection);
            if r.get("error").is_some() {
                return None;
            }
            r["edges"] = json!(edges.len());
            r["edges_length_mm"] = json!(edges.iter().map(|(_, length)| length).sum::<f64>());
            return Some(r);
        }
        let r = session.measure_items(selection);
        return r.get("error").is_none().then_some(r);
    }
    let areas = selection.iter().all(|s| matches!(s, Sel::Face { .. } | Sel::CutFace { .. } | Sel::Profile { .. }));
    if !(lengths || areas) || selection.len() > MAX_SUMMED {
        return None;
    }
    if lengths {
        let mut r = length_total(session, selection)?;
        // Edges that close a flat loop: the area inside too (#37717).
        if let Some(enclosed) = session.measure_items(selection).get("enclosed") {
            r["enclosed"] = enclosed.clone();
        }
        return Some(r);
    }
    let mut total = 0.0;
    for sel in selection {
        if progress::cancelled() {
            return None;
        }
        let r = session.measure_items(std::slice::from_ref(sel));
        total += r.get("items").and_then(|items| items.get(0))?["area_mm2"].as_f64()?;
    }
    Some(json!({"count": selection.len(), "total_area_mm2": total}))
}

pub(crate) fn length_selection(selection: &[Sel]) -> bool {
    selection.iter().all(|s| matches!(s, Sel::Edge { .. } | Sel::CutEdge { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }))
}

/// Shared with Measure: a curve (including a spline) need only be measurable on its own.
/// A missing length invalidates the whole sum.
pub(crate) fn length_total(session: &solidcraft_engine::Session, selection: &[Sel]) -> Option<Value> {
    let edges = distinct_edges(session, selection)?;
    let total = edges.iter().map(|(_, length)| length).sum::<f64>();
    total.is_finite().then(|| json!({"count": edges.len(), "total_length_mm": total}))
}

/// The selected edges and sketch curves with their lengths, a whole circle once however many
/// pieces of its rim were picked (a rim can be several kernel edges, and each piece measures as
/// the whole circle). Two picks are the
/// same circle when they are whole circles of one body with the same centre, axis and radius, as
/// the engine measures them: exact geometry, not the display mesh.
fn distinct_edges<'a>(session: &solidcraft_engine::Session, selection: &'a [Sel]) -> Option<Vec<(&'a Sel, f64)>> {
    let mut circles: Vec<(Option<&str>, [f64; 3], [f64; 3], f64)> = Vec::new();
    let mut edges = Vec::new();
    for sel in selection {
        if progress::cancelled() {
            return None;
        }
        let r = session.measure_items(std::slice::from_ref(sel));
        let it = r.get("items").and_then(|items| items.get(0))?;
        let length = it["length_mm"].as_f64().or_else(|| it["circumference"].as_f64()).or_else(|| it["arc_length"].as_f64())?;
        if let (Some(_), Some(center), Some(axis), Some(radius)) =
            (it["circumference"].as_f64(), triple(&it["center"]), triple(&it["axis"]), it["radius"].as_f64())
        {
            let body = match sel {
                Sel::Edge { body, .. } | Sel::CutEdge { body, .. } => Some(body.as_str()),
                _ => None,
            };
            let near = 1e-6 * (1.0 + radius.abs());
            let same = |(b, c, a, r): &(Option<&str>, [f64; 3], [f64; 3], f64)| {
                *b == body
                    && (r - radius).abs() < near
                    && (0..3).all(|i| (c[i] - center[i]).abs() < near)
                    && (a[0] * axis[0] + a[1] * axis[1] + a[2] * axis[2]).abs() > 1.0 - 1e-9
            };
            // Only a model edge's rim is split by the kernel; a sketch circle is one curve already.
            if body.is_some() && circles.iter().any(same) {
                continue;
            }
            circles.push((body, center, axis, radius));
        }
        edges.push((sel, length));
    }
    Some(edges)
}

/// A point or direction as the engine writes it: three numbers, as a list or as `x`, `y`, `z`.
fn triple(v: &Value) -> Option<[f64; 3]> {
    match v {
        Value::Array(a) if a.len() == 3 => Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?]),
        Value::Object(o) => Some([o.get("x")?.as_f64()?, o.get("y")?.as_f64()?, o.get("z")?.as_f64()?]),
        _ => None,
    }
}

/// One measured item's rows, each "label  value": ⌀, R and the length of a round one (its
/// circumference, or an arc's length and angle), a slot's sizes, a straight edge's length, a face's
/// area and perimeter, a point's position, a closed body's volume. The Measure tool lists the same.
pub(crate) fn item_lines(app: &SolveApp, it: &Value) -> Vec<String> {
    item_lines_with_units(app, it, false)
}

/// Measure can add a second unit to each dimensional item value.
pub(crate) fn item_lines_with_units(app: &SolveApp, it: &Value, dual: bool) -> Vec<String> {
    item_values(app, it, dual).into_iter().map(|(line, _)| line).collect()
}

/// The rows of [`item_lines_with_units`], each with the `value` of `measurement.add` that keeps it
/// (`None`: no kept measurement measures it, such as a perimeter or a position).
pub(crate) fn item_values(app: &SolveApp, it: &Value, dual: bool) -> Vec<(String, Option<&'static str>)> {
    let mm = |v: &Value| v.as_f64().map(|x| crate::prefs::show_measure(app, x, 1, dual)).unwrap_or_default();
    let component = |v: &Value| v.as_f64().map(|x| crate::prefs::show_mm(app, x, 1)).unwrap_or_default();
    let mut lines = Vec::new();
    // A round edge's length is its circumference or its arc length; a round face has no length.
    let length = it.get("length_mm").map(|_| "length");
    if it.get("diameter").is_some() {
        lines.push((format!("{DIAMETER_SIGN}  {}", mm(&it["diameter"])), Some("diameter")));
        lines.push((format!("R  {}", mm(&it["radius"])), Some("radius")));
        if it.get("circumference").is_some() {
            lines.push((format!("{}  {}", tr!("Circumference"), mm(&it["circumference"])), length));
        } else if let Some(a) = it["angle_deg"].as_f64() {
            lines.push((format!("{}  {}", tr!("Arc length"), mm(&it["arc_length"])), length));
            lines.push((format!("{}  {a:.2}°", solidcraft_ui_text::tr_label("Angle")), Some("angle")));
        }
    } else if let Some(radius) = it.get("radius") {
        lines.push((format!("R  {}", mm(radius)), Some("radius")));
    }
    if let Some(sl) = it.get("slot") {
        lines.push((format!("{}  {}", tr!("Slot width"), mm(&sl["width"])), None));
        lines.push((format!("{}  {}", tr!("Centre to centre"), mm(&sl["center_distance"])), None));
        lines.push((format!("{}  {}", tr!("Overall length"), mm(&sl["overall_length"])), None));
    }
    let round = it.get("diameter").is_some();
    match it["type"].as_str() {
        Some("edge" | "sketch_curve") if !round => lines.push((format!("{}  {}", tr!("Length"), mm(&it["length_mm"])), Some("length"))),
        Some("face" | "profile") => {
            let area = crate::prefs::show_measure(app, it["area_mm2"].as_f64().unwrap_or(0.0), 2, dual);
            lines.push((format!("{}  {area}", tr_by_id("Area")), Some("area")));
            for (id, key) in [
                ("measure.perimeter", "perimeter_mm"),
                ("measure.perimeter_outer", "outer_perimeter_mm"),
                ("measure.perimeter_inner", "inner_perimeter_mm"),
            ] {
                if it.get(key).is_some() {
                    lines.push((format!("{}  {}", tr_by_id(id), mm(&it[key])), None));
                }
            }
        }
        Some("vertex" | "sketch_point" | "point") => {
            let p = &it["position"];
            lines.push((format!("{}  {}, {}, {}", tr!("measure.at"), mm(&p[0]), mm(&p[1]), mm(&p[2])), None));
        }
        Some("plane") => {
            let p = &it["point"];
            lines.push((format!("{}  {}, {}, {}", tr!("measure.at"), mm(&p[0]), mm(&p[1]), mm(&p[2])), None));
            let n = &it["normal"];
            lines.push((format!("Normal  {}, {}, {}", component(&n[0]), component(&n[1]), component(&n[2])), None));
        }
        Some("axis") => {
            let p = &it["origin"];
            lines.push((format!("{}  {}, {}, {}", tr!("measure.at"), mm(&p[0]), mm(&p[1]), mm(&p[2])), None));
            let d = &it["direction"];
            lines.push((format!("Direction  {}, {}, {}", component(&d[0]), component(&d[1]), component(&d[2])), None));
        }
        // An open surface has no volume, so nothing to list.
        Some("body") => {
            if let Some(volume) = it["volume_mm3"].as_f64() {
                lines.push((format!("{}  {}", tr_by_id("Volume"), crate::prefs::show_measure(app, volume, 3, dual)), Some("volume")));
            }
        }
        _ => {}
    }
    lines
}

/// The label of a pair's centre distance: from a straight edge to a circle's centre, or
/// centre to centre.
pub(crate) fn centre_distance_label(r: &Value) -> &'static str {
    let is_circle = |item: &Value| item.get("round").and_then(Value::as_str) == Some("circle");
    let is_line = |item: &Value| matches!(item.get("type").and_then(Value::as_str), Some("edge" | "sketch_curve")) && item.get("round").is_none();
    match r["items"].as_array().map(Vec::as_slice) {
        Some([a, b]) if (is_circle(a) && is_line(b)) || (is_circle(b) && is_line(a)) => tr!("measure.line_to_centre"),
        _ => tr!("Centre to centre"),
    }
}

/// Says that a pair's closest distance is approximate, and why, as the measurement gives it
/// (`closest_exact`, `closest_note`); none for an exact one.
pub(crate) fn approximate_note(r: &Value) -> Option<String> {
    if r["closest_exact"].as_bool() != Some(false) {
        return None;
    }
    let note = r["closest_note"].as_str().unwrap_or_default();
    // The note starts with "approximate" itself.
    let reason = note.strip_prefix("approximate").unwrap_or(note).trim_start_matches([',', ':', ' ']);
    Some(if reason.is_empty() { tr!("measure.closest_approximate").to_string() } else { tr!("measure.closest_approximate_why", reason = reason) })
}

/// The readout's rows for a measurement.
fn lines(app: &SolveApp, r: &Value) -> Vec<(String, String)> {
    let split = |line: String| match line.split_once("  ") {
        Some((label, value)) => (label.to_string(), value.to_string()),
        None => (String::new(), line),
    };
    let enclosed = r["enclosed"]["area_mm2"].as_f64().map(|a| (tr!("measure.enclosed_area").to_string(), crate::prefs::show_mm(app, a, 2)));
    if let Some(n) = r["count"].as_u64() {
        let n = n.to_string();
        return match (r["total_length_mm"].as_f64(), r["total_area_mm2"].as_f64()) {
            (Some(l), _) => std::iter::once((tr!("measure.quick_edges", count = &n), crate::prefs::show_mm(app, l, 1))).chain(enclosed).collect(),
            (_, Some(a)) => vec![(tr!("measure.quick_faces", count = &n), crate::prefs::show_mm(app, a, 2))],
            _ => Vec::new(),
        };
    }
    let items = r["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    if let [one] = items {
        return item_lines(app, one).into_iter().map(split).collect();
    }
    let mut rows = Vec::new();
    // Two edges or sketch curves: their total length first, as several edges show theirs.
    if let (Some(n), Some(l)) = (r["edges"].as_u64(), r["edges_length_mm"].as_f64()) {
        rows.push((tr!("measure.quick_edges", count = &n.to_string()), crate::prefs::show_mm(app, l, 1)));
    }
    rows.extend(enclosed);
    if let Some(d) = r["center_distance"].as_f64() {
        rows.push((centre_distance_label(r).to_string(), crate::prefs::show_mm(app, d, 1)));
    }
    if let Some(d) = r["distance_mm"].as_f64() {
        let about = if approximate_note(r).is_some() { "≈ " } else { "" };
        rows.push((solidcraft_ui_text::tr_label("Distance").to_string(), format!("{about}{}", crate::prefs::show_mm(app, d, 1))));
    }
    if let Some(a) = r["angle_deg"].as_f64() {
        rows.push((solidcraft_ui_text::tr_label("Angle").to_string(), format!("{a:.2}°")));
    }
    rows
}

/// The readout in the bottom right corner of the view, above History, kept clear of `taken` (the
/// panels and cards over the view, the navigation bar): left of one standing along the right edge,
/// above any other. Returns where it is.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, view: egui::Rect, taken: &[egui::Rect]) -> Option<egui::Rect> {
    let rows = app.quick_measure.lines(app);
    if rows.is_empty() || !view.is_finite() || !view.is_positive() {
        return None;
    }
    let t = solidcraft_theme::Tokens::get();
    let painter = ui.painter().clone();
    let font = egui::FontId::proportional(t.font_label);
    let pad = egui::vec2(t.space_8, t.space_4);
    let gap = t.space_8;
    // The X, Y and Z rows in the colours of their paths in the view.
    let axes = [t.axis_x, t.axis_y, t.axis_z];
    let label_color = |label: &str| {
        crate::dialogs::AXIS_OFFSETS
            .iter()
            .position(|axis| *axis == label)
            .and_then(|i| axes.get(i))
            .map_or(t.text_dim, |c| c.lerp_to_gamma(t.text, 0.25))
    };
    let galleys: Vec<_> = rows
        .iter()
        .map(|(label, value)| {
            let color = label_color(label);
            (painter.layout_no_wrap(label.clone(), font.clone(), color), painter.layout_no_wrap(value.clone(), font.clone(), t.text))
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
    let pair = app.quick_measure.result.as_ref().and_then(ends).is_some();
    let tip = if pair { tr!("measure.quick_copy_xyz") } else { tr!("measure.quick_copy") };
    let note = app.quick_measure.result.as_ref().and_then(approximate_note);
    let tip = note.map_or_else(|| tip.to_string(), |note| format!("{note}\n{tip}"));
    let response = ui.interact(r, egui::Id::unique("sc_quick_measure"), egui::Sense::click()).backing_on_hover_text(tip);
    crate::scenario::publish_rect("measure:quick", r);
    painter.rect_filled(r, t.radius_sm, if response.hovered() { t.hover } else { t.overlay });
    painter.rect_stroke(r, t.radius_sm, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    for (i, (label, value)) in galleys.into_iter().enumerate() {
        let y = r.top() + pad.y + row_h * i as f32;
        painter.galley(egui::pos2(r.left() + pad.x, y), label, t.text_dim);
        painter.galley(egui::pos2(r.right() - pad.x - value.size().x, y), value, t.text);
    }
    if response.clicked() {
        if pair {
            app.quick_measure.details = !app.quick_measure.details;
            app.quick_measure.labels = Default::default();
        }
        let text = app
            .quick_measure
            .lines(app)
            .iter()
            .map(|(label, value)| if label.is_empty() { value.clone() } else { format!("{label} {value}") })
            .collect::<Vec<_>>()
            .join("\n");
        ui.ctx().copy_text(text);
        app.set_status(tr!("measure.quick_copied"), false);
    }
    Some(r)
}

/// Stands a measurement that never ends by itself in for the one that computes: its signal, and
/// what ends it.
#[cfg(test)]
pub(crate) fn hold(app: &mut SolveApp) -> (std::sync::Arc<Progress>, std::sync::mpsc::Sender<Option<Value>>) {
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
    progress::watch(progress, || measure(&session, selection))
}

#[cfg(test)]
pub(crate) fn computes(app: &SolveApp) -> bool {
    app.quick_measure.job.is_some()
}
