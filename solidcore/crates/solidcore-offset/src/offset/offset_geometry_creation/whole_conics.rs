//! Not upstream (#40910): the exact arcs of a mate's intersection that are one conic through a
//! tangent point of its two surfaces, made one arc.
//!
//! Two cylinders of one radius whose axes cross meet in two ellipses, which cross each other at
//! the two points where the cylinders are tangent. Their intersection comes as four halves of
//! them, cut at those points: marching stops there, and the special case
//! (`Cone::intersect_with_cone_on_into`) cuts there. At the corner of a round pipe swept round a
//! sharp turn the wall's edge is one of the ellipses, cut where the seams of the pipe's faces
//! are, so an edge can run past a tangent point. No half then holds both of its ends: the mitre
//! was cut short at the tangent point, or trimmed on a half of the other ellipse, whose middle
//! was nearer the edge's.
//!
//! [`super::join_through_tangent_points`] joins pieces there, but only fitted ones, as
//! B-splines. The exact arcs need no fit: they carry one centre, one pair of axes and one pair of
//! radii, so the arc over both their angles is the same conic, exactly, whatever the rounding of
//! the angles they were cut at. Its UV curves are dropped from it anew, and it is taken only with
//! their lifts proved within the edge's tolerance on both surfaces ([`certified_lift`]).
//!
//! Arcs are joined only where the edge itself runs on through the point its faces touch at
//! ([`Mate::through`]). Where two equal pipes cross, or one stands on the other, not at a corner
//! of one, edges end at each point where they touch, and an edge's offset is on one half. An edge
//! cut at a seam as well has only one of its ends at such a point, and its half runs on to the
//! other, where the edge beyond the seam ends. Joined at either, the ellipse ran on along another
//! edge's, and some of these shells were refused.

use super::contact_branches::as_found_unless_defect;
use super::{
    continues_through_tangent_point, drop_index, ends_of_piece, max2, Curve, CurveKind, Extent1d,
    Extent2d, Kernel, NoObject, PieceEnd, Point3, Result, Surface, SurfaceIntersection,
};
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::surface::surface::exact_pieces::certified_lift;

/// The full turn of an ellipse's angles, in degrees.
const TURN: f64 = 360.0;

/// The mate's two surfaces with their domains, the tolerance its curves are dropped at, the
/// edge's tolerance and the sine of the tangency angle.
pub(super) struct Mate<'a> {
    pub(super) surfaces: [&'a Surface; 2],
    pub(super) domains: [&'a Extent2d; 2],
    pub(super) drop_tol: f64,
    pub(super) tol: f64,
    pub(super) sine: f64,
    /// The points where the surfaces touch and the edge runs on: arcs are joined at these only.
    pub(super) through: Vec<Point3>,
}

/// An arc made of two: the ellipse, its UV curves and the proved bound on their lifts.
type Whole = (Curve, [Curve; 2], f64);

/// The points where two arcs of ellipses of `ssi` end, within `tol`: where [`join_conic_arcs`]
/// can join any.
///
/// # Errors
///
/// Those of the evaluations.
pub(super) fn shared_ends(k: &Kernel, ssi: &SurfaceIntersection, tol: f64) -> Result<Vec<Point3>> {
    let (mut ends, mut shared): (Vec<Point3>, Vec<Point3>) = (Vec::new(), Vec::new());
    let known = |points: &[Point3], at: Point3| points.iter().any(|p| p.distance(at) <= tol);
    for c in &ssi.curves_3d {
        if !matches!(c.kind(), CurveKind::Ellipse(_)) {
            continue;
        }
        let ivl = c.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let at = c.evaluate_point(k, t)?;
            if !known(&ends, at) {
                ends.push(at);
            } else if !known(&shared, at) {
                shared.push(at);
            }
        }
    }
    Ok(shared)
}

/// The arcs of `ssi` that are of one ellipse and continue each other at a point where the
/// surfaces are tangent ([`continues_through_tangent_point`]: the same points in 3D and on both
/// surfaces, so none is joined across a seam), each pair made one arc until none is left. Arcs
/// whose union is not proved on both surfaces stay as they are.
///
/// # Errors
///
/// Those of the evaluations, and a defect of a drop or a proof; a cancelled kernel.
pub(super) fn join_conic_arcs(
    k: &Kernel,
    ssi: &mut SurfaceIntersection,
    mate: &Mate<'_>,
) -> Result<()> {
    // each join removes a piece: at most one fewer than the pieces
    for _ in 1..ssi.curves_3d.len() {
        let Some((keep, drop, (curve, [uv1, uv2], deviation))) = next_join(k, ssi, mate)? else {
            return Ok(());
        };
        if let Some(c) = ssi.curves_3d.get_mut(keep) {
            *c = curve;
        }
        if let Some(c) = ssi.surface1_uv_curves.get_mut(keep) {
            *c = Some(uv1);
        }
        if let Some(c) = ssi.surface2_uv_curves.get_mut(keep) {
            *c = Some(uv2);
        }
        if let Some(d) = ssi.deviations.get_mut(keep) {
            *d = deviation;
        }
        drop_index(&mut ssi.surface1_uv_curves, drop);
        drop_index(&mut ssi.surface2_uv_curves, drop);
        drop_index(&mut ssi.curves_3d, drop);
        drop_index(&mut ssi.curve_types, drop);
        drop_index(&mut ssi.deviations, drop);
    }
    Ok(())
}

/// The first two arcs of `ssi` that [`join_conic_arcs`] joins, in the pieces' order, and the arc
/// they make.
fn next_join(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    mate: &Mate<'_>,
) -> Result<Option<(usize, usize, Whole)>> {
    let mut ends: Vec<(&Ellipse, PieceEnd)> = Vec::new();
    for (piece, c) in ssi.curves_3d.iter().enumerate() {
        let CurveKind::Ellipse(e) = c.kind() else {
            continue;
        };
        // (an inside-out ellipse runs against its angles)
        if e.inside_out() {
            continue;
        }
        if let Some(both) = ends_of_piece(k, ssi, piece)? {
            ends.extend(both.map(|end| (e, end)));
        }
    }
    for (i, (a, end_a)) in ends.iter().enumerate() {
        for (b, end_b) in ends.iter().skip(i + 1) {
            let runs_on = |q: &Point3| q.distance(end_a.point) <= mate.tol;
            if end_a.piece == end_b.piece || !mate.through.iter().any(runs_on) {
                continue;
            }
            let Some(span) = joined_span(a, end_a.last, b, mate.tol) else {
                continue;
            };
            if !continues_through_tangent_point(
                k,
                mate.surfaces,
                end_a,
                end_b,
                mate.tol,
                mate.sine,
            )? {
                continue;
            }
            if let Some(whole) = proved(k, a, span, mate)? {
                return Ok(Some((end_a.piece, end_b.piece, whole)));
            }
        }
    }
    Ok(None)
}

/// The angles, in `a`'s frame, of `a` run on past its last end (`last`) or its first by `b`, an
/// arc of the same ellipse that continues it there; the full turn where the two go all the way
/// round, from their other shared end. `None` where `b` is of another ellipse: the arcs of one
/// carry the same centre, x axis and radii, bit for bit, and `b`'s y axis is `a`'s or, where it
/// runs the other way round, its opposite.
fn joined_span(a: &Ellipse, last: bool, b: &Ellipse, tol: f64) -> Option<Extent1d> {
    let (at, other) = (a.position(), b.position());
    let one = at.origin() == other.origin()
        && at.x_axis() == other.x_axis()
        && a.x_radius() == b.x_radius()
        && a.y_radius() == b.y_radius()
        && a.is_circle_class() == b.is_circle_class();
    if !one {
        return None;
    }
    let (sa, sb) = (a.step_interval(), b.step_interval());
    let sb = if at.y_axis() == other.y_axis() {
        sb
    } else if at.y_axis() == -other.y_axis() {
        Extent1d::from_min_max(-sb.max(), -sb.min())
    } else {
        return None;
    };
    // `b`'s far end, by the whole turns that bring its near end to `a`'s
    let far = if last {
        sb.max() + TURN * ((sa.max() - sb.min()) / TURN).round()
    } else {
        sb.min() + TURN * ((sa.min() - sb.max()) / TURN).round()
    };
    let span = if last {
        Extent1d::from_min_max(sa.min(), far)
    } else {
        Extent1d::from_min_max(far, sa.max())
    };
    // the two far ends are one point too: no more than `tol` apart along the ellipse, which runs
    // at most its larger radius a radian
    let apart = (span.length() - TURN).abs().to_radians() * max2(a.x_radius(), a.y_radius());
    if apart <= tol {
        // (cut at the end that is not joined: a seam may run through it)
        Some(if last {
            Extent1d::from_min_max(sa.min(), sa.min() + TURN)
        } else {
            Extent1d::from_min_max(sa.max() - TURN, sa.max())
        })
    } else {
        (span.length() < TURN).then_some(span)
    }
}

/// `e` over the angles `span`, with its UV curves on the mate's surfaces: one on each, dropped
/// over its domain, with their lifts proved within the edge's tolerance. `None` where that fails
/// for want of a proof.
fn proved(k: &Kernel, e: &Ellipse, span: Extent1d, mate: &Mate<'_>) -> Result<Option<Whole>> {
    let opts = EllipseOptions {
        dim: e.base().dim(),
        nurb: None,
        inside_out: false,
    };
    let at = e.position();
    let (o, x, y) = (at.origin(), at.x_axis(), at.y_axis());
    let whole = if e.is_circle_class() {
        Ellipse::new_circle(k, o, x, y, span, e.x_radius(), &opts)?
    } else {
        Ellipse::new(k, o, x, y, span, e.x_radius(), e.y_radius(), &opts)?
    };
    if whole.base().nurb.is_none() {
        return Ok(None);
    }
    let whole = Curve::from(whole);
    let ivl = whole.natural_interval();
    let mut worst = 0.0_f64;
    let mut uvs = Vec::new();
    for (surface, domain) in mate.surfaces.into_iter().zip(mate.domains) {
        let dropped = surface.drop_curve::<NoObject>(
            k,
            domain,
            &whole,
            &ivl,
            mate.drop_tol,
            true,
            None,
            true,
        )?;
        let Ok([uv]) = <[Curve; 1]>::try_from(dropped.uv_curves) else {
            return Ok(None);
        };
        if uv.natural_interval() != ivl {
            return Ok(None);
        }
        let lift = certified_lift(k, surface, &uv, &whole, ivl, mate.tol);
        let Some(lift) = as_found_unless_defect(lift)? else {
            return Ok(None);
        };
        worst = max2(worst, lift);
        uvs.push(uv);
    }
    Ok(uvs.try_into().ok().map(|uvs| (whole, uvs, worst)))
}
