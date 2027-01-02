//! Whether an extended sheet still meets a sheet beside it (#37159): a side next to a picked edge
//! can lie on another body (an upright sheet standing on a base). Extended, that side runs on
//! along its own sheet, and where the other sheet bends away the two come apart. That can be
//! wanted, so nothing is refused: [`side_parted`] tells the caller where and how far.

use std::collections::BTreeSet;

use solidcore_record::Vec3;
use solidcraft_kernel_api::op_values::SidePart;

use crate::Result;
use crate::body::Body;
use crate::distance::{Members, point_closest};
use crate::surface_extend::{failed, nearest_boundary_edge, next_to, off_seams, on_tolerance, picked_edges, was_stopped};

/// Points read along a side to tell whether it lies on the sheet beside it.
const SIDE_POINTS: usize = 11;
/// How many of them, from the picked edge on, must lie on it: a quarter of the side.
const SIDE_TOUCHING: usize = 3;
/// Points read along a side's new stretch, its end the last of them.
const AHEAD_POINTS: u32 = 15;
/// How near two sheets touch, as a share of the larger one's size: SMLib's curves of a cut lie
/// within a millionth of the size of each of the two surfaces, so a side cut by a sheet lies
/// within two millionths of it.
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
        Err(e) if was_stopped(&e) => Err(e),
        found => Ok(found.unwrap_or(None)),
    }
}

fn parted(before: &Body, at: &[Vec3], after: &Body, beside: &Body) -> Result<Option<SidePart>> {
    if [before, after, beside].into_iter().any(Body::is_mesh) || !beside.is_surface() || crate::apart(before, beside)? {
        return Ok(None);
    }
    let r = before.record();
    let picked = picked_edges(r, before.size(), &off_seams(r, before.size(), at)?)?;
    let picks: BTreeSet<usize> = picked.iter().map(|(e, _)| *e).collect();
    let tol = on_tolerance(before, beside).max(TOUCH * before.size().max(beside.size()));
    let mut worst: Option<SidePart> = None;
    let mut read = BTreeSet::new();
    for &(e, f) in &picked {
        for (side, v) in next_to(r, f, e)? {
            if picks.contains(&side) || !read.insert((side, v)) {
                continue;
            }
            let corner = vertex(before, v)?;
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

/// The point of record vertex `v` of `b`.
fn vertex(b: &Body, v: u32) -> Result<Vec3> {
    let v = b.record().vertices.get(v as usize).ok_or_else(|| failed("beside", format!("no vertex {v}")))?;
    Ok(Vec3::from(v.point))
}

/// `count` points inside record edge `e` of `b`, along it.
fn points(b: &Body, e: usize, count: usize) -> Result<Vec<Vec3>> {
    let form = b.ops_body().ok_or_else(|| failed("beside", "the sheet has no solidcore form"))?;
    let (ops, order) = &*form;
    Ok(ops.edge_points(order, e, count).map_err(|err| failed("beside", err.to_string()))?.into_iter().map(Vec3::from).collect())
}

/// Whether side `side` of `b` lies on `beside` where it leaves its end at vertex `v`, the point
/// `corner`: that corner, and the quarter of the side next to it.
fn lies_on(b: &Body, side: usize, v: u32, corner: Vec3, beside: &Body, tol: f64) -> Result<bool> {
    if beside.face_at(corner, tol).is_none() {
        return Ok(false);
    }
    let mut along = points(b, side, SIDE_POINTS)?;
    // From the corner on: the points run from the edge's start to its end.
    if b.record().edges.get(side).is_some_and(|e| e.vertices[0] != v) {
        along.reverse();
    }
    Ok(along.iter().take(SIDE_TOUCHING).all(|p| beside.face_at(*p, tol).is_some()))
}

/// Points of the new stretch of side `side` of `before` that ended at `corner`: of each edge of
/// `after` through `corner` (the side lengthened, at one end or at both, or a piece carried on from
/// the corner), [`AHEAD_POINTS`] from the corner to the edge's end, those off `before`. The other
/// way from the corner, where the old side's middle is, the edge runs back along the side as it was
/// and on to what is new at its other end: that is the other corner's to read. Spaced over the new
/// stretch alone, so a short one on a long side is read as closely as any.
fn ahead(before: &Body, side: usize, after: &Body, corner: Vec3, tol: f64) -> Result<Vec<Vec3>> {
    let form = after.ops_body().ok_or_else(|| failed("beside", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let middle = points(before, side, 1)?;
    let mut out = Vec::new();
    for (i, e) in after.record().edges.iter().enumerate() {
        // Where on the edge `p` lies, on the edge's own parameter.
        let on_edge = |p: Vec3| {
            let near = ops.edge_closest_point(order, i, p.into()).map_err(|err| failed("beside", err.to_string()))?;
            Ok::<_, crate::KernelError>(near.filter(|c| c.distance <= tol).map(|c| c.parameter))
        };
        let Some(from) = on_edge(corner)? else { continue };
        let old = middle.first().map(|m| on_edge(*m)).transpose()?.flatten();
        let [t0, t1] = e.interval;
        let (lo, hi) = (t0.min(t1), t0.max(t1));
        if hi <= lo {
            continue;
        }
        let at = ((from - lo) / (hi - lo)).clamp(0.0, 1.0);
        for (end, back) in [(0.0, old.is_some_and(|t| t < from)), (1.0, old.is_some_and(|t| t > from))] {
            if back {
                continue;
            }
            let along: Vec<f64> = (1..=AHEAD_POINTS).map(|k| at + (end - at) * (f64::from(k) / f64::from(AHEAD_POINTS))).collect();
            let each = ops.edge_samples(order, &along).map_err(|err| failed("beside", err.to_string()))?;
            let stretch = each.into_iter().nth(i).unwrap_or_default();
            out.extend(stretch.into_iter().map(Vec3::from).filter(|p| before.face_at(*p, tol).is_none()));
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
    use solidcore_record::{Plane, Seg2, Vec2};
    use solidcraft_geom::prelude::*;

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
        let opts = ExtendOptions {
            mode: ExtendMode::Natural,
            limit: ExtendLimit::Distance(distance),
            neighbours: true,
            angle: 0.0,
            face: None,
            corners: crate::RuledCorners::Mitre,
            direction: None,
        };
        extend_surface(b, at, &opts).unwrap()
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
        let foot = |b: &Body, e: usize| b.record().edges[e].vertices.iter().all(|v| vertex(b, *v).unwrap().z.abs() < 1e-9);
        let side = (0..s.record().edges.len()).find(|e| foot(&s, *e)).unwrap();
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
