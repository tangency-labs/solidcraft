//! Variable rounds on the rim of a hole through a plate and on the foot of a boss on one
//! (tangency-labs/solidcraft#40741): both edges are whole circles between the plate's flat face
//! and a cylinder, so the round's trace starts and ends at one point.
//!
//! The volumes are closed forms. A round of one radius `r` all along takes from the hole's rim
//! (and adds to the boss's foot) the ring swept by the corner's spandrel, of area
//! `(1 - pi / 4) r^2`, its centroid `r (10 - 3 pi) / (3 (4 - pi))` from the wall, about the axis.
#![allow(clippy::unwrap_used)] // test helpers

mod common;

use common::*;

use std::f64::consts::PI;

use solidcore_ops::{
    blend::fillet_variable_from, boolean::boolean, make_box, make_cylinder, Body, BooleanOp,
    CheckLevel,
};

const R: f64 = 10.0;
const H: f64 = 10.0;

/// A square plate `width` wide and `H` thick, its top at z = 0, with a hole through it or a boss
/// on it, both of radius `R` about the z axis.
fn plate(width: f64, boss: bool) -> Body {
    let w = width / 2.0;
    let plate = make_box([-w, -w, -H], [width, width, H]).unwrap();
    let (tool, op) = if boss {
        (make_cylinder([0.0, 0.0, -H / 2.0], R, H), BooleanOp::Union)
    } else {
        (
            make_cylinder([0.0, 0.0, -H - 1.0], R, H + 2.0),
            BooleanOp::Subtract,
        )
    };
    boolean(plate, tool.unwrap(), op).unwrap().unwrap()
}

/// The width of the plate decided whether the round was built: the solve for the point just before
/// the rim's first one ended far round the rim or not at all, and where it did end, the tangent at
/// the start was read from it.
#[test]
fn a_variable_round_of_a_hole_or_a_boss_is_built_whatever_the_plates_width() {
    all_fixes();
    let r = 1.0_f64;
    let ring =
        2.0 * PI * (R + r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) * (1.0 - PI / 4.0) * r * r;
    let mut wrong = Vec::new();
    for boss in [false, true] {
        for width in [30.0, 40.0, 45.0, 50.0, 60.0, 65.0, 80.0, 120.0, 160.0] {
            let body = plate(width, boss);
            let before = volume(&body);
            let e = edge_at(&body, [0.0, R, 0.0]);
            let law = [0.0, 0.0, 0.5, 1.0, 1.0];
            if let Err(e) = fillet_variable_from(&body, e, [R, 0.0, 0.0], 1, &law, &[r; 3]) {
                wrong.push(format!("boss {boss} width {width}: {e:?}"));
                continue;
            }
            let want = if boss { before + ring } else { before - ring };
            let got = volume(&body);
            let valid = body.check(CheckLevel::All).unwrap().is_valid();
            if (got - want).abs() > 1e-4 * ring || !valid {
                wrong.push(format!(
                    "boss {boss} width {width}: {got} for {want}, valid {valid}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
