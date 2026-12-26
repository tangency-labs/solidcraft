//! One limit for the second tries at a shell that is made in several ways ([`settling_shell`],
//! tangency-labs/solidcraft#38871).

use solidcore::geom::vector3d::Point3;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::vertex;

use super::{settling_shell, shell_with, SECOND_SHELLS};
use crate::blend::fillet_variable;
use crate::boolean::{boolean, BooleanOp};
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::{make_box, Body, Contract};

/// The slot with the corners `a`, `b` and `d` around a fourth, from `z` up by `height`.
fn slot([a, b, d]: [[f64; 2]; 3], z: f64, height: f64) -> Body {
    let c = [b[0] + d[0] - a[0], b[1] + d[1] - a[1]];
    let corners = [a, b, c, d];
    let sides: Vec<Curve> = (0..4)
        .map(|i| {
            let ([x, y], [u, v]) = (corners[i], corners[(i + 1) % 4]);
            Curve::Line {
                start: [x, y, z],
                end: [u, v, z],
            }
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&sides, up, height, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// A block with a round whose radius dips on one edge, so that its shell is made again with the
/// ends of cut curves drawn otherwise, and three slots across the opposite side beside which each
/// of those shells makes a second try and is still refused. The second tries go on counting from
/// the ones before; the count is none outside.
#[test]
fn the_second_tries_of_a_shell_made_in_several_ways_share_one_limit() {
    let block = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
    let k = Kernel::default();
    let (edge, start) = {
        let b = block.lock();
        let on = Point3::new(0.0, 12.0, 20.0);
        let near =
            |&e: &_| edge_closest_point(&k, &b, e, on).is_ok_and(|c| c.closest.distance < 1e-9);
        let at = |&v: &_| {
            let p = vertex::point(&b, v).unwrap();
            p.x.abs() + p.y.abs() + (p.z - 20.0).abs() < 1e-9
        };
        (
            b.edge_list().iter().position(near).unwrap(),
            b.vertex_list().iter().position(at).unwrap(),
        )
    };
    let knots = [0.0, 0.0, 0.95, 1.0, 1.0];
    fillet_variable(&block, edge, start, 1, &knots, &[2.0, 1.998, 2.0]).unwrap();
    let slots = [
        slot(
            [
                [25.150_395, 1.208_177],
                [34.278_727, 1.208_177],
                [25.150_395, 21.321_973],
            ],
            9.0,
            3.0,
        ),
        slot(
            [
                [18.807_669_660_063_69, 11.374_907_804_820_976],
                [35.559_438_017_922_02, 3.455_192_712_608_841_5],
                [23.210_829_982_077_986, 20.688_465_287_391_153],
            ],
            9.0,
            3.0,
        ),
        slot(
            [
                [21.948_428_553_317_882, 30.741_760_747_200_38],
                [32.264_938_295_629_236, 2.571_392_862_900_487_4],
                [29.598_403_704_370_767, 33.543_323_137_099_51],
            ],
            10.0,
            1.0,
        ),
    ];
    let body = slots.into_iter().fold(block, |body, slot| {
        boolean(body, slot, BooleanOp::Subtract).unwrap().unwrap()
    });
    let order = body.own_order();
    let flat = |z: f64| {
        let boxes = body.face_boxes(&order).unwrap();
        let level = |[low, high]: &[[f64; 3]; 2]| (low[2] - z).abs() + (high[2] - z).abs() < 0.1;
        boxes.iter().position(level).unwrap()
    };
    let open = [flat(0.0), flat(9.0)];
    let mut counts = Vec::new();
    let made = settling_shell(
        || {
            let made = shell_with(&body, &order, &open, -2.0, Contract::Closed);
            counts.push(SECOND_SHELLS.with(std::cell::Cell::get).unwrap());
            made
        },
        Result::is_ok,
    );
    assert!(made.is_err(), "refused either way");
    assert!(counts.len() > 1, "made once only: {counts:?}");
    assert!(counts[0] > 0, "no second try: {counts:?}");
    assert!(counts.is_sorted_by(|a, b| a < b), "{counts:?}");
    assert_eq!(SECOND_SHELLS.with(std::cell::Cell::get), None);
}
