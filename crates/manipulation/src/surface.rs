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

/// Carry a tangent from the captured support to the destination. A transfer
/// without a unique shortest rotation needs an explicit new heading.
pub fn transport(along: Triple, from_normal: Triple, to_normal: Triple) -> Result<Triple, ResolveError> {
    cad_geom::frame::transport(along, from_normal, to_normal).map_err(|_| ResolveError::Unavailable)
}

/// Exact geometry in the sample coordinate system for one capture.
pub struct Face {
    pub support: Support,
    pub body: Body,
    pub index: usize,
}

pub struct Scene {
    pub revision: Revision,
    /// Same order as Motion::support, including unresolved entries.
    pub faces: Vec<Option<Face>>,
    pub attachment: Option<(NodeId, Triple)>,
    pub heading: Option<Heading>,
    pub span_mm: Option<f64>,
}

impl Scene {
    /// A ray identifies the nearest declared support before applying the
    /// persistent attachment. A point entry explicitly names its support.
    pub fn location(
        &self,
        motion: &solidcraft_ui_intent::manipulation::surface::Motion,
        sample: Sample,
        selected: Option<u16>,
    ) -> Result<solidcraft_ui_intent::manipulation::surface::Location, ResolveError> {
        use solidcraft_ui_intent::manipulation::surface::Location;
        if !motion.is_valid() || self.revision != motion.recipe.revision || !sample.is_finite() {
            return Err(ResolveError::InvalidOperation);
        }
        let index = match (selected, sample) {
            (Some(index), Sample::Point(_)) => index,
            (None, Sample::Ray { origin, direction }) => {
                let direction = cad_geom::affine::directed_unit(direction).ok_or(ResolveError::Unavailable)?;
                (0..=motion.transitions.len() as u16)
                    .filter_map(|index| {
                        let hit = self.evaluate(motion, index, sample, false).ok()?;
                        let distance = cad_geom::affine::distance_along(origin, direction, hit.point_mm);
                        distance.is_finite().then_some((index, distance))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(index, _)| index)
                    .ok_or(ResolveError::Unavailable)?
            }
            _ => return Err(ResolveError::InvalidOperation),
        };
        let point_mm = self.evaluate(motion, index, sample, true)?.point_mm;
        Ok(Location { support: index, point_mm })
    }
    /// Re-evaluate the exact sample at the owner boundary. When a tangent is
    /// supplied, carry it from the capture's starting point and normal.
    pub fn placement(
        &self,
        motion: &solidcraft_ui_intent::manipulation::surface::Motion,
        candidate: solidcraft_ui_intent::manipulation::surface::Location,
        tangent: Option<(Triple, Triple)>,
    ) -> Result<(Placement, Option<Triple>), ResolveError> {
        if !motion.is_valid() || !motion.accepts(candidate) {
            return Err(ResolveError::InvalidOperation);
        }
        let placement = self.evaluate(motion, candidate.support, Sample::Point(candidate.point_mm), true)?;
        let along = tangent
            .map(|(point, along)| {
                let from = self.evaluate(motion, 0, Sample::Point(point), true)?;
                transport(along, from.normal, placement.normal)
            })
            .transpose()?;
        Ok((placement, along))
    }

    fn evaluate(
        &self,
        motion: &solidcraft_ui_intent::manipulation::surface::Motion,
        index: u16,
        sample: Sample,
        attach: bool,
    ) -> Result<Placement, ResolveError> {
        let support = motion.support(index).ok_or(ResolveError::InvalidOperation)?;
        let face = self.faces.get(usize::from(index)).and_then(Option::as_ref).ok_or(ResolveError::Unavailable)?;
        let attachment = self.attachment.as_ref().map(|(id, point)| (id, *point));
        let evaluated = EvaluatedFace {
            revision: &self.revision,
            support: &face.support,
            body: &face.body,
            face: face.index,
            attachment: if attach { attachment } else { None },
        };
        let mut recipe = motion.recipe.clone();
        recipe.support = support.clone();
        if !attach {
            recipe.attachment = None;
        }
        resolve(&recipe, &evaluated, sample, self.heading, self.span_mm)
    }
}
