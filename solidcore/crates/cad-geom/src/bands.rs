//! The measures that tell two bands of facets round one axis (cylinders or cones) from one sphere
//! or torus through the three circles bounding them: which facets are in which row, how far each row
//! turns, how far the steps of the mesh round the axis would have it turn, and which rows of a stack
//! of them are a round.

use std::ops::Range;

use crate::analytic::Analytic;
use crate::det;
use crate::vector::dot;

/// The furthest the middle of a side of `facets` is from `on`.
#[must_use]
pub fn middle_off(facets: impl IntoIterator<Item = [[f64; 3]; 3]>, on: &Analytic) -> f64 {
    facets
        .into_iter()
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .map(|(p, q)| {
            let middle = [
                (p[0] + q[0]) * 0.5,
                (p[1] + q[1]) * 0.5,
                (p[2] + q[2]) * 0.5,
            ];
            on.signed_distance(middle).abs()
        })
        .fold(0.0, f64::max)
}

/// The two circles round the line through `origin` along the unit `axis` that every one of `points`
/// is on within `tol`, each as its height along the axis and its radius. `None` when they are on
/// more, or on one.
#[must_use]
pub fn two_circles(
    points: impl IntoIterator<Item = [f64; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<[(f64, f64); 2]> {
    let mut found: Vec<(f64, f64)> = Vec::new();
    for p in points {
        let (h, r) = meridian(p, origin, axis);
        if !found
            .iter()
            .any(|&(a, b)| (a - h).abs() <= tol && (b - r).abs() <= tol)
        {
            if found.len() == 2 {
                return None;
            }
            found.push((h, r));
        }
    }
    found.try_into().ok()
}

/// The positions in `facets` of the facets of each of two rows round the line through `origin` along
/// the unit `axis`: their corners are on three circles round it within `tol`, and each facet runs
/// from one row's circle to its other. `None` when they are not two such rows. Unlike the sharpest
/// edge between them, this finds the rows of a mesh whose steps round the axis bend more than the
/// rim the rows share.
#[must_use]
pub fn two_rows(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<[Vec<usize>; 2]> {
    let mut circles: Vec<(f64, f64)> = Vec::new();
    let mut rows: Vec<((usize, usize), Vec<usize>)> = Vec::new();
    for (i, facet) in facets.into_iter().enumerate() {
        let mut on = [0; 3];
        for (circle, corner) in on.iter_mut().zip(facet) {
            let (h, r) = meridian(corner, origin, axis);
            let known = circles
                .iter()
                .position(|&(a, b)| (a - h).abs() <= tol && (b - r).abs() <= tol);
            *circle = match known {
                Some(k) => k,
                None if circles.len() < 3 => {
                    circles.push((h, r));
                    circles.len() - 1
                }
                None => return None,
            };
        }
        let [a, b, c] = on;
        let between = (a.min(b).min(c), a.max(b).max(c));
        if between.0 == between.1 || on.iter().any(|&k| k != between.0 && k != between.1) {
            return None;
        }
        match rows.iter_mut().find(|(circles, _)| *circles == between) {
            Some((_, row)) => row.push(i),
            None => rows.push((between, vec![i])),
        }
    }
    let [(_, first), (_, second)] = <[_; 2]>::try_from(rows).ok()?;
    Some([first, second])
}

/// Whether a facet of `past`, on the far side of one of a band's two `circles` ([`two_circles`]),
/// leads on to a circle as far from that one as the band's other circle is, and not straight ahead:
/// the two rows then turn by equal angles about one centre, as the rows of a round do. A row ending
/// on the axis counts, a flat facet does not.
#[must_use]
pub fn turns_on_alike(
    circles: [(f64, f64); 2],
    past: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> bool {
    let [p, q] = circles;
    past.into_iter().any(|facet| {
        let corners = facet.map(|v| meridian(v, origin, axis));
        [(p, q), (q, p)].into_iter().any(|(shared, other)| {
            let mut off = corners
                .into_iter()
                .filter(|c| (c.0 - shared.0).abs() > tol || (c.1 - shared.1).abs() > tol);
            let (Some(next), None) = (off.next(), off.next()) else {
                return false;
            };
            let chord = |to: (f64, f64)| {
                let (up, out) = (to.0 - shared.0, to.1 - shared.1);
                (up * up + out * out).sqrt()
            };
            // where the next circle would be if the band ran straight on
            let ahead = (2.0 * shared.0 - other.0, 2.0 * shared.1 - other.1);
            // each end of a chord is held to its circle within `tol`, so equal ones differ by twice
            // that at most
            (next.0 - shared.0).abs() > tol
                && (chord(next) - chord(other)).abs() <= 2.0 * tol
                && ((next.0 - ahead.0).abs() > 2.0 * tol || (next.1 - ahead.1).abs() > 2.0 * tol)
        })
    })
}

/// Half the widest angle that a side of `facets` turns round the line through `origin` along the
/// unit `axis`, of the sides on a circle round it (both ends at one height and radius within `tol`):
/// half the coarsest step round the axis. `None` when no side is on such a circle.
#[must_use]
pub fn half_step(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<f64> {
    facets
        .into_iter()
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .filter_map(|(p, q)| {
            let ((h0, r0), (h1, r1)) = (meridian(p, origin, axis), meridian(q, origin, axis));
            if (h1 - h0).abs() > tol || (r1 - r0).abs() > tol || r0.min(r1) <= tol {
                return None;
            }
            let chord = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            Some(det::asin((dot(chord, chord).sqrt() / (r0 + r1)).min(1.0)))
        })
        .reduce(f64::max)
}

/// The circles of two rows of facets that share one, each a height and a radius ([`two_circles`]):
/// the first row's other circle, the shared one (the nearest two), and the second row's other one.
#[must_use]
pub fn in_a_row(first: [(f64, f64); 2], second: [(f64, f64); 2]) -> [(f64, f64); 3] {
    let apart = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
    let [a, b] = first;
    let [c, d] = second;
    [[a, b, d], [b, a, d], [a, b, c], [b, a, c]]
        .into_iter()
        .zip([c, c, d, d])
        .min_by(|(x, near_x), (y, near_y)| apart(x[1], *near_x).total_cmp(&apart(y[1], *near_y)))
        .map_or([a, b, d], |(circles, _)| circles)
}

/// How far the middle one of three `circles` round one axis, each a height and a radius, is from the
/// ball centred on that axis that the outer two are on. Any three circles are on some torus, but
/// only those of a ball are on one ball. `None` when no one ball has the outer two.
#[must_use]
pub fn off_ball([p, m, q]: [(f64, f64); 3]) -> Option<f64> {
    let up = q.0 - p.0;
    // the centre's height above the first circle, as far from both outer ones
    let centre = (up * up + q.1 * q.1 - p.1 * p.1) / (2.0 * up);
    let from_centre = |c: (f64, f64)| {
        let h = c.0 - p.0 - centre;
        (h * h + c.1 * c.1).sqrt()
    };
    // the two distances' difference from that of their squares: from the far centre of outer circles
    // level but for rounding, the distances themselves round to one number
    let h = m.0 - p.0;
    let squares = h * (h - 2.0 * centre) + (m.1 - p.1) * (m.1 + p.1);
    let off = squares.abs() / (from_centre(m) + from_centre(p));
    off.is_finite().then_some(off)
}

/// How far the middle one of three `circles` round one axis, each a height and a radius, is from the
/// round that goes on smoothly at the first from a face of unit `normal` there ([`rim_normal`]) and
/// ends at the last. Three circles alone are on some torus, but only a rounded edge's are on the one
/// its neighbour runs into. `None` when that round is a straight line.
#[must_use]
pub fn off_smooth_round([p, m, q]: [(f64, f64); 3], normal: (f64, f64)) -> Option<f64> {
    let (up, out) = (q.0 - p.0, q.1 - p.1);
    // the centre is on the normal, as far from the last circle as from the first
    let to_centre = (up * up + out * out) / (2.0 * (normal.0 * up + normal.1 * out));
    let (h, r) = (m.0 - p.0, m.1 - p.1);
    let (from_h, from_r) = (h - normal.0 * to_centre, r - normal.1 * to_centre);
    // from the squares, as in off_ball: the centre is as far off when the last circle is straight ahead
    let squares = h * h + r * r - 2.0 * to_centre * (normal.0 * h + normal.1 * r);
    let off = squares.abs() / ((from_h * from_h + from_r * from_r).sqrt() + to_centre.abs());
    off.is_finite().then_some(off)
}

/// The unit normal, along the unit `axis` and away from it, that `normal_at` gives where a side of
/// `facet` is on `circle` (a height and a radius round the line through `origin`) within `tol`.
/// `None` when no side is on it, or the normal there points round the axis.
#[must_use]
pub fn rim_normal(
    facet: [[f64; 3]; 3],
    circle: (f64, f64),
    normal_at: impl Fn([f64; 3]) -> [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<(f64, f64)> {
    let mut on = facet.into_iter().filter(|&p| {
        let (h, r) = meridian(p, origin, axis);
        (h - circle.0).abs() <= tol && (r - circle.1).abs() <= tol
    });
    let (Some(p), Some(_)) = (on.next(), on.next()) else {
        return None;
    };
    let normal = normal_at(p);
    let (h, r) = meridian(p, origin, axis);
    let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let along = dot(normal, axis);
    let away = (dot(normal, v) - along * h) / r;
    let length = (along * along + away * away).sqrt();
    // a face round the same axis has all of its normal in this half-plane
    (length > 0.5).then(|| (along / length, away / length))
}

/// The height of `p` along the unit `axis` from `origin`, and its distance from that line.
fn meridian(p: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> (f64, f64) {
    let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let h = dot(v, axis);
    let out = [v[0] - axis[0] * h, v[1] - axis[1] * h, v[2] - axis[2] * h];
    (h, dot(out, out).sqrt())
}

/// Half the angle an arc of `radius` turns between two circles round one axis, each a height and a
/// radius ([`two_circles`]): from the chord between them in the meridian half-plane.
#[must_use]
pub fn half_turn([(h0, r0), (h1, r1)]: [(f64, f64); 2], radius: f64) -> f64 {
    let (up, out) = (h1 - h0, r1 - r0);
    let chord = (up * up + out * out).sqrt();
    det::asin((chord / (2.0 * radius)).min(1.0))
}

/// A circle round an axis: its height along the axis and its radius.
pub type Circle = (f64, f64);

/// Rows of facets round one axis, each between two circles, each row going on where the one before
/// it ends ([`stack`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    /// The circles from one end to the other: row `i` runs from circle `i` to circle `i + 1`.
    pub circles: Vec<Circle>,
    /// Each facet's row, in the order the facets were given.
    pub row_of: Vec<usize>,
}

/// More circles than this are no stack: a coarse round has a few, and each corner is looked up
/// among them.
const MOST_CIRCLES: usize = 256;

/// The rows `facets` are in round the line through `origin` along the unit `axis`, circles told
/// apart to `tol`. `None` when some facet does not run from one circle to one other, or the rows do
/// not follow each other from one end to another (they fork, come apart, or close up as the rows of
/// a whole ring do).
#[must_use]
pub fn stack(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<Stack> {
    let mut found: Vec<Circle> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut span_of: Vec<usize> = Vec::new();
    for facet in facets {
        let mut at = [0_usize; 3];
        for (slot, p) in at.iter_mut().zip(facet) {
            let (h, r) = meridian(p, origin, axis);
            let known = found
                .iter()
                .position(|&(a, b)| (a - h).abs() <= tol && (b - r).abs() <= tol);
            *slot = if let Some(known) = known {
                known
            } else {
                if found.len() == MOST_CIRCLES {
                    return None;
                }
                found.push((h, r));
                found.len() - 1
            };
        }
        let [a, b, c] = at;
        let span = (a.min(b).min(c), a.max(b).max(c));
        if span.0 == span.1 || at.iter().any(|&i| i != span.0 && i != span.1) {
            return None;
        }
        let known = spans.iter().position(|&s| s == span).unwrap_or(spans.len());
        if known == spans.len() {
            spans.push(span);
        }
        span_of.push(known);
    }
    if spans.len() + 1 != found.len() {
        return None;
    }
    // from one end, along the rows
    let rows_at = |c: usize| spans.iter().filter(|s| s.0 == c || s.1 == c).count();
    let mut at = (0..found.len()).find(|&c| rows_at(c) == 1)?;
    let mut circles = vec![*found.get(at)?];
    let mut order: Vec<Option<usize>> = vec![None; spans.len()];
    for row in 0..spans.len() {
        let (place, span) = order
            .iter_mut()
            .zip(&spans)
            .find(|(place, span)| place.is_none() && (span.0 == at || span.1 == at))?;
        *place = Some(row);
        at = if span.0 == at { span.1 } else { span.0 };
        circles.push(*found.get(at)?);
    }
    let row_of = span_of
        .into_iter()
        .map(|s| order.get(s).copied().flatten())
        .collect::<Option<Vec<usize>>>()?;
    Some(Stack { circles, row_of })
}

/// What the rows of a [`Run`] make up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    /// Rows straight on from each other, or one row by itself: a cylinder, a cone or a flat ring.
    Straight,
    /// Rows turning by equal angles about one centre: a sphere or torus.
    Round,
    /// The flat disc that closes the stack on its axis.
    End,
}

/// Rows of a stack next to each other that are one face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The rows, by their place in the stack.
    pub rows: Range<usize>,
    /// What they make up.
    pub kind: RunKind,
}

impl Run {
    /// The circles that bound its rows, of the stack's `circles`.
    #[must_use]
    pub fn circles<'a>(&self, circles: &'a [Circle]) -> &'a [Circle] {
        circles
            .get(self.rows.start..=self.rows.end)
            .unwrap_or_default()
    }
}

/// Rows that bend less than this from one to the next (radians) go straight on: half a degree.
const BEND: f64 = std::f64::consts::PI / 360.0;

/// Rows that bend more than this from one to the next (radians, 63 degrees) are not a round's: one
/// goes round in six chords or more.
const SHARPEST: f64 = 1.1;

/// Chords whose lengths are nearer each other than this ratio turn alike on one arc.
const ALIKE: f64 = 1.02;

/// Bends whose sizes are nearer each other than this ratio are the same bend.
const SAME_BEND: f64 = 1.1;

/// How two rows meet at the circle they share.
#[derive(Clone, Copy)]
enum Joint {
    Apart,
    Straight,
    /// Equal chords, with the bend from one to the other.
    Alike(f64),
}

/// The rows between `circles` in the runs that are one face each, in order. Rows of equal chords
/// that bend alike turn by equal angles about one centre, so they are a round; the others are faces
/// of their own, but for a row of another length whose circles are on a round beside it (its last
/// row, cut short).
///
/// A row may be as long as those of the round it runs into, and so turn alike with the first of
/// them. The straight row a round is tangent to bends half as far into it as its rows do from one to
/// the next, so of two unequal bends beside each other the lesser is such a joint when it is half
/// the greater; otherwise either could be the round and the answer is `None`. Two rows alone, one of
/// them along the axis or square to it, are a shaft or a flat face and its chamfer.
///
/// `tol` is how well the circles are known.
#[must_use]
pub fn runs(circles: &[Circle], tol: f64) -> Option<Vec<Run>> {
    let steps: Vec<(f64, f64)> = circles
        .iter()
        .zip(circles.iter().skip(1))
        .map(|(a, b)| (b.0 - a.0, b.1 - a.1))
        .collect();
    let turns: Vec<f64> = steps
        .iter()
        .zip(steps.iter().skip(1))
        .map(|(a, b)| det::atan2(a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1))
        .collect();
    let slope = |step: &(f64, f64)| det::atan2(step.0.abs(), step.1.abs());
    // a ball's last row rises to its pole by half the angle it bends at its rim; a flat end not at all
    let closes = |c: Option<&Circle>, step: Option<&(f64, f64)>, turn: Option<&f64>| {
        c.is_some_and(|c| c.1 <= tol)
            && step.is_some_and(|s| slope(s) < turn.map_or(BEND, |t| 0.25 * t.abs()))
    };
    let first = closes(circles.first(), steps.first(), turns.first());
    let last = closes(circles.last(), steps.last(), turns.last());
    let is_end = |row: usize| (first && row == 0) || (last && row + 1 == steps.len());

    let joints: Vec<Joint> = turns
        .iter()
        .zip(steps.iter().zip(steps.iter().skip(1)))
        .enumerate()
        .map(|(i, (&turn, (a, b)))| {
            let (a, b) = (length(*a), length(*b));
            if is_end(i) || is_end(i + 1) {
                Joint::Apart
            } else if turn.abs() < BEND {
                Joint::Straight
            } else if turn.abs() <= SHARPEST
                && ((a - b).abs() <= 2.0 * tol || a.max(b) <= ALIKE * a.min(b))
            {
                Joint::Alike(turn)
            } else {
                Joint::Apart
            }
        })
        .collect();
    // a row belongs to one run: where the joints at its two ends disagree, one of them parts it
    let mut parted = vec![false; joints.len()];
    for (i, (a, b)) in joints.iter().zip(joints.iter().skip(1)).enumerate() {
        let part = match (*a, *b) {
            (Joint::Alike(a), Joint::Alike(b)) => {
                if a * b < 0.0 {
                    return None;
                }
                let (less, more) = (a.abs().min(b.abs()), a.abs().max(b.abs()));
                if more <= SAME_BEND * less {
                    continue;
                }
                if (more - 2.0 * less).abs() > 0.2 * less {
                    return None;
                }
                if a.abs() < b.abs() { i } else { i + 1 }
            }
            (Joint::Straight, Joint::Alike(_)) => i + 1,
            (Joint::Alike(_), Joint::Straight) => i,
            _ => continue,
        };
        if let Some(p) = parted.get_mut(part) {
            *p = true;
        }
    }

    let mut out: Vec<Run> = Vec::new();
    for row in 0..steps.len() {
        let next = row + 1;
        let joint = row
            .checked_sub(1)
            .filter(|&j| parted.get(j) == Some(&false))
            .and_then(|j| joints.get(j));
        let kind = match joint {
            Some(Joint::Straight) => Some(RunKind::Straight),
            Some(Joint::Alike(_)) => Some(RunKind::Round),
            Some(Joint::Apart) | None => None,
        };
        match (kind, out.last_mut()) {
            (Some(kind), Some(run)) if run.rows.len() == 1 || run.kind == kind => {
                run.rows.end = next;
                run.kind = kind;
            }
            _ => out.push(Run {
                rows: row..next,
                kind: if is_end(row) {
                    RunKind::End
                } else {
                    RunKind::Straight
                },
            }),
        }
    }
    let level = |row: usize| {
        steps
            .get(row)
            .map(slope)
            .is_some_and(|s| s < BEND || s > std::f64::consts::FRAC_PI_2 - BEND)
    };
    let mut out: Vec<Run> = out
        .into_iter()
        .flat_map(|run| {
            if run.kind == RunKind::Round && run.rows.len() == 2 && run.rows.clone().any(level) {
                let (start, middle, end) = (run.rows.start, run.rows.start + 1, run.rows.end);
                [start..middle, middle..end]
                    .map(|rows| Run {
                        rows,
                        kind: RunKind::Straight,
                    })
                    .to_vec()
            } else {
                vec![run]
            }
        })
        .collect();

    // a single row of another length on a round's own circle, bending the same way, is of it when
    // it is no longer than the round's own rows (its last row, cut short), never a longer straight
    // band whose two circles happen to sit on the arc
    let same_way = |j: usize, k: usize| {
        turns
            .get(j)
            .zip(turns.get(k))
            .is_some_and(|(a, b)| a * b > 0.0)
    };
    let mut i = 0;
    while let Some(run) = out.get(i).cloned() {
        if run.kind == RunKind::Round
            && let Some((centre, radius)) = arc_of(run.circles(circles))
        {
            let (start, end) = (run.rows.start, run.rows.end);
            let round_step = run
                .rows
                .clone()
                .filter_map(|row| steps.get(row).copied().map(length))
                .fold(0.0_f64, f64::max);
            let shorter = |row: usize| {
                steps
                    .get(row)
                    .copied()
                    .is_some_and(|s| length(s) <= round_step + 2.0 * tol)
            };
            let on = |r: Option<&Run>, circle: usize| {
                r.is_some_and(|r| r.kind == RunKind::Straight && r.rows.len() == 1)
                    && circles
                        .get(circle)
                        .is_some_and(|c| (apart(*c, centre) - radius).abs() <= tol)
            };
            if let Some(before) = i.checked_sub(1)
                && start > 0
                && on(out.get(before), start - 1)
                && shorter(start - 1)
                && same_way(start - 1, start)
            {
                out.remove(before);
                i = before;
                if let Some(r) = out.get_mut(i) {
                    r.rows.start = start - 1;
                }
                continue;
            }
            if on(out.get(i + 1), end + 1) && end > 1 && shorter(end) && same_way(end - 1, end - 2)
            {
                out.remove(i + 1);
                if let Some(r) = out.get_mut(i) {
                    r.rows.end = end + 1;
                }
                continue;
            }
        }
        i += 1;
    }
    Some(out)
}

/// The sphere and the torus through the rows of a round between `circles` (a [`RunKind::Round`]
/// run's) round the line through `origin` along the unit `axis`: the sphere only where the arc's
/// centre is on the axis within `tol`, the torus only where it is on the circles' own side of it.
#[must_use]
pub fn round_surfaces(
    circles: &[Circle],
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> [Option<Analytic>; 2] {
    let Some((centre, minor)) = arc_of(circles) else {
        return [None, None];
    };
    let at = along(origin, axis, centre.0);
    let sphere = (centre.1.abs() <= tol).then(|| {
        let sum: f64 = circles.iter().map(|&c| apart(c, (centre.0, 0.0))).sum();
        Analytic::Sphere {
            center: at,
            radius: sum / circles.len() as f64,
        }
    });
    let torus = (centre.1 > 0.0).then_some(Analytic::Torus {
        axis,
        center: at,
        major: centre.1,
        minor,
    });
    [sphere, torus]
}

/// The surface of rows straight on from one circle to another round the line through `origin` along
/// the unit `axis`: a plane where they are at one height (to half a degree), a cylinder where their
/// radii are equal within `tol`, else a cone.
#[must_use]
pub fn straight_surface(
    [(h0, r0), (h1, r1)]: [Circle; 2],
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Analytic {
    let (up, out) = (h1 - h0, r1 - r0);
    if det::atan2(up.abs(), out.abs()) < BEND {
        return Analytic::Plane {
            origin: along(origin, axis, 0.5 * (h0 + h1)),
            normal: axis,
        };
    }
    if out.abs() <= tol {
        return Analytic::Cylinder {
            axis,
            point: origin,
            radius: 0.5 * (r0 + r1),
        };
    }
    // the cone widens along its own axis
    let way = if up * out > 0.0 { 1.0 } else { -1.0 };
    Analytic::Cone {
        axis: axis.map(|c| way * c),
        apex: along(origin, axis, h0 - r0 * up / out),
        half_angle: det::atan2(out.abs(), up.abs()),
    }
}

/// The point `h` along `axis` from `origin`.
fn along(origin: [f64; 3], axis: [f64; 3], h: f64) -> [f64; 3] {
    [
        origin[0] + axis[0] * h,
        origin[1] + axis[1] * h,
        origin[2] + axis[2] * h,
    ]
}

/// The length of a step in the meridian half-plane.
fn length(step: (f64, f64)) -> f64 {
    (step.0 * step.0 + step.1 * step.1).sqrt()
}

/// How far apart two points of the meridian half-plane are.
fn apart(a: Circle, b: Circle) -> f64 {
    length((a.0 - b.0, a.1 - b.1))
}

/// The centre and radius of the arc through the first, the middle and the last of `circles`, in the
/// meridian half-plane; `None` when they are on one line.
fn arc_of(circles: &[Circle]) -> Option<(Circle, f64)> {
    let a = *circles.first()?;
    let b = *circles.get(circles.len() / 2)?;
    let c = *circles.last()?;
    let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - a.0, c.1 - a.1));
    let twice = 2.0 * (u.0 * v.1 - u.1 * v.0);
    let (uu, vv) = (u.0 * u.0 + u.1 * u.1, v.0 * v.0 + v.1 * v.1);
    let to = ((v.1 * uu - u.1 * vv) / twice, (u.0 * vv - v.0 * uu) / twice);
    let radius = length(to);
    (radius.is_finite() && radius > 0.0).then_some(((a.0 + to.0, a.1 + to.1), radius))
}

/// The chord of an arc of `radius` that turns twice `half_turn`.
#[must_use]
pub fn chord(half_turn: f64, radius: f64) -> f64 {
    2.0 * radius * det::sin(half_turn)
}

/// How far an arc of `radius` that turns twice `half_turn` stands off the middle of its chord.
#[must_use]
pub fn rise(half_turn: f64, radius: f64) -> f64 {
    // 1 - cos, without the cancellation for a small turn
    let s = det::sin(0.5 * half_turn);
    2.0 * radius * s * s
}

/// Half the turn of an arc of `radius` that stands off its chord as far as an arc of radius `at`
/// turning twice `half_turn` does ([`rise`]): the row a mesher holding one chord height makes along
/// an arc of `radius`, where its step round a circle of radius `at` is twice `half_turn`.
#[must_use]
pub fn turn_rising_alike(half_turn: f64, at: f64, radius: f64) -> f64 {
    let s = det::sin(0.5 * half_turn) * (at / radius).sqrt();
    2.0 * det::asin(s.min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a cylinder of radius 5 about z, the chord from (3, 4) to (-3, 4) has its middle at
    /// (0, 4), 1 inside; so has the slant side to (3, 4, 2), and the upright side is on it.
    #[test]
    fn the_middle_of_a_side_is_measured() {
        let on = Analytic::Cylinder {
            axis: [0.0, 0.0, 1.0],
            point: [0.0; 3],
            radius: 5.0,
        };
        let facet = [[3.0, 4.0, 0.0], [-3.0, 4.0, 0.0], [3.0, 4.0, 2.0]];
        assert!((middle_off([facet], &on) - 1.0).abs() < 1e-12);
    }

    /// Heights and radii on the circle of radius 5 about (0, 0): (0, 5), (3, 4) and (4.8, 1.4) are
    /// equal chords of √10, and (-1.4, 4.8), (3, 4) and the pole (5, 0) of √20. A flat face to the
    /// axis, a straight run on, and a chord of 4 after one of √10 are no such row.
    #[test]
    fn a_round_turns_on_alike_past_its_band() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        // a facet across the rim at height `h`, radius `r`, to a third corner
        let past = |h: f64, r: f64, third: [f64; 3]| [[[r, 0.0, h], [0.0, r, h], third]];
        let goes_on = |circles, facets| turns_on_alike(circles, facets, origin, axis, 1e-9);
        let band = [(0.0, 5.0), (3.0, 4.0)];
        assert!(goes_on(band, past(3.0, 4.0, [1.4, 0.0, 4.8])));
        assert!(goes_on([band[1], band[0]], past(3.0, 4.0, [1.4, 0.0, 4.8])));
        assert!(goes_on(
            [(-1.4, 4.8), (3.0, 4.0)],
            past(3.0, 4.0, [0.0, 0.0, 5.0])
        ));
        assert!(!goes_on(band, past(3.0, 4.0, [4.0, 0.0, 7.0])));
        let cylinder = [(0.0, 4.0), (4.0, 4.0)];
        assert!(!goes_on(cylinder, past(4.0, 4.0, [0.0, 0.0, 4.0])));
        assert!(!goes_on(cylinder, past(4.0, 4.0, [4.0, 0.0, 8.0])));
    }

    /// From (0, 0, 1) along z: heights 0 and 4, radii 2 and 5. The chord is 5, which on an arc of
    /// radius 5 turns 2 asin(1/2), and on one of radius 1 is taken as the half circle.
    #[test]
    fn two_circles_and_the_turn_between_them() {
        let (origin, axis) = ([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        let low = [[2.0, 0.0, 1.0], [0.0, 2.0, 1.0]];
        let high = [[5.0, 0.0, 5.0], [0.0, -5.0, 5.0]];
        let both = low.into_iter().chain(high);
        let circles = two_circles(both.clone(), origin, axis, 1e-9).unwrap();
        assert_eq!(circles, [(0.0, 2.0), (4.0, 5.0)]);
        assert!(two_circles(low, origin, axis, 1e-9).is_none());
        let third = both.chain([[1.0, 0.0, 9.0]]);
        assert!(two_circles(third, origin, axis, 1e-9).is_none());
        let sixth = std::f64::consts::FRAC_PI_6;
        assert!((half_turn(circles, 5.0) - sixth).abs() < 1e-12);
        assert!((half_turn(circles, 1.0) - 3.0 * sixth).abs() < 1e-12);
    }

    /// On the ball of radius 5 about (0, 0), as heights and radii: (0, 5), (3, 4) and the pole (5, 0). Its
    /// outer two leave the ball centred on the axis no choice, and (3, 3) is 5 - √18 inside it.
    #[test]
    fn only_the_circles_of_a_ball_are_on_one_ball() {
        let ball = [(0.0, 5.0), (3.0, 4.0), (5.0, 0.0)];
        assert_eq!(in_a_row([ball[0], ball[1]], [ball[2], ball[1]]), ball);
        assert_eq!(in_a_row([ball[1], ball[0]], [ball[1], ball[2]]), ball);
        assert!(off_ball(ball).unwrap() < 1e-12);
        let cones = [ball[0], (3.0, 3.0), ball[2]];
        assert!((off_ball(cones).unwrap() - (5.0 - 18.0_f64.sqrt())).abs() < 1e-12);
        assert!(off_ball([(1.0, 5.0), (3.0, 4.0), (1.0, 2.0)]).is_none());
    }

    /// The round of radius 5 about height 0 and radius 10 leaves a flat face at (5, 10), passes (4, 13) and
    /// meets a cylinder at (0, 15). One leaving a flat face at (0, 15) for (5, 10) is about (5, 15), √5 from
    /// (4, 13); one leaving a cone at (5, 10) straight towards (0, 15) is no round.
    #[test]
    fn only_a_rounded_edge_goes_on_smoothly() {
        let round = [(5.0, 10.0), (4.0, 13.0), (0.0, 15.0)];
        let back = [round[2], round[1], round[0]];
        assert!(off_smooth_round(round, (1.0, 0.0)).unwrap() < 1e-12);
        assert!(off_smooth_round(back, (0.0, 1.0)).unwrap() < 1e-12);
        assert!(
            (off_smooth_round(back, (1.0, 0.0)).unwrap() - (5.0 - 5.0_f64.sqrt())).abs() < 1e-12
        );
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(off_smooth_round(round, (half, half)).is_none());
    }

    /// A ring raised 2 on a flat face, back on it at radius 25 but for rounding: the ball and the smooth round
    /// through its outer circles are both that flat face, and the middle circle is 2 off it.
    #[test]
    fn a_ring_that_ends_level_is_on_no_round() {
        for level in [1e-15, -1e-15, 1e-9] {
            let ring = [(0.0, 10.0), (2.0, 20.0), (level, 25.0)];
            assert!((off_ball(ring).unwrap() - 2.0).abs() < 1e-6, "{level}");
            assert!(
                (off_smooth_round(ring, (1.0, 0.0)).unwrap() - 2.0).abs() < 1e-6,
                "{level}"
            );
        }
    }

    /// The side from (3, 4, 2) to (4, 3, 2) is on the circle of height 2 and radius 5 round z, the third
    /// corner is not: a flat face's normal there is along the axis, a cylinder's straight away from it.
    #[test]
    fn the_normal_at_a_rim_is_along_or_away_from_the_axis() {
        let facet = [[0.0, 0.0, 2.0], [3.0, 4.0, 2.0], [4.0, 3.0, 2.0]];
        let at = |circle, normal_at: fn([f64; 3]) -> [f64; 3]| {
            rim_normal(facet, circle, normal_at, [0.0; 3], [0.0, 0.0, 1.0], 1e-9)
        };
        assert_eq!(at((2.0, 5.0), |_| [0.0, 0.0, 1.0]), Some((1.0, 0.0)));
        let (along, away) = at((2.0, 5.0), |p| [p[0] / 5.0, p[1] / 5.0, 0.0]).unwrap();
        assert!(along.abs() < 1e-12 && (away - 1.0).abs() < 1e-12);
        assert!(at((2.0, 0.0), |_| [0.0, 0.0, 1.0]).is_none());
        // round the axis, as a face cutting the band off sideways has it
        assert!(at((2.0, 5.0), |p| [-p[1] / 5.0, p[0] / 5.0, 0.0]).is_none());
    }

    /// Round z, the side from (5, 0, 0) to (0, 5, 0) turns a quarter, so half of it is π/4; the other
    /// two sides climb to (3, 0, 2) and are on no circle round z.
    #[test]
    fn the_step_round_the_axis_is_of_the_sides_on_a_circle() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let facet = [[5.0, 0.0, 0.0], [0.0, 5.0, 0.0], [3.0, 0.0, 2.0]];
        let step = half_step([facet], origin, axis, 1e-9).unwrap();
        assert!((step - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        let slant = [[5.0, 0.0, 0.0], [0.0, 4.0, 1.0], [3.0, 0.0, 2.0]];
        assert!(half_step([slant], origin, axis, 1e-9).is_none());
    }

    /// The circles of a shaft of radius 20 and length 10 with a round of radius 7 at its end, in
    /// `n` equal rows of a quarter turn, and the flat end's centre.
    fn shaft(n: u32) -> Vec<Circle> {
        let mut circles = vec![(0.0, 20.0)];
        for i in 0..=n {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / f64::from(n);
            circles.push((10.0 + 7.0 * det::sin(a), 13.0 + 7.0 * det::cos(a)));
        }
        circles.push((17.0, 0.0));
        circles
    }

    fn kinds(circles: &[Circle]) -> Vec<(Range<usize>, RunKind)> {
        let runs = runs(circles, 1e-6).unwrap();
        runs.into_iter().map(|r| (r.rows, r.kind)).collect()
    }

    /// A quarter round in 2, 3 or 4 rows is one run, whichever end the stack starts at. In one row
    /// (a chord of 9.90 at 45 degrees) nothing tells it from a chamfer, though the shaft beside it
    /// is as long as the chord within 2 %.
    #[test]
    fn the_rows_of_a_round_are_one_run_beside_their_shaft() {
        use RunKind::{End, Round, Straight};
        for n in 2..=4 {
            let mut circles = shaft(n);
            let (end, all) = (n as usize + 1, n as usize + 2);
            let want = [(0..1, Straight), (1..end, Round), (end..all, End)];
            assert_eq!(kinds(&circles), want);
            circles.reverse();
            let want = [(0..1, End), (1..end, Round), (end..all, Straight)];
            assert_eq!(kinds(&circles), want);
        }
        let want = [(0..1, Straight), (1..2, Straight), (2..3, End)];
        assert_eq!(kinds(&shaft(1)), want);
    }

    /// The shaft as long as the round's rows, 14 sin(22.5 deg) = 5.3576: it bends 22.5 degrees into
    /// the round, half the 45 its rows bend, so it is the shaft. A row bending 33.75 degrees into two
    /// that bend 45, all of one length, could be of either round; rows bending there and back too.
    #[test]
    fn a_shaft_as_long_as_the_rows_is_told_by_its_bend() {
        let mut circles = shaft(2);
        circles[0].0 = 10.0 - 14.0 * det::sin(std::f64::consts::FRAC_PI_8);
        assert_eq!(
            kinds(&circles)[..2],
            [(0..1, RunKind::Straight), (1..3, RunKind::Round)]
        );
        let walk = |degrees: [f64; 3]| {
            let mut at = (0.0, 50.0);
            let mut circles = vec![at];
            for d in degrees {
                let (s, c) = det::sin_cos(d.to_radians());
                at = (at.0 + 5.0 * c, at.1 - 5.0 * s);
                circles.push(at);
            }
            circles
        };
        assert!(runs(&walk([5.0, 38.75, 83.75]), 1e-6).is_none());
        assert!(runs(&walk([5.0, 50.0, 5.0]), 1e-6).is_none());
    }

    /// Rows turning 30, 30 and 10 degrees on one circle are one round, its last row cut short; a
    /// ball's fan at its pole, 15 degrees after a row of 15, is of the ball and no flat end.
    #[test]
    fn a_short_last_row_and_a_pole_are_of_their_round() {
        let on = |degrees: &[f64]| -> Vec<Circle> {
            let at = |d: &f64| det::sin_cos(d.to_radians());
            degrees
                .iter()
                .map(at)
                .map(|(s, c)| (9.0 * s, 9.0 * c))
                .collect()
        };
        assert_eq!(
            kinds(&on(&[5.0, 35.0, 65.0, 75.0])),
            [(0..3, RunKind::Round)]
        );
        assert_eq!(
            kinds(&on(&[75.0, 65.0, 35.0, 5.0])),
            [(0..3, RunKind::Round)]
        );
        assert_eq!(kinds(&on(&[60.0, 75.0, 90.0])), [(0..2, RunKind::Round)]);
        // A single row longer than the round's own rows whose far circle happens to lie on the
        // arc (e.g. a straight foot whose ball centre sits half-way up it) is a face of its own,
        // not a cut-short end row of the round.
        let low = 9.0_f64.to_radians();
        let mut foot_and_ball = vec![(-23.595 * det::sin(low), 23.595 * det::cos(low))];
        for k in 0..=9 {
            let a = (9.0 + 34.0 * f64::from(k) / 9.0).to_radians();
            foot_and_ball.push((23.595 * det::sin(a), 23.595 * det::cos(a)));
        }
        assert_eq!(
            kinds(&foot_and_ball),
            [(0..1, RunKind::Straight), (1..10, RunKind::Round)]
        );
        foot_and_ball.reverse();
        assert_eq!(
            kinds(&foot_and_ball),
            [(0..9, RunKind::Round), (9..10, RunKind::Straight)]
        );
    }

    /// Two rows of facets up z, given out of order: circles (0, 2), (3, 2), (5, 1). A facet with
    /// corners on all three is in no row.
    #[test]
    fn facets_are_stacked_in_rows() {
        let at = |h: f64, r: f64, turned: bool| if turned { [0.0, r, h] } else { [r, 0.0, h] };
        let upper = [at(3.0, 2.0, false), at(3.0, 2.0, true), at(5.0, 1.0, true)];
        let lower = [at(0.0, 2.0, false), at(0.0, 2.0, true), at(3.0, 2.0, true)];
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let stacked = stack([upper, lower, upper], origin, axis, 1e-9).unwrap();
        // the walk starts at the first circle met that one row alone ends at: (5, 1)
        assert_eq!(stacked.circles, [(5.0, 1.0), (3.0, 2.0), (0.0, 2.0)]);
        assert_eq!(stacked.row_of, [0, 1, 0]);
        let across = [at(0.0, 2.0, false), at(3.0, 2.0, true), at(5.0, 1.0, true)];
        assert!(stack([upper, lower, across], origin, axis, 1e-9).is_none());
        assert!(stack([], origin, axis, 1e-9).is_none());
    }

    /// The shaft's round is the torus of radii 13 and 7 at height 10; the circles (3, 4), (4, 3) and
    /// (5, 0) are on the sphere of radius 5. From (0, 2) to (2, 4) is a cone at 45 degrees from an
    /// apex at height -2, and the same the other way up opens downwards.
    #[test]
    fn the_surfaces_of_runs() {
        let (origin, axis) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let circles = shaft(2);
        let [sphere, torus] = round_surfaces(&circles[1..4], origin, axis, 0.05);
        assert!(sphere.is_none());
        let Some(Analytic::Torus {
            center,
            major,
            minor,
            ..
        }) = torus
        else {
            panic!("{torus:?}")
        };
        assert!((center[2] - 10.0).abs() < 1e-9 && (center[0] - 1.0).abs() < 1e-12);
        assert!((major - 13.0).abs() < 1e-9 && (minor - 7.0).abs() < 1e-9);
        let ball = [(3.0, 4.0), (4.0, 3.0), (5.0, 0.0)];
        let [Some(Analytic::Sphere { center, radius }), _] =
            round_surfaces(&ball, origin, axis, 0.05)
        else {
            panic!("no sphere")
        };
        assert!(center[2].abs() < 1e-9 && (radius - 5.0).abs() < 1e-9);
        for (circles, apex, up) in [
            ([(0.0, 2.0), (2.0, 4.0)], -2.0, 1.0),
            ([(0.0, 4.0), (2.0, 2.0)], 4.0, -1.0),
        ] {
            let cone = straight_surface(circles, origin, axis, 0.05);
            let Analytic::Cone {
                axis: a,
                apex: p,
                half_angle,
            } = cone
            else {
                panic!("{cone:?}")
            };
            assert!((p[2] - apex).abs() < 1e-12 && (a[2] - up).abs() < 1e-12);
            assert!((half_angle - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
            assert!(cone.signed_distance([1.0 + circles[1].1, 0.0, 2.0]).abs() < 1e-12);
        }
        let flat = straight_surface([(5.0, 1.0), (5.0, 4.0)], origin, axis, 0.05);
        assert!(matches!(flat, Analytic::Plane { .. }));
        let wall = straight_surface([(5.0, 4.0), (9.0, 4.0)], origin, axis, 0.05);
        assert!(matches!(wall, Analytic::Cylinder { radius, .. } if radius == 4.0));
    }

    /// Two rows of four facets round z between circles of radius 3, 2, and 1 at heights 0, 1, and 3. The
    /// steps round, a quarter turn each, bend far more than the rim between the rows. A facet
    /// across both rows, a fourth circle, or one row alone is no two rows.
    #[test]
    fn two_rows_are_told_by_their_circles() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let quarter = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let at = |(h, r): (f64, f64), k: usize| [r * quarter[k % 4][0], r * quarter[k % 4][1], h];
        let circles = [(0.0, 3.0), (1.0, 2.0), (3.0, 1.0), (4.0, 3.0)];
        let mut facets = Vec::new();
        for k in 0..4 {
            facets.push([at(circles[0], k), at(circles[0], k + 1), at(circles[1], k)]);
            facets.push([at(circles[1], k), at(circles[1], k + 1), at(circles[2], k)]);
        }
        let rows = |facets: &[[[f64; 3]; 3]]| two_rows(facets.iter().copied(), origin, axis, 1e-9);
        assert_eq!(rows(&facets), Some([vec![0, 2, 4, 6], vec![1, 3, 5, 7]]));
        assert_eq!(rows(&facets[..1]), None);
        for third in [circles[2], circles[3]] {
            let mut more = facets.clone();
            more.push([at(circles[0], 0), at(circles[1], 0), at(third, 0)]);
            assert_eq!(rows(&more), None);
        }
    }

    /// An arc of radius 5 turning 2 asin(3/5) has the chord 6 and stands 5 - 4 off its middle. One of
    /// radius 10 standing 1 off as well has half its turn at acos(9/10), and one of radius 0.4 can
    /// not stand that far off: its turn is taken as whole.
    #[test]
    fn the_chord_and_the_rise_of_an_arc() {
        let half = det::asin(0.6);
        assert!((chord(half, 5.0) - 6.0).abs() < 1e-12);
        assert!((rise(half, 5.0) - 1.0).abs() < 1e-12);
        let alike = turn_rising_alike(half, 5.0, 10.0);
        assert!((alike - det::acos(0.9)).abs() < 1e-12);
        assert!((rise(alike, 10.0) - 1.0).abs() < 1e-12);
        assert!((turn_rising_alike(half, 5.0, 0.4) - std::f64::consts::PI).abs() < 1e-12);
    }
}
