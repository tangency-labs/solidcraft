//! A face moved off the rest of its surface across a split (Split Face, then Offset Face on
//! one piece) stands on a step wall between the piece and its twin, ending on the faces
//! beside its ends (tangency-labs/solidcraft#34024, SCX's truth catalogue entry 237).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use std::f64::consts::PI;

use solidcore_ops::split::{split_faces, Tool};
use solidcore_ops::{make_box, make_cone, make_cylinder, offset_faces, Body, CheckLevel};
use solidcore_record::brep::Surface as RecordSurface;

/// `body` with every face split by the plane x = 0.
fn split_at_x0(body: &Body) -> Body {
    let tool = Tool {
        surface: RecordSurface::Plane {
            origin: [0.0, -10.0, -2.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[0.0, 20.0], [0.0, 14.0]],
    };
    let order = body.to_record().unwrap().1;
    let all: Vec<usize> = (0..order.faces.len()).collect();
    split_faces(body, &order, &all, &[tool]).unwrap().unwrap().0
}

/// The split body with its face at `at` moved `d` along its normal: its volume, or why not.
fn moved(body: &Body, at: [f64; 3], d: f64) -> Result<f64, String> {
    let b = split_at_x0(body);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face there");
    offset_faces(&b, &order, &[f], d).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    Ok(b.volume(1e-10).unwrap())
}

/// Volume of a frustum `h` high between radii `r0` and `r1`.
fn frustum(h: f64, r0: f64, r1: f64) -> f64 {
    PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1)
}

/// The cone of radius 5 at z = 0 to 2 at z = 10, split by x = 0. Each moved piece makes the
/// half x < 0 a half of another frustum and leaves the half x > 0 as it was, so the volume is
/// the mean of the two whole frustums (Pappus: each half of a body of revolution cut through
/// its axis is half its volume).
/// - Side half by d: the side's offset cone, every radius `d / cos a` larger,
///   `cos a = 10 / sqrt 109` (the side falls 3 over 10).
/// - Top half by d: the top at z = 10 + d, the side run on to radius `2 - 0.3 d`.
/// - Bottom half by d: the bottom at z = -d, the side run on to radius `5 + 0.3 d`.
///
/// Before, every case but the bottom by +1 was refused as not a manifold solid: the step
/// wall's rail along the moved piece was lifted along the cone's leaning normal, so its ends
/// left the top and bottom faces.
#[test]
fn a_piece_of_a_split_cone_moves_off_its_twin_on_a_step_wall() {
    let base = frustum(10.0, 5.0, 2.0);
    let grow = (109.0_f64).sqrt() / 10.0;
    for d in [1.0, -1.0, 0.25] {
        let cases = [
            (
                "side",
                [-3.5, 0.0, 5.0],
                frustum(10.0, 5.0 + d * grow, 2.0 + d * grow),
            ),
            (
                "top",
                [-1.0, 0.0, 10.0],
                frustum(10.0 + d, 5.0, 2.0 - 0.3 * d),
            ),
            (
                "bottom",
                [-2.0, 0.0, 0.0],
                frustum(10.0 + d, 5.0 + 0.3 * d, 2.0),
            ),
        ];
        for (name, at, other) in cases {
            let cone = make_cone([0.0; 3], 5.0, 2.0, 10.0).unwrap();
            let want = 0.5 * (base + other);
            let got = moved(&cone, at, d).unwrap_or_else(|e| panic!("{name} by {d}: {e}"));
            assert!(
                (got - want).abs() < 1e-8 * want,
                "{name} by {d}: {got} against {want}"
            );
        }
    }
}

/// A quarter of the cone's side (the cone split by x = 0 and y = 0) moved by +-1: the quarter
/// x > 0, y > 0 of the offset frustum and three quarters of the cone.
#[test]
fn a_quarter_of_a_split_cone_side_moves_on_its_step_walls() {
    let base = frustum(10.0, 5.0, 2.0);
    let grow = (109.0_f64).sqrt() / 10.0;
    let tool_y0 = Tool {
        surface: RecordSurface::Plane {
            origin: [-10.0, 0.0, -2.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        },
        domain: [[0.0, 20.0], [0.0, 14.0]],
    };
    for d in [1.0, -1.0] {
        let b = split_at_x0(&make_cone([0.0; 3], 5.0, 2.0, 10.0).unwrap());
        let order = b.to_record().unwrap().1;
        let all: Vec<usize> = (0..order.faces.len()).collect();
        let b = split_faces(&b, &order, &all, std::slice::from_ref(&tool_y0))
            .unwrap()
            .unwrap()
            .0;
        let order = b.to_record().unwrap().1;
        let s = 3.5 * std::f64::consts::FRAC_1_SQRT_2;
        let f = b
            .face_at(&order, [s, s, 5.0], 1e-3)
            .unwrap()
            .expect("the quarter");
        offset_faces(&b, &order, &[f], d).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        let want = 0.75 * base + 0.25 * frustum(10.0, 5.0 + d * grow, 2.0 + d * grow);
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "quarter by {d}: {got} against {want}"
        );
    }
}

/// The step walls of pieces whose normals do not lean along the split (a box's halves, a
/// cylinder's side and top halves) are as before: each moved half adds or takes half its
/// face's area times the move.
#[test]
fn box_and_cylinder_pieces_still_step_as_before() {
    for d in [1.0, -1.0] {
        let bx = make_box([-5.0, -5.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let got = moved(&bx, [-2.0, 0.0, 10.0], d).unwrap();
        assert!(
            (got - (1000.0 + 50.0 * d)).abs() < 1e-8,
            "box top by {d}: {got}"
        );
        let cyl = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let got = moved(&cyl, [-5.0, 0.0, 5.0], d).unwrap();
        let want = 0.5 * PI * 10.0 * (25.0 + (5.0 + d) * (5.0 + d));
        assert!(
            (got - want).abs() < 1e-8 * want,
            "cylinder side by {d}: {got} against {want}"
        );
        let cyl = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let got = moved(&cyl, [-2.0, 0.0, 10.0], d).unwrap();
        let want = PI * 25.0 * (10.0 + 0.5 * d);
        assert!(
            (got - want).abs() < 1e-8 * want,
            "cylinder top by {d}: {got} against {want}"
        );
    }
}
