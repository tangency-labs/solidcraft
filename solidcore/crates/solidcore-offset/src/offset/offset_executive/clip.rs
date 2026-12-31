//! Certify a whole protrusion above a planar shoulder and cut it away exactly.
//!
//! Every retained face is planar. Edges not incident to a consumed face either
//! stay below the shoulder, proved by positive rational control hulls, or are
//! normal seams between persistent supports ending on the consumed cap. Thus
//! the protrusion has no unrelated surviving geometry above its shoulder. The
//! cutter's other five planes lie outside a hull of the source geometry. No recursion.
//!
//! Upstream: none (regularized inner offsets).

use std::collections::BTreeSet;

use super::consumed::Plane;
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::primitive::api_primitives::create_box;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::{p1 as bp1, p3 as bp3, p5 as bp5};
use crate::topology::edge;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{vertex, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::clip";

fn point(p: CPoint) -> Option<Point3> {
    if p.w != NOW && !(p.w > 0.0 && p.w.is_finite()) {
        return None;
    }
    let q = p.to_euclid();
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

pub(in crate::offset) fn projection(q: Point3, origin: Point3, direction: Vec3) -> (f64, f64) {
    let d = direction.dot(q - origin);
    let magnitude = direction.x.abs() * (q.x.abs() + origin.x.abs())
        + direction.y.abs() * (q.y.abs() + origin.y.abs())
        + direction.z.abs() * (q.z.abs() + origin.z.abs());
    let rounding = gamma(32) * magnitude;
    (d - rounding, d + rounding)
}

pub(in crate::offset) fn edge_hull(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    visit: &mut impl FnMut(Point3) -> bool,
) -> Result<bool> {
    let Some(c) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
        return Ok(false);
    };
    let CurveKind::BSpline(c) = c.kind() else {
        return Ok(false);
    };
    let Some(net) = c.gw_nurb() else {
        return Ok(false);
    };
    if net.cpts().is_empty() {
        return Ok(false);
    }
    for &p in net.cpts() {
        let Some(q) = point(p) else { return Ok(false) };
        if !visit(q) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(in crate::offset) fn face_hull(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    visit: &mut impl FnMut(Point3) -> bool,
) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        let edges = face4::edges(b, f, None, false, None)?;
        if edges.is_empty() {
            return Ok(false);
        }
        for e in edges {
            if !edge_hull(k, b, e, visit)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if !surface.is_analytic()? {
        return Ok(false);
    }
    let Some(nurb) = bp3::with_nurb(k, surface)? else {
        return Ok(false);
    };
    let uv = face2::uv_domain(b, f)?;
    let natural = nurb.natural_uv_domain();
    if !(uv.min().x >= natural.min().x
        && uv.max().x <= natural.max().x
        && uv.min().y >= natural.min().y
        && uv.max().y <= natural.max().y)
    {
        return Ok(false);
    }
    let patch = nurb.copy_sub_patch(&uv)?;
    let Some(net) = patch.gw_nurb() else {
        return Ok(false);
    };
    let mut any = false;
    for &p in net.rows().flatten() {
        any = true;
        let Some(q) = point(p) else { return Ok(false) };
        if !visit(q) {
            return Ok(false);
        }
    }
    Ok(any)
}

/// An intersection seam of persistent planar walls can continue above the root
/// until it terminates on the consumed cap. Its whole line is parallel to the
/// shoulder normal, so it introduces no separate shoulder or protrusion there.
fn normal_seam(b: &Brep, e: EdgeId, consumed: &BTreeSet<FaceId>, shoulder: Plane) -> Result<bool> {
    let sides = edge::faces(b, e, None)?;
    if sides.len() != 2 {
        return Ok(false);
    }
    for face in sides {
        if consumed.contains(&face) {
            return Ok(false);
        }
        let Some(surface) = b.face(face)?.surface.as_ref() else {
            return Ok(false);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Ok(false);
        };
        // Independently intersected supports retain direction roundoff. Bound
        // normalized dot/cross products at arithmetic scale, not model distance.
        if plane
            .evaluate_normal()
            .unitize()?
            .dot(shoulder.normal)
            .abs()
            > gamma(64)
        {
            return Ok(false);
        }
    }
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(false);
    };
    let CurveKind::Line(line) = curve.kind() else {
        return Ok(false);
    };
    if line.line_vector().cross(shoulder.normal).length() > gamma(64) * line.line_vector().length()
    {
        return Ok(false);
    }
    let (Some(a), Some(c)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(false);
    };
    let pa = b.vertex(a)?.point;
    let pc = b.vertex(c)?.point;
    let ra = projection(pa, shoulder.origin, shoulder.normal);
    let rc = projection(pc, shoulder.origin, shoulder.normal);
    let (below, above, top) = if ra.1 <= rc.1 {
        (ra, rc, c)
    } else {
        (rc, ra, a)
    };
    if !(below.1.is_finite()
        && above.0.is_finite()
        && below.1 <= b.tolerance()
        && above.0 > b.tolerance())
    {
        return Ok(false);
    }
    Ok(vertex::faces(b, top)?.iter().any(|f| consumed.contains(f)))
}

/// A box whose base lies on `plane` and that holds every part of `source` beyond it, on the
/// side its normal points to: its other five planes lie outside a hull of the source
/// geometry. `None` where a face has no hull to bound it by, or the box has no size.
///
/// # Errors
///
/// Those of the hulls, the box and its placement.
pub(super) fn cutter_beyond(k: &mut Kernel, source: &Brep, plane: Plane) -> Result<Option<Brep>> {
    let tolerance = source.tolerance();
    let n = plane.normal.unitize()?;
    let reference = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::X
    } else if n.y.abs() <= n.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let u = n.cross(reference).unitize()?;
    let v = n.cross(u).unitize()?;
    let mut lower = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut upper = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for f in bp1::faces(source, None)? {
        k.check_cancelled(OP)?;
        if !face_hull(k, source, f, &mut |q| {
            let (a, b) = projection(q, plane.origin, u);
            let (c, d) = projection(q, plane.origin, v);
            let (e, f) = projection(q, plane.origin, n);
            if ![a, b, c, d, e, f].iter().all(|x| x.is_finite()) {
                return false;
            }
            lower.x = lower.x.min(a);
            lower.y = lower.y.min(c);
            lower.z = lower.z.min(e);
            upper.x = upper.x.max(b);
            upper.y = upper.y.max(d);
            upper.z = upper.z.max(f);
            true
        })? {
            return Ok(None);
        }
    }
    let reach = (upper - lower).length().max(tolerance);
    let low = lower - Vec3::new(reach, reach, 0.0);
    let length = upper.x - lower.x + 2.0 * reach;
    let width = upper.y - lower.y + 2.0 * reach;
    let height = upper.z + reach;
    if ![reach, length, width, height]
        .iter()
        .all(|x| x.is_finite() && *x > 0.0)
    {
        return Ok(None);
    }
    let mut cutter = create_box(k, Point3::new(low.x, low.y, 0.0), length, width, height)?;
    let placement = Axis2Placement::from_stored(plane.origin, u, v);
    bp5::transform(k, &mut cutter, &placement, None, false)?;
    Ok(Some(cutter))
}

/// A certified source cut, or `None` when surviving geometry cannot be proved to
/// stay below this shoulder. `consumed` is already proved to form thin protrusions.
pub(super) fn clip(
    k: &mut Kernel,
    source: &Brep,
    consumed: &BTreeSet<FaceId>,
    shoulder: Plane,
) -> Result<Option<Brep>> {
    let tolerance = source.tolerance();
    for f in bp1::faces(source, None)? {
        if consumed.contains(&f) {
            continue;
        }
        let Some(surface) = source.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let SurfaceKind::Plane(plane) = surface.kind() else {
            return Ok(None);
        };
        // Only normal-extruded support walls may survive above this shoulder.
        // A different elevated shoulder must not be cut just because consumed
        // ribs happen to surround every edge of its boundary.
        if plane
            .evaluate_normal()
            .unitize()?
            .dot(shoulder.normal)
            .abs()
            > gamma(64)
            && !face_hull(k, source, f, &mut |q| {
                let (_, upper) = projection(q, shoulder.origin, shoulder.normal);
                upper.is_finite() && upper <= tolerance
            })?
        {
            return Ok(None);
        }
    }
    for e in bp1::edges(source, None)? {
        k.check_cancelled(OP)?;
        if edge::faces(source, e, None)?
            .iter()
            .any(|f| consumed.contains(f))
        {
            continue;
        }
        if normal_seam(source, e, consumed, shoulder)? {
            continue;
        }
        if !edge_hull(k, source, e, &mut |q| {
            let (_, upper) = projection(q, shoulder.origin, shoulder.normal);
            upper.is_finite() && upper <= tolerance
        })? {
            return Ok(None);
        }
    }
    let Some(cutter) = cutter_beyond(k, source, shoulder)? else {
        return Ok(None);
    };
    // The cut is on private B-reps and may still be refused by the caller's support
    // check: no application callback sees its edits.
    let private = source.clone_standing_for_self()?;
    Ok(Some(super::cancel::privately(k, |k| {
        boolean_difference(k, private, cutter)
    })?))
}

/// Orthonormal frame `(u, v, n)` with `n` the unit outward normal of `plane`.
pub(super) fn plane_frame(plane: Plane) -> Result<(Vec3, Vec3, Vec3)> {
    let n = plane.normal.unitize()?;
    let reference = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::X
    } else if n.y.abs() <= n.z.abs() {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let u = n.cross(reference).unitize()?;
    let v = n.cross(u).unitize()?;
    Ok((u, v, n))
}

/// Bounds of face `f`'s control hull in `(u, v, n)` coordinates relative to `origin`.
fn face_bounds_in_frame(
    k: &Kernel,
    source: &Brep,
    f: FaceId,
    origin: Point3,
    u: Vec3,
    v: Vec3,
    n: Vec3,
) -> Result<Option<(Vec3, Vec3)>> {
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    if !face_hull(k, source, f, &mut |q| {
        let (a, b) = projection(q, origin, u);
        let (c, d) = projection(q, origin, v);
        let (e, f) = projection(q, origin, n);
        if ![a, b, c, d, e, f].iter().all(|x| x.is_finite()) {
            return false;
        }
        lo.x = lo.x.min(a);
        lo.y = lo.y.min(c);
        lo.z = lo.z.min(e);
        hi.x = hi.x.max(b);
        hi.y = hi.y.max(d);
        hi.z = hi.z.max(f);
        true
    })? {
        return Ok(None);
    }
    let ok = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
        .iter()
        .all(|x| x.is_finite());
    Ok(ok.then_some((lo, hi)))
}

/// Cut away a certified consumed protrusion `consumed` standing above `shoulder` while
/// allowing `biting` (cavity cylinders extending across `shoulder` into `consumed`) to be
/// trimmed cleanly down to `shoulder`. When no other face rises above `shoulder`, uses the
/// full-width [`cutter_beyond`]; otherwise builds a strictly disjoint local box cutter on
/// `shoulder` that clears every other above-shoulder face.
pub(super) fn clip_protrusion(
    k: &mut Kernel,
    source: &Brep,
    consumed: &BTreeSet<FaceId>,
    biting: &BTreeSet<FaceId>,
    shoulder: Plane,
) -> Result<Option<Brep>> {
    let tolerance = source.tolerance();
    let (u, v, n) = plane_frame(shoulder)?;

    // Bounding box of `consumed` in the shoulder frame.
    let mut g_lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut g_hi = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &f in consumed {
        k.check_cancelled(OP)?;
        let Some((lo, hi)) = face_bounds_in_frame(k, source, f, shoulder.origin, u, v, n)? else {
            return Ok(None);
        };
        g_lo.x = g_lo.x.min(lo.x);
        g_lo.y = g_lo.y.min(lo.y);
        g_lo.z = g_lo.z.min(lo.z);
        g_hi.x = g_hi.x.max(hi.x);
        g_hi.y = g_hi.y.max(hi.y);
        g_hi.z = g_hi.z.max(hi.z);
    }
    if ![g_lo.x, g_lo.y, g_lo.z, g_hi.x, g_hi.y, g_hi.z]
        .iter()
        .all(|x| x.is_finite())
        || g_lo.z < -tolerance
        || g_hi.z <= tolerance
    {
        return Ok(None);
    }

    // Check every other face: faces not in `consumed` or `biting` that rise above `shoulder`
    // must be horizontally disjoint from `consumed` so a local cutter cannot touch them.
    let mut other_above = false;
    let mut max_margin = (g_hi.x - g_lo.x)
        .max(g_hi.y - g_lo.y)
        .max(g_hi.z)
        .max(tolerance);
    for f in bp1::faces(source, None)? {
        k.check_cancelled(OP)?;
        if consumed.contains(&f) || biting.contains(&f) {
            continue;
        }
        let Some((lo, hi)) = face_bounds_in_frame(k, source, f, shoulder.origin, u, v, n)? else {
            return Ok(None);
        };
        if hi.z <= tolerance {
            continue;
        }
        other_above = true;
        // Horizontal separation in Chebyshev distance between `[g_lo, g_hi]` and `[lo, hi]`.
        let sep_u = (lo.x - g_hi.x).max(g_lo.x - hi.x);
        let sep_v = (lo.y - g_hi.y).max(g_lo.y - hi.y);
        let gap = sep_u.max(sep_v);
        if !gap.is_finite() || gap <= 4.0 * tolerance {
            return Ok(None);
        }
        max_margin = max_margin.min(0.4 * gap);
    }

    // Verify no biting cylinder touches any face rising above `shoulder` outside `consumed`.
    for &b_face in biting {
        k.check_cancelled(OP)?;
        for e in face4::edges(source, b_face, None, false, None)? {
            for adj in edge::faces(source, e, None)? {
                if adj == b_face || consumed.contains(&adj) || biting.contains(&adj) {
                    continue;
                }
                let Some((_, hi)) = face_bounds_in_frame(k, source, adj, shoulder.origin, u, v, n)?
                else {
                    return Ok(None);
                };
                if hi.z > tolerance {
                    return Ok(None);
                }
            }
        }
    }

    let cutter = if other_above {
        if !max_margin.is_finite() || max_margin <= tolerance {
            return Ok(None);
        }
        let length = (g_hi.x - g_lo.x) + 2.0 * max_margin;
        let width = (g_hi.y - g_lo.y) + 2.0 * max_margin;
        let height = g_hi.z + max_margin;
        if ![length, width, height]
            .iter()
            .all(|x| x.is_finite() && *x > 0.0)
        {
            return Ok(None);
        }
        let mut c = create_box(
            k,
            Point3::new(g_lo.x - max_margin, g_lo.y - max_margin, 0.0),
            length,
            width,
            height,
        )?;
        let placement = Axis2Placement::from_stored(shoulder.origin, u, v);
        bp5::transform(k, &mut c, &placement, None, false)?;
        c
    } else {
        let Some(c) = cutter_beyond(k, source, shoulder)? else {
            return Ok(None);
        };
        c
    };

    let private = source.clone_standing_for_self()?;
    match super::cancel::privately(k, |k| boolean_difference(k, private, cutter)) {
        Ok(cut) => Ok(Some(cut)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}
