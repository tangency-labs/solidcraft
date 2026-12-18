//! A sheet's faces whose surface has a flat corner moved off it (#30146): each such face is
//! given its surface continued past a side the corner is on, so the corner lies on the face's
//! edge and no longer at a corner of its surface's natural box.
//!
//! Not upstream. A flat corner is a corner of a surface's natural box where its two
//! directions run parallel (`Surface::flat_corners`); the kernel's check refuses it
//! (`SmSurface::Test #1 Bad Surf FlatCorner`). A ruled skin gets one where a ruling is tangent
//! to its section at the section's end, as each patch of an oloid has at both ends: the point
//! lies on the surface's edge of regression, so no other ruling of the patch avoids it. The
//! face itself stays where it is: its surface is continued by its own net
//! ([`Surface::extended_sides_keeping_parameters`], `Natural`), which is the source bit for bit
//! over the source's box (definitions-and-certificates §6.2), so the face keeps its loops and
//! trims; only the natural box grows past the side.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ANG_TOL_DEG;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::faces as brep_faces;
use crate::topology::brep::p2::edgeuses;
use crate::topology::edgeuse::p1::{self as eu1, UvTrimCurveArg};
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p1 as fp1;
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, EdgeuseId, FaceId};
use std::collections::BTreeMap;

/// The corners of a natural box in `FlatCorners::flags`' order, each with its u side and its
/// v side.
const CORNER_SIDES: [(u32, BoxSide, BoxSide); 4] = [
    (1, BoxSide::UMin, BoxSide::VMin),
    (2, BoxSide::UMin, BoxSide::VMax),
    (4, BoxSide::UMax, BoxSide::VMin),
    (8, BoxSide::UMax, BoxSide::VMax),
];

/// How far past its side a surface is continued, as a part of the largest distance between
/// its box's corners.
const REACH: f64 = 0.05;

/// How near a trim's end must be to a side of the box to be on it, as a part of the box's
/// longer span.
const SIDE_TOL: f64 = 1e-9;

/// The faces of `b` whose surface had a flat corner and now has none, each given its surface
/// continued past one side at each such corner (module docs). A face whose surface no
/// continuation frees of its flat corners is left as it is, for the check to refuse.
///
/// # Errors
///
/// Those of reading a face's surface and of continuing it.
pub fn moved_off_flat_corners(k: &Kernel, b: &mut Brep) -> Result<Vec<FaceId>> {
    let mut moved = Vec::new();
    // each face's edge uses, gathered once when the first face needs them
    let mut uses: Option<BTreeMap<FaceId, Vec<EdgeuseId>>> = None;
    for f in brep_faces(b, None)? {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        let flags = surface.flat_corners(k, ANG_TOL_DEG, false)?.flags;
        if flags == 0 {
            continue;
        }
        let Some(continued) = continued_off(k, surface, flags)? else {
            continue;
        };
        let bx = surface.natural_uv_domain_with_nurb(k)?;
        if uses.is_none() {
            uses = Some(edgeuses_by_face(b)?);
        }
        let face_uses = uses
            .as_ref()
            .and_then(|m| m.get(&f))
            .cloned()
            .unwrap_or_default();
        side_trims(k, b, &face_uses, &bx)?;
        let this = notify_ref(EntityRef::Face(f));
        fp1::set_surface_continued(k, b, f, this, continued)?;
        moved.push(f);
    }
    Ok(moved)
}

/// The edge uses of `b` by the face they lie on.
fn edgeuses_by_face(b: &Brep) -> Result<BTreeMap<FaceId, Vec<EdgeuseId>>> {
    let mut out: BTreeMap<FaceId, Vec<EdgeuseId>> = BTreeMap::new();
    for eu in edgeuses(b, None)? {
        let Some(fu) = eu1::faceuse(b, eu)? else {
            continue;
        };
        if let Some(f) = eu1::faceuse_face(b, fu)? {
            out.entry(f).or_default().push(eu);
        }
    }
    Ok(out)
}

/// Gives every edge use in `uses` (those of one face) without one a UV trim curve, made on its surface as it is, and makes each
/// one whose ends lie on one side of the box `bx` that side's straight segment between them.
/// The face's edges run along its box; a trim fitted through a flat corner, where the
/// surface's map to UV is singular, comes out with coincident control points there.
fn side_trims(k: &Kernel, b: &mut Brep, uses: &[EdgeuseId], bx: &Extent2d) -> Result<()> {
    let span = (bx.u_max() - bx.u_min()).max(bx.v_max() - bx.v_min());
    let on = |a: f64, side: f64| (a - side).abs() <= SIDE_TOL * span;
    for &eu in uses {
        if eu1::uv_trim_curve(b, eu)?.0.is_none() {
            eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        }
        let Some(trim) = eu1::uv_trim_curve_pointer(b, eu)? else {
            continue;
        };
        if matches!(trim.kind(), CurveKind::Line(_)) {
            continue;
        }
        let interval = trim.natural_interval();
        let start = trim.evaluate_point(k, interval.min())?;
        let end = trim.evaluate_point(k, interval.max())?;
        let along_side = (on(start.x, bx.u_min()) && on(end.x, bx.u_min()))
            || (on(start.x, bx.u_max()) && on(end.x, bx.u_max()))
            || (on(start.y, bx.v_min()) && on(end.y, bx.v_min()))
            || (on(start.y, bx.v_max()) && on(end.y, bx.v_max()));
        if !along_side {
            continue;
        }
        let snap = |p: Point3| {
            let s = |a: f64, lo: f64, hi: f64| {
                if on(a, lo) {
                    lo
                } else if on(a, hi) {
                    hi
                } else {
                    a
                }
            };
            Point3::new(
                s(p.x, bx.u_min(), bx.u_max()),
                s(p.y, bx.v_min(), bx.v_max()),
                0.0,
            )
        };
        let Ok(line) = Line::create_line_segment(2, snap(start), snap(end), Some(&interval)) else {
            continue;
        };
        eu1::set_uv_trim_curve(
            b,
            eu,
            UvTrimCurveArg::New(Box::new(Curve::from(line))),
            0.0,
            true,
            None,
        )?;
    }
    Ok(())
}

/// `surface` continued past the v sides of its flat corners `flags`, else past their u sides,
/// whichever first leaves it no flat corner; `None` when neither does.
///
/// # Errors
///
/// A stop of the continuation (cancelled, out of fuel or unported) and those of reading the
/// surface; any other refusal of a continuation only moves on to the other sides.
fn continued_off(k: &Kernel, surface: &Surface, flags: u32) -> Result<Option<Surface>> {
    let reach = REACH * corner_span(k, surface)?;
    if reach.is_nan() || reach <= 0.0 {
        return Ok(None);
    }
    for along_v in [true, false] {
        let mut sides: Vec<BoxSide> = Vec::new();
        for (bit, u_side, v_side) in CORNER_SIDES {
            let side = if along_v { v_side } else { u_side };
            if flags & bit != 0 && !sides.contains(&side) {
                sides.push(side);
            }
        }
        let continued = match surface.extended_sides_keeping_parameters(
            k,
            &sides,
            Continuity::Natural,
            reach,
        ) {
            Ok(continued) => continued,
            // a stop (cancelled, out of fuel, unported) reaches the caller as it is
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // any other refusal: try the other sides
            Err(_) => continue,
        };
        // only a continuation that is the source over its box keeps the face where it is
        if continued.source == 0.0
            && continued.surface.flat_corners(k, ANG_TOL_DEG, false)?.flags == 0
        {
            return Ok(Some(continued.surface));
        }
    }
    Ok(None)
}

/// The largest distance between two corners of `surface`'s natural box.
fn corner_span(k: &Kernel, surface: &Surface) -> Result<f64> {
    let d = surface.natural_uv_domain_with_nurb(k)?;
    let mut corners = Vec::with_capacity(4);
    for (u, v) in [
        (d.u_min(), d.v_min()),
        (d.u_min(), d.v_max()),
        (d.u_max(), d.v_min()),
        (d.u_max(), d.v_max()),
    ] {
        corners.push(surface.evaluate_point(k, Point2::new(u, v))?);
    }
    let mut span: f64 = 0.0;
    for (i, a) in corners.iter().enumerate() {
        for c in corners.iter().skip(i + 1) {
            span = span.max((*a - *c).length());
        }
    }
    Ok(span)
}
