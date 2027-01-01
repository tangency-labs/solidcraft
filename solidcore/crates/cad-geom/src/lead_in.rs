//! The lead-in round between two straight sides in the plane: the curvature-continuous fillet
//! section whose curvature climbs from zero on either side to one peak in the middle, where it
//! touches the circular round of its radius.
//!
//! It is of the family of sections the kernel's curvature-continuous fillets have, with a weight and
//! a crossing of its own. Between two straight sides it is one rational Bézier curve of degree 6, and
//! all seven of its control points lie on the sides. With `V` the corner the sides meet in, `A` and `B` the ends of the round,
//! `s = 1 - t`, `c = 1 - w` for the section's thumbweight `w` and `e` its [`softness`], the section
//! is
//!
//! ```text
//! V + f(t) g(t) (A - V) + f(s) g(s) (B - V),
//! f(t) = s^3 (s + e t) / (s^3 (s + e t) + t^3 (t + e s)),   g(t) = c s / (c s + t).
//! ```
//!
//! Over the common denominator `(s^3 (s + e t) + t^3 (t + e s)) (c s + t) (s + c t)` the numerators
//! are `c s^4 (s + e t) (s + c t)` and its mirror image, all of degree 6. Their Bernstein
//! coefficients give the control points `A`, `V + k1 (A - V)`, `V + k2 (A - V)`, `V` and the same
//! back to `B`, with `k1 = c (c + e) / (1 + c^2 + c e)`, `k2 = c^2 e / (c + e (1 + c^2))` and the
//! weights `1, (c + 1/c + e) / 6, (1 + e (c + 1/c)) / 15, e / 10` and back. The middle of the
//! section is the middle of the circular round when `c / (1 + c) = 1 / (λ (1 + sin h))`, `h` half
//! the angle between the sides and `λ` the round's reach: how many times as far out as the circular
//! round it starts.

use cad_values::{MAX_BEZIER_CTRL, Seg2, Vec2};

use crate::det;
use crate::vec_geom::Vec2Geom;

/// The reach of a lead-in round as long as a round's lead-in is unless asked otherwise: how much
/// further out it starts than the circular round of its radius, so on a square corner this many
/// radii from the corner. Not fitted to anything: on a square corner the section that bends least
/// (the least integral of the curvature's square along it) is at 1.914, and the one whose curvature
/// changes least at 1.950.
pub const LEAD_IN: f64 = 1.91;

/// The shortest and the longest lead-in, over the usual one's length ([`reach_of`]). On corners up
/// to a right angle the curvature climbs to one peak without falling back over all of the range.
/// Any shorter and it leaves the sides almost at once, as the circular round's does.
pub const LENGTHS: [f64; 2] = [0.2, 3.0];

/// The reach of a round whose lead-in is `length` times as long as the usual one: the lead-in is
/// what the round takes of either side beyond the circular round, so 0 would start where that one
/// does and 1 is [`LEAD_IN`].
#[must_use]
pub fn reach_of(length: f64) -> f64 {
    1.0 + (LEAD_IN - 1.0) * length
}

/// How long the lead-in of a round of `reach` is, over the usual one ([`reach_of`]'s inverse).
#[must_use]
pub fn length_of(reach: f64) -> f64 {
    (reach - 1.0) / (LEAD_IN - 1.0)
}

/// How sharply a section of `reach` crosses from one side to the other: `e` of its formula. A
/// longer lead-in's is 1, which leaves the crossing `s^3 / (s^3 + t^3)`. A short one has to get to
/// the curvature of its circular round over less length, and with that crossing it runs past it
/// beside the sides and sags in the middle. On a square corner the least `e` that keeps the climb to
/// one peak is 1 from a reach of 1.547 up, and below it 1.15 at 1.5, 1.64 at 1.4, 2.59 at 1.3, 5.60
/// at 1.2 and 13.4 at 1.15; `1 / e` is taken on the straight line just under all of those. The same
/// on every corner, so that a round along an edge whose angle changes is one smooth surface.
#[must_use]
pub fn softness(reach: f64) -> f64 {
    1.0 / (2.1 * (reach - 1.0) - 0.25).clamp(LEAST_CROSSING, 1.0)
}

/// The least `1 / e` of [`softness`], met at a reach of 1.149.
const LEAST_CROSSING: f64 = 1.0 / 16.0;

/// The degree of the curve, one less than its control points.
pub const DEGREE: u8 = 6;

/// How many polynomial pieces [`LeadIn::pieces`] cuts the round in.
pub const PIECES: usize = 12;

/// The degree of each: what the round's place and first four derivatives at both ends need.
const PIECE_DEGREE: u8 = 9;

/// Least half angle between two sides a round is made for, and as far from straight on.
const LEAST_HALF: f64 = 1e-6;

/// The lead-in round of a corner, but for its size: what its reach and the angle between the sides
/// set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeadIn {
    /// Half the angle between the sides, in radians.
    half: f64,
    /// How many times as far out as the circular round it starts.
    reach: f64,
    /// `c` of the section's formula, one less its thumbweight.
    pull: f64,
}

impl LeadIn {
    /// Of `reach`, between sides that open by `2 half` radians; `None` for sides that fold back on
    /// each other or run straight on, which have no corner to round, and for a reach not above 1.
    #[must_use]
    pub fn opening(half: f64, reach: f64) -> Option<Self> {
        let opens = (LEAST_HALF..=core::f64::consts::FRAC_PI_2 - LEAST_HALF).contains(&half);
        let leads_in = reach > 1.0 && reach.is_finite();
        if !opens || !leads_in {
            return None;
        }
        // c / (1 + c) = m
        let m = 1.0 / (reach * (1.0 + det::sin(half)));
        Some(Self {
            half,
            reach,
            pull: m / (1.0 - m),
        })
    }

    /// Of `reach` at `corner`, between the sides toward `a` and `b`.
    #[must_use]
    pub fn at(corner: Vec2, a: Vec2, b: Vec2, reach: f64) -> Option<Self> {
        let (u, v) = (a - corner, b - corner);
        if !(u.len() > 0.0 && v.len() > 0.0) {
            return None;
        }
        Self::opening(0.5 * det::atan2(u.cross(v).abs(), u.dot(v)), reach)
    }

    /// How far from the corner the round of `radius` starts, along either side.
    #[must_use]
    pub fn start(&self, radius: f64) -> f64 {
        self.reach * radius / det::tan(self.half)
    }

    /// The radius of the round that starts `start` from the corner.
    #[must_use]
    pub fn radius(&self, start: f64) -> f64 {
        start * det::tan(self.half) / self.reach
    }

    /// The control points' weights, in order, all of them times the round's reach: weights count
    /// only by their ratios, so the first says what the reach is and the curve keeps it by itself.
    #[must_use]
    pub fn weights(&self) -> [f64; 7] {
        let (e, both) = (softness(self.reach), self.pull + 1.0 / self.pull);
        let [p, q, m] =
            [(both + e) / 6.0, (1.0 + e * both) / 15.0, e / 10.0].map(|w| w * self.reach);
        [self.reach, p, q, m, q, p, self.reach]
    }

    /// How far along each side from the corner to the round's end its two inner control points are,
    /// the one beside the end first.
    fn shares(&self) -> [f64; 2] {
        let (c, e) = (self.pull, softness(self.reach));
        let both = 1.0 + c * c;
        [c * (c + e) / (both + c * e), c * c * e / (c + e * both)]
    }

    /// The two inner control points on the side whose round ends at `end`, the one beside it first.
    #[must_use]
    pub fn inner(&self, corner: Vec2, end: Vec2) -> [Vec2; 2] {
        self.shares().map(|share| corner + (end - corner) * share)
    }

    /// The centre and radius of the circular round it touches in the middle, for the round that
    /// ends at `a` and `b`.
    #[must_use]
    pub fn round(&self, corner: Vec2, a: Vec2, b: Vec2) -> Option<(Vec2, f64)> {
        let (u, v) = ((a - corner).normalized()?, (b - corner).normalized()?);
        let radius = self.radius((a - corner).len());
        let out = (u + v).normalized()?;
        Some((corner + out * (radius / det::sin(self.half)), radius))
    }

    /// The round that ends at `a` and `b` as polynomial Béziers, for what takes no weighted curve of
    /// its degree, and for a profile's segments. Piece `i` covers `i` to `i + 1` of the [`PIECES`] equal
    /// parts of the round's own parameter. It has the round's place and first four derivatives at
    /// both its ends, so the pieces join as smoothly as the round runs, and between them, on corners
    /// of 10 to 170 degrees, it stays within 6e-9 radii of the round for lead-ins a third to twice
    /// as long as the usual one, and within 1.2e-7 for any in [`LENGTHS`].
    #[must_use]
    pub fn pieces(&self, corner: Vec2, a: Vec2, b: Vec2) -> [Seg2; PIECES] {
        let (to_a, to_b) = (a - corner, b - corner);
        core::array::from_fn(|i| {
            // the side toward `b` has the same shares, met from the other end
            let (from_a, from_b) = (self.piece(i), self.piece(PIECES - 1 - i));
            let mut p = [corner; MAX_BEZIER_CTRL];
            for (q, (s, u)) in p.iter_mut().zip(from_a.iter().zip(from_b.iter().rev())) {
                *q = corner + to_a * *s + to_b * *u;
            }
            let [first, .., last] = &mut p;
            if i == 0 {
                *first = a;
            }
            if i == PIECES - 1 {
                *last = b;
            }
            Seg2::Bezier { n: PIECE_DEGREE, p }
        })
    }

    /// The control values over piece `i` of the share `f(t) g(t)` of the way to the round's start.
    fn piece(&self, i: usize) -> [f64; MAX_BEZIER_CTRL] {
        #[allow(clippy::cast_precision_loss)]
        let at = |i: usize| i as f64 / PIECES as f64;
        let step = at(1);
        let (from, to) = (self.series(at(i)), self.series(at(i + 1)));
        core::array::from_fn(|j| {
            if j < SERIES {
                end_control(&from, step, j)
            } else {
                end_control(&to, -step, MAX_BEZIER_CTRL - 1 - j)
            }
        })
    }

    /// The Taylor coefficients of `f(t) g(t)` at `t`. With `z = s t` its denominator is
    /// `(1 + (e - 4) z + 2 (1 - e) z^2) (c + (1 - c)^2 z)`, which has no zero on the round.
    fn series(&self, t: f64) -> [f64; SERIES] {
        let (c, e) = (self.pull, softness(self.reach));
        let line = |at: f64, slope: f64| [at, slope, 0.0, 0.0, 0.0];
        let (s, along) = (line(1.0 - t, -1.0), line(t, 1.0));
        let z = product(&s, &along);
        let affine = |base: f64, slope: f64| {
            let mut q = z.map(|x| slope * x);
            let [first, ..] = &mut q;
            *first += base;
            q
        };
        // 1 + z ((e - 4) + 2 (1 - e) z)
        let mut crossing = product(&z, &affine(e - 4.0, 2.0 * (1.0 - e)));
        let [first, ..] = &mut crossing;
        *first += 1.0;
        let below = product(&crossing, &affine(c, (1.0 - c) * (1.0 - c)));
        let s2 = product(&s, &s);
        let ends = product(
            &line(1.0 - t + e * t, e - 1.0),
            &line(1.0 - t + c * t, c - 1.0),
        );
        let above = product(&product(&s2, &s2), &ends).map(|x| c * x);
        let [lead, rest @ ..] = below;
        let mut q = [0.0; SERIES];
        for (i, top) in above.iter().enumerate() {
            let known: f64 = q.iter().take(i).rev().zip(&rest).map(|(a, b)| a * b).sum();
            if let Some(slot) = q.get_mut(i) {
                *slot = (top - known) / lead;
            }
        }
        q
    }
}

/// How many Taylor coefficients meet at each end of a piece: half its control points.
const SERIES: usize = MAX_BEZIER_CTRL / 2;

/// The product of two power series, as far as they go.
fn product(p: &[f64; SERIES], q: &[f64; SERIES]) -> [f64; SERIES] {
    core::array::from_fn(|i| {
        let back = q.iter().take(i + 1).rev();
        p.iter().zip(back).map(|(a, b)| a * b).sum()
    })
}

/// Control value `j` from an end of the piece of length `step` that leaves that end with `series`.
fn end_control(series: &[f64; SERIES], step: f64, j: usize) -> f64 {
    let (mut sum, mut share, mut power) = (0.0, 1.0, 1.0);
    for (i, coefficient) in series.iter().enumerate().take(j + 1) {
        sum += share * power * coefficient;
        // C(j, i) / C(degree, i), one up
        #[allow(clippy::cast_precision_loss)]
        let next = j.saturating_sub(i) as f64 / (usize::from(PIECE_DEGREE) - i) as f64;
        share *= next;
        power *= step;
    }
    sum
}

/// The arc of the circular round a lead-in round touches, about its `centre`: its start angle and
/// its sweep the short way from the side that ends at `a` to the one that ends at `b`. The round's
/// own ends lie further out along the sides, on the arc's tangents, so the arc runs between their
/// feet from the centre.
#[must_use]
pub fn round_arc(corner: Vec2, centre: Vec2, a: Vec2, b: Vec2) -> (f64, f64) {
    let foot = |end: Vec2| {
        let along = (end - corner).normalized().unwrap_or(Vec2::ZERO);
        corner + along * (centre - corner).dot(along) - centre
    };
    let (from, to) = (foot(a), foot(b));
    (
        det::atan2(from.y, from.x),
        det::atan2(from.cross(to), from.dot(to)),
    )
}

/// How far `weights` may be from a lead-in round's of the same first one, over it: they are read back
/// from a file as they were written, to a few units in the last place.
const WEIGHTS_WITHIN: f64 = 1e-12;

/// The reach of the lead-in round of some corner that has `weights` ([`LeadIn::weights`]); `None` for
/// any other spline's.
#[must_use]
pub fn reach_of_weights(weights: &[f64]) -> Option<f64> {
    let [reach, p, q, m, q2, p2, last] = *weights else {
        return None;
    };
    if !(reach > 1.0 && reach.is_finite()) {
        return None;
    }
    let e = softness(reach);
    let near = |x: f64, y: f64| (x - y).abs() <= WEIGHTS_WITHIN * (x.abs() + y.abs());
    // c + 1 / c, at least 2, as both of the inner weights have it
    let both = 6.0 * p / reach - e;
    (near(reach, last)
        && near(p, p2)
        && near(q, q2)
        && near(m, reach * e / 10.0)
        && near(q, reach * (1.0 + e * both) / 15.0)
        && both >= 2.0 - WEIGHTS_WITHIN * e)
        .then_some(reach)
}

/// What holds seven points as the control points of one lead-in round of `reach`: both ends as far
/// from the corner, and each inner point at its share of the way to the end on its side. Zero when
/// they are. `sides` are the points but the corner, in order. The corner on both sides' lines, and
/// the radius, are the caller's. Where the sides have no corner, the shares are a square corner's, so
/// the rows stay finite.
#[must_use]
pub fn rows(corner: Vec2, sides: [Vec2; 6], reach: f64) -> [f64; 9] {
    let [a, a1, a2, b2, b1, b] = sides;
    let shares = LeadIn::at(corner, a, b, reach)
        .or_else(|| LeadIn::opening(core::f64::consts::FRAC_PI_4, reach))
        .map_or([0.0; 2], |l| l.shares());
    let [near, far] = shares;
    let off = |inner: Vec2, end: Vec2, share: f64| inner - corner - (end - corner) * share;
    let [p, q, r, s] = [
        off(a1, a, near),
        off(a2, a, far),
        off(b2, b, far),
        off(b1, b, near),
    ];
    let ends = (a - corner).len() - (b - corner).len();
    [ends, p.x, p.y, q.x, q.y, r.x, r.y, s.x, s.y]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;
    use core::f64::consts::{FRAC_PI_2, PI};

    /// Reaches from the shortest lead-in to the longest, the usual one among them.
    fn reaches() -> [f64; 6] {
        [0.2, 0.35, 0.6, 1.0, 2.0, 3.0].map(reach_of)
    }

    /// The round of `radius` and `reach` at the origin, its sides opening by `alpha` about +x.
    fn round_of(alpha: f64, radius: f64, reach: f64) -> ([Vec2; 7], [f64; 7], LeadIn) {
        let l = LeadIn::opening(0.5 * alpha, reach).unwrap();
        let d = l.start(radius);
        let [a, b] = [0.5, -0.5].map(|s| {
            let (y, x) = det::sin_cos(s * alpha);
            Vec2::new(x, y) * d
        });
        let v = Vec2::ZERO;
        let ([a1, a2], [b1, b2]) = (l.inner(v, a), l.inner(v, b));
        (
            [a, a1, a2, v, b2, b1, b],
            l.weights(),
            LeadIn::at(v, a, b, reach).unwrap(),
        )
    }

    /// The points of a round but its corner.
    fn sides(p: &[Vec2; 7]) -> [Vec2; 6] {
        [p[0], p[1], p[2], p[4], p[5], p[6]]
    }

    /// The point at `t`, by the Bernstein sum.
    fn at(p: &[Vec2; 7], w: &[f64; 7], t: f64) -> Vec2 {
        const BINOM: [f64; 7] = [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0];
        let (mut n, mut d) = (Vec2::ZERO, 0.0);
        for i in 0..7 {
            let e = i32::try_from(i).unwrap();
            let b = BINOM[i] * det::powi(t, e) * det::powi(1.0 - t, 6 - e) * w[i];
            n += p[i] * b;
            d += b;
        }
        n * (1.0 / d)
    }

    /// The curve is the section's own formula, at every angle and reach: `V + f g (A - V) + ...`,
    /// the thumbweight from its rule `(1 - w) / (2 - w) = 1 / (λ (1 +
    /// cos u))` with `u` half the angle between the ball's radii.
    #[test]
    fn the_curve_is_the_section_between_two_straight_sides() {
        for reach in reaches() {
            let e = softness(reach);
            for degrees in [5.0_f64, 30.0, 60.0, 90.0, 120.0, 150.0, 175.0] {
                let alpha = degrees.to_radians();
                let (p, w, _) = round_of(alpha, 3.0, reach);
                let m = 1.0 / (reach * (1.0 + det::cos(0.5 * (PI - alpha))));
                let c = m / (1.0 - m);
                let f = |t: f64| {
                    let s = 1.0 - t;
                    let (a, b) = (det::powi(s, 3) * (s + e * t), det::powi(t, 3) * (t + e * s));
                    a / (a + b) * (c * s / (c * s + t))
                };
                for i in 0..=200 {
                    let t = f64::from(i) / 200.0;
                    let want = p[0] * f(t) + p[6] * f(1.0 - t);
                    let off = at(&p, &w, t).dist(want);
                    assert!(off < 1e-13 * p[0].len(), "{reach} {degrees} at {t}: {off}");
                }
            }
        }
    }

    /// The usual lead-in is one long, and its crossing is the plain one; a length and a reach name
    /// each other, and a shorter lead-in never crosses more gently.
    #[test]
    fn a_length_of_one_is_the_usual_lead_in() {
        assert_eq!(reach_of(1.0), LEAD_IN);
        assert_eq!(reach_of(0.0), 1.0);
        assert_eq!(softness(LEAD_IN), 1.0);
        for length in [0.2, 0.5, 1.0, 1.7, 3.0] {
            assert!((length_of(reach_of(length)) - length).abs() < 1e-14);
        }
        let mut last = f64::INFINITY;
        for i in 0..=100 {
            let e = softness(1.0 + 0.01 * f64::from(i));
            assert!((1.0..=16.0).contains(&e) && e <= last, "{e} after {last}");
            last = e;
        }
    }

    /// Its middle is the circular round's, on every corner, and `round` names that circle.
    #[test]
    fn its_middle_is_the_circular_rounds() {
        for reach in reaches() {
            for degrees in [5.0_f64, 45.0, 90.0, 135.0, 175.0] {
                let alpha = degrees.to_radians();
                let (p, w, l) = round_of(alpha, 3.0, reach);
                let half = det::sin(0.5 * alpha);
                let middle = at(&p, &w, 0.5);
                // a circle of radius r between the sides is r / sin(half) - r from the corner
                let want = 3.0 / half - 3.0;
                assert!((middle.x - want).abs() < 1e-11, "{reach} {degrees}");
                assert!(middle.y.abs() < 1e-12);
                let (centre, radius) = l.round(Vec2::ZERO, p[0], p[6]).unwrap();
                assert!((radius - 3.0).abs() < 1e-11, "{degrees}: {radius}");
                assert!(centre.dist(Vec2::new(3.0 / half, 0.0)) < 1e-9 / half);
            }
        }
    }

    /// However long the lead-in, on a corner up to a right angle the curvature leaves the side at
    /// zero and climbs to one peak in the middle without falling back; the shorter the lead-in, the
    /// nearer that peak is to the circular round's own curvature.
    #[test]
    fn the_curvature_climbs_to_one_peak_at_every_length() {
        const STEPS: u32 = 400;
        for degrees in [20.0_f64, 45.0, 60.0, 75.0, 90.0] {
            let mut last = 1.0;
            for length in [0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.7, 1.0, 2.0, 3.0] {
                let (p, _, l) = round_of(degrees.to_radians(), 1.0, reach_of(length));
                // by its pieces, whose derivatives are exact: half of them, to the middle
                let mut climb = vec![0.0];
                for seg in &l.pieces(Vec2::ZERO, p[0], p[6])[..PIECES / 2] {
                    let q = bezier(seg);
                    climb.extend((1..=STEPS).map(|i| bend(&q, f64::from(i) / f64::from(STEPS))));
                }
                let peak = climb.last().copied().unwrap();
                assert!(climb[1] < 1e-3 * peak, "{degrees} {length}: {}", climb[1]);
                for two in climb.windows(2) {
                    assert!(
                        two[1] > two[0] - 1e-7,
                        "{degrees} {length}: {two:?} of {peak}"
                    );
                }
                assert!(peak > last, "{degrees} {length}: {peak} after {last}");
                last = peak;
            }
        }
    }

    /// The circle it touches runs a quarter turn on a square corner, from one side's foot to the
    /// other's, whichever way the round goes.
    #[test]
    fn the_circular_round_runs_between_its_feet_on_the_sides() {
        let (v, a, b) = (
            Vec2::new(1.0, 2.0),
            Vec2::new(5.0, 2.0),
            Vec2::new(1.0, 6.0),
        );
        for reach in reaches() {
            let (centre, radius) = LeadIn::at(v, a, b, reach).unwrap().round(v, a, b).unwrap();
            assert!((radius - 4.0 / reach).abs() < 1e-14);
            let (start, sweep) = round_arc(v, centre, a, b);
            assert!((start + FRAC_PI_2).abs() < 1e-14 && (sweep + FRAC_PI_2).abs() < 1e-14);
            let (start, sweep) = round_arc(v, centre, b, a);
            assert!((start.abs() - PI).abs() < 1e-14 && (sweep - FRAC_PI_2).abs() < 1e-14);
        }
    }

    /// A square corner: it starts 1.91 radii from the corner, and the area it leaves out of the
    /// corner is 0.2331817999499131 r^2, worked out apart from this code by quadrature of the
    /// section's formula to 50 digits.
    #[test]
    fn a_square_corner_loses_the_area_the_section_leaves_out() {
        const STEPS: u32 = 4000;
        let (p, w, l) = round_of(FRAC_PI_2, 2.0, LEAD_IN);
        assert!((p[0].len() - 3.82).abs() < 1e-14 && (l.radius(3.82) - 2.0).abs() < 1e-14);
        // the triangles from the corner to the chords; a polygon's area is off by the square of
        // its step, which taking one of twice the steps against it removes
        let area = |n: u32| -> f64 {
            (0..n)
                .map(|i| {
                    let q = |j: u32| at(&p, &w, f64::from(j) / f64::from(n));
                    0.5 * q(i + 1).cross(q(i))
                })
                .sum()
        };
        let got = (4.0 * area(2 * STEPS) - area(STEPS)) / 3.0;
        assert!((got - 4.0 * 0.233_181_799_949_913_1).abs() < 1e-11, "{got}");
    }

    fn bezier(seg: &Seg2) -> [Vec2; 10] {
        let Seg2::Bezier { n: 9, p } = *seg else {
            panic!("{seg:?}")
        };
        p
    }

    /// The curvature of a piece at `t`, by the last three points of de Casteljau's steps.
    fn bend(p: &[Vec2; 10], t: f64) -> f64 {
        let mut q = *p;
        for k in (3..10).rev() {
            for i in 0..k {
                q[i] = q[i] * (1.0 - t) + q[i + 1] * t;
            }
        }
        let first = [0, 1].map(|i| q[i] * (1.0 - t) + q[i + 1] * t);
        let (d, e) = (
            (first[1] - first[0]) * 9.0,
            (q[2] - q[1] * 2.0 + q[0]) * 72.0,
        );
        d.cross(e).abs() / det::powi(d.len(), 3)
    }

    /// The polynomial pieces follow the round: at the same parameter each point is within 6e-9 radii
    /// of it (1.2e-7 at the shortest and the longest lead-ins, whose curves turn hardest over one
    /// piece), the ends are the round's own, the area left out of a square corner is the section's,
    /// and at every joint the curvature is the same on both sides.
    #[test]
    fn the_pieces_follow_the_round() {
        let point = |p: &[Vec2; 10], t: f64| {
            let mut q = *p;
            for k in (1..10).rev() {
                for i in 0..k {
                    q[i] = q[i] * (1.0 - t) + q[i + 1] * t;
                }
            }
            q[0]
        };
        let turn = |p: Vec2, q: Vec2, r: Vec2| {
            let (d, e) = ((q - p) * 9.0, (r - q * 2.0 + p) * 72.0);
            d.cross(e) / det::powi(d.len(), 3)
        };
        for reach in reaches() {
            for degrees in [10.0_f64, 30.0, 60.0, 90.0, 120.0, 150.0, 170.0] {
                let (p, w, l) = round_of(degrees.to_radians(), 3.0, reach);
                let shift = Vec2::new(40.0, -7.0);
                let pieces = l
                    .pieces(shift, p[0] + shift, p[6] + shift)
                    .map(|s| bezier(&s));
                assert_eq!((pieces[0][0], pieces[11][9]), (p[0] + shift, p[6] + shift));
                let mut worst = 0.0_f64;
                for (i, piece) in (0_u32..).zip(&pieces) {
                    for j in 0..=16 {
                        let t = f64::from(j) / 16.0;
                        let want = at(&p, &w, (f64::from(i) + t) / 12.0) + shift;
                        worst = worst.max(point(piece, t).dist(want) / 3.0);
                    }
                }
                let usual = (0.3..=2.1).contains(&length_of(reach));
                let within = if usual { 6e-9 } else { 1.2e-7 };
                assert!(worst < within, "{reach} {degrees}: {worst}");
                for (i, two) in pieces.windows(2).enumerate() {
                    let (e, s) = (&two[0], &two[1]);
                    assert_eq!(e[9], s[0], "{degrees} joint {i}");
                    let (before, after) = (-turn(e[9], e[8], e[7]), turn(s[0], s[1], s[2]));
                    assert!(
                        (before - after).abs() < 1e-9 && before * after > 0.0,
                        "{reach} {degrees} joint {i}: {before} {after}"
                    );
                }
                // nothing at the ends: it runs out of the sides without a jump
                let (first, last) = (&pieces[0], &pieces[11]);
                assert!(turn(first[0], first[1], first[2]).abs() < 1e-9);
                assert!(turn(last[9], last[8], last[7]).abs() < 1e-9);
            }
        }
        let (p, _, l) = round_of(FRAC_PI_2, 2.0, LEAD_IN);
        let area: f64 = l
            .pieces(Vec2::ZERO, p[0], p[6])
            .iter()
            .map(|s| -s.area_term())
            .sum();
        assert!(
            (area - 4.0 * 0.233_181_799_949_913_1).abs() < 4e-8,
            "{area}"
        );
    }

    /// The rows are zero on a round, wherever and however turned, and each says what is off.
    #[test]
    fn the_rows_are_zero_on_a_round_only() {
        let (sin, cos) = det::sin_cos(0.7);
        for reach in reaches() {
            let (p, ..) = round_of(1.1, 4.0, reach);
            let turned =
                |q: Vec2| Vec2::new(cos * q.x - sin * q.y + 30.0, sin * q.x + cos * q.y - 12.0);
            let q = p.map(turned);
            let held = |moved: Option<(usize, Vec2)>| {
                let mut ends = sides(&q);
                if let Some((i, to)) = moved {
                    ends[i] = to;
                }
                rows(q[3], ends, reach)
            };
            assert!(held(None).iter().all(|r| r.abs() < 1e-13), "{reach}");
            let nudge = Vec2::new(0.25, -0.5);
            for (i, row) in [(1, 1), (2, 3), (3, 5), (4, 7)] {
                let got = held(Some((i, sides(&q)[i] + nudge)));
                for (j, r) in got.iter().enumerate() {
                    let want = match j.checked_sub(row) {
                        Some(0) => 0.25,
                        Some(1) => -0.5,
                        _ => 0.0,
                    };
                    assert!((r - want).abs() < 1e-13, "{reach} point {i} row {j}: {r}");
                }
            }
            let longer = q[3] + (q[0] - q[3]) * 1.5;
            let row = held(Some((0, longer)))[0];
            assert!((row - 0.5 * p[0].len()).abs() < 1e-12, "{row}");
            // another reach's points are not this one's
            assert!(
                rows(q[3], sides(&q), reach + 0.1)
                    .iter()
                    .any(|r| r.abs() > 1e-3)
            );
            // sides with no corner between them still give numbers
            for b in [q[0], q[3], q[3] * 2.0 - q[0]] {
                assert!(held(Some((5, b))).iter().all(|r| r.is_finite()));
            }
        }
    }

    /// Corners with no round are refused, not made up; weights say their round's reach, and are told
    /// from another spline's.
    #[test]
    fn sides_without_a_corner_have_no_round() {
        let (v, a) = (Vec2::ZERO, Vec2::new(5.0, 0.0));
        for b in [a, Vec2::new(-5.0, 0.0), v, Vec2::new(f64::NAN, 1.0)] {
            assert_eq!(LeadIn::at(v, a, b, LEAD_IN), None, "{b:?}");
        }
        for half in [0.0, FRAC_PI_2, -0.3, f64::NAN] {
            assert_eq!(LeadIn::opening(half, LEAD_IN), None);
        }
        for reach in [1.0, 0.5, f64::NAN, f64::INFINITY] {
            assert_eq!(LeadIn::opening(0.4, reach), None);
        }
        for reach in reaches() {
            for half in [0.05, 0.4, 0.785, 1.5] {
                let w = LeadIn::opening(half, reach).unwrap().weights();
                assert_eq!(reach_of_weights(&w), Some(reach), "{half}");
                for i in 0..7 {
                    let mut other = w;
                    other[i] *= 1.0 + 1e-6;
                    assert_eq!(reach_of_weights(&other), None, "{reach} {half} weight {i}");
                }
                // to the last place, as a file may give it back
                assert!(reach_of_weights(&w.map(|x| x * (1.0 + f64::EPSILON))).is_some());
                assert_eq!(reach_of_weights(&w[..6]), None);
            }
        }
        assert_eq!(reach_of_weights(&[1.0; 7]), None);
        assert_eq!(reach_of_weights(&[2.0; 7]), None);
        assert_eq!(reach_of_weights(&[]), None);
    }
}
