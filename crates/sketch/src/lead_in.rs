//! Lead-in rounds: the curvature-continuous round of a corner of two lines, as a curve of the
//! sketch ([`cad_geom::lead_in`]).
//!
//! It is a control spline with its own weights, seven control points of degree 6: the round's end on
//! each line, two inner points after it, and in the middle the corner the two lines meet in. That
//! the weights are such a round's is what tells it from any other spline ([`CurveKind::lead_in`]);
//! it is exact and reads as any spline does. The first weight says how long its lead-in is (its
//! reach), so a copy, a mirrored or a patterned round keeps it.
//!
//! As an arc keeps its two ends one radius from its centre, a lead-in round keeps its ends as far
//! from the corner as each other and its inner points at their shares of the way (the solver's own
//! rows for it, [`cad_geom::lead_in::rows`]). Its other weights follow from the angle of the corner,
//! so every solve sets them again ([`Sketch::settle_lead_ins`]). The corner is held on both lines by
//! constraints, as a virtual sharp corner is, and a radius dimension on the curve is the radius of
//! the circular round it touches in the middle ([`Sketch::lead_in_round`]).

use cad_geom::lead_in::{self, LeadIn};
use cad_values::{Seg2, Vec2};

use crate::model::{Result, SketchError};
use crate::{CurveKind, Nurbs, Sketch};

/// The points of a lead-in round (indices into [`Sketch::points`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeadInPoints {
    /// The corner it rounds.
    pub corner: usize,
    /// In order along the curve: its start, the two inner points after it, the two before its end,
    /// and its end.
    pub sides: [usize; 6],
    /// How many times as far out as the circular round it touches it starts.
    pub reach: f64,
}

impl LeadInPoints {
    /// The curve's start and end.
    pub fn ends(&self) -> [usize; 2] {
        let [a, .., b] = self.sides;
        [a, b]
    }

    /// The inner points, two on each side.
    pub fn inner(&self) -> [usize; 4] {
        let [_, inner @ .., _] = self.sides;
        inner
    }
}

impl CurveKind {
    /// The points of this curve as a lead-in round; `None` for every other curve.
    pub fn lead_in(&self) -> Option<LeadInPoints> {
        let CurveKind::Spline { pts, control: true, degree: lead_in::DEGREE, periodic: false, nurbs: Some(nurbs), .. } = self else { return None };
        let [a, near_a, far_a, corner, far_b, near_b, b] = pts[..] else { return None };
        let reach = lead_in::reach_of_weights(&nurbs.weights)?;
        Some(LeadInPoints { corner, sides: [a, near_a, far_a, far_b, near_b, b], reach })
    }

    /// Whether the curve has one radius, which a radius or a diameter dimension gives: a circle, an
    /// arc or a lead-in round, not the lead-in of a slot's round end.
    pub fn is_round(&self) -> bool {
        matches!(self, CurveKind::Circle { .. } | CurveKind::Arc { .. }) || self.lead_in().is_some()
    }
}

impl Nurbs {
    /// The knots and weights of a lead-in round of a corner.
    fn lead_in(round: &LeadIn) -> Nurbs {
        let ends = usize::from(lead_in::DEGREE) + 1;
        Nurbs { knots: [0.0, 1.0].into_iter().flat_map(|k| std::iter::repeat_n(k, ends)).collect(), weights: round.weights().to_vec() }
    }
}

/// The knots and weights of the lead-in round through `points` with its points where `at` has them:
/// its weights are the angle's there. `None` where the points have no corner.
pub(crate) fn nurbs_at(points: &LeadInPoints, at: &dyn Fn(usize) -> Vec2) -> Option<Nurbs> {
    let [a, b] = points.ends();
    LeadIn::at(at(points.corner), at(a), at(b), points.reach).map(|round| Nurbs::lead_in(&round))
}

/// The round as a profile's segments: polynomial pieces a few billionths of its radius from it,
/// joined as smoothly as it runs ([`LeadIn::pieces`]), [`Seg2`] having no weighted curve of its
/// degree.
pub(crate) fn segs_at(points: &LeadInPoints, at: &dyn Fn(usize) -> Vec2) -> Option<Vec<Seg2>> {
    let (corner, [a, b]) = (at(points.corner), points.ends().map(at));
    LeadIn::at(corner, a, b, points.reach).map(|round| round.pieces(corner, a, b).to_vec())
}

/// The centre and radius of the circular round it touches, with its points where `at` has them.
pub(crate) fn round_at(points: &LeadInPoints, at: &dyn Fn(usize) -> Vec2) -> Option<(Vec2, f64)> {
    let (corner, [a, b]) = (at(points.corner), points.ends().map(at));
    LeadIn::at(corner, a, b, points.reach)?.round(corner, a, b)
}

impl Sketch {
    /// Add the lead-in round of the corner at point `corner` from point `a` to point `b`, as far
    /// from it as each other on the two sides: `reach` times as far as the circular round it
    /// touches. The caller holds the corner on the sides.
    pub fn add_lead_in(&mut self, corner: usize, a: usize, b: usize, reach: f64) -> Result<usize> {
        let kind = self.lead_in_kind(corner, a, b, reach)?;
        self.add_curve(kind, None)
    }

    /// The curve of that round, its inner points added to the sketch.
    pub(crate) fn lead_in_kind(&mut self, corner: usize, a: usize, b: usize, reach: f64) -> Result<CurveKind> {
        let at = |i: usize| self.point(i).ok_or_else(|| SketchError::Unknown(format!("point #{i}")));
        let (v, pa, pb) = (at(corner)?, at(a)?, at(b)?);
        let round = LeadIn::at(v, pa, pb, reach).ok_or_else(|| SketchError::Invalid("the sides have no corner to round".into()))?;
        let ([near_a, far_a], [near_b, far_b]) = (round.inner(v, pa), round.inner(v, pb));
        let mut inner = |p: Vec2| self.add_point(p, None);
        let pts = vec![a, inner(near_a)?, inner(far_a)?, corner, inner(far_b)?, inner(near_b)?, b];
        Ok(CurveKind::Spline {
            pts,
            control: true,
            degree: lead_in::DEGREE,
            periodic: false,
            nurbs: Some(Nurbs::lead_in(&round)),
            handles: Vec::new(),
        })
    }

    /// Gives the lead-in round `ci` between `points`, whose ends lie where they are to be, another
    /// reach: its inner points and its weights.
    pub(crate) fn set_lead_in(&mut self, ci: usize, points: &LeadInPoints, reach: f64) -> Result<()> {
        let at = |i: usize| self.point(i).ok_or_else(|| SketchError::Unknown(format!("point #{i}")));
        let [a, b] = points.ends();
        let (v, pa, pb) = (at(points.corner)?, at(a)?, at(b)?);
        let round = LeadIn::at(v, pa, pb, reach).ok_or_else(|| SketchError::Invalid("the sides have no corner to round".into()))?;
        let ([near_a, far_a], [near_b, far_b]) = (round.inner(v, pa), round.inner(v, pb));
        for (p, to) in points.inner().into_iter().zip([near_a, far_a, far_b, near_b]) {
            if let Some(point) = self.points.get_mut(p) {
                point.pos = to;
            }
        }
        if let Some(CurveKind::Spline { nurbs, .. }) = self.curves.get_mut(ci).map(|c| &mut c.kind) {
            *nurbs = Some(Nurbs::lead_in(&round));
        }
        Ok(())
    }

    /// The centre and radius of the circular round that lead-in round `ci` touches in its middle:
    /// what a radius dimension on it measures. `None` for every other curve.
    pub fn lead_in_round(&self, ci: usize) -> Option<(Vec2, f64)> {
        let points = self.curves.get(ci)?.kind.lead_in()?;
        round_at(&points, &|i| self.point(i).unwrap_or_default())
    }

    /// What a radius dimension on curve `ci` measures: a circle's or an arc's radius, or that of
    /// the circular round a lead-in round touches.
    pub fn round_radius(&self, ci: usize) -> Option<f64> {
        self.radius(ci).or_else(|| self.lead_in_round(ci).map(|(_, r)| r))
    }

    /// The points that are only lead-ins' own, which nothing shows or picks: their inner points, and
    /// the corner of a round that nothing else reads. A corner that a dimension, another constraint or
    /// another curve uses is a virtual sharp corner, as one a fillet's arc leaves is.
    pub fn lead_in_own_points(&self) -> std::collections::BTreeSet<usize> {
        let mut own = std::collections::BTreeSet::new();
        let rounds: Vec<(usize, LeadInPoints)> = self.curves.iter().enumerate().filter_map(|(i, c)| Some((i, c.kind.lead_in()?))).collect();
        own.extend(self.curves.iter().filter_map(|c| c.kind.circle_lead_in()).flat_map(|lead| lead.inner()));
        for (i, points) in rounds {
            own.extend(points.inner());
            let corner = points.corner;
            let held = |k: &crate::ConstraintKind| matches!(k, crate::ConstraintKind::PointOnCurve { p, .. } if *p == corner);
            let read = corner == 0
                || self.points.get(corner).is_some_and(|p| p.fixed || p.exprs.is_some())
                || self.constraints.iter().any(|c| c.kind.refers_to_point(corner) && !held(&c.kind))
                || self.curves.iter().enumerate().any(|(j, c)| j != i && c.kind.uses(corner));
            if !read {
                own.insert(corner);
            }
        }
        own
    }

    /// Where each line that holds a lead-in round's corner runs into that round, by the corner and
    /// the line: the place to show that hold, the corner itself lying off both.
    pub fn lead_in_starts(&self) -> std::collections::BTreeMap<(usize, usize), Vec2> {
        let corners: std::collections::BTreeMap<usize, [usize; 2]> =
            self.curves.iter().filter_map(|c| c.kind.lead_in()).map(|points| (points.corner, points.ends())).collect();
        if corners.is_empty() {
            return std::collections::BTreeMap::new();
        }
        let start = |c: &crate::Constraint| {
            let crate::ConstraintKind::PointOnCurve { p, c: line } = c.kind else { return None };
            let (from, to) = self.curves.get(line)?.kind.ends()?;
            let end = corners.get(&p)?.iter().find(|end| **end == from || **end == to)?;
            Some(((p, line), self.point(*end)?))
        };
        self.constraints.iter().filter_map(start).collect()
    }

    /// Give every lead-in round the weights of the corner it rounds as the points lie now.
    pub(crate) fn settle_lead_ins(&mut self) {
        for i in 0..self.curves.len() {
            let Some(points) = self.curves.get(i).and_then(|c| c.kind.lead_in()) else { continue };
            let Some(now) = nurbs_at(&points, &|p| self.point(p).unwrap_or_default()) else { continue };
            if let Some(CurveKind::Spline { nurbs, .. }) = self.curves.get_mut(i).map(|c| &mut c.kind) {
                *nurbs = Some(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConstraintKind, RoundRefusal, RoundShape, solve};
    use cad_geom::det::DetMath;
    use lead_in::{LEAD_IN, reach_of};
    use solidcraft_geom::prelude::*;

    /// Two lines from a corner at the origin, one along +x and one turned by `degrees`, 40 long,
    /// rounded at `radius`: the sketch, the round, its lines and its radius dimension.
    fn rounded(degrees: f64, radius: f64) -> (Sketch, usize, [usize; 2], String) {
        rounded_by(degrees, radius, LEAD_IN)
    }

    /// [`rounded`] with a lead-in of `reach`.
    fn rounded_by(degrees: f64, radius: f64, reach: f64) -> (Sketch, usize, [usize; 2], String) {
        let mut sk = Sketch::new();
        let way = Vec2::from_angle(degrees.to_radians());
        let start = LeadIn::opening(0.5 * degrees.to_radians(), reach).unwrap().start(radius);
        let first = sk.add_line(Vec2::X * 40.0, Vec2::X * start, None, None, None).unwrap();
        let second = sk.add_line(way * start, way * 40.0, None, None, None).unwrap();
        let ends = |sk: &Sketch, l: usize| sk.curves[l].kind.ends().unwrap();
        let corner = sk.add_point(Vec2::ZERO, None).unwrap();
        for l in [first, second] {
            sk.add_constraint(ConstraintKind::PointOnCurve { p: corner, c: l }, None).unwrap();
        }
        let (a, b) = (ends(&sk, first).1, ends(&sk, second).0);
        let round = sk.add_lead_in(corner, a, b, reach).unwrap();
        let size = sk.add_constraint(ConstraintKind::Radius { c: round, value: radius }, None).unwrap();
        (sk, round, [first, second], size)
    }

    fn set(sk: &mut Sketch, id: &str, value: f64) {
        sk.constraints.iter_mut().find(|c| c.id == id).unwrap().kind.set_value(value);
    }

    /// The round of the sketch as its corner, ends and radius have it, checked against the
    /// circle of that radius: tangent to both lines, and touched by the curve's middle.
    fn check(sk: &Sketch, round: usize, radius: f64) {
        check_by(sk, round, radius, LEAD_IN);
    }

    /// [`check`] of a round with a lead-in of `reach`.
    fn check_by(sk: &Sketch, round: usize, radius: f64, reach: f64) {
        let points = sk.curves[round].kind.lead_in().expect("still a lead-in round");
        assert_eq!(points.reach, reach);
        let at = |i: usize| sk.points[i].pos;
        let v = at(points.corner);
        let [a, b] = points.ends().map(at);
        let half: f64 = 0.5 * (a - v).cross(b - v).abs().det_atan2((a - v).dot(b - v));
        // reach r / tan(half) along each line
        for end in [a, b] {
            assert!((end.dist(v) - reach * radius / half.det_tan()).abs() < 1e-7, "starts {} out at radius {radius}", end.dist(v));
        }
        let (centre, r) = sk.lead_in_round(round).unwrap();
        assert!((r - radius).abs() < 1e-7, "{r} for {radius}");
        assert!((centre.dist(v) - radius / half.det_sin()).abs() < 1e-6);
        let CurveKind::Spline { pts, nurbs: Some(nurbs), .. } = &sk.curves[round].kind else { panic!("not a spline") };
        let pts: Vec<Vec2> = pts.iter().map(|p| at(*p)).collect();
        let middle = nurbs.point(&pts, 6, 0.5).unwrap();
        assert!((middle.dist(v) - (radius / half.det_sin() - radius)).abs() < 1e-7, "the middle is the circle's");
    }

    /// The round takes the freedom an arc does: with its radius it leaves the lines as free as
    /// the sharp corner had them, and says so of a rounded outline with every size given.
    #[test]
    fn it_leaves_the_freedom_the_sharp_corner_had() {
        let mut sharp = Sketch::new();
        let l = sharp.add_line(Vec2::X * 40.0, Vec2::ZERO, None, None, None).unwrap();
        let end = sharp.curves[l].kind.ends().unwrap().1;
        sharp.add_line(Vec2::ZERO, Vec2::Y * 40.0, Some(end), None, None).unwrap();
        let (mut sk, round, ..) = rounded(90.0, 5.0);
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert!(rep.redundant.is_empty(), "{rep:?}");
        assert_eq!(rep.dof, solve(&mut sharp).dof);
        check(&sk, round, 5.0);
    }

    /// Editing the radius moves its ends along the lines, up and down, and nothing else.
    #[test]
    fn its_radius_dimension_sizes_it() {
        let (mut sk, round, lines, size) = rounded(90.0, 5.0);
        for radius in [8.0, 2.0, 15.0, 0.25] {
            // as the app sizes one: fitted in its corner first, then solved
            let old = sk.driving_values();
            set(&mut sk, &size, radius);
            assert!(sk.fit_rounds_to_radii(), "{radius}");
            check(&sk, round, radius);
            let rep = crate::solve_after_value_edit(&mut sk, &old);
            assert!(rep.ok(), "{radius}: {rep:?}");
            check(&sk, round, radius);
            for (l, far) in lines.into_iter().zip([Vec2::X * 40.0, Vec2::Y * 40.0]) {
                let (a, b) = sk.curves[l].kind.ends().unwrap();
                let reach = [a, b].into_iter().map(|p| sk.points[p].pos.dist(far)).fold(f64::INFINITY, f64::min);
                assert!(reach < 1e-6, "the far end of a line stays: {reach}");
            }
        }
    }

    /// A round whose lead-in would run past the far end of a line is refused, as an arc's is, where
    /// the line would run back over the curve; the largest that has room, 40 along each line, is not.
    /// The corner and the far ends are fixed: free, the lines only get longer.
    #[test]
    fn a_round_larger_than_its_lines_is_refused() {
        for reach in [LEAD_IN, reach_of(0.4)] {
            let (mut sk, round, lines, size) = rounded_by(90.0, 5.0, reach);
            let far = [sk.curves[lines[0]].kind.ends().unwrap().0, sk.curves[lines[1]].kind.ends().unwrap().1];
            for p in [far[0], far[1], sk.curves[round].kind.lead_in().unwrap().corner] {
                sk.points[p].fixed = true;
            }
            assert!(solve(&mut sk).ok());
            let largest = 40.0 / reach;
            let mut edit = |radius: f64| {
                let (old, stood) = (sk.driving_values(), sk.clone());
                set(&mut sk, &size, radius);
                sk.fit_rounds_to_radii();
                let report = crate::solve_after_value_edit(&mut sk, &old);
                if report.ok() {
                    check_by(&sk, round, radius, reach);
                } else {
                    sk = stood;
                }
                report
            };
            let report = edit(0.99 * largest);
            assert!(report.ok(), "{reach}: {report:?}");
            let report = edit(1.05 * largest);
            assert!(!report.ok() && !report.folded.is_empty(), "{reach}: {report:?}");
            assert!(edit(5.0).ok(), "{reach}: and it can still be made smaller");
        }
    }

    /// Turning a line changes the angle, and with it the curve's weights: they are always the
    /// corner's as it lies, so the round stays the exact one of its radius.
    #[test]
    fn it_follows_the_angle_of_its_corner() {
        let (mut sk, round, [first, second], _) = rounded(90.0, 3.0);
        sk.add_constraint(ConstraintKind::Horizontal { l: first }, None).unwrap();
        let angle = sk.add_constraint(ConstraintKind::Angle { a: second, b: first, value: std::f64::consts::FRAC_PI_2, flip: false }, None).unwrap();
        let first_solve = solve(&mut sk);
        assert!(first_solve.ok(), "{first_solve:?}");
        let weights = |sk: &Sketch| match &sk.curves[round].kind {
            CurveKind::Spline { nurbs: Some(n), .. } => n.weights.clone(),
            _ => Vec::new(),
        };
        let square = weights(&sk);
        for degrees in [70.0_f64, 100.0, 125.0, 60.0] {
            let old = sk.driving_values();
            set(&mut sk, &angle, degrees.to_radians());
            let rep = crate::solve_after_value_edit(&mut sk, &old);
            assert!(rep.ok(), "{degrees}: {rep:?}");
            check(&sk, round, 3.0);
            assert_ne!(weights(&sk), square, "{degrees}");
        }
    }

    /// Equal gives a second round the first one's radius, on a corner of another angle, and an
    /// arc's too. A driven radius reads it.
    #[test]
    fn equal_and_driven_radii_read_it() {
        let (mut sk, round, ..) = rounded(90.0, 5.0);
        let (more, ..) = rounded(60.0, 2.0);
        let shift = Vec2::new(100.0, 0.0);
        let first_point = sk.points.len();
        let first_curve = sk.curves.len();
        for p in &more.points {
            sk.add_point(p.pos + shift, None).unwrap();
        }
        for c in &more.curves {
            let mut kind = c.kind.clone();
            kind.map_points(&|i| i + first_point);
            sk.add_curve(kind, None).unwrap();
        }
        let second = first_curve + 2;
        let corner = sk.curves[second].kind.lead_in().unwrap().corner;
        for l in [first_curve, first_curve + 1] {
            sk.add_constraint(ConstraintKind::PointOnCurve { p: corner, c: l }, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Equal { a: round, b: second }, None).unwrap();
        let reads = sk.add_constraint(ConstraintKind::Radius { c: second, value: 2.0 }, None).unwrap();
        sk.constraints.iter_mut().find(|c| c.id == reads).unwrap().driven = true;
        let arc = sk.add_arc(Vec2::new(0.0, 100.0), Vec2::new(3.0, 100.0), Vec2::new(0.0, 103.0), [None; 3], None).unwrap();
        sk.add_constraint(ConstraintKind::Equal { a: round, b: arc }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        check(&sk, round, 5.0);
        check(&sk, second, 5.0);
        assert!((sk.radius(arc).unwrap() - 5.0).abs() < 1e-7);
        let read = sk.constraints.iter().find(|c| c.id == reads).unwrap();
        assert!((read.kind.value().unwrap() - 5.0).abs() < 1e-7);
    }

    /// Its helper points are its own until something measures to the corner: that shows the
    /// corner as a virtual sharp one, with its extension lines.
    #[test]
    fn its_corner_shows_once_something_measures_to_it() {
        let (mut sk, round, lines, _) = rounded(90.0, 5.0);
        let points = sk.curves[round].kind.lead_in().unwrap();
        let own = |sk: &Sketch| sk.lead_in_own_points().into_iter().collect::<Vec<_>>();
        let mut all = points.inner().to_vec();
        all.push(points.corner);
        all.sort_unstable();
        assert_eq!(own(&sk), all);
        // As a profile's segments it is smooth pieces, not the chords it is drawn with.
        let segs = sk.exact_segs(round).unwrap();
        assert_eq!(segs.len(), lead_in::PIECES);
        assert!(segs[0].start().dist(Vec2::new(9.55, 0.0)).min(segs[0].start().dist(Vec2::new(0.0, 9.55))) < 1e-9);
        let starts = sk.lead_in_starts();
        assert_eq!(starts.len(), 2);
        for (line, on) in lines.into_iter().zip([Vec2::X, Vec2::Y]) {
            assert!(starts[&(points.corner, line)].dist(on * 9.55) < 1e-9, "{starts:?}");
        }
        assert!(sk.virtual_corners().is_empty());
        let far = sk.curves[lines[0]].kind.ends().unwrap().0;
        sk.add_constraint(ConstraintKind::Distance { p: points.corner, q: far, value: 40.0 }, None).unwrap();
        assert_eq!(own(&sk).len(), 4);
        let corners = sk.virtual_corners();
        assert_eq!(corners.len(), 1);
        assert_eq!((corners[0].0, corners[0].1.len()), (points.corner, 2), "an extension from each line");
    }

    /// Without its radius dimension a drag of an end sizes it: the other end follows, as far
    /// from the corner.
    #[test]
    fn dragging_an_end_sizes_it() {
        let (mut sk, round, _, size) = rounded(90.0, 5.0);
        sk.constraints.retain(|c| c.id != size);
        assert!(solve(&mut sk).ok());
        let [a, _] = sk.curves[round].kind.lead_in().unwrap().ends();
        let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
        sk.points[a].pos = Vec2::X * 19.1;
        let hold = crate::Hold { points: vec![a], ..Default::default() };
        let rep = crate::solve_with(&mut sk, &hold, Some(&before), crate::Analysis::Full, None);
        assert!(rep.ok(), "{rep:?}");
        let radius = sk.lead_in_round(round).unwrap().1;
        check(&sk, round, radius);
        assert!(radius > 6.0, "it grew with the drag: {radius}");
    }

    /// Only a lead-in round reads as one, and only it takes a radius or a diameter among splines.
    #[test]
    fn no_other_spline_is_a_round() {
        let (mut sk, round, ..) = rounded(90.0, 5.0);
        let CurveKind::Spline { pts, control, degree, periodic, mut nurbs, handles } = sk.curves[round].kind.clone() else { panic!("not a spline") };
        nurbs.as_mut().unwrap().weights[3] *= 1.01;
        let other = sk.add_curve(CurveKind::Spline { pts, control, degree, periodic, nurbs, handles }, None).unwrap();
        assert_eq!(sk.curves[other].kind.lead_in(), None);
        assert_eq!(sk.lead_in_round(other), None);
        assert!(sk.add_constraint(ConstraintKind::Radius { c: other, value: 5.0 }, None).is_err());
        assert!(sk.add_constraint(ConstraintKind::Diameter { c: other, value: 5.0 }, None).is_err());
        // sides that run straight on have no corner to round
        let ends = [Vec2::X * 5.0, Vec2::X * -5.0].map(|p| sk.add_point(p, None).unwrap());
        let corner = sk.add_point(Vec2::ZERO, None).unwrap();
        assert!(sk.add_lead_in(corner, ends[0], ends[1], LEAD_IN).is_err());
    }

    /// A round takes another shape where it is: from an arc to a lead-in, a shorter one, a longer one
    /// and back, always of the radius it had. It stays the same curve with its dimension, the far
    /// ends of its lines stay, and the sketch has the freedom it had.
    #[test]
    fn a_placed_round_changes_shape_at_its_radius() {
        for degrees in [40.0_f64, 90.0, 130.0] {
            let (mut sk, round, lines, size) = rounded(degrees, 5.0);
            let id = sk.curves[round].id.clone();
            let (free, counts) = (solve(&mut sk).dof, (sk.points.len(), sk.constraints.len()));
            let far: Vec<Vec2> =
                [sk.curves[lines[0]].kind.ends().unwrap().0, sk.curves[lines[1]].kind.ends().unwrap().1].map(|p| sk.points[p].pos).into();
            let half = 0.5 * degrees.to_radians();
            let [short, long] = [0.3, 1.2].map(reach_of);
            for shape in [
                RoundShape::Arc,
                RoundShape::LeadIn { reach: short },
                RoundShape::LeadIn { reach: long },
                RoundShape::Arc,
                RoundShape::LeadIn { reach: LEAD_IN },
            ] {
                assert_eq!(sk.set_round_shape(round, shape), Ok(Vec::new()), "{degrees} {shape:?}");
                assert_eq!((sk.round_shape(round), &sk.curves[round].id), (Some(shape), &id));
                for solved in [false, true] {
                    if solved {
                        let rep = solve(&mut sk);
                        assert!(rep.ok() && rep.redundant.is_empty(), "{degrees} {shape:?}: {rep:?}");
                        assert_eq!(rep.dof, free, "{degrees} {shape:?}");
                    }
                    match shape {
                        RoundShape::LeadIn { reach } => check_by(&sk, round, 5.0, reach),
                        RoundShape::Arc => {
                            let CurveKind::Arc { c, a, b } = sk.curves[round].kind else { panic!("not an arc") };
                            let [c, a, b] = [c, a, b].map(|p| sk.points[p].pos);
                            assert!((sk.radius(round).unwrap() - 5.0).abs() < 1e-9 && c.dist(Vec2::from_angle(half) * (5.0 / half.det_sin())) < 1e-7);
                            // the short way round, anticlockwise: pi less the corner's angle
                            let sweep = (a - c).cross(b - c).det_atan2((a - c).dot(b - c));
                            assert!((sweep - (std::f64::consts::PI - 2.0 * half)).abs() < 1e-7, "{sweep}");
                        }
                    }
                }
                for (line, at) in lines.into_iter().zip(&far) {
                    let (a, b) = sk.curves[line].kind.ends().unwrap();
                    assert!([a, b].into_iter().any(|p| sk.points[p].pos.dist(*at) < 1e-7), "{degrees} {shape:?}: a far end moved");
                }
                assert!(sk.constraints.iter().any(|c| c.id == size));
            }
            // back where it began, nothing is left over
            assert_eq!((sk.points.len(), sk.constraints.len()), counts, "{degrees}");
        }
    }

    /// An arc of 5 that rounds a corner of `degrees`, and its mirror image, which only the symmetry
    /// of its points shapes: the sketch, the arc, its lines, the copies of the three curves (the
    /// round's is the second) and the copy of each point.
    fn mirrored_arc(degrees: f64) -> (Sketch, usize, [usize; 2], Vec<usize>, std::collections::BTreeMap<usize, usize>) {
        let (mut sk, round, lines, _) = rounded(degrees, 5.0);
        sk.set_round_shape(round, RoundShape::Arc).unwrap();
        let axis = sk.add_line(Vec2::new(-10.0, -30.0), Vec2::new(-10.0, 30.0), None, None, None).unwrap();
        let mirrored = |p: Vec2| Vec2::new(-20.0 - p.x, p.y);
        let mut image = std::collections::BTreeMap::new();
        for c in [lines[0], round, lines[1]] {
            for p in sk.curves[c].kind.point_ids() {
                if let std::collections::btree_map::Entry::Vacant(entry) = image.entry(p) {
                    let q = sk.add_point(mirrored(sk.points[p].pos), None).unwrap();
                    sk.add_constraint(ConstraintKind::Symmetric { p, q, l: axis }, None).unwrap();
                    entry.insert(q);
                }
            }
        }
        let mut copies = Vec::new();
        for c in [lines[0], round, lines[1]] {
            let kind = match sk.curves[c].kind {
                CurveKind::Line { a, b } => CurveKind::Line { a: image[&a], b: image[&b] },
                CurveKind::Arc { c, a, b } => CurveKind::Arc { c: image[&c], a: image[&b], b: image[&a] },
                _ => panic!("no such curve"),
            };
            copies.push(sk.add_curve(kind, None).unwrap());
        }
        (sk, round, lines, copies, image)
    }

    /// The mirror image of a round, which only the symmetry of its points shapes, changes with it,
    /// whichever is named, and the lines beside both stay where they are.
    #[test]
    fn a_mirrored_round_changes_with_its_source() {
        for degrees in [60.0_f64, 90.0] {
            let (mut sk, round, lines, copies, image) = mirrored_arc(degrees);
            let free = solve(&mut sk).dof;
            let counts = (sk.points.len(), sk.constraints.len());
            // the line ends that no round takes from
            let ends = [sk.curves[lines[0]].kind.ends().unwrap().0, sk.curves[lines[1]].kind.ends().unwrap().1];
            let ids = [ends[0], ends[1], image[&ends[0]], image[&ends[1]]].map(|p| sk.points[p].id.clone());
            let far = |sk: &Sketch| ids.clone().map(|id| sk.points.iter().find(|p| p.id == id).unwrap().pos);
            let before = far(&sk);
            let [short, usual] = [0.3, 1.0].map(reach_of);
            for (named, shape) in [
                (round, RoundShape::LeadIn { reach: usual }),
                (copies[1], RoundShape::LeadIn { reach: short }),
                (copies[1], RoundShape::Arc),
                (copies[1], RoundShape::LeadIn { reach: usual }),
                (round, RoundShape::Arc),
            ] {
                assert_eq!(sk.set_round_shape(named, shape), Ok(Vec::new()), "{degrees} {shape:?}");
                let rep = solve(&mut sk);
                assert!(rep.ok(), "{degrees} {shape:?}: {rep:?}");
                assert_eq!(rep.dof, free, "{degrees} {shape:?}");
                for curve in [round, copies[1]] {
                    assert_eq!(sk.round_shape(curve), Some(shape));
                    assert!((sk.round_radius(curve).unwrap() - 5.0).abs() < 1e-6, "{degrees} {shape:?}: {:?}", sk.round_radius(curve));
                }
                assert!(before.iter().zip(far(&sk)).all(|(a, b)| a.dist(b) < 1e-6), "{degrees} {shape:?}: the lines moved to {:?}", far(&sk));
            }
            assert_eq!((sk.points.len(), sk.constraints.len()), counts, "{degrees}: nothing is left over");
        }
    }

    /// What else uses the inner points of a mirror image stops the change or is named as gone, as at
    /// the round itself.
    #[test]
    fn a_mirrored_round_s_inner_points_go_only_unused() {
        let (mut sk, round, _, copies, _) = mirrored_arc(90.0);
        sk.set_round_shape(round, RoundShape::LeadIn { reach: LEAD_IN }).unwrap();
        for inner in sk.curves[copies[1]].kind.lead_in().unwrap().inner() {
            let id = sk.points[inner].id.clone();
            let mut used = sk.clone();
            let far = used.add_point(Vec2::new(-40.0, 30.0), None).unwrap();
            used.add_line_pts(inner, far, None).unwrap();
            let before = used.clone();
            assert_eq!(used.set_round_shape(round, RoundShape::Arc), Err(RoundRefusal::Shared(id.clone())));
            assert_eq!(used, before);

            let mut held = sk.clone();
            let far = held.add_point(Vec2::new(-40.0, 30.0), None).unwrap();
            let distance = held.add_constraint(ConstraintKind::Distance { p: inner, q: far, value: 20.0 }, None).unwrap();
            assert_eq!(held.set_round_shape(round, RoundShape::Arc), Ok(vec![distance]));

            let mut fixed = sk.clone();
            fixed.add_constraint(ConstraintKind::Fix { p: inner }, None).unwrap();
            let before = fixed.clone();
            assert_eq!(fixed.set_round_shape(round, RoundShape::LeadIn { reach: 1.3 }), Err(RoundRefusal::Held(id)));
            assert_eq!(fixed, before);
        }
    }

    /// A round's start and end stay the points they were drawn as, whichever way round its arc is
    /// stored, and so do those of its mirror image.
    #[test]
    fn a_round_that_changes_keeps_its_start_and_end() {
        let (mut sk, round, _, copies, _) = mirrored_arc(70.0);
        let named = |sk: &Sketch| {
            [round, copies[1]].map(|c| ["start", "end"].map(|role| sk.points[Sketch::curve_point(&sk.curves[c], role).unwrap()].id.clone()))
        };
        for turned in [false, true] {
            sk.curves[round].reversed = turned;
            let drawn = named(&sk);
            for shape in [RoundShape::LeadIn { reach: LEAD_IN }, RoundShape::Arc, RoundShape::LeadIn { reach: 1.3 }, RoundShape::Arc] {
                sk.set_round_shape(round, shape).unwrap();
                assert_eq!(named(&sk), drawn, "{turned} {shape:?}");
            }
        }
        // drawn as a lead-in round, from the +x side to the other: clockwise
        let (mut sk, round, ..) = rounded(70.0, 5.0);
        let start = |sk: &Sketch| sk.points[Sketch::curve_point(&sk.curves[round], "start").unwrap()].id.clone();
        let drawn = start(&sk);
        sk.set_round_shape(round, RoundShape::Arc).unwrap();
        assert!(sk.curves[round].reversed && start(&sk) == drawn);
    }

    /// Where the new shape has no room, or something holds what it would move or take away, the
    /// round is left as it was and the refusal says what.
    #[test]
    fn a_round_that_cannot_change_says_why() {
        // 40 long lines: at 25 the usual lead-in would start 47.75 out, a short one 31.83
        let (mut sk, round, lines, _) = rounded_by(90.0, 25.0, reach_of(0.3));
        let before = sk.clone();
        let refused = sk.set_round_shape(round, RoundShape::LeadIn { reach: LEAD_IN });
        let Err(RoundRefusal::NoRoom { needs, room }) = refused else { panic!("{refused:?}") };
        assert!((needs - 47.75).abs() < 1e-9 && (room - 40.0).abs() < 1e-9, "{needs} of {room}");
        assert_eq!(sk, before);
        assert_eq!(sk.set_round_shape(lines[0], RoundShape::Arc), Err(RoundRefusal::NoCorner));
        assert_eq!(sk.set_round_shape(99, RoundShape::Arc), Err(RoundRefusal::NoCorner));
        // an end that is fixed
        let [a, _] = sk.curves[round].kind.lead_in().unwrap().ends();
        sk.points[a].fixed = true;
        assert_eq!(sk.set_round_shape(round, RoundShape::Arc), Err(RoundRefusal::Held(sk.points[a].id.clone())));
        sk.points[a].fixed = false;
        // an inner point that is, which another lead-in would move
        for inner in sk.curves[round].kind.lead_in().unwrap().inner() {
            let mut sk = sk.clone();
            sk.add_constraint(ConstraintKind::Fix { p: inner }, None).unwrap();
            let before = sk.clone();
            assert_eq!(sk.set_round_shape(round, RoundShape::LeadIn { reach: 1.2 }), Err(RoundRefusal::Held(sk.points[inner].id.clone())));
            assert_eq!(sk, before);
        }
        // an arc whose centre a dimension holds
        sk.set_round_shape(round, RoundShape::Arc).unwrap();
        let CurveKind::Arc { c, .. } = sk.curves[round].kind else { panic!("not an arc") };
        let far = sk.curves[lines[0]].kind.ends().unwrap().0;
        let held = sk.add_constraint(ConstraintKind::Distance { p: c, q: far, value: 30.0 }, None).unwrap();
        let before = sk.clone();
        assert_eq!(sk.set_round_shape(round, RoundShape::LeadIn { reach: 1.2 }), Err(RoundRefusal::Constraint(held)));
        assert_eq!(sk, before);
    }

    /// A diameter sizes it as a radius of half that does.
    #[test]
    fn its_diameter_dimension_sizes_it() {
        let (mut sk, round, _, size) = rounded(75.0, 5.0);
        let free = solve(&mut sk).dof;
        sk.constraints.retain(|c| c.id != size);
        let size = sk.add_constraint(ConstraintKind::Diameter { c: round, value: 10.0 }, None).unwrap();
        for diameter in [10.0, 13.0, 4.0] {
            let old = sk.driving_values();
            set(&mut sk, &size, diameter);
            assert_eq!(sk.fit_rounds_to_radii(), diameter != 10.0, "{diameter}: it is 10 across already");
            let rep = crate::solve_after_value_edit(&mut sk, &old);
            assert!(rep.ok() && rep.redundant.is_empty() && rep.dof == free, "{diameter}: {rep:?}");
            check(&sk, round, 0.5 * diameter);
        }
    }

    /// An inner point that another curve uses keeps the round a lead-in: removed, it would take that
    /// curve along. The refusal names the point and nothing goes.
    #[test]
    fn a_round_whose_inner_point_a_line_uses_stays() {
        let (sk, round, ..) = rounded(90.0, 5.0);
        for inner in sk.curves[round].kind.lead_in().unwrap().inner() {
            let mut sk = sk.clone();
            let far = sk.add_point(Vec2::new(30.0, 30.0), None).unwrap();
            sk.add_line_pts(inner, far, None).unwrap();
            let before = sk.clone();
            assert_eq!(sk.set_round_shape(round, RoundShape::Arc), Err(RoundRefusal::Shared(sk.points[inner].id.clone())));
            assert_eq!(sk, before);
        }
    }

    /// Where it leaves a line its curvature is none, exactly: a Smooth constraint there asks nothing
    /// more of a round that cannot move.
    #[test]
    fn it_leaves_its_lines_without_curvature() {
        for (degrees, radius) in [(90.0, 1.0), (60.0, 0.5), (130.0, 5.0)] {
            let (mut sk, round, lines, _) = rounded(degrees, radius);
            for line in lines {
                sk.add_constraint(ConstraintKind::Smooth { a: round, b: line }, None).unwrap();
            }
            sk.points.iter_mut().for_each(|p| p.fixed = true);
            let rep = solve(&mut sk);
            assert!(rep.ok() && rep.max_residual < 1e-9, "{degrees}: {rep:?}");
        }
    }

    /// A point at a share of its length lies there: halfway is where it touches the arc of its radius,
    /// and stays that when the radius changes.
    #[test]
    fn it_is_divided_by_its_length() {
        for degrees in [60.0_f64, 90.0, 120.0] {
            let (mut sk, round, lines, size) = rounded(degrees, 5.0);
            let half = 0.5 * degrees.to_radians();
            let halfway = |radius: f64| Vec2::from_angle(half) * (radius / half.det_sin() - radius);
            let at = crate::point_along(&sk, round, 0.5).expect("it has a length");
            assert!(at.dist(halfway(5.0)) < 1e-7, "{degrees}: {at:?}");
            let p = sk.add_point(at, None).unwrap();
            sk.add_constraint(ConstraintKind::PointAlong { p, c: round, at: 0.5 }, None).unwrap();
            let far = [sk.curves[lines[0]].kind.ends().unwrap().0, sk.curves[lines[1]].kind.ends().unwrap().1];
            let corner = sk.curves[round].kind.lead_in().unwrap().corner;
            for held in far.into_iter().chain([corner]) {
                sk.points[held].fixed = true;
            }
            let old = sk.driving_values();
            set(&mut sk, &size, 8.0);
            assert!(sk.fit_rounds_to_radii());
            let rep = crate::solve_after_value_edit(&mut sk, &old);
            assert!(rep.ok(), "{degrees}: {rep:?}");
            check(&sk, round, 8.0);
            assert!(sk.points[p].pos.dist(halfway(8.0)) < 1e-6, "{degrees}: {:?}", sk.points[p].pos);
        }
    }

    /// A line held to touch it touches the round that the solve leaves, also when that changes the
    /// angle of its corner and with it its weights.
    #[test]
    fn a_line_touching_it_follows_its_corner_s_angle() {
        let (mut sk, round, lines, _) = rounded(90.0, 10.0);
        let middle = crate::point_along(&sk, round, 0.3).unwrap();
        // about as it runs there; one end is fixed, so the line turns about that until it touches
        let touching = sk.add_line(middle + Vec2::new(-14.0, 12.0), middle + Vec2::new(14.0, -20.0), None, None, None).unwrap();
        let (pivot, _) = sk.curves[touching].kind.ends().unwrap();
        sk.points[pivot].fixed = true;
        for p in [sk.curves[lines[0]].kind.ends().unwrap().0, sk.curves[round].kind.lead_in().unwrap().corner] {
            sk.points[p].fixed = true;
        }
        sk.add_constraint(ConstraintKind::Tangent { a: touching, b: round }, None).unwrap();
        let far = sk.curves[lines[1]].kind.ends().unwrap().1;
        for degrees in [90.0_f64, 80.0, 70.0, 100.0] {
            // the other line turned about the corner, held there
            sk.points[far].pos = Vec2::from_angle(degrees.to_radians()) * 40.0;
            sk.points[far].fixed = true;
            let rep = solve(&mut sk);
            assert!(rep.ok(), "{degrees}: {rep:?}");
            check(&sk, round, 10.0);
            let CurveKind::Spline { pts, nurbs: Some(nurbs), .. } = &sk.curves[round].kind else { panic!("not a spline") };
            let pts: Vec<Vec2> = pts.iter().map(|p| sk.points[*p].pos).collect();
            let (a, b) = sk.curves[touching].kind.ends().unwrap();
            let (a, b) = (sk.points[a].pos, sk.points[b].pos);
            let across = (b - a).perp().normalized().unwrap();
            let off: Vec<f64> = (0..=40_000).map(|i| (nurbs.point(&pts, 6, f64::from(i) / 40_000.0).unwrap() - a).dot(across)).collect();
            let (low, high) = off.iter().fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
            // the whole curve on one side of the line, and at it: samples 0.001 apart miss where it
            // touches by under 1e-7
            assert!(low.abs().min(high.abs()) < 1e-6, "{degrees}: from {low:e} to {high:e}");
        }
    }

    /// Its radius dimension is drawn over the round anticlockwise, whichever way it runs, so text
    /// within it needs no arc drawn on to it; and as a diameter where it is one.
    #[test]
    fn its_dimension_lies_over_the_round() {
        for degrees in [90.0_f64, 50.0, 130.0] {
            for backwards in [false, true] {
                let (mut sk, round, ..) = rounded(degrees, 5.0);
                if backwards {
                    sk.reverse_spline(round).unwrap();
                }
                for diameter in [false, true] {
                    let kind =
                        if diameter { ConstraintKind::Diameter { c: round, value: 10.0 } } else { ConstraintKind::Radius { c: round, value: 5.0 } };
                    let Some(crate::dims::DimFrame::Radial { center, diameter: drawn, arc: Some((start, sweep)), .. }) =
                        crate::dims::dim_frame(&sk, &kind)
                    else {
                        panic!("{degrees}: no frame")
                    };
                    assert_eq!(drawn, diameter);
                    let wide = std::f64::consts::PI - degrees.to_radians();
                    assert!((sweep - wide).abs() < 1e-9, "{degrees} {backwards}: {sweep} for {wide}");
                    let middle = Vec2::from_angle(start + 0.5 * sweep);
                    let toward = (Vec2::ZERO - center).normalized().unwrap();
                    assert!(middle.dist(toward) < 1e-9, "{degrees} {backwards}: {middle:?} for {toward:?}");
                }
            }
        }
    }

    /// A lead-in of any length solves, is sized by its radius and keeps its length through both.
    #[test]
    fn a_round_of_any_lead_in_solves_and_keeps_it() {
        for reach in [0.2, 0.5, 2.0].map(reach_of) {
            let (mut sk, round, _, size) = rounded_by(75.0, 4.0, reach);
            let rep = solve(&mut sk);
            assert!(rep.ok() && rep.redundant.is_empty(), "{reach}: {rep:?}");
            check_by(&sk, round, 4.0, reach);
            for radius in [6.0, 1.5] {
                let old = sk.driving_values();
                set(&mut sk, &size, radius);
                sk.fit_rounds_to_radii();
                let rep = crate::solve_after_value_edit(&mut sk, &old);
                assert!(rep.ok(), "{reach} {radius}: {rep:?}");
                check_by(&sk, round, radius, reach);
            }
        }
    }
}
