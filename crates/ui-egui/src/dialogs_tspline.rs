//! T-spline Surface (#446): the form that makes one, a flat grid of control points on a plane. The
//! command (`surface.tspline`) checks the sizes; the form reads its fields and the picked plane,
//! which it needs before anything shows. Sides other than 4 make a polygon round a star point:
//! Width and Height are then its ellipse's, and each side's kite has the
//! squares along X both ways, so Squares along Y is hidden.
//! Editing one afterwards is `tspline_edit`.
//!
//! Start: Flat or Opening (a choice in the tool's options, no new
//! button). Opening fills the opening the picked edges close round (`surface.tspline.fill`): the
//! rim is picked with the edge pick, Tangent Chain bringing in the edges that run on smoothly, until
//! it closes; Smoothness is how the fill meets the faces beside the rim (Tangent by default),
//! Spans the cage squares along each side of a region, and Join sews it into the body. Enter
//! applies and Esc backs out, as in every tool; the kernel's refusal shows as the tool's message.
//! The rim's markers (`tspline_rim`) show where the grid turns: a plain click on a picked rim edge
//! marks it there, Ctrl or Shift+click unpicks the edge as in any pick, a marker drags along the
//! rim, and its right-click makes it a corner, straight, or takes it away.
//! Face replaces a picked face (`surface.tspline.replace`): Smoothness is as the
//! old face met its neighbours unless chosen, and once the preview has built, the panel says how
//! closely the new surface follows the old face, in the design's unit.
use crate::{
    SolveApp,
    dialogs::{Kind, tool_body::ToolBody},
    selection::{EDGES, FACES, PLANAR_FACES, PLANES, SelInput, SelectionExt as _, items, point_value as pt},
    tool_form::Field,
    tspline_rim::{self, Marker, Origin, RimDrag},
};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::kernel::{Builds as _, Construction, Continuity};

/// The degrees the form offers, in its order: (degree, message id of its name).
const DEGREES: [(usize, &str); 2] = [(3, "ui.tspline.degree_cubic"), (1, "ui.tspline.degree_linear")];
/// The side counts the form offers, the document's own ([`solidcraft_engine::doc::tspline_surface::SIDES`]):
/// 4 is the rectangle, the others a polygon round a star point.
const SIDE_COUNTS: std::ops::RangeInclusive<usize> = solidcraft_engine::doc::tspline_surface::SIDES;
/// [`SIDE_COUNTS`] as the kit's count field takes it.
const SIDES: std::ops::RangeInclusive<i64> = (*SIDE_COUNTS.start() as i64)..=(*SIDE_COUNTS.end() as i64);
/// The starts the form offers, in its order: (message id of its name). Flat is a grid on a plane,
/// Opening a fill of the opening picked edges close round.
const STARTS: [&str; 3] = ["ui.tspline.start_flat", "ui.tspline.start_opening", "ui.tspline.start_face"];
/// [`STARTS`]' Opening.
const OPENING: usize = 1;
/// [`STARTS`]' Face: a face replaced.
const FACE: usize = 2;
/// How a replacement meets the face's neighbours, in the form's order: as the old face did, then
/// each order.
const REPLACE_ORDERS: [(Option<Continuity>, &str); 4] = [
    (None, "ui.tspline.replace_as_face"),
    (Some(Continuity::G0), "ui.continuity_position"),
    (Some(Continuity::G1), "ui.continuity_tangent"),
    (Some(Continuity::G2), "ui.continuity_curvature"),
];
/// The spans a fill takes, as the kit's count field takes them (the kernel's own range).
const FILL_SPANS: std::ops::RangeInclusive<i64> =
    (*solidcraft_engine::kernel::tspline::FILL_SPANS.start() as i64)..=(*solidcraft_engine::kernel::tspline::FILL_SPANS.end() as i64);

#[derive(Clone, Debug)]
pub struct Tspline {
    pub width: String,
    pub height: String,
    pub spans_x: String,
    pub spans_y: String,
    /// An index into `DEGREES`.
    pub degree: usize,
    pub centred: bool,
    /// The number of sides, 3 to 8: 4 is the rectangle.
    pub sides: String,
    /// An index into `STARTS`: Flat or Opening.
    pub start: usize,
    /// How an Opening's fill meets the faces beside its rim.
    pub order: Continuity,
    /// An Opening's spans along each side of a region.
    pub fill_spans: String,
    /// Sew an Opening's fill into its body.
    pub join: bool,
    /// An index into `REPLACE_ORDERS`: how a replacement meets the face's neighbours.
    pub replace_order: usize,
    /// A replacement's spans along each side of a region.
    pub replace_spans: String,
    /// An Opening's marks on the rim, each a point and whether it makes a corner (else it makes a
    /// corner straight): a click on a picked rim edge adds one ([`click`]), a marker's drag moves
    /// it and its menu changes it ([`overlay`], [`set_mark`]).
    pub marks: Vec<(cad_values::Vec3, bool)>,
    /// The marker under the pointer: what a right-click opens the menu of.
    pub(crate) hover: Option<Marker>,
    /// The marker the open menu is for.
    pub(crate) menu: Option<Marker>,
    /// The marker drag in progress.
    pub(crate) drag: Option<RimDrag>,
    /// The marks before the last change, until the preview answers for the new ones: where the
    /// fill is refused with them, they go back ([`settle`]).
    pub(crate) dropped: Option<Vec<(cad_values::Vec3, bool)>>,
}

impl Default for Tspline {
    fn default() -> Self {
        Self {
            width: "100 mm".into(),
            height: "100 mm".into(),
            spans_x: "4".into(),
            spans_y: "4".into(),
            degree: 0,
            centred: true,
            sides: "4".into(),
            start: 0,
            order: Continuity::G1,
            fill_spans: "2".into(),
            join: true,
            replace_order: 0,
            replace_spans: "4".into(),
            marks: Vec::new(),
            hover: None,
            menu: None,
            drag: None,
            dropped: None,
        }
    }
}

/// The pick inputs of start `start`: a plane for Flat, the rim's edges for Opening, with the Tangent
/// Chain switch (off at first: a solid's edges round a pocket are picked one by one until the rim
/// closes).
fn inputs(start: usize) -> Vec<SelInput> {
    if start == OPENING {
        vec![SelInput::new("ui.tspline.rim", EDGES, true).chains().open_loops().tip("ui.tspline.rim_tip")]
    } else if start == FACE {
        vec![SelInput::new("ui.tspline.face", FACES, false).tip("ui.tspline.face_tip")]
    } else {
        vec![SelInput::new("Plane", PLANES | PLANAR_FACES, false)]
    }
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "surface.tspline").then(|| (Kind::Tspline(Tspline::default()), inputs(0)))
}

/// The marks stand on the picked rim, and go with it.
fn forget_marks(k: &mut Tspline) {
    k.marks.clear();
    (k.hover, k.menu, k.drag, k.dropped) = (None, None, None, None);
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Tspline, picks: &mut Vec<SelInput>) -> bool {
    let doc = &app.session.doc;
    let eval = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
    let was = k.start;
    // By message id, which the kit shows in the user's language (and the scenarios name).
    host.show([Field::choice("tspline_start", "ui.tspline.start", &mut k.start, &STARTS)]);
    // Another start picks other things: a plane, or the rim's edges.
    if k.start != was {
        *picks = inputs(k.start);
        forget_marks(k);
    }
    if k.start == OPENING && !k.marks.is_empty() && picks.first().is_none_or(|i| i.items.is_empty()) {
        forget_marks(k);
    }
    if k.start == OPENING {
        let rim_picked = picks.first().is_some_and(|i| !i.items.is_empty());
        return opening_rows(app, host, k, rim_picked);
    }
    if k.start == FACE {
        return face_rows(app, host, k);
    }
    let mut enter = host.show([
        Field::positive("tspline_width", tr!(app, "ui.tspline.width"), &mut k.width, ""),
        Field::positive("tspline_height", tr!(app, "ui.tspline.height"), &mut k.height, ""),
    ]);
    enter |= host.show([Field::control(
        "tspline_sides",
        crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.sides"), value: &mut k.sides, range: SIDES, evaluate: &eval },
    )]);
    enter |= host.show([Field::control(
        "tspline_spans_x",
        crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.spans_x"), value: &mut k.spans_x, range: 1..=64, evaluate: &eval },
    )]);
    // A polygon's kites have as many squares each way: one count.
    if !polygon(eval(&k.sides)) {
        enter |= host.show([Field::control(
            "tspline_spans_y",
            crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.spans_y"), value: &mut k.spans_y, range: 1..=64, evaluate: &eval },
        )]);
    }
    let names: Vec<&str> = DEGREES.iter().map(|(_, id)| app.tr_by_id(id)).collect();
    enter |= host.show([
        Field::choice("tspline_degree", tr!(app, "ui.tspline.degree"), &mut k.degree, &names),
        Field::toggle("tspline_centred", tr!(app, "ui.tspline.centred"), &mut k.centred),
    ]);
    enter
}

/// Whether the form's cage is linear (Degree 1).
fn linear(k: &Tspline) -> bool {
    DEGREES.get(k.degree).is_some_and(|d| d.0 == 1)
}

/// An Opening's rows: Degree, Smoothness, Spans and Join, and once the rim is picked, how to mark
/// it; true when Enter was pressed in a field.
fn opening_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Tspline, rim_picked: bool) -> bool {
    let doc = &app.session.doc;
    let eval = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
    let names: Vec<&str> = DEGREES.iter().map(|(_, id)| app.tr_by_id(id)).collect();
    host.show([Field::choice("tspline_degree", tr!(app, "ui.tspline.degree"), &mut k.degree, &names)]);
    // A linear cage meets its rim at Touch only, shown so while it is linear; the user's own choice
    // (Tangent unless changed) is kept for when it is cubic again.
    if linear(k) {
        let mut touch = Continuity::G0;
        crate::dialogs_surface::continuity_row(host, "ui.tspline.fill_smoothness", "tspline_fill_order", &mut touch, &[Continuity::G0]);
    } else {
        let offered = Construction::TsplineAttach.offered();
        crate::dialogs_surface::continuity_row(host, "ui.tspline.fill_smoothness", "tspline_fill_order", &mut k.order, &offered);
    }
    let mut enter = host.show([Field::control(
        "tspline_fill_spans",
        crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.fill_spans"), value: &mut k.fill_spans, range: FILL_SPANS, evaluate: &eval },
    )]);
    enter |= host.show([Field::toggle("tspline_fill_join", tr!(app, "ui.tspline.fill_join"), &mut k.join)]);
    // The rim's markers are on the canvas: the panel says what they do.
    if rim_picked {
        let hint = tr!(app, "ui.tspline.rim_marks_hint").to_string();
        host.show([Field::hint("tspline_fill_marks", &hint)]);
    }
    enter
}

/// A Face's rows: Degree, Smoothness (as the old face by default), Spans, and once the preview has
/// built, how closely the new surface follows the old face, in the design's unit; true when Enter
/// was pressed in a field.
fn face_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Tspline) -> bool {
    let doc = &app.session.doc;
    let eval = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
    let names: Vec<&str> = DEGREES.iter().map(|(_, id)| app.tr_by_id(id)).collect();
    host.show([Field::choice("tspline_degree", tr!(app, "ui.tspline.degree"), &mut k.degree, &names)]);
    // A linear cage meets the neighbours at Touch only, shown so; the user's choice is kept for
    // when it is cubic again.
    if linear(k) {
        let mut touch = 0;
        host.show([Field::choice("tspline_replace_order", "ui.tspline.fill_smoothness", &mut touch, &["ui.continuity_position"])]);
    } else {
        let orders: Vec<&str> = REPLACE_ORDERS.iter().map(|(_, id)| *id).collect();
        host.show([Field::choice("tspline_replace_order", "ui.tspline.fill_smoothness", &mut k.replace_order, &orders)]);
    }
    let enter = host.show([Field::control(
        "tspline_replace_spans",
        crate::tool_form::Control::Count {
            label: tr!(app, "ui.tspline.fill_spans"),
            value: &mut k.replace_spans,
            range: FILL_SPANS,
            evaluate: &eval,
        },
    )]);
    // The preview's reply: how closely the new surface follows the old face.
    if let Some(worst) = app.preview.report.as_ref().and_then(|r| r.get("fit")).and_then(|f| f.get("worst")).and_then(Value::as_f64) {
        let within = crate::length_input::shown(doc, worst);
        let line = tr!(app, "ui.tspline.fit_within", worst = &within).to_string();
        host.show([Field::status("tspline_fit", &line)]);
    }
    enter
}

/// A field's value in mm (or a plain number), as the document evaluates it.
fn value(app: &SolveApp, text: &str, kind: ValueKind, label: &str) -> Result<f64, String> {
    crate::length_input::eval(&app.session.doc, text, kind).map_err(|e| format!("{}: {e}", app.tr_by_id(label)))
}

/// Whether a Sides value (as the document evaluates it) makes a polygon: a side count other than 4.
/// A value not yet readable is the rectangle's, so the form keeps its fields.
fn polygon(sides: Option<f64>) -> bool {
    sides.map(f64::round).is_some_and(|n| n != 4.0 && (*SIDE_COUNTS.start() as f64..=*SIDE_COUNTS.end() as f64).contains(&n))
}

/// A whole number of sides from 3 to 8.
fn sides(app: &SolveApp, text: &str) -> Result<usize, String> {
    let label = "ui.tspline.sides";
    let n = value(app, text, ValueKind::Unitless, label)?.round();
    if (*SIDE_COUNTS.start() as f64..=*SIDE_COUNTS.end() as f64).contains(&n) { Ok(n as usize) } else { Err(format!("{}: {n}", app.tr_by_id(label))) }
}

/// A whole number of spans from 1 to 64.
fn spans(app: &SolveApp, text: &str, label: &str) -> Result<usize, String> {
    let n = value(app, text, ValueKind::Unitless, label)?.round();
    if (1.0..=64.0).contains(&n) { Ok(n as usize) } else { Err(format!("{}: {n}", app.tr_by_id(label))) }
}

/// An Opening's fill: the rim's edges as picked, with the form's choices.
fn fill_command(app: &SolveApp, k: &Tspline, picks: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let degree = DEGREES.get(k.degree).map_or(3, |d| d.0);
    let rim = items(picks, 0);
    let edges: Vec<Value> = rim.edge_points().into_iter().map(pt).collect();
    if edges.is_empty() {
        return Err(tr!(app, "ui.tspline.pick_rim").to_string());
    }
    let label = "ui.tspline.fill_spans";
    let n = value(app, &k.fill_spans, ValueKind::Unitless, label)?.round();
    if !(*FILL_SPANS.start() as f64..=*FILL_SPANS.end() as f64).contains(&n) {
        return Err(format!("{}: {n}", app.tr_by_id(label)));
    }
    let order = if linear(k) { Continuity::G0 } else { k.order };
    let mut params = json!({"edges": edges, "spans": n as usize, "degree": degree, "order": order.as_str(), "join": k.join});
    if !k.marks.is_empty() {
        let corners: Vec<Value> =
            k.marks.iter().map(|(at, corner)| json!({"at": [at.x, at.y, at.z], "as": if *corner { "corner" } else { "straight" }})).collect();
        params["corners"] = json!(corners);
    }
    // The body, when every edge picked is on it; picks on several bodies go without one, so the
    // command refuses them with its tip (stitch them first).
    let mut bodies = rim.iter().filter_map(|x| if let Sel::Edge { body, .. } = x { Some(body) } else { None });
    if let Some(first) = bodies.next()
        && bodies.all(|b| b == first)
    {
        params["body"] = json!(first);
    }
    Ok(vec![("surface.tspline.fill".into(), params)])
}

/// A Face's replacement: the face picked, with the form's choices.
fn replace_command(app: &SolveApp, k: &Tspline, picks: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let degree = DEGREES.get(k.degree).map_or(3, |d| d.0);
    let Some((body, point)) =
        items(picks, 0).iter().find_map(|x| if let Sel::Face { body, point, .. } = x { Some((body.clone(), *point)) } else { None })
    else {
        return Err(tr!(app, "ui.tspline.pick_face").to_string());
    };
    let label = "ui.tspline.fill_spans";
    let n = value(app, &k.replace_spans, ValueKind::Unitless, label)?.round();
    if !(*FILL_SPANS.start() as f64..=*FILL_SPANS.end() as f64).contains(&n) {
        return Err(format!("{}: {n}", app.tr_by_id(label)));
    }
    let mut params = json!({"face": pt(point), "body": body, "spans": n as usize, "degree": degree});
    // As the old face by default (left out); a linear cage at Touch.
    let order = if linear(k) { Some(Continuity::G0) } else { REPLACE_ORDERS.get(k.replace_order).and_then(|(g, _)| *g) };
    if let Some(order) = order {
        params["order"] = json!(order.as_str());
    }
    Ok(vec![("surface.tspline.replace".into(), params)])
}

pub fn commands(app: &SolveApp, k: &Tspline, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if k.start == OPENING {
        return fill_command(app, k, inputs);
    }
    if k.start == FACE {
        return replace_command(app, k, inputs);
    }
    let degree = DEGREES.get(k.degree).map_or(3, |d| d.0);
    let n = sides(app, &k.sides)?;
    let along_x = spans(app, &k.spans_x, "ui.tspline.spans_x")?;
    // A polygon's kites read the squares along X only; the hidden Y count is not asked for.
    let along_y = if n == 4 { spans(app, &k.spans_y, "ui.tspline.spans_y")? } else { along_x };
    let mut params = json!({
        "size": [value(app, &k.width, ValueKind::Length, "ui.tspline.width")?, value(app, &k.height, ValueKind::Length, "ui.tspline.height")?],
        "spans": [along_x, along_y],
        "degree": degree,
        "centred": k.centred,
    });
    // Four sides is the command's own default: left out, as before the option.
    if n != 4 {
        params["sides"] = json!(n);
    }
    // The picked plane or planar face: the grid has no place before it.
    let sel = inputs.first().and_then(|i| i.items.first()).ok_or_else(|| tr!(app, "ui.tspline.pick_plane").to_string())?;
    params["plane"] = crate::dialogs::plane_value(&app.session, Some(sel)).ok_or_else(|| tr!(app, "ui.tspline.pick_plane").to_string())?;
    Ok(vec![("surface.tspline".into(), params)])
}

/// Whether two marks are one place: within a hair (mm), as a marker gives the mark's own point.
fn same_place(a: cad_values::Vec3, b: cad_values::Vec3) -> bool {
    let d = a - b;
    d.x.abs().max(d.y.abs()).max(d.z.abs()) <= 1e-4
}

/// A point of the reply.
fn reply_point(v: &Value) -> Option<cad_values::Vec3> {
    Some(cad_values::Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?))
}

/// The markers of an Opening or a Face on the canvas: the form's marks, and once a preview has
/// built, its layout's corners and turns (from the reply the preview keeps,
/// `crate::preview::PreviewState::report`).
fn shown_markers(app: &SolveApp, proj: &crate::viewport::Proj, k: &Tspline) -> Vec<Marker> {
    let layout = if app.preview.active && !app.preview.rolled_back { app.preview.report.as_ref().and_then(|r| r.get("layout")) } else { None };
    let list = |key: &str| -> Vec<cad_values::Vec3> {
        layout.and_then(|l| l.get(key)).and_then(Value::as_array).map(|a| a.iter().filter_map(reply_point).collect()).unwrap_or_default()
    };
    // The reply's own points: a degenerate corner is one of the corners, given again.
    let touching: Vec<cad_values::Vec3> = layout
        .and_then(|l| l.get("degenerate_corners"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| reply_point(c.get("at")?)).collect())
        .unwrap_or_default();
    let marks = if k.start == OPENING { k.marks.as_slice() } else { &[] };
    tspline_rim::markers(proj, marks, &list("corners"), &touching, &list("split_points"))
}

/// The picked rim edges as the view draws them: each one's display polyline (world), what a
/// marker drags along.
fn rim_polylines(app: &SolveApp, d: &crate::dialogs::Dialog) -> Vec<Vec<cad_values::Vec3>> {
    let st = crate::open_meshing::session_world(&app.session);
    items(&d.inputs, 0)
        .iter()
        .filter_map(|x| match x {
            Sel::Edge { body, index, .. } => st.body(body)?.mesh().edges.get(*index).cloned(),
            _ => None,
        })
        .collect()
}

/// Whether `d` is an Opening whose rim takes marks now (not while OK computes).
fn marking<'a>(app: &SolveApp, d: &'a crate::dialogs::Dialog) -> Option<&'a Tspline> {
    match &d.kind {
        Kind::Tspline(k) if k.start == OPENING && app.applying.is_none() => Some(k),
        _ => None,
    }
}

/// A click in the view while an Opening is open, before the view picks with it: on a rim marker it
/// is the marker's (a turn the layout chose becomes a mark; a mark drags, and its right-click has
/// the menu), and a plain click on a rim edge already picked marks the rim at the point clicked
/// (`hit`, the view's own edge pick under the pointer, at its point there). Any other click picks
/// as always: an edge not yet picked is picked, and the selection's add or toggle keys (Ctrl or
/// Shift) on a picked edge unpick it. Whether the click was taken.
pub(crate) fn click(app: &mut SolveApp, proj: &crate::viewport::Proj, p: egui::Pos2, hit: Option<&crate::viewport::Hit>, add: bool) -> bool {
    let Some(d) = app.dialog.as_ref() else { return false };
    let Some(k) = marking(app, d) else { return false };
    let markers = shown_markers(app, proj, k);
    if let Some(n) = tspline_rim::under(proj, &markers, p) {
        // A turn the layout chose is pinned as a mark there; a mark or a rim corner keeps the
        // click (it drags, and right-clicks for its menu).
        if let Some(m) = markers.get(n).copied().filter(|m| m.origin == Origin::Turn) {
            set_mark(app, m, "corner");
        }
        return true;
    }
    if add {
        return false;
    }
    let Some(crate::viewport::Hit::Edge { body, index, point, .. }) = hit else { return false };
    let rim = items(&d.inputs, 0);
    if !rim.iter().any(|r| matches!(r, Sel::Edge { body: b, index: i, .. } if b == body && i == index)) {
        return false;
    }
    let at = *point;
    let taken = tspline_rim::taken(proj, &k.marks, None, at);
    if taken {
        let words = tr!(app, "ui.tspline.rim_mark_taken").to_string();
        app.set_status(words, true);
        return true;
    }
    if let Some(Kind::Tspline(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        k.dropped = Some(k.marks.clone());
        k.marks.push((at, true));
    }
    true
}

/// Whether the pointer at `p` is on an Opening's rim marker, or one is being dragged: the marker
/// takes it before the view's navigation ([`crate::canvas::owns_pointer`]).
pub(crate) fn owns_pointer(app: &SolveApp, proj: &crate::viewport::Proj, p: egui::Pos2) -> bool {
    let Some(d) = app.dialog.as_ref() else { return false };
    let Some(k) = marking(app, d) else { return false };
    k.drag.is_some() || tspline_rim::under(proj, &shown_markers(app, proj, k), p).is_some()
}

/// A right-click on an Opening's rim marker: its menu (Corner, Straight, Remove). False elsewhere.
pub(crate) fn open_menu(app: &mut SolveApp, at: egui::Pos2) -> bool {
    let Some(Kind::Tspline(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return false };
    if k.start != OPENING {
        return false;
    }
    let Some(m) = k.hover else { return false };
    k.menu = Some(m);
    crate::context_menu::open_for(app, at, crate::context_menu::Target::TsplineRimMark);
    true
}

/// A right-click on a marker a drag moves: the drag's handle takes the press before the view does, so
/// the marker's menu opens from here ([`open_menu`]), as in the fill's cage editor.
pub(crate) fn marks_menu(app: &mut SolveApp, ui: &egui::Ui) {
    let Some(at) = ui.input(|i| if i.pointer.secondary_clicked() { i.pointer.interact_pos() } else { None }) else { return };
    if crate::mouse_gesture::took_press(app) || crate::select_other::holding(app) {
        return;
    }
    // Not through a menu or a window that lies over the marker.
    if ui.rect_contains_pointer(egui::Rect::from_center_size(at, egui::Vec2::splat(1.0))) {
        open_menu(app, at);
    }
}

/// The marker menu's row for an Opening: `corner` or `straight` makes the place a mark of that
/// kind (a layout's turn or corner becomes one), `none` takes the mark away. The preview lays the
/// rim out again; where it is refused, the marks go back ([`settle`]).
pub(crate) fn set_mark(app: &mut SolveApp, m: Marker, word: &str) {
    if let Some(Kind::Tspline(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        mark_as(k, m, word);
    }
}

/// [`set_mark`] on the form itself.
fn mark_as(k: &mut Tspline, m: Marker, word: &str) {
    let before = k.marks.clone();
    let there = k.marks.iter().position(|(at, _)| same_place(*at, m.at));
    match (there, word) {
        (Some(i), "none") => {
            k.marks.remove(i);
        }
        (Some(i), word) => {
            if let Some(mark) = k.marks.get_mut(i) {
                mark.1 = word == "corner";
            }
        }
        // A rim corner is a corner already: only Straight marks it.
        (None, "straight") => k.marks.push((m.at, false)),
        (None, "corner") if m.origin == Origin::Turn => k.marks.push((m.at, true)),
        _ => {}
    }
    if k.marks != before {
        k.dropped = Some(before);
    }
    k.menu = None;
}

/// The preview's answer to the marks' last change, once it has one: where the fill is refused
/// with them, they go back as they were and the reason shows on the status line, as a refused
/// command's does. Another change since, or no preview, forgets it.
fn settle(app: &mut SolveApp, k: &mut Tspline, enabled: bool) {
    let Some(before) = k.dropped.as_ref() else { return };
    if !enabled {
        k.dropped = None;
        return;
    }
    let Some(answer) = app.preview.answer() else { return };
    let why = answer.err().map(str::to_string);
    let before = before.clone();
    k.dropped = None;
    if let Some(why) = why {
        k.marks = before;
        let words = tr!(app, "ui.tspline.rim_mark_refused", reason = &why).to_string();
        app.set_status(words, true);
    }
}

/// An Opening's rim markers on the canvas, over the rim (and a Face's layout markers): the form's
/// marks filled, the layout's corners and turns hollow (a corner where the fill only touches in the
/// warning colour). A mark or a turn drags along the picked rim edges and becomes a mark where it
/// is let go; a hovered marker says what it does. Nothing of the layout shows until a preview of
/// the fill has built.
pub(crate) fn overlay(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &mut crate::dialogs::Dialog) {
    let enabled = d.preview_enabled;
    if let Kind::Tspline(k) = &mut d.kind {
        settle(app, k, enabled);
    }
    let Kind::Tspline(k) = &d.kind else { return };
    if !(k.start == OPENING || k.start == FACE) {
        return;
    }
    let mut markers = shown_markers(app, proj, k);
    let Some(k) = marking(app, d) else {
        // A Face's layout, or OK computing: shown, not handled.
        tspline_rim::draw(painter, proj, &markers, None, None, "tspline_fill:");
        if let Kind::Tspline(k) = &mut d.kind {
            k.hover = None;
            k.drag = None;
        }
        return;
    };
    let rim = rim_polylines(app, d);
    let (pointer, press) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten()));
    let mut hovered = if k.drag.is_none() { press.or(pointer).and_then(|p| tspline_rim::under(proj, &markers, p)) } else { None };
    // The drag's handle takes a press on the marker the last frame showed. Where the preview that
    // comes with this frame moves the layout's turns, that marker is gone from `markers`: the press
    // is still its, or the click would be lost.
    if hovered.is_none()
        && k.drag.is_none()
        && let Some(m) = k.hover.filter(|m| m.origin == Origin::Turn)
        && ui.input(|i| i.pointer.primary_pressed())
        && press.or(pointer).is_some_and(|p| tspline_rim::under(proj, &[m], p).is_some())
    {
        hovered = Some(markers.len());
        markers.push(m);
    }
    // The same for one held already: it stays shown until it is let go.
    if let Some(g) = k.drag.filter(|g| !markers.contains(&g.from)) {
        markers.push(g.from);
    }
    let id = egui::Id::unique("sc_tspline_fill_rim_drag");
    let (drag, moved, escaped) = tspline_rim::drag(ui, proj, id, &markers, &rim, k.drag, hovered);
    // Where a plain click would mark the rim: the rim point under the pointer, off the markers.
    let ghost = match (drag, hovered, pointer) {
        (None, None, Some(p)) if !ui.input(|i| i.pointer.any_down()) => {
            tspline_rim::nearest_on_rim(proj, &rim, p).filter(|(_, off)| *off <= tspline_rim::RIM_REACH).map(|(at, _)| at)
        }
        _ => None,
    };
    if let Some(at) = ghost {
        tspline_rim::draw_ghost(painter, proj, at);
    }
    tspline_rim::draw(painter, proj, &markers, hovered, drag.as_ref(), "tspline_fill:");
    if let Some(m) = hovered.and_then(|n| markers.get(n)).filter(|_| drag.is_none() && !ui.input(|i| i.pointer.any_down())) {
        let words = tspline_rim::tip_words(app, *m);
        tspline_rim::show_tip(ui, painter, egui::Id::unique("tspline_fill_marker_tip"), "tspline_fill:touch_tip", words);
    }
    // A drop on another mark is refused here, and the marker snaps back.
    let refused = moved.is_some_and(|g| {
        let besides = match g.from.origin {
            Origin::Mark { .. } => Some(g.from.at),
            _ => None,
        };
        tspline_rim::taken(proj, &k.marks, besides, g.to)
    });
    if escaped {
        app.esc_handled = true;
    }
    if refused {
        let words = tr!(app, "ui.tspline.rim_mark_taken").to_string();
        app.set_status(words, true);
    }
    let hover = hovered.and_then(|n| markers.get(n).copied());
    let Kind::Tspline(k) = &mut d.kind else { return };
    // A plain click on a turn the layout chose pins it as a mark, as the same click does before the
    // preview has shown its turns. The drag's handle takes the press, so the view's own click never
    // comes to [`click`].
    let clicked = k.drag.filter(|g| drag.is_none() && !escaped && g.from.origin == Origin::Turn && ui.input(|i| i.pointer.primary_clicked()));
    if let Some(g) = clicked {
        k.drag = None;
        k.hover = hover;
        mark_as(k, g.from, "corner");
        return;
    }
    k.drag = drag;
    k.hover = hover;
    let Some(g) = moved.filter(|_| !refused) else { return };
    let before = k.marks.clone();
    match g.from.origin {
        Origin::Mark { .. } => {
            if let Some(mark) = k.marks.iter_mut().find(|(at, _)| same_place(*at, g.from.at)) {
                mark.0 = g.to;
            }
        }
        // A layout's turn let go elsewhere: a mark there.
        _ => k.marks.push((g.to, true)),
    }
    if k.marks != before {
        k.dropped = Some(before);
    }
}
