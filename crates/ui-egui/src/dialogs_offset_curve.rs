//! The Offset Curve dialog (#22414): `surface.offset_curve` from the SURFACE tab while a sketch is
//! being edited. Picks: the face (where it is clicked also picks the side, for a curve inside the
//! face) and the edge of that face, or curve of another sketch lying on it, to offset from. Values:
//! the distance, Flip (a curve's other side), whether the curve continues across smooth edges
//! (#35317), Measure (along the face or in a straight line, #34047) and the fit tolerance (empty:
//! the command's default). The curve is previewed live; the command's refusals show in the dialog
//! and leave the sketch as it was. After OK the status line gives the deviation the command reports.
//!
//! An offset curve is a link of its sketch, not a feature of its own: Edit Offset Curve (the
//! context menu of its 3D curve) reopens the dialog with the link's stored values, and OK changes
//! that link in place (`surface.offset_curve`'s `link`). The dialog computes nothing: the lengths
//! are the design's expressions evaluated to mm (a distance naming a parameter goes as typed, and
//! the curve follows it), the rest is the command's.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::sketch::{FaceOffsetMeasure, LinkSource};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::selection::{EDGES, FACES, SKETCH_LINES, SelInput, items};
use crate::tool_form::Field;

/// The command the dialog runs.
pub const COMMAND: &str = "surface.offset_curve";

/// The second pick's label (and its row's handle): what the curve is offset from.
pub const FROM: &str = "ui.offset_curve_from";

/// The switch for running on across smooth edges: its label (and its handle).
pub const ACROSS: &str = "ui.offset_curve_across";

/// The Measure row's label, and what it offers in the order it lists them.
pub const MEASURE: &str = "ui.offset_curve_measure";
const MEASURES: [(&str, FaceOffsetMeasure); 2] =
    [("ui.offset_curve_measure_surface", FaceOffsetMeasure::Surface), ("ui.offset_curve_measure_straight", FaceOffsetMeasure::Straight)];

/// The dialog's values.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetCurveOpts {
    /// How far, as typed (an expression of the design).
    pub distance: String,
    /// From a curve on the face: to the other side of it than the picked face point.
    pub flip: bool,
    /// Whether the curve runs on where another face continues the picked one smoothly; off, it is
    /// cut at the edge of the picked face.
    pub across: bool,
    /// Whether the distance is along the face or in a straight line.
    pub measure: FaceOffsetMeasure,
    /// How far the fitted curve may be from the true offset; empty for the command's default.
    pub tolerance: String,
    /// The link changed on OK when an existing offset curve is edited; `None` adds one.
    pub link: Option<String>,
}

impl OffsetCurveOpts {
    /// A new offset curve's values: `distance` (the design unit's default) and the rest unset.
    pub fn new(distance: String) -> OffsetCurveOpts {
        OffsetCurveOpts { distance, flip: false, across: true, measure: FaceOffsetMeasure::default(), tolerance: String::new(), link: None }
    }
}

/// The picks: the face, and the edge or curve to offset from.
pub fn inputs() -> Vec<SelInput> {
    vec![SelInput::new("Face", FACES, false), SelInput::new(FROM, EDGES | SKETCH_LINES, false).tip("ui.offset_curve_from_tip")]
}

/// The rows after the picks: Distance, Tolerance, Flip, Continue across smooth edges and Measure.
/// True when Enter was pressed in a field.
pub(crate) fn rows(host: &mut impl ToolBody, o: &mut OffsetCurveOpts) -> bool {
    let hint = solidcraft_ui_text::tr("ui.offset_curve_tolerance_hint");
    let mut enter = render(host, [Field::expr("distance", "Distance", &mut o.distance, "")]);
    enter |= render(host, [Field::expr("tolerance", "Tolerance", &mut o.tolerance, hint)]);
    let mut measure = MEASURES.iter().position(|(_, m)| *m == o.measure).unwrap_or_default();
    let labels = MEASURES.map(|(label, _)| label);
    let options = vec![
        Field::toggle("flip", "Flip", &mut o.flip),
        Field::toggle("offset_curve_across", ACROSS, &mut o.across).with_help(solidcraft_ui_text::tr("ui.offset_curve_across_tip")),
        Field::choice("offset_curve_measure", MEASURE, &mut measure, &labels).with_help(solidcraft_ui_text::tr("ui.offset_curve_measure_tip")),
    ];
    render(host, [Field::section("offset_curve_options", "Options", true, options)]);
    if let Some((_, chosen)) = MEASURES.get(measure) {
        o.measure = *chosen;
    }
    enter
}

/// A length field's value in mm (the command takes numbers), or why not.
fn length(app: &SolveApp, label: &str, text: &str) -> Result<f64, String> {
    crate::length_input::no_definition(text, label)?;
    crate::length_input::eval(&app.session.doc, text.trim(), ValueKind::Length).map_err(|e| format!("{}: {e}", solidcraft_ui_text::tr_label(label)))
}

/// `surface.offset_curve`'s parameters from the dialog: the face point (and its body), what to
/// offset from, the distance and its measure, whether it runs on across smooth edges, and the
/// tolerance, Flip and the edited link when they are set.
pub fn command(app: &SolveApp, o: &OffsetCurveOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let Some(Sel::Face { body, point, .. }) = items(inputs, 0).first() else {
        return Err(solidcraft_ui_text::tr("ui.offset_curve_pick_face").to_string());
    };
    let from = match items(inputs, 1).first() {
        Some(Sel::Edge { body, point, .. }) => json!({"edge": [point.x, point.y, point.z], "body": body}),
        // A curve of the sketch being edited would offset into itself: the curve must be another's.
        Some(Sel::ExternalSketchCurve { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. })
            if Some(*sketch) == app.session.active_sketch =>
        {
            return Err(solidcraft_ui_text::tr("ui.offset_curve_other_sketch").to_string());
        }
        Some(Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { sketch: Some(sketch), id }) => json!({"sketch": sketch, "curve": id}),
        Some(Sel::SketchCurve { sketch: None, .. }) => return Err(solidcraft_ui_text::tr("ui.offset_curve_other_sketch").to_string()),
        _ => return Err(solidcraft_ui_text::tr("ui.offset_curve_pick_from").to_string()),
    };
    let distance = length(app, "Distance", &o.distance)?;
    // A distance naming a parameter goes as typed, so the curve keeps it and follows it (#34047).
    let typed = o.distance.trim();
    let distance = if solidcraft_engine::doc::expr::references(typed).is_empty() { json!(distance) } else { json!(typed) };
    let mut p = json!({"face": [point.x, point.y, point.z], "body": body, "from": from, "distance": distance});
    // Along the surface is said too: an edit that does not say it keeps the curve's own measure.
    p["measure"] = json!(o.measure);
    if !o.tolerance.trim().is_empty() {
        p["tolerance"] = json!(length(app, "Tolerance", &o.tolerance)?);
    }
    if o.flip {
        p["flip"] = json!(true);
    }
    // Said either way: an edit that does not say it keeps what the curve has.
    p["across_smooth_edges"] = json!(o.across);
    if let Some(link) = &o.link {
        p["link"] = json!(link);
    }
    Ok((COMMAND, p))
}

/// The dialog's values and picks for the offset curve `link` whose stored source is `source`:
/// its face and what it is offset from picked again where they are stored, its numbers in the
/// design's unit. `None` when `source` is not an offset curve.
pub fn for_link(app: &SolveApp, link: &str, source: &LinkSource) -> Option<(OffsetCurveOpts, Vec<SelInput>)> {
    let LinkSource::FaceOffset { body, at, from, distance, tolerance, flip, distance_expr, measure, across_smooth_edges, .. } = source else {
        return None;
    };
    let s = &app.session;
    let only = |b: &str| (!b.is_empty()).then_some(b.to_string());
    let face = crate::dialogs::face_sel_on(s, only(body).as_deref(), *at);
    let from = match from.as_ref() {
        LinkSource::Edge { body: of, at } => crate::dialogs::edge_sel_on(s, only(of).as_deref(), *at),
        LinkSource::SketchCurve { sketch, curve } => Some(Sel::ExternalSketchCurve { sketch: *sketch, id: curve.clone() }),
        _ => None,
    };
    let o = OffsetCurveOpts {
        distance: distance_expr.clone().unwrap_or_else(|| crate::length_input::model(&s.doc, *distance)),
        flip: *flip,
        across: *across_smooth_edges,
        measure: *measure,
        tolerance: tolerance.map(|t| crate::length_input::model(&s.doc, t)).unwrap_or_default(),
        link: Some(link.to_string()),
    };
    let mut ins = inputs();
    for (input, pick) in ins.iter_mut().zip([face, from]) {
        input.items = pick.into_iter().collect();
    }
    Some((o, ins))
}

/// The offset curve's link the selection is, when it is one 3D curve of the sketch being edited
/// that an offset curve made.
pub(crate) fn selected(app: &SolveApp) -> Option<String> {
    let [Sel::SketchCurve { id, sketch: None }] = app.session.selection.as_slice() else { return None };
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sid)?.sketch;
    let link = sk.wires.get(sk.wire_index(id)?)?.link.clone()?;
    matches!(sk.link(&link)?.source, LinkSource::FaceOffset { .. }).then_some(link)
}

/// Reopen the dialog on the offset curve `link` of the sketch being edited, with its stored
/// values; OK changes that link. False when there is no such offset curve.
pub fn edit(app: &mut SolveApp, link: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(source) = state.sketch(sid).and_then(|s| s.sketch.link(link)).map(|l| l.source.clone()) else { return false };
    let Some((o, ins)) = for_link(app, link, &source) else { return false };
    app.tool = None;
    app.dialog = Some(Dialog::new(Kind::Surface(Surf::OffsetCurve(o)), ins));
    true
}

/// What the status line says after OK: the deviation the command reports, and whether the face's
/// edge cut the curve short, then the first of its warnings (why it did not run on across a smooth
/// edge). `None` for a reply without a deviation.
pub fn status(reply: &Value) -> Option<String> {
    let deviation = reply.get("deviation").and_then(Value::as_f64)?;
    let id = if reply.get("clipped").and_then(Value::as_bool).unwrap_or(false) { "ui.offset_curve_done_clipped" } else { "ui.offset_curve_done" };
    let mut said = solidcraft_ui_text::format(id, &[("deviation", &format!("{deviation:.6}"))]);
    if let Some(w) = reply.get("warnings").and_then(Value::as_array).and_then(|w| w.first()).and_then(Value::as_str) {
        said.push(' ');
        said.push_str(w);
    }
    Some(said)
}

#[cfg(test)]
#[path = "dialogs_offset_curve_tests.rs"]
mod tests;
