//! Not upstream: a plane strip between two plane faces (a chamfer), a band or a sector of
//! revolution, or a ball's strip across a corner of planes, whose inset is empty, taken out of
//! the offset with its two neighbours' offsets mated across it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`rails`] | none |
//! | [`band`] | none |
//! | [`ring_round`] | none |
//! | [`spherical_strip_rails`] | none |
//!
//! **The event.** A plane face P of one loop, each edge shared with one other face,
//! has two edges (its rails) on plane faces N1 and N2, both convex, the three planes
//! parallel to one direction: a chamfer between N1 and N2. Inset by d, P' is bounded by the lines L1 = P' ∩ N1' and
//! L2 = P' ∩ N2', parallel to the rails, and holds the points of its plane between them.
//! Each line moves towards the other at a constant rate, so at one distance they meet and
//! past it they have changed sides: no point of P' lies between them, whatever the strip's
//! ends do, and P' is empty. In the section across the strip this is the edge event of the
//! straight skeleton's wavefront (Aichholzer et al. 1995: "an edge shrinks to zero, making
//! its neighboring edges adjacent now"), an edge of a polyhedron's wavefront between two
//! face planes shrinking to nothing (Barequet et al. 2008): past it N1' and N2' meet each
//! other directly along N1' ∩ N2', as they would had the edge between N1 and N2 never been
//! chamfered.
//!
//! **How it is decided**, from the three planes alone, before anything is built. The planes
//! are parallel to the rail, so with unit outward normals n = a n1 + b n2, and the strip is
//! a chamfer of the wedge of N1 and N2 only where a > 0 and b > 0: n between n1 and n2, the
//! ridge N1 ∩ N2 outside P. (A base between two flanks that lean towards each other has
//! a < 0 and b < 0: the flanks' ridge is on the far side of the body, the base's inset is
//! not what closes, and it is no such strip.) Only with a and b positive does the half-space
//! of P' hold the wedge of N1' and N2' once their ridge is in it. Every point r of
//! the ridge N1' ∩ N2' then has n · r = a (n1 · o1 - d) + b (n2 · o2 - d) (o1, o2 points of
//! N1 and N2), and the ridge stands
//! `h(d) = a n1 · (o1 - o) + b n2 · (o2 - o) - d (a + b - 1)` outside P' (o a point of P):
//! linear in d, and the same all along the ridge. Where h(d) <= 0 the ridge is on P' or on
//! its material side, L1 and L2 have met or changed sides, and P' is empty. The strip is
//! eliminated where h(d) is at most the body's tolerance: left out up to there, the cavity
//! passes P' by at most the tolerance, at the ridge. (The distance of L1 from N2' does not
//! bound that: between neighbours nearly parallel to each other the ridge is far from P'
//! while L1 is still close to N2'.) The rails are convex where each lies inside the other
//! neighbour's material half-space at d = 0: a point x of P ∩ N1 has `n2 · (x - o2) < 0`,
//! and the same with N1 and N2 exchanged.
//!
//! N1 and N2 must not be parallel within the tangency tolerance: between parallel walls
//! (a rib's top) N1' ∩ N2' does not exist, and that event is the walls meeting across the
//! rib, not this one.
//!
//! **What is built.** The face joins the executive's collapsed faces: it gets no offset
//! face, its rails' offsets on N1' and N2' are mated across it and its end edges squeezed
//! out, as for a round inset by its radius or more.
//! Where another bevel clips an end, the straight-edged strip can have more than four edges.
//! Its rails are the unique edge pair that bounds the trimmed loop and whose offset
//! wedge lies inside the strip's inset over the body's box.
//! An end on a surviving face can leave an edge on a rail neighbour's inset. The ordinary
//! offset merge clips that end run along the intersection of the two surviving planes.
//!
//! **Bands of revolution** (solidcraft#29963, solidcraft#32442). A plane square to an axis,
//! a cylinder and a cone about it are the revolutions of lines of the half-plane `(r, z)`
//! through the axis, `r` the distance from it and `z` the height along it, and inset by `d`
//! each is the revolution of its line moved `d` in that half-plane, as long as the line's part
//! in question stays at `r > 0`. A coaxial sphere centred on the axis at `(0, z_c)` is the
//! revolution of a circle whose radius moves by `d` (`R - d` for a solid ball, `R + d` for a
//! spherical cavity). A face `P` on a coaxial plane, cylinder or cone (including an unlabelled
//! chamfer cone whose form is certified on the implicit cone within the body's tolerance) whose
//! edges but its seams lie on two coaxial neighbours `N1` and `N2` is a band between two
//! circles, and `P'` is empty once both rails are convex and the inset ridge circle `N1' ∩ N2'`
//! has crossed onto or inside `P'`'s material side while staying off the axis and non-tangent.
//! The band's sides are then mated arc by arc (`OffsetExecutive::eliminate_closed_bands`).
//!
//! **A band that runs on smoothly into a ball or a round** (solidcraft#43217): the straight side
//! of a tank between its floor and a dome, or a rounded edge. Only the rail on the floor is
//! convex. At the other one, `q`, the band and the ball have one normal `n`, so their insets
//! still meet there, in `q - d n`, whatever `d` is, while `P' ∩ N1'` moves along the band towards
//! that point. Where it has reached or passed it no point of `P'` is left, and `N1'` cuts the
//! ball's inset beyond ([`smooth_section`]). A flat ring between a bore and a round is not taken
//! out here: the offset's loops leave it out by themselves.
//!
//! **Rounds that run whole round an axis** (solidcraft#38034). A round of such an edge collapses
//! where its radius is at most `d`, as any round does, and its neighbours' offsets are mated
//! across it. Its two rails are circles too, each cut where a seam ends on it: with the seam of
//! one neighbour turned clear of a notch, that rail has two arcs and the other one, and no arc
//! has a single opposite. So its rails are cut and paired as a band's are
//! (`OffsetExecutive::pair_ring_rounds`).
//!
//! **Sectors of a band** (solidcraft#31609). Where the chamfer between a side and a bottom
//! runs on round a rounded corner, the corner's piece is a sector of such a cone: one loop of
//! four edges, two opposite arcs on N1 (the corner's cylinder) and N2 (the bottom), and two
//! ends on the plane strips beside it. Its section is the band's, so it closes at the same
//! distance as the strips, and it is mated and its ends squeezed out as theirs are
//! ([`rails`]). Unlike a whole band's neighbours, a sector's need not meet each other: once
//! the lines' part between N1' and N2' is empty, so is any part of it off the axis, and where
//! the ridge has passed the axis N1, a cylinder, has no inset. Then nothing is mated along
//! the sector's arcs: the planes beside N1 are mated across it and the arc on N2 shrinks to
//! their corner.
//!
//! **Strips of a ball** (solidcraft#34026). A convex face of a ball (centre C, radius R) between
//! four planes, such as what a ball leaves of a block's upright edge: two opposite planes N1 and
//! N2 are its rails, the other two cap its ends. Its inset is the ball of radius R - d, and the
//! ridge N1' ∩ N2' between the two inset caps is a segment. A ball is convex, so once both ends
//! of the segment are in it the whole ridge is, and the face's inset is empty: N1' and N2' meet
//! along the ridge as if the ball had never cut the edge ([`spherical_strip_rails`], decided with
//! enclosures of the rounding). A rail may be split at the ball's seam; an end may not, and such
//! a face is offset as any other.
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! References: O. Aichholzer, F. Aurenhammer, D. Alberts, B. Gärtner, "A novel type of
//! skeleton for polygons", J. UCS 1(12) (1995) 752–761; G. Barequet, D. Eppstein,
//! M. T. Goodrich, A. Vaxman, "Straight skeletons of three-dimensional polyhedra",
//! Proc. ESA 2008, LNCS 5193, 148–160.

use std::collections::{BTreeMap, BTreeSet};

use super::consumed::{plane, Plane};
use super::p1::OffsetExecutive;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::offset::{LoopCrossing, OffsetFailure};
use crate::error::{Failure, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::query::api_queries::{brep_bounding_box, edge_bounding_box, face_bounding_box};
use crate::surface::implicit::{lies_on, off_surface_bound, AnalyticSupport, Implicit};
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::surface::Surface;
use crate::topology::brep::local_operation::{band_axis, Meridian};
use crate::topology::brep::p1::{faces, vertices};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};
use solidcore_kernel::eval::ray_tensor::{curve_value, Interval};

const OP: &str = "offset::eliminated_strip";

/// Where the rail of `p` on `near` stands from `far`: the signed distance of the line
/// P ∩ `near` from `far`'s plane, negative on its material side. `None` where P and `near`
/// are parallel or the value is not finite.
fn rail_from(p: Plane, near: Plane, far: Plane) -> Option<f64> {
    let c = p.normal.dot(near.normal);
    let along = near.normal - p.normal * c;
    let across = 1.0 - c * c;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    // a point of P ∩ `near`: P's origin moved within P onto `near`
    let x = p.origin + along * (near.normal.dot(near.origin - p.origin) / across);
    let value = far.normal.dot(x - far.origin);
    value.is_finite().then_some(value)
}

/// Positive weights for the strip's normal in the span of its neighbours' normals.
fn wedge_weights(p: Plane, n1: Plane, n2: Plane) -> Option<[f64; 2]> {
    let g = n1.normal.dot(n2.normal);
    let across = 1.0 - g * g;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    let (c1, c2) = (p.normal.dot(n1.normal), p.normal.dot(n2.normal));
    // n = a n1 + b n2
    let a = (c1 - g * c2) / across;
    let b = (c2 - g * c1) / across;
    (a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0).then_some([a, b])
}

/// `h(d)` of the module notes: how far the ridge N1' ∩ N2' of the insets by `d` of `n1` and
/// `n2` stands outside the inset of `p`, negative on its material side. `None` where N1 and
/// N2 are parallel, where the normal of `p` is not strictly between theirs, or the value is
/// not finite.
fn ridge_outside(p: Plane, n1: Plane, n2: Plane, d: f64) -> Option<f64> {
    let [a, b] = wedge_weights(p, n1, n2)?;
    let value = a * n1.normal.dot(n1.origin - p.origin) + b * n2.normal.dot(n2.origin - p.origin)
        - d * (a + b - 1.0);
    value.is_finite().then_some(value)
}

fn plane_pair_closes(strip: Plane, n1: Plane, n2: Plane, d: f64, tol: f64, parallel: f64) -> bool {
    let cross = n1.normal.cross(n2.normal);
    strip.normal.dot(cross).abs() <= gamma(64)
        && cross.length() > parallel
        && rail_from(strip, n1, n2).is_some_and(|r| r < -tol)
        && rail_from(strip, n2, n1).is_some_and(|r| r < -tol)
        && ridge_outside(strip, n1, n2, d).is_some_and(|r| r <= tol)
}

fn coords(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn coordinate_box(x: f64, error: f64) -> Interval {
    Interval::point(x).add(Interval {
        lo: -error,
        hi: error,
    })
}

fn point_box(p: Point3, error: f64) -> [Interval; 3] {
    coords(p).map(|x| coordinate_box(x, error))
}

fn position_box(extent: Extent3d) -> [Interval; 3] {
    let (min, max) = (extent.min(), extent.max());
    let interval = |lo, hi| Interval { lo, hi };
    [
        interval(min.x, max.x),
        interval(min.y, max.y),
        interval(min.z, max.z),
    ]
}

fn plane_value(p: Plane, point: [Interval; 3]) -> Interval {
    coords(p.normal)
        .into_iter()
        .zip(coords(p.origin))
        .zip(point)
        .fold(Interval::ZERO, |sum, ((normal, origin), x)| {
            sum.add(Interval::point(normal).mul(x.sub(Interval::point(origin))))
        })
}

fn line_trim(b: &Brep, e: EdgeId) -> Result<Option<[(Point3, f64); 2]>> {
    let Some(CurveKind::Line(line)) = edge::curve(b, e)?.map(Curve::kind) else {
        return Ok(None);
    };
    Ok(line.segment_over(&edge::interval(b, e)?))
}

/// Bound the strip's plane value by a nonnegative combination of the two rails' values.
/// Interval arithmetic retains the normal component along the ridge, even on a long body
/// whose three normals are coplanar only to rounding.
fn wedge_closes_in_box(p: Plane, n1: Plane, n2: Plane, d: f64, bounds: Extent3d, tol: f64) -> bool {
    let Some([a, b]) = wedge_weights(p, n1, n2) else {
        return false;
    };
    let (a, b, d) = (Interval::point(a), Interval::point(b), Interval::point(d));
    let origin = point_box(p.origin, 0.0);
    let at_origin = d
        .sub(a.mul(plane_value(n1, origin).add(d)))
        .sub(b.mul(plane_value(n2, origin).add(d)));
    let residual = coords(p.normal)
        .into_iter()
        .zip(coords(n1.normal))
        .zip(coords(n2.normal));
    let domain = position_box(bounds).into_iter().zip(origin);
    let upper = residual
        .zip(domain)
        .fold(at_origin, |sum, (((n, x), y), (span, at))| {
            let slope = Interval::point(n)
                .sub(a.mul(Interval::point(x)))
                .sub(b.mul(Interval::point(y)));
            sum.add(slope.mul(span.sub(at)))
        });
    upper.hi <= tol
}

/// A planar chamfer whose end was cut by other faces can keep its two rails even when
/// the loop is no longer a quadrilateral. Check both ends of each straight trim.
fn clipped_plane_rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    uses: &[EdgeuseId],
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<Eliminated>> {
    let Some(strip) = plane(b, p)? else {
        return Ok(None);
    };
    let mut trim_ends = Vec::new();
    let mut candidates = Vec::new();
    for &u in uses {
        k.check_cancelled(OP)?;
        let Some((id, adjacent)) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        let Some(segment) = line_trim(b, id)? else {
            return Ok(None);
        };
        trim_ends.extend(segment.map(|(point, error)| point_box(point, error)));
        if unmoved.contains(&adjacent) {
            continue;
        }
        let Some(rail) = plane(b, adjacent)? else {
            continue;
        };
        if !eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)? {
            candidates.push((id, rail));
        }
    }
    let tol = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    let mut eligible = Vec::new();
    for (id, rail) in candidates {
        let mut inside = true;
        for &point in &trim_ends {
            k.check_cancelled(OP)?;
            let in_halfspace = plane_value(rail, point).hi <= tol;
            if !in_halfspace {
                inside = false;
                break;
            }
        }
        if inside {
            eligible.push((id, rail));
        }
    }
    let mut result = None;
    let mut bounds = None;
    for (i, &(e1, n1)) in eligible.iter().enumerate() {
        for &(e2, n2) in eligible.iter().skip(i + 1) {
            k.check_cancelled(OP)?;
            if !plane_pair_closes(strip, n1, n2, d, tol, parallel) {
                continue;
            }
            let domain = if let Some(input) = bounds {
                input
            } else {
                if !crate::topology::brep::p2::is_manifold_solid(b)? {
                    return Ok(None);
                }
                let input = brep_bounding_box(k, b, false)?;
                bounds = Some(input);
                input
            };
            if !wedge_closes_in_box(strip, n1, n2, d, domain, tol) {
                continue;
            }
            if result.is_some() {
                return Ok(None);
            }
            result = Some(Eliminated::Mated([e1, e2]));
        }
    }
    Ok(result)
}

/// The face beyond edge use `u` of face `p`, where its edge lies on `p` and that one other
/// face only.
pub(super) fn neighbour(b: &Brep, p: FaceId, u: EdgeuseId) -> Result<Option<(EdgeId, FaceId)>> {
    let Some(e) = eu::edge(b, u)? else {
        return Ok(None);
    };
    let faces = edge::faces(b, e, None)?;
    let [f, g] = faces.as_slice() else {
        return Ok(None);
    };
    let n = if *f == p { *g } else { *f };
    Ok((n != p && (*f == p || *g == p)).then_some((e, n)))
}

/// Whether face `f` lies on a cylinder.
fn is_cylinder(b: &Brep, f: FaceId) -> Result<bool> {
    let support = face2::surface(b, f)?.and_then(AnalyticSupport::of);
    Ok(matches!(support, Some(AnalyticSupport::Cylinder { .. })))
}

/// A face lying on a cylinder with its axis origin, unit axis, radius, and outward normal sense
/// (`+1.0` for a solid boss whose inset shrinks the radius, `-1.0` for a hole/cavity whose inset
/// grows it).
#[derive(Clone, Copy)]
pub(super) struct CylinderSupport {
    pub(super) origin: Point3,
    pub(super) axis: Vec3,
    pub(super) radius: f64,
    pub(super) outward: f64,
}

pub(super) fn cylinder_support(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<CylinderSupport>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(AnalyticSupport::Cylinder { placement, radius }) = AnalyticSupport::of(surface) else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    if !radius.is_finite() || radius <= tolerance {
        return Ok(None);
    }
    let Ok(axis) = placement.z_axis().unitize() else {
        return Ok(None);
    };
    let origin = placement.origin();
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let from = at - origin;
    let radial = from - axis * from.dot(axis);
    let r = radial.length();
    if !r.is_finite() || r <= tolerance || (r - radius).abs() > tolerance {
        return Ok(None);
    }
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let out = normal.dot(radial) / r * sense;
    if !out.is_finite() || out.abs() <= 0.5 {
        return Ok(None);
    }
    Ok(Some(CylinderSupport {
        origin,
        axis,
        radius,
        outward: out.signum(),
    }))
}

/// Project a straight rail edge parallel to `axis` onto the 2D section `(u_axis, v_axis)`
/// centred at `origin`, returning `None` if the edge is not a line parallel to `axis`.
fn prismatic_rail_point(
    b: &Brep,
    e: EdgeId,
    origin: Point3,
    axis: Vec3,
    u_axis: Vec3,
    v_axis: Vec3,
) -> Result<Option<(f64, f64)>> {
    let Some([(p0, _), (p1, _)]) = line_trim(b, e)? else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let span = p1 - p0;
    let len = span.length();
    if !len.is_finite() || len <= tolerance {
        return Ok(None);
    }
    // Gate off-axis drift on body tolerance alone so both endpoints project to the same 2D
    // section point within `tolerance`.
    let off = (span - axis * span.dot(axis)).length();
    if !off.is_finite() || off > tolerance {
        return Ok(None);
    }
    let d0 = p0 - origin;
    let u = d0.dot(u_axis);
    let v = d0.dot(v_axis);
    Ok((u.is_finite() && v.is_finite()).then_some((u, v)))
}

/// Pure 2D section check for a planar strip (`u = u_p`, outward normal `(+1, 0)`) between a
/// parallel plane (`n1 · (u, v) = c1`) and a parallel cylinder centred at `(0, 0)` of radius
/// `radius` and outward sense `outward` (`+1` solid, `-1` cavity).
#[allow(clippy::too_many_arguments)]
fn prismatic_plane_cylinder_closes(
    u_p: f64,
    n1: (f64, f64),
    c1: f64,
    radius: f64,
    outward: f64,
    q_plane: (f64, f64),
    q_cyl: (f64, f64),
    d: f64,
    parallel: f64,
    tolerance: f64,
) -> bool {
    let strip_sd = |q: (f64, f64), dist: f64| q.0 - (u_p - dist);
    let plane_sd = |q: (f64, f64), dist: f64| n1.0 * q.0 + n1.1 * q.1 - (c1 - dist);
    let cyl_sd = |q: (f64, f64), dist: f64| {
        let r_d = radius - outward * dist;
        if !r_d.is_finite() || r_d <= tolerance {
            return None;
        }
        let val = outward * (det::hypot(q.0, q.1) - r_d);
        val.is_finite().then_some(val)
    };
    let cyl_normal = |q: (f64, f64)| -> Option<(f64, f64)> {
        let len = det::hypot(q.0, q.1);
        if !len.is_finite() || len <= tolerance {
            return None;
        }
        Some((outward * q.0 / len, outward * q.1 / len))
    };

    // Both rails lie on the strip and their neighbour, strictly inside the opposite neighbour's
    // material side at d = 0.
    let Some(cyl_at_q_plane) = cyl_sd(q_plane, 0.0) else {
        return false;
    };
    let Some(cyl_at_q_cyl) = cyl_sd(q_cyl, 0.0) else {
        return false;
    };
    if strip_sd(q_plane, 0.0).abs() > tolerance
        || plane_sd(q_plane, 0.0).abs() > tolerance
        || strip_sd(q_cyl, 0.0).abs() > tolerance
        || cyl_at_q_cyl.abs() > tolerance
        || cyl_at_q_plane >= -tolerance
        || plane_sd(q_cyl, 0.0) >= -tolerance
    {
        return false;
    }

    // Both rails are convex and non-tangent to the strip.
    let step = (q_cyl.0 - q_plane.0, q_cyl.1 - q_plane.1);
    let Some(n2_q) = cyl_normal(q_cyl) else {
        return false;
    };
    if step.0 * n1.0 + step.1 * n1.1 >= -tolerance
        || (-step.0) * n2_q.0 + (-step.1) * n2_q.1 >= -tolerance
        || n1.1.abs() <= parallel
        || n2_q.1.abs() <= parallel
    {
        return false;
    }

    // At inset d: the cylinder keeps a positive radius, and the strip's inset corner with the
    // plane neighbour has reached or crossed out of the cylinder's material side.
    let r_d = radius - outward * d;
    if !r_d.is_finite() || r_d <= tolerance {
        return false;
    }
    let u_m = u_p - d;
    let v_m = (c1 - d - n1.0 * u_m) / n1.1;
    if !u_m.is_finite() || !v_m.is_finite() {
        return false;
    }
    let Some(cyl_at_meet) = cyl_sd((u_m, v_m), d) else {
        return false;
    };
    if cyl_at_meet < -tolerance {
        return false;
    }

    // The inset plane and inset cylinder intersect transversely at a ridge point qd on or
    // inside the strip's inset material side, where the strip's normal lies strictly inside
    // the convex wedge of the two neighbours' normals.
    let c_d = c1 - d;
    let disc = r_d * r_d - c_d * c_d;
    if !disc.is_finite() || disc <= 0.0 {
        return false;
    }
    let half_chord = disc.sqrt();
    let strip_n = Vec3::new(1.0, 0.0, 0.0);
    let n1_v = Vec3::new(n1.0, 0.0, n1.1);
    for branch in [-1.0_f64, 1.0_f64] {
        let qd = (
            c_d * n1.0 + branch * half_chord * (-n1.1),
            c_d * n1.1 + branch * half_chord * n1.0,
        );
        if !qd.0.is_finite() || !qd.1.is_finite() {
            continue;
        }
        if strip_sd(qd, d) > tolerance {
            continue;
        }
        let Some(n2_d) = cyl_normal(qd) else {
            continue;
        };
        if wedge_contains(strip_n, n1_v, Vec3::new(n2_d.0, 0.0, n2_d.1), parallel) {
            return true;
        }
    }
    false
}

/// Whether a planar strip between a plane neighbour and a parallel-axis cylinder neighbour
/// (solidcraft#34938) closes to nothing at inset `d`.
fn prismatic_curved_strip_closes(
    k: &Kernel,
    b: &Brep,
    strip: Plane,
    r1: (EdgeId, FaceId),
    r2: (EdgeId, FaceId),
    d: f64,
    parallel: f64,
) -> Result<bool> {
    let (e_plane, other_plane, e_cyl, cyl) = match (plane(b, r1.1)?, cylinder_support(k, b, r2.1)?)
    {
        (Some(p), Some(c)) => (r1.0, p, r2.0, c),
        _ => match (plane(b, r2.1)?, cylinder_support(k, b, r1.1)?) {
            (Some(p), Some(c)) => (r2.0, p, r1.0, c),
            _ => return Ok(false),
        },
    };
    if strip.normal.dot(cyl.axis).abs() > gamma(64)
        || other_plane.normal.dot(cyl.axis).abs() > gamma(64)
    {
        return Ok(false);
    }
    let Ok(u_axis) = (strip.normal - cyl.axis * strip.normal.dot(cyl.axis)).unitize() else {
        return Ok(false);
    };
    let Ok(v_axis) = cyl.axis.cross(u_axis).unitize() else {
        return Ok(false);
    };
    let (Some(q_plane), Some(q_cyl)) = (
        prismatic_rail_point(b, e_plane, cyl.origin, cyl.axis, u_axis, v_axis)?,
        prismatic_rail_point(b, e_cyl, cyl.origin, cyl.axis, u_axis, v_axis)?,
    ) else {
        return Ok(false);
    };
    let u_p = (strip.origin - cyl.origin).dot(u_axis);
    let n1_raw = (
        other_plane.normal.dot(u_axis),
        other_plane.normal.dot(v_axis),
    );
    let n1_len = det::hypot(n1_raw.0, n1_raw.1);
    if !u_p.is_finite() || !n1_len.is_finite() || n1_len <= 0.5 {
        return Ok(false);
    }
    let n1 = (n1_raw.0 / n1_len, n1_raw.1 / n1_len);
    let o1 = other_plane.origin - cyl.origin;
    let c1 = n1.0 * o1.dot(u_axis) + n1.1 * o1.dot(v_axis);
    if !c1.is_finite() {
        return Ok(false);
    }
    Ok(prismatic_plane_cylinder_closes(
        u_p,
        n1,
        c1,
        cyl.radius,
        cyl.outward,
        q_plane,
        q_cyl,
        d,
        parallel,
        b.tolerance(),
    ))
}

/// What an inset makes of a strip ([`rails`]) that is empty between its rails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Eliminated {
    /// The neighbours' offsets meet across it: mated along these rails.
    Mated([EdgeId; 2]),
    /// The neighbours' offsets meet across it along two rails, with extra seam-split rail
    /// edges `(kept_rail, extra_rail)` in consecutive squeeze order on the unmated offset sheets.
    MatedSplit {
        rails: [EdgeId; 2],
        extras: Vec<(EdgeId, EdgeId)>,
    },
    /// A sector on a cylinder as thin as the wall, which has no offset either: the corner is
    /// its other neighbours', and no edge runs along the strip's rails.
    WithItsCylinder,
}

/// A mapped edge on the face at the end of an eliminated planar strip, together with the
/// surviving rail faces that could bound it.
struct StripEnd {
    points: [Point3; 2],
    trim: EndTrim,
    normal: Vec3,
    rails: Vec<FaceId>,
}

enum EndTrim {
    Segment([[Interval; 3]; 2]),
    CurveBox([Interval; 3]),
}

impl EndTrim {
    fn boxes(&self) -> &[[Interval; 3]] {
        match self {
            Self::Segment(ends) => ends,
            Self::CurveBox(bounds) => std::slice::from_ref(bounds),
        }
    }
}

fn end_trim(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<EndTrim>> {
    if let Some(curve) = edge::curve(b, e)? {
        match curve.kind() {
            CurveKind::Line(line) => {
                let interval = edge::interval(b, e)?;
                let at = |t| {
                    let [x, y, z] = coords(line.evaluate_point(t));
                    let [dx, dy, dz] = line.point_coordinate_errors(t)?;
                    Some([(x, dx), (y, dy), (z, dz)].map(|(p, err)| coordinate_box(p, err)))
                };
                return Ok(at(interval.min())
                    .zip(at(interval.max()))
                    .map(|(a, b)| EndTrim::Segment([a, b])));
            }
            // The offset can store a straight trim as a single linear spline span.
            CurveKind::BSpline(spline)
                if spline.degree()? == 1 && spline.number_control_points()? == 2 =>
            {
                return Ok(linear_spline_ends(spline, edge::interval(b, e)?)?.map(EndTrim::Segment));
            }
            _ => {}
        }
    }
    Ok(Some(EndTrim::CurveBox(position_box(edge_bounding_box(
        k, b, e, false,
    )?))))
}

/// A degree-one spline with two controls is one rational Bézier segment over its
/// active knot span, including with unclamped outer knots. Enclose each coordinate
/// separately so a large coordinate along the plane need not widen the other two.
fn linear_spline_ends(spline: &BSplineCurve, trim: Extent1d) -> Result<Option<[[Interval; 3]; 2]>> {
    let nurbs = spline.nurb_ref()?;
    let (&[a, b], &[_, start, end, _]) = (nurbs.cpts(), nurbs.knots()) else {
        return Ok(None);
    };
    if !(start <= trim.min() && trim.max() <= end && start < end) {
        return Ok(None);
    }
    let weight = |w| if w == NOW { 1.0 } else { w };
    if !(weight(a.w) > 0.0 && weight(b.w) > 0.0) {
        return Ok(None);
    }
    let controls = [a, b]
        .map(|p| [p.x, p.y, if p.z == NOZ { 0.0 } else { p.z }, weight(p.w)].map(Interval::point));
    let start = Interval::point(start);
    let span = Interval::point(end).sub(start);
    let at = |parameter| {
        let t = Interval::point(parameter).sub(start).div(span);
        // Two controls, one interpolation over at most two parameter bounds.
        let mut work = 64;
        let [x, y, z, w] = curve_value(&controls, t, &mut work).ok()?;
        Some([x.div(w), y.div(w), z.div(w)])
    };
    Ok(at(trim.min()).zip(at(trim.max())).map(|(a, b)| [a, b]))
}

impl OffsetExecutive {
    /// The end runs that meet the inset of a surviving rail face at two distinct points.
    /// A run can have an interior corner outside that inset, where two strips ended on the
    /// same face. In either case the merge trims the end face back to the common rail plane.
    pub(super) fn strip_ends_to_merge(
        &self,
        k: &Kernel,
        original: &Brep,
        mapped: &[EdgeuseId],
    ) -> Result<BTreeSet<EdgeuseId>> {
        let mut keep = BTreeSet::new();
        if self.eliminated_strips.is_empty() || !self.merge_results() {
            return Ok(keep);
        }
        if !crate::topology::brep::p2::is_manifold_solid(original)? {
            return Ok(keep);
        }
        let offset = self.required_offset_brep()?;
        let tolerance = original.tolerance().max(offset.tolerance());
        let mut ends = BTreeMap::new();
        let mut loops = BTreeSet::new();
        for &u in mapped {
            k.check_cancelled(OP)?;
            let Some(end) = self.planar_strip_end(k, original, offset, u, tolerance)? else {
                continue;
            };
            let Some(lu) = eu::loopuse(original, u)? else {
                continue;
            };
            ends.insert(u, end);
            loops.insert(lu);
        }
        let mut run = Vec::new();
        for lu in loops {
            let uses = eu::loopuse_edgeuses(original, lu)?;
            let Some(other) = uses.iter().position(|u| !ends.contains_key(u)) else {
                continue;
            };
            for &u in uses.iter().cycle().skip(other + 1).take(uses.len()) {
                k.check_cancelled(OP)?;
                if let Some(end) = ends.get(&u) {
                    run.push((u, end));
                    continue;
                }
                if retains_end_run(k, original, &run, self.offset_distance(), tolerance)? {
                    keep.extend(run.iter().map(|(u, _)| *u));
                }
                run.clear();
            }
        }
        Ok(keep)
    }

    fn planar_strip_end(
        &self,
        k: &Kernel,
        original: &Brep,
        offset: &Brep,
        u: EdgeuseId,
        tolerance: f64,
    ) -> Result<Option<StripEnd>> {
        let (Some(radial), Some(source), Some(id)) = (
            eu::radial(original, u)?,
            eu::face(original, u)?,
            eu::edge(original, u)?,
        ) else {
            return Ok(None);
        };
        let Some(strip) = eu::face(original, radial)? else {
            return Ok(None);
        };
        let Some(rails) = self.eliminated_strips.get(&strip) else {
            return Ok(None);
        };
        if rails.contains(&id)
            || plane(original, strip)?.is_none()
            || self.shell_faces().contains(&source)
            || !edge::curve(original, id)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)))
        {
            return Ok(None);
        }
        let (Some(end_plane), Some(off)) = (plane(original, source)?, self.offset_edgeuse(u))
        else {
            return Ok(None);
        };
        let Some(mate) = eu::mate(offset, off)? else {
            return Ok(None);
        };
        let (Some(from), Some(to)) = (end_point(offset, off)?, end_point(offset, mate)?) else {
            return Ok(None);
        };
        let Some(off_edge) = eu::edge(offset, off)? else {
            return Ok(None);
        };
        let points = [from, to];
        let inset = Interval::point(self.offset_distance());
        if !points.iter().all(|&p| {
            within_plane(
                plane_value(end_plane, point_box(p, 0.0)).add(inset),
                tolerance,
            )
        }) {
            return Ok(None);
        }
        // The provisional trim and its new topological ends can lie apart. Bound the
        // curve itself: a plane value on a segment takes its extrema at the trim ends.
        let Some(trim) = end_trim(k, offset, off_edge)? else {
            return Ok(None);
        };
        if !trim.boxes().iter().flatten().all(|i| i.is_finite()) {
            return Ok(None);
        }
        let mut neighbours = Vec::new();
        for &rail in rails {
            for face in edge::faces(original, rail, None)? {
                if face != strip
                    && !self.is_collapsed_face(face)
                    && !self.shell_faces().contains(&face)
                {
                    neighbours.push(face);
                }
            }
        }
        Ok(Some(StripEnd {
            points,
            trim,
            normal: end_plane.normal,
            rails: neighbours,
        }))
    }
}

fn end_point(b: &Brep, u: EdgeuseId) -> Result<Option<Point3>> {
    let Some(vertexuse) = eu::vertexuse(b, u)? else {
        return Ok(None);
    };
    let Some(vertex) = b.vertexuse(vertexuse)?.vertex else {
        return Ok(None);
    };
    Ok(Some(b.vertex(vertex)?.point))
}

fn within_plane(value: Interval, tolerance: f64) -> bool {
    value.lo >= -tolerance && value.hi <= tolerance
}

fn retains_end_run(
    k: &Kernel,
    original: &Brep,
    run: &[(EdgeuseId, &StripEnd)],
    d: f64,
    tol: f64,
) -> Result<bool> {
    let (Some((_, first)), Some((_, last))) = (run.first(), run.last()) else {
        return Ok(false);
    };
    let (from, to) = (first.points[0], last.points[1]);
    let length = from.distance(to);
    if !length.is_finite()
        || length <= tol
        || !run
            .iter()
            .zip(run.iter().skip(1))
            .all(|((_, prev), (_, next))| prev.points[1].distance(next.points[0]) <= tol)
    {
        return Ok(false);
    }
    for &rail in &first.rails {
        if !run.iter().all(|(_, end)| end.rails.contains(&rail)) {
            continue;
        }
        let Some(wall) = plane(original, rail)? else {
            continue;
        };
        let signed = |p| plane_value(wall, p).add(Interval::point(d));
        if first.normal.cross(wall.normal).length() <= gamma(64)
            || !within_plane(signed(point_box(from, 0.0)), tol)
            || !within_plane(signed(point_box(to, 0.0)), tol)
        {
            continue;
        }
        let mut outside = true;
        for (_, end) in run {
            k.check_cancelled(OP)?;
            if !end.trim.boxes().iter().all(|&p| signed(p).lo >= -tol)
                || !end
                    .points
                    .iter()
                    .all(|&p| signed(point_box(p, 0.0)).lo >= -tol)
            {
                outside = false;
                break;
            }
        }
        if outside {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The two rails of original face `p`, a plane strip or a sector of a band of revolution,
/// where its inset by `d` is empty between them (the module notes), `tan_tol_deg` the
/// tangency tolerance and `unmoved` the faces the offset leaves in place. `None` for any
/// other face.
///
/// # Errors
///
/// Those of the topology queries and the tangency test.
pub(super) fn rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
    merge_results: bool,
) -> Result<Option<Eliminated>> {
    // the face is on the body's outside: `plane` gives its normal out of the material
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    let loopuses = b.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    if matches!(
        face2::surface(b, p)?.map(Surface::kind),
        Some(crate::surface::surface::SurfaceKind::Sphere(_))
    ) {
        return spherical_strip_rails(k, b, p, fu, &uses, d, tan_tol_deg, unmoved);
    }
    let [u0, u1, u2, u3] = uses.as_slice() else {
        if uses.len() > 4 && merge_results {
            return clipped_plane_rails(k, b, p, &uses, d, tan_tol_deg, unmoved);
        }
        return Ok(None);
    };
    // every edge is shared with one other face: no open edge to leave the offset open at
    for &u in &uses {
        if neighbour(b, p, u)?.is_none() {
            return Ok(None);
        }
    }
    let tolerance = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    for (ua, ub) in [(*u0, *u2), (*u1, *u3)] {
        let (Some((e1, f1)), Some((e2, f2))) = (neighbour(b, p, ua)?, neighbour(b, p, ub)?) else {
            continue;
        };
        if e1 == e2 || f1 == f2 || unmoved.contains(&f1) || unmoved.contains(&f2) {
            continue;
        }
        // (solidcraft#37004) one of its corners is reentrant
        if !k.short_walls.left_alone()
            && super::short_wall::closes(k, b, p, [ua, ub], d, parallel, unmoved)?
        {
            k.short_walls.note();
            return Ok(Some(Eliminated::Mated([e1, e2])));
        }
        // (solidcraft#37123) a piece of the hole's wall that no edge leads to
        if let Some(side) = super::short_wall::cut_open(k, b, p, [ua, ub], d, parallel, unmoved)? {
            return Err(Failure::new(
                "offset::offset_executive::short_wall",
                OffsetFailure::LoopsCross {
                    face: Some(side),
                    crossing: LoopCrossing::ComesApartAroundHole,
                },
            )
            .into_error());
        }
        let (Some(strip), Some(n1), Some(n2)) = (plane(b, p)?, plane(b, f1)?, plane(b, f2)?) else {
            if let Some(strip) = plane(b, p)? {
                if !eu2::is_tangent_sector(k, b, ua, tan_tol_deg, false, true)?
                    && !eu2::is_tangent_sector(k, b, ub, tan_tol_deg, false, true)?
                    && prismatic_curved_strip_closes(k, b, strip, (e1, f1), (e2, f2), d, parallel)?
                {
                    return Ok(Some(Eliminated::Mated([e1, e2])));
                }
            }
            let Some(ridge) = closed_section(k, b, [p, f1, f2], d, tan_tol_deg)? else {
                continue;
            };
            if ridge > tolerance {
                return Ok(Some(Eliminated::Mated([e1, e2])));
            }
            // past the axis only a cylinder is gone; a cone goes on above its new apex
            if is_cylinder(b, f1)? || is_cylinder(b, f2)? {
                return Ok(Some(Eliminated::WithItsCylinder));
            }
            continue;
        };
        if plane_pair_closes(strip, n1, n2, d, tolerance, parallel)
            && !eu2::is_tangent_sector(k, b, ua, tan_tol_deg, false, true)?
            && !eu2::is_tangent_sector(k, b, ub, tan_tol_deg, false, true)?
        {
            return Ok(Some(Eliminated::Mated([e1, e2])));
        }
    }
    Ok(None)
}

/// What the inset does with a plane strip beside an opening that it runs backwards
/// ([`beside_opening`]).
pub(super) enum BesideOpening {
    /// Left out: the inset of the face beside it meets the open face, across these two rails.
    Mated([EdgeId; 2]),
    /// No such shape: the two faces beside it, and the largest inset at which it keeps a width.
    Closes { beside: [FaceId; 2], largest: f64 },
}

/// Not upstream (solidcraft#37821): the plane strip `p`, one of whose rails is a reflex edge
/// with an open face of a shell (one of `unmoved`, which stays where it is) and the other a
/// convex edge with a face that is inset, closed by the inset `d`. `None` where `p` is no such
/// strip or keeps a width, or the cavity stops before the face inset ([`stops_before`]) or
/// short of all that runs backwards ([`in_an_outer_wall`]).
///
/// In the section across `p`, with `L` its width, `n` its normal, `n1` the inset neighbour's
/// and `n2` the open face's, the width of P' from N1' to N2 (which does not move) is
/// `L - d (n·n2 / |n × n2| + |n × n1| / (1 + n·n1))`. Below zero, P' runs backwards: it meets
/// the open face's plane past N1's inset, and the cavity built from it cuts into the wall of
/// N1 there. P' is then left out and N1' meets N2, where that line is on the open face
/// ([`meets_open_face`]). Where N1 closes too, `p` then meets another face, and nothing is
/// said here.
pub(super) fn beside_opening(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
    merge_results: bool,
) -> Result<Option<BesideOpening>> {
    if unmoved.is_empty() || unmoved.contains(&p) {
        return Ok(None);
    }
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    // on the body's outside, where `plane` gives the normal out of the material
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let [u0, u1, u2, u3] = uses.as_slice() else {
        return Ok(None);
    };
    let Some(strip) = plane(b, p)? else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    for (ua, ub) in [(*u0, *u2), (*u2, *u0), (*u1, *u3), (*u3, *u1)] {
        let (Some((e1, f1)), Some((e2, f2))) = (neighbour(b, p, ua)?, neighbour(b, p, ub)?) else {
            continue;
        };
        if f1 == f2 || unmoved.contains(&f1) || !unmoved.contains(&f2) {
            continue;
        }
        let (Some(n1), Some(n2)) = (plane(b, f1)?, plane(b, f2)?) else {
            continue;
        };
        // the three planes parallel to one direction
        if strip.normal.dot(n1.normal.cross(n2.normal)).abs() > gamma(64) {
            continue;
        }
        let (Some(r1), Some(r2)) = (rail_from(strip, n1, n2), rail_from(strip, n2, n1)) else {
            continue;
        };
        // N1's rail outside N2 (a reflex corner at N2), N2's rail inside N1 (convex at N1)
        if !(r1 > tolerance && r2 < -tolerance) {
            continue;
        }
        let s1 = strip.normal.cross(n1.normal).length();
        let s2 = strip.normal.cross(n2.normal).length();
        let c1 = strip.normal.dot(n1.normal);
        if s1 <= parallel || s2 <= parallel || 1.0 + c1 <= parallel {
            continue;
        }
        let width = -r2 / s1;
        let rate = strip.normal.dot(n2.normal) / s2 + s1 / (1.0 + c1);
        if !(rate > 0.0 && width - d * rate < -tolerance)
            || rails(k, b, f1, d, tan_tol_deg, unmoved, merge_results)?.is_some()
        {
            continue;
        }
        let Some(rail) = end_point(b, ub)? else {
            continue;
        };
        if stops_before(b, p, [f1, f2], [n1, n2], rail, d, unmoved)? {
            return Ok(None);
        }
        let mated = meets_open_face(b, p, f2, [n1, n2], rail, d, unmoved)?;
        if !mated && in_an_outer_wall(k, b, p, [ua, ub], [strip, n1, n2], d, unmoved)? {
            return Ok(None);
        }
        return Ok(Some(if mated {
            BesideOpening::Mated([e1, e2])
        } else {
            BesideOpening::Closes {
                beside: [f1, f2],
                largest: width / rate,
            }
        }));
    }
    Ok(None)
}

/// The point of three planes, each moved in by its distance; `None` where they have none.
fn meet(planes: [(Plane, f64); 3]) -> Option<Point3> {
    let [(a, da), (b, db), (c, dc)] = planes;
    let bc = b.normal.cross(c.normal);
    let det = a.normal.dot(bc);
    let from = a.origin;
    // the heights of the moved planes over `from`
    let (hb, hc) = (
        b.normal.dot(b.origin - from) - db,
        c.normal.dot(c.origin - from) - dc,
    );
    let sum = bc * -da + c.normal.cross(a.normal) * hb + a.normal.cross(b.normal) * hc;
    (det.abs() > gamma(64)).then(|| from + sum * (1.0 / det))
}

/// Whether what the strip `p` leaves too much, running backwards, lies wholly in the wall of one
/// outer side of the body: the cavity ends at that side's inset, short of all of it, so it cuts
/// into no wall (solidcraft#40813).
///
/// That is the wedge between the insets of `n1` and of the strip and the open plane `n2`, which
/// ends at the insets of the two faces across the strip's ends: six corners, each of three planes.
/// The side is a plane face that is inset, has the whole body on its inner side and no open face
/// on its plane, and all six corners lie less than `d` inside it or outside it. A half-space
/// holds what its corners hold. `false` where any of this cannot be told.
#[allow(clippy::too_many_arguments)]
fn in_an_outer_wall(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    rails: [EdgeuseId; 2],
    [strip, n1, n2]: [Plane; 3],
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let tolerance = b.tolerance();
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(false);
    };
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(false);
    };
    let mut corners = Vec::new();
    for u in eu::loopuse_edgeuses(b, *lu)? {
        if rails.contains(&u) {
            continue;
        }
        let Some((_, g)) = neighbour(b, p, u)? else {
            return Ok(false);
        };
        let Some(end) = plane(b, g)? else {
            return Ok(false);
        };
        let end = (end, if unmoved.contains(&g) { 0.0 } else { d });
        let (first, back, open) = ((n1, d), (strip, d), (n2, 0.0));
        for [one, other] in [[first, open], [back, open], [first, back]] {
            let Some(x) = meet([one, other, end]) else {
                return Ok(false);
            };
            corners.push(x);
        }
    }
    let height = |side: Plane, x: Point3| side.normal.dot(x - side.origin);
    let mut opened = Vec::new();
    for &f in unmoved {
        opened.extend(plane(b, f)?);
    }
    let faces = faces(b, None)?;
    // points that hold the body on one side of a plane where they all are
    let mut held = None;
    for &g in &faces {
        if g == p || unmoved.contains(&g) {
            continue;
        }
        let Some(side) = plane(b, g)? else {
            continue;
        };
        if corners.iter().any(|&x| height(side, x) <= tolerance - d)
            || opened.iter().any(|&o| {
                height(side, o.origin).abs() <= tolerance
                    && side.normal.cross(o.normal).length() <= gamma(64)
            })
        {
            continue;
        }
        if held.is_none() {
            let mut points = Vec::new();
            for v in vertices(b, None)? {
                points.push(b.vertex(v)?.point);
            }
            for &f in &faces {
                if plane(b, f)?.is_none() {
                    points.extend(face_bounding_box(k, b, f, false)?.corners());
                }
            }
            held = Some(points);
        }
        let mut points = held.iter().flatten();
        if points.all(|&x| height(side, x) <= tolerance) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where the inset by `inset` of a plane face `n` meets the plane `n2` of an open face, in the
/// section through `rail`, a point of `n2`. `None` where the two are parallel.
fn meet_on_open(rail: Point3, n: Plane, n2: Plane, inset: f64) -> Option<Point3> {
    let along = n.normal.cross(n2.normal);
    let square = along.dot(along);
    // from the rail, in `n2`, to the distance `inset` inside `n`
    let across = n.normal - n2.normal * n.normal.dot(n2.normal);
    (square > 0.0).then(|| rail + across * (-(inset + n.normal.dot(rail - n.origin)) / square))
}

/// The face of the four-edged face `f` across from its neighbour `from`: the edgeuses of `f`
/// along `from` and along that face, and the face.
fn across(b: &Brep, f: FaceId, from: FaceId) -> Result<Option<(EdgeuseId, EdgeuseId, FaceId)>> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let [u0, u1, u2, u3] = uses.as_slice() else {
        return Ok(None);
    };
    for (ua, ub) in [(*u0, *u2), (*u1, *u3), (*u2, *u0), (*u3, *u1)] {
        if neighbour(b, f, ua)?.is_some_and(|(_, g)| g == from) {
            return Ok(neighbour(b, f, ub)?.map(|(_, g)| (ua, ub, g)));
        }
    }
    Ok(None)
}

/// Whether the cavity stops before the inset of `f1`, the face beside the strip `p` that is not
/// open: the face `q` across `f1` from `p` leaves none of it. `f2` is the open face, `n1` and
/// `n2` the planes of `f1` and `f2`, and `rail` a point of the edge between `p` and `f2`.
///
/// The inset of `f1` starts at `z`, where it meets the open plane, and runs towards `q`. None
/// of it is left where `q` turns a convex corner, `z` is within the wall of `q` and, where `q` turns a reflex corner into
/// the face `r` beyond it, within the wall of `r` too: past such a corner the cavity is what is
/// deep enough for either. A round between `f1` and a flat `q`, out of the material, only takes
/// from the cavity, so the flat speaks for it. The opening must remain: the inset of `q` or of
/// `r` meets the open plane on the open face. `false` where any of this cannot be told.
fn stops_before(
    b: &Brep,
    p: FaceId,
    [f1, f2]: [FaceId; 2],
    [n1, n2]: [Plane; 2],
    rail: Point3,
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let tolerance = b.tolerance();
    let Some(z) = meet_on_open(rail, n1, n2, d) else {
        return Ok(false);
    };
    let Some((start, _, mut q)) = across(b, f1, p)? else {
        return Ok(false);
    };
    let mut from = f1;
    if plane(b, q)?.is_none() {
        let Some((_, to, flat)) = across(b, q, f1)? else {
            return Ok(false);
        };
        // the flat leaves the round short of `f1`: a corner of the material taken off
        let Some(tip) = end_point(b, to)? else {
            return Ok(false);
        };
        if n1.normal.dot(tip - n1.origin) >= -tolerance {
            return Ok(false);
        }
        (from, q) = (q, flat);
    }
    let Some(side) = plane(b, q)? else {
        return Ok(false);
    };
    // at a reflex corner the wall of `q` takes nothing from the inset of `f1`
    let Some(start) = end_point(b, start)? else {
        return Ok(false);
    };
    if side.normal.dot(start - side.origin) > tolerance {
        return Ok(false);
    }
    let inset = |g| if unmoved.contains(&g) { 0.0 } else { d };
    let within = |s: Plane, g, x: Point3| s.normal.dot(x - s.origin) >= -inset(g) - tolerance;
    if !within(side, q, z) {
        return Ok(false);
    }
    let Some((near, far, r)) = across(b, q, from)? else {
        return Ok(false);
    };
    let (Some(corner), Some(tip)) = (end_point(b, near)?, end_point(b, far)?) else {
        return Ok(false);
    };
    let beyond = plane(b, r)?;
    if let Some(beyond) = beyond {
        let reflex = beyond.normal.dot(corner - beyond.origin) > tolerance;
        if reflex && !within(beyond, r, z) {
            return Ok(false);
        }
    } else if n1.normal.dot(tip - n1.origin) > tolerance - d {
        // a round that reaches past the inset of `f1` bounds the cavity there itself
        return Ok(false);
    }
    for (s, g) in [(Some(side), q), (beyond, r)] {
        let Some(x) = s.and_then(|s| meet_on_open(rail, s, n2, inset(g))) else {
            continue;
        };
        if inside_sides(b, p, f2, x, n1.normal.cross(n2.normal), d, unmoved)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the line where the inset of `n1` by `d` meets the plane `n2` of the open face `open`
/// is on that face, or on it carried on behind the strip `p`: `rail` is a point of the edge
/// between the two, a reflex one, and where `d` is less than its distance from `n1` the line
/// lies past it, inside the material, short of where the inset of `p` meets the plane. The
/// opening then reaches in under the strip as it does at an inset at which the strip keeps a
/// width. The line must be short of the face's other side ([`inside_sides`]). `false` where
/// that cannot be told.
fn meets_open_face(
    b: &Brep,
    p: FaceId,
    open: FaceId,
    [n1, n2]: [Plane; 2],
    rail: Point3,
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let Some(x) = meet_on_open(rail, n1, n2, d) else {
        return Ok(false);
    };
    inside_sides(b, p, open, x, n1.normal.cross(n2.normal), d, unmoved)
}

/// Whether `x`, on the open face `open` carried past the strip `p`, lies farther than `d`
/// inside each inset face beside `open` that runs along `along`. A wall that rises from the
/// open face at a reflex edge moves away from the opening, so `x` need only be in front of it,
/// and the inset of the wall must reach the open plane ([`rising_inset_reaches`]). `false`
/// where that cannot be told.
fn inside_sides(
    b: &Brep,
    p: FaceId,
    open: FaceId,
    x: Point3,
    along: Vec3,
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let tolerance = b.tolerance();
    let Some(fu) = face2::outer_faceuse(b, open)? else {
        return Ok(false);
    };
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(false);
    };
    let Some(top) = plane(b, open)? else {
        return Ok(false);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let mut p_rail = None;
    for &u in &uses {
        if neighbour(b, open, u)?.is_some_and(|(_, g)| g == p) {
            p_rail = Some(u);
        }
    }
    let Some(p_rail) = p_rail else {
        return Ok(false);
    };
    let mut bounded = false;
    for u in uses {
        let Some((_, g)) = neighbour(b, open, u)? else {
            return Ok(false);
        };
        if g == p {
            continue;
        }
        let Some(side) = plane(b, g)? else {
            return Ok(false);
        };
        // an end of the section, not a side of it
        if side.normal.dot(along).abs() > gamma(64) {
            continue;
        }
        let ahead = side.normal.dot(x - side.origin);
        let rises = match end_point(b, p_rail)? {
            Some(at) => side.normal.dot(at - side.origin) > tolerance,
            None => return Ok(false),
        };
        let clear = if rises {
            let Some(foot) = end_point(b, u)? else {
                return Ok(false);
            };
            ahead > tolerance && rising_inset_reaches(b, g, side, [open, p], top, foot, d, unmoved)?
        } else {
            ahead < -d - tolerance
        };
        if unmoved.contains(&g) || !clear {
            return Ok(false);
        }
        bounded = true;
    }
    Ok(bounded)
}

/// Whether the inset of the wall `g` (plane `side`), which rises from the open face at `foot`,
/// still bounds the cavity where it meets the open plane `top`. Where `g` leans back over a
/// thin wall, the inset of a face behind it can cross that of `g` above the open plane, and the
/// cavity ends at the crossing. So the meeting line must be inside the insets of the first face
/// on from `g` that has the opening behind it, however many short ones lie between, and of the
/// face across that one, which `g`'s inset meets where the face between has none left. Of a wall that does not lean back this needs no
/// answer from faces that cannot be told, as the insets then part towards the opening. `false`
/// where it cannot be told.
#[allow(clippy::too_many_arguments)]
fn rising_inset_reaches(
    b: &Brep,
    g: FaceId,
    side: Plane,
    skip: [FaceId; 2],
    top: Plane,
    foot: Point3,
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    let tolerance = b.tolerance();
    let along = side.normal.cross(top.normal);
    let leans = side.normal.dot(top.normal) > gamma(64);
    let (Some(meets), Some(fu)) = (
        meet_on_open(foot, side, top, d),
        face2::outer_faceuse(b, g)?,
    ) else {
        return Ok(false);
    };
    for &lu in &b.faceuse(fu)?.loopuses {
        for u in eu::loopuse_edgeuses(b, lu)? {
            let Some((_, next)) = neighbour(b, g, u)? else {
                return Ok(false);
            };
            let an_end = |r: Plane| r.normal.dot(along).abs() > gamma(64);
            if skip.contains(&next) || plane(b, next)?.is_some_and(an_end) {
                continue;
            }
            let (mut from, mut r) = (g, next);
            let mut last = false;
            // a step goes on to another face of the section, so there are no more than faces
            for _ in 0..b.faces().len() {
                // the face across a round speaks for the round, and of a face the opening is
                // in front of (over a window) the wall is on the other side
                let behind = plane(b, r)?.filter(|behind| {
                    !an_end(*behind) && behind.normal.dot(foot - behind.origin) < -tolerance
                });
                if let Some(behind) = behind {
                    let inset = if unmoved.contains(&r) { 0.0 } else { d };
                    if behind.normal.dot(meets - behind.origin) >= -inset - tolerance {
                        return Ok(false);
                    }
                }
                if last {
                    break;
                }
                last = behind.is_some();
                match across(b, r, from)? {
                    Some((_, _, beyond)) if beyond == g || skip.contains(&beyond) => break,
                    Some((_, _, beyond)) => (from, r) = (r, beyond),
                    None if leans => return Ok(false),
                    None => break,
                }
            }
        }
    }
    Ok(true)
}

/// Encloses a stored coordinate by `f64::EPSILON * |x|` so decisions at large absolute
/// coordinates (where 1 ULP can exceed model tolerance) fail acceptance when straddling.
fn ivl_stored(x: f64) -> Interval {
    if !x.is_finite() {
        return Interval::WHOLE;
    }
    coordinate_box(x, f64::EPSILON * x.abs())
}

fn ivl_vec_stored(p: Point3) -> [Interval; 3] {
    [ivl_stored(p.x), ivl_stored(p.y), ivl_stored(p.z)]
}

fn ivl_sub3(a: [Interval; 3], b: [Interval; 3]) -> [Interval; 3] {
    [a[0].sub(b[0]), a[1].sub(b[1]), a[2].sub(b[2])]
}

fn ivl_dot3(a: [Interval; 3], b: [Interval; 3]) -> Interval {
    a[0].mul(b[0]).add(a[1].mul(b[1])).add(a[2].mul(b[2]))
}

fn ivl_cross3(a: [Interval; 3], b: [Interval; 3]) -> [Interval; 3] {
    [
        a[1].mul(b[2]).sub(a[2].mul(b[1])),
        a[2].mul(b[0]).sub(a[0].mul(b[2])),
        a[0].mul(b[1]).sub(a[1].mul(b[0])),
    ]
}

fn ivl_norm_sq3(a: [Interval; 3]) -> Interval {
    a[0].square().add(a[1].square()).add(a[2].square())
}

/// Outward-rounded interval enclosure of the rail weights `(lambda_a, lambda_b)` in the
/// 3-plane corner basis `(n_a, n_b, n_c)` solving
/// `delta = lambda_a * n_a + lambda_b * n_b + lambda_c * n_c`.
/// Returns `None` if the enclosed determinant approaches zero or any bound is non-finite.
fn corner_rail_weights_box(
    delta: [Interval; 3],
    n_a: [Interval; 3],
    n_b: [Interval; 3],
    n_c: [Interval; 3],
    min_det: f64,
) -> Option<[Interval; 2]> {
    let c_bc = ivl_cross3(n_b, n_c);
    let det = ivl_dot3(n_a, c_bc);
    if !det.is_finite() || (det.lo <= min_det && det.hi >= -min_det) {
        return None;
    }
    let la = ivl_dot3(delta, c_bc).div(det);
    let lb = ivl_dot3(delta, ivl_cross3(n_c, n_a)).div(det);
    (la.is_finite() && lb.is_finite()).then_some([la, lb])
}

/// Outward-rounded interval enclosure of `V(d) - center`, where `V(d)` is the intersection
/// of three planes inset inward by `d`: `n_i . (V - o_i) = -d`.
/// Returns `None` if the enclosed determinant approaches zero or any bound is non-finite.
fn intersect_three_planes_centered_box(
    p1: Plane,
    p2: Plane,
    p3: Plane,
    center: [Interval; 3],
    d: f64,
    min_det: f64,
) -> Option<[Interval; 3]> {
    let n1 = ivl_vec_stored(p1.normal);
    let n2 = ivl_vec_stored(p2.normal);
    let n3 = ivl_vec_stored(p3.normal);
    let c23 = ivl_cross3(n2, n3);
    let det = ivl_dot3(n1, c23);
    if !det.is_finite() || (det.lo <= min_det && det.hi >= -min_det) {
        return None;
    }
    let d_ivl = Interval::point(d);
    let rhs1 = ivl_dot3(n1, ivl_sub3(ivl_vec_stored(p1.origin), center)).sub(d_ivl);
    let rhs2 = ivl_dot3(n2, ivl_sub3(ivl_vec_stored(p2.origin), center)).sub(d_ivl);
    let rhs3 = ivl_dot3(n3, ivl_sub3(ivl_vec_stored(p3.origin), center)).sub(d_ivl);
    let c31 = ivl_cross3(n3, n1);
    let c12 = ivl_cross3(n1, n2);
    let num = [
        c23[0].mul(rhs1).add(c31[0].mul(rhs2)).add(c12[0].mul(rhs3)),
        c23[1].mul(rhs1).add(c31[1].mul(rhs2)).add(c12[1].mul(rhs3)),
        c23[2].mul(rhs1).add(c31[2].mul(rhs2)).add(c12[2].mul(rhs3)),
    ];
    let delta = [num[0].div(det), num[1].div(det), num[2].div(det)];
    (delta[0].is_finite() && delta[1].is_finite() && delta[2].is_finite()).then_some(delta)
}

struct NeighbourRun {
    face: FaceId,
    plane: Plane,
    edges: Vec<(EdgeId, EdgeuseId)>,
}

/// Eliminates a convex spherical strip bounded by four cyclic runs of planar neighbours
/// (`[N_a, N_c, N_b, N_d]`, allowing seam-split multi-edge runs along a rail) when:
/// 1. The oriented boundary trims identify this specific spherical face as the ridge-facing
///    component lying on the material side of all four planes (ruling out both the
///    complementary exterior of the loop and any large surviving component on the opposite
///    side of the sphere bounded by the same four planes), and
/// 2. Rounding-safe interval enclosures certify that at `d = 0` the un-trimmed ridge stood
///    outside `B(C, R + tol)` while at `d` the inset ridge segment `[V_c(d), V_d(d)]` lies
///    inside `B(C, R - d + tol)` with strictly positive rail weights `(lambda_a, lambda_b)`
///    at both ridge corners (#34026).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn spherical_strip_rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    fu: crate::topology::FaceuseId,
    uses: &[EdgeuseId],
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<Eliminated>> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::vertex;

    let Some(surface) = face2::surface(b, p)? else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sph) = surface.kind() else {
        return Ok(None);
    };
    let center = sph.base().position.origin();
    let radius = sph.radius();
    let tol = b.tolerance();
    if !(radius.is_finite() && radius > tol && radius - d > tol) {
        return Ok(None);
    }
    // Verify the sphere face is convex outward (normal points away from `center`).
    let uv = b.face(p)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let surf_n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    if (at - center).dot(surf_n * sense) <= 0.0 {
        return Ok(None);
    }

    // Group cyclic loop uses into maximal consecutive runs sharing the same planar neighbour.
    let mut runs: Vec<NeighbourRun> = Vec::new();
    for &u in uses {
        k.check_cancelled(OP)?;
        let Some((e, adj)) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        if unmoved.contains(&adj) {
            return Ok(None);
        }
        let Some(pl) = plane(b, adj)? else {
            return Ok(None);
        };
        if let Some(last) = runs.last_mut() {
            if last.face == adj {
                last.edges.push((e, u));
                continue;
            }
        }
        runs.push(NeighbourRun {
            face: adj,
            plane: pl,
            edges: vec![(e, u)],
        });
    }
    if runs.len() > 1 && runs.first().map(|r| r.face) == runs.last().map(|r| r.face) {
        if let Some(tail) = runs.pop() {
            let mut merged = tail.edges;
            if let Some(first) = runs.first_mut() {
                merged.append(&mut first.edges);
                first.edges = merged;
            }
        }
    }
    let [r0, r1, r2, r3] = runs.as_slice() else {
        return Ok(None);
    };
    let four = [r0, r1, r2, r3];
    // All four neighbouring planar faces must be distinct.
    for (i, ri) in four.iter().enumerate() {
        for rj in four.iter().skip(i + 1) {
            if ri.face == rj.face {
                return Ok(None);
            }
        }
    }
    // Any internal vertex splitting a multi-edge run must be a 2-valent seam vertex.
    for run in &four {
        let mut iter = run.edges.iter();
        let Some(mut prev) = iter.next() else {
            return Ok(None);
        };
        for cur in iter {
            let e0 = prev.0;
            let e1 = cur.0;
            let v0s = edge::start_vertex(b, e0)?;
            let v0e = edge::end_vertex(b, e0)?;
            let v1s = edge::start_vertex(b, e1)?;
            let v1e = edge::end_vertex(b, e1)?;
            let shared = [v0s, v0e]
                .into_iter()
                .flatten()
                .find(|&v| v1s == Some(v) || v1e == Some(v));
            let Some(v_mid) = shared else {
                return Ok(None);
            };
            if vertex::edges(b, v_mid, None)?.len() != 2 {
                return Ok(None);
            }
            prev = cur;
        }
    }

    let parallel = det::sin(tan_tol_deg.to_radians());
    let min_det = parallel * 1e-3;
    let center_ivl = ivl_vec_stored(center);
    let r_out_sq = Interval::point(radius).add(Interval::point(tol)).square();
    let r_sq = Interval::point(radius).square();
    let r_in = Interval::point(radius)
        .sub(Interval::point(d))
        .add(Interval::point(tol));
    if !(r_out_sq.is_finite() && r_sq.is_finite() && r_in.is_finite() && r_in.lo > 0.0) {
        return Ok(None);
    }
    let r_in_sq = r_in.square();
    let neg_d_minus_tol = Interval::point(-d).sub(Interval::point(tol));

    // Oriented trims must point strictly into the material half-space of every bounding plane,
    // ruling out any complementary region on the outside of the loop.
    let binormal_opts = eu3::BinormalOptions::default();
    for run in &four {
        for &(e, u) in &run.edges {
            let ivl = edge::interval(b, e)?;
            let mid = 0.5 * (ivl.min() + ivl.max());
            if !mid.is_finite() {
                return Ok(None);
            }
            let eval = eu3::evaluate_binormal(k, b, u, mid, false, &binormal_opts)?;
            if !eval.binormal.x.is_finite()
                || !eval.binormal.y.is_finite()
                || !eval.binormal.z.is_finite()
                || run.plane.normal.dot(eval.binormal) >= -parallel
            {
                return Ok(None);
            }
        }
    }

    for (ra, rb, rc, rd) in [(r0, r2, r1, r3), (r1, r3, r0, r2)] {
        if rc.edges.len() != 1 || rd.edges.len() != 1 {
            continue;
        }
        let p_a = ra.plane;
        let p_b = rb.plane;
        let p_c = rc.plane;
        let p_d = rd.plane;
        if p_a.normal.cross(p_b.normal).length() <= parallel {
            continue;
        }
        let (Some(delta_c_0), Some(delta_d_0), Some(delta_c_d), Some(delta_d_d)) = (
            intersect_three_planes_centered_box(p_a, p_b, p_c, center_ivl, 0.0, min_det),
            intersect_three_planes_centered_box(p_a, p_b, p_d, center_ivl, 0.0, min_det),
            intersect_three_planes_centered_box(p_a, p_b, p_c, center_ivl, d, min_det),
            intersect_three_planes_centered_box(p_a, p_b, p_d, center_ivl, d, min_det),
        ) else {
            continue;
        };
        // At d = 0, both corners of the un-trimmed ridge stood strictly outside B(C, R + tol).
        let d0_sq_c = ivl_norm_sq3(delta_c_0);
        let d0_sq_d = ivl_norm_sq3(delta_d_0);
        if !(d0_sq_c.is_finite()
            && d0_sq_d.is_finite()
            && d0_sq_c.lo > r_out_sq.hi
            && d0_sq_d.lo > r_out_sq.hi)
        {
            continue;
        }
        // End caps must not have crossed each other along the inset ridge.
        let n_a_ivl = ivl_vec_stored(p_a.normal);
        let n_b_ivl = ivl_vec_stored(p_b.normal);
        let n_c_ivl = ivl_vec_stored(p_c.normal);
        let n_d_ivl = ivl_vec_stored(p_d.normal);
        let cap_d_at_vc = ivl_dot3(
            n_d_ivl,
            ivl_sub3(delta_c_d, ivl_sub3(ivl_vec_stored(p_d.origin), center_ivl)),
        );
        let cap_c_at_vd = ivl_dot3(
            n_c_ivl,
            ivl_sub3(delta_d_d, ivl_sub3(ivl_vec_stored(p_c.origin), center_ivl)),
        );
        if !(cap_d_at_vc.is_finite()
            && cap_c_at_vd.is_finite()
            && cap_d_at_vc.hi <= neg_d_minus_tol.lo
            && cap_c_at_vd.hi <= neg_d_minus_tol.lo)
        {
            continue;
        }
        // Conic optimality at both ridge ends: strictly positive enclosed rail weights
        // `(lambda_a, lambda_b)` in each 3-plane corner basis `(n_a, n_b, n_cap)`.
        let (Some([la_c, lb_c]), Some([la_d, lb_d])) = (
            corner_rail_weights_box(delta_c_d, n_a_ivl, n_b_ivl, n_c_ivl, min_det),
            corner_rail_weights_box(delta_d_d, n_a_ivl, n_b_ivl, n_d_ivl, min_det),
        ) else {
            continue;
        };
        if !(la_c.lo > 0.0 && lb_c.lo > 0.0 && la_d.lo > 0.0 && lb_d.lo > 0.0) {
            continue;
        }
        // Rounding-safe ball containment certificate: both ridge endpoints' enclosed upper
        // bounds lie within `B(C, R - d + tol)`. If rounding straddles the threshold, retain.
        let dd_sq_c = ivl_norm_sq3(delta_c_d);
        let dd_sq_d = ivl_norm_sq3(delta_d_d);
        if !(dd_sq_c.is_finite()
            && dd_sq_d.is_finite()
            && dd_sq_c.hi <= r_in_sq.lo
            && dd_sq_d.hi <= r_in_sq.lo)
        {
            continue;
        }

        // Component certificate: prove this specific spherical face is the ridge-facing
        // component crushed between `H_a(d)` and `H_b(d)`, and NOT a large complementary
        // component on the far side of the sphere bounded by the same four planes.
        //
        // 1. Both cap arcs must lie strictly inside the open `< pi` polar cap facing
        //    `V_cap(0)` (`(P - C) . (V_cap(0) - C) > R^2` at both ends and the arc midpoint)
        //    and their midpoints must lie strictly inside `H_a^- ∩ H_b^-`.
        let mut caps_facing_ridge = true;
        for (cap_run, delta_cap_0) in [(rc, delta_c_0), (rd, delta_d_0)] {
            let Some(&(e_cap, _)) = cap_run.edges.first() else {
                caps_facing_ridge = false;
                break;
            };
            let Some(curve) = edge::curve(b, e_cap)?.cloned() else {
                caps_facing_ridge = false;
                break;
            };
            let ivl = edge::interval(b, e_cap)?;
            let mid = 0.5 * (ivl.min() + ivl.max());
            if !mid.is_finite() {
                caps_facing_ridge = false;
                break;
            }
            let mid_pt = curve.evaluate_point(k, mid)?;
            if p_a.normal.dot(mid_pt - p_a.origin) >= -tol
                || p_b.normal.dot(mid_pt - p_b.origin) >= -tol
            {
                caps_facing_ridge = false;
                break;
            }
            let mut pts = vec![mid_pt];
            for v in [edge::start_vertex(b, e_cap)?, edge::end_vertex(b, e_cap)?]
                .into_iter()
                .flatten()
            {
                pts.push(b.vertex(v)?.point);
            }
            if pts.len() < 3 {
                caps_facing_ridge = false;
                break;
            }
            for pt in pts {
                let polar = ivl_dot3(ivl_sub3(ivl_vec_stored(pt), center_ivl), delta_cap_0);
                if !(polar.is_finite() && polar.lo > r_sq.hi) {
                    caps_facing_ridge = false;
                    break;
                }
            }
            if !caps_facing_ridge {
                break;
            }
        }
        if !caps_facing_ridge {
            continue;
        }

        // 2. Both rail runs must lie on the ridge-facing semicircle of their circle
        //    (`(P - C) . w_rail < 0` where `w_rail` lies in the rail plane, perpendicular
        //    to the ridge, pointing into the other rail's material side), be non-tangent,
        //    and keep every vertex strictly on the other rail's material side.
        let ab = ivl_dot3(n_a_ivl, n_b_ivl);
        let w_a_ivl = [
            ab.mul(n_a_ivl[0]).sub(n_b_ivl[0]),
            ab.mul(n_a_ivl[1]).sub(n_b_ivl[1]),
            ab.mul(n_a_ivl[2]).sub(n_b_ivl[2]),
        ];
        let w_b_ivl = [
            ab.mul(n_b_ivl[0]).sub(n_a_ivl[0]),
            ab.mul(n_b_ivl[1]).sub(n_a_ivl[1]),
            ab.mul(n_b_ivl[2]).sub(n_a_ivl[2]),
        ];
        let mut rails_ok = true;
        for (rail_run, other_plane, w_ivl) in [(&ra.edges, p_b, w_a_ivl), (&rb.edges, p_a, w_b_ivl)]
        {
            for &(e, u) in rail_run {
                if eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)? {
                    rails_ok = false;
                    break;
                }
                let Some(curve) = edge::curve(b, e)?.cloned() else {
                    rails_ok = false;
                    break;
                };
                let ivl = edge::interval(b, e)?;
                let mid = 0.5 * (ivl.min() + ivl.max());
                if !mid.is_finite() {
                    rails_ok = false;
                    break;
                }
                let mid_pt = curve.evaluate_point(k, mid)?;
                let mut pts = vec![mid_pt];
                for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
                    .into_iter()
                    .flatten()
                {
                    let pt = b.vertex(v)?.point;
                    if other_plane.normal.dot(pt - other_plane.origin) >= -tol {
                        rails_ok = false;
                        break;
                    }
                    pts.push(pt);
                }
                if !rails_ok || pts.len() < 3 {
                    rails_ok = false;
                    break;
                }
                for pt in pts {
                    let side = ivl_dot3(ivl_sub3(ivl_vec_stored(pt), center_ivl), w_ivl);
                    if !(side.is_finite() && side.hi < 0.0) {
                        rails_ok = false;
                        break;
                    }
                }
                if !rails_ok {
                    break;
                }
            }
            if !rails_ok {
                break;
            }
        }
        if !rails_ok {
            continue;
        }

        let Some(&(e_a0, _)) = ra.edges.first() else {
            continue;
        };
        let Some(&(e_b0, _)) = rb.edges.first() else {
            continue;
        };
        let mut extras = Vec::new();
        for &(extra, _) in ra.edges.iter().skip(1) {
            extras.push((e_a0, extra));
        }
        for &(extra, _) in rb.edges.iter().skip(1) {
            extras.push((e_b0, extra));
        }
        if extras.is_empty() {
            return Ok(Some(Eliminated::Mated([e_a0, e_b0])));
        }
        return Ok(Some(Eliminated::MatedSplit {
            rails: [e_a0, e_b0],
            extras,
        }));
    }
    Ok(None)
}

/// The line of face `f`'s meridian about the axis through `origin` along the unit `axis`,
/// as a [`Plane`] of the half-plane (x the distance from the axis, z the height along it, y
/// zero) with its normal out of the material; `None` for a face that is no plane, cylinder
/// or cone about that axis ([`Meridian`]), or whose surface at the middle of its parameters
/// is not on that line at a positive distance from the axis (a cone's other nappe).
fn meridian_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    ang_tol: f64,
) -> Result<Option<Plane>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(line) = Meridian::of(surface, origin, axis, b.tolerance(), ang_tol) else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let from = at - origin;
    let height = from.dot(axis);
    let radial = from - axis * height;
    let r = radial.length();
    // off the line by no more than the tolerance; a plane's point may lie on the axis
    let off = (line.n.0 * r + line.n.1 * height - line.c).abs();
    if off.is_nan() || off > b.tolerance() {
        return Ok(None);
    }
    let away = if r > 0.0 { normal.dot(radial) / r } else { 0.0 };
    let out = (line.n.0 * away + line.n.1 * normal.dot(axis)) * sense;
    if out.is_nan() || out == 0.0 {
        return Ok(None);
    }
    let sign = out.signum();
    Ok(Some(Plane {
        origin: Point3::new(line.n.0 * line.c, 0.0, line.n.1 * line.c),
        normal: Vec3::new(sign * line.n.0, 0.0, sign * line.n.1),
    }))
}

/// The distance from the axis of the point where the insets by `d` of the meridian lines
/// `a` and `b` ([`meridian_plane`]) cross; `None` where they are parallel or it is not
/// finite.
fn crossing_radius(a: Plane, b: Plane, d: f64) -> Option<f64> {
    let det = a.normal.x * b.normal.z - a.normal.z * b.normal.x;
    let (ca, cb) = (a.normal.dot(a.origin) - d, b.normal.dot(b.origin) - d);
    let r = (ca * b.normal.z - cb * a.normal.z) / det;
    r.is_finite().then_some(r)
}

/// A meridian curve in the half-plane `(r, z)` (`r >= 0`, `z` along the axis) with unit
/// outward normal pointing out of the material.
#[derive(Clone, Copy)]
enum MeridianCurve {
    /// A plane, cylinder or cone: straight line `n · (r, z) = n · origin` in the meridian
    /// half-plane (stored with `y = 0`).
    Line(Plane),
    /// A sphere centred on the axis at `(0, z_c)` of radius `radius`; `outward` is `+1` for a
    /// solid ball (inset shrinks the radius) and `-1` for a spherical cavity (inset grows it).
    Circle { z_c: f64, radius: f64, outward: f64 },
}

impl MeridianCurve {
    /// Signed distance of meridian point `(r, z)` from this curve's inset by `d`, negative on
    /// the material side and positive outside.
    fn signed_distance(self, (r, z): (f64, f64), d: f64) -> Option<f64> {
        let value = match self {
            Self::Line(p) => p.normal.x * r + p.normal.z * z - (p.normal.dot(p.origin) - d),
            Self::Circle {
                z_c,
                radius,
                outward,
            } => {
                let r_d = radius - outward * d;
                if !r_d.is_finite() || r_d <= 0.0 {
                    return None;
                }
                outward * (det::hypot(r, z - z_c) - r_d)
            }
        };
        value.is_finite().then_some(value)
    }

    /// Outward unit normal in the `(r, z)` meridian plane (stored with `y = 0`) at `(r, z)`.
    fn normal_at(self, (r, z): (f64, f64)) -> Option<Vec3> {
        match self {
            Self::Line(p) => Some(p.normal),
            Self::Circle { z_c, outward, .. } => {
                let dz = z - z_c;
                let len = det::hypot(r, dz);
                if !len.is_finite() || len <= 0.0 {
                    return None;
                }
                Some(Vec3::new(outward * r / len, 0.0, outward * dz / len))
            }
        }
    }
}

/// Whether `strip_n` lies strictly inside the convex wedge spanned by unit meridian normals
/// `n1` and `n2` (all with `y = 0`), with `n1` and `n2` separated by more than `parallel`.
fn wedge_contains(strip_n: Vec3, n1: Vec3, n2: Vec3, parallel: f64) -> bool {
    let sine = n1.cross(n2).length();
    if !sine.is_finite() || sine <= parallel {
        return false;
    }
    let g = n1.dot(n2);
    let across = 1.0 - g * g;
    if !across.is_finite() || across <= 0.0 {
        return false;
    }
    let (c1, c2) = (strip_n.dot(n1), strip_n.dot(n2));
    let a = (c1 - g * c2) / across;
    let b = (c2 - g * c1) / across;
    a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0
}

/// A face's meridian curve about `(origin, axis)`: a straight meridian line (plane, cylinder
/// or cone) or a circle centred on the axis (a coaxial sphere).
fn meridian_curve(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    ang_tol: f64,
) -> Result<Option<MeridianCurve>> {
    if let Some(line) = meridian_plane(k, b, f, origin, axis, ang_tol)? {
        return Ok(Some(MeridianCurve::Line(line)));
    }
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(AnalyticSupport::Sphere { placement, radius }) = AnalyticSupport::of(surface) else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let centre = placement.origin();
    let from_origin = centre - origin;
    let z_c = from_origin.dot(axis);
    let radial_off = (from_origin - axis * z_c).length();
    if !radial_off.is_finite()
        || radial_off > tolerance
        || !radius.is_finite()
        || radius <= tolerance
    {
        return Ok(None);
    }
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let from_centre = at - centre;
    let dist = from_centre.length();
    if !dist.is_finite() || dist <= tolerance || (dist - radius).abs() > tolerance {
        return Ok(None);
    }
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let out = normal.dot(from_centre) / dist * sense;
    if !out.is_finite() || out.abs() <= 0.5 {
        return Ok(None);
    }
    Ok(Some(MeridianCurve::Circle {
        z_c,
        radius,
        outward: out.signum(),
    }))
}

/// The `(r, z)` meridian coordinates of a point on an edge shared by `p` and `other`.
fn rail_meridian_point(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    other: FaceId,
    origin: Point3,
    axis: Vec3,
) -> Result<Option<(f64, f64)>> {
    for e in face4::edges(b, p, None, false, None)? {
        let across = edge::faces(b, e, None)?;
        if !across.contains(&other) {
            continue;
        }
        let point = if let (Some(v), _) | (_, Some(v)) = edge::start_end_vertices(b, e)? {
            crate::topology::vertex::point(b, v)?
        } else if let Some(curve) = edge::curve(b, e)? {
            let ivl = edge::interval(b, e)?;
            curve.evaluate_point(k, ivl.mid())?
        } else {
            continue;
        };
        let from = point - origin;
        let z = from.dot(axis);
        let r = (from - axis * z).length();
        if r.is_finite() && z.is_finite() {
            return Ok(Some((r, z)));
        }
    }
    Ok(None)
}

/// Intersect meridian line `line` and meridian circle `circle` at inset `d` on the signed
/// branch `branch` (`-1.0` or `+1.0` along the line's unit tangent `(-nz, nx)`).
fn line_circle_branch(
    line: Plane,
    z_c: f64,
    radius: f64,
    outward: f64,
    d: f64,
    branch: f64,
    tolerance: f64,
) -> Option<(f64, f64)> {
    let r_d = radius - outward * d;
    if !r_d.is_finite() || r_d <= tolerance {
        return None;
    }
    let c_d = line.normal.dot(line.origin) - d;
    let signed = line.normal.z * z_c - c_d;
    let disc = r_d * r_d - signed * signed;
    if !disc.is_finite() || disc <= 0.0 {
        return None;
    }
    let half_chord = disc.sqrt();
    let foot_r = -signed * line.normal.x;
    let foot_z = z_c - signed * line.normal.z;
    let r = foot_r + branch * half_chord * (-line.normal.z);
    let z = foot_z + branch * half_chord * line.normal.x;
    (r.is_finite() && z.is_finite()).then_some((r, z))
}

/// Intersect two coaxial meridian circles at inset `d` in the half-plane `r > 0`.
fn circle_circle_meet(
    (z1, r1, out1): (f64, f64, f64),
    (z2, r2, out2): (f64, f64, f64),
    d: f64,
    tolerance: f64,
) -> Option<(f64, f64)> {
    let dz = z2 - z1;
    let r1_d = r1 - out1 * d;
    let r2_d = r2 - out2 * d;
    if !dz.is_finite()
        || dz.abs() <= tolerance
        || !r1_d.is_finite()
        || !r2_d.is_finite()
        || r1_d <= tolerance
        || r2_d <= tolerance
    {
        return None;
    }
    let z = 0.5 * (z1 + z2) + (r1_d * r1_d - r2_d * r2_d) / (2.0 * dz);
    let r_sq = r1_d * r1_d - (z - z1) * (z - z1);
    if !r_sq.is_finite() || r_sq <= 0.0 {
        return None;
    }
    let r = r_sq.sqrt();
    (r.is_finite() && z.is_finite()).then_some((r, z))
}

/// The `(r, z)` intersection of two meridian lines at inset `d`.
fn line_line_meet(a: Plane, b: Plane, d: f64) -> Option<(f64, f64)> {
    let det = a.normal.x * b.normal.z - a.normal.z * b.normal.x;
    let (ca, cb) = (a.normal.dot(a.origin) - d, b.normal.dot(b.origin) - d);
    let r = (ca * b.normal.z - cb * a.normal.z) / det;
    let z = (a.normal.x * cb - b.normal.x * ca) / det;
    (r.is_finite() && z.is_finite()).then_some((r, z))
}

/// A circle in the half-plane `(r, z)`: a ball's meridian, its centre on the axis, or a ring
/// round's (a torus), its centre off it. `outward` is `+1` where the material is inside the
/// circle (an inset shrinks it) and `-1` where it is outside.
#[derive(Clone, Copy)]
struct SectionArc {
    centre: (f64, f64),
    radius: f64,
    outward: f64,
}

/// The [`SectionArc`] of face `f` about `(origin, axis)`: a coaxial ball's ([`meridian_curve`]) or
/// a torus's ([`is_torus_about`]); `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries, the surface evaluations and reading a round's section.
fn section_arc(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    ang_tol: f64,
) -> Result<Option<SectionArc>> {
    if let Some(curve) = meridian_curve(k, b, f, origin, axis, ang_tol)? {
        return Ok(match curve {
            MeridianCurve::Circle {
                z_c,
                radius,
                outward,
            } => Some(SectionArc {
                centre: (0.0, z_c),
                radius,
                outward,
            }),
            MeridianCurve::Line(_) => None,
        });
    }
    let (Some(surface), Some(fu)) = (face2::surface(b, f)?, face2::outer_faceuse(b, f)?) else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    if !is_torus_about(surface, origin, axis, tolerance, ang_tol)? {
        return Ok(None);
    }
    let (middle, major, radius) = match AnalyticSupport::of(surface).map(|a| a.implicit()) {
        Some(Implicit::Torus {
            centre,
            major,
            minor,
            ..
        }) => (centre, major, minor),
        _ => match circle_round_torus(surface)? {
            Some((centre, _, major, minor)) => (centre, major, minor),
            None => return Ok(None),
        },
    };
    let centre = (major, (middle - origin).dot(axis));
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let from = surface.evaluate_point(k, uv)? - origin;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let z = from.dot(axis);
    let radial = from - axis * z;
    let r = radial.length();
    let (dr, dz) = (r - centre.0, z - centre.1);
    let dist = det::hypot(dr, dz);
    // the point has to lie on the circle read (a torus that crosses its axis has a second one)
    if dist.is_nan() || dist <= tolerance || r <= tolerance || (dist - radius).abs() > tolerance {
        return Ok(None);
    }
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let out = (normal.dot(radial) / r * dr + normal.dot(axis) * dz) / dist * sense;
    if out.is_nan() || out.abs() <= 0.5 {
        return Ok(None);
    }
    Ok(Some(SectionArc {
        centre,
        radius,
        outward: out.signum(),
    }))
}

/// Closed-section check of a `strip` with a convex rail `q1` on the line `corner` that runs on
/// smoothly, at its rail `q2`, into the circle `arc` (the module notes, "A band that runs on
/// smoothly"): where the inset of `strip` by `d` is empty, the distance from the axis of the point
/// in which the insets of `corner` and `arc` meet beyond it. `None` where some of the strip's inset
/// is left, where the two do not meet, or for any other strip.
#[allow(clippy::too_many_arguments)]
fn smooth_section(
    strip: Plane,
    corner: Plane,
    arc: SectionArc,
    q1: (f64, f64),
    q2: (f64, f64),
    d: f64,
    parallel: f64,
    tolerance: f64,
) -> Option<f64> {
    let point = |(r, z): (f64, f64)| Point3::new(r, 0.0, z);
    let on = |p: Plane, q: (f64, f64)| (point(q) - p.origin).dot(p.normal).abs() <= tolerance;
    if q1.0 <= tolerance || q2.0 <= tolerance {
        return None;
    }
    if !on(strip, q1) || !on(corner, q1) || !on(strip, q2) {
        return None;
    }
    // one normal at q2: the arc's, out of the material, is the strip's
    let centre = point(arc.centre);
    let from_centre = point(q2) - centre;
    if (from_centre.length() - arc.radius).abs() > tolerance {
        return None;
    }
    let normal = from_centre * (arc.outward / arc.radius);
    if strip.normal.cross(normal).length() > parallel || strip.normal.dot(normal) <= 0.0 {
        return None;
    }
    // the rail at q1 convex, and not smooth
    let (_, along) = (point(q2) - point(q1)).length_and_unit()?;
    if along.dot(corner.normal) >= -parallel {
        return None;
    }
    // the strip's inset runs from its corner with `corner`'s to the point q2 moves to
    let start = point(line_line_meet(strip, corner, d)?);
    let end = point(q2) - strip.normal * d;
    let left = (end - start).dot(along);
    if left.is_nan() || left > tolerance {
        return None;
    }
    // beyond it `corner`'s inset cuts the arc's: of its two points there the one nearer `end`
    let radius = arc.radius - arc.outward * d;
    if radius.is_nan() || radius <= tolerance {
        return None;
    }
    let off = (centre - corner.origin).dot(corner.normal) + d;
    let half = radius * radius - off * off;
    if half.is_nan() || half <= 0.0 {
        return None;
    }
    let half = half.sqrt();
    let foot = centre - corner.normal * off;
    let line = Vec3::new(-corner.normal.z, 0.0, corner.normal.x);
    let (a, b) = (foot + line * half, foot - line * half);
    let ridge = if a.distance(end) <= b.distance(end) {
        a
    } else {
        b
    };
    // not where the two only touch
    if (half / radius).is_nan() || half / radius <= parallel {
        return None;
    }
    Some(ridge.x)
}

/// Closed-section check when `strip` is a meridian line between two coaxial meridian curves
/// `n1` and `n2` at least one of which is a coaxial sphere (`MeridianCurve::Circle`).
///
/// Uses the actual rail points `q1` (on `P ∩ N1`) and `q2` (on `P ∩ N2`) to identify the
/// unchamfered ridge branch `q0 ∈ N1(0) ∩ N2(0)` outside `P`, then tracks that same branch
/// to `qd ∈ N1(d) ∩ N2(d)` and verifies that `qd` has crossed onto or inside `P'`'s material
/// side while staying off the axis and non-tangent.
#[allow(clippy::too_many_arguments)]
fn closed_curved_section(
    strip: Plane,
    n1: MeridianCurve,
    n2: MeridianCurve,
    q1: (f64, f64),
    q2: (f64, f64),
    d: f64,
    parallel: f64,
    tolerance: f64,
) -> Option<f64> {
    if q1.0 <= tolerance || q2.0 <= tolerance {
        return None;
    }
    // Each rail must lie on both the strip and its neighbour, strictly inside the other
    // neighbour's material side (convex rim), and non-tangent to the strip.
    let strip_curve = MeridianCurve::Line(strip);
    if strip_curve.signed_distance(q1, 0.0)?.abs() > tolerance
        || n1.signed_distance(q1, 0.0)?.abs() > tolerance
        || strip_curve.signed_distance(q2, 0.0)?.abs() > tolerance
        || n2.signed_distance(q2, 0.0)?.abs() > tolerance
    {
        return None;
    }
    if n2.signed_distance(q1, 0.0)? >= -tolerance || n1.signed_distance(q2, 0.0)? >= -tolerance {
        return None;
    }
    let (n1_at_q1, n2_at_q2) = (n1.normal_at(q1)?, n2.normal_at(q2)?);
    // From each rail, the strip heading toward the other rail must enter that neighbour's
    // material side (convex rail, not a concave undercut whose far rail happens to lie on
    // the material side of the curved neighbour).
    let step = Vec3::new(q2.0 - q1.0, 0.0, q2.1 - q1.1);
    if step.dot(n1_at_q1) >= -tolerance || (-step).dot(n2_at_q2) >= -tolerance {
        return None;
    }
    if strip.normal.cross(n1_at_q1).length() <= parallel
        || strip.normal.cross(n2_at_q2).length() <= parallel
    {
        return None;
    }
    let mid = (0.5 * (q1.0 + q2.0), 0.5 * (q1.1 + q2.1));
    let eval_branch = |dist: f64, branch: f64| -> Option<(f64, f64)> {
        match (n1, n2) {
            (
                MeridianCurve::Line(l),
                MeridianCurve::Circle {
                    z_c,
                    radius,
                    outward,
                },
            )
            | (
                MeridianCurve::Circle {
                    z_c,
                    radius,
                    outward,
                },
                MeridianCurve::Line(l),
            ) => line_circle_branch(l, z_c, radius, outward, dist, branch, tolerance),
            (
                MeridianCurve::Circle {
                    z_c: z1,
                    radius: r1,
                    outward: o1,
                },
                MeridianCurve::Circle {
                    z_c: z2,
                    radius: r2,
                    outward: o2,
                },
            ) => (branch > 0.0)
                .then(|| circle_circle_meet((z1, r1, o1), (z2, r2, o2), dist, tolerance))
                .flatten(),
            (MeridianCurve::Line(_), MeridianCurve::Line(_)) => None,
        }
    };
    let mut best: Option<(f64, f64)> = None;
    for branch in [-1.0_f64, 1.0_f64] {
        let Some(q0) = eval_branch(0.0, branch) else {
            continue;
        };
        if q0.0 <= tolerance {
            continue;
        }
        let Some(sd0) = strip_curve.signed_distance(q0, 0.0) else {
            continue;
        };
        if sd0 <= tolerance {
            continue;
        }
        let (Some(m1), Some(m2)) = (n1.normal_at(q0), n2.normal_at(q0)) else {
            continue;
        };
        if !wedge_contains(strip.normal, m1, m2, parallel) {
            continue;
        }
        let dist_mid = det::hypot(q0.0 - mid.0, q0.1 - mid.1);
        if best.is_none_or(|(d_best, _)| dist_mid < d_best) {
            best = Some((dist_mid, branch));
        }
    }
    let (_, branch) = best?;
    let qd = eval_branch(d, branch)?;
    if qd.0 <= tolerance {
        return None;
    }
    let (m1_d, m2_d) = (n1.normal_at(qd)?, n2.normal_at(qd)?);
    if !wedge_contains(strip.normal, m1_d, m2_d, parallel) {
        return None;
    }
    if strip_curve.signed_distance(qd, d)? > tolerance {
        return None;
    }
    // For a line neighbour beside a sphere, also confirm that the strip's inset crossing with
    // the line neighbour is no longer strictly inside the sphere's material side.
    match (n1, n2) {
        (MeridianCurve::Line(l), c @ MeridianCurve::Circle { .. })
        | (c @ MeridianCurve::Circle { .. }, MeridianCurve::Line(l)) => {
            let p_meet_l = line_line_meet(strip, l, d)?;
            if c.signed_distance(p_meet_l, d)? < -tolerance {
                return None;
            }
        }
        _ => {}
    }
    Some(qd.0)
}

/// Certify a face without an analytic cone/cylinder/plane label (such as a chamfer cone
/// stored as a surface of revolution or procedural blend) as a coaxial meridian line through
/// its two rail points `q1` and `q2`, proved on the exact implicit cone or plane via
/// [`lies_on`].
fn certified_meridian_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    q1: (f64, f64),
    q2: (f64, f64),
) -> Result<Option<Plane>> {
    let tolerance = b.tolerance();
    let (dr, dz) = (q2.0 - q1.0, q2.1 - q1.1);
    let len = det::hypot(dr, dz);
    if !len.is_finite() || len <= tolerance {
        return Ok(None);
    }
    let (nx, nz) = (-dz / len, dr / len);
    let c = nx * q1.0 + nz * q1.1;
    let implicit = if dz.abs() <= crate::math::EFF_ZERO * (1.0 + len) {
        Implicit::Plane {
            origin: origin + axis * q1.1,
            normal: axis,
        }
    } else {
        Implicit::Cone {
            origin: origin + axis * q1.1,
            axis,
            radius: q1.0,
            tan_angle: dr / dz,
        }
    };
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
        return Ok(None);
    };
    k.check_cancelled("offset::offset_executive::eliminated_strip::certified_meridian_plane")?;
    let extra = surface.procedural_blend().map_or(0.0, |pb| pb.bound());
    if !extra.is_finite() || extra < 0.0 || extra > tolerance {
        return Ok(None);
    }
    let on = lies_on(&form, &implicit)?
        || off_surface_bound(&form, &implicit, &form)?.is_some_and(|bound| bound <= tolerance);
    if !on {
        return Ok(None);
    }
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let from = at - origin;
    let height = from.dot(axis);
    let radial = from - axis * height;
    let r = radial.length();
    let off = (nx * r + nz * height - c).abs();
    if off.is_nan() || off > tolerance {
        return Ok(None);
    }
    let away = if r > 0.0 { normal.dot(radial) / r } else { 0.0 };
    let out = (nx * away + nz * normal.dot(axis)) * sense;
    if out.is_nan() || out == 0.0 {
        return Ok(None);
    }
    let sign = out.signum();
    Ok(Some(Plane {
        origin: Point3::new(nx * c, 0.0, nz * c),
        normal: Vec3::new(sign * nx, 0.0, sign * nz),
    }))
}

/// Where the first of `faces` is a surface of revolution between the other two, all three
/// planes, cylinders, cones or coaxial spheres about one axis (with the band itself a plane,
/// cylinder or cone), and its inset by `d` is empty between theirs (the module notes, "Bands
/// of revolution"): the distance from the axis of the ridge of the neighbours' insets, zero
/// or less where it has passed the axis. `None` for any other faces.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
fn closed_section(
    k: &Kernel,
    b: &Brep,
    faces: [FaceId; 3],
    d: f64,
    tan_tol_deg: f64,
) -> Result<Option<f64>> {
    let [p, f1, f2] = faces;
    let Some((origin, axis)) = band_axis(b, faces)? else {
        return Ok(None);
    };
    let ang_tol = Meridian::axis_tol(b, &faces, origin, b.tolerance())?;
    let smooth = smooth_band(k, b, faces, (origin, axis), ang_tol, d, tan_tol_deg)?;
    if smooth.is_some() {
        return Ok(smooth);
    }
    let (Some(c1), Some(c2)) = (
        meridian_curve(k, b, f1, origin, axis, ang_tol)?,
        meridian_curve(k, b, f2, origin, axis, ang_tol)?,
    ) else {
        return Ok(None);
    };
    let parallel = det::sin(tan_tol_deg.to_radians());
    let tolerance = b.tolerance();
    let mut rails_cache = None;
    let strip = if let Some(line) = meridian_plane(k, b, p, origin, axis, ang_tol)? {
        line
    } else {
        let (Some(q1), Some(q2)) = (
            rail_meridian_point(k, b, p, f1, origin, axis)?,
            rail_meridian_point(k, b, p, f2, origin, axis)?,
        ) else {
            return Ok(None);
        };
        let Some(line) = certified_meridian_plane(k, b, p, origin, axis, q1, q2)? else {
            return Ok(None);
        };
        rails_cache = Some((q1, q2));
        line
    };
    let (MeridianCurve::Line(n1), MeridianCurve::Line(n2)) = (c1, c2) else {
        let (q1, q2) = if let Some(cached) = rails_cache {
            cached
        } else {
            let (Some(q1), Some(q2)) = (
                rail_meridian_point(k, b, p, f1, origin, axis)?,
                rail_meridian_point(k, b, p, f2, origin, axis)?,
            ) else {
                return Ok(None);
            };
            (q1, q2)
        };
        return Ok(closed_curved_section(
            strip, c1, c2, q1, q2, d, parallel, tolerance,
        ));
    };
    // N1' and N2' meet, and neither meets the band within the tangency tolerance
    if [(n1, n2), (strip, n1), (strip, n2)].iter().any(|(a, b)| {
        let sine = a.normal.cross(b.normal).length();
        sine.is_nan() || sine <= parallel
    }) {
        return Ok(None);
    }
    // the face's two circles, and the neighbours' ridge before the inset, lie off the axis
    let off_axis = [
        crossing_radius(strip, n1, 0.0),
        crossing_radius(strip, n2, 0.0),
        crossing_radius(n1, n2, 0.0),
    ]
    .iter()
    .all(|r| r.is_some_and(|r| r > tolerance));
    if !off_axis {
        return Ok(None);
    }
    let (Some(rail_1), Some(rail_2), Some(ridge)) = (
        rail_from(strip, n1, n2),
        rail_from(strip, n2, n1),
        ridge_outside(strip, n1, n2, d),
    ) else {
        return Ok(None);
    };
    // both circles convex, and the neighbours' ridge on the face's inset or inside it
    if rail_1 < -tolerance && rail_2 < -tolerance && ridge <= tolerance {
        return Ok(crossing_radius(n1, n2, d));
    }
    Ok(None)
}

/// [`smooth_section`] of the first of `faces` between the other two, whichever of them it runs on
/// smoothly into; `None` for any other faces, and where the first is flat (a floor's ring between a
/// bore and a round): its inset is left out by the way the offset's loops are cut already.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
fn smooth_band(
    k: &Kernel,
    b: &Brep,
    [p, f1, f2]: [FaceId; 3],
    (origin, axis): (Point3, Vec3),
    ang_tol: f64,
    d: f64,
    tan_tol_deg: f64,
) -> Result<Option<f64>> {
    if plane(b, p)?.is_some() {
        return Ok(None);
    }
    let Some(strip) = meridian_plane(k, b, p, origin, axis, ang_tol)? else {
        return Ok(None);
    };
    for (straight, round) in [(f1, f2), (f2, f1)] {
        let Some(corner) = meridian_plane(k, b, straight, origin, axis, ang_tol)? else {
            continue;
        };
        let Some(arc) = section_arc(k, b, round, origin, axis, ang_tol)? else {
            continue;
        };
        let (Some(q1), Some(q2)) = (
            rail_meridian_point(k, b, p, straight, origin, axis)?,
            rail_meridian_point(k, b, p, round, origin, axis)?,
        ) else {
            continue;
        };
        let parallel = det::sin(tan_tol_deg.to_radians());
        return Ok(smooth_section(
            strip,
            corner,
            arc,
            q1,
            q2,
            d,
            parallel,
            b.tolerance(),
        ));
    }
    Ok(None)
}

/// The two neighbours of original face `p` where it is on the body's outside and each of its
/// edges but its seams is shared with one of two other faces, neither of them `unmoved` (the
/// faces the offset leaves in place). `None` for any other face.
///
/// # Errors
///
/// Those of the topology queries.
fn between_two(b: &Brep, p: FaceId, unmoved: &[FaceId]) -> Result<Option<[FaceId; 2]>> {
    // the face is on the body's outside, as a strip is
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    // every edge but a seam is shared with one other face, and those are two faces
    let mut beside: Vec<FaceId> = Vec::new();
    for e in face4::edges(b, p, None, false, None)? {
        let across = edge::faces(b, e, None)?;
        if across.iter().all(|&f| f == p) {
            continue;
        }
        let [f, g] = across.as_slice() else {
            return Ok(None);
        };
        let other = if *f == p { *g } else { *f };
        if other == p || (*f != p && *g != p) || !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        if !beside.contains(&other) {
            beside.push(other);
        }
    }
    let &[f1, f2] = beside.as_slice() else {
        return Ok(None);
    };
    Ok((!unmoved.contains(&f1) && !unmoved.contains(&f2)).then_some([f1, f2]))
}

/// Whether `s` is a torus about the axis through `origin` along the unit `axis`, its centre
/// within `tolerance` of the axis and the sine of its tilt at most `ang_tol`: a torus, or the
/// exact round of a circular edge ([`circle_round_torus`]). A round of a varying radius is none.
///
/// # Errors
///
/// Those of reading the round's section.
fn is_torus_about(
    s: &Surface,
    origin: Point3,
    axis: Vec3,
    tolerance: f64,
    ang_tol: f64,
) -> Result<bool> {
    let (centre, own) = match AnalyticSupport::of(s).map(|a| a.implicit()) {
        Some(Implicit::Torus { centre, axis, .. }) => (centre, axis),
        _ => match circle_round_torus(s)? {
            Some((centre, axis, ..)) => (centre, axis),
            None => return Ok(false),
        },
    };
    let from = centre - origin;
    Ok((from - axis * from.dot(axis)).length() <= tolerance
        && own.cross(axis).length() <= ang_tol * own.length())
}

/// The two neighbours of original face `p` where it is a torus whole round an axis between
/// them ([`is_torus_about`]), tangent to both along every edge (a round of a circular edge),
/// they are planes, cylinders, cones or spheres about that axis, and one of its two circles is
/// cut into several arcs; `tan_tol_deg` the tangency tolerance and `unmoved` the faces the
/// offset leaves in place. `None` for any other face: with one arc on each circle, each is the
/// other's opposite already.
///
/// # Errors
///
/// Those of the topology queries, the tangency test and the surface evaluations.
pub(super) fn ring_round(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<[FaceId; 2]>> {
    let Some([f1, f2]) = between_two(b, p, unmoved)? else {
        return Ok(None);
    };
    let mut rails = Vec::new();
    for e in face4::edges(b, p, None, false, None)? {
        if !edge::faces(b, e, None)?.iter().all(|&f| f == p) {
            rails.push(e);
        }
    }
    if rails.len() <= 2 {
        return Ok(None);
    }
    let faces = [p, f1, f2];
    let Some((origin, axis)) = band_axis(b, faces)? else {
        return Ok(None);
    };
    let ang_tol = Meridian::axis_tol(b, &faces, origin, b.tolerance())?;
    let Some(surface) = face2::surface(b, p)? else {
        return Ok(None);
    };
    if !is_torus_about(surface, origin, axis, b.tolerance(), ang_tol)? {
        return Ok(None);
    }
    for f in [f1, f2] {
        if meridian_curve(k, b, f, origin, axis, ang_tol)?.is_none() {
            return Ok(None);
        }
    }
    for e in rails {
        let Some(&u) = edge::edgeuses(b, e, None, None)?.first() else {
            return Ok(None);
        };
        if !eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)? {
            return Ok(None);
        }
    }
    Ok(Some([f1, f2]))
}

/// The two neighbours of original face `p` where it is a band of revolution whose inset by
/// `d` is empty between them (the module notes, "Bands of revolution"), `tan_tol_deg` the
/// tangency tolerance and `unmoved` the faces the offset leaves in place. `None` for any
/// other face.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
pub(super) fn band(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<[FaceId; 2]>> {
    let Some([f1, f2]) = between_two(b, p, unmoved)? else {
        return Ok(None);
    };
    // the neighbours' circle after the inset lies off the axis too: the ridge moves on a
    // line, so it does all the way
    let ridge = closed_section(k, b, [p, f1, f2], d, tan_tol_deg)?;
    Ok(ridge.is_some_and(|r| r > b.tolerance()).then_some([f1, f2]))
}

#[cfg(test)]
mod tests {
    use super::{
        crossing_radius, linear_spline_ends, plane_value, position_box, rail_from, ridge_outside,
        wedge_closes_in_box, within_plane, Plane,
    };
    use crate::geom::extent1d::Extent1d;
    use crate::geom::extent3d::Extent3d;
    use crate::math::{det, Point3, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;

    #[test]
    fn a_straight_chamfer_trim_lies_on_an_oblique_rail_even_when_its_box_crosses_it() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let rail = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(s, s, 0.0),
        };
        let z = 1e9;
        let controls = [
            CPoint::new(-2.0, 2.0, z, 1.0),
            CPoint::new(2.0, -2.0, z, 1.0),
        ];
        let trim = BSplineCurve::from_data(3, 1, 3, 1, &controls, &[0.0, 1.0, 3.0, 4.0]).unwrap();
        let interval = Extent1d::from_min_max(1.5, 2.5);
        let ends = linear_spline_ends(&trim, interval).unwrap().unwrap();

        // The active span is [1, 3]. The trimmed endpoints are (-1, 1, z) and
        // (1, -1, z), both on x + y = 0. The box adds a corner at (-1, -1, z).
        for (bounds, x) in ends.into_iter().zip([-1.0, 1.0]) {
            assert!(bounds[0].lo <= x && x <= bounds[0].hi);
            assert!(within_plane(plane_value(rail, bounds), 1e-12));
        }
        let bounds = Extent3d::from_points(Point3::new(-1.0, -1.0, z), Point3::new(1.0, 1.0, z));
        assert!(plane_value(rail, position_box(bounds)).lo < -1.0);
    }

    /// With the walls inset to x = y = 2, the strip's signed plane value on their
    /// ridge is `(1.17156 - 4 + 4e-15 z) / sqrt(2) + 2` to rounding. It is below
    /// the tolerance at z = 0 and above it at z = 1e10, even though the angle
    /// between the ridge and strip is smaller than the normal's roundoff bound.
    #[test]
    fn a_long_ridge_can_leave_a_nearly_parallel_chamfer_inset_nonempty() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let strip = Plane {
            origin: Point3::new(1.17156, 0.0, 0.0),
            normal: Vec3::new(-s, -s, 4e-15 * s),
        };
        let x = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        let y = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(0.0, -1.0, 0.0),
        };
        let bounds = |z| Extent3d::from_points(Point3::ZERO, Point3::new(4.0, 4.0, z));
        assert!(wedge_closes_in_box(strip, x, y, 2.0, bounds(10.0), 1e-5));
        assert!(!wedge_closes_in_box(strip, x, y, 2.0, bounds(1e10), 1e-5));
    }

    /// A 0.5 chamfer between the wall x = 0 (material at x > 0) and the top z = 0
    /// (material below): its plane through (0, 0, -0.5) and (0.5, 0, 0). Each rail is 0.5
    /// inside the other face. The faces meet in the line x = z = 0, 0.5 / √2 outside the
    /// chamfer; inset by d that ridge is at (d, -d) and the chamfer's plane has moved d, so
    /// the ridge stands 0.5 / √2 - d (√2 - 1) outside it: on it at d = 0.5 / (2 - √2), the
    /// distance at which the chamfer, 0.5 √2 wide and narrowing by 2 d tan 22.5°, closes.
    #[test]
    fn a_chamfers_ridge_reaches_its_inset_where_the_strip_closes() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let strip = Plane {
            origin: Point3::new(0.25, 3.0, -0.25),
            normal: Vec3::new(-s, 0.0, s),
        };
        let wall = Plane {
            origin: Point3::new(0.0, 1.0, -4.0),
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        let top = Plane {
            origin: Point3::new(7.0, -2.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        for (near, far) in [(wall, top), (top, wall)] {
            let got = rail_from(strip, near, far).unwrap();
            assert!((got + 0.5).abs() < 1e-14, "{got}");
        }
        let closes = 0.5 / (2.0 - std::f64::consts::SQRT_2);
        for d in [0.0, 0.5, closes, 1.0, 2.0] {
            let want = 0.5 * s - d * (std::f64::consts::SQRT_2 - 1.0);
            for (n1, n2) in [(wall, top), (top, wall)] {
                let got = ridge_outside(strip, n1, n2, d).unwrap();
                assert!((got - want).abs() < 1e-14, "{d}: {got} {want}");
            }
        }
    }

    /// Between neighbours nearly parallel to each other the ridge is far outside the
    /// strip's inset while the rails' insets are still close: the strip z = 0 between the
    /// planes through (-1, 0, 0) and (1, 0, 0) with normals (-c, 0, s) and (c, 0, s),
    /// c = 9999 / 10001, s = 200 / 10001 (c² + s² = 1). Inset by d the neighbours are
    /// ∓c x + s z = c - d and meet at x = 0, z = (c - d) / s, which is
    /// (c - d (1 - s)) / s outside the strip's inset z = -d. At d = (c - τ / 4) / (1 - s)
    /// that is τ / (4 s) = 12.5025 τ, though each rail's inset is only τ / 2 from the other
    /// neighbour's: the strip is not eliminated there.
    #[test]
    fn a_ridge_far_outside_a_strip_between_nearly_parallel_faces_is_measured_as_such() {
        let (c, s) = (9999.0 / 10001.0, 200.0 / 10001.0);
        let strip = Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let left = Plane {
            origin: Point3::new(-1.0, 0.0, 0.0),
            normal: Vec3::new(-c, 0.0, s),
        };
        let right = Plane {
            origin: Point3::new(1.0, 0.0, 0.0),
            normal: Vec3::new(c, 0.0, s),
        };
        let tau = 1e-6;
        let d = (c - tau / 4.0) / (1.0 - s);
        let got = ridge_outside(strip, left, right, d).unwrap();
        let want = tau / (4.0 * s);
        assert!((got - want).abs() < 1e-12, "{got} {want}");
        assert!(got > 12.0 * tau);
        // and it reaches the inset at d = c / (1 - s)
        let closed = ridge_outside(strip, left, right, c / (1.0 - s)).unwrap();
        assert!(closed.abs() < 1e-12, "{closed}");
    }

    /// A base between two flanks that lean towards each other is no chamfer of their wedge:
    /// the base y = 0 (material above, normal (0, -1, 0)) of a section 20 wide whose flanks
    /// rise through (∓10, 0) to (∓1, 10), normals (∓10, 9, 0) / √181. Then
    /// n = a n1 + b n2 needs 9 (a + b) / √181 = -1 with a = b: a = b = -√181 / 18, both
    /// negative, at every distance.
    #[test]
    fn a_base_between_flanks_leaning_together_is_no_strip_of_their_wedge() {
        let r = 181f64.sqrt();
        let base = Plane {
            origin: Point3::new(0.0, 0.0, 15.0),
            normal: Vec3::new(0.0, -1.0, 0.0),
        };
        let left = Plane {
            origin: Point3::new(-10.0, 0.0, 0.0),
            normal: Vec3::new(-10.0 / r, 9.0 / r, 0.0),
        };
        let right = Plane {
            origin: Point3::new(10.0, 0.0, 0.0),
            normal: Vec3::new(10.0 / r, 9.0 / r, 0.0),
        };
        for d in [0.0, 1.5, 3.0, 50.0] {
            assert!(ridge_outside(base, left, right, d).is_none(), "{d}");
            assert!(ridge_outside(base, right, left, d).is_none(), "{d}");
        }
        // each rail is 200 / √181 inside the other flank: both convex
        let inside = rail_from(base, left, right).unwrap();
        assert!((inside + 200.0 / r).abs() < 1e-12, "{inside}");
    }

    /// A cylinder's rim chamfer in its meridian: the top z = 30, the side r = 20 and the
    /// cone through (17, 30) and (20, 26), 4 r + 3 z = 158. Its normal is 3/5 of the top's
    /// and 4/5 of the side's, the side is 3 beyond the cone's point (17, 30) and the top on
    /// it, so the ridge stands 12/5 - 2 d / 5 outside the cone's inset: on it at d = 6, where
    /// the circles at r = 17 - d / 2 (on the top's inset) and r = 20 - d (on the side's)
    /// are one, of radius 14.
    #[test]
    fn a_rim_chamfers_ridge_reaches_its_inset_where_its_circles_are_one() {
        let cone = Plane {
            origin: Point3::new(17.0, 0.0, 30.0),
            normal: Vec3::new(0.8, 0.0, 0.6),
        };
        let top = Plane {
            origin: Point3::new(0.0, 0.0, 30.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let side = Plane {
            origin: Point3::new(20.0, 0.0, 0.0),
            normal: Vec3::new(1.0, 0.0, 0.0),
        };
        for d in [0.0, 5.9, 6.0, 6.5, 10.0] {
            for (n1, n2) in [(top, side), (side, top)] {
                let got = ridge_outside(cone, n1, n2, d).unwrap();
                assert!((got - (2.4 - 0.4 * d)).abs() < 1e-13, "{d}: {got}");
            }
            let on_top = crossing_radius(cone, top, d).unwrap();
            let on_side = crossing_radius(cone, side, d).unwrap();
            let ridge = crossing_radius(top, side, d).unwrap();
            assert!((on_top - (17.0 - d / 2.0)).abs() < 1e-13, "{d}: {on_top}");
            assert!((on_side - (20.0 - d)).abs() < 1e-13, "{d}: {on_side}");
            assert!((ridge - (20.0 - d)).abs() < 1e-13, "{d}: {ridge}");
        }
        assert!((rail_from(cone, top, side).unwrap() + 3.0).abs() < 1e-13);
        assert!((rail_from(cone, side, top).unwrap() + 4.0).abs() < 1e-13);
        // parallel lines do not cross
        assert!(crossing_radius(top, top, 1.0).is_none());
    }

    /// SolidCraft #32442: a 0.5 mm chamfer between the top plane `z = 0` and a hemispherical
    /// ball pocket of radius `R = 6` centred at `(0, 0)` (cavity: `outward = -1`). The rails
    /// sit at `q1 = (6.5, 0)` and `q2 = (71.75 / 12, -sqrt(36 - (71.75/12)^2))`. At inset `d`,
    /// the inset plane `z = -d` meets the expanded pocket `r² + z² = (6 + d)²` at
    /// `r_ridge = sqrt(36 + 12 d)`. At `d = 0.9` the ridge is still outside the chamfer's
    /// inset; at `d = 1.0, 1.5, 2.0, 3.0` the chamfer has closed and returns `r_ridge`.
    #[test]
    fn closed_curved_section_eliminates_ball_pocket_rim_chamfer_past_collapse() {
        use super::{closed_curved_section, MeridianCurve};

        let r = 6.0_f64;
        let q1 = (6.5_f64, 0.0_f64);
        let q2_r = 71.75_f64 / 12.0;
        let q2 = (q2_r, -(r * r - q2_r * q2_r).sqrt());
        let (dr, dz) = (q1.0 - q2.0, q1.1 - q2.1);
        let len = det::hypot(dr, dz);
        // Outward normal points up and into the pocket (`(-dz, dr) / len`).
        let strip = Plane {
            origin: Point3::new(q1.0, 0.0, q1.1),
            normal: Vec3::new(-dz / len, 0.0, dr / len),
        };
        let top = MeridianCurve::Line(Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        });
        let pocket = MeridianCurve::Circle {
            z_c: 0.0,
            radius: r,
            outward: -1.0,
        };
        let parallel = det::sin(0.5_f64.to_radians());
        let tol = 1e-6;

        assert!(closed_curved_section(strip, top, pocket, q1, q2, 0.9, parallel, tol).is_none());
        for d in [1.0, 1.5, 2.0, 3.0] {
            let want = (r * r + 2.0 * r * d).sqrt();
            let got = closed_curved_section(strip, top, pocket, q1, q2, d, parallel, tol)
                .unwrap_or_else(|| panic!("expected collapse at d={d}"));
            assert!((got - want).abs() < 1e-12, "d={d}: got={got} want={want}");
            // Neighbour order symmetry.
            let got_rev = closed_curved_section(strip, pocket, top, q2, q1, d, parallel, tol)
                .unwrap_or_else(|| panic!("expected collapse (reversed) at d={d}"));
            assert!((got_rev - want).abs() < 1e-12);
        }
    }

    /// Convex solid ball (`outward = +1`) capped at `z = 0` (`R = 10`, centre at `z_c = -6`,
    /// rim at `r = 8, z = 0`) with a convex rim chamfer, plus concave and collapsed controls.
    #[test]
    fn closed_curved_section_handles_convex_ball_cap_and_rejects_invalid_cases() {
        use super::{closed_curved_section, MeridianCurve};

        let z_c = -6.0_f64;
        let r = 10.0_f64;
        // Plane z = 0 (material below) meets ball r² + (z + 6)² = 100 at q0 = (8, 0).
        // Chamfer rails at q1 = (7.5, 0) on the plane and q2 = (sqrt(100 - 5.5²), -0.5) on ball.
        let q1 = (7.5_f64, 0.0_f64);
        let q2_z = -0.5_f64;
        let q2_dz = q2_z - z_c;
        let q2 = ((r * r - q2_dz * q2_dz).sqrt(), q2_z);
        let (dr, dz) = (q2.0 - q1.0, q2.1 - q1.1);
        let len = det::hypot(dr, dz);
        // Outward normal points up and right (`(-dz, dr) / len`).
        let strip = Plane {
            origin: Point3::new(q1.0, 0.0, q1.1),
            normal: Vec3::new(-dz / len, 0.0, dr / len),
        };
        let top = MeridianCurve::Line(Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        });
        let ball = MeridianCurve::Circle {
            z_c,
            radius: r,
            outward: 1.0,
        };
        let parallel = det::sin(0.5_f64.to_radians());
        let tol = 1e-6;

        // Small inset leaves the chamfer alive.
        assert!(closed_curved_section(strip, top, ball, q1, q2, 0.2, parallel, tol).is_none());
        // Inset d = 2.0 shrinks ball to R' = 8 and drops plane to z = -2 (dz = 4 above z_c):
        // ridge at r = sqrt(64 - 16) = sqrt(48).
        let got = closed_curved_section(strip, top, ball, q1, q2, 2.0, parallel, tol).unwrap();
        assert!((got - 48.0_f64.sqrt()).abs() < 1e-12, "got={got}");
        // Inset past the ball's top (`R - d <= -(z_c + d)` -> `d = 5` gives `R' = 5`, `z = -5`,
        // still meets; `d = 10` collapses the ball completely) is refused.
        assert!(closed_curved_section(strip, top, ball, q1, q2, 10.0, parallel, tol).is_none());
        // Flipping `outward` to `-1` makes q1/q2 non-convex -> refused.
        let wrong_side = MeridianCurve::Circle {
            z_c,
            radius: r,
            outward: -1.0,
        };
        assert!(
            closed_curved_section(strip, top, wrong_side, q1, q2, 2.0, parallel, tol).is_none()
        );

        // Concave sphere rail whose rail points still pass the position tests: top plane
        // `z = 0` (material below), cavity sphere `R = 10` centred at `z_c = -6`, strip
        // from `q1 = (9, 0)` (outside sphere) to `q2 = (6, -14)` (below top plane) enters
        // the cavity at `q2` and must be rejected.
        let c_q1 = (9.0_f64, 0.0_f64);
        let c_q2 = (6.0_f64, -14.0_f64);
        let (cdr, cdz) = (c_q1.0 - c_q2.0, c_q1.1 - c_q2.1);
        let clen = det::hypot(cdr, cdz);
        let concave_strip = Plane {
            origin: Point3::new(c_q1.0, 0.0, c_q1.1),
            normal: Vec3::new(-cdz / clen, 0.0, cdr / clen),
        };
        assert!(closed_curved_section(
            concave_strip,
            top,
            wrong_side,
            c_q1,
            c_q2,
            2.0,
            parallel,
            tol
        )
        .is_none());
    }

    /// Two coaxial solid spheres (`z_c = 0` and `z_c = 12`, both `R = 10`, meeting at
    /// `q0 = (8, 6)`) with a convex waist chamfer eliminated once inset consumes it.
    #[test]
    fn closed_curved_section_handles_two_coaxial_spheres() {
        use super::{closed_curved_section, MeridianCurve};

        let s1 = MeridianCurve::Circle {
            z_c: 0.0,
            radius: 10.0,
            outward: 1.0,
        };
        let s2 = MeridianCurve::Circle {
            z_c: 12.0,
            radius: 10.0,
            outward: 1.0,
        };
        // Symmetrical chamfer across their convex rim q0 = (8, 6): rails at z = 5.5 and z = 6.5
        // (wait: for two overlapping balls, material is their intersection, so the rim at (8, 6)
        // is convex!).
        let z1 = 5.5_f64;
        let dz1 = z1 - 12.0;
        let q1 = ((100.0_f64 - dz1 * dz1).sqrt(), z1);
        let z2 = 6.5_f64;
        let q2 = ((100.0_f64 - z2 * z2).sqrt(), z2);
        // Strip is vertical cylinder at r = q1.0 = q2.0 = sqrt(57.75), outward normal (+1, 0).
        let strip = Plane {
            origin: Point3::new(q1.0, 0.0, 6.0),
            normal: Vec3::new(1.0, 0.0, 0.0),
        };
        let parallel = det::sin(0.5_f64.to_radians());
        let tol = 1e-6;

        // At d = 0.1 the ridge at sqrt(9.9² - 6²) = 7.874 > 7.599 - 0.1 = 7.499 (still outside).
        assert!(closed_curved_section(strip, s2, s1, q1, q2, 0.1, parallel, tol).is_none());
        // At d = 2.0 the ridge is at sqrt(8² - 6²) = sqrt(28) = 5.2915 < 7.599 - 2.0 = 5.599.
        let got = closed_curved_section(strip, s2, s1, q1, q2, 2.0, parallel, tol).unwrap();
        assert!((got - 28.0_f64.sqrt()).abs() < 1e-12, "got={got}");
    }

    /// SolidCraft #34938: a planar strip on the pad's side (`y = 8.5`, normal `(0, -1, 0)`)
    /// between the pad's left wall (`x = 8.5`, normal `(-1, 0, 0)`) and a Ø2.5 hole (`r = 1.25`,
    /// cavity `outward = -1`) centred at `(10, hole_y)`. In the `(u, v)` frame (`u = -(y - hole_y)`,
    /// `v = x - 10`), the strip closes at `d = (4.5 - sqrt(16.5)) / 2 ≈ 0.218990` for `hole_y = 8.0`
    /// and `d = (3.5 - sqrt(5.5)) / 2 ≈ 0.577396` for `hole_y = 7.5`.
    #[test]
    fn prismatic_plane_cylinder_closes_matches_exact_strip_collapse_thresholds() {
        use super::prismatic_plane_cylinder_closes;

        let r = 1.25_f64;
        let parallel = det::sin(0.5_f64.to_radians());
        let tol = 1e-6;
        // Pad left wall x = 8.5 => v = -1.5, outward normal n1 = (0, -1), c1 = 1.5.
        let n1 = (0.0, -1.0);
        let c1 = 1.5;

        for (hole_y, d_alive, d_closed) in [
            (8.0_f64, 0.21_f64, &[0.22_f64, 0.5, 1.2][..]),
            (7.5_f64, 0.57_f64, &[0.58_f64, 0.8, 1.2][..]),
        ] {
            let u_p = hole_y - 8.5;
            let q_plane = (u_p, -1.5);
            let v_cyl = -(r * r - u_p * u_p).sqrt();
            let q_cyl = (u_p, v_cyl);

            assert!(
                !prismatic_plane_cylinder_closes(
                    u_p, n1, c1, r, -1.0, q_plane, q_cyl, d_alive, parallel, tol
                ),
                "hole_y={hole_y} d={d_alive} should stay open"
            );
            for &d in d_closed {
                assert!(
                    prismatic_plane_cylinder_closes(
                        u_p, n1, c1, r, -1.0, q_plane, q_cyl, d, parallel, tol
                    ),
                    "hole_y={hole_y} d={d} should close"
                );
            }
            // Flipping outward to +1 (boss instead of hole) makes q_plane lie outside material -> rejected.
            assert!(!prismatic_plane_cylinder_closes(
                u_p, n1, c1, r, 1.0, q_plane, q_cyl, 1.2, parallel, tol
            ));
        }

        // Convex boss cylinder (`outward = +1`, R = 10 at origin) meeting plane `y = 6` at `(8, 6)`,
        // chamfered by a plane with outward normal `u_axis = (1, 2) / sqrt(5)` at `u_p = 8.5`
        // (0.444 mm inside the sharp corner at `u = 20 / sqrt(5) ≈ 8.944`). In `(u, v)`:
        // `n1 = (2, 1) / sqrt(5), c1 = 6.0`, `q_plane = (8.5, 6*sqrt(5) - 17)`,
        // `q_cyl = (8.5, -sqrt(100 - 8.5^2))`. Still open at `d = 1.0`, closed at `d = 4.0`
        // (ridge at `u = (sqrt(32) + 4) / sqrt(5) ≈ 4.319 < 8.5 - 4.0 = 4.5`), and rejected once
        // the boss collapses at `d = 10.0`.
        let s5 = 5.0_f64.sqrt();
        let boss_n1 = (2.0 / s5, 1.0 / s5);
        let boss_c1 = 6.0_f64;
        let boss_u_p = 8.5_f64;
        let boss_q_plane = (boss_u_p, 6.0 * s5 - 17.0);
        let boss_q_cyl = (boss_u_p, -(100.0_f64 - boss_u_p * boss_u_p).sqrt());
        assert!(!prismatic_plane_cylinder_closes(
            boss_u_p,
            boss_n1,
            boss_c1,
            10.0,
            1.0,
            boss_q_plane,
            boss_q_cyl,
            1.0,
            parallel,
            tol
        ));
        assert!(prismatic_plane_cylinder_closes(
            boss_u_p,
            boss_n1,
            boss_c1,
            10.0,
            1.0,
            boss_q_plane,
            boss_q_cyl,
            4.0,
            parallel,
            tol
        ));
        assert!(!prismatic_plane_cylinder_closes(
            boss_u_p,
            boss_n1,
            boss_c1,
            10.0,
            1.0,
            boss_q_plane,
            boss_q_cyl,
            10.0,
            parallel,
            tol
        ));
    }

    #[test]
    fn spherical_strip_eliminates_when_inset_ridge_enters_offset_ball() {
        use crate::boolean::api_brep::boolean_intersection;
        use crate::kernel::Kernel;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::offset_executive::p2::{offset_brep_simple, OffsetOptions};
        use crate::primitive::api_primitives::{create_box, create_sphere};
        use crate::topology::brep::p1 as bp1;
        use crate::topology::brep::validation::{check_brep, CheckLevel};

        let make = |k: &mut Kernel| {
            let block = create_box(k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0).unwrap();
            let ball = create_sphere(k, Point3::new(0.0, 0.0, 12.5), 35.75).unwrap();
            boolean_intersection(k, block, ball).unwrap()
        };
        let mut k = Kernel::default();
        for t in [4.0, 6.0, 12.0] {
            let mut b = make(&mut k);
            let opts = OffsetOptions {
                distance: -t,
                extend_convex_edges: true,
                merge_results: true,
            };
            let mut out = offset_brep_simple(&mut k, &mut b, opts)
                .unwrap_or_else(|e| panic!("t={t} failed: {e:?}"));
            assert_eq!(bp1::num_faces(&out), 6, "t={t} plain box");
            let report = check_brep(&mut k, &mut out, CheckLevel::Level2).unwrap();
            assert!(
                report.failures().next().is_none(),
                "t={t} check failed: {:?}",
                report.failures().collect::<Vec<_>>()
            );
            let want = (60.0 - 2.0 * t) * (40.0 - 2.0 * t) * (25.0 - 2.0 * t);
            let got = brep_volume_default(&k, &mut out, 1e-9).unwrap();
            assert!(((got - want) / want).abs() < 1e-6, "t={t}: {got} vs {want}");
        }
        // At t = 3.0, the inset corners still protrude outside the offset sphere (33.29 > 32.75),
        // so the spherical faces are not eliminated and the 8 trimmed corners remain.
        let mut b3 = make(&mut k);
        let opts3 = OffsetOptions {
            distance: -3.0,
            extend_convex_edges: true,
            merge_results: true,
        };
        let out3 = offset_brep_simple(&mut k, &mut b3, opts3).expect("t=3 builds");
        assert_eq!(bp1::num_faces(&out3), 14, "t=3 keeps 8 corner patches");
    }

    #[test]
    fn spherical_large_component_is_not_eliminated_when_small_strip_is() {
        use super::{brep_bounding_box, face2, rails};
        use crate::boolean::api_brep::boolean_intersection;
        use crate::kernel::Kernel;
        use crate::primitive::api_primitives::{create_box, create_sphere};
        use crate::surface::surface::SurfaceKind;

        // Clip ball((0, 0, 12.5), 35.75) by ONLY x <= 30, y <= 20, 0 <= z <= 25 (the far
        // box walls at -50 lie outside the ball). This yields TWO spherical faces bounded
        // by the exact same four planes {x=30, y=20, z=0, z=25}:
        //  1. the small corner strip at (+x, +y), which vanishes at d = 4.0;
        //  2. the large back component containing (-35.75, 0, 12.5), which MUST stay.
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-50.0, -50.0, 0.0), 80.0, 70.0, 25.0).unwrap();
        let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 12.5), 35.75).unwrap();
        let mut b = boolean_intersection(&mut k, block, ball).unwrap();

        let mut small_eliminated = 0_usize;
        let mut large_kept = 0_usize;
        for f in b.face_list().to_vec() {
            let Some(s) = face2::surface(&b, f).unwrap() else {
                continue;
            };
            if !matches!(s.kind(), SurfaceKind::Sphere(_)) {
                continue;
            }
            let bb = crate::query::face::p1::calculate_bounding_box(&k, &b, f, true).unwrap();
            let got = rails(&k, &mut b, f, 4.0, 0.5, &[], true).unwrap();
            if bb.min().x < 0.0 {
                assert!(
                    got.is_none(),
                    "large spherical component (bbox={bb:?}) must NOT be eliminated, got {got:?}"
                );
                large_kept += 1;
            } else {
                assert!(
                    got.is_some(),
                    "small eclipsed corner strip (bbox={bb:?}) must be eliminated"
                );
                small_eliminated += 1;
            }
        }
        assert_eq!(small_eliminated, 1, "expected 1 small corner strip");
        assert_eq!(
            large_kept, 1,
            "expected 1 large surviving spherical component"
        );

        // Also run the full inward offset at t = 4.0: the small corner strip vanishes into a
        // sharp ridge while the large spherical face survives (reaching x = -31.75).
        let opts = crate::offset::offset_executive::p2::OffsetOptions {
            distance: -4.0,
            extend_convex_edges: true,
            merge_results: true,
        };
        let mut out = crate::offset::offset_executive::p2::offset_brep_simple(&mut k, &mut b, opts)
            .expect("offset of single-corner clipped ball should build");
        let report = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut out,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap();
        assert!(
            report.failures().next().is_none(),
            "check failed: {:?}",
            report.failures().collect::<Vec<_>>()
        );
        let out_bb = brep_bounding_box(&k, &out, true).unwrap();
        assert!(
            (out_bb.min().x - (-31.75)).abs() < 1e-4,
            "large spherical component must survive to x = -31.75, got {out_bb:?}"
        );
        assert!(
            (out_bb.max().x - 26.0).abs() < 1e-4 && (out_bb.max().y - 16.0).abs() < 1e-4,
            "inset box walls should meet at x=26, y=16, got {out_bb:?}"
        );
    }

    #[test]
    fn spherical_strip_retains_when_large_coordinates_straddle_tolerance() {
        use super::{intersect_three_planes_centered_box, ivl_norm_sq3, ivl_vec_stored, Interval};
        // At origin (0, 0, 0) vs (5e8, 5e8, 5e8), place a 3-plane ridge whose inset corner
        // lies exactly on the boundary `R - d + 0.5 * tol` (within tolerance by 5e-8).
        // At origin, the interval upper bound is strictly <= R - d + tol; at 5e8, 1 ULP
        // exceeds tol so the enclosure straddles and must NOT certify containment.
        let tol = 1e-7_f64;
        let radius = 35.75_f64;
        let d = 4.0_f64;
        let target_r = radius - d + 0.5 * tol;
        let c = target_r / 3.0_f64.sqrt();
        let r_in_sq = Interval::point(radius)
            .sub(Interval::point(d))
            .add(Interval::point(tol))
            .square();

        let check_at = |shift: f64| -> bool {
            let ctr = Point3::new(shift, shift, shift);
            let pa = Plane {
                origin: Point3::new(shift + c + d, shift, shift),
                normal: Vec3::X,
            };
            let pb = Plane {
                origin: Point3::new(shift, shift + c + d, shift),
                normal: Vec3::Y,
            };
            let pc = Plane {
                origin: Point3::new(shift, shift, shift + c + d),
                normal: Vec3::Z,
            };
            let delta =
                intersect_three_planes_centered_box(pa, pb, pc, ivl_vec_stored(ctr), d, 1e-6)
                    .unwrap();
            ivl_norm_sq3(delta).hi <= r_in_sq.lo
        };

        assert!(
            check_at(0.0),
            "at origin, ridge at R - d + 0.5*tol must be certified inside R - d + tol"
        );
        assert!(
            !check_at(5e8),
            "at 5e8, 1 ULP exceeds tol so the straddling enclosure must refuse certification"
        );
    }
}
