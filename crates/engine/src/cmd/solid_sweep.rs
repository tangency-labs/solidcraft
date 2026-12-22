//! `solid.solid_sweep`: everything a tool body passes through as it is carried along a path of
//! sketch curves, slid, turned about an axis or screwed along one (its swept volume), made a new
//! body, joined or cut like other features: a cutter run along a groove, a thread cut by a form
//! tool. The feature is `FeatureKind::SolidSweep`, evaluated in
//! `crates/doc/src/eval_solid_sweep.rs`; the kernel builds the swept volume exactly or refuses
//! it by name, and along a path refuses one that comes back on itself.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{BodyName, Expr, FeatureKind, Mat, SketchId, SolidSweepMotion};

use super::CommandSpec;
use super::features::{
    add_feature, axis_expr_param, check_expr, feature_body_refs, hole_direction_param, one_sketch_path, operation, optional_expr, point_param,
};
use crate::params::{bad, str_, string_list};
use crate::schema::features::FeatureResult;
use crate::schema::solid_sweep::SolidSweepParams;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SOLID_SWEEP_CONTRACT: TypedContract<SolidSweepParams> = TypedContract::new();

const HELP: &str = concat!(
    "The kernel builds the swept volume exactly or refuses what it cannot sweep yet by name. \
Directions, axes and origins are the world's, in a new sweep and in timeline.redefine alike. \
tool: body (the body carried; it stays as it is); motion?: path|slide|turn|screw (default path); \
path: path_sketch: sketch; path: [curve ids in order] (the tool's points follow the path from where the tool is, without turning: a ball, \
or a solid of revolution upright along a path in a plane square to its axis; a path that bends tighter than the tool or comes back \
within its size of itself is refused); slide: direction: [x,y,z]; distance: expr; turn: origin?: [x,y,z] (a point on the axis, \
default the origin); axis?: [x,y,z] (default Z); angle: expr (right-handed about the axis, less than a whole turn); screw: as turn, \
angle any number of turns, and pitch: expr (the rise along the axis per whole turn); a negative angle turns the other way; \
operation?: new|new_component|join|cut|intersect (default new); keep_removed?: bool (a cut: the material taken is also a new body); \
component_name?; targets?: [body] (the bodies a join, cut or intersect works on, never the tool; default the active component's \
bodies but the tool); target_features?: [feature] (upstream features whose live bodies \
take part in a join, cut or intersect)",
    feature_common_doc!()
);

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("solid.solid_sweep", "Solid Sweep", crate::checked!("solid.solid_sweep", solid_sweep))
    .begins_edit()
    .at("SOLID", "CREATE")
    .icon("sweep")
    .contract(&SOLID_SWEEP_CONTRACT)
    .output(output_schema_for::<FeatureResult>)
    .params(HELP)];

/// The most turns a screw takes (the kernel's own bound).
const MAX_TURNS: f64 = 100.0;

fn solid_sweep(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.solid_sweep", solid_sweep_body)
}

fn solid_sweep_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.solid_sweep";
    let tool = str_(p, "tool").map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "`tool` must name the body to carry"))?;
    if !s.model.state().bodies.iter().any(|b| b.name == tool) {
        return Err(bad(cmd, format!("no body `{tool}`")));
    }
    let motion = match str_(p, "motion").unwrap_or("path") {
        "path" => SolidSweepMotion::Path,
        "slide" => SolidSweepMotion::Slide,
        "turn" => SolidSweepMotion::Turn,
        "screw" => SolidSweepMotion::Screw,
        other => return Err(bad(cmd, format!("`motion` must be path, slide, turn or screw, not `{other}`"))),
    };
    let (mut path_sketch, mut path) = (None, Vec::new());
    let mut axis = solidcraft_doc::dir_expr(Vec3::Z);
    let mut origin = solidcraft_doc::point_expr(Vec3::ZERO);
    let (mut distance, mut angle, mut pitch) = (None, None, None);
    match motion {
        SolidSweepMotion::Path => {
            let (sketch, curves, path_body, _) = one_sketch_path(s, p, cmd)?;
            if path_body.is_some() {
                return Err(bad(cmd, "a solid sweep follows a sketch's curves; a path along a body's edges is not taken yet"));
            }
            path_sketch = Some(SketchId(sketch));
            path = curves;
        }
        SolidSweepMotion::Slide => {
            let v = p.get("direction").ok_or_else(|| bad(cmd, "a slide needs `direction`"))?;
            axis = hole_direction_param(s, v, cmd)?.0;
            let d = optional_expr(p, "distance", cmd)?.ok_or_else(|| bad(cmd, "a slide needs `distance`"))?;
            check_expr(s, &d, Kind::Length, cmd, "distance")?;
            distance = Some(d);
        }
        SolidSweepMotion::Turn | SolidSweepMotion::Screw => {
            axis = axis_expr_param(s, p, cmd)?.0;
            origin = point_param(s, p, "origin", cmd)?.unwrap_or(origin);
            let a = optional_expr(p, "angle", cmd)?.ok_or_else(|| bad(cmd, "a turn or a screw needs `angle`"))?;
            check_expr(s, &a, Kind::Angle, cmd, "angle")?;
            let now = s.doc.eval(&a, Kind::Angle).map_err(|e| bad(cmd, format!("angle: {e}")))?;
            let whole = std::f64::consts::TAU;
            if motion == SolidSweepMotion::Turn && !(now.abs() < whole) {
                return Err(bad(cmd, "a turn must be less than a whole turn; a screw takes more"));
            }
            if !(now.abs() <= MAX_TURNS * whole) || now == 0.0 {
                return Err(bad(cmd, format!("`angle` must not be zero and at most {MAX_TURNS} turns")));
            }
            angle = Some(a);
            if motion == SolidSweepMotion::Screw {
                let r = optional_expr(p, "pitch", cmd)?.ok_or_else(|| bad(cmd, "a screw needs `pitch`"))?;
                check_expr(s, &r, Kind::Length, cmd, "pitch")?;
                pitch = Some(r);
            }
        }
    }
    let target_features = feature_body_refs(s, p, "target_features", cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::SolidSweep {
            tool: BodyName(tool.to_string()),
            motion,
            path_sketch,
            path,
            axis,
            origin,
            distance,
            angle,
            pitch,
            operation: operation(p, cmd)?,
            targets: string_list(cmd, p, "targets")?.into_iter().map(BodyName).collect(),
            target_features,
        },
    )
}

/// An edited sweep whose direction or axis, or whose point on it, is sent back as it is shown (the
/// saved one in the world, `frame` its component's) keeps the saved one to the letter: mapped out
/// to the world and back it would pick up rounding at every edit, and an expression would come
/// back written out longer.
pub(super) fn keep_saved_axis(frame: &Mat, before: &FeatureKind, after: &mut FeatureKind) {
    let Some(inverse) = solidcraft_doc::mat_inverse(frame).filter(|_| !solidcraft_doc::is_identity(frame)) else { return };
    let mut shown = before.clone();
    shown.transform_geometry(frame);
    shown.transform_geometry(&inverse);
    let (
        FeatureKind::SolidSweep { axis: was_axis, origin: was_origin, .. },
        FeatureKind::SolidSweep { axis: shown_axis, origin: shown_origin, .. },
        FeatureKind::SolidSweep { axis, origin, .. },
    ) = (before, &shown, after)
    else {
        return;
    };
    if same_numbers(axis, shown_axis, 1e-12) {
        axis.clone_from(was_axis);
    }
    if same_numbers(origin, shown_origin, 1e-9) {
        origin.clone_from(was_origin);
    }
}

/// Whether `a` and `b` are the same three expressions: plain numbers to within `rounding`, any
/// other word for word.
fn same_numbers(a: &[Expr; 3], b: &[Expr; 3], rounding: f64) -> bool {
    a.iter().zip(b).all(|(a, b)| match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => (a - b).abs() <= rounding,
        _ => a.trim() == b.trim(),
    })
}
