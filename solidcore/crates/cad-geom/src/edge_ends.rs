//! Which end of an edge is which when the edge is read a second time, after the model changed: the
//! plain 2D maths by which a dimension on one end of a projected edge stays on that end.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`same_place`] | whether two readings of a point are the same point |
//! | [`ends_now`] | whether an edge's ends are read in the order they were, or swapped |

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom;

/// How an edge's two ends are read now, against how they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndsNow {
    /// The first end is the first one still, and the second the second.
    InOrder,
    /// The edge lies where it did and is read from its other end.
    Swapped,
}

/// Whether `p` and `q` are one point read twice: no further apart than `rel` times one plus the
/// larger of their distances from the origin.
#[must_use]
pub fn same_place(p: Vec2, q: Vec2, rel: f64) -> bool {
    p.dist(q) <= rel * (1.0 + p.len().max(q.len()))
}

/// Which end of an edge that ran from `was[0]` to `was[1]` each end of `now` is, by their places
/// alone, each compared as [`same_place`] does with `rel`. The ends are in order where both moved
/// alike, or where one of them is still at its place. They are swapped where each lies just where
/// the other did.
///
/// Both ends moved alike where the way from one to the other is the same as before. That is told to
/// within `rel` times one plus the edge's length, however far the edge went.
///
/// `None` where the places don't say: an edge that turned and moved, and one whose ends moved alike
/// only when they are taken the other way round. The latter is an edge read from its other end that
/// also moved, or one that turned half way round.
#[must_use]
pub fn ends_now(was: [Vec2; 2], now: [Vec2; 2], rel: f64) -> Option<EndsNow> {
    let ([a, b], [a_now, b_now]) = (was, now);
    let near = |p: Vec2, q: Vec2| same_place(p, q, rel);
    let along = b - a;
    if near(a_now - b_now, along) {
        return (near(a, b_now) && near(b, a_now)).then_some(EndsNow::Swapped);
    }
    let in_order = near(b_now - a_now, along) || near(a, a_now) || near(b, b_now);
    in_order.then_some(EndsNow::InOrder)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REL: f64 = 1e-6;

    /// An upright edge 30 long, from the origin up. Moved as it is, or with one end where it was,
    /// its ends are in order. With each end where the other was they are swapped. Read from the top
    /// 100 higher, both ends moved by 100 when taken the other way round, and an edge that also
    /// turned half way round is read just so: which of the two it is can't be told.
    #[test]
    fn an_edges_ends_are_told_apart_only_where_their_places_say() {
        let was = [Vec2::new(0.0, 0.0), Vec2::new(0.0, 30.0)];
        for (from, to, wanted) in [
            ([0.0, 0.0], [0.0, 30.0], Some(EndsNow::InOrder)),
            ([40.0, 100.0], [40.0, 130.0], Some(EndsNow::InOrder)),
            // Longer from its foot, and from its top.
            ([0.0, 0.0], [0.0, 70.0], Some(EndsNow::InOrder)),
            ([0.0, -20.0], [0.0, 30.0], Some(EndsNow::InOrder)),
            // Turned about its foot.
            ([0.0, 0.0], [30.0, 0.0], Some(EndsNow::InOrder)),
            ([0.0, 30.0], [0.0, 0.0], Some(EndsNow::Swapped)),
            ([0.0, 130.0], [0.0, 100.0], None),
            // Moved up by its own length and read from the top: its foot is where its top was.
            ([0.0, 60.0], [0.0, 30.0], None),
            // Lying down, away from where it was.
            ([100.0, 0.0], [130.0, 0.0], None),
        ] {
            let now = [Vec2::from(from), Vec2::from(to)];
            assert_eq!(ends_now(was, now, REL), wanted, "{from:?} to {to:?}");
        }
    }

    /// Whether an edge only moved is told by its own length, not by how far it went. 1e6 to the right,
    /// where 1e-6 of the way is 1, an edge 30 long that is 30.5 long there has changed, and one 0.4 long
    /// is still told from the same edge read from its other end.
    #[test]
    fn an_edge_that_went_far_is_compared_by_its_own_length() {
        let far = 1e6;
        for (length, from, to, wanted) in [
            (30.0, 0.0, 30.0, Some(EndsNow::InOrder)),
            (30.0, 0.0, 30.5, None),
            (0.4, 0.0, 0.4, Some(EndsNow::InOrder)),
            (0.4, 0.4, 0.0, None),
        ] {
            let was = [Vec2::new(0.0, 0.0), Vec2::new(0.0, length)];
            let now = [Vec2::new(far, from), Vec2::new(far, to)];
            assert_eq!(
                ends_now(was, now, REL),
                wanted,
                "{length} long, now from {from} to {to}"
            );
        }
    }

    /// At the origin 1e-6 is the most two readings differ by, and 1000 away from it 1.001e-3.
    #[test]
    fn the_same_place_is_told_relative_to_how_far_out_it_is() {
        for (x, off, wanted) in [
            (0.0, 0.9e-6, true),
            (0.0, 1.1e-6, false),
            (1000.0, 1.0e-3, true),
            (1000.0, 1.1e-3, false),
        ] {
            let (p, q) = (Vec2::new(x, 0.0), Vec2::new(x, off));
            assert_eq!(same_place(p, q, REL), wanted, "{off} at {x}");
        }
    }
}
