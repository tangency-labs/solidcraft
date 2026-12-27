//! Chamfers along the edge between a cylinder and a flat that leans against the cylinder's end
//! faces (SolidCraft #41907). The section square to the edge at its end then touches the
//! cylinder a little past the part's end. The search for the chamfer's end started one ball
//! radius along the end edge instead, which on a narrow flat is past the flat's other edge, and
//! found the mirror image of the end there: the chamfer ran along both edges, and only the
//! cut-off chip was left, or far too much was taken off. On most of these parts the attempts before the
//! one that ends at the edge are refused; on the app's body the first of them builds the chip.
//!
//! The volumes are worked out apart from the kernel. At each height the chamfer runs straight
//! from the flat to the cylinder, between the contacts of the ball that touches both from inside,
//! of radius `d tan(a / 2)`, `a` the angle between the two faces there. What lies between
//! the edge, the flat, that line and the cylinder is integrated over the height.
#![allow(
    clippy::disallowed_methods, // closed-form placements, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)] // test helpers

mod common;

use common::*;

use solidcore_ops::affine::{rotation, then, translation};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{blend, make_box, make_cylinder, Blend, Body, BooleanOp, CheckLevel, Corners};

/// A cylinder about +Z from the origin, cut by a flat that keeps `y >= lean z - off`.
struct Shaft {
    radius: f64,
    height: f64,
    off: f64,
    lean: f64,
    /// The angle of the cylinder's seam about +Z from +X, in degrees.
    seam: f64,
    /// Turned about the axis by this many degrees after the cut (the seam goes with it).
    turn: f64,
}

/// SolidCraft #41907's part.
const REPORT: Shaft = Shaft {
    radius: 18.49,
    height: 19.62,
    off: 18.212_898_334_414_33,
    lean: 0.020_000_002_782,
    seam: 0.0,
    turn: 0.0,
};

/// All that lies past the flat through `at`, on its `-Y` side, as far as the parts reach.
fn beyond(at: [f64; 3], lean: f64) -> Body {
    // (+Z turned to (0, -1, lean))
    let tilt = rotation([0.0; 3], [1.0, 0.0, 0.0], 1.0_f64.atan2(lean)).unwrap();
    let tool = make_cylinder([0.0; 3], 500.0, 500.0).unwrap();
    tool.transform(&then(&tilt, &translation(at).unwrap()).unwrap())
        .unwrap();
    tool
}

impl Shaft {
    /// The part, and the flat's edge at `side` (1: +X, -1: -X).
    fn part_and_edge(&self, side: f64) -> (Body, usize) {
        all_fixes();
        let rod = make_cylinder([0.0; 3], self.radius, self.height).unwrap();
        rod.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], self.seam.to_radians()).unwrap())
            .unwrap();
        let cut = beyond([0.0, -self.off, 0.0], self.lean);
        let part = boolean(rod, cut, BooleanOp::Subtract).unwrap().unwrap();
        let turn = self.turn.to_radians();
        part.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
            .unwrap();
        let z = 0.37 * self.height;
        let y = self.lean * z - self.off;
        let x = side * (self.radius * self.radius - y * y).sqrt();
        let (sin, cos) = turn.sin_cos();
        let edge = edge_at(&part, [x * cos - y * sin, x * sin + y * cos, z]);
        (part, edge)
    }

    /// The volume left after a chamfer of `d` on the flat's edge at `side`.
    fn chamfered(&self, side: f64, d: f64) -> f64 {
        let (part, edge) = self.part_and_edge(side);
        blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        volume(&part)
    }
}

/// #41907's part. At 1 to 1.9 mm the section at the edge's end is found only past the part's end;
/// at 3.513 mm a solve from the edge's end finds the one at the flat's other edge, which must not
/// be taken.
#[test]
fn chamfers_of_five_sizes_beside_a_leaning_flat() {
    for (d, want) in [
        (1.0, 21_017.552_910),
        (1.5, 21_013.894_309),
        (1.8, 21_010.755_229),
        (1.9, 21_009.535_470),
        (3.513, 20_975.426_463),
    ] {
        let got = REPORT.chamfered(1.0, d);
        assert!(
            (got - want).abs() < 1e-3,
            "chamfer {d}: {got} against {want}"
        );
    }
}

/// The same chamfers on the flat's other edge and with the part turned, and one whose border
/// crosses the cylinder's seam.
#[test]
fn chamfers_on_the_leaning_flats_other_edge_and_turned() {
    for (side, turn, seam, d, want) in [
        (-1.0, 0.0, 0.0, 1.9, 21_009.535_470),
        (1.0, 90.0, 0.0, 1.9, 21_009.535_470),
        (-1.0, 90.0, 0.0, 1.9, 21_009.535_470),
        (1.0, 40.0, 0.0, 1.9, 21_009.535_470),
        (-1.0, 0.0, 0.0, 3.513, 20_975.426_463),
        (1.0, 0.0, -65.05, 3.513, 20_975.426_463),
    ] {
        let got = Shaft {
            seam,
            turn,
            ..REPORT
        }
        .chamfered(side, d);
        assert!(
            (got - want).abs() < 1e-3,
            "side {side}, turned {turn}, seam {seam}, chamfer {d}: {got} against {want}"
        );
    }
}

/// #41907's part as the app cuts it (its body at the chamfer, kept with every bit), on the flat's
/// other edge. There the first attempt is not refused: one of the four ends of its borders is on the
/// flat's other edge, and it left the chip, 10.5874. The attempt that ends on the edge's own ball
/// comes before it.
#[test]
fn a_chamfer_that_built_its_mirror_image_gives_way_to_its_own() {
    all_fixes();
    let bytes = include_bytes!("data/issue_41907_shaft_with_a_leaning_flat_from_the_app.smb");
    let z = 0.37 * REPORT.height;
    let y = REPORT.lean * z - REPORT.off;
    let x = (REPORT.radius * REPORT.radius - y * y).sqrt();
    for (side, d, want) in [
        (-1.0, 1.9, 21_009.535_470),
        (1.0, 1.9, 21_009.535_470),
        (-1.0, 3.513, 20_975.426_463),
    ] {
        let part = Body::from_smb(bytes.to_vec(), false).unwrap();
        let edge = edge_at(&part, [side * x, y, z]);
        blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        let got = volume(&part);
        assert!(
            (got - want).abs() < 1e-3,
            "side {side}, chamfer {d}: {got} against {want}"
        );
    }
}

/// Two parts whose flat leans more, on the edge where the app's chamfer left only the strip it cuts off
/// (70.4445 and 65.8205, no message). Each is right or refused, never the strip.
#[test]
fn chamfers_beside_a_flat_that_leans_more_never_leave_the_strip() {
    for (height, off, lean, d, want) in [
        (31.174, 8.442_173, 0.179_193, 2.2975, 8_093.897_264),
        (28.897, 9.392_817, 0.163_161, 2.4179, 8_118.086_111),
    ] {
        for turn in [0.0, 100.0] {
            let shaft = Shaft {
                radius: 10.0,
                height,
                off,
                lean,
                seam: 0.0,
                turn,
            };
            let (part, edge) = shaft.part_and_edge(-1.0);
            let whole = volume(&part);
            match blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled) {
                Ok(_) => {
                    assert!(part.check(CheckLevel::All).unwrap().is_valid());
                    let got = volume(&part);
                    assert!(
                        (got - want).abs() < 1e-7 * want,
                        "height {height}, turned {turn}: {got} against {want}"
                    );
                }
                Err(e) => {
                    println!("height {height}, turned {turn}: refused, {e}");
                    let got = volume(&part);
                    assert!((got - whole).abs() < 1e-9 * whole, "{got}, was {whole}");
                }
            }
        }
    }
}

/// Three more parts whose chamfer took too much off, with no message: 339.8047, 264316.5 and
/// 52663.75 were left.
#[test]
fn chamfers_beside_a_leaning_flat_that_were_too_wide() {
    for (radius, height, off, lean, d, want) in [
        (5.0, 4.41, 4.5725, 0.02, 0.524, 340.124_169),
        (45.0, 66.65, 28.9235, 0.003_04, 16.891, 364_420.221_765),
        (20.0, 65.48, 15.3682, 0.315_58, 4.164, 53_020.369_977),
    ] {
        let shaft = Shaft {
            radius,
            height,
            off,
            lean,
            seam: 0.0,
            turn: 0.0,
        };
        let got = shaft.chamfered(1.0, d);
        assert!(
            (got - want).abs() < 1e-7 * want,
            "radius {radius}, chamfer {d}: {got} against {want}"
        );
    }
}

/// The cylinder's seam on the edge. The first is right in 0.74.0 and must stay so (a first change for
/// #41804 left 10625.3072); the others took too much or too little off, with no message, in
/// 0.73.0 and 0.74.0 (72426.74 and 9513.81 were left): their trace ran on past the edge's end into the
/// cylinder's axis.
#[test]
fn a_chamfer_with_the_seam_on_its_edge_keeps_its_size() {
    for (radius, height, off, lean, seam, d, want) in [
        (
            10.0,
            50.0,
            6.710_631,
            0.152_017,
            -40.059_4,
            0.808,
            10_632.034_783,
        ),
        (
            20.0,
            100.0,
            13.587_598,
            0.213_886,
            9.123_3,
            5.787,
            72_312.015_304,
        ),
        (
            10.0,
            50.0,
            6.401_634,
            0.149_882,
            5.104_3,
            3.291,
            10_173.271_687,
        ),
    ] {
        let shaft = Shaft {
            radius,
            height,
            off,
            lean,
            seam,
            turn: 0.0,
        };
        let got = shaft.chamfered(1.0, d);
        assert!(
            (got - want).abs() < 1e-7 * want,
            "radius {radius}, chamfer {d}: {got} against {want}"
        );
    }
}

/// With a plane on both sides of the edge, one leaning, the chamfer takes off a prism between the
/// block's two end planes: `d^2 sin(a) / 2` square to the edge, times the edge's length.
#[test]
fn a_chamfer_between_a_plane_and_a_leaning_plane_takes_off_its_prism() {
    all_fixes();
    for (lean, d) in [(0.02_f64, 1.9_f64), (0.1, 3.0)] {
        let part = boolean(
            make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap(),
            beyond([0.0, 5.0, 10.0], lean),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
        let before = volume(&part);
        let edge = edge_at(&part, [40.0, 5.0 + lean * (4.0 - 10.0), 4.0]);
        blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled).unwrap();
        // the block's side x = 40 and the leaning plane are square to each other
        let want = 0.5 * d * d * 20.0 * 1.0_f64.hypot(lean);
        let got = before - volume(&part);
        assert!(
            (got - want).abs() < 1e-7,
            "lean {lean}: {got} against {want}"
        );
    }
}
