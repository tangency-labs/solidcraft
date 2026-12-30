//! A lead-in from a straight side into an arc: a control point spline that leaves the side and runs
//! into the circle without a jump in curvature at either end ([`cad_geom::circle_lead_in`]). It is
//! half of the lead-in round a curvature-continuous fillet is, and the end of a
//! curvature-continuous slot has one on both sides of its arc.
//!
//! It is saved as an ordinary spline of degree 6, whose weights say what it is. The solver holds its
//! inner points in shape between its two ends, so it adds no freedom of its own; the side and the
//! arc are held to it by ordinary constraints, `Tangent` and `Smooth`.

use cad_geom::circle_lead_in::{self, CircleLeadIn};
use cad_geom::profile::Seg2Geom;
use cad_values::{Seg2, Vec2};

use crate::model::{Result, SketchError};
use crate::{CurveKind, Nurbs, Sketch};

/// The points of a lead-in into an arc, by their places in the sketch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleLeadInPoints {
    /// From the side to the arc: its start on the side, its inner points, and its end on the arc.
    pub points: [usize; 7],
    /// Its shape.
    pub shape: CircleLeadIn,
    /// Whether the spline runs the other way, from the arc to the side (`sketch.spline.reverse`).
    pub backwards: bool,
}

impl CircleLeadInPoints {
    /// Its start on the side and its end on the arc.
    pub fn ends(&self) -> [usize; 2] {
        let [start, .., end] = self.points;
        [start, end]
    }

    /// Its points but the two ends.
    pub fn inner(&self) -> [usize; 5] {
        let [_, inner @ .., _] = self.points;
        inner
    }

    /// Whether it turns anticlockwise with its points where `at` has them.
    pub(crate) fn turns_left(&self, at: &dyn Fn(usize) -> Vec2) -> bool {
        circle_lead_in::turns_left(self.points.map(at))
    }

    /// The centre and radius of the circle it runs into, with its points where `at` has them.
    pub(crate) fn circle(&self, at: &dyn Fn(usize) -> Vec2) -> (Vec2, f64) {
        let [start, end] = self.ends().map(at);
        self.shape.circle(start, end, self.turns_left(at))
    }

    /// It as a profile's segments in the spline's own direction, with its points where `at` has them.
    pub(crate) fn segs(&self, at: &dyn Fn(usize) -> Vec2) -> Option<Vec<Seg2>> {
        let [start, end] = self.ends().map(at);
        let pieces = self.shape.pieces(start, end, self.turns_left(at))?;
        Some(if self.backwards { pieces.iter().rev().map(Seg2::reversed).collect() } else { pieces.to_vec() })
    }
}

impl CurveKind {
    /// The points of this curve as a lead-in into an arc; `None` for every other curve.
    pub fn circle_lead_in(&self) -> Option<CircleLeadInPoints> {
        let CurveKind::Spline { pts, control: true, degree: cad_geom::lead_in::DEGREE, periodic: false, nurbs: Some(nurbs), .. } = self else {
            return None;
        };
        let mut points = <[usize; 7]>::try_from(pts.as_slice()).ok()?;
        if let Some(shape) = circle_lead_in::of_weights(&nurbs.weights) {
            return Some(CircleLeadInPoints { points, shape, backwards: false });
        }
        let turned: Vec<f64> = nurbs.weights.iter().rev().copied().collect();
        let shape = circle_lead_in::of_weights(&turned)?;
        points.reverse();
        Some(CircleLeadInPoints { points, shape, backwards: true })
    }
}

impl Sketch {
    /// Add the lead-in of `shape` from point `start` on a side to point `end` on an arc, turning
    /// anticlockwise if `left`. The caller holds it to the side and the arc.
    pub fn add_circle_lead_in(&mut self, start: usize, end: usize, left: bool, shape: &CircleLeadIn) -> Result<usize> {
        let at = |i: usize| self.point(i).ok_or_else(|| SketchError::Unknown(format!("point #{i}")));
        let inner = shape.inner(at(start)?, at(end)?, left);
        let mut pts = vec![start];
        for p in inner {
            pts.push(self.add_point(p, None)?);
        }
        pts.push(end);
        let ends = pts.len();
        let nurbs = Nurbs { knots: [0.0, 1.0].into_iter().flat_map(|k| std::iter::repeat_n(k, ends)).collect(), weights: shape.weights().to_vec() };
        let kind =
            CurveKind::Spline { pts, control: true, degree: cad_geom::lead_in::DEGREE, periodic: false, nurbs: Some(nurbs), handles: Vec::new() };
        self.add_curve(kind, None)
    }

    /// Gives the lead-in into an arc `ci`, whose ends lie where they are to be, the shape `shape`,
    /// turning anticlockwise if `left`: its inner points and its weights.
    pub(crate) fn set_circle_lead_in(&mut self, ci: usize, left: bool, shape: &CircleLeadIn) -> Result<()> {
        let points = self.curves.get(ci).and_then(|c| c.kind.circle_lead_in()).ok_or_else(|| SketchError::Unknown(format!("lead-in #{ci}")))?;
        let at = |i: usize| self.point(i).ok_or_else(|| SketchError::Unknown(format!("point #{i}")));
        let [start, end] = points.ends();
        for (p, to) in points.inner().into_iter().zip(shape.inner(at(start)?, at(end)?, left)) {
            if let Some(point) = self.points.get_mut(p) {
                point.pos = to;
            }
        }
        if let Some(CurveKind::Spline { nurbs: Some(nurbs), .. }) = self.curves.get_mut(ci).map(|c| &mut c.kind) {
            nurbs.weights = shape.weights().to_vec();
            if points.backwards {
                nurbs.weights.reverse();
            }
        }
        Ok(())
    }

    /// The lead-ins that run into arc `arc` at its two ends, by their places among the curves.
    pub fn lead_ins_into(&self, arc: usize) -> Vec<usize> {
        let Some(CurveKind::Arc { a, b, .. }) = self.curves.get(arc).map(|c| &c.kind) else { return Vec::new() };
        let into = |kind: &CurveKind| kind.circle_lead_in().is_some_and(|l| l.ends().last().is_some_and(|end| end == a || end == b));
        self.curves.iter().enumerate().filter(|(_, c)| into(&c.kind)).map(|(i, _)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConstraintKind, solve};
    use cad_geom::lead_in::reach_of;
    use solidcraft_geom::prelude::*;

    /// A slot lying along x from circle centre to circle centre, `half` its half width: the sketch,
    /// its two sides, its two arcs and its four lead-ins.
    fn slot(length: f64, half: f64, lead_in: f64) -> (Sketch, [usize; 2], [usize; 2], Vec<usize>) {
        let shape = CircleLeadIn::new(reach_of(lead_in)).unwrap();
        let mut sk = Sketch::new();
        let place =
            |sk: &mut Sketch, x: f64, out: f64| shape.slot_end(Vec2::new(x, 0.0), Vec2::new(out * half, 0.0)).map(|p| sk.add_point(p, None).unwrap());
        let (right, left) = (place(&mut sk, length, 1.0), place(&mut sk, 0.0, -1.0));
        let below = sk.add_line_pts(left[3], right[0], None).unwrap();
        let above = sk.add_line_pts(right[3], left[0], None).unwrap();
        let (mut arcs, mut leads) = (Vec::new(), Vec::new());
        for (x, [p, q, s, t], from, to) in [(length, right, below, above), (0.0, left, above, below)] {
            let ends = [q, s].map(|i| sk.points[i].pos);
            let arc = sk.add_arc(Vec2::new(x, 0.0), ends[0], ends[1], [None, Some(q), Some(s)], None).unwrap();
            // the first lead-in turns anticlockwise into the arc, the other clockwise from its far end
            for (start, end, left, side) in [(p, q, true, from), (t, s, false, to)] {
                let lead = sk.add_circle_lead_in(start, end, left, &shape).unwrap();
                sk.add_constraint(ConstraintKind::Tangent { a: side, b: lead }, None).unwrap();
                sk.add_constraint(ConstraintKind::Smooth { a: lead, b: arc }, None).unwrap();
                leads.push(lead);
            }
            arcs.push(arc);
        }
        sk.add_constraint(ConstraintKind::Equal { a: arcs[0], b: arcs[1] }, None).unwrap();
        (sk, [below, above], [arcs[0], arcs[1]], leads)
    }

    fn line(sk: &Sketch, l: usize) -> (Vec2, Vec2) {
        let (a, b) = sk.curves[l].kind.ends().unwrap();
        (sk.points[a].pos, sk.points[b].pos)
    }

    fn centre(sk: &Sketch, arc: usize) -> Vec2 {
        let CurveKind::Arc { c, .. } = sk.curves[arc].kind else { panic!("not an arc") };
        sk.points[c].pos
    }

    /// The slot is one: both sides `half` from both circle centres, along the line between those,
    /// the circles of the size the shape gives, and every joint in line and of one curvature.
    fn check(sk: &Sketch, sides: [usize; 2], arcs: [usize; 2], leads: &[usize], half: f64) {
        let centres = arcs.map(|a| centre(sk, a));
        let along = (centres[0] - centres[1]).normalized().unwrap();
        for side in sides {
            let (a, b) = line(sk, side);
            assert!(along.cross((b - a).normalized().unwrap()).abs() < 1e-8, "the sides run along the slot");
            for c in centres {
                assert!(((a - c).cross(along).abs() - half).abs() < 1e-7, "{} from the middle, not {half}", (a - c).cross(along).abs());
            }
        }
        for lead in leads {
            let l = sk.curves[*lead].kind.circle_lead_in().expect("still a lead-in");
            let at = |i: usize| sk.points[i].pos;
            let (c, r) = l.circle(&at);
            assert!((r - l.shape.radius() * half).abs() < 1e-7, "{r}");
            let arc = arcs.into_iter().find(|a| centre(sk, *a).dist(c) < 1e-6).expect("it runs into one of the arcs");
            assert!((sk.radius(arc).unwrap() - r).abs() < 1e-7, "one radius");
            let rows = l.shape.rows(l.points.map(at), l.turns_left(&at));
            assert!(rows.iter().all(|r| r.abs() < 1e-7), "out of shape: {rows:?}");
        }
    }

    /// The slot has the freedom one with plain ends has, two for its place and one each for its
    /// turn, its length and its width, with no constraint to spare; and it keeps its shape when its
    /// width, its length and its direction are set.
    #[test]
    fn a_slot_keeps_its_ends_when_it_is_sized() {
        for lead_in in [0.2, 0.5, 1.0, 1.5] {
            let (mut sk, sides, arcs, leads) = slot(60.0, 8.0, lead_in);
            let report = solve(&mut sk);
            assert!(report.ok(), "{lead_in}: {report:?}");
            assert_eq!(report.dof, 5, "{lead_in}");
            check(&sk, sides, arcs, &leads, 8.0);
            let (p, _) = line(&sk, sides[0]);
            let start = sk.points.iter().position(|q| q.pos == p).unwrap();
            sk.add_constraint(ConstraintKind::PointLineDistance { p: start, l: sides[1], value: 11.0 }, None).unwrap();
            let [c1, c0] = arcs.map(|a| if let CurveKind::Arc { c, .. } = sk.curves[a].kind { c } else { 0 });
            sk.add_constraint(ConstraintKind::Distance { p: c0, q: c1, value: 45.0 }, None).unwrap();
            let report = solve(&mut sk);
            assert!(report.ok(), "{lead_in}: {report:?}");
            assert_eq!(report.dof, 3, "{lead_in}");
            check(&sk, sides, arcs, &leads, 5.5);
            assert!((centre(&sk, arcs[0]).dist(centre(&sk, arcs[1])) - 45.0).abs() < 1e-7);
        }
    }

    /// Its sides keep running on out of its lead-ins: a slot made too short or too wide for them is
    /// refused, where they would run back over each other, and stays as it was; one just long enough
    /// is not. With this width the two lead-ins of a side start `2 · back · half` apart at least.
    #[test]
    fn a_slot_too_short_for_its_lead_ins_is_refused() {
        for lead_in in [0.3, 1.0] {
            let (mut sk, sides, arcs, leads) = slot(60.0, 8.0, lead_in);
            let [c1, c0] = arcs.map(|a| if let CurveKind::Arc { c, .. } = sk.curves[a].kind { c } else { 0 });
            let (p, _) = line(&sk, sides[0]);
            let start = sk.points.iter().position(|q| q.pos == p).unwrap();
            let width = sk.add_constraint(ConstraintKind::PointLineDistance { p: start, l: sides[1], value: 16.0 }, None).unwrap();
            let long = sk.add_constraint(ConstraintKind::Distance { p: c0, q: c1, value: 60.0 }, None).unwrap();
            assert!(solve(&mut sk).ok());
            let shortest = 2.0 * CircleLeadIn::new(reach_of(lead_in)).unwrap().back() * 8.0;
            let set = |sk: &mut Sketch, id: &str, to: f64| sk.constraints.iter_mut().find(|c| c.id == id).unwrap().kind.set_value(to);
            set(&mut sk, &long, shortest + 0.1);
            let report = solve(&mut sk);
            assert!(report.ok(), "{lead_in}: {report:?}");
            check(&sk, sides, arcs, &leads, 8.0);
            let stood: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
            for (id, too_far, back) in [(&long, shortest - 0.1, shortest + 0.1), (&width, 17.0, 16.0)] {
                set(&mut sk, id, too_far);
                let report = solve(&mut sk);
                assert!(!report.ok() && !report.folded.is_empty(), "{lead_in}: {report:?}");
                assert!(sk.points.iter().map(|p| p.pos).eq(stood.iter().copied()), "{lead_in}: it stays as it was");
                set(&mut sk, id, back);
            }
        }
    }

    /// Reversed, a lead-in is the same curve run the other way: a lead-in still, whose slot is one, is
    /// solved and takes other ends. Its pieces run as it does.
    #[test]
    fn a_reversed_lead_in_is_still_one() {
        let (mut sk, sides, arcs, leads) = slot(60.0, 8.0, 1.0);
        let free = solve(&mut sk).dof;
        let before = sk.curves[leads[0]].kind.circle_lead_in().unwrap();
        let middle = |sk: &Sketch| crate::point_along(sk, leads[0], 0.5).unwrap();
        let halfway = middle(&sk);
        sk.reverse_spline(leads[0]).unwrap();
        let turned = sk.curves[leads[0]].kind.circle_lead_in().expect("still a lead-in");
        assert_eq!(turned, CircleLeadInPoints { backwards: true, ..before });
        let segs = sk.exact_segs(leads[0]).unwrap();
        let [side, on] = before.ends().map(|i| sk.points[i].pos);
        assert_eq!((segs[0].start(), segs[segs.len() - 1].end()), (on, side));
        assert!(middle(&sk).dist(halfway) < 1e-9);
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.redundant.is_empty() && rep.dof == free, "{rep:?}");
        check(&sk, sides, arcs, &leads, 8.0);
        assert_eq!(sk.slot_of(leads[0]).map(|slot| slot.lead_ins().count()), Some(4));
        let shape = crate::RoundShape::LeadIn { reach: reach_of(0.5) };
        assert_eq!(sk.set_slot_shape(leads[0], shape), Ok(Vec::new()));
        assert!(sk.curves[leads[0]].kind.circle_lead_in().is_some_and(|l| l.backwards));
        assert!(solve(&mut sk).ok());
        check(&sk, sides, arcs, &leads, 8.0);
        sk.reverse_spline(leads[0]).unwrap();
        assert!(sk.curves[leads[0]].kind.circle_lead_in().is_some_and(|l| !l.backwards));
    }

    /// Its inner points are nothing to show or pick, its pieces run from end to end, and saved and
    /// read back it is the same lead-in.
    #[test]
    fn a_lead_in_is_known_by_its_weights() {
        let (sk, sides, arcs, leads) = slot(60.0, 8.0, 1.0);
        let own = sk.lead_in_own_points();
        assert_eq!(own.len(), 4 * 5);
        for lead in &leads {
            let l = sk.curves[*lead].kind.circle_lead_in().unwrap();
            assert!(l.inner().iter().all(|p| own.contains(p)) && l.ends().iter().all(|p| !own.contains(p)));
            assert!(sk.curves[*lead].kind.lead_in().is_none());
            let segs = sk.exact_segs(*lead).unwrap();
            assert_eq!(segs.len(), circle_lead_in::PIECES);
            let [a, b] = l.ends().map(|i| sk.points[i].pos);
            assert_eq!((segs[0].start(), segs[segs.len() - 1].end()), (a, b));
        }
        for arc in arcs {
            assert_eq!(sk.lead_ins_into(arc).len(), 2);
        }
        assert!(sk.lead_ins_into(sides[0]).is_empty());
        let text = serde_json::to_string(&sk).unwrap();
        let back: Sketch = serde_json::from_str(&text).unwrap();
        for lead in leads {
            assert_eq!(back.curves[lead].kind.circle_lead_in(), sk.curves[lead].kind.circle_lead_in());
        }
    }
}
