//! A reviewed pair on a native sheet (#36629). Neither end is searched for by its value,
//! and a text override or a last-good measurement cannot establish agreement.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{DimensionKind, DimensionTolerance, LabelKind, Status};
use solidcraft_doc::drawing::measure::Reading;
use solidcraft_doc::ids;
use solidcraft_geom::PlaneGeom;
use solidcraft_sketch::{ConstraintKind, Link, LinkSource, Sketch};

use super::CommandSpec;
use super::annotation::{dimension_links, plane_reading};
use super::drawing_dimension::status_words;
use super::drawing_view::drawn_warning;
use crate::params::bad;
use crate::schema::drawing_dimension::{CompareParams, ComparisonResult, ComparisonStatus, DimensionReading};
use crate::schema::parameters::FailedFeature;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const COMPARE: &str = "drawing.dimension.compare";
const CONTRACT: TypedContract<CompareParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new(COMPARE, "Compare Drawing Dimension with Model", crate::checked!("drawing.dimension.compare", compare))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .read_only()
        .doc_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<ComparisonResult>)
        .params(
            "dimension, sheet, view: ids from drawing.inspect in the open drawing; path: reviewed occurrence ids from the root ([] for the root); \
         plane, constraint: the annotation plane id and dimension id from annotation.list. Compare this pair only, without changing either. \
         Returns equivalent, changed (differences in nominal, lower or upper), ambiguous or unresolved with why. Values are in mm or degrees \
         before display rounding. Scale is paper length divided by model length. No text is interpreted and no match is chosen.",
        )];

fn compare(s: &mut Session, p: &Value) -> Result<Value> {
    let pair: CompareParams = crate::schema::read(COMPARE, p)?;
    let d = s.drawing(COMPARE)?;
    if ids::decode(&pair.sheet).is_none() || ids::decode(&pair.view).is_none() || pair.constraint.trim().is_empty() {
        return Err(bad(COMPARE, "give sheet and view ids and a dimension constraint id"));
    }
    let mut result = ComparisonResult {
        drawing: ids::encode(d.id),
        sheet: pair.sheet,
        view: pair.view,
        dimension: ids::encode(pair.dimension.0),
        plane: pair.plane,
        constraint: pair.constraint,
        path: pair.path,
        status: ComparisonStatus::Unresolved,
        why: None,
        scale: None,
        model_unit: s.doc.units.clone(),
        sheet_unit: s.doc.drawing_units(d).to_owned(),
        unit: None,
        model: None,
        on_sheet: None,
        differences: Vec::new(),
    };
    if let Err((status, why)) = read_pair(s, d, pair.dimension.0, &mut result) {
        result.status = status;
        result.why = Some(why);
    }
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}

type Problem = (ComparisonStatus, String);

fn unresolved(why: impl ToString) -> Problem {
    (ComparisonStatus::Unresolved, why.to_string())
}

fn check_status(side: &str, status: Status) -> std::result::Result<(), Problem> {
    match status {
        Status::Ok => Ok(()),
        Status::Ambiguous(_) => Err((ComparisonStatus::Ambiguous, format!("{side} has more than one target"))),
        other => {
            let (word, why, _) = status_words(other);
            Err(unresolved(format!("{side} is {word}{}", why.map_or_else(String::new, |why| format!(": {why}")))))
        }
    }
}

/// A projected curve can own points without separate point links. Only curves
/// measured by this dimension can vouch for their points.
fn fully_linked(sketch: &Sketch, kind: &ConstraintKind, links: &[&Link]) -> bool {
    let linked = |id: &str| links.iter().any(|link| link.id == id);
    let (mut points, curves) = kind.indices();
    let mut projected = BTreeSet::new();
    for index in curves {
        let Some(curve) = sketch.curves.get(index) else { return false };
        if curve.link.as_deref().is_some_and(linked) {
            projected.extend(curve.kind.point_ids());
        } else {
            points.extend(curve.kind.point_ids());
        }
    }
    points.into_iter().all(|i| projected.contains(&i) || sketch.points.get(i).and_then(|p| p.link.as_deref()).is_some_and(linked))
}

fn read_pair(s: &Session, d: &Drawing, id: u64, out: &mut ComparisonResult) -> std::result::Result<(), Problem> {
    let dim = d.dimension(id).ok_or_else(|| unresolved("sheet dimension not found"))?;
    let view = d.view(dim.view).ok_or_else(|| unresolved("view not found"))?;
    if ids::encode(view.id) != out.view || ids::encode(view.sheet) != out.sheet {
        return Err(unresolved("dimension is not on the reviewed view and sheet"));
    }
    let resolved = d.resolve_view(view.id).map_err(unresolved)?;
    out.scale = Some(resolved.scale.value.factor());
    s.drawn(d, resolved.source).map_err(unresolved)?;
    // Drawing commands do not wait for background feature checks or rebuild a stale model.
    if s.model.checking_features() {
        return Err(unresolved("model feature checks are still running"));
    }
    // Never use the placed design as a fallback for a different configuration or pose.
    if s.model.is_stale() || s.drawing_is_held() || !crate::drawing_view::ViewSessions::new(s).choice(&resolved).is_placed() {
        return Err(unresolved("view does not show the current model state"));
    }
    if resolved.cut.is_some() || resolved.breaks.is_some() || resolved.flat.is_some() || !resolved.overlays.value.is_empty() {
        return Err(unresolved("a section, broken view, flat pattern or overlay needs separate verification"));
    }
    if !FailedFeature::of(&s.model.results).is_empty() {
        return Err(unresolved("repair the failed model features before comparing dimensions"));
    }
    let refs = dim.kind.references();
    if let Some(why) = drawn_warning(s, d, view.id, refs.iter().copied()).into_iter().next() {
        return Err(unresolved(why));
    }
    let sheet = s.doc.resolve_dimensions(&s.model, d, &[id]).map_err(unresolved)?.into_iter().next().ok_or_else(|| unresolved("no sheet reading"))?;
    check_status("sheet dimension", sheet.status)?;
    if !sheet.exact || !sheet.members.is_empty() || refs.is_empty() || !dim.kind.centre_annotations().is_empty() {
        return Err(unresolved("one exact dimension on model geometry is required"));
    }
    if refs.iter().any(|r| r.path() != out.path) {
        return Err(unresolved("sheet reference outside the reviewed occurrence"));
    }
    if let Some(region) = &resolved.detail
        && sheet.points.iter().any(|point| !region.contains(resolved.basis.to_local(*point)))
    {
        return Err(unresolved("measurement extends outside the detail view"));
    }
    let measured = sheet.measured.ok_or_else(|| unresolved("sheet measurement missing"))?;
    if measured.foreshortened
        && !matches!(
            dim.kind,
            DimensionKind::Length { reading: Reading::True, .. }
                | DimensionKind::Linear { reading: Reading::True, .. }
                | DimensionKind::Angle { reading: Reading::True, .. }
        )
    {
        return Err(unresolved("the projected measurement is foreshortened"));
    }

    let plane = s.doc.annotations.plane(out.plane).ok_or_else(|| unresolved("annotation plane not found"))?;
    check_status("annotation plane", s.doc.annotation_plane_status(&s.model, plane))?;
    let (now, warnings) = plane_reading(s, plane);
    if now.is_lost(&out.constraint) {
        return Err(unresolved("model dimension has lost its target"));
    }
    if let Some(why) = warnings.first() {
        return Err(unresolved(format!("cannot verify the annotation plane: {why}")));
    }
    let sketch = &now.sketch;
    let c = sketch
        .constraints
        .iter()
        .find(|c| c.id == out.constraint && c.kind.is_dimension())
        .ok_or_else(|| unresolved("model dimension not found on this plane"))?;
    let links = dimension_links(sketch, c);
    if links.is_empty() {
        return Err(unresolved("model dimension has no geometry link"));
    }
    if !fully_linked(sketch, &c.kind, &links) {
        return Err(unresolved("model dimension has an unlinked measurement point"));
    }
    let mut bodies = BTreeSet::new();
    let state = s.model.state();
    for link in links {
        // Refresh leaves frozen projections at their last positions, even if the body moved.
        if link.frozen {
            return Err(unresolved("model dimension uses a frozen projection"));
        }
        let body = match &link.source {
            LinkSource::Edge { body, .. } | LinkSource::Face { body, .. } | LinkSource::Vertex { body, .. } => body,
            _ => return Err(unresolved("model reference is not a body feature")),
        };
        let placed = match &link.placement {
            Some(p) => p.source == out.path,
            // A component's own dimensions follow each copy. A link from another
            // component without a recorded path needs one unambiguous placement.
            None => state.body(body).is_some_and(|source| {
                let owner = s.doc.model_body_component(source);
                s.doc.path_transform(owner, &out.path).is_some()
                    && (owner == plane.component || super::sketch_project::is_singly_placed(&s.doc, owner))
            }),
        };
        if !placed {
            return Err(unresolved("model reference outside the reviewed occurrence"));
        }
        bodies.insert(body.as_str());
    }
    if bodies != refs.iter().map(|r| r.body()).collect::<BTreeSet<_>>() {
        return Err(unresolved("the two dimensions refer to different bodies"));
    }
    let kind = match c.kind {
        ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => LabelKind::Diameter,
        ConstraintKind::Radius { .. } => LabelKind::Radius,
        _ if c.kind.is_angle() => LabelKind::Angle,
        _ => LabelKind::Length,
    };
    if sheet.label != Some(kind) || dim.role != c.role || c.count.unwrap_or(1) != 1 {
        return Err(unresolved("dimension kind, role or number of targets does not correspond"));
    }
    let value = solidcraft_sketch::measure_dimension(sketch, &c.kind).ok_or_else(|| unresolved("model measurement missing"))?;
    let angle = kind == LabelKind::Angle;
    let model = reading(value, c.tolerance.as_ref(), angle)?;
    let on_sheet = reading(measured.value, dim.tolerance.as_ref(), angle)?;
    out.unit = Some(if angle { "deg" } else { "mm" }.into());
    if angle {
        out.model_unit = "deg".into();
        out.sheet_unit = "deg".into();
    }
    out.differences = differences(&model, &on_sheet);
    out.model = Some(model);
    out.on_sheet = Some(on_sheet);
    out.status = if out.differences.is_empty() { ComparisonStatus::Equivalent } else { ComparisonStatus::Changed };
    Ok(())
}

fn differences(model: &DimensionReading, on_sheet: &DimensionReading) -> Vec<String> {
    let mut changed = Vec::new();
    for (field, a, b) in
        [("nominal", Some(model.nominal), Some(on_sheet.nominal)), ("lower", model.lower, on_sheet.lower), ("upper", model.upper, on_sheet.upper)]
    {
        // Allow conversion round-off, not the drawing's display precision.
        let same = match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() <= 16.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0),
            _ => a.is_none() && b.is_none(),
        };
        if !same {
            changed.push(field.into());
        }
    }
    changed
}

fn reading(value: f64, tolerance: Option<&DimensionTolerance>, angle: bool) -> std::result::Result<DimensionReading, Problem> {
    let show = |v: f64| if angle { v.to_degrees() } else { v };
    let (lower, upper) = match tolerance {
        None => (None, None),
        Some(DimensionTolerance::Limits { lower, upper }) => (Some(show(*lower)), Some(show(*upper))),
        Some(DimensionTolerance::PlusMinus { plus, minus }) => (Some(show(value - minus)), Some(show(value + plus))),
        Some(DimensionTolerance::Fit { .. }) => return Err(unresolved("fit code requires a separate limits check")),
    };
    let nominal = show(value);
    if !nominal.is_finite() || lower.is_some_and(|v| !v.is_finite()) || upper.is_some_and(|v| !v.is_finite()) {
        return Err(unresolved("non-finite dimension or limit"));
    }
    Ok(DimensionReading { nominal, lower, upper })
}
