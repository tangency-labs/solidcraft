//! Where a strip along a fixed direction crosses or covers itself ([`passes_over_itself`]): two
//! places far apart on its edge that are one place seen along the direction, nearer each other
//! than the strip is long.
//!
//! The edge is read in a frame of the direction: its plan (the two coordinates square to it) and
//! its height. Its Bézier pieces, gathered two by two into a tree, and their halves are compared
//! pair by pair. A pair is dropped where the control points' boxes prove it apart, in plan or by
//! more than the strip's length in height, as the axes lie or along one of the two; where the edge
//! runs forward in one way of the plan from one part through to the other, so that it never comes
//! back; and where too little of the edge lies between them. What is left is halved until a pair is
//! so small that it is one place.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::eval::query::{bezier_spans, halves};
use crate::eval::vec::VecExt;
use crate::geom::vector3d::Vec3;

/// Most pairs of parts of the edge [`passes_over_itself`] looks at. Two stretches beside each other
/// take few, however near: what takes more is an edge with hundreds of strokes across each other's
/// boxes. What it found by then is not [`Passes::settled`].
pub const MOST_PAIRS: usize = 1 << 17;

/// How much of the edge must lie between two places, in tolerances across the plan, for
/// [`passes_over_itself`] to call it coming back: less is a corner, or the edge itself.
pub const FAR_APART: f64 = 1e3;

/// How far below a place its edge comes back to a strip is asked, in tolerances
/// ([`below_the_return`]).
pub const BELOW: f64 = 32.0;

/// The ways of the plan a part's run forward is told in, a bit of [`Shape::ways`] each.
const WAYS: [(f64, f64); 8] = [
    (1.0, 0.0),
    (1.0, 1.0),
    (0.0, 1.0),
    (-1.0, 1.0),
    (-1.0, 0.0),
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
];

/// What the control points of a part of the edge prove of it: the box it lies in, its plan in x
/// and y and its height in z, and the [`WAYS`] it runs forward in all along.
#[derive(Clone, Copy)]
struct Shape {
    low: Vec3,
    high: Vec3,
    ways: u8,
}

/// Where a homogeneous control point lies.
fn place([x, y, z, w]: &[f64; 4]) -> Vec3 {
    Vec3::new(x / w, y / w, z / w)
}

impl Shape {
    /// Of a Bézier piece with homogeneous control points of positive weights: it lies in their
    /// hull, and crosses no line of the plan more often than the line through them does.
    fn of(points: &[[f64; 4]]) -> Shape {
        let far = f64::INFINITY;
        let mut shape = Shape {
            low: Vec3::new(far, far, far),
            high: Vec3::new(-far, -far, -far),
            ways: u8::MAX,
        };
        let mut before: Option<Vec3> = None;
        for p in points.iter().map(place) {
            shape.low = lower(shape.low, p);
            shape.high = upper(shape.high, p);
            let step = p - before.unwrap_or(p);
            if step.x != 0.0 || step.y != 0.0 {
                for (bit, way) in WAYS.iter().enumerate() {
                    if step.x * way.0 + step.y * way.1 <= 0.0 {
                        shape.ways &= !(1 << bit);
                    }
                }
            }
            before = Some(p);
        }
        shape
    }

    /// Of this part and `next`, which follows it.
    fn with(self, next: Shape) -> Shape {
        Shape {
            low: lower(self.low, next.low),
            high: upper(self.high, next.high),
            ways: self.ways & next.ways,
        }
    }

    /// How far across the plan the part goes, at most.
    fn across(&self) -> f64 {
        let d = self.high - self.low;
        Vec3::new(d.x, d.y, 0.0).length()
    }

    fn middle(&self) -> Vec3 {
        (self.low + self.high) * 0.5
    }
}

fn lower(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn upper(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

/// Whether the control points of two parts of the edge prove them apart as seen along `part`, from
/// its first to its last: more than half of `tol` beside each other in the plan, or no two places
/// that near in it less than `length - tol` from each other in height. Parts beside each other at
/// any slant, or over each other on the rise, overlap in their boxes down to the smallest. No proof
/// for a part of several pieces, which has no points.
fn apart_along(part: &[[f64; 4]], other: &[[f64; 4]], length: f64, tol: f64) -> bool {
    let (Some(from), Some(to), false) = (part.first(), part.last(), other.is_empty()) else {
        return false;
    };
    let step = place(to) - place(from);
    let run = Vec3::new(step.x, step.y, 0.0).length();
    if run == 0.0 {
        return false;
    }
    let way = Vec3::new(step.x / run, step.y / run, 0.0);
    let rise = step.z / run;
    let gap = |of: &dyn Fn(Vec3) -> f64| {
        let reach = |points: &[[f64; 4]]| {
            let all = points.iter().map(|p| of(place(p)));
            all.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), x| {
                (low.min(x), high.max(x))
            })
        };
        let ((low, high), (least, most)) = (reach(part), reach(other));
        (least - high).max(low - most)
    };
    gap(&|p| way.x * p.y - way.y * p.x) > 0.5 * tol
        || gap(&|p| p.z - rise * way.dot(p)) > length - tol + 0.5 * tol * rise.abs()
}

/// Two stretches of the edge as one, either of them none.
fn joined(a: Option<Shape>, b: Option<Shape>) -> Option<Shape> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.with(b)),
        (a, b) => a.or(b),
    }
}

/// A part of the edge: pieces that follow each other, one piece, or a part of one.
struct Part {
    shape: Shape,
    /// The control points of one piece or a part of it; none for several pieces.
    points: Vec<[f64; 4]>,
    /// Its two halves among the parts, once they are made.
    halves: Option<[usize; 2]>,
}

impl Part {
    fn of(points: Vec<[f64; 4]>) -> Part {
        Part {
            shape: Shape::of(&points),
            points,
            halves: None,
        }
    }
}

struct Parts(Vec<Part>);

impl Parts {
    /// The parts of an edge of these pieces: each of them, and them gathered two by two. The last
    /// one is the whole edge.
    fn new(pieces: impl Iterator<Item = Vec<[f64; 4]>>) -> Parts {
        let mut parts = Parts(pieces.map(Part::of).collect());
        let mut level: Vec<usize> = (0..parts.0.len()).collect();
        while level.len() > 1 {
            let mut next = Vec::new();
            let mut left = level.into_iter();
            while let Some(a) = left.next() {
                let pair = left.next().and_then(|b| {
                    let shape = parts.shape(a)?.with(parts.shape(b)?);
                    parts.0.push(Part {
                        shape,
                        points: Vec::new(),
                        halves: Some([a, b]),
                    });
                    parts.0.len().checked_sub(1)
                });
                next.push(pair.unwrap_or(a));
            }
            level = next;
        }
        parts
    }

    fn shape(&self, i: usize) -> Option<Shape> {
        self.0.get(i).map(|p| p.shape)
    }

    /// The control points of part `i`: none of several pieces.
    fn points(&self, i: usize) -> Option<&[[f64; 4]]> {
        self.0.get(i).map(|p| &p.points[..])
    }

    /// The two halves of part `i`, each with its shape.
    fn halves(&mut self, i: usize) -> Option<[(usize, Shape); 2]> {
        let [a, b] = if let Some(made) = self.0.get(i)?.halves {
            made
        } else {
            let (a, b) = halves(&self.0.get(i)?.points);
            let first = self.0.len();
            self.0.extend([Part::of(a), Part::of(b)]);
            let made = [first, first + 1];
            self.0.get_mut(i)?.halves = Some(made);
            made
        };
        Some([(a, self.shape(a)?), (b, self.shape(b)?)])
    }
}

/// Two parts of the edge to compare, `a` before `b`, or one with itself.
struct Pair {
    a: usize,
    b: Option<usize>,
    /// What of the edge lies between them.
    between: Option<Shape>,
    /// What lies before `a` and after `b`: the other way round a closed edge.
    around: Option<Shape>,
}

/// What [`passes_over_itself`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Passes {
    /// Two points of the edge for each place, the one the strip starts lower at first.
    pub places: Vec<[Vec3; 2]>,
    /// Whether the search came to its end: every pair looked at, or as many places found as asked
    /// for. Where not, [`MOST_PAIRS`] were looked at, and there may be more places than these.
    pub settled: bool,
}

/// Where the strip along `direction`, `length` long (infinite: however long), off the edge with
/// homogeneous control points `ctrl` on `knots` crosses or covers itself: two points of the edge,
/// the one the strip starts lower at first, that are one place seen along the direction within
/// `tol` and nearer each other along it than `length`, with more than [`FAR_APART`] tolerances of
/// the edge between them (either way round a closed edge, one whose ends meet). At most `most`, one
/// for each two of the edge's pieces. `None` for an edge that is no positive-weight spline, a
/// direction of no length, or a length or tolerance that is not positive.
///
/// What it returns is there. No place, [`Passes::settled`], is proof that there is none but where
/// two stretches of the edge pass within a tolerance of touching.
#[must_use]
pub fn passes_over_itself(
    knots: &[f64],
    ctrl: &[[f64; 4]],
    direction: Vec3,
    length: f64,
    tol: f64,
    most: usize,
) -> Option<Passes> {
    let along = direction.normalized()?;
    let [x, y, z] = [along.x.abs(), along.y.abs(), along.z.abs()];
    let least = if x <= y && x <= z {
        Vec3::new(1.0, 0.0, 0.0)
    } else if y <= z {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let u = along.cross(least).normalized()?;
    let v = along.cross(u);
    if !(length > 0.0 && tol > 0.0) {
        return None;
    }
    let spans = bezier_spans(knots, ctrl, [f64::NEG_INFINITY, f64::INFINITY])?;
    let start = place(spans.first()?.1.first()?);
    let end = place(spans.last()?.1.last()?);
    let closed = (end - start).length() <= tol;
    // Seen from its start, so that an edge far out loses nothing to its place.
    let seen = |h: &[f64; 4]| {
        let w = h[3];
        let from = Vec3::new(h[0] - w * start.x, h[1] - w * start.y, h[2] - w * start.z);
        [from.dot(u), from.dot(v), from.dot(along), w]
    };
    let back = |p: Vec3| start + u * p.x + v * p.y + along * p.z;

    let mut parts = Parts::new(spans.iter().map(|(_, s)| s.iter().map(seen).collect()));
    let pieces = parts.0.len();
    let mut found = Vec::new();
    let mut left = vec![Pair {
        a: pieces.checked_sub(1)?,
        b: None,
        between: None,
        around: None,
    }];
    // How many pairs were left when the last one of whole pieces was taken up: those after it are
    // its own parts.
    let mut others = 0;
    for _ in 0..MOST_PAIRS {
        let Some(Pair {
            a,
            b,
            between,
            around,
        }) = left.pop()
        else {
            break;
        };
        if a < pieces && b.is_none_or(|b| b < pieces) {
            others = left.len();
        }
        let first = parts.shape(a)?;
        let Some(b) = b else {
            if first.ways == 0 && first.across() > FAR_APART * tol {
                let [(x, sx), (y, sy)] = parts.halves(a)?;
                let pair = |a, b, around| Pair {
                    a,
                    b,
                    between: None,
                    around,
                };
                left.extend([
                    pair(x, None, joined(around, Some(sy))),
                    pair(y, None, joined(around, Some(sx))),
                    pair(x, Some(y), around),
                ]);
            }
            continue;
        };
        let second = parts.shape(b)?;
        let both = first.with(second);
        let forward = |rest: Option<Shape>| both.ways & rest.map_or(u8::MAX, |r| r.ways) != 0;
        if forward(between) || closed && forward(around) {
            continue;
        }
        // A corner, or the edge itself: between parts of these two lies less still.
        let far =
            |rest: Option<Shape>| rest.map_or(both, |r| both.with(r)).across() > FAR_APART * tol;
        if !far(between) || closed && !far(around) {
            continue;
        }
        let gap = upper(first.low - second.high, second.low - first.high);
        let beside = Vec3::new(gap.x.max(0.0), gap.y.max(0.0), 0.0).length();
        if beside > 0.5 * tol || gap.z > length - tol {
            continue;
        }
        let (p, q) = (parts.points(a)?, parts.points(b)?);
        if apart_along(p, q, length, tol) || apart_along(q, p, length, tol) {
            continue;
        }
        let over = (first.high.z - second.low.z).max(second.high.z - first.low.z);
        if both.across() <= tol && over < length {
            let (p, q) = (first.middle(), second.middle());
            let (p, q) = if p.z <= q.z { (p, q) } else { (q, p) };
            found.push([back(p), back(q)]);
            if found.len() >= most {
                break;
            }
            left.truncate(others);
            continue;
        }
        let size = |s: Shape| s.across() + (s.high.z - s.low.z);
        let pair = |a, b, between, around| Pair {
            a,
            b: Some(b),
            between,
            around,
        };
        if size(first) >= size(second) {
            let [(x, sx), (y, sy)] = parts.halves(a)?;
            left.extend([
                pair(x, b, joined(Some(sy), between), around),
                pair(y, b, between, joined(around, Some(sx))),
            ]);
        } else {
            let [(x, sx), (y, sy)] = parts.halves(b)?;
            left.extend([
                pair(a, x, between, joined(around, Some(sy))),
                pair(a, y, joined(between, Some(sx)), around),
            ]);
        }
    }
    Some(Passes {
        settled: left.is_empty() || found.len() >= most,
        places: found,
    })
}

/// The point [`BELOW`] tolerances below `high` on the way up from `low`, two places
/// [`passes_over_itself`] gives: the strip that starts at `low` reaches `high` if it is there, and
/// what starts at `high` is not. `None` where the two are too near each other to tell.
#[must_use]
pub fn below_the_return([low, high]: [Vec3; 2], tol: f64) -> Option<Vec3> {
    let (up, drop) = (high - low, BELOW * tol);
    (up.length() > 2.0 * drop).then(|| high - up * (drop / up.length()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    const Z: Vec3 = Vec3::Z;

    /// A polyline as a spline of degree 1.
    fn lines(points: &[[f64; 3]]) -> (Vec<f64>, Vec<[f64; 4]>) {
        let last = (points.len() - 1) as f64;
        let mut knots = vec![0.0];
        knots.extend((0..points.len()).map(|i| i as f64));
        knots.push(last);
        let ctrl = points.iter().map(|p| [p[0], p[1], p[2], 1.0]);
        (knots, ctrl.collect())
    }

    /// C(t) = (t² − 1, t³ − t, t) for t from −1.5 to 1.5: seen along z it passes (0, 0) at t = −1
    /// and again at t = 1, 2 higher, and no other place twice. Moved by `by`.
    fn loop_edge(by: f64) -> (Vec<f64>, Vec<[f64; 4]>) {
        let ctrl = [
            [1.25, -1.875, -1.5],
            [-1.75, 3.875, -0.5],
            [-1.75, -3.875, 0.5],
            [1.25, 1.875, 1.5],
        ];
        let knots = vec![-1.5, -1.5, -1.5, -1.5, 1.5, 1.5, 1.5, 1.5];
        let ctrl = ctrl.map(|p| [p[0] + by, p[1] + 2.0 * by, p[2] - by, 1.0]);
        (knots, ctrl.to_vec())
    }

    /// The places of a search that came to its end.
    fn all(found: Option<Passes>) -> Vec<[Vec3; 2]> {
        let found = found.unwrap();
        assert!(found.settled, "{} places", found.places.len());
        found.places
    }

    /// A strip along z off the loop crosses itself once it is longer than the 2 between the two
    /// passes, either way along z, near the origin and far from it. Along x, seen along which y and
    /// z = t never come back together, it does at no length.
    #[test]
    fn a_strip_crosses_itself_where_it_is_longer_than_the_edge_is_high() {
        for by in [0.0, 1e4] {
            let (knots, ctrl) = loop_edge(by);
            let at =
                |d: Vec3, length: f64| all(passes_over_itself(&knots, &ctrl, d, length, 1e-6, 1));
            for length in [0.1, 1.0, 1.99] {
                assert!(at(Z, length).is_empty(), "{length}");
            }
            for length in [2.01, 3.0, f64::INFINITY] {
                for (d, lower) in [(Z, -1.0), (Z * -2.0, 1.0)] {
                    let [[low, high]] = at(d, length)[..] else {
                        panic!("{length}: not one place");
                    };
                    let want = |z: f64| Vec3::new(by, 2.0 * by, z - by);
                    assert!((low - want(lower)).length() < 1e-5, "{low:?}");
                    assert!((high - want(-lower)).length() < 1e-5, "{high:?}");
                }
            }
            assert!(at(Vec3::new(1.0, 0.0, 0.0), f64::INFINITY).is_empty());
        }
    }

    /// One and a quarter turns of 32 chords each, 4 higher every turn: the last quarter lies over
    /// the first, which a strip along z covers from 4 long. Asked for more places it gives one for
    /// each two chords, and not more than asked for.
    #[test]
    fn a_strip_covers_itself_past_a_whole_turn() {
        let turn = |i: usize| {
            let a = i as f64 * std::f64::consts::TAU / 32.0;
            [
                10.0 * det::cos(a),
                10.0 * det::sin(a),
                4.0 * i as f64 / 32.0,
            ]
        };
        let (knots, ctrl) = lines(&(0..=40).map(turn).collect::<Vec<_>>());
        let at = |length, most| all(passes_over_itself(&knots, &ctrl, Z, length, 1e-6, most));
        assert!(at(3.9, 1).is_empty());
        assert_eq!(at(4.1, 1).len(), 1);
        for [low, high] in at(4.1, 5) {
            assert!((high - low - Z * 4.0).length() < 1e-5, "{low:?} {high:?}");
        }
        assert_eq!(at(4.1, 5).len(), 5);
        assert!(at(4.1, 1000).len() < 40);
        // A single turn ends over its start, 4 up: reached from 4 long.
        let (knots, ctrl) = lines(&(0..=32).map(turn).collect::<Vec<_>>());
        let at = |length| all(passes_over_itself(&knots, &ctrl, Z, length, 1e-6, 1));
        assert!(at(3.9).is_empty());
        assert_eq!(at(4.1).len(), 1);
    }

    /// Edges that never come back, at any length: a whole circle and a wavy one (closed: its
    /// start is its end), a sharp corner that turns back at 177°, and a zigzag.
    #[test]
    fn a_closed_edge_and_sharp_corners_are_no_crossing() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let square = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        for rise in [0.0, 0.3] {
            let ctrl: Vec<[f64; 4]> = square
                .iter()
                .enumerate()
                .map(|(i, (x, y))| {
                    let w = if i % 2 == 1 { w } else { 1.0 };
                    [10.0 * x * w, 10.0 * y * w, rise * x * y * w, w]
                })
                .collect();
            let found = passes_over_itself(&knots, &ctrl, Z, f64::INFINITY, 1e-6, 1);
            assert!(all(found).is_empty(), "{rise}");
        }
        for points in [
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.5, 0.0]],
            vec![
                [0.0, 0.0, 0.0],
                [10.0, 1.0, 1.0],
                [0.0, 2.0, 0.0],
                [10.0, 3.0, 1.0],
            ],
        ] {
            let (knots, ctrl) = lines(&points);
            let found = passes_over_itself(&knots, &ctrl, Z, f64::INFINITY, 1e-6, 1);
            assert!(all(found).is_empty());
        }
    }

    /// Ten turns of 32 chords, 10 higher every turn, and a strip exactly as long as that, and 2
    /// tolerances shorter: it ends at the edge's next turn and crosses nothing, and the search comes
    /// to its end, though the chords' boxes overlap in height until they are a tolerance high. Two
    /// tolerances longer it is over the next turn.
    #[test]
    fn a_strip_as_long_as_its_edge_rises_in_a_turn_is_settled() {
        let turn = |i: u32| {
            let a = f64::from(i) * std::f64::consts::TAU / 32.0;
            let z = 10.0 * f64::from(i) / 32.0;
            [10.0 * det::cos(a), 10.0 * det::sin(a), z]
        };
        let (knots, ctrl) = lines(&(0..=320).map(turn).collect::<Vec<_>>());
        let tol = 2e-4;
        for (longer, places) in [(0.0, 0), (-2.0 * tol, 0), (2.0 * tol, 1)] {
            let found = passes_over_itself(&knots, &ctrl, Z, 10.0 + longer, tol, 1);
            assert_eq!(all(found).len(), places, "{longer}");
        }
    }

    /// Two legs of over 50, 3 tolerances apart and askew to the axes, after a lead-in that crosses
    /// itself: from (−5, −5, 0) to (3, 3, 1) and from (0, −4, 1) to (−2, 4, 2), both through
    /// (−0.8, −0.8), at heights 4.2 / 8 = 0.525 and 1 + 3.2 / 8 = 1.4. That one place is found,
    /// whichever end the edge starts at.
    #[test]
    fn close_legs_do_not_hide_a_crossing() {
        let tol = 1e-4;
        let mut points = [
            [-5.0, -5.0, 0.0],
            [3.0, 3.0, 1.0],
            [5.0, -5.0, 1.0],
            [0.0, -4.0, 1.0],
            [-2.0, 4.0, 2.0],
            [60.0, 4.0, 2.0],
            [60.0, 4.0 + 3.0 * tol, 2.0],
            [0.0, 4.0 + 3.0 * tol, 2.0],
        ]
        .map(|[x, y, z]| [0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y, z]);
        for _ in 0..2 {
            let (knots, ctrl) = lines(&points);
            let found = all(passes_over_itself(&knots, &ctrl, Z, f64::INFINITY, tol, 5));
            let [[low, high]] = found[..] else {
                panic!("not one place: {found:?}");
            };
            let want = |z: f64| Vec3::new(-0.16, -1.12, z);
            assert!((low - want(0.525)).length() < 2.0 * tol, "{low:?}");
            assert!((high - want(1.4)).length() < 2.0 * tol, "{high:?}");
            points.reverse();
        }
    }

    /// A zigzag of strokes 100 long, 0.1 apart and askew to the axes, never comes back. The boxes
    /// of all its strokes overlap, so there is a pair to look at for every two of them: of 100 strokes
    /// all are looked at, and 1,000 make about 500,000, more than [`MOST_PAIRS`]. No place is found
    /// either time, and the second is not told as none.
    #[test]
    fn a_search_that_runs_out_of_pairs_says_so() {
        for (strokes, settled) in [(100, true), (1000, false)] {
            let at = |i: u32| {
                let (x, y) = (f64::from(i % 2) * 100.0, f64::from(i) * 0.1);
                [0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y, 0.0]
            };
            let (knots, ctrl) = lines(&(0..=strokes).map(at).collect::<Vec<_>>());
            let found = passes_over_itself(&knots, &ctrl, Z, f64::INFINITY, 1e-4, 1);
            let places = Vec::new();
            assert_eq!(found, Some(Passes { places, settled }), "{strokes}");
        }
    }

    #[test]
    fn a_strip_is_asked_just_below_the_place() {
        let places = [Vec3::new(1.0, 2.0, -1.0), Vec3::new(1.0, 2.0, 1.0)];
        let p = below_the_return(places, 1e-3).unwrap();
        assert!((p - Vec3::new(1.0, 2.0, 0.968)).length() < 1e-12, "{p:?}");
        assert_eq!(below_the_return(places, 0.04), None);
    }

    #[test]
    fn what_makes_no_strip_is_not_read() {
        let (knots, ctrl) = loop_edge(0.0);
        let none = Vec3::new(0.0, 0.0, 0.0);
        assert!(passes_over_itself(&knots, &ctrl, none, 1.0, 1e-6, 1).is_none());
        assert!(passes_over_itself(&knots, &ctrl, Z, 0.0, 1e-6, 1).is_none());
        assert!(passes_over_itself(&knots, &ctrl, Z, f64::NAN, 1e-6, 1).is_none());
        assert!(passes_over_itself(&knots, &ctrl, Z, 1.0, 0.0, 1).is_none());
        assert!(passes_over_itself(&knots, &[], Z, 1.0, 1e-6, 1).is_none());
    }
}
