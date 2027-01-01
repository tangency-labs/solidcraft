//! The Helix dialog: `sketch.helix` from the SKETCH tab's CREATE panel while a sketch is being
//! edited. Picks: the cylindrical or conical face to wind on, and the start and end points on it
//! (used when the start or end is a point). Values: what is given (turns, pitch, or both), the
//! start and end (an angle or a point), the revolutions, the pitch and which way the helix
//! winds. The helix is previewed live; the command's refusals show in the dialog and leave the
//! sketch as it was. After OK the status line gives the turns and pitch the helix made.
//!
//! A helix is a link of its sketch, not a feature of its own: Edit Helix (the context menu of its
//! 3D curve) reopens the dialog with the link's stored values, and OK changes that link in place
//! (`sketch.helix`'s `link`). The dialog computes nothing: the numbers are the design's
//! expressions evaluated to mm and degrees, the rest is the command's.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::sketch::{HelixDirection, HelixEnd, HelixInput, LinkSource};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::selection::{FACES, SelInput};
use crate::tool_form::Field;

/// The command the dialog runs.
pub const COMMAND: &str = "sketch.helix";

/// The input types, in the order of [`HelixOpts::input`].
const INPUTS: [&str; 3] = ["ui.helix_input_turns", "ui.helix_input_pitch", "ui.helix_input_turns_and_pitch"];
/// Start and end conditions, in the order of [`HelixOpts::start`] and [`HelixOpts::end`].
const CONDITIONS: [&str; 2] = ["ui.helix_condition_angle", "ui.helix_condition_point"];
/// Directions, in the order of [`HelixOpts::direction`].
const DIRECTIONS: [&str; 2] = ["ui.helix_clockwise", "ui.helix_counterclockwise"];

/// The dialog's values. Numbers are as typed (expressions of the design).
#[derive(Clone, Debug, PartialEq)]
pub struct HelixOpts {
    /// 0 turns, 1 pitch, 2 turns and pitch.
    pub input: usize,
    /// The revolutions asked for.
    pub turns: String,
    /// The pitch, a length per turn.
    pub pitch: String,
    /// 0 at an angle, 1 at a point (the start point pick).
    pub start: usize,
    pub start_angle: String,
    /// 0 at an angle, 1 at a point (the end point pick).
    pub end: usize,
    pub end_angle: String,
    /// 0 clockwise, 1 counter-clockwise.
    pub direction: usize,
    /// The link changed on OK when an existing helix is edited; `None` adds one.
    pub link: Option<String>,
}

impl HelixOpts {
    /// A new helix's values: 5 revolutions from 0 deg to 0 deg, clockwise, `pitch` (the design
    /// unit's default) shown for the pitch inputs.
    pub fn new(pitch: String) -> HelixOpts {
        HelixOpts {
            input: 0,
            turns: "5".into(),
            pitch,
            start: 0,
            start_angle: "0 deg".into(),
            end: 0,
            end_angle: "0 deg".into(),
            direction: 0,
            link: None,
        }
    }

    fn uses_turns(&self) -> bool {
        self.input != 1
    }

    fn uses_pitch(&self) -> bool {
        self.input != 0
    }
}

/// The face pick.
const FACE: &str = "ui.helix_face";
/// The start point pick, shown while the start is at a point.
const START_POINT: &str = "ui.helix_start_point";
/// The end point pick, shown while the end is at a point.
const END_POINT: &str = "ui.helix_end_point";

/// The picks a new helix starts with: the face. A start or end point pick shows under its
/// condition while that condition is a point ([`rows`]).
pub fn inputs() -> Vec<SelInput> {
    vec![SelInput::new(FACE, FACES, false).tip("ui.helix_face_tip")]
}

/// A start or end point pick, drawn under its condition.
fn point_input(label: &'static str) -> SelInput {
    SelInput::new(label, FACES, false).places().tip("ui.helix_point_tip").follows_control()
}

/// Show the point pick `label` while `on`, else hide it; a hidden pick is kept as a draft and
/// comes back with its point when the condition is a point again.
fn show_point(inputs: &mut Vec<SelInput>, active: &mut usize, drafts: &mut crate::dialogs::ModeDrafts, label: &'static str, on: bool) {
    drafts.pick_as(inputs, active, label, || point_input(label), on);
}

/// The picked items of the input `label`, none when it is hidden.
fn picked<'a>(inputs: &'a [SelInput], label: &str) -> &'a [Sel] {
    inputs.iter().find(|i| i.label == label).map_or(&[], |i| i.items.as_slice())
}

/// The rows after the face pick, with the point picks under their conditions. True when Enter
/// was pressed in a field.
pub(crate) fn rows(
    host: &mut impl ToolBody,
    o: &mut HelixOpts,
    inputs: &mut Vec<SelInput>,
    active: &mut usize,
    drafts: &mut crate::dialogs::ModeDrafts,
) -> bool {
    // Turns and pitch fix the height: the end can only be an angle.
    if o.input == 2 {
        o.end = 0;
    }
    render(host, [Field::choice("helix_input", "ui.helix_input", &mut o.input, &INPUTS)]);
    let mut enter = false;
    if o.uses_turns() {
        enter |= render(host, [Field::expr("turns", "ui.helix_revolutions", &mut o.turns, "")]);
    }
    if o.uses_pitch() {
        enter |= render(host, [Field::expr("pitch", "ui.helix_pitch", &mut o.pitch, "")]);
    }
    render(host, [Field::choice("helix_start", "ui.helix_start", &mut o.start, &CONDITIONS).reveals(&[START_POINT])]);
    show_point(inputs, active, drafts, START_POINT, o.start == 1);
    if o.start == 0 {
        enter |= render(host, [Field::expr("start_angle", "ui.helix_start_angle", &mut o.start_angle, "")]);
    }
    let end = Field::choice("helix_end", "ui.helix_end", &mut o.end, &CONDITIONS).enabled(o.input != 2).reveals(&[END_POINT]);
    render(host, [end]);
    show_point(inputs, active, drafts, END_POINT, o.end == 1);
    if o.end == 0 {
        enter |= render(host, [Field::expr("end_angle", "ui.helix_end_angle", &mut o.end_angle, "")]);
    }
    render(host, [Field::choice("helix_direction", "ui.helix_direction", &mut o.direction, &DIRECTIONS)]);
    enter
}

/// A field's value in the command's unit (mm or degrees), or why not.
fn value(app: &SolveApp, label: &str, text: &str, kind: ValueKind) -> Result<f64, String> {
    crate::length_input::no_definition(text, label)?;
    crate::length_input::eval(&app.session.doc, text.trim(), kind).map_err(|e| format!("{}: {e}", solidcraft_ui_text::tr_label(label)))
}

/// The degrees `sketch.helix` takes for the angle field `text`, which evaluated to `radians`. A
/// plain number of degrees (`33.3000000001 deg`, as the dialog shows a stored angle) is sent as
/// typed, every digit kept. Any other expression is sent as the shortest decimal whose radians
/// are the ones it evaluated to: `30 deg + 0 deg` gives 30, not 29.999999999999996.
fn degrees(text: &str, radians: f64) -> f64 {
    let typed = text.trim().strip_suffix("deg").or_else(|| text.trim().strip_suffix('°')).and_then(|n| n.trim().parse::<f64>().ok());
    if let Some(d) = typed.filter(|d| d.is_finite() && d.to_radians() == radians) {
        return d;
    }
    let d = radians.to_degrees();
    if !d.is_finite() {
        return d;
    }
    (0..17).filter_map(|digits| format!("{d:.digits$e}").parse::<f64>().ok()).find(|c| c.to_radians() == radians).unwrap_or(d)
}

/// Only the temporary command copy needs numeric angles. Leave the field's formula
/// intact for further pulls, and avoid copying a design for two literal angles.
pub(crate) fn stage_angles(app: &SolveApp, o: &mut HelixOpts, changes: &[(String, String)]) -> Result<(), String> {
    let mut angles = [(o.start, &mut o.start_angle, "ui.helix_start_angle"), (o.end, &mut o.end_angle, "ui.helix_end_angle")]
        .into_iter()
        .filter(|(mode, angle, _)| *mode == 0 && !solidcraft_engine::doc::expr::references(angle).is_empty())
        .peekable();
    if angles.peek().is_none() {
        return Ok(());
    }
    let mut doc = (*app.session.doc).clone();
    doc.change_params_atomic(changes).map_err(|e| e.to_string())?;
    for (_, angle, label) in angles {
        crate::length_input::no_definition(angle, label)?;
        let radians =
            crate::length_input::eval(&doc, angle, ValueKind::Angle).map_err(|e| format!("{}: {e}", solidcraft_ui_text::tr_label(label)))?;
        *angle = format!("{} deg", degrees(angle, radians));
    }
    Ok(())
}

/// A start or end condition: the angle typed, or the point picked in the input `pick`.
fn condition(app: &SolveApp, which: usize, label: &str, angle: &str, inputs: &[SelInput], pick: &str) -> Result<Value, String> {
    if which == 0 {
        return Ok(json!({"angle": degrees(angle, value(app, label, angle, ValueKind::Angle)?)}));
    }
    match picked(inputs, pick).first() {
        Some(Sel::Face { point, .. }) => Ok(json!({"point": [point.x, point.y, point.z]})),
        _ => Err(tr!("ui.helix_pick_point").to_string()),
    }
}

/// `sketch.helix`'s parameters from the dialog.
pub fn command(app: &SolveApp, o: &HelixOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let Some(Sel::Face { body, point, .. }) = picked(inputs, FACE).first() else {
        return Err(tr!("ui.helix_pick_face").to_string());
    };
    let input = ["turns", "pitch", "turns_and_pitch"].get(o.input).copied().unwrap_or("turns");
    let mut p = json!({"face": [point.x, point.y, point.z], "body": body, "input": input});
    if o.uses_turns() {
        p["turns"] = json!(value(app, "ui.helix_revolutions", &o.turns, ValueKind::Unitless)?);
    }
    if o.uses_pitch() {
        p["pitch"] = json!(value(app, "ui.helix_pitch", &o.pitch, ValueKind::Length)?);
    }
    p["start"] = condition(app, o.start, "ui.helix_start_angle", &o.start_angle, inputs, START_POINT)?;
    p["end"] = condition(app, if o.input == 2 { 0 } else { o.end }, "ui.helix_end_angle", &o.end_angle, inputs, END_POINT)?;
    p["direction"] = json!(if o.direction == 1 { "counterclockwise" } else { "clockwise" });
    if let Some(link) = &o.link {
        p["link"] = json!(link);
    }
    Ok((COMMAND, p))
}

/// The dialog's values and picks for the helix `link` whose stored source is `source`: its face
/// and points picked again where they are stored, its numbers in the design's units. `None` when
/// `source` is not a helix.
pub fn for_link(app: &SolveApp, link: &str, source: &LinkSource) -> Option<(HelixOpts, Vec<SelInput>)> {
    let LinkSource::Helix { body, at, helix } = source else { return None };
    let s = &app.session;
    let frame = s.helix_frame()?;
    // Link points belong to the sketch, even when the picked face belongs to another part.
    let world = crate::open_meshing::session_world(s);
    let shown = |p| solidcraft_engine::doc::apply_point(&frame, p);
    let at = shown(*at);
    let only = (!body.is_empty()).then_some(body.as_str());
    let face = crate::dialogs::face_sel_on(s, only, at).or_else(|| {
        let name = only?;
        if world.body(name).is_some() {
            return None;
        }
        world.bodies.iter().filter(|b| b.definition_name() == name).find_map(|b| crate::dialogs::face_sel_on(s, Some(&b.name), at))
    });
    let target = match &face {
        Some(Sel::Face { body, .. }) => Some(body.as_str()),
        _ => only,
    };
    let (start, start_angle, start_pick) = condition_for(app, helix.start, target, &frame);
    let (end, end_angle, end_pick) = condition_for(app, helix.end, target, &frame);
    let o = HelixOpts {
        input: match helix.input {
            HelixInput::Turns => 0,
            HelixInput::Pitch => 1,
            HelixInput::TurnsAndPitch => 2,
        },
        turns: format!("{}", helix.turns),
        pitch: crate::length_input::model(&s.doc, helix.pitch),
        start,
        start_angle,
        end,
        end_angle,
        direction: usize::from(helix.direction == HelixDirection::Counterclockwise),
        link: Some(link.to_string()),
    };
    let mut ins = inputs();
    if let Some(face_input) = ins.first_mut() {
        face_input.items = face.into_iter().collect();
    }
    // The point picks of point conditions, under their conditions.
    for (on, label, pick) in [(o.start == 1, START_POINT, start_pick), (o.end == 1, END_POINT, end_pick)] {
        if on {
            let mut input = point_input(label);
            input.items = pick.into_iter().collect();
            ins.push(input);
        }
    }
    Some((o, ins))
}

/// A stored condition as the dialog shows it: its choice, its angle text and its point's pick.
fn condition_for(app: &SolveApp, c: HelixEnd, body: Option<&str>, frame: &solidcraft_engine::doc::Mat) -> (usize, String, Option<Sel>) {
    match c {
        HelixEnd::Angle(a) => (0, format!("{a} deg"), None),
        HelixEnd::Point(p) => (1, "0 deg".into(), crate::dialogs::face_sel_on(&app.session, body, solidcraft_engine::doc::apply_point(frame, p))),
    }
}

/// The helix's link the selection is, when it is one 3D curve of the sketch being edited that a
/// helix made.
pub(crate) fn selected(app: &SolveApp) -> Option<String> {
    let [Sel::SketchCurve { id, sketch: None }] = app.session.selection.as_slice() else { return None };
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sid)?.sketch;
    let link = sk.wires.get(sk.wire_index(id)?)?.link.clone()?;
    matches!(sk.link(&link)?.source, LinkSource::Helix { .. }).then_some(link)
}

/// Reopen the dialog on the helix `link` of the sketch being edited, with its stored values; OK
/// changes that link. False when there is no such helix.
pub fn edit(app: &mut SolveApp, link: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(source) = state.sketch(sid).and_then(|s| s.sketch.link(link)).map(|l| l.source.clone()) else { return false };
    let Some((o, ins)) = for_link(app, link, &source) else { return false };
    app.tool = None;
    app.dialog = Some(Dialog::new(Kind::Surface(Surf::Helix(o)), ins));
    true
}

/// What the status line says after OK: the turns and pitch the helix made. `None` for a reply
/// without them.
pub fn status(reply: &Value) -> Option<String> {
    let turns = reply.get("turns").and_then(Value::as_f64)?;
    let pitch = reply.get("pitch").and_then(Value::as_f64)?;
    Some(solidcraft_ui_text::format("ui.helix_done", &[("turns", &format!("{turns:.4}")), ("pitch", &format!("{pitch:.4}"))]))
}

#[cfg(test)]
#[path = "dialogs_helix_tests.rs"]
mod tests;
