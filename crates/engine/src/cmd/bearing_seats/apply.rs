//! Commit a reviewed fit as regular, editable timeline geometry. A refit
//! reuses feature, point, curve and parameter identities. Never replay stored
//! indices against a reloaded file or replace a sketch somebody has edited.

use solidcraft_doc::construct::{AxisDef, GeoRef};
use solidcraft_doc::{Document, FeatureKind, PlaneRef, SavedScanFit};
use solidcraft_sketch::{ConstraintKind, Sketch};

use super::{
    APPLY, Applied, Apply, EngineError, Plane, PlaneGeom, REPORT, Relation, Report, ReportParams, Result, Session, Vec3, bad, check_cancel, compare,
    read, source,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn geometry(doc: &Document, fit: &Applied) -> Result<Option<String>> {
    let mut hash = Sha256::new();
    if fit.axes.len() > 32 || fit.diameter_parameters.len() > 32 {
        return Ok(None);
    }
    for id in [fit.datum, fit.sketch].into_iter().chain(fit.axes.iter().copied()) {
        let Some(f) = doc.feature(id) else { return Ok(None) };
        if f.suppressed || f.component != 0 {
            return Ok(None);
        }
        hash.update(serde_json::to_vec(&(id, &f.kind))?);
    }
    for name in &fit.diameter_parameters {
        let Some(p) = doc.param(name) else { return Ok(None) };
        if !p.model {
            return Ok(None);
        }
        hash.update(serde_json::to_vec(&(&p.name, &p.expr, &p.unit))?);
    }
    Ok(Some(format!("{:x}", hash.finalize())))
}

fn stored(s: &Session, sketch: u64, cmd: &str) -> Result<Applied> {
    let saved = s.doc.scan_fits.get(&sketch).ok_or_else(|| bad(cmd, "no scan evidence for that sketch"))?;
    let mut fit: Applied = serde_json::from_value(saved.accepted.clone())?;
    if fit.sketch != sketch {
        return Err(bad(cmd, "the scan report belongs to another sketch"));
    }
    fit.geometry_changed = geometry(&s.doc, &fit)?.as_ref() != Some(&saved.geometry);
    Ok(fit)
}

pub(super) fn report(s: &mut Session, p: &Value) -> Result<Value> {
    let ReportParams { sketch } = read(REPORT, p)?;
    let mut fit = stored(s, sketch, REPORT)?;
    let cloud = s.doc.point_clouds.iter().find(|c| c.id.number() == Some(fit.report.fit.cloud));
    fit.stale_source = match cloud {
        Some(c) => source(c, REPORT)? != fit.report.source,
        None => true,
    };
    Ok(serde_json::to_value(fit)?)
}

// A feature key in an input file alone does not authorise overwriting the
// feature. Check its role and that it is still the accepted definition.
fn place(doc: &mut Document, id: Option<u64>, kind: FeatureKind) -> Result<u64> {
    let Some(id) = id else { return Ok(doc.add_feature(kind, None)?) };
    let f = doc.feature_mut(id).ok_or_else(|| bad(APPLY, "a fitted feature is missing"))?;
    if std::mem::discriminant(&f.kind) != std::mem::discriminant(&kind) {
        return Err(bad(APPLY, "a fitted feature changed type"));
    }
    f.kind = kind;
    Ok(id)
}

fn diameter_param(doc: &mut Document, previous: Option<&Applied>, at: usize, diameter: f64) -> Result<String> {
    let expr = format!("{diameter} mm");
    if let Some(old) = previous {
        let name = old.diameter_parameters.get(at).ok_or_else(|| bad(APPLY, "the number of dimensions changed. Create a new fit"))?;
        let owned =
            doc.sketch(old.sketch)?.constraints.iter().any(|k| k.param.as_ref() == Some(name) && matches!(k.kind, ConstraintKind::Diameter { .. }));
        if !owned {
            return Err(bad(APPLY, "the sketch no longer owns this diameter"));
        }
        doc.change_param(name, &expr, Some("mm"), None)?;
        Ok(name.clone())
    } else {
        Ok(doc.new_model_param(&expr, "mm")?)
    }
}

fn build(doc: &mut Document, report: Report, previous: Option<&Applied>) -> Result<Applied> {
    let plane = Plane::from_normal(report.datum_origin_mm.into(), Vec3::from(report.datum_normal)).ok_or_else(|| bad(APPLY, "invalid datum"))?;
    let datum = place(doc, previous.map(|p| p.datum), FeatureKind::ConstructionPlane { plane: PlaneRef::Custom { plane } })?;
    let reference = PlaneRef::Construction { feature: datum.into(), placement: None };
    let mut drawing = Sketch::new();
    let mut parameters = Vec::new();
    let mut centres = Vec::new();
    let mut first_curve = None;
    let shared = report.fit.relation == Relation::Shared;
    let equal = report.fit.equal_size || report.fit.nominal_diameter_mm.is_some();
    for seat in &report.seats {
        // A single common bore gets a single profile, never overlapping copies.
        if shared && equal && !centres.is_empty() {
            break;
        }
        let accepted = seat.nominal.as_ref().unwrap_or(&seat.constrained);
        let centre = plane.to_local(accepted.origin_mm.into());
        let index = if let Some(&first) = centres.first().filter(|_| shared) {
            first
        } else {
            let point = drawing.add_point(centre, None)?;
            drawing.add_constraint(ConstraintKind::Fix { p: point }, None)?;
            centres.push(point);
            point
        };
        let radius = accepted.diameter_mm / 2.0;
        if (0..drawing.curves.len()).any(|i| drawing.center(i) == Some(centre) && drawing.radius(i) == Some(radius)) {
            return Err(bad(APPLY, "two accepted profiles coincide. Review a shared axis and equal size to create one circle"));
        }
        let curve = drawing.add_circle(centre, radius, Some(index), None)?;
        if let Some(first) = first_curve.filter(|_| equal) {
            drawing.add_constraint(ConstraintKind::Equal { a: first, b: curve }, None)?;
        } else {
            let param = diameter_param(doc, previous, parameters.len(), accepted.diameter_mm)?;
            drawing.add_constraint(ConstraintKind::Diameter { c: curve, value: accepted.diameter_mm }, Some(param.clone()))?;
            parameters.push(param);
            first_curve = Some(curve);
        }
    }
    if let Some(old) = previous
        && (centres.len() != old.axes.len() || parameters.len() != old.diameter_parameters.len())
    {
        return Err(bad(APPLY, "the number of axes or dimensions changed. Create a new fit"));
    }
    let points = centres
        .iter()
        .map(|&i| drawing.points.get(i).map(|p| p.id.clone()).ok_or_else(|| bad(APPLY, "missing centre")))
        .collect::<Result<Vec<_>>>()?;
    let sketch = place(doc, previous.map(|p| p.sketch), FeatureKind::Sketch { plane: reference.clone(), sketch: drawing })?;
    let mut axes = Vec::new();
    for point in points {
        let def = AxisDef::NormalToFace { face: GeoRef::Plane { plane: reference.clone() }, point: GeoRef::SketchPoint { sketch, point } };
        let id = previous.and_then(|p| p.axes.get(axes.len())).copied();
        axes.push(place(doc, id, FeatureKind::ConstructionAxis { def, reverse: false })?);
    }
    Ok(Applied {
        param_warnings: Vec::new(),
        datum,
        sketch,
        axes,
        diameter_parameters: parameters,
        stale_source: false,
        geometry_changed: false,
        report,
    })
}

pub(super) fn accept(s: &mut Session, p: &Value) -> Result<Value> {
    let Apply { fit, preview, refit, accept_weak } = read(APPLY, p)?;
    if s.active_component != 0 || s.active_sketch.is_some() || s.doc.marker.is_some_and(|m| m < s.doc.features.len()) || s.construct_only {
        return Err(bad(APPLY, "finish editing, activate the root and move to the end of the timeline before applying a fit"));
    }
    let previous = refit.map(|id| stored(s, id, APPLY)).transpose()?;
    if let Some(old) = &previous {
        if old.geometry_changed {
            return Err(bad(APPLY, "the fitted geometry was edited or removed. Create a new fit to preserve those edits"));
        }
        if old.report.fit.cloud != fit.cloud || old.report.fit.seats.len() != fit.seats.len() {
            return Err(bad(APPLY, "refit needs the same cloud and seat count. Keep the sections in their original order"));
        }
    }
    let next = compare(s, fit, APPLY, Some(&preview), previous.as_ref().map(|old| old.report.datum_normal))?;
    if next.weak && !accept_weak {
        return Err(bad(APPLY, "weak fit. Review the report and pass accept_weak only to accept its limitations"));
    }
    let mut doc = (*s.doc).clone();
    let applied = build(&mut doc, next, previous.as_ref())?;
    let geometry = geometry(&doc, &applied)?.ok_or_else(|| EngineError::Other("incomplete scan geometry".into()))?;
    let accepted = serde_json::to_value(&applied)?;
    doc.scan_fits.insert(applied.sketch, SavedScanFit { geometry, accepted: accepted.clone() }.into());
    check_cancel(APPLY)?;
    let failed = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect::<std::collections::BTreeSet<_>>();
    s.set_doc(doc);
    s.refresh();
    for id in [applied.datum, applied.sketch].into_iter().chain(applied.axes) {
        if s.model.result(id).is_none_or(|r| r.skipped || r.error.is_some()) {
            return Err(bad(APPLY, format!("fitted feature {id} failed to rebuild")));
        }
    }
    if let Some(f) = s.model.results.iter().find(|r| r.error.is_some() && !failed.contains(&r.id)) {
        return Err(bad(APPLY, format!("the fit would break {}", f.name)));
    }
    Ok(accepted)
}
