//! The check that a surface body's free edges keep the way they run (solidcraft#38616):
//! [`FreeEdges::turned`] on sheets built both ways, as a move should leave them and with the free
//! edge the rest of its closed curve.

use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

use solidcore::error::EntityRef;
use solidcore::geom::attribute::ids;
use solidcore::kernel::Kernel;
use solidcore::math::det;
use solidcore::offset::offset_faces::sheet_shape::FreeEdges;
use solidcore::offset::offset_faces::OffsetFacesExecutive;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::brep::p1::edges;
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::{Brep, EdgeId};

use super::{all_fixes, edge_at, face, order};
use crate::blend::{blend, Blend, Corners};
use crate::sweep::{extrude, planar_faces, Curve, DraftCorner};
use crate::trim::remove_faces;
use crate::{make_box, session, Body, Order};

/// The edge of `b` through `at`.
fn edge_through(k: &Kernel, b: &Brep, at: [f64; 3]) -> EdgeId {
    edges(b, None)
        .unwrap()
        .into_iter()
        .find(|&e| {
            let near = edge_closest_point(k, b, e, at.into()).unwrap();
            near.closest.distance < 1e-6
        })
        .unwrap()
}

/// Whether the check says that the free edge of `before` through `was` runs the other way round than
/// the one of `after` through `is`, `reach` from it.
fn turned(before: &Body, was: [f64; 3], after: &Body, is: [f64; 3], reach: f64) -> bool {
    let k = Kernel::default();
    let was = edge_through(&k, &before.lock(), was);
    let is = edge_through(&k, &after.lock(), is);
    let mut free = FreeEdges::marked(&mut before.lock()).unwrap();
    let mut after = after.lock();
    free.turned(&k, &mut after, &[[was, is]], reach).unwrap()
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// The arc about the vertical through `center`, `radius` from it, from `from` over `turn` degrees.
fn arc(center: [f64; 3], radius: f64, from: f64, turn: f64) -> Curve {
    let from = from.to_radians();
    Curve::Arc {
        center,
        axis: [0.0, 0.0, turn.signum()],
        reference: [det::cos(from), det::sin(from), 0.0],
        radius,
        start: 0.0,
        end: turn.abs().to_radians(),
    }
}

/// `quarters` quarters of the oval with the half axes `half` that touches x = 0 and y = 0, from its point
/// at the left, clockwise or not, `z` high: an ellipse, or the closed cubic spline near it.
fn oval(half: [f64; 2], z: f64, quarters: u8, clockwise: bool, cubic: bool) -> Curve {
    let way = if clockwise { -1.0 } else { 1.0 };
    let corner = |q: u8| {
        let angle = PI + way * 0.5 * PI * f64::from(q);
        [det::cos(angle), det::sin(angle)]
    };
    let at = |[x, y]: [f64; 2], w: f64| [half[0] * (1.0 + x), half[1] * (1.0 + y), z, w];
    let sum = |a: [f64; 2], b: [f64; 2], part: f64| [a[0] + part * b[0], a[1] + part * b[1]];
    let handle = 4.0 / 3.0 * (SQRT_2 - 1.0);
    let degree = if cubic { 3 } else { 2 };
    let mut points = vec![at(corner(0), 1.0)];
    let mut knots = vec![0.0; degree + 1];
    for q in 0..quarters {
        let (a, b) = (corner(q), corner(q + 1));
        if cubic {
            points.push(at(sum(a, b, handle), 1.0));
            points.push(at(sum(b, a, handle), 1.0));
        } else {
            points.push(at(sum(a, b, 1.0), FRAC_1_SQRT_2));
        }
        points.push(at(b, 1.0));
        knots.extend(vec![f64::from(q + 1); degree]);
    }
    knots.push(f64::from(quarters));
    Curve::Nurbs {
        degree,
        points,
        knots,
    }
}

/// A flat sheet 60 x 50, `z` high, whose corner at the origin is cut off by a quarter of an oval, or
/// by the other three quarters of it, which meet the sides at the same two points.
fn cut_corner(half: [f64; 2], z: f64, rest: bool, cubic: bool) -> Body {
    let quarters = if rest { 3 } else { 1 };
    let corners = [
        [half[0], 0.0, z],
        [60.0, 0.0, z],
        [60.0, 50.0, z],
        [0.0, 50.0, z],
        [0.0, half[1], z],
    ];
    let mut outline: Vec<Curve> = corners.windows(2).map(|c| line(c[0], c[1])).collect();
    outline.push(oval(half, z, quarters, rest, cubic));
    planar_faces(&outline).unwrap()
}

/// A flat face cut off by a quarter of a circle, an ellipse or a closed cubic spline, moved up by 5 and
/// down by 5: the quarter is let through, the other three quarters, which have the same ends and make a
/// sound face too, are not. So whichever of the two the edge was.
#[test]
fn the_rest_of_a_closed_curve_is_told_from_the_edge() {
    for (half, cubic) in [
        ([10.0, 10.0], false),
        ([12.0, 8.0], false),
        ([12.0, 8.0], true),
    ] {
        // the middle of the quarter, and the far point of the other three
        let near = half.map(|h| h * (1.0 - FRAC_1_SQRT_2));
        let far = [
            half[0] * (1.0 + FRAC_1_SQRT_2),
            half[1] * (1.0 + FRAC_1_SQRT_2),
        ];
        for up in [5.0, -5.0] {
            for was in [false, true] {
                for is in [false, true] {
                    let on = |rest: bool, z: f64| {
                        let [x, y] = if rest { far } else { near };
                        [x, y, z]
                    };
                    let before = cut_corner(half, 0.0, was, cubic);
                    let after = cut_corner(half, up, is, cubic);
                    let said = turned(&before, on(was, 0.0), &after, on(is, up), 5.0);
                    assert_eq!(said, was != is, "{half:?} {cubic} {up}: {was} to {is}");
                }
            }
        }
    }
}

/// A flat sheet 40 wide and 30 up from y = `foot`, `z` high, with a bite out of its lower side: the
/// circle of radius 10 about (0, -4), up to where it meets that side at x = ± sqrt(100 - (foot + 4)²).
/// Or, `rest`, with the part of the disc below that side added to it: the rest of the circle.
fn bitten(foot: f64, z: f64, rest: bool) -> Body {
    let angle = det::asin((foot + 4.0) / 10.0).to_degrees();
    let half = 10.0 * det::cos(angle.to_radians());
    let turn = if rest {
        180.0 + 2.0 * angle
    } else {
        -(180.0 - 2.0 * angle)
    };
    let corners = [
        [half, foot, z],
        [20.0, foot, z],
        [20.0, foot + 30.0, z],
        [-20.0, foot + 30.0, z],
        [-20.0, foot, z],
        [-half, foot, z],
    ];
    let mut outline: Vec<Curve> = corners.windows(2).map(|c| line(c[0], c[1])).collect();
    outline.push(arc([0.0, -4.0, z], 10.0, 180.0 - angle, turn));
    planar_faces(&outline).unwrap()
}

/// A bite whose arc gets longer or shorter at both ends as the side it is taken from moves, as it does
/// where the wall below leans: over 133, 180 and 227 degrees, all let through, from each to each. The
/// rest of the circle never is, where its ends lie over the edge that was and where they do not: from
/// 133 degrees to the 133 at the bottom of the circle that a bite of 227 leaves, the two arcs share
/// no point.
#[test]
fn an_arc_may_get_longer_or_shorter_but_not_change_sides() {
    let feet = [0.0, -4.0, -8.0];
    for was in feet {
        for is in feet {
            let before = bitten(was, 0.0, false);
            let top = [0.0, 6.0, 0.0];
            let right = bitten(is, 3.0, false);
            assert!(
                !turned(&before, top, &right, [0.0, 6.0, 3.0], 3.0),
                "{was} to {is}"
            );
            let wrong = bitten(is, 3.0, true);
            assert!(
                turned(&before, top, &wrong, [0.0, -14.0, 3.0], 3.0),
                "{was} to {is}"
            );
        }
    }
}

/// A sector of a disc of radius 10 whose arc slides along its circle by more than its own length, from 0
/// to 30 degrees to 60 to 90: let through.
#[test]
fn an_arc_that_slides_past_its_old_place_is_let_through() {
    let sector = |from: f64, z: f64| {
        let on = |degrees: f64| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            [10.0 * cos, 10.0 * sin, z]
        };
        let middle = [0.0, 0.0, z];
        let sheet = planar_faces(&[
            line(middle, on(from)),
            arc(middle, 10.0, from, 30.0),
            line(on(from + 30.0), middle),
        ])
        .unwrap();
        (sheet, on(from + 15.0))
    };
    let ((before, was), (after, is)) = (sector(0.0, 0.0), sector(60.0, 1.0));
    assert!(!turned(&before, was, &after, is, 1.0));
}

/// The lower end of a part of a tube of radius 10 over 120 degrees, moved out by 2: an arc across its
/// face. Over the same 120 degrees, or 20 more or less at each end, it is let through with the wall above it.
/// The rest of the circle has the wall on its other side, below, and is not, whether it meets the
/// arc's ends or, 20 degrees shorter at each, shares no direction from the axis with it.
#[test]
fn an_arc_across_its_face_keeps_the_face_on_its_side() {
    let tube = |radius: f64, from: f64, turn: f64, height: f64| {
        let up = [0.0, 0.0, height.signum()];
        let outline = [arc([0.0; 3], radius, from, turn)];
        let corner = DraftCorner::default();
        let sheet = extrude(&outline, up, height.abs(), 0.0, corner, false).unwrap();
        let (sin, cos) = det::sin_cos((from + 0.5 * turn).to_radians());
        (sheet, [radius * cos, radius * sin, 0.0])
    };
    let (before, was) = tube(10.0, 0.0, 120.0, 8.0);
    for more in [0.0, 20.0, -20.0] {
        let (right, is) = tube(12.0, -more, 120.0 + 2.0 * more, 8.0);
        assert!(!turned(&before, was, &right, is, 2.0), "{more}");
        let (wrong, is) = tube(12.0, 120.0 + more, 240.0 - 2.0 * more, -8.0);
        assert!(turned(&before, was, &wrong, is, 2.0), "{more}");
    }
}

/// Every free edge a move leaves is held against the one it was: it carries that edge's number. A box
/// 40 x 30 x 15 with a rounded upright edge whose round is deleted (4 free edges: the two arcs and the two
/// sides beside it), and one with a round along its top edge, which the move makes anew, and no
/// bottom (4 free edges).
#[test]
fn every_free_edge_is_known_again_after_a_move() {
    all_fixes();
    let on = 4.0 * (1.0 - FRAC_1_SQRT_2);
    let upright = ([0.0, 0.0, 7.5], [on, on, 7.5]);
    let along_top = ([20.0, 0.0, 15.0], [20.0, 15.0, 0.0]);
    // (the only face whose box holds the point)
    let through =
        |b: &Body, of: &Order, p: [f64; 3]| face(b, of, |bx| bx.contains_point(p.into(), 1e-6));
    for (rounded, gone) in [upright, along_top] {
        let b = make_box([0.0; 3], [40.0, 30.0, 15.0]).unwrap();
        let edge = edge_at(&b, rounded);
        blend(&b, Blend::Round, &[edge], &[4.0], &[], Corners::Filled).unwrap();
        let of = order(&b);
        let sheet = remove_faces(&b, &of, &[through(&b, &of, gone)]).unwrap();
        let of = order(&sheet);
        let top = of.faces[through(&sheet, &of, [28.0, 21.0, 15.0])];
        let mut numbers = session::with_body("OffsetFaces", &sheet, |k, b| {
            FreeEdges::marked(b)?;
            OffsetFacesExecutive::new().offset_faces(k, b, &[top], 2.0)?;
            let mut numbers = Vec::new();
            for e in edges(b, None)? {
                if edge_is_lamina(b, e)? {
                    let marks = b.entity_attributes(EntityRef::Edge(e));
                    let mark = marks
                        .iter()
                        .find(|(_, a)| a.attribute_id() == ids::FREE_EDGE);
                    numbers.push(mark.and_then(|(_, a)| a.long_value()));
                }
            }
            Ok(Some(numbers))
        })
        .unwrap()
        .unwrap();
        numbers.sort_unstable();
        assert_eq!(numbers, [Some(0), Some(1), Some(2), Some(3)], "{gone:?}");
    }
}
