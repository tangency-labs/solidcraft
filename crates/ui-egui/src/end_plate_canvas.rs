//! The Endplate Connector editor's sketches of the plate: a preview in its dialog, fitted to its
//! place, with only the plate's width, height and hole size; and the editing sketch in the Edit
//! Plate window beside it. Both draw the member's section projected onto the end face
//! (construction look), the plate with its edge and hole chamfers, its holes and slots, and the
//! other plate's outline dashed and its holes dotted. The window's adds the centrelines and the
//! dimensions ([`dims`]), each click-to-edit; the plate, its edges and its holes drag (snapped,
//! [`Snap`]), the Hole tool places holes, R turns every slot, F switches plate, Delete removes the
//! selected hole. Moving the plate moves the other plate and the holes with it; a Hole Edge Limit
//! above 0 keeps the holes that far from its edges. Its pan and zoom go through
//! `navigation::handle`.
//!
//! A drag changes a copy of the parameters, drawn as it goes; the dialog's parameters change
//! once, when the drag ends, as for a typed dimension, a new hole or a deleted one: the preview
//! runs once per finished edit, not per mouse move, and each finished edit is one Undo step.
use crate::{
    SolveApp,
    dialogs::Kind,
    dialogs_end_plate::{EndPlate, set_field},
    ui_kit::{BackingTooltipExt as _, Button, StatusTone, button, segmented, status_line},
};
use egui::{Color32, CursorIcon, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr;
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_theme::Tokens;
use solidcraft_viewport::Camera;

pub(crate) use crate::end_plate_geom::vertical;
pub use crate::end_plate_geom::{Dim, Vals, apply_dim, dims};
use crate::end_plate_geom::{
    Grid, Hole, Snap, add_hole, centre_plate, clamp_hole, driven, ghost_dims, hole_size, holes, inset, mirror_holes, nearest_clear, no_room, outline,
    plain, plate, plate_key, put_all, resize, section, shift, slot_ends, slot_outline, snap_hole, stayed, stopped,
};

/// How near a plate edge counts as on it, points.
const EDGE_TOL: f32 = 6.0;
/// How far the fitted sketch leaves room for dimensions, points.
const OFF: f32 = 22.0;
/// The keys the Edit Plate window's sketch takes while the pointer is over it.
const KEYS: [Key; 6] = [Key::R, Key::F, Key::H, Key::S, Key::Delete, Key::Backspace];

/// Where plate millimetres land on screen: `scale` points a mm, `pan` the plate origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub pan: Vec2,
}

impl View {
    pub fn screen(&self, p: [f64; 2]) -> Pos2 {
        pos2(self.pan.x + p[0] as f32 * self.scale, self.pan.y - p[1] as f32 * self.scale)
    }

    pub fn plate(&self, at: Pos2) -> [f64; 2] {
        [f64::from((at.x - self.pan.x) / self.scale), f64::from((self.pan.y - at.y) / self.scale)]
    }

    fn of(cam: &Camera, rect: Rect) -> View {
        let scale = (f64::from(rect.height().max(1.0)) / (2.0 * cam.half_height().max(1e-9))) as f32;
        View { scale, pan: rect.center().to_vec2() + vec2(-cam.target.x as f32 * scale, cam.target.y as f32 * scale) }
    }
}

/// A plate edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    X0,
    X1,
    Y0,
    Y1,
}

/// What a point on the sketch is on.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Hole(usize),
    Edge(Side),
    /// Inside the plate, away from its holes and edges.
    Plate,
    Dim(&'static str),
}

/// A drag under way: what it holds, the parameters as dragged so far and where it started (mm).
#[derive(Clone, Debug)]
struct Drag {
    hit: Hit,
    work: Value,
    grab: [f64; 2],
}

/// The Edit Plate window's sketch: its camera, drag, typed dimension and where it was drawn.
#[derive(Clone, Debug, Default)]
struct Sketch {
    /// The camera, for the shared navigation; none until the sketch is fitted.
    cam: Option<Camera>,
    /// Its own navigation drag, apart from the model view's (boxed: it would make the dialog
    /// state much larger than the other dialogs').
    nav: Box<crate::navigation::ViewDrag>,
    drag: Option<Drag>,
    /// The dimension being typed: its key, its hole (a hole's), its text and whether its box has
    /// had the keyboard.
    edit: Option<(&'static str, Option<usize>, String, bool)>,
    /// Where the sketch was drawn last frame, as far as it was visible.
    rect: Option<Rect>,
}

/// The sketches' state in the dialog; none of it is saved with the type.
#[derive(Clone, Debug, Default)]
pub struct Canvas {
    /// The Edit Plate window's sketch.
    big: Sketch,
    /// Where the dialog's preview was drawn last frame.
    preview: Option<Rect>,
    /// The Edit Plate window is open, and where it was drawn.
    pub window: bool,
    pub(crate) window_rect: Option<Rect>,
    /// How high the window's caption, summary and edge profile were last frame, with the gap
    /// above them: the sketch takes the rest of the window's height.
    below: Option<f32>,
    /// The selected hole.
    sel: Option<usize>,
    /// The Hole tool is on (else Select).
    hole_tool: bool,
    /// The Snap switch: the grid drags and new holes snap to, for the dialog's life.
    snap: Grid,
    /// The slot direction new holes take while the type has none: what Slot Direction shows.
    pub vertical: bool,
    /// Keys taken for the sketches before the app's shortcuts saw them.
    keys: Vec<Key>,
    /// Why the last edit was refused, or what a button found.
    note: Option<String>,
    /// The parameters and plate before each finished sketch edit, for Undo; and after each one
    /// taken back, for Redo.
    undo: Vec<(Value, bool)>,
    redo: Vec<(Value, bool)>,
    /// The parameters and plate the last sketch edit (or step back) left. Anything else changed
    /// since (a value typed in a field) stops the sketch's Undo, so it never throws that away,
    /// and the next sketch edit starts the list again.
    last: Option<(Value, bool)>,
    /// Make EP-n…: the type and the ends that go to a new type once OK has applied this one
    /// ([`split_due`]); and OK, still to be asked for.
    split: Option<(u64, Vec<u64>)>,
    split_ok: bool,
}

/// At most this many sketch edits go back.
const KEPT: usize = 64;

/// Whether the Edit Plate window shows the Mating Surface (else the plate edited).
pub(crate) fn mating_view(k: &EndPlate) -> bool {
    k.mating
}

/// The kind of mating face shown: its place in the inspect reply's `mating` (the dialog's
/// Showing row reads the same).
pub(crate) fn shown_kind(k: &EndPlate) -> usize {
    k.mating_kind
}

fn set_shown_kind(k: &mut EndPlate, kind: usize) {
    k.mating_kind = kind;
}

/// What the sketch draws the Mating Surface over before the preview has found its faces: no face,
/// the end plate dashed all the same.
static NO_FACES: Value = Value::Null;

/// One kind of mating face, as the strip shows it: its label, its ends' numbers and how many
/// conflicts the plate and holes have there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MatingFace {
    pub label: String,
    pub ends: Vec<u64>,
    pub conflicts: usize,
}

/// The kinds of mating face in an inspect reply, most ends first as the engine orders them.
pub(crate) fn mating_faces(inspect: Option<&Value>) -> Vec<MatingFace> {
    let kinds = inspect.and_then(|i| i.get("mating")).and_then(Value::as_array).into_iter().flatten();
    kinds
        .map(|m| MatingFace {
            label: m["label"].as_str().unwrap_or("").to_string(),
            ends: m["ends"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect(),
            conflicts: m["conflicts"].as_u64().map_or(0, |c| usize::try_from(c).unwrap_or(usize::MAX)),
        })
        .collect()
}

/// A chip's text: `UC 203×203×46 flange ×2  3`, the last its conflicts, or ✓ for none.
pub(crate) fn chip_text(f: &MatingFace) -> String {
    let state = if f.conflicts > 0 { f.conflicts.to_string() } else { crate::ui_kit::CheckStatus::Ok.text_marker().into() };
    format!("{} ×{}  {state}", f.label, f.ends.len())
}

/// The chip's text with its count picked out: red conflicts, an accent ✓.
fn chip_job(f: &MatingFace, t: &Tokens) -> egui::text::LayoutJob {
    let text = chip_text(f);
    let split = text.rfind("  ").unwrap_or(text.len());
    let font = FontId::proportional(t.font_label);
    let mut job = egui::text::LayoutJob::default();
    job.append(text.get(..split).unwrap_or(""), 0.0, egui::TextFormat::simple(font.clone(), t.form_ink));
    let ink = if f.conflicts > 0 { t.error } else { t.accent };
    job.append(text.get(split..).unwrap_or(""), 0.0, egui::TextFormat::simple(font, ink));
    job
}

/// Make `next` for the ends of kind `kind`, when that face has conflicts: its ends and the button's
/// label. None on a face without conflicts, or when every end of the type is on it (the type
/// would keep none).
pub(crate) fn split_offer(inspect: &Value, kind: usize, next: &str) -> Option<(Vec<u64>, String)> {
    let faces = mating_faces(Some(inspect));
    let f = faces.get(kind).filter(|f| f.conflicts > 0 && !f.ends.is_empty())?;
    let all = inspect["ends"].as_array().map_or(0, Vec::len).max(faces.iter().map(|f| f.ends.len()).sum());
    if f.ends.len() >= all {
        return None;
    }
    let label = match f.ends.len() {
        1 => tr!("ui.end_plate.make_type_one", mark = next).to_string(),
        n => tr!("ui.end_plate.make_type_other", mark = next, n = &n.to_string()).to_string(),
    };
    Some((f.ends.clone(), label))
}

/// The mark a split's new type takes: the lowest `EP-n` neither a type of `doc` nor this one
/// (`own`, the mark a new type takes on OK) has.
fn next_type_mark(doc: &solidcraft_engine::doc::Document, own: &str) -> String {
    let taken = |m: &str| {
        m == own || doc.features.iter().any(|f| matches!(&f.kind, solidcraft_engine::doc::FeatureKind::FrameEndPlate { mark, .. } if mark == m))
    };
    (1u64..=10_000).map(|n| format!("EP-{n}")).find(|m| !taken(m)).unwrap_or_default()
}

/// The kind of mating face shown, as the last inspect reply has it.
fn shown_face(k: &EndPlate) -> Option<&Value> {
    let kinds = k.inspect.as_ref()?.get("mating")?.as_array()?;
    kinds.get(shown_kind(k).min(kinds.len().saturating_sub(1)))
}

/// The kind of mating face the window shows, while it shows the Mating Surface.
fn shown_answer(k: &EndPlate) -> Option<&Value> {
    mating_view(k).then(|| shown_face(k)).flatten()
}

/// The loops the End Plate and Face Plate sides draw of what the plate faces, in drawing order:
/// the faces beside the plate inspect found, then the mating face's over them while the Mating
/// Surface is ticked.
fn member_outline(k: &EndPlate) -> [Option<&Value>; 2] {
    if mating_view(k) {
        return [None, None];
    }
    let mating = crate::dialogs_end_plate::mating_on(&k.params).then(|| shown_face(k)).flatten().map(|kind| &kind["outline"]);
    [k.inspect.as_ref().and_then(|i| i.get("beside")), mating]
}

/// The Mating Surface's holes: radius, slot centre to centre, top and bottom chamfers (mm). Its
/// own ⌀, else the end plate's.
fn mating_hole(params: &Value, vals: &Vals) -> (f64, f64, f64, f64) {
    let end = hole_size(params, false, vals).0;
    let get = |key: &str| crate::end_plate_geom::num(params.pointer(&format!("/mating/{key}")), vals).filter(|v| *v >= 0.0);
    let r = get("hole").map_or(end, |d| d / 2.0);
    (r, get("slot").unwrap_or(0.0), get("hole_top").unwrap_or(0.0), get("hole_bottom").unwrap_or(0.0))
}

/// The point `t` of the way from `a` to `b`, as the kernel evaluates that line
/// ([`segment_point`](solidcraft_kernel::affine::segment_point)).
fn on_line(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    use solidcraft_kernel::api::{Seg2, Vec2};
    let p = solidcraft_kernel::affine::segment_point(&Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) }, t);
    [p.x, p.y]
}

fn point(v: &Value) -> Option<[f64; 2]> {
    let p = [v.get(0)?.as_f64()?, v.get(1)?.as_f64()?];
    p.iter().all(|c| c.is_finite() && c.abs() <= 1e6).then_some(p)
}

/// The most scan lines, and runs on one, the sketch draws (the engine's are far fewer).
const MAX_RUNS: usize = 256;

/// A kind's runs that aren't flat plate: their verdict and where they start and end (mm).
fn runs(kind: &Value) -> Vec<(&str, [f64; 2], [f64; 2])> {
    let mut out = Vec::new();
    for line in kind["lines"].as_array().into_iter().flatten().take(MAX_RUNS) {
        let (Some(a), Some(b)) = (point(&line["from"]), point(&line["to"])) else { continue };
        let at: Vec<(f64, &str)> = line["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_RUNS)
            .filter_map(|r| Some((r["at"].as_f64().filter(|f| f.is_finite())?.clamp(0.0, 1.0), r["verdict"].as_str()?)))
            .collect();
        for (j, &(from, verdict)) in at.iter().enumerate() {
            let to = at.get(j + 1).map_or(1.0, |r| r.0);
            if verdict != "flat" && to > from {
                out.push((verdict, on_line(a, b, from), on_line(a, b, to)));
            }
        }
    }
    out
}

/// How a verdict that isn't flat plate is drawn: its ink and its label. Off the member (or over
/// an opening in it) is quiet; what stops a hole or the plate is the error red.
fn verdict_look(verdict: &str, t: &Tokens) -> (Color32, Option<String>) {
    match verdict {
        "off" | "open" => (t.text_dim, Some(tr!("ui.end_plate.verdict_off").to_string())),
        "root_radius" => (t.error, Some(tr!("ui.end_plate.verdict_root_radius").to_string())),
        "corner_radius" => (t.error, Some(tr!("ui.end_plate.verdict_corner_radius").to_string())),
        "behind" => (t.error, Some(tr!("ui.end_plate.verdict_behind").to_string())),
        _ => (t.error, None),
    }
}

/// Whether the plate runs onto something that stops it sitting flat (as the checks count it).
fn plate_blocked(kind: &Value) -> bool {
    kind["plate"].as_array().into_iter().flatten().any(|v| matches!(v.as_str(), Some("root_radius" | "corner_radius" | "proud")))
}

/// Whether hole `i` is in conflict on `kind`: anything but clear or a shared bolt.
fn hole_conflict(kind: &Value, i: usize) -> bool {
    kind["holes"].get(i).and_then(|h| h["state"].as_str()).is_some_and(|s| !matches!(s, "clear" | "shared"))
}

/// The member's face under the plate: its loops in its own colour, the areas that aren't flat
/// plate hatched (the scan lines across them, each way) with the longest run of each kind
/// labelled, and what it is under the sketch.
fn paint_face(painter: &egui::Painter, rect: Rect, view: &View, kind: &Value, t: &Tokens) {
    if kind.is_null() {
        return;
    }
    let ink = t.end_plate_mating;
    paint_outline(painter, view, &kind["outline"], t);
    let mut labels: Vec<(String, f64, [f64; 2], Color32)> = Vec::new();
    for (verdict, a, b) in runs(kind) {
        let (line, label) = verdict_look(verdict, t);
        painter.line_segment([view.screen(a), view.screen(b)], Stroke::new(1.0, line.gamma_multiply(0.7)));
        let Some(label) = label else { continue };
        let long = solidcraft_kernel::planar::distance(a, b);
        match labels.iter_mut().find(|l| l.0 == label) {
            Some(l) if l.1 >= long => {}
            Some(l) => (l.1, l.2) = (long, on_line(a, b, 0.5)),
            None => labels.push((label, long, on_line(a, b, 0.5), line)),
        }
    }
    let micro = FontId::proportional(t.font_micro);
    for (label, _, at, line) in labels {
        let galley = painter.layout_no_wrap(label, micro.clone(), line);
        let at = view.screen(at) - galley.size() / 2.0;
        painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(2.0), 2.0, t.control_fill);
        painter.galley(at, galley, line);
    }
    let thick = kind["thickness"].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0);
    let what = format!("{} · {}", kind["label"].as_str().unwrap_or(""), tr!("ui.end_plate.profile_thick", t = &fmt(thick)));
    painter.text(rect.left_bottom() + vec2(8.0, -6.0), egui::Align2::LEFT_BOTTOM, what, FontId::proportional(t.font_small), ink);
}

/// Loops of a member's faces, in the mating face's colour.
fn paint_outline(painter: &egui::Painter, view: &View, loops: &Value, t: &Tokens) {
    for lp in loops.as_array().into_iter().flatten().take(MAX_RUNS) {
        // A loop longer than the cap is left out: cut short, its closing line would be no edge.
        let pts: Vec<Pos2> = lp.as_array().into_iter().flatten().take(4 * MAX_RUNS + 1).filter_map(point).map(|q| view.screen(q)).collect();
        if (2..=4 * MAX_RUNS).contains(&pts.len()) {
            painter.add(Shape::closed_line(pts, Stroke::new(2.0, t.end_plate_mating)));
        }
    }
}

/// Inspect's answer about the parts of the plates with nothing underneath, on the plates' own
/// sides (over the Mating Surface its own hatching shows).
fn unsupported(k: &EndPlate) -> Option<&Value> {
    k.inspect.as_ref().filter(|_| !mating_view(k))?.get("unsupported")
}

/// The unsupported parts of the face plate (`face`), else the end plate.
fn unsupported_parts(answer: Option<&Value>, face: bool) -> impl Iterator<Item = &Value> {
    let parts = answer.and_then(|u| u.get("parts")).and_then(Value::as_array).into_iter().flatten().take(MAX_RUNS);
    parts.filter(move |p| p["face"].as_bool() == Some(face))
}

/// A part of the plate with nothing underneath, hatched: red where no end has anything there,
/// faint where only some don't ([`unsupported_at`] names them).
fn paint_unsupported(painter: &egui::Painter, view: &View, part: &Value, t: &Tokens) {
    let everywhere = part["everywhere"].as_bool() == Some(true);
    let ink = t.error.gamma_multiply(if everywhere { 0.8 } else { 0.35 });
    for line in part["hatch"].as_array().into_iter().flatten().take(4 * MAX_RUNS) {
        if let (Some(a), Some(b)) = (point(&line[0]), point(&line[1])) {
            painter.line_segment([view.screen(a), view.screen(b)], Stroke::new(1.0, ink));
        }
    }
    for lp in part["outline"].as_array().into_iter().flatten().take(MAX_RUNS) {
        let pts: Vec<Pos2> = lp.as_array().into_iter().flatten().filter_map(point).map(|q| view.screen(q)).collect();
        painter.add(Shape::closed_line(pts, Stroke::new(1.0, ink)));
    }
}

/// `Unsupported at EP-1.1, EP-1.3`: the ends with nothing underneath at `at` (plate mm), where only
/// some have none.
fn unsupported_at(k: &EndPlate, at: [f64; 2]) -> Option<String> {
    use solidcraft_engine::geom::prelude::*;
    let mark = k.inspect.as_ref()?["mark"].as_str()?;
    let within = |part: &&Value| {
        let loops = part["outline"].as_array().into_iter().flatten().map(|lp| {
            let pts: Vec<_> = lp.as_array().into_iter().flatten().filter_map(point).map(|q| solidcraft_kernel::api::Vec2::new(q[0], q[1])).collect();
            solidcraft_kernel::api::Loop2::polygon(&pts)
        });
        let mut loops = loops.collect::<Vec<_>>().into_iter();
        loops.next().is_some_and(|outer| {
            solidcraft_kernel::api::Region2 { outer, holes: loops.collect() }.contains(solidcraft_kernel::api::Vec2::new(at[0], at[1]))
        })
    };
    let mut ends: Vec<u64> = unsupported_parts(unsupported(k), k.face)
        .filter(|p| p["everywhere"].as_bool() == Some(false))
        .filter(within)
        .flat_map(|p| p["ends"].as_array().into_iter().flatten().filter_map(Value::as_u64))
        .collect();
    ends.sort_unstable();
    ends.dedup();
    let names: Vec<String> = ends.iter().map(|n| format!("{mark}.{n}")).collect();
    (!names.is_empty()).then(|| tr!("ui.end_plate.unsupported_at", ends = &names.join(", ")).to_string())
}

/// Remove unsupported areas: greyed, saying why, while no end has anything underneath (one ticked
/// already can still be unticked).
fn trim_switch(app: &SolveApp, ui: &mut egui::Ui, k: &mut EndPlate) {
    let mut on = k.params["trim_unsupported"].as_bool() == Some(true);
    let can = k.inspect.as_ref().is_some_and(|i| i["unsupported"]["can_trim"].as_bool() == Some(true));
    let label = tr!(app, "ui.end_plate.trim_unsupported");
    // Asked for at its full width, so it goes to the next row rather than lose its words on this one.
    let t = Tokens::get();
    let text = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(t.font_label), t.text).size().x;
    let size = vec2((t.space_8 + t.space_14 + t.space_6 + text).ceil().min(ui.max_rect().width()), ui.spacing().interact_size.y);
    let row = egui::Layout::left_to_right(egui::Align::Center);
    let tick = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(t.space_8);
        ui.add_enabled_ui(can || on, |ui| crate::ui_kit::checkbox(ui, label, &mut on)).inner
    };
    let response = ui.allocate_ui_with_layout(size, row, tick).inner;
    crate::scenario::publish_rect("end_plate:trim_unsupported", response.rect);
    if response.changed() {
        // Unticked is said, not left out: an edit that leaves it out keeps the type's.
        let mut params = k.params.clone();
        params["trim_unsupported"] = json!(on);
        commit(k, params, k.face);
    }
    response.backing_on_disabled_hover_text(tr!(app, "ui.end_plate.trim_nothing"));
}

/// The selected hole `i`'s clearance to the nearest area that isn't flat plate on `kind`: a
/// dimension from its edge toward the nearest point of those areas' runs, and its text,
/// `26.5 to root radius`.
// ponytail: from the round hole's edge, so a slot's starts a little off its outline; the value
// is the engine's either way.
fn clearance_dim(params: &Value, vals: &Vals, kind: &Value, i: usize, t: &Tokens) -> Option<(Dim, String)> {
    let c = kind["holes"].get(i)?["clearance"].as_f64().filter(|c| c.is_finite() && *c >= 0.0)?;
    let h = holes(params, vals).get(i).copied().flatten()?;
    let centre = [h.x, h.y];
    let nearest = runs(kind).into_iter().filter_map(|(verdict, a, b)| {
        let (d, at) = solidcraft_kernel::points::polyline_2d_closest_point(centre, &[a, b]).ok().flatten()?;
        Some((d, at, verdict))
    });
    let (d, near, verdict) = nearest.min_by(|a, b| a.0.total_cmp(&b.0))?;
    let r = mating_hole(params, vals).0;
    if !d.is_finite() || d <= r {
        return None;
    }
    let (from, to) = (on_line(centre, near, r / d), on_line(centre, near, (r + c) / d));
    let away = solidcraft_kernel::planar::unit_between(centre, near)?;
    let text = match verdict_look(verdict, t).1 {
        Some(kind) => tr!("ui.end_plate.clearance_to", d = &fmt(c), kind = &kind).to_string(),
        None => fmt(c),
    };
    Some((Dim { key: "clear", value: c, from, to, line: [from, to], hole: Some(i), away }, text))
}

/// `n other mating faces in conflict`: the kinds other than the one shown (`shown`) that have
/// conflicts, when there are any.
pub(crate) fn others_in_conflict(inspect: Option<&Value>, shown: usize) -> Option<String> {
    let n = mating_faces(inspect).iter().enumerate().filter(|(i, f)| *i != shown && f.conflicts > 0).count();
    match n {
        0 => None,
        1 => Some(tr!("ui.end_plate.other_faces_in_conflict_one").to_string()),
        n => Some(tr!("ui.end_plate.other_faces_in_conflict_other", n = &n.to_string()).to_string()),
    }
}

/// The dimensions shown: over the Mating Surface, not the plate's hole size and slot (the
/// Mating Surface's own are set in the dialog).
fn shown_dims(mut all: Vec<Dim>, mating: bool) -> Vec<Dim> {
    if mating {
        all.retain(|d| !matches!(d.key, "dia" | "slot"));
    }
    all
}

/// Whether the dimension is a hole's (drawn in the accent).
fn hole_dim(d: &Dim) -> bool {
    d.hole.is_some() && !matches!(d.key, "px" | "py")
}

/// Whether the dimension is a leader to its value (the corner chamfer, the hole's size).
fn leader(d: &Dim) -> bool {
    matches!(d.key, "cor" | "dia")
}

/// The label's box: on the line's middle; a leader's at its end, on the side it points to.
fn label_rect(d: &Dim, view: &View) -> Rect {
    let [a, b] = d.line.map(|q| view.screen(q));
    if leader(d) {
        let x = if b.x >= a.x { b.x + 2.0 } else { b.x - 66.0 };
        Rect::from_min_size(pos2(x, b.y - 18.0), vec2(64.0, 16.0))
    } else {
        Rect::from_center_size(a.lerp(b, 0.5), vec2(46.0, 16.0))
    }
}

/// How far `p` is from the segment `a`–`b` on screen (the kernel's
/// [`pixel_segment_distance`](solidcraft_kernel::form_maths::pixel_segment_distance)).
fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    solidcraft_kernel::form_maths::pixel_segment_distance(p.into(), a.into(), b.into())
}

/// What `at` (screen) is on: a dimension's value, then a hole (the last drawn first), then a
/// plate edge, then the plate.
pub fn hit(params: &Value, face: bool, view: &View, dims: &[Dim], at: Pos2, vals: &Vals) -> Option<Hit> {
    if let Some(d) = dims.iter().find(|d| label_rect(d, view).contains(at)) {
        return Some(Hit::Dim(d.key));
    }
    let (r, slot) = hole_size(params, face, vals);
    let reach = (r as f32 * view.scale).max(6.0) + 3.0;
    for (i, h) in holes(params, vals).iter().enumerate().rev() {
        if let Some(h) = h {
            let [a, b] = slot_ends(h, slot);
            if seg_dist(at, view.screen(a), view.screen(b)) < reach {
                return Some(Hit::Hole(i));
            }
        }
    }
    let p = plate(params, face, vals)?;
    let (lo, hi) = (view.screen([p.x0, p.y0]), view.screen([p.x1, p.y1]));
    let in_y = at.y > hi.y - EDGE_TOL && at.y < lo.y + EDGE_TOL;
    let in_x = at.x > lo.x - EDGE_TOL && at.x < hi.x + EDGE_TOL;
    let sides = [(in_y, at.x - lo.x, Side::X0), (in_y, at.x - hi.x, Side::X1), (in_x, at.y - hi.y, Side::Y1), (in_x, at.y - lo.y, Side::Y0)];
    let edge = sides.into_iter().find(|(inside, d, _)| *inside && d.abs() < EDGE_TOL).map(|(.., s)| Hit::Edge(s));
    edge.or_else(|| Rect::from_min_max(pos2(lo.x, hi.y), pos2(hi.x, lo.y)).contains(at).then_some(Hit::Plate))
}

/// Whether a drag of `hit` would move a field an expression of parameters drives.
fn drives_expression(params: &Value, face: bool, hit: &Hit) -> bool {
    let key = plate_key(params, face);
    let fields: Vec<String> = match hit {
        Hit::Hole(i) => vec![format!("/holes/{i}/x"), format!("/holes/{i}/y")],
        Hit::Edge(Side::X0) => vec![format!("/{key}/x0")],
        Hit::Edge(Side::X1) => vec![format!("/{key}/x1")],
        Hit::Edge(Side::Y0) => vec![format!("/{key}/y0")],
        Hit::Edge(Side::Y1) => vec![format!("/{key}/y1")],
        // The whole plate moves the other one with it.
        Hit::Plate => ["plate", "face_plate"].iter().flat_map(|key| ["x0", "x1", "y0", "y1"].map(|f| format!("/{key}/{f}"))).collect(),
        Hit::Dim(_) => Vec::new(),
    };
    fields.iter().any(|ptr| params.pointer(ptr).is_some_and(|v| !plain(v)))
}

/// Move what `drag` holds to `at` (plate mm), snapped: a hole to the centreline, the section's
/// sides and the other holes' centrelines, else the grid, then kept inside the Hole Edge Limit;
/// an edge likewise, keeping the plate [`MIN_SIDE`](crate::end_plate_geom::MIN_SIDE) wide and
/// pushing in the holes it comes too near ([`resize`]); the whole plate, the other plate and the
/// holes by grid steps from where it was grabbed (`base` is the plate before the drag). An
/// expression of parameters is never written over. What the sketch says: no room for the hole, the
/// edge stopped short, or holes an expression places stayed.
fn drag_to(work: &mut Value, base: &Value, face: bool, drag: (&Hit, [f64; 2]), at: [f64; 2], vals: &Vals, snap: &Snap) -> Option<String> {
    if !at.iter().all(|v| v.is_finite() && v.abs() <= 1e6) {
        return None;
    }
    match drag {
        (Hit::Hole(i), _) => {
            let spot = snap_hole(work, vals, snap, at, Some(*i));
            let vertical = holes(work, vals).get(*i).copied().flatten().is_some_and(|h| h.vertical);
            let Some([x, y]) = clamp_hole(work, vals, spot, vertical) else { return Some(no_room()) };
            put_all(work, &[(format!("/holes/{i}/x"), x), (format!("/holes/{i}/y"), y)]);
            None
        }
        (Hit::Edge(side), _) => {
            let p = plate(base, face, vals)?;
            let min = crate::end_plate_geom::MIN_SIDE;
            let mut to = p;
            match side {
                Side::X0 => to.x0 = snap.at(at[0], 0, []).min(p.x1 - min),
                Side::X1 => to.x1 = snap.at(at[0], 0, []).max(p.x0 + min),
                Side::Y0 => to.y0 = snap.at(at[1], 1, []).min(p.y1 - min),
                Side::Y1 => to.y1 = snap.at(at[1], 1, []).max(p.y0 + min),
            }
            let mut out = base.clone();
            let full = resize(&mut out, face, &to, vals)?;
            *work = out;
            (!full).then(stopped)
        }
        (Hit::Plate, grab) => {
            let mut moved = base.clone();
            let left = shift(&mut moved, snap.step(at[0] - grab[0]), snap.step(at[1] - grab[1]), vals)?;
            *work = moved;
            stayed(left)
        }
        (Hit::Dim(_), _) => None,
    }
}

/// A finished sketch edit: `params` and `face` become the dialog's, once, and the ones before go
/// on the sketch's Undo list.
fn commit(k: &mut EndPlate, params: Value, face: bool) {
    if params == k.params && face == k.face {
        return;
    }
    let c = &mut k.canvas;
    // Changed since the last sketch edit (a value typed in a field): the older edits can't go
    // back without taking that with them.
    if c.last.as_ref().is_none_or(|(p, f)| *p != k.params || *f != k.face) {
        c.undo.clear();
    }
    if c.undo.len() == KEPT {
        c.undo.remove(0);
    }
    c.undo.push((std::mem::replace(&mut k.params, params), std::mem::replace(&mut k.face, face)));
    c.redo.clear();
    c.last = Some((k.params.clone(), k.face));
}

/// Undo (`back`) or Redo of the last sketch edit while the editor is open: false when there is
/// none to take back or again (or a drag is under way), and the key then works as before.
pub(crate) fn step(k: &mut EndPlate, back: bool) -> bool {
    let c = &mut k.canvas;
    if c.big.drag.is_some() || c.last.as_ref().is_none_or(|(p, f)| *p != k.params || *f != k.face) {
        return false;
    }
    let Some((params, face)) = (if back { c.undo.pop() } else { c.redo.pop() }) else { return false };
    let now = (std::mem::replace(&mut k.params, params), std::mem::replace(&mut k.face, face));
    if back { &mut c.redo } else { &mut c.undo }.push(now);
    c.last = Some((k.params.clone(), k.face));
    c.big.edit = None;
    c.sel = None;
    true
}

/// Close the Edit Plate window, dropping its drag and typed value.
fn close_window(c: &mut Canvas) {
    c.window = false;
    c.big.drag = None;
    c.big.edit = None;
}

/// A key the sketches took, or the Delete button. Escape (the Edit Plate window's): the Hole tool
/// goes back to Select, else the selected hole is let go, else the window closes. While a drag is
/// under way R, Delete and closing wait: the drag's end would put back what they did.
fn act(k: &mut EndPlate, key: Key) {
    let dragging = k.canvas.big.drag.is_some();
    match key {
        Key::R if !dragging => {
            let v = !vertical(&k.params, k.canvas.vertical);
            k.canvas.vertical = v;
            let mut p = k.params.clone();
            set_field(&mut p, k.face, "vertical", json!(v));
            commit(k, p, k.face);
        }
        Key::F if k.params.get("face_plate").is_some() => {
            (k.canvas.big.edit, k.canvas.big.drag) = (None, None);
            commit(k, k.params.clone(), !k.face);
        }
        Key::H => k.canvas.hole_tool = !k.canvas.hole_tool,
        Key::S => k.canvas.hole_tool = false,
        Key::Escape if k.canvas.hole_tool => k.canvas.hole_tool = false,
        Key::Escape if k.canvas.sel.is_some() => k.canvas.sel = None,
        Key::Escape if !dragging => close_window(&mut k.canvas),
        Key::Delete | Key::Backspace if !dragging => {
            let mut p = k.params.clone();
            if let Some(i) = k.canvas.sel.take()
                && let Some(holes) = p.get_mut("holes").and_then(Value::as_array_mut)
                && i < holes.len()
            {
                holes.remove(i);
                commit(k, p, k.face);
            }
        }
        _ => {}
    }
}

/// Mirror holes: every hole off the centreline gets its mirror image, or the sketch says each
/// has one.
fn mirror(k: &mut EndPlate, vals: &Vals) {
    let mut p = k.params.clone();
    let (added, skipped) = mirror_holes(&mut p, vals);
    k.canvas.note = if skipped > 0 {
        Some(tr!("error.end_plate_mirror_skipped", n = &skipped.to_string()).to_string())
    } else {
        (added == 0).then(|| tr!("error.end_plate_mirrored").into())
    };
    if added > 0 {
        commit(k, p, k.face);
    }
}

/// Centre plate, or why not.
fn centre(k: &mut EndPlate, vals: &Vals) {
    let mut p = k.params.clone();
    match centre_plate(&mut p, k.face, vals) {
        Ok(note) => {
            commit(k, p, k.face);
            k.canvas.note = note;
        }
        Err(e) => k.canvas.note = Some(e),
    }
}

/// Before the app's shortcuts: the Edit Plate window's keys while the pointer is over its sketch
/// and no text is being typed, so R, F, H, S and Delete act on the sketch and not on the model
/// (elsewhere S stays the app's command search). Escape is the window's while it is drawn. The
/// dialog's preview takes none.
pub fn claim_keys(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(Kind::EndPlate(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
    if ctx.text_edit_focused() {
        return;
    }
    let c = &mut k.canvas;
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    let mut keys: Vec<Key> = Vec::new();
    if c.window && pointer.zip(c.big.rect).is_some_and(|(p, r)| r.contains(p)) {
        keys.extend(KEYS);
    }
    if c.window && c.window_rect.is_some() {
        keys.push(Key::Escape);
    }
    for key in keys {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
            c.keys.push(key);
            app.esc_handled |= key == Key::Escape;
        }
    }
}

/// The open editor's Edit Plate window, while it is open: the view treats it as covering it.
pub(crate) fn window_rect(app: &SolveApp) -> Option<Rect> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) if k.canvas.window => k.canvas.window_rect,
        _ => None,
    }
}

/// The camera that fits both plates and the section into `rect`, with room for dimensions.
fn fitted(rect: Rect, params: &Value, section: &[Vec<[f64; 2]>], vals: &Vals) -> Camera {
    let mut cam = Camera::default();
    cam.set_view(solidcraft_viewport::StandardView::Top);
    cam.fov = 0.0;
    cam.up = solidcraft_viewport::UpAxis::Z;
    let plates = [plate(params, false, vals), plate(params, true, vals)].into_iter().flatten().flat_map(|p| [[p.x0, p.y0], [p.x1, p.y1]]);
    let (lo, hi) = crate::end_plate_geom::bounds(section.iter().flatten().copied().chain(plates)).unwrap_or(([-100.0; 2], [100.0; 2]));
    let room = |side: f32| f64::from((side - 5.0 * OFF).max(20.0));
    let scale = (room(rect.width()) / (hi[0] - lo[0]).max(1.0)).min(room(rect.height()) / (hi[1] - lo[1]).max(1.0));
    cam.target.x = (lo[0] + hi[0]) / 2.0;
    cam.target.y = (lo[1] + hi[1]) / 2.0;
    cam.target.z = 0.0;
    cam.distance = f64::from(rect.height().max(1.0)) / (2.0 * scale) / 0.4;
    cam
}

/// The shared navigation, moving the sketch's camera: no orbit, nothing to pick. Only the
/// sketch's own input moves it: its drag under way, a press that began on it, else the pointer
/// over it. egui forgets where a press began when any button is let go, so a drag of the sketch's
/// goes on through another button's click, and has its own release frame. It keeps its own drag
/// (`drag`), and the model view its drag and its idea of where the pointer is.
fn navigate(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, response: &egui::Response, cam: &mut Camera, drag: &mut crate::navigation::ViewDrag) {
    let shown = rect.intersect(ui.clip_rect());
    let own = ui
        .input(|i| {
            (i.pointer.any_down() || i.pointer.any_released()).then(|| drag.active() || i.pointer.press_origin().is_some_and(|p| shown.contains(p)))
        })
        .unwrap_or_else(|| response.contains_pointer());
    if !own {
        *drag = Default::default();
        return;
    }
    let mouse = app.viewport.mouse;
    drag.swap(app);
    crate::navigation::with_camera(app, cam, |app| {
        crate::navigation::handle(app, ui, rect, response, crate::navigation::NavCaps { orbit: false, pick: false });
    });
    drag.swap(app);
    app.viewport.mouse = mouse;
}

fn fmt(v: f64) -> String {
    format!("{}", (v * 10.0).round() / 10.0 + 0.0)
}

/// `pts` with its first point again at the end: the outline drawn round.
fn looped(mut pts: Vec<Pos2>) -> Vec<Pos2> {
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

fn arrow(painter: &egui::Painter, tip: Pos2, dir: Vec2, ink: Color32) {
    let side = vec2(-dir.y, dir.x) * 2.5;
    painter.add(Shape::convex_polygon(vec![tip, tip - dir * 7.0 + side, tip - dir * 7.0 - side], ink, Stroke::NONE));
}

fn paint_dim(painter: &egui::Painter, view: &View, d: &Dim, ink: Color32, t: &Tokens, text: Option<&str>) {
    let (from, to) = (view.screen(d.from), view.screen(d.to));
    let [a, b] = d.line.map(|q| view.screen(q));
    let label = label_rect(d, view);
    let thin = Stroke::new(1.0, ink);
    if leader(d) {
        painter.line_segment([a, b], thin);
    } else if d.value.abs() >= 0.5 {
        // The unit way from `p` to `q` on screen, once they are `min` points apart.
        let way = |p: Pos2, q: Pos2, min: f32| {
            let (p, q) = ([f64::from(p.x), f64::from(p.y)], [f64::from(q.x), f64::from(q.y)]);
            if solidcraft_kernel::planar::distance(p, q) <= f64::from(min) {
                return None;
            }
            let [x, y] = solidcraft_kernel::planar::unit_between(p, q)?;
            Some(vec2(x as f32, y as f32))
        };
        for (foot, end) in [(from, a), (to, b)] {
            if let Some(out) = way(foot, end, 1.0) {
                painter.line_segment([foot, end + out * 5.0], Stroke::new(0.6, ink));
            }
        }
        painter.line_segment([a, b], thin);
        if let Some(along) = way(a, b, 12.0) {
            arrow(painter, a, -along, ink);
            arrow(painter, b, along, ink);
        }
    }
    let text = match (text, d.key) {
        (Some(text), _) => text.to_string(),
        (_, "cor") => format!("{} × 45°", fmt(d.value)),
        (_, "dia") => format!("{DIAMETER_SIGN}{}", fmt(d.value)),
        _ => fmt(d.value.abs()),
    };
    let galley = painter.layout_no_wrap(text, FontId::monospace(t.font_small), ink);
    let at = label.center() - galley.size() / 2.0;
    painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(2.0), 2.0, t.control_fill);
    painter.galley(at, galley, ink);
}

/// A vertical and a horizontal line through `at` across the sketch, each picked out when another
/// hole lies on it.
#[derive(Clone, Copy, Debug)]
struct Guide {
    at: [f64; 2],
    /// The hole the guide is on (none: where the Hole tool would put one).
    hole: Option<usize>,
}

/// The parameters drawn: `params`, the plate `face`, read with the design's `vals`; `vertical` is
/// the slot direction a new hole takes while the type has none; `marks`: the centrelines, the hole
/// numbers and centre marks (not in the dialog's preview); `mating`: the kind of mating face
/// shown, drawing the Mating Surface over it (its holes, the end plate dashed); `member`: loops of
/// what the plate faces, drawn in order under the end plate on its own sides ([`member_outline`]); `unsupported`: inspect's parts of the
/// plates with nothing underneath, hatched ([`paint_unsupported`]).
struct Drawn<'a> {
    params: &'a Value,
    face: bool,
    vals: &'a Vals,
    vertical: bool,
    marks: bool,
    mating: Option<&'a Value>,
    member: [Option<&'a Value>; 2],
    unsupported: Option<&'a Value>,
}

/// Draw the sketch of `drawn` in `rect`: the selected hole `sel` with its dimensions `shown`, the
/// guide and the holes on it, and the hole nearest the selected one picked out.
fn paint(
    painter: &egui::Painter,
    rect: Rect,
    view: &View,
    drawn: &Drawn,
    section: &[Vec<[f64; 2]>],
    shown: &[Dim],
    sel: Option<usize>,
    guide: Option<Guide>,
) {
    let Drawn { params, face, vals, vertical: new_vertical, marks, mating, member, unsupported } = *drawn;
    let t = Tokens::get();
    let screen = |pts: Vec<[f64; 2]>| pts.into_iter().map(|q| view.screen(q)).collect::<Vec<_>>();
    let all = holes(params, vals);
    let micro = FontId::proportional(t.font_micro);
    if marks {
        let o = view.screen([0.0, 0.0]);
        let cl = Stroke::new(0.8, t.text_dim);
        painter.extend(Shape::dashed_line(&[pos2(o.x, rect.top()), pos2(o.x, rect.bottom())], cl, 12.0, 4.0));
        painter.extend(Shape::dashed_line(&[pos2(rect.left(), o.y), pos2(rect.right(), o.y)], cl, 12.0, 4.0));
        painter.text(pos2(o.x + 4.0, rect.bottom() - 4.0), egui::Align2::LEFT_BOTTOM, "CL", micro.clone(), t.text_dim);
        painter.text(pos2(rect.right() - 4.0, o.y - 3.0), egui::Align2::RIGHT_BOTTOM, "CL", micro.clone(), t.text_dim);
    }
    if let Some(kind) = mating {
        paint_face(painter, rect, view, kind, &t);
    } else {
        for loops in member.into_iter().flatten() {
            paint_outline(painter, view, loops, &t);
        }
    }
    // The other plate under this one: its outline dashed.
    let other = plate(params, !face, vals).filter(|_| params.get("face_plate").is_some());
    if let Some(o) = &other {
        painter.extend(Shape::dashed_line(&looped(screen(outline(o))), Stroke::new(1.2, t.accent), 7.0, 4.0));
    }
    let p = plate(params, face, vals).unwrap_or_default();
    let thin = Stroke::new(0.8, t.accent);
    if let Some(kind) = mating {
        // The end plate over the member's face, dashed: red when it can't sit flat.
        let ink = if plate_blocked(kind) { t.error } else { t.accent };
        painter.add(Shape::convex_polygon(screen(outline(&p)), t.accent.gamma_multiply(0.08), Stroke::NONE));
        painter.extend(Shape::dashed_line(&looped(screen(outline(&p))), Stroke::new(1.5, ink), 7.0, 4.0));
    } else {
        let fill = t.accent.gamma_multiply(if face { 0.1 } else { 0.2 });
        painter.add(Shape::convex_polygon(screen(outline(&p)), fill, Stroke::new(1.5, t.accent)));
        // Edge chamfers where they end on the face: the far face's (the stored `top`, z = t), seen
        // from outside the end, thin; the member side's (the stored `bottom`, z = 0) dashed.
        if let Some(q) = inset(&p, p.top) {
            painter.add(Shape::closed_line(screen(q), thin));
        }
        if let Some(q) = inset(&p, p.bottom) {
            painter.extend(Shape::dashed_line(&looped(screen(q)), thin, 4.0, 3.0));
        }
    }
    for part in unsupported_parts(unsupported, face) {
        paint_unsupported(painter, view, part, &t);
    }
    for l in section {
        painter.extend(Shape::dashed_line(&looped(screen(l.clone())), Stroke::new(1.5, t.sketch_construction), 6.0, 3.0));
    }
    // The Mating Surface's holes are its own size, with its own chamfers.
    let (r, slot, hole_top, hole_bottom) = match mating {
        Some(_) => mating_hole(params, vals),
        None => {
            let (r, slot) = hole_size(params, face, vals);
            (r, slot, p.hole_top, p.hole_bottom)
        }
    };
    let near = sel.and_then(|i| nearest_clear(&all, slot, r, section, i)).map(|n| n.0);
    let on_guide = |i: usize, h: &Hole| guide.is_some_and(|g| g.hole != Some(i) && ((h.x - g.at[0]).abs() < 0.01 || (h.y - g.at[1]).abs() < 0.01));
    if let Some(g) = guide {
        let others = all.iter().enumerate().filter(|(i, _)| Some(*i) != g.hole).filter_map(|(_, h)| *h);
        let (on_x, on_y) = others.fold((false, false), |(x, y), h| (x || (h.x - g.at[0]).abs() < 0.01, y || (h.y - g.at[1]).abs() < 0.01));
        let at = view.screen(g.at);
        let line = |on: bool| if on { Stroke::new(1.2, t.accent) } else { Stroke::new(0.8, t.text_dim) };
        painter.extend(Shape::dashed_line(&[pos2(at.x, rect.top()), pos2(at.x, rect.bottom())], line(on_x), 3.0, 3.0));
        painter.extend(Shape::dashed_line(&[pos2(rect.left(), at.y), pos2(rect.right(), at.y)], line(on_y), 3.0, 3.0));
    }
    for (i, h) in all.iter().enumerate() {
        let Some(h) = h else { continue };
        // Hole chamfers: the far face's (`hole_top`), seen from outside the end, thin; the member
        // side's (`hole_bottom`) dashed.
        if hole_top > 0.0 {
            painter.add(Shape::closed_line(screen(slot_outline(h, r + hole_top, slot)), thin));
        }
        if hole_bottom > 0.0 {
            painter.extend(Shape::dashed_line(&looped(screen(slot_outline(h, r + hole_bottom, slot))), thin, 3.0, 3.0));
        }
        // On the Mating Surface, a hole on anything but flat plate is red.
        let conflict = mating.is_some_and(|kind| hole_conflict(kind, i));
        let stroke = if conflict {
            Stroke::new(if sel == Some(i) { 2.4 } else { 1.8 }, t.error)
        } else if sel == Some(i) {
            Stroke::new(2.4, t.accent)
        } else if near == Some(i) || on_guide(i, h) {
            Stroke::new(1.8, t.accent.gamma_multiply(0.7))
        } else {
            Stroke::new(1.4, t.text)
        };
        let pts = screen(slot_outline(h, r, slot));
        let top_right = pts.iter().fold(pos2(f32::MIN, f32::MAX), |m, q| pos2(m.x.max(q.x), m.y.min(q.y)));
        painter.add(Shape::convex_polygon(pts, t.control_fill, stroke));
        if !marks {
            continue;
        }
        let e = (r as f32 * view.scale) + 4.0;
        for c in slot_ends(h, slot).map(|q| view.screen(q)) {
            painter.line_segment([c - vec2(e, 0.0), c + vec2(e, 0.0)], Stroke::new(0.8, t.text_dim));
            painter.line_segment([c - vec2(0.0, e), c + vec2(0.0, e)], Stroke::new(0.8, t.text_dim));
        }
        let number = if conflict { t.error } else { t.text_dim };
        painter.text(top_right, egui::Align2::LEFT_BOTTOM, (i + 1).to_string(), micro.clone(), number);
    }
    // The other plate's holes dotted at its own size, over this plate's: drawn under them, this
    // plate's filled holes hid any that were no larger. Over the Mating Surface, the end plate's.
    if other.is_some() || mating.is_some() {
        let (r, slot) = hole_size(params, !face, vals);
        for h in all.iter().flatten() {
            painter.extend(Shape::dashed_line(&looped(screen(slot_outline(h, r, slot))), Stroke::new(1.2, t.text_dim), 2.0, 3.0));
        }
    }
    // Where the Hole tool puts the next hole.
    if let Some(g) = guide.filter(|g| g.hole.is_none()) {
        let ghost = Hole { x: g.at[0], y: g.at[1], vertical: vertical(params, new_vertical) };
        painter.extend(Shape::dashed_line(&looped(screen(slot_outline(&ghost, r, slot))), Stroke::new(1.2, t.accent), 4.0, 3.0));
    }
    for d in shown {
        let ink = if hole_dim(d) {
            t.accent
        } else if d.hole.is_some() {
            t.sketch_construction
        } else {
            t.dimension
        };
        paint_dim(painter, view, d, ink, &t, None);
    }
}

/// The Edit Plate window's sketch, `size` big, of `k`: its input (drags, clicks, typed dimensions,
/// the shared navigation) and its drawing. Every finished edit changes `k.params` once.
fn sketch(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut EndPlate, size: Vec2) {
    let t = Tokens::get();
    let section = section(k.inspect.as_ref());
    let vals = app.session.doc.evaluation_values();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    // Only where it shows: a sketch scrolled out of the panel takes no keys.
    k.canvas.big.rect = Some(rect.intersect(ui.clip_rect()));
    let count = holes(&k.params, &vals).len();
    k.canvas.sel = k.canvas.sel.filter(|&i| i < count);
    let sel = k.canvas.sel;
    let mut cam = k.canvas.big.cam.unwrap_or_else(|| fitted(rect, &k.params, &section, &vals));
    let mut view = View::of(&cam, rect);
    let mating = mating_view(k);
    let before = shown_dims(dims(&k.params, k.face, &section, &vals, sel, f64::from(view.scale)), mating);
    // A drag on a hole, an edge or the plate (not with the Hole tool) is the sketch's; any other
    // goes to the navigation.
    let hole_tool = k.canvas.hole_tool;
    if response.drag_started_by(PointerButton::Primary)
        && let Some(at) = ui.input(|i| i.pointer.press_origin())
        && let Some(h) = hit(&k.params, k.face, &view, &before, at, &vals).filter(|h| !matches!(h, Hit::Dim(_)) && !(hole_tool && *h == Hit::Plate))
    {
        if let Hit::Hole(i) = h {
            k.canvas.sel = Some(i);
        }
        // A field an expression of parameters drives stays as it is, and the sketch says why.
        if drives_expression(&k.params, k.face, &h) {
            k.canvas.note = Some(driven());
        } else {
            k.canvas.note = None;
            k.canvas.big.drag = Some(Drag { hit: h, work: k.params.clone(), grab: view.plate(at) });
        }
    }
    if k.canvas.big.drag.is_none() {
        navigate(app, ui, rect, &response, &mut cam, &mut k.canvas.big.nav);
        view = View::of(&cam, rect);
    }
    k.canvas.big.cam = Some(cam);
    // Alt: no snapping while it is held.
    let grid = if ui.input(|i| i.modifiers.alt) { None } else { k.canvas.snap.step(inch(app)) };
    let snap = Snap::new(&section, f64::from(view.scale), grid);
    let pointer = response.interact_pointer_pos();
    if let (Some(drag), Some(at)) = (&mut k.canvas.big.drag, pointer)
        && response.dragged()
    {
        k.canvas.note = drag_to(&mut drag.work, &k.params, k.face, (&drag.hit, drag.grab), view.plate(at), &vals, &snap);
    }
    if !response.dragged()
        && let Some(drag) = k.canvas.big.drag.take()
    {
        commit(k, drag.work, k.face);
    }
    let edit_id = ui.scope_id().with("end_plate_dim");
    if response.clicked()
        && let Some(at) = pointer
    {
        k.canvas.note = None;
        match hit(&k.params, k.face, &view, &before, at, &vals) {
            Some(Hit::Dim(key)) => {
                let d = before.iter().find(|d| d.key == key);
                k.canvas.big.edit = Some((key, d.and_then(|d| d.hole), fmt(d.map_or(0.0, |d| d.value.abs())), false));
            }
            Some(Hit::Hole(i)) => k.canvas.sel = Some(i),
            _ if k.canvas.hole_tool => {
                let v = vertical(&k.params, k.canvas.vertical);
                let mut p = k.params.clone();
                let spot = snap_hole(&k.params, &vals, &snap, view.plate(at), None);
                match clamp_hole(&k.params, &vals, spot, v) {
                    None => k.canvas.note = Some(no_room()),
                    Some(spot) => {
                        if let Some(i) = add_hole(&mut p, spot, v) {
                            k.canvas.sel = Some(i);
                            commit(k, p, k.face);
                        }
                    }
                }
            }
            Some(Hit::Edge(_) | Hit::Plate) | None => k.canvas.sel = None,
        }
    }
    let drag = k.canvas.big.drag.as_ref();
    let drawn = drag.map_or(&k.params, |d| &d.work);
    // The guide: through the hole being dragged, or where the Hole tool would put one (kept inside
    // the Hole Edge Limit, as the click will).
    let new_vertical = vertical(&k.params, k.canvas.vertical);
    let ghost = |at: Pos2| {
        let spot = snap_hole(&k.params, &vals, &snap, view.plate(at), None);
        Guide { at: clamp_hole(&k.params, &vals, spot, new_vertical).unwrap_or(spot), hole: None }
    };
    let guide = match drag.map(|d| &d.hit) {
        Some(Hit::Hole(i)) => holes(drawn, &vals).get(*i).copied().flatten().map(|h| Guide { at: [h.x, h.y], hole: Some(*i) }),
        _ if k.canvas.hole_tool => response.hover_pos().map(ghost),
        _ => None,
    };
    if let Some(at) = response.hover_pos() {
        let icon = match drag.map(|d| d.hit.clone()).or_else(|| hit(&k.params, k.face, &view, &before, at, &vals)) {
            _ if k.canvas.hole_tool => CursorIcon::Crosshair,
            Some(Hit::Edge(Side::X0 | Side::X1)) => CursorIcon::ResizeHorizontal,
            Some(Hit::Edge(Side::Y0 | Side::Y1)) => CursorIcon::ResizeVertical,
            Some(Hit::Hole(_) | Hit::Plate) => CursorIcon::Move,
            Some(Hit::Dim(_)) => CursorIcon::PointingHand,
            None => CursorIcon::Default,
        };
        ui.ctx().set_cursor_icon(icon);
        if drag.is_none()
            && let Some(ends) = unsupported_at(k, view.plate(at))
        {
            response.clone().backing_on_hover_text_at_pointer(ends);
        }
    }
    let sel = k.canvas.sel;
    let scale = f64::from(view.scale);
    let dims_now = shown_dims(dims(drawn, k.face, &section, &vals, sel, scale), mating);
    // The ghost's own distances, to look at only: they take no clicks.
    let ghost_marks = guide.filter(|g| g.hole.is_none()).map(|g| ghost_dims(drawn, k.face, &section, &vals, g.at, new_vertical, scale));
    let painted: Vec<Dim> = dims_now.iter().cloned().chain(ghost_marks.into_iter().flatten()).collect();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, t.radius_sm, t.control_fill);
    let kind = shown_answer(k).or_else(|| mating_view(k).then_some(&NO_FACES));
    let shown = Drawn {
        params: drawn,
        face: k.face,
        vals: &vals,
        vertical: k.canvas.vertical,
        marks: true,
        mating: kind,
        member: member_outline(k),
        unsupported: unsupported(k),
    };
    paint(&painter, rect, &view, &shown, &section, &painted, sel, guide);
    // The selected hole's clearance to the nearest area that isn't flat plate.
    if let Some((d, text)) = kind.zip(sel).and_then(|(kind, i)| clearance_dim(drawn, &vals, kind, i, &t)) {
        paint_dim(&painter, &view, &d, t.end_plate_mating, &t, Some(&text));
    }
    // The dimension being typed, over its value. Enter and Esc are its own while it is open:
    // they don't also run OK or Cancel. Clicking elsewhere takes the value too. A hole's value is
    // that hole's: with another hole (or none) selected it is dropped.
    if let Some((key, hole, mut text, had_focus)) = k.canvas.big.edit.take()
        && let Some(d) = dims_now.iter().find(|d| d.key == key && d.hole == hole)
    {
        let (enter, escape) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::Enter), i.consume_key(egui::Modifiers::NONE, Key::Escape)));
        let mut over = ui.new_child(egui::UiBuilder::new().max_rect(label_rect(d, &view).expand2(vec2(14.0, 3.0))));
        let field = crate::ui_kit::cell_editor(&mut over, edit_id, &mut text, "", false);
        // The box takes the keyboard once it is there to take it.
        if !had_focus {
            field.request_focus();
        }
        if !(escape || enter || field.lost_focus()) {
            k.canvas.big.edit = Some((key, hole, text, had_focus || field.has_focus()));
        } else {
            ui.memory_mut(|m| m.surrender_focus(edit_id));
            if !escape {
                let mut p = k.params.clone();
                let applied =
                    app.session.doc.eval(&text, expr::Kind::Length).map_err(|e| e.to_string()).and_then(|v| apply_dim(&mut p, k.face, d, v, &vals));
                k.canvas.note = applied.unwrap_or_else(Some);
                commit(k, p, k.face);
            }
        }
    }
}

/// The keys the sketches took since last frame.
fn take_keys(k: &mut EndPlate) {
    for key in std::mem::take(&mut k.canvas.keys) {
        act(k, key);
    }
}

/// The Select | Hole switch, with its own id (segment ids are per index: two switches in one Ui
/// would be linked).
fn tool_switch(app: &SolveApp, ui: &mut egui::Ui, k: &mut EndPlate) {
    let mut tool = usize::from(k.canvas.hole_tool);
    ui.push_id("end_plate_window_tool", |ui| segmented(ui, &mut tool, &[tr!(app, "ui.select"), tr!(app, "ui.hole")], Default::default()));
    k.canvas.hole_tool = tool == 1;
}

/// Whether the design's lengths are imperial: the Snap switch offers tenths of an inch.
fn inch(app: &SolveApp) -> bool {
    matches!(crate::prefs::unit_scale(&app.session.doc.units).1, "in" | "ft")
}

/// The Snap switch: None | 1 mm | 5 mm, or None | 0.1" | 0.5" in an inch design; its own id.
fn snap_switch(app: &SolveApp, ui: &mut egui::Ui, k: &mut EndPlate) {
    let steps = if inch(app) {
        [tr!(app, "ui.end_plate.snap_fine_in"), tr!(app, "ui.end_plate.snap_coarse_in")]
    } else {
        [tr!(app, "ui.end_plate.snap_fine_mm"), tr!(app, "ui.end_plate.snap_coarse_mm")]
    };
    let mut at = Grid::ALL.iter().position(|g| *g == k.canvas.snap).unwrap_or(2);
    ui.push_id("end_plate_window_snap", |ui| segmented(ui, &mut at, &[tr!(app, "None"), steps[0], steps[1]], Default::default()));
    k.canvas.snap = Grid::ALL.get(at).copied().unwrap_or_default();
}

/// The icon of the strip's step to the next face (mirrored, the previous).
const STEP_ICON: &str = "chevron_right";

/// The Mating Faces strip, over the Mating Surface: ‹, a chip per kind of mating face (its ends
/// ×n and its conflicts, or ✓; a click shows that face), ›, and Make EP-n… while the face shown
/// has conflicts (greyed while the dialog's OK is not `can_apply`: it applies the type first);
/// under it, how many other faces are in conflict. It reads the preview's last answer: switching
/// faces asks nothing again.
fn strip(app: &SolveApp, ui: &mut egui::Ui, k: &mut EndPlate, can_apply: bool) {
    let faces = mating_faces(k.inspect.as_ref());
    if !mating_view(k) || faces.is_empty() {
        return;
    }
    let t = Tokens::get();
    let n = faces.len();
    let shown = shown_kind(k).min(n - 1);
    let own = k.inspect.as_ref().and_then(|i| i["mark"].as_str()).unwrap_or("");
    let offer = k.inspect.as_ref().and_then(|i| split_offer(i, shown, &next_type_mark(&app.session.doc, own)));
    let (mut to, mut split) = (shown, false);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(t.space_8);
        crate::ui_kit::text(ui, tr!(app, "ui.end_plate.mating_faces_strip"), crate::ui_kit::Text::Inline);
        // ‹ and ›: the kit's step arrow, mirrored for the previous face (as the Navigation Bar
        // settings' left and right).
        let arrow = |ui: &mut egui::Ui| ui.allocate_exact_size(vec2(t.control_height, t.control_height), Sense::hover()).0;
        let rect = arrow(ui);
        if crate::ui_kit::mirrored_icon_button_at(ui, rect, STEP_ICON, tr!(app, "ui.end_plate.previous_face")).clicked() {
            to = (shown + n - 1) % n;
        }
        for (i, f) in faces.iter().enumerate() {
            if button(ui, chip_job(f, &t), if i == shown { Button::SmallSelected } else { Button::Small }).clicked() {
                to = i;
            }
        }
        let rect = arrow(ui);
        if crate::ui_kit::icon_button_at(ui, rect, STEP_ICON, tr!(app, "ui.end_plate.next_face")).clicked() {
            to = (shown + 1) % n;
        }
        if let Some((_, label)) = &offer {
            split = ui.add_enabled_ui(can_apply, |ui| button(ui, label.as_str(), Button::Small)).inner.clicked();
        }
    });
    if let Some(line) = others_in_conflict(k.inspect.as_ref(), shown) {
        ui.horizontal(|ui| {
            ui.add_space(t.space_8);
            status_line(ui, &line, StatusTone::Warning);
        });
    }
    set_shown_kind(k, to);
    // The ends move only once OK has applied the type as edited (`split_due`).
    if let Some((ends, _)) = offer.filter(|_| split) {
        let feature = k.feature.unwrap_or_else(|| app.session.doc.next_id.max(1));
        (k.canvas.split, k.canvas.split_ok) = (Some((feature, ends)), true);
    }
}

/// Make EP-n… was clicked: the dialog's OK runs now, once.
pub(crate) fn split_asks_ok(k: &mut EndPlate) -> bool {
    std::mem::take(&mut k.canvas.split_ok)
}

/// After the dialog's OK: the split to run once the type is `applied`; forgotten when nothing
/// is `applying` (OK was refused), so a later OK moves no ends.
pub(crate) fn split_due(k: &mut EndPlate, applied: bool, applying: bool) -> Option<(u64, Vec<u64>)> {
    if applied {
        return k.canvas.split.take();
    }
    if !applying {
        k.canvas.split = None;
    }
    None
}

/// Move `ends` of the type `feature` to a new type with a copy of it, then open the new type's
/// editor: its plate and holes are adjusted there.
pub(crate) fn split(app: &mut SolveApp, (feature, ends): (u64, Vec<u64>)) {
    match app.run("frame.end_plate.split", json!({"feature": feature, "ends": ends})) {
        Ok(made) => {
            if let Some(id) = made["feature"].as_u64() {
                app.edit_feature(id);
            }
        }
        Err(e) => app.set_status(e, true),
    }
}

/// `4 × ⌀18`, or `4 × ⌀18 · Slot c-c 20` for slots: the plate's holes, for the preview.
fn hole_label(k: &EndPlate, vals: &Vals) -> Option<String> {
    let n = holes(&k.params, vals).len();
    let (r, slot) = hole_size(&k.params, k.face, vals);
    let round = format!("{n} × {DIAMETER_SIGN}{}", fmt(2.0 * r));
    (n > 0).then(|| if slot > 0.0 { format!("{round} · {} {}", tr!("ui.end_plate.slot"), fmt(slot)) } else { round })
}

/// Apply to N | Remove from N, side by side and as large as the dialog's other buttons: whether
/// each was clicked. A button not `enabled` is greyed out.
pub(crate) fn ends_buttons(ui: &mut egui::Ui, labels: [&str; 2], enabled: [bool; 2]) -> [bool; 2] {
    let t = Tokens::get();
    let text = |l: &str| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(t.font_label), t.text).size().x;
    let full = ui.available_width();
    let w = (text(labels[0]).max(text(labels[1])) + 2.0 * t.space_12).min((full - t.space_8) / 2.0);
    let (row, _) = ui.allocate_exact_size(vec2(full, t.form_button_height), Sense::hover());
    let left = row.center().x - w - t.space_8 / 2.0;
    let mut clicked = [false; 2];
    for (i, id) in ["end_plate_apply", "end_plate_remove"].into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(left + i as f32 * (w + t.space_8), row.top()), vec2(w, row.height()));
        let label = egui::RichText::new(labels[i]).size(t.font_label);
        clicked[i] = ui.add_enabled_ui(enabled[i], |ui| crate::ui_kit::button_at(ui, id, rect, label, Button::Normal).clicked()).inner;
    }
    clicked
}

/// The Plates row: one line, `first … last (n)`; a click on it shows every name, and another
/// folds them again.
pub(crate) fn plates_row(ui: &mut egui::Ui, label: &str, names: &[String], open: &mut bool) {
    let foldable = names.len() > 2;
    let line = match names {
        [first, .., last] if foldable && !*open => format!("{first} … {last} ({})", names.len()),
        _ => names.join(", "),
    };
    let shown = crate::ui_kit::value_row(ui, label, &line);
    if foldable {
        let t = Tokens::get();
        // The whole row, label and all (`shown` is its value), folds; the arrow follows the label.
        let left = ui.max_rect().left();
        let row = Rect::from_min_max(pos2(left, shown.rect.top()), shown.rect.max);
        let fold = ui.interact(row, ui.scope_id().with("end_plate_plates"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let label_width = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(t.font_label), t.form_ink).size().x;
        let at = pos2(left + label_width + t.space_4 + t.form_section_icon_size / 2.0, row.top() + t.control_height / 2.0);
        crate::ui_kit::disclosure(ui.painter(), at, *open, if fold.hovered() { t.form_ink } else { t.form_dim });
        if fold.clicked() {
            *open = !*open;
        }
    }
}

/// Edit Plate…, or Close Edit Plate… while the window is `open`, centred across `width`, as high as
/// the dialog's OK and Cancel and as wide as the longer label, so it keeps its width when the label
/// changes: whether it was clicked.
fn edit_plate_button(app: &SolveApp, ui: &mut egui::Ui, width: f32, open: bool) -> bool {
    let t = Tokens::get();
    let (edit, close) = (tr!(app, "ui.end_plate.edit_plate"), tr!(app, "ui.end_plate.close_edit_plate"));
    let wide = |s: &str| ui.painter().layout_no_wrap(s.to_string(), FontId::proportional(t.font_label), t.text).size().x;
    let text = wide(edit).max(wide(close));
    let label = if open { close } else { edit };
    let size = vec2((text + 2.0 * t.space_12).min(width), t.form_button_height);
    let (row, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
    let rect = Rect::from_center_size(row.center(), size);
    crate::scenario::publish_rect("end_plate:edit_plate", rect);
    let label = egui::RichText::new(label).size(t.font_label);
    crate::ui_kit::button_at(ui, "end_plate_edit_plate", rect, label, Button::Normal).clicked()
}

/// Edit Plate…, then the dialog's preview of the plate: fitted to its place every frame, with the
/// plate's width, height and hole size. It takes no drags, wheel or keys; a click opens Edit Plate.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut EndPlate) {
    take_keys(k);
    let t = Tokens::get();
    let section = section(k.inspect.as_ref());
    let vals = app.session.doc.evaluation_values();
    let width = ui.available_width();
    // Open only while the window was drawn: with no room for it, the button still says Edit Plate….
    let open = k.canvas.window && k.canvas.window_rect.is_some();
    let edit = edit_plate_button(app, ui, width, open);
    let (rect, response) = ui.allocate_exact_size(vec2(width, width.clamp(240.0, 420.0)), Sense::click());
    k.canvas.preview = Some(rect);
    let view = View::of(&fitted(rect, &k.params, &section, &vals), rect);
    let shown: Vec<Dim> =
        dims(&k.params, k.face, &section, &vals, None, f64::from(view.scale)).into_iter().filter(|d| matches!(d.key, "w" | "h")).collect();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, t.radius_sm, t.control_fill);
    let drawn = Drawn {
        params: &k.params,
        face: k.face,
        vals: &vals,
        vertical: k.canvas.vertical,
        marks: false,
        mating: None,
        member: [None, None],
        unsupported: None,
    };
    paint(&painter, rect, &view, &drawn, &section, &shown, None, None);
    if let Some(label) = hole_label(k, &vals) {
        let at = rect.left_top() + vec2(t.space_8, t.space_8);
        painter.text(at, egui::Align2::LEFT_TOP, label, FontId::monospace(t.font_small), t.dimension);
    }
    if edit && open {
        close_window(&mut k.canvas);
    } else if response.on_hover_cursor(CursorIcon::PointingHand).clicked() || edit {
        k.canvas.window = true;
    }
}

/// The Edit Plate window, while it is open: a large sketch of the same plate between the browser
/// and the editor's dialog, with the prototype's tools, a caption saying what it shows, the plate's
/// summary and its edge profile. Drawn after the dialog, whose place it takes its own from.
pub fn show_window(app: &mut SolveApp, ctx: &egui::Context, k: &mut EndPlate, can_apply: bool) {
    let dialog = app.viewport.dialog_rect.filter(|_| k.canvas.window && k.params.get("plate").is_some());
    let Some(dialog) = dialog else {
        k.canvas.window_rect = None;
        return;
    };
    let t = Tokens::get();
    let vp = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    // Above History, like the dialog (`dialogs::show`).
    let mut bounds = crate::shell::bottom_readout_rect(app, crate::shell::tool_drag_rect(app, vp));
    let gap = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Feature).gap();
    if let Some(browser) = app.shell.browser.filter(|b| app.ui.show_browser && b.right() < dialog.left()) {
        bounds.min.x = bounds.left().max(browser.right() + gap);
    }
    const MIN: f32 = 240.0;
    bounds.max.x = (dialog.left() - gap).max(bounds.left());
    // Room on the window's left for the axis view, which goes there (`Layout::axis_left_of`),
    // unless the window would no longer fit: then the axis view takes its general place.
    let reserve = crate::viewport::axis_view_size(crate::view_gizmo::style(app)) + 2.0 * t.space_4;
    if crate::navigation_bar_view::canvas_caps(app).orbit && bounds.width() - reserve >= MIN {
        bounds.min.x += reserve;
    }
    // No wider than it is high, against the dialog.
    bounds.min.x = bounds.left().max(bounds.right() - (bounds.height() - gap));
    if !bounds.is_finite() || bounds.width() < MIN || bounds.height() < MIN {
        k.canvas.window_rect = None;
        return;
    }
    let side = crate::frame::Side::Right;
    let title = tr!(app, "ui.end_plate.edit_plate_title");
    let frame = crate::ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    let panel = crate::ui_kit::Panel::new(title, egui::Id::unique("end_plate_window"), pos2(bounds.right(), bounds.top()), bounds, side, frame)
        .width(bounds.width());
    let margin = panel.positioned_frame(ctx).total_margin().sum();
    let size = vec2((bounds.width() - margin.x).max(0.0), (bounds.height() - gap - margin.y).max(0.0));
    let vals = app.session.doc.evaluation_values();
    take_keys(k);
    let mut close = false;
    let response = panel.window(ctx).fixed_size(size).show(ctx, |ui| {
        crate::ui_kit::panel::header(ui, "end_plate", title, || close = true);
        ui.add_space(t.space_8);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(t.space_8);
            // The switch fills the width it is given: a toolbar's share of it.
            ui.allocate_ui(vec2(14.0 * t.space_16, t.control_height), |ui| tool_switch(app, ui, k));
            if button(ui, tr!(app, "ui.end_plate.mirror_holes"), Button::Small).clicked() {
                mirror(k, &vals);
            }
            if ui.add_enabled_ui(k.canvas.sel.is_some(), |ui| button(ui, tr!(app, "ui.end_plate.delete_hole"), Button::Small)).inner.clicked() {
                act(k, Key::Delete);
            }
            if button(ui, tr!(app, "ui.end_plate.centre_plate"), Button::Small).clicked() {
                centre(k, &vals);
            }
            if button(ui, tr!(app, "ui.fit"), Button::Small).clicked() {
                k.canvas.big.cam = None;
            }
            crate::ui_kit::text(ui, tr!(app, "ui.snap"), crate::ui_kit::Text::Inline);
            ui.allocate_ui(vec2(10.0 * t.space_16, t.control_height), |ui| snap_switch(app, ui, k));
            trim_switch(app, ui, k);
        });
        strip(app, ui, k, can_apply);
        // The sketch takes what the edge profile and the text beside it leave (as high as they
        // were last frame; until they are drawn, a guess).
        let below = k.canvas.below.unwrap_or(PROFILE_HEIGHT + 2.0 * t.control_height);
        let room = vec2(ui.available_width() - 2.0 * t.space_8, (ui.available_height() - below).max(160.0));
        ui.horizontal(|ui| {
            ui.add_space(t.space_8);
            sketch(app, ui, k, room);
        });
        // The edge profile, and the caption, keys and summary beside it.
        let bottom = ui.horizontal_top(|ui| {
            ui.add_space(t.space_8);
            let profile = (0.4 * room.x).clamp(120.0, 320.0);
            ui.allocate_ui(vec2(profile, PROFILE_HEIGHT), |ui| edge_profile(app, ui, k, &vals));
            ui.vertical(|ui| {
                ui.set_width((room.x - profile - ui.spacing().item_spacing.x).max(0.0));
                crate::ui_kit::text(ui, &caption(app, k), crate::ui_kit::Text::Hint("end_plate_caption"));
                crate::ui_kit::text(ui, tr!(app, "ui.end_plate.window_hint"), crate::ui_kit::Text::Hint("end_plate_window_hint"));
                if let Some(e) = &k.canvas.note {
                    status_line(ui, e, StatusTone::Warning);
                }
                status_line(ui, &summary(app, k, &vals), StatusTone::Dim);
            });
        });
        // Kept through a drag, so a note appearing mid-drag doesn't rescale the sketch under it.
        if k.canvas.big.drag.is_none() {
            k.canvas.below = Some(bottom.response.rect.height() + ui.spacing().item_spacing.y);
        }
        // The window is as high as it was given, so the width it took from that height holds
        // (nothing left once the sketch has taken the rest).
        ui.add_space(ui.available_height().max(0.0));
    });
    if close {
        close_window(&mut k.canvas);
    }
    k.canvas.window_rect = response.map(|r| r.response.rect);
    if let Some(rect) = k.canvas.window_rect {
        crate::scenario::publish_rect("end_plate:window", rect);
    }
}

/// What the window's sketch shows: `EP-1 End Plate, seen from outside the end of a …`.
fn caption(app: &SolveApp, k: &EndPlate) -> String {
    let i = k.inspect.as_ref();
    let text = |key: &str| i.and_then(|i| i.get(key)).and_then(Value::as_str).unwrap_or("").to_string();
    let which = if mating_view(k) {
        tr!(app, "ui.end_plate.mating_surface")
    } else if k.face {
        tr!(app, "ui.end_plate.face_plate")
    } else {
        tr!(app, "ui.end_plate.end_plate")
    };
    tr!(app, "ui.end_plate.caption", mark = &text("mark"), plate = which, variant = &text("variant")).to_string()
}

/// `End Plate 180 × 260 × 10 mm · 4 holes, slotted 20 c-c` (or `, round`).
fn summary(app: &SolveApp, k: &EndPlate, vals: &Vals) -> String {
    let p = plate(&k.params, k.face, vals).unwrap_or_default();
    let n = holes(&k.params, vals).len();
    let count =
        if n == 1 { tr!(app, "ui.end_plate.holes_one").to_string() } else { tr!(app, "ui.end_plate.holes_other", n = &n.to_string()).to_string() };
    let which = if k.face { tr!(app, "ui.end_plate.face_plate") } else { tr!(app, "ui.end_plate.end_plate") };
    let (w, h, th) = (fmt(p.x1 - p.x0), fmt(p.y1 - p.y0), fmt(p.t));
    match hole_size(&k.params, k.face, vals).1 {
        slot if slot > 0.0 => {
            tr!(app, "ui.end_plate.summary_slotted", plate = which, w = &w, h = &h, t = &th, holes = &count, slot = &fmt(slot)).to_string()
        }
        _ => tr!(app, "ui.end_plate.summary_round", plate = which, w = &w, h = &h, t = &th, holes = &count).to_string(),
    }
}

/// The edge profile's height, points.
const PROFILE_HEIGHT: f32 = 84.0;

/// A cut through the plate's edge and one hole: the edge and hole chamfers through the thickness.
/// Over the Mating Surface, the member's wall (both walls of a tube) and its hole instead.
fn edge_profile(app: &SolveApp, ui: &mut egui::Ui, k: &EndPlate, vals: &Vals) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(420.0), PROFILE_HEIGHT), Sense::hover());
    if let Some(kind) = shown_answer(k) {
        return mating_profile(app, ui, rect, k, kind, vals);
    }
    let p = plate(&k.params, k.face, vals).unwrap_or_default();
    let r = hole_size(&k.params, k.face, vals).0;
    let th = p.t.max(1.0);
    let cl = |v: f64| v.clamp(0.0, th);
    let (ct, cb, ht, hb) = (cl(p.top), cl(p.bottom), cl(p.hole_top), cl(p.hole_bottom));
    let hm = ht.max(hb);
    // The plate's edge at 0, the hole's centre at `e`, the cut ends at `x`.
    let e = (r * 2.2).max(30.0) + hm;
    let x = e + r + hm + 30.0;
    let s = ((f64::from(rect.width()) - 24.0) / x).min((f64::from(rect.height()) - 36.0) / th) as f32;
    // Top (the member side, z = 0) is drawn at the top, as the dialog lists it first.
    let (ox, oy) = (rect.left() + 12.0, rect.center().y - th as f32 * s / 2.0);
    let at = |q: [f64; 2]| pos2(ox + q[0] as f32 * s, oy + q[1] as f32 * s);
    let fill = t.accent.gamma_multiply(0.35);
    let edge = [[cb, 0.0], [0.0, cb], [0.0, th - ct], [ct, th], [e - r - ht, th], [e - r, th - ht], [e - r, hb], [e - r - hb, 0.0]];
    let beyond = [[e + r + hb, 0.0], [e + r, hb], [e + r, th - ht], [e + r + ht, th], [x, th], [x, 0.0]];
    let painter = ui.painter_at(rect);
    for piece in [edge.to_vec(), beyond.to_vec()] {
        painter.add(Shape::convex_polygon(piece.into_iter().map(at).collect(), fill, Stroke::new(1.0, t.accent)));
    }
    let centre = at([e, 0.0]).x;
    let (top, bottom) = (oy, at([0.0, th]).y);
    painter.extend(Shape::dashed_line(&[pos2(centre, top - 6.0), pos2(centre, bottom + 6.0)], Stroke::new(0.8, t.text_dim), 6.0, 3.0));
    let font = FontId::proportional(t.font_micro);
    let top = top - 4.0;
    let caption = if k.face { tr!(app, "ui.end_plate.profile_top_plate") } else { tr!(app, "ui.end_plate.profile_top_member") };
    painter.text(pos2(ox, top), egui::Align2::LEFT_BOTTOM, caption, font.clone(), t.text_dim);
    painter.text(pos2(ox, bottom + 4.0), egui::Align2::LEFT_TOP, tr!(app, "ui.end_plate.profile_bottom_outer"), font.clone(), t.text_dim);
    painter.text(pos2(centre, at([0.0, th / 2.0]).y), egui::Align2::CENTER_CENTER, tr!(app, "ui.end_plate.profile_hole"), font.clone(), t.text_dim);
    let thick = tr!(app, "ui.end_plate.profile_thick", t = &fmt(p.t));
    painter.text(pos2(rect.right() - 8.0, top), egui::Align2::RIGHT_BOTTOM, thick, font, t.text_dim);
}

/// A cut through the member's wall and one Mating Surface hole, its face against the end plate on
/// top with the hole's top chamfer; a tube's far wall under a gap (not to scale), the bottom
/// chamfer on its outside.
fn mating_profile(app: &SolveApp, ui: &egui::Ui, rect: Rect, k: &EndPlate, kind: &Value, vals: &Vals) {
    let t = Tokens::get();
    let th = kind["thickness"].as_f64().filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0).min(1e4);
    let tube = kind["tube"].as_bool() == Some(true);
    let (r, _, ht, hb) = mating_hole(&k.params, vals);
    let (ht, hb) = (ht.clamp(0.0, th), hb.clamp(0.0, th));
    let gap = if tube { 1.5 * th } else { 0.0 };
    let total = if tube { 2.0 * th + gap } else { th };
    let hm = ht.max(hb);
    // The hole's centre at `e`, the cut from 0 to `x`.
    let e = (r * 2.2).max(30.0) + hm;
    let x = 2.0 * e;
    let s = ((f64::from(rect.width()) - 24.0) / x).min((f64::from(rect.height()) - 36.0) / total) as f32;
    let (ox, oy) = (rect.left() + 12.0, rect.center().y + total as f32 * s / 2.0);
    let at = |q: [f64; 2]| pos2(ox + q[0] as f32 * s, oy - q[1] as f32 * s);
    // Each wall as (bottom, top, top chamfer, bottom chamfer).
    let walls = if tube { vec![(th + gap, total, ht, 0.0), (0.0, th, 0.0, hb)] } else { vec![(0.0, th, ht, hb)] };
    let painter = ui.painter_at(rect);
    let (fill, line) = (t.end_plate_mating.gamma_multiply(0.25), Stroke::new(1.0, t.end_plate_mating));
    for (y0, y1, ct, cb) in walls {
        let left = [[0.0, y0], [0.0, y1], [e - r - ct, y1], [e - r, y1 - ct], [e - r, y0 + cb], [e - r - cb, y0]];
        let right = [[e + r + cb, y0], [e + r, y0 + cb], [e + r, y1 - ct], [e + r + ct, y1], [x, y1], [x, y0]];
        for piece in [left, right] {
            painter.add(Shape::convex_polygon(piece.into_iter().map(at).collect(), fill, line));
        }
    }
    let centre = at([e, 0.0]).x;
    painter.extend(Shape::dashed_line(&[pos2(centre, at([0.0, total]).y - 6.0), pos2(centre, oy + 6.0)], Stroke::new(0.8, t.text_dim), 6.0, 3.0));
    let font = FontId::proportional(t.font_micro);
    let top = at([0.0, total]).y - 4.0;
    painter.text(pos2(ox, top), egui::Align2::LEFT_BOTTOM, tr!(app, "ui.end_plate.profile_top_mating"), font.clone(), t.text_dim);
    painter.text(
        pos2(centre, at([0.0, total / 2.0]).y),
        egui::Align2::CENTER_CENTER,
        tr!(app, "ui.end_plate.profile_hole"),
        font.clone(),
        t.text_dim,
    );
    let thick = if tube {
        tr!(app, "ui.end_plate.two_walls", t = &fmt(th)).to_string()
    } else {
        tr!(app, "ui.end_plate.profile_thick", t = &fmt(th)).to_string()
    };
    painter.text(pos2(rect.right() - 8.0, top), egui::Align2::RIGHT_BOTTOM, thick, font, t.text_dim);
}

#[cfg(test)]
#[path = "end_plate_canvas_tests.rs"]
mod tests;
