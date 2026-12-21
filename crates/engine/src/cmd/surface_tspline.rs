//! T-spline Surface (#446): a sheet shaped by a grid of control points, where a square of the grid
//! can be split on its own. `surface.tspline` makes a flat grid on a plane;
//! `surface.tspline.move_points` moves control points, `surface.tspline.split` splits grid squares
//! in four and `surface.tspline.merge` makes squares that form a rectangle one. They split grid
//! squares in four. The edits change the saved T-spline through `timeline.edit`, so they share its
//! write, its refresh and its refusal of a result that does not build. The T-spline maths is
//! solidcore's; the saved form and its edits are `solidcraft_doc::tspline_surface`.

use serde_json::{Value, json};
use solidcraft_doc::forms::Placement;
use solidcraft_doc::tspline_surface::{DEGREES, Definition, MAX_POINTS, MAX_SIZE, MAX_SPANS};
use solidcraft_doc::{FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Vec2, Vec3};

use super::CommandSpec;
use super::features::{add_feature, plane_param};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::surface_tspline::{MovePointsParams, NetParams, SquaresParams, TsplineEdited, TsplineNet, TsplineParams, TsplineSquare};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CREATE: TypedContract<TsplineParams> = TypedContract::new();
const MOVE: TypedContract<MovePointsParams> = TypedContract::new();
const SQUARES: TypedContract<SquaresParams> = TypedContract::new();
const NET: TypedContract<NetParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.tspline", "T-spline Surface", crate::checked!("surface.tspline", create))
        .begins_edit()
        .at("SURFACE", "CREATE")
        .icon("surface_tspline")
        .contract(&CREATE)
        .output(output_schema_for::<FeatureResult>)
        .params(
            concat!("size: [width, height] in mm along the plane's x and y; plane?: an origin plane, a construction plane, or {origin, x_dir, y_dir} / {origin, normal} (default XY); spans?: [along x, along y] grid squares, 1 to 64 each (default [4, 4]); degree?: 1|3 (default 3: smooth; 1: flat squares with creases between); centred?: bool (default true: the grid's middle on the plane's origin; false: its corner). A flat sheet whose control points you then move (`surface.tspline.move_points`) and whose squares you split (`surface.tspline.split`) and merge (`surface.tspline.merge`)", feature_common_doc!()),
        ),
    CommandSpec::new("surface.tspline.move_points", "Move T-spline Points", crate::checked!("surface.tspline.move_points", move_points))
        .icon("surface_tspline")
        .contract(&MOVE)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; points: [[x,y,z]] world points, each picking the control point nearest it; by?: [dx,dy,dz] mm, one move for every picked point; to?: [[x,y,z]] one world point per pick, where it goes (give `by` or `to`). The grid does not change.",
        ),
    CommandSpec::new("surface.tspline.split", "Split T-spline Squares", crate::checked!("surface.tspline.split", split))
        .icon("surface_tspline_split")
        .contract(&SQUARES)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; squares: [[s, t]] parameter points, each inside a grid square to split in four (grid line k of a new grid has knot value k, so square (i, j) holds [i + 0.5, j + 0.5]). A cross goes in each square and nowhere else: the new points sit on the cage, halfway along the square's sides and at its middle, and no other point moves. The surface changes near the split, its outline included.",
        ),
    CommandSpec::new("surface.tspline.merge", "Merge T-spline Squares", crate::checked!("surface.tspline.merge", merge))
        .icon("surface_tspline_merge")
        .contract(&SQUARES)
        .output(output_schema_for::<TsplineEdited>)
        .params(
            "feature: id|name of a T-spline Surface; squares: [[s, t]] parameter points, one inside each of two or more grid squares that together make a rectangle. The grid lines inside it go, with their points; no other point moves, so merging a split square's four quarters gives back the grid before the split.",
        ),
    CommandSpec::new("surface.tspline.net", "Read T-spline Net", crate::checked!("surface.tspline.net", read_net))
        .icon("surface_tspline")
        .noundo()
        .read_only()
        .contract(&NET)
        .output(output_schema_for::<TsplineNet>)
        .params(
            "feature: id|name of a T-spline Surface. Returns its control points in world coordinates, the net's lines between them, and each grid square a refinement can split, by the parameter point at its middle and the surface's point there.",
        ),
];

/// `surface.tspline`: a flat grid on a plane.
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline";
    let q: TsplineParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if q.size.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w <= MAX_SIZE)) {
        return Err(bad(cmd, format!("`size` must be a width and a height, each more than 0 and at most {MAX_SIZE} mm")));
    }
    let spans = q.spans.unwrap_or([4, 4]);
    if spans.iter().any(|n| !(1..=MAX_SPANS).contains(n)) {
        return Err(bad(cmd, format!("`spans` must be two whole numbers from 1 to {MAX_SPANS}")));
    }
    let degree = q.degree.unwrap_or(3);
    if !DEGREES.contains(&degree) {
        return Err(bad(cmd, "`degree` must be 1 or 3"));
    }
    let plane = match p.get("plane") {
        None | Some(Value::Null) => PlaneRef::Origin { name: "XY".into() },
        Some(v) => plane_param(s, Some(v), cmd)?,
    };
    let st = s.model.state();
    // An explicit plane (a picked face's) is in world coordinates already; an origin or
    // construction plane is the active component's, placed where that component is shown.
    let frame = if matches!(plane, PlaneRef::Custom { .. }) { 0 } else { s.active_component };
    let pl = solidcraft_doc::occurrence_mirror::world_plane(&s.doc, Some(&st), &plane, frame).map_err(|e| bad(cmd, e.to_string()))?;
    // The grid's corner on the plane: its origin, or half the size back along x and y.
    let corner = if q.centred.unwrap_or(true) { pl.to_world(Vec2::new(-q.size[0] / 2.0, -q.size[1] / 2.0)) } else { pl.origin };
    let placement = Placement { origin: corner, axes: [pl.x, pl.y, pl.normal()] };
    let definition = Definition::flat(placement, q.size, spans, degree).map_err(|e| bad(cmd, e.to_string()))?;
    add_feature(s, p, FeatureKind::SurfaceTspline { definition: Box::new(definition) })
}

/// The T-spline Surface `p` names, its id and definition, and the map from world coordinates
/// into the frame of the component that holds it.
fn tspline_feature(s: &Session, p: &Value, cmd: &str) -> Result<(u64, String, Definition, solidcraft_doc::Mat)> {
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    let (name, definition, frame) = tspline_in_world(s, id, cmd)?;
    let to_frame = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the feature's component is placed by a transform with no inverse"))?;
    Ok((id, name, definition, to_frame))
}

/// Feature `id`'s name and T-spline, and where the component that holds it is placed in the world.
fn tspline_in_world(s: &Session, id: u64, cmd: &str) -> Result<(String, Definition, solidcraft_doc::Mat)> {
    let f = s.doc.feature(id).ok_or_else(|| bad(cmd, "`feature`: no such feature"))?;
    let FeatureKind::SurfaceTspline { definition } = &f.kind else {
        return Err(bad(cmd, format!("`feature`: {} is not a T-spline Surface", f.name)));
    };
    let frame = if f.component == s.active_component {
        s.active_component_frame()
    } else {
        s.occurrence_placement(&s.doc.first_path(f.component)).map_or(solidcraft_doc::IDENTITY, |o| o.world)
    };
    Ok((f.name.clone(), (**definition).clone(), frame))
}

/// Feature `id`'s control net in world coordinates (the T-spline Surface editor draws it).
pub fn net(s: &Session, id: u64) -> Result<TsplineNet> {
    let cmd = "surface.tspline.net";
    let (_, definition, frame) = tspline_in_world(s, id, cmd)?;
    let world = |p: Vec3| -> [f64; 3] {
        let w = solidcraft_doc::apply_point(&frame, p);
        [w.x, w.y, w.z]
    };
    let lines = definition.net_lines().map_err(|e| bad(cmd, e.to_string()))?;
    let squares = definition.squares().map_err(|e| bad(cmd, e.to_string()))?;
    let frame = definition.frame_points().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(TsplineNet {
        feature: id,
        degree: definition.degree,
        points: definition.placed_points().into_iter().map(world).collect(),
        frame: frame.iter().enumerate().filter(|(_, hidden)| **hidden).map(|(k, _)| k).collect(),
        lines,
        squares: squares.into_iter().map(|q| TsplineSquare { at: q.at, point: world(q.point), outline: q.outline }).collect(),
    })
}

/// `surface.tspline.net`: the control net, as `net` gives it.
fn read_net(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.net";
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    serde_json::to_value(net(s, id)?).map_err(|e| bad(cmd, e.to_string()))
}

/// Write `definition` into feature `id` through `timeline.edit`, and say what it is now.
fn write(s: &mut Session, cmd: &str, id: u64, name: String, definition: &Definition) -> Result<Value> {
    let set = serde_json::to_value(definition).map_err(|e| bad(cmd, e.to_string()))?;
    let edit = super::find_command("timeline.edit").ok_or_else(|| bad(cmd, "timeline.edit"))?;
    (edit.run)(s, &json!({"feature": id, "set": {"definition": set}}))?;
    let reply = TsplineEdited { feature: id, edited: name, points: definition.points.len(), lines: [definition.s.len(), definition.t.len()] };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// `surface.tspline.move_points`: move the picked control points by one vector, or each to a point.
fn move_points(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.move_points";
    let q: MovePointsParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let (id, name, definition, to_frame) = tspline_feature(s, p, cmd)?;
    if q.points.is_empty() || q.points.len() > MAX_POINTS {
        return Err(bad(cmd, format!("`points` must pick 1 to {MAX_POINTS} control points")));
    }
    let placed = definition.placed_points();
    let mut picked: Vec<usize> = Vec::with_capacity(q.points.len());
    for at in &q.points {
        let k =
            definition.nearest_point(solidcraft_doc::apply_point(&to_frame, at.0)).ok_or_else(|| bad(cmd, "the T-spline has no control points"))?;
        if picked.contains(&k) {
            return Err(bad(cmd, format!("two picks reach the same control point (number {k}): pick each point once")));
        }
        picked.push(k);
    }
    let moves: Vec<(usize, Vec3)> = match (&q.by, &q.to) {
        (Some(by), None) => {
            let v = solidcraft_doc::apply_vector(&to_frame, by.0);
            picked.iter().map(|&k| (k, v)).collect()
        }
        (None, Some(to)) => {
            if to.len() != picked.len() {
                return Err(bad(cmd, "`to` must give one point for each pick in `points`"));
            }
            let mut out = Vec::with_capacity(to.len());
            for (&k, target) in picked.iter().zip(to) {
                let from = placed.get(k).copied().ok_or_else(|| bad(cmd, "a picked control point is missing"))?;
                out.push((k, solidcraft_doc::apply_point(&to_frame, target.0) - from));
            }
            out
        }
        _ => return Err(bad(cmd, "give `by` (one move for every point) or `to` (a point for each), not both")),
    };
    let moved = definition.moved(&moves).map_err(|e| bad(cmd, e.to_string()))?;
    write(s, cmd, id, name, &moved)
}

/// The squares `p` names and its feature, checked.
fn squares(s: &Session, p: &Value, cmd: &str) -> Result<(u64, String, Definition, Vec<[f64; 2]>)> {
    let q: SquaresParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let (id, name, definition, _) = tspline_feature(s, p, cmd)?;
    if q.squares.iter().flatten().any(|x| !x.is_finite()) {
        return Err(bad(cmd, "`squares` must be parameter points [s, t] of finite numbers"));
    }
    Ok((id, name, definition, q.squares))
}

/// `surface.tspline.split`: split the grid squares that hold the given parameter points in four.
fn split(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.split";
    let (id, name, definition, picked) = squares(s, p, cmd)?;
    let split = definition.split(&picked).map_err(|e| bad(cmd, e.to_string()))?;
    write(s, cmd, id, name, &split)
}

/// `surface.tspline.merge`: make the grid squares that hold the given parameter points one.
fn merge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.tspline.merge";
    let (id, name, definition, picked) = squares(s, p, cmd)?;
    let merged = definition.merge(&picked).map_err(|e| bad(cmd, e.to_string()))?;
    write(s, cmd, id, name, &merged)
}

#[cfg(test)]
#[path = "surface_tspline_tests.rs"]
mod tests;
