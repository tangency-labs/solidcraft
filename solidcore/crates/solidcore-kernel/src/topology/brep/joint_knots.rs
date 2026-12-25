//! (not upstream) The walls a swept spline profile leaves, with the knots at the profile's joints
//! repeated up to the degree: the same surfaces and curves at the same parameters, each written
//! as the Bezier pieces between its joints (tangency-labs/solidcraft#32052).
//!
//! A profile swept with its redundant joint knots removed has the simpler walls, and a blend
//! beside them starts its searches from other points than on the walls written in pieces. In very
//! tight places one of the two finds a blend that the other does not. [`repeat_joint_knots`]
//! writes the walls beside some edges in pieces, for a blend refused on them as they are.
//!
//! **The construction** is knot insertion (Piegl and Tiller, *The NURBS Book*, 2nd ed., §5.2 and
//! §5.3): convex combinations of the control points, so the surface moves by their rounding only.
//! An extrusion and a revolution have their generator refined and their net made again on it.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::loopuse::notify_ref;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId};

/// The knots to insert so that each interior one of `knots`, held as often as `mults` says, is
/// held `degree` times. Empty where each already is.
fn missing(knots: &[f64], mults: &[usize], degree: usize) -> Vec<f64> {
    let interior = knots.len().saturating_sub(2);
    knots
        .iter()
        .zip(mults)
        .skip(1)
        .take(interior)
        .flat_map(|(&t, &m)| std::iter::repeat_n(t, degree.saturating_sub(m)))
        .collect()
}

/// The knots to insert into `curve` for each joint to be held degree times: none where each is,
/// or it is no B-spline.
fn joints_of(curve: &Curve) -> Result<Vec<f64>> {
    let CurveKind::BSpline(spline) = curve.kind() else {
        return Ok(Vec::new());
    };
    let Some(degree) = spline
        .nurb
        .as_ref()
        .map(crate::nurbs::crv_basic::Curve::degree)
    else {
        return Ok(Vec::new());
    };
    let (knots, mults) = spline.knots(None)?;
    Ok(missing(&knots, &mults, degree))
}

/// `curve` with its joint knots repeated up to its degree; `None` where they already are, or it
/// is no B-spline.
fn curve_in_pieces(curve: &Curve) -> Result<Option<Curve>> {
    let new = joints_of(curve)?;
    let CurveKind::BSpline(spline) = curve.kind() else {
        return Ok(None);
    };
    if new.is_empty() {
        return Ok(None);
    }
    let mut pieces: BSplineCurve = spline.clone_exact();
    pieces.insert_knots(&new)?;
    Ok(Some(Curve::from(pieces)))
}

/// `surface` with the joint knots of its profile repeated up to the degree. `None` where they
/// already are, and for a surface that is not a profile's wall: an extrusion or a revolution of a
/// B-spline, or a B-spline surface with such knots in one direction only.
///
/// # Errors
/// Those of the knot insertion and of making an extrusion's or a revolution's net.
pub fn wall_in_pieces(k: &Kernel, surface: &Surface) -> Result<Option<Surface>> {
    match surface.kind() {
        SurfaceKind::BSpline(spline) => {
            let Some(net) = spline.gw_nurb() else {
                return Ok(None);
            };
            let (p, q) = net.degrees();
            let along = |param, degree| -> Result<Vec<f64>> {
                let (knots, mults) = spline.knots(param, None)?;
                Ok(missing(&knots, &mults, degree))
            };
            let (u, v) = (along(SurfParamType::U, p)?, along(SurfParamType::V, q)?);
            let (param, new) = match (u.is_empty(), v.is_empty()) {
                (false, true) => (SurfParamType::U, u),
                (true, false) => (SurfParamType::V, v),
                _ => return Ok(None),
            };
            let mut pieces = spline.clone_exact();
            pieces.insert_knots(param, &new)?;
            Ok(Some(Surface::new(SurfaceKind::BSpline(pieces))))
        }
        SurfaceKind::SurfOfExtrusion(swept) => {
            let Some(generator) = swept.gen_curve.as_ref() else {
                return Ok(None);
            };
            let Some(generator) = curve_in_pieces(generator)? else {
                return Ok(None);
            };
            let mut pieces = swept.clone();
            pieces.gen_curve = Some(generator);
            pieces.make_nurb(k)?;
            Ok(Some(Surface::new(SurfaceKind::SurfOfExtrusion(pieces))))
        }
        SurfaceKind::SurfOfRevolution(swept) => {
            let Some(generator) = swept.gen_curve.as_ref() else {
                return Ok(None);
            };
            let Some(generator) = curve_in_pieces(generator)? else {
                return Ok(None);
            };
            let mut pieces = swept.clone();
            pieces.gen_curve = Some(generator);
            pieces.make_nurb(k)?;
            Ok(Some(Surface::new(SurfaceKind::SurfOfRevolution(pieces))))
        }
        _ => Ok(None),
    }
}

/// Writes in pieces ([`wall_in_pieces`]) each wall that meets an end of one of `picked`, and the
/// curves of the edges of those walls: whether there was one. The body keeps its shape, and its
/// faces and edges their parameters, so everything else they hold stays right.
///
/// # Errors
/// Those of reading the body and of [`wall_in_pieces`].
pub fn repeat_joint_knots(k: &Kernel, b: &mut Brep, picked: &[EdgeId]) -> Result<bool> {
    let mut faces: Vec<FaceId> = Vec::new();
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            faces.extend(vertex::faces(b, v)?);
        }
    }
    faces.sort_unstable();
    faces.dedup();
    let mut walls: Vec<(FaceId, Surface)> = Vec::new();
    for f in faces {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        if let Some(pieces) = wall_in_pieces(k, surface)? {
            walls.push((f, pieces));
        }
    }
    let mut edges: Vec<EdgeId> = Vec::new();
    for (f, _) in &walls {
        edges.extend(crate::topology::topology_traverser::face_edges(b, *f)?);
    }
    edges.sort_unstable();
    edges.dedup();
    let found = !walls.is_empty();
    for (f, pieces) in walls {
        face::p1::set_surface_continued(k, b, f, notify_ref(EntityRef::Face(f)), pieces)?;
    }
    for e in edges {
        let Some(curve) = b.edge_mut(e)?.curve.as_mut() else {
            continue;
        };
        // in place, so the curve keeps its owner and the edge's tolerance
        let new = joints_of(curve)?;
        if let CurveKind::BSpline(spline) = curve.kind_mut() {
            spline.insert_knots(&new)?;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point2, Vec3};
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as Nurb1;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::surf_of_extrusion::SurfOfExtrusion;

    /// A cubic with a knot held once at 1 and one held twice at 2.
    fn profile() -> Curve {
        let points = [
            (0.0, 0.0),
            (1.0, 2.0),
            (2.0, -1.0),
            (3.0, 1.0),
            (4.0, 3.0),
            (5.0, 0.0),
            (6.0, 1.0),
        ]
        .map(|(x, y)| CPoint::new(x, y, 0.0, NOW))
        .to_vec();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0];
        let nurb = Nurb1::new(points, 3, knots).unwrap();
        Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
    }

    fn same_points(k: &Kernel, a: &Surface, b: &Surface) {
        for i in 0..=30 {
            for v in [0.0, 0.4, 1.0] {
                let at = Point2::new(f64::from(i) / 10.0, v);
                let gap = a
                    .evaluate_point(k, at)
                    .unwrap()
                    .distance(b.evaluate_point(k, at).unwrap());
                assert!(gap < 1e-13, "{at:?}: {gap}");
            }
        }
    }

    #[test]
    fn a_wall_in_pieces_is_the_same_wall_with_each_joint_held_degree_times() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 3.0, 1.0);
        let mut swept =
            SurfOfExtrusion::new(&k, profile(), Vec3::ZERO, Vec3::Z, domain, false).unwrap();
        swept.make_nurb(&k).unwrap();
        let net = swept.base.gw_nurb().unwrap().clone();
        let extrusion = Surface::new(SurfaceKind::SurfOfExtrusion(Box::new(swept)));
        let spline = Surface::new(SurfaceKind::BSpline(BSplineSurface::from_nurb(net, false)));
        for wall in [extrusion, spline] {
            let pieces = wall_in_pieces(&k, &wall).unwrap().expect("two joints");
            let base = match pieces.kind() {
                SurfaceKind::BSpline(s) => s,
                SurfaceKind::SurfOfExtrusion(s) => &s.base,
                _ => panic!("another kind"),
            };
            let (knots, mults) = base.knots(SurfParamType::U, None).unwrap();
            assert_eq!(knots, [0.0, 1.0, 2.0, 3.0]);
            assert_eq!(mults, [4, 3, 3, 4]);
            same_points(&k, &wall, &pieces);
            assert!(wall_in_pieces(&k, &pieces).unwrap().is_none());
        }
    }
}
