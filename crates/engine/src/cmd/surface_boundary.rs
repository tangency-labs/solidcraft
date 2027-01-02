//! Boundary surfaces (`surface.boundary`, issue #763): one patch through two to four sketch
//! curves in loop order, or one surface through a network of curves in two directions (sketch
//! curves, 3D sketch curves, a body's edges, or a point for a three-sided patch). The kernel
//! builds the face; this is the command's parameters and its checks, so that what it cannot hold
//! is refused before anything is built.

use serde_json::Value;
use solidcraft_doc::expr::{Kind, is_bare_number};
use solidcraft_doc::{BodyName, FeatureKind, NetworkCurve, Operation, Position, SketchId};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Construction, Continuity, MAX_TANGENT_STRENGTH, MIN_TANGENT_STRENGTH};

use super::CommandSpec;
use super::features::{add_feature, feature_sketch, sketch_id};
use super::surface_mirror::mirror_side;
use crate::params::{bad, expr, expr_problem, str_, string_list, vec3};
use crate::schema::features::{BoundarySide, FeatureResult};
use crate::schema::surface_boundary::{BoundaryParams, MAX_NETWORK_CURVES, MAX_SAMPLES, MIN_SAMPLES};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

/// The stations a boundary carries by default (the patch's resolution along the loop).
const DEFAULT_SAMPLES: usize = solidcraft_doc::BOUNDARY_SAMPLES;
const CONTRACT: TypedContract<BoundaryParams> = TypedContract::new();
/// The most sketch curves one network curve may chain, and points picking one chain of edges
/// (the kernel's own caps).
use solidcraft_kernel::{MAX_CHAIN_CURVES as MAX_CHAIN, MAX_EDGE_PICKS as MAX_PICKS};

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("surface.boundary", "Boundary Surface", crate::checked!("surface.boundary", boundary)).begins_edit()
    .at("SURFACE", "CREATE")
    .icon("surface_boundary")
    .contract(&CONTRACT)
    .output(output_schema_for::<FeatureResult>)
    .params(concat!(
        "Either a loop of one sketch's curves — sketch?: id|name (default: the sketch being edited); curves: [2 to 4 sketch curve ids in loop order] (each one ends where the next begins and the last where the first does; two: the patch spans between them and leaves each boundary along the tangent across it; three or four: the patch of the loop, flat unless crowned, three collapsing the side opposite the first curve to the corner there); continuity?: g0|g1|g2|g3 | [one per curve] (default g1: how much of the surface across each boundary the patch repeats — a sketch curve's own plane, so g1 and up hold exactly and g0 lets the middle bow); crown?: number -0.9…3 (default 0: how full the middle is, without touching a boundary; three or four curves: a smooth dome, its highest point crown × the loop's size along the loop plane's normal (its largest component positive), leaving the curves in their plane so every continuity still holds); samples?: 8…512 stations per boundary (default 25) — or a curve network — u: [curve] (two or more one way: the surface lofts through them), v?: [curve] (crossing every u-curve once: two each way give a Coons patch, more a Gordon surface through every curve; closed curves one way are rings round a tube, closed curves both ways, two or more each, a closed ring; a curve that misses another by more than 0.01 mm is refused, naming the pair), each curve \"id\" (a curve of `sketch`) | {sketch?: id|name, curves: [ids meeting end to end]} (planar or 3D sketch curves) | {body: name, edges: [[x,y,z]] (points on a chain of its edges), continuity?: g0|g1|g2 (default g0; g1 the surface leaves tangent to the face beside a surface's open edges, g2 with its curvature too; on up to all four sides, refused where the faces beside two of them don't fit together at their corner), strength?: expr 0.1…3 (with g1 or g2 only; default 1: a factor on the length of the surface's tangent across the curve, 1 being the step to the next curve; less turns sooner after the edge and rises less past its neighbour, more follows the face further; left at 1, it is shortened where the surface would turn back over itself beside the edge, and the result's `warning` says so)}, or on any of these but a point continuity: \"mirror\", plane?: \"XY\"|\"XZ\"|\"YZ\"|construction plane|{origin, normal} (the curve lies in this mirror plane and the surface leaves the plane at a right angle, so its mirror image carries on from it with no visible line; without plane, the plane the curve lies in, so a straight curve needs one; strength as above) | {point: [x,y,z]} (a side collapsed to a point: a three-sided patch); operation?: new|join (default new; join sews the surface into the body of its first edge curve, a solid when it closes the gap; a closed ring has no open edge, so it can't be joined); omit_construction?: bool (default true: a construction curve is not a side of the patch; a boundary made only of them says why nothing was built, and one that mixes them with ordinary curves is refused, because dropping a side would build a different patch; false: a construction curve is a side, as boundaries saved before this keep). A surface body. The reply's `sides` say how it meets the faces beside each curve with g1 or g2: gap, angle and curvature difference, as inspect.continuity reports them",
        feature_common_doc!(),
    ))];

/// `surface.boundary`: a loop of sketch curves, or a network when `u` is given.
fn boundary(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("u").is_some_and(|v| !v.is_null()) {
        return network(s, p);
    }
    loop_patch(s, p)
}

/// `surface.boundary` with `curves`: one patch through two to four sketch curves in loop order.
fn loop_patch(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.boundary";
    if p.get("v").is_some_and(|v| !v.is_null()) || p.get("operation").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`v` and `operation` belong to a curve network: give its curves as `u` and `v`"));
    }
    let sketch = feature_sketch(s, p, cmd)?;
    let curves = string_list(cmd, p, "curves")?;
    if !(2..=4).contains(&curves.len()) {
        return Err(bad(cmd, "`curves` must list 2 to 4 sketch curves in loop order (or give a network as `u` and `v`)"));
    }
    // The curves must be the sketch's own, and they must run on into one another: the last station
    // of each is the first of the next, and the last boundary's end is the first one's start.
    let state = s.model.state();
    let sk = state.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch has not been solved"))?;
    let mut ends: Vec<(solidcraft_kernel::api::record::Vec2, solidcraft_kernel::api::record::Vec2)> = Vec::with_capacity(curves.len());
    for id in &curves {
        let ci = sk.sketch.curve_index(id).ok_or_else(|| bad(cmd, format!("no sketch curve `{id}`")))?;
        let pieces = sk.sketch.exact_pieces(ci);
        let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
            return Err(bad(cmd, format!("curve `{id}` has no exact geometry to build on")));
        };
        if last.end().dist(first.start()) < 1e-9 {
            return Err(bad(cmd, format!("curve `{id}` is closed: a boundary must be one side of the loop")));
        }
        ends.push((first.start(), last.end()));
    }
    // Two boundaries are the two sides of a bridge, which do not meet; three or four run round a
    // loop, so each has to end where the next begins (whichever way each was drawn).
    let scale = ends.iter().map(|(a, b)| a.dist(*b)).fold(1.0_f64, f64::max);
    let tol = scale * 1e-4 + 1e-9;
    if curves.len() >= 3 {
        let (Some(&e0), Some(&e1)) = (ends.first(), ends.get(1)) else {
            return Err(bad(cmd, "a curve is missing its ends"));
        };
        let d_b0_a1 = e0.1.dist(e1.0);
        let d_b0_b1 = e0.1.dist(e1.1);
        let d_a0_a1 = e0.0.dist(e1.0);
        let d_a0_b1 = e0.0.dist(e1.1);

        let min_d01 = d_b0_a1.min(d_b0_b1).min(d_a0_a1).min(d_a0_b1);
        if min_d01 > tol {
            return Err(bad(
                cmd,
                format!("curve `{}` ends {min_d01:.4} mm from where `{}` starts: list the curves in loop order", curves[0], curves[1]),
            ));
        }

        // Determine orientation of curve 0:
        // p_start is the start vertex of curve 0, p_curr is the junction vertex with curve 1.
        let (p_start, p_curr) = if d_b0_a1.min(d_b0_b1) <= d_a0_a1.min(d_a0_b1) { (e0.0, e0.1) } else { (e0.1, e0.0) };

        // Determine the other endpoint of curve 1 (advancing along the loop):
        let mut p_curr = if e1.0.dist(p_curr) <= e1.1.dist(p_curr) { e1.1 } else { e1.0 };

        // Chain through remaining curves (from 2 up to curves.len() - 1):
        for i in 2..ends.len() {
            let Some(&ei) = ends.get(i) else {
                return Err(bad(cmd, "a curve is missing its ends"));
            };
            let d_a = ei.0.dist(p_curr);
            let d_b = ei.1.dist(p_curr);
            let gap = d_a.min(d_b);
            if gap > tol {
                let prev = i - 1;
                return Err(bad(
                    cmd,
                    format!("curve `{}` ends {gap:.4} mm from where `{}` starts: list the curves in loop order", curves[prev], curves[i]),
                ));
            }
            p_curr = if d_a <= d_b { ei.1 } else { ei.0 };
        }

        // Closing check: the end of the last curve must meet p_start:
        let gap = p_curr.dist(p_start);
        if gap > tol {
            let last = curves.len() - 1;
            return Err(bad(
                cmd,
                format!("curve `{}` ends {gap:.4} mm from where `{}` starts: list the curves in loop order", curves[last], curves[0]),
            ));
        }
    }
    drop(state);
    let orders = match p.get("continuity") {
        None | Some(Value::Null) => vec![Continuity::G1; curves.len()],
        Some(one @ Value::String(_)) => vec![crate::params::continuity(cmd, Some(one), "`continuity`", Construction::Bridge)?; curves.len()],
        Some(v) => {
            let list = v.as_array().filter(|a| a.len() == curves.len()).ok_or_else(|| bad(cmd, "`continuity` must be one word, or one per curve"))?;
            let mut out = Vec::with_capacity(list.len());
            for x in list {
                out.push(crate::params::continuity(cmd, Some(x), "a `continuity` entry", Construction::Bridge)?);
            }
            out
        }
    };
    let crown = match p.get("crown") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && (solidcraft_geom::fill::MIN_CROWN..=solidcraft_geom::fill::MAX_CROWN).contains(x))
            .ok_or_else(|| bad(cmd, "`crown` must be a number between -0.9 and 3"))?,
    };
    let samples = match p.get("samples") {
        None | Some(Value::Null) => DEFAULT_SAMPLES,
        Some(v) => {
            let n = v.as_f64().filter(|x| x.is_finite() && x.fract() == 0.0).map(|x| x as usize);
            n.filter(|x| (MIN_SAMPLES..=MAX_SAMPLES).contains(x))
                .ok_or_else(|| bad(cmd, format!("`samples` must be a whole number of stations between {MIN_SAMPLES} and {MAX_SAMPLES}")))?
        }
    };
    let omit_construction = match p.get("omit_construction") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`omit_construction` must be true or false"))?,
    };
    add_feature(s, p, FeatureKind::SurfaceBoundary { sketch: SketchId(sketch), curves, orders, crown, samples, omit_construction })
}

/// `surface.boundary` with `u` (and `v`): one surface through a curve network.
fn network(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.boundary";
    for key in ["curves", "continuity", "crown", "samples"] {
        if p.get(key).is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, format!("`{key}` belongs to a loop of sketch curves: a network gives each curve its own continuity")));
        }
    }
    let operation = super::features::operation(p, cmd)?;
    if !matches!(operation, Operation::NewBody | Operation::Join) {
        return Err(bad(cmd, "`operation` must be new or join"));
    }
    // The sketch a bare curve id belongs to, found only when one is used.
    let mut default_sketch: Option<u64> = None;
    let u = network_curves(s, p, "u", &mut default_sketch)?;
    let v = network_curves(s, p, "v", &mut default_sketch)?;
    if u.is_empty() {
        return Err(bad(cmd, "`u` must list the curves of one direction"));
    }
    if u.len() + v.len() < 2 {
        return Err(bad(cmd, "a boundary surface needs two curves in one direction, or crossing curves"));
    }
    if operation == Operation::Join && !u.iter().chain(&v).any(|c| c.body.is_some()) {
        return Err(bad(cmd, "`operation` join needs a curve on a body's edges: the surface is sewn into that body"));
    }
    let omit_construction = super::surface::omit_construction(p, cmd)?;
    let kind = FeatureKind::SurfaceNetwork { u, v, operation, omit_construction };
    super::surface_mirror::keep_positions(s, &kind)?;
    add_feature(s, p, kind)
}

/// How boundary surface `id` meets the faces beside its sides with g1 or g2, for the reply
/// (#40199). Empty for any other feature, and where they can't be measured: the surface is built
/// all the same. The places are in the world, as the call gives its picks and as
/// `inspect.continuity` reports them; the model measures in the frame of the body the surface is in.
pub(super) fn side_reports(s: &Session, id: u64) -> Vec<BoundarySide> {
    let sides = s.model.boundary_sides(&s.doc, id).unwrap_or_default();
    let Some(result) = s.model.result(id) else { return Vec::new() };
    let frame = |made: &str| {
        let body = result.state.body(made)?;
        let component = s.doc.model_body_component(body);
        let own = if component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(component) };
        let frame = s.doc.model_body_offset(body).map_or(own, |offset| solidcraft_doc::mat_mul(&own, offset));
        (!solidcraft_doc::is_identity(&frame)).then_some(frame)
    };
    sides
        .into_iter()
        .map(|side| {
            let mut edges: Vec<_> = side.report.seams.iter().map(super::surface_analysis::edge_report).collect();
            if let Some(frame) = frame(&side.made) {
                edges.iter_mut().for_each(|edge| edge.place(|p| solidcraft_doc::apply_point(&frame, p)));
            }
            BoundarySide {
                curve: side.curve,
                body: side.body,
                continuity: side.continuity.as_str().to_string(),
                edges,
                skipped: side.report.skipped,
                unmeasured: side.report.unmeasured,
            }
        })
        .collect()
}

/// One direction of a network (`key` is `u` or `v`), checked: each curve sketch curves that exist
/// (planar or 3D), a body's edges with points on them, or a point; a continuity only on edges.
fn network_curves(s: &Session, p: &Value, key: &str, default_sketch: &mut Option<u64>) -> Result<Vec<NetworkCurve>> {
    let cmd = "surface.boundary";
    let list = match p.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad(cmd, format!("`{key}` must list curves"))),
    };
    if list.len() > MAX_NETWORK_CURVES {
        return Err(bad(cmd, format!("`{key}` may list at most {MAX_NETWORK_CURVES} curves")));
    }
    let mut out = Vec::with_capacity(list.len());
    for (k, item) in list.iter().enumerate() {
        let name = format!("{key}[{k}]");
        let mut curve = NetworkCurve {
            sketch: None,
            curves: Vec::new(),
            body: None,
            edges: Vec::new(),
            point: None,
            continuity: Continuity::G0,
            strength: None,
            mirror: None,
        };
        let obj = match item {
            Value::String(id) => {
                curve.curves = vec![id.clone()];
                None
            }
            Value::Object(_) => Some(item),
            _ => return Err(bad(cmd, format!("{name} must be a curve id or {{sketch?, curves}}, {{body, edges}} or {{point}}"))),
        };
        if let Some(o) = obj {
            let has = |k: &str| o.get(k).is_some_and(|v| !v.is_null());
            let kinds = [has("curves"), has("body") || has("edges"), has("point")];
            if kinds.iter().filter(|x| **x).count() != 1 {
                return Err(bad(cmd, format!("{name} must be one of {{sketch?, curves}}, {{body, edges}} or {{point}}")));
            }
            if has("point") {
                curve.point = Some(Position(o.get("point").and_then(vec3).ok_or_else(|| bad(cmd, format!("{name}.point must be [x, y, z]")))?));
            } else if kinds[1] {
                let body = str_(o, "body").ok_or_else(|| bad(cmd, format!("{name}.body must name a body")))?;
                if s.model.state().body(body).is_none() {
                    return Err(bad(cmd, format!("no body `{body}`")));
                }
                let edges =
                    o.get("edges").and_then(Value::as_array).ok_or_else(|| bad(cmd, format!("{name}.edges must list points on the edges")))?;
                if edges.is_empty() || edges.len() > MAX_PICKS {
                    return Err(bad(cmd, format!("{name}.edges must list 1 to {MAX_PICKS} points on a chain of edges")));
                }
                let pts: Vec<Position> = edges
                    .iter()
                    .map(|e| vec3(e).map(Position).ok_or_else(|| bad(cmd, format!("{name}.edges: a point must be [x, y, z]"))))
                    .collect::<Result<_>>()?;
                curve.body = Some(BodyName::from(body.to_string()));
                curve.edges = pts;
            } else {
                curve.curves = string_list(cmd, o, "curves")?;
                if o.get("sketch").is_some_and(|v| !v.is_null()) {
                    curve.sketch = Some(SketchId(sketch_id(s, o.get("sketch"), cmd, &format!("{name}.sketch"))?));
                }
            }
            curve.mirror = mirror_side(s, o, "continuity", &name, cmd)?;
            if curve.mirror.is_some() {
                if curve.point.is_some() {
                    return Err(bad(cmd, format!("{name} is a point: mirror applies to a curve")));
                }
            } else if let Some(g) = o.get("continuity").filter(|v| !v.is_null()) {
                let g = crate::params::continuity(cmd, Some(g), &format!("{name}.continuity"), Construction::Network)?;
                if g != Continuity::G0 && curve.body.is_none() {
                    return Err(bad(cmd, format!("{name}: g1 and g2 apply to a curve on a body's edges (a surface's open edges)")));
                }
                curve.continuity = g;
            }
            if o.get("strength").is_some_and(|v| !v.is_null()) {
                curve.strength = strength(s, o, &name, &curve)?;
            }
        }
        if curve.point.is_none() && curve.body.is_none() {
            if curve.curves.is_empty() || curve.curves.len() > MAX_CHAIN {
                return Err(bad(cmd, format!("{name} must list 1 to {MAX_CHAIN} sketch curves")));
            }
            let sketch = match curve.sketch {
                Some(id) => id.0,
                None => match *default_sketch {
                    Some(id) => id,
                    None => {
                        let id = feature_sketch(s, p, cmd)?;
                        *default_sketch = Some(id);
                        id
                    }
                },
            };
            let state = s.model.state();
            let sk = state.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch has not been solved"))?;
            for id in &curve.curves {
                if sk.sketch.curve_index(id).is_none() && sk.sketch.wire_index(id).is_none() {
                    return Err(bad(cmd, format!("{name}: no sketch curve `{id}`")));
                }
            }
            curve.sketch = Some(SketchId(sketch));
        }
        out.push(curve);
    }
    Ok(out)
}

/// A network curve's `strength` (`name` names the curve): only on a body's edges with g1 or g2, or
/// on a curve in a mirror plane, a unit-less expression from the kernel's least to its greatest
/// tangent strength. A plain 1 is the kernel's own length, so it is not saved (none).
fn strength(s: &Session, o: &Value, name: &str, curve: &NetworkCurve) -> Result<Option<solidcraft_doc::Expr>> {
    let cmd = "surface.boundary";
    if curve.mirror.is_none() && (curve.body.is_none() || curve.continuity == Continuity::G0) {
        return Err(bad(cmd, format!("{name}: `strength` applies to a curve on a body's edges with g1 or g2, or to one with mirror")));
    }
    let e = expr(o, "strength").ok_or_else(|| bad(cmd, format!("{name}.strength {}", expr_problem(o.get("strength")))))?;
    let v = crate::cmd::features::typed_value(&s.doc, &e, Kind::Unitless).map_err(|err| bad(cmd, format!("{name}.strength: {err}")))?;
    if !(MIN_TANGENT_STRENGTH..=MAX_TANGENT_STRENGTH).contains(&v) {
        return Err(bad(cmd, format!("{name}.strength must be from {MIN_TANGENT_STRENGTH} to {MAX_TANGENT_STRENGTH}, not {v}")));
    }
    Ok((!(is_bare_number(e.as_str()) && v == 1.0)).then_some(e))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn ids(v: &Value) -> Vec<String> {
        v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
    }

    fn new_sketch() -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        s
    }

    /// Two parallel 20 mm lines 10 mm apart, and the patch between them.
    fn two_walls(s: &mut Session) -> Vec<String> {
        let a = ids(&run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["created"]["curves"])[0].clone();
        let b = ids(&run(s, "sketch.line", json!({"points": [[0, 10], [20, 10]]}))["created"]["curves"])[0].clone();
        vec![a, b]
    }

    #[test]
    fn a_boundary_patch_between_two_sketch_curves_is_the_sheet_they_span() {
        for continuity in [json!("g0"), json!("g1"), json!("g2"), json!(["g1", "g2"])] {
            let mut s = new_sketch();
            let curves = two_walls(&mut s);
            let r = run(&mut s, "surface.boundary", json!({"curves": curves, "continuity": continuity}));
            let body = ids(&r["created_bodies"])[0].clone();
            // It is one face, its boundary is the two lines themselves, and it covers exactly the
            // 20 × 10 sheet between them — all four frames lie in the sketch's plane.
            let f = run(&mut s, "model.faces", json!({"body": body}));
            let faces = f["faces"].as_array().cloned().unwrap_or_default();
            assert_eq!(faces.len(), 1, "{continuity}: {f}");
            assert!((faces[0]["area"].as_f64().unwrap_or(f64::NAN) - 200.0).abs() < 1e-4, "{continuity}: {f}");
            let normal = faces[0]["plane_normal"].as_array().cloned().unwrap_or_default();
            assert_eq!(normal.len(), 3, "{continuity}: the patch is planar: {f}");
            assert!(normal[2].as_f64().unwrap_or(0.0).abs() > 1.0 - 1e-9, "{continuity}: it lies in the sketch's plane: {f}");
            let m = run(&mut s, "inspect.measure", json!({}));
            let area = m["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN);
            assert!((area - 200.0).abs() < 1e-4, "{continuity}: {area}");
        }
    }

    /// The four lines of the issue's 20 × 20 square (#34060), in loop order.
    fn square(s: &mut Session) -> Vec<String> {
        let corners = [[0, 0], [20, 0], [20, 20], [0, 20], [0, 0]];
        corners.windows(2).map(|w| ids(&run(s, "sketch.line", json!({"points": [w[0], w[1]]}))["created"]["curves"])[0].clone()).collect()
    }

    /// The area, bounding box (min, max) and edges (each edge's start, middle and end, sorted) of
    /// the only body.
    fn shape(s: &mut Session) -> (f64, [Vec<f64>; 2], Vec<Vec<f64>>) {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let corner = |k: &str| body["bbox"][k].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let name = body["name"].as_str().unwrap_or_default().to_string();
        let e = run(s, "model.edges", json!({"body": name}));
        let point = |p: &Value| p.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<f64>>()).unwrap_or_default();
        let list = e["edges"].as_array().cloned().unwrap_or_default();
        let mut edges: Vec<Vec<f64>> = list.iter().map(|x| [point(&x["start"]), point(&x["mid"]), point(&x["end"])].concat()).collect();
        edges.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        (body["area_mm2"].as_f64().unwrap_or(f64::NAN), [corner("min"), corner("max")], edges)
    }

    /// The same edges, each point within 10⁻⁹ mm (the same curve records, measured again).
    fn same_edges(a: &[Vec<f64>], b: &[Vec<f64>]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.len() == 9 && q.len() == 9 && p.iter().zip(q).all(|(x, y)| (x - y).abs() < 1e-9))
    }

    /// A crown on a loop of four curves (#34060) makes a dome: the middle of the 20 × 20 square
    /// moves along the sketch's normal (+z) by crown × the loop's size, 0.5 × 40.8 = 20.4 (the
    /// kernel's `a_crowned_loop_sheet_raises_its_middle_and_keeps_its_edges` derives the 40.8), so
    /// the box tops out at z = 20.4 with crown 0.5 and at -20.4 with -0.5: the dome is highest
    /// over the middle and never on the other side of the plane. (The box is SMLib's tight box; it
    /// is held to 10⁻⁴ of the peak.) The four edges are the flat patch's, exactly where they were,
    /// so the plan stays 0…20 each way, and the face is larger than its 400 mm² plan. Crown 0 is
    /// still the flat 400 mm². Undo, redo and a reopen rebuild the same patch.
    #[test]
    fn a_crown_raises_the_middle_of_a_loop_patch_and_keeps_its_edges() {
        let mut s = new_sketch();
        let curves = square(&mut s);
        // An equilateral triangle of side 20 beside it (100√3 mm²), for three curves.
        let apex = 10.0 * 3.0f64.sqrt();
        let corners = [json!([40, 0]), json!([60, 0]), json!([50.0, apex]), json!([40, 0])];
        let triangle: Vec<String> =
            corners.windows(2).map(|w| ids(&run(&mut s, "sketch.line", json!({"points": [w[0], w[1]]}))["created"]["curves"])[0].clone()).collect();
        run(&mut s, "surface.boundary", json!({"curves": curves, "crown": 0}));
        let (flat_area, flat_box, flat_edges) = shape(&mut s);
        assert!((flat_area - 400.0).abs() < 1e-6, "crown 0: {flat_area}");
        assert_eq!(flat_box[1].get(2).copied(), Some(0.0), "crown 0 is flat: {flat_box:?}");
        assert_eq!(flat_edges.len(), 4, "{flat_edges:?}");
        run(&mut s, "edit.undo", json!({}));
        for crown in [0.5, -0.5] {
            let peak: f64 = crown * 40.8;
            run(&mut s, "surface.boundary", json!({"curves": curves, "crown": crown}));
            let (area, [lo, hi], edges) = shape(&mut s);
            assert!(area > 400.0 + 1.0, "crown {crown}: {area}");
            assert!(same_edges(&edges, &flat_edges), "crown {crown}: the edges moved: {edges:?} against {flat_edges:?}");
            for d in 0..2 {
                assert!(lo[d].abs() < 1e-6 && (hi[d] - 20.0).abs() < 1e-6, "crown {crown}: the plan is {lo:?} … {hi:?}");
            }
            let (near, far) = if crown > 0.0 { (lo[2], hi[2]) } else { (-hi[2], -lo[2]) };
            assert!(near > -1e-6 && (far - peak.abs()).abs() <= 1e-4 * peak.abs(), "crown {crown}: z from {} to {}, the peak {peak}", lo[2], hi[2]);
            // Undo takes it away, redo and a reopen give it back as it was.
            run(&mut s, "edit.undo", json!({}));
            assert!(s.model.state().bodies.is_empty(), "undo left a body");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(shape(&mut s), (area, [lo.clone(), hi.clone()], edges.clone()), "crown {crown}: redo");
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(shape(&mut reopened), (area, [lo, hi], edges), "crown {crown}: reopened");
            run(&mut s, "edit.undo", json!({}));
        }
        // Three curves: the triangle's patch rises too, on its three edges, to crown × 10.2√7 (the
        // kernel test derives its size), to the same dome whichever of its lines is picked first
        // and whichever way round. The dome keeps the edges to the sheet's tolerance, 9.2·10⁻⁵ mm
        // here, so its box may reach that far below the plane.
        let peak = 10.2 * 7.0f64.sqrt();
        let mut areas: Vec<f64> = Vec::new();
        for order in [[0, 1, 2], [1, 2, 0], [2, 1, 0]] {
            let picked = order.map(|k| triangle[k].clone());
            run(&mut s, "surface.boundary", json!({"curves": picked}));
            let (flat_area, _, flat_edges) = shape(&mut s);
            assert!((flat_area - 100.0 * 3.0f64.sqrt()).abs() < 1e-6, "the flat triangle: {flat_area}");
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "surface.boundary", json!({"curves": picked, "crown": 1}));
            let (area, [lo, hi], edges) = shape(&mut s);
            assert!(area > 100.0 * 3.0f64.sqrt() + 1.0, "the crowned triangle: {area}");
            assert!(lo[2] > -1e-4 && (hi[2] - peak).abs() <= 1e-4 * peak, "the crowned triangle: z {} … {}, the peak {peak}", lo[2], hi[2]);
            assert!(same_edges(&edges, &flat_edges), "the triangle's edges moved: {edges:?} against {flat_edges:?}");
            run(&mut s, "edit.undo", json!({}));
            areas.push(area);
        }
        assert!(areas.iter().all(|a| (a - areas[0]).abs() < 1e-6), "one triangle, picked in another order, takes another shape: {areas:?}");
    }

    #[test]
    fn a_boundary_patch_refuses_values_it_cannot_hold() {
        let mut s = new_sketch();
        let curves = two_walls(&mut s);
        let extra = ids(&run(&mut s, "sketch.line", json!({"points": [[30, 30], [40, 40]]}))["created"]["curves"])[0].clone();
        // Curves out of loop order.
        let e = s.execute("surface.boundary", &json!({"curves": [curves[0], curves[1], extra]})).unwrap_err().to_string();
        assert!(e.contains("loop order"), "{e}");
        // Parameters and curves that make no sense.
        let cases: Vec<(Value, &str)> = vec![
            (json!({"curves": [curves[0]]}), "2 to 4"),
            (json!({"curves": [curves[0], curves[1], extra.clone(), extra.clone(), extra.clone()]}), "2 to 4"),
            (json!({"curves": [curves[0], "nope"]}), "no sketch curve"),
            (json!({"curves": curves, "continuity": "g9"}), "continuity"),
            (json!({"curves": curves, "continuity": ["g1", "g2", "g3"]}), "continuity"),
            (json!({"curves": curves, "crown": 5}), "crown"),
            (json!({"curves": curves, "crown": "full"}), "crown"),
            (json!({"curves": curves, "samples": 3}), "samples"),
            (json!({"curves": curves, "samples": 2.5}), "samples"),
            (json!({"curves": curves, "operation": "join"}), "network"),
        ];
        for (params, want) in cases {
            let e = s.execute("surface.boundary", &params).unwrap_err().to_string();
            assert!(e.contains(want), "{params}: {e}");
        }
        // Nothing was built by any of them.
        assert!(s.model.state().bodies.is_empty(), "a refused patch left a body behind");
    }
}

#[cfg(test)]
#[path = "surface_boundary_tests.rs"]
mod network_tests;
