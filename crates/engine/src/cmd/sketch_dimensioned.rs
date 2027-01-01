//! Shape creation and its driving dimensions form one command and one undo step: the typed
//! values, with `as_drawn` every other size of the shape at its size as drawn, and with `locate`
//! its place from the sketch origin until nothing of it is left free.
//!
//! [`dimension_roles`] is the one list of the sizes each creator has. The UI asks it which
//! creators can be dimensioned on creation, so a creator added here (with its entities in
//! `draw`) needs nothing else to take part. `locate` needs nothing per creator: it works on the
//! points any creator reports, along the directions of an [`OriginFrame`].
//!
//! 3D sketches: their curves (`sketch.line3d`…) take no constraints yet. Once they do, a 3D
//! creator joins [`dimension_roles`] with its roles and entities, and `locate` gets a frame with a
//! Z direction; the UI routes the 3D tools through `tools::draw`, which asks `dimension_roles`.
use cad_values::{Vec2, Vec3};
use serde_json::{Map, Value, json};
use solidcraft_doc::expr::{Kind, definition, without_formula_marker};

use crate::{
    Result, Session,
    params::{bad, bool_, expr, str_},
    schema::{frame::SketchSolve, sketch_dimensioned::DrawDimensionedResult},
};

/// The dimension roles of a sketch creator, in the order `as_drawn` adds them, or None when
/// `sketch.draw.dimensioned` cannot dimension it. Roles of one [`ALTERNATIVES`] pair are two
/// readings of one size: only the first given (or listed) of them is placed.
pub fn dimension_roles(creator: &str) -> Option<&'static [&'static str]> {
    Some(match creator {
        "sketch.line" | "sketch.line.midpoint" => &["length", "angle"],
        // The first edge as drawn by the first two clicks, then the width across from it (#29733).
        "sketch.rectangle.three_point" => &["length", "angle", "width"],
        "sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded" => &["width", "height"],
        // A circle is dimensioned by its diameter unless a radius is given.
        "sketch.circle.center" | "sketch.circle.two_point" | "sketch.circle.three_point" => &["diameter", "radius"],
        "sketch.arc.center_point" => &["radius", "diameter", "sweep"],
        "sketch.ellipse" => &["major_radius", "minor_radius"],
        "sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point" => &["length", "width"],
        // The first edge's whole length, and the width across from it (#4798).
        "sketch.rectangle.edge_center" => &["length", "width"],
        "sketch.slot.arc_center" => &["radius", "sweep", "width"],
        "sketch.slot.arc_three_point" => &["width"],
        "sketch.polygon.inscribed" | "sketch.polygon.circumscribed" => &["radius"],
        // A polygon drawn by a side can be sized by that side instead (#11271).
        "sketch.polygon.edge" => &["radius", "length"],
        _ => return None,
    })
}

/// The sizes of a creator that takes typed values only: never placed as drawn or located, so a
/// plain click draws what it did before. The 3-Point Arc's Radius and Sweep boxes (#20719).
fn typed_roles(creator: &str) -> Option<&'static [&'static str]> {
    (creator == "sketch.arc.three_point").then_some(&["radius", "diameter", "sweep"][..])
}

/// Roles that measure the same size two ways: a shape takes one of each pair. Only the edge
/// polygon has both a radius and a length.
const ALTERNATIVES: &[[&str; 2]] = &[["radius", "diameter"], ["radius", "length"]];

/// The roles to place: the given ones, then (`as_drawn`) each other role of `roles` that is not
/// an alternative of one already placed. None stands for the size as drawn.
fn wanted<'a>(roles: &[&'a str], given: &'a Map<String, Value>, as_drawn: bool) -> Vec<(&'a str, Option<&'a Value>)> {
    let mut wanted: Vec<(&str, Option<&Value>)> = given.iter().map(|(role, value)| (role.as_str(), Some(value))).collect();
    if as_drawn {
        for role in roles {
            let placed = |r: &str| wanted.iter().any(|(w, _)| *w == r);
            let alternative_placed = ALTERNATIVES.iter().any(|pair| pair.contains(role) && pair.iter().any(|other| other != role && placed(other)));
            if !placed(role) && !alternative_placed {
                wanted.push((role, None));
            }
        }
    }
    wanted
}

pub(super) fn draw(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.draw.dimensioned";
    let on_sheet = s.sheet_sketching();
    let create = str_(p, "command").ok_or_else(|| bad(cmd, "`command` must name a supported sketch creator"))?;
    let roles = dimension_roles(create).or_else(|| typed_roles(create)).ok_or_else(|| bad(cmd, "unsupported sketch creator"))?;
    // A typed-only creator ignores both: it has no sizes as drawn to place.
    let placeable = dimension_roles(create).is_some();
    let asked_as_drawn = bool_(p, "as_drawn").unwrap_or(false);
    let asked_locate = bool_(p, "locate").unwrap_or(false);
    let as_drawn = placeable && asked_as_drawn;
    let locate = placeable && asked_locate;
    if on_sheet && (as_drawn || locate) {
        return Err(bad(cmd, "not supported yet: automatic dimensions and origin location in a sheet sketch; provide explicit dimensions"));
    }
    let mut params = p.get("params").filter(|v| v.is_object()).cloned().ok_or_else(|| bad(cmd, "`params` must be an object"))?;
    let none = Map::new();
    let dimensions = match p.get("dimensions") {
        None if asked_as_drawn || asked_locate => &none,
        given => given.and_then(Value::as_object).ok_or_else(|| bad(cmd, "`dimensions` must be an object"))?,
    };
    if on_sheet {
        super::super::sketch_store::sheet_target(s, &params, cmd)?;
    }
    if dimensions.len() > roles.len() || dimensions.keys().any(|key| !roles.contains(&key.as_str())) {
        return Err(bad(cmd, "unsupported dimension role for this creator"));
    }
    if let Some([a, b]) = ALTERNATIVES.iter().find(|pair| pair.iter().all(|role| dimensions.contains_key(*role))) {
        return Err(bad(cmd, format!("choose {a} or {b}, not both")));
    }
    let mut overall_length = None;
    let mut slot_width = None;
    for (role, value) in dimensions {
        let e = expr(&json!({"value": value}), "value")
            .filter(|e| e.len() <= 4096)
            .ok_or_else(|| bad(cmd, "dimension values must be bounded expressions or finite numbers"))?;
        let kind = if role == "angle" || role == "sweep" { Kind::Angle } else { Kind::Length };
        // `name = expression` is checked by its right-hand side, read as the user parameter
        // `sketch.dimension` defines will hold it (a bare number in the design's unit) (#7567).
        if on_sheet && definition(&e).is_some() {
            return Err(bad(cmd, "a sheet dimension cannot define source parameters; use a paper expression or a read-only source parameter"));
        }
        let rhs = match definition(&e) {
            Some((name, "")) => return Err(bad(cmd, format!("{role}: `{name} =` needs a value after the `=`"))),
            Some((_, rhs)) => rhs,
            None => e.as_str(),
        };
        let evaluated = if on_sheet {
            crate::cmd::features::typed_value(&s.doc, rhs, kind)?
        } else {
            let rhs = s.doc.with_design_unit(rhs, kind);
            match kind {
                // As its dimension will read it: `5/2` in an inch design is 2.5 in.
                Kind::Length => {
                    crate::cmd::features::typed(&rhs)?;
                    solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), &rhs, kind)?
                }
                _ => crate::cmd::features::typed_value(&s.doc, &rhs, kind)?,
            }
        };
        if role == "length" {
            overall_length = Some(evaluated);
        }
        if role == "width" {
            slot_width = Some(evaluated);
        }
        if !evaluated.is_finite() || evaluated.abs() > 1e9 || kind == Kind::Length && evaluated <= 1e-9 {
            return Err(bad(cmd, format!("invalid {role} dimension")));
        }
        if role == "sweep" && !(evaluated.abs() > 1e-9 && evaluated.abs() < std::f64::consts::TAU - 1e-9) {
            return Err(bad(cmd, "sweep must be nonzero and less than a full turn"));
        }
        if role == "sweep" && create == "sketch.slot.arc_center" && evaluated <= 0.0 {
            return Err(bad(cmd, "arc slot sweep must be greater than zero and less than a full turn"));
        }
        if role == "sweep" && create == "sketch.arc.three_point" && evaluated <= 0.0 {
            return Err(bad(cmd, "arc sweep must be greater than zero and less than a full turn"));
        }
        // A 3-Point Arc keeps its three points: the sweep is a dimension on the drawn arc.
        if role == "sweep" && create != "sketch.arc.three_point" {
            params["sweep"] = json!(evaluated.to_degrees());
            if let Some(o) = params.as_object_mut() {
                o.remove("end");
            }
        }
    }
    if create == "sketch.slot.overall"
        && let Some(length) = overall_length
        && let Some(width) = slot_width.or_else(|| params.get("width").and_then(Value::as_f64))
        && length <= width + 1e-9
    {
        return Err(bad(cmd, "overall slot length must exceed its width"));
    }
    if create == "sketch.line" {
        if params.get("closed").and_then(Value::as_bool).unwrap_or(false)
            || params.get("points").and_then(Value::as_array).is_none_or(|points| points.len() != 2)
        {
            return Err(bad(cmd, "dimensioned line creation needs exactly two points"));
        }
        if dimensions.contains_key("angle") {
            params["infer"] = json!(false);
        }
    }
    super::super::sketch_slot_ends::draw_at_typed_size(s, create, &mut params, overall_length, slot_width);
    let mut scratch = s.scratch();
    let out = scratch.execute(create, &params)?;
    // With lead-ins a slot's sides stop short of its arcs' centres, and the arcs are smaller than it
    // is wide: its length is its centre line's, and its width what its sides are apart.
    let leads_in = out.get("lead_ins").is_some();
    let curves = out.get("curves").and_then(Value::as_array).cloned().unwrap_or_default();
    let curve = |index: usize| -> Result<Value> {
        curves.get(index).filter(|v| v.is_string()).cloned().ok_or_else(|| bad(cmd, "creator did not return the expected curve"))
    };
    let mut added = serde_json::Map::new();
    let mut defined: Vec<String> = Vec::new();
    for (role, value) in wanted(roles, dimensions, as_drawn) {
        let (entities, ty) = match (create, role) {
            ("sketch.line" | "sketch.line.midpoint", "length") => (vec![curve(0)?], "length"),
            ("sketch.line" | "sketch.line.midpoint", "angle") => (vec![curve(0)?], "angle"),
            // A rounded rectangle's sides stop at the arcs: its size is between opposite sides.
            ("sketch.rectangle.rounded", "width" | "height") => {
                let [a, b] = if role == "width" { ["left", "right"] } else { ["bottom", "top"] };
                let side =
                    |k: &str| out["sides"].get(k).filter(|v| v.is_string()).cloned().ok_or_else(|| bad(cmd, "creator did not return its sides"));
                (vec![side(a)?, side(b)?], "distance")
            }
            // The anchored edge (whole length) and the side running out from it.
            ("sketch.rectangle.edge_center", "length") => (vec![curve(0)?], "length"),
            ("sketch.rectangle.edge_center", "width") => (vec![curve(1)?], "length"),
            // A 3-Point Rectangle's first edge takes the length and the angle; the width is the
            // side running out from it (#29733).
            ("sketch.rectangle.three_point", "length" | "angle") => (vec![curve(0)?], if role == "angle" { "angle" } else { "length" }),
            ("sketch.rectangle.three_point", "width") => (vec![curve(1)?], "length"),
            (c, "width" | "height") if c.starts_with("sketch.rectangle.") => (vec![curve(usize::from(role == "height"))?], "length"),
            (c, "radius" | "diameter") if c.starts_with("sketch.circle.") => (vec![curve(0)?], role),
            ("sketch.arc.center_point" | "sketch.arc.three_point", "radius" | "diameter" | "sweep") => (vec![curve(0)?], role),
            // `sketch.dimension` gives an ellipse its major radius as `major`, else its minor one.
            ("sketch.ellipse", "major_radius") => (vec![curve(0)?], "major"),
            ("sketch.ellipse", "minor_radius") => (vec![curve(0)?], "radius"),
            ("sketch.slot.center_to_center" | "sketch.slot.center_point", "length") if leads_in => {
                (vec![out.get("centre_line").filter(|v| v.is_string()).cloned().ok_or_else(|| bad(cmd, "slot centre line missing"))?], "length")
            }
            (_, "width") if leads_in => (vec![curve(0)?, curve(2)?], "distance"),
            ("sketch.slot.center_to_center" | "sketch.slot.center_point", "length") => (vec![curve(0)?], "length"),
            ("sketch.slot.overall", "length") => (vec![curve(1)?, curve(3)?], "overall_length"),
            (c, "width") if c.starts_with("sketch.slot.") => (vec![curve(1)?], "diameter"),
            ("sketch.slot.arc_center", "radius" | "sweep") => {
                let centre = out.get("centre_arc").filter(|v| v.is_string()).cloned().ok_or_else(|| bad(cmd, "slot centre arc missing"))?;
                (vec![centre], role)
            }
            // The first side runs from `p0` to `p1`; the others are equal to it.
            ("sketch.polygon.edge", "length") => (vec![curve(0)?], "length"),
            (c, "radius") if c.starts_with("sketch.polygon.") => {
                let support =
                    out.get("support_circle").filter(|v| v.is_string()).cloned().ok_or_else(|| bad(cmd, "polygon support circle missing"))?;
                (vec![support], "radius")
            }
            _ => return Err(bad(cmd, "unsupported dimension role")),
        };
        let mut dimension = json!({"entities": entities, "type": ty});
        if let Some(sketch) = params.get("sketch") {
            dimension["sketch"] = sketch.clone();
        }
        // A 3-Point Arc drawn clockwise is stored reversed, and a sweep dimension's sign is the
        // way the arc runs: the typed sweep, always positive, goes on it negated, or the solve
        // turns the arc over onto the other side of its chord (#33770). A typed `name =
        // expression` still defines `name` as typed, and the dimension is `-name`.
        let reversed_sweep = role == "sweep" && create == "sketch.arc.three_point" && drawn_reversed(&scratch, &params, &entities);
        let value = match value {
            Some(value) if reversed_sweep => {
                let e = expr(&json!({"value": value}), "value").unwrap_or_default();
                match definition(&e) {
                    Some((name, rhs)) => {
                        let added = scratch.execute("parameters.add", &json!({"name": name, "expression": rhs, "unit": "deg"}))?;
                        defined.push(added.get("name").and_then(Value::as_str).unwrap_or(name).to_string());
                        Some(json!(format!("-({name})")))
                    }
                    // A typed `=90 deg` marks a formula only at the start: the marker comes off
                    // before the sign goes on, and a text the sign would take past what an
                    // expression may be is refused, not dropped for the drawn sweep.
                    None => {
                        let text = e.to_string();
                        let negated = format!("-({})", without_formula_marker(&text));
                        if negated.len() > 4096 {
                            return Err(bad(cmd, format!("{role}: the expression is too long")));
                        }
                        Some(json!(negated))
                    }
                }
            }
            value => value.cloned(),
        };
        match value.as_ref() {
            // A typed size the sketch already has (a rectangle drawn onto another's side, the
            // same height) is placed as a driven (reference) dimension rather than refused. A
            // typed `name = expression` defines the parameter `name` (the reply's `defined`).
            Some(value) => {
                dimension["value"] = value.clone();
                if !on_sheet {
                    dimension["if_redundant"] = json!("driven");
                }
                let result = scratch.execute("sketch.dimension", &dimension)?;
                if let Some(name) = result.get("defined").and_then(Value::as_str) {
                    defined.push(name.to_string());
                }
                added.insert(role.to_string(), result);
            }
            // A size as drawn (no value: the current one) that the sketch already determines, such
            // as the angle of a line that snapped horizontal, is left out; a failed command leaves
            // the sketch as it was.
            None => {
                if let Ok(result) = scratch.execute("sketch.dimension", &dimension) {
                    added.insert(role.to_string(), result);
                }
            }
        }
    }
    let located = if locate {
        // The freedom left once the shape and its sizes are in, read from the sketch itself: `added`
        // is keyed by role, so its last entry is not the last dimension placed. Counted as
        // [`dof_of`] reads each placement's reply (the planar sketch's, an infinite line's
        // sliding points included, #28843), so a dimension that locates something lowers it.
        let dof = solve_now(&scratch, &params).map(|solve| solve.planar_dof.unwrap_or(solve.dof) as u64);
        place_from_origin(&mut scratch, &out, &params, dof)
    } else {
        Vec::new()
    };
    // The creator's `sketch` is its solve before the dimensions: the reply's is the sketch's now.
    let mut out = out;
    if let (Some(solve), Some(object)) = (solve_now(&scratch, &params), out.as_object_mut()) {
        object.insert("sketch".to_string(), serde_json::to_value(solve).map_err(|e| bad(cmd, e.to_string()))?);
    }
    if create == "sketch.arc.center_point" {
        arc_end_now(&scratch, &params, &mut out);
    }
    // Session::execute records the wrapper's before snapshot. Nested history must not leak.
    scratch.undo.clear();
    s.accept_computed(scratch)?;
    let reply = DrawDimensionedResult::new(out, added, defined, locate.then_some(located));
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// Puts where the centre arc ends now, with its dimensions placed, into the creator's reply `out`:
/// a radius moves the end the creator told of (#38824). The warning then compares that end with
/// the `end` given as two numbers; one given another way keeps no warning about an end that moved.
fn arc_end_now(scratch: &Session, params: &Value, out: &mut Value) {
    let Some(before) = out.get("end").and_then(|end| serde_json::from_value::<[f64; 2]>(end.clone()).ok()) else { return };
    let Some(arc) = out["curves"].get(0).and_then(Value::as_str).map(str::to_owned) else { return };
    let Some(sketch) = solved_now(scratch, params) else { return };
    let Some(end) = sketch.resolve_point(&format!("{arc}.end")).and_then(|point| sketch.point(point)) else { return };
    let given = params.get("end").and_then(|end| serde_json::from_value::<[f64; 2]>(end.clone()).ok());
    let Some(reply) = out.as_object_mut() else { return };
    reply.insert("end".to_owned(), json!([end.x, end.y]));
    let warning = given.map(|[x, y]| super::arc_end_warning(&arc, end, Vec2::new(x, y)));
    match warning {
        Some(Some(text)) => {
            reply.insert("warnings".to_owned(), json!([text]));
        }
        Some(None) => {
            reply.remove("warnings");
        }
        None if before != [end.x, end.y] => {
            reply.remove("warnings");
        }
        None => {}
    }
}

/// The target sketch solved as it is now: the drawing sheet's while one is edited, else the
/// model's. None when it cannot be read or solved.
fn solved_now(scratch: &Session, params: &Value) -> Option<crate::sketch::Sketch> {
    let cmd = "sketch.draw.dimensioned";
    if scratch.sheet_sketching() {
        let entry = super::sketch_store::sheet_target(scratch, params, cmd).ok()?;
        return Some(scratch.drawing(cmd).ok()?.open_sheet_sketch(&scratch.doc, entry.sketch).ok()?.sketch);
    }
    let id = super::sketch_store::target(scratch, params, cmd).ok()?;
    let mut sketch = super::sketch_store::read(&scratch.doc, id).ok()?.clone();
    super::solve_current(&mut sketch, &scratch.doc, super::measured_now(scratch).as_ref()).ok()?;
    Some(sketch)
}

/// Whether the arc the creator drew (the one entity named) is stored reversed: drawn clockwise.
fn drawn_reversed(scratch: &Session, params: &Value, entities: &[Value]) -> bool {
    let Ok(id) = super::sketch_store::target(scratch, params, "sketch.draw.dimensioned") else { return false };
    let Ok(sketch) = super::sketch_store::read(&scratch.doc, id) else { return false };
    let [curve] = entities else { return false };
    curve.as_str().and_then(|c| sketch.curve_index(c)).and_then(|c| sketch.curves.get(c)).is_some_and(|c| c.reversed)
}

/// The solve of the target sketch as it is now (what `sketch.dimension` reports after an edit), or
/// None when the sketch cannot be read or solved.
fn solve_now(scratch: &Session, params: &Value) -> Option<SketchSolve> {
    let id = super::sketch_store::target(scratch, params, "sketch.draw.dimensioned").ok()?;
    let mut sketch = super::sketch_store::read(&scratch.doc, id).ok()?.clone();
    let report = super::solve_current(&mut sketch, &scratch.doc, super::measured_now(scratch).as_ref()).ok()?;
    Some(super::solve_info(&report))
}

/// The sketch's degrees of freedom as a command reported them.
/// The planar sketch's, where the reply gives it apart from its 3D curves' (#10608).
fn dof_of(reply: &Value) -> Option<u64> {
    reply.get("sketch").and_then(|s| s.get("planar_dof").or_else(|| s.get("dof"))).and_then(Value::as_u64)
}

/// More points than any creator makes: a cap on the work `locate` does.
const MAX_LOCATED_POINTS: usize = 64;

/// What `locate` places a shape with: the directions it measures from the origin, and the
/// commands that fix a distance along one of them or put a point on one of its axes. The loop in
/// [`place_from_origin`] only reads this, so a 3D sketch joins with a frame of its own (a third
/// direction, Z, and its 3D commands) once its geometry can take constraints.
struct OriginFrame {
    directions: &'static [OriginDirection],
    /// Fixes a point's distance from the origin along a direction: `{entities: ["origin", point], type}`.
    distance_command: &'static str,
    /// Puts a point on an axis: `{a: point, b: axis}`.
    onto_command: &'static str,
}

/// One direction of an [`OriginFrame`].
struct OriginDirection {
    /// The point's coordinate along this direction.
    along: fn(Vec3) -> f64,
    /// The distance dimension's `type` along it.
    distance: &'static str,
    /// The axis a point at 0 along this direction lies on (a distance of 0 keeps no side).
    onto: &'static str,
}

fn x_of(p: Vec3) -> f64 {
    p.x
}
fn y_of(p: Vec3) -> f64 {
    p.y
}

/// A sketch on a plane: horizontal and vertical from its origin; x = 0 is its own y axis, y = 0 its
/// x axis.
const PLANE: OriginFrame = OriginFrame {
    directions: &[
        OriginDirection { along: x_of, distance: "horizontal", onto: "y" },
        OriginDirection { along: y_of, distance: "vertical", onto: "x" },
    ],
    distance_command: "sketch.dimension",
    onto_command: "sketch.constraint.coincident",
};

/// `locate`: distances from the sketch origin to the shape's points along each direction of the
/// frame, centres first (a circle, arc or polygon is placed by its centre), each kept only where it
/// takes freedom away, so a shape anchored to the origin or to placed geometry gets none and the
/// rest end fully constrained. A point at 0 along a direction goes onto that axis instead. Nothing
/// here is per creator (it reads the points the creator reports) or per number of directions (it
/// reads the frame).
fn place_from_origin(scratch: &mut Session, out: &Value, params: &Value, mut dof: Option<u64>) -> Vec<Value> {
    let frame = &PLANE;
    let mut points: Vec<String> = out["created"]["points"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect();
    points.sort_by_key(|p| !p.ends_with(".center"));
    let mut placed = Vec::new();
    for point in points.iter().take(MAX_LOCATED_POINTS) {
        for direction in frame.directions {
            if dof == Some(0) {
                return placed;
            }
            let Some(at) = coordinate(scratch, params, point) else { break };
            let (command, mut request) = if (direction.along)(at).abs() < 1e-6 {
                (frame.onto_command, json!({"a": point, "b": direction.onto}))
            } else {
                (frame.distance_command, json!({"entities": ["origin", point], "type": direction.distance}))
            };
            if let Some(sketch) = params.get("sketch") {
                request["sketch"] = sketch.clone();
            }
            // Refused (the sketch already determines it): nothing changed.
            let Ok(result) = scratch.execute(command, &request) else { continue };
            match (dof, dof_of(&result)) {
                (Some(before), Some(after)) if after >= before => {
                    // Accepted but redundant (a constraint the sketch already implies): take it back.
                    let _ = scratch.execute("edit.undo", &json!({}));
                }
                (_, after) => {
                    dof = after.or(dof);
                    placed.push(result);
                }
            }
        }
    }
    placed
}

/// Where a point of the target sketch is now, in the frame's coordinates: a plane sketch's
/// points have z = 0 (a 3D frame would read its points' own z).
fn coordinate(s: &Session, params: &Value, point: &str) -> Option<Vec3> {
    let id = super::sketch_store::target(s, params, "sketch.draw.dimensioned").ok()?;
    let sketch = super::sketch_store::read(&s.doc, id).ok()?;
    let at = sketch.point(sketch.resolve_point(point)?)?;
    Some(Vec3::new(at.x, at.y, 0.0))
}

#[cfg(test)]
#[path = "sketch_dimensioned_tests.rs"]
mod tests;
