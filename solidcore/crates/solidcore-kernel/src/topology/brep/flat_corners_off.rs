//! A skin's faces whose surface has a flat corner moved off it (#30146): each such face is
//! given its surface continued past its end ruling at the corner, so the corner lies on the
//! face's edge and no longer at a corner of its surface's natural box.
//!
//! Not upstream. A flat corner is a corner of a surface's natural box where its two
//! directions run parallel (`Surface::flat_corners`); the kernel's check refuses it
//! (`SmSurface::Test #1 Bad Surf FlatCorner`). A ruled skin gets one where a ruling is tangent
//! to its section at the section's end, as each patch of an oloid has at both ends: the point
//! lies on the surface's edge of regression, so no other ruling of the patch avoids it.
//!
//! The construction is decided by the skin, not tried: a skin's surface runs across its
//! sections in u (its first and last section are its u sides) and along them in v, so a
//! section's end lies on a v side, the end ruling. Continued past that ruling, the sections run
//! on along their own curves and the corner's two directions open up.
//! Continued past a section (a u side) instead, the rulings would run on through the edge of
//! regression the corner lies on, where the surface folds back on itself.
//!
//! The face itself stays where it is: its surface is continued by its own net
//! ([`Surface::extended_sides_keeping_parameters`], `Natural`), which is the source bit for bit
//! over the source's box (definitions-and-certificates §6.2), so the face keeps its loops,
//! trims and domain; only the surface's natural box grows past the side.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::{EntityRef, Result, SolidError};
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

/// The faces of the skin `b` whose surface had a flat corner and now has none, each given its
/// surface continued past the v side (the end ruling) at each such corner (module docs). A face
/// whose surface cannot be continued there exactly, or is not freed of its flat corners by the
/// continuation, is left as it is, for the check to refuse.
///
/// # Errors
///
/// Those of reading a face's surface, of evaluating it and of continuing it, but for the
/// continuation's refusal ([`SolidError::ExtendRefused`]), which leaves the face.
pub fn moved_off_flat_corners(k: &Kernel, b: &mut Brep) -> Result<Vec<FaceId>> {
    let mut moved = Vec::new();
    // each face's edge uses, gathered once when the first face needs them
    let mut uses: Option<BTreeMap<FaceId, Vec<EdgeuseId>>> = None;
    for f in brep_faces(b, None)? {
        let Some(surface) = b.face(f)?.surface.clone() else {
            continue;
        };
        let flags = surface.flat_corners(k, ANG_TOL_DEG, false)?.flags;
        if flags == 0 {
            continue;
        }
        let Some(continued) = continued_off(k, &surface, flags)? else {
            continue;
        };
        if uses.is_none() {
            uses = Some(edgeuses_by_face(b)?);
        }
        let face_uses = uses
            .as_ref()
            .and_then(|m| m.get(&f))
            .cloned()
            .unwrap_or_default();
        side_trims(k, b, &surface, &face_uses)?;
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

/// Gives every edge use in `uses` (those of one face on `surface`) without one a UV trim
/// curve, made on the surface as it is, and makes each one whose ends lie on one side of the
/// surface's natural box (to its zone tolerance, `Surface::is_on_boundary`) that side's
/// straight segment between them. The face's edges run along its box; a trim fitted through a
/// flat corner, where the surface's map to UV is singular, comes out with coincident control
/// points there.
fn side_trims(k: &Kernel, b: &mut Brep, surface: &Surface, uses: &[EdgeuseId]) -> Result<()> {
    let bx = surface.natural_uv_domain_with_nurb(k)?;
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
        // is_on_boundary passes through Extent1d::is_value_on_boundary's *other*
        // end. Snap to the end hit, or the trim lands on the opposite side.
        let hit = |p: Point3| -> Result<_> {
            let (_, _, other_u, other_v) =
                surface.is_on_boundary(k, &bx, Point2::new(p.x, p.y), None)?;
            let side = |other: Option<f64>, lo, hi| {
                other.map(|opposite| if opposite == lo { hi } else { lo })
            };
            Ok((
                side(other_u, bx.u_min(), bx.u_max()),
                side(other_v, bx.v_min(), bx.v_max()),
            ))
        };
        let (start_u, start_v) = hit(start)?;
        let (end_u, end_v) = hit(end)?;
        // the boundary values are the box's own, so one side is the same value at both ends
        let along_side =
            (start_u.is_some() && start_u == end_u) || (start_v.is_some() && start_v == end_v);
        if !along_side {
            continue;
        }
        let snap = |p: Point3, u: Option<f64>, v: Option<f64>| {
            Point3::new(u.unwrap_or(p.x), v.unwrap_or(p.y), 0.0)
        };
        let Ok(line) = Line::create_line_segment(
            2,
            snap(start, start_u, start_v),
            snap(end, end_u, end_v),
            Some(&interval),
        ) else {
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

/// How far past its end rulings a surface is continued, as a part of its face's own size (the
/// largest distance between its box's corners). Measured on the oloid's patches (#30146): the
/// corner must open past the check's angle ([`ANG_TOL_DEG`]), and a first-order estimate of
/// where it does falls short up to sixteen times on the short patches next to the tangent end,
/// where the corner opens slowest; a twentieth of the face clears it on every patch, well
/// inside the longest continuation the surface carries exactly.
const REACH: f64 = 0.05;

/// `surface` continued [`REACH`] past the v sides of its flat corners `flags` (module docs);
/// `None` when it cannot be continued there exactly or still has a flat corner.
///
/// # Errors
///
/// Those of evaluating the surface and of the continuation, but for its refusal.
fn continued_off(k: &Kernel, surface: &Surface, flags: u32) -> Result<Option<Surface>> {
    let mut sides: Vec<BoxSide> = Vec::new();
    for (bit, _, v_side) in CORNER_SIDES {
        if flags & bit != 0 && !sides.contains(&v_side) {
            sides.push(v_side);
        }
    }
    let reach = REACH * corner_span(k, surface)?;
    if !reach.is_finite() || reach <= 0.0 {
        return Ok(None);
    }
    let continued =
        match surface.extended_sides_keeping_parameters(k, &sides, Continuity::Natural, reach) {
            Ok(continued) => continued,
            // the surface cannot be continued there exactly: the face is left for the check
            Err(SolidError::ExtendRefused { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
    // only a continuation that is the source over its box keeps the face where it is
    if continued.source == 0.0 && continued.surface.flat_corners(k, ANG_TOL_DEG, false)?.flags == 0
    {
        Ok(Some(continued.surface))
    } else {
        Ok(None)
    }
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
