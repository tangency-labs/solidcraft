//! The router's points and picks ([`solidcraft_kernel_api::Points`]), as
//! `solidcraft_kernel::points`: distances and centroids of points, a polyline's closest point,
//! stored picks checked against their face or edge, and flush contacts between bodies.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Points;
use solidcraft_kernel_api::record::{Plane, Vec3};

pub use solidcraft_kernel_api::points::{
    ClassifiedPoint, Distance, EdgeEnd, PointLocation, PointNormalFace, PointSetSummary, PointsRefused, UnitNormal,
};

use crate::Body;
#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The distance from `a` to `b`, with its proved rounding bound.
pub fn point_distance(a: [f64; 3], b: [f64; 3]) -> Result<Distance, PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.point_distance(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// The centre of the tight 3D box around the finite input points.
pub fn point_bounds_center(points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.point_bounds_center(points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The least-squares plane through `points` within `tolerance`: a point on it and its unit
/// normal, `None` for a set that is a point or a line.
pub fn best_fit_plane(points: &[[f64; 3]], tolerance: f64) -> Result<Option<([f64; 3], [f64; 3])>, PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.best_fit_plane(points, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// The finite point where the line meets a plane.
pub fn line_plane_point(plane: &Plane, origin: Vec3, direction: Vec3) -> Option<Vec3> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.line_plane_point(plane, origin, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Approximate a polyline within the given tolerance and merge points closer than `min_step`.
pub fn simplify_polyline(points: &[Vec3], tolerance: f64, min_step: f64) -> Vec<Vec3> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.simplify_polyline(points, tolerance, min_step),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("points::simplify_polyline", Vec::new()),
    }
}

/// Whether `a` and `b` meet: their rounded distance is not more than `tol`.
pub fn points_meet(a: [f64; 3], b: [f64; 3], tol: f64) -> Result<bool, PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.points_meet(a, b, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// The vector from `from` to `to`.
pub fn point_displacement(from: [f64; 2], to: [f64; 2]) -> Result<[f64; 2], PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.point_displacement(from, to),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// The centroid and mean radial distance of a non-empty planar point set.
pub fn centroid_and_mean_radius(points: &[[f64; 2]]) -> Result<PointSetSummary, PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.centroid_and_mean_radius(points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// The distance from `point` to the polyline through `points`, and its closest point; `None`
/// for a polyline of no points.
pub fn polyline_2d_closest_point(point: [f64; 2], points: &[[f64; 2]]) -> Result<Option<(f64, [f64; 2])>, PointsRefused> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.polyline_2d_closest_point(point, points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// A point of the trace within the axis's linearly varying radius.
pub fn segment_band_contact(trace: [[f64; 2]; 2], axis: [[f64; 2]; 2], radii: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.segment_band_contact(trace, axis, radii),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether `point` still lies on face `face` of `body`, on its surface and within its trims,
/// to a thousandth of the body's box diagonal: a stored face pick still names that face. A mesh
/// body has no exact faces: `false`. A body another kernel holds is answered by that kernel (its
/// point on the face, within the same allowance of the box it gives); its record is read
/// (counted) only when that kernel gives no answer.
#[track_caller]
pub fn stored_face(body: &Body, face: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
    if body.is_mesh() {
        return Ok(false);
    }
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match body.held_stored_face(face, point) {
            Some(held) => held.map_err(|e| PointsRefused(e.to_string())),
            None => Solidcore.stored_face(body.record(), face, point),
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// Whether `point` still lies on edge `edge` of `body`, its closest-point distance within a
/// thousandth of the body's box diagonal: a stored edge pick still names that edge. A mesh body
/// has no exact edges: `false`. A body another kernel holds is answered by that kernel (the
/// distance to the edge's closest point, within the same allowance of the box it gives); its
/// record is read (counted) only when that kernel gives no answer.
#[track_caller]
pub fn stored_edge(body: &Body, edge: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
    if body.is_mesh() {
        return Ok(false);
    }
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match body.held_stored_edge(edge, point) {
            Some(held) => held.map_err(|e| PointsRefused(e.to_string())),
            None => Solidcore.stored_edge(body.record(), edge, point),
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// What `point`, picked for the end of an extrusion along `direction`, stands for when it lies
/// within `tolerance` of an edge of `body`: the one face that can end the extrusion, several
/// that do not meet smoothly, or no edge pick. Ask the kernel holding the body first and
/// read the record only when it gives no answer. A mesh has no exact edge pick.
///
/// # Errors
/// The kernel's refusal, in its words: a coordinate not finite, a direction of no length, a
/// tolerance not positive, a record it cannot read.
#[track_caller]
pub fn edge_end(body: &Body, point: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<EdgeEnd, PointsRefused> {
    if body.is_mesh() {
        return Ok(EdgeEnd::NotEdge);
    }
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match body.held_edge_end(point, direction, tolerance) {
            Some(held) => held.map_err(|e| PointsRefused(e.to_string())),
            None => Solidcore.edge_end(body.record(), point, direction, tolerance),
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PointsRefused(NO_KERNEL.into())),
    }
}

/// Centroids of `tool`'s planar faces that lie back to back on a planar face of `target`; `None`
/// where either record doesn't convert or the kernel fails, and in the stub build, which has no
/// kernel to find them.
pub fn flush_contact_points(target: &Body, tool: &Body) -> Option<Vec<[f64; 3]>> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.flush_contact_points(target.record(), tool.record()),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (target, tool);
            unanswered("points::flush_contact_points", None)
        }
    }
}

/// Whether `a` and `b` touch along a tangent generator line on analytic faces (parallel cylinders,
/// or a cylinder and a plane) within `tol`; `None` where either record doesn't convert or the
/// kernel fails, and in the stub build.
pub fn bodies_touch_along_line(a: &Body, b: &Body, tol: f64) -> Option<bool> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.bodies_touch_along_line(a.record(), b.record(), tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (a, b, tol);
            unanswered("points::bodies_touch_along_line", None)
        }
    }
}

/// `direction` made unit, however short it is: only a direction that is exactly zero or not finite
/// has none.
#[must_use]
pub fn unit_direction(direction: [f64; 3]) -> Option<[f64; 3]> {
    match which(OpKind::Points) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.unit_direction(direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether two directions point the same way: their unit vectors have a dot product of at least
/// 1 - 1e-8 (about 0.008 degrees, the tolerance a drill axis is called parallel to a wall by).
/// A zero or non-finite direction has no way, so it is never the same as another.
#[must_use]
pub fn same_direction(a: [f64; 3], b: [f64; 3]) -> bool {
    match (unit_direction(a), unit_direction(b)) {
        (Some(a), Some(b)) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2] >= 1.0 - 1e-8,
        _ => false,
    }
}

// The stub build has no kernel to make a direction unit, so none is the same as another.
#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    #[test]
    fn an_edge_pick_numbers_the_held_face_and_only_reads_a_record_for_no_answer() {
        use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldBody, HeldFace, HeldRegion, HeldShell, HeldTopology};

        #[derive(Debug)]
        struct Pick {
            answer: Option<Result<EdgeEnd, BackendError>>,
            with_topology: bool,
        }
        impl HeldBody for Pick {
            fn backend(&self) -> BackendId {
                BackendId("edge pick")
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn export(&self) -> Result<Exported, BackendError> {
                let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
                Ok(Exported { record: body.record().clone(), history: None })
            }
            fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
                if !self.with_topology {
                    return None;
                }
                let shell = HeldShell::Faces { faces: vec![(80, true), (20, true)], wires: vec![] };
                Some(Ok(HeldTopology {
                    regions: vec![HeldRegion { shells: vec![shell], void: false }],
                    faces: vec![HeldFace { id: 20, loops: vec![] }, HeldFace { id: 80, loops: vec![] }],
                    edges: vec![],
                }))
            }
            fn edge_end(&self, point: [f64; 3], direction: [f64; 3], tolerance: f64) -> Option<Result<EdgeEnd, BackendError>> {
                assert_eq!((point, direction, tolerance), ([5.0, 0.0, 10.0], [0.0, 0.0, 2.0], 0.001));
                self.answer.clone()
            }
        }

        let ask = |body: &Body| edge_end(body, [5.0, 0.0, 10.0], [0.0, 0.0, 2.0], 0.001);
        for (answer, expected) in [
            (Ok(EdgeEnd::Face(20)), Some(EdgeEnd::Face(1))),
            (Ok(EdgeEnd::Both), Some(EdgeEnd::Both)),
            (Ok(EdgeEnd::NotEdge), Some(EdgeEnd::NotEdge)),
            (Ok(EdgeEnd::Face(1)), None), // a valid index, but no such id
            (Err(BackendError::Unsupported("no pick".into())), None),
        ] {
            let body = Body::held(std::sync::Arc::new(Pick { answer: Some(answer), with_topology: true }));
            assert_eq!(ask(&body).ok(), expected);
            assert_eq!(body.held_record_reads(), Some((false, 0)));
        }
        let body = Body::held(std::sync::Arc::new(Pick { answer: Some(Ok(EdgeEnd::Face(1))), with_topology: false }));
        assert_eq!(ask(&body), Ok(EdgeEnd::Face(1)));
        assert_eq!(body.held_record_reads(), Some((false, 0)));
        let body = Body::held(std::sync::Arc::new(Pick { answer: None, with_topology: false }));
        assert!(matches!(ask(&body), Ok(EdgeEnd::Face(_))));
        assert_eq!(body.held_record_reads(), Some((true, 1)));
    }

    /// Two directions are the same when they point one way, whatever their length: [0, 0, 5] and
    /// [0, 0, 1] are, [0, 0, 1] and [0.3, 0, 1] (16.7 degrees apart) or [0, 0, -1] are not.
    #[test]
    fn same_direction_ignores_length_and_nothing_else() {
        assert!(same_direction([0.0, 0.0, 5.0], [0.0, 0.0, 1.0]));
        assert!(!same_direction([0.0, 0.0, 1.0], [0.3, 0.0, 1.0]));
        assert!(!same_direction([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]));
        assert!(!same_direction([0.0; 3], [0.0; 3]));
    }

    /// A stored face or edge pick on a body a kernel outside the tree holds is checked by that
    /// kernel, within the allowance solidcore gives a pick on its own record (a thousandth of the
    /// box diagonal, here 0.0374): on, near and off a face, an edge and a corner, and just past a
    /// face's side (the face no longer keeps it, the edge does), as many faces and edges keep the
    /// pick as on solidcore's box of the same corners, and the probe is never asked for a record.
    #[test]
    fn a_stored_pick_on_a_probe_box_is_checked_by_its_kernel() {
        use solidcraft_kernel_probe::ProbeBox;
        let (lo, hi) = ([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
        let held = Body::held(std::sync::Arc::new(ProbeBox::new(lo, hi).unwrap()));
        let solid = crate::box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        let kept = |b: &Body, p: [f64; 3]| {
            let faces = (0..6).filter(|&f| stored_face(b, f, p).unwrap()).count();
            let edges = (0..12).filter(|&e| stored_edge(b, e, p).unwrap()).count();
            (faces, edges)
        };
        let cases = [
            ([5.0, 10.0, 30.0], (1, 0)),
            ([5.0, 10.0, 30.03], (1, 0)),
            ([5.0, 10.0, 30.05], (0, 0)),
            ([0.0, 0.0, 15.0], (2, 1)),
            ([0.02, 0.02, 15.0], (2, 1)),
            ([0.0, 0.0, 0.0], (3, 3)),
            // Off the top face's side by 0.02: the side face and the edge keep it, the top does not.
            ([-0.02, 10.0, 30.0], (1, 1)),
            ([5.0, -0.03, 30.0], (1, 1)),
            ([5.0, 10.0, 15.0], (0, 0)),
        ];
        for (p, want) in cases {
            assert_eq!(kept(&held, p), want, "the probe's answer at {p:?}");
            assert_eq!(kept(&solid, p), want, "solidcore's answer at {p:?}");
        }
        assert!(stored_face(&held, 6, [5.0, 10.0, 30.0]).is_err(), "a face past the body's is refused");
        assert!(stored_edge(&held, 0, [f64::NAN, 0.0, 0.0]).is_err(), "a point that is not finite is refused");
        let probe = held.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "the router asked the probe for a record");
    }
}
