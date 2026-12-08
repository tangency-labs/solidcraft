//! `drawing.dimension.from_model` (#13054): the model's own dimensions in a view of the open
//! drawing. A sketch's dimension is found on the model at its sketch's solved points, lifted onto
//! the sketch's plane and picked as `drawing.dimension.add` picks a point
//! ([`solidcraft_doc::Document::edge_reference`], [`solidcraft_doc::Document::corner_reference`]); an
//! extrude's distance is the distance between its two caps, by name. Each is placed
//! as `add` places one ([`placed`]) and kept only when it reads the model dimension's own value, so
//! an edge the sketch didn't make is never taken for one it did. A dimension saves which model
//! dimension it shows, and one a dimension of the drawing already shows is skipped, so each shows
//! once. Everything added is one undo step; nothing is laid out beyond `add`'s default place.

use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::coverage::{is_cap, made_by};
use solidcraft_doc::drawing::dimension::{CornerPick, Dimension, DimensionKind, EdgePick, ModelDimension, ModelFace, Status};
use solidcraft_doc::drawing::measure::{LinearDirection, Reading};
use solidcraft_doc::{Feature, FeatureKind, ModelState, SolvedSketch, ids, naming};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, LinkSource};

use super::CommandSpec;
use super::drawing_dimension::{NewDimension, Refused, placed};
use crate::params::bad;
use crate::schema::drawing_model_dimensions::{Added, FromModelParams, FromModelResult, ModelSource, SkipReason, Skipped, SourceKind};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const FROM_MODEL: &str = "drawing.dimension.from_model";
const CONTRACT: TypedContract<FromModelParams> = TypedContract::new();
/// How far a reading may be from its model dimension's value, for each unit of the value (model
/// millimetres, or radians for an angle), and at least: both come from exact geometry.
const AGREES: f64 = 1e-6;
/// How near the sketch's normal is to the view's for the view to see the sketch face on.
const FACE_ON: f64 = 1e-9;
/// How near an annotation plane's normal is to the view's for the view to bring its dimensions
/// in: within a degree, as a standard view (RFC 0025 §7).
const FACING_COS: f64 = 0.999_847_695_156_391_2;
/// Where a whole circle is picked, in radians from its sketch's x: off the quarter turns, where a
/// circle's side face may have its seam.
const ON_CIRCLE: f64 = 1.0;
/// An extrude's parameter this command brings in, by its label.
const EXTRUDE_DISTANCE: &str = "Distance";

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new(FROM_MODEL, "Model Dimensions", crate::checked!("drawing.dimension.from_model", from_model))
        .begins_edit()
        .icon("dimension")
        .in_drawing()
        .doc_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<FromModelResult>)
        .params(
            "view: a saved view's id; sketch?: a sketch's id or name (only its dimensions); feature?: a feature's id or name (only its \
             own dimensions and its sketch's); body?: a body's name (only dimensions of features that made a face of it); the filters \
             narrow together → {added: [{dimension, from}], skipped: [{from, reason, why, shown_as?}]}, in timeline order, then the \
             sketch's own order: the model's own dimensions brought into the view as dimensions of the drawing, each placed where \
             drawing.dimension.add places one (they can overlap: nothing is laid out). from is {kind: sketch, sketch, constraint} or \
             {kind: feature, feature, param} or {kind: annotation, plane, constraint}. A model annotation plane's Length, Ø, R and distances between \
             projected corners come in, without filters or with body, on a view facing the plane within 1°, picked where their model edges and \
             corners are, showing the model dimension's tolerance. A sketch's Length, Distance, DistanceX, DistanceY, Radius, Diameter and Angle come in on a \
             view that sees the sketch face on, found at the sketch's points on the model; an extrude's Distance comes in as the \
             distance between its two caps, a box's Length, Width and Height as the distance between its two faces along x, y or z, a \
             fillet's Radius and a hole's Diameter as the radial dimension of a circular edge of that size on a face it made. Each is kept only when it reads the model dimension's value. reason is one \
             of a closed list: already_shown (a dimension of the drawing shows it: shown_as), not_supported, driven (a driven sketch \
             dimension), not_face_on, not_found (no edge, corner or face, or several, at its points), not_drawn (the view doesn't \
             draw its body), unmeasurable, value_differs (what was found reads another value), in_component (a sketch or feature \
             of a placed component, not supported yet). Each model dimension shows once on the drawing: deleting its dimension \
             frees it. One undo step; none when nothing is added.",
        )];

/// What one model dimension is, and how it becomes a drawing dimension, or why it doesn't.
struct Candidate {
    from: ModelSource,
    model: ModelDimension,
    plan: std::result::Result<Measure, (SkipReason, String)>,
}

/// A drawing dimension to place, and the value it must read.
struct Measure {
    kind: DimensionKind,
    expected: f64,
    angle: bool,
}

fn from_model(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FromModelParams = crate::schema::read(FROM_MODEL, p)?;
    let record = s.drawing(FROM_MODEL)?.clone();
    let view = request.view.0;
    let on = record.view(view).ok_or_else(|| bad(FROM_MODEL, format!("the drawing has no view {}", ids::encode(view))))?;
    if let Some(why) = crate::drawing_view::no_model_edges(on) {
        return Err(bad(FROM_MODEL, why));
    }
    let basis = record.resolve_view(view).map_err(|e| bad(FROM_MODEL, e.to_string()))?.basis;
    let candidates = candidates(s, &request, &basis)?;
    let mut staged = Drawing::clone(&record);
    let (mut added, mut skipped, mut made) = (Vec::new(), Vec::new(), Vec::new());
    for candidate in candidates {
        let skip = |reason, why: String| Skipped { from: candidate.from.clone(), reason, why, shown_as: None };
        if let Some(shown) = staged.showing(&candidate.model) {
            let why = format!("dimension {} shows it", ids::encode(shown));
            skipped.push(Skipped { shown_as: Some(ids::encode(shown)), ..skip(SkipReason::AlreadyShown, why) });
            continue;
        }
        let measure = match candidate.plan {
            Ok(measure) => measure,
            Err((reason, why)) => {
                skipped.push(skip(reason, why));
                continue;
            }
        };
        match place(s, &mut staged, view, measure)? {
            Ok(mut dimension) => {
                dimension.from_model = Some(candidate.model);
                let dimension = Arc::new(dimension);
                staged.add_dimensions([dimension.clone()]);
                added.push(Added { dimension: ids::encode(dimension.id), from: candidate.from });
                made.push(dimension);
            }
            Err((reason, why)) => skipped.push(skip(reason, why)),
        }
    }
    if !made.is_empty() {
        s.edit_drawing(FROM_MODEL, |d| {
            d.add_dimensions(made);
            Ok(())
        })?;
    }
    let result = FromModelResult { added, skipped, param_warnings: Vec::new() };
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}

/// `measure` placed on `view` as `drawing.dimension.add` places a dimension, when its view draws
/// and measures it and it reads its model dimension's value; else why it is skipped.
fn place(s: &mut Session, staged: &mut Drawing, view: u64, measure: Measure) -> Result<std::result::Result<Dimension, (SkipReason, String)>> {
    let fit_sheet = matches!(measure.kind, DimensionKind::Radial { .. });
    let new = NewDimension {
        view,
        kind: measure.kind,
        offset_mm: None,
        text: None,
        decimals: None,
        override_text: None,
        tolerance: None,
        choose_diameter: false,
        fit_sheet,
    };
    let (dimension, read) = match placed(s, staged, FROM_MODEL, new)? {
        Ok(placed) => placed,
        Err(Refused::NotDrawn(e)) => return Ok(Err((SkipReason::NotDrawn, e.to_string()))),
        Err(Refused::Unmeasurable(e)) => return Ok(Err((SkipReason::Unmeasurable, e.to_string()))),
    };
    let Some(read) = read.filter(|r| r.status == Status::Ok) else {
        return Ok(Err((SkipReason::NotFound, "what it measures isn't found as one thing on the model".into())));
    };
    let value = read.measured.map_or(f64::NAN, |m| m.value);
    if (value - measure.expected).abs() > AGREES * measure.expected.abs().max(1.0) {
        let shown = |v: f64| if measure.angle { format!("{:.2}°", v.to_degrees()) } else { format!("{v:.2} mm") };
        let why = format!("what it found reads {}, the model dimension is {}", shown(value), shown(measure.expected));
        return Ok(Err((SkipReason::ValueDiffers, why)));
    }
    Ok(Ok(dimension))
}

/// The model dimensions `request` asks for, in timeline order, then each sketch's own order, each
/// with how it becomes a drawing dimension on a view looking along `basis`, or why it doesn't.
fn candidates(s: &Session, request: &FromModelParams, basis: &Plane) -> Result<Vec<Candidate>> {
    let find = |named: &Option<String>| -> Result<Option<&Feature>> {
        let Some(named) = named else { return Ok(None) };
        s.doc.find_feature(named).map(Some).ok_or_else(|| bad(FROM_MODEL, format!("the design has no feature `{}`", short(named))))
    };
    let sketch = find(&request.sketch)?;
    if let Some(f) = sketch
        && !matches!(f.kind, FeatureKind::Sketch { .. })
    {
        return Err(bad(FROM_MODEL, format!("`{}` is not a sketch", short(&f.name))));
    }
    let feature = find(&request.feature)?;
    let state = s.model.state();
    let made = match &request.body {
        Some(name) => {
            let body = state.body(name).ok_or_else(|| bad(FROM_MODEL, format!("the design has no body `{}`", short(name))))?;
            let faces = naming::face_names(body);
            Some(faces.iter().filter_map(|name| made_by(name)).chain([body.feature]).collect::<HashSet<u64>>())
        }
        None => None,
    };
    // A sketch is wanted through a feature that uses it, so a feature's filter and a body's take
    // the sketches of the features they keep.
    let users = |sketch: u64| s.doc.features.iter().filter(move |g| g.kind.input_sketches().contains(&sketch));
    let mut out = Vec::new();
    for f in &s.doc.features {
        if let FeatureKind::Sketch { sketch: drawn, .. } = &f.kind {
            let wanted = sketch.is_none_or(|x| x.id == f.id)
                && feature.is_none_or(|x| x.id == f.id || x.kind.input_sketches().contains(&f.id))
                && made.as_ref().is_none_or(|m| users(f.id).any(|g| m.contains(&g.id)));
            if !wanted {
                continue;
            }
            let solved = state.sketch(f.id);
            let constraints = solved.map_or(&drawn.constraints, |ss| &ss.sketch.constraints);
            for c in constraints.iter().filter(|c| c.kind.is_dimension()) {
                let from = ModelSource {
                    kind: SourceKind::Sketch,
                    sketch: Some(f.id),
                    plane: None,
                    constraint: Some(c.id.clone()),
                    feature: None,
                    param: None,
                };
                let plan = match solved {
                    _ if f.component != 0 => Err(in_component()),
                    Some(ss) => sketch_measure(s, ss, c, basis),
                    None => Err((SkipReason::NotFound, "the sketch isn't in the model now: it is suppressed, rolled back or failed".into())),
                };
                out.push(Candidate { from, model: ModelDimension::Sketch { sketch: f.id, constraint: c.id.clone() }, plan });
            }
        } else {
            let wanted = sketch.is_none() && feature.is_none_or(|x| x.id == f.id) && made.as_ref().is_none_or(|m| m.contains(&f.id));
            if !wanted {
                continue;
            }
            let lengths = f
                .kind
                .inputs()
                .into_iter()
                .filter(|(_, _, kind)| matches!(kind, solidcraft_doc::expr::Kind::Length | solidcraft_doc::expr::Kind::Angle));
            for (label, _, _) in lengths {
                let from = ModelSource {
                    kind: SourceKind::Feature,
                    sketch: None,
                    plane: None,
                    constraint: None,
                    feature: Some(f.id),
                    param: Some(label.into()),
                };
                let plan = match &f.kind {
                    _ if f.component != 0 => Err(in_component()),
                    FeatureKind::Extrude { .. } if label == EXTRUDE_DISTANCE => extrude_distance(s, &state, f),
                    FeatureKind::Box { .. } => box_size(s, &state, f, label),
                    FeatureKind::Fillet { .. } if label == "Radius" => round_size(s, &state, f, label, false),
                    FeatureKind::Hole { .. } if label == "Diameter" => round_size(s, &state, f, label, true),
                    _ => Err((SkipReason::NotSupported, format!("not supported yet: a feature's {label}"))),
                };
                out.push(Candidate { from, model: ModelDimension::Feature { feature: f.id, param: label.into() }, plan });
            }
        }
    }
    // The model's annotation planes' dimensions, after the features' (RFC 0025 S2): only without a
    // sketch or feature filter, and with a body filter only those measuring that body.
    if sketch.is_none() && feature.is_none() {
        for plane in &s.doc.annotations.planes {
            let now = super::annotation::plane_now(s, plane);
            let frame = s.doc.annotation_plane_frame(&s.doc.param_values().0, &state, plane);
            for c in now.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
                if let Some(body) = &request.body
                    && !link_bodies(&now.sketch, c).iter().any(|b| b == body)
                {
                    continue;
                }
                let from = ModelSource {
                    kind: SourceKind::Annotation,
                    sketch: None,
                    plane: Some(plane.id),
                    constraint: Some(c.id.clone()),
                    feature: None,
                    param: None,
                };
                let plan = match &frame {
                    _ if plane.component != 0 => Err(in_component()),
                    _ if now.is_lost(&c.id) => Err((SkipReason::NotFound, "what it measures is lost on the model".into())),
                    Ok(frame) => annotation_measure(s, frame, &now.sketch, c, basis),
                    Err(e) => Err((SkipReason::NotFound, format!("its plane isn't found: {e}"))),
                };
                out.push(Candidate { from, model: ModelDimension::Annotation { plane: plane.id, constraint: c.id.clone() }, plan });
            }
        }
    }
    Ok(out)
}

/// The model points dimension `c` of an annotation plane's `sketch` was projected from, by the
/// links of its points and curves: where each link found its body edge, corner or face.
fn link_points<'a>(sketch: &'a solidcraft_sketch::Sketch, c: &Constraint) -> (Vec<Option<&'a LinkSource>>, Vec<Option<&'a LinkSource>>) {
    let link = |id: Option<&str>| id.and_then(|id| sketch.links.iter().find(|l| l.id == id)).map(|l| &l.source);
    let (points, curves) = c.kind.indices();
    let points = points.iter().map(|i| link(sketch.points.get(*i).and_then(|p| p.link.as_deref()))).collect();
    let curves = curves.iter().map(|i| link(sketch.curves.get(*i).and_then(|cu| cu.link.as_deref()))).collect();
    (points, curves)
}

/// The bodies dimension `c` of an annotation plane's sketch measures.
fn link_bodies(sketch: &solidcraft_sketch::Sketch, c: &Constraint) -> Vec<String> {
    let (points, curves) = link_points(sketch, c);
    points
        .into_iter()
        .chain(curves)
        .flatten()
        .filter_map(|source| match source {
            LinkSource::Edge { body, .. } | LinkSource::Face { body, .. } | LinkSource::Vertex { body, .. } => Some(body.clone()),
            _ => None,
        })
        .collect()
}

/// How dimension `c` of an annotation plane's `sketch`, on its plane `frame`, becomes a drawing
/// dimension on a view looking along `basis`: the plane faces the view within a degree, and the
/// model edges and corners its links were projected from are picked where they found them.
fn annotation_measure(
    s: &Session,
    frame: &Plane,
    sketch: &solidcraft_sketch::Sketch,
    c: &Constraint,
    basis: &Plane,
) -> std::result::Result<Measure, (SkipReason, String)> {
    if solidcraft_kernel::direction_cosine(frame.normal().into(), basis.normal().into()).is_none_or(|c| c.abs() < FACING_COS) {
        return Err((SkipReason::NotFaceOn, "the view doesn't look along the annotation plane's normal".into()));
    }
    let not_supported = || (SkipReason::NotSupported, "not supported yet: this kind of annotation plane dimension".to_string());
    let lost = |what: &str| (SkipReason::NotFound, format!("{what} isn't projected from a model edge or corner"));
    let (doc, model) = (&s.doc, &s.model);
    let (points, curves) = link_points(sketch, c);
    let edge = |source: Option<&LinkSource>| match source {
        Some(LinkSource::Edge { at, .. }) => doc.edge_reference(model, &EdgePick::Point(*at), &[]).map_err(|e| (SkipReason::NotFound, e.to_string())),
        _ => Err(lost("its curve")),
    };
    let corner = |source: Option<&LinkSource>| match source {
        Some(LinkSource::Vertex { at, .. }) => {
            doc.corner_reference(model, &CornerPick::Point(*at), &[]).map_err(|e| (SkipReason::NotFound, e.to_string()))
        }
        _ => Err(lost("its point")),
    };
    let length = |kind, expected: f64| Ok(Measure { kind, expected: expected.abs(), angle: false });
    match &c.kind {
        ConstraintKind::Length { value, .. } => length(
            DimensionKind::Length {
                edge: edge(curves.first().copied().flatten())?,
                direction: LinearDirection::Aligned,
                reading: Reading::Projected,
            },
            *value,
        ),
        ConstraintKind::Radius { value, .. } | ConstraintKind::Diameter { value, .. } => {
            let diameter = matches!(c.kind, ConstraintKind::Diameter { .. });
            length(DimensionKind::Radial { edge: edge(curves.first().copied().flatten())?, diameter }, *value)
        }
        ConstraintKind::Distance { value, .. } | ConstraintKind::DistanceX { value, .. } | ConstraintKind::DistanceY { value, .. } => {
            let [Some(p), Some(q)] = [points.first().copied().flatten(), points.get(1).copied().flatten()] else { return Err(lost("an end")) };
            let (a, b) = (corner(Some(p))?, corner(Some(q))?);
            let direction = match c.kind {
                ConstraintKind::DistanceX { .. } => along(frame.x, basis),
                ConstraintKind::DistanceY { .. } => along(frame.y, basis),
                _ => LinearDirection::Aligned,
            };
            length(DimensionKind::Linear { a, b, direction, reading: Reading::Projected }, *value)
        }
        _ => Err(not_supported()),
    }
}

fn in_component() -> (SkipReason, String) {
    (SkipReason::InComponent, "not supported yet: a sketch or feature of a component placed through an occurrence".into())
}

/// At most 64 characters of `text`, for a message that quotes what the caller sent.
fn short(text: &str) -> &str {
    text.char_indices().nth(64).map_or(text, |(at, _)| text.get(..at).unwrap_or(text))
}

/// How sketch dimension `c` of `ss` becomes a drawing dimension on a view looking along `basis`:
/// its points lifted onto the sketch's plane and picked on the model.
fn sketch_measure(s: &Session, ss: &SolvedSketch, c: &Constraint, basis: &Plane) -> std::result::Result<Measure, (SkipReason, String)> {
    let not_supported = || (SkipReason::NotSupported, "not supported yet: this kind of sketch dimension".to_string());
    if !matches!(
        c.kind,
        ConstraintKind::Length { .. }
            | ConstraintKind::Distance { .. }
            | ConstraintKind::DistanceX { .. }
            | ConstraintKind::DistanceY { .. }
            | ConstraintKind::Radius { .. }
            | ConstraintKind::Diameter { .. }
            | ConstraintKind::Angle { .. }
    ) {
        return Err(not_supported());
    }
    if c.driven {
        return Err((SkipReason::Driven, "a driven sketch dimension measures the sketch; it doesn't define the part".into()));
    }
    if ss.plane.normal().dot(basis.normal()).abs() < 1.0 - FACE_ON {
        return Err((SkipReason::NotFaceOn, "the view doesn't look along the sketch's normal".into()));
    }
    let sketch = &ss.sketch;
    let lost = |what: String| (SkipReason::NotFound, what);
    let point = |i: usize| sketch.points.get(i).map(|p| p.pos).ok_or_else(|| lost(format!("the sketch has no point {i}")));
    let line = |i: usize| match sketch.curves.get(i).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Ok((point(*a)?, point(*b)?)),
        _ => Err(lost(format!("the sketch's curve {i} is not a line"))),
    };
    let (doc, model) = (&s.doc, &s.model);
    let world = |p: Vec2| ss.plane.to_world(p);
    let edge = |p: Vec2| doc.edge_reference(model, &EdgePick::Point(world(p)), &[]).map_err(|e| lost(e.to_string()));
    let corner = |p: Vec2| doc.corner_reference(model, &CornerPick::Point(world(p)), &[]).map_err(|e| lost(e.to_string()));
    let middle = |(a, b): (Vec2, Vec2)| (a + b) * 0.5;
    let length = |kind, expected: f64| Ok(Measure { kind, expected: expected.abs(), angle: false });
    match &c.kind {
        ConstraintKind::Length { l, value } => {
            length(DimensionKind::Length { edge: edge(middle(line(*l)?))?, direction: LinearDirection::Aligned, reading: Reading::Projected }, *value)
        }
        ConstraintKind::Distance { p, q, value } => {
            let (a, b) = (corner(point(*p)?)?, corner(point(*q)?)?);
            length(DimensionKind::Linear { a, b, direction: LinearDirection::Aligned, reading: Reading::Projected }, *value)
        }
        ConstraintKind::DistanceX { p, q, value } | ConstraintKind::DistanceY { p, q, value } => {
            let axis = if matches!(c.kind, ConstraintKind::DistanceX { .. }) { ss.plane.x } else { ss.plane.y };
            let (a, b) = (corner(point(*p)?)?, corner(point(*q)?)?);
            length(DimensionKind::Linear { a, b, direction: along(axis, basis), reading: Reading::Projected }, *value)
        }
        ConstraintKind::Radius { c: curve, value } | ConstraintKind::Diameter { c: curve, value } => {
            let on = match sketch.curves.get(*curve).map(|c| &c.kind) {
                Some(CurveKind::Circle { c: centre, r }) => point(*centre)? + Vec2::new(ON_CIRCLE.cos(), ON_CIRCLE.sin()) * *r,
                Some(CurveKind::Arc { c: centre, a, b }) => arc_middle(point(*centre)?, point(*a)?, point(*b)?),
                Some(CurveKind::Ellipse { .. }) => return Err(not_supported()),
                _ => return Err(lost(format!("the sketch's curve {curve} is not a circle or an arc"))),
            };
            let diameter = matches!(c.kind, ConstraintKind::Diameter { .. });
            length(DimensionKind::Radial { edge: edge(on)?, diameter }, *value)
        }
        ConstraintKind::Angle { a, b, value, .. } => {
            // The lines' angle, its size as the sketch shows it, which a flip (half a turn more)
            // leaves the same; the drawing reads the smaller angle between the lines, or with
            // other_side π minus it.
            let between = value.abs().rem_euclid(PI);
            let other_side = between > FRAC_PI_2;
            let (a, b) = (edge(middle(line(*a)?))?, edge(middle(line(*b)?))?);
            Ok(Measure { kind: DimensionKind::Angle { a, b, reading: Reading::Projected, other_side }, expected: between, angle: true })
        }
        _ => Err(not_supported()),
    }
}

/// The paper direction of sketch axis `axis` on a view looking along `basis`: the view's
/// horizontal or vertical when it lies along one, else that direction.
fn along(axis: Vec3, basis: &Plane) -> LinearDirection {
    let d = Vec2::new(axis.dot(basis.x), axis.dot(basis.y));
    if d.y.abs() <= FACE_ON {
        LinearDirection::Horizontal
    } else if d.x.abs() <= FACE_ON {
        LinearDirection::Vertical
    } else {
        LinearDirection::Along(d)
    }
}

/// The middle of the counter-clockwise arc round `centre` from `a` to `b`.
fn arc_middle(centre: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let (ra, rb) = (a - centre, b - centre);
    let (start, end) = (ra.y.atan2(ra.x), rb.y.atan2(rb.x));
    let middle = start + (end - start).rem_euclid(2.0 * PI) / 2.0;
    centre + Vec2::new(middle.cos(), middle.sin()) * ra.len()
}

/// Extrude `f`'s distance: between its two caps, the faces it names by where they lie (`start` on
/// the sketch's plane, `top` or `bottom` off it, `end`), each one whole face of one body of the
/// design. Whether that reads its distance is checked as every model dimension's value is.
fn extrude_distance(s: &Session, state: &ModelState, f: &Feature) -> std::result::Result<Measure, (SkipReason, String)> {
    let expected = s.doc.length_input(f.id, EXTRUDE_DISTANCE).ok_or((SkipReason::NotFound, "its distance doesn't evaluate".to_string()))?;
    let caps = state.bodies.iter().find_map(|b| match naming::face_names(b).iter().filter(|name| is_cap(name, f.id)).collect::<Vec<_>>()[..] {
        [a, z] if a != z => Some((b, [a.clone(), z.clone()])),
        _ => None,
    });
    let (body, names) = caps.ok_or((SkipReason::NotFound, "its two caps aren't each one face of one body".to_string()))?;
    let face = |name: &String| ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: Vec::new() };
    let [a, b] = &names;
    Ok(Measure { kind: DimensionKind::Faces { a: face(a), b: face(b), direction: LinearDirection::Aligned }, expected, angle: false })
}

/// Box `f`'s length, width or height: between its two faces along x, y or z, the names
/// `F<id>:-x` and `F<id>:+x` (and the like) give them, each one whole face of one body.
fn box_size(s: &Session, state: &ModelState, f: &Feature, label: &str) -> std::result::Result<Measure, (SkipReason, String)> {
    let axis = match label {
        "Length" => 'x',
        "Width" => 'y',
        "Height" => 'z',
        _ => return Err((SkipReason::NotSupported, format!("not supported yet: a feature's {label}"))),
    };
    let expected = s.doc.length_input(f.id, label).ok_or((SkipReason::NotFound, format!("its {label} doesn't evaluate")))?;
    let ends = [format!("F{}:-{axis}", f.id), format!("F{}:+{axis}", f.id)];
    let found = state.bodies.iter().find(|b| {
        let names = naming::face_names(b);
        ends.iter().all(|end| names.iter().filter(|name| *name == end).count() == 1)
    });
    let body = found.ok_or((SkipReason::NotFound, "its two faces aren't each one face of one body".to_string()))?;
    let face = |name: &String| ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: Vec::new() };
    let [a, b] = &ends;
    Ok(Measure { kind: DimensionKind::Faces { a: face(a), b: face(b), direction: LinearDirection::Aligned }, expected, angle: false })
}

/// A fillet's radius or a hole's diameter: a circular edge of that radius on a face the feature
/// made, found on the body's exact record, as a radial dimension of that edge.
fn round_size(s: &Session, state: &ModelState, f: &Feature, label: &str, diameter: bool) -> std::result::Result<Measure, (SkipReason, String)> {
    let expected = s.doc.length_input(f.id, label).ok_or((SkipReason::NotFound, format!("its {label} doesn't evaluate")))?;
    let radius = if diameter { expected / 2.0 } else { expected };
    let near = |r: f64| (r - radius).abs() <= AGREES * radius.abs().max(1.0);
    for body in state.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let names = naming::face_names(body);
        let made = |face: u32| usize::try_from(face).ok().and_then(|i| names.get(i)).is_some_and(|name| made_by(name) == Some(f.id));
        let record = body.body.record();
        let found = record.edges.iter().position(|e| {
            matches!(e.curve, solidcraft_kernel::api::record::brep::Curve::Circle { radius: r, .. } if near(r)) && e.uses.iter().any(|u| made(u.face))
        });
        if let Some(index) = found {
            let pick = EdgePick::Index { body: body.name.clone(), index };
            let edge = s.doc.edge_reference(&s.model, &pick, &[]).map_err(|e| (SkipReason::NotFound, e.to_string()))?;
            return Ok(Measure { kind: DimensionKind::Radial { edge, diameter }, expected, angle: false });
        }
    }
    Err((SkipReason::NotFound, format!("no circular edge of that size on a face it made: its {label} isn't found on the model")))
}

#[cfg(test)]
#[path = "drawing_model_dimensions_tests.rs"]
mod tests;
