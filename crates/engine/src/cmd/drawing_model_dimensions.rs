//! `drawing.dimension.from_model` (#13054): the model's own dimensions in a view of the open
//! drawing. A sketch's dimension is found on the model at its sketch's solved points, lifted onto
//! the sketch's plane and picked as `drawing.dimension.add` picks a point
//! ([`solidcraft_doc::Document::edge_reference`], [`solidcraft_doc::Document::corner_reference`]), and
//! a distance between two of its circles between silhouettes of the walls their edges bound (#29581);
//! a slot's overall length runs between the outermost points of its two round ends (#39050);
//! an extrude's distance is the distance between its two caps, by name. Each is placed
//! as `add` places one ([`placed`]) and kept only when it reads the model dimension's own value, so
//! an edge the sketch didn't make is never taken for one it did. A dimension saves which model
//! dimension it shows, and one a dimension of the drawing already shows is skipped, so each shows
//! once. One that shows a sketch's dimension shows that one's tolerance, fit or exact mark too, read
//! from the sketch each time ([`Dimension::tolerance_from`], #39134), where what was found was made
//! from the sketch by its names ([`measures_sketched`]): another feature's hole of the size on the
//! same axis comes in without one. Everything added is one undo step; nothing is laid out beyond
//! `add`'s default place.

use cad_geom::det::DetMath;
use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::coverage::{edge_makers, is_cap, made_by, made_from_sketch, measures_sketched};
use solidcraft_doc::drawing::dimension::{
    AngleArm, CornerPick, Dimension, DimensionKind, EdgePick, Extreme, ModelDimension, ModelEdge, ModelFace, Reference, Silhouette, Status,
    along_view,
};
use solidcraft_doc::drawing::measure::{LinearDirection, Reading, SilhouetteSide};
use solidcraft_doc::model_ref::ModelPoint;
use solidcraft_doc::{Feature, FeatureKind, ModelState, SolvedSketch, ids, naming};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, TwoCircles};

use super::CommandSpec;
use super::drawing_dimension::{NewDimension, Refused, placed};
use crate::drawing_view::{DrawnView, drawn_view, left_out};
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
/// Where a whole circle is picked, in radians from its sketch's x: off the quarter turns, where a
/// circle's side face may have its seam.
const ON_CIRCLE: f64 = 1.0;
/// The most measures a distance between two circles tries, one pair of their walls' silhouettes
/// each, before it is skipped: a wall can be in a few pieces.
const MAX_TRIED: usize = 16;
/// The most centres one end of a distance tries: the circular edges about its point, nearest the
/// sketch's plane first.
const CENTRES_TRIED: usize = 4;
/// The most edges one round end of a slot tries, each on both its sides: the one at the sketch's
/// plane, then the others of its circle, so every pair of ends fits in [`MAX_TRIED`].
const ROUND_ENDS_TRIED: usize = 2;
/// How far the tip of a circular edge's unit axis may lie from the line of a sketch's normal for
/// the edge to turn about that normal.
const ALONG: f64 = 1e-6;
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
            "view: a saved view's id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); sketch?: a sketch's id or name (only its dimensions); feature?: a feature's id or name (only its \
             own dimensions and its sketch's); body?: a body's name (only dimensions of features that made a face of it); the filters \
             narrow together → {added: [{dimension, from}], skipped: [{from, reason, why, shown_as?}]}, in timeline order, then the \
             sketch's own order: the model's own dimensions brought into the view as dimensions of the drawing, each placed where \
             drawing.dimension.add places one (they can overlap: nothing is laid out). from is {kind: sketch, sketch, constraint} or \
             {kind: feature, feature, param}. A sketch's Length, Distance, DistanceX, DistanceY, PointLineDistance, Radius, Diameter, \
             SlotOverallLength and Angle come in on a view that sees the sketch face on, found at the sketch's points on the model (a point's distance from a \
             line from its corner to a corner at an end of the line, square to the line; a slot's overall length between the outermost \
             points of its two round ends, not on a section view); its CircleCircleDistance on a view that sees \
             the circles' walls side on, as the distance between a silhouette of each wall its circle's edge bounds, near or far as \
             the distance takes the circles' edges; an extrude's Distance comes in as the \
             distance between its two caps, a box's Length, Width and Height as the distance between its two faces along x, y or z, a \
             fillet's Radius and a hole's Diameter as the radial dimension of a circular edge of that size on a face it made (a hole's on a \
             view that sees that edge edge-on as the diameter between its wall's silhouettes), a cylinder's Height as the distance \
             between its caps and its Radius as a cap edge's radius, or on a side view as its diameter between its silhouettes. Each is kept only when it reads the model dimension's value. One that shows a sketch's dimension shows that one's tolerance, \
             fit or role (sketch.dimension_tolerance) too, and follows it when it changes in the sketch, but only on what was made \
             from that sketch: another feature's hole of the same size on the same axis comes in without it. reason is one \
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
    /// What is placed instead when the view can't take this one: a round's diameter between its
    /// cylinder's silhouettes on a view that sees its circular edge edge-on (#29388).
    or: Option<Box<Measure>>,
    /// Kept only when the view shows it at its true size: a distance between two circles' walls on
    /// a slanted view can read the model's value by chance (#29581).
    true_size: bool,
}

impl Measure {
    fn new(kind: DimensionKind, expected: f64) -> Measure {
        Measure { kind, expected, angle: false, or: None, true_size: false }
    }
}

fn from_model(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FromModelParams = crate::schema::read(FROM_MODEL, p)?;
    let record = s.drawing(FROM_MODEL)?.clone();
    let view = request.view.resolve(s, FROM_MODEL)?;
    let on = record.view(view).ok_or_else(|| bad(FROM_MODEL, format!("the drawing has no view {}", ids::encode(view))))?;
    if let Some(why) = crate::drawing_view::no_model_edges(on) {
        return Err(bad(FROM_MODEL, why));
    }
    let resolved = drawn_view(s, &record, view).map_err(|e| bad(FROM_MODEL, e.to_string()))?;
    let candidates = candidates(s, &request, &resolved)?;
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
        // Only a sketch's dimension has a tolerance or a role to show (#39134).
        let follows = matches!(candidate.model, ModelDimension::Sketch { .. }).then(|| candidate.model.clone());
        match place(s, &mut staged, view, measure, follows.as_ref())? {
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
/// and measures it and it reads its model dimension's value; else the measure it falls back on,
/// and failing that too, why the first is skipped. It shows the tolerance and role of `follows`, a
/// dimension of a sketch, where it measures what that one defines ([`measures_sketched`]).
fn place(
    s: &mut Session,
    staged: &mut Drawing,
    view: u64,
    mut measure: Measure,
    follows: Option<&ModelDimension>,
) -> Result<std::result::Result<Dimension, (SkipReason, String)>> {
    let fallback = measure.or.take();
    let first = place_one(s, staged, view, measure, follows)?;
    match (first, fallback) {
        (Err(why), Some(other)) => Ok(place(s, staged, view, *other, follows)?.map_err(|_| why)),
        (first, _) => Ok(first),
    }
}

/// `measure` alone placed on `view`, as [`place`] places it.
fn place_one(
    s: &mut Session,
    staged: &mut Drawing,
    view: u64,
    measure: Measure,
    follows: Option<&ModelDimension>,
) -> Result<std::result::Result<Dimension, (SkipReason, String)>> {
    let fit_sheet = matches!(measure.kind, DimensionKind::Radial { .. });
    let true_size = measure.true_size;
    let defines = |of: &&ModelDimension| match of {
        ModelDimension::Sketch { sketch, constraint } => measures_sketched(&s.doc, &measure.kind, *sketch, constraint),
        ModelDimension::Feature { .. } => false,
    };
    let tolerance_from = follows.filter(defines).cloned();
    let new = NewDimension {
        view,
        kind: measure.kind,
        offset_mm: None,
        text: None,
        decimals: None,
        override_text: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        tolerance: None,
        role: None,
        tolerance_from,
        choose_diameter: false,
        fit_sheet,
        clear_face_ends: false,
    };
    let (dimension, read) = match placed(s, staged, FROM_MODEL, new)? {
        Ok(placed) => placed,
        Err(Refused::NotDrawn(e)) => return Ok(Err((SkipReason::NotDrawn, e.to_string()))),
        Err(Refused::Unmeasurable(e)) => return Ok(Err((SkipReason::Unmeasurable, e.to_string()))),
    };
    let Some(read) = read.filter(|r| r.status == Status::Ok) else {
        return Ok(Err((SkipReason::NotFound, "what it measures isn't found as one thing on the model".into())));
    };
    if true_size && read.measured.as_ref().is_some_and(|m| m.foreshortened) {
        return Ok(Err((SkipReason::Unmeasurable, "the view doesn't show it at its true size".into())));
    }
    let value = read.measured.map_or(f64::NAN, |m| m.value);
    if (value - measure.expected).abs() > AGREES * measure.expected.abs().max(1.0) {
        let shown = |v: f64| if measure.angle { format!("{:.2}°", v.to_degrees()) } else { format!("{v:.2} mm") };
        let why = format!("what it found reads {}, the model dimension is {}", shown(value), shown(measure.expected));
        return Ok(Err((SkipReason::ValueDiffers, why)));
    }
    Ok(Ok(dimension))
}

/// The model dimensions `request` asks for, in timeline order, then each sketch's own order, each
/// with how it becomes a drawing dimension on `view`, or why it doesn't.
fn candidates(s: &Session, request: &FromModelParams, view: &DrawnView) -> Result<Vec<Candidate>> {
    // By the one rule every name lookup follows (#11258, #28953): the design's own feature of the
    // name, since only those come in; a name several features share there is refused with their ids.
    let find = |named: &Option<String>, keep: fn(&Feature) -> bool| -> Result<Option<&Feature>> {
        let Some(named) = named else { return Ok(None) };
        let found = match s.doc.find_one_feature_in(named, Some(0), keep) {
            Ok(None) => s.doc.find_one_feature_in(named, Some(0), |_| true),
            found => found,
        };
        match found {
            Ok(Some(f)) => Ok(Some(f)),
            Ok(None) => Err(bad(FROM_MODEL, format!("the design has no feature `{}`", short(named)))),
            Err(ids) => {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                Err(bad(FROM_MODEL, format!("several features are called `{}` (ids {ids}): give the feature's id", short(named))))
            }
        }
    };
    let sketch = find(&request.sketch, |f| matches!(f.kind, FeatureKind::Sketch { .. }))?;
    if let Some(f) = sketch
        && !matches!(f.kind, FeatureKind::Sketch { .. })
    {
        return Err(bad(FROM_MODEL, format!("`{}` is not a sketch", short(&f.name))));
    }
    let feature = find(&request.feature, |_| true)?;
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
                let from = ModelSource { kind: SourceKind::Sketch, sketch: Some(f.id), constraint: Some(c.id.clone()), feature: None, param: None };
                let plan = match solved {
                    _ if f.component != 0 => Err(in_component()),
                    Some(ss) => sketch_measure(s, &state, ss, c, view),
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
                let from = ModelSource { kind: SourceKind::Feature, sketch: None, constraint: None, feature: Some(f.id), param: Some(label.into()) };
                let plan = match &f.kind {
                    _ if f.component != 0 => Err(in_component()),
                    FeatureKind::Extrude { .. } if label == EXTRUDE_DISTANCE => extrude_distance(s, &state, f),
                    FeatureKind::Box { .. } => box_size(s, &state, f, label),
                    FeatureKind::Cylinder { .. } => cylinder_size(s, &state, f, label),
                    FeatureKind::Fillet { .. } if label == "Radius" => round_size(s, &state, f, label, Round::Fillet),
                    FeatureKind::Hole { .. } if label == "Diameter" => round_size(s, &state, f, label, Round::Hole),
                    _ => Err((SkipReason::NotSupported, format!("not supported yet: a feature's {label}"))),
                };
                out.push(Candidate { from, model: ModelDimension::Feature { feature: f.id, param: label.into() }, plan });
            }
        }
    }
    Ok(out)
}

fn in_component() -> (SkipReason, String) {
    (SkipReason::InComponent, "not supported yet: a sketch or feature of a component placed through an occurrence".into())
}

/// At most 64 characters of `text`, for a message that quotes what the caller sent.
fn short(text: &str) -> &str {
    text.char_indices().nth(64).map_or(text, |(at, _)| text.get(..at).unwrap_or(text))
}

/// How sketch dimension `c` of `ss` becomes a drawing dimension on `view`: its points lifted onto the
/// sketch's plane and picked on the model.
fn sketch_measure(
    s: &Session,
    state: &ModelState,
    ss: &SolvedSketch,
    c: &Constraint,
    view: &DrawnView,
) -> std::result::Result<Measure, (SkipReason, String)> {
    let basis = &view.basis;
    let not_supported = || (SkipReason::NotSupported, "not supported yet: this kind of sketch dimension".to_string());
    if !matches!(
        c.kind,
        ConstraintKind::Length { .. }
            | ConstraintKind::Distance { .. }
            | ConstraintKind::DistanceX { .. }
            | ConstraintKind::DistanceY { .. }
            | ConstraintKind::PointLineDistance { .. }
            | ConstraintKind::CircleCircleDistance { .. }
            | ConstraintKind::SlotOverallLength { .. }
            | ConstraintKind::Radius { .. }
            | ConstraintKind::Diameter { .. }
            | ConstraintKind::Angle { .. }
    ) {
        return Err(not_supported());
    }
    if c.driven {
        return Err((SkipReason::Driven, "a driven sketch dimension measures the sketch; it doesn't define the part".into()));
    }
    // A distance between two circles is read between their walls' silhouettes, which a view that
    // sees the circles face on doesn't show; every other kind needs that view.
    let face_on = ss.plane.normal().dot(basis.normal()).abs() >= 1.0 - FACE_ON;
    if !face_on && !matches!(c.kind, ConstraintKind::CircleCircleDistance { .. }) {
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
    let length = |kind, expected: f64| Ok(Measure::new(kind, expected.abs()));
    // A point of a circle, off the quarter turns, or the middle of an arc: where its edge is picked.
    let on_round = |curve: usize| match sketch.curves.get(curve).map(|c| &c.kind) {
        Some(CurveKind::Circle { c: centre, r }) => Ok(point(*centre)? + Vec2::new(ON_CIRCLE.det_cos(), ON_CIRCLE.det_sin()) * *r),
        Some(CurveKind::Arc { c: centre, a, b }) => Ok(arc_middle(point(*centre)?, point(*a)?, point(*b)?)),
        Some(CurveKind::Ellipse { .. }) => Err(not_supported()),
        _ => Err(lost(format!("the sketch's curve {curve} is not a circle or an arc"))),
    };
    // A circle a feature made off the sketch's plane (a boss inside a plate, a counterbore from
    // the top) has no edge where the sketch drew it: its edge is the model's circular edge about
    // the same axis, of its radius, nearest the plane (#33303). The reading still decides.
    let lifted = |centre: Vec2, radius: Option<f64>| round_edges(s, state, ss, world(centre), radius);
    let made_here = |edge: &ModelEdge| made_from_sketch(doc, Reference::Edge(edge), ss.feature);
    // The edge of sketch curve `curve`, a circle or an arc: at the sketch's plane, else lifted. One
    // another feature made at the plane comes after those lifted from the sketch's own.
    let round = |curve: usize| -> std::result::Result<Vec<ModelEdge>, (SkipReason, String)> {
        let at_plane = edge(on_round(curve)?);
        let (centre, radius) = match sketch.curves.get(curve).map(|c| &c.kind) {
            Some(CurveKind::Circle { c: centre, r }) => (point(*centre)?, *r),
            Some(CurveKind::Arc { c: centre, a, .. }) => (point(*centre)?, point(*centre)?.dist(point(*a)?)),
            _ => return at_plane.map(|e| vec![e]),
        };
        if let Ok(found) = &at_plane
            && made_here(found)
        {
            return at_plane.map(|e| vec![e]);
        }
        let mut found: Vec<ModelEdge> = lifted(centre, Some(radius)).into_iter().map(|(_, edge)| edge).collect();
        match at_plane {
            Ok(other) => {
                found.retain(made_here);
                found.push(other);
                Ok(found)
            }
            Err(why) if found.is_empty() => Err(why),
            Err(_) => Ok(found),
        }
    };
    // Sketch point `p` on the model: a corner, else the centre of the circles and arcs about it.
    let ends = |p: usize| -> std::result::Result<Vec<ModelPoint>, (SkipReason, String)> {
        let at = point(p)?;
        let why = match corner(at) {
            Ok(found) => return Ok(vec![found]),
            Err(why) => why,
        };
        let is_centre = sketch.curves.iter().any(|c| matches!(c.kind, CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } if c == p));
        if !is_centre {
            return Err(why);
        }
        let centres: Vec<ModelPoint> = lifted(at, None)
            .into_iter()
            .filter_map(|(pick, _)| doc.corner_reference(model, &CornerPick::Centre(pick), &[]).ok())
            .take(CENTRES_TRIED)
            .collect();
        if centres.is_empty() { Err(why) } else { Ok(centres) }
    };
    // Every pair of ends a distance may run between, in turn, while one doesn't measure.
    let between = |p: usize, q: usize, direction: LinearDirection, value: f64| {
        let (from, to) = (ends(p)?, ends(q)?);
        let tried = from
            .iter()
            .flat_map(|a| to.iter().map(move |b| (a.clone(), b.clone())))
            .map(|(a, b)| Measure::new(DimensionKind::Linear { a, b, direction, reading: Reading::Projected }, value.abs()));
        chain(tried.collect()).ok_or_else(|| lost("its ends give nothing to measure".into()))
    };
    match &c.kind {
        ConstraintKind::Length { l, value } => {
            length(DimensionKind::Length { edge: edge(middle(line(*l)?))?, direction: LinearDirection::Aligned, reading: Reading::Projected }, *value)
        }
        ConstraintKind::Distance { p, q, value } => between(*p, *q, LinearDirection::Aligned, *value),
        ConstraintKind::DistanceX { p, q, value } | ConstraintKind::DistanceY { p, q, value } => {
            let axis = if matches!(c.kind, ConstraintKind::DistanceX { .. }) { ss.plane.x } else { ss.plane.y };
            between(*p, *q, along(axis, basis), *value)
        }
        ConstraintKind::PointLineDistance { p, l, value } => {
            // From the point to an end of the line, square to the line: each end is that far from the
            // point that way, so the nearer end is taken, or the other when the nearer isn't a corner.
            let (at, (start, end)) = (point(*p)?, line(*l)?);
            let square = ss.plane.dir_to_world((end - start).perp());
            let ends = if at.dist(start) <= at.dist(end) { [start, end] } else { [end, start] };
            let from = corner(at)?;
            let to = corner(ends[0]).or_else(|first| corner(ends[1]).map_err(|_| first))?;
            length(DimensionKind::Linear { a: from, b: to, direction: along(square, basis), reading: Reading::Projected }, *value)
        }
        ConstraintKind::CircleCircleDistance { a, b, value, circles, axis } => {
            if !axis.is_aligned() {
                let why = "not supported yet: a dimension between two circles along x or y has no drawing dimension between their walls; \
                           one along the line through their centres does";
                return Err((SkipReason::NotSupported, why.into()));
            }
            if face_on {
                let why = "not supported yet on a view that sees the circles face on: a drawing has no dimension between two circles' \
                           edges there; a view that sees their walls side on takes it";
                return Err((SkipReason::NotSupported, why.into()));
            }
            let walls_of = |curve: usize| {
                let found = walls(s, &edge(on_round(curve)?)?);
                if found.is_empty() {
                    Err(lost(format!("the edge of the sketch's curve {curve} on the model has no cylinder beside it")))
                } else {
                    Ok(found)
                }
            };
            let (walls_a, walls_b) = (walls_of(*a)?, walls_of(*b)?);
            // Each pair of walls with each way round of silhouettes the circles may take, in turn,
            // while one doesn't measure: a wall in pieces, or nested circles, either inside.
            let mut tried = Vec::new();
            for [side_a, side_b] in silhouette_sides(*circles) {
                for fa in &walls_a {
                    for fb in &walls_b {
                        let (a, b) = (Silhouette { face: fa.clone(), side: side_a }, Silhouette { face: fb.clone(), side: side_b });
                        let kind = DimensionKind::Silhouettes { a, b, direction: LinearDirection::Aligned };
                        tried.push(Measure { true_size: true, ..Measure::new(kind, value.abs()) });
                    }
                }
            }
            chain(tried).ok_or_else(|| lost("its circles' walls give nothing to measure".into()))
        }
        ConstraintKind::SlotOverallLength { a, b, value } => {
            if view.cut.is_some() {
                let why = "not supported yet on a section view: it takes no outermost point of a round end; another view that sees the \
                           sketch face on does";
                return Err((SkipReason::NotSupported, why.into()));
            }
            let centre = |curve: usize| sketch.center(curve).ok_or_else(|| lost(format!("the sketch's curve {curve} is not a circle or an arc")));
            let run = ss.plane.dir_to_world(centre(*b)? - centre(*a)?);
            let axis = solidcraft_kernel::affine::directed_unit(run.into()).ok_or_else(|| lost("the slot's round ends share one centre".into()))?;
            let direction = along(Vec3::from(axis), basis);
            let way = along_view(basis, direction);
            // Only an edge of the slot itself is one of its ends: another body can have a round end
            // of the same size in line with it, which a change to this sketch leaves as it is.
            let of_this_sketch = |end: &ModelPoint| {
                let ModelPoint::Body(end) = end else { return false };
                let uses = |id: u64| doc.feature(id).is_some_and(|f| f.kind.input_sketches().contains(&ss.feature));
                end.edges.iter().any(|name| edge_makers(name).iter().any(|by| uses(by.0)))
            };
            // A round end's outermost points along the slot, on each of its edges in turn: the one
            // at the sketch's plane, then those a feature made off it, the ones the view draws
            // first. The reading tells the outer side from the inner one.
            let round_end = |curve: usize| -> std::result::Result<Vec<ModelPoint>, (SkipReason, String)> {
                let radius = sketch.radius(curve);
                let at_plane = EdgePick::Point(world(on_round(curve)?));
                let mut off_plane = lifted(centre(curve)?, radius);
                off_plane.sort_by_key(|(_, edge)| left_out(view, &edge.path, &edge.body).is_some());
                let picks = std::iter::once(at_plane).chain(off_plane.into_iter().map(|(pick, _)| pick));
                let mut found = Vec::new();
                let mut first = None;
                for pick in picks {
                    let mut sides = Vec::new();
                    for side in [Extreme::Low, Extreme::High] {
                        match doc.corner_reference_along(
                            model,
                            &CornerPick::Extreme { edge: pick.clone(), side },
                            &[],
                            Some(&view.view),
                            |_| true,
                            way,
                        ) {
                            Ok(end) if of_this_sketch(&end) => sides.push(end),
                            Ok(_) => {}
                            Err(why) => first = first.or(Some(why.to_string())),
                        }
                    }
                    if !sides.is_empty() && !found.contains(&sides) {
                        found.push(sides);
                    }
                    if found.len() == ROUND_ENDS_TRIED {
                        break;
                    }
                }
                if found.is_empty() {
                    return Err(lost(first.unwrap_or_else(|| format!("no edge of the sketch's curve {curve} on the model"))));
                }
                Ok(found.into_iter().flatten().collect())
            };
            let (from, to) = (round_end(*a)?, round_end(*b)?);
            let tried = from
                .iter()
                .flat_map(|a| to.iter().map(move |b| (a.clone(), b.clone())))
                .map(|(a, b)| Measure::new(DimensionKind::Linear { a, b, direction, reading: Reading::Projected }, value.abs()));
            chain(tried.collect()).ok_or_else(|| lost("its round ends give nothing to measure".into()))
        }
        ConstraintKind::Radius { c: curve, value } | ConstraintKind::Diameter { c: curve, value } => {
            let diameter = matches!(c.kind, ConstraintKind::Diameter { .. });
            let tried = round(*curve)?.into_iter().map(|edge| Measure::new(DimensionKind::Radial { edge, diameter, linear: None }, value.abs()));
            chain(tried.collect()).ok_or_else(|| lost("its circle's edges give nothing to measure".into()))
        }
        ConstraintKind::Angle { a, b, value, .. } => {
            // The lines' angle, its size as the sketch shows it, which a flip (half a turn more)
            // leaves the same; the drawing reads the smaller angle between the lines, or with
            // other_side π minus it.
            let between = value.abs().rem_euclid(PI);
            let other_side = between > FRAC_PI_2;
            let (a, b) = (AngleArm::Edge(edge(middle(line(*a)?))?), AngleArm::Edge(edge(middle(line(*b)?))?));
            Ok(Measure { angle: true, ..Measure::new(DimensionKind::Angle { a, b, reading: Reading::Projected, other_side }, between) })
        }
        _ => Err(not_supported()),
    }
}

/// How dimension `constraint` of the design's own sketch `sketch` shows on `view`, as the model is
/// now, with its tolerance: each measure this command would try for it there, in turn, that measures
/// what it defines ([`measures_sketched`]); none when it wouldn't bring it in.
pub(super) fn shown_as(s: &Session, sketch: u64, constraint: &str, view: &DrawnView) -> Vec<DimensionKind> {
    if s.doc.feature(sketch).is_none_or(|f| f.component != 0) {
        return Vec::new();
    }
    let state = s.model.state();
    let found = state.sketch(sketch).and_then(|ss| ss.sketch.constraints.iter().find(|c| c.id == constraint).map(|c| (ss, c)));
    let mut next = found.and_then(|(ss, c)| sketch_measure(s, &state, ss, c, view).ok());
    let mut kinds = Vec::new();
    while let Some(measure) = next {
        kinds.push(measure.kind);
        next = measure.or.map(|other| *other);
    }
    kinds.retain(|kind| measures_sketched(&s.doc, kind, sketch, constraint));
    kinds
}

/// `tried` as one measure: the first, falling back on each next one in turn; at most
/// [`MAX_TRIED`] of them.
fn chain(mut tried: Vec<Measure>) -> Option<Measure> {
    tried.truncate(MAX_TRIED);
    tried.into_iter().rev().fold(None, |rest: Option<Measure>, measure| Some(Measure { or: rest.map(Box::new), ..measure }))
}

/// The design's own circular edges about the line through `centre` along the normal of `ss`'s
/// plane, of `radius` when one is given: where a circle of the sketch shows on the model when no
/// edge lies on the plane itself (#33303). Those made from the sketch come first, then the nearest
/// the plane: another feature's hole on the same axis may lie nearer. Read from the exact edges of
/// the design's own bodies; a mesh body has none.
fn round_edges(s: &Session, state: &ModelState, ss: &SolvedSketch, centre: Vec3, radius: Option<f64>) -> Vec<(EdgePick, ModelEdge)> {
    use cad_geom::vec_geom::line_point_distance;
    use solidcraft_kernel::EdgeCurveKind;
    let normal = ss.plane.normal();
    let near = |a: f64, b: f64| (a - b).abs() <= AGREES * b.abs().max(1.0);
    let mut found: Vec<(bool, f64, EdgePick, ModelEdge)> = Vec::new();
    // The design's own bodies only: a component's body keeps its geometry in its component's
    // frame, where a circle about the same numbers is another circle.
    let own = |b: &&solidcraft_doc::ModelBody| !b.body.is_mesh() && s.doc.model_body_component(b) == 0;
    for body in state.bodies.iter().filter(own) {
        for index in 0..body.body.topology().edge_count() {
            let EdgeCurveKind::Circle { center, axis, radius: r, .. } = body.body.edge_curve_kind(index) else { continue };
            // About the same line: the edge's centre on it, and its axis along it (the tip of
            // the unit axis from the origin lies on the normal's line through the origin).
            let aside = line_point_distance(centre, normal, center);
            let leans = line_point_distance(Vec3::ZERO, normal, axis.vec());
            if leans > ALONG || aside > AGREES * r.abs().max(1.0) || radius.is_some_and(|want| !near(r, want)) {
                continue;
            }
            let pick = EdgePick::Index { body: body.name.clone(), index };
            if let Ok(edge) = s.doc.edge_reference(&s.model, &pick, &[]) {
                let other = !made_from_sketch(&s.doc, Reference::Edge(&edge), ss.feature);
                found.push((other, ss.plane.height(center).abs(), pick, edge));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    found.into_iter().map(|(_, _, pick, edge)| (pick, edge)).collect()
}

/// Which silhouette of each circle's wall a distance between circles that lie as `circles` says
/// runs between, as `[a, b]`: the near one faces the other circle's centre. Nested circles take
/// both ways round, as either may be the outer one; the reading tells them apart.
fn silhouette_sides(circles: TwoCircles) -> Vec<[SilhouetteSide; 2]> {
    use SilhouetteSide::{Far, Near};
    match circles {
        TwoCircles::Apart | TwoCircles::Crossing => vec![[Near, Near]],
        TwoCircles::Nested => vec![[Near, Far], [Far, Near]],
        TwoCircles::Overall => vec![[Far, Far]],
        TwoCircles::FarA => vec![[Far, Near]],
        TwoCircles::FarB => vec![[Near, Far]],
    }
}

/// The cylindrical faces beside model edge `edge` (a circle's or an arc's: its wall), in the
/// body's order, as the kernel's topology of its edge of that name meets them.
fn walls(s: &Session, edge: &ModelEdge) -> Vec<ModelFace> {
    use solidcraft_kernel::{FaceSurface, face_surface};
    let state = s.model.state();
    let Some(body) = state.bodies.iter().find(|b| b.name == edge.body && b.feature == edge.origin_feature && !b.body.is_mesh()) else {
        return Vec::new();
    };
    let Some(index) = naming::edge_named(body, &edge.name) else { return Vec::new() };
    let names = naming::face_names(body);
    let faces: Vec<u32> = body.body.topology().edge_uses(index).into_iter().flatten().map(|u| u.face).collect();
    let mut out: Vec<ModelFace> = Vec::new();
    for face in faces.into_iter().filter_map(|f| usize::try_from(f).ok()) {
        let round = matches!(face_surface(&body.body, face), Some(FaceSurface::Cylinder { .. }));
        let Some(name) = names.get(face).filter(|name| round && !name.is_empty()) else { continue };
        let wall = ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: edge.path.clone() };
        if !out.contains(&wall) {
            out.push(wall);
        }
    }
    out
}

/// Whether circles `a` and `b` bound one cylinder made from sketch `sketch`, as a hole's two rims do:
/// its size and its centre are the sketch's at either. Another hole of the size, on the same axis
/// too, has a wall of its own, and a cone's rims have a size each.
pub(super) fn one_wall(s: &Session, sketch: u64, a: &ModelEdge, b: &ModelEdge) -> bool {
    let beside = walls(s, b);
    walls(s, a).iter().any(|wall| beside.contains(wall) && made_from_sketch(&s.doc, Reference::Face(wall), sketch))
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
    let (start, end) = (ra.y.det_atan2(ra.x), rb.y.det_atan2(rb.x));
    let middle = start + (end - start).rem_euclid(2.0 * PI) / 2.0;
    centre + Vec2::new(middle.det_cos(), middle.det_sin()) * ra.len()
}

/// Extrude `f`'s distance: between its two caps, the faces it names by where they lie (`start` on
/// the sketch's plane, `top` or `bottom` off it, `end`), each one whole face of one body of the
/// design. Whether that reads its distance is checked as every model dimension's value is.
fn extrude_distance(s: &Session, state: &ModelState, f: &Feature) -> std::result::Result<Measure, (SkipReason, String)> {
    if matches!(&f.kind, FeatureKind::Extrude { extent, .. } if extent.along.is_some()) {
        return Err((SkipReason::NotSupported, "not supported yet: the distance of an extrude in a direction".into()));
    }
    let expected = s.doc.length_input(f.id, EXTRUDE_DISTANCE).ok_or((SkipReason::NotFound, "its distance doesn't evaluate".to_string()))?;
    let caps = state.bodies.iter().find_map(|b| match naming::face_names(b).iter().filter(|name| is_cap(name, f.id)).collect::<Vec<_>>()[..] {
        [a, z] if a != z => Some((b, [a.clone(), z.clone()])),
        _ => None,
    });
    let (body, names) = caps.ok_or((SkipReason::NotFound, "its two caps aren't each one face of one body".to_string()))?;
    let face = |name: &String| ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: Vec::new() };
    let [a, b] = &names;
    Ok(Measure::new(DimensionKind::Faces { a: face(a), b: face(b), direction: LinearDirection::Aligned }, expected))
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
    faces_apart(s, state, f, label, [format!("F{}:-{axis}", f.id), format!("F{}:+{axis}", f.id)])
}

/// Cylinder `f`'s height, between its two caps `F<id>:bottom` and `F<id>:top`, or its radius:
/// a radial dimension of a cap's circular edge, or on a view that sees the caps edge-on, its
/// diameter between the silhouettes of its side face `F<id>:side` (#29388).
fn cylinder_size(s: &Session, state: &ModelState, f: &Feature, label: &str) -> std::result::Result<Measure, (SkipReason, String)> {
    match label {
        "Height" => faces_apart(s, state, f, label, [format!("F{}:bottom", f.id), format!("F{}:top", f.id)]),
        "Radius" => round_size(s, state, f, label, Round::Cylinder),
        _ => Err((SkipReason::NotSupported, format!("not supported yet: a feature's {label}"))),
    }
}

/// Feature `f`'s `label` as the distance between the faces named `ends`, each one whole face of
/// one body.
fn faces_apart(s: &Session, state: &ModelState, f: &Feature, label: &str, ends: [String; 2]) -> std::result::Result<Measure, (SkipReason, String)> {
    let expected = s.doc.length_input(f.id, label).ok_or((SkipReason::NotFound, format!("its {label} doesn't evaluate")))?;
    let found = state.bodies.iter().find(|b| {
        let names = naming::face_names(b);
        ends.iter().all(|end| names.iter().filter(|name| *name == end).count() == 1)
    });
    let body = found.ok_or((SkipReason::NotFound, "its two faces aren't each one face of one body".to_string()))?;
    let face = |name: &String| ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: Vec::new() };
    let [a, b] = &ends;
    Ok(Measure::new(DimensionKind::Faces { a: face(a), b: face(b), direction: LinearDirection::Aligned }, expected))
}

/// Which feature's round [`round_size`] measures, and so what its value is.
#[derive(Clone, Copy, PartialEq)]
enum Round {
    /// A fillet's radius: a radial dimension.
    Fillet,
    /// A hole's diameter: a diameter dimension, or between its wall's silhouettes.
    Hole,
    /// A cylinder's radius: a radial dimension, or its diameter between its side's silhouettes.
    Cylinder,
}

/// A fillet's radius, a hole's diameter or a cylinder's radius: a circular edge of that radius on
/// a face the feature made, found on the body's exact edges, as a radial dimension of that edge.
/// A hole's or a cylinder's falls back on the diameter between the silhouettes of a cylindrical
/// face of that radius it made, for a view that sees the edge edge-on (#29388).
fn round_size(s: &Session, state: &ModelState, f: &Feature, label: &str, round: Round) -> std::result::Result<Measure, (SkipReason, String)> {
    use solidcraft_kernel::EdgeCurveKind;
    use solidcraft_kernel::api::record::brep::Surface;
    // A hole's as it is drilled: with its allowance, a bolt given as a text parameter at the size
    // it comes to (#36051).
    let expected = match round {
        Round::Hole => s.doc.hole_drilled(f.id).map(|h| h.diameter),
        Round::Fillet | Round::Cylinder => s.doc.length_input(f.id, label),
    }
    .ok_or((SkipReason::NotFound, format!("its {label} doesn't evaluate")))?;
    let diameter = round == Round::Hole;
    let radius = if diameter { expected / 2.0 } else { expected };
    let near = |r: f64| (r - radius).abs() <= AGREES * radius.abs().max(1.0);
    for body in state.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let names = naming::face_names(body);
        let made = |face: usize| names.get(face).is_some_and(|name| made_by(name) == Some(f.id));
        let topology = body.body.topology();
        let found = (0..topology.edge_count()).find(|&e| {
            topology.edge_faces(e).into_iter().any(made) && matches!(body.body.edge_curve_kind(e), EdgeCurveKind::Circle { radius: r, .. } if near(r))
        });
        if let Some(index) = found {
            let pick = EdgePick::Index { body: body.name.clone(), index };
            let edge = s.doc.edge_reference(&s.model, &pick, &[]).map_err(|e| (SkipReason::NotFound, e.to_string()))?;
            let mut measure = Measure::new(DimensionKind::Radial { edge, diameter, linear: None }, expected);
            let wall = (round != Round::Fillet)
                .then(|| {
                    (0..topology.face_count()).find(|&i| {
                        made(i) && body.body.face_exact(i).is_some_and(|face| matches!(face.surface, Surface::Cylinder { radius: r, .. } if near(r)))
                    })
                })
                .flatten()
                .and_then(|i| names.get(i));
            if let Some(name) = wall {
                let face = ModelFace { body: body.name.clone(), origin_feature: body.feature, name: name.clone(), path: Vec::new() };
                measure.or = Some(Box::new(Measure::new(DimensionKind::Cylinder { face }, 2.0 * radius)));
            }
            return Ok(measure);
        }
    }
    Err((SkipReason::NotFound, format!("no circular edge of that size on a face it made: its {label} isn't found on the model")))
}

#[cfg(test)]
#[path = "drawing_model_dimensions_tests.rs"]
mod tests;
