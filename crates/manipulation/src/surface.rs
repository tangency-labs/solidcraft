//! Resolve a Surface recipe against a current, owner-resolved exact face.

use solidcraft_kernel::Body;
use solidcraft_kernel::query::Query;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::manipulation::surface::{Heading, Placement, Recipe, Revision, Support};

use crate::{ResolveError, Sample, Triple};

/// Resolve the stable references in the tool's model, before invoking the recipe.
/// The body, face index, attachment point and samples must use one coordinate system.
pub struct EvaluatedFace<'a> {
    pub revision: &'a Revision,
    pub support: &'a Support,
    pub body: &'a Body,
    pub face: usize,
    pub attachment: Option<(&'a NodeId, Triple)>,
}

/// Resolve an absolute candidate independently of previous preview samples.
/// A point sample is exact entry (or a spatial point already on the support).
/// A ray only targets the named face. Selecting another support requires the
/// owner to issue another recipe at the new draft revision.
pub fn resolve(
    recipe: &Recipe,
    evaluated: &EvaluatedFace<'_>,
    sample: Sample,
    heading: Option<Heading>,
    span_mm: Option<f64>,
) -> Result<Placement, ResolveError> {
    use ResolveError::{InvalidOperation, NonFinite, Unavailable};

    if &recipe.revision != evaluated.revision
        || &recipe.support != evaluated.support
        || recipe.attachment.as_ref() != evaluated.attachment.map(|(id, _)| id)
        || !recipe.accepts(heading, span_mm)
    {
        return Err(InvalidOperation);
    }
    if !sample.is_finite() {
        return Err(NonFinite);
    }
    let sample = match sample {
        Sample::Ray { origin, direction } => Sample::Ray { origin, direction: cad_geom::affine::directed_unit(direction).ok_or(Unavailable)? },
        point => point,
    };
    if evaluated.body.is_mesh() {
        return Err(Unavailable);
    }
    let query = Query::of(evaluated.body);
    let tolerance = query.tolerance();
    let face = evaluated.face;
    if face >= query.face_count() || !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Unavailable);
    }
    let point = match (evaluated.attachment, sample) {
        (Some((_, point)), _) | (None, Sample::Point(point)) => point.into(),
        (None, Sample::Ray { origin, direction }) => {
            let hits = query.ray(origin.into(), direction.into(), tolerance, f64::INFINITY).map_err(|_| Unavailable)?;
            let (_, _, point) =
                hits.into_iter().find(|&(distance, index, _)| distance.is_finite() && distance >= 0.0 && index == face).ok_or(Unavailable)?;
            point
        }
    };
    if !Sample::Point(point.into()).is_finite() {
        return Err(NonFinite);
    }
    if !query.face_contains(face, point, tolerance) {
        return Err(Unavailable);
    }
    let uv = query.face_uv(face, point, tolerance).filter(|uv| uv.iter().all(|n| n.is_finite())).ok_or(Unavailable)?;
    let point_mm = query.face_point(face, uv).ok_or(Unavailable)?.into();
    let normal = query.face_normal(face, uv).ok_or(Unavailable)?.into();
    if !Sample::Point(point_mm).is_finite() || !Sample::Point(normal).is_finite() {
        return Err(Unavailable);
    }
    Ok(Placement {
        revision: recipe.revision.clone(),
        support: recipe.support.clone(),
        attachment: recipe.attachment.clone(),
        point_mm,
        uv,
        normal,
        heading,
        span_mm,
    })
}
