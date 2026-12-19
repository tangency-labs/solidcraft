//! Regular sketch polygons and in-place editing around an existing support circle.

use solidcraft_sketch::{ClosedLoop, Misshapen, PolygonMode, SketchPolygon};

use super::*;

const EDIT: &str = "sketch.polygon.edit";

enum Support {
    New { center: Vec2, radius: f64, exprs: PointExprs },
    Existing(usize),
}

/// What an edit keeps of the outline it builds again, by index: the first `points.len()`
/// corners and `lines.len()` sides, and the construction circle through the corners.
#[derive(Default)]
struct Kept {
    points: Vec<usize>,
    lines: Vec<usize>,
    corner_circle: Option<usize>,
}

fn build_outline(sk: &mut Sketch, mut polygon: SketchPolygon, support: Support, kept: Kept, cmd: &str) -> Result<SketchPolygon> {
    let (center, radius) = match &support {
        Support::New { center, radius, .. } => (*center, *radius),
        Support::Existing(index) => (
            sk.center(*index).ok_or_else(|| bad(cmd, "missing polygon centre"))?,
            sk.radius(*index).ok_or_else(|| bad(cmd, "missing polygon support circle radius"))?,
        ),
    };
    let n = polygon.sides;
    let around_circle = polygon.mode == PolygonMode::Circumscribed;
    let corners = SketchPolygon::corners(center, radius, n, polygon.mode, polygon.rotation);
    // A kept corner moves to its new place, so whatever else ends on it moves with it.
    let mut points = Vec::with_capacity(n);
    for (i, at) in corners.iter().enumerate() {
        match kept.points.get(i) {
            Some(&index) => {
                sk.points.get_mut(index).ok_or_else(|| bad(cmd, "missing polygon corner"))?.pos = *at;
                points.push(index);
            }
            None => points.push(sk.add_point(*at, None)?),
        }
    }
    let construction = !kept.lines.is_empty() && kept.lines.iter().all(|&i| sk.curves.get(i).is_some_and(|curve| curve.construction));
    let mut lines = Vec::with_capacity(n);
    for i in 0..n {
        match kept.lines.get(i) {
            Some(&index) => lines.push(index),
            None => {
                let (Some(a), Some(b)) = (points.get(i), points.get((i + 1) % n)) else { continue };
                let line = sk.add_line_pts(*a, *b, None)?;
                if let Some(curve) = sk.curves.get_mut(line) {
                    curve.construction = construction;
                }
                lines.push(line);
            }
        }
    }
    for pair in lines.windows(2) {
        if let [a, b] = pair {
            polygon.constraints.push(add_c(sk, ConstraintKind::Equal { a: *a, b: *b })?);
        }
    }
    let circ = match support {
        Support::New { exprs, .. } => {
            let circle = construction_circle(sk, center, radius)?;
            place_point(sk, curve_centre(sk, circle).as_ref(), exprs);
            circle
        }
        Support::Existing(index) => index,
    };
    polygon.support_circle = sk.curves.get(circ).ok_or_else(|| bad(cmd, "missing polygon support circle"))?.id.clone();
    // Equal tangent sides alone can flex into a rhombus (#7395). Constrain the vertices
    // to a concentric circle and hold a single side tangent to the support circle.
    let vertices_circle = if around_circle {
        let reach = SketchPolygon::corner_radius(radius, n, polygon.mode);
        let corner = match kept.corner_circle {
            Some(index) => {
                let circle = sk.curves.get_mut(index).ok_or_else(|| bad(cmd, "missing polygon corner circle"))?;
                let solidcraft_sketch::CurveKind::Circle { c, r } = &mut circle.kind else {
                    return Err(bad(cmd, "the polygon corner circle is not a circle"));
                };
                *r = reach;
                let c = *c;
                sk.points.get_mut(c).ok_or_else(|| bad(cmd, "missing polygon corner circle centre"))?.pos = center;
                index
            }
            None => construction_circle(sk, center, reach)?,
        };
        polygon.corner_circle = sk.curves.get(corner).map(|curve| curve.id.clone());
        polygon.constraints.push(add_c(sk, ConstraintKind::Concentric { a: circ, b: corner })?);
        corner
    } else {
        circ
    };
    for p in points {
        polygon.constraints.push(add_c(sk, ConstraintKind::PointOnCurve { p, c: vertices_circle })?);
    }
    if around_circle && let Some(first) = lines.first() {
        polygon.constraints.push(add_c(sk, ConstraintKind::Tangent { a: *first, b: circ })?);
    }
    polygon.curves = ids_of(sk, &lines);
    Ok(polygon)
}

/// What holds sketch point `i` in place, if anything does: a lock, a projection, a Fix or
/// pierce relation (named), a fixed curve or expressions.
fn corner_hold(sk: &Sketch, i: usize) -> Option<String> {
    let point = sk.points.get(i)?;
    if let Some(c) = sk.constraints.iter().find(|c| match c.kind {
        ConstraintKind::Fix { p } | ConstraintKind::Pierce { p, .. } => p == i,
        _ => false,
    }) {
        return Some(format!("held in place by the relation `{}`", c.id));
    }
    if point.fixed || point.link.is_some() || sk.point_locked(i) {
        return Some("fixed".into());
    }
    point.exprs.is_some().then(|| "placed by expressions".into())
}

/// The loops of `loops` that `sk` leaves misshapen ([`ClosedLoop::misshapen`]), by index.
fn misshapen(sk: &Sketch, loops: &[ClosedLoop]) -> Vec<(usize, Misshapen)> {
    loops.iter().enumerate().filter_map(|(i, l)| Some((i, l.misshapen(sk)?))).collect()
}

/// Why an edit is refused that would leave `broken` (of `loops`) misshapen: each loop named, a
/// polygon (a loop round its corners) by its id and another profile by its curves, with how it
/// would break.
fn misshapen_refusal(sk: &Sketch, loops: &[ClosedLoop], broken: &[(usize, Misshapen)]) -> String {
    let named: Vec<String> = broken
        .iter()
        .filter_map(|&(i, how)| {
            let l = loops.get(i)?;
            let polygon = sk.polygons.iter().find(|p| l.runs_round(sk, &p.curves));
            let name = match polygon {
                Some(p) => format!("the polygon `{}`", p.id),
                None => {
                    let ids: Vec<String> = l.curves.iter().take(6).map(|c| format!("`{c}`")).collect();
                    let more = if l.curves.len() > 6 { ", ..." } else { "" };
                    format!("the profile of {}{more}", ids.join(", "))
                }
            };
            Some(format!("{name} would {}", how.describe()))
        })
        .collect();
    let what = if named.is_empty() { "geometry joined to the polygon would fold or collapse".to_string() } else { named.join("; ") };
    format!("{what}: nothing joined to the polygon keeps its shape there; free what holds it, or detach it, to edit the polygon")
}

/// Why an edit is refused whose held solve the relations `failing` (other than the polygon's own
/// `own`) did not let through: they hold the polygon as it is. A dimension is named as one,
/// as what holds its size (a side length that a new count of sides cannot keep).
fn held_refusal(sk: &Sketch, failing: &[String], own: &[String]) -> String {
    let (mut dimensions, mut relations) = (Vec::new(), Vec::new());
    for id in failing.iter().filter(|id| !own.contains(id)) {
        let dimension = sk.constraints.iter().any(|c| c.id == *id && c.kind.is_dimension());
        if dimension { &mut dimensions } else { &mut relations }.push(format!("`{id}`"));
    }
    let mut parts = Vec::new();
    if !dimensions.is_empty() {
        let noun = if dimensions.len() == 1 { "the dimension" } else { "the dimensions" };
        parts.push(format!("{noun} {}", dimensions.join(", ")));
    }
    if !relations.is_empty() {
        let noun = if relations.len() == 1 { "the relation" } else { "the relations" };
        parts.push(format!("{noun} {}", relations.join(", ")));
    }
    if parts.is_empty() {
        return "other relations on the polygon's sides or corners hold it as it is: remove them to edit it".into();
    }
    let one = dimensions.len() + relations.len() == 1;
    let (verb, them) = if one { ("holds", "it") } else { ("hold", "them") };
    format!("{} on the polygon's sides or corners {verb} it as it is: remove {them} to edit the polygon", parts.join(" and "))
}

fn construction_circle(sk: &mut Sketch, center: Vec2, radius: f64) -> Result<usize> {
    let i = sk.add_circle(center, radius, None, None)?;
    if let Some(circle) = sk.curves.get_mut(i) {
        circle.construction = true;
    }
    Ok(i)
}

fn empty_polygon(id: String, sides: usize, mode: PolygonMode, rotation: f64) -> SketchPolygon {
    SketchPolygon { id, sides, mode, rotation, support_circle: String::new(), curves: Vec::new(), corner_circle: None, constraints: Vec::new() }
}

/// The shape a polygon command draws: its support circle, number of sides, mode and rotation.
struct Shape {
    support: Support,
    sides: usize,
    mode: PolygonMode,
    rotation: f64,
    /// The expression the size was typed as when it names parameters, with whether it is a
    /// diameter: the support circle then gets a dimension driven by it, so the polygon follows
    /// the parameters.
    size: Option<(String, bool)>,
}

fn create(s: &mut Session, p: &Value, cmd: &str, shape: Shape) -> Result<Value> {
    let Shape { support, sides, mode, rotation, size } = shape;
    let radius = match &support {
        Support::New { radius, .. } => *radius,
        Support::Existing(_) => 0.0,
    };
    let paper = s.sheet_sketching();
    let centre_placed = matches!(&support, Support::New { exprs, .. } if places(exprs));
    let mut support_circle = None;
    let (out, info) = draw_leaving(s, p, cmd, |sk, doc| {
        let init = empty_polygon(sk.fresh("polygon")?, sides, mode, rotation);
        let polygon = build_outline(sk, init, support, Kept::default(), cmd)?;
        support_circle = Some(polygon.support_circle.clone());
        let mut constraints = polygon.constraints.clone();
        if let Some((e, diameter)) = &size {
            let circ = sk.curve_index(&polygon.support_circle).ok_or_else(|| bad(cmd, "missing polygon support circle"))?;
            constraints.push(size_dimension(sk, doc, paper, cmd, e, *diameter, circ, radius)?);
        }
        // The concentric corner circle follows the placed support centre already; do not
        // join its centre to a point where it starts.
        let held: Vec<usize> = polygon
            .corner_circle
            .as_deref()
            .filter(|_| centre_placed)
            .and_then(|id| sk.curve_index(id))
            .and_then(|i| curve_centre(sk, i))
            .into_iter()
            .collect();
        let out = (polygon.curves.clone(), constraints, held);
        sk.polygons.push(polygon);
        Ok(out)
    })?;
    let support_circle = support_circle.ok_or_else(|| bad(cmd, "missing polygon support circle"))?;
    reply(support_circle, out.0, out.1, info)
}

fn reply(support_circle: String, curves: Vec<String>, constraints: Vec<String>, sketch: Value) -> Result<Value> {
    reply_edit(PolygonResult {
        curves,
        constraints,
        sketch,
        support_circle,
        created: None,
        removed: None,
        detached: Vec::new(),
        param_warnings: Vec::new(),
    })
}

fn reply_edit(reply: PolygonResult) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn sides(n: f64, cmd: &str) -> Result<usize> {
    if !(SketchPolygon::MIN_SIDES as f64..=SketchPolygon::MAX_SIDES as f64).contains(&n) || n.fract() != 0.0 {
        return Err(bad(cmd, "sides must be an integer from 3 to 200"));
    }
    Ok(n as usize)
}

fn draw_sides(p: &Value, cmd: &str) -> Result<usize> {
    match p.get("sides") {
        None | Some(Value::Null) => sides(6.0, cmd),
        Some(_) => sides(num(p, "sides").unwrap_or(f64::NAN), cmd),
    }
}

/// `sides` typed as an expression over the design's parameters, or as a number. The count is read
/// when the polygon is drawn: the sketch has no way to add or remove sides when a parameter
/// changes later (a circular sketch pattern's `count` is what follows one).
fn sides_expr(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    if !p.get("sides").is_some_and(Value::is_string) {
        return draw_sides(p, cmd);
    }
    let e = req_expr(cmd, p, "sides")?;
    let n = s.doc.eval(&e, Kind::Unitless).map_err(|e| bad(cmd, format!("sides: {e}")))?;
    sides(n, cmd)
}

pub(super) fn inscribed(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.inscribed";
    let (center, exprs) = placed_arg(s, p, "center", cmd)?;
    let radius = radius_arg(p, cmd)?;
    let sides = draw_sides(p, cmd)?;
    let rotation = SketchPolygon::wrapped_rotation_degrees(number_or(p, "angle", 90.0, cmd)?);
    create(s, p, cmd, Shape { support: Support::New { center, radius, exprs }, sides, mode: PolygonMode::Inscribed, rotation, size: None })
}

pub(super) fn circumscribed(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.circumscribed";
    let (center, exprs) = placed_arg(s, p, "center", cmd)?;
    let (radius, size) = circle_size(s, p, cmd)?;
    let sides = sides_expr(s, p, cmd)?;
    let rotation = SketchPolygon::wrapped_rotation_degrees(number_or(p, "angle", 90.0, cmd)?);
    create(s, p, cmd, Shape { support: Support::New { center, radius, exprs }, sides, mode: PolygonMode::Circumscribed, rotation, size })
}

pub(super) fn edge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.edge";
    let (a, b) = (req_vec2(cmd, p, "p0")?, req_vec2(cmd, p, "p1")?);
    let sides = draw_sides(p, cmd)?;
    let (center, radius, rotation) = SketchPolygon::from_edge(a, b, sides).ok_or_else(|| bad(cmd, "the points must differ"))?;
    create(
        s,
        p,
        cmd,
        Shape { support: Support::New { center, radius, exprs: PointExprs::default() }, sides, mode: PolygonMode::Edge, rotation, size: None },
    )
}

pub(super) fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let req: PolygonEditParams = crate::schema::read(EDIT, p)?;
    let sides = req.sides.map(|n| sides(n, EDIT)).transpose()?;
    if req.rotation.is_some_and(|rotation| !rotation.is_finite()) {
        return Err(bad(EDIT, "rotation must be finite"));
    }
    let sketch = sketch_store::read_for_command(s, p, EDIT)?;
    let old = sketch.polygons.iter().find(|polygon| polygon.id == req.polygon).ok_or_else(|| bad(EDIT, "unknown sketch polygon"))?;
    let sides = sides.unwrap_or(old.sides);
    let mode = req.mode.map(PolygonMode::from).unwrap_or(old.mode);
    // Without one asked for, the polygon stays turned as it is drawn now: a drag or a solve may
    // have turned it since its rotation was saved.
    let current = old.current_rotation(&sketch);
    let rotation = req.rotation.map_or(current, SketchPolygon::wrapped_rotation);
    if (sides, mode, rotation) == (old.sides, old.mode, current) {
        return reply(old.support_circle.clone(), old.curves.clone(), old.constraints.clone(), Value::Null);
    }
    // The drawing's closed loops as it is solved now: the edit leaves every one it moves its shape.
    let through: Vec<usize> =
        old.curves.iter().filter_map(|id| sketch.curves.get(sketch.curve_index(id)?)).flat_map(|curve| curve.kind.point_ids()).collect();
    let loops = sketch.closed_loops(&through).map_err(|_| {
        bad(EDIT, "too many connected curves to verify joined profiles: detach the polygon or simplify the connected sketch to edit it")
    })?;
    let model = !s.sheet_sketching();
    let params_before: Vec<String> = s.doc.params.iter().map(|param| param.name.clone()).collect();
    let ((polygon, mut removed, detached, settled), info) = edit(s, p, EDIT, true, |sk, _doc| {
        let index = sk.polygons.iter().position(|polygon| polygon.id == req.polygon).ok_or_else(|| bad(EDIT, "unknown sketch polygon"))?;
        // Remove the record before its old outline so ordinary deletion does not retire it.
        let old = sk.polygons.remove(index);
        let corner_ids = old
            .curves
            .iter()
            .map(|id| match sk.curves.get(sk.curve_index(id)?)?.kind {
                solidcraft_sketch::CurveKind::Line { a, .. } => sk.points.get(a).map(|point| point.id.clone()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad(EDIT, "the polygon's outline is incomplete"))?;
        // Corner i and side i (from corner i to corner i + 1) stay where the new outline has
        // them: every corner a smaller count still has, and every side between two of them. With
        // the count unchanged that is every side, the closing one too.
        let kept_corners = sides.min(old.sides);
        let kept_sides = if sides == old.sides { sides } else { kept_corners - 1 };
        for id in corner_ids.iter().take(kept_corners) {
            if let Some(why) = sk.point_index(id).and_then(|i| corner_hold(sk, i)) {
                return Err(bad(EDIT, format!("corner `{id}` is {why}: free it to edit the polygon")));
            }
        }
        let keep_corner_circle = mode == PolygonMode::Circumscribed;
        if let Some(id) = &old.corner_circle {
            let index = sk.curve_index(id).ok_or_else(|| bad(EDIT, "missing polygon corner circle"))?;
            let circle = sk.curves.get(index).ok_or_else(|| bad(EDIT, "missing polygon corner circle"))?;
            let CurveKind::Circle { c, r } = circle.kind else { return Err(bad(EDIT, "the polygon corner circle is not a circle")) };
            let radius_held = sk.curve_locked(index);
            let centre_held = corner_hold(sk, c).is_some();
            let changes_held = if keep_corner_circle {
                let support = sk.curve_index(&old.support_circle).ok_or_else(|| bad(EDIT, "missing polygon support circle"))?;
                let radius = sk.radius(support).ok_or_else(|| bad(EDIT, "missing polygon support circle radius"))?;
                let centre = sk.center(support).ok_or_else(|| bad(EDIT, "missing polygon centre"))?;
                let reach = SketchPolygon::corner_radius(radius, sides, mode);
                (radius_held && (reach - r).abs() > 1e-9) || (centre_held && sk.point(c).is_some_and(|at| at.dist(centre) > 1e-9))
            } else {
                radius_held || centre_held
            };
            if changes_held {
                return Err(bad(EDIT, format!("corner circle `{id}` is held in place: free it to edit the polygon")));
            }
        }
        let obsolete: Vec<String> =
            old.curves.iter().skip(kept_sides).chain(old.corner_circle.iter().filter(|_| !keep_corner_circle)).cloned().collect();
        // The polygon's own relations are made again for the new outline.
        sk.constraints.retain(|c| !old.constraints.contains(&c.id));
        let constraints_before: Vec<(String, bool)> = sk.constraints.iter().map(|c| (c.id.clone(), c.kind.is_dimension())).collect();
        let points_before: Vec<String> = sk.points.iter().map(|point| point.id.clone()).collect();
        let obsolete_indices: Vec<usize> = obsolete.iter().filter_map(|id| sk.curve_index(id)).collect();
        sk.remove_curves(&obsolete_indices);
        let mut removed = PolygonRemoved { curves: obsolete, ..PolygonRemoved::default() };
        removed.points = points_before.into_iter().filter(|id| sk.point_index(id).is_none()).collect();
        for (id, dimension) in constraints_before {
            if !sk.constraints.iter().any(|c| c.id == id) {
                if dimension { &mut removed.dimensions } else { &mut removed.constraints }.push(id);
            }
        }
        let detached: Vec<String> = corner_ids.iter().skip(kept_corners).filter(|id| sk.point_index(id).is_some()).cloned().collect();
        let find = |sk: &Sketch, ids: &[String], what: &str| -> Result<Vec<usize>> {
            ids.iter()
                .map(|id| sk.point_index(id).or_else(|| sk.curve_index(id)).ok_or_else(|| bad(EDIT, format!("missing polygon {what} `{id}`"))))
                .collect()
        };
        let kept = Kept {
            points: find(sk, &corner_ids[..kept_corners], "corner")?,
            lines: old
                .curves
                .iter()
                .take(kept_sides)
                .map(|id| sk.curve_index(id).ok_or_else(|| bad(EDIT, format!("missing polygon side `{id}`"))))
                .collect::<Result<_>>()?,
            corner_circle: old.corner_circle.as_deref().filter(|_| keep_corner_circle).and_then(|id| sk.curve_index(id)),
        };
        let circ = sk.curve_index(&old.support_circle).ok_or_else(|| bad(EDIT, "missing polygon support circle"))?;
        // Where the kept corners are drawn, before the new outline moves them.
        let drawn: Vec<(usize, Vec2)> = kept.points.iter().filter_map(|&i| Some((i, sk.point(i)?))).collect();
        let update = empty_polygon(old.id, sides, mode, rotation);
        let polygon = build_outline(sk, update, Support::Existing(circ), kept, EDIT)?;
        // The polygon goes where the edit puts it and what is joined to it follows: the solve
        // holds its corners and support circle, so a corner shared with other geometry moves
        // that geometry rather than turning the polygon back. Relations that keep the polygon
        // from going there are named. Everything the edit places is held: the corners, the
        // support circle and a circumscribed polygon's corner circle, so the relations among
        // them alone move nothing. A free corner circle would leave the step walk below a
        // relation it cannot keep partway: the corners the edit adds sit where they end up,
        // the kept ones are still on their way there, and no one circle passes through both.
        let corner_circle = polygon.corner_circle.as_deref().and_then(|id| sk.curve_index(id));
        let mut hold = solidcraft_sketch::Hold { points: Vec::new(), radii: [circ].into_iter().chain(corner_circle).collect() };
        for id in &polygon.curves {
            if let Some(solidcraft_sketch::CurveKind::Line { a, b }) =
                sk.curve_index(id).and_then(|i| sk.curves.get(i)).map(|curve| curve.kind.clone())
            {
                hold.points.extend([a, b]);
            }
        }
        for index in [circ].into_iter().chain(corner_circle) {
            if let Some(solidcraft_sketch::CurveKind::Circle { c, .. }) = sk.curves.get(index).map(|curve| curve.kind.clone()) {
                hold.points.push(c);
            }
        }
        let start = sk.clone();
        let held = solidcraft_sketch::solve_with(sk, &hold, None, solidcraft_sketch::Analysis::StatusOnly, None);
        // One jump can pull what is joined to the polygon onto another solution of its relations
        // (a polygon sharing a side folded into a zig-zag, one sharing a corner collapsed), which
        // breaks no relation; or leave it stuck between two (a triangle on a side whose far
        // corner starts in line with where that side goes), and fail without any relation being
        // in the way. Either way the polygon is turned there in steps, each solved from the last,
        // so what is joined to it follows. Where no step keeps every loop, it is refused for the
        // loops; where the walk reaches the end and the end does not solve, for the relations
        // that hold the polygon as it is.
        let jumped = if held.ok() { misshapen(sk, &loops) } else { Vec::new() };
        if !held.ok() || !jumped.is_empty() {
            *sk = start;
            let centre = sk.center(circ).ok_or_else(|| bad(EDIT, "missing polygon centre"))?;
            let moves = drawn.iter().filter_map(|&(i, from)| Some((i, from, sk.point(i)?))).collect();
            let turn = solidcraft_sketch::HeldTurn { centre, moves };
            match solidcraft_sketch::solve_held_turn(sk, &hold, &turn, &loops) {
                Ok(_) => {}
                Err(solidcraft_sketch::TurnRefused::Unsolved(failing)) => {
                    return Err(bad(EDIT, held_refusal(sk, &failing, &polygon.constraints)));
                }
                // No loop named, and the jump did not solve either: the relations it left
                // broken are what is in the way.
                Err(solidcraft_sketch::TurnRefused::Misshapen(broken)) if broken.is_empty() && !held.ok() => {
                    return Err(bad(EDIT, held_refusal(sk, &held.failing, &polygon.constraints)));
                }
                Err(solidcraft_sketch::TurnRefused::Misshapen(broken)) => {
                    let broken = if broken.is_empty() { jumped } else { broken };
                    return Err(bad(EDIT, misshapen_refusal(sk, &loops, &broken)));
                }
            }
        }
        // The loops as the edit leaves them, for the check after the store's own solve.
        let settled: Vec<ClosedLoop> = loops.iter().map(|l| l.retraced(sk).unwrap_or_else(|| l.clone())).collect();
        sk.polygons.insert(index.min(sk.polygons.len()), polygon.clone());
        Ok((polygon, removed, detached, settled))
    })?;
    // Relations a person put on the sides or corners can hold the polygon turned as it was (a
    // side made horizontal): the solve then turns it back, and the edit did not do what it says.
    let stored = sketch_store::read_for_command(s, p, EDIT)?;
    if stored.polygons.iter().find(|record| record.id == polygon.id).and_then(|record| record.turned_as_recorded(&stored, 1e-6)) == Some(false) {
        return Err(bad(EDIT, "other relations on the polygon's sides or corners hold it turned as it was: remove them to turn it"));
    }
    // Nor may the solve after the edit fold, collapse or turn over a loop the edit placed.
    let broken = misshapen(&stored, &settled);
    if !broken.is_empty() {
        return Err(bad(EDIT, misshapen_refusal(&stored, &settled, &broken)));
    }
    // A parameter only a removed dimension used goes with it, as `sketch.delete` does.
    if model && !removed.dimensions.is_empty() {
        s.doc_mut().prune_model_params();
        removed.parameters = params_before.into_iter().filter(|name| !s.doc.params.iter().any(|param| param.name == *name)).collect();
    }
    reply_edit(PolygonResult {
        support_circle: polygon.support_circle,
        curves: polygon.curves,
        constraints: polygon.constraints,
        sketch: info,
        created: None,
        removed: (!removed.is_empty()).then_some(removed),
        detached,
        param_warnings: Vec::new(),
    })
}
