//! Points of one B-rep's boundary that tell whether any of it lies on a side of another
//! ([`boundary_points`]): the middle of every piece its edges are cut into by the other's faces
//! and edges, and points spread over its faces.
//!
//! A piece of an edge between two meetings with the other's boundary lies on one side of it, so
//! its middle speaks for all of it, however short it is and wherever along the edge it lies. Two
//! boundaries that cross without an edge of either crossing a face of the other cross in closed
//! curves inside faces (the cap of a ball through a flat face): only the points on the faces look
//! for those, and a cap that falls between them is not seen.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Point3;
use crate::intersect::api_intersectors::{curve_contacts, curve_face_contacts};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::knots::Side;
use crate::query::face::calculate_bounding_box;
use crate::query::face::p1::point_inside_face;
use crate::topology::{Brep, EdgeId, FaceId};

/// The pieces an edge is cut into at least, for a meeting the solve does not report.
const EDGE_PIECES: u32 = 8;

/// The points along each parameter direction of a face.
const FACE_POINTS: u32 = 9;

/// The points along each parameter direction of a face for [`face_grid_points`].
const GRID_POINTS: u32 = 16;

/// Points of `b`'s boundary: the middle of each piece its edges are cut into by the faces and the
/// edges of `against` and by [`EDGE_PIECES`] equal steps, and those of a [`FACE_POINTS`] square grid
/// over each face's domain that lie inside the face. An edge meets a face or an edge within
/// `tolerance`: one that passes over the rim of a face by less is cut there, by the rim's edge.
/// Both are read through clones that share their surface caches, and left as they are.
///
/// # Errors
///
/// Those of the edge and face solves, the evaluations and the face boxes: a caller that needs
/// every point has none to go by.
pub fn boundary_points(
    k: &Kernel,
    b: &Brep,
    against: &Brep,
    tolerance: f64,
) -> Result<Vec<Point3>> {
    let mut b = b.clone_sharing_surface_caches();
    let mut against = against.clone_sharing_surface_caches();
    let mut walls: Vec<(FaceId, Extent3d)> = Vec::new();
    for f in against.face_list().to_vec() {
        walls.push((f, calculate_bounding_box(k, &mut against, f, false)?));
    }
    let mut rims = Vec::new();
    for e in against.edge_list().to_vec() {
        if let Some(curve) = against.edge(e)?.curve.as_ref() {
            let curve = curve.copy(k)?;
            let interval = against.edge(e)?.interval;
            let near = edge_box(k, &against, e)?;
            rims.push((curve, interval, near));
        }
    }
    let mut points = Vec::new();
    for e in b.edge_list().to_vec() {
        k.check_cancelled("query::boundary_points")?;
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        let interval = edge.interval;
        let curve = curve.copy(k)?;
        let near = edge_box(k, &b, e)?;
        let mut cuts: Vec<f64> = (0..=EDGE_PIECES)
            .map(|i| interval.evaluate(f64::from(i) / f64::from(EDGE_PIECES)))
            .collect();
        for (f, wall) in &walls {
            if near.are_disjoint(wall, tolerance) {
                continue;
            }
            for c in curve_face_contacts(k, &curve, &mut against, *f, tolerance)? {
                cuts.extend(c.t);
            }
        }
        for (rim, along, near_rim) in &rims {
            if near.are_disjoint(near_rim, tolerance) {
                continue;
            }
            let met = curve_contacts(k, &curve, &interval, rim, along, tolerance)?;
            cuts.extend(met.points.iter().map(|&(t, _)| t));
            for [(a, _), (z, _)] in met.stretches {
                cuts.extend([a, z]);
            }
        }
        cuts.retain(|t| (interval.min()..=interval.max()).contains(t));
        cuts.sort_by(f64::total_cmp);
        for (a, z) in cuts.iter().zip(cuts.iter().skip(1)) {
            points.push(curve.evaluate_point(k, 0.5 * (a + z))?);
        }
    }
    for f in b.face_list().to_vec() {
        k.check_cancelled("query::boundary_points")?;
        let face = b.face(f)?;
        let Some(surface) = face.surface.as_ref() else {
            continue;
        };
        let (min, max) = (face.uv_domain.min, face.uv_domain.max);
        let surface = surface.clone_for_evaluation()?;
        for i in 0..FACE_POINTS {
            for j in 0..FACE_POINTS {
                let at = |n: u32| (f64::from(n) + 0.5) / f64::from(FACE_POINTS);
                let uv = Point2::new(
                    min.x + (max.x - min.x) * at(i),
                    min.y + (max.y - min.y) * at(j),
                );
                let p = surface.evaluate_point(k, uv)?;
                if point_inside_face(k, &mut b, f, p, tolerance)? {
                    points.push(p);
                }
            }
        }
    }
    Ok(points)
}

/// The box of edge `e`; the empty one for an edge without curve.
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Extent3d> {
    let request = BoundingBoxRequest {
        normal: true,
        ..BoundingBoxRequest::default()
    };
    let boxes = crate::query::edge::calculate_bounding_box(k, b, e, request, false)?;
    Ok(boxes.normal.unwrap_or_default())
}

/// A point of a face's surface ([`face_grid_points`]).
#[derive(Clone, Copy, Debug)]
pub struct FaceGridPoint {
    /// Where it lies.
    pub at: Point3,
    face: FaceId,
    uv: Point2,
}

impl FaceGridPoint {
    /// The two points `by` off the surface here, along its normal and against it. `b` is the body
    /// the point was made for.
    ///
    /// # Errors
    ///
    /// Those of the reads and of the normal, which a pole has none of.
    pub fn beside(&self, k: &Kernel, b: &Brep, by: f64) -> Result<Option<[Point3; 2]>> {
        let Some(surface) = b.face(self.face)?.surface.as_ref() else {
            return Ok(None);
        };
        let surface = surface.clone_for_evaluation()?;
        let normal = surface.evaluate_normal(k, self.uv, Side::Left, Side::Left)?;
        Ok(Some([self.at + normal * by, self.at - normal * by]))
    }
}

/// The points of a [`GRID_POINTS`] square grid over the domain of each face of `b` that lie in the
/// box `within`. They are points of the face's surface, which may lie past the face's edges.
///
/// # Errors
///
/// Those of the reads and the evaluations, and a cancelled call.
pub fn face_grid_points(k: &Kernel, b: &Brep, within: &Extent3d) -> Result<Vec<FaceGridPoint>> {
    let mut points = Vec::new();
    for &f in b.face_list() {
        k.check_cancelled("query::face_grid_points")?;
        let face = b.face(f)?;
        let Some(surface) = face.surface.as_ref() else {
            continue;
        };
        let surface = surface.clone_for_evaluation()?;
        let (min, max) = (face.uv_domain.min, face.uv_domain.max);
        let step = |n: u32| (f64::from(n) + 0.5) / f64::from(GRID_POINTS);
        for i in 0..GRID_POINTS {
            for j in 0..GRID_POINTS {
                let uv = Point2::new(
                    min.x + (max.x - min.x) * step(i),
                    min.y + (max.y - min.y) * step(j),
                );
                let at = surface.evaluate_point(k, uv)?;
                if within.contains_point(at, 0.0) {
                    points.push(FaceGridPoint { at, face: f, uv });
                }
            }
        }
    }
    Ok(points)
}
