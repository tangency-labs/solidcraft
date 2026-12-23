//! How two closed loops pair, for a sheet that runs from one to the other: which way round each
//! runs and where it starts. Plain maths on points, one sample every `1/N` of a loop's length.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`match_loops`] | the way round and the start of one loop against another |
//! | [`Placement::then`] | the same through a row of loops, each matched to the one before |
//! | [`common_seam`] | where all the loops of a row start together |
//! | [`folds_back`] | whether a paired row bends back on itself between two rims side by side |
//!
//! **The start.** Of the ways to start loop `b`, the one with the largest sum `C(s)` over the
//! loops of `a(t) . b(t + s)`, both taken from their own middles. The sum of the squared
//! distances between paired points is a constant less `2 C(s)`, so this is the start with the
//! shortest lines between the loops, whatever their distance. `C` is a sum of harmonics
//! ([`HARMONICS`] of them), so its maximum is found between samples.
//!
//! **The way round.** The first of three tests that has a clear answer:
//! 1. The loops face each other: one lies wholly on one side of the other. A loop's area vector
//!    then says which way it runs seen along the step from middle to middle, and both must run
//!    the same way.
//! 2. The area vectors point the same way, or against each other.
//! 3. The way with the larger best `C(s)`.
//!
//! Test 1 needs the loops apart. Where one ring lies inside another at nearly the same height, a
//! step of a thousandth up or down, or a small tilt, turns its answer round. Test 2 alone turns
//! an elbow past a right angle inside out.
//!
//! **Clear.** A sampled loop differs from its curve by what lies between two samples, a piece of
//! length `h = L / N`. No point of the piece is further than `h / 2` from a sample, so loops are
//! apart when the gap between their heights is above half of both steps. The piece and its chord
//! enclose at most `h^2 / (2 pi)` (a half circle), so an area vector is known to within
//! `L h / (2 pi)`. Both margins follow the loop's size.
//!
//! **A bend back.** The tests above do not know which way a sheet leaves a loop. Two pipes side
//! by side that open the same way are joined by a U, whose far end runs the other way round than
//! its area vector says. Paired by the tests, such a sheet is pinched flat on its way.
//! [`folds_back`] finds that case from the directions the sheet leaves its two ends in. A rim
//! round another, or above it on one axis, opens the same way too, but there the sheet rolls over
//! all round and the pairing is right.

use std::f64::consts::TAU;

use crate::det;
use crate::vector::{cross, dot, length, unit};

/// The samples a loop is matched from.
pub const LOOP_SAMPLES: usize = 512;

/// The harmonics of `C(s)` kept: detail finer than a 64th of the loop moves its best start by
/// less than the pairing shows.
pub const HARMONICS: usize = 64;

/// Two corners as sharp as each other, radians (one degree): also the least turn that is a
/// corner at all.
pub const CORNER_TURN: f64 = std::f64::consts::PI / 180.0;

/// Two shares of a loop's length that are the same place, for a choice between corners: half the
/// step between two samples, which is as well as a pairing is known.
const SAME_SHARE: f64 = 0.5 / LOOP_SAMPLES as f64;

/// Where a loop starts and which way it runs: the loop's point for share `t` lies at the share
/// `start + t` of its own length, or `start - t` when `reversed`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The share of the loop's length the start lies at, `0..1`.
    pub start: f64,
    /// Whether the loop is run against its own direction.
    pub reversed: bool,
}

impl Placement {
    /// A loop as it is given.
    pub const AS_GIVEN: Self = Self {
        start: 0.0,
        reversed: false,
    };

    /// The loop's own share for the share `t` of the pairing, `0..1`.
    #[must_use]
    pub fn share(self, t: f64) -> f64 {
        wrapped(if self.reversed {
            self.start - t
        } else {
            self.start + t
        })
    }

    /// The share of the pairing at the loop's own share `own`, `0..1`.
    #[must_use]
    pub fn pairing_share(self, own: f64) -> f64 {
        wrapped(if self.reversed {
            self.start - own
        } else {
            own - self.start
        })
    }

    /// The placement of a loop matched as `next` against the loop this one places.
    #[must_use]
    pub fn then(self, next: Self) -> Self {
        Self {
            start: next.share(self.start),
            reversed: self.reversed != next.reversed,
        }
    }

    /// The same pairing started at the share `t`.
    #[must_use]
    pub fn started_at(self, t: f64) -> Self {
        Self {
            start: self.share(t),
            ..self
        }
    }
}

/// `x` in `0..1`, whole turns taken off.
fn wrapped(x: f64) -> f64 {
    let r = x - x.floor();
    // (a tiny negative `x` rounds up to a whole turn)
    if r >= 1.0 { 0.0 } else { r }
}

/// A loop's sampled points read for matching.
struct Read {
    middle: [f64; 3],
    /// The points from the middle.
    points: Vec<[f64; 3]>,
    /// The length of the polygon through them.
    length: f64,
    area: [f64; 3],
    /// How far the true area vector may lie from `area`.
    area_error: f64,
    /// Half the length between two samples.
    half_step: f64,
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn plus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn times(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

impl Read {
    fn of(points: &[[f64; 3]]) -> Option<Self> {
        if points.len() < 3 || points.iter().flatten().any(|x| !x.is_finite()) {
            return None;
        }
        let count = points.len() as f64;
        let middle = times(
            points.iter().fold([0.0; 3], |s, &p| plus(s, p)),
            1.0 / count,
        );
        let points: Vec<[f64; 3]> = points.iter().map(|&p| minus(p, middle)).collect();
        let next = points.iter().cycle().skip(1);
        let (mut total, mut area) = (0.0, [0.0; 3]);
        for (&p, &q) in points.iter().zip(next) {
            total += length(minus(q, p));
            area = plus(area, times(cross(p, q), 0.5));
        }
        if !(total.is_finite() && total > 0.0) {
            return None;
        }
        let step = total / count;
        Some(Self {
            middle,
            points,
            length: total,
            area,
            area_error: total * step / TAU,
            half_step: 0.5 * step,
        })
    }

    /// Whether `other` lies wholly on one side of this loop: past all of its points along its
    /// area vector, by more than the samples may miss.
    fn is_clear_of(&self, other: &Self) -> bool {
        let Some(n) = unit(self.area) else {
            return false;
        };
        let step = minus(other.middle, self.middle);
        let span = |lo_hi: (f64, f64), h: f64| (lo_hi.0.min(h), lo_hi.1.max(h));
        let none = (f64::INFINITY, f64::NEG_INFINITY);
        let mine = self.points.iter().map(|&p| dot(p, n)).fold(none, span);
        let theirs = other
            .points
            .iter()
            .map(|&p| dot(plus(p, step), n))
            .fold(none, span);
        let margin = self.half_step + other.half_step;
        theirs.0 > mine.1 + margin || theirs.1 < mine.0 - margin
    }

    /// Whether the loop, seen along the unit direction `way`, goes round the point `p`.
    fn goes_round(&self, p: [f64; 3], way: [f64; 3]) -> bool {
        let p = minus(p, self.middle);
        let seen: Vec<[f64; 3]> = self
            .points
            .iter()
            .map(|&q| {
                let d = minus(q, p);
                minus(d, times(way, dot(d, way)))
            })
            .collect();
        let next = seen.iter().cycle().skip(1);
        let turned: f64 = seen
            .iter()
            .zip(next)
            .map(|(&u, &v)| det::atan2(dot(way, cross(u, v)), dot(u, v)))
            .sum();
        // whole turns, but for rounding
        turned.abs() > 0.5 * TAU
    }
}

/// Whether `a` and `b` run opposite ways, where their area vectors answer (tests 1 and 2 of the
/// module's notes).
fn way_round(a: &Read, b: &Read) -> Option<bool> {
    let (size_a, size_b) = (length(a.area), length(b.area));
    if !(size_a > a.area_error && size_b > b.area_error) {
        return None;
    }
    if a.is_clear_of(b) || b.is_clear_of(a) {
        let step = minus(b.middle, a.middle);
        let far = length(step);
        let (along_a, along_b) = (dot(a.area, step), dot(b.area, step));
        if along_a.abs() > a.area_error * far && along_b.abs() > b.area_error * far {
            return Some((along_a > 0.0) != (along_b > 0.0));
        }
    }
    let agree = dot(a.area, b.area);
    let error = a.area_error * size_b + b.area_error * size_a + a.area_error * b.area_error;
    (agree.abs() > error).then_some(agree < 0.0)
}

/// One harmonic of `C(s)`: `(cos, sin)` parts and its order.
type Harmonic = (f64, f64, f64);

/// The harmonics of a loop's points from its middle, orders `1..=HARMONICS`: the real and the
/// imaginary part of each.
fn harmonics(points: &[[f64; 3]]) -> Vec<([f64; 3], [f64; 3])> {
    let count = points.len() as f64;
    (1..=HARMONICS)
        .map(|m| {
            let order = m as f64;
            let (mut re, mut im) = ([0.0; 3], [0.0; 3]);
            for (j, &p) in points.iter().enumerate() {
                let (sin, cos) = det::sin_cos(TAU * wrapped(order * j as f64 / count));
                re = plus(re, times(p, cos));
                im = minus(im, times(p, sin));
            }
            (times(re, 1.0 / count), times(im, 1.0 / count))
        })
        .collect()
}

/// `C(s)` and its first two derivatives.
fn sum_at(c: &[Harmonic], s: f64) -> [f64; 3] {
    c.iter()
        .fold([0.0; 3], |[v, d, dd], &(cos_part, sin_part, order)| {
            let (sin, cos) = det::sin_cos(TAU * wrapped(order * s));
            let w = TAU * order;
            let value = cos_part * cos + sin_part * sin;
            [
                v + value,
                d + w * (sin_part * cos - cos_part * sin),
                dd - w * w * value,
            ]
        })
}

/// The first start with the largest `C(s)`, and that `C`.
fn best_start(c: &[Harmonic]) -> (f64, f64) {
    let step = 1.0 / LOOP_SAMPLES as f64;
    let grid: Vec<f64> = (0..LOOP_SAMPLES)
        .map(|j| sum_at(c, j as f64 * step)[0])
        .collect();
    let top = grid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // A maximum between two samples lies at most half a step from one, where no harmonic has
    // fallen by more than this.
    let slack: f64 = c
        .iter()
        .map(|&(x, y, order)| det::hypot(x, y) * (1.0 - det::cos(0.5 * TAU * order * step)))
        .sum();
    let size: f64 = c.iter().map(|&(x, y, _)| det::hypot(x, y)).sum();
    let before = grid.iter().cycle().skip(LOOP_SAMPLES - 1);
    let after = grid.iter().cycle().skip(1);
    let mut best = (0.0, grid.first().copied().unwrap_or(0.0));
    for (j, ((&here, &prev), &next)) in grid.iter().zip(before).zip(after).enumerate() {
        if !(here > prev && here >= next && here >= top - slack) {
            continue;
        }
        let at = j as f64 * step;
        let s = peak_near(c, at, step);
        let value = sum_at(c, s)[0];
        let (s, value) = if value >= here {
            (s, value)
        } else {
            (at, here)
        };
        // Equal but for rounding: the first stays.
        if value > best.1 + 1e-12 * size {
            best = (wrapped(s), value);
        }
    }
    best
}

/// The maximum of `C` within a step of the sample `at`: Newton's method on the slope, halving
/// where it would leave the bracket. At most 50 steps.
fn peak_near(c: &[Harmonic], at: f64, step: f64) -> f64 {
    let (mut lo, mut hi, mut s) = (at - step, at + step, at);
    for _ in 0..50 {
        let [_, slope, bend] = sum_at(c, s);
        if slope > 0.0 {
            lo = s;
        } else if slope < 0.0 {
            hi = s;
        } else {
            break;
        }
        let newton = s - slope / bend;
        let next = if bend < 0.0 && newton > lo && newton < hi {
            newton
        } else {
            0.5 * (lo + hi)
        };
        if (next - s).abs() <= f64::EPSILON {
            break;
        }
        s = next;
    }
    s
}

/// The placement of loop `b` that pairs it with loop `a` as it is given: which way round and
/// where it starts (the module's notes). Each loop is its points at even shares of its length,
/// the first not repeated.
///
/// `None` for fewer than three points, a point not finite or a loop of no length.
#[must_use]
pub fn match_loops(a: &[[f64; 3]], b: &[[f64; 3]]) -> Option<Placement> {
    let (a, b) = (Read::of(a)?, Read::of(b)?);
    let way = way_round(&a, &b);
    let size = 1.0 / (a.length * b.length);
    let (ha, hb) = (harmonics(&a.points), harmonics(&b.points));
    let sum = |reversed: bool| -> Vec<Harmonic> {
        let turn = if reversed { -1.0 } else { 1.0 };
        ha.iter()
            .zip(&hb)
            .enumerate()
            .map(|(m, (&(ar, ai), &(br, bi)))| {
                // The real part of conj(A) B e^(i w s), or of A B e^(i w s) run backwards.
                let re = dot(ar, br) + turn * dot(ai, bi);
                let im = dot(ar, bi) - turn * dot(ai, br);
                let order = (m + 1) as f64;
                (2.0 * size * re, -2.0 * size * im, order)
            })
            .collect()
    };
    let placed = |reversed: bool| {
        let (start, best) = best_start(&sum(reversed));
        (Placement { start, reversed }, best)
    };
    Some(if let Some(reversed) = way {
        placed(reversed).0
    } else {
        let (kept, turned) = (placed(false), placed(true));
        if turned.1 > kept.1 { turned.0 } else { kept.0 }
    })
}

/// A corner of one loop of a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The loop, by its place in the row.
    pub of: usize,
    /// Its share of that loop's own length.
    pub share: f64,
    /// How far the loop turns there, radians.
    pub turn: f64,
}

/// The place all loops of a row start at together, as a loop and a share of its own length.
///
/// A row without corners starts at `hold`. Else it starts at one of its sharpest corners, any
/// within [`CORNER_TURN`] of the sharpest, whichever lies nearest `hold` in the pairing. Of two as
/// near on its two sides, the one that comes first along the held loop's own direction is taken,
/// so where and which way round the other loops were drawn does not matter.
#[must_use]
pub fn common_seam(row: &[Placement], hold: (usize, f64), corners: &[Corner]) -> (usize, f64) {
    let shared = |of: usize, share: f64| row.get(of).map(|p| p.pairing_share(share));
    let (Some(held), Some(held_loop)) = (shared(hold.0, hold.1), row.get(hold.0)) else {
        return hold;
    };
    let sharpest = corners.iter().map(|c| c.turn).fold(0.0, f64::max);
    // Each corner's distance from the held place, and how far on it is along the held loop.
    let mut found: Vec<(f64, f64, &Corner)> = Vec::new();
    for c in corners
        .iter()
        .filter(|c| c.turn > CORNER_TURN && c.turn >= sharpest - CORNER_TURN)
    {
        let Some(at) = shared(c.of, c.share) else {
            continue;
        };
        let on = wrapped(if held_loop.reversed {
            held - at
        } else {
            at - held
        });
        // (a rounding short of the held place is that place)
        let on = if on > 1.0 - SAME_SHARE { 0.0 } else { on };
        found.push((on.min(1.0 - on), on, c));
    }
    let nearest = found.iter().map(|f| f.0).fold(f64::INFINITY, f64::min);
    let mut best: Option<(f64, &Corner)> = None;
    for &(apart, on, c) in &found {
        if apart <= nearest + SAME_SHARE && best.is_none_or(|(b, _)| on < b - SAME_SHARE) {
            best = Some((on, c));
        }
    }
    best.map_or(hold, |(_, c)| (c.of, c.share))
}

/// The least length of the mean of a loop's unit leaving directions for the sheet to leave it one
/// way: the mean of directions all 45 degrees off one axis. A flat rim left outwards in its own
/// plane has a mean of zero, and says nothing of an axis.
const ONE_WAY: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// One end of a paired row of loops: its points in the order they pair, the first not repeated,
/// and the direction the sheet leaves it in at each (at the last loop, back into the sheet).
#[derive(Clone, Copy, Debug)]
pub struct RowEnd<'a> {
    /// The points.
    pub points: &'a [[f64; 3]],
    /// The leaving directions.
    pub leaves: &'a [[f64; 3]],
}

impl RowEnd<'_> {
    /// The loop read, and the one way it is left. `None` where the sheet leaves it no one way.
    fn read(self) -> Option<(Read, [f64; 3])> {
        if self.points.len() != self.leaves.len() {
            return None;
        }
        let found = Read::of(self.points)?;
        let sum = self
            .leaves
            .iter()
            .filter_map(|&w| unit(w))
            .fold([0.0; 3], plus);
        let mean = times(sum, 1.0 / self.leaves.len() as f64);
        let way = unit(mean).filter(|_| length(mean) > ONE_WAY)?;
        Some((found, way))
    }
}

/// Whether the sheet between the ends `a` and `b` of a paired row is turned inside out on its way,
/// because it is a U between two rims side by side that open the same way.
///
/// Seen along the way it runs, a tube keeps its way round. It leaves `a` along `a`'s leaving
/// direction and reaches `b` against `b`'s. So the area vectors, taken along the leaving
/// directions, must have opposite signs. Equal signs are right only where the sheet rolls over all
/// round: where one loop goes round the other's middle, seen along its own leaving direction.
///
/// `false` where an end is left no one way or encloses no clear area. No size enters.
#[must_use]
pub fn folds_back(a: RowEnd<'_>, b: RowEnd<'_>) -> bool {
    let (Some((a, way_a)), Some((b, way_b))) = (a.read(), b.read()) else {
        return false;
    };
    let (along_a, along_b) = (dot(a.area, way_a), dot(b.area, way_b));
    if along_a.abs() <= a.area_error || along_b.abs() <= b.area_error {
        return false;
    }
    (along_a > 0.0) == (along_b > 0.0)
        && !a.goes_round(b.middle, way_a)
        && !b.goes_round(a.middle, way_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(radius: f64, middle: [f64; 3], tilt: f64, phase: f64) -> Vec<[f64; 3]> {
        let (st, ct) = det::sin_cos(tilt);
        (0..LOOP_SAMPLES)
            .map(|j| {
                let (s, c) = det::sin_cos(TAU * (j as f64 / LOOP_SAMPLES as f64 + phase));
                plus(middle, [radius * c * ct, radius * s, -radius * c * st])
            })
            .collect()
    }

    fn backwards(mut p: Vec<[f64; 3]>) -> Vec<[f64; 3]> {
        p.reverse();
        p
    }

    fn near(a: f64, b: f64, tol: f64) -> bool {
        let d = wrapped(a - b);
        d.min(1.0 - d) <= tol
    }

    #[test]
    fn a_turned_ring_starts_where_it_was_turned_from() {
        let a = ring(40.0, [0.0; 3], 0.0, 0.0);
        for phase in [0.0, 0.001, 0.37, 0.93] {
            let b = ring(55.0, [3.0, -2.0, 25.0], 0.0, phase);
            let m = match_loops(&a, &b).unwrap();
            assert!(!m.reversed && near(m.start, -phase, 1e-9), "{phase}: {m:?}");
            let m = match_loops(&a, &backwards(b)).unwrap();
            // the last sample is one step before the first
            assert!(
                m.reversed && near(m.start, phase - 1.0 / LOOP_SAMPLES as f64, 1e-9),
                "{phase}: {m:?}"
            );
        }
    }

    #[test]
    fn a_ring_inside_another_keeps_its_way_round_whatever_its_height_and_tilt() {
        let inner = ring(40.0, [0.0; 3], 0.0, 0.0);
        let deg = TAU / 360.0;
        for (middle, tilts) in [
            ([10.0, 0.0, 0.3], [-5.0, 1.0, 5.0]),
            ([10.0, 0.0, 5.0], [-30.0, -20.0, 30.0]),
            ([2.0, 0.0, 0.01], [-1.0, 0.0, 1.0]),
        ] {
            for tilt in tilts {
                let outer = ring(65.0, middle, tilt * deg, 0.0);
                let m = match_loops(&inner, &outer).unwrap();
                assert!(
                    !m.reversed && near(m.start, 0.0, 1e-9),
                    "{middle:?} {tilt}: {m:?}"
                );
            }
        }
    }

    #[test]
    fn an_elbow_past_a_right_angle_keeps_its_way_round() {
        let a = ring(40.0, [0.0; 3], 0.0, 0.0);
        let b = ring(40.0, [150.0, 0.0, 100.0], TAU / 3.0, 0.0);
        assert!(!match_loops(&a, &b).unwrap().reversed);
        assert!(match_loops(&a, &backwards(b)).unwrap().reversed);
    }

    #[test]
    fn a_wavy_loop_round_a_ring_does_not_turn_with_its_height() {
        let a = ring(40.0, [0.0; 3], 0.0, 0.0);
        for up in [-0.05, -0.001, 0.001, 0.05, 8.0] {
            let b: Vec<[f64; 3]> = (0..LOOP_SAMPLES)
                .map(|j| {
                    let t = TAU * j as f64 / LOOP_SAMPLES as f64;
                    let (s, c) = det::sin_cos(t);
                    [
                        60.0 * c + 0.5,
                        60.0 * s,
                        6.0 * det::cos(2.0 * t) + 1.2 * c + up,
                    ]
                })
                .collect();
            assert!(!match_loops(&a, &b).unwrap().reversed, "{up}");
        }
    }

    #[test]
    fn a_row_of_loops_pairs_through_the_one_before() {
        let rings = [
            ring(40.0, [0.0; 3], 0.0, 0.0),
            backwards(ring(45.0, [0.0, 0.0, 20.0], 0.0, 0.2)),
            ring(50.0, [0.0, 0.0, 40.0], 0.0, 0.7),
        ];
        let one = match_loops(&rings[0], &rings[1]).unwrap();
        let two = one.then(match_loops(&rings[1], &rings[2]).unwrap());
        let direct = match_loops(&rings[0], &rings[2]).unwrap();
        assert!(
            two.reversed == direct.reversed && near(two.start, direct.start, 1e-9),
            "{two:?} {direct:?}"
        );
        assert!(near(one.pairing_share(one.share(0.3)), 0.3, 1e-12));
    }

    #[test]
    fn the_seam_is_the_held_vertex_or_the_nearest_sharpest_corner() {
        let row = [
            Placement::AS_GIVEN,
            Placement {
                start: 0.5,
                reversed: true,
            },
        ];
        assert_eq!(common_seam(&row, (0, 0.25), &[]), (0, 0.25));
        let c = |of, share, turn| Corner { of, share, turn };
        // too small a turn is no corner
        assert_eq!(common_seam(&row, (0, 0.25), &[c(1, 0.1, 0.01)]), (0, 0.25));
        // 0.3 of the second loop is 0.2 of the pairing, 0.9 is 0.6
        let two = [c(1, 0.9, 1.5), c(1, 0.3, 1.49), c(0, 0.25, 0.5)];
        assert_eq!(common_seam(&row, (0, 0.25), &two), (1, 0.3));
        // 0.35 and 0.15 of the pairing are as near: the first along the held loop, in any order
        // and with the row run either way
        let (on, back) = (c(1, 0.15, 1.5), c(1, 0.35, 1.5));
        assert_eq!(common_seam(&row, (0, 0.25), &[on, back]), (1, 0.15));
        assert_eq!(common_seam(&row, (0, 0.25), &[back, on]), (1, 0.15));
        let turned = row.map(|p| Placement {
            start: p.share(0.5),
            reversed: !p.reversed,
        });
        assert_eq!(common_seam(&turned, (0, 0.25), &[back, on]), (1, 0.15));
    }

    /// Two rims that open upwards, paired the same way round. Side by side the sheet between them
    /// folds, at one height or two and at any size. One round the other or above it, it does not.
    /// Nor where the far rim opens downwards, or is left outwards in its own plane.
    #[test]
    fn only_rims_side_by_side_that_open_one_way_fold() {
        for size in [0.01, 1.0, 100.0] {
            let rim = |r: f64, m: [f64; 3]| ring(r * size, times(m, size), 0.0, 0.0);
            let up = vec![[0.0, 0.0, 1.0]; LOOP_SAMPLES];
            let down = vec![[0.0, 0.0, -1.0]; LOOP_SAMPLES];
            let near = rim(20.0, [0.0; 3]);
            let folds = |far: &[[f64; 3]], leaves: &[[f64; 3]]| {
                let end = |points, leaves| RowEnd { points, leaves };
                let (a, b) = (end(near.as_slice(), up.as_slice()), end(far, leaves));
                assert_eq!(folds_back(a, b), folds_back(b, a), "{size}: either order");
                folds_back(a, b)
            };
            for height in [0.0, 30.0, -30.0] {
                let beside = rim(20.0, [100.0, 0.0, height]);
                assert!(folds(&beside, &up), "{size} {height}");
                // the way round a U needs
                assert!(!folds(&backwards(beside.clone()), &up), "{size} {height}");
                assert!(!folds(&beside, &down), "{size} {height}");
                let flat: Vec<[f64; 3]> = rim(1.0, [0.0; 3]);
                assert!(!folds(&beside, &flat), "{size} {height}");
                for (r, aside) in [(40.0, 5.0), (20.0, 0.0), (8.0, 3.0)] {
                    assert!(
                        !folds(&rim(r, [aside, 0.0, height]), &up),
                        "{size} {height} {r}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_loop_of_no_length_has_no_match() {
        let a = ring(1.0, [0.0; 3], 0.0, 0.0);
        assert_eq!(match_loops(&a, &[[1.0; 3]; 8]), None);
        assert_eq!(match_loops(&a, &[[f64::NAN; 3]; 8]), None);
    }
}
