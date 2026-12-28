//! The short edges of an imported body that can become a vertex once the edges beside them hold what
//! their gaps ask for (`solidcore::heal::short_edges`, where every bound is proved), written on the
//! body's record as [`crate::narrow_sides`] writes a side's. Only tolerances are written; what makes
//! the edge a vertex is the heal that follows ([`crate::heal::heal_tolerance_defects`]).

use solidcore::heal::short_edges as kernel;
use solidcore::math::Point3;
use solidcore::topology::EdgeId;
use solidcore_record::brep::Brep as Record;

use crate::body::Body;
use crate::narrow_sides::{clear_at, raise};
use crate::order::Order;
use crate::session::read_body;
use crate::Result;

/// An edge [`widened`] gave its neighbours the tolerance to do without.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortEdge {
    /// A bound of how long it is, mm.
    pub length: f64,
    /// A bound of how far an edge beside it lies off a face it bounds, mm.
    pub gap: f64,
    /// The largest tolerance an edge at its ends needs, mm, as the kernel holds it (half the record's).
    pub tolerance: f64,
    /// Where its two ends were.
    ends: [Point3; 2],
}

/// `record` with the edges beside each of its short edges given the tolerance they need and their
/// vertices at least that, and those short edges; `None` where it has none. The arguments are
/// [`crate::narrow_sides::widened`]'s.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn widened(
    record: &Record,
    body: &Body,
    order: &Order,
    refused: &[u32],
    most: f64,
) -> Result<Option<(Record, Vec<ShortEdge>)>> {
    if refused.is_empty() {
        return Ok(None);
    }
    let found = read_body("short_edges::widened", body, |k, b| {
        let named = |e: EdgeId| refused.contains(&e.index());
        kernel::short_edges(k, b, &named, most).map(Some)
    })?;
    let Some(found) = found.filter(|edges| !edges.is_empty()) else {
        return Ok(None);
    };
    let mut out = record.clone();
    let mut edges = Vec::new();
    for e in found {
        raise(&mut out, order, &e.edges);
        edges.push(ShortEdge {
            length: e.length,
            gap: e.gap,
            tolerance: e.tolerance,
            ends: e.points,
        });
    }
    Ok(Some((out, edges)))
}

/// Whether what the edges and vertices hold where each of `edges` was in the healed `body` is proved
/// clear of everything they do not bound ([`crate::narrow_sides::stay_clear`]).
///
/// # Errors
/// The kernel's (a cancel, no fuel).
pub fn stay_clear(body: &Body, edges: &[ShortEdge]) -> Result<bool> {
    let places: Vec<_> = (edges.iter())
        .map(|e| {
            let [p, q] = e.ends;
            ([p, q, p, q], e.tolerance)
        })
        .collect();
    clear_at(body, &places)
}

#[cfg(test)]
mod tests {
    use solidcore_record::brep::Curve;

    use super::*;
    use crate::narrow_sides::tests::prism;

    /// The corner at (20, 0) cut by a side this * sqrt(2) wide.
    const LEG: f64 = 6e-4;

    /// How far each end of that side's edges is from their middle.
    const REACH: f64 = LEG * std::f64::consts::FRAC_1_SQRT_2;

    fn cut_block() -> (Record, usize) {
        let outline = [
            (0.0, 0.0),
            (20.0 - LEG, 0.0),
            (20.0, LEG),
            (20.0, 10.0),
            (0.0, 10.0),
        ];
        let (record, top, _) = prism(&outline, 0.0);
        (record, top)
    }

    /// What [`widened`] makes of `record` where the check refuses its edge `short`.
    fn asked(record: &Record, short: usize, most: f64) -> Option<(Record, Vec<ShortEdge>)> {
        let (body, order) = Body::from_record(record, true).unwrap();
        let refused = [order.edges[short].index()];
        widened(record, &body, &order, &refused, most).unwrap()
    }

    /// The four edges beside the short one, and no other, get twice how far their ends move (in the
    /// record: four times). Nothing is written past `most`, nor where they hold that already.
    #[test]
    fn the_edges_beside_a_short_one_get_what_the_move_asks_for() {
        let (record, top) = cut_block();
        let (wide, edges) = asked(&record, top, 0.05).expect("the short edge");
        let [edge] = edges.as_slice() else {
            panic!("{edges:?}")
        };
        assert!((edge.length - 2.0 * REACH).abs() < 1e-9, "{edge:?}");
        let needed = 2.0 * REACH;
        assert!(
            (needed..1.05 * needed).contains(&edge.tolerance),
            "{edge:?}"
        );
        let ends = record.edges[top].vertices;
        for (i, (was, is)) in record.edges.iter().zip(&wide.edges).enumerate() {
            let beside = i != top && was.vertices.iter().any(|v| ends.contains(v));
            assert_eq!(is.tolerance > was.tolerance, beside, "edge {i}");
        }
        assert_eq!(asked(&record, top, 1.9 * REACH), None);
        let mut held = record;
        for e in &mut held.edges {
            e.tolerance = 5e-3;
        }
        assert_eq!(asked(&held, top, 0.05), None);
    }

    /// An edge whose curve stops short of its vertex moves its end from there.
    #[test]
    fn an_edge_that_ends_short_of_its_vertex_needs_more() {
        let (mut record, top) = cut_block();
        let at = |v: u32| record.vertices[v as usize].point;
        let front = |e: &solidcore_record::brep::Edge| {
            e.vertices
                .iter()
                .all(|&v| at(v)[1] == 0.0 && at(v)[2] > 4.0)
        };
        let front = record.edges.iter().position(front).expect("the front edge");
        let short_by = 4e-4;
        let Curve::Line { start, end } = &mut record.edges[front].curve else {
            panic!("a straight edge")
        };
        // slid along its own line, away from the short edge: its other end is as far past its faces
        start[0] -= short_by;
        end[0] -= short_by;
        let (_, edges) = asked(&record, top, 0.05).expect("the short edge");
        assert!(
            (short_by..1.02 * short_by).contains(&edges[0].gap),
            "{edges:?}"
        );
        let moves = edges[0].tolerance / 2.0 - edges[0].gap;
        let (x, y) = (short_by + LEG / 2.0, LEG / 2.0);
        let needed = x * x + y * y;
        let given = moves * moves;
        assert!(
            (needed..1.1 * needed).contains(&given),
            "{given}, not {needed}"
        );
    }

    /// A short edge of a three-sided face stays, and so does one beside another short edge.
    #[test]
    fn a_short_edge_of_a_triangle_or_beside_another_stays() {
        let triangle = [(0.0, 10.0), (20.0 - LEG, 0.0), (20.0, LEG)];
        let two = [
            (0.0, 0.0),
            (20.0 - 2.0 * LEG, 0.0),
            (20.0 - 0.6 * LEG, 0.6 * LEG),
            (20.0, 2.0 * LEG),
            (20.0, 10.0),
            (0.0, 10.0),
        ];
        for outline in [&triangle[..], &two[..]] {
            let (record, short, _) = prism(outline, 0.0);
            assert_eq!(asked(&record, short, 0.05), None, "{outline:?}");
        }
    }
}
