//! The Draft Angle Curve dialog: `sketch.draft_curve` from the SKETCH tab while a sketch is being
//! edited. Picks: the faces of one body and the pull direction (an axis, a line or straight edge, or
//! a plane or flat face for its normal; the world's Z to begin with). Values: the angle and Flip,
//! which pulls the other way. The curves are previewed live; the command's refusals show in the
//! dialog and leave the sketch as it was. After OK the status line names the faces that have the
//! angle everywhere or nowhere, as the command reports them.
//!
//! The curves are a link of their sketch, not a feature of their own: Edit Draft Angle Curve (the
//! context menu of one of them) reopens the dialog with the link's stored values, and OK changes
//! that link in place (`sketch.draft_curve`'s `link`). The dialog computes nothing.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::LinkSource;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};
use solidcraft_ui_text::{format, tr};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::selection::{AXES, EDGES, FACES, PLANAR_FACES, PLANES, SelInput, items};
use crate::tool_form::Field;

/// The command the dialog runs.
pub const COMMAND: &str = "sketch.draft_curve";
/// The inputs, by place.
const PICKED_FACES: usize = 0;
const PULL: usize = 1;

/// The dialog's values.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftCurveOpts {
    /// The draft angle, as typed (an expression of the design).
    pub angle: String,
    /// Pull the other way than the pick points.
    pub flip: bool,
    /// The pull direction stored on the curve being edited, while nothing else is picked for it.
    pub pull: Option<Vec3>,
    /// The link changed on OK when existing curves are edited; `None` adds one.
    pub link: Option<String>,
}

impl Default for DraftCurveOpts {
    fn default() -> Self {
        DraftCurveOpts { angle: "0 deg".into(), flip: false, pull: None, link: None }
    }
}

/// The picks: the faces and the pull direction, Z until another is picked.
pub fn inputs() -> Vec<SelInput> {
    let mut pull = SelInput::new("ui.pull_direction", AXES | EDGES | PLANES | PLANAR_FACES, false).tip("ui.draft_curve_pull_tip");
    pull.items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    vec![SelInput::new("Faces", FACES, true).tip("ui.draft_curve_faces_tip"), pull]
}

/// The fields after the picks: Angle and Flip.
fn fields(o: &mut DraftCurveOpts) -> [Field<'_>; 2] {
    [Field::expr("angle", "Angle", &mut o.angle, ""), Field::toggle("flip", "ui.draft_curve_flip", &mut o.flip)]
}

/// The rows after the picks ([`fields`]). True when Enter was pressed in a field.
pub(crate) fn rows(host: &mut impl ToolBody, o: &mut DraftCurveOpts) -> bool {
    render(host, fields(o))
}

/// The tool's one mode: which field gives each input of the command.
pub(crate) fn registration() -> Result<Registration, String> {
    let id = |name: &str| NodeId::new(name).map_err(|e| format!("{name}: {e}"));
    let boundary = id("draft_curve")?;
    let mut o = DraftCurveOpts::default();
    let mut outcomes = [PickOutcome::default(), PickOutcome::default()];
    let pick = GeometryPick {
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
    let [faces, pull] = &mut outcomes;
    let picks = [Field::accessory("faces", Accessory::GeometryPick(&pick, faces)), Field::accessory("pull", Accessory::GeometryPick(&pick, pull))];
    let inputs = [
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: id("draft_curve/faces")?,
                role: id("faces")?,
                parameters: &["faces[][]", "faces[].x", "faces[].y", "faces[].z", "body"],
            },
        },
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: id("draft_curve/pull")?,
                role: id("pull")?,
                parameters: &["pull", "pull[]", "pull.x", "pull.y", "pull.z"],
            },
        },
        Input {
            parameter: Some("angle"),
            route: Route::NonSpatial { field: id("draft_curve/angle")?, reason: "the angle looked for all over the faces, not turned at one place" },
        },
        Input { parameter: None, route: Route::Panel(id("draft_curve/flip")?) },
        Input { parameter: Some("link"), route: Route::System { reason: "the curves being edited" } },
    ];
    let mode = Visit::new(boundary.clone()).batch(&picks)?.batch(&fields(&mut o))?.finish(id("curves")?, &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary, modes: vec![mode], inventory: None })
}

/// The direction the pick `sel` gives: along an axis or a straight line, square to a plane.
fn direction(app: &SolveApp, sel: &Sel) -> Option<Vec3> {
    match sel {
        Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(&app.session, name, *feature).map(|plane| plane.normal()),
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).map(|(_, normal)| normal),
        _ => crate::dialogs::picked_axis(app, sel).map(|(_, along)| along),
    }
}

/// `sketch.draft_curve`'s parameters from the dialog.
pub fn command(app: &SolveApp, o: &DraftCurveOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let mut faces = Vec::new();
    let mut on: Option<&String> = None;
    for sel in items(inputs, PICKED_FACES) {
        let Sel::Face { body, point, .. } = sel else { continue };
        if on.is_some_and(|b| b != body) {
            return Err(tr("ui.draft_curve_one_body").to_string());
        }
        on = Some(body);
        faces.push([point.x, point.y, point.z]);
    }
    let Some(body) = on else { return Err(tr("ui.draft_curve_pick_faces").to_string()) };
    let pull = match items(inputs, PULL).first() {
        Some(sel) => direction(app, sel),
        None => o.pull,
    }
    .ok_or_else(|| tr("ui.draft_curve_pick_pull").to_string())?;
    let pull = if o.flip { -pull } else { pull };
    crate::length_input::no_definition(&o.angle, "Angle")?;
    let radians = crate::length_input::eval(&app.session.doc, o.angle.trim(), ValueKind::Angle)
        .map_err(|e| format!("{}: {e}", solidcraft_ui_text::tr_label("Angle")))?;
    let angle = crate::dialogs_helix::degrees(&o.angle, radians);
    let mut p = json!({"faces": faces, "body": body, "pull": [pull.x, pull.y, pull.z], "angle": angle});
    if let Some(link) = &o.link {
        p["link"] = json!(link);
    }
    Ok((COMMAND, p))
}

/// The dialog's values and picks for the curves `link` whose stored source is `source`: its faces
/// picked again where they are stored, its direction as the axis it runs along or kept as it is.
/// `None` when `source` is no draft angle curve.
pub fn for_link(app: &SolveApp, link: &str, source: &LinkSource) -> Option<(DraftCurveOpts, Vec<SelInput>)> {
    let LinkSource::DraftCurve { body, faces, pull, angle } = source else { return None };
    let only = (!body.is_empty()).then_some(body.as_str());
    let axis = [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)].into_iter().find(|(_, a)| *a == *pull || -*a == *pull);
    let mut ins = inputs();
    if let Some(input) = ins.get_mut(PICKED_FACES) {
        input.items = faces.iter().filter_map(|at| crate::dialogs::face_sel_on(&app.session, only, *at)).collect();
    }
    if let Some(input) = ins.get_mut(PULL) {
        input.items = axis.iter().map(|(name, _)| Sel::Axis { name: (*name).into(), feature: None }).collect();
    }
    let o = DraftCurveOpts {
        angle: format!("{angle} deg"),
        flip: axis.is_some_and(|(_, a)| a != *pull),
        pull: axis.is_none().then_some(*pull),
        link: Some(link.to_string()),
    };
    Some((o, ins))
}

/// The link the selection is, when it is one 3D curve of the sketch being edited that a Draft Angle
/// Curve made.
pub(crate) fn selected(app: &SolveApp) -> Option<String> {
    let [Sel::SketchCurve { id, sketch: None }] = app.session.selection.as_slice() else { return None };
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sid)?.sketch;
    let link = sk.wires.get(sk.wire_index(id)?)?.link.clone()?;
    matches!(sk.link(&link)?.source, LinkSource::DraftCurve { .. }).then_some(link)
}

/// Reopen the dialog on the curves `link` of the sketch being edited, with their stored values; OK
/// changes that link. False when there are no such curves.
pub fn edit(app: &mut SolveApp, link: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(source) = state.sketch(sid).and_then(|s| s.sketch.link(link)).map(|l| l.source.clone()) else { return false };
    let Some((o, ins)) = for_link(app, link, &source) else { return false };
    app.tool = None;
    app.dialog = Some(Dialog::new(Kind::Surface(Surf::DraftCurve(o)), ins));
    true
}

/// What the status line says after OK: how many curves there are, which faces have none because
/// they have the angle everywhere or nowhere, and whether a curve may be missing. `None` for a reply
/// without curves.
pub fn status(reply: &Value) -> Option<String> {
    let count = |key: &str| reply.get(key).and_then(Value::as_array).map(Vec::len);
    let mut said = vec![format("ui.draft_curve_done", &[("count", &count("wires")?.to_string())])];
    for (key, message) in [("everywhere", "ui.draft_curve_everywhere"), ("nowhere", "ui.draft_curve_nowhere")] {
        let faces = reply.get(key).and_then(Value::as_array).into_iter().flatten();
        let mut names: Vec<&str> = faces.filter_map(|face| face.get("name")?.as_str()).collect();
        names.dedup();
        if names.is_empty() {
            continue;
        }
        let mut listed = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
        if let Some(more) = names.len().checked_sub(3).filter(|more| *more > 0) {
            listed = format("ui.draft_curve_more", &[("names", &listed), ("count", &more.to_string())]);
        }
        said.push(format(message, &[("faces", &listed)]));
    }
    if let Some(places) = count("unclear").filter(|n| *n > 0) {
        said.push(format("ui.draft_curve_unclear", &[("count", &places.to_string())]));
    }
    Some(said.join(". "))
}

#[cfg(test)]
#[path = "dialogs_draft_curve_tests.rs"]
mod tests;
