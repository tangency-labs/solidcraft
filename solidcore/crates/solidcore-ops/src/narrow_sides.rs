//! The narrow sides of an imported body that can become one edge once the edges at their corners hold
//! what their gaps ask for (`solidcore::heal::narrow_sides`, where every bound is proved), written on
//! the body's record. Only tolerances are written, no curve, surface, point or pcurve; what makes the
//! side one edge is the heal that follows ([`crate::heal::heal_tolerance_defects`]).

use solidcore::heal::narrow_sides as kernel;
use solidcore::math::Point3;
use solidcore::topology::EdgeId;
use solidcore_record::brep::Brep as Record;

use crate::body::Body;
use crate::order::Order;
use crate::session::{measure_body, read_body};
use crate::Result;

/// A side [`widened`] gave the tolerance it needs to become one edge.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrowSide {
    /// Its record face.
    pub face: usize,
    /// A bound of how wide it is, mm.
    pub width: f64,
    /// A bound of how far its short edge lies off a face it bounds, mm.
    pub gap: f64,
    /// The largest tolerance the kernel holds at its corners now, mm (half the record's).
    pub tolerance: f64,
    /// Where its four corners were.
    corners: [Point3; 4],
}

/// `record` with the edges at the corners of each of its narrow sides given the tolerance they need
/// and their vertices at least that, and those sides in the order of their faces; `None` where it has
/// none. `body` and `order` are the record's own, `refused` the edges its check refuses for being
/// shorter than their tolerance (`EdgeId::index`, as the check names them), `most` the largest
/// tolerance the kernel may hold for it, mm. The check names the edges of a body of its own, made from
/// the same record: both number their edges in the record's order, so an index is the same edge in both.
///
/// # Errors
/// The kernel's (a dangling entity in `order`, a cancel, no fuel).
pub fn widened(
    record: &Record,
    body: &Body,
    order: &Order,
    refused: &[u32],
    most: f64,
) -> Result<Option<(Record, Vec<NarrowSide>)>> {
    if refused.is_empty() {
        return Ok(None);
    }
    let found = read_body("narrow_sides::widened", body, |k, b| {
        let named = |e: EdgeId| refused.contains(&e.index());
        kernel::narrow_sides(k, b, &named, most).map(Some)
    })?;
    let Some(found) = found.filter(|sides| !sides.is_empty()) else {
        return Ok(None);
    };
    let mut out = record.clone();
    let mut sides = Vec::new();
    for side in found {
        raise(&mut out, order, &side.edges);
        let Some(face) = order.faces.iter().position(|f| *f == side.face) else {
            return Ok(None);
        };
        sides.push(NarrowSide {
            face,
            width: side.width,
            gap: side.gap,
            tolerance: side.tolerance,
            corners: side.points,
        });
    }
    sides.sort_by_key(|s| s.face);
    Ok(Some((out, sides)))
}

/// Gives each of `edges` at least that tolerance in `record`, whose order is `order`, and its vertices
/// at least the edge's.
pub(crate) fn raise(record: &mut Record, order: &Order, edges: &[(EdgeId, f64)]) {
    for &(id, tolerance) in edges {
        for (e, _) in (record.edges.iter_mut().zip(&order.edges)).filter(|(_, i)| **i == id) {
            e.tolerance = e.tolerance.max(kernel::stated(tolerance));
            for v in e.vertices {
                if let Some(v) = record.vertices.get_mut(v as usize) {
                    v.tolerance = v.tolerance.max(e.tolerance);
                }
            }
        }
    }
}

/// Whether what the edges and vertices at each of `sides` hold in the healed `body` is proved clear of
/// everything they do not bound (`solidcore::heal::narrow_sides::stay_clear`), on a copy of it.
///
/// # Errors
/// The kernel's (a cancel, no fuel).
pub fn stay_clear(body: &Body, sides: &[NarrowSide]) -> Result<bool> {
    let places: Vec<_> = sides.iter().map(|s| (s.corners, s.tolerance)).collect();
    clear_at(body, &places)
}

/// [`stay_clear`] at these places: where the corners were, and the tolerance the kernel holds there.
pub(crate) fn clear_at(body: &Body, places: &[([Point3; 4], f64)]) -> Result<bool> {
    measure_body("narrow_sides::stay_clear", body, |k, b| {
        kernel::stay_clear(k, b, places).map(Some)
    })
    .map(|clear| clear == Some(true))
}

#[cfg(test)]
pub(crate) mod tests {
    use solidcore_record::brep::Surface;
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    use super::*;

    /// A 20 x 10 x 5 mm block with its corner at (20, 0) cut by a side `leg` * sqrt(2) wide, whose top
    /// plane is then put `off` below its edges, their tolerances three times that; and the side's top
    /// and bottom edge.
    fn block(leg: f64, off: f64) -> (Record, usize, usize) {
        let cut = [(20.0 - leg, 0.0), (20.0, leg)];
        prism(
            &[&[(0.0, 0.0)], &cut[..], &[(20.0, 10.0), (0.0, 10.0)]].concat(),
            off,
        )
    }

    /// [`block`] over any `outline` with a short side at (20, 0).
    pub(crate) fn prism(outline: &[(f64, f64)], off: f64) -> (Record, usize, usize) {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
        };
        let region = Region2 {
            outer: Loop2::polygon(
                &outline
                    .iter()
                    .map(|&(x, y)| Vec2::new(x, y))
                    .collect::<Vec<_>>(),
            ),
            holes: Vec::new(),
        };
        let made = crate::prism::extrude_planar_regions(&plane, &[region], 0.0, 5.0).unwrap();
        let (mut record, _) = made.to_record().unwrap();
        let mut top = None;
        for (i, f) in record.faces.iter_mut().enumerate() {
            if let Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } = &mut f.surface
            {
                let level = |a: &[f64; 3]| a[2].abs() < 1e-9;
                if level(u_axis) && level(v_axis) && origin[2] > 4.0 {
                    origin[2] -= off;
                    top = Some(i);
                }
            }
        }
        let top = top.unwrap_or_else(|| panic!("no top plane: {:?}", record.faces));
        // as a file that states 0.001 mm: an edge may hold 990 times what its body does
        record.tolerance = 1e-3;
        for t in (record.edges.iter_mut().map(|e| &mut e.tolerance))
            .chain(record.vertices.iter_mut().map(|v| &mut v.tolerance))
        {
            *t = t.max(1e-3);
        }
        for e in &mut record.edges {
            if e.uses.iter().any(|u| u.face as usize == top) {
                e.tolerance = e.tolerance.max(3.0 * off);
                for v in e.vertices {
                    let v = &mut record.vertices[v as usize];
                    v.tolerance = v.tolerance.max(3.0 * off);
                }
            }
        }
        let short = |z: f64| {
            let at = |v: u32| record.vertices[v as usize].point;
            let found = record.edges.iter().position(|e| {
                e.vertices.iter().all(|&v| {
                    let [x, y, w] = at(v);
                    x > 19.9 && y < 0.1 && (w - z).abs() < 1e-9
                })
            });
            found.expect("a short edge")
        };
        let ends = (short(5.0), short(0.0));
        (record, ends.0, ends.1)
    }

    /// The narrow side is found where the check refuses its edge, and the edges at its corners, alone,
    /// get twice their gap and the move (in the record: four times); not for an edge the check does not
    /// name, nor past `most`, nor where the edge is longer than twice its gap.
    #[test]
    fn the_edges_at_a_narrow_side_get_what_their_gaps_ask_for() {
        let (leg, off) = (3e-3, 1e-2);
        let (record, top, bottom) = block(leg, off);
        let (body, order) = Body::from_record(&record, true).unwrap();
        let id = |e: usize| order.edges[e].index();
        let sides =
            |refused: &[u32], most: f64| widened(&record, &body, &order, refused, most).unwrap();
        assert_eq!(sides(&[], 0.05), None);
        assert_eq!(
            sides(&[id(bottom)], 0.05),
            None,
            "the bottom edge has no gap"
        );
        assert_eq!(sides(&[id(top)], 0.02), None, "0.024 mm needed");
        for refused in [vec![id(top)], vec![id(bottom), id(top)]] {
            let (wide, sides) = sides(&refused, 0.05).expect("the side");
            let [side] = sides.as_slice() else {
                panic!("{sides:?}")
            };
            let reach = leg * std::f64::consts::FRAC_1_SQRT_2;
            assert!((side.width - 2.0 * reach).abs() < 1e-9, "{side:?}");
            assert!((off..1.02 * off).contains(&side.gap), "{side:?}");
            let needed = 2.0 * (off + reach);
            assert!(
                (needed..1.02 * needed).contains(&side.tolerance),
                "{side:?}"
            );
            let corners: Vec<u32> = [top, bottom]
                .iter()
                .flat_map(|&e| record.edges[e].vertices)
                .collect();
            for (i, (was, is)) in record.edges.iter().zip(&wide.edges).enumerate() {
                let at_the_side = was.vertices.iter().any(|v| corners.contains(v));
                assert_eq!(is.tolerance > was.tolerance, at_the_side, "edge {i}");
                let most = if at_the_side {
                    2.0 * side.tolerance
                } else {
                    was.tolerance
                };
                assert!(
                    is.tolerance <= most,
                    "edge {i}: {} over {most}",
                    is.tolerance
                );
            }
        }
        let (record, top, _) = block(2e-2, off);
        let (body, order) = Body::from_record(&record, true).unwrap();
        let refused = [order.edges[top].index()];
        assert_eq!(
            widened(&record, &body, &order, &refused, 0.05).unwrap(),
            None
        );
    }

    /// An edge of a plate 0.02 mm thick whose tube is 0.025 mm wide reaches the plate's other side, in a
    /// plate of 0.2 mm it does not.
    #[test]
    fn a_tube_that_reaches_the_other_side_of_a_plate_is_not_clear() {
        for (thick, clear) in [(0.2, true), (0.02, false)] {
            let made = crate::make_box([0.0; 3], [10.0, 10.0, thick]).unwrap();
            let (mut record, _) = made.to_record().unwrap();
            let flat = |e: &solidcore_record::brep::Edge| {
                let [a, b] = e.vertices.map(|v| record.vertices[v as usize].point);
                a[2] == b[2]
            };
            let wide = record
                .edges
                .iter()
                .position(flat)
                .expect("an edge along the plate");
            record.edges[wide].tolerance = 0.05;
            let ends = record.edges[wide].vertices;
            for v in ends {
                record.vertices[v as usize].tolerance = 0.05;
            }
            let at = |v: u32| {
                let [x, y, z] = record.vertices[v as usize].point;
                Point3::new(x, y, z)
            };
            let side = NarrowSide {
                face: 0,
                width: 0.0,
                gap: 0.0,
                tolerance: 1e-3,
                corners: [at(ends[0]), at(ends[1]), at(ends[0]), at(ends[1])],
            };
            let (body, _) = Body::from_record(&record, true).unwrap();
            assert_eq!(stay_clear(&body, &[side]).unwrap(), clear, "{thick}");
        }
    }
}
