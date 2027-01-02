//! A record's straight trims that end past their edges' ends or short of them, drawn from the edges
//! again by the kernel's [`solidcore::line_trims`] primitive (which computes every point).
//!
//! A cut that ends on an imported edge that lies off its face leaves one: the new edge's trim ends
//! past its end, or short of it where the loose edge bows inwards. The record is refused
//! ([`crate::record_check::agreement`]), though the shape is right. Drawn from its edge, the trim
//! ends where the edge does. The loop is then open in (u, v) at that corner by the gap, which the
//! vertex there covers, as the kernel leaves it where it builds such a trim from a record.

use solidcore::line_trims as k;
use solidcore::Vec3;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Loop, Surface, Vertex};

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// Draws the straight trims of `record` on its flat faces that are farther off their straight edges
/// than the edges' tolerances from the edges again, where the vertices cover the way
/// ([`k::drawn_from_edge`]), and widens a face's (u, v) box where it does not hold one. Everything
/// else stays as it is to the bit, every tolerance too.
pub fn lay(record: &mut Brep) {
    let Brep {
        faces,
        edges,
        vertices,
        ..
    } = record;
    for face in faces {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = &face.surface
        else {
            continue;
        };
        if face.nurbs.is_some() {
            continue;
        }
        let plane = k::Plane {
            origin: v(*origin),
            u_axis: v(*u_axis),
            v_axis: v(*v_axis),
        };
        for l in &mut face.loops {
            let Loop::Edges { edges: uses } = l else {
                continue;
            };
            for at in uses {
                let edge = edges.get(at.edge as usize);
                let Some(ends) = edge.and_then(|e| laid(&plane, e, &at.pcurve, vertices)) else {
                    continue;
                };
                let Curve2::Spline { points, .. } = &mut *at.pcurve else {
                    continue;
                };
                for (point, end) in points.iter_mut().zip(ends) {
                    *point = end;
                    for (side, x) in face.domain.iter_mut().zip(end) {
                        *side = [side[0].min(x), side[1].max(x)];
                    }
                }
            }
        }
    }
}

/// Where `trim` of `edge` on `plane` starts and ends once it is drawn from the edge, `None` where it
/// stays as it is.
fn laid(
    plane: &k::Plane,
    edge: &Edge,
    trim: &Curve2,
    vertices: &[Vertex],
) -> Option<[[f64; 2]; 2]> {
    let (Curve::Line { start, end }, None, Curve2::Spline { knots, points }) =
        (&edge.curve, &edge.nurbs, trim)
    else {
        return None;
    };
    let (&[first, last], &[from, .., to]) = (points.as_slice(), knots.as_slice()) else {
        return None;
    };
    if [from, to] != edge.interval {
        return None; // (its ends are not where the edge's are read)
    }
    let corner = |i: u32| vertices.get(i as usize).map(|x| (v(x.point), x.tolerance));
    let [a, b] = edge.vertices;
    let line = k::Edge {
        line: [v(*start), v(*end)],
        interval: edge.interval,
        tolerance: edge.tolerance,
        vertices: [corner(a)?, corner(b)?],
    };
    k::drawn_from_edge(plane, &line, [first, last])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{make_box, make_cylinder};
    use crate::record_check::agreement;

    /// How far past its edge's end, or short of it, the trim ends.
    const GAP: f64 = 0.03;

    /// A 20 x 20 x 10 box, its vertices 0.04 mm wide, and one edge of it on a side along x.
    fn wide_cornered_box() -> (Brep, usize) {
        let mut b = make_box([0.0; 3], [20.0, 20.0, 10.0])
            .unwrap()
            .to_record()
            .unwrap()
            .0;
        b.vertices.iter_mut().for_each(|v| v.tolerance = 0.04);
        b.faces
            .iter_mut()
            .flat_map(|f| &mut f.domain)
            .for_each(|side| *side = [side[0] - 1.0, side[1] + 1.0]);
        let long = b.edges.iter().position(|e| {
            let [p, q] = e.vertices.map(|v| b.vertices[v as usize].point);
            (p[0] - q[0]).abs() == 20.0
        });
        (b, long.unwrap())
    }

    /// The two ends of the first trim of edge `edge`.
    fn trim(b: &mut Brep, edge: usize) -> &mut [[f64; 2]] {
        let at = b.edges[edge].uses[0];
        let Loop::Edges { edges } = &mut b.faces[at.face as usize].loops[at.r#loop as usize] else {
            panic!("an edge loop")
        };
        let Curve2::Spline { points, .. } = &mut *edges[at.position as usize].pcurve else {
            panic!("a straight trim")
        };
        points
    }

    /// `b` with that trim carried on along its own line, past its end, by `gap` (short of its end
    /// for one below zero).
    fn carried_on(b: &Brep, edge: usize, gap: f64) -> Brep {
        let mut b = b.clone();
        let points = trim(&mut b, edge);
        let [p, q] = [points[0], points[1]];
        points[1] = std::array::from_fn(|i| q[i] + (q[i] - p[i]) / 20.0 * gap);
        b
    }

    /// A trim that ends 0.03 mm past its edge's end, or 0.03 mm short of it, is refused, and passes
    /// once it is laid. Every other trim, every edge, vertex and tolerance is as it was.
    #[test]
    fn a_trim_that_ends_past_its_edge_or_short_of_it_is_laid_on_it() {
        let (clean, long) = wide_cornered_box();
        agreement(&clean).unwrap();
        for gap in [GAP, -GAP] {
            let mut b = carried_on(&clean, long, gap);
            agreement(&b).expect_err("the trim is 0.03 mm off at its end");
            lay(&mut b);
            agreement(&b).unwrap();
            let (laid, was) = (
                trim(&mut b, long).to_vec(),
                trim(&mut clean.clone(), long).to_vec(),
            );
            for (laid, was) in laid.iter().zip(&was) {
                assert!(
                    laid.iter().zip(was).all(|(x, y)| (x - y).abs() < 1e-12),
                    "{gap}: {laid:?} against {was:?}"
                );
            }
            trim(&mut b, long).copy_from_slice(&was);
            assert_eq!(b, clean, "{gap}");
        }
    }

    /// A face's (u, v) box that ends where its short trim does grows to hold the end the trim is
    /// laid to, and no further.
    #[test]
    fn a_face_s_box_grows_to_hold_the_end_a_trim_is_laid_to() {
        let (clean, long) = wide_cornered_box();
        let mut b = carried_on(&clean, long, -GAP);
        let [from, to] = [trim(&mut b, long)[0], trim(&mut b, long)[1]];
        let face = b.edges[long].uses[0].face as usize;
        let along = usize::from((to[1] - from[1]).abs() > (to[0] - from[0]).abs());
        let side = usize::from(to[along] > from[along]);
        b.faces[face].domain[along][side] = to[along];
        let mut by_hand = b.faces[face].domain;
        lay(&mut b);
        by_hand[along][side] = trim(&mut b, long)[1][along];
        assert!((by_hand[along][side] - to[along]).abs() > 0.9 * GAP);
        assert_eq!(b.faces[face].domain, by_hand);
    }

    /// Left to the bit: a trim within its edge's tolerance; one whose end, or whose edge's end, the
    /// vertex does not cover; one over more than its edge; one whose edge is off the face; and a
    /// round wall's.
    #[test]
    fn a_trim_that_is_sound_or_that_nothing_covers_is_left() {
        let (clean, long) = wide_cornered_box();
        let near = carried_on(&clean, long, 0.5 * clean.edges[long].tolerance);
        let far = carried_on(&clean, long, 0.05);
        let mut narrow = carried_on(&clean, long, GAP);
        narrow
            .vertices
            .iter_mut()
            .for_each(|v| v.tolerance = 0.9 * GAP);
        let mut short = narrow.clone();
        let [near_end, far_end] = short.edges[long].vertices.map(|v| v as usize);
        let [p, q] = [near_end, far_end].map(|v| short.vertices[v].point);
        short.vertices[far_end].point = std::array::from_fn(|i| q[i] + (q[i] - p[i]) / 20.0 * GAP);
        let mut longer = carried_on(&clean, long, GAP);
        longer.edges[long].interval[1] *= 0.999;
        let mut aside = carried_on(&clean, long, GAP);
        let Curve::Line { start, end } = &mut aside.edges[long].curve else {
            panic!("a straight edge")
        };
        for p in [start, end] {
            *p = [p[0], p[1] - 0.01, p[2] - 0.01];
        }
        let round = make_cylinder([0.0; 3], 5.0, 10.0)
            .unwrap()
            .to_record()
            .unwrap()
            .0;
        for (what, b) in [
            ("sound", near),
            ("past the vertex", far),
            ("a narrow vertex", narrow),
            ("an edge short of its vertex", short),
            ("over more than its edge", longer),
            ("off its face", aside),
            ("round", round),
        ] {
            let mut laid = b.clone();
            lay(&mut laid);
            assert_eq!(laid, b, "{what}");
        }
    }
}
