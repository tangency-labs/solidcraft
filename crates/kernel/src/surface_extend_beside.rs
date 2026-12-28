//! Whether an extended sheet still meets a sheet beside it (#37159): a side next to a picked edge
//! can lie on another body (an upright sheet standing on a base). Extended, that side runs on
//! along its own sheet, and where the other sheet bends away the two come apart. That can be
//! wanted, so nothing is refused: [`side_parted`] tells the caller where and how far.

use std::collections::BTreeSet;

use scx_brep::{EdgeId, EdgeShape, VertexId};
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::distance::{Members, point_closest};
use crate::surface_extend::{failed, halts, nearest_boundary_edge, off_seams, on_tolerance, picked_edges};
use crate::{KernelError, Result};

/// Where an extended surface has come away from a sheet a side of it lay on ([`side_parted`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidePart {
    /// The point of the side's new stretch farthest from that sheet.
    pub at: Vec3,
    /// How far it is from it, the shortest way (mm).
    pub gap: f64,
}

/// Points read along a side to tell whether it lies on the sheet beside it.
const SIDE_POINTS: usize = 11;
/// How many of them, from the picked edge on, must lie on it: a quarter of the side.
const SIDE_TOUCHING: usize = 3;
/// Points read along a side's new stretch, its end the last of them.
const AHEAD_POINTS: u32 = 15;
/// How near two sheets touch, as a share of the larger one's size: a curve of a cut read from a
/// file can lie a millionth of the size from each of the two surfaces.
const TOUCH: f64 = 2e-6;

/// Where `after` (`before` extended past its edges picked at `at`) has come away from `beside`, a
/// sheet that a side of `before` next to a picked edge lay on: the point of that side's new
/// stretch farthest from `beside`, and how far. `None` where no such side lay on `beside`, where
/// the new stretch lies on it too, and where `beside` has only ended there (the foot of the point
/// is on its border): a sheet extended past the end of the one it stands on has not left it.
///
/// Only read to say something of an extension already made, so whatever can't be read is no
/// finding.
///
/// # Errors
/// The work on this thread was stopped.
pub fn side_parted(before: &Body, at: &[Vec3], after: &Body, beside: &Body) -> Result<Option<SidePart>> {
    match parted(before, at, after, beside) {
        Err(e) if halts(&e) => Err(e),
        found => Ok(found.unwrap_or(None)),
    }
}

fn parted(before: &Body, at: &[Vec3], after: &Body, beside: &Body) -> Result<Option<SidePart>> {
    if [before, after, beside].into_iter().any(Body::is_mesh) || !beside.is_surface() || crate::apart(before, beside)? {
        return Ok(None);
    }
    let picked = picked_edges(before, &off_seams(before, at)?)?;
    let picks: BTreeSet<EdgeId> = picked.iter().map(|(e, _)| before.edge_id(*e)).collect::<Result<_>>()?;
    let tol = on_tolerance(before, beside).max(TOUCH * before.size().max(beside.size()));
    let mut worst: Option<SidePart> = None;
    let mut read = BTreeSet::new();
    for &(e, f) in &picked {
        for (side, v) in next_to(before, f, e)? {
            if picks.contains(&side) || !read.insert((side, v)) {
                continue;
            }
            let Some(corner) = before.scx()?.vertex(v).map(|v| crate::loft_shape::sp(v.point())) else { continue };
            if !lies_on(before, side, v, corner, beside, tol)? {
                continue;
            }
            for p in ahead(before, side, after, corner, tol)? {
                if let Some(gap) = off_by(p, beside, tol)?
                    && worst.is_none_or(|w| gap > w.gap)
                {
                    worst = Some(SidePart { at: p, gap });
                }
            }
        }
    }
    Ok(worst)
}

/// The edges next to edge `e` round face `f` of `b`, each with the vertex it shares with `e`.
fn next_to(b: &Body, f: usize, e: usize) -> Result<Vec<(EdgeId, VertexId)>> {
    let (edge, face) = (b.edge_id(e)?, b.face_id(f)?);
    let used = b.scx()?.edge(edge).ok_or_else(|| failed("beside", format!("no edge {e}")))?;
    Ok(used
        .uses()
        .filter(|u| u.face().id() == face)
        .flat_map(|u| [(u.prev().edge().id(), u.start().id()), (u.next().edge().id(), u.end().id())])
        .filter(|(side, _)| *side != edge)
        .collect())
}

/// The points of edge `e` of `b` at `shares` of its curve's interval; none for one of no length.
fn points(b: &Body, e: EdgeId, shares: impl IntoIterator<Item = f64>) -> Result<Vec<Vec3>> {
    let edge = b.scx()?.edge(e).ok_or_else(|| failed("beside", "no such edge"))?;
    let EdgeShape::Curve { curve, interval } = edge.shape() else { return Ok(Vec::new()) };
    let (lo, hi) = (interval.min(), interval.max());
    Ok(shares.into_iter().map(|s| crate::loft_shape::sp(curve.point(lo + (hi - lo) * s))).collect())
}

/// Whether side `side` of `b` lies on `beside` where it leaves its end at vertex `v`, the point
/// `corner`: that corner, and the quarter of the side next to it.
fn lies_on(b: &Body, side: EdgeId, v: VertexId, corner: Vec3, beside: &Body, tol: f64) -> Result<bool> {
    if beside.face_at(corner, tol).is_none() {
        return Ok(false);
    }
    let mut along = points(b, side, (1..=SIDE_POINTS).map(|k| k as f64 / (SIDE_POINTS + 1) as f64))?;
    // From the corner on: the points run from the edge's start to its end.
    if b.scx()?.edge(side).is_some_and(|e| e.ends()[0] != v) {
        along.reverse();
    }
    Ok(!along.is_empty() && along.iter().take(SIDE_TOUCHING).all(|p| beside.face_at(*p, tol).is_some()))
}

/// Points of the new stretch of side `side` of `before` that ended at `corner`: of each edge of
/// `after` through `corner` (the side lengthened, at one end or at both, or a piece carried on from
/// the corner), [`AHEAD_POINTS`] from the corner to the edge's end, those off `before`. The other
/// way from the corner, where the old side's middle is, the edge runs back along the side as it was
/// and on to what is new at its other end: that is the other corner's to read. Spaced over the new
/// stretch alone, so a short one on a long side is read as closely as any.
fn ahead(before: &Body, side: EdgeId, after: &Body, corner: Vec3, tol: f64) -> Result<Vec<Vec3>> {
    let brep = after.scx()?;
    let (mut budget, stop) = (crate::scx::budget(), crate::scx::call_stop());
    let middle = points(before, side, [0.5])?;
    let mut out = Vec::new();
    for e in brep.edges() {
        let EdgeShape::Curve { interval, .. } = e.shape() else { continue };
        let (lo, hi) = (interval.min(), interval.max());
        if hi <= lo {
            continue;
        }
        // Where on the edge `p` lies, as a share of its interval.
        let mut on_edge = |p: Vec3| {
            let near =
                scx_bodyq::edge_closest_point(brep, e.id(), crate::loft_shape::xp(p), &mut budget, &stop).map_err(|err| failed("beside", err))?;
            Ok::<_, KernelError>((near.distance.mm() <= tol).then(|| ((near.parameter - lo) / (hi - lo)).clamp(0.0, 1.0)))
        };
        let Some(at) = on_edge(corner)? else { continue };
        let old = middle.first().map(|m| on_edge(*m)).transpose()?.flatten();
        for (end, back) in [(0.0, old.is_some_and(|t| t < at)), (1.0, old.is_some_and(|t| t > at))] {
            if back {
                continue;
            }
            let along = (1..=AHEAD_POINTS).map(|k| at + (end - at) * (f64::from(k) / f64::from(AHEAD_POINTS)));
            out.extend(points(after, e.id(), along)?.into_iter().filter(|p| before.face_at(*p, tol).is_none()));
        }
    }
    Ok(out)
}

/// How far `p` is from sheet `beside`, where that is more than `tol` and the nearest point is
/// inside the sheet, not on its border.
fn off_by(p: Vec3, beside: &Body, tol: f64) -> Result<Option<f64>> {
    let faces: Vec<usize> = (0..beside.face_count()).collect();
    let Some(near) = point_closest(p, beside, Members::Faces(&faces))? else { return Ok(None) };
    if near.distance <= tol {
        return Ok(None);
    }
    let on_border = nearest_boundary_edge(beside, near.to)?.is_some_and(|(_, d)| d <= tol);
    Ok((!on_border).then_some(near.distance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface_extend::{ExtendLimit, ExtendMode, ExtendOptions, extend_surface};
    use solidcraft_geom::prelude::*;
    use solidcraft_values::{Plane, Seg2, Vec2};

    const EDGE: [Vec3; 1] = [Vec3::new(0.0, 0.0, 10.0)];
    /// The plane y = 0, x across and z up (its normal is −Y).
    const FRONT: Plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };

    /// The sheet over `seg`, a line or arc in the plane y = 0 (x across, z up), swept over
    /// y = −20 … 20.
    fn base(seg: Seg2) -> Body {
        crate::extrude_sheet(&FRONT, &[vec![seg]], -20.0, 20.0).unwrap()
    }

    /// An upright sheet in the plane y = 0, x = −`long` … 0, z = 0 … 20.
    fn upright(long: f64) -> Body {
        crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(-long, 0.0), b: Vec2::new(0.0, 0.0) }]], 0.0, 20.0).unwrap()
    }

    /// A base flat over x = −`long` … 0 that turns down from there by `sweep` radians of a circle of
    /// radius 50 about (0, −50).
    fn bending_away(long: f64, sweep: f64) -> Body {
        let flat = Seg2::Line { a: Vec2::new(-long, 0.0), b: Vec2::new(0.0, 0.0) };
        let bend = Seg2::Arc { center: Vec2::new(0.0, -50.0), radius: 50.0, start: std::f64::consts::FRAC_PI_2, sweep: -sweep };
        crate::extrude_sheet(&FRONT, &[vec![flat, bend]], -20.0, 20.0).unwrap()
    }

    /// How far (`x`, 0, 0) is from that circle, the shortest way: √(50² + x²) − 50.
    fn above_the_bend(x: f64) -> f64 {
        (50.0_f64 * 50.0 + x * x).sqrt() - 50.0
    }

    fn extended(b: &Body, at: &[Vec3], distance: f64) -> Body {
        extend_surface(b, at, &ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(distance), neighbours: true, angle: 0.0 })
            .unwrap()
    }

    /// The foot of the sheet lies on a base that is flat up to x = 0 and turns down from there: 30 past
    /// x = 0 the foot, still at z = 0, is √(50² + 30²) − 50 = 8.309519 from it. So it is with the
    /// far edge extended too, where the foot is one edge from x = −60 to 30 and both its ends are
    /// new; its other new stretch lies on the flat part.
    #[test]
    fn a_foot_that_runs_off_a_base_bending_away_is_found_with_its_distance() {
        let (s, b) = (upright(30.0), bending_away(60.0, 1.2));
        for at in [&EDGE[..], &[EDGE[0], Vec3::new(-30.0, 0.0, 10.0)], &[Vec3::new(-30.0, 0.0, 10.0), EDGE[0]]] {
            let found = side_parted(&s, at, &extended(&s, at, 30.0), &b).unwrap().unwrap();
            assert!((found.gap - above_the_bend(30.0)).abs() < 1e-6, "{at:?}: {found:?}");
            assert!(found.at.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-6, "{at:?}: {found:?}");
        }
    }

    /// A sheet 30 long extended past both its edges by 200, far more than it is long: its foot is one
    /// edge from x = −230 to 200, and each corner has the fifteen points past itself, 200 / 15 apart,
    /// none of them past the other corner.
    #[test]
    fn each_corner_of_a_side_extended_at_both_ends_has_its_own_stretch() {
        let s = upright(30.0);
        let after = extended(&s, &[EDGE[0], Vec3::new(-30.0, 0.0, 10.0)], 200.0);
        let side = s.scx().unwrap().edges().find(|e| [e.start(), e.end()].iter().all(|v| v.point().z.abs() < 1e-9)).unwrap().id();
        for (corner, way) in [(0.0, 1.0), (-30.0, -1.0)] {
            let mut x: Vec<f64> = ahead(&s, side, &after, Vec3::new(corner, 0.0, 0.0), 1e-6).unwrap().iter().map(|p| (p.x - corner) * way).collect();
            x.sort_by(f64::total_cmp);
            assert_eq!(x.len(), 15, "{x:?}");
            for (k, x) in (1..=15).zip(&x) {
                assert!((x - 200.0 * f64::from(k) / 15.0).abs() < 1e-6, "{k}: {x}");
            }
        }
    }

    /// A foot 1000 long extended by 10, over a base that bends away for 0.15 radians and ends there. The
    /// foot's new end is past it: nearest to its border, and not said. The foot is above the bend up to
    /// x = 50 tan 0.15 = 7.557; of the points 10 / 15 apart the last before that is the eleventh, at
    /// 7.333, and √(50² + 7.333²) − 50 = 0.535 from it.
    #[test]
    fn a_short_stretch_of_a_long_foot_is_read_between_its_ends() {
        let (s, b) = (upright(1000.0), bending_away(1000.0, 0.15));
        let found = side_parted(&s, &EDGE, &extended(&s, &EDGE, 10.0), &b).unwrap().unwrap();
        assert!(found.at.dist(Vec3::new(22.0 / 3.0, 0.0, 0.0)) < 1e-6, "{found:?}");
        assert!((found.gap - above_the_bend(22.0 / 3.0)).abs() < 1e-6, "{found:?}");
    }

    /// On a flat base the foot stays on it (x up to 60); past the base's end, at x = 10, it has not
    /// left it; a base 1 below the foot was never touched.
    #[test]
    fn a_foot_still_on_its_base_or_past_its_end_or_never_on_it_is_not_said() {
        let flat = |to: f64, z: f64| base(Seg2::Line { a: Vec2::new(-60.0, z), b: Vec2::new(to, z) });
        let s = upright(30.0);
        let out = extended(&s, &EDGE, 30.0);
        for b in [flat(60.0, 0.0), flat(10.0, 0.0), flat(60.0, -1.0)] {
            assert_eq!(side_parted(&s, &EDGE, &out, &b).unwrap(), None);
        }
    }
}
