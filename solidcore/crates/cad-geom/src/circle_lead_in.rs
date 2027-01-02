//! The lead-in from a straight side into a circle, curvature-continuous at both its ends: what
//! rounds the end of a slot whose circle meets both its sides without a jump in curvature.
//!
//! It is the first half of the lead-in round of a square corner ([`crate::lead_in`]), from its
//! start on the side to its middle. The round is the same from either side, so in its middle, where
//! it has turned 45 degrees, its curvature neither climbs nor falls: a circle of the curvature it
//! has there takes over with the curvature's slope running on as well. A half turn between two
//! parallel sides is then one lead-in, a quarter of that circle, and the lead-in's mirror image.
//!
//! With the round's radius for a unit and `k` its curvature in the middle, the middle lies
//! `1 - 1/√2` from the side and the circle's centre `1/(k √2)` further, so
//! `d = 1 - 1/√2 + 1/(k √2)` is the centre's distance from the side. Over that distance the circle's
//! radius is `1 / (k d)`, a little under 1, and the lead-in starts `reach / d - 1` behind the centre.
//!
//! Its shape is one and the same but for its place, its size and which way it turns, so its two ends
//! give all of it.

use core::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};

use cad_values::{Seg2, Vec2};

use crate::lead_in::{self, LeadIn};
use crate::sketch::line_direction;
use crate::vec_geom::Vec2Geom;

/// How many polynomial pieces [`CircleLeadIn::pieces`] cuts it in.
pub const PIECES: usize = lead_in::PIECES / 2;

/// How many control points it has.
const POINTS: usize = lead_in::DEGREE as usize + 1;

/// How far weights may be from a lead-in's of the same first one, over it: they are read back from a
/// file as they were written, to a few units in the last place.
const WEIGHTS_WITHIN: f64 = 1e-12;

/// The lead-in into a circle of some reach, but for its place, its size and which way it turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleLeadIn {
    /// How many times as far out as the circular round the lead-in round it is half of starts.
    reach: f64,
    /// The control points' weights, all of them times the reach, which the first one then is.
    weights: [f64; POINTS],
    /// The control points where the circle's centre is the origin and the side the line `y = 1` run
    /// along toward +x, so that it turns clockwise.
    points: [Vec2; POINTS],
    /// The circle's radius there.
    radius: f64,
}

impl CircleLeadIn {
    /// The one of `reach`; `None` for a reach a round cannot have.
    #[must_use]
    pub fn new(reach: f64) -> Option<Self> {
        // the round of radius 1 at the corner of the lines y = 0 and x = 0, coming in along the first
        let round = LeadIn::opening(FRAC_PI_4, reach)?;
        let (corner, a) = (Vec2::ZERO, Vec2::new(-round.start(1.0), 0.0));
        let b = Vec2::new(0.0, a.x);
        let ([a1, a2], [b1, b2]) = (round.inner(corner, a), round.inner(corner, b));
        let (mut level, whole) = ([a, a1, a2, corner, b2, b1, b], round.weights());
        let mut weights = whole;
        for (p, w) in level.iter_mut().zip(whole) {
            *p = *p * w;
        }
        // de Casteljau at the middle: the first point of each level is one of the half's
        let half: [(Vec2, f64); POINTS] = core::array::from_fn(|_| {
            let first = (at(&level, 0), weights.first().copied().unwrap_or(1.0));
            let (p, w) = (level, weights);
            for (q, next) in level.iter_mut().zip(p.iter().skip(1)) {
                *q = (*q + *next) * 0.5;
            }
            for (q, next) in weights.iter_mut().zip(w.iter().skip(1)) {
                *q = 0.5 * (*q + *next);
            }
            first
        });
        let weights = half.map(|(_, w)| w);
        let places = half.map(|(p, w)| p * (1.0 / w));
        let [.., p4, p5, p6] = places;
        let [.., w4, w5, w6] = weights;
        // the curvature where a rational Bézier of degree 6 ends
        let last = p6 - p5;
        let k = 5.0 / 6.0 * w4 * w6 / (w5 * w5) * last.cross(p4 - p5).abs()
            / (last.len() * last.len() * last.len());
        let d = 1.0 - FRAC_1_SQRT_2 + FRAC_1_SQRT_2 / k;
        let centre = Vec2::new(-d, -d);
        (k > 0.0 && k.is_finite()).then(|| Self {
            reach,
            weights,
            points: places.map(|p| (p - centre) * (1.0 / d)),
            radius: 1.0 / (k * d),
        })
    }

    /// The reach it has.
    #[must_use]
    pub fn reach(&self) -> f64 {
        self.reach
    }

    /// The control points' weights, in order from the side to the circle.
    #[must_use]
    pub fn weights(&self) -> [f64; POINTS] {
        self.weights
    }

    /// The circle's radius, over the distance from its centre to the side.
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// How far behind the circle's centre it leaves the side, over the distance from that centre to
    /// the side.
    #[must_use]
    pub fn back(&self) -> f64 {
        -at(&self.points, 0).x
    }

    /// The joints of the round end a slot has with it on both sides, about the circle's `centre`:
    /// `out` leads from there along the slot to as far as its sides are apart from the middle. In
    /// order round the end, anticlockwise: where the first side ends, where the circle starts, where
    /// it ends and where the other side starts.
    #[must_use]
    pub fn slot_end(&self, centre: Vec2, out: Vec2) -> [Vec2; 4] {
        let [first, .., last] = self.points;
        let across = out.perp();
        let left = |p: Vec2| centre + out * p.x + across * p.y;
        let right = |p: Vec2| centre + out * p.x - across * p.y;
        [right(first), right(last), left(last), left(first)]
    }

    /// How far apart the `centres` of a slot's round ends are, and how far they have to be at least
    /// for its sides, `half` from its middle, to keep a length between the lead-ins.
    #[must_use]
    pub fn slot_room(&self, [from, to]: [Vec2; 2], half: f64) -> SlotRoom {
        SlotRoom {
            apart: from.dist(to),
            needs: 2.0 * self.back() * half,
        }
    }

    /// The centres of the round ends of a slot that is from `ends` to `ends` long as a whole, its
    /// sides `half` from its middle; `None` where the arcs alone are as long as that.
    #[must_use]
    pub fn overall_centres(&self, [from, to]: [Vec2; 2], half: f64) -> Option<[Vec2; 2]> {
        let inset = self.radius * half;
        let along = line_direction(from, to)? * inset;
        (from.dist(to) > 2.0 * inset).then_some([from + along, to - along])
    }

    /// Where `p` of its own frame is for the lead-in from `start` on the side to `end` on the circle,
    /// turning anticlockwise if `left`.
    fn place(&self, p: Vec2, start: Vec2, end: Vec2, left: bool) -> Vec2 {
        let [first, .., last] = self.points;
        let (own, along) = (last - first, end - start);
        let (off, size) = (p - first, own.dot(own));
        let (share, aside) = (off.dot(own) / size, own.cross(off) / size);
        start + along * share + along.perp() * if left { -aside } else { aside }
    }

    /// Its control points between `start` and `end`, in order.
    #[must_use]
    pub fn inner(&self, start: Vec2, end: Vec2, left: bool) -> [Vec2; POINTS - 2] {
        let [_, inner @ .., _] = self.points;
        inner.map(|p| self.place(p, start, end, left))
    }

    /// The centre and radius of the circle it runs into.
    #[must_use]
    pub fn circle(&self, start: Vec2, end: Vec2, left: bool) -> (Vec2, f64) {
        let centre = self.place(Vec2::ZERO, start, end, left);
        (centre, (end - centre).len())
    }

    /// It as polynomial Béziers, for what has no weighted curve of its degree: those of the round it
    /// is half of, as close to it and joined as smoothly ([`LeadIn::pieces`]).
    #[must_use]
    pub fn pieces(&self, start: Vec2, end: Vec2, left: bool) -> Option<[Seg2; PIECES]> {
        let corner = self.place(Vec2::new(1.0, 1.0), start, end, left);
        let other = self.place(Vec2::new(1.0, -self.back()), start, end, left);
        let whole = LeadIn::at(corner, start, other, self.reach)?.pieces(corner, start, other);
        let mut half = [Seg2::Line { a: start, b: end }; PIECES];
        for (to, from) in half.iter_mut().zip(whole) {
            *to = from;
        }
        if let [.., Seg2::Bezier { n, p }] = &mut half
            && let Some(last) = p.get_mut(usize::from(*n))
        {
            *last = end;
        }
        Some(half)
    }

    /// What holds `points` as its control points: each inner one at its place between the two ends.
    /// Zero when they are. The side's direction and the circle are the caller's to hold.
    #[must_use]
    pub fn rows(&self, points: [Vec2; POINTS], left: bool) -> [f64; 2 * (POINTS - 2)] {
        let [start, inner @ .., end] = points;
        let mut rows = [0.0; 2 * (POINTS - 2)];
        let wanted = self.inner(start, end, left);
        for ([x, y], (p, want)) in rows
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(inner.iter().zip(wanted))
        {
            (*x, *y) = (p.x - want.x, p.y - want.y);
        }
        rows
    }
}

/// Point `i` of a control polygon.
fn at(points: &[Vec2; POINTS], i: usize) -> Vec2 {
    points.get(i).copied().unwrap_or(Vec2::ZERO)
}

/// What [`CircleLeadIn::slot_room`] says of a slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotRoom {
    /// How far apart the centres of its round ends are.
    pub apart: f64,
    /// How far apart they have to be at least.
    pub needs: f64,
}

/// The longest lead-in (its length, 1 the usual) that `fits` says yes to, as it has to for every
/// shorter one then; `None` when it says no to the shortest one a round takes.
#[must_use]
pub fn longest(fits: impl Fn(&CircleLeadIn) -> bool) -> Option<f64> {
    let fits = |length: f64| CircleLeadIn::new(lead_in::reach_of(length)).is_some_and(|l| fits(&l));
    let [mut short, mut long] = lead_in::LENGTHS;
    if !fits(short) {
        return None;
    }
    if fits(long) {
        return Some(long);
    }
    for _ in 0..30 {
        let middle = 0.5 * (short + long);
        if fits(middle) {
            short = middle;
        } else {
            long = middle;
        }
    }
    Some(short)
}

/// Whether the lead-in with these control points turns anticlockwise: its second one lies on the side
/// it leaves along, to the right of the way to its end.
#[must_use]
pub fn turns_left(points: [Vec2; POINTS]) -> bool {
    let [start, next, .., end] = points;
    (end - start).cross(next - start) < 0.0
}

/// The lead-in into a circle that has `weights`; `None` for any other spline's.
#[must_use]
pub fn of_weights(weights: &[f64]) -> Option<CircleLeadIn> {
    let known = CircleLeadIn::new(*weights.first()?)?;
    let same = |(a, b): (&f64, &f64)| (a - b).abs() <= WEIGHTS_WITHIN * (a.abs() + b.abs());
    (weights.len() == POINTS && weights.iter().zip(&known.weights).all(same)).then_some(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;
    use crate::lead_in::{LEAD_IN, LENGTHS, reach_of, reach_of_weights};
    use crate::profile::Seg2Geom;

    fn lengths() -> [f64; 7] {
        [LENGTHS[0], 0.3, 0.5, 1.0, 1.7, 2.4, LENGTHS[1]]
    }

    fn of(length: f64) -> CircleLeadIn {
        CircleLeadIn::new(reach_of(length)).unwrap()
    }

    /// The point, and the curvature (positive to the left), at `t` of a rational Bézier, by finite
    /// sums of its homogeneous control points and their differences.
    fn curve(points: &[Vec2; POINTS], weights: &[f64; POINTS], t: f64) -> (Vec2, f64) {
        let mut rows: Vec<[f64; 3]> = points
            .iter()
            .zip(weights)
            .map(|(p, w)| [p.x * w, p.y * w, *w])
            .collect();
        let mut last = Vec::new();
        while rows.len() > 1 {
            if rows.len() <= 3 {
                last.push(rows.clone());
            }
            rows = rows
                .windows(2)
                .map(|r| [0, 1, 2].map(|i| r[0][i] * (1.0 - t) + r[1][i] * t))
                .collect();
        }
        let (h, two, one) = (rows[0], &last[0], &last[1]);
        let d1 = [0, 1, 2].map(|i| 6.0 * (one[1][i] - one[0][i]));
        let d2 = [0, 1, 2].map(|i| 30.0 * (two[2][i] - 2.0 * two[1][i] + two[0][i]));
        let p = Vec2::new(h[0], h[1]) * (1.0 / h[2]);
        let v = (Vec2::new(d1[0], d1[1]) - p * d1[2]) * (1.0 / h[2]);
        let a = (Vec2::new(d2[0], d2[1]) - p * d2[2] - v * (2.0 * d1[2])) * (1.0 / h[2]);
        (p, v.cross(a) / det::powi(v.len(), 3))
    }

    /// It is the first half of the square corner's round of the same reach: as many points of it, run
    /// through at half the pace, lie on the round.
    #[test]
    fn it_is_the_first_half_of_a_square_corners_round() {
        for length in lengths() {
            let l = of(length);
            let round = LeadIn::opening(FRAC_PI_4, l.reach()).unwrap();
            let (v, a) = (Vec2::new(1.0, 1.0), l.points[0]);
            let b = Vec2::new(1.0, a.x);
            assert!((a.y - 1.0).abs() < 1e-14, "it starts on the side");
            let ([a1, a2], [b1, b2]) = (round.inner(v, a), round.inner(v, b));
            let whole = [a, a1, a2, v, b2, b1, b];
            for i in 0..=50 {
                let t = f64::from(i) / 50.0;
                let (p, _) = curve(&l.points, &l.weights, t);
                let (q, _) = curve(&whole, &round.weights(), 0.5 * t);
                assert!(p.dist(q) < 1e-13, "{length} at {t}: {}", p.dist(q));
            }
        }
    }

    /// Its curvature climbs from nothing on the side to the circle's, never falling back, and its
    /// slope is gone when it gets there; and there it lies on the circle, turned by 45 degrees.
    #[test]
    fn the_curvature_climbs_to_the_circles_and_levels_out() {
        for length in lengths() {
            let l = of(length);
            let k = 1.0 / l.radius();
            let mut before = 0.0;
            for i in 0..=400 {
                let (_, bend) = curve(&l.points, &l.weights, f64::from(i) / 400.0);
                assert!(
                    -bend >= before - 1e-9,
                    "{length} falls back at {i}: {} after {before}",
                    -bend
                );
                before = -bend;
            }
            assert!(
                curve(&l.points, &l.weights, 0.0).1.abs() < 1e-9,
                "{length} starts bent"
            );
            let (end, bend) = curve(&l.points, &l.weights, 1.0);
            assert!((-bend - k).abs() < 1e-10 * k, "{length}: {bend} for {k}");
            // the slope at the end is that of a level top: a hundredth from it costs a square of that
            let (_, near) = curve(&l.points, &l.weights, 0.99);
            assert!(k + near < 0.02 * k, "{length}: {near} beside {k}");
            let on = Vec2::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2) * l.radius();
            assert!(end.dist(on) < 1e-13, "{length}: {end:?} for {on:?}");
        }
    }

    /// The usual one's circle and start, worked out from the round's published curvature: a square
    /// corner's round of radius 1 peaks at 1.178331274932518 and starts 1.91 from the corner.
    #[test]
    fn the_usual_one_has_the_circle_its_peak_gives() {
        let l = of(1.0);
        let k = 1.178_331_274_932_518;
        let d = 1.0 - FRAC_1_SQRT_2 + FRAC_1_SQRT_2 / k;
        assert!((l.radius() - 1.0 / (k * d)).abs() < 1e-12, "{}", l.radius());
        assert!(
            (l.back() - (LEAD_IN / d - 1.0)).abs() < 1e-12,
            "{}",
            l.back()
        );
        assert!((l.radius() - 0.950_37).abs() < 1e-5 && (l.back() - 1.138_90).abs() < 1e-4);
        // a longer lead-in leaves a smaller circle and starts further back
        for pair in lengths().windows(2) {
            let (short, long) = (of(pair[0]), of(pair[1]));
            assert!(
                long.radius() < short.radius() && long.back() > short.back() && short.back() > 0.0
            );
        }
    }

    /// Put anywhere, at any size, turning either way, it leaves its side along it, ends on its circle
    /// across the radius, satisfies its rows, and says which way it turns.
    #[test]
    fn it_lies_the_same_way_wherever_it_is_put() {
        for length in lengths() {
            let l = of(length);
            for (left, turn, size) in [
                (false, 0.0, 1.0),
                (true, 1.1, 7.5),
                (false, -2.7, 0.02),
                (true, 3.0, 400.0),
            ] {
                let (sin, cos) = det::sin_cos(turn);
                let put = |p: Vec2| {
                    let p = Vec2::new(p.x, if left { -p.y } else { p.y }) * size;
                    Vec2::new(cos * p.x - sin * p.y + 3.0, sin * p.x + cos * p.y - 5.0)
                };
                let [start, .., end] = l.points.map(put);
                let mut points = l.points.map(put);
                for (p, want) in l.inner(start, end, left).iter().zip(&points[1..6]) {
                    assert!(p.dist(*want) < 1e-12 * size);
                }
                let (centre, radius) = l.circle(start, end, left);
                assert!(centre.dist(put(Vec2::ZERO)) < 1e-12 * size);
                assert!((radius - l.radius() * size).abs() < 1e-12 * size);
                assert_eq!(turns_left(points), left);
                assert!(l.rows(points, left).iter().all(|r| r.abs() < 1e-12 * size));
                points[3].x += 0.1 * size;
                assert!((l.rows(points, left)[4] - 0.1 * size).abs() < 1e-12 * size);
            }
        }
    }

    /// A slot's end has its joints on both sides and on the circle, in order and square to the slot,
    /// and its two lead-ins turn the same way round between them.
    #[test]
    fn a_slots_end_has_its_joints_in_order() {
        for length in lengths() {
            let l = of(length);
            let (centre, along) = (Vec2::new(4.0, -7.0), Vec2::new(0.6, 0.8));
            let half = 2.5;
            let [a, b, c, d] = l.slot_end(centre, along * half);
            let place = |p: Vec2| {
                (
                    (p - centre).dot(along) / half,
                    along.cross(p - centre) / half,
                )
            };
            let on = l.radius() * FRAC_1_SQRT_2;
            let wanted = [(-l.back(), -1.0), (on, -on), (on, on), (-l.back(), 1.0)];
            for (p, (x, y)) in [a, b, c, d].into_iter().zip(wanted) {
                let got = place(p);
                assert!(
                    (got.0 - x).abs() < 1e-13 && (got.1 - y).abs() < 1e-13,
                    "{got:?} for {x} {y}"
                );
            }
            for (start, end, left) in [(a, b, true), (d, c, false)] {
                let (o, r) = l.circle(start, end, left);
                assert!(o.dist(centre) < 1e-13 && (r - l.radius() * half).abs() < 1e-13);
            }
        }
    }

    /// The longest that fits starts just as far back as there is room: behind the centres of a slot's
    /// round ends, or for a slot of some length as a whole behind those and its arcs' radius, as
    /// every shorter one then has room too.
    #[test]
    fn the_longest_that_fits_takes_the_room_there_is() {
        for length in [0.2, 0.5, 1.0, 2.9] {
            for radii in [0.0, 1.0] {
                let takes = |l: &CircleLeadIn| l.back() + radii * l.radius();
                let room = takes(&of(length)) + 1e-12;
                let found = longest(|l| takes(l) <= room).unwrap();
                assert!((found - length).abs() < 1e-8, "{length}: {found}");
            }
        }
        let back = of(0.2).back();
        assert_eq!(longest(|l| l.back() < back), None);
        assert_eq!(longest(|_| true), Some(LENGTHS[1]));
        // what it takes of a slot's whole length only grows with it
        let mut before = 0.0;
        for i in 0..=280 {
            let l = of(0.2 + 0.01 * f64::from(i));
            assert!(l.back() + l.radius() > before, "{i}");
            before = l.back() + l.radius();
        }
    }

    /// Its polynomial pieces run from its start to its end without a gap, on the curve.
    #[test]
    fn its_pieces_follow_it() {
        for length in lengths() {
            let l = of(length);
            let [start, .., end] = l.points;
            let pieces = l.pieces(start, end, false).unwrap();
            assert_eq!((pieces[0].start(), pieces[PIECES - 1].end()), (start, end));
            for pair in pieces.windows(2) {
                assert!(pair[0].end().dist(pair[1].start()) < 1e-14);
            }
            for (i, piece) in pieces.iter().enumerate() {
                for j in 0..=8 {
                    let s = f64::from(j) / 8.0;
                    #[allow(clippy::cast_precision_loss)]
                    let t = (i as f64 + s) / PIECES as f64;
                    let off = piece.point_at(s).dist(curve(&l.points, &l.weights, t).0);
                    assert!(off < 2e-7, "{length} piece {i} at {s}: {off}");
                }
            }
        }
    }

    /// Its weights name it and nothing else, the whole round's not among them.
    #[test]
    fn its_weights_name_it() {
        for length in lengths() {
            let l = of(length);
            assert_eq!(of_weights(&l.weights()), Some(l));
            assert_eq!(reach_of_weights(&l.weights()), None, "not a whole round");
            let whole = LeadIn::opening(FRAC_PI_4, l.reach()).unwrap().weights();
            assert_eq!(of_weights(&whole), None);
            let mut other = l.weights();
            other[3] *= 1.0 + 1e-9;
            assert_eq!(of_weights(&other), None);
        }
        for not in [&[][..], &[1.0; 7], &[1.91], &[f64::NAN; 7], &[-1.0; 7]] {
            assert_eq!(of_weights(not), None);
        }
    }
}
