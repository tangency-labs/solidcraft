//! Points measured on a flat face of the model (#36630): how far each is from the face, and which
//! parts of the face have one. A few points in one corner say nothing about the rest of it.
//!
//! The face is cut into [`PARTS`] by [`PARTS`] equal parts of the box around it in its own plane,
//! so a placed copy is cut as the part itself is. A part the face doesn't reach, in a hole or
//! outside its outline, needs no point.

use std::sync::Arc;

use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::{Aabb2, box_parts::BoxParts};
use cad_values::{Plane, Vec3};
use solidcraft_kernel::{KernelError, Members, Result};

use crate::assembly::{Mat, apply_point, mat_inverse};
use crate::drawing::dimension::FlatFace;
use crate::{Model, ModelBody, ModelState};

/// How many parts a face is cut into each way.
pub const PARTS: usize = 3;

/// How many places are tried each way in a part, to see whether the face reaches it.
const TRIED: usize = 8;

/// A flat face to compare measured points with.
pub struct MeasuredFace {
    state: Arc<ModelState>,
    body: usize,
    face: usize,
    /// Its plane in the body's frame.
    plane: Plane,
    /// From the design's frame to the body's.
    to_body: Mat,
    parts: BoxParts,
    /// A place on the face in each part it reaches, in the design's frame.
    places: Vec<Option<Vec3>>,
}

impl MeasuredFace {
    /// `face`, found on `model` ([`crate::Document::flat_face`]), ready for points.
    ///
    /// # Errors
    /// The kernel's refusal, or a face that is no longer there.
    pub fn new(model: &Model, face: &FlatFace) -> Result<MeasuredFace> {
        let state = model.state();
        let (body, _, index) = face.part;
        let (plane, frame) = face.own;
        let found = state.bodies.get(body).ok_or_else(|| KernelError::Invalid("its body no longer exists".into()))?;
        let to_body = mat_inverse(&frame).ok_or_else(|| KernelError::Invalid("its occurrence flattens it".into()))?;
        let bounds = bounds(found, index, &plane)?;
        let parts = BoxParts::new(bounds, PARTS).ok_or_else(|| KernelError::Invalid("the face has no area".into()))?;
        let mut places = Vec::with_capacity(parts.count());
        for part in 0..parts.count() {
            let mut place = None;
            for at in parts.points_in(part, TRIED) {
                if let Some(on) = found.body.point_lies_on_face(index, plane.to_world(at), found.body.tolerance())? {
                    place = Some(apply_point(&frame, on));
                    break;
                }
            }
            places.push(place);
        }
        Ok(MeasuredFace { state, body, face: index, plane, to_body, parts, places })
    }

    /// A place on the face in each of its parts, in the design's frame; `None` for a part it
    /// doesn't reach.
    #[must_use]
    pub fn places(&self) -> &[Option<Vec3>] {
        &self.places
    }

    /// How far `point`, in the design's frame, is from the face as it is trimmed, and which part of
    /// the face it is nearest to.
    ///
    /// # Errors
    /// The kernel's refusal, or no exact answer.
    pub fn nearest(&self, point: Vec3) -> Result<(f64, usize)> {
        let unmeasured = || KernelError::Failed("the kernel gave no exact distance to the face".into());
        let b = self.state.bodies.get(self.body).ok_or_else(unmeasured)?;
        let nearest = solidcraft_kernel::point_closest(apply_point(&self.to_body, point), &b.body, Members::Faces(&[self.face]))?;
        let nearest = nearest.filter(|n| n.exact && n.distance.is_finite()).ok_or_else(unmeasured)?;
        Ok((nearest.distance, self.parts.part_at(self.plane.to_local(nearest.to))))
    }
}

/// The box around face `index` of `b` in its `plane`, from its exact outline.
fn bounds(b: &ModelBody, index: usize, plane: &Plane) -> Result<Aabb2> {
    let alone = solidcraft_kernel::copy_faces(&b.body, &[b.body.point_inside_face(index)?])?;
    let along = |axis: Vec3| solidcraft_kernel::levels_along_direction(&alone, plane.origin, axis);
    let ([left, right], [low, high]) = (along(plane.x)?, along(plane.y)?);
    Ok([[left, low], [right, high]].into_iter().map(|[x, y]| cad_values::Vec2::new(x, y)).collect())
}
