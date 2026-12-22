//! Not upstream: a plane strip between two plane faces (a chamfer) whose inset is empty,
//! taken out of the offset with its two neighbours' offsets mated across it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`rails`] | none |
//! | [`band`] | none |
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
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::query::api_queries::{brep_bounding_box, edge_bounding_box};
use crate::surface::implicit::{lies_on, off_surface_bound, AnalyticSupport, Implicit};
use crate::topology::brep::local_operation::{band_axis, Meridian};
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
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
fn neighbour(b: &Brep, p: FaceId, u: EdgeuseId) -> Result<Option<(EdgeId, FaceId)>> {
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Eliminated {
    /// The neighbours' offsets meet across it: mated along these rails.
    Mated([EdgeId; 2]),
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
    if unmoved.contains(&f1) || unmoved.contains(&f2) {
        return Ok(None);
    }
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
}
