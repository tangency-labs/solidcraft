//! Thin gusset form; exact support and fabrication validation live in the command.
use crate::{
    SolveApp,
    dialogs::{Kind, shown_expr},
    selection::{PLANAR_FACES, SelInput},
    tool_form::{Field, render},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{FeatureKind, expr::Kind as ValueKind, gusset::Placement},
};
#[derive(Clone, Debug)]
pub struct Gusset {
    pub leg1: String,
    pub leg2: String,
    pub thickness: String,
    pub relief: String,
    pub clip: String,
    pub offset: String,
    pub placement: usize,
    pub profile: usize,
}
impl Default for Gusset {
    fn default() -> Self {
        Self {
            leg1: "75 mm".into(),
            leg2: "75 mm".into(),
            thickness: "6 mm".into(),
            relief: "0 mm".into(),
            clip: "10 mm".into(),
            offset: "0 mm".into(),
            placement: 0,
            profile: 0,
        }
    }
}
/// Start the gusset form with two ordered planar face inputs.
pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "frame.gusset").then(|| {
        (
            Kind::Gusset(Gusset::default()),
            vec![SelInput::new("ui.gusset.face1", PLANAR_FACES, false), SelInput::new("ui.gusset.face2", PLANAR_FACES, false)],
        )
    })
}
/// Draw the dimensions and side icons; report Enter from the expression fields.
pub fn rows(app: &SolveApp, ui: &mut egui::Ui, g: &mut Gusset) -> bool {
    let profile_options = [tr!(app, "ui.gusset.triangle"), tr!(app, "ui.gusset.clipped")];
    render(ui, [Field::choice("gusset_profile", tr!(app, "ui.gusset.profile"), &mut g.profile, &profile_options)]);
    let mut dimensions = vec![
        Field::expr("gusset_leg1", tr!(app, "ui.gusset.leg1"), &mut g.leg1, ""),
        Field::expr("gusset_leg2", tr!(app, "ui.gusset.leg2"), &mut g.leg2, ""),
        Field::expr("gusset_thickness", tr!(app, "ui.thickness"), &mut g.thickness, ""),
    ];
    if g.profile == 1 {
        dimensions.push(Field::expr("gusset_clip", tr!(app, "ui.gusset.clip"), &mut g.clip, ""));
    }
    dimensions.extend([
        Field::expr("gusset_relief", tr!(app, "ui.gusset.relief"), &mut g.relief, ""),
        Field::expr("gusset_offset", tr!(app, "ui.gusset.offset"), &mut g.offset, ""),
    ]);
    let enter = render(ui, dimensions);
    // Visual order follows the two sides around the joint plane; stored placement values
    // retain the command's center/positive/negative order.
    let mut selected = match g.placement {
        2 => 0,
        1 => 2,
        _ => 1,
    };
    render(
        ui,
        [Field::control(
            "gusset_placement",
            crate::tool_form::Control::Icons {
                leading: None,
                label: tr!(app, "ui.gusset.placement"),
                selected: &mut selected,
                labels: &[tr!(app, "ui.gusset.negative"), tr!(app, "ui.gusset.center"), tr!(app, "ui.gusset.positive")],
                icons: &["gusset_side_negative", "gusset_side_center", "gusset_side_positive"],
            },
        )],
    );
    g.placement = match selected {
        0 => 2,
        2 => 1,
        _ => 0,
    };
    enter
}
/// Send the ordered face picks and displayed expressions through the same command as scripts.
pub fn commands(app: &SolveApp, g: &Gusset, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let mut supports = Vec::new();
    for i in 0..2 {
        let [Sel::Face { body, index, point }] = crate::selection::items(inputs, i) else { return Err(tr!(app, "error.gusset_support").into()) };
        supports.push(json!({"face":point,"body":body,"index":index}));
    }
    let placement = match g.placement {
        0 => "center",
        1 => "positive",
        2 => "negative",
        _ => return Err(tr!(app, "error.gusset_support").into()),
    };
    // Keep a stored zero expression when editing another field; choosing the triangle
    // otherwise clears the clipping distance.
    let clip = if g.profile == 0 && !app.session.doc.eval(&g.clip, ValueKind::Length).is_ok_and(|value| value == 0.) { "0 mm" } else { &g.clip };
    let mut args = json!({"supports":supports,"leg1":g.leg1,"leg2":g.leg2,"thickness":g.thickness,"relief":g.relief,"clip":clip,"offset":g.offset,"placement":placement});
    if let Value::Object(args) = &mut args {
        for (k, v) in extra {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("frame.gusset".into(), args)])
}
/// Restore the evaluated outline and map both persistent face picks into the editing view.
pub fn for_feature(
    app: &SolveApp,
    kind: &FeatureKind,
    component: u64,
    frame: &solidcraft_engine::doc::Mat,
) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameGusset { supports, leg1, leg2, thickness, relief, clip, offset, placement } = kind else { return None };
    let (_, mut inputs) = start(app, "frame.gusset")?;
    let length = |e: &solidcraft_engine::doc::Expr| shown_expr(e, ValueKind::Length);
    let g = Gusset {
        leg1: length(leg1),
        leg2: length(leg2),
        thickness: length(thickness),
        relief: length(relief),
        clip: length(clip),
        offset: length(offset),
        placement: match placement {
            Placement::Center => 0,
            Placement::Positive => 1,
            Placement::Negative => 2,
        },
        profile: usize::from(!app.session.doc.eval(clip, ValueKind::Length).is_ok_and(|value| value == 0.)),
    };
    // The point picked on each face, moved onto the face's exact plane as it is now: it stays on
    // the material when an edit moves the face along its normal. (The anchor plane's origin is
    // the foot of the plane from the origin, which can lie off the face.)
    let state = app.session.model.state();
    for (support, input) in supports.iter().zip(&mut inputs) {
        if let solidcraft_engine::doc::PlaneRef::Face { at, .. } = &support.plane
            && let Some(anchor) = solidcraft_engine::doc::face_anchor::plane_face_anchor(&support.plane)
            && let Some(body) = state.body(&anchor.target.body)
            && let Ok(plane) = app.session.doc.resolve_face_anchor(anchor, component, &state)
            && let Some(index) = app.session.doc.configuration_face_indices(body, &anchor.target).ok().and_then(|is| is.first().copied())
        {
            let on_face = solidcraft_feature_frames::frames_route::gusset_support_pick(&plane, *at);
            let name = app.session.doc.world_body_name(&state, &body.name, anchor.component, &anchor.path);
            input.items = vec![Sel::Face { body: name, index, point: solidcraft_engine::doc::apply_point(frame, on_face) }];
        }
    }
    Some((Kind::Gusset(g), inputs, Map::new()))
}
