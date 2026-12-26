//! One limit for the second tries at a shell that is made in several ways ([`settling_shell`],
//! tangency-labs/solidcraft#38871).

use super::{settling_shell, shell_with, SECOND_SHELLS};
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

/// Two shells inside one [`settling_shell`], as where it makes its shell again: a block with three
/// slots, beside which the shell makes a second try and is still refused. The second one goes on
/// counting from the first; the count is none outside.
#[test]
fn the_shells_of_one_settling_share_one_count() {
    let block = make_box([0.0; 3], [30.0, 24.0, 20.0]).unwrap();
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
    let count = || SECOND_SHELLS.with(std::cell::Cell::get);
    let counts = settling_shell(
        || {
            [(); 2].map(|()| {
                let made = shell_with(&body, &order, &open, -2.0, Contract::Closed);
                assert!(made.is_err(), "refused either way");
                count().unwrap()
            })
        },
        |_| true,
    );
    assert!(counts[0] > 0, "no second try");
    // (the second takes about as many steps as the first, not to the step)
    assert!(counts[1] > counts[0] + counts[0] / 2, "{counts:?}");
    assert_eq!(count(), None);
}
