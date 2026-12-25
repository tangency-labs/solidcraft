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
use solidcraft_kernel::{KernelError, Result};

use crate::assembly::{Mat, apply_point, mat_inverse};
use crate::drawing::dimension::FlatFace;
use crate::{Model, ModelBody, ModelState};

/// How many parts a face is cut into each way.
pub const PARTS: usize = 3;

/// How many places are tried each way in a part, after its middle, to see whether the face reaches
/// it: the face's own place nearest each. So a rim far thinner than the gaps between them is found.
const TRIED: usize = 4;

/// How clear of the face's edges a place to measure is kept, as a share of the box's diagonal, where
/// the face is wide enough.
const CLEAR: f64 = 0.01;

/// How far off the face a place still is on it, in mm.
const TOLERANCE: f64 = 1e-6;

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
        let tried = |part: usize| parts.points_in(part, 1).chain(parts.points_in(part, TRIED)).map(move |at| (part, plane.to_world(at)));
        let tried: Vec<(usize, Vec3)> = (0..parts.count()).flat_map(tried).collect();
        let mut face = MeasuredFace { state, body, face: index, plane, to_body, parts, places: vec![None; parts.count()] };
        let closest = face.closest(tried.iter().map(|(_, at)| *at))?;
        // A place tried that is on the face itself comes before one beside it, which is on an edge.
        for beside in [false, true] {
            for ((part, _), found) in tried.iter().zip(&closest) {
                let Some((distance, on)) = *found else { return Err(unmeasured()) };
                if let Some(place @ None) = face.places.get_mut(*part)
                    && (beside || distance <= TOLERANCE)
                    && parts.well_inside(*part, plane.to_local(on))
                {
                    *place = Some(on);
                }
            }
        }
        if face.places.iter().all(Option::is_none) {
            return Err(KernelError::Invalid("no part of the face is wide enough to measure".into()));
        }
        face.clear_of_edges(CLEAR * bounds.diagonal())?;
        for place in face.places.iter_mut().flatten() {
            *place = apply_point(&frame, *place);
        }
        Ok(face)
    }

    /// Moves the places, still in the body's frame, up to `reach` from the face's edges, where they
    /// stay in their part.
    fn clear_of_edges(&mut self, reach: f64) -> Result<()> {
        let b = self.state.bodies.get(self.body).ok_or_else(unmeasured)?;
        for (part, place) in self.places.iter_mut().enumerate() {
            if let Some(on) = place
                && let Some(clear) = b.body.face_point_clear_of_edges(self.face, *on, reach)?
                && self.parts.well_inside(part, self.plane.to_local(clear))
            {
                *on = clear;
            }
        }
        Ok(())
    }

    /// A place on the face in each of its parts, in the design's frame; `None` for a part it
    /// doesn't reach.
    #[must_use]
    pub fn places(&self) -> &[Option<Vec3>] {
        &self.places
    }

    /// How far each of `points`, in the design's frame, is from the face as it is trimmed, and which
    /// part of the face it is nearest to; `None` for one the kernel can't measure.
    ///
    /// # Errors
    /// The kernel's refusal, or that it was stopped.
    pub fn nearest(&self, points: &[Vec3]) -> Result<Vec<Option<(f64, usize)>>> {
        let found = self.closest(points.iter().map(|&p| apply_point(&self.to_body, p)))?;
        Ok(found.into_iter().map(|f| f.map(|(distance, on)| (distance, self.parts.part_at(self.plane.to_local(on))))).collect())
    }

    /// The face's distance from each of `points`, and its place nearest it, in the body's frame.
    fn closest(&self, points: impl Iterator<Item = Vec3>) -> Result<Vec<Option<(f64, Vec3)>>> {
        let b = self.state.bodies.get(self.body).ok_or_else(unmeasured)?;
        let points: Vec<[f64; 3]> = points.map(Into::into).collect();
        let found = b.body.closest_to_points(&[self.face], &points)?;
        if found.len() != points.len() {
            return Err(unmeasured());
        }
        Ok(found.into_iter().map(|f| f.filter(|f| f.distance.is_finite()).map(|f| (f.distance, f.to.into()))).collect())
    }
}

fn unmeasured() -> KernelError {
    KernelError::Failed("the kernel gave no exact distance to the face".into())
}

/// The box around face `index` of `b` in its `plane`, from its exact outline.
fn bounds(b: &ModelBody, index: usize, plane: &Plane) -> Result<Aabb2> {
    let alone = solidcraft_kernel::copy_faces(&b.body, &[b.body.point_inside_face(index)?])?;
    let along = |axis: Vec3| solidcraft_kernel::levels_along_direction(&alone, plane.origin, axis);
    let ([left, right], [low, high]) = (along(plane.x)?, along(plane.y)?);
    Ok([[left, low], [right, high]].into_iter().map(|[x, y]| cad_values::Vec2::new(x, y)).collect())
}
