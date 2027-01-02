//! Non-neighbour face breakthrough detection and oriented winding-number region selection
//! for local operations (`Offset Face`, `Draft`) (#32412).
//!
//! A local operation runs unmerged by default, stitching only the edges its faces already
//! share. When a moved face (such as a growing spherical pocket or closed cavity) breaks
//! out through the interior of a non-neighbour face without crossing any loop edge, the
//! unmerged stitch leaves that wall closed and the body self-intersecting. Detecting a
//! transversal interior crossing lets the executive merge the offset sheets and select the
//! solid's material regions by their exact oriented winding number `W(R) > 0` from the
//! infinite region (`W = 0`).

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::offset::OffsetFailure;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::SolutionType;
use crate::geom::tol::within_contact_tol;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::api_queries::{
    edge_bounding_box, edge_plane_crossings, face_bounding_box, face_classify_uv,
    face_internal_point, PlaneCrossing,
};
use crate::surface::implicit::{self, Implicit};
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::{p1 as bp1, p6};
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face_p2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, EdgeId, FaceId, RegionId, ShellId};

use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;

const OP_DETECT: &str = "offset::offset_executive::breakthrough::detect_breakthrough";
const OP_WINDING: &str = "offset::offset_executive::breakthrough::material_regions_by_winding";

/// Whether any moved face in `exec.offset_brep()` transversally crosses the interior of a
/// non-edge-adjacent face of the offset.
///
/// # Errors
/// Propagates cancellation, unported dependencies, and unexpected topology read errors.
pub(super) fn moved_breaks_through_non_neighbour(
    exec: &mut OffsetExecutive,
    kernel: &mut Kernel,
    original: &Brep,
) -> Result<bool> {
    if exec.moved_faces.is_empty() {
        return Ok(false);
    }
    let Some(mut built) = exec.take_offset_brep() else {
        return Ok(false);
    };
    let check = detect_breakthrough(exec, kernel, original, &mut built);
    exec.set_offset_brep(built);
    check
}

fn detect_breakthrough(
    exec: &OffsetExecutive,
    kernel: &mut Kernel,
    original: &Brep,
    built: &mut Brep,
) -> Result<bool> {
    let mut orig_of: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    let mut moved_offset: BTreeSet<FaceId> = BTreeSet::new();
    for orig_fu in exec.faceuse_to_faces.all_firsts() {
        let Some(orig_face) = original.faceuse(orig_fu)?.face else {
            continue;
        };
        let is_moved = exec.moved_faces.contains(&orig_face);
        for off_face in exec.faceuse_to_faces.seconds(orig_fu) {
            orig_of.entry(off_face).or_default().push(orig_face);
            if is_moved {
                moved_offset.insert(off_face);
            }
        }
    }
    if moved_offset.is_empty() {
        return Ok(false);
    }

    // Collect only the edge-neighbours of `exec.moved_faces` (not every edge of `original`).
    let mut moved_adjacent: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for &orig_m in &exec.moved_faces {
        kernel.check_cancelled(OP_DETECT)?;
        let entry = moved_adjacent.entry(orig_m).or_default();
        entry.insert(orig_m);
        for e in face_edges(original, orig_m)? {
            for u in edge::edgeuses(original, e, None, None)? {
                if let Some(f) = eu::face(original, u)? {
                    entry.insert(f);
                }
            }
        }
    }

    // Compute bounding boxes up front only for moved faces; candidate faces are filtered by
    // O(1) analytic surface-vs-box separation before any bounding box or SSI is computed.
    let mut bboxes: BTreeMap<FaceId, Extent3d> = BTreeMap::new();
    for &m in &moved_offset {
        kernel.check_cancelled(OP_DETECT)?;
        if let Some(bx) = ignored(face_bounding_box(kernel, built, m, false))? {
            bboxes.insert(m, bx);
        }
    }

    let all_built = bp1::faces(built, None)?;
    let tol = original.tolerance().max(built.tolerance());
    for &m in &moved_offset {
        kernel.check_cancelled(OP_DETECT)?;
        let Some(&bm) = bboxes.get(&m) else { continue };
        let Some(s1) = built.face(m)?.surface.clone() else {
            continue;
        };
        let orig_ms = orig_of.get(&m).map_or(&[][..], Vec::as_slice);
        for &u in &all_built {
            kernel.check_cancelled(OP_DETECT)?;
            if u == m || (moved_offset.contains(&u) && u < m) {
                continue;
            }
            let orig_us = orig_of.get(&u).map_or(&[][..], Vec::as_slice);
            let is_neighbour = orig_ms.iter().any(|&om| {
                moved_adjacent
                    .get(&om)
                    .is_some_and(|nbrs| orig_us.iter().any(|ou| nbrs.contains(ou)))
            });
            if is_neighbour {
                continue;
            }
            let Some(s2) = built.face(u)?.surface.as_ref() else {
                continue;
            };
            // Cheap O(1) analytic checks reject non-crossing faces before building `u`'s bbox
            // or running any surface-surface intersection.
            if !surfaces_can_cross_transversally(&s1, s2, tol)
                || !surface_can_meet_box(s2, &bm, tol)
            {
                continue;
            }
            let bu = if let Some(&cached) = bboxes.get(&u) {
                cached
            } else {
                let Some(bx) = ignored(face_bounding_box(kernel, built, u, false))? else {
                    continue;
                };
                bboxes.insert(u, bx);
                bx
            };
            if !boxes_overlap(&bm, &bu, tol) || !surface_can_meet_box(&s1, &bu, tol) {
                continue;
            }
            let s2_owned = s2.clone();
            let crossing = faces_cross_transversally_inside(
                kernel,
                built,
                m,
                &s1,
                &bm,
                u,
                &s2_owned,
                &bu,
                tol,
                &CROSSING_AT,
            )?;
            if crossing == Some(true) && !grazes(kernel, built, (m, &s1), (u, &s2_owned), tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether any face of `moved` crosses the interior of a face of `b` it shares no edge with
/// (the test of [`moved_breaks_through_non_neighbour`] on one body whose faces were moved in
/// place), or is a plane face that lies on such a plane face and overlaps it or meets it along a
/// length of their edges ([`plane_faces_touch`]): a pocket floor moved exactly onto the bottom
/// leaves no thickness between the two. A pair whose intersection cannot be computed counts as
/// neither. A curved face that lies on another, and faces that only touch where they are not on
/// one plane, are not found.
///
/// # Errors
/// Propagates cancellation, unported dependencies, and topology read errors.
pub(in crate::offset) fn faces_break_through(
    kernel: &Kernel,
    b: &mut Brep,
    moved: &[FaceId],
) -> Result<bool> {
    let tol = b.tolerance();
    let all = bp1::faces(b, None)?;
    // the classifications of `plane_faces_touch` may grow a tolerance on the body they run on,
    // which the caller has accepted as it is: they run on a copy, made at the first such pair
    let mut scratch: Option<Brep> = None;
    for &m in moved {
        kernel.check_cancelled(OP_DETECT)?;
        let Some(s1) = b.face(m)?.surface.clone() else {
            continue;
        };
        let Some(bm) = ignored(face_bounding_box(kernel, b, m, false))? else {
            continue;
        };
        let mut beside = BTreeSet::from([m]);
        for e in face_edges(b, m)? {
            for u in edge::edgeuses(b, e, None, None)? {
                beside.extend(eu::face(b, u)?);
            }
        }
        for &u in &all {
            kernel.check_cancelled(OP_DETECT)?;
            if beside.contains(&u) {
                continue;
            }
            let Some(s2) = b.face(u)?.surface.clone() else {
                continue;
            };
            let can_cross = surfaces_can_cross_transversally(&s1, &s2, tol);
            if !(can_cross || both_planes(&s1, &s2)) || !surface_can_meet_box(&s2, &bm, tol) {
                continue;
            }
            let Some(bu) = ignored(face_bounding_box(kernel, b, u, false))? else {
                continue;
            };
            if !boxes_overlap(&bm, &bu, tol) || !surface_can_meet_box(&s1, &bu, tol) {
                continue;
            }
            // (the planes of two faces that lie on each other cannot cross transversally)
            let through = if can_cross {
                faces_cross_transversally_inside(
                    kernel,
                    b,
                    m,
                    &s1,
                    &bm,
                    u,
                    &s2,
                    &bu,
                    tol,
                    &CROSSING_AT,
                )? == Some(true)
            } else {
                let copy = match &mut scratch {
                    Some(copy) => copy,
                    none => none.insert(b.clone_standing_for_self()?),
                };
                ignored(plane_faces_touch(
                    kernel,
                    copy,
                    [(m, &s1, &bm), (u, &s2, &bu)],
                    tol,
                ))?
                .unwrap_or(false)
            };
            if through {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn both_planes(a: &Surface, b: &Surface) -> bool {
    matches!(
        (a.kind(), b.kind()),
        (SurfaceKind::Plane(_), SurfaceKind::Plane(_))
    )
}

/// Whether two plane faces that share no edge, on planes within `tol` of each other, overlap
/// (some point is inside both) or meet along a length of their edges, where the body has no
/// thickness either. Between parallel planes this is exact, not sampled: each face's edges are
/// cut where they meet the other's, so a piece lies wholly inside the other face, outside it or
/// along its boundary, and its middle says which. Where no piece of either runs inside the
/// other, each face is wholly inside the other or wholly outside it, and one point inside each
/// says which (two faces of one outline, or one that fills the other's hole). Planes a little
/// off parallel (`surfaces_can_cross_transversally` leaves out up to 1e-3 rad) are compared only
/// at those points. Faces that meet at single points only do not count.
///
/// # Errors
/// Those of the edge queries, the curve intersections and the classification.
fn plane_faces_touch(
    kernel: &Kernel,
    b: &mut Brep,
    faces: [(FaceId, &Surface, &Extent3d); 2],
    tol: f64,
) -> Result<bool> {
    let [(m, s1, bm), (u, s2, bu)] = faces;
    let (SurfaceKind::Plane(p1), SurfaceKind::Plane(p2)) = (s1.kind(), s2.kind()) else {
        return Ok(false);
    };
    let (Some((_, n1)), Some((o2, n2))) = (plane_unit_normal(p1), plane_unit_normal(p2)) else {
        return Ok(false);
    };
    let own = edge_curves(kernel, b, m, bu, tol)?;
    let other = edge_curves(kernel, b, u, bm, tol)?;
    // Over the face the distance to the other plane changes by no more than its size times the
    // sine of the angle between the planes, so one point rejects every pair farther apart.
    if let Some((c, ivl)) = own.first() {
        let p = c.evaluate_point(kernel, ivl.min())?;
        if (p - o2).dot(n2).abs() > tol + n1.cross(n2).length() * bm.size().length() {
            return Ok(false);
        }
    }
    for (curves, against, target, surface, n, o) in [
        (&own, &other, u, s2, n2, o2),
        (&other, &own, m, s1, n1, p1.position().origin()),
    ] {
        for (c, ivl) in curves {
            kernel.check_cancelled(OP_DETECT)?;
            let Some(middles) = piece_middles(kernel, c, ivl, against, tol)? else {
                return Ok(true);
            };
            for p in middles {
                if (p - o).dot(n).abs() <= tol && inside_face(kernel, b, target, surface, p)? {
                    return Ok(true);
                }
            }
        }
    }
    for (face, target, surface, n, o) in
        [(m, u, s2, n2, o2), (u, m, s1, n1, p1.position().origin())]
    {
        let p = face_internal_point(kernel, b, face)?;
        if (p - o).dot(n).abs() <= tol && inside_face(kernel, b, target, surface, p)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The curves of the edges of `f` whose boxes reach `near`, with their intervals: an edge that
/// stays clear of the other face's box neither meets nor enters that face.
fn edge_curves(
    kernel: &Kernel,
    b: &Brep,
    f: FaceId,
    near: &Extent3d,
    tol: f64,
) -> Result<Vec<(Curve, Extent1d)>> {
    let mut out = Vec::new();
    for e in face_edges(b, f)? {
        let reach = ignored(edge_bounding_box(kernel, b, e, false))?;
        if reach.is_some_and(|reach| !boxes_overlap(&reach, near, tol)) {
            continue;
        }
        if let Some(c) = edge::curve(b, e)? {
            out.push((c.clone(), edge::interval(b, e)?));
        }
    }
    Ok(out)
}

/// Whether, on one of the faces `faces`, an edge of `changed` meets another edge of the face that
/// it shares no vertex with. A boundary moved in place over something else on its own face (the
/// root of a stub on a wall whose rim round comes down across it) crosses the outline of that
/// face, not another face, so [`faces_break_through`] does not see it; nor does the validity
/// check where both are parts of one loop. A pair that cannot be computed counts as meeting.
///
/// # Errors
/// Propagates cancellation, unported dependencies, and topology read errors.
pub(in crate::offset) fn outlines_cross(
    kernel: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    changed: &[EdgeId],
) -> Result<bool> {
    let tol = b.tolerance();
    for &f in faces {
        kernel.check_cancelled(OP_DETECT)?;
        let mut on = Vec::new();
        for e in face_edges(b, f)? {
            let Some(c) = edge::curve(b, e)? else {
                continue;
            };
            let bx = ignored(edge_bounding_box(kernel, b, e, false))?;
            let (s, t) = edge::start_end_vertices(b, e)?;
            on.push((e, c.clone(), edge::interval(b, e)?, bx, [s, t]));
        }
        for (i, (e, c, ivl, bx, ends)) in on.iter().enumerate() {
            if !changed.contains(e) {
                continue;
            }
            for (j, (g, d, other, by, others)) in on.iter().enumerate() {
                if i == j
                    || (j < i && changed.contains(g))
                    || ends.iter().flatten().any(|v| others.contains(&Some(*v)))
                    || matches!((bx, by), (Some(x), Some(y)) if !boxes_overlap(x, y, tol))
                {
                    continue;
                }
                let met = ignored(c.global_curve_intersect::<NoObject>(
                    kernel,
                    ivl,
                    d,
                    other,
                    tol,
                    &CurveIntersectOptions {
                        skip_global_coincidence_check: false,
                        handles: [None, None],
                        analytic_handles: [None, None],
                    },
                ))?;
                if met.is_none_or(|roots| !roots.as_slice().is_empty()) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The middle of each piece of `c` over `ivl` between the places it meets the curves
/// `against`, without the pieces no longer than `2 * tol`; `None` where a longer piece runs along
/// one of them.
fn piece_middles(
    kernel: &Kernel,
    c: &Curve,
    ivl: &Extent1d,
    against: &[(Curve, Extent1d)],
    tol: f64,
) -> Result<Option<Vec<Point3>>> {
    let mut cuts = vec![ivl.min(), ivl.max()];
    let mut along = Vec::new();
    for (d, other) in against {
        let roots = c.global_curve_intersect::<NoObject>(
            kernel,
            ivl,
            d,
            other,
            tol,
            &CurveIntersectOptions {
                skip_global_coincidence_check: false,
                handles: [None, None],
                analytic_handles: [None, None],
            },
        )?;
        for root in roots.as_slice() {
            let from = root.start.param(0)?;
            cuts.push(from);
            if root.solution_type == SolutionType::RangeOfValues {
                let to = root.end.param(0)?;
                cuts.push(to);
                along.push((from.min(to), from.max(to)));
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    for (lo, hi) in cuts.iter().zip(cuts.iter().skip(1)) {
        let t = 0.5 * (lo + hi);
        let (a, p, z) = (
            c.evaluate_point(kernel, *lo)?,
            c.evaluate_point(kernel, t)?,
            c.evaluate_point(kernel, *hi)?,
        );
        if a.distance(p) + p.distance(z) <= 2.0 * tol {
            continue;
        }
        if along.iter().any(|&(from, to)| t > from && t < to) {
            return Ok(None);
        }
        out.push(p);
    }
    Ok(Some(out))
}

/// Whether `p`, dropped onto `surface`, is inside `face`, not on its boundary.
fn inside_face(
    kernel: &Kernel,
    b: &mut Brep,
    face: FaceId,
    surface: &Surface,
    p: Point3,
) -> Result<bool> {
    let domain = b.face(face)?.uv_domain;
    let Some(uv) = curve_uv(kernel, None, surface, &domain, 0.0, p)? else {
        return Ok(false);
    };
    Ok(face_classify_uv(kernel, b, face, uv)? == PointClassType::Face)
}

fn valid_box(a: &Extent3d) -> Option<(Point3, Point3)> {
    let (lo, hi) = (a.min(), a.max());
    let ok = lo.x.is_finite()
        && lo.y.is_finite()
        && lo.z.is_finite()
        && hi.x.is_finite()
        && hi.y.is_finite()
        && hi.z.is_finite()
        && lo.x <= hi.x
        && lo.y <= hi.y
        && lo.z <= hi.z;
    ok.then_some((lo, hi))
}

fn box_corners(lo: Point3, hi: Point3) -> [Point3; 8] {
    [
        Point3::new(lo.x, lo.y, lo.z),
        Point3::new(hi.x, lo.y, lo.z),
        Point3::new(lo.x, hi.y, lo.z),
        Point3::new(hi.x, hi.y, lo.z),
        Point3::new(lo.x, lo.y, hi.z),
        Point3::new(hi.x, lo.y, hi.z),
        Point3::new(lo.x, hi.y, hi.z),
        Point3::new(hi.x, hi.y, hi.z),
    ]
}

fn box_dist2_range(c: Point3, lo: Point3, hi: Point3) -> (f64, f64) {
    let cx = c.x.max(lo.x).min(hi.x);
    let cy = c.y.max(lo.y).min(hi.y);
    let cz = c.z.max(lo.z).min(hi.z);
    let min_d2 = (c.x - cx) * (c.x - cx) + (c.y - cy) * (c.y - cy) + (c.z - cz) * (c.z - cz);
    let dx = (c.x - lo.x).abs().max((c.x - hi.x).abs());
    let dy = (c.y - lo.y).abs().max((c.y - hi.y).abs());
    let dz = (c.z - lo.z).abs().max((c.z - hi.z).abs());
    (min_d2, dx * dx + dy * dy + dz * dz)
}

fn plane_unit_normal(p: &crate::surface::plane::Plane) -> Option<(Point3, Vec3)> {
    let pos = p.position();
    let n = pos.x_axis().cross(pos.y_axis());
    let len = n.length();
    (len.is_finite() && len > 1.0e-12).then_some((pos.origin(), n / len))
}

/// The plane `surface` is, as a point and its unit normal: a plane's own, or the one a B-spline
/// net is proved to lie on ([`implicit::plane_of_net`]). A moved plane face is such a net once the
/// local operation has extended it ([`Surface::extended_sides_keeping_parameters`]).
/// `None` for any other surface, a net fitted to a definition among them: the definition is the
/// surface, and it can be curved where the net is flat.
///
/// # Errors
/// Cancellation and unported dependencies.
fn plane_through(surface: &Surface) -> Result<Option<(Point3, Vec3)>> {
    Ok(match surface.kind() {
        SurfaceKind::Plane(p) => plane_unit_normal(p),
        SurfaceKind::BSpline(net) if !surface.net_is_fitted() => {
            match ignored(implicit::plane_of_net(net))?.flatten() {
                Some(Implicit::Plane { origin, normal }) => Some((origin, normal)),
                _ => None,
            }
        }
        _ => None,
    })
}

/// Conservative O(1) test for whether `surface` can come within `tol` of any point in `bx`.
/// Returns `true` for non-analytic kinds or degenerate data so no breakthrough is ever missed.
fn surface_can_meet_box(surface: &Surface, bx: &Extent3d, tol: f64) -> bool {
    let Some((lo, hi)) = valid_box(bx) else {
        return true;
    };
    let corners = box_corners(lo, hi);
    match surface.kind() {
        SurfaceKind::Plane(p) => {
            let Some((origin, n)) = plane_unit_normal(p) else {
                return true;
            };
            let mut d_min = f64::INFINITY;
            let mut d_max = f64::NEG_INFINITY;
            for pt in corners {
                let d = (pt - origin).dot(n);
                d_min = d_min.min(d);
                d_max = d_max.max(d);
            }
            !(d_min > tol || d_max < -tol)
        }
        SurfaceKind::Sphere(sp) => {
            let c = sp.base.position.origin();
            let r = sp.radius.abs();
            if !r.is_finite() {
                return true;
            }
            let (min_d2, max_d2) = box_dist2_range(c, lo, hi);
            let outer = r + tol;
            if min_d2 > outer * outer {
                return false;
            }
            let inner = r - tol;
            !(inner > 0.0 && max_d2 < inner * inner)
        }
        SurfaceKind::Cone(co) if co.cylinder => {
            let pos = &co.rev.position;
            let origin = pos.origin();
            let (x_ax, y_ax) = (pos.x_axis(), pos.y_axis());
            let r = co.base_radius().abs();
            if !r.is_finite() {
                return true;
            }
            let mut x_lo = f64::INFINITY;
            let mut x_hi = f64::NEG_INFINITY;
            let mut y_lo = f64::INFINITY;
            let mut y_hi = f64::NEG_INFINITY;
            let mut max_r2 = 0.0_f64;
            for pt in corners {
                let v = pt - origin;
                let px = v.dot(x_ax);
                let py = v.dot(y_ax);
                x_lo = x_lo.min(px);
                x_hi = x_hi.max(px);
                y_lo = y_lo.min(py);
                y_hi = y_hi.max(py);
                max_r2 = max_r2.max(px * px + py * py);
            }
            let cx = 0.0_f64.max(x_lo).min(x_hi);
            let cy = 0.0_f64.max(y_lo).min(y_hi);
            let min_r2 = cx * cx + cy * cy;
            let outer = r + tol;
            if min_r2 > outer * outer {
                return false;
            }
            let inner = r - tol;
            !(inner > 0.0 && max_r2 < inner * inner)
        }
        SurfaceKind::Torus(t) => {
            let pos = &t.base.position;
            let c = pos.origin();
            let z_ax = pos.z_axis();
            let major = t.major_radius().abs();
            let minor = t.minor_radius().abs();
            if !(major.is_finite() && minor.is_finite()) {
                return true;
            }
            let mut z_lo = f64::INFINITY;
            let mut z_hi = f64::NEG_INFINITY;
            for pt in corners {
                let z = (pt - c).dot(z_ax);
                z_lo = z_lo.min(z);
                z_hi = z_hi.max(z);
            }
            if z_lo > minor + tol || z_hi < -(minor + tol) {
                return false;
            }
            let (min_d2, max_d2) = box_dist2_range(c, lo, hi);
            let outer = major + minor + tol;
            if min_d2 > outer * outer {
                return false;
            }
            let inner = major - minor - tol;
            !(inner > 0.0 && max_d2 < inner * inner)
        }
        _ => true,
    }
}

/// Conservative O(1) analytic test rejecting pairs that cannot cross transversally (parallel
/// planes, disjoint/nested spheres, parallel disjoint/nested cylinders).
fn surfaces_can_cross_transversally(s1: &Surface, s2: &Surface, tol: f64) -> bool {
    match (s1.kind(), s2.kind()) {
        (SurfaceKind::Plane(p1), SurfaceKind::Plane(p2)) => {
            let (Some((_, n1)), Some((_, n2))) = (plane_unit_normal(p1), plane_unit_normal(p2))
            else {
                return true;
            };
            n1.cross(n2).length() > 1.0e-3
        }
        (SurfaceKind::Sphere(a), SurfaceKind::Sphere(b)) => {
            let d = a.base.position.origin().distance(b.base.position.origin());
            let (ra, rb) = (a.radius.abs(), b.radius.abs());
            if !(d.is_finite() && ra.is_finite() && rb.is_finite()) {
                return true;
            }
            if d > ra + rb + tol {
                return false;
            }
            if d + ra.min(rb) < ra.max(rb) - tol {
                return false;
            }
            !(d <= tol && (ra - rb).abs() <= tol)
        }
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) if a.cylinder && b.cylinder => {
            let (za, zb) = (a.rev.position.z_axis(), b.rev.position.z_axis());
            if za.cross(zb).length() > 1.0e-3 {
                return true;
            }
            let delta = b.rev.position.origin() - a.rev.position.origin();
            let perp = delta - za * delta.dot(za);
            let d = perp.length();
            let (ra, rb) = (a.base_radius().abs(), b.base_radius().abs());
            if !(d.is_finite() && ra.is_finite() && rb.is_finite()) {
                return true;
            }
            if d > ra + rb + tol {
                return false;
            }
            if d + ra.min(rb) < ra.max(rb) - tol {
                return false;
            }
            !(d <= tol && (ra - rb).abs() <= tol)
        }
        _ => true,
    }
}

/// Whether two surfaces that cannot cross at an angle ([`surfaces_can_cross_transversally`]), each
/// near the other's face ([`surface_can_meet_box`]), are one surface: parallel planes that near
/// are; spheres and cylinders are where their centres and radii agree, and else lie apart.
fn on_one_surface(s1: &Surface, s2: &Surface, tol: f64) -> bool {
    match (s1.kind(), s2.kind()) {
        (SurfaceKind::Sphere(a), SurfaceKind::Sphere(b)) => {
            (a.radius.abs() - b.radius.abs()).abs() <= tol
                && a.base.position.origin().distance(b.base.position.origin()) <= tol
        }
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => {
            let z = a.rev.position.z_axis();
            let delta = b.rev.position.origin() - a.rev.position.origin();
            (a.base_radius().abs() - b.base_radius().abs()).abs() <= tol
                && (delta - z * delta.dot(z)).length() <= tol
        }
        _ => true,
    }
}

fn boxes_overlap(a: &Extent3d, b: &Extent3d, tol: f64) -> bool {
    let (Some((amin, amax)), Some((bmin, bmax))) = (valid_box(a), valid_box(b)) else {
        return false;
    };
    amin.x <= bmax.x + tol
        && bmin.x <= amax.x + tol
        && amin.y <= bmax.y + tol
        && bmin.y <= amax.y + tol
        && amin.z <= bmax.z + tol
        && bmin.z <= amax.z + tol
}

/// Where along each intersection curve [`detect_breakthrough`] looks for a crossing.
/// Non-cardinal fractions avoid landing directly on a periodic sphere/cylinder seam.
const CROSSING_AT: [f64; 4] = [0.17, 0.37, 0.61, 0.83];

/// Whether faces `m` and `u` of `built` cross at an angle inside both, looked for at the
/// fractions `at` of each curve their surfaces meet in. `None` where the surfaces'
/// intersection could not be found.
#[allow(clippy::too_many_arguments)]
fn faces_cross_transversally_inside(
    kernel: &Kernel,
    built: &mut Brep,
    m: FaceId,
    s1: &Surface,
    bm: &Extent3d,
    u: FaceId,
    s2: &Surface,
    bu: &Extent3d,
    tol: f64,
    at: &[f64],
) -> Result<Option<bool>> {
    let dom1 = built.face(m)?.uv_domain;
    let dom2 = built.face(u)?.uv_domain;
    // Two flat faces meet along one line, cut where it meets their edges, avoiding SSI entirely.
    if let Some(p1) = plane_through(s1)? {
        if let Some(p2) = plane_through(s2)? {
            if let Some(crossed) = plane_plane_cross_inside(
                kernel, built, m, s1, p1, &dom1, bm, u, s2, p2, &dom2, bu, tol,
            )? {
                return Ok(Some(crossed));
            }
        }
    }
    let angle_tol = 20.0 * PI / 180.0;
    let Some(ssi) = ignored(s1.global_surface_intersect(
        kernel,
        &dom1,
        s2,
        &dom2,
        [false, false],
        Some(tol),
        Some(angle_tol),
    ))?
    else {
        return Ok(None);
    };

    for (idx, curve) in ssi.curves_3d.iter().enumerate() {
        let ivl = curve.natural_interval();
        let mut prev = None;
        let mut approx_len = 0.0;
        let mut pts_ok = true;
        for step in 0..=4u8 {
            let t = ivl.evaluate(f64::from(step) / 4.0);
            let Some(p) = ignored(curve.evaluate_point(kernel, t))? else {
                pts_ok = false;
                break;
            };
            if let Some(q) = prev {
                approx_len += p.distance(q);
            }
            prev = Some(p);
        }
        if !pts_ok || !approx_len.is_finite() || approx_len <= 2.0 * tol {
            continue;
        }
        let uv_c1 = ssi.surface1_uv_curves.get(idx).and_then(Option::as_ref);
        let uv_c2 = ssi.surface2_uv_curves.get(idx).and_then(Option::as_ref);
        for &frac in at {
            let t = ivl.evaluate(frac);
            let Some(p3) = ignored(curve.evaluate_point(kernel, t))? else {
                continue;
            };
            let Some(uv1) = curve_uv(kernel, uv_c1, s1, &dom1, t, p3)? else {
                continue;
            };
            let Some(uv2) = curve_uv(kernel, uv_c2, s2, &dom2, t, p3)? else {
                continue;
            };
            let (Some(n1), Some(n2)) = (
                ignored(s1.evaluate_normal(kernel, uv1, Side::Left, Side::Left))?,
                ignored(s2.evaluate_normal(kernel, uv2, Side::Left, Side::Left))?,
            ) else {
                continue;
            };
            if n1.cross(n2).length() <= 1.0e-3 {
                continue;
            }
            let c1 = ignored(face_classify_uv(kernel, built, m, uv1))?;
            if c1 != Some(PointClassType::Face) {
                continue;
            }
            let c2 = ignored(face_classify_uv(kernel, built, u, uv2))?;
            if c2 == Some(PointClassType::Face) {
                return Ok(Some(true));
            }
        }
    }
    Ok(Some(false))
}

/// Whether two flat faces that cross only touch: one of them reaches past the other's plane, on one
/// side, no farther than two points the merge takes for one can lie apart. An intersection point
/// stands for every point within the intersection tolerance, twice `tol`
/// ([`crate::geom::tol::xsect_tol3d`]), so two of them can be one up to `4 tol` apart. No wall
/// opens there: some of the faces' corners would be joined and some not, and the regions left
/// could not be told apart. `false` where a face is not flat.
///
/// # Errors
/// Those of the edge queries.
fn grazes(
    kernel: &Kernel,
    built: &Brep,
    (m, s1): (FaceId, &Surface),
    (u, s2): (FaceId, &Surface),
    tol: f64,
) -> Result<bool> {
    let (Some(p1), Some(p2)) = (plane_through(s1)?, plane_through(s2)?) else {
        return Ok(false);
    };
    for (face, (origin, normal)) in [(m, p2), (u, p1)] {
        let (mut below, mut above, mut size) = (0.0_f64, 0.0_f64, 0.0_f64);
        for e in face_edges(built, face)? {
            kernel.check_cancelled(OP_DETECT)?;
            // a straight edge's ends, or the box of any other
            let straight =
                edge::curve(built, e)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
            let (start, end) = edge::start_end_vertices(built, e)?;
            let points = if let (true, Some(a), Some(b)) = (straight, start, end) {
                vec![built.vertex(a)?.point, built.vertex(b)?.point]
            } else {
                let bounds = edge_bounding_box(kernel, built, e, true)?;
                box_corners(bounds.min(), bounds.max()).to_vec()
            };
            for p in points {
                let height = (p - origin).dot(normal);
                below = below.max(-height);
                above = above.max(height);
                size = size.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
            }
        }
        if within_contact_tol(below.min(above), 4.0 * tol, size) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether flat faces `m`, on the plane `(o1, n1)`, and `u`, on `(o2, n2)`, cross at an angle
/// inside both. The planes meet along one line. Each face's edges cut it where they meet the
/// other plane, so a piece between two cuts lies wholly inside a face or wholly outside it, and
/// its middle tells which (solidcraft#13701: points at fixed fractions of the line can all lie on
/// ribs standing on the face). `None` where the planes are too near parallel to have a line, or an
/// edge could not be met with the other plane.
///
/// # Errors
/// Cancellation, unported dependencies and those of the face queries.
#[allow(clippy::too_many_arguments)]
fn plane_plane_cross_inside(
    kernel: &Kernel,
    built: &mut Brep,
    m: FaceId,
    s1: &Surface,
    (o1, n1): (Point3, Vec3),
    dom1: &crate::geom::extent2d::Extent2d,
    bm: &Extent3d,
    u: FaceId,
    s2: &Surface,
    (o2, n2): (Point3, Vec3),
    dom2: &crate::geom::extent2d::Extent2d,
    bu: &Extent3d,
    tol: f64,
) -> Result<Option<bool>> {
    let dir_raw = n1.cross(n2);
    let dir_len = dir_raw.length();
    if dir_len <= 1.0e-3 {
        return Ok(Some(false));
    }
    let dir = dir_raw / dir_len;
    let n12 = n1.dot(n2);
    let denom = 1.0 - n12 * n12;
    if denom <= 1.0e-12 {
        return Ok(None);
    }
    let d1 = n1.dot(o1);
    let d2 = n2.dot(o2);
    let p0 = n1 * ((d1 - n12 * d2) / denom) + n2 * ((d2 - n12 * d1) / denom);
    let (Some((lo1, hi1)), Some((lo2, hi2))) = (valid_box(bm), valid_box(bu)) else {
        return Ok(None);
    };
    let lo = Point3::new(
        lo1.x.max(lo2.x) - tol,
        lo1.y.max(lo2.y) - tol,
        lo1.z.max(lo2.z) - tol,
    );
    let hi = Point3::new(
        hi1.x.min(hi2.x) + tol,
        hi1.y.min(hi2.y) + tol,
        hi1.z.min(hi2.z) + tol,
    );
    let mut t_lo = f64::NEG_INFINITY;
    let mut t_hi = f64::INFINITY;
    for (o, d, b_lo, b_hi) in [
        (p0.x, dir.x, lo.x, hi.x),
        (p0.y, dir.y, lo.y, hi.y),
        (p0.z, dir.z, lo.z, hi.z),
    ] {
        if d.abs() <= 1.0e-15 {
            if o < b_lo || o > b_hi {
                return Ok(Some(false));
            }
        } else {
            let a = (b_lo - o) / d;
            let b = (b_hi - o) / d;
            t_lo = t_lo.max(a.min(b));
            t_hi = t_hi.min(a.max(b));
            if t_lo > t_hi {
                return Ok(Some(false));
            }
        }
    }
    if !(t_lo.is_finite() && t_hi.is_finite()) || t_hi - t_lo <= 2.0 * tol {
        return Ok(Some(false));
    }
    let mut cuts = vec![t_lo, t_hi];
    for (face, on, normal) in [(m, o2, n2), (u, o1, n1)] {
        for e in face_edges(built, face)? {
            kernel.check_cancelled(OP_DETECT)?;
            let crossings = match edge_plane_crossings(kernel, built, e, on, normal) {
                Ok(crossings) => crossings,
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            for crossing in crossings {
                let ends = match crossing {
                    PlaneCrossing::Point(at) => [Some(at), None],
                    PlaneCrossing::Along { start, end } => [Some(start), Some(end)],
                };
                cuts.extend(
                    ends.into_iter()
                        .flatten()
                        .map(|at| (at.point - p0).dot(dir))
                        .filter(|t| t_lo < *t && *t < t_hi),
                );
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    for (&from, &to) in cuts.iter().zip(cuts.iter().skip(1)) {
        kernel.check_cancelled(OP_DETECT)?;
        if to - from <= 2.0 * tol {
            continue;
        }
        let p3 = p0 + dir * (from + (to - from) * 0.5);
        let Some(uv1) = curve_uv(kernel, None, s1, dom1, 0.0, p3)? else {
            continue;
        };
        let Some(uv2) = curve_uv(kernel, None, s2, dom2, 0.0, p3)? else {
            continue;
        };
        if ignored(face_classify_uv(kernel, built, m, uv1))? != Some(PointClassType::Face) {
            continue;
        }
        if ignored(face_classify_uv(kernel, built, u, uv2))? == Some(PointClassType::Face) {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

fn curve_uv(
    kernel: &Kernel,
    uv_curve: Option<&Curve>,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    t: f64,
    p3: Point3,
) -> Result<Option<Point2>> {
    if let Some(c) = uv_curve {
        if let Some(p) = ignored(c.evaluate_point(kernel, t))? {
            return Ok(Some(Point2::new(p.x, p.y)));
        }
    }
    let Some(dropped) =
        ignored(surface.drop_point::<NoObject>(kernel, p3, domain, &DropPointOptions::default()))?
    else {
        return Ok(None);
    };
    Ok(dropped.success.then_some(dropped.result_uv))
}

/// Tags every live offset face in `notifications.attributes` with the void-side
/// [`OrientType`] of its source face use in `original` (`+1` for `Same`, `-1` for
/// `Opposite`) using `Behavior::Copy`, so every split piece produced by `PiecewiseMerge`
/// inherits it.
pub(super) fn mark_void_side_orientations(
    exec: &OffsetExecutive,
    original: &Brep,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    let Some(offset) = exec.offset_brep() else {
        return Ok(());
    };
    clear_void_side_orientations(offset, notifications)?;
    let live: BTreeSet<FaceId> = offset.face_list().iter().copied().collect();
    let mut marked: BTreeSet<FaceId> = BTreeSet::new();
    for orig_fu in exec.faceuse_to_faces.all_firsts() {
        let orient = eu::faceuse_orientation(original, orig_fu)?;
        let value = if orient == OrientType::Same { 1 } else { -1 };
        for off_face in exec.faceuse_to_faces.seconds(orig_fu) {
            if live.contains(&off_face) && marked.insert(off_face) {
                let key = (notifications.result_key_of)(EntityRef::Face(off_face)).key;
                let attr = Attribute::long(ids::OFFSET_VOID_ORIENT, value, Behavior::Copy);
                let handle = notifications.attributes.insert(attr)?;
                notifications.attributes.add_attribute(key, handle)?;
            }
        }
    }
    Ok(())
}

/// Removes all temporary [`ids::OFFSET_VOID_ORIENT`] attributes from the live faces of `brep` in
/// `notifications.attributes`.
pub(super) fn clear_void_side_orientations(
    brep: &Brep,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<()> {
    for &f in brep.face_list() {
        let key = (notifications.result_key_of)(EntityRef::Face(f)).key;
        while let Some(h) = notifications
            .attributes
            .find_attribute(key, ids::OFFSET_VOID_ORIENT)
        {
            notifications.attributes.remove_attribute(key, h, false)?;
        }
    }
    Ok(())
}

/// For every face of the offset, whether it comes from the outer skin of a piece the operation
/// moves a face of, for [`moved_skin_lost`]. The piece is the region of material the moved face
/// bounds, and its outer skin the source faces of that region whose other side is the region
/// around the piece ([`around_piece`]): the infinite one, or the hollow of another piece it lies
/// in. Empty when the operation moves no face of such a piece.
///
/// # Errors
/// Those of the face, face use and shell queries.
pub(super) fn skin_of_moved(
    exec: &OffsetExecutive,
    original: &Brep,
) -> Result<BTreeMap<FaceId, bool>> {
    let region = |fu| -> Result<Option<RegionId>> {
        let Some(shell) = original.faceuse(fu)?.shell else {
            return Ok(None);
        };
        Ok(original.shell(shell)?.region)
    };
    // the regions on the material side and on the void side of a source face use
    let sides = |fu| -> Result<Option<(FaceId, RegionId, Option<RegionId>)>> {
        let Some(face) = original.faceuse(fu)?.face else {
            return Ok(None);
        };
        let mate = match face_p2::faceuses(original, face)? {
            (Some(a), Some(b)) if a == fu => b,
            (Some(a), Some(b)) if b == fu => a,
            _ => return Ok(None),
        };
        let void = region(fu)?;
        Ok(region(mate)?.map(|material| (face, material, void)))
    };
    let mut pieces = BTreeSet::new();
    for fu in exec.faceuse_to_faces.all_firsts() {
        if let Some((face, material, _)) = sides(fu)? {
            if exec.moved_faces.contains(&face) {
                pieces.insert(material);
            }
        }
    }
    let mut next_to: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    for face in bp1::faces(original, None)? {
        let (Some(a), Some(b)) = face_p2::faceuses(original, face)? else {
            continue;
        };
        if let (Some(a), Some(b)) = (region(a)?, region(b)?) {
            next_to.entry(a).or_default().insert(b);
            next_to.entry(b).or_default().insert(a);
        }
    }
    let infinite = original.infinite_region();
    let around: BTreeSet<(RegionId, RegionId)> = pieces
        .iter()
        .flat_map(|&piece| {
            let voids = infinite.map(|outside| around_piece(&next_to, outside, piece));
            voids.into_iter().flatten().map(move |void| (piece, void))
        })
        .collect();
    let mut skin = BTreeMap::new();
    for fu in exec.faceuse_to_faces.all_firsts() {
        let Some((_, material, void)) = sides(fu)? else {
            continue;
        };
        let outer = void.is_some_and(|void| around.contains(&(material, void)));
        for off_face in exec.faceuse_to_faces.seconds(fu) {
            *skin.entry(off_face).or_insert(false) |= outer;
        }
    }
    if !skin.values().any(|&outer| outer) {
        skin.clear();
    }
    Ok(skin)
}

/// The regions beside the region `piece` that `outside` reaches through the faces between regions
/// (`next_to`) without passing through `piece`: the space around it, not its own hollows, which
/// are reached through it only.
fn around_piece(
    next_to: &BTreeMap<RegionId, BTreeSet<RegionId>>,
    outside: RegionId,
    piece: RegionId,
) -> BTreeSet<RegionId> {
    let beside = |r: RegionId| next_to.get(&r).into_iter().flatten().copied();
    let mut reached = BTreeSet::from([outside]);
    let mut stack = vec![outside];
    while let Some(r) = stack.pop() {
        for next in beside(r) {
            if next != piece && reached.insert(next) {
                stack.push(next);
            }
        }
    }
    beside(piece).filter(|r| reached.contains(r)).collect()
}

/// Whether the piece whose face moved is gone from `result`: no face is left of its outer skin
/// (`skin`, from [`skin_of_moved`]).
///
/// Where the offset's outer skin does not close, `make_manifold` drops all of it, since both
/// sides of its faces are one region. A hollow of the body and any other piece are closed on
/// their own, so they are left, and the body would be the hollow, filled, or the other piece. A
/// face the operation made itself, not in `skin`, may belong to the skin, so with one the
/// piece is taken to be there.
///
/// # Errors
/// Those of the face query.
pub(super) fn moved_skin_lost(result: &Brep, skin: &BTreeMap<FaceId, bool>) -> Result<bool> {
    let faces = bp1::faces(result, None)?;
    Ok(!skin.is_empty() && !faces.is_empty() && faces.iter().all(|f| skin.get(f) == Some(&false)))
}

/// How a face of the body bounds its material, for the face its offset is ([`void_sides`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VoidSide {
    /// The orientation of the face use on the side away from the material.
    orient: OrientType,
    /// Whether the face is of the outer skin of a piece, not of a hollow in one: the material is
    /// on its far side from the infinite region.
    piece: bool,
    /// The skin of the body the face is of, by the shell on its void side.
    skin: ShellId,
}

/// For every face of the offset of a body of more than one closed skin (separate pieces, or
/// hollows), how the source face it is the offset of bounds the material. Empty for a body of one
/// skin, which holds no other to move over.
///
/// # Errors
/// Those of the region, face use and shell queries.
pub(super) fn void_sides(
    exec: &OffsetExecutive,
    original: &Brep,
) -> Result<BTreeMap<FaceId, VoidSide>> {
    let mut sides = BTreeMap::new();
    if bp1::regions(original, None)?.len() <= 2 {
        return Ok(sides);
    }
    let Some(depth) = region_depths(original)? else {
        return Ok(sides);
    };
    for orig_fu in exec.faceuse_to_faces.all_firsts() {
        let Some(face) = original.faceuse(orig_fu)?.face else {
            continue;
        };
        let orient = eu::faceuse_orientation(original, orig_fu)?;
        let Some([void, material]) = regions_across(original, face, orient)? else {
            return Ok(BTreeMap::new());
        };
        let piece = depth.get(&void) < depth.get(&material);
        let Some(skin) = original.faceuse(orig_fu)?.shell else {
            return Ok(BTreeMap::new());
        };
        for off_face in exec.faceuse_to_faces.seconds(orig_fu) {
            sides.entry(off_face).or_insert(VoidSide {
                orient,
                piece,
                skin,
            });
        }
    }
    Ok(sides)
}

/// The region on the side of `face` whose face use is oriented `void_side`, and the one on its
/// other side. `None` where one is missing, or both face uses are oriented alike.
fn regions_across(b: &Brep, face: FaceId, void_side: OrientType) -> Result<Option<[RegionId; 2]>> {
    let (Some(fu_a), Some(fu_b)) = face_p2::faceuses(b, face)? else {
        return Ok(None);
    };
    let (Some(sh_a), Some(sh_b)) = (b.faceuse(fu_a)?.shell, b.faceuse(fu_b)?.shell) else {
        return Ok(None);
    };
    let (Some(r_a), Some(r_b)) = (b.shell(sh_a)?.region, b.shell(sh_b)?.region) else {
        return Ok(None);
    };
    let a_void = b.faceuse(fu_a)?.orientation == void_side;
    let b_void = b.faceuse(fu_b)?.orientation == void_side;
    Ok(match (a_void, b_void) {
        (true, false) => Some([r_a, r_b]),
        (false, true) => Some([r_b, r_a]),
        _ => None,
    })
}

/// How many skins lie between the infinite region of `b` and each region: 0 for the infinite one.
/// `None` where there is no infinite region or a face has no region on a side.
fn region_depths(b: &Brep) -> Result<Option<BTreeMap<RegionId, usize>>> {
    let Some(infinite) = b.infinite_region() else {
        return Ok(None);
    };
    let mut next_to: BTreeMap<RegionId, BTreeSet<RegionId>> = BTreeMap::new();
    for face in bp1::faces(b, None)? {
        let Some([r, s]) = regions_across(b, face, OrientType::Same)? else {
            return Ok(None);
        };
        next_to.entry(r).or_default().insert(s);
        next_to.entry(s).or_default().insert(r);
    }
    let mut depth = BTreeMap::from([(infinite, 0)]);
    let mut ring = vec![infinite];
    let mut deep = 0;
    while !ring.is_empty() {
        deep += 1;
        let beside: BTreeSet<RegionId> = ring
            .iter()
            .filter_map(|r| next_to.get(r))
            .flatten()
            .copied()
            .collect();
        ring = beside
            .into_iter()
            .filter(|r| !depth.contains_key(r))
            .collect();
        depth.extend(ring.iter().map(|&r| (r, deep)));
    }
    Ok(Some(depth))
}

/// The regions of `result` that are material where one skin of the body moved over another
/// whole, crossing none of its faces (#37378): a face moved past a separate piece, a piece grown
/// past the hollow it lies in, or a wall moved past a hollow. The skins are then nested another
/// way than before, so a region counts by its winding number, not by how deep it lies: 2 in a
/// piece inside another is material, and -1 in a hollow outside every piece is not.
///
/// `None`, for the body to be kept and checked as it is, where that is not what happened:
///
/// - every region is 0 or 1, no skin having moved over another;
/// - which skin lies in which cannot be told ([`nest_loose_skins`]);
/// - the winding cannot be read (a face `sides`, from [`void_sides`], does not know);
/// - a skin is turned inside out: a piece's bounds void on its inside now, or a hollow's material;
/// - two skins cross, or lie on each other where neither can be shown to be whole on one side of
///   the other ([`skins_touching`], [`skins_are_nested`]), or leave a bare wall between them
///   ([`leaves_bare_wall`]);
/// - a face is gone, as where the stitching made one face of two that lie on each other.
///
/// # Errors
/// Those of the face, face use and shell queries, of [`skins_touching`] and of
/// [`skins_are_nested`].
pub(super) fn material_past_swallowed_skins(
    kernel: &mut Kernel,
    result: &mut Brep,
    sides: &BTreeMap<FaceId, VoidSide>,
) -> Result<Option<Vec<RegionId>>> {
    if sides.is_empty() {
        return Ok(None);
    }
    let nested = nest_loose_skins(kernel, result, sides)?;
    let winding = match region_windings(result, |f| sides.get(&f).map(|s| s.orient)) {
        Ok(winding) => winding,
        Err(e)
            if matches!(
                e.offset_failure(),
                Some(OffsetFailure::BreakthroughWindingUnresolved { .. })
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if !nested || winding.values().all(|w| matches!(w, 0 | 1)) {
        return Ok(None);
    }
    let Some(depth) = region_depths(result)? else {
        return Ok(None);
    };
    let faces: BTreeSet<FaceId> = bp1::faces(result, None)?.into_iter().collect();
    if sides.keys().any(|f| !faces.contains(f)) {
        return Ok(None);
    }
    for face in faces {
        let Some(side) = sides.get(&face) else {
            return Ok(None);
        };
        let Some([void, material]) = regions_across(result, face, side.orient)? else {
            return Ok(None);
        };
        if side.piece != (depth.get(&void) < depth.get(&material)) {
            return Ok(None);
        }
    }
    let Some(touching) = skins_touching(kernel, result, |f| sides.get(&f).map(|s| s.skin))? else {
        return Ok(None);
    };
    if !touching.is_empty() {
        let Some(skins) = body_skins(kernel, result, sides, &depth)? else {
            return Ok(None);
        };
        let pairs = skins.pairs_of(&touching);
        if !skins_are_nested(kernel, result, &skins, &pairs)?
            || leaves_bare_wall(kernel, result, &skins, &winding, &touching)?
        {
            return Ok(None);
        }
    }
    Ok(Some(material(winding)))
}

/// Whether every closed skin of `b` still lies in the region it is recorded in, clear of the
/// others, after faces of `b` were moved in place. A face moved past a separate piece or a
/// hollow whole crosses none of its faces ([`faces_break_through`] finds nothing), and the piece
/// would be left as a hollow in the block (#37378): [`p6::misplaced_skins`] names it. `false`
/// where it cannot be told.
///
/// # Errors
/// Those of the region query and of [`skins_touching`], cancellation and unported dependencies.
pub(in crate::offset) fn skins_in_place(kernel: &mut Kernel, b: &mut Brep) -> Result<bool> {
    if bp1::regions(b, None)?.len() <= 2 {
        return Ok(true);
    }
    let Some(depth) = region_depths(b)? else {
        return Ok(false);
    };
    // each face's skin, by the shell on the side nearer the infinite region
    let mut skins: BTreeMap<FaceId, ShellId> = BTreeMap::new();
    for f in bp1::faces(b, None)? {
        let mut outer: Option<(usize, ShellId)> = None;
        for fu in <[_; 2]>::from(face_p2::faceuses(b, f)?)
            .into_iter()
            .flatten()
        {
            let Some(shell) = b.faceuse(fu)?.shell else {
                return Ok(false);
            };
            let Some(&deep) = b.shell(shell)?.region.and_then(|r| depth.get(&r)) else {
                return Ok(false);
            };
            if outer.is_none_or(|(least, _)| deep < least) {
                outer = Some((deep, shell));
            }
        }
        let Some((_, shell)) = outer else {
            return Ok(false);
        };
        skins.insert(f, shell);
    }
    let moves = ignored(p6::misplaced_skins(kernel, b, &depth))?.flatten();
    Ok(moves.is_some_and(|m| m.is_empty())
        && skins_touching(kernel, b, |f| skins.get(&f).copied())?.is_some_and(|t| t.is_empty()))
}

/// Puts each skin of `result` left outside the region it lies in into it
/// ([`p6::misplaced_skins`]): a whole ball closes when its
/// face is made, before the skins inside it are. Whether every skin is in its region now; where
/// that cannot be told, or a skin to be moved could cross another, nothing is moved.
///
/// One point of a skin tells where it lies, and that point can be on another skin where the two lie
/// on each other. Then points of each clear of the other tell ([`clear_containers`]).
///
/// # Errors
/// Those of the region query, of [`skins_touching`] and of [`clear_containers`], cancellation and
/// unported dependencies.
fn nest_loose_skins(
    kernel: &mut Kernel,
    result: &mut Brep,
    sides: &BTreeMap<FaceId, VoidSide>,
) -> Result<bool> {
    let Some(depth) = region_depths(result)? else {
        return Ok(false);
    };
    let moves = ignored(p6::misplaced_skins(kernel, result, &depth))?.flatten();
    if moves.as_ref().is_some_and(Vec::is_empty) {
        return Ok(true);
    }
    let Some(touching) = skins_touching(kernel, result, |f| sides.get(&f).map(|s| s.skin))? else {
        return Ok(false);
    };
    if !touching.is_empty() {
        let Some(skins) = body_skins(kernel, result, sides, &depth)? else {
            return Ok(false);
        };
        let Some(containers) = clear_containers(kernel, result, &skins)? else {
            return Ok(false);
        };
        let Some(moves) = p6::skins_to_move(result, &skins.list, &containers)? else {
            return Ok(false);
        };
        p6::place_skins(kernel, result, &moves)?;
        return Ok(true);
    }
    let Some(moves) = moves else {
        return Ok(false);
    };
    p6::place_skins(kernel, result, &moves)?;
    Ok(true)
}

/// The regions a winding number above 0 makes material.
fn material(winding: BTreeMap<RegionId, i32>) -> Vec<RegionId> {
    winding
        .into_iter()
        .filter(|&(_, w)| w > 0)
        .map(|(r, _)| r)
        .collect()
}

/// The pairs of faces of different closed skins of `built` that lie on one plane where their boxes
/// meet. `None` where two skins cross, touch another way or cannot be told apart: a face of one
/// meets a face of the other at an angle inside both, or both lie on one sphere or cylinder.
/// `skin_of` names the closed skin a face is of.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the topology queries.
fn skins_touching(
    kernel: &Kernel,
    built: &mut Brep,
    skin_of: impl Fn(FaceId) -> Option<ShellId>,
) -> Result<Option<Vec<[FaceId; 2]>>> {
    let at: Vec<f64> = (0..32u8).map(|i| (f64::from(i) + 0.47) / 32.0).collect();
    let tol = built.tolerance();
    // each face with the skin of the body it is of (two skins that lie on each other are
    // stitched into one here), its surface and its box
    let mut faces: Vec<(ShellId, FaceId, Surface, Extent3d, Option<Vec3>)> = Vec::new();
    for f in bp1::faces(built, None)? {
        kernel.check_cancelled(OP_WINDING)?;
        let Some(skin) = skin_of(f) else {
            return Ok(None);
        };
        let surface = built.face(f)?.surface.clone();
        let bounds = ignored(face_bounding_box(kernel, built, f, false))?;
        let (Some(surface), Some(bounds)) = (surface, bounds) else {
            return Ok(None);
        };
        // the normal of a flat face, a plane or a net that is one
        let flat = ignored(surface.is_planar(kernel, tol))?.filter(|flat| flat.is_planar);
        faces.push((skin, f, surface, bounds, flat.map(|flat| flat.normal)));
    }
    let mut touching = Vec::new();
    for (i, (skin, m, s1, bm, n1)) in faces.iter().enumerate() {
        for (other, u, s2, bu, n2) in faces.iter().skip(i + 1) {
            kernel.check_cancelled(OP_WINDING)?;
            if skin == other
                || !boxes_overlap(bm, bu, tol)
                || !surface_can_meet_box(s2, bm, tol)
                || !surface_can_meet_box(s1, bu, tol)
            {
                continue;
            }
            if let (Some(n1), Some(n2)) = (n1, n2) {
                if n1.cross(*n2).length() <= 1.0e-3 {
                    touching.push([*m, *u]);
                    continue;
                }
            }
            if !surfaces_can_cross_transversally(s1, s2, tol) {
                if on_one_surface(s1, s2, tol) {
                    return Ok(None);
                }
                continue;
            }
            let crossing =
                faces_cross_transversally_inside(kernel, built, *m, s1, bm, *u, s2, bu, tol, &at)?;
            if crossing != Some(false)
                || lies_on(kernel, built, (*m, s1), (*u, s2), tol)?
                || lies_on(kernel, built, (*u, s2), (*m, s1), tol)?
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(touching))
}

/// A face of a closed skin with its surface and its box.
type SkinFace = (FaceId, Surface, Extent3d);

/// The closed skins of a body with the faces of each.
struct BodySkins {
    /// As [`p6::closed_skins`] gives them: the region inside, the shell there, the shell outside.
    list: Vec<(RegionId, ShellId, ShellId)>,
    /// The faces of each skin of `list`.
    faces: Vec<Vec<SkinFace>>,
}

impl BodySkins {
    /// The place of face `f`'s skin.
    fn of(&self, f: FaceId) -> Option<usize> {
        let has = |list: &Vec<SkinFace>| list.iter().any(|g| g.0 == f);
        self.faces.iter().position(has)
    }

    /// The pairs of skins `faces` are of, the lower place first.
    fn pairs_of(&self, faces: &[[FaceId; 2]]) -> BTreeSet<(usize, usize)> {
        faces
            .iter()
            .filter_map(|&[m, u]| Some((self.of(m)?, self.of(u)?)))
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect()
    }
}

/// The closed skins of `built` with their faces. `None` where a skin is not closed, or its faces are
/// not those of one skin of the body moved (two that share an edge are stitched into one).
///
/// # Errors
/// Cancellation, unported dependencies, and those of the topology queries.
fn body_skins(
    kernel: &mut Kernel,
    built: &mut Brep,
    sides: &BTreeMap<FaceId, VoidSide>,
    depth: &BTreeMap<RegionId, usize>,
) -> Result<Option<BodySkins>> {
    let Some(list) = p6::closed_skins(kernel, built, depth)? else {
        return Ok(None);
    };
    let mut faces: Vec<Vec<SkinFace>> = vec![Vec::new(); list.len()];
    let mut skin_of: BTreeMap<ShellId, usize> = BTreeMap::new();
    let mut source_of: BTreeMap<usize, ShellId> = BTreeMap::new();
    for f in bp1::faces(built, None)? {
        let (Some(one), _) = face_p2::faceuses(built, f)? else {
            return Ok(None);
        };
        let shell = built.faceuse(one)?.shell;
        let at = list
            .iter()
            .position(|&(_, inner, outer)| shell == Some(inner) || shell == Some(outer));
        let surface = built.face(f)?.surface.clone();
        let bounds = ignored(face_bounding_box(kernel, built, f, false))?;
        let (Some(at), Some(source), Some(surface), Some(bounds)) =
            (at, sides.get(&f).map(|s| s.skin), surface, bounds)
        else {
            return Ok(None);
        };
        if *skin_of.entry(source).or_insert(at) != at
            || *source_of.entry(at).or_insert(source) != source
        {
            return Ok(None);
        }
        if let Some(of) = faces.get_mut(at) {
            of.push((f, surface, bounds));
        }
    }
    Ok(Some(BodySkins { list, faces }))
}

/// Whether the two skins of each of `pairs` are one inside the other or apart, as the regions of
/// `built` have them, no part of either going into the other ([`lies_within`]).
///
/// # Errors
/// Those of [`lies_within`] and of the shell query.
fn skins_are_nested(
    kernel: &mut Kernel,
    built: &mut Brep,
    skins: &BodySkins,
    pairs: &BTreeSet<(usize, usize)>,
) -> Result<bool> {
    for &(a, b) in pairs {
        for (what, against) in [(a, b), (b, a)] {
            let within = nested_in(built, &skins.list, what, against)?;
            if within.is_none() || lies_within(kernel, built, skins, what, against)? != within {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// For each of `skins`, the places of those it lies inside ([`lies_within`]). `None` where that
/// cannot be told of two whose boxes meet.
///
/// # Errors
/// Those of [`lies_within`].
fn clear_containers(
    kernel: &mut Kernel,
    built: &mut Brep,
    skins: &BodySkins,
) -> Result<Option<Vec<Vec<usize>>>> {
    let tol = built.tolerance();
    let mut containers = Vec::new();
    for (what, of) in skins.faces.iter().enumerate() {
        let mut inside = Vec::new();
        for (against, other) in skins.faces.iter().enumerate() {
            // a skin inside another is all of it in the other's box
            let near = |f: &SkinFace| other.iter().any(|g| boxes_overlap(&f.2, &g.2, tol));
            if what == against || (!of.iter().any(near) && !in_box_of(of, other, tol)) {
                continue;
            }
            match lies_within(kernel, built, skins, what, against)? {
                Some(true) => inside.push(against),
                Some(false) => {}
                None => return Ok(None),
            }
        }
        containers.push(inside);
    }
    Ok(Some(containers))
}

/// Whether the box around the faces `of` lies in the one around `other`.
fn in_box_of(of: &[SkinFace], other: &[SkinFace], tol: f64) -> bool {
    let around = |faces: &[SkinFace]| {
        let boxes = faces.iter().filter_map(|f| valid_box(&f.2));
        boxes.reduce(|(lo, hi), (l, h)| {
            (
                Point3::new(lo.x.min(l.x), lo.y.min(l.y), lo.z.min(l.z)),
                Point3::new(hi.x.max(h.x), hi.y.max(h.y), hi.z.max(h.z)),
            )
        })
    };
    let (Some((lo, hi)), Some((l, h))) = (around(of), around(other)) else {
        return true;
    };
    let within = |lo: f64, hi: f64, l: f64, h: f64| l - tol <= lo && hi <= h + tol;
    within(lo.x, hi.x, l.x, h.x) && within(lo.y, hi.y, l.y, h.y) && within(lo.z, hi.z, l.z, h.z)
}

/// Whether skin `what` of `skins` lies inside skin `against`, or on it, and not outside it (`false`:
/// outside or on it, and not inside). `None` where part of it is inside and part outside, all of it
/// is on the other, or a point cannot be told.
///
/// It is asked where no face of one crosses a face of the other inside both ([`skins_touching`]), so
/// a part on the other side would be bounded by edges of the other lying on the face:
/// [`clear_points`] looks at both sides of those and all over each face.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the topology queries.
fn lies_within(
    kernel: &mut Kernel,
    built: &mut Brep,
    skins: &BodySkins,
    what: usize,
    against: usize,
) -> Result<Option<bool>> {
    let (Some(of), Some(other), Some(&(region, inner, _))) = (
        skins.faces.get(what),
        skins.faces.get(against),
        skins.list.get(against),
    ) else {
        return Ok(None);
    };
    let points = clear_points(kernel, built, of, other)?;
    let found = p6::points_in_skin(kernel, built, (region, inner), &points)?;
    let first = found.first().copied().flatten();
    Ok(first.filter(|_| found.iter().all(|&p| p == first)))
}

/// Whether two faces of `touching` that lie on each other would be left with material between them
/// and nothing beyond either: a wall of no thickness. So too where that cannot be told.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the topology queries.
fn leaves_bare_wall(
    kernel: &Kernel,
    built: &mut Brep,
    skins: &BodySkins,
    winding: &BTreeMap<RegionId, i32>,
    touching: &[[FaceId; 2]],
) -> Result<bool> {
    let tol = built.tolerance();
    let holds = |r: &RegionId| winding.get(r).is_some_and(|&w| w > 0);
    let surface = |f: FaceId| {
        let mut all = skins.faces.iter().flatten();
        all.find(|g| g.0 == f).map(|g| &g.1)
    };
    for &[m, u] in touching {
        let (Some(on_m), Some(on_u)) = (surface(m), surface(u)) else {
            return Ok(true);
        };
        if !lies_on(kernel, built, (m, on_m), (u, on_u), tol)?
            && !lies_on(kernel, built, (u, on_u), (m, on_m), tol)?
        {
            continue;
        }
        let (Some(by_m), Some(by_u)) = (
            regions_across(built, m, OrientType::Same)?,
            regions_across(built, u, OrientType::Same)?,
        ) else {
            return Ok(true);
        };
        let Some(between) = by_m.iter().find(|r| by_u.contains(r)) else {
            return Ok(true);
        };
        let beyond = |by: &[RegionId; 2]| by.iter().any(|r| r != between && holds(r));
        if holds(between) && !beyond(&by_m) && !beyond(&by_u) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether skin `a` of `skins` ([`p6::closed_skins`]) lies inside skin `b` as the regions of `built`
/// are nested. `None` where they do not lead out to the infinite one.
///
/// # Errors
/// Those of the shell query.
fn nested_in(
    built: &Brep,
    skins: &[(RegionId, ShellId, ShellId)],
    a: usize,
    b: usize,
) -> Result<Option<bool>> {
    let mut at = a;
    for _ in skins {
        let Some(&(_, _, outer)) = skins.get(at) else {
            return Ok(None);
        };
        let around = built.shell(outer)?.region;
        if around == built.infinite_region() {
            return Ok(Some(false));
        }
        let Some(next) = skins.iter().position(|s| Some(s.0) == around) else {
            return Ok(None);
        };
        if next == b {
            return Ok(Some(true));
        }
        at = next;
    }
    Ok(None)
}

/// Points of the faces `of` a closed skin that are not on the faces `against` of another, for which
/// side of it they lie on: one inside each face the other comes nowhere near; elsewhere a grid over
/// the face, and points a little to either side of each edge of the other that runs on it.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the face and edge queries.
fn clear_points(
    kernel: &Kernel,
    built: &mut Brep,
    of: &[SkinFace],
    against: &[SkinFace],
) -> Result<Vec<Point3>> {
    let tol = built.tolerance();
    let mut edges = BTreeSet::new();
    for (g, _, _) in against {
        edges.extend(face_edges(built, *g)?);
    }
    // points along the other's edges, each with the way the edge runs there
    let mut along: Vec<(Point3, Vec3)> = Vec::new();
    for e in edges {
        let (interval, curve) = (edge::interval(built, e)?, built.edge(e)?.curve.clone());
        let Some(curve) = curve else { continue };
        for i in 0..8u8 {
            let at = |x: f64| interval.evaluate((f64::from(i) + x) / 8.0);
            let p = ignored(curve.evaluate_point(kernel, at(0.47)))?;
            let q = ignored(curve.evaluate_point(kernel, at(0.48)))?;
            if let (Some(p), Some(q)) = (p, q) {
                if let Ok(way) = (q - p).unitize() {
                    along.push((p, way));
                }
            }
        }
    }
    let grid = [0.03, 0.17, 0.37, 0.61, 0.83, 0.97];
    let mut points = Vec::new();
    for (f, surface, bounds) in of {
        kernel.check_cancelled(OP_WINDING)?;
        let near: Vec<&SkinFace> = against
            .iter()
            .filter(|g| boxes_overlap(bounds, &g.2, tol))
            .collect();
        let domain = built.face(*f)?.uv_domain;
        let (us, vs) = (domain.u_interval(), domain.v_interval());
        let mut tried = Vec::new();
        for uv in grid
            .iter()
            .flat_map(|&x| grid.map(|y| Point2::new(us.evaluate(x), vs.evaluate(y))))
        {
            if ignored(face_classify_uv(kernel, built, *f, uv))? != Some(PointClassType::Face) {
                continue;
            }
            tried.extend(ignored(surface.evaluate_point(kernel, uv))?);
            if near.is_empty() {
                break;
            }
        }
        for &(p, way) in along.iter().filter(|_| !near.is_empty()) {
            let Some(uv) = curve_uv(kernel, None, surface, &domain, 0.0, p)? else {
                continue;
            };
            let on = ignored(surface.evaluate_point(kernel, uv))?;
            let normal = ignored(surface.evaluate_normal(kernel, uv, Side::Left, Side::Left))?;
            let (Some(on), Some(normal)) = (on, normal) else {
                continue;
            };
            if on.distance(p) > tol {
                continue;
            }
            for step in [-100.0 * tol, 100.0 * tol] {
                let beside = p + normal.cross(way) * step;
                let Some(uv) = curve_uv(kernel, None, surface, &domain, 0.0, beside)? else {
                    continue;
                };
                if ignored(face_classify_uv(kernel, built, *f, uv))? == Some(PointClassType::Face) {
                    tried.extend(ignored(surface.evaluate_point(kernel, uv))?);
                }
            }
        }
        for p in tried {
            let mut clear = true;
            for (g, on_g, _) in &near {
                clear = clear && !is_on(kernel, built, p, (*g, on_g), tol)?;
            }
            if clear {
                points.push(p);
            }
        }
    }
    Ok(points)
}

/// Whether `p` lies on face `g` of `built` or on its edges.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the face queries.
fn is_on(
    kernel: &Kernel,
    built: &mut Brep,
    p: Point3,
    (g, on_g): (FaceId, &Surface),
    tol: f64,
) -> Result<bool> {
    let domain = built.face(g)?.uv_domain;
    let Some(uv) = curve_uv(kernel, None, on_g, &domain, 0.0, p)? else {
        return Ok(false);
    };
    let near = ignored(on_g.evaluate_point(kernel, uv))?;
    if near.is_none_or(|q| p.distance(q) > tol) {
        return Ok(false);
    }
    let class = ignored(face_classify_uv(kernel, built, g, uv))?;
    let on = [
        PointClassType::Face,
        PointClassType::Edge,
        PointClassType::Vertex,
    ];
    Ok(class.is_some_and(|c| on.contains(&c)))
}

/// Whether a point inside face `f` of `built` lies on face `g`, looked for on a grid over `f`'s
/// domain: two faces that lie on each other, or touch there, whatever kinds their surfaces are.
///
/// # Errors
/// Cancellation, unported dependencies, and those of the face queries.
fn lies_on(
    kernel: &Kernel,
    built: &mut Brep,
    (f, on_f): (FaceId, &Surface),
    (g, on_g): (FaceId, &Surface),
    tol: f64,
) -> Result<bool> {
    let (dom_f, dom_g) = (built.face(f)?.uv_domain, built.face(g)?.uv_domain);
    let at = [0.03, 0.17, 0.37, 0.61, 0.83, 0.97];
    let (us, vs) = (dom_f.u_interval(), dom_f.v_interval());
    let grid = at.map(|x| at.map(|y| Point2::new(us.evaluate(x), vs.evaluate(y))));
    for uv in grid.into_iter().flatten() {
        kernel.check_cancelled(OP_WINDING)?;
        if ignored(face_classify_uv(kernel, built, f, uv))? != Some(PointClassType::Face) {
            continue;
        }
        let Some(p) = ignored(on_f.evaluate_point(kernel, uv))? else {
            continue;
        };
        let Some(other) = curve_uv(kernel, None, on_g, &dom_g, 0.0, p)? else {
            continue;
        };
        let near = ignored(on_g.evaluate_point(kernel, other))?;
        if near.is_none_or(|q| p.distance(q) > tol) {
            continue;
        }
        if ignored(face_classify_uv(kernel, built, g, other))? == Some(PointClassType::Face) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Computes the exact integer winding number `W(R)` of every region of `result` from
/// `infinite_region` (`W = 0`) using each face's carried [`ids::OFFSET_VOID_ORIENT`] tag, and
/// returns the regions with `W(R) > 0` (material).
///
/// # Errors
/// Returns [`OffsetFailure::BreakthroughWindingUnresolved`] naming the offending face if any
/// face lacks its tag, bounds one region on both sides, or gives conflicting winding numbers.
pub(super) fn material_regions_by_winding(
    result: &Brep,
    notifications: &OffsetNotifications<'_>,
) -> Result<Vec<RegionId>> {
    material_regions_by_winding_in(
        result,
        notifications.attributes,
        notifications.result_key_of,
    )
}

fn material_regions_by_winding_in(
    result: &Brep,
    attributes: &crate::geom::attribute::AttributeStore,
    result_key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
) -> Result<Vec<RegionId>> {
    let tagged = |f: FaceId| {
        let key = result_key_of(EntityRef::Face(f)).key;
        let handle = attributes.find_attribute(key, ids::OFFSET_VOID_ORIENT)?;
        let value = attributes.get(handle).and_then(Attribute::long_value)?;
        Some(if value > 0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        })
    };
    region_windings(result, tagged).map(material)
}

/// The winding number of every region of `result`, from 0 outside: one more across a face from
/// its void side, which `void_side` gives, to the other.
///
/// # Errors
/// [`OffsetFailure::BreakthroughWindingUnresolved`] as [`material_regions_by_winding`], and
/// those of the face, face use and shell queries.
fn region_windings(
    result: &Brep,
    void_side: impl Fn(FaceId) -> Option<OrientType>,
) -> Result<BTreeMap<RegionId, i32>> {
    let unresolved = |face: Option<FaceId>| {
        SolidError::offset(
            OP_WINDING,
            OffsetFailure::BreakthroughWindingUnresolved { face },
        )
    };
    let infinite = result.infinite_region().ok_or_else(|| unresolved(None))?;
    let mut edges: BTreeMap<RegionId, Vec<(RegionId, i32, FaceId)>> = BTreeMap::new();
    for f in bp1::faces(result, None)? {
        let void_orient = void_side(f).ok_or_else(|| unresolved(Some(f)))?;
        let [r_void, r_mat] = regions_across(result, f, void_orient)?
            .filter(|[void, material]| void != material)
            .ok_or_else(|| unresolved(Some(f)))?;
        edges.entry(r_void).or_default().push((r_mat, 1, f));
        edges.entry(r_mat).or_default().push((r_void, -1, f));
    }

    let mut winding: BTreeMap<RegionId, i32> = BTreeMap::from([(infinite, 0)]);
    let mut stack = vec![infinite];
    while let Some(r) = stack.pop() {
        let Some(&w) = winding.get(&r) else { continue };
        for &(next, delta, face) in edges.get(&r).map_or(&[][..], Vec::as_slice) {
            let want = w + delta;
            match winding.get(&next) {
                Some(&seen) if seen != want => return Err(unresolved(Some(face))),
                Some(_) => {}
                None => {
                    winding.insert(next, want);
                    stack.push(next);
                }
            }
        }
    }

    if winding.len() != bp1::regions(result, None)?.len() {
        return Err(unresolved(None));
    }

    Ok(winding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::geom::object::ObjectRef;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    fn test_key(entity: EntityRef) -> ObjectRef {
        let key = match entity {
            EntityRef::Face(f) => u64::from(f.index()) + 1,
            _ => 0,
        };
        ObjectRef {
            type_code: 0,
            key: ObjectKey(key),
        }
    }

    #[test]
    fn winding_refuses_untagged_face_with_typed_error() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let faces = bp1::faces(&b, None).unwrap();
        let infinite = b.infinite_region().unwrap();

        // Tag all faces except the last one.
        let mut attrs = AttributeStore::default();
        for &f in &faces[..faces.len() - 1] {
            let (Some(fu_a), Some(fu_b)) = face_p2::faceuses(&b, f).unwrap() else {
                panic!("box face must have two faceuses");
            };
            let sh_a = b.faceuse(fu_a).unwrap().shell.unwrap();
            let r_a = b.shell(sh_a).unwrap().region.unwrap();
            let void_fu = if r_a == infinite { fu_a } else { fu_b };
            let orient = b.faceuse(void_fu).unwrap().orientation;
            let val = if orient == OrientType::Same { 1 } else { -1 };
            let h = attrs
                .insert(Attribute::long(
                    ids::OFFSET_VOID_ORIENT,
                    val,
                    Behavior::Copy,
                ))
                .unwrap();
            attrs
                .add_attribute(test_key(EntityRef::Face(f)).key, h)
                .unwrap();
        }
        let untagged = *faces.last().unwrap();
        let err = material_regions_by_winding_in(&b, &attrs, &test_key).unwrap_err();
        assert_eq!(
            err.offset_failure(),
            Some(&OffsetFailure::BreakthroughWindingUnresolved {
                face: Some(untagged),
            }),
            "untagged face must refuse with BreakthroughWindingUnresolved naming the face, got {err:?}"
        );

        // Once the last face is also tagged, winding resolves the unique finite region.
        let (Some(fu_a), Some(fu_b)) = face_p2::faceuses(&b, untagged).unwrap() else {
            panic!("box face must have two faceuses");
        };
        let sh_a = b.faceuse(fu_a).unwrap().shell.unwrap();
        let r_a = b.shell(sh_a).unwrap().region.unwrap();
        let void_fu = if r_a == infinite { fu_a } else { fu_b };
        let orient = b.faceuse(void_fu).unwrap().orientation;
        let val = if orient == OrientType::Same { 1 } else { -1 };
        let h = attrs
            .insert(Attribute::long(
                ids::OFFSET_VOID_ORIENT,
                val,
                Behavior::Copy,
            ))
            .unwrap();
        attrs
            .add_attribute(test_key(EntityRef::Face(untagged)).key, h)
            .unwrap();
        let kept = material_regions_by_winding_in(&b, &attrs, &test_key).unwrap();
        let finite: Vec<RegionId> = bp1::regions(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&r| r != infinite)
            .collect();
        assert_eq!(kept, finite);
    }
}
