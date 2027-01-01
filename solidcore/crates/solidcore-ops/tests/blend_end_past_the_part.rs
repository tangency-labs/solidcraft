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

use solidcore::surface::surface::SurfaceKind;
use solidcore_ops::affine::{rotation, then, translation};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, chamfer_sides_facing, make_box, make_cylinder, tangent_chain, Blend, Body, BooleanOp,
    ChamferSecond, CheckLevel, Corners, Error, FitKind, RoomReason,
};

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
        let part = Body::from_smb(bytes.to_vec(), true).unwrap();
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

/// A shaft about +Z whose end is cut by a plane that leans by `tilt` degrees (its highest point is
/// at -X), and of whose side a slice is cut off: all of `y < -off`.
struct SlicedShaft {
    radius: f64,
    tilt: f64,
    off: f64,
    /// The angle of the cylinder's seam about +Z from +X, in degrees.
    seam: f64,
}

impl SlicedShaft {
    /// The largest equal chamfer that fits round the whole slanted end. The ball that holds a setback
    /// `d` between faces at the angle `w` has the radius `d tan(w / 2)`. Where the end is bluntest,
    /// `w = 90 deg + tilt`, that ball is as wide as the shaft at `radius / tan(w / 2)`, and past it the
    /// chamfer folds over itself.
    fn largest(&self) -> f64 {
        self.radius / (0.5 * (90.0 + self.tilt).to_radians()).tan()
    }

    /// The part, and its slanted end's edge, in as many pieces as the cylinder's seam leaves it in.
    fn part_and_edges(&self) -> (Body, Vec<usize>) {
        all_fixes();
        let r = self.radius;
        let part = make_cylinder([0.0; 3], r, 8.0 * r).unwrap();
        part.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], self.seam.to_radians()).unwrap())
            .unwrap();
        let above = make_cylinder([0.0; 3], 20.0 * r, 20.0 * r).unwrap();
        let tilt = rotation([0.0; 3], [0.0, 1.0, 0.0], self.tilt.to_radians()).unwrap();
        let at = [0.0, 0.0, 4.0 * r];
        above
            .transform(&then(&tilt, &translation(at).unwrap()).unwrap())
            .unwrap();
        let part = boolean(part, above, BooleanOp::Subtract).unwrap().unwrap();
        let slice = make_box(
            [-2.0 * r, -3.0 * r, -r],
            [4.0 * r, 3.0 * r - self.off, 10.0 * r],
        );
        let part = boolean(part, slice.unwrap(), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (sin, cos) = 1.5_f64.sin_cos();
        let z = 4.0 * r - r * cos * self.tilt.to_radians().tan();
        let edge = edge_at(&part, [r * cos, r * sin, z]);
        let whole = tangent_chain(&part, None, &[edge], &[], 2.0_f64.to_radians()).unwrap();
        (part, whole.members)
    }

    /// What a chamfer of `d` on the slanted end's edge takes off.
    fn taken(&self, d: f64) -> f64 {
        let (part, edges) = self.part_and_edges();
        let before = volume(&part);
        blend(&part, Blend::Chamfer, &edges, &[d], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        // the base, the slice's cut, the slanted end, the shaft's wall and the chamfer in two. The
        // cylinder's seam, where the slice leaves it, splits the wall in two and the wall's edges
        // on the base and on the chamfer too: a face, three edges and two vertices more
        let (_, brep) = kernel_copy(&part);
        let bands = brep.face_list().iter().filter(|&&f| {
            let surface = brep.face(f).unwrap().surface.as_ref().unwrap();
            matches!(surface.kind(), SurfaceKind::ProceduralBlend(_))
        });
        assert_eq!(bands.count(), 2);
        let counts = [
            brep.face_list().len(),
            brep.edge_list().len(),
            brep.vertex_list().len(),
            part.to_record().unwrap().0.shells.len(),
        ];
        let seam_left = self.radius * self.seam.to_radians().sin() > -self.off;
        let want = if seam_left {
            [7, 15, 10, 1]
        } else {
            [6, 12, 8, 1]
        };
        assert_eq!(counts, want);
        before - volume(&part)
    }
}

/// SolidCraft #43151. The slice is thinner than the chamfer is wide on the slanted end, so the
/// chamfer's border there runs on under the slice and the chamfer goes all round. At more than 0.95 of
/// the largest size it was not made so, and one of another size stood in for it, with no message: 86.7
/// were taken off by the first. The last three were right.
///
/// What is right is integrated along the edge, apart from the kernel: above the lines between the
/// contacts of the ball that touches the shaft and the slanted end from inside, of radius
/// `d tan(w / 2)`, `w` the angle between the two faces there, as far as the slice.
#[test]
fn chamfers_round_a_sliced_shafts_slanted_end_up_to_the_largest() {
    for (radius, tilt, off, d, want) in [
        (13.205_218, 70.0, 12.119_209, 2.222_694_338, 271.559_649),
        (102.392, 73.3, 92.153, 14.477, 97_813.010_622),
        (10.0, 70.0, 9.0, 1.728, 119.780_741),
        (10.0, 10.0, 9.5, 8.14, 1_495.810_604),
        (13.205_218, 70.0, 12.119_209, 2.0, 219.267_169),
        (13.205_218, 70.0, 7.92, 2.222_694_338, 185.547_417),
        (15.0, 70.0, 13.8, 2.5, 392.032_701),
    ] {
        let shaft = SlicedShaft {
            radius,
            tilt,
            off,
            seam: 0.0,
        };
        assert!(d < shaft.largest());
        let got = shaft.taken(d);
        assert!(
            (got - want).abs() < 1e-5 * want,
            "radius {radius}, tilt {tilt}, chamfer {d}: {got} against {want}"
        );
    }
}

/// The first of those with the cylinder's seam elsewhere: where the application puts it, at 0.6131
/// rad, and under the slice, so that the edge is one piece through its bluntest place, at +X.
#[test]
fn a_sliced_shafts_chamfer_is_the_same_wherever_the_seam_is() {
    for seam in [0.6131_f64.to_degrees(), -90.0] {
        let shaft = SlicedShaft {
            radius: 13.205_218,
            tilt: 70.0,
            off: 12.119_209,
            seam,
        };
        let got = shaft.taken(2.222_694_338);
        assert!(
            (got - 271.559_649).abs() < 1e-5 * 271.559_649,
            "seam {seam}: {got}"
        );
    }
}

/// With more than half of the shaft cut away, the slanted end's bluntest place among it, what is left
/// has room for more than the whole end: 4.142 at most. These were right before #43151 too.
#[test]
fn a_chamfer_larger_than_the_whole_ends_largest_builds_where_its_bluntest_place_is_cut_away() {
    let shaft = SlicedShaft {
        radius: 10.0,
        tilt: 45.0,
        off: -5.0,
        seam: 0.0,
    };
    for (d, want) in [(4.22, 175.054_104), (4.76, 214.848_903)] {
        assert!(d > shaft.largest());
        let (part, edges) = shaft.part_and_edges();
        let before = volume(&part);
        blend(&part, Blend::Chamfer, &edges, &[d], &[], Corners::Filled).unwrap();
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        let got = before - volume(&part);
        assert!(
            (got - want).abs() < 1e-5 * want,
            "{d}: {got} against {want}"
        );
    }
}

/// Two distances, 4.4 along the slanted end and 4.2 down the shaft: what they take of the room,
/// `4.4 + 4.2 sin 45`, is more than there is, `10 cos 45`. Refused, naming no size, as none is built
/// for two distances; one offset for the whole edge was built instead.
#[test]
fn two_distances_too_large_for_a_sliced_shafts_slanted_end_are_refused() {
    let shaft = SlicedShaft {
        radius: 10.0,
        tilt: 45.0,
        off: 9.0,
        seam: 0.0,
    };
    let (part, edges) = shaft.part_and_edges();
    let before = volume(&part);
    let second = ChamferSecond::Distance(4.2);
    let refused = chamfer_sides_facing(&part, &edges, 4.4, second, [0.0, 0.0, 1.0]);
    assert!(
        matches!(
            refused,
            Err(Error::TooLarge {
                size,
                kind: FitKind::Scale,
                why: Some(RoomReason::OffsetFolds),
                ..
            }) if size == 0.0
        ),
        "{refused:?}"
    );
    assert_eq!(volume(&part).to_bits(), before.to_bits());
}

/// Larger than the largest, by 2 in 10,000 and by a twentieth, the chamfer is refused and the part
/// left as it was, where a third of it was taken off. The size the refusal names builds, at its volume.
#[test]
fn a_chamfer_too_large_for_a_sliced_shafts_slanted_end_names_one_that_builds() {
    let shaft = SlicedShaft {
        radius: 38.794,
        tilt: 70.0,
        off: 34.526_66,
        seam: 0.0,
    };
    for share in [1.000_2, 1.05] {
        let (part, edges) = shaft.part_and_edges();
        let before = volume(&part);
        let d = share * shaft.largest();
        let refused = blend(&part, Blend::Chamfer, &edges, &[d], &[], Corners::Filled);
        let Err(Error::TooLarge {
            size,
            kind: FitKind::Distance,
            why: Some(RoomReason::OffsetFolds),
            builds: true,
            ..
        }) = refused
        else {
            panic!("{share} of the largest: {refused:?}");
        };
        assert_eq!(volume(&part).to_bits(), before.to_bits());
        assert!((size - 0.95 * shaft.largest()).abs() < 1e-9, "{size}");
        let (got, want) = (shaft.taken(size), 6_427.577_833);
        assert!((got - want).abs() < 1e-5 * want, "{got} against {want}");
    }
}

/// #44030: an equal chamfer on one long edge of a leaning flat cut along a shaft where the narrow
/// end's edge-wedge radius `d tan(w / 2)` exceeds the shaft's cylinder radius `R`. Before bounding
/// the station-wise Newton radius strictly inside `R`, the solver jumped across `r = R` onto an
/// inverted-cylinder branch (`r ~ 68 > 20`), failing station-wise and falling back to one constant
/// offset that overcut the shaft by 1,800–4,200 mm³ with no message.
///
/// Expected volumes are integrated independently from the ruled equal-setback station surface
/// (where at every height the chamfer runs between the contacts of the ball of radius `d tan(a/2)`
/// inside the cylinder and flat, with `r < R` everywhere).
#[test]
fn a_chamfer_on_a_leaning_flat_keeps_the_shaft_instead_of_overcutting() {
    all_fixes();
    let make_shaft = |r: f64, h: f64, ang_deg: f64, y_off: f64, turn_deg: f64| -> Body {
        let rod = make_cylinder([0.0; 3], r, h).unwrap();
        let big = 10.0 * r;
        let cut = make_box([-big, -big, -big], [2.0 * big, big, 2.0 * big]).unwrap();
        cut.transform(&rotation([0.0; 3], [1.0, 0.0, 0.0], ang_deg.to_radians()).unwrap())
            .unwrap();
        cut.transform(&translation([0.0, -y_off, 0.0]).unwrap())
            .unwrap();
        let part = boolean(rod, cut, BooleanOp::Subtract).unwrap().unwrap();
        if turn_deg != 0.0 {
            part.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn_deg.to_radians()).unwrap())
                .unwrap();
        }
        part
    };

    // Shaft 1 from #44030: R = 20.17, H = 42.35, flat at y = -15.04318116518416 leaning 6.4472253 deg,
    // equal chamfer 3.784 mm (main left 50,351.0 mm³; exact closed-form 52,212.382 mm³).
    for (side, turn_deg) in [(-1.0_f64, 0.0_f64), (1.0, 0.0), (-1.0, 90.0)] {
        let part = make_shaft(
            20.17,
            42.35,
            6.447_225_301_399_55,
            15.043_181_165_184_16,
            turn_deg,
        );
        let z = 15.6695;
        let y = -15.043_181_165_184_16 - z * 6.447_225_301_399_55_f64.to_radians().tan();
        let x = side * (20.17_f64 * 20.17 - y * y).sqrt();
        let (s, c) = turn_deg.to_radians().sin_cos();
        let edge = edge_at(&part, [x * c - y * s, x * s + y * c, z]);
        blend(
            &part,
            Blend::Chamfer,
            &[edge],
            &[3.784],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("shaft 1 side {side} turn {turn_deg}: {e:?}"));
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(part.solid_count().unwrap(), 1);
        let got = volume(&part);
        let want = 52_212.382_1;
        assert!(
            (got - want).abs() < 1e-5 * want,
            "shaft 1 side {side} turn {turn_deg}: got {got:.4}, want {want:.4}"
        );
    }

    // Shaft 2 from #44030 comment: R = 20, H = 42, flat at y = -15 leaning 6.5 deg,
    // swept across 3.0..4.0 mm (main overcut 3.65..3.9 to 48,948..46,743 mm³ and refused 4.0).
    let base = make_shaft(20.0, 42.0, 6.5, 15.0, 0.0);
    let y = -15.0 - 15.0 * 6.5_f64.to_radians().tan();
    let x = -(400.0 - y * y).sqrt();
    for (d, want) in [
        (3.0, 51_060.960_6),
        (3.5, 51_018.579_9),
        (3.6, 51_009.170_3),
        (3.65, 51_004.346_9),
        (3.7, 50_999.444_1),
        (3.75, 50_994.461_7),
        (3.8, 50_989.399_3),
        (3.9, 50_979.033_7),
        (4.0, 50_968.345_4),
    ] {
        let part = base.copy().unwrap();
        let edge = edge_at(&part, [x, y, 15.0]);
        blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("shaft 2 d={d}: {e:?}"));
        assert!(part.check(CheckLevel::All).unwrap().is_valid(), "d={d}");
        assert_eq!(part.solid_count().unwrap(), 1, "d={d}");
        let got = volume(&part);
        assert!(
            (got - want).abs() < 1e-5 * want,
            "shaft 2 d={d}: got {got:.4}, want {want:.4}"
        );
    }
}

/// solidcraft#40576: on a shaft cut by a slanted plane, the ball that touches the end face and the
/// shaft, each `d` from the rim, has the radius `d tan((90° + lean) / 2)` at the rim's lowest
/// point, where both sections are straight. Past `d = R / tan((90° + lean) / 2)` it is larger than
/// the shaft, and no chamfer holds `d` all round. That is said before the rim is traced: the trace
/// crept towards the ball of the shaft's own radius and took up to a hundred times the work of a
/// chamfer that fits, only to fail too. The chamfer then comes with one offset, as it did.
#[test]
fn a_chamfer_too_large_for_a_slanted_end_is_not_traced() {
    use solidcore::blend::fillet_executive::session::with_open_chains_one_offset;
    use solidcore_ops::fuel;
    all_fixes();
    let radius = 10.0;
    for lean in [38.5_f64, 45.0, 55.0] {
        let shaft = {
            let rod = make_cylinder([0.0; 3], radius, 80.0).unwrap();
            let above = make_cylinder([0.0; 3], 200.0, 200.0).unwrap();
            let tilt = rotation([0.0; 3], [0.0, 1.0, 0.0], lean.to_radians()).unwrap();
            above
                .transform(&then(&tilt, &translation([0.0, 0.0, 40.0]).unwrap()).unwrap())
                .unwrap();
            boolean(rod, above, BooleanOp::Subtract).unwrap().unwrap()
        };
        let fits = radius / (0.5 * (90.0 + lean).to_radians()).tan();
        let chamfered = |d: f64| {
            let part = shaft.copy().unwrap();
            let rim = edge_at(&part, [0.0, radius, 40.0]);
            let (made, work) =
                fuel::counting(|| blend(&part, Blend::Chamfer, &[rim], &[d], &[], Corners::Filled));
            made.unwrap_or_else(|e| panic!("lean {lean} d={d}: {e:?}"));
            assert!(
                part.check(CheckLevel::All).unwrap().is_valid(),
                "lean {lean} d={d}"
            );
            (volume(&shaft) - volume(&part), work)
        };
        let (_, all_round) = chamfered(0.9 * fits);
        for over in [1.05, 1.2, 1.5] {
            let (off, work) = chamfered(over * fits);
            let (one_offset, _) = with_open_chains_one_offset(|| chamfered(over * fits));
            assert!(
                off > 0.0 && (off - one_offset).abs() < 1e-9 * off,
                "lean {lean}, {over} of the largest: {off} off, {one_offset} with one offset"
            );
            assert!(
                work <= 2 * all_round,
                "lean {lean}, {over} of the largest: {work} units of work, {all_round} where it fits"
            );
        }
    }
}

/// solidcraft#40576: a shaft of radius `R` = 48.156 with its foot chamfered and its top cut 20° off
/// square, its slanted rim chamfered 50.57879, half as much again as the largest that fits all
/// round. The trace of that one built a body in two pieces with nothing taken off; the chamfer has
/// one offset instead, and is 24.8 at its narrowest.
///
/// The volume it takes off, without the kernel: the ball touches both faces at 50.57879 from the rim
/// where their wedge is narrowest, 70°, so its radius is `r = 50.57879 tan 35° = 35.4157`. At the
/// turn `t` from the side the top leans to, its centre lies `R - r` from the axis and `r` under the
/// top. It touches the wall at `(R cos t, R sin t)`, `r (1 / cos 20° - cos t tan 20°)` under the
/// rim, and the top at `((R - r) cos t + r sin 20°, (R - r) sin t)`. The chamfer runs straight
/// between the two, and the depth under the top integrated over the ring between them is 161,344.64976.
#[test]
fn a_chamfer_too_large_for_a_slanted_end_leaves_one_piece() {
    all_fixes();
    let (radius, height) = (48.156, 385.248);
    let shaft = make_cylinder([0.0; 3], radius, height).unwrap();
    let above = make_cylinder([0.0; 3], 1200.0, 1200.0).unwrap();
    // the top's normal, and the turn about `z x normal` that takes +z to it
    let normal = [-0.260_999_575_7, 0.221_036_195_9, 0.939_692_620_8];
    let tilt = rotation(
        [0.0; 3],
        [-normal[1], normal[0], 0.0],
        20.0_f64.to_radians(),
    )
    .unwrap();
    let up = translation([0.0, 0.0, 0.5 * height]).unwrap();
    above.transform(&then(&tilt, &up).unwrap()).unwrap();
    let part = boolean(shaft, above, BooleanOp::Subtract).unwrap().unwrap();
    let chamfer = |at: [f64; 3], d: f64| {
        let edge = edge_at(&part, at);
        blend(&part, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{d}");
        assert_eq!(part.solid_count().unwrap(), 1, "{d}");
        volume(&part)
    };
    let before = chamfer([0.0, radius, 0.0], 4.816);
    let (x, y) = (-15.568_332_381_9, 45.570_027_022_7);
    let z = 0.5 * height - (normal[0] * x + normal[1] * y) / normal[2];
    let off = before - chamfer([x, y, z], 50.578_79);
    assert!((off - 161_344.649_76).abs() < 0.05, "{off} off");
}

/// A reconstruction of #45556 with perpendicular slice normals at -30 and 60 degrees about Z.
/// The chosen edge is the long arc through -X. The short arc between the cuts stays sharp.
#[test]
fn the_long_edge_of_a_shaft_with_two_slices_keeps_its_chamfer_size() {
    all_fixes();
    let r = 36.183;
    let tilt = 60.0_f64.to_radians();
    let z = 4.0 * r;
    let shaft = make_cylinder([0.0; 3], r, 8.0 * r).unwrap();
    shaft
        .transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], 0.6131).unwrap())
        .unwrap();
    let top = make_box([-10.0 * r, -10.0 * r, 0.0], [20.0 * r; 3]).unwrap();
    let lean = rotation([0.0; 3], [0.0, 1.0, 0.0], tilt).unwrap();
    top.transform(&then(&lean, &translation([0.0, 0.0, z]).unwrap()).unwrap())
        .unwrap();
    let mut shaft = boolean(shaft, top, BooleanOp::Subtract).unwrap().unwrap();
    for (angle, distance) in [(-30.0_f64, 30.167), (60.0, 33.627)] {
        let slice = make_box([distance, -2.0 * r, -r], [3.0 * r, 4.0 * r, 10.0 * r]).unwrap();
        slice
            .transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], angle.to_radians()).unwrap())
            .unwrap();
        shaft = boolean(shaft, slice, BooleanOp::Subtract).unwrap().unwrap();
    }
    let long = edge_at(&shaft, [-r, 0.0, z + r * tilt.tan()]);
    let picked = tangent_chain(&shaft, None, &[long], &[], 2.0_f64.to_radians()).unwrap();
    let before = volume(&shaft);
    let result = blend(
        &shaft,
        Blend::Chamfer,
        &picked.members,
        &[8.9016],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(shaft.check(CheckLevel::All).unwrap().is_valid());
    let (_, brep) = kernel_copy(&shaft);
    assert!(!result.made.is_empty());
    for face in result.made {
        let surface = brep
            .face(brep.face_list()[face])
            .unwrap()
            .surface
            .as_ref()
            .unwrap();
        assert!(
            surface.procedural_blend().is_some(),
            "face {face} has no blend definition"
        );
    }

    // Integrate the height below the slanted plane and above the chords between the feet of
    // the ball d*tan(w/2), clipping every chord to both flats. Reserve the unpicked arc between
    // the two sections through its end chords. The whole band is 8271.832 mm³. Its short arc
    // takes 478.75 mm³ and the strip that enters again from the far side of the first slice
    // takes 36.048 mm³. Neither reaches the picked rim.
    let removed = before - volume(&shaft);
    assert!((removed - 7_757.04).abs() < 0.1, "removed {removed} mm³");
    // Mid-height under the slanted plane at 80% of the chord from the wall at -12 degrees:
    // a point in the disconnected strip. It remains material.
    assert_eq!(
        shaft.classify_point([32.617, -2.377, 87.29]).unwrap(),
        solidcore_ops::PointClass::Inside
    );
    let (sin, cos) = 20.0_f64.to_radians().sin_cos();
    let x = r * cos;
    let sharp = [x, r * sin, z - x * tilt.tan()];
    assert!(solidcore_ops::pick::edges(&shaft, &[sharp], 1e-4)
        .unwrap()
        .is_ok_and(|edges| !edges.is_empty()));
}
