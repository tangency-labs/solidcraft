//! Where two planar curve segments cross, found on the curves themselves. Two outlines a few
//! micrometres apart (the joined letters of a cursive word) lie nearer to each other than the
//! chords drawn for them do to either, so their chords cross where they do not, and miss where
//! they do.

use crate::prelude::*;
use cad_values::{MAX_BEZIER_CTRL, Seg2, Vec2};

/// Pairs of pieces looked at before two segments are left undecided. Segments that cross at
/// 0.001 rad are settled within a few dozen; a touch or a shared stretch never is.
const MAX_PAIRS: usize = 256;

/// The control points of a segment whose curve lies within their hull: any but an arc, and a
/// conic of a weight that is not positive.
#[derive(Clone, Copy)]
struct Hull {
    points: [Vec2; MAX_BEZIER_CTRL],
    len: usize,
}

impl Hull {
    fn of(seg: &Seg2) -> Option<Hull> {
        let filled = |from: &[Vec2]| {
            let mut points = [Vec2::ZERO; MAX_BEZIER_CTRL];
            for (to, p) in points.iter_mut().zip(from) {
                *to = *p;
            }
            Hull {
                points,
                len: from.len(),
            }
        };
        let hull = match *seg {
            Seg2::Line { a, b } => filled(&[a, b]),
            Seg2::Cubic { p0, p1, p2, p3 } => filled(&[p0, p1, p2, p3]),
            Seg2::Conic { a, apex, b, w } if w > 0.0 && w.is_finite() => filled(&[a, apex, b]),
            Seg2::Bezier { n, ref p } => filled(p.get(..=usize::from(n))?),
            Seg2::Conic { .. } | Seg2::Arc { .. } => return None,
        };
        hull.iter().all(Vec2::is_finite).then_some(hull)
    }

    fn iter(&self) -> impl Iterator<Item = Vec2> + Clone + '_ {
        self.points.iter().take(self.len).copied()
    }

    /// The sides of the control polygon: every tangent of the curve is a positive combination
    /// of them.
    fn sides(&self) -> impl Iterator<Item = Vec2> + Clone + '_ {
        self.iter().zip(self.iter().skip(1)).map(|(p, q)| q - p)
    }

    /// The direction from the first control point to the last (x where they coincide).
    fn along(&self) -> Vec2 {
        let mut ends = self.iter();
        let first = ends.next().unwrap_or(Vec2::ZERO);
        let last = ends.last().unwrap_or(first);
        (last - first).normalized().unwrap_or(Vec2::new(1.0, 0.0))
    }

    /// The largest coordinate, for the size of the rounding.
    fn size(&self) -> f64 {
        self.iter()
            .fold(0.0, |m: f64, p| m.max(p.x.abs()).max(p.y.abs()))
    }

    fn extent(&self, axis: Vec2) -> (f64, f64) {
        self.iter()
            .map(|p| p.dot(axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                (lo.min(d), hi.max(d))
            })
    }
}

/// Whether a line along or square to either curve's ends separates the two hulls by more than
/// `round`.
fn apart(a: &Hull, b: &Hull, round: f64) -> bool {
    [a.along(), b.along()]
        .into_iter()
        .flat_map(|d| [d, d.perp()])
        .any(|axis| {
            let ((a0, a1), (b0, b1)) = (a.extent(axis), b.extent(axis));
            a1 + round < b0 || b1 + round < a0
        })
}

/// Whether every tangent of one curve turns the same way to every tangent of the other. Two
/// such curves cross once at most: the chords between two crossings would be one vector, and
/// each is a positive combination of its curve's tangents.
fn cross_once_at_most(a: &Hull, b: &Hull) -> bool {
    let mut turn = 0.0;
    for d in a.sides().filter(|d| d.len2() > 0.0) {
        for e in b.sides().filter(|e| e.len2() > 0.0) {
            let c = d.cross(e);
            // Else not told from parallel (or not a number).
            let turns = c.abs() > 1e-12 * d.len() * e.len();
            if !turns || c * turn < 0.0 {
                return false;
            }
            turn = c;
        }
    }
    turn != 0.0
}

/// Whether `a` and `b` share an end (to within `tol`) and leave it along one line (to within
/// `angle`), as the pieces of a smooth outline do: they touch there, which
/// [`curve_crossings`] does not settle.
#[must_use]
pub fn joined_smoothly(a: &Seg2, b: &Seg2, tol: f64, angle: f64) -> bool {
    let ends = |s: &Seg2| [(s.start(), s.start_tangent()), (s.end(), s.end_tangent())];
    let along = |d: Vec2, e: Vec2| d.cross(e).abs() <= angle * d.len() * e.len();
    ends(a).into_iter().any(|(p, d)| {
        ends(b)
            .into_iter()
            .any(|(q, e)| p.dist(q) <= tol && along(d, e))
    })
}

/// Whether `a`, looked at in quarters between its ends, lies within `tol` of `b`. The ends are left
/// out: two pieces joined at one corner can each end up to the tolerance from it, on either side.
#[must_use]
pub fn runs_within(a: &Seg2, b: &Seg2, tol: f64) -> bool {
    [0.25, 0.5, 0.75]
        .into_iter()
        .all(|t| b.distance_to(a.point_at(t)) <= tol)
}

/// What [`meeting`] finds of two segments.
enum Meeting {
    /// The point both pass through.
    At(Vec2),
    /// Not within both, or not found: smaller pieces tell.
    Open,
    /// They meet at so flat an angle that rounding moves the point further than asked for, and
    /// smaller pieces meet at the same angle.
    Vague,
}

/// The point both segments pass through, by Newton's method from their middles: within both,
/// met to within `round`, and known along them to within `tol`.
fn meeting(a: &Seg2, b: &Seg2, round: f64, tol: f64) -> Meeting {
    let (mut t, mut s) = (0.5, 0.5);
    for _ in 0..30 {
        let (p, q) = (a.point_at(t), b.point_at(s));
        let gap = p - q;
        let (da, db) = (a.derivative(t), b.derivative(s));
        let turn = da.cross(db);
        let (dt, ds) = (-gap.cross(db) / turn, -gap.cross(da) / turn);
        if !(dt.is_finite() && ds.is_finite()) {
            return Meeting::Open;
        }
        if gap.len() <= round {
            // How far rounding moves the crossing along each curve, by the angle they meet at.
            let within = |x: f64, other: Vec2| {
                let slack = (round * other.len() / turn.abs()).max(1e-9);
                (-slack..=1.0 + slack).contains(&x)
            };
            return if !(within(t, db) && within(s, da)) {
                Meeting::Open
            } else if round * da.len() * db.len() <= tol * turn.abs() {
                Meeting::At(p)
            } else {
                Meeting::Vague
            };
        }
        t += dt;
        s += ds;
        // Far outside both: the pieces are cut smaller instead.
        if !(t.abs() < 8.0 && s.abs() < 8.0) {
            return Meeting::Open;
        }
    }
    Meeting::Open
}

/// Every point where `a` and `b` cross or one ends on the other. `None` where that is not
/// settled to within `tol`: they touch, run along each other, or one of them is an arc.
#[must_use]
pub fn curve_crossings(a: &Seg2, b: &Seg2, tol: f64) -> Option<Vec<Vec2>> {
    let (whole_a, whole_b) = (Hull::of(a)?, Hull::of(b)?);
    let round = 64.0 * f64::EPSILON * whole_a.size().max(whole_b.size());
    let mut found: Vec<Vec2> = Vec::new();
    let mut pairs = vec![(*a, *b)];
    let mut looked_at = 0;
    while let Some((x, y)) = pairs.pop() {
        looked_at += 1;
        if looked_at > MAX_PAIRS {
            return None;
        }
        let (hx, hy) = (Hull::of(&x)?, Hull::of(&y)?);
        if apart(&hx, &hy, round) {
            continue;
        }
        let met = if cross_once_at_most(&hx, &hy) {
            meeting(&x, &y, round, tol)
        } else {
            Meeting::Open
        };
        if matches!(met, Meeting::Vague) {
            return None;
        }
        if let Meeting::At(p) = met {
            // A crossing where the pieces were cut belongs to the pieces on both sides.
            if found.iter().all(|q| q.dist(p) > 1e-9) {
                found.push(p);
            }
            continue;
        }
        let ((x0, x1), (y0, y1)) = (x.split_half(), y.split_half());
        pairs.extend([(x1, y1), (x1, y0), (x0, y1), (x0, y0)]);
    }
    Some(found)
}

/// Whether the points `chords`, where two polylines cross, stand for `curves`, where the curves
/// they sample cross: as many of them, and each off by no more than `reach` and by less than half
/// the way to the next crossing in `all` (every curve crossing of the drawing, sorted by x), so the
/// crossings keep their places among each other. Points within `tol` of each other are one.
#[must_use]
pub fn chords_stand_for(
    curves: &[Vec2],
    chords: &[Vec2],
    all: &[Vec2],
    reach: f64,
    tol: f64,
) -> bool {
    if curves.len() != chords.len() {
        return false;
    }
    let mut left: Vec<Option<Vec2>> = chords.iter().copied().map(Some).collect();
    curves.iter().all(|x| {
        let nearest = left
            .iter_mut()
            .filter_map(|q| {
                let off = (*q)?.dist(*x);
                Some((q, off))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((taken, off)) = nearest else {
            return false;
        };
        *taken = None;
        let from = all.partition_point(|y| y.x < x.x - 2.0 * off);
        off <= reach
            && !all
                .iter()
                .skip(from)
                .take_while(|y| y.x <= x.x + 2.0 * off)
                .any(|y| (tol..=2.0 * off).contains(&y.dist(*x)))
    })
}

/// Whether `seg` only touches the line through `a` and `b`: it comes within `tol` of the line and
/// goes no further than `tol` past it. A curve whose tangent is the line, a hair over or short of
/// it, does this; one that crosses it goes further on both sides.
#[must_use]
pub fn touches_line(seg: &Seg2, a: Vec2, b: Vec2, tol: f64) -> bool {
    let Some(side) = (b - a).normalized().map(Vec2::perp) else {
        return false;
    };
    [side, side * -1.0]
        .into_iter()
        .any(|to| !reaches(seg, a, to, tol) && reaches(seg, a, to, -tol))
}

/// Whether some point of `seg` lies more than `height` from `origin` towards `to`. Also true where
/// that is not settled: an arc, or a curve that runs along that very level.
fn reaches(seg: &Seg2, origin: Vec2, to: Vec2, height: f64) -> bool {
    let over = |p: Vec2| (p - origin).dot(to) > height;
    let mut pieces = vec![*seg];
    let mut looked_at = 0;
    while let Some(piece) = pieces.pop() {
        looked_at += 1;
        let Some(hull) = Hull::of(&piece) else {
            return true;
        };
        if !hull.iter().any(over) {
            continue;
        }
        if over(piece.start()) || over(piece.end()) || looked_at > MAX_PAIRS {
            return true;
        }
        let (x, y) = piece.split_half();
        pieces.extend([x, y]);
    }
    false
}

/// The box round the control points of `seg`, which holds the curve and every chord of it.
/// `None` where [`curve_crossings`] takes no such segment.
#[must_use]
pub fn control_box(seg: &Seg2) -> Option<crate::Aabb2> {
    Hull::of(seg).map(|h| h.iter().collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// The parabola over `x0..x1` with these control heights: x is linear in its parameter.
    fn parabola(x0: f64, x1: f64, h: [f64; 3]) -> Seg2 {
        Seg2::Conic {
            a: Vec2::new(x0, h[0]),
            apex: Vec2::new(0.5 * (x0 + x1), h[1]),
            b: Vec2::new(x1, h[2]),
            w: 1.0,
        }
    }

    /// Two parabolas over 0..2 whose heights differ by k (x - 0.5)(x - 0.51): the crossings are
    /// at 0.5 and 0.51 by construction, and between them the curves are k * 2.5e-5 apart.
    #[test]
    fn curve_crossings_of_near_parallel_parabolas_are_the_roots_of_their_difference() {
        for k in [1.0, 0.1] {
            // The Bernstein heights over 0..2 of k (x² - 1.01 x + 0.255).
            let base = parabola(0.0, 2.0, [0.0, 0.03, 0.01]);
            let c = 0.255 * k;
            let other = parabola(
                0.0,
                2.0,
                [c, 0.03 + c - 1.01 * k, 0.01 + c + (4.0 - 2.02) * k],
            );
            let mut at: Vec<f64> = curve_crossings(&base, &other, 1e-6)
                .unwrap()
                .iter()
                .map(|p| p.x)
                .collect();
            at.sort_by(f64::total_cmp);
            assert_eq!(at.len(), 2, "{at:?}");
            assert!(
                (at[0] - 0.5).abs() < 1e-9 && (at[1] - 0.51).abs() < 1e-9,
                "{at:?}"
            );
        }
    }

    /// A curve and its copy raised by 0.001 keep that gap all along, as near as chords of
    /// sketch curves stray from them: they do not cross.
    #[test]
    fn curve_crossings_of_curves_that_keep_apart_are_none() {
        let low = parabola(0.0, 2.0, [0.0, 0.05, 0.0]);
        let high = parabola(0.0, 2.0, [0.001, 0.051, 0.001]);
        assert_eq!(curve_crossings(&low, &high, 1e-6), Some(Vec::new()));
    }

    /// A line meets each kind of segment where its height says; a touch, a shared stretch and an
    /// arc are not settled.
    #[test]
    fn curve_crossings_with_a_line_and_what_is_not_settled() {
        // y = x (2 - x) / 2 is 0.375 at x = 0.5 and 1.5.
        let conic = parabola(0.0, 2.0, [0.0, 1.0, 0.0]);
        let level = |y: f64| Seg2::Line {
            a: Vec2::new(-1.0, y),
            b: Vec2::new(3.0, y),
        };
        let mut at = curve_crossings(&conic, &level(0.375), 1e-6).unwrap();
        at.sort_by(|p, q| p.x.total_cmp(&q.x));
        assert_eq!(at.len(), 2);
        assert!(at[0].dist(Vec2::new(0.5, 0.375)) < 1e-12);
        assert!(at[1].dist(Vec2::new(1.5, 0.375)) < 1e-12);
        assert_eq!(curve_crossings(&conic, &level(0.6), 1e-6), Some(Vec::new()));
        // Its top is at 0.5.
        assert_eq!(curve_crossings(&conic, &level(0.5), 1e-6), None);
        assert_eq!(curve_crossings(&conic, &conic, 1e-6), None);
        let arc = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 1.0,
            start: 0.0,
            sweep: 1.0,
        };
        assert_eq!(curve_crossings(&conic, &arc, 1e-6), None);
        let hostile = parabola(0.0, f64::NAN, [0.0, 1.0, 0.0]);
        assert_eq!(curve_crossings(&conic, &hostile, 1e-6), None);
    }

    /// Two lines through (0, 0) whose directions differ by the angle 1e-9 at coordinates of 1e6:
    /// rounding (64 eps * 1e6 = 1.4e-8) moves where they cross by up to 1.4e-8 / 1e-9 = 14 along
    /// them. That is no point to within 1e-3; to within 100 it is. The conic's straight control
    /// polygon makes it one of the two lines.
    #[test]
    fn curve_crossings_known_less_well_than_asked_for_are_not_settled() {
        let flat = parabola(-1e6, 1e6, [0.0, 0.0, 0.0]);
        let line = Seg2::Line {
            a: Vec2::new(-1e6, -1e-3),
            b: Vec2::new(1e6, 1e-3),
        };
        assert_eq!(curve_crossings(&flat, &line, 1e-3), None);
        let at = curve_crossings(&flat, &line, 100.0).unwrap();
        assert_eq!(at.len(), 1);
        assert!(at[0].x.abs() < 100.0, "{at:?}");
    }

    /// y = 4e-6 x (2 - x) / 2 rises 2e-6 above the chord it shares its ends with.
    #[test]
    fn a_curve_runs_within_its_chord_only_where_it_stays_that_near() {
        let flat = parabola(0.0, 2.0, [0.0, 4e-6, 0.0]);
        let chord = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(2.0, 0.0),
        };
        assert!(runs_within(&flat, &chord, 3e-6));
        assert!(!runs_within(&flat, &chord, 1e-6));
    }

    /// A line and an arc that starts where it ends, along it, are joined smoothly; turned by
    /// 0.1 they are not, nor 1 apart.
    #[test]
    fn segments_joined_smoothly_share_an_end_and_its_direction() {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        };
        let first = line([0.0, 0.0], [1.0, 0.0]);
        assert!(joined_smoothly(
            &first,
            &parabola(1.0, 3.0, [0.0, 0.0, 1.0]),
            1e-6,
            1e-6
        ));
        assert!(!joined_smoothly(
            &first,
            &line([1.0, 0.0], [2.0, 0.1]),
            1e-6,
            1e-6
        ));
        assert!(!joined_smoothly(
            &first,
            &line([2.0, 0.0], [3.0, 0.0]),
            1e-6,
            1e-6
        ));
    }

    /// y = x (2 - x) / 2 has its top, 0.5, at x = 1: a level line there, or 1e-6 under it, is
    /// touched; one 0.1 under it is crossed, and one 0.1 over it is not reached.
    #[test]
    fn a_curve_touches_a_line_it_neither_crosses_nor_misses() {
        let conic = parabola(0.0, 2.0, [0.0, 1.0, 0.0]);
        let touches = |y: f64| touches_line(&conic, Vec2::new(-1.0, y), Vec2::new(3.0, y), 1e-5);
        assert!(touches(0.5));
        assert!(touches(0.5 - 1e-6));
        assert!(touches(0.5 + 1e-6));
        assert!(!touches(0.4));
        assert!(!touches(0.6));
    }

    /// Crossings at x = 0 and x = 1. Chords crossing 0.001 from each stand for them; one of them
    /// missing, or 0.02 off (past the reach of 0.01), does not. With a third crossing at x = 0.0015,
    /// 0.001 is more than half the way to it.
    #[test]
    fn chord_crossings_stand_for_the_curves_only_near_and_in_their_places() {
        let at = |x: f64| Vec2::new(x, 0.0);
        let curves = [at(0.0), at(1.0)];
        let all = [at(0.0), at(1.0)];
        let stand =
            |chords: &[Vec2], all: &[Vec2]| chords_stand_for(&curves, chords, all, 0.01, 1e-5);
        assert!(stand(&[at(1.001), at(-0.001)], &all));
        assert!(!stand(&[at(-0.001)], &all));
        assert!(!stand(&[at(-0.001), at(1.02)], &all));
        assert!(!stand(
            &[at(-0.001), at(1.001)],
            &[at(0.0), at(0.0015), at(1.0)]
        ));
    }
}
