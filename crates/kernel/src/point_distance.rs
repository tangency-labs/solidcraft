//! Exact distances from points to a face, or to every face of a body: the kernel's closest-point
//! solve on the trimmed faces, never a mesh (Pattern on Face's attractors measure with it).

use solidcore_record::Vec3;

use crate::body::Body;
use crate::{KernelError, Result, guard};

/// Exact distances from points to a face, or to every face of a body, as the faces are trimmed:
/// the kernel's closest-point solve (`solidcore_ops::Body::face_distances`), never a mesh. Made
/// once for any number of points.
pub struct PointDistance<'a> {
    body: &'a Body,
    /// The face, or `None` for the whole body.
    face: Option<usize>,
}

/// How far past a body the closest-point solve of a whole body looks for its nearest face: far
/// past any model, so that every face is in reach.
const BODY_REACH: f64 = 1.0e12;

impl<'a> PointDistance<'a> {
    /// Distances to face `face` of `body`.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a mesh body or a face the body lacks.
    pub fn to_face(body: &'a Body, face: usize) -> Result<PointDistance<'a>> {
        body.require_brep("a distance to a face")?;
        if face >= body.record().faces.len() {
            return Err(KernelError::Invalid(format!("the body has no face {face}")));
        }
        Ok(PointDistance { body, face: Some(face) })
    }

    /// Distances to the whole of `body`: its nearest face.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a mesh body or a body with no faces.
    pub fn to_body(body: &'a Body) -> Result<PointDistance<'a>> {
        body.require_brep("a distance to a body")?;
        if body.record().faces.is_empty() {
            return Err(KernelError::Invalid("the body has no faces".into()));
        }
        Ok(PointDistance { body, face: None })
    }

    /// The distance from `at` to the nearest point of the face or body.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a point that is not finite; [`KernelError::Failed`] where the
    /// kernel cannot take the body or no distance could be measured.
    pub fn measure(&self, at: Vec3) -> Result<f64> {
        if !at.is_finite() {
            return Err(KernelError::Invalid("the point must be finite".into()));
        }
        let failed = || KernelError::Failed("no distance to the face could be found".into());
        guard("a distance to a face", || {
            let form = self.body.ops_body().ok_or_else(|| KernelError::Failed("a distance to a face: the kernel cannot take this body".into()))?;
            let (ops, order) = &*form;
            let p = [[at.x, at.y, at.z]];
            let found = match self.face {
                Some(f) => ops
                    .face_distances(order, f, &p)
                    .map_err(|e| KernelError::Failed(format!("a distance to a face: {e}")))?
                    .into_iter()
                    .flatten()
                    .next(),
                None => ops
                    .face_distances_within(order, &p, BODY_REACH)
                    .map_err(|e| KernelError::Failed(format!("a distance to a body: {e}")))?
                    .into_iter()
                    .filter_map(|row| row.first().copied().flatten())
                    .min_by(f64::total_cmp),
            };
            found.filter(|d| d.is_finite()).ok_or_else(failed)
        })
    }
}
