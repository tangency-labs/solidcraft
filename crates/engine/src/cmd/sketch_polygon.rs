//! Regular sketch polygons and in-place editing around an existing support circle.

use std::f64::consts::{PI, TAU};

use solidcraft_sketch::{PolygonMode, SketchPolygon};

use super::*;

const EDIT: &str = "sketch.polygon.edit";

enum Support {
    New { center: Vec2, radius: f64 },
    Existing(usize),
}

fn build_outline(sk: &mut Sketch, mut polygon: SketchPolygon, support: Support, cmd: &str) -> Result<SketchPolygon> {
    let (center, radius) = match support {
        Support::New { center, radius } => (center, radius),
        Support::Existing(index) => (
            sk.center(index).ok_or_else(|| bad(cmd, "missing polygon centre"))?,
            sk.radius(index).ok_or_else(|| bad(cmd, "missing polygon support circle radius"))?,
        ),
    };
    let half = PI / polygon.sides as f64;
    let around_circle = polygon.mode == PolygonMode::Circumscribed;
    let (vertex_radius, offset) = if around_circle { (radius / half.cos(), half) } else { (radius, 0.0) };
    let heading = Vec2::from_angle(polygon.rotation);
    let corners: Vec<_> = (0..polygon.sides)
        .map(|i| {
            let step = Vec2::from_angle(offset + TAU * i as f64 / polygon.sides as f64);
            center + (heading * step.x + heading.perp() * step.y) * vertex_radius
        })
        .collect();
    let (lines, points) = polygon_lines(sk, &corners, &polygon.curves)?;
    for pair in lines.windows(2) {
        if let [a, b] = pair {
            polygon.constraints.push(add_c(sk, ConstraintKind::Equal { a: *a, b: *b })?);
        }
    }
    let circ = match support {
        Support::New { .. } => construction_circle(sk, center, radius)?,
        Support::Existing(index) => index,
    };
    polygon.support_circle = sk.curves.get(circ).ok_or_else(|| bad(cmd, "missing polygon support circle"))?.id.clone();
    // Equal tangent sides alone can flex into a rhombus (#7395). Constrain the vertices
    // to a concentric circle and hold a single side tangent to the support circle.
    let vertices_circle = if around_circle {
        let corner = construction_circle(sk, center, vertex_radius)?;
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
    let radius = match support {
        Support::New { radius, .. } => radius,
        Support::Existing(_) => 0.0,
    };
    let paper = s.sheet_sketching();
    let mut support_circle = None;
    let (out, info) = draw(s, p, cmd, |sk, doc| {
        let init = empty_polygon(sk.fresh("polygon")?, sides, mode, rotation);
        let polygon = build_outline(sk, init, support, cmd)?;
        support_circle = Some(polygon.support_circle.clone());
        let mut constraints = polygon.constraints.clone();
        if let Some((e, diameter)) = &size {
            let circ = sk.curve_index(&polygon.support_circle).ok_or_else(|| bad(cmd, "missing polygon support circle"))?;
            constraints.push(size_dimension(sk, doc, paper, cmd, e, *diameter, circ, radius)?);
        }
        let out = (polygon.curves.clone(), constraints);
        sk.polygons.push(polygon);
        Ok(out)
    })?;
    let support_circle = support_circle.ok_or_else(|| bad(cmd, "missing polygon support circle"))?;
    reply(support_circle, out.0, out.1, info)
}

fn reply(support_circle: String, curves: Vec<String>, constraints: Vec<String>, sketch: Value) -> Result<Value> {
    let reply = PolygonResult { curves, constraints, sketch, support_circle, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

fn sides(n: f64, cmd: &str) -> Result<usize> {
    if !(SketchPolygon::MIN_SIDES as f64..=SketchPolygon::MAX_SIDES as f64).contains(&n) || n.fract() != 0.0 {
        return Err(bad(cmd, "sides must be an integer from 3 to 200"));
    }
    Ok(n as usize)
}

fn draw_sides(p: &Value, cmd: &str) -> Result<usize> {
    sides(num(p, "sides").unwrap_or(6.0), cmd)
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
    let center = req_vec2(cmd, p, "center")?;
    let radius = radius_arg(p, cmd)?;
    let sides = draw_sides(p, cmd)?;
    let rotation = num(p, "angle").unwrap_or(90.0).to_radians();
    create(s, p, cmd, Shape { support: Support::New { center, radius }, sides, mode: PolygonMode::Inscribed, rotation, size: None })
}

pub(super) fn circumscribed(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.circumscribed";
    let center = req_vec2(cmd, p, "center")?;
    let (radius, size) = circle_size(s, p, cmd)?;
    let sides = sides_expr(s, p, cmd)?;
    let rotation = num(p, "angle").unwrap_or(90.0).to_radians();
    create(s, p, cmd, Shape { support: Support::New { center, radius }, sides, mode: PolygonMode::Circumscribed, rotation, size })
}

pub(super) fn edge(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.polygon.edge";
    let (a, b) = (req_vec2(cmd, p, "p0")?, req_vec2(cmd, p, "p1")?);
    let sides = draw_sides(p, cmd)?;
    let length = a.dist(b);
    if length < 1e-9 {
        return Err(bad(cmd, "the points must differ"));
    }
    let half = PI / sides as f64;
    let radius = length / (2.0 * half.sin());
    let apothem = radius * half.cos();
    let mid = (a + b) * 0.5;
    let dir = (b - a).normalized().unwrap_or(Vec2::X);
    let center = mid + dir.perp() * apothem;
    let rotation = (a - center).angle();
    create(s, p, cmd, Shape { support: Support::New { center, radius }, sides, mode: PolygonMode::Edge, rotation, size: None })
}

pub(super) fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let req: PolygonEditParams = crate::schema::read(EDIT, p)?;
    let sides = req.sides.map(|n| sides(n, EDIT)).transpose()?;
    if req.rotation.is_some_and(|rotation| !rotation.is_finite()) {
        return Err(bad(EDIT, "rotation must be finite"));
    }
    let sketch = sketch_store::read_stored(s, p, EDIT)?;
    let old = sketch.polygons.iter().find(|polygon| polygon.id == req.polygon).ok_or_else(|| bad(EDIT, "unknown sketch polygon"))?;
    let sides = sides.unwrap_or(old.sides);
    let mode = req.mode.map(PolygonMode::from).unwrap_or(old.mode);
    let rotation = req.rotation.unwrap_or(old.rotation);
    if (sides, mode, rotation) == (old.sides, old.mode, old.rotation) {
        return reply(old.support_circle.clone(), old.curves.clone(), old.constraints.clone(), Value::Null);
    }
    let (polygon, info) = edit(s, p, EDIT, true, |sk, _| {
        let index = sk.polygons.iter().position(|polygon| polygon.id == req.polygon).ok_or_else(|| bad(EDIT, "unknown sketch polygon"))?;
        // Remove the record before its old outline so ordinary deletion does not retire it.
        let old = sk.polygons.remove(index);
        let obsolete: Vec<_> = old.curves.iter().chain(old.corner_circle.iter()).filter_map(|id| sk.curve_index(id)).collect();
        sk.constraints.retain(|c| !old.constraints.contains(&c.id));
        sk.remove_curves(&obsolete);
        let circ = sk.curve_index(&old.support_circle).ok_or_else(|| bad(EDIT, "missing polygon support circle"))?;
        let mut update = empty_polygon(old.id, sides, mode, rotation);
        if sides == old.sides {
            // Mode and rotation keep the same ordered outline references.
            update.curves = old.curves;
        }
        let polygon = build_outline(sk, update, Support::Existing(circ), EDIT)?;
        sk.polygons.insert(index.min(sk.polygons.len()), polygon.clone());
        Ok(polygon)
    })?;
    reply(polygon.support_circle, polygon.curves, polygon.constraints, info)
}
