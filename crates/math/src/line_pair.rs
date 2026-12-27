//! Two straight edges in the plane and the centre line between them: the line midway between two
//! parallel edges, or the line that halves the angle between two edges that meet (or would meet if
//! carried on), over the length both edges share along it. A drawing's centre line between two
//! edges is built from it. Also the distance square to a line: a point's foot on it, and the foot
//! of one parallel line's middle on the other, which a drawing's dimension to a centre line reads,
//! and where two lines cross, a centre mark's centre.

use crate::prelude::*;
use solidcraft_values::Vec2;

/// Why two edges have no centre line between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCentre {
    /// A point or the tolerance isn't a finite number, the tolerance is negative, or the line would
    /// reach past what an `f64` holds.
    NotFinite,
    /// Edge `.0` (0 for the first, 1 for the second) is no longer than the tolerance: it is seen
    /// end on.
    EndOn(usize),
    /// The edges lie on one line, within the tolerance.
    OneLine,
    /// Along the centre line, the edges share no length longer than the tolerance.
    NoOverlap,
    /// The edges cross, and edge `.0` has its middle on the crossing, so neither half of it says
    /// which way it runs from there.
    MiddleOnCrossing(usize),
}

/// The centre line between edges `a` and `b`, each given by its two ends, as its two ends.
///
/// Parallel edges give the line midway between them. They are parallel when the one's direction
/// leaves the other's by no more than `tol` over the longer edge's length, so the test is the same
/// at every scale. Other edges give the line through their crossing that halves the angle between
/// them: of the two such lines, the one between the edges, running from the crossing towards each
/// edge's middle. Either line is cut to where the edges' projections onto it overlap, so it never
/// runs past either edge, and the two rules agree as the angle between the edges goes to nothing.
/// Its ends run the way `a` runs, from `a`'s first end towards its second, whichever rule gave the
/// line: a slight taper either way keeps the order the parallel edges had.
pub fn centre_between(a: [Vec2; 2], b: [Vec2; 2], tol: f64) -> Result<[Vec2; 2], NoCentre> {
    if !(a.iter().chain(&b).all(|p| p.is_finite()) && tol.is_finite() && tol >= 0.0) {
        return Err(NoCentre::NotFinite);
    }
    let (ua, la) = direction(a, tol).map_err(|why| why.unwrap_or(NoCentre::EndOn(0)))?;
    let (ub, lb) = direction(b, tol).map_err(|why| why.unwrap_or(NoCentre::EndOn(1)))?;
    let (mid_a, mid_b) = (middle(a), middle(b));
    let sin = ua.cross(ub);
    if parallel(sin, la, lb, tol) {
        // Parallel: both directions the same way, and the line through the point midway between
        // the edges' middles.
        let ub = if ua.dot(ub) < 0.0 { ub * -1.0 } else { ub };
        if ua.cross(mid_b - mid_a).abs() <= tol {
            return Err(NoCentre::OneLine);
        }
        let along = (ua + ub).normalized().ok_or(NoCentre::OneLine)?;
        return clip((mid_a + mid_b) * 0.5, along, a, b, tol);
    }
    // The crossing of the two lines, then the way from it to each edge's middle.
    let crossing = a[0] + ua * ((b[0] - a[0]).cross(ub) / sin);
    let way = |mid: Vec2, edge: usize| {
        let out = mid - crossing;
        if out.len() <= tol {
            return Err(NoCentre::MiddleOnCrossing(edge));
        }
        out.normalized().ok_or(NoCentre::NotFinite)
    };
    let along = (way(mid_a, 0)? + way(mid_b, 1)?)
        .normalized()
        .ok_or(NoCentre::OneLine)?;
    // The same line either way along it: take the way `a` runs, as parallel edges do.
    let along = if along.dot(ua) < 0.0 {
        along * -1.0
    } else {
        along
    };
    clip(crossing, along, a, b, tol)
}

/// Why no distance square to a line can be read ([`foot`], [`parallel_foot`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoFoot {
    /// A point or the tolerance isn't a finite number, the tolerance is negative, or the answer
    /// would reach past what an `f64` holds.
    NotFinite,
    /// Line `.0` (0 for the first, 1 for the second) is no longer than the tolerance: it is seen
    /// end on.
    EndOn(usize),
    /// The lines aren't parallel, so no one distance lies square to both.
    NotParallel,
}

/// Where the foot of `point` on the line through `line`'s two points is: the fraction of the way
/// from its first point to its second. The line runs on past both, so any number may come back.
pub fn foot(point: Vec2, line: [Vec2; 2], tol: f64) -> Result<f64, NoFoot> {
    if !(point.is_finite() && line.iter().all(|p| p.is_finite()) && tol.is_finite() && tol >= 0.0) {
        return Err(NoFoot::NotFinite);
    }
    let (along, len) = direction(line, tol).map_err(|why| no_foot(why, 0))?;
    finite((point - line[0]).dot(along) / len)
}

/// Where the foot of `a`'s middle on the line through `b` is, as [`foot`] gives it, when the lines
/// are parallel by [`centre_between`]'s rule. From `a`'s middle to there is the distance between
/// them, square to both.
pub fn parallel_foot(a: [Vec2; 2], b: [Vec2; 2], tol: f64) -> Result<f64, NoFoot> {
    if !(a.iter().chain(&b).all(|p| p.is_finite()) && tol.is_finite() && tol >= 0.0) {
        return Err(NoFoot::NotFinite);
    }
    let (ua, la) = direction(a, tol).map_err(|why| no_foot(why, 0))?;
    let (ub, lb) = direction(b, tol).map_err(|why| no_foot(why, 1))?;
    if !parallel(ua.cross(ub), la, lb, tol) {
        return Err(NoFoot::NotParallel);
    }
    finite((middle(a) - b[0]).dot(ub) / lb)
}

/// Where the lines through `a` and through `b` cross, when they aren't parallel by
/// [`centre_between`]'s rule: the centre of a centre mark, whose arms lie on two lines through it.
pub fn crossing(a: [Vec2; 2], b: [Vec2; 2], tol: f64) -> Result<Vec2, NoFoot> {
    if !(a.iter().chain(&b).all(|p| p.is_finite()) && tol.is_finite() && tol >= 0.0) {
        return Err(NoFoot::NotFinite);
    }
    let (ua, la) = direction(a, tol).map_err(|why| no_foot(why, 0))?;
    let (ub, lb) = direction(b, tol).map_err(|why| no_foot(why, 1))?;
    let sin = ua.cross(ub);
    if parallel(sin, la, lb, tol) {
        return Err(NoFoot::NotParallel);
    }
    let at = a[0] + ua * ((b[0] - a[0]).cross(ub) / sin);
    if at.is_finite() {
        Ok(at)
    } else {
        Err(NoFoot::NotFinite)
    }
}

/// Whether two lines `la` and `lb` long, the sine of the angle between them `sin`, are parallel:
/// the one's direction leaves the other's by no more than `tol` over the longer one, the same test
/// at every scale.
fn parallel(sin: f64, la: f64, lb: f64, tol: f64) -> bool {
    sin.abs() * la.max(lb) <= tol
}

/// [`direction`]'s refusal for line `line` as a [`NoFoot`].
fn no_foot(why: Option<NoCentre>, line: usize) -> NoFoot {
    match why {
        Some(_) => NoFoot::NotFinite,
        None => NoFoot::EndOn(line),
    }
}

fn finite(t: f64) -> Result<f64, NoFoot> {
    if t.is_finite() {
        Ok(t)
    } else {
        Err(NoFoot::NotFinite)
    }
}

/// The unit direction of `edge` from its first end and its length. `Err(None)` when it is no
/// longer than `tol`; `Err(Some(NotFinite))` when its length is past what an `f64` holds.
fn direction(edge: [Vec2; 2], tol: f64) -> Result<(Vec2, f64), Option<NoCentre>> {
    let run = edge[1] - edge[0];
    let len = run.len();
    if !len.is_finite() {
        return Err(Some(NoCentre::NotFinite));
    }
    if len <= tol {
        return Err(None);
    }
    Ok((run * (1.0 / len), len))
}

fn middle(edge: [Vec2; 2]) -> Vec2 {
    (edge[0] + edge[1]) * 0.5
}

/// The line through `origin` along the unit `along`, cut to where the projections of `a` and `b`
/// onto it overlap.
fn clip(
    origin: Vec2,
    along: Vec2,
    a: [Vec2; 2],
    b: [Vec2; 2],
    tol: f64,
) -> Result<[Vec2; 2], NoCentre> {
    let span = |edge: [Vec2; 2]| {
        let (s, t) = ((edge[0] - origin).dot(along), (edge[1] - origin).dot(along));
        (s.min(t), s.max(t))
    };
    let ((a_lo, a_hi), (b_lo, b_hi)) = (span(a), span(b));
    let (lo, hi) = (a_lo.max(b_lo), a_hi.min(b_hi));
    let ends = [origin + along * lo, origin + along * hi];
    if !(lo.is_finite() && hi.is_finite() && ends.iter().all(|p| p.is_finite())) {
        return Err(NoCentre::NotFinite);
    }
    if hi - lo <= tol {
        return Err(NoCentre::NoOverlap);
    }
    Ok(ends)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-6;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn near(got: [Vec2; 2], want: [Vec2; 2]) -> bool {
        got.iter().zip(&want).all(|(g, w)| g.dist(*w) < 1e-9)
    }

    /// Two parallel edges, the second one given backwards, have their midline over the length both
    /// cover, never over all of either.
    #[test]
    fn parallel_edges_give_the_midline_over_their_overlap() {
        let got = centre_between(
            [v(0.0, 0.0), v(20.0, 0.0)],
            [v(30.0, 10.0), v(5.0, 10.0)],
            TOL,
        );
        assert!(near(got.unwrap(), [v(5.0, 5.0), v(20.0, 5.0)]), "{got:?}");
        let slot = centre_between([v(0.0, 0.0), v(0.0, 8.0)], [v(6.0, 0.0), v(6.0, 8.0)], TOL);
        assert!(near(slot.unwrap(), [v(3.0, 0.0), v(3.0, 8.0)]), "{slot:?}");
    }

    /// Parallel edges side by side along their length share none of it: no centre line, and
    /// edges that only touch end to end (an overlap of nothing) have none either.
    #[test]
    fn parallel_edges_that_do_not_overlap_have_no_centre_line() {
        let apart = centre_between(
            [v(0.0, 0.0), v(10.0, 0.0)],
            [v(15.0, 10.0), v(25.0, 10.0)],
            TOL,
        );
        assert_eq!(apart, Err(NoCentre::NoOverlap));
        let touching = centre_between(
            [v(0.0, 0.0), v(10.0, 0.0)],
            [v(10.0, 10.0), v(25.0, 10.0)],
            TOL,
        );
        assert_eq!(touching, Err(NoCentre::NoOverlap));
    }

    /// Edges on one line, within the tolerance, are refused; just past it, they have a midline.
    #[test]
    fn edges_on_one_line_are_refused() {
        let line = centre_between(
            [v(0.0, 0.0), v(10.0, 0.0)],
            [v(5.0, 0.0), v(20.0, 0.0)],
            TOL,
        );
        assert_eq!(line, Err(NoCentre::OneLine));
        let within = centre_between(
            [v(0.0, 0.0), v(10.0, 0.0)],
            [v(5.0, TOL), v(20.0, TOL)],
            TOL,
        );
        assert_eq!(
            within,
            Err(NoCentre::OneLine),
            "exactly the tolerance apart is one line"
        );
        let past = centre_between(
            [v(0.0, 0.0), v(10.0, 0.0)],
            [v(5.0, 4.0 * TOL), v(20.0, 4.0 * TOL)],
            TOL,
        );
        assert!(
            near(past.unwrap(), [v(5.0, 2.0 * TOL), v(10.0, 2.0 * TOL)]),
            "{past:?}"
        );
    }

    /// An L corner: the 45 degree line out of the corner, as far as the shorter arm reaches along
    /// it. Each edge may be given either way round: the line is the same, and its ends run the way
    /// the first edge runs.
    #[test]
    fn a_square_corner_gives_the_45_degree_bisector_over_the_shorter_arm() {
        let got = centre_between([v(0.0, 0.0), v(10.0, 0.0)], [v(0.0, 6.0), v(0.0, 0.0)], TOL);
        assert!(near(got.unwrap(), [v(0.0, 0.0), v(3.0, 3.0)]), "{got:?}");
        let turned = centre_between([v(10.0, 0.0), v(0.0, 0.0)], [v(0.0, 0.0), v(0.0, 6.0)], TOL);
        assert!(
            near(turned.unwrap(), [v(3.0, 3.0), v(0.0, 0.0)]),
            "{turned:?}"
        );
    }

    /// A slight taper either way keeps the ends in the order parallel edges give them, so an end a
    /// drawing names by its place in that order stays the same end as the model changes.
    #[test]
    fn a_slight_taper_keeps_the_ends_in_the_parallel_order() {
        let a = [v(0.0, 0.0), v(10.0, 0.0)];
        let parallel = centre_between(a, [v(0.0, 10.0), v(10.0, 10.0)], TOL).unwrap();
        for b in [[v(0.0, 10.0), v(10.0, 9.9)], [v(0.0, 9.9), v(10.0, 10.0)]] {
            let tapered = centre_between(a, b, TOL).unwrap();
            assert!(
                tapered[0].dist(parallel[0]) < 0.1 && tapered[1].dist(parallel[1]) < 0.1,
                "{b:?}: {tapered:?} against {parallel:?}"
            );
        }
    }

    /// A 30 degree wedge of two equal sides: the line at 15 degrees from the point, as long as each
    /// side's projection onto it.
    #[test]
    fn a_wedge_gives_the_line_halving_its_angle() {
        let turn = |degrees: f64| {
            let radians = degrees.to_radians();
            (crate::det::cos(radians), crate::det::sin(radians))
        };
        let ((c30, s30), (c15, s15)) = (turn(30.0), turn(15.0));
        let got = centre_between(
            [v(0.0, 0.0), v(20.0, 0.0)],
            [v(0.0, 0.0), v(20.0 * c30, 20.0 * s30)],
            TOL,
        );
        let reach = 20.0 * c15;
        assert!(
            near(got.unwrap(), [v(0.0, 0.0), v(reach * c15, reach * s15)]),
            "{got:?}"
        );
    }

    /// Crossing edges (an X) take the line halving the angle towards both edges' middles, over both
    /// edges' overlap on it; an edge with its middle on the crossing gives no way to take.
    #[test]
    fn crossing_edges_take_the_bisector_towards_their_middles() {
        let got = centre_between(
            [v(-5.0, 0.0), v(15.0, 0.0)],
            [v(0.0, -5.0), v(0.0, 10.0)],
            TOL,
        );
        assert!(near(got.unwrap(), [v(-2.5, -2.5), v(5.0, 5.0)]), "{got:?}");
        let middle = centre_between(
            [v(-5.0, 0.0), v(5.0, 0.0)],
            [v(0.0, -5.0), v(0.0, 10.0)],
            TOL,
        );
        assert_eq!(middle, Err(NoCentre::MiddleOnCrossing(0)));
        let other = centre_between(
            [v(-5.0, 0.0), v(15.0, 0.0)],
            [v(0.0, -5.0), v(0.0, 5.0)],
            TOL,
        );
        assert_eq!(other, Err(NoCentre::MiddleOnCrossing(1)));
    }

    /// An edge seen end on is a point in the view: no longer than the tolerance, it is refused,
    /// named first or second.
    #[test]
    fn an_edge_seen_end_on_is_refused() {
        let edge = [v(0.0, 0.0), v(10.0, 0.0)];
        assert_eq!(
            centre_between([v(3.0, 4.0); 2], edge, TOL),
            Err(NoCentre::EndOn(0))
        );
        assert_eq!(
            centre_between(edge, [v(3.0, 4.0); 2], TOL),
            Err(NoCentre::EndOn(1))
        );
        let tol_long = [v(0.0, 4.0), v(TOL, 4.0)];
        assert_eq!(centre_between(tol_long, edge, TOL), Err(NoCentre::EndOn(0)));
    }

    /// Parallel is judged over the edges' length, so it means the same at every scale: two edges a
    /// kilometre long that open by a millimetre from one corner meet there, and their centre line
    /// starts at the corner; a millimetre long and opening by a thousandth of their tolerance, they
    /// are parallel and on one line.
    #[test]
    fn a_long_thin_wedge_meets_at_its_corner_whatever_its_scale() {
        let long = centre_between(
            [v(0.0, 0.0), v(1.0e6, 0.0)],
            [v(0.0, 0.0), v(1.0e6, 1.0)],
            TOL,
        );
        let [start, end] = long.unwrap();
        assert!(start.dist(v(0.0, 0.0)) < 1e-9, "{start:?}");
        assert!(
            (end.y / end.x - 0.5e-6).abs() < 1e-12,
            "halfway between the sides: {end:?}"
        );
        let short = centre_between(
            [v(0.0, 0.0), v(1.0e-3, 0.0)],
            [v(0.0, 0.0), v(1.0e-3, 1.0e-9)],
            TOL,
        );
        assert_eq!(short, Err(NoCentre::OneLine));
    }

    /// Nothing hostile passes: a point or tolerance that isn't finite, a negative tolerance, or
    /// edges so long their length is past an `f64`, are refused as not finite.
    #[test]
    fn hostile_values_are_refused() {
        let (a, b) = ([v(0.0, 0.0), v(10.0, 0.0)], [v(0.0, 5.0), v(10.0, 5.0)]);
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            for i in 0..4 {
                let (mut a, mut b) = (a, b);
                let p = if i < 2 { &mut a[i] } else { &mut b[i - 2] };
                *p = v(bad, p.y);
                assert_eq!(
                    centre_between(a, b, TOL),
                    Err(NoCentre::NotFinite),
                    "{bad} at {i}"
                );
            }
            assert_eq!(
                centre_between(a, b, bad),
                Err(NoCentre::NotFinite),
                "tolerance {bad}"
            );
        }
        assert_eq!(centre_between(a, b, -1.0), Err(NoCentre::NotFinite));
        let huge = [v(-1.0e308, 0.0), v(1.0e308, 0.0)];
        assert_eq!(centre_between(huge, b, TOL), Err(NoCentre::NotFinite));
    }

    /// A point's foot is the fraction of the way along the line, on it or past either end, the
    /// same whichever side of the line the point is; a line seen end on has none.
    #[test]
    fn a_points_foot_is_its_fraction_along_the_line() {
        let line = [v(10.0, 0.0), v(20.0, 0.0)];
        assert_eq!(foot(v(15.0, 7.0), line, TOL), Ok(0.5));
        assert_eq!(foot(v(15.0, -7.0), line, TOL), Ok(0.5));
        assert_eq!(foot(v(0.0, 3.0), line, TOL), Ok(-1.0));
        assert_eq!(foot(v(40.0, 3.0), line, TOL), Ok(3.0));
        let slant = foot(v(0.0, 10.0), [v(0.0, 0.0), v(10.0, 10.0)], TOL).unwrap();
        assert!((slant - 0.5).abs() < 1e-12, "{slant}");
        assert_eq!(
            foot(v(1.0, 1.0), [v(3.0, 4.0); 2], TOL),
            Err(NoFoot::EndOn(0))
        );
        let tol_long = [v(0.0, 4.0), v(TOL, 4.0)];
        assert_eq!(foot(v(1.0, 1.0), tol_long, TOL), Err(NoFoot::EndOn(0)));
    }

    /// Parallel lines, the second given backwards or shifted along, give the foot of the first's
    /// middle on the second; just past the tolerance over the longer line they aren't parallel.
    #[test]
    fn parallel_lines_give_the_foot_of_the_first_middle() {
        let a = [v(0.0, 0.0), v(10.0, 0.0)];
        assert_eq!(parallel_foot(a, [v(0.0, 6.0), v(10.0, 6.0)], TOL), Ok(0.5));
        assert_eq!(parallel_foot(a, [v(10.0, 6.0), v(0.0, 6.0)], TOL), Ok(0.5));
        assert_eq!(
            parallel_foot(a, [v(25.0, 6.0), v(35.0, 6.0)], TOL),
            Ok(-2.0)
        );
        let within = parallel_foot(a, [v(0.0, 6.0), v(20.0, 6.0 + 0.5 * TOL)], TOL);
        assert!(within.is_ok(), "{within:?}");
        let past = parallel_foot(a, [v(0.0, 6.0), v(20.0, 6.0 + 2.0 * TOL)], TOL);
        assert_eq!(past, Err(NoFoot::NotParallel));
        let crossing = parallel_foot(a, [v(0.0, -5.0), v(0.0, 5.0)], TOL);
        assert_eq!(crossing, Err(NoFoot::NotParallel));
        assert_eq!(
            parallel_foot([v(1.0, 1.0); 2], a, TOL),
            Err(NoFoot::EndOn(0))
        );
        assert_eq!(
            parallel_foot(a, [v(1.0, 1.0); 2], TOL),
            Err(NoFoot::EndOn(1))
        );
    }

    /// Two lines cross where both run, past their ends too, the same given either way round;
    /// parallel lines, or one seen end on, don't cross.
    #[test]
    fn lines_cross_where_both_run() {
        let across = [v(-5.0, 0.0), v(5.0, 0.0)];
        assert_eq!(
            crossing(across, [v(2.0, 3.0), v(2.0, 8.0)], TOL),
            Ok(v(2.0, 0.0))
        );
        assert_eq!(
            crossing([v(2.0, 8.0), v(2.0, 3.0)], across, TOL),
            Ok(v(2.0, 0.0))
        );
        let slant = crossing([v(0.0, 0.0), v(1.0, 1.0)], [v(4.0, 0.0), v(3.0, 1.0)], TOL).unwrap();
        assert!(slant.dist(v(2.0, 2.0)) < 1e-12, "{slant:?}");
        assert_eq!(
            crossing(across, [v(0.0, 3.0), v(10.0, 3.0)], TOL),
            Err(NoFoot::NotParallel)
        );
        assert_eq!(
            crossing(across, [v(1.0, 1.0); 2], TOL),
            Err(NoFoot::EndOn(1))
        );
        assert_eq!(
            crossing(across, [v(f64::NAN, 1.0), v(1.0, 2.0)], TOL),
            Err(NoFoot::NotFinite)
        );
    }

    /// Nothing hostile passes the feet: a point or tolerance that isn't finite, a negative
    /// tolerance, or a line longer than an `f64` holds.
    #[test]
    fn hostile_values_have_no_foot() {
        let line = [v(0.0, 0.0), v(10.0, 0.0)];
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            assert_eq!(foot(v(bad, 1.0), line, TOL), Err(NoFoot::NotFinite));
            assert_eq!(
                foot(v(1.0, 1.0), [v(0.0, bad), v(10.0, 0.0)], TOL),
                Err(NoFoot::NotFinite)
            );
            assert_eq!(foot(v(1.0, 1.0), line, bad), Err(NoFoot::NotFinite));
            assert_eq!(
                parallel_foot(line, [v(bad, 5.0), v(10.0, 5.0)], TOL),
                Err(NoFoot::NotFinite)
            );
            assert_eq!(parallel_foot(line, line, bad), Err(NoFoot::NotFinite));
        }
        assert_eq!(foot(v(1.0, 1.0), line, -1.0), Err(NoFoot::NotFinite));
        let huge = [v(-1.0e308, 0.0), v(1.0e308, 0.0)];
        assert_eq!(foot(v(1.0, 1.0), huge, TOL), Err(NoFoot::NotFinite));
        assert_eq!(parallel_foot(huge, line, TOL), Err(NoFoot::NotFinite));
    }
}
