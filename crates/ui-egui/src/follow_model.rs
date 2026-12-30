//! Follow the Model: whether a tool keeps a picked edge, face or line as a reference, so the feature
//! follows it when the model changes, or its place as it is now (#39321). One option for every tool
//! that has the choice, kept for the next time in `picks_follow_model`. A pick these tools have always
//! followed (a circular edge or a round face as an axis, a plane) is followed either way.

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::construct::GeoRef;
use solidcraft_engine::doc::{AxisRef, FeatureKind, ObjectRef, PatternKind, PlaneRef};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind, TO_OBJECT, direction_ref, straight_edge_ref};
use crate::dialogs_surface::Surf;
use crate::sketch_attachment_ui::followed_face;
use crate::tool_form::Field;

/// Edit state, never a command parameter: whether the edited feature's picks follow the model. Set
/// when the feature has a reference, so an unchanged OK keeps it whatever the option says.
pub(crate) const FOLLOWS: &str = "_follows_model";

/// Whether the tool whose edit state is `extra` keeps its picks as references.
pub(crate) fn on(app: &SolveApp, extra: &Map<String, Value>) -> bool {
    extra.get(FOLLOWS).and_then(Value::as_bool).unwrap_or(app.preferences.picks_follow_model)
}

/// Open the edit of `kind` with the option on when the feature follows a pick already.
pub(crate) fn refill(kind: &FeatureKind, extra: &mut Map<String, Value>) {
    let face = |plane: &PlaneRef| matches!(plane, PlaneRef::Face { anchor: Some(_), .. });
    let model = |axis: &AxisRef| matches!(axis, AxisRef::Model { geo: GeoRef::Edge { .. } });
    let follows = match kind {
        FeatureKind::Revolve { axis, to_ref, .. } => model(axis) || matches!(to_ref, Some(ObjectRef(GeoRef::Plane { plane })) if face(plane)),
        FeatureKind::SurfaceRevolve { axis, .. } => model(axis),
        FeatureKind::Draft { neutral, .. } => face(neutral),
        FeatureKind::PartingDraft { plane, .. } => face(plane),
        FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { line, .. } } => line.is_some(),
        FeatureKind::Pattern { pattern: PatternKind::Circular { axis_ref, .. }, .. } => axis_ref.is_some(),
        _ => kind.followed_directions().next().is_some(),
    };
    if follows {
        extra.insert(FOLLOWS.into(), json!(true));
    }
}

/// The option, in the form of a tool that has a pick it can follow or keep in place.
pub(crate) fn option(app: &mut SolveApp, host: &mut impl ToolBody, d: &mut Dialog) {
    if !has_choice(app, d) {
        return;
    }
    let was = on(app, &d.extra);
    let mut follow = was;
    render(host, [Field::toggle("picks_follow_model", tr!("ui.follow_model"), &mut follow).with_help(tr!("ui.follow_model_tip"))]);
    if follow != was {
        app.preferences.picks_follow_model = follow;
        if let Some(kept) = d.extra.get_mut(FOLLOWS) {
            *kept = json!(follow);
        }
    }
}

/// Whether one of the picks can be followed or kept in place.
fn has_choice(app: &SolveApp, d: &Dialog) -> bool {
    let any = |input: usize, can: &dyn Fn(&SolveApp, &Sel) -> bool| d.inputs.get(input).is_some_and(|i| i.items.iter().any(|sel| can(app, sel)));
    let axis = |app: &SolveApp, sel: &Sel| straight_edge_ref(app, sel).is_some();
    let line = |app: &SolveApp, sel: &Sel| direction_ref(app, sel).is_some();
    let face = |app: &SolveApp, sel: &Sel| followed_face(app, sel).is_some();
    match &d.kind {
        Kind::Revolve { .. } => any(1, &axis) || d.inputs.iter().position(|i| i.label == TO_OBJECT).is_some_and(|to| any(to, &face)),
        Kind::PatternCirc { .. } | Kind::Surface(Surf::Revolve { .. }) => any(1, &axis),
        // Turned about an edge alone, the plane always follows it: nothing else names the face it starts from.
        Kind::AnglePlane { .. } => any(1, &axis) && d.inputs.first().is_some_and(|base| !base.items.is_empty()),
        Kind::Draft { .. } => any(1, &face),
        Kind::PartingDraft { .. } => any(0, &face),
        Kind::PatternRect { .. } => any(1, &line) || any(2, &line),
        Kind::Sweep { opts, .. } | Kind::Surface(Surf::Sweep(opts)) => opts.orientation > 1 && any(2, &line),
        // The normal and tangent modes have no direction.
        Kind::Surface(Surf::Ruled { mode, .. }) => *mode > 1 && any(2, &line),
        Kind::Surface(Surf::SplitFace { .. }) => any(2, &line),
        _ => false,
    }
}
