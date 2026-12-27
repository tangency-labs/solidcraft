//! Not upstream (#25732): an inset shell refused by name where a feature standing on a face it
//! opens overhangs a face tangent to that open face.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`overhang_on_opening`] | none |
//!
//! **The shape.** An open face O on a plane, a face N tangent to it along their edge (a round
//! on a top's edge), and a feature standing on O that crosses that edge onto N: a boss or pad
//! based on O's plane. Past the edge N falls away from O's plane, so the feature's underside
//! there is a face P on O's plane, facing away from O, which meets N at a cusp (their normals
//! opposite along their edge). P, O and N meet at the points where the feature's foot crosses
//! the tangent edge.
//!
//! **An overhang within the tolerance.** Where the feature crosses the tangent edge by so little
//! that N stays on O's plane within the tolerance beneath it (a crossing of 0.01 on a round of
//! radius 4 falls away by 0.01^2 / 8), the feature's foot rests on N and P has no width: the
//! feature's side S, standing on O, shares an edge with N that lies on O's plane. S, O and N meet
//! where the foot crosses the tangent edge. The feature then rests on N along that edge, a
//! curve, as it would along P's edge with N, so it is refused the same way. A feature touching
//! the tangent edge at a point has no such edge and is built, and so is a face beside O on its
//! plane (O's face split in two), which leaves O's plane nowhere.
//!
//! **Why it is refused.** The inset shell takes the cavity up to O's plane wherever the walls
//! leave room, under a feature standing on O as well: a feature wholly on O is left a lump of
//! its own above the opening. One that crosses onto N then touches the walls only along the
//! curve where P meets N. That is not a manifold solid, so this construction does not build it.
//! Another construction, carrying the wall on under the feature, could build it as one body.
//!
//! **How it is decided.** From the input's topology and its faces' normals at the points
//! where P, O and N (or S, O and N) meet, N's vertices off O's plane, and the hull points of
//! the edge S shares with N (or its certified box's corners), which bound its distance from
//! O's plane, before anything is offset.
//!
//! Deviations: none (no upstream counterpart). No recursion; the search is bounded by the open
//! faces' vertices and the faces at each.

use crate::error::Result;
use crate::geom::tol::ANG_TOL_DEG;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::gamma;
use crate::query::api_queries::{edge_inward, face_normal_at_vertex};
use crate::surface::surface::p2::SurfaceKind;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{vertex, Brep, EdgeId, FaceId, VertexId};
use solidcore_kernel::sort::SliceSort as _;

/// The plane face `f` of `b` lies on, by a point and its unit normal facing out of the body;
/// `None` for a face on any other surface.
fn outward_plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let (point, normal, _) = plane.is_planar();
    let Ok(normal) = normal.unitize() else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let out = match eu::faceuse_orientation(b, fu)? {
        OrientType::Same => normal,
        _ => normal * -1.0,
    };
    Ok(Some((point, out)))
}

/// The unit normal of face `f` of `b` at its vertex `v`, facing out of the body; `None` for a
/// face without its outer face use.
fn outward_normal_at(k: &Kernel, b: &mut Brep, f: FaceId, v: VertexId) -> Result<Option<Vec3>> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    Ok(Some(face_normal_at_vertex(k, b, v, f, fu)?.value))
}

/// The edges faces `a` and `b` of `brep` share.
fn shared_edges(brep: &Brep, a: FaceId, b: FaceId) -> Result<Vec<EdgeId>> {
    let mut shared = Vec::new();
    for e in face4::edges(brep, a, None, false, None)? {
        if edge::faces(brep, e, None)?.contains(&b) {
            shared.push(e);
        }
    }
    Ok(shared)
}

/// Whether faces `a` and `b` of `brep` share an edge.
fn share_an_edge(brep: &Brep, a: FaceId, b: FaceId) -> Result<bool> {
    Ok(!shared_edges(brep, a, b)?.is_empty())
}

/// Whether edge `e` of `b` lies on the plane through `on` of unit normal `n`, within `tol` or
/// the edge's own tolerance, the larger. A point's distance from the plane is linear in the
/// point, so the points whose convex hull holds the edge bound it: the piece's hull points
/// (a line's ends, a B-spline's or conic's control points over the edge's interval) where the
/// curve has them, which follow the plane at any angle; else the corners of the curve's
/// certified box. `false` for an edge without a curve or with neither.
fn edge_on_plane(k: &Kernel, b: &Brep, e: EdgeId, on: Point3, n: Vec3, tol: f64) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    let interval = edge::interval(b, e)?;
    let tol = tol.max(edge::tolerance(b, e)?);
    if let Some(points) = curve.piece_hull_points(&interval) {
        return Ok(!points.is_empty() && points_on_plane(&points, on, n, tol));
    }
    let Some(bounds) = curve.certified_bounding_box(k, &interval)? else {
        return Ok(false);
    };
    let (lo, hi) = (bounds.min(), bounds.max());
    let corners: Vec<(Point3, f64)> = (0..8_u8)
        .map(|corner| {
            let c = Point3::new(
                if corner & 1 == 0 { lo.x } else { hi.x },
                if corner & 2 == 0 { lo.y } else { hi.y },
                if corner & 4 == 0 { lo.z } else { hi.z },
            );
            (c, 0.0)
        })
        .collect();
    Ok(points_on_plane(&corners, on, n, tol))
}

/// Whether every point of `points`, each with the error bound of its coordinates, is within
/// `tol` of the plane through `on` of unit normal `n`: its distance, plus the point's error
/// along `n`, plus the rounding of the distance (a difference and a three-term dot product,
/// gamma(4) of the terms' magnitudes). A NaN is off the plane.
fn points_on_plane(points: &[(Point3, f64)], on: Point3, n: Vec3, tol: f64) -> bool {
    let reach = n.x.abs() + n.y.abs() + n.z.abs();
    points.iter().all(|&(p, err)| {
        let d = p - on;
        let rounding =
            gamma(4) * (d.x.abs() * n.x.abs() + d.y.abs() * n.y.abs() + d.z.abs() * n.z.abs());
        d.dot(n).abs() + err * reach + rounding <= tol
    })
}

/// Whether face `f` of `b` has a vertex off the plane through `on` of unit normal `n` by more
/// than `tol`: a face that leaves the plane, not a piece of it.
fn leaves_plane(b: &Brep, f: FaceId, on: Point3, n: Vec3, tol: f64) -> Result<bool> {
    for v in face4::vertices(b, f, None, false, None)? {
        if (b.vertex(v)?.point - on).dot(n).abs() > tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The first point of `b` where a feature standing on one of the `open` faces overhangs a face
/// tangent to it (see the module notes): a vertex of an open face O on a plane where a face P
/// on O's plane facing away from it meets a face N, beside P, whose normal there is O's; or,
/// overhanging within the tolerance, where a face S beside O, not tangent to it there, meets
/// such a face N, one that leaves O's plane, along an edge on O's plane from which S rises on
/// O's outward side (`edge_inward` along O's outward normal, distinguishing a boss standing on O
/// from a notch cut below it). `None` where there is none.
///
/// # Errors
///
/// Those of the topology queries and the normals.
pub(super) fn overhang_on_opening(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
) -> Result<Option<Point3>> {
    let parallel = det::cos(ANG_TOL_DEG.to_radians());
    for &o in open {
        let Some((on_o, out_o)) = outward_plane(b, o)? else {
            continue;
        };
        let tol = b.tolerance();
        for v in face4::vertices(b, o, None, false, None)? {
            let mut at = vertex::faces(b, v)?;
            at.sort_erased();
            at.dedup();
            for &p in &at {
                if p == o || open.contains(&p) {
                    continue;
                }
                let Some((on_p, out_p)) = outward_plane(b, p)? else {
                    continue;
                };
                // P on O's plane, facing away from it
                if out_p.dot(out_o) > -1.0 + EFF_ZERO_SQRT || (on_p - on_o).dot(out_o).abs() > tol {
                    continue;
                }
                for &n in &at {
                    if n == o || n == p || open.contains(&n) || !share_an_edge(b, p, n)? {
                        continue;
                    }
                    let Some(out_n) = outward_normal_at(k, b, n, v)? else {
                        continue;
                    };
                    if out_n.dot(out_o) >= parallel {
                        return Ok(Some(b.vertex(v)?.point));
                    }
                }
            }
            // overhanging within the tolerance: S standing on O, its foot on N along an edge on
            // O's plane
            // (a point or normal that cannot be evaluated, such as on a blend whose definition is
            // not enclosed, is not taken as this shape: the shell goes on as without this check)
            for &s in &at {
                if s == o || open.contains(&s) || !share_an_edge(b, s, o)? {
                    continue;
                }
                for &n in &at {
                    // N leaves O's plane: a face split from O on its plane is no round
                    if n == o
                        || n == s
                        || open.contains(&n)
                        || !leaves_plane(b, n, on_o, out_o, tol)?
                    {
                        continue;
                    }
                    let mut foot_on_plane = false;
                    for e in shared_edges(b, s, n)? {
                        if matches!(edge_on_plane(k, b, e, on_o, out_o, tol), Ok(true))
                            && matches!(edge_inward(k, b, e, s), Ok(in_s) if in_s.dot(out_o) > 0.0)
                        {
                            foot_on_plane = true;
                            break;
                        }
                    }
                    if !foot_on_plane {
                        continue;
                    }
                    // N tangent to O there, and S standing on O at an angle: a face tangent to
                    // O there (a round of O's own edge, a blended corner's patch) is no feature
                    // standing on it
                    let (Ok(Some(out_s)), Ok(Some(out_n))) =
                        (outward_normal_at(k, b, s, v), outward_normal_at(k, b, n, v))
                    else {
                        continue;
                    };
                    if out_n.dot(out_o) >= parallel && out_s.dot(out_o).abs() < parallel {
                        return Ok(Some(b.vertex(v)?.point));
                    }
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The segment from (0, 0, 0) to (1, 1, 0), by its two ends as a line's hull points, lies
    /// on the plane x = y, square to the XY plane at 45 degrees: its axis-aligned box would
    /// reach (1, 0, 0), 1/sqrt(2) off that plane, but its ends are on it. Moved 0.001 off the
    /// plane it is off by 0.001, outside a tolerance of 1e-6 and inside one of 0.01.
    #[test]
    fn a_line_on_an_oblique_plane_is_on_it_by_its_ends() {
        let n = Vec3::new(1.0, -1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2;
        let on = Point3::new(0.0, 0.0, 0.0);
        let ends = [
            (Point3::new(0.0, 0.0, 0.0), 0.0),
            (Point3::new(1.0, 1.0, 0.0), 0.0),
        ];
        assert!(points_on_plane(&ends, on, n, 1e-6));
        let off = n * 0.001;
        let moved = ends.map(|(p, e)| (p + off, e));
        assert!(!points_on_plane(&moved, on, n, 1e-6));
        assert!(points_on_plane(&moved, on, n, 0.01));
        // a point's own error counts along the normal
        assert!(!points_on_plane(
            &[(Point3::new(0.5, 0.5, 0.0), 1e-6)],
            on,
            n,
            1e-6
        ));
        // a NaN is off the plane
        assert!(!points_on_plane(
            &[(Point3::new(f64::NAN, 0.0, 0.0), 0.0)],
            on,
            n,
            1.0
        ));
    }

    /// The pyramid on the square of side 2 centred at the origin, its apex 1 above the centre:
    /// the slant edge from the base corner (1, -1, 0) to the apex (0, 0, 1) lies on its side
    /// face's plane x + z = 1, of normal (1, 0, 1)/sqrt(2). The edge's axis-aligned box reaches
    /// (0, -1, 0), off that plane by |0 + 0 - 1|/sqrt(2) = 0.707, so the edge is on the plane by
    /// its line's ends, not by its box. The plane moved 0.001 along its normal misses it.
    #[test]
    fn a_pyramids_slant_edge_is_on_its_side_faces_plane() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_pyramid(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            1.0,
        )
        .unwrap();
        let (foot, apex) = (Point3::new(1.0, -1.0, 0.0), Point3::new(0.0, 0.0, 1.0));
        let at = |v: Option<VertexId>| v.map(|v| b.vertex(v).unwrap().point);
        let near = |p: Option<Point3>, q: Point3| p.is_some_and(|p| (p - q).length() < 1e-9);
        let slant = b
            .edges()
            .ids()
            .find(|&e| {
                let s = at(edge::start_vertex(&b, e).unwrap());
                let t = at(edge::end_vertex(&b, e).unwrap());
                (near(s, foot) && near(t, apex)) || (near(s, apex) && near(t, foot))
            })
            .unwrap();
        let n = Vec3::new(1.0, 0.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2;
        assert!(edge_on_plane(&k, &b, slant, apex, n, 1e-6).unwrap());
        assert!(!edge_on_plane(&k, &b, slant, apex + n * 0.001, n, 1e-6).unwrap());
    }
}
