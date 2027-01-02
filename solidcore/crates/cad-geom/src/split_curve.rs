//! A plane curve cut into pieces at points on it, read back as the one curve it was: a line, a
//! circle's arc or a whole circle, and the order and the joints of a spline's pieces, which the
//! kernel's own spline join then takes. A sketch needs it for an edge it has projected and a later
//! cut has put a vertex on (SolidCraft #22522).
//!
//! | Function | What it gives |
//! |---|---|
//! | [`joined_segments`] | the segment straight pieces cover together |
//! | [`joined_arcs`] | the arc, or the whole circle, that arcs of one circle make |
//! | [`end_to_end`] | the order in which pieces run end to end |
//! | [`runs_on`] | whether one piece runs on into the next without a corner |
//! | [`meet`] | whether two ends of pieces are one point |
//!
//! Pieces that lie on different curves, or do not run end to end, give `None`: a curve fitted over
//! them would not be the one that was cut.

use std::f64::consts::TAU;

use cad_values::Vec2;

use crate::det;
use crate::vec_geom::Vec2Geom;

/// How far apart, in mm, two ends of pieces may be and still be the point the curve was cut at,
/// besides the rounding of coordinates far from the origin. Each piece ends within a body's
/// tolerance (1e-5 mm) of that point, not on it: where a tool only touches a side, its line is
/// found to a few millionths of a millimetre along the edge, so the pieces overlap or part by as
/// much.
pub const PIECE_END: f64 = 2e-5;

/// How much the first legs of two pieces' control points may fail to be opposite and the pieces
/// still run on into each other (the length of the sum of the two unit legs). The gap at a cut
/// ([`PIECE_END`]) turns a leg by far less, and a corner by more.
pub const RUNS_ON: f64 = 1e-3;

/// How far apart ends whose coordinates reach `size` may be and still be one point.
#[must_use]
pub fn end_gap(size: f64) -> f64 {
    PIECE_END + rounding(size)
}

/// How far the rounding of coordinates that reach `size` may move a point.
fn rounding(size: f64) -> f64 {
    1e-9 * size
}

/// Whether two ends of pieces are the point the curve was cut at.
#[must_use]
pub fn meet(p: Vec2, q: Vec2) -> bool {
    p.dist(q) <= end_gap(p.len().max(q.len()))
}

/// The order in which pieces from `ends[i].0` to `ends[i].1` run end to end, and whether each has
/// another before it, as on a closed curve. `None` where they do not make one such chain. A piece
/// may be as short as the gap its ends are compared within, so none counts as the one before
/// itself, and of two pieces that start where one ends, the nearer comes next.
#[must_use]
pub fn end_to_end(ends: &[(Vec2, Vec2)]) -> Option<(Vec<usize>, bool)> {
    let follows_another = |i: usize, from: Vec2| {
        ends.iter()
            .enumerate()
            .any(|(j, (_, to))| j != i && meet(from, *to))
    };
    let start = ends
        .iter()
        .enumerate()
        .position(|(i, (from, _))| !follows_another(i, *from));
    let mut order = vec![start.unwrap_or(0)];
    while order.len() < ends.len() {
        let (_, to) = ends.get(*order.last()?)?;
        let (next, _) = ends
            .iter()
            .enumerate()
            .filter(|(i, (from, _))| !order.contains(i) && meet(*from, *to))
            .min_by(|(_, (p, _)), (_, (q, _))| p.dist(*to).total_cmp(&q.dist(*to)))?;
        order.push(next);
    }
    Some((order, start.is_none()))
}

/// The segment that straight pieces, each from `.0` to `.1`, cover together, the way the first one
/// runs. They may overlap: an arc seen edge on folds back over itself where it turns.
#[must_use]
pub fn joined_segments(pieces: &[(Vec2, Vec2)]) -> Option<(Vec2, Vec2)> {
    let &(from, to) = pieces.first()?;
    let along = (to - from).normalized()?;
    let mut spans = pieces
        .iter()
        .map(|&(a, b)| {
            let [s, t] = [a, b].map(|p| (p - from).dot(along));
            let on_line = meet(a, from + along * s) && meet(b, from + along * t);
            on_line.then_some(if s <= t {
                ((s, a), (t, b))
            } else {
                ((t, b), (s, a))
            })
        })
        .collect::<Option<Vec<_>>>()?;
    spans.sort_by(|(p, _), (q, _)| p.0.total_cmp(&q.0));
    let mut spans = spans.into_iter();
    let (low, mut high) = spans.next()?;
    for (start, end) in spans {
        if start.0 > high.0 && !meet(start.1, high.1) {
            return None;
        }
        if end.0 > high.0 {
            high = end;
        }
    }
    Some((low.1, high.1))
}

/// A piece of a circle: the centre, and the arc's ends the way it runs (anticlockwise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcPiece {
    /// The circle's centre.
    pub centre: Vec2,
    /// Where the arc starts.
    pub from: Vec2,
    /// Where it ends.
    pub to: Vec2,
}

/// What arcs of one circle make together ([`joined_arcs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JoinedArcs {
    /// One arc.
    Arc(ArcPiece),
    /// The whole circle.
    Circle {
        /// The circle's centre.
        centre: Vec2,
        /// Its radius.
        radius: f64,
    },
}

/// Result of [`join_circle_arcs`]: the combined span, and whether any two pieces overlapped.
struct ArcSpan {
    joined: JoinedArcs,
    overlapped: bool,
}

fn join_circle_arcs(pieces: &[ArcPiece]) -> Option<ArcSpan> {
    let &ArcPiece { centre, from, .. } = pieces.first()?;
    let radius = from.dist(centre);
    let on_circle = |p: &ArcPiece| {
        meet(p.centre, centre) && (p.from.dist(p.centre) - radius).abs() <= end_gap(radius)
    };
    if !pieces.iter().all(on_circle) {
        return None;
    }
    let gap = end_gap(radius);
    if radius <= gap {
        return None;
    }
    let gap = gap / radius;
    let turn = |p: Vec2, q: Vec2| {
        let [p, q] = [p - centre, q - centre].map(|r| det::atan2(r.y, r.x));
        (q - p).rem_euclid(TAU)
    };
    // Read round the circle from the piece the arc starts with, they leave no gap; from another,
    // the arc's own opening is one.
    pieces.iter().find_map(|first| {
        let mut spans: Vec<_> = pieces
            .iter()
            .map(|p| {
                let from = turn(first.from, p.from);
                // (a piece that starts within the gap before `first`)
                let from = if from > TAU - gap { from - TAU } else { from };
                (from, from + turn(p.from, p.to), p)
            })
            .collect();
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut spans = spans.into_iter();
        let (low, mut high, start) = spans.next()?;
        let mut end = start;
        let mut overlapped = false;
        for (from, to, piece) in spans {
            if from > high + gap {
                return None;
            }
            if from < high - gap.min(0.5 * (to - from)) {
                overlapped = true;
            }
            if to > high {
                (high, end) = (to, piece);
            }
        }
        let joined = if high - low >= TAU - gap {
            JoinedArcs::Circle { centre, radius }
        } else {
            JoinedArcs::Arc(ArcPiece {
                centre,
                from: start.from,
                to: end.to,
            })
        };
        Some(ArcSpan { joined, overlapped })
    })
}

/// The arc, or the whole circle, that `pieces`, arcs of one circle in any order, make together, on
/// the first one's centre and radius. It is a whole circle only where they cover the full turn: that
/// every end lies on another's start does not say so, as pieces shorter than the gap they are
/// compared within lie on each other's ends whichever way they run.
#[must_use]
pub fn joined_arcs(pieces: &[ArcPiece]) -> Option<JoinedArcs> {
    join_circle_arcs(pieces).map(|span| span.joined)
}

/// The one open arc that overlapping arcs of one circle cover together, with its end placed on the
/// circle of its centre and start. Used for the two rims of a partial round wall seen along its
/// axis, including when a seam splits each rim into pieces. `None` when the pieces do not overlap
/// (distinct pieces of an open chain), cover the whole circle, leave a gap, or lie on different
/// circles.
#[must_use]
pub fn overlapping_open_arc(pieces: &[ArcPiece]) -> Option<ArcPiece> {
    if pieces.len() < 2 || pieces.len() > 256 {
        return None;
    }
    let ArcSpan {
        joined: JoinedArcs::Arc(ArcPiece { centre, from, to }),
        overlapped: true,
    } = join_circle_arcs(pieces)?
    else {
        return None;
    };
    let radius = from.dist(centre);
    let to = (to - centre)
        .normalized()
        .map_or(to, |u| centre + u * radius);
    (!meet(from, to)).then_some(ArcPiece { centre, from, to })
}

/// Whether a spline with the control points `before` runs on, where it ends, into the one with the
/// control points `after`: their first legs away from the cut point in opposite directions, within
/// [`RUNS_ON`]. A leg has a direction once it is longer than the rounding of its ends, however
/// short of the gap between two pieces it is. Two splines that meet at a corner join into a valid
/// curve too, with the corner in it, but they are not the pieces of one.
#[must_use]
pub fn runs_on(before: &[Vec2], after: &[Vec2]) -> bool {
    let leg = |cut: Vec2, p: Vec2| {
        (cut.dist(p) > rounding(cut.len().max(p.len())))
            .then(|| (p - cut).normalized())
            .flatten()
    };
    let back = before
        .split_last()
        .and_then(|(end, rest)| rest.iter().rev().find_map(|p| leg(*end, *p)));
    let on = after
        .split_first()
        .and_then(|(start, rest)| rest.iter().find_map(|p| leg(*start, *p)));
    back.zip(on)
        .is_some_and(|(back, on)| (back + on).len() <= RUNS_ON)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// Straight pieces in any order and either way round give the whole segment, the way the first
    /// one runs; a gap between them, or a piece off the line, gives none.
    #[test]
    fn segments_join_only_along_one_line_without_a_gap() {
        let whole = Some((at(0.0, 0.0), at(30.0, 40.0)));
        let (p, q) = (at(6.0, 8.0), at(18.0, 24.0));
        let first = (at(0.0, 0.0), p);
        assert_eq!(
            joined_segments(&[first, (q, at(30.0, 40.0)), (p, q)]),
            whole
        );
        // folded back over itself, as an arc seen edge on
        assert_eq!(joined_segments(&[first, (at(30.0, 40.0), p)]), whole);
        assert_eq!(
            joined_segments(&[first, (q, at(30.0, 40.0))]),
            None,
            "a gap"
        );
        assert_eq!(
            joined_segments(&[first, (p, at(18.0, 24.1))]),
            None,
            "off the line"
        );
        assert_eq!(joined_segments(&[]), None);
    }

    /// Far from the origin an end is met within the rounding of its coordinates too; 1 µm apart is
    /// two points anywhere near it.
    #[test]
    fn ends_meet_within_the_cut_and_the_rounding_of_far_coordinates() {
        assert!(meet(at(0.0, 0.0), at(1.9e-5, 0.0)));
        assert!(!meet(at(0.0, 0.0), at(1e-3, 0.0)));
        assert!(meet(at(1e6, 0.0), at(1e6 + 9e-4, 0.0)));
    }

    /// Arcs of two circles are not one arc, though they run end to end.
    #[test]
    fn arcs_of_two_circles_do_not_join() {
        let arc = |centre: Vec2, from: Vec2, to: Vec2| ArcPiece { centre, from, to };
        let origin = at(0.0, 0.0);
        let first = arc(origin, at(5.0, 0.0), at(0.0, 5.0));
        let on = arc(origin, at(0.0, 5.0), at(-5.0, 0.0));
        let want = arc(origin, at(5.0, 0.0), at(-5.0, 0.0));
        assert_eq!(joined_arcs(&[on, first]), Some(JoinedArcs::Arc(want)));
        // the same start, on a circle of radius 3 round (0, 2)
        let other = arc(at(0.0, 2.0), at(0.0, 5.0), at(-3.0, 2.0));
        assert_eq!(joined_arcs(&[first, other]), None);
    }

    /// Overlapping arcs on one circle collapse to their combined open arc only when they overlap
    /// and leave part of the circle open; distinct consecutive arcs, full circles, and disjoint
    /// arcs return none.
    #[test]
    fn overlapping_open_arc_joins_only_overlapping_partial_turns() {
        let on = |deg: f64| {
            let rad = deg.to_radians();
            at(10.0 * det::cos(rad), 10.0 * det::sin(rad))
        };
        let arc = |from: f64, to: f64| ArcPiece {
            centre: at(0.0, 0.0),
            from: on(from),
            to: on(to),
        };
        let same_arc = |got: Option<ArcPiece>, from: f64, to: f64| {
            let Some(ArcPiece {
                centre,
                from: a,
                to: b,
            }) = got
            else {
                return false;
            };
            centre.dist(at(0.0, 0.0)) < 1e-9 && a.dist(on(from)) < 1e-9 && b.dist(on(to)) < 1e-9
        };
        // Two identical half-turns (top and bottom rims of a half-cylinder).
        assert!(same_arc(
            overlapping_open_arc(&[arc(0.0, 180.0), arc(0.0, 180.0)]),
            0.0,
            180.0
        ));
        // Seam-split half-turn: both rims split at 35°.
        assert!(same_arc(
            overlapping_open_arc(&[
                arc(35.0, 180.0),
                arc(35.0, 180.0),
                arc(0.0, 35.0),
                arc(0.0, 35.0),
            ]),
            0.0,
            180.0
        ));
        // One rim split, the other whole.
        assert!(same_arc(
            overlapping_open_arc(&[arc(0.0, 35.0), arc(35.0, 180.0), arc(0.0, 180.0)]),
            0.0,
            180.0
        ));
        // Non-overlapping distinct pieces (e.g. a face link with omitted edges) stay separate.
        assert_eq!(
            overlapping_open_arc(&[arc(0.0, 90.0), arc(90.0, 180.0)]),
            None
        );
        // A full circle (once or twice) is not an open arc.
        assert_eq!(
            overlapping_open_arc(&[arc(0.0, 180.0), arc(180.0, 360.0)]),
            None
        );
        assert_eq!(
            overlapping_open_arc(&[
                arc(0.0, 180.0),
                arc(180.0, 360.0),
                arc(0.0, 180.0),
                arc(180.0, 360.0),
            ]),
            None
        );
        // Disjoint arcs with a gap do not join.
        assert_eq!(
            overlapping_open_arc(&[
                arc(0.0, 60.0),
                arc(0.0, 60.0),
                arc(120.0, 180.0),
                arc(120.0, 180.0),
            ]),
            None
        );
    }
}
