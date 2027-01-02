//! The swept volume of a solid under a slide or a turn (`swept_volume`), each case against the
//! closed form its brep-bench case gives (bmander/brep-bench, `cases/swept/`, MIT OR Apache-2.0):
//! the solid alone, or a block less it, its volume and area to 1e-6 of the bench's values. And
//! the motions and faces it refuses by name.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, PI, TAU};

use solidcore::math::det;
use solidcore_ops::boolean::{boolean, BooleanOp};
use solidcore_ops::sweep::{extrude, revolve, Curve, DraftCorner};
use solidcore_ops::swept_volume::{
    screw_cut, swept_parts, swept_volume, swept_volume_along, swept_volume_along_curve,
    swept_volume_direct, swept_volume_framed, swept_volume_moved, Motion, Moves, PathPiece,
};
use solidcore_ops::{
    affine, blend, make_box, make_cylinder, make_sphere, make_torus, Blend, Body, Corners, Error,
    PointClass,
};

/// tan 59°, the drill's half angle (the kernel's own trigonometry is not ops').
const TAN_59: f64 = 1.664_279_482_350_518_3;
/// tan 30° = 1/√3.
const TAN_30: f64 = 0.577_350_269_189_625_8;
/// tan 2°, cos 20° and sin 20°, the creased bar's taper and tilt.
const TAN_2: f64 = 0.034_920_769_491_747_73;
const COS_20: f64 = 0.939_692_620_785_908_4;
const SIN_20: f64 = 0.342_020_143_325_668_7;
/// sin 25° and cos 25°, the leaning drum's lean.
const SIN_25: f64 = 0.422_618_261_740_699_44;
const COS_25: f64 = 0.906_307_787_036_649_9;
/// asin 3.1/13.7, asin 3.1/8.9 and asin 1.4/3.3, half the angles a strip cuts from circles.
const ASIN_31_137: f64 = 0.228_254_222_661_160_7;
const ASIN_31_89: f64 = 0.355_772_514_272_340_6;
const ASIN_14_33: f64 = 0.438_125_128_400_020_16;

fn degrees(d: f64) -> f64 {
    d * PI / 180.0
}

/// `body`'s volume and area match the bench's to 1e-6.
fn matches(name: &str, body: &Body, volume: f64, area: f64) {
    let v = body.volume(1e-10).unwrap();
    let a = body.area(1e-10).unwrap();
    eprintln!(
        "{name}: volume {v} ({:+.3e} of the bench's), area {a} ({:+.3e})",
        v - volume,
        a - area
    );
    assert!(
        (v - volume).abs() <= 1e-6 * volume && (a - area).abs() <= 1e-6 * area,
        "{name}: volume {v} (bench {volume}), area {a} (bench {area})"
    );
}

fn cut(block: Body, tool: Body) -> Body {
    boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap()
}

fn slid(body: &Body, by: [f64; 3]) -> Body {
    swept_volume(body, &Motion::Slide { by }).unwrap()
}

/// `body` turned about the z axis from `from` to `to` degrees, everything it passes through.
fn turned(body: &Body, from: f64, to: f64) -> Body {
    body.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(from)).unwrap())
        .unwrap();
    swept_volume(
        body,
        &Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: degrees(to - from),
        },
    )
    .unwrap()
}

fn polygon(points: &[[f64; 3]]) -> Vec<Curve> {
    (0..points.len())
        .map(|i| Curve::Line {
            start: points[i],
            end: points[(i + 1) % points.len()],
        })
        .collect()
}

/// The solid of revolution about the upright line through (`x`, 0) of the section given as
/// (radius, height) corners.
fn upright_revolution(x: f64, section: &[[f64; 2]]) -> Body {
    let points: Vec<[f64; 3]> = section.iter().map(|&[r, z]| [x + r, 0.0, z]).collect();
    revolve(&polygon(&points), [x, 0.0, 0.0], [0.0, 0.0, 1.0], TAU, true).unwrap()
}

/// The swung tools' block: 8 to 12 from the z axis, |z| ≤ 1, polar angle 0° to 60°.
fn ring_sector() -> Body {
    let section = polygon(&[
        [8.0, 0.0, -1.0],
        [12.0, 0.0, -1.0],
        [12.0, 0.0, 1.0],
        [8.0, 0.0, 1.0],
    ]);
    revolve(&section, [0.0; 3], [0.0, 0.0, 1.0], degrees(60.0), true).unwrap()
}

/// A cylinder of `radius` and `length` along +x from `start`.
fn along_x(start: [f64; 3], radius: f64, length: f64) -> Body {
    let c = make_cylinder([0.0; 3], radius, length).unwrap();
    c.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], FRAC_PI_2).unwrap())
        .unwrap();
    c.transform(&affine::translation(start).unwrap()).unwrap();
    c
}

/// swept/box-slid-aslant: a convex polyhedron of twelve faces (a zonotope).
#[test]
fn a_box_slid_aslant() {
    let b = make_box([0.0; 3], [10.0, 6.0, 4.0]).unwrap();
    let swept = slid(&b, [8.0, 5.0, 3.0]);
    matches("box slid aslant", &swept, 812.0, 542.618_931_897_169_2);
    assert_eq!(swept.counts().unwrap()[0], 12);
}

/// swept/box-slid-along-its-face: the top and bottom slide in their own planes.
#[test]
fn a_box_slid_along_its_face() {
    let b = make_box([0.0; 3], [10.0, 6.0, 4.0]).unwrap();
    let swept = slid(&b, [8.0, 5.0, 0.0]);
    matches(
        "box slid along its face",
        &swept,
        632.0,
        519.471_849_056_452_8,
    );
}

/// swept/tilted-box-pushed-aslant-through-plate: no face or edge of the box is level or upright.
#[test]
fn a_tilted_box_pushed_aslant_through_a_plate() {
    let plate = make_box([-15.0, -15.0, 0.0], [30.0, 30.0, 4.0]).unwrap();
    let b = make_box([-2.0, -1.5, -1.0], [4.0, 3.0, 2.0]).unwrap();
    let m = [
        [2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 0.0],
        [-2.0 / 3.0, 2.0 / 3.0, 1.0 / 3.0, 0.0],
        [1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0, 0.0],
        [-2.0, -1.0, -8.0, 1.0],
    ];
    b.transform(&m).unwrap();
    let swept = slid(&b, [4.0, 2.0, 18.0]);
    matches(
        "tilted box",
        &cut(plate, swept),
        3_546.370_370_370_370_4,
        2_309.917_225_658_577,
    );
}

/// swept/bar-plunged-aslant-into-plate: the convex hull of the bar where it starts and stops,
/// within the plate.
#[test]
fn a_bar_plunged_aslant_into_a_plate() {
    let plate = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 4.0]).unwrap();
    let section = polygon(&[
        [6.0, 0.0, -7.0],
        [6.0, 1.0, -6.0],
        [6.0, 0.0, -5.0],
        [6.0, -1.0, -6.0],
    ]);
    let bar = extrude(
        &section,
        [1.0, 0.0, 0.0],
        8.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let up = det::sqrt(1.0 - 0.09);
    let swept = slid(&bar, [0.3 * 8.0, 0.0, up * 8.0]);
    matches(
        "bar plunged",
        &cut(plate, swept),
        764.869_607_630_829_8,
        681.245_048_696_171,
    );
}

/// swept/drum-pushed-through-plate: the slot is the drum's shadow, 800 − 8·(2·2)·4.
#[test]
fn a_drum_pushed_through_a_plate() {
    let plate = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 4.0]).unwrap();
    let swept = slid(&along_x([6.0, 0.0, -5.0], 2.0, 8.0), [0.0, 0.0, 16.0]);
    matches("drum pushed", &cut(plate, swept), 672.0, 672.0);
}

/// swept/end-mill-slid-across-block: 20·10·10 − 20·(2·2)·3.
#[test]
fn an_end_mill_slid_across_a_block() {
    let block = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    let mill = make_cylinder([-5.0, 0.0, 7.0], 2.0, 8.0).unwrap();
    let swept = slid(&mill, [30.0, 0.0, 0.0]);
    matches("end mill slid", &cut(block, swept), 1760.0, 1096.0);
}

/// swept/drill-pushed-through-plate: the hole is the cylinder of radius 2, 20·10·4 − π2²·4.
#[test]
fn a_drill_pushed_through_a_plate() {
    let plate = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 4.0]).unwrap();
    let shoulder = 6.0 + 2.0 / TAN_59;
    let drill = upright_revolution(
        10.0,
        &[[0.0, 6.0], [2.0, shoulder], [2.0, 14.0], [0.0, 14.0]],
    );
    let swept = slid(&drill, [0.0, 0.0, -20.0]);
    matches(
        "drill pushed",
        &cut(plate, swept),
        749.734_517_542_563_3,
        665.132_741_228_718_4,
    );
}

/// swept/core-drill-pushed-aslant-through-plate: a tube (not convex) slid along its axis
/// through the plate, 1600 − 4·π(2.5² − 1.5²)/cos 30°, the core left as a second lump.
#[test]
fn a_core_drill_pushed_aslant_through_a_plate() {
    let plate = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 4.0]).unwrap();
    let (s, c) = (0.5, det::sqrt(3.0) / 2.0);
    let tube = make_cylinder([0.0; 3], 2.5, 12.0).unwrap();
    let core = make_cylinder([0.0, 0.0, -1.0], 1.5, 14.0).unwrap();
    let tube = cut(tube, core);
    tube.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], degrees(30.0)).unwrap())
        .unwrap();
    tube.transform(&affine::translation([-18.0 * s, 0.0, 2.0 - 18.0 * c]).unwrap())
        .unwrap();
    let swept = slid(&tube, [24.0 * s, 0.0, 24.0 * c]);
    matches(
        "core drill",
        &cut(plate, swept),
        1_541.958_420_344_505,
        1_207.062_369_483_242_5,
    );
}

/// swept/v-bit-engraving-stopped: 6000 − (15·2² + (π/3)·2³).
#[test]
fn a_v_bit_engraving_stopped() {
    let block = make_box([0.0, -10.0, -10.0], [30.0, 20.0, 10.0]).unwrap();
    let bit = upright_revolution(5.0, &[[0.0, -2.0], [5.0, 3.0], [0.0, 3.0]]);
    let swept = slid(&bit, [15.0, 0.0, 0.0]);
    matches(
        "v bit",
        &cut(block, swept),
        5_931.622_419_590_427,
        2_230.057_974_880_66,
    );
}

/// swept/v-wheel-slid-across-block: a wheel with a bore (not convex), 2000 − 20·2²·tan 30°.
#[test]
fn a_v_wheel_slid_across_a_block() {
    let block = make_box([0.0, -5.0, 0.0], [20.0, 10.0, 10.0]).unwrap();
    let t = TAN_30;
    let section = polygon(&[
        [-8.0, 0.0, 8.0],
        [-8.0, 3.0 * t, 11.0],
        [-8.0, -3.0 * t, 11.0],
    ]);
    let wheel = revolve(&section, [-8.0, 0.0, 14.0], [0.0, 1.0, 0.0], TAU, true).unwrap();
    let swept = slid(&wheel, [36.0, 0.0, 0.0]);
    matches(
        "v wheel",
        &cut(block, swept),
        1_953.811_978_464_83,
        1_041.569_219_381_653,
    );
}

/// swept/square-bar-on-its-edge-swung: 3(8 + (π/2)(8² − 4²)/2).
#[test]
fn a_square_bar_on_its_edge_swung() {
    let section = polygon(&[
        [4.0, 0.0, 0.0],
        [6.0, -2.0, 0.0],
        [8.0, 0.0, 0.0],
        [6.0, 2.0, 0.0],
    ]);
    let bar = extrude(
        &section,
        [0.0, 0.0, 1.0],
        3.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    matches(
        "square bar swung",
        &turned(&bar, 0.0, 90.0),
        137.097_335_529_232_57,
        181.888_016_947_725_6,
    );
}

/// swept/drum-leaning-across-a-turn: a drum of radius 1 and length 3, its axis leaning 25° from
/// upright in the plane y = 1.2 and its middle at (5, 1.2, 0), turned 100° about the z axis inside
/// the ring 3 ≤ ρ ≤ 8, |z| ≤ 2.5. No closed form: the bench's figures, on which two kernels agree.
#[test]
fn a_drum_leaning_across_a_turn() {
    let ring = upright_revolution(0.0, &[[3.0, -2.5], [8.0, -2.5], [8.0, 2.5], [3.0, 2.5]]);
    let drum = make_cylinder([0.0, 0.0, -1.5], 1.0, 3.0).unwrap();
    drum.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], degrees(25.0)).unwrap())
        .unwrap();
    drum.transform(&affine::translation([5.0, 1.2, 0.0]).unwrap())
        .unwrap();
    let swept = turned(&drum, 0.0, 100.0);
    let channel = cut(ring, swept);
    matches(
        "drum leaning across a turn",
        &channel,
        798.142_042_26,
        806.412_078_241,
    );
}

/// The leaning drum as SolidCraft builds a cylinder: its circle extruded along its axis, the
/// circle's frame the plane through its base square to the axis (x the world's x laid on it,
/// the axis being within 26° of upright), its seam at 0.6131 rad.
#[test]
fn a_drum_leaning_across_a_turn_extruded() {
    let ring = upright_revolution(0.0, &[[3.0, -2.5], [8.0, -2.5], [8.0, 2.5], [3.0, 2.5]]);
    let (s, c) = (SIN_25, COS_25);
    let d = [s, 0.0, c];
    let base = [5.0 - 1.5 * s, 1.2, -1.5 * c];
    let circle = Curve::Arc {
        center: base,
        axis: d,
        reference: [c, 0.0, -s],
        radius: 1.0,
        start: 0.6131,
        end: 0.6131 + TAU,
    };
    let drum = extrude(&[circle], d, 3.0, 0.0, DraftCorner::default(), true).unwrap();
    let swept = turned(&drum, 0.0, 100.0);
    let channel = cut(ring, swept);
    matches(
        "drum leaning across a turn, extruded",
        &channel,
        798.142_042_26,
        806.412_078_241,
    );
}

/// What a drum of `radius` and `length`, standing on the origin along z, sweeps turned by `angle`
/// about the unit `axis` through `point`, where every circle about the axis meets it in at most
/// one arc. The arc grows by the angle, so the volume is the drum's and `angle` times the integral
/// of the distance from the axis over the drum's outline in a half plane through the axis. That is
/// half the integral of `|n · (axis × p)|` over the drum's surface, `p` from `point`: each arc
/// leaves the drum once and enters it once.
///
/// On the side at the height `h`, `n` runs round the circle, so the round gives `4 r` times the
/// length of `axis × p` laid flat, `√(g²(h + h0)² + k²)`. On an end the integrand is
/// `|z · (axis × p)|`, which keeps its sign where the end's middle is far enough beside the axis
/// (asserted), so the mean is its value at the middle, the same at both ends.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn turned_drum_volume(
    [radius, length]: [f64; 2],
    point: [f64; 3],
    axis: [f64; 3],
    angle: f64,
) -> f64 {
    let [ax, ay, az] = axis;
    let [wx, wy, wz] = [-point[0], -point[1], 0.5 * length - point[2]];
    // `axis × w` at the drum's middle, and how it moves with the height
    let (at, along) = ([ay * wz - az * wy, az * wx - ax * wz], [ay, -ax]);
    let across = (ax * wy - ay * wx).abs();
    let g = det::sqrt(ax * ax + ay * ay);
    assert!(across > radius * g, "an end the turn crosses both ways");
    let h0 = (at[0] * along[0] + at[1] * along[1]) / (g * g);
    let k = (at[0] * along[1] - at[1] * along[0]).abs() / g;
    let side = |h: f64| {
        0.5 * h * det::sqrt(g * g * h * h + k * k) + 0.5 * k * k / g * det::asinh(g * h / k)
    };
    let end = PI * radius * radius;
    let sides = 2.0 * radius * (side(0.5 * length + h0) - side(-0.5 * length + h0));
    end * length + angle * (sides + end * across)
}

/// Drums beside the axis of a turn that leans to theirs, small and large. No prism union of them
/// is built, only the one shell the slice certificate allows. The volume is the closed form
/// ([`turned_drum_volume`]), to the 1e-6 every case here is held to: the split between front and
/// back is fitted to a millionth of the drum's size, and the walls swept from it are as near.
#[test]
fn a_drum_beside_a_leaning_turn_sweeps_its_closed_form() {
    for (size, point, axis, turn) in [
        (
            [6.0, 18.0],
            [-28.190_779, -7.2, -1.260_604],
            [-SIN_20, 0.0, COS_20],
            90.0,
        ),
        (
            [10.0, 40.0],
            [-45.315_389, -12.0, -1.130_913],
            [-SIN_25, 0.0, COS_25],
            100.0,
        ),
        (
            [40.0, 160.0],
            [-217.513_869, -48.0, -21.428_383],
            [-SIN_25, 0.0, COS_25],
            120.0,
        ),
    ] {
        let angle = degrees(turn);
        let expected = turned_drum_volume(size, point, axis, angle);
        let drum = make_cylinder([0.0; 3], size[0], size[1]).unwrap();
        let swept = swept_volume(&drum, &Motion::Turn { point, axis, angle });
        let swept = swept.unwrap_or_else(|e| panic!("{size:?} by {turn}°: {e:?}"));
        swept.check_solid().unwrap();
        let volume = swept.volume(1e-10).unwrap();
        println!("{size:?} by {turn}°: {volume}, expected {expected}");
        assert!(
            (volume / expected - 1.0).abs() < 1e-6,
            "{size:?} by {turn}°: {volume}, expected {expected}"
        );
    }
}

/// A creased bar (brep-bench's convex polyhedron with corners `a u + b v + h n`, `h` in -4, 0, 4,
/// `a` from `10 + |h| tan 2°` to `13 - |h| tan 2°`, `|b| ≤ 2 - |h| tan 2°`, `u = x`,
/// `v = (0, cos 20°, -sin 20°)`, `n = (0, sin 20°, cos 20°)`) built as a degree-1 loft of its
/// three rectangles, turned 280° about z: no corner is on the axis and the turn is short of a
/// whole one. The bar is convex, so each section square to z is a convex polygon and the swept
/// solid's section is the area that polygon sweeps; integrated over height that is 1609.881864
/// (the slice truth of tangency-labs/scx's catalogue, `creased-bar-turned-refused`).
#[test]
#[allow(clippy::disallowed_methods)] // the test's bar and closed form, not ops computing geometry
fn a_creased_bar_turned_280_degrees() {
    let t = det::tan(degrees(2.0));
    let (s, c) = det::sin_cos(degrees(20.0));
    let rectangle = |h: f64| {
        let d = h.abs() * t;
        let corner = |a: f64, b: f64| [a, b * c + h * s, -b * s + h * c];
        polygon(&[
            corner(10.0 + d, -2.0 + d),
            corner(13.0 - d, -2.0 + d),
            corner(13.0 - d, 2.0 - d),
            corner(10.0 + d, 2.0 - d),
        ])
    };
    let bar =
        solidcore_ops::sweep::loft(&[rectangle(-4.0), rectangle(0.0), rectangle(4.0)], 1, true)
            .unwrap();
    let v = bar.volume(1e-10).unwrap();
    assert!((v - 88.385_868_831).abs() <= 1e-6 * v, "bar volume {v}");
    let swept = swept_volume(
        &bar,
        &Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: degrees(280.0),
        },
    )
    .unwrap();
    let report = swept.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let v = swept.volume(1e-10).unwrap();
    assert!((v - 1_609.881_864).abs() <= 1e-6 * v, "swept volume {v}");
}

/// swept/drum-swung-partway-into-ring-sector: 80π/3 − (πr²/2 + (π/6)·2Dr)·1.
#[test]
fn a_drum_swung_partway_into_a_ring_sector() {
    let drum = make_cylinder([10.0, 0.0, -0.5], 1.0, 1.0).unwrap();
    let swept = turned(&drum, -140.0, 30.0);
    matches(
        "drum swung",
        &cut(ring_sector(), swept),
        71.733_032_256_966_95,
        177.362_817_986_669_26,
    );
}

/// swept/half-drum-swung-partway-into-ring-sector: 80π/3 − (π/6)(11² − 9²)/2·1.
#[test]
fn a_half_drum_swung_partway_into_a_ring_sector() {
    // the drum's half with y ≤ 0
    let drum = make_cylinder([10.0, 0.0, -0.5], 1.0, 1.0).unwrap();
    let below = make_box([8.0, -2.0, -1.0], [4.0, 2.0, 2.0]).unwrap();
    let half = boolean(drum, below, BooleanOp::Intersect).unwrap().unwrap();
    let swept = turned(&half, -140.0, 30.0);
    matches(
        "half drum swung",
        &cut(ring_sector(), swept),
        73.303_828_583_761_84,
        173.079_632_679_489_66,
    );
}

/// swept/bar-swung-partway-into-ring-sector: 80π/3 − 1.2∫ρ(a(ρ) + π/6) dρ.
#[test]
fn a_bar_swung_partway_into_a_ring_sector() {
    let bar = make_box([10.0, -0.5, -0.6], [1.0, 1.0, 1.2]).unwrap();
    let swept = turned(&bar, -140.0, 30.0);
    matches(
        "bar swung",
        &cut(ring_sector(), swept),
        76.495_376_128_929_78,
        168.186_155_248_880_82,
    );
}

/// swept/drill-swung-partway-into-ring-sector: 80π/3 − ∫(πR(z)²/2 + (π/3)·10R(z)) dz.
#[test]
fn a_drill_swung_partway_into_a_ring_sector() {
    let shoulder = -0.8 + 1.0 / TAN_59;
    let drill = upright_revolution(
        10.0,
        &[[0.0, -0.8], [1.0, shoulder], [1.0, 3.0], [0.0, 3.0]],
    );
    let swept = turned(&drill, -140.0, 30.0);
    matches(
        "drill swung",
        &cut(ring_sector(), swept),
        65.874_133_399_095_04,
        156.995_860_448_871_78,
    );
}

/// swept/domed-mill-swung-partway-into-ring-sector: 80π/3 − ∫(πR(z)²/2 + (π/3)·10R(z)) dz. The
/// dome's lowest point lies on its characteristic, where the face's interior point falls: its
/// side is taken off it.
#[test]
fn a_domed_mill_swung_partway_into_a_ring_sector() {
    let z = 1.2 - det::sqrt(3.0);
    let section = vec![
        Curve::Arc {
            center: [10.0, 0.0, 1.2],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 2.0,
            start: -FRAC_PI_2,
            end: -FRAC_PI_3,
        },
        Curve::Line {
            start: [11.0, 0.0, z],
            end: [11.0, 0.0, 3.0],
        },
        Curve::Line {
            start: [11.0, 0.0, 3.0],
            end: [10.0, 0.0, 3.0],
        },
        Curve::Line {
            start: [10.0, 0.0, 3.0],
            end: [10.0, 0.0, -0.8],
        },
    ];
    let mill = revolve(&section, [10.0, 0.0, 0.0], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let swept = turned(&mill, -140.0, 30.0);
    matches(
        "domed mill swung",
        &cut(ring_sector(), swept),
        63.212_952_213_117_27,
        159.700_968_038_077_83,
    );
}

/// swept/end-mill-turned-about-a-line-through-its-end: the turn's axis passes through the
/// mill's flat end.
#[test]
fn an_end_mill_turned_about_a_line_through_its_end() {
    let block = make_box([-10.0, -10.0, -5.0], [20.0, 20.0, 5.0]).unwrap();
    let mill = make_cylinder([1.5, 0.0, -2.0], 3.0, 6.0).unwrap();
    let swept = turned(&mill, 0.0, 120.0);
    matches(
        "end mill turned",
        &cut(block, swept),
        1_906.751_338_599_056_2,
        1_249.356_285_913_404_2,
    );
}

/// A cylinder turned about an axis skew to its own is refused by name, never
/// approximated. A whole ring slid aslant now has its exact silhouette, but the ring is not
/// convex (its inner half bends the other way) and a line along the slide may cross a piece of
/// it twice, so neither its envelope nor its pieces' prisms are certified embedded: it is
/// refused by that name, never built across itself.
#[test]
fn what_has_no_exact_characteristic_is_refused_by_name() {
    let ring = make_torus([0.0; 3], 3.0, 1.0).unwrap();
    let r = swept_volume(
        &ring,
        &Motion::Slide {
            by: [1.0, 0.0, 1.0],
        },
    );
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("across itself")),
        "{r:?}"
    );
    let drum = make_cylinder([10.0, 0.0, 0.0], 1.0, 1.0).unwrap();
    let skew = Motion::Turn {
        point: [0.0, 5.0, 0.0],
        axis: [1.0, 0.0, 0.0],
        angle: 1.0,
    };
    let r = swept_volume(&drum, &skew);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("skew")),
        "{r:?}"
    );
    let r = swept_volume(&drum, &Motion::Slide { by: [0.0; 3] });
    assert!(matches!(r, Err(Error::Unsupported(_))), "{r:?}");
}

/// A body placed by a screw about the z axis at `from` degrees, then everything it passes
/// through to `to` degrees, rising `per_turn` a turn.
fn screwed(body: &Body, from: f64, to: f64, per_turn: f64) -> Body {
    body.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(from)).unwrap())
        .unwrap();
    body.transform(&affine::translation([0.0, 0.0, per_turn * from / 360.0]).unwrap())
        .unwrap();
    swept_volume(
        body,
        &Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: degrees(to - from),
            rise: per_turn * (to - from) / 360.0,
        },
    )
    .unwrap()
}

/// swept/square-bar-screwed-through-rod: a square thread, π5²·20 − (20/6)·2π∫₄⁵ ρ w(ρ) dρ,
/// w(ρ) = 2 + (6/π)·acos(4/ρ). Four turns: each face's prism is embedded, the faces along the
/// axis being shorter along it (2) than the rise of a turn (6).
#[test]
fn a_square_bar_screwed_through_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = make_box([4.0, -8.0, -1.0], [8.0, 16.0, 2.0]).unwrap();
    let swept = screwed(&bar, -90.0, 1350.0, 6.0);
    matches(
        "square thread",
        &cut(rod, swept),
        1_300.550_213_182_866_9,
        821.167_155_563_891_5,
    );
}

/// A 2 mm square bar lying right through the axis, screwed at a lead of 6 mm through a rod of
/// radius 5 and length 20: both its ends cut, half a turn and so 3 mm apart. At radius `ρ > 1` each
/// end's shadow is `2 + 2 (3/π) asin(1/ρ)` high, so the two leave nothing where that is 3 or more
/// (`ρ ≤ 2`) and `1 - (6/π) asin(1/ρ)` of every 3 mm beyond: what is left is
/// `2π · 20 / 3 · ∫ ρ (1 - (6/π) asin(1/ρ)) dρ` over 2 to 5.
#[test]
fn a_bar_through_the_axis_cuts_with_both_ends() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = make_box([-8.0, -1.0, -3.0], [16.0, 2.0, 2.0]).unwrap();
    let r = screw_cut(
        &rod,
        &bar,
        &Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 9.0 * PI,
            rise: 27.0,
        },
    );
    // ∫ ρ asin(1/ρ) dρ = ρ² asin(1/ρ) / 2 + √(ρ² - 1) / 2, asin(1/5) = 0.20135792079033080
    let to_5 = 0.5 * (25.0 * 0.201_357_920_790_330_8 + det::sqrt(24.0));
    let to_2 = 0.5 * (4.0 * PI / 6.0 + det::sqrt(3.0));
    let left = 40.0 * PI / 3.0 * (21.0 / 2.0 - 6.0 / PI * (to_5 - to_2));
    let v = r.unwrap().volume(1e-10).unwrap();
    assert!((v - left).abs() < 1e-6 * left, "{v} for {left}");
}

/// A cone screwed about an axis other than its own: its characteristic, which has no closed form
/// there, is now traced, so the old reason ("screwed") no longer applies. A screw's envelope is
/// never certified embedded, so its swept volume is the solid united with each front face's
/// prism, and the traced pieces of the cone are not certified to be carried clear of themselves
/// ([`swept_volume`]'s prism check): it is still refused, by that reason ("across itself"), never
/// built across itself.
#[test]
fn a_screw_off_a_cones_axis_is_refused_by_name() {
    let bit = upright_revolution(5.0, &[[0.0, -2.0], [5.0, 3.0], [0.0, 3.0]]);
    let r = swept_volume(
        &bit,
        &Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 1.0,
        },
    );
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("across itself")),
        "{r:?}"
    );
}

/// A flat end mill slid round a rounded corner path (two sides and two quarter arcs) in a plate:
/// the groove is 6 wide and 3 deep along the centre line (40 straight, 2 · (π/2) · 10 round)
/// with half a disc at each end, closed form `60·60·15 − 3(6(40 + 10π) + 9π)`.
#[test]
fn an_end_mill_taken_round_a_rounded_corner() {
    let plate = make_box([0.0, 0.0, -15.0], [60.0, 60.0, 15.0]).unwrap();
    let mill = make_cylinder([20.0, 10.0, -3.0], 3.0, 20.0).unwrap();
    let up = [0.0, 0.0, 1.0];
    let path = [
        PathPiece::Line {
            by: [20.0, 0.0, 0.0],
        },
        PathPiece::Arc {
            center: [40.0, 20.0, 0.0],
            axis: up,
            angle: FRAC_PI_2,
        },
        PathPiece::Line {
            by: [0.0, 20.0, 0.0],
        },
        PathPiece::Arc {
            center: [40.0, 40.0, 0.0],
            axis: up,
            angle: FRAC_PI_2,
        },
    ];
    let tool = swept_volume_along(&mill, &path).unwrap();
    let groove = cut(plate, tool);
    let volume = 60.0 * 60.0 * 15.0 - 3.0 * (6.0 * (40.0 + 10.0 * PI) + 9.0 * PI);
    let v = groove.volume(1e-10).unwrap();
    assert!((v - volume).abs() <= 1e-6 * volume, "{v} vs {volume}");
}

/// cnc/flat-end-mill-profile: a flat end mill of radius 3 round a cross's outline, its corners
/// rounded to 6, at three depths: 120·90·15 − 2r·d·L with the centre line's length L.
#[test]
fn a_flat_end_mill_profile() {
    let plate = make_box([0.0, 0.0, -15.0], [120.0, 90.0, 15.0]).unwrap();
    let mill = make_cylinder([60.0, 10.0, 5.0], 3.0, 20.0).unwrap();
    let cross: [[f64; 2]; 12] = [
        [45.0, 10.0],
        [75.0, 10.0],
        [75.0, 30.0],
        [100.0, 30.0],
        [100.0, 60.0],
        [75.0, 60.0],
        [75.0, 80.0],
        [45.0, 80.0],
        [45.0, 60.0],
        [20.0, 60.0],
        [20.0, 30.0],
        [45.0, 30.0],
    ];
    // a lap from (60, 10): each corner rounded to 6 (left turns about +z, right about −z)
    let mut lap = Vec::new();
    let mut at = [60.0, 10.0];
    let n = cross.len();
    for k in 1..=n {
        let v = cross[k % n];
        let a = cross[k - 1];
        let b = cross[(k + 1) % n];
        let d_in = [
            (v[0] - a[0]).signum() * f64::from(v[0] != a[0]),
            (v[1] - a[1]).signum() * f64::from(v[1] != a[1]),
        ];
        let d_out = [
            (b[0] - v[0]).signum() * f64::from(b[0] != v[0]),
            (b[1] - v[1]).signum() * f64::from(b[1] != v[1]),
        ];
        let t1 = [v[0] - 6.0 * d_in[0], v[1] - 6.0 * d_in[1]];
        lap.push(PathPiece::Line {
            by: [t1[0] - at[0], t1[1] - at[1], 0.0],
        });
        let left = d_in[0] * d_out[1] - d_in[1] * d_out[0] > 0.0;
        let nrm = if left {
            [-d_in[1], d_in[0]]
        } else {
            [d_in[1], -d_in[0]]
        };
        let c = [t1[0] + 6.0 * nrm[0], t1[1] + 6.0 * nrm[1]];
        let axis = [0.0, 0.0, if left { 1.0 } else { -1.0 }];
        lap.push(PathPiece::Arc {
            center: [c[0], c[1], 0.0],
            axis,
            angle: FRAC_PI_2,
        });
        at = [v[0] + 6.0 * d_out[0], v[1] + 6.0 * d_out[1]];
    }
    lap.push(PathPiece::Line {
        by: [60.0 - at[0], 10.0 - at[1], 0.0],
    });
    let mut path = vec![PathPiece::Line {
        by: [0.0, 0.0, -8.0],
    }];
    for drop in [-3.0, -3.0, 0.0] {
        path.extend(lap.iter().copied());
        if drop != 0.0 {
            path.push(PathPiece::Line {
                by: [0.0, 0.0, drop],
            });
        }
    }
    path.push(PathPiece::Line {
        by: [0.0, 0.0, 14.0],
    });
    let tool = swept_volume_along(&mill, &path).unwrap();
    matches(
        "flat end mill profile",
        &cut(plate, tool),
        147_468.743_881_421_45,
        32_743.752_039_526_185,
    );
}

/// An arc of a body that is not a solid of revolution about a line along the arc's axis is
/// refused by name.
#[test]
fn an_arc_of_a_box_is_refused_by_name() {
    let b = make_box([10.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let r = swept_volume_along(
        &b,
        &[PathPiece::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
        }],
    );
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("revolution")),
        "{r:?}"
    );
}

/// Three bars whose side faces a screw runs along at a line a short way from a corner
/// (<https://github.com/tangency-labs/solidcraft/issues/38285>). The wall that short piece of edge
/// sweeps leaves the bar's end face so slowly that it is within tolerance of it (1.8e-5 mm off,
/// 0.2 mm before the end, in the second), and was taken for a face the union had lost.
///
/// Their volumes, by layers: at height `z` the section is spread over the turns that carry the bar
/// past `z`, a window that grows from none to `min(angle, 2π height / pitch)` and stays there, and
/// at radius `ρ` each arc of the section grows by that window until it meets the next. That
/// integral over `ρ` and `z`, by the midpoint rule on 6000, 24000 and 48000 radii, settles on
/// 1.4770163, 3159.0137 and 1.6111545.
#[test]
fn a_screw_that_runs_along_a_side_face_near_a_corner_builds() {
    let bar = |section: [[f64; 2]; 4], height: f64| {
        let section = polygon(&section.map(|[x, y]| [x, y, 0.0]));
        let up = [0.0, 0.0, 1.0];
        extrude(&section, up, height, 0.0, DraftCorner::Curvature, true).unwrap()
    };
    let upright = |[x0, y0]: [f64; 2], [x1, y1]: [f64; 2]| [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let slanted = [
        [0.1784, -0.2725],
        [0.8441, 0.5524],
        [0.5873, 0.7596],
        [-0.0784, -0.0653],
    ];
    for (section, height, angle, pitch, volume) in [
        (slanted, 1.02, 90.0, 3.452, 1.477_016_3),
        (
            upright([1.83, -7.41], [5.76, 0.05]),
            11.84,
            180.0,
            84.313,
            3_159.013_7,
        ),
        (
            upright([-0.2, -0.22], [0.01, 0.71]),
            0.54,
            300.0,
            4.125,
            1.611_154_5,
        ),
    ] {
        let v = screwed(&bar(section, height), 0.0, angle, pitch)
            .volume(1e-10)
            .unwrap();
        assert!((v - volume).abs() <= 1e-6 * volume, "{v} for {volume}");
    }
}

/// Screw-swept walls from `swept_volume` carry `Surface::Sweep` procedural definitions alongside
/// their NURBS nets, and the swept volume and the cut of a rod by it stay as before
/// (tangency-labs/solidcore#3392).
#[test]
fn screw_swept_volume_walls_keep_procedural_sweep_labels() {
    use solidcore_ops::body::Contract;
    use solidcore_ops::boolean::boolean_with;
    use solidcore_record::brep::sweep::SweepMotion;
    use solidcore_record::brep::Surface;

    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = make_box([4.5, -8.0, -0.45], [7.5, 16.0, 0.9]).unwrap();
    bar.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(-180.0)).unwrap())
        .unwrap();
    bar.transform(&affine::translation([0.0, 0.0, -0.5]).unwrap())
        .unwrap();

    let swept = swept_volume(
        &bar,
        &Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: degrees(360.0),
            rise: 1.0,
        },
    )
    .unwrap();
    assert_eq!(swept.counts().unwrap(), [19, 45, 26]);

    let (rec, _) = swept.to_record().unwrap();
    let mut sweep_faces = 0usize;
    let mut bare_splines = 0usize;
    for face in &rec.faces {
        match &face.surface {
            Surface::Sweep { definition } => {
                sweep_faces += 1;
                assert!(face.nurbs.is_some(), "sweep face must keep its NURBS net");
                let SweepMotion::Screw {
                    axis, pitch, law, ..
                } = &definition.motion;
                assert!((axis[2] - 1.0).abs() <= 1e-12, "axis {axis:?}");
                assert!((pitch - 1.0).abs() <= 1e-12, "pitch {pitch}");
                assert!(law.is_none());
            }
            Surface::Spline { .. } | Surface::RationalSpline { .. } => {
                bare_splines += 1;
            }
            _ => {}
        }
    }
    // Of the eleven screw walls, six keep their label through the union of the prisms; the union
    // gives the other five back as bare splines.
    assert_eq!(
        (sweep_faces, bare_splines),
        (6, 5),
        "procedural sweep labels / bare spline walls"
    );

    let threaded = boolean_with(rod, swept, BooleanOp::Subtract, Contract::Proved)
        .unwrap()
        .unwrap();
    assert_eq!(threaded.counts().unwrap(), [8, 17, 11]);
    // The rod less what the bar sweeps through it, by quadrature of the swept set (below); the
    // area has no closed form here.
    let v = threaded.volume(1e-10).unwrap();
    let want = PI * 25.0 * 20.0 - bar_turn_removes();
    assert!(
        (v - want).abs() <= 1e-6 * want,
        "volume {v}, quadrature {want}"
    );
}

/// The volume one right-handed turn with a rise of 1 of the bar `x` in [-12, -4.5], `|y| <= 8`,
/// `z` in [-0.95, -0.05] sweeps through the rod `r <= 5`, `z >= 0`: at radius `r` the bar covers
/// the turn fractions within `a(r) = acos(4.5 / r) / 2π` of the point behind it, so a point at
/// turn fraction `g` is covered at the heights the bar's `z` range takes while its turn is within
/// `a` of `g` (the union of `[s - 0.95, s - 0.05]` over those `s`, mod 1), above `z = 0`. That
/// height is piecewise linear in `g`; integrated over `g` (rectangle rule, periodic) and over `r`
/// as `r = 4.5 + w²` (midpoint rule, smooth in `w`).
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn bar_turn_removes() -> f64 {
    fn covered(g: f64, a: f64) -> f64 {
        let (lo, hi) = (g - a, g + a);
        let turns: Vec<(f64, f64)> = if lo < 0.0 {
            vec![(lo + 1.0, 1.0), (0.0, hi)]
        } else if hi > 1.0 {
            vec![(0.0, hi - 1.0), (lo, 1.0)]
        } else {
            vec![(lo, hi)]
        };
        let mut z: Vec<(f64, f64)> = turns
            .iter()
            .map(|&(s1, s2)| ((s1 - 0.95).max(0.0), s2 - 0.05))
            .filter(|&(a, b)| b > a)
            .collect();
        z.sort_by(|p, q| p.0.total_cmp(&q.0));
        let (mut total, mut run): (f64, Option<(f64, f64)>) = (0.0, None);
        for (a, b) in z {
            run = match run {
                Some((ra, rb)) if a <= rb => Some((ra, rb.max(b))),
                Some((ra, rb)) => {
                    total += rb - ra;
                    Some((a, b))
                }
                None => Some((a, b)),
            };
        }
        total + run.map_or(0.0, |(a, b)| b - a)
    }
    let (nw, ng) = (200, 8000);
    let w_max = det::sqrt(0.5);
    let mut volume = 0.0;
    for j in 0..nw {
        let w = (f64::from(j) + 0.5) * w_max / f64::from(nw);
        let r = 4.5 + w * w;
        let a = det::acos(4.5 / r) / TAU;
        let ring: f64 = (0..ng)
            .map(|i| covered(f64::from(i) / f64::from(ng), a))
            .sum::<f64>()
            / f64::from(ng);
        volume += r * 2.0 * w * ring * w_max / f64::from(nw);
    }
    TAU * volume
}

/// The bar 4.5 <= x <= 12, -8 <= y <= 8, -0.45 <= z <= 0.45 turned a half turn about the z axis
/// and lowered 0.5, then screwed about the z axis rising 1 a turn, for 1.9, 2.0, 2.1 and 2.5 turns.
///
/// Once the screw has carried the bar round about once, every further turn adds the same volume.
/// Write ζ = z - θ/2π for the height along the screw. At radius ρ the bar spans the angles
/// |θ| <= W(ρ)/2 (from x >= 4.5 or |y| <= 8; past ρ = 12, two arcs whose shadows overlap as one),
/// so its shadow along ζ is 0.9 + W/2π long, capped at the pitch 1. It reaches the cap past
/// `ρ_c = 4.5/cos(0.1π)`. A turn adds `2π ∫ ρ min(1, 0.9 + W/2π) dρ`:
/// `π (ρ_max² - ρ_c²) + 2π · 0.45 (ρ_c² - 4.5²) + 2 [ρ²/2 acos(4.5/ρ) - 2.25 √(ρ² - 4.5²)]`
/// from 4.5 to `ρ_c`, with `ρ_max² = 12² + 8² = 208`: 589.6161219862865. So the volume grows by that
/// per turn.
///
/// At 1.9 and 2.0 turns the sweep was refused ("no radial sector of the edge takes the new edge
/// use"). Its union of the bar with the front faces' prisms cuts an extruded helix (a prism wall,
/// the generator two turns of a helix of radius 12 swept 0.9 down) with the plane y = -8 of
/// another. The plane runs along the sweep, so the cut is the rulings through the generator's
/// crossings of the plane. Each ruling was rebuilt from its crossing point by meeting the line
/// through it along the sweep with the generator, taking the first meeting: for the crossing
/// on the second turn, that was the first turn's, a whole turn below. The ruling missed the
/// plane's face, a 0.016 long piece of the cut was lost, and the loop left open misclassified
/// the faces beside it.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_bar_screwed_two_turns_grows_by_its_shadow_each_turn() {
    let swept = |turns: f64| {
        let bar = make_box([4.5, -8.0, -0.45], [7.5, 16.0, 0.9]).unwrap();
        bar.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], -PI).unwrap())
            .unwrap();
        bar.transform(&affine::translation([0.0, 0.0, -0.5]).unwrap())
            .unwrap();
        let motion = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: TAU * turns,
            rise: turns,
        };
        swept_volume(&bar, &motion)
            .unwrap_or_else(|e| panic!("{turns} turns refused: {e}"))
            .volume(1e-10)
            .unwrap()
    };
    let a = 4.5;
    let rho_c = a / det::cos(0.1 * PI);
    let f = |r: f64| r * r / 2.0 * det::acos(a / r) - a / 2.0 * det::sqrt(r * r - a * a);
    let per_turn = PI * (208.0 - rho_c * rho_c)
        + TAU * 0.45 * (rho_c * rho_c - a * a)
        + 2.0 * (f(rho_c) - f(a));
    assert!(
        (per_turn - 589.616_121_986_286_5).abs() < 1e-9,
        "the derivation gives {per_turn}"
    );
    let (v19, v20, v21, v25) = (swept(1.9), swept(2.0), swept(2.1), swept(2.5));
    for (what, grown, turns) in [
        ("1.9 to 2.0", v20 - v19, 0.1),
        ("2.0 to 2.1", v21 - v20, 0.1),
        ("2.0 to 2.5", v25 - v20, 0.5),
    ] {
        let want = turns * per_turn;
        assert!(
            (grown - want).abs() <= 1e-7 * v25,
            "{what}: grown {grown}, want {want}"
        );
    }
}

/// A ball of radius 3 carried a quarter turn round an arc of radius 12 (the swing of
/// brep-bench swept/ball-swung-groove, without its block): a quarter of a torus's tube closed by
/// two half balls, `πr²·Rθ + 4πr³/3` and `2πr·Rθ + 4πr²`, θ = π/2.
#[test]
fn a_ball_carried_round_a_quarter_arc() {
    let (r, big, theta) = (3.0, 12.0, FRAC_PI_2);
    let ball = make_sphere([12.0, 0.0, 0.0], r).unwrap();
    let arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: big,
        start: 0.0,
        end: theta,
    };
    let swept = swept_volume_along_curve(&ball, &[arc]).unwrap();
    matches(
        "ball round a quarter arc",
        &swept,
        PI * r * r * big * theta + 4.0 * PI * r * r * r / 3.0,
        2.0 * PI * r * big * theta + 4.0 * PI * r * r,
    );
}

/// The cubic Bézier groove of brep-bench swept/ball-along-spline-groove.
fn spline_groove_path() -> Curve {
    Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
            [20.0, 20.0, 0.0, 1.0],
            [30.0, 20.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }
}

/// swept/ball-along-spline-groove: a ball of radius 3 along a cubic Bézier in a block's top
/// face, cut from the block. No closed form (the curve's length is an integral); the bench's
/// value is two independent kernels' agreement.
#[test]
fn a_ball_along_a_spline_groove() {
    let block = make_box([-6.0, -6.0, -8.0], [42.0, 32.0, 8.0]).unwrap();
    let ball = make_sphere([0.0; 3], 3.0).unwrap();
    let swept = swept_volume_along_curve(&ball, &[spline_groove_path()]).unwrap();
    matches(
        "ball along a spline groove",
        &cut(block, swept),
        10_173.828_705_378_295,
        4_026.639_233_115_325_6,
    );
}

/// Along a free-form curve, only a ball or an upright solid of revolution is swept yet: a box is
/// refused by name, and so is a mill along a ramp (the same line given as a B-spline: a line is
/// a slide, which any body takes).
#[test]
fn what_a_curve_cannot_carry_yet_is_refused_by_name() {
    let block = make_box([0.0; 3], [2.0, 1.0, 1.0]).unwrap();
    let r = swept_volume_along_curve(&block, &[spline_groove_path()]);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("only a ball")),
        "{r:?}"
    );
    let drum = make_cylinder([0.0; 3], 1.0, 2.0).unwrap();
    let ramp = Curve::Nurbs {
        degree: 1,
        points: vec![[0.0, 0.0, 0.0, 1.0], [10.0, 0.0, -1.0, 1.0]],
        knots: vec![0.0, 0.0, 1.0, 1.0],
    };
    let r = swept_volume_along_curve(&drum, &[ramp]);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("ramp")),
        "{r:?}"
    );
}

/// swept/box-screwed-inside-a-rod: a box screwed two turns wholly inside a rod, a sealed
/// helical cavity (two shells). The bench's value is cad-kernel's and OCCT's agreement.
#[test]
fn a_box_screwed_inside_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let b = make_box([2.5, -0.5, 2.0], [1.0, 1.0, 1.0]).unwrap();
    let swept = screwed(&b, 0.0, 720.0, 4.0);
    matches(
        "box screwed inside a rod",
        &cut(rod, swept),
        1_522.316_218_895,
        961.137_488_154_5,
    );
}

/// swept/short-bar-screwed-through-rod: a bar short enough that its corners, not only its
/// edges, carry the groove's walls.
#[test]
fn a_short_bar_screwed_through_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = make_box([4.0, -1.5, -1.0], [8.0, 3.0, 2.0]).unwrap();
    let swept = screwed(&bar, -90.0, 1350.0, 6.0);
    matches(
        "short bar screwed through a rod",
        &cut(rod, swept),
        1_326.863_560_359_268_4,
        882.290_972_524_117,
    );
}

/// swept/square-thread-with-a-run-out: a screw to 900°, then the bar slid straight out of its
/// groove along −x by 3; the two swept volumes united and cut from the rod.
#[test]
fn a_square_thread_with_a_run_out() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = || make_box([4.0, -8.0, -1.0], [8.0, 16.0, 2.0]).unwrap();
    let thread = screwed(&bar(), -90.0, 900.0, 6.0);
    let end = bar();
    end.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(900.0)).unwrap())
        .unwrap();
    end.transform(&affine::translation([0.0, 0.0, 15.0]).unwrap())
        .unwrap();
    let out = swept_volume_along(
        &end,
        &[PathPiece::Line {
            by: [-3.0, 0.0, 0.0],
        }],
    )
    .unwrap();
    let tool = solidcore_ops::boolean::union_all(vec![thread, out]).unwrap();
    matches(
        "square thread with a run-out",
        &cut(rod, tool),
        1_364.024_213_85,
        822.633_576_989_3,
    );
}

/// A ball-nose groove milled along a real tool path, not a bench case: a ball of radius 2, its
/// centre in a plate's top face, run along a straight 10, a quarter arc of radius 8 and a
/// straight 10, tangent at both joints (as a CAM program moves a cutter round a corner). Half of
/// the canal is below the face: the plate less `½(πr²L + 4πr³/3)`, L = 20 + 8·π/2, its area the
/// plate's less the groove's opening `2rL + πr²` plus half the tube `πrL` and a half ball's
/// `2πr²`.
#[test]
fn a_ball_nose_groove_round_a_corner() {
    let r = 2.0;
    let plate = make_box([-15.0, -15.0, -5.0], [45.0, 45.0, 5.0]).unwrap();
    let ball = make_sphere([0.0; 3], r).unwrap();
    let path = [
        Curve::Line {
            start: [0.0; 3],
            end: [10.0, 0.0, 0.0],
        },
        Curve::Arc {
            center: [10.0, 8.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [0.0, -1.0, 0.0],
            radius: 8.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [18.0, 8.0, 0.0],
            end: [18.0, 18.0, 0.0],
        },
    ];
    let swept = swept_volume_along_curve(&ball, &path).unwrap();
    let l = 20.0 + 8.0 * FRAC_PI_2;
    let (plate_volume, plate_area) = (45.0 * 45.0 * 5.0, 2.0 * 45.0 * 45.0 + 4.0 * 45.0 * 5.0);
    matches(
        "ball-nose groove round a corner",
        &cut(plate, swept),
        plate_volume - 0.5 * (PI * r * r * l + 4.0 * PI * r * r * r / 3.0),
        plate_area - (2.0 * r * l + PI * r * r) + (PI * r * l + 2.0 * PI * r * r),
    );
}

/// The corner tool path of [`a_ball_nose_groove_round_a_corner`]: a straight 10, a quarter arc of
/// radius 8 and a straight 10 in the plane z = 0, tangent at both joints; its length.
fn corner_path() -> ([Curve; 3], f64) {
    (
        [
            Curve::Line {
                start: [0.0; 3],
                end: [10.0, 0.0, 0.0],
            },
            Curve::Arc {
                center: [10.0, 8.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [0.0, -1.0, 0.0],
                radius: 8.0,
                start: 0.0,
                end: FRAC_PI_2,
            },
            Curve::Line {
                start: [18.0, 8.0, 0.0],
                end: [18.0, 18.0, 0.0],
            },
        ],
        20.0 + 8.0 * FRAC_PI_2,
    )
}

/// A flat end mill of radius `r` cut `depth` into the 45 × 45 × 5 plate's top along a path of
/// length `length` in its top face: the slot is the path's 2D canal, `2rL + πr²`, carried
/// `depth` down. The plate loses that times `depth`; its area gains the slot's walls, `depth`
/// times the canal's outline `2L + 2πr` (the floor replaces the opening).
fn slot_matches(name: &str, swept: Body, r: f64, depth: f64, length: f64) {
    let plate = make_box([-15.0, -15.0, -5.0], [45.0, 45.0, 5.0]).unwrap();
    matches(
        name,
        &cut(plate, swept),
        45.0 * 45.0 * 5.0 - depth * (2.0 * r * length + PI * r * r),
        2.0 * 45.0 * 45.0 + 4.0 * 45.0 * 5.0 + depth * (2.0 * length + 2.0 * PI * r),
    );
}

/// A flat end mill (radius 2) slotting 1.5 deep round the corner tool path, carried along it as
/// a curve: its section through its axis swept upright, the mill's halves at the ends.
#[test]
fn a_flat_end_mill_slotting_round_a_corner() {
    let (path, length) = corner_path();
    let mill = make_cylinder([0.0, 0.0, -1.5], 2.0, 6.5).unwrap();
    let swept = swept_volume_along_curve(&mill, &path).unwrap();
    slot_matches("flat end mill round a corner", swept, 2.0, 1.5, length);
}

/// The same mill slotting along the bench's cubic Bézier (moved into the plate): the slot's
/// closed form with the curve's own length, the kernel's arc length of the path.
#[test]
fn a_flat_end_mill_slotting_along_a_spline() {
    let path = Curve::Nurbs {
        degree: 3,
        points: vec![
            [-10.0, -10.0, 0.0, 1.0],
            [0.0, -10.0, 0.0, 1.0],
            [10.0, 10.0, 0.0, 1.0],
            [20.0, 10.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let held = path.to_record().unwrap();
    let length = solidcore_ops::curve::arc_length(&held.curve, Some(held.interval)).unwrap();
    let mill = make_cylinder([-10.0, -10.0, -1.5], 2.0, 6.5).unwrap();
    let swept = swept_volume_along_curve(&mill, &[path]).unwrap();
    slot_matches("flat end mill along a spline", swept, 2.0, 1.5, length);
}

/// A bull-nose mill (radius 2, corner radius 0.5, its tip 1.5 below the plate's top) round the
/// corner tool path. Every slice square to its axis is a disc of radius ρ(z), whose 2D canal has
/// area `2ρL + πρ²`, so the plate loses `2L·A + V`: `A` the area of the half section of the mill
/// below the top, `V` the mill's own volume there (Pappus for the corner the round takes off).
#[test]
fn a_bull_nose_mill_round_a_corner() {
    let (big, round, tip) = (2.0, 0.5, 1.5);
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, -tip],
            end: [big - round, 0.0, -tip],
        },
        Curve::Arc {
            center: [big - round, 0.0, round - tip],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: round,
            start: 0.0,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [big, 0.0, round - tip],
            end: [big, 0.0, 5.0],
        },
        Curve::Line {
            start: [big, 0.0, 5.0],
            end: [0.0, 0.0, 5.0],
        },
        Curve::Line {
            start: [0.0, 0.0, 5.0],
            end: [0.0, 0.0, -tip],
        },
    ];
    let mill = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let (path, length) = corner_path();
    let swept = swept_volume_along_curve(&mill, &path).unwrap();
    let plate = make_box([-15.0, -15.0, -5.0], [45.0, 45.0, 5.0]).unwrap();
    let groove = cut(plate, swept);
    // the corner the round takes off: a round² square less a quarter disc
    let corner = round * round * (1.0 - PI / 4.0);
    let square_x = big - round / 2.0;
    let disc_x = big - round + 4.0 * round / (3.0 * PI);
    let corner_x = (round * round * square_x - PI * round * round / 4.0 * disc_x) / corner;
    let half_section = big * tip - corner;
    let below = PI * big * big * tip - TAU * corner_x * corner;
    let v = groove.volume(1e-10).unwrap();
    let expected = 45.0 * 45.0 * 5.0 - (2.0 * length * half_section + below);
    assert!(
        (v - expected).abs() <= 1e-6 * expected,
        "bull-nose groove: volume {v} (closed form {expected})"
    );
}

/// swept/rounded-block-slid-aslant: everything within 1 of the box (1,1,1)-(9,5,3) (the box
/// grown by 1, rounded: the offset holds its rounded edges as cones of no half angle) slid by
/// (8, 5, 3). Steiner's formula over the zonotope Z of the 8 × 4 × 2 box slid by d, its four
/// generators in general position: V(Z) = Σ|det| over the generator triples = 304, S(Z) =
/// Σ 2|gᵢ × gⱼ| over the pairs, and each generator's zone of edges turning once round, so the
/// edges' Σ ℓ(π − θ)/2 = π Σ|gᵢ|. Then V = V(Z) + S(Z) + π Σ|gᵢ| + 4π/3 and
/// A = S(Z) + 2π Σ|gᵢ| + 4π.
#[test]
fn a_rounded_block_slid_aslant() {
    let g: [[f64; 3]; 4] = [
        [8.0, 0.0, 0.0],
        [0.0, 4.0, 0.0],
        [0.0, 0.0, 2.0],
        [8.0, 5.0, 3.0],
    ];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let len = |a: [f64; 3]| det::sqrt(dot(a, a));
    let (mut zv, mut zs) = (0.0, 0.0);
    for i in 0..4 {
        for j in i + 1..4 {
            zs += 2.0 * len(cross(g[i], g[j]));
            for k in j + 1..4 {
                zv += dot(cross(g[i], g[j]), g[k]).abs();
            }
        }
    }
    let belt: f64 = g.iter().map(|&x| len(x)).sum();
    let block = make_box([1.0, 1.0, 1.0], [8.0, 4.0, 2.0]).unwrap();
    solidcore_ops::offset::offset_solid(&block, 1.0, true).unwrap();
    let swept = slid(&block, [8.0, 5.0, 3.0]);
    matches(
        "rounded block slid aslant",
        &swept,
        zv + zs + PI * belt + 4.0 * PI / 3.0,
        zs + 2.0 * PI * belt + 4.0 * PI,
    );
}

/// The bar placed by a screw about the z axis at `from` degrees, rising `per_turn` a turn, and
/// the screw on from there to `to` degrees.
fn placed_screw(bar: &Body, from: f64, to: f64, per_turn: f64) -> Motion {
    bar.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(from)).unwrap())
        .unwrap();
    bar.transform(&affine::translation([0.0, 0.0, per_turn * from / 360.0]).unwrap())
        .unwrap();
    Motion::Screw {
        point: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: degrees(to - from),
        rise: per_turn * (to - from) / 360.0,
    }
}

/// swept/fine-thread-with-sharp-crests by `screw_cut`: the bar's helical shadow is taller than
/// the pitch past radius 4.5/cos 18°, so its turns meet in the crests, which the screw sweep of
/// the shadow unites in its half-plane. The bench's closed form,
/// π ρf²·20 − 20·2π∫ ρ w(ρ) dρ, w(ρ) = 0.9 + acos(4.5/ρ)/π.
#[test]
fn a_fine_thread_cut_by_its_shadow() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let bar = make_box([4.5, -8.0, -0.45], [7.5, 16.0, 0.9]).unwrap();
    let motion = placed_screw(&bar, -180.0, 7380.0, 1.0);
    let t = std::time::Instant::now();
    let threaded = screw_cut(&rod, &bar, &motion).unwrap();
    println!(
        "fine thread by screw_cut: {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    matches(
        "fine thread by its shadow",
        &threaded,
        1_276.702_999_207_806_7,
        916.120_396_487_611_1,
    );
}

/// swept/square-bar-screwed-through-rod and swept/short-bar-screwed-through-rod by
/// `screw_cut`: shadows whose turns do not meet, against the bench's closed forms.
#[test]
fn square_threads_cut_by_their_shadows() {
    for (name, size, volume, area) in [
        (
            "square thread",
            [8.0, 16.0, 2.0],
            1_300.550_213_182_866_9,
            821.167_155_563_891_5,
        ),
        (
            "short bar's thread",
            [8.0, 3.0, 2.0],
            1_326.863_560_359_268_4,
            882.290_972_524_117,
        ),
    ] {
        let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
        let bar = make_box([4.0, -size[1] / 2.0, -1.0], size).unwrap();
        let motion = placed_screw(&bar, -90.0, 1350.0, 6.0);
        let t = std::time::Instant::now();
        let threaded = screw_cut(&rod, &bar, &motion).unwrap();
        println!(
            "{name} by screw_cut: {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        matches(name, &threaded, volume, area);
    }
}

/// A box screwed wholly inside a rod (swept/box-screwed-inside-a-rod): the tool starts and
/// ends inside the stock, so `screw_cut` takes the stock less the whole swept volume.
#[test]
fn a_tunnel_inside_the_stock_is_cut_by_the_whole_swept_volume() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let b = make_box([2.5, -0.5, 2.0], [1.0, 1.0, 1.0]).unwrap();
    let motion = placed_screw(&b, 0.0, 720.0, 4.0);
    matches(
        "box screwed inside a rod by screw_cut",
        &screw_cut(&rod, &b, &motion).unwrap(),
        1_522.316_218_895,
        961.137_488_154_5,
    );
}

/// A ball-end mill (radius 3, its shank up to 30 above its tip, its top flat) slid almost
/// level, as a three-axis raster moves it over a shallow trough (cnc/ball-end-surface-raster,
/// pass 1, x 80 to 75): its top rim's wall runs almost along the slide at its ends. It must
/// still be a valid solid (no flat corner), and its volume is a convex solid's slid,
/// `V + |d| A`, `A` its shadow along the slide's direction `u`: half of the integral of `|n·u|`
/// over its boundary, `πr²/2` for the half ball (the same as the other half, by symmetry),
/// `2hr|u_xy|` for the shank and `πr²|u_z|/2` for the top.
#[test]
fn a_ball_end_mill_slid_almost_level() {
    let (r, h) = (3.0, 27.0);
    let profile = [
        Curve::Arc {
            center: [0.0, 0.0, r],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: r,
            start: 0.0,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [r, 0.0, r],
            end: [r, 0.0, r + h],
        },
        Curve::Line {
            start: [r, 0.0, r + h],
            end: [0.0, 0.0, r + h],
        },
        Curve::Line {
            start: [0.0, 0.0, r + h],
            end: [0.0; 3],
        },
    ];
    let mill = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    // the pass's surface z = −5 + 4 sin(πx/50) sin(π·2/40) from x = 80 to 75:
    // 4 sin(π/20) (sin 1.5π − sin 1.6π)
    let by = [-5.0, 0.0, -0.030_625_790_762_291_77];
    let swept = slid(&mill, by);
    let report = swept.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let d = det::sqrt(by[0] * by[0] + by[1] * by[1] + by[2] * by[2]);
    let (u_xy, u_z) = (
        det::sqrt(by[0] * by[0] + by[1] * by[1]) / d,
        by[2].abs() / d,
    );
    let shadow = PI * r * r / 2.0 + 2.0 * h * r * u_xy + PI * r * r * u_z / 2.0;
    let expected = 2.0 * PI * r * r * r / 3.0 + PI * r * r * h + d * shadow;
    let v = swept.volume(1e-10).unwrap();
    assert!(
        (v - expected).abs() <= 1e-6 * expected,
        "ball-end mill slid almost level: volume {v} (closed form {expected})"
    );
}

/// A ball of radius 2 along a hairpin tool path (up 10, round a half circle of radius 2.5, down
/// 10): its legs 5 apart, more than the ball's diameter, its turn wider than the ball, so the
/// canal is certified embedded and is the tube `πr²L` with a ball's worth at its ends,
/// `πr²L + 4πr³/3` and `2πrL + 4πr²`, L = 20 + 2.5π.
#[test]
fn a_ball_along_a_hairpin() {
    let (r, bend) = (2.0, 2.5);
    let ball = make_sphere([bend, -10.0, 0.0], r).unwrap();
    let path = [
        Curve::Line {
            start: [bend, -10.0, 0.0],
            end: [bend, 0.0, 0.0],
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: bend,
            start: 0.0,
            end: PI,
        },
        Curve::Line {
            start: [-bend, 0.0, 0.0],
            end: [-bend, -10.0, 0.0],
        },
    ];
    let swept = swept_volume_along_curve(&ball, &path).unwrap();
    let l = 20.0 + bend * PI;
    matches(
        "ball along a hairpin",
        &swept,
        PI * r * r * l + 4.0 * PI * r * r * r / 3.0,
        2.0 * PI * r * l + 4.0 * PI * r * r,
    );
}

/// A coil tool path (three turns of radius 6, rational quadratic quarter arcs lifted evenly)
/// rising 3 a turn carries a ball of radius 1 clear of itself; rising 1.5 a turn, less than the
/// ball's diameter, its turns overlap and the canal would pass through itself: refused by name,
/// never built.
#[test]
fn a_ball_along_a_coil_tighter_than_the_ball_is_refused() {
    let coil = |pitch: f64| -> Vec<Curve> {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let mut points = Vec::new();
        let corners = [
            [6.0, 0.0, 1.0],
            [6.0, 6.0, w],
            [0.0, 6.0, 1.0],
            [-6.0, 6.0, w],
            [-6.0, 0.0, 1.0],
            [-6.0, -6.0, w],
            [0.0, -6.0, 1.0],
            [6.0, -6.0, w],
        ];
        for i in 0..=24 {
            let [x, y, weight] = corners[i % 8];
            points.push([x, y, pitch * i as f64 / 8.0, weight]);
        }
        let mut knots = vec![0.0; 3];
        for k in 1..12 {
            knots.extend([f64::from(k); 2]);
        }
        knots.extend([12.0; 3]);
        vec![Curve::Nurbs {
            degree: 2,
            points,
            knots,
        }]
    };
    let ball = make_sphere([6.0, 0.0, 0.0], 1.0).unwrap();
    assert!(swept_volume_along_curve(&ball, &coil(3.0)).is_ok());
    let r = swept_volume_along_curve(&ball, &coil(1.5));
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("comes back")),
        "{r:?}"
    );
}

/// A bull-nose mill (radius 2) along the cubic Bézier of brep-bench
/// swept/bull-nose-along-a-looping-spline, which crosses itself and turns tighter than the mill:
/// refused by the path's certificate, never built through itself.
#[test]
fn a_mill_along_a_looping_path_is_refused_by_name() {
    // the bench's bull nose: radius 2, its corner rounded to 0.5, from 1.5 below to 5 above
    let (big, round, tip) = (2.0, 0.5, 1.5);
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, -tip],
            end: [big - round, 0.0, -tip],
        },
        Curve::Arc {
            center: [big - round, 0.0, round - tip],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: round,
            start: 0.0,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [big, 0.0, round - tip],
            end: [big, 0.0, 5.0],
        },
        Curve::Line {
            start: [big, 0.0, 5.0],
            end: [0.0, 0.0, 5.0],
        },
        Curve::Line {
            start: [0.0, 0.0, 5.0],
            end: [0.0, 0.0, -tip],
        },
    ];
    let mill = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
    let path = Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [30.0, 20.0, 0.0, 1.0],
            [-10.0, 20.0, 0.0, 1.0],
            [20.0, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let r = swept_volume_along_curve(&mill, &[path]);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.starts_with("swept volume along a curve: the path")),
        "{r:?}"
    );
}

/// A V-bit (a cone from its point at the origin to a rim of radius 2 three up) along the same
/// looping cubic: its cone has no radius of its own at its point, so its reach is its rim's.
/// Refused by the path's certificate, never built through itself.
#[test]
fn a_v_bit_along_a_looping_path_is_refused_by_name() {
    let bit = revolve(
        &polygon(&[[0.0, 0.0, 0.0], [2.0, 0.0, 3.0], [0.0, 0.0, 3.0]]),
        [0.0; 3],
        [0.0, 0.0, 1.0],
        TAU,
        true,
    )
    .unwrap();
    let path = Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [30.0, 20.0, 0.0, 1.0],
            [-10.0, 20.0, 0.0, 1.0],
            [20.0, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let r = swept_volume_along_curve(&bit, &[path]);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.starts_with("swept volume along a curve: the path")),
        "{r:?}"
    );
}

/// A spherical sheet (half a sphere's surface, bounding no material) is no ball: refused by
/// name, never carried as one.
#[test]
fn a_spherical_sheet_is_not_carried_as_a_ball() {
    let half = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, -1.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: 2.0,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let sheet = revolve(&[half], [0.0; 3], [0.0, 0.0, 1.0], TAU, false).unwrap();
    let r = swept_volume_along_curve(&sheet, &[spline_groove_path()]);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("only a ball")),
        "{r:?}"
    );
}

/// Tools with a bore, whose slices square to the axis are rings: a tube (a bore right through)
/// and a cup (a bore into its top). Their sections swept along a path would leave the bore's
/// track uncut, so each line and arc of the path is swept on its own. The wall behind the bore
/// cuts what the bore leaves: every slice sweeps the whole stadium `2RL + πR²` of the path `L`
/// long, bounded by `2L + 2πR`.
#[test]
fn a_hollow_tool_cuts_its_bores_track_too() {
    let tube = revolve(
        &polygon(&[
            [1.0, 0.0, -1.5],
            [2.0, 0.0, -1.5],
            [2.0, 0.0, 5.0],
            [1.0, 0.0, 5.0],
        ]),
        [0.0; 3],
        [0.0, 0.0, 1.0],
        TAU,
        true,
    )
    .unwrap();
    let cup = revolve(
        &polygon(&[
            [0.0, 0.0, -1.5],
            [2.0, 0.0, -1.5],
            [2.0, 0.0, 5.0],
            [1.0, 0.0, 5.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ]),
        [0.0; 3],
        [0.0, 0.0, 1.0],
        TAU,
        true,
    )
    .unwrap();
    let (path, length) = corner_path();
    let slice = 4.0 * length + 4.0 * PI;
    for (name, tool) in [("tube", tube), ("cup", cup)] {
        matches(
            name,
            &swept_volume_along_curve(&tool, &path).unwrap(),
            6.5 * slice,
            2.0 * slice + 6.5 * (2.0 * length + 4.0 * PI),
        );
    }
}

/// A drum (a cylinder of radius 1 and height 1 about the line x = 10) screwed about the z axis
/// through 280°, rising 0.5 a turn: everything it passes through. At each distance ρ from the
/// axis its slice, in the angle and height, is a rectangle `2α(ρ)` by 1 carried along `(Θ, hΘ)`
/// (h the rise per radian), less than a whole turn, so it sweeps `2α + Θ + hΘ·2α` and the volume
/// is `π + 20Θ + hΘπ` (`∫2αρ dρ` the drum's cross-section π, `∫ρ dρ` over 9 to 11 is 20). Its
/// flat ends sweep thin ramps whose walls start along the turn at the drum's seam.
#[test]
fn a_drum_screwed_about_a_parallel_axis() {
    let drum = make_cylinder([10.0, 0.0, -0.5], 1.0, 1.0).unwrap();
    let theta = degrees(280.0);
    let h = 0.5 / TAU;
    let swept = screwed(&drum, -140.0, 140.0, 0.5);
    // the walls built on their continued curves pass the kernel's own check, flat corners and all
    let report = swept
        .check(solidcore_ops::check::CheckLevel::Basic)
        .unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let v = swept.volume(1e-10).unwrap();
    let exact = PI + 20.0 * theta + h * theta * PI;
    assert!(
        (v - exact).abs() <= 1e-6 * exact,
        "volume {v}, exact {exact}"
    );
}

/// swept/drum-screwed-across-ring-sector: that drum's helical groove milled through a ring
/// sector. The bench's value is two independent kernels' agreement.
#[test]
fn a_drum_screwed_across_a_ring_sector() {
    let drum = make_cylinder([10.0, 0.0, -0.5], 1.0, 1.0).unwrap();
    let swept = screwed(&drum, -140.0, 140.0, 0.5);
    matches(
        "drum screwed across a ring sector",
        &cut(ring_sector(), swept),
        62.570_053_654_649_996,
        200.454_280_452_5,
    );
}

/// A bull-nose mill: a cylinder of radius 2 from 0.5 to 3 along +z, its end corner rounded to
/// 0.5 (a quarter torus about the circle of radius 1.5 at height 0.5) onto a flat end of radius
/// 1.5 at the origin, as a solid of revolution about z.
fn bull_nose() -> Body {
    let profile = vec![
        Curve::Line {
            start: [0.0; 3],
            end: [1.5, 0.0, 0.0],
        },
        Curve::Arc {
            center: [1.5, 0.0, 0.5],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 0.5,
            start: 0.0,
            end: FRAC_PI_2,
        },
        Curve::Line {
            start: [2.0, 0.0, 0.5],
            end: [2.0, 0.0, 3.0],
        },
        Curve::Line {
            start: [2.0, 0.0, 3.0],
            end: [0.0, 0.0, 3.0],
        },
        Curve::Line {
            start: [0.0, 0.0, 3.0],
            end: [0.0; 3],
        },
    ];
    revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap()
}

/// swept/bull-nose-pushed-in-at-a-lean: the bull nose leaning 30° toward +x, its end's middle at
/// (0, 0, 4), slid straight down 8 into a block. Its round is a torus slid aslant, whose
/// silhouette (a curve of degree eight) the kernel cuts exactly with the ruled surface through
/// the round's core circle; the bench's value is two independent kernels' agreement.
#[test]
fn a_bull_nose_pushed_in_at_a_lean() {
    let block = make_box([-8.0, -8.0, -8.0], [16.0, 16.0, 8.0]).unwrap();
    let mill = bull_nose();
    mill.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], degrees(30.0)).unwrap())
        .unwrap();
    mill.transform(&affine::translation([0.0, 0.0, 4.0]).unwrap())
        .unwrap();
    let swept = slid(&mill, [0.0, 0.0, -8.0]);
    matches(
        "bull nose pushed in at a lean",
        &cut(block, swept),
        1_986.590_223_25,
        1_075.288_225_55,
    );
}

/// The leaning bull nose's swept volume alone, against Cauchy's formula: a convex solid slid by
/// `d` sweeps its own volume and the prism of its shadow, `V + |d| A`, the shadow's area
/// `A = ½∮|n · d̂| dA`. The discs and the side give theirs in closed form (`|e · d̂|` times each
/// disc's area, `4 r h |d̂ × e|` for the side); the round's is integrated over its angles
/// `θ` round the axis and `w` round the tube (`n = cos w ρ̂ + sin w e`, `dA = r (R + r cos w)`),
/// a quadrature independent of the kernel. The mill's volume: the cylinder above the round
/// `π 2² · 2.5` and the round's slab `π ∫₀^½ (1.5 + √(¼ − s²))² ds`. The
/// quadrature's midpoint error is far inside the 1e-6 asked.
#[test]
fn a_leaning_bull_nose_slid_sweeps_its_shadow() {
    // sin 30° and cos 30° in closed form (ops takes no trigonometry of its own)
    let (sin_lean, cos_lean) = (0.5, det::sqrt(3.0) / 2.0);
    let e = [sin_lean, 0.0, cos_lean];
    let d = [0.0, 0.0, -1.0];
    let length = 8.0;
    let mill = bull_nose();
    mill.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], degrees(30.0)).unwrap())
        .unwrap();
    let swept = slid(&mill, [0.0, 0.0, -length]);
    let ed: f64 = e[0] * d[0] + e[1] * d[1] + e[2] * d[2];
    let across = det::sqrt(1.0 - ed * ed);
    let (big, small) = (1.5, 0.5);
    let discs = ed.abs() * (PI * 1.5 * 1.5 + PI * 2.0 * 2.0) / 2.0;
    let side = 4.0 * 2.0 * 2.5 * across / 2.0;
    // the round: w from -π/2 (the flat end) to 0 (the side), θ all round; in the mill's own
    // frame d̂ = (dx, 0, e · d̂), so d̂ · ρ̂(θ) = dx cos θ. Both angles by their half-angle
    // tangents t (cos = (1 − t²)/(1 + t²), sin = 2t/(1 + t²), d(angle) = 2 dt/(1 + t²)); the
    // integrand depends on θ through cos θ only, so θ over [0, 2π] is twice θ over [0, π/2] at
    // cos θ and at −cos θ.
    let dx = d[0] * cos_lean - d[2] * sin_lean;
    let n = 4000;
    let half_angle = |k: usize, sign: f64| {
        let t = sign * (k as f64 + 0.5) / n as f64;
        let q = 1.0 + t * t;
        ((1.0 - t * t) / q, 2.0 * t / q, 2.0 / q / n as f64)
    };
    let mut round = 0.0;
    for i in 0..n {
        let (c, _, dtheta) = half_angle(i, 1.0);
        for j in 0..n {
            let (cw, sw, dw) = half_angle(j, -1.0);
            let ring = small * (big + small * cw) * dtheta * dw;
            for cos_theta in [c, -c] {
                let nd = cw * dx * cos_theta + sw * ed;
                round += nd.abs() * ring;
            }
        }
    }
    // that is θ over [0, π]: twice it for the whole turn, halved for the shadow, leaves it
    // ∫₀^½ (2.5 − s² + 3√(¼ − s²)) ds = 5/4 − 1/24 + 3π/16 (a quarter disc's area, π/16)
    let slab = PI * (1.25 - 1.0 / 24.0 + 3.0 * PI / 16.0);
    let volume = PI * 4.0 * 2.5 + slab;
    let expected = volume + length * (discs + side + round);
    let v = swept.volume(1e-10).unwrap();
    assert!(
        (v - expected).abs() <= 1e-6 * expected,
        "volume {v}, Cauchy {expected}"
    );
}

/// The tool `body` placed at a screw's turn of `from` degrees about the z axis rising
/// `per_turn` a turn, and the screw from there to `to` degrees.
fn screw_from(body: &Body, from: f64, to: f64, per_turn: f64) -> Motion {
    body.transform(&affine::rotation([0.0; 3], [0.0, 0.0, 1.0], degrees(from)).unwrap())
        .unwrap();
    body.transform(&affine::translation([0.0, 0.0, per_turn * from / 360.0]).unwrap())
        .unwrap();
    Motion::Screw {
        point: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: degrees(to - from),
        rise: per_turn * (to - from) / 360.0,
    }
}

/// swept/torus-screwed-through-rod: a wheel (a torus of radii 6 and 2, centred at (11.5, 0, 0),
/// its axis (0, cos h, −sin h), h the helix angle at radius 5.5) screwed through the rod at a
/// lead of 30. A torus screwed about an axis other than its own has no closed-form
/// characteristic: it is traced.
///
/// The volume, derived independently by the helical shadow: the wheel passes wholly through
/// the rod, so a point at radius ρ is cut where its ζ = z − 30θ/2π falls in the shadow's
/// section there, of length w(ρ), and `V = π5²·20 − (2π·20/30) ∫ ρ w(ρ) dρ`; w(ρ) = 2 max ζ over
/// the torus at radius ρ, maximised and integrated numerically (Gauss–Legendre in √(ρ − 3.5)),
/// gives 1460.6300031715, 4e-10 from the bench's value (three kernels' agreement). The area is
/// the bench's.
#[test]
fn a_torus_screwed_through_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let wheel = make_torus([0.0; 3], 6.0, 2.0).unwrap();
    wheel.transform(&wheel_placed(5.5, 30.0, 11.5)).unwrap();
    let screw = screw_from(&wheel, -108.0, 348.0, 30.0);
    let grooved = screw_cut(&rod, &wheel, &screw).unwrap();
    matches(
        "torus screwed through a rod",
        &grooved,
        1_460.630_002_527,
        791.563_222_556_3,
    );
}

/// The wheel axis of the screwed wheels: (0, cos h, −sin h), h = atan(2π·`radius`/`lead`), the
/// helix angle at `radius` (cos h = 1/√(1 + k²), sin h = k/√(1 + k²), k = tan h).
fn wheel_axis(radius: f64, lead: f64) -> [f64; 3] {
    let k = TAU * radius / lead;
    let r = det::sqrt(1.0 + k * k);
    [0.0, 1.0 / r, -k / r]
}

/// The map that stands a body made about the z axis at the origin on [`wheel_axis`] through
/// (`x`, 0, 0): x kept, z onto the axis a, y onto a × x.
fn wheel_placed(radius: f64, lead: f64, x: f64) -> [[f64; 4]; 4] {
    let a = wheel_axis(radius, lead);
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, a[2], -a[1], 0.0],
        [0.0, a[1], a[2], 0.0],
        [x, 0.0, 0.0, 1.0],
    ]
}

/// The rigid turn of brep-bench's tilted cases: (x, y, z) to x·u + y·v + z·w, u = (2, −2, 1)/3,
/// v = (2, 1, −2)/3, w = (1, 2, 2)/3.
const TILT: [[f64; 4]; 4] = [
    [2.0 / 3.0, -2.0 / 3.0, 1.0 / 3.0, 0.0],
    [2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0, 0.0],
    [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// swept/torus-screwed-through-a-tilted-rod: swept/torus-screwed-through-rod turned rigidly so
/// that the rod's axis is w = (1, 2, 2)/3. The solid is that case's turned, so its volume and
/// area are that case's (the bench's, and the independent shadow integral above).
#[test]
fn a_torus_screwed_through_a_tilted_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let wheel = make_torus([0.0; 3], 6.0, 2.0).unwrap();
    wheel.transform(&wheel_placed(5.5, 30.0, 11.5)).unwrap();
    let Motion::Screw { angle, rise, .. } = screw_from(&wheel, -108.0, 348.0, 30.0) else {
        unreachable!()
    };
    rod.transform(&TILT).unwrap();
    wheel.transform(&TILT).unwrap();
    let screw = Motion::Screw {
        point: [0.0; 3],
        axis: [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0],
        angle,
        rise,
    };
    let grooved = screw_cut(&rod, &wheel, &screw).unwrap();
    matches(
        "torus screwed through a tilted rod",
        &grooved,
        1_460.630_002_527,
        791.563_222_556_3,
    );
}

/// swept/v-wheel-screwed-through-rod: a wheel with a sharp 60° V rim of radius 10 about the
/// axis through (14, 0, 0) along (0, cos h, −sin h) (h the helix angle at radius 4.5, lead 30),
/// its tip 1 inside the rod. Its flanks are cones screwed off their axis: traced. The shadow
/// integral of [`a_torus_screwed_through_a_rod`] over the flanks gives 1554.3809695, 2.5e-9 from
/// the bench's value (three kernels' agreement).
#[test]
fn a_v_wheel_screwed_through_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let a = wheel_axis(4.5, 30.0);
    let flank = 2.5 * TAN_30;
    let wheel = revolve(
        &polygon(&[
            [4.0, 0.0, 0.0],
            [6.5 + flank * a[0], flank * a[1], flank * a[2]],
            [6.5 - flank * a[0], -flank * a[1], -flank * a[2]],
        ]),
        [14.0, 0.0, 0.0],
        a,
        TAU,
        true,
    )
    .unwrap();
    let screw = screw_from(&wheel, -144.0, 384.0, 30.0);
    let grooved = screw_cut(&rod, &wheel, &screw).unwrap();
    matches(
        "V wheel screwed through a rod",
        &grooved,
        1_554.380_965_69,
        812.521_505_271,
    );
}

/// swept/spheroid-wheel-screwed-through-rod: an oblate spheroid (semi-axes 6, 6 and 1.5, its
/// short axis along (0, cos h, −sin h), h the helix angle at radius 4.75, lead 30) centred at
/// (10.5, 0, 0), its rim 0.5 inside the rod. Its meridian is a half ellipse (two rational
/// quadratic quarters in one curve), so its surface is a spline of revolution: traced. The
/// shadow integral of [`a_torus_screwed_through_a_rod`] over the spheroid gives 1559.4641046,
/// 4e-12 from the bench's value.
#[test]
fn a_spheroid_wheel_screwed_through_a_rod() {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let a = wheel_axis(4.75, 30.0);
    let c = [10.5, 0.0, 0.0];
    let at = |r: f64, s: f64| [c[0] - r + s * a[0], c[1] + s * a[1], c[2] + s * a[2]];
    let w = det::sqrt(0.5);
    // the half ellipse as one curve, its two rational quarters joined at a double knot
    let p = [
        at(0.0, 1.5),
        at(6.0, 1.5),
        at(6.0, 0.0),
        at(6.0, -1.5),
        at(0.0, -1.5),
    ];
    let weights = [1.0, w, 1.0, w, 1.0];
    let half = Curve::Nurbs {
        degree: 2,
        points: p
            .iter()
            .zip(weights)
            .map(|(q, k)| [q[0], q[1], q[2], k])
            .collect(),
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
    };
    let meridian = vec![
        half,
        Curve::Line {
            start: at(0.0, -1.5),
            end: at(0.0, 1.5),
        },
    ];
    let wheel = revolve(&meridian, c, a, TAU, true).unwrap();
    let screw = screw_from(&wheel, -90.0, 330.0, 30.0);
    let grooved = screw_cut(&rod, &wheel, &screw).unwrap();
    matches(
        "spheroid wheel screwed through a rod",
        &grooved,
        1_559.464_104_565,
        794.460_009_403,
    );
}

/// The rod of the lead-6 screwed tools, and the screw of them from −90° to 1350°.
fn screwed_through_at_lead_6(tool: &Body) -> Body {
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let screw = screw_from(tool, -90.0, 1350.0, 6.0);
    screw_cut(&rod, tool, &screw).unwrap()
}

/// swept/cone-point-screwed-through-rod: a cone along +x, its point at (4, 0, 0), opening 30°
/// each side to its base at x = 12, screwed through the rod at a lead of 6. A cone screwed about
/// an axis square to its own: traced. The shadow integral of [`a_torus_screwed_through_a_rod`]
/// (lead 6) over the cone gives 1513.2456036, 7e-10 from the bench's value.
#[test]
fn a_cone_point_screwed_through_a_rod() {
    let cone = revolve(
        &polygon(&[[4.0, 0.0, 0.0], [12.0, 0.0, 8.0 * TAN_30], [12.0, 0.0, 0.0]]),
        [0.0; 3],
        [1.0, 0.0, 0.0],
        TAU,
        true,
    )
    .unwrap();
    matches(
        "cone point screwed through a rod",
        &screwed_through_at_lead_6(&cone),
        1_513.245_602_523,
        878.883_038_846_7,
    );
}

/// swept/drum-end-screwed-through-rod: a solid cylinder of radius 1.2 along +x from x = 4 to
/// 12, screwed through the rod at a lead of 6. A cylinder screwed about an axis square to its
/// own: traced. The shadow integral of [`a_torus_screwed_through_a_rod`] (lead 6) over the side
/// and the end gives 1339.5489005, 1.3e-9 from the bench's value.
#[test]
fn a_drum_end_screwed_through_a_rod() {
    let drum = along_x([4.0, 0.0, 0.0], 1.2, 8.0);
    matches(
        "drum end screwed through a rod",
        &screwed_through_at_lead_6(&drum),
        1_339.548_902_297,
        904.797_492_720_3,
    );
}

/// swept/drafted-slot-screwed-through-rod: a slot (two half discs of radius 1 about
/// (12, ±1.5, 0) and the rectangle between) in the plane x = 12, extruded 8 along −x drafted 3°
/// inward, screwed through the rod at a lead of 6. Its half cones are screwed off their axes:
/// traced. The shadow integral of [`a_torus_screwed_through_a_rod`] (lead 6) over its planes,
/// half cones and tip gives 1401.31390, 4e-8 from the bench's value (the integral's own
/// quadrature, across the corners where the widest face changes, is the coarser of the two).
#[test]
fn a_drafted_slot_screwed_through_a_rod() {
    let arc = |cy: f64, start: f64| Curve::Arc {
        center: [12.0, cy, 0.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 1.0,
        start,
        end: start + PI,
    };
    // round the slot counter-clockwise about +x (y toward z)
    let slot = vec![
        Curve::Line {
            start: [12.0, -1.5, -1.0],
            end: [12.0, 1.5, -1.0],
        },
        arc(1.5, -FRAC_PI_2),
        Curve::Line {
            start: [12.0, 1.5, 1.0],
            end: [12.0, -1.5, 1.0],
        },
        arc(-1.5, FRAC_PI_2),
    ];
    let bar = extrude(
        &slot,
        [-1.0, 0.0, 0.0],
        8.0,
        degrees(3.0),
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    matches(
        "drafted slot screwed through a rod",
        &screwed_through_at_lead_6(&bar),
        1_401.313_963_23,
        896.760_893_790_3,
    );
}

/// swept/spline-bar-screwed-through-rod: the closed uniform cubic B-spline through the bench's
/// seven control points in the plane y = 0, extruded from y = −8 to 8, screwed through the rod
/// at a lead of 6. A surface of extrusion of a spline has no closed-form characteristic: traced.
/// The shadow integral of [`a_torus_screwed_through_a_rod`] (lead 6) over the bar's side gives
/// 1335.3195943, 1.4e-9 from the bench's value.
/// The periodic spline is given as one clamped cubic with every knot tripled (each span's
/// Bézier points, (A + 4B + C)/6, (2B + C)/3, (B + 2C)/3, (B + 4C + D)/6 for four consecutive
/// control points), the same curve.
#[test]
fn a_spline_bar_screwed_through_a_rod() {
    let q: [[f64; 2]; 7] = [
        [3.5, 0.0],
        [4.5, -1.5],
        [8.0, -1.5],
        [12.0, -1.0],
        [12.0, 1.0],
        [8.0, 1.5],
        [4.5, 1.5],
    ];
    let mix = |w: [f64; 4], k: usize| -> [f64; 4] {
        let mut p = [0.0; 2];
        for (j, wj) in w.iter().enumerate() {
            let c = q[(k + j) % 7];
            p[0] += wj * c[0];
            p[1] += wj * c[1];
        }
        [p[0], -8.0, p[1], 1.0]
    };
    let mut points = Vec::new();
    for k in 0..7 {
        if k == 0 {
            points.push(mix([1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0, 0.0], k));
        }
        points.push(mix([0.0, 2.0 / 3.0, 1.0 / 3.0, 0.0], k));
        points.push(mix([0.0, 1.0 / 3.0, 2.0 / 3.0, 0.0], k));
        points.push(mix([0.0, 1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0], k));
    }
    let mut knots = vec![0.0; 4];
    for k in 1..7 {
        knots.extend([f64::from(k); 3]);
    }
    knots.extend([7.0; 4]);
    let section = vec![Curve::Nurbs {
        degree: 3,
        points,
        knots,
    }];
    let bar = extrude(
        &section,
        [0.0, 1.0, 0.0],
        16.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    matches(
        "spline bar screwed through a rod",
        &screwed_through_at_lead_6(&bar),
        1_335.319_592_427,
        810.568_231_802,
    );
}

/// A bar whose top is a cubic with a bump four knot spans of 0.0008 wide, inside one cell of the
/// trace's grid: the trace loses the bump's own characteristics, so a piece of the top moves both
/// ways. The proof of the cut pieces refuses it; without it the cut would build, and be wrong.
#[test]
fn a_bar_with_a_bump_the_trace_cannot_see_is_refused() {
    let mut knots = vec![0.0; 4];
    knots.extend((-3..=3).map(|i| 9.5 / 96.0 + f64::from(i) * 0.0008));
    knots.extend([1.0; 4]);
    let points = (0..11)
        .map(|i| {
            let g = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
            let bump = if i == 5 { 0.03 } else { 0.0 };
            [4.0 + 8.0 * g, -8.0, 1.0 + 0.8 * g * (1.0 - g) + bump, 1.0]
        })
        .collect();
    let line = |start, end| Curve::Line { start, end };
    let section = vec![
        Curve::Nurbs {
            degree: 3,
            points,
            knots,
        },
        line([12.0, -8.0, 1.0], [12.0, -8.0, -1.0]),
        line([12.0, -8.0, -1.0], [4.0, -8.0, -1.0]),
        line([4.0, -8.0, -1.0], [4.0, -8.0, 1.0]),
    ];
    let along = [0.0, 1.0, 0.0];
    let bar = extrude(&section, along, 16.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let rod = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let motion = screw_from(&bar, -90.0, 1350.0, 6.0);
    let r = screw_cut(&rod, &bar, &motion);
    assert!(matches!(r, Err(Error::Unsupported(_))), "{r:?}");
}

/// swept/ball-turned-while-slid: a ball of radius 1 at (5, 0, 0) turned half a turn about z
/// while slid 25 along x, both steadily. Its centre runs along a curtate trochoid that turns no
/// tighter than 1.75, so the solid is the tube about it with a half ball at each end:
/// `πr²L + 4πr³/3` and `2πrL + 4πr²`, `L = ∫₀¹ √(625 − 250π sin πt + 25π²) dt` (the bench's
/// closed form, its length 18.187140112880417 by quadrature).
#[test]
fn a_ball_turned_while_slid() {
    let ball = make_sphere([5.0, 0.0, 0.0], 1.0).unwrap();
    let moves = Moves {
        steps: vec![
            Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: PI,
            },
            Motion::Slide {
                by: [25.0, 0.0, 0.0],
            },
        ],
    };
    let swept = swept_volume_moved(&ball, &moves).unwrap().body;
    let length = 18.187_140_112_880_417;
    matches(
        "ball turned while slid",
        &swept,
        PI * length + 4.0 * PI / 3.0,
        TAU * length + 4.0 * PI,
    );
}

/// swept/square-on-a-planet-carrier: a square bar (side 2, from z = 0 to 2, centred at (5, 0))
/// carried once round the z axis while it turns about its own centre by −2 turns against the
/// world (−3 against the carrier): a planet's motion, its own turn then the carrier's. A prism
/// moved in the plane of its section: its section's swept region extruded. The bench's value
/// is three kernels' agreement.
#[test]
fn a_square_on_a_planet_carrier() {
    let bar = make_box([4.0, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let moves = Moves {
        steps: vec![
            Motion::Turn {
                point: [5.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                angle: -3.0 * TAU,
            },
            Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: TAU,
            },
        ],
    };
    let swept = swept_volume_moved(&bar, &moves).unwrap().body;
    matches(
        "square on a planet carrier",
        &swept,
        155.336_677_534_3,
        282.192_712_007_3,
    );
}

/// A square bar ([4, 6] × [−1, 1], from z = 0 to 2) slid (3, 4, 0) in the plane of its section:
/// its section sweeps the hexagon that is the square's Minkowski sum with the slide, of area
/// `4 + 5 · 2.8 = 18` (2.8 the square's width square to the slide, `2 (3 + 4) / 5`) and perimeter
/// `2 + 2 + 5 + 2 + 2 + 5 = 18`. So the solid's volume is `2 · 18 = 36` and its area
/// `2 · 18 + 2 · 18 = 72`, exactly.
#[test]
fn a_square_bar_slid_in_its_plane_sweeps_a_hexagon() {
    let bar = make_box([4.0, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let moves = Moves {
        steps: vec![Motion::Slide {
            by: [3.0, 4.0, 0.0],
        }],
    };
    let swept = swept_volume_moved(&bar, &moves).unwrap();
    // a slid square has no slit: nothing to close
    assert_eq!(swept.closed, []);
    matches("square bar slid in its plane", &swept.body, 36.0, 72.0);
}

/// The same square bar turned a whole turn about the z axis: its section sweeps the annulus
/// between the nearest point of the square to the axis (4) and its farthest corners (√37), a
/// region with a hole. Volume `2π (37 − 16) = 42π`; area `2 · 21π` for the ends plus the two
/// cylinders' `2π (√37 + 4) · 2`, exactly.
#[test]
fn a_square_bar_turned_a_whole_turn_sweeps_an_annulus() {
    let bar = make_box([4.0, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let moves = Moves {
        steps: vec![Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: TAU,
        }],
    };
    let swept = swept_volume_moved(&bar, &moves).unwrap().body;
    let outer = det::sqrt(37.0);
    matches(
        "square bar turned a whole turn",
        &swept,
        42.0 * PI,
        42.0 * PI + 4.0 * PI * (outer + 4.0),
    );
}

/// A 2 × 2 × 2 box with the first `open` of its walls taken away (its ends kept): from the whole
/// box to its two ends alone.
fn box_without_walls(open: usize) -> Body {
    let whole = make_box([0.0; 3], [2.0, 2.0, 2.0]).unwrap();
    if open == 0 {
        return whole;
    }
    let (record, order) = whole.to_record().unwrap();
    // a wall: a face with corners at both heights
    let walls: Vec<usize> = (0..record.faces.len())
        .filter(|&i| {
            let Some(solidcore_record::brep::Loop::Edges { edges }) = record.faces[i].loops.first()
            else {
                return false;
            };
            let heights: Vec<f64> = edges
                .iter()
                .map(|e| {
                    record.vertices[record.edges[e.edge as usize].vertices[0] as usize].point[2]
                })
                .collect();
            heights.iter().any(|&z| z < 1.0) && heights.iter().any(|&z| z > 1.0)
        })
        .collect();
    assert_eq!(walls.len(), 4);
    solidcore_ops::trim::remove_faces(&whole, &order, &walls[..open]).unwrap()
}

/// A body with walls missing is refused for being open, not swept as if it were filled; the
/// whole box slid by (3, 1) sweeps `2 (4 + 2 · 3 + 2 · 1) = 24`, and carried 5 along a line
/// `2 · 2 (2 + 5) = 28`.
#[test]
fn a_box_with_walls_missing_is_not_swept_as_a_solid() {
    let moves = Moves {
        steps: vec![Motion::Slide {
            by: [3.0, 1.0, 0.0],
        }],
    };
    let whole = swept_volume_moved(&box_without_walls(0), &moves)
        .unwrap()
        .body;
    assert!((whole.volume(1e-10).unwrap() - 24.0).abs() < 1e-6);
    let line = Curve::Line {
        start: [0.0; 3],
        end: [5.0, 0.0, 0.0],
    };
    let up = [0.0, 0.0, 1.0];
    let whole = swept_volume_framed(&box_without_walls(0), &line, up)
        .unwrap()
        .body;
    assert!((whole.volume(1e-10).unwrap() - 28.0).abs() < 1e-6);
    for open in 1..=4 {
        let tool = box_without_walls(open);
        for made in [
            swept_volume_moved(&tool, &moves),
            swept_volume_framed(&tool, &line, up),
        ] {
            match made {
                Err(Error::Unsupported(why)) => {
                    assert!(why.contains("not one closed solid"), "{open}: {why}");
                }
                other => panic!("{open} walls missing: {other:?}"),
            }
        }
    }
}

/// Moves that are one slide, turn or screw refuse a body that is not one closed solid as other
/// moves do, though each is swept as that motion where the body is one: a box with walls missing,
/// and two boxes apart in one body.
#[test]
fn one_motion_under_moves_refuses_what_is_not_one_solid() {
    let near = make_box([4.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    let far = make_box([4.0, 0.0, 5.0], [1.0, 1.0, 1.0]).unwrap();
    let two = boolean(near, far, BooleanOp::Union).unwrap().unwrap();
    let (point, axis) = ([-3.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let motions = [
        Motion::Slide {
            by: [3.0, 1.0, 0.5],
        },
        Motion::Turn {
            point,
            axis,
            angle: 0.5,
        },
        Motion::Screw {
            point,
            axis,
            angle: 0.5,
            rise: 0.25,
        },
    ];
    for motion in motions {
        let moves = Moves {
            steps: vec![motion],
        };
        let whole = swept_volume_moved(&box_without_walls(0), &moves);
        assert!(whole.is_ok(), "{moves:?}: {whole:?}");
        for tool in [&box_without_walls(1), &box_without_walls(4), &two] {
            match swept_volume_moved(tool, &moves) {
                Err(Error::Unsupported(why)) => {
                    assert!(why.contains("not one closed solid"), "{moves:?}: {why}");
                }
                other => panic!("{moves:?}: {other:?}"),
            }
        }
    }
}

/// The same bar 0.002 and 0.01 from the axis: the hole the turn leaves is far smaller than the
/// bar, its boundary cut into pieces shorter than the gap a join may have, and is kept. With
/// `d` its radius, volume `2π (4d + 5)` and area that plus `4π (√((d + 2)² + 1) + d)`: filled
/// in, the area would be `4πd + 2πd²` off, over 1e-4 of it.
#[test]
fn a_bar_turned_close_to_its_axis_keeps_the_small_hole() {
    for d in [0.002, 0.01] {
        let bar = make_box([d, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: TAU,
            }],
        };
        let swept = swept_volume_moved(&bar, &moves).unwrap().body;
        let ends = 2.0 * PI * (4.0 * d + 5.0);
        let outer = det::sqrt((d + 2.0) * (d + 2.0) + 1.0);
        matches(
            "square bar turned close to its axis",
            &swept,
            ends,
            ends + 4.0 * PI * (outer + d),
        );
    }
}

/// A bar turned a whole turn closer still to its axis leaves a hole of radius `d`: built with it,
/// or refused with a reason in words, never a bare status.
#[test]
fn a_bar_turned_very_close_to_its_axis_is_built_or_refused_by_name() {
    for d in [3e-4, 1e-4, 3e-5, 1e-5, 3e-6, 1e-7] {
        let bar = make_box([d, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
        let moves = Moves {
            steps: vec![Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: TAU,
            }],
        };
        match swept_volume_moved(&bar, &moves) {
            Ok(b) => {
                let (record, _) = b.body.to_record().unwrap();
                assert!(record.faces.iter().any(|f| f.loops.len() == 2), "{d}");
            }
            Err(e) => assert!(matches!(e, Error::Unsupported(_)), "{d}: {e:?}"),
        }
    }
}

/// A motion of a hundred and fifty turns, cancelled while its region is built, stops soon after.
#[test]
fn a_motion_of_many_turns_is_cancelled_part_way() {
    use solidcore_ops::cancel::{within, CancelToken};
    let bar = make_box([1.0, -1.0, 0.0], [2.0, 2.0, 2.0]).unwrap();
    let moves = Moves {
        steps: vec![
            Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: 150.0 * TAU,
            },
            Motion::Slide {
                by: [30.0, 0.0, 0.0],
            },
        ],
    };
    let token = CancelToken::new();
    let (told, seen) = std::thread::scope(|s| {
        let from_here = token.clone();
        let cancels = s.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            from_here.cancel();
            std::time::Instant::now()
        });
        let out = within(&token, || swept_volume_moved(&bar, &moves));
        assert!(matches!(out, Err(Error::Cancelled)), "{:?}", out.err());
        let seen = std::time::Instant::now();
        (cancels.join().unwrap(), seen)
    });
    // a tenth of a second or so, with room for a busy machine
    assert!(seen.duration_since(told).as_secs() < 10);
}

/// swept/plus-cut-wheel: a wheel (radius 40 about the vertical line through (−50, 0), z from −8
/// to −2) cut by a plus (four arms 30 long and 8 wide, z from −10 to 0) turning about the z axis
/// while the wheel turns two thirds as fast the other way: seen from the wheel, the plus turns
/// by `t` about z and is carried by `2t/3` about the wheel's axis, `t` from 0 to 540°. Its
/// section's region has a hole, the wheel's middle the plus never reaches, a six-lobed star
/// whose lobes meet where corner paths and envelopes run tangentially into each other. The
/// region is built with its hole: the swept volume is 10 × the region's area. That area, by an
/// independent count (cell centres of a 0.1 grid over the annulus 19 ≤ r ≤ 81 about (−50, 0),
/// each in the region where some one of 60001 evenly spaced fractions of the motion carries it
/// back into the plus), is 17051.0, rising with the samples of the motion (17049.5 at 20001):
/// 170 510 against the swept volume's 170 515.8. Without the hole (the wheel's middle cut away)
/// it would be at least π 19.73² × 10 ≈ 12 230 more. The bench's value 17485.5244499 is the cut
/// wheel's, not this.
#[test]
fn a_plus_cut_wheel_is_built_with_its_hole() {
    let corners: [[f64; 2]; 12] = [
        [30.0, -4.0],
        [30.0, 4.0],
        [4.0, 4.0],
        [4.0, 30.0],
        [-4.0, 30.0],
        [-4.0, 4.0],
        [-30.0, 4.0],
        [-30.0, -4.0],
        [-4.0, -4.0],
        [-4.0, -30.0],
        [4.0, -30.0],
        [4.0, -4.0],
    ];
    let section: Vec<[f64; 3]> = corners.iter().map(|q| [q[0], q[1], -10.0]).collect();
    let plus = extrude(
        &polygon(&section),
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let moves = Moves {
        steps: vec![
            Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                angle: 3.0 * PI,
            },
            Motion::Turn {
                point: [-50.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                angle: TAU,
            },
        ],
    };
    let swept = swept_volume_moved(&plus, &moves).unwrap().body;
    let v = swept.volume(1e-9).unwrap();
    assert!((v - 170_515.0).abs() <= 15.0, "{v}");
}

/// A key (the box (−1.5, −0.8, −1.5) to (1.5, 0.8, 2.5)) carried by a frame along a quarter
/// circle of radius 10 in z = 0, from the origin turning left about (0, 10): the frame turns with
/// the curve, so the key is turned a quarter turn about the centre. Its section sweeps the region
/// whose area, by an independent integral over the distance `r` from the centre, is
/// `∫ r (π/2 + 2 asin(x(r)/r)) dr` from 9.2 to √(1.5² + 10.8²), `x(r) = min(1.5, √(r² − 9.2²))`
/// (the section at distance `r` spans `2 asin(x(r)/r)` of angle, turned through π/2):
/// 31.907423249. Its boundary is the arc of the near edge's middle (radius 9.2, a quarter turn),
/// the far corners' arc (radius √118.89, a quarter turn and twice atan(1.5/10.8)), the trailing
/// and leading edges (1.6 each) and the near edge's halves where it starts and ends (1.5
/// each): 40.788313622. Height 4.
#[test]
fn a_key_carried_along_an_arc_is_turned_about_its_centre() {
    let key = make_box([-1.5, -0.8, -1.5], [3.0, 1.6, 4.0]).unwrap();
    let w = det::sqrt(0.5);
    let arc = Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, w],
            [10.0, 10.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let swept = swept_volume_framed(&key, &arc, [0.0, 0.0, 1.0])
        .unwrap()
        .body;
    let (area, perimeter) = (31.907_423_249, 40.788_313_622);
    matches(
        "key carried along an arc",
        &swept,
        4.0 * area,
        2.0 * area + 4.0 * perimeter,
    );
}

/// A block wholly ahead of its frame and to one side of it, carried along the same spline: where
/// the path's bend changes hand, all of a side runs along itself at once and bounds what is
/// swept. And an L along a hairpin, whose way back just touches its way out along a line where it
/// started. Each volume is three times the area swept, counted apart from the kernel: along
/// 20 000 lines aslant, the union of what the hulls of 8000 pairs of neighbouring places of the
/// tool's convex parts cut from each, good to some 2e-5 of the area.
#[test]
fn tools_off_their_frame_are_carried_along_splines() {
    let prism = |corners: &[[f64; 2]]| {
        let n = corners.len();
        let side = |i: usize| {
            let ([a, b], [c, d]) = (corners[i], corners[(i + 1) % n]);
            Curve::Line {
                start: [a, b, -1.0],
                end: [c, d, -1.0],
            }
        };
        let sides: Vec<Curve> = (0..n).map(side).collect();
        extrude(
            &sides,
            [0.0, 0.0, 1.0],
            3.0,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let block = prism(&[[4.0, 3.0], [6.0, 3.0], [6.0, 4.0], [4.0, 4.0]]);
    let ell = prism(&[
        [0.0, 0.0],
        [3.0, 0.0],
        [3.0, 1.0],
        [1.0, 1.0],
        [1.0, 2.5],
        [0.0, 2.5],
    ]);
    for (name, tool, points, swept_area) in [
        (
            "a block off its frame along a spline",
            block,
            [[0.0, 0.0], [10.0, 0.0], [20.0, 20.0], [30.0, 20.0]],
            54.601_546,
        ),
        (
            "an L along a hairpin",
            ell,
            [[0.0, 0.0], [14.0, 0.0], [14.0, 5.0], [0.0, 5.0]],
            60.637_167,
        ),
    ] {
        let path = Curve::Nurbs {
            degree: 3,
            points: points.iter().map(|p| [p[0], p[1], 0.0, 1.0]).collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let swept = swept_volume_framed(&tool, &path, [0.0, 0.0, 1.0])
            .unwrap()
            .body;
        let v = swept.volume(1e-10).unwrap();
        assert!((v / (3.0 * swept_area) - 1.0).abs() <= 1e-6, "{name}: {v}");
        swept.check_solid().unwrap();
    }
}

/// A path with a corner, with a cusp or climbing out of the plane is refused as that.
#[test]
fn a_path_no_frame_follows_is_refused_with_the_reason() {
    let key = make_box([-1.5, -0.8, -1.5], [3.0, 1.6, 4.0]).unwrap();
    let line = [0.0, 0.0, 0.5, 1.0, 1.0];
    let cubic = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    for (degree, knots, points, why) in [
        (
            1,
            line.to_vec(),
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
            "corner",
        ),
        (
            3,
            cubic.to_vec(),
            vec![
                [0.0; 3],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
                [10.0, 0.0, 0.0],
            ],
            "cusp",
        ),
        (
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![[0.0; 3], [10.0, 0.0, 5.0]],
            "leaves the plane",
        ),
    ] {
        let path = Curve::Nurbs {
            degree,
            points: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
            knots,
        };
        let r = swept_volume_framed(&key, &path, [0.0, 0.0, 1.0]);
        assert!(
            matches!(&r, Err(Error::Unsupported(e)) if e.contains(why)),
            "{why}: {:?}",
            r.err()
        );
    }
}

/// swept/key-carried-along-a-spline: a block, the box (−6, −6, −8) to (36, 26, 0), less what a
/// key (the box (−1.5, −0.8, −1.5) to (1.5, 0.8, 2.5), drawn in the frame where the curve
/// starts) fills as a frame carries it along the cubic Bézier (0, 0, 0), (10, 0, 0), (20, 20, 0),
/// (30, 20, 0): its x axis the curve's tangent, its z axis up. The key turns about z as the
/// curve turns, so it moves in the plane of its section: its section's region extruded. The
/// bench's value is two kernels' agreement.
#[test]
fn a_key_carried_along_a_spline() {
    let block = make_box([-6.0, -6.0, -8.0], [42.0, 32.0, 8.0]).unwrap();
    let key = make_box([-1.5, -0.8, -1.5], [3.0, 1.6, 4.0]).unwrap();
    let path = Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
            [20.0, 20.0, 0.0, 1.0],
            [30.0, 20.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let swept = swept_volume_framed(&key, &path, [0.0, 0.0, 1.0])
        .unwrap()
        .body;
    matches(
        "key carried along a spline",
        &cut(block, swept),
        10_652.879_989_1,
        3_996.725_031_465,
    );
}

/// swept/rack-cut-tooth-space: a rack tooth (the trapezoid with corners (18, ±0.842856) and
/// (24, ±3.026666) in (x, z), from y = −2 to 8) rolled round a blank (radius 22 about the y
/// axis, y from 0 to 6) on its pitch circle of radius 20, from 60° on one side to 60° on the
/// other. Seen from the blank the rack turns about y by −ψ and slides by −20ψ along its pitch
/// line; started at ψ = −60°, that is a slide along the pitch line turned 60° about y, then the
/// turn. The bench's value is two kernels' agreement.
#[test]
fn a_rack_cut_tooth_space() {
    let blank = make_cylinder([0.0; 3], 22.0, 6.0).unwrap();
    // z onto y: a quarter turn about x the other way
    blank
        .transform(&affine::rotation([0.0; 3], [1.0, 0.0, 0.0], -FRAC_PI_2).unwrap())
        .unwrap();
    let section = polygon(&[
        [18.0, -2.0, -0.842_856],
        [24.0, -2.0, -3.026_666],
        [24.0, -2.0, 3.026_666],
        [18.0, -2.0, 0.842_856],
    ]);
    let tooth = extrude(
        &section,
        [0.0, 1.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let span = 2.0 * PI / 3.0;
    tooth
        .transform(&affine::translation([0.0, 0.0, 20.0 * PI / 3.0]).unwrap())
        .unwrap();
    tooth
        .transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], PI / 3.0).unwrap())
        .unwrap();
    let half_root3 = det::sqrt(3.0) / 2.0;
    let moves = Moves {
        steps: vec![
            Motion::Slide {
                by: [-20.0 * span * half_root3, 0.0, -20.0 * span * 0.5],
            },
            Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 1.0, 0.0],
                angle: -span,
            },
        ],
    };
    let swept = swept_volume_moved(&tooth, &moves).unwrap().body;
    matches(
        "rack-cut tooth space",
        &cut(blank, swept),
        9_042.502_788_955,
        3_872.683_532_26,
    );
}

/// The ball turned while slid, its turn's axis given at length 2: the same canal as the unit
/// axis's, to the bit.
#[test]
fn a_ball_turned_about_an_axis_of_any_length_sweeps_the_unit_axis_s_canal() {
    let ball = make_sphere([5.0, 0.0, 0.0], 1.0).unwrap();
    let rolling = |axis: [f64; 3]| Moves {
        steps: vec![
            Motion::Turn {
                point: [0.0; 3],
                axis,
                angle: PI,
            },
            Motion::Slide {
                by: [25.0, 0.0, 0.0],
            },
        ],
    };
    let long = swept_volume_moved(&ball, &rolling([0.0, 0.0, 2.0]))
        .unwrap()
        .body;
    let unit = swept_volume_moved(&ball, &rolling([0.0, 0.0, 1.0]))
        .unwrap()
        .body;
    let (vl, vu) = (long.volume(1e-10).unwrap(), unit.volume(1e-10).unwrap());
    let (al, au) = (long.area(1e-10).unwrap(), unit.area(1e-10).unwrap());
    assert!(vl == vu && al == au, "{vl} {vu} {al} {au}");
}

/// The bar brep-bench calls creased: corners `a u + b v + h n` for `h` in {-4, 0, 4}, `a` from
/// `10 + |h| tan 2°` to `13 - |h| tan 2°`, `|b| <= 2 - |h| tan 2°`, with `u = x`,
/// `v = (0, cos 20°, -sin 20°)`, `n = (0, sin 20°, cos 20°)`: a loft at degree 1 through its
/// three rectangles, whose edges are degree-1 splines. Returns the bar, its corners and `n`.
fn creased_bar() -> (Body, Vec<[f64; 3]>, [f64; 3]) {
    let t = TAN_2;
    let (c, s) = (COS_20, SIN_20);
    let (v, n) = ([0.0, c, -s], [0.0, s, c]);
    let at = |a: f64, b: f64, h: f64| [a, b * v[1] + h * n[1], b * v[2] + h * n[2]];
    let mut corners = Vec::new();
    let sections: Vec<Vec<Curve>> = [-4.0, 0.0, 4.0]
        .iter()
        .map(|&h: &f64| {
            let k = h.abs() * t;
            let (a0, a1, b0) = (10.0 + k, 13.0 - k, 2.0 - k);
            let p = [at(a0, -b0, h), at(a1, -b0, h), at(a1, b0, h), at(a0, b0, h)];
            corners.extend(p);
            polygon(&p)
        })
        .collect();
    let bar = solidcore_ops::sweep::loft(&sections, 1, true).unwrap();
    (bar, corners, n)
}

/// The area of the convex hull of `points` (Andrew's monotone chain, then the shoelace).
fn hull_area(points: &[[f64; 2]]) -> f64 {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut hull: Vec<[f64; 2]> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let ordered: Vec<[f64; 2]> = if pass == 0 {
            p.clone()
        } else {
            p.iter().rev().copied().collect()
        };
        for q in ordered {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0
            {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    let m = hull.len();
    (0..m)
        .map(|i| {
            let (a, b) = (hull[i], hull[(i + 1) % m]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        .abs()
        / 2.0
}

/// The creased bar slid is convex, so its swept volume is one shell: the bar and the prism of
/// its shadow, `V + d A`, `A` the area the bar's projection along the slide covers. The bar's
/// volume is the prismatoid's on each half, `4/6 (A(0) + 4 A(2) + A(4))` with
/// `A(h) = (3 - 2 h tan 2°)(4 - 2 h tan 2°)`. Slid 3 along `n` the shadow is the middle rectangle,
/// 3 by 4; slid (0, 0, 3) it is the hull of the corners seen from above. The bar's edges are
/// degree-1 splines, which the convexity test took for curves: it is certified convex now, its
/// envelope one shell (found by SCX's truth catalogue).
#[test]
fn a_lofted_creased_bar_slid_is_its_envelope() {
    let (bar, corners, n) = creased_bar();
    let t = TAN_2;
    let section = |h: f64| (3.0 - 2.0 * h * t) * (4.0 - 2.0 * h * t);
    let volume = 2.0 * 4.0 / 6.0 * (section(0.0) + 4.0 * section(2.0) + section(4.0));
    let from_above: Vec<[f64; 2]> = corners.iter().map(|p| [p[0], p[1]]).collect();
    // (`n` is a unit vector, so both slides are 3 long)
    for (by, d, shadow) in [
        (n.map(|x| 3.0 * x), 3.0, 12.0),
        ([0.0, 0.0, 3.0], 3.0, hull_area(&from_above)),
    ] {
        let truth = volume + d * shadow;
        let swept = swept_volume(&bar, &Motion::Slide { by }).unwrap();
        let v = swept.volume(1e-9).unwrap();
        assert!(
            (v - truth).abs() <= 1e-8 * truth,
            "slid {by:?}: {v} against {truth}"
        );
        assert_eq!(
            swept.to_record().unwrap().0.shells.len(),
            1,
            "slid {by:?}: one shell"
        );
        assert!(
            swept
                .check(solidcore_ops::CheckLevel::All)
                .unwrap()
                .is_valid(),
            "slid {by:?}"
        );
    }
}

/// A box slid aslant under moves sweeps the hull of its two places: its volume `abc + |dx| bc +
/// |dy| ac + |dz| ab`, its area the box's and the six silhouette edges' parallelograms.
#[test]
fn a_box_slid_aslant_under_moves_is_the_hull_of_its_ends() {
    let (a, b, c) = (1.0, 2.0, 3.0);
    let d = [0.7, 0.4, 0.25];
    let bx = make_box([0.0; 3], [a, b, c]).unwrap();
    let moves = Moves {
        steps: vec![Motion::Slide { by: d }],
    };
    let swept = swept_volume_moved(&bx, &moves).unwrap().body;
    let volume = a * b * c + d[0] * b * c + d[1] * a * c + d[2] * a * b;
    let area = 2.0 * (a * b + b * c + c * a)
        + 2.0
            * (a * det::sqrt(d[1] * d[1] + d[2] * d[2])
                + b * det::sqrt(d[0] * d[0] + d[2] * d[2])
                + c * det::sqrt(d[0] * d[0] + d[1] * d[1]));
    matches("box slid aslant under moves", &swept, volume, area);
}

/// A box turned about a skew axis by one turn under moves: the general sweep against the
/// exact envelope of [`swept_volume`] for that turn.
#[test]
fn a_box_turned_about_a_skew_axis_under_moves_matches_the_turn() {
    let bx = make_box([1.0, -0.5, 0.2], [1.8, 0.7, 1.1]).unwrap();
    let turn = Motion::Turn {
        point: [0.0, 0.3, -0.4],
        axis: [0.3, -0.2, 1.0],
        angle: degrees(40.0),
    };
    let exact = swept_volume(&bx, &turn).unwrap();
    let (v, a) = (exact.volume(1e-10).unwrap(), exact.area(1e-10).unwrap());
    let moves = Moves { steps: vec![turn] };
    let swept = swept_volume_moved(&bx, &moves).unwrap().body;
    matches("box turned about a skew axis under moves", &swept, v, a);
}

/// A box screwed about an axis along its sides, alone under moves: its
/// characteristics end at its corners, which the general envelope does not take, so it is swept
/// as that screw.
#[test]
fn a_box_screwed_alone_under_moves_is_swept_as_the_screw() {
    let bx = make_box([1.0, -0.5, 0.2], [1.8, 0.7, 1.1]).unwrap();
    let screw = Motion::Screw {
        point: [0.0, 0.3, -0.4],
        axis: [0.0, 0.0, 1.0],
        angle: degrees(60.0),
        rise: 0.8,
    };
    let exact = swept_volume(&bx, &screw).unwrap();
    let (v, a) = (exact.volume(1e-10).unwrap(), exact.area(1e-10).unwrap());
    let moves = Moves { steps: vec![screw] };
    let swept = swept_volume_moved(&bx, &moves).unwrap().body;
    matches("box screwed under moves", &swept, v, a);
}

/// brep-bench swept/tumbling-cube: a cube turned by t/4 about the vertical line through
/// (2, 0, 0) and seen from a frame turned by t about the line through (0, 0.5, 0.5) along x,
/// t from −75° to 75°. No closed form; next.BREP and cadrs agree on it to 1.4e-9.
#[test]
fn a_tumbling_cube_matches_the_bench() {
    let cube = make_box([2.4, -0.6, 1.4], [1.2, 1.2, 1.2]).unwrap();
    let b_point = [0.0, 0.5, 0.5];
    let x = [1.0, 0.0, 0.0];
    let z = [0.0, 0.0, 1.0];
    // its place at s in [0, 1] (t = −75° + 150° s) is R_B(75° − 150° s) R_A(−18.75° + 37.5° s):
    // that is R_B(−150° s) R_A'(37.5° s) after R_B(75°) R_A(−18.75°), A' the line A turned by
    // 75° about B
    cube.transform(&affine::rotation([2.0, 0.0, 0.0], z, degrees(-18.75)).unwrap())
        .unwrap();
    cube.transform(&affine::rotation(b_point, x, degrees(75.0)).unwrap())
        .unwrap();
    // cos 75° and sin 75°
    let (r6, r2) = (det::sqrt(6.0), det::sqrt(2.0));
    let (c, s) = ((r6 - r2) / 4.0, (r6 + r2) / 4.0);
    let (y0, z0) = (0.0 - b_point[1], 0.0 - b_point[2]);
    let a_point = [
        2.0,
        b_point[1] + y0 * c - z0 * s,
        b_point[2] + y0 * s + z0 * c,
    ];
    let a_axis = [0.0, -s, c];
    let moves = Moves {
        steps: vec![
            Motion::Turn {
                point: a_point,
                axis: a_axis,
                angle: degrees(37.5),
            },
            Motion::Turn {
                point: b_point,
                axis: x,
                angle: degrees(-150.0),
            },
        ],
    };
    let swept = swept_volume_moved(&cube, &moves).unwrap().body;
    matches(
        "tumbling cube",
        &swept,
        11.099_319_388_249_999,
        35.165_280_050_899_995,
    );
}

/// A slid box comes back with its twelve planes however the slide is given: as a slide, as one
/// step of [`Moves`], or as two slides done together ([`a_box_slid_aslant`]'s volume and area).
/// A drum turned as one step keeps its cylinders and tori.
#[test]
fn moves_that_are_one_motion_keep_its_exact_surfaces() {
    let slide = |by: [f64; 3]| Motion::Slide { by };
    let b = make_box([0.0; 3], [10.0, 6.0, 4.0]).unwrap();
    for steps in [
        vec![slide([8.0, 5.0, 3.0])],
        vec![slide([8.0, 0.0, 1.0]), slide([0.0, 5.0, 2.0])],
    ] {
        let swept = swept_volume_moved(&b, &Moves { steps }).unwrap().body;
        matches("box moved aslant", &swept, 812.0, 542.618_931_897_169_2);
        let (record, _) = swept.to_record().unwrap();
        assert_eq!(record.faces.len(), 12);
        for face in &record.faces {
            assert!(
                matches!(
                    face.surface,
                    solidcore_record::brep::Surface::Plane { .. }
                        | solidcore_record::brep::Surface::PlaneThrough { .. }
                ),
                "{:?}",
                face.surface
            );
        }
    }
    let turn = Motion::Turn {
        point: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: 1.0,
    };
    let drum = make_cylinder([10.0, 0.0, 0.0], 1.0, 2.0).unwrap();
    let kinds = |body: &Body| -> Vec<_> {
        let (record, _) = body.to_record().unwrap();
        let mut kinds: Vec<String> = record
            .faces
            .iter()
            .map(|f| format!("{:?}", f.surface).chars().take(5).collect())
            .collect();
        kinds.sort();
        kinds
    };
    let exact = swept_volume(&drum, &turn).unwrap();
    let moved = swept_volume_moved(&drum, &Moves { steps: vec![turn] })
        .unwrap()
        .body;
    assert_eq!(kinds(&moved), kinds(&exact));
}

/// A box holding a screw's axis off its centre, screwed about it. Where a face of the box stands
/// abreast of the axis, the wall its level line sweeps starts tangent to that face, and the curve
/// where the two meet runs along the box's edge, then turns off it at the touching point: it was
/// not split there, its end bent over the first 1e-5 mm, and the union was refused. The volumes are the integral over the height and the radius
/// of the arcs of the turned rectangle.
#[test]
fn a_box_screwed_about_an_axis_off_its_centre_is_built() {
    let turned = |x: f64, y: f64, degrees: f64, pitch: f64| {
        let tool = make_box([x, y, 0.0], [10.0, 6.0, 4.0]).unwrap();
        let motion = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: degrees * PI / 180.0,
            rise: pitch * degrees / 360.0,
        };
        swept_volume(&tool, &motion).map(|b| (b.volume(1e-9).unwrap(), b.check_solid()))
    };
    let mut wrong = Vec::new();
    for (x, y, degrees, pitch, expected) in [
        (-1.0, -1.5, 30.0, 20.0, 447.855_53),
        (-1.0, -1.5, 90.0, 20.0, 860.377_26),
        (-1.0, -1.5, 200.0, 20.0, 1_616.303_75),
        (-1.0, -1.5, 90.0, 4.0, 617.927_24),
        (1.0, -1.5, 90.0, 20.0, 982.310_40),
        (-5.0, -3.0, 90.0, 20.0, 734.834_60),
    ] {
        let made = turned(x, y, degrees, pitch);
        println!("{x} {y} {degrees} {pitch}: {made:?}, expected {expected}");
        if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-3) {
            wrong.push((x, y, degrees, pitch));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A ball turned about an axis that passes through it beside its centre: a stretch of the torus
/// about the axis closed by the ball where it starts and where it ends, which meet between the
/// two points where the axis leaves them. A ball centred on the axis sweeps itself.
///
/// The volume and area of a ball of radius `r`, `d` off the axis, turned by `θ`: with
/// `h² = r² - d²`, the part beyond the axis of a disc of radius `R` whose centre is `c` from it,
/// `R² - c² = h²`, has area `S = πR²/2 + ch + R² asin(c/R)` and first moment about the axis
/// `M = 2h³/3 + cS`. Between the start and the end each half-plane from the axis meets the swept
/// volume in the disc `c = d`; beyond them, up to the half-plane midway round (`α = π - θ/2` each
/// side), in the nearer end's disc `c = d cos ψ`. So `V = θ M(d) + 2W`, `W = ∫₀^α M(d cos ψ) dψ`
/// (by Simpson's rule), and the area is the torus' `2θr(φd + r sin φ)`, `φ = π - acos(d/r)`,
/// with twice `(3W - d sin α S(d cos α)) / r` (the divergence theorem about the ball's centre).
/// That area is `dV/dr`, as it must be, and counts of 400 000 random points agree with the
/// volumes within two standard deviations.
#[test]
fn a_ball_turned_about_an_axis_through_it() {
    let mut wrong = Vec::new();
    for (r, d, turn, volume, area) in [
        (3.0, 1.0, 90.0, 156.651233015435, 141.796964326194),
        (3.0, 1.0, 180.0, 194.074203360740, 164.727406976282),
        (3.0, 1.0, 300.0, 219.248067444245, 178.034780946011),
        (3.0, 0.05, 40.0, 114.074745195680, 113.748807088225),
        (3.0, 2.9, 120.0, 284.823198141289, 227.456214853526),
        (3.0, 2.0, 5.0, 118.032088875144, 116.387089260290),
        (3.0, 2.0, 355.0, 363.210841446495, 257.752269234303),
    ] {
        let name = format!("radius {r}, {d} off the axis, {turn} degrees");
        // the axis through (1, -2, 4) along (1, 2, 2)/3, the ball beside a point 1.5 along it
        let axis = [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];
        let out = [2.0 / 3.0, 1.0 / 3.0, -2.0 / 3.0];
        let point = [1.0, -2.0, 4.0];
        let centre = [0, 1, 2].map(|i| point[i] + 1.5 * axis[i] + d * out[i]);
        let ball = make_sphere(centre, r).unwrap();
        let motion = Motion::Turn {
            point,
            axis,
            angle: degrees(turn),
        };
        match swept_volume(&ball, &motion) {
            Err(e) => wrong.push(format!("{name}: {e}")),
            Ok(swept) => {
                if !swept
                    .check(solidcore_ops::CheckLevel::All)
                    .unwrap()
                    .is_valid()
                {
                    wrong.push(format!("{name}: not valid"));
                }
                let v = swept.volume(1e-10).unwrap();
                let a = swept.area(1e-10).unwrap();
                if (v - volume).abs() > 1e-6 * volume || (a - area).abs() > 1e-6 * area {
                    wrong.push(format!(
                        "{name}: volume {v} (closed form {volume}), area {a} (closed form {area})"
                    ));
                }
            }
        }
    }
    for off in [0.0, 1e-12] {
        let ball = make_sphere([off, 0.0, 2.0], 3.0).unwrap();
        matches(
            "ball centred on the axis",
            &turned(&ball, 0.0, 200.0),
            36.0 * PI,
            36.0 * PI,
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `body` is a valid solid of the volume `volume` and the area `area`, to 1e-6 of them.
fn is_solid(name: &str, body: solidcore_ops::Result<Body>, volume: f64, area: f64) {
    let body = body.unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(
        body.check(solidcore_ops::CheckLevel::All)
            .unwrap()
            .is_valid(),
        "{name}: not valid"
    );
    matches(name, &body, volume, area);
}

/// A turn or a screw about the z axis by `turn` degrees, rising `pitch` a whole turn.
fn about_z(turn: f64, pitch: f64) -> Motion {
    Motion::Screw {
        point: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        angle: degrees(turn),
        rise: pitch * turn / 360.0,
    }
}

/// A solid the motion carries onto itself sweeps itself: a torus turned about its own axis.
#[test]
fn a_solid_carried_onto_itself_sweeps_itself() {
    is_solid(
        "torus about its own axis",
        swept_volume(
            &make_torus([0.0; 3], 10.0, 3.0).unwrap(),
            &about_z(90.0, 0.0),
        ),
        180.0 * PI * PI,
        120.0 * PI * PI,
    );
}

/// A whole turn sweeps the solid of revolution of what the tool covers of each half-plane from
/// the axis. A ball clear of the axis: a torus. One the axis passes through, its centre 2 off:
/// the part of its section beyond the axis, turned once (first moment and arc as in
/// [`a_ball_turned_about_an_axis_through_it`]; `2πM = 1141.0391510584`, and the area
/// `4πr(φd + r sin φ)`, `φ = π - acos(2/5)`). A box from 10 to 28 and from -3 to 0 (4 high): a
/// ring of radii 10 and `√(28² + 3²)`. A drum of radius 1 about x = 10 (1 high): 9 to 11.
#[test]
fn a_whole_turn_closes_on_itself() {
    let ball = |x: f64| make_sphere([x, 0.0, 0.0], 5.0).unwrap();
    let outer = 793.0_f64;
    for turn in [360.0, 400.0] {
        is_solid(
            "ball",
            swept_volume(&ball(20.0), &about_z(turn, 0.0)),
            1000.0 * PI * PI,
            400.0 * PI * PI,
        );
    }
    is_solid(
        "ball on the axis",
        swept_volume(&ball(2.0), &about_z(360.0, 0.0)),
        1_141.039_151_058_400_6,
        537.036_542_794_997_8,
    );
    is_solid(
        "box",
        swept_volume(
            &make_box([10.0, -3.0, 0.0], [18.0, 3.0, 4.0]).unwrap(),
            &about_z(360.0, 0.0),
        ),
        4.0 * PI * (outer - 100.0),
        2.0 * PI * (outer - 100.0) + 8.0 * PI * (10.0 + 28.160_255_680_657_446),
    );
    is_solid(
        "drum",
        swept_volume(
            &make_cylinder([10.0, 0.0, 0.0], 1.0, 1.0).unwrap(),
            &about_z(360.0, 0.0),
        ),
        40.0 * PI,
        120.0 * PI,
    );
}

/// Lines and arcs taken one at a time: a corner, a bend tighter than the ball, and bodies no
/// curve carries yet but a slide does.
///
/// - A ball of radius 2 round a square corner between legs of 20: at height z its disc of
///   radius ρ sweeps `80ρ + (5π/4 - 1)ρ²`, so `160π + (5π/4 - 1) 32/3`; the area is its rate of
///   change with the ball's radius (every ball grown by ε moves the boundary out by ε):
///   `80πr + (5π/4 - 1) 4r²`.
/// - A ball of radius 2 round a half circle of radius 1.5: as
///   [`a_ball_turned_about_an_axis_through_it`]'s, 1.5 off the axis and turned by 180°.
/// - A box 4 by 3 by 2 along 20: a box 24 by 3 by 2.
/// - A drum of radius 1 and height 2 down a ramp of 10 falling 1: its own `2π`, its base's
///   `π` for the fall and its side's `2 · 2 · 10`.
#[test]
fn a_path_of_lines_and_arcs_is_taken_piece_by_piece() {
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let ball = make_sphere([0.0; 3], 2.0).unwrap();
    let corner = [
        line([0.0; 3], [20.0, 0.0, 0.0]),
        line([20.0, 0.0, 0.0], [20.0, 20.0, 0.0]),
    ];
    let k = 1.25 * PI - 1.0;
    is_solid(
        "corner",
        swept_volume_along_curve(&ball, &corner),
        160.0 * PI + k * 32.0 / 3.0,
        160.0 * PI + k * 16.0,
    );
    let tight = Curve::Arc {
        center: [0.0, 1.5, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [0.0, -1.0, 0.0],
        radius: 1.5,
        start: 0.0,
        end: PI,
    };
    is_solid(
        "bend tighter than the ball",
        swept_volume_along_curve(&ball, std::slice::from_ref(&tight)),
        91.864_281_298_224_61,
        106.200_449_700_355_16,
    );
    // the path is drawn from elsewhere: the ball's own points follow it from where they are
    let away = make_sphere([7.0, -3.0, 5.0], 2.0).unwrap();
    is_solid(
        "the same, drawn elsewhere",
        swept_volume_along_curve(&away, &[tight]),
        91.864_281_298_224_61,
        106.200_449_700_355_16,
    );
    is_solid(
        "box",
        swept_volume_along_curve(
            &make_box([0.0; 3], [4.0, 3.0, 2.0]).unwrap(),
            &[line([0.0; 3], [20.0, 0.0, 0.0])],
        ),
        144.0,
        252.0,
    );
    let ramped = swept_volume_along_curve(
        &make_cylinder([0.0; 3], 1.0, 2.0).unwrap(),
        &[line([0.0; 3], [10.0, 0.0, -1.0])],
    )
    .unwrap();
    let (volume, expected) = (ramped.volume(1e-10).unwrap(), 3.0 * PI + 40.0);
    assert!(
        (volume - expected).abs() <= 1e-6 * expected,
        "drum down a ramp: volume {volume} (closed form {expected})"
    );
}

/// A bar screwed so that its turns overlap, or through more than one turn, half a turn at a
/// time: 4 to 6 from the axis, 1 wide and 1 high. The volumes are a midpoint integral over the
/// radius and the angle (1000 by 6000) of the length covered along the axis: the union, over the
/// times the bar's section holds the point, of the bar's height at that time. Its own steps
/// agree to 1e-5.
#[test]
fn a_bar_screwed_through_its_own_track() {
    let bar = make_box([4.0, -0.5, 0.0], [2.0, 1.0, 1.0]).unwrap();
    for (turn, pitch, volume) in [
        (360.0, 0.8, 66.787_55),
        (1800.0, 0.8, 270.362_76),
        (720.0, 3.0, 141.331_04),
    ] {
        let swept = swept_volume(&bar, &about_z(turn, pitch))
            .unwrap_or_else(|e| panic!("{turn} at {pitch}: {e}"));
        assert!(
            swept
                .check(solidcore_ops::CheckLevel::All)
                .unwrap()
                .is_valid(),
            "{turn} at {pitch}: not valid"
        );
        let v = swept.volume(1e-10).unwrap();
        assert!(
            (v - volume).abs() <= 1e-5 * volume,
            "{turn} at {pitch}: volume {v} (integral {volume})"
        );
    }
}

/// A torus has a bore though it is one face, and a point inside that face can lie on its outer
/// half: its section swept along would fill the hole's track only by half. Carried `L` along a
/// line in its own plane, `L` no less than the ring's diameter `2R`, it leaves nothing of the hole:
/// at height z it fills the stadium of the disc of radius `R + w`, `w = √(r² - z²)`, so
/// `V = 4RrL + πr²L + π(2R²r + πRr² + 4r³/3)`, and the area is `dV/dr`, as the ball's above.
#[test]
fn a_torus_carried_along_a_line_leaves_no_bore_uncut() {
    for (big, r, length) in [(1.862, 0.514, 3.84), (3.0, 1.0, 9.0)] {
        let ring = make_torus([0.0; 3], big, r).unwrap();
        let path = Curve::Line {
            start: [0.0; 3],
            end: [length, 0.0, 0.0],
        };
        is_solid(
            &format!("torus {big} / {r} along {length}"),
            swept_volume_along_curve(&ring, &[path]),
            4.0 * big * r * length
                + PI * r * r * length
                + PI * (2.0 * big * big * r + PI * big * r * r + 4.0 / 3.0 * r * r * r),
            4.0 * big * length
                + 2.0 * PI * r * length
                + PI * (2.0 * big * big + 2.0 * PI * big * r + 4.0 * r * r),
        );
    }
}

/// A stream of numbers fixed by its seed.
struct Seeded(u64);

impl Seeded {
    fn within(&mut self, low: f64, high: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let unit = f64::from(u32::try_from(self.0 >> 32).unwrap()) / f64::from(u32::MAX);
        low + (high - low) * unit
    }

    fn below(&mut self, n: u32) -> u32 {
        self.within(0.0, 1.0);
        u32::try_from(self.0 >> 40).unwrap() % n
    }
}

/// A tool beside the z axis, given so that its distance to a point needs no kernel.
#[derive(Clone, Copy, Debug)]
enum Tool {
    Ball {
        centre: [f64; 3],
        radius: f64,
    },
    Block {
        corner: [f64; 3],
        size: [f64; 3],
    },
    /// Upright.
    Drum {
        base: [f64; 3],
        radius: f64,
        height: f64,
    },
}

impl Tool {
    fn body(self) -> Body {
        match self {
            Tool::Ball { centre, radius } => make_sphere(centre, radius),
            Tool::Block { corner, size } => make_box(corner, size),
            Tool::Drum {
                base,
                radius,
                height,
            } => make_cylinder(base, radius, height),
        }
        .unwrap()
    }

    /// The box that holds it: its middle and half its size.
    fn hold(self) -> ([f64; 3], [f64; 3]) {
        match self {
            Tool::Ball { centre, radius } => (centre, [radius; 3]),
            Tool::Block { corner, size } => (
                [0, 1, 2].map(|i| corner[i] + size[i] / 2.0),
                size.map(|s| s / 2.0),
            ),
            Tool::Drum {
                base: [x, y, z],
                radius,
                height,
            } => ([x, y, z + height / 2.0], [radius, radius, height / 2.0]),
        }
    }

    /// How far `p` is from its boundary, negative inside: no more than one a unit of length
    /// apart at two points a unit of length apart.
    fn distance(self, p: [f64; 3]) -> f64 {
        let (m, h) = self.hold();
        let q = [0, 1, 2].map(|i| p[i] - m[i]);
        let beyond = |over: &[f64]| {
            let out: f64 = over.iter().map(|o| o.max(0.0) * o.max(0.0)).sum();
            det::sqrt(out)
                + over
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max)
                    .min(0.0)
        };
        match self {
            Tool::Ball { radius, .. } => {
                det::sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2]) - radius
            }
            Tool::Block { .. } => beyond(&[0, 1, 2].map(|i| q[i].abs() - h[i])),
            Tool::Drum { radius, .. } => beyond(&[
                det::sqrt(q[0] * q[0] + q[1] * q[1]) - radius,
                q[2].abs() - h[2],
            ]),
        }
    }
}

/// One piece of a tool's motion, over a time from 0 to 1.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Turned about the z axis, rising.
    Screw { angle: f64, rise: f64 },
    /// Slid from `from` by `by`, both from where the tool starts.
    Line { from: [f64; 3], by: [f64; 3] },
    /// Slid, never turned, round a level arc about `centre` starting at `reach` from it.
    Arc {
        centre: [f64; 3],
        reach: [f64; 2],
        angle: f64,
    },
}

impl Step {
    fn turned([x, y]: [f64; 2], angle: f64) -> [f64; 2] {
        let turn = affine::rotation([0.0; 3], [0.0, 0.0, 1.0], angle).unwrap();
        let [x, y, _] = affine::apply_point(&turn, [x, y, 0.0]);
        [x, y]
    }

    /// The point of the tool as it starts that is at `p` at the time `t`.
    fn back(self, p: [f64; 3], t: f64) -> [f64; 3] {
        match self {
            Step::Screw { angle, rise } => {
                let [x, y] = Self::turned([p[0], p[1]], -angle * t);
                [x, y, p[2] - rise * t]
            }
            Step::Line { from, by } => [0, 1, 2].map(|i| p[i] - from[i] - by[i] * t),
            Step::Arc {
                centre,
                reach,
                angle,
            } => {
                let [x, y] = Self::turned(reach, angle * t);
                [p[0] - centre[0] - x, p[1] - centre[1] - y, p[2] - centre[2]]
            }
        }
    }

    /// Where the point `p` of the tool as it starts is at the time `t`.
    fn on(self, p: [f64; 3], t: f64) -> [f64; 3] {
        match self {
            Step::Screw { angle, rise } => {
                let [x, y] = Self::turned([p[0], p[1]], angle * t);
                [x, y, p[2] + rise * t]
            }
            Step::Line { .. } | Step::Arc { .. } => {
                let o = self.back([0.0; 3], t);
                [0, 1, 2].map(|i| p[i] - o[i])
            }
        }
    }

    /// A bound on how fast [`Step::back`] moves `p`.
    fn speed(self, p: [f64; 3]) -> f64 {
        let length = |v: &[f64]| det::sqrt(v.iter().map(|x| x * x).sum());
        match self {
            Step::Screw { angle, rise } => length(&[angle.abs() * length(&p[..2]), rise]),
            Step::Line { by, .. } => length(&by),
            Step::Arc { reach, angle, .. } => angle.abs() * length(&reach),
        }
    }
}

/// Whether `tool` passes through `p`, by nothing but the motion: a time at which `p` is inside
/// it, or a bound over every span of time that it is not. The distance changes over a span by no
/// more than the way `p` goes, so a span whose middle is farther than half that way is clear.
/// `None` within 1e-3 of the boundary.
fn passes(tool: Tool, steps: &[Step], p: [f64; 3]) -> Option<bool> {
    let mut near = false;
    for step in steps {
        let speed = step.speed(p);
        let mut spans = vec![(0.0, 1.0)];
        while let Some((from, to)) = spans.pop() {
            let middle = (from + to) / 2.0;
            let away = tool.distance(step.back(p, middle));
            if away < -1e-3 {
                return Some(true);
            }
            let way = speed * (to - from) / 2.0;
            if away > way + 1e-3 {
                continue;
            }
            if way < 1e-3 {
                near = true;
                continue;
            }
            spans.extend([(from, middle), (middle, to)]);
        }
    }
    (!near).then_some(false)
}

/// The tool, the motion as the test follows it, and what the sweep is asked for: random, the
/// same for the same `case`.
fn random_sweep(case: u32) -> (Tool, Vec<Step>, Option<Vec<Curve>>) {
    let mut r =
        Seeded(0x9e37_79b9_7f4a_7c15 ^ (u64::from(case) + 1).wrapping_mul(0x1234_5678_9abc_def1));
    for _ in 0..8 {
        r.within(0.0, 1.0);
    }
    let along = case % 2 == 1;
    let kind = r.below(3);
    let tool = match kind {
        0 => Tool::Ball {
            centre: [r.within(0.0, 6.0), 0.0, 0.0],
            radius: r.within(1.0, 3.0),
        },
        1 => {
            let size = [r.within(0.5, 4.0), r.within(0.5, 4.0), r.within(0.5, 3.0)];
            Tool::Block {
                corner: [r.within(0.2, 5.0), r.within(-1.0, 1.0) * size[1], 0.0],
                size,
            }
        }
        _ => {
            let radius = r.within(0.5, 2.0);
            Tool::Drum {
                base: [r.within(0.0, 5.0), 0.0, 0.0],
                radius,
                height: r.within(0.5, 3.0),
            }
        }
    };
    if !along {
        // up to two turns, half of them flat, the rest rising less than the tool's height a turn
        // or more: the turns overlap, touch their own track, or stand clear
        let angle = if r.below(4) == 0 {
            TAU
        } else {
            degrees(r.within(20.0, 720.0))
        };
        let rise = if r.below(2) == 0 {
            0.0
        } else {
            r.within(-6.0, 6.0) * angle / TAU
        };
        return (tool, vec![Step::Screw { angle, rise }], None);
    }
    // legs and arcs that turn sharply between them, back along themselves too
    let (mut at, mut steps, mut path) = ([0.0; 3], Vec::new(), Vec::new());
    let level = kind != 0 || r.below(2) == 0;
    for _ in 0..2 + r.below(4) {
        if kind != 1 && level && r.below(2) == 0 {
            let radius = r.within(0.5, 6.0);
            let (start, angle) = (r.within(0.0, TAU), r.within(0.5, 6.0));
            let reach = Step::turned([radius, 0.0], start);
            let centre = [at[0] - reach[0], at[1] - reach[1], at[2]];
            path.push(Curve::Arc {
                center: centre,
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius,
                start,
                end: start + angle,
            });
            steps.push(Step::Arc {
                centre,
                reach,
                angle,
            });
            let [x, y] = Step::turned(reach, angle);
            at = [centre[0] + x, centre[1] + y, at[2]];
        } else {
            let by = match (steps.last(), r.below(4)) {
                (Some(Step::Line { by, .. }), 0) => by.map(|b| -b),
                _ => [
                    r.within(-9.0, 9.0),
                    r.within(-9.0, 9.0),
                    if level { 0.0 } else { r.within(-9.0, 9.0) },
                ],
            };
            let end = [0, 1, 2].map(|i| at[i] + by[i]);
            path.push(Curve::Line { start: at, end });
            steps.push(Step::Line { from: at, by });
            at = end;
        }
    }
    (tool, steps, Some(path))
}

/// The random sweep `case` checked against the tool's own motion: every point taken lies in the
/// body where the tool passes through it and outside where it does not ([`passes`]), and the
/// share of the points spread evenly over a box that the tool passes through, times the box,
/// is the body's volume within five standard deviations. `Ok(false)` where the sweep is refused
/// with a reason.
fn follows_the_tool(case: u32) -> Result<bool, String> {
    let (tool, steps, path) = random_sweep(case);
    let name = format!("{case}: {tool:?} {steps:?}");
    let body = tool.body();
    // askew in space: the kernel sees no axis of its own
    let askew = affine::rotation([1.0, -2.0, 0.5], [2.0, -1.0, 3.0], 1.1).unwrap();
    let swept = if let Some(path) = &path {
        swept_volume_along_curve(&body, path).and_then(|s| {
            s.transform(&askew)?;
            Ok(s)
        })
    } else {
        let Some(&Step::Screw { angle, rise }) = steps.first() else {
            return Err(format!("{name}: no motion"));
        };
        body.transform(&askew).unwrap();
        let point = affine::apply_point(&askew, [0.0; 3]);
        let above = affine::apply_point(&askew, [0.0, 0.0, 1.0]);
        swept_volume(
            &body,
            &Motion::Screw {
                point,
                axis: [0, 1, 2].map(|i| above[i] - point[i]),
                angle,
                rise,
            },
        )
    };
    let swept = match swept {
        Ok(swept) => swept,
        Err(Error::Unsupported(_)) => return Ok(false),
        // no reason in words: a status alone tells nobody what to change
        Err(e) => return Err(format!("{name}: {e}")),
    };
    if !swept
        .check(solidcore_ops::CheckLevel::All)
        .map_err(|e| format!("{name}: check {e}"))?
        .is_valid()
    {
        return Err(format!("{name}: not valid"));
    }
    let mut r = Seeded(u64::from(case) + 77);
    let (middle, half) = tool.hold();
    // a box round where the tool goes: the tool's box at many times, and its own size more
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let margin = 1.0 + 2.0 * half.iter().copied().fold(0.0, f64::max);
    for step in &steps {
        for i in 0..=200_u32 {
            let p = step.on(middle, f64::from(i) / 200.0);
            for k in 0..3 {
                low[k] = low[k].min(p[k] - margin);
                high[k] = high[k].max(p[k] + margin);
            }
        }
    }
    let spread = 4000;
    let mut points: Vec<[f64; 3]> = (0..spread)
        .map(|_| [0, 1, 2].map(|k| r.within(low[k], high[k])))
        .collect();
    for _ in 0..1000 {
        let step = steps[r.below(u32::try_from(steps.len()).unwrap()) as usize];
        let p = [0, 1, 2].map(|k| middle[k] + 1.3 * half[k] * r.within(-1.0, 1.0));
        points.push(step.on(p, r.within(0.0, 1.0)));
    }
    let placed: Vec<[f64; 3]> = points
        .iter()
        .map(|&p| affine::apply_point(&askew, p))
        .collect();
    let classes = swept
        .classify_points(&placed)
        .map_err(|e| format!("{name}: points {e}"))?;
    let (mut hits, mut wrong) = (0.0, Vec::new());
    for (i, (&p, class)) in points.iter().zip(classes).enumerate() {
        let through = passes(tool, &steps, p);
        if i < spread && through != Some(false) {
            hits += 1.0;
        }
        let expected = match through {
            Some(true) => PointClass::Inside,
            Some(false) => PointClass::Outside,
            None => continue,
        };
        if class.as_ref().ok() != Some(&expected) {
            wrong.push(format!("{p:?} {class:?}, by the motion {expected:?}"));
        }
    }
    if !wrong.is_empty() {
        let first: Vec<_> = wrong.iter().take(3).collect();
        return Err(format!("{name}: {} points wrong, {first:?}", wrong.len()));
    }
    let around: f64 = (0..3).map(|k| high[k] - low[k]).product();
    let share = hits / 4000.0;
    let counted = share * around;
    let deviation = around * det::sqrt(share * (1.0 - share) / 4000.0);
    let volume = swept
        .volume(1e-8)
        .map_err(|e| format!("{name}: volume {e}"))?;
    if (volume - counted).abs() > 5.0 * deviation {
        return Err(format!(
            "{name}: volume {volume}, counted {counted} ± {deviation}"
        ));
    }
    Ok(true)
}

/// Random balls, blocks and drums turned and screwed up to two turns about an axis near or
/// through them, and carried along random lines and arcs that cross and double back on
/// themselves: each solid holds exactly the points its tool passes through. Most build.
#[test]
fn a_random_sweep_holds_what_its_tool_passes_through() {
    const CASES: u32 = 40;
    let (mut built, mut wrong) = (0, Vec::new());
    for case in 0..CASES {
        match follows_the_tool(case) {
            Ok(true) => built += 1,
            Ok(false) => println!("refused {case}: {:?}", random_sweep(case)),
            Err(e) => wrong.push(e),
        }
    }
    println!("built {built} of {CASES}");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(4 * built >= 3 * CASES, "only {built} of {CASES} built");
}

/// A cylinder of radius 3 and length 8 lying across the z axis, its near end `from` it, turned
/// about it. The rims of its ends run along the turn at their top and bottom, where the walls
/// they sweep fold; those walls lie on spheres about the origin. The volumes are the integral
/// over the height and the radius of the angle the turned cylinder covers there.
#[test]
fn a_cylinder_lying_across_the_axis_is_turned() {
    let mut wrong = Vec::new();
    for (from, turned, expected) in [
        (10.0, 30.0, 590.995_923_6),
        (10.0, 90.0, 1_313.562_233_9),
        (10.0, 120.0, 1_674.845_389_1),
        (30.0, 120.0, 3_683.618_993_2),
        (10.0, 200.0, 2_638.267_136_2),
    ] {
        let tool = make_cylinder([0.0; 3], 3.0, 8.0).unwrap();
        tool.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], FRAC_PI_2).unwrap())
            .unwrap();
        tool.transform(&affine::translation([from, 0.0, 0.0]).unwrap())
            .unwrap();
        for up in [1.0, -1.0] {
            let motion = Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, up],
                angle: degrees(turned),
            };
            let made =
                swept_volume(&tool, &motion).map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
            println!("{from} {turned} {up}: {made:?}, expected {expected}");
            if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-6) {
                wrong.push((from, turned, up));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The same cylinder with its axis a rounding beside the turn's, as a tool placed by a computed
/// angle is: it sweeps what it sweeps on the axis.
#[test]
fn a_cylinder_lying_a_rounding_beside_the_axis_is_turned() {
    let mut wrong = Vec::new();
    for (turned, expected) in [
        (30.0, 590.995_923_6),
        (90.0, 1_313.562_233_9),
        (200.0, 2_638.267_136_2),
    ] {
        for beside in [1e-10, -1e-10, 1e-9, 5e-9] {
            let tool = make_cylinder([0.0; 3], 3.0, 8.0).unwrap();
            tool.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], FRAC_PI_2).unwrap())
                .unwrap();
            tool.transform(&affine::translation([10.0, beside, 0.0]).unwrap())
                .unwrap();
            for up in [1.0, -1.0] {
                let motion = Motion::Turn {
                    point: [0.0; 3],
                    axis: [0.0, 0.0, up],
                    angle: degrees(turned),
                };
                let made = swept_volume(&tool, &motion)
                    .map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
                println!("{turned} {beside} {up}: {made:?}, expected {expected}");
                // the far end moves out by no more than `beside`, over a wall of about 400 mm²
                if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-5) {
                    wrong.push((turned, beside, up));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A box 10 x 6 x 4 with an edge on the z axis, turned about it by `t`. Every radius up to the
/// far corner's, `r^2 = 10^2 + 6^2`, is covered over one arc, `t` longer than the box's own: the
/// volume is the box's and `t r^2 / 2` over the height.
#[test]
fn a_box_with_an_edge_on_the_axis_is_turned() {
    let mut wrong = Vec::new();
    for turned in [30.0, 90.0, 120.0, 180.0, 200.0, 270.0] {
        let tool = make_box([0.0; 3], [10.0, 6.0, 4.0]).unwrap();
        let expected = 4.0 * (60.0 + 0.5 * degrees(turned) * 136.0);
        for up in [1.0, -1.0] {
            let motion = Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, up],
                angle: degrees(turned),
            };
            let made =
                swept_volume(&tool, &motion).map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
            println!("{turned} {up}: {made:?}, expected {expected}");
            if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-6) {
                wrong.push((turned, up));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// What a box from `corner` of `size` passes through as it turns by `angle` about `axis`
/// through the origin. A ring about the axis lies in the box over a few arcs, each found from the
/// planes of the box's six faces, and the turn carries each arc on by `angle` or up to the next.
/// Counted at the middles of 500 by 500 rings.
#[allow(clippy::disallowed_methods)] // the volume to compare with, not ops computing it
fn box_turned(corner: [f64; 3], size: [f64; 3], axis: [f64; 3], angle: f64) -> f64 {
    const RINGS: usize = 500;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |a: [f64; 3]| a.map(|x| x / dot(a, a).sqrt());
    let axis = unit(axis);
    let aside = if axis[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit(cross(axis, aside));
    let w = cross(axis, u);
    let corners = (0..8_usize)
        .map(|i| std::array::from_fn(|k| corner[k] + if i >> k & 1 == 1 { size[k] } else { 0.0 }));
    let (mut low, mut high, mut far) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
    for p in corners {
        let z = dot(p, axis);
        (low, high) = (low.min(z), high.max(z));
        far = far.max((dot(p, p) - z * z).max(0.0).sqrt());
    }
    let (dz, dr) = ((high - low) / RINGS as f64, far / RINGS as f64);
    let mut volume = 0.0;
    for i in 0..RINGS {
        let z = low + (i as f64 + 0.5) * dz;
        for j in 0..RINGS {
            let r = (j as f64 + 0.5) * dr;
            // each face's plane keeps the part of the ring with cos(f - at) <= most
            let mut planes = Vec::with_capacity(6);
            for k in 0..3 {
                let (reach, at) = (r * (u[k] * u[k] + w[k] * w[k]).sqrt(), w[k].atan2(u[k]));
                planes.push((at, (corner[k] + size[k] - axis[k] * z) / reach));
                planes.push((at + PI, (axis[k] * z - corner[k]) / reach));
            }
            let inside = |f: f64| planes.iter().all(|&(at, most)| (f - at).cos() <= most);
            let mut ends: Vec<f64> = planes
                .iter()
                .filter(|(_, most)| most.abs() < 1.0)
                .flat_map(|&(at, most)| [at + most.acos(), at - most.acos()])
                .map(|f| f.rem_euclid(TAU))
                .collect();
            ends.sort_by(f64::total_cmp);
            let Some(&first) = ends.first() else {
                volume += if inside(0.0) { TAU * r } else { 0.0 };
                continue;
            };
            ends.push(first + TAU);
            // the arcs between the ends, in the box or out of it, begun with one that is in it
            let mut arcs: Vec<(f64, bool)> = ends
                .windows(2)
                .map(|e| (e[1] - e[0], inside(0.5 * (e[0] + e[1]))))
                .collect();
            let Some(start) = arcs.iter().position(|a| a.1) else {
                continue;
            };
            arcs.rotate_left(start);
            let (mut covered, mut gap) = (0.0, 0.0);
            for (length, within) in arcs {
                if within {
                    covered += length + angle.min(gap);
                    gap = 0.0;
                } else {
                    gap += length;
                }
            }
            volume += (covered + angle.min(gap)) * r;
        }
    }
    volume * dz * dr
}

/// Six boxes turned about a line through the origin (solidcraft#38867, the issue's own first).
/// A wall leaves the box or another wall there at so small an angle that the union of what the
/// faces sweep keeps a dent up to some thousandths of a millimetre deep, or fails: such a solid is
/// refused ([`a_torus_carried_along_a_line_leaves_no_bore_uncut`]'s lost half with it), and the
/// turn is taken back from its end, or in two halves, which joins other walls.
#[test]
fn boxes_turned_about_a_slanting_line_are_whole() {
    all_fixes();
    let mut wrong = Vec::new();
    // the rings against a closed form first
    let edge_on = box_turned([0.0; 3], [10.0, 6.0, 4.0], [0.0, 0.0, 1.0], FRAC_PI_2);
    let closed = 4.0 * (60.0 + 0.5 * FRAC_PI_2 * 136.0);
    assert!(
        (edge_on - closed).abs() < 1e-3 * closed,
        "{edge_on} {closed}"
    );
    for (corner, size, axis, turned) in [
        (
            [
                -12.764_540_758_587_18,
                -11.028_756_065_649_869,
                -1.442_886_110_716_813_2,
            ],
            [
                7.300_114_043_269_092,
                4.230_659_524_801_819,
                1.405_093_933_876_318_4,
            ],
            [
                -0.131_421_414_443_095_3,
                0.818_853_050_112_957_8,
                -0.021_558_355_305_555_97,
            ],
            90.0,
        ),
        (
            [
                -9.334_472_253_434_594,
                6.895_196_447_815_625,
                6.384_203_531_973_789,
            ],
            [
                3.851_427_276_897_622_3,
                2.005_724_537_134_195_6,
                6.166_088_097_616_097,
            ],
            [0.046_915_957_401_878_35, -0.050_331_023_026_461_8, 1.0],
            179.96,
        ),
        (
            [
                -14.093_994_760_898_847,
                -2.554_046_654_206_832_3,
                -0.297_155_969_600_302_3,
            ],
            [
                5.679_648_143_243_167,
                5.277_531_832_554_253,
                5.433_827_122_421_618,
            ],
            [
                -0.127_947_969_366_022_82,
                0.486_940_362_478_139_2,
                0.134_700_313_888_184_6,
            ],
            60.0,
        ),
        (
            [
                -9.211_189_676_014_296,
                6.971_410_633_083_444,
                3.978_032_201_959_589_3,
            ],
            [
                5.031_856_633_820_712,
                4.244_883_402_332_253,
                3.426_126_201_916_686,
            ],
            [1.0, 0.011_515_687_318_258_961, 0.011_163_889_705_517_738],
            90.0,
        ),
        (
            [
                -0.096_192_490_743_801_43,
                -12.612_125_447_736_803,
                0.299_340_199_170_780_25,
            ],
            [
                6.233_331_554_822_596,
                3.868_787_701_324_823,
                1.016_143_209_881_897_2,
            ],
            [0.067_731_285_961_286_73, -1.0, 0.019_141_121_528_576_832],
            150.0,
        ),
        (
            [
                9.747_713_257_299_264,
                9.934_676_886_866_374,
                -13.103_333_447_185_017,
            ],
            [
                5.943_610_035_152_534,
                7.193_481_896_348_399,
                7.999_377_846_468_095,
            ],
            [
                -0.993_027_530_701_971_1,
                0.460_704_474_278_549_3,
                -0.357_779_681_461_376_5,
            ],
            60.0,
        ),
    ] {
        let expected = box_turned(corner, size, axis, degrees(turned));
        let motion = Motion::Turn {
            point: [0.0; 3],
            axis,
            angle: degrees(turned),
        };
        let made = swept_volume(&make_box(corner, size).unwrap(), &motion)
            .map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
        println!("{corner:?}: {made:?}, expected {expected}");
        if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-3 * expected) {
            wrong.push((corner, made, expected));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two four-sided prisms with a side a hair off the axis, and off it by more than the tolerance:
/// that side sweeps a wall of its own, and is not taken for one on the axis.
///
/// The turn by `t` lengthens the arc of each circle about the axis in the section by `t`, from
/// the nearest corner at `q` to the farthest at `R`: the section's area and `t (R^2 - q^2) / 2`.
/// In the first, the foot of the axis on the side from (9.593, 0) is on that side, `d` = 8.985
/// away, and the turn closes the gap over it, up to the corner at `r` = 9.593: a circle's segment
/// more, `r^2 (f - sin f) / 2` for `f = 2 acos(d / r)`.
#[test]
fn a_prism_a_hair_off_the_axis_is_turned() {
    let mut wrong = Vec::new();
    for (section, height, turned, up, expected) in [
        (
            [[1e-4, 0.0], [9.593, 0.0], [6.294, 8.817], [1e-4, 4.323]],
            11.288,
            120.0,
            1.0,
            2_049.130_857_797,
        ),
        (
            [[2e-5, 0.0], [4.83, 0.0], [9.891, 4.75], [2e-5, 2.19]],
            8.656,
            102.841,
            -1.0,
            1_128.314_871_179,
        ),
    ] {
        let corners = section.map(|[x, y]| [x, y, 0.0]);
        let tool = extrude(
            &polygon(&corners),
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let motion = Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, up],
            angle: degrees(turned),
        };
        let made = swept_volume(&tool, &motion).map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
        println!("{turned}: {made:?}, expected {expected}");
        if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 1e-7) {
            wrong.push(turned);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A six-sided prism turned by 30 degrees about an axis that leans 1.5 degrees from its sides
/// (solidcraft issue 40583). The walls its faces sweep lie along the prism's own, and some of their
/// edges run beside another within 5.2e-6 for all their length: those are not split where they end
/// (tangency-labs/solidcraft#40935), which left strips that no union joined.
///
/// The volume is summed ring by ring about the axis: at each radius and height, the arcs inside
/// the prism's half spaces, each 30 degrees longer and joined where they meet. That sum, over 6000
/// radii by 1500 heights, is within 2e-6 of the volumes here.
#[test]
fn a_prism_turned_about_a_leaning_axis_joins_walls_that_run_together() {
    all_fixes();
    let section = [
        [20.1937, 3.3859, 0.0],
        [18.1937, 6.850_001_615, 0.0],
        [14.1937, 6.850_001_615, 0.0],
        [12.1937, 3.3859, 0.0],
        [14.1937, -0.078_201_615, 0.0],
        [18.1937, -0.078_201_615, 0.0],
    ];
    let mut wrong = Vec::new();
    for (height, expected) in [(6.0, 660.131), (7.0, 770.215), (9.3, 1023.82)] {
        let up = [0.0, 0.0, 1.0];
        let sides = polygon(&section);
        let tool = extrude(&sides, up, height, 0.0, DraftCorner::Curvature, true).unwrap();
        let motion = Motion::Turn {
            point: [0.0; 3],
            axis: [-0.025_891_317_378_547_867, 0.0, 0.999_664_763_650_496_6],
            angle: degrees(30.0),
        };
        let made = swept_volume(&tool, &motion).map(|b| (b.volume(1e-9).unwrap(), b.check_solid()));
        if !matches!(&made, Ok((v, Ok(()))) if (v - expected).abs() < 5e-3) {
            wrong.push(format!("{height}: {made:?}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The parts of the same cylinder's turn, apart ([`swept_parts`]): each a solid no larger than the
/// sweep, and every point the cylinder passes through is in one of them.
#[test]
#[allow(clippy::disallowed_methods)] // where the points go, not ops computing it
fn the_parts_of_a_cylinder_lying_across_the_axis_cover_its_turn() {
    for (from, turned, whole) in [
        (10.0, 30.0, 590.995_923_6),
        (10.0, 90.0, 1_313.562_233_9),
        (10.0, 120.0, 1_674.845_389_1),
        (30.0, 120.0, 3_683.618_993_2),
        (10.0, 200.0, 2_638.267_136_2),
    ] {
        for up in [1.0, -1.0] {
            let tool = make_cylinder([0.0; 3], 3.0, 8.0).unwrap();
            tool.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], FRAC_PI_2).unwrap())
                .unwrap();
            tool.transform(&affine::translation([from, 0.0, 0.0]).unwrap())
                .unwrap();
            let motion = Motion::Turn {
                point: [0.0; 3],
                axis: [0.0, 0.0, up],
                angle: degrees(turned),
            };
            let parts = swept_parts(&tool, &motion).unwrap();
            for part in &parts {
                part.check_solid().unwrap();
                let v = part.volume(1e-9).unwrap();
                assert!(
                    v > 0.0 && v < whole,
                    "{from} turned {turned} {up}: a part of {v}"
                );
            }
            // points inside the cylinder, its ends and round it, on the way
            let mut points = Vec::new();
            for step in 0..=8 {
                let at = up * degrees(turned) * f64::from(step) / 8.0;
                let (s, c) = (det::sin(at), det::cos(at));
                for x in [0.01, 2.3, 5.1, 7.99].map(|x| from + x) {
                    for (y, z) in [
                        (0.0, 0.0),
                        (0.0, 2.99),
                        (0.0, -2.99),
                        (2.99, 0.0),
                        (-2.99, 0.0),
                        (2.1, 2.1),
                        (-2.1, 2.1),
                    ] {
                        points.push([x * c - y * s, x * s + y * c, z]);
                    }
                }
            }
            let mut covered = vec![false; points.len()];
            for part in &parts {
                for (seen, class) in covered
                    .iter_mut()
                    .zip(part.classify_points(&points).unwrap())
                {
                    *seen |= class.unwrap() != PointClass::Outside;
                }
            }
            let missed: Vec<_> = points
                .iter()
                .zip(&covered)
                .filter(|(_, seen)| !**seen)
                .collect();
            assert!(
                missed.is_empty(),
                "{from} turned {turned} {up}: outside every part: {missed:?}"
            );
        }
    }
}

/// A torus carried along one line is a tool with a bore, though it is one face and a point inside
/// that face can lie on its outer half. Its volume is that of the points on each line along the
/// path: the torus's own stretch of it, the path's length `L` once, and of a gap (the hole's) no
/// more than `L`.
///
/// - In the torus's plane, `L` no less than `2R`: nothing of the hole is left, so each height z
///   fills the stadium of the disc of radius `R + w`, `w = √(r² - z²)`, and
///   `V = 4RrL + πr²L + π(2R²r + πRr² + 4r³/3)`; the area is `dV/dr` (the boundary moves out by
///   the change of r everywhere).
/// - In its plane, shorter: the stadium less the hole's disc met by itself moved by `L`, a lens of
///   `2ρ² acos(L/2ρ) - (L/2)√(4ρ² - L²)`, `ρ = R - w`; integrated over z (Gauss, 400 points; the
///   closed form above is met to 1e-13).
/// - Along its axis: the ring `4πRr` times `L`, and the torus `2π²Rr²`.
/// - Aslant: a midpoint sum over 1600 by 1600 lines along the path, which agrees with the one of
///   800 by 800 to 3e-5.
#[test]
fn a_torus_carried_along_a_line_keeps_its_holes_track() {
    let whole = |big: f64, r: f64, l: f64| {
        (
            4.0 * big * r * l
                + PI * r * r * l
                + PI * (2.0 * big * big * r + PI * big * r * r + 4.0 / 3.0 * r * r * r),
            4.0 * big * l
                + 2.0 * PI * r * l
                + PI * (2.0 * big * big + 2.0 * PI * big * r + 4.0 * r * r),
        )
    };
    let along = |big: f64, r: f64, by: [f64; 3]| {
        let ring = make_torus([0.0; 3], big, r).unwrap();
        // a path drawn away from the tool: only its direction and length count
        let start = [5.0, -2.0, 1.0];
        let end = [0, 1, 2].map(|i| start[i] + by[i]);
        let body = swept_volume_along_curve(&ring, &[Curve::Line { start, end }])
            .map_err(|e| format!("{e}"))?;
        let report = body.check(solidcore_ops::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "torus {big} / {r} by {by:?}: not valid");
        Ok::<_, String>(body)
    };
    for (big, r, by, l) in [
        (3.0, 1.0, [9.0, 0.0, 0.0], 9.0),
        (3.0, 1.0, [0.0, -9.0, 0.0], 9.0),
        (3.0, 1.0, [-5.4, 7.2, 0.0], 9.0),
        (1.862, 0.514, [3.84, 0.0, 0.0], 3.84),
    ] {
        let (volume, area) = whole(big, r, l);
        matches(
            &format!("torus {big} / {r} by {by:?}"),
            &along(big, r, by).unwrap(),
            volume,
            area,
        );
    }
    // the last five are refused by name today, and must be right if they build
    let (mut wrong, mut refused) = (Vec::new(), 0);
    for (big, r, by, volume, within) in [
        (3.0, 1.0, [2.5, 0.0, 0.0], 117.962_854_036_691_8, 1e-6),
        (3.0, 1.0, [-1.5, 2.0, 0.0], 117.962_854_036_691_8, 1e-6),
        (3.0, 1.0, [5.0, 0.0, 0.0], 165.925_114_690_665_9, 1e-6),
        (40.0, 15.0, [60.0, 0.0, 0.0], 439_048.525_831_718_9, 1e-6),
        (3.0, 1.0, [0.0, 0.0, 4.0], 48.0 * PI + 6.0 * PI * PI, 1e-6),
        (3.0, 1.0, [0.0, 0.0, -0.5], 6.0 * PI + 6.0 * PI * PI, 1e-6),
        (10.0, 1.0, [0.5, 0.0, 0.0], 237.389_825_574_840_1, 1e-6),
        (0.2, 0.05, [0.0, 0.3, 0.0], 0.032_143_766_879_548_44, 1e-6),
        (3.0, 1.0, [2.0, 0.0, 1.0], 122.421_9, 1e-4),
        (3.0, 1.0, [6.0, 0.0, 3.0], 248.664, 1e-4),
        (3.0, 1.0, [1.0, 0.0, 4.0], 212.348, 1e-4),
    ] {
        let v = match along(big, r, by) {
            Ok(body) => body.volume(1e-10).unwrap(),
            Err(e) if e.contains("bore") || e.contains("ramp") || e.contains("joined") => {
                refused += 1;
                continue;
            }
            Err(e) => {
                wrong.push(format!("{big} / {r} by {by:?}: {e}"));
                continue;
            }
        };
        if (v - volume).abs() > within * volume {
            wrong.push(format!("{big} / {r} by {by:?}: {v}, expected {volume}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(refused <= 5, "{refused} refused");
}

/// Every fix on, on this thread: how the app runs the kernel.
fn all_fixes() {
    solidcore_ops::session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
    )
    .unwrap();
}

/// A ring standing on its edge and moved a little in its own plane, made by revolving a circle or
/// by turning a flat one: the union of the ring with what its faces sweep is right or refused,
/// never short of the hole's track. At each height the ring covers the stadium of its outer disc
/// less the lens that disc's hole has in common with itself moved by `L`, as in
/// [`a_torus_carried_along_a_line_keeps_its_holes_track`]. Each ring is moved by each of its
/// lengths sideways, down and aslant. The moves are shared among the tests below, which run side by
/// side: together they take minutes. Returns how many were built.
#[allow(clippy::disallowed_methods)] // the volumes to compare with, not ops computing them
fn standing_rings_moved(ways: &[&str], rings: &[(f64, f64, &[f64])]) -> usize {
    let revolved = |big: f64, r: f64| {
        let circle = Curve::Arc {
            center: [0.0, big, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: 0.0,
            end: TAU,
        };
        revolve(&[circle], [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap()
    };
    let turned = |big: f64, r: f64| {
        let ring = make_torus([0.0; 3], big, r).unwrap();
        ring.transform(&affine::rotation([0.0; 3], [0.0, 1.0, 0.0], FRAC_PI_2).unwrap())
            .unwrap();
        ring
    };
    // the stadium of a slice's outer disc less the lens its hole keeps, over the height
    let expected = |big: f64, r: f64, l: f64| {
        let slice = |w: f64| {
            let (out, hole) = (big + r * w, big - r * w);
            let lens = 2.0 * hole * hole * det::acos(l / (2.0 * hole))
                - l / 2.0 * det::sqrt(4.0 * hole * hole - l * l);
            PI * out * out + 2.0 * out * l - lens
        };
        // over z = sin a, dz = cos a da, which is smooth to the ends (Simpson)
        let n = 2000;
        let step = PI / f64::from(n);
        (0..=n)
            .map(|k| {
                let c = det::sin(step * f64::from(k));
                let weight = f64::from(if k == 0 || k == n { 1 } else { 2 + 2 * (k % 2) });
                weight * slice(c) * c
            })
            .sum::<f64>()
            * r
            * step
            / 3.0
    };
    let known = expected(3.0, 1.0, 0.3);
    assert!((known - 66.4156).abs() < 1e-3, "{known}");
    // as the app runs the kernel
    all_fixes();
    let (mut built, mut wrong) = (0, Vec::new());
    for &(big, r, lengths) in rings {
        for &name in ways {
            let ring = match name {
                "revolved" => revolved(big, r),
                _ => turned(big, r),
            };
            for &l in lengths {
                let volume = expected(big, r, l);
                for by in [[0.0, l, 0.0], [0.0, 0.0, -l], [0.0, 0.6 * l, 0.8 * l]] {
                    let case = format!("{name} {big} / {r} by {by:?}");
                    match swept_volume(&ring, &Motion::Slide { by }) {
                        Ok(swept) => {
                            built += 1;
                            let v = swept.volume(1e-10);
                            if !matches!(v, Ok(v) if (v - volume).abs() <= 1e-6 * volume) {
                                wrong.push(format!("{case}: {v:?}, expected {volume}"));
                            }
                        }
                        Err(e) => println!("ring refused: {case}: {e}"),
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    built
}

const RING_MOVES: &[f64] = &[0.1, 0.2, 0.3, 0.5, 1.0, 2.5];

#[test]
fn a_standing_revolved_ring_moved_a_little_is_whole() {
    let built = standing_rings_moved(&["revolved"], &[(3.0, 1.0, RING_MOVES)]);
    assert_eq!(built, 18, "of 18 moves");
}

#[test]
fn a_standing_turned_ring_moved_a_little_is_whole() {
    let built = standing_rings_moved(&["turned"], &[(3.0, 1.0, RING_MOVES)]);
    assert_eq!(built, 18, "of 18 moves");
}

#[test]
fn standing_rings_of_other_sizes_moved_a_little_are_whole() {
    let rings: [(f64, f64, &[f64]); 2] = [(2.0, 0.419, &[0.4]), (3.0, 1.128, &[0.6])];
    let built = standing_rings_moved(&["revolved", "turned"], &rings);
    assert_eq!(built, 12, "of 12 moves");
}

/// Moves of about 1% of the ring: straight down, the union of what the halves sweep loses one of
/// them and is refused.
#[test]
fn standing_rings_moved_a_hundredth_are_whole() {
    let rings: [(f64, f64, &[f64]); 3] = [
        (3.0, 0.898, &[0.032]),
        (2.0, 0.865, &[0.0276]),
        (3.0, 1.172, &[0.0359]),
    ];
    let built = standing_rings_moved(&["revolved", "turned"], &rings);
    assert!(built >= 15, "{built} of 18 built");
}

/// A slide that only another way round builds: `swept_volume_direct` refuses it, so a search that
/// asks for many slides goes on to `swept_parts` at once, and builds what joins directly the same.
#[test]
fn a_slide_that_does_not_join_directly_is_refused_directly() {
    all_fixes();
    let circle = Curve::Arc {
        center: [0.0, 3.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: TAU,
    };
    let ring = revolve(&[circle], [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap();
    let little = Motion::Slide {
        by: [0.0, 0.3, 0.0],
    };
    // 66.4156: see `standing_rings_moved`
    let v = swept_volume(&ring, &little).unwrap().volume(1e-10).unwrap();
    assert!((v - 66.415_574_118).abs() < 1e-6 * v, "{v}");
    let refused = swept_volume_direct(&ring, &little);
    assert!(
        matches!(&refused, Err(Error::Unsupported(why)) if why.contains("could not be joined")),
        "{:?}",
        refused.err()
    );
    assert!(swept_parts(&ring, &little).unwrap().len() > 1);
    // 4RrL + πr²L + π(2R²r + πRr² + 4r³/3), longer than the ring is wide
    let far = Motion::Slide {
        by: [0.0, 9.0, 0.0],
    };
    let whole = 108.0 + 9.0 * PI + PI * (18.0 + 3.0 * PI + 4.0 / 3.0);
    let v = swept_volume_direct(&ring, &far)
        .unwrap()
        .volume(1e-10)
        .unwrap();
    assert!((v - whole).abs() < 1e-6 * whole, "{v}");
}

/// Flat rings slid in their plane, within 2 degrees of where their surface starts and ends: a
/// union with a prism for each face refuses all but the third. In the last, of radii 9.382 and
/// 3.475, the curves where the faces' prisms meet do not close, and the other ways round are
/// tried for that too. The volumes are the integral of
/// [`a_standing_ring_moved_a_little_is_whole`], 2 (outer radius) times the slide more than the
/// ring's outer disc at each height less the lens its hole keeps (none once the slide is longer
/// than the hole is wide), the same to 1e-12 at 2000 and 200 000 steps.
///
/// The third, of radii R = 13.4 and r = 2.672, the direct way builds too. Its slide D = 54.554 is
/// longer than the hole is wide (2R at most), so at the height z, with c = √(r² - z²), the slice
/// is the outer disc carried along, π(R + c)² + 2(R + c)D. Over z from -r to r, c adds up to
/// πr²/2 and c² to 4r³/3, so the volume is π(2R²r + πRr² + 4r³/3) + D(4Rr + πr²) = 13 075.5206.
#[test]
fn a_ring_slid_almost_along_its_seam() {
    all_fixes();
    for (big, r, by, volume) in [
        (
            1.486,
            0.423,
            [
                0.028_884_422_891_916_277 * 0.2565,
                -0.999_582_758_011_662_1 * 0.2565,
                0.0,
            ],
            6.537_231_009_262,
        ),
        (
            14.478,
            3.954,
            [-0.006_826 * 5.725, -0.999_977 * 5.725, 0.0],
            7_078.808_495_260_6,
        ),
        (
            13.4,
            2.672,
            [
                -0.015_934_271_847_282_07 * 54.554,
                0.999_873_041_431_109_3 * 54.554,
                0.0,
            ],
            13_075.520_623_960_5,
        ),
        (
            9.382,
            3.475,
            [
                -0.014_288_471_277_190_335 * 10.5462,
                -0.999_897_914_583_564_4 * 10.5462,
                0.0,
            ],
            4_869.198_395_792,
        ),
    ] {
        let ring = make_torus([0.0; 3], big, r).unwrap();
        let slide = Motion::Slide { by };
        let holds = |body: &Body| {
            body.check_solid().unwrap();
            let v = body.volume(1e-10).unwrap();
            assert!(
                (v - volume).abs() < 1e-6 * volume,
                "{big} / {r} by {by:?}: {v}, expected {volume}"
            );
        };
        holds(&swept_volume(&ring, &slide).unwrap());
        let direct = swept_volume_direct(&ring, &slide);
        if big == 13.4 {
            holds(&direct.unwrap());
        } else {
            // a search that asks for many slides does not wait for it
            assert!(direct.is_err(), "{big} / {r}");
        }
    }
}

/// Convex tools carried along one line, level and aslant: the tool's own volume and its
/// silhouette along the path times the path's length.
///
/// - A drum of radius 1 and height 2: `2π`; across, `2 · 2` a unit; for each unit of fall, `π`.
/// - A cone of radius 2 and height 3 on its base: `4π`; across, the triangle `6`; straight down, `4π`.
/// - A vase whose side is the parabola `ρ = (3 - z²)/2` from z = -1 to 1: `3.6π`; across, `16/3`.
#[test]
fn convex_tools_carried_along_a_line() {
    let drum = make_cylinder([0.0; 3], 1.0, 2.0).unwrap();
    let cone = upright_revolution(0.0, &[[0.0, 0.0], [2.0, 0.0], [0.0, 3.0]]);
    let vase = revolve(
        &[
            Curve::Line {
                start: [0.0, 0.0, -1.0],
                end: [1.0, 0.0, -1.0],
            },
            Curve::Nurbs {
                degree: 2,
                points: vec![
                    [1.0, 0.0, -1.0, 1.0],
                    [2.0, 0.0, 0.0, 1.0],
                    [1.0, 0.0, 1.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            },
            Curve::Line {
                start: [1.0, 0.0, 1.0],
                end: [0.0, 0.0, 1.0],
            },
            Curve::Line {
                start: [0.0, 0.0, 1.0],
                end: [0.0, 0.0, -1.0],
            },
        ],
        [0.0; 3],
        [0.0, 0.0, 1.0],
        TAU,
        true,
    )
    .unwrap();
    for (name, tool, by, volume) in [
        ("drum", &drum, [3.0, 4.0, 0.0], 2.0 * PI + 20.0),
        ("drum", &drum, [0.3, 0.4, 0.0], 2.0 * PI + 2.0),
        ("drum", &drum, [0.0, 0.0, 5.0], 7.0 * PI),
        ("drum", &drum, [10.0, 0.0, -1.0], 3.0 * PI + 40.0),
        ("cone", &cone, [3.0, 4.0, 0.0], 4.0 * PI + 30.0),
        ("cone", &cone, [0.0, 0.0, -5.0], 24.0 * PI),
        ("vase", &vase, [3.0, 4.0, 0.0], 3.6 * PI + 80.0 / 3.0),
    ] {
        let path = Curve::Line {
            start: [0.0; 3],
            end: by,
        };
        match swept_volume_along_curve(tool, &[path]) {
            Ok(swept) => {
                let v = swept.volume(1e-10).unwrap();
                assert!(
                    (v - volume).abs() <= 1e-6 * volume,
                    "{name} by {by:?}: {v} (closed form {volume})"
                );
            }
            // no characteristic for a free-form side yet
            Err(Error::Unsupported(why)) if name == "vase" => println!("vase: {why}"),
            Err(e) => panic!("{name} by {by:?}: {e}"),
        }
    }
}

/// The index of `body`'s circular edge at height `z`.
fn rim_at(body: &Body, z: f64) -> usize {
    use solidcore_record::brep::Curve as Label;
    let (record, _) = body.to_record().unwrap();
    record
        .edges
        .iter()
        .position(
            |e| matches!(&e.curve, Label::Circle { frame, .. } if (frame.origin[2] - z).abs() < 1e-9),
        )
        .unwrap()
}

/// A mill whose rim is rounded by a fillet, not drawn round: the fillet's face is held by its
/// definition, and is the torus between the wall and the end.
///
/// A drum of radius `R` and height `H` about the z axis, `n` of its rims rounded by `r`: its
/// volume `V` is `πR²H` less, for each round, the corner `r²(1 - π/4)` turned about the axis
/// (Pappus: `2π` times the square's moment `r²(R - r/2)` less the quarter disc's
/// `πr²/4 · (R - r + 4r/3π)`). Its silhouette from the side has area `S = 2RH - 2n r²(1 - π/4)`
/// and outline `P = 4R + 2H - n r(4 - π)`; its own area is `A`.
///
/// - Carried level by `L`, along a line or an arc wider than itself: each slice is a disc of radius
///   `ρ` and sweeps `πρ² + 2ρL`, so `V + LS`, and the walls `A + LP`.
/// - Lowered by `L`: `V + πR²L`, `A + 2πRL`.
#[test]
fn a_mill_with_filleted_rims_is_carried() {
    // without the kernel's fixes a round is kept as its NURBS form alone
    all_fixes();
    let (big, high, length) = (3.0, 6.0, 9.0);
    for (r, rims) in [(1.0, &[0.0][..]), (0.4, &[0.0, 6.0])] {
        let mill = make_cylinder([0.0; 3], big, high).unwrap();
        let edges: Vec<usize> = rims.iter().map(|&z| rim_at(&mill, z)).collect();
        let radii = vec![r; edges.len()];
        blend(&mill, Blend::Round, &edges, &radii, &[], Corners::Filled).unwrap();
        let n = rims.len() as f64;
        let corner = r * r * (big - r / 2.0) - PI * r * r / 4.0 * (big - r + 4.0 * r / (3.0 * PI));
        let volume = PI * big * big * high - n * TAU * corner;
        let side = 2.0 * big * high - 2.0 * n * r * r * (1.0 - PI / 4.0);
        let round_area = TAU * ((big - r) * FRAC_PI_2 * r + r * r);
        let flat = PI * (big - r) * (big - r);
        let area =
            TAU * big * (high - n * r) + n * (round_area + flat) + (2.0 - n) * PI * big * big;
        let outline = 4.0 * big + 2.0 * high - n * r * (4.0 - PI);
        matches("the mill", &mill, volume, area);
        let level = (volume + length * side, area + length * outline);
        let name = |how: &str| format!("{} rims of {r}, {how}", rims.len());
        matches(
            &name("slid"),
            &slid(&mill, [0.0, length, 0.0]),
            level.0,
            level.1,
        );
        matches(
            &name("lowered"),
            &slid(&mill, [0.0, 0.0, -length]),
            volume + PI * big * big * length,
            area + TAU * big * length,
        );
        let line = Curve::Line {
            start: [0.0; 3],
            end: [length, 0.0, 0.0],
        };
        let arc = Curve::Arc {
            center: [0.0, 12.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [0.0, -1.0, 0.0],
            radius: 12.0,
            start: 0.0,
            end: length / 12.0,
        };
        for (how, path) in [("along a line", line), ("along an arc", arc)] {
            let swept = swept_volume_along_curve(&mill, &[path]).unwrap();
            matches(&name(how), &swept, level.0, level.1);
        }
        // about an axis along its own, 12 away: the arc again
        let turn = Motion::Turn {
            point: [0.0, 12.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: length / 12.0,
        };
        matches(
            &name("turned"),
            &swept_volume(&mill, &turn).unwrap(),
            level.0,
            level.1,
        );
    }
}

/// A stepped mill, its foot chamfered and both rims of its neck rounded, turned about an axis
/// along its own: the union joins the walls to the tool along arcs whose parameters differ in the
/// last digits, and what it makes reads back from its record, to be measured and cut.
///
/// Every slice square to the axis is a disc of radius `ρ`, its centre `d` from the turn's axis
/// and carried by `L = dθ`, so it sweeps `πρ² + 2ρL`. With `∫ρ dz` and `∫ρ² dz` over the chamfer
/// (a cone from 3.2 to 4 over 0.8), the foot (4 by 3.5), the lower round (`ρ = 2.9 - √(r² - s²)`,
/// `s` from 0 to `r`: `2.9 r - πr²/4` and `2.9² r - 2.9 πr²/2 + 2r³/3`), the neck (2.4 by 4.4) and
/// the upper round (`ρ = 1.9 + √(r² - s²)`): `V = π∫ρ² + 2L∫ρ`. Its area is the tool's own, twice
/// its profile's length times `L` (the walls outside and inside, at `d ± ρ`), and `2L` times the
/// widths of its flats: 3.2, 1.9 and the step's 4 - 2.9.
#[test]
fn a_turned_stepped_mill_with_rounded_rims_reads_back() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use solidcore_ops::record_check::{pcurves_cover_edges, validate_built};
    use solidcore_record::brep::Curve as Label;
    all_fixes();
    let foot = make_cylinder([0.0; 3], 4.0, 4.3).unwrap();
    let neck = make_cylinder([0.0, 0.0, 4.3], 2.4, 5.4).unwrap();
    let mill = boolean(foot, neck, BooleanOp::Union).unwrap().unwrap();
    let r = 0.5;
    for (kind, radius, z, size) in [
        (Blend::Chamfer, 4.0, 0.0, 0.8),
        (Blend::Round, 2.4, 4.3, r),
        (Blend::Round, 2.4, 9.7, r),
    ] {
        let (record, order) = mill.to_record().unwrap();
        let on = |e: &Label| match e {
            Label::Circle { frame, radius: at } => {
                (frame.origin[2] - z).abs() < 1e-9 && (at - radius).abs() < 1e-9
            }
            _ => false,
        };
        let rim = record.edges.iter().position(|e| on(&e.curve)).unwrap();
        let options = BlendOptions::default();
        blend_ordered(
            &mill,
            &order,
            kind,
            &[rim],
            &[size],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap();
    }
    let quarter = PI * r * r / 4.0;
    let first = 0.8 * 3.6 + 4.0 * 3.5 + (2.9 * r - quarter) + 2.4 * 4.4 + (1.9 * r + quarter);
    let second = 0.8 * (3.2 * 3.2 + 3.2 * 4.0 + 16.0) / 3.0
        + 16.0 * 3.5
        + (2.9 * 2.9 * r - 5.8 * quarter)
        + 2.4 * 2.4 * 4.4
        + (1.9 * 1.9 * r + 3.8 * quarter)
        + 4.0 * r * r * r / 3.0;
    let slant = 0.8 * std::f64::consts::SQRT_2;
    let tool_area = PI * (3.2 * 3.2 + 1.9 * 1.9 + 16.0 - 2.9 * 2.9)
        + PI * 7.2 * slant
        + TAU * (4.0 * 3.5 + 2.4 * 4.4 + (2.9 + 1.9) * r * FRAC_PI_2);
    let profile = slant + 3.5 + 4.4 + PI * r;
    matches("the stepped mill", &mill, PI * second, tool_area);
    let angle = degrees(50.3551);
    let length = 16.6 * angle;
    let turn = Motion::Turn {
        point: [0.0, 16.6, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle,
    };
    let swept = swept_volume(&mill, &turn).unwrap();
    let volume = PI * second + 2.0 * length * first;
    let area = tool_area + 2.0 * length * (profile + 3.2 + 1.9 + 1.1);
    matches("the stepped mill turned", &swept, volume, area);
    let (record, _) = swept.to_record().unwrap();
    validate_built(&record).unwrap();
    assert!(pcurves_cover_edges(&record));
    let (read, _) = Body::from_record(&record, true).unwrap();
    matches("the same, read back", &read, volume, area);
}

/// A tube with its outer rim rounded by a fillet still has its bore: along a bent path it is
/// refused by name, not built without the bore's track.
#[test]
fn a_tube_with_a_filleted_rim_keeps_its_bore() {
    all_fixes();
    let tube = cut(
        make_cylinder([0.0; 3], 3.0, 6.0).unwrap(),
        make_cylinder([0.0, 0.0, -1.0], 1.0, 8.0).unwrap(),
    );
    let (record, _) = tube.to_record().unwrap();
    let rim = record
        .edges
        .iter()
        .position(|e| {
            matches!(&e.curve, solidcore_record::brep::Curve::Circle { frame, radius }
                if frame.origin[2].abs() < 1e-9 && (radius - 3.0).abs() < 1e-9)
        })
        .unwrap();
    blend(&tube, Blend::Round, &[rim], &[0.5], &[], Corners::Filled).unwrap();
    let (path, _) = corner_path();
    let r = swept_volume_along_curve(&tube, &path);
    assert!(
        matches!(r, Err(Error::Unsupported(why)) if why.contains("bore")),
        "{r:?}"
    );
}

/// A mill whose round is drawn through a middle point typed to five or six digits, carried along
/// a line, and along it and round a quarter bend. The round ends about 1e-5 rad or less past
/// straight down, a pit of 1e-10 at most: no bore. The mill's half section is `15 - (1 - π/4)`, so
/// its track is twice that times the path's length (Pappus: the section is symmetric about the
/// path), and the mill itself `45π - 2π (5/2 - π/2 - 1/3)`: 729.0436 along the 20 long line,
/// 1100.6412 with the bend's `4π`. The typing moves the round, and the volume in its seventh digit.
#[test]
#[allow(clippy::disallowed_methods)] // the profile drawn as a sketch does, not ops drawing it
fn a_mill_drawn_through_a_typed_point_goes_round_a_bend() {
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let path = [
        line([0.0; 3], [20.0, 0.0, 0.0]),
        Curve::Arc {
            center: [20.0, 8.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [0.0, -1.0, 0.0],
            radius: 8.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
    ];
    let square = |a: [f64; 2]| a[0] * a[0] + a[1] * a[1];
    let (p, q) = ([2.0, 0.0], [3.0, 1.0]);
    for m in [[2.707_11, 0.292_89], [2.707_107, 0.292_893]] {
        // the circle through p, the typed point and q, by its centre
        let twice = 2.0 * (p[0] * (q[1] - m[1]) + q[0] * (m[1] - p[1]) + m[0] * (p[1] - q[1]));
        let x = (square(p) * (q[1] - m[1]) + square(q) * (m[1] - p[1]) + square(m) * (p[1] - q[1]))
            / twice;
        let z = (square(p) * (m[0] - q[0]) + square(q) * (p[0] - m[0]) + square(m) * (q[0] - p[0]))
            / twice;
        let radius = det::sqrt(square([p[0] - x, p[1] - z]));
        let round = Curve::Arc {
            center: [x, 0.0, z],
            axis: [0.0, -1.0, 0.0],
            reference: [(p[0] - x) / radius, 0.0, (p[1] - z) / radius],
            radius,
            start: 0.0,
            end: det::atan2(q[1] - z, q[0] - x) - det::atan2(p[1] - z, p[0] - x),
        };
        let profile = [
            line([0.0; 3], [2.0, 0.0, 0.0]),
            round,
            line([3.0, 0.0, 1.0], [3.0, 0.0, 5.0]),
            line([3.0, 0.0, 5.0], [0.0, 0.0, 5.0]),
            line([0.0, 0.0, 5.0], [0.0; 3]),
        ];
        let mill = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, true).unwrap();
        for (spans, length) in [(1, 20.0), (2, 20.0 + 4.0 * PI)] {
            let volume =
                (28.0 + PI / 2.0) * length + 45.0 * PI - 2.0 * PI * (2.5 - PI / 2.0 - 1.0 / 3.0);
            let v = swept_volume_along_curve(&mill, &path[..spans])
                .unwrap()
                .volume(1e-10)
                .unwrap();
            assert!(
                (v - volume).abs() <= 1e-6 * volume,
                "{m:?}, {spans} spans: {v}, expected {volume}"
            );
        }
    }
}

/// Tools with a hole, a hollow or a notch the move covers only in part: every one builds, and the
/// check on the joined solid finds no fault in it. A slice across a hole of radius `h` moved by
/// `L` keeps the lens `2h² acos(L/2h) - L/2 √(4h² - L²)` of it open.
///
/// - A tube, radii 3 and 2, height 4; a cup of it, its floor 1 thick; both across, along their
///   axis, and turned a quarter about an axis 10 away.
/// - A block 6 by 4 by 3 with a hole of radius 1 through it.
/// - A channel, 6 by 4 with a notch 2 wide and 2 deep, 3 long.
#[test]
#[allow(clippy::disallowed_methods)] // the volumes to compare with, not ops computing them
fn hollow_tools_carried_a_little_or_a_lot() {
    let lens = |h: f64, l: f64| {
        2.0 * h * h * det::acos(l / (2.0 * h)) - l / 2.0 * det::sqrt(4.0 * h * h - l * l)
    };
    let tube = upright_revolution(0.0, &[[2.0, 0.0], [3.0, 0.0], [3.0, 4.0], [2.0, 4.0]]);
    let cup = upright_revolution(
        0.0,
        &[
            [0.0, 0.0],
            [3.0, 0.0],
            [3.0, 4.0],
            [2.0, 4.0],
            [2.0, 1.0],
            [0.0, 1.0],
        ],
    );
    let drilled = boolean(
        make_box([-3.0, -2.0, 0.0], [6.0, 4.0, 3.0]).unwrap(),
        make_cylinder([0.0, 0.0, -1.0], 1.0, 5.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let channel = boolean(
        make_box([0.0; 3], [6.0, 4.0, 3.0]).unwrap(),
        make_box([2.0, 2.0, -1.0], [2.0, 3.0, 5.0]).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let slide = |x: f64, y: f64, z: f64| Motion::Slide { by: [x, y, z] };
    let quarter = Motion::Turn {
        point: [10.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        angle: FRAC_PI_2,
    };
    // the quarter turn's track: the disc of radius 3 and the ring 7 to 13's quarter
    let turned = 4.0 * (9.0 * PI + 30.0 * PI);
    let mut wrong = Vec::new();
    for fixes in [false, true] {
        if fixes {
            all_fixes();
        }
        for (name, tool, motion, volume) in [
            ("tube", &tube, slide(9.0, 0.0, 0.0), 36.0 * PI + 216.0),
            (
                "tube",
                &tube,
                slide(0.6, 0.8, 0.0),
                36.0 * PI + 24.0 - 4.0 * lens(2.0, 1.0),
            ),
            ("tube", &tube, slide(0.0, 0.0, 2.0), 30.0 * PI),
            ("tube", &tube, quarter.clone(), turned),
            ("cup", &cup, slide(9.0, 0.0, 0.0), 36.0 * PI + 216.0),
            (
                "cup",
                &cup,
                slide(0.6, 0.8, 0.0),
                36.0 * PI + 24.0 - 3.0 * lens(2.0, 1.0),
            ),
            ("cup", &cup, slide(0.0, 0.0, 2.0), 42.0 * PI),
            ("cup", &cup, slide(0.0, 0.0, -2.0), 42.0 * PI),
            ("cup", &cup, quarter.clone(), turned),
            ("drilled block", &drilled, slide(8.0, 0.0, 0.0), 168.0),
            (
                "drilled block",
                &drilled,
                slide(1.0, 0.0, 0.0),
                84.0 - 3.0 * lens(1.0, 1.0),
            ),
            (
                "drilled block",
                &drilled,
                slide(0.0, 0.0, 2.0),
                5.0 * (24.0 - PI),
            ),
            ("channel", &channel, slide(1.0, 0.0, 0.0), 78.0),
            ("channel", &channel, slide(5.0, 0.0, 0.0), 132.0),
            ("channel", &channel, slide(0.0, 1.0, 0.0), 78.0),
        ] {
            let v = swept_volume(tool, &motion)
                .and_then(|b| b.volume(1e-10))
                .map_err(|e| e.to_string());
            if !matches!(v, Ok(v) if (v - volume).abs() <= 1e-6 * volume) {
                wrong.push(format!(
                    "{name}, fixes {fixes}, {motion:?}: {v:?}, expected {volume}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Cylinders of radius `r` and height `h` turned about an axis along their own, `d` away: each
/// slice is a disc whose centre goes `d` times the angle, so `πr²h + 2rh·dθ`, and the area is the
/// tool's own, `2πr² + 2πrh`, and the walls and ends of the way, `4r·dθ + 2h·dθ`. The kernel's
/// own numbers stay a rounding off after the turn, so none is refused for it (#36802).
#[test]
fn a_cylinder_turned_about_a_far_parallel_axis() {
    for (r, h, d, turned) in [
        (4.5, 4.0, 29.4, 212.7),
        (1.8, 4.0, 22.8, 132.7),
        (2.4, 4.0, 27.4, 207.7),
        (43.61, 45.92, 147.42, 138.015),
        (281.1, 517.3, 1295.8, 40.133),
        (24.97, 42.86, 258.59, 265.96),
    ] {
        let tool = make_cylinder([0.0; 3], r, h).unwrap();
        let motion = Motion::Turn {
            point: [0.0, d, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: degrees(turned),
        };
        let way = d * degrees(turned);
        matches(
            &format!("a cylinder of {r} turned {turned} degrees at {d}"),
            &swept_volume(&tool, &motion).unwrap(),
            PI * r * r * h + 2.0 * r * h * way,
            TAU * r * (r + h) + (4.0 * r + 2.0 * h) * way,
        );
    }
}

/// A box `[10, 18] × [−3, 3] × [0, 4]` turned about the z axis by `angle`, no more than 18°.
///
/// The circle of radius `r` about the axis meets the box's section in one arc up to `r = 18`, and
/// past it in two, `2 acos(18/r)` apart. A turn by `θ` adds `θ` to each arc, but no more than the
/// gap to the first of two. Over `r dr` that is `(333 − 100) θ/2` for the last arc and, with
/// `∫ 2 acos(18/r) r dr` from 18 to `18 / cos(θ/2)`, `9θ/2 − 324 (tan(θ/2) − θ/2)` for the first.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn turned_box_volume(angle: f64) -> f64 {
    let half = 0.5 * angle;
    4.0 * (48.0 + 121.0 * angle - 324.0 * (det::tan(half) - half))
}

/// `body` turned about the x axis by the angle of cosine 0.8 and moved, and the z axis with it.
fn aslant(body: &Body) -> (Body, [f64; 3], [f64; 3]) {
    let (sin, cos) = (0.6, 0.8);
    let placed = body.copy().unwrap();
    placed
        .transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, cos, sin, 0.0],
            [0.0, -sin, cos, 0.0],
            [5.0, -7.0, 2.0, 1.0],
        ])
        .unwrap();
    (placed, [5.0, -7.0, 2.0], [0.0, -sin, cos])
}

/// Turned by less than the tolerance tells an arc from its chord, a box sweeps slivers along its
/// own sides that no union joins to it: its section's outline is extruded instead, as it stands
/// and aslant.
#[test]
fn a_box_turned_a_very_little() {
    let tool = make_box([10.0, -3.0, 0.0], [8.0, 6.0, 4.0]).unwrap();
    let (placed, foot, up) = aslant(&tool);
    for angle in [0.0003, 0.001, 0.003, 0.01, 0.03, 0.1, 0.2, 1.0, 5.0, 15.0] {
        let exact = turned_box_volume(degrees(angle));
        for (tool, point, axis) in [(&tool, [0.0; 3], [0.0, 0.0, 1.0]), (&placed, foot, up)] {
            let turn = Motion::Turn {
                point,
                axis,
                angle: degrees(angle),
            };
            let swept = swept_volume(tool, &turn).unwrap_or_else(|e| panic!("{angle}: {e:?}"));
            let v = swept.volume(1e-10).unwrap();
            assert!(swept.is_manifold_solid().unwrap(), "{angle}");
            assert!(
                (v - exact).abs() <= 1e-9 * exact,
                "{angle}: {v} for {exact}"
            );
            let (record, _) = swept.to_record().unwrap();
            assert_eq!(record.faces.len(), 11, "{angle}");
        }
    }
}

/// The box with its upright edges rounded to 1, drawn and extruded: its round walls are written
/// as extrusions. Turned a hundredth of a degree or less, what its faces sweep does not join. Its
/// section's arcs end on the circle through its rounds' farthest points, `√293 + 1` from the axis.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_drawn_rounded_box_turned() {
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let round = |x: f64, y: f64, from: f64| Curve::Arc {
        center: [x, y, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: degrees(from),
        end: degrees(from + 90.0),
    };
    let section = [
        line([11.0, -3.0], [17.0, -3.0]),
        round(17.0, -2.0, -90.0),
        line([18.0, -2.0], [18.0, 2.0]),
        round(17.0, 2.0, 0.0),
        line([17.0, 3.0], [11.0, 3.0]),
        round(11.0, 2.0, 90.0),
        line([10.0, 2.0], [10.0, -2.0]),
        round(11.0, -2.0, 180.0),
    ];
    let up = [0.0, 0.0, 1.0];
    let tool = extrude(&section, up, 4.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let (placed, foot, tilted) = aslant(&tool);
    let far = 294.0 + 2.0 * det::sqrt(293.0);
    for angle in [0.001, 0.1, 1.0, 5.0, 12.0] {
        let turn = degrees(angle);
        let half = 0.5 * turn;
        let longer = 0.5 * turn * (2.0 * far - 100.0 - 324.0);
        let exact = 4.0 * (44.0 + PI + longer - 324.0 * (det::tan(half) - half));
        for (tool, point, axis) in [(&tool, [0.0; 3], up), (&placed, foot, tilted)] {
            let turn = Motion::Turn {
                point,
                axis,
                angle: turn,
            };
            let swept = swept_volume(tool, &turn).unwrap_or_else(|e| panic!("{angle}: {e:?}"));
            let v = swept.volume(1e-10).unwrap();
            assert!(swept.is_manifold_solid().unwrap(), "{angle}");
            assert!(
                (v - exact).abs() <= 1e-9 * exact,
                "{angle}: {v} for {exact}"
            );
        }
    }
}

/// #38274: a box turned by half a turn about an axis a few degrees off its edges. The last piece
/// the sweep joins is a sliver of 0.35 mm3, and the curve of one of its faces with a face of the
/// other pieces is 2e-5 to 6e-5 long: it cuts off a corner of the sliver, beside an edge the
/// pieces share. A vertex at its end cut a triangle of that size off the sliver, and the union
/// was refused. The volumes agree to 0.02 % with a count over cylinder coordinates round the
/// axis, where each circle's part inside the box is lengthened by half a turn.
#[test]
fn a_box_turned_by_half_a_turn_joins_the_sliver_whose_corner_lies_in_a_face_plane() {
    let boxes = [
        (
            [7.9772860078488605, -10.692781160759148, -11.79055427376358],
            [4.319364670429072, 5.9396698143448114, 2.91911034448251],
            [0.1296495497927248, -1.3142785, -0.1125132436832234],
            1352.741721,
            [16, 34, 20],
        ),
        (
            [7.976998839767618, -10.693085717548145, -11.789626696707124],
            [4.319429198145056, 5.939907917042596, 2.920025219408128],
            [0.12962458370053803, -1.3142785, -0.11251069568569388],
            1352.905192,
            [16, 34, 20],
        ),
        (
            [7.975587103827454, -10.693642988592703, -11.789266770698626],
            [4.31982522155376, 5.939895385493677, 2.9209446775934116],
            [0.12956391604575518, -1.3142785, -0.11261672026357747],
            1352.970582,
            [16, 34, 20],
        ),
        (
            [7.975697471671475, -10.693551962000196, -11.789139593933967],
            [4.319355052435791, 5.940500253941841, 2.920326339403811],
            [0.12952675957394985, -1.3142785, -0.11260088609658184],
            1352.916453,
            [16, 35, 21],
        ),
    ];
    for ([x, y, z], [a, b, c], axis, volume, counts) in boxes {
        let tool = extrude(
            &polygon(&[[x, y, z], [x + a, y, z], [x + a, y + b, z], [x, y + b, z]]),
            [0.0, 0.0, 1.0],
            c,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let turn = Motion::Turn {
            point: [0.0; 3],
            axis,
            angle: PI,
        };
        let swept = swept_volume(&tool, &turn).unwrap();
        let report = swept.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "box at {x}: {}", report.text);
        assert_eq!(swept.solid_count().unwrap(), 1);
        assert_eq!(swept.counts().unwrap(), counts, "box at {x}");
        let v = swept.volume(1e-10).unwrap();
        assert!((v - volume).abs() < 1e-4, "box at {x}: {v}, not {volume}");
    }
}

/// #38274: boxes turned about an axis a few degrees off their edges, where the length of a face
/// pair's curve beside a corner says the wrong thing about its end. The first two build only where
/// the end of a curve of 2e-5 to 3e-5 is a crossing with its own vertex, the last two only where
/// that of a curve of 1.2e-4 to 1.4e-4 is none, so the sweep reads such ends the other way after
/// the union is refused. The volumes agree to 0.02 % with the count described at
/// [`a_box_turned_by_half_a_turn_joins_the_sliver_whose_corner_lies_in_a_face_plane`].
#[test]
fn a_turned_box_whose_union_is_refused_reads_the_ends_beside_corners_the_other_way() {
    let boxes = [
        (
            [3.311838297253132, -12.35530302741806, 6.8733658566908495],
            [1.8161898063310031, 7.424160759307721, 5.6060842638053145],
            [
                0.8310119474513105,
                -0.07130677097539367,
                0.07827697532496292,
            ],
            PI / 2.0,
            406.502561,
            17,
        ),
        (
            [-5.496745236984811, -9.59693906766131, 12.716587837179045],
            [6.635758345352271, 4.492916592825564, 7.293387989624941],
            [
                -0.12920811308421987,
                -0.13668792375959976,
                0.7479364531123172,
            ],
            PI,
            924.548381,
            22,
        ),
        (
            [11.664340337315874, 11.932426227345584, -7.440989470651144],
            [4.733535798879665, 6.190561846352033, 3.378933142785738],
            [0.17517823413940392, 0.1767205261156573, -1.4538757486036458],
            PI * 179.999 / 180.0,
            1703.615427,
            16,
        ),
        (
            [6.822861206550179, -13.115879228362664, -11.068684368407315],
            [2.0295223846810027, 5.345374876942807, 7.909144073538013],
            [-1.3559626949119337, 0.11080026825290878, 0.0692453058583205],
            PI,
            772.339862,
            17,
        ),
    ];
    for ([x, y, z], [a, b, c], axis, angle, volume, faces) in boxes {
        let tool = extrude(
            &polygon(&[[x, y, z], [x + a, y, z], [x + a, y + b, z], [x, y + b, z]]),
            [0.0, 0.0, 1.0],
            c,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let turn = Motion::Turn {
            point: [0.0; 3],
            axis,
            angle,
        };
        let swept = swept_volume(&tool, &turn).unwrap_or_else(|e| panic!("box at {x}: {e:?}"));
        let report = swept.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(report.is_valid(), "box at {x}: {}", report.text);
        assert_eq!(swept.solid_count().unwrap(), 1);
        let v = swept.volume(1e-10).unwrap();
        assert!((v - volume).abs() < 1e-3, "box at {x}: {v}, not {volume}");
        assert_eq!(swept.counts().unwrap()[0], faces, "box at {x}");
    }
}

/// Every face of `body` that is no plane is a cylinder in the record, and there is one.
fn only_cylinders(name: &str, body: &Body) {
    use solidcore_record::brep::Surface;
    let (record, _) = body.to_record().unwrap();
    let curved: Vec<&Surface> = record
        .faces
        .iter()
        .map(|f| &f.surface)
        .filter(|s| !matches!(s, Surface::Plane { .. }))
        .collect();
    assert!(
        !curved.is_empty() && curved.iter().all(|s| matches!(s, Surface::Cylinder { .. })),
        "{name}: {curved:?}"
    );
}

fn meet(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Intersect).unwrap().unwrap()
}

/// `body`'s volume against a closed form, to 1e-9 of it.
fn holds(name: &str, body: &Body, volume: f64) {
    let v = body.volume(1e-11).unwrap();
    assert!(
        (v - volume).abs() <= 1e-9 * volume,
        "{name}: volume {v} (closed form {volume})"
    );
}

/// A strip cut across a stepped round post and pushed up: the arcs of its rims, each part of a
/// circle and square to the push, sweep cylinders, and what they sweep can be pushed on.
#[test]
fn arcs_cut_from_a_circle_sweep_cylinders_that_sweep_again() {
    let (big, low, small, high, half) = (13.7, 4.3, 8.9, 5.1, 3.1);
    let post = boolean(
        make_cylinder([0.0; 3], big, low).unwrap(),
        make_cylinder([0.0; 3], small, low + high).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let strip = make_box([-half, 0.0, -1.3], [2.0 * half, 17.9, 13.1]).unwrap();
    let start = meet(post, strip);
    // the strip's part of a disc of radius r: the integral of sqrt(r^2 - x^2) over |x| <= half
    let part = |r: f64, asin: f64| half * det::sqrt(r * r - half * half) + r * r * asin;
    let (wide, narrow) = (part(big, ASIN_31_137), part(small, ASIN_31_89));
    let volume = wide * low + narrow * high;
    holds("start", &start, volume);
    let (first, again) = (27.4, 11.3);
    let swept = slid(&start, [0.0, 0.0, first]);
    holds("swept", &swept, volume + wide * first);
    only_cylinders("swept", &swept);
    let twice = slid(&swept, [0.0, 0.0, again]);
    holds("twice", &twice, volume + wide * (first + again));
    only_cylinders("twice", &twice);
    // what the push added, pushed on
    let added = slid(&cut(swept, start), [0.0, 0.0, again]);
    holds("added", &added, wide * (first + again));
    only_cylinders("added", &added);
}

/// A square bar of a block with a drilled blind hole in it, pushed aslant along itself across the
/// hole, the block's part of it taken away again and the rest pushed on: the hole's rim and its
/// bottom's sweep walls that are no cylinders, but whose lines run along the push.
///
/// Each line along the push that leaves the block through the hole's wall is refilled from
/// there to the bar's end, so the end adds the bar's section times both pushes, and the wall the
/// integral over it of the distance to the end's plane.
#[test]
fn walls_swept_aslant_from_a_drilled_hole_sweep_again() {
    let (r, top, bottom, tip, half) = (3.3, 7.9, 2.6, 0.7, 1.4);
    let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
    let hole = upright_revolution(
        0.0,
        &[[0.0, tip], [r, bottom], [r, top + 1.7], [0.0, top + 1.7]],
    );
    let block = make_box([-11.3, -4.7, -5.9], [24.1, 9.7, top + 5.9]).unwrap();
    // the push (-0.6, 0, -0.8), and (0.8, 0, -0.6) across it
    let along = |s: f64| [-0.6 * s, 0.0, -0.8 * s];
    let (near, far, back, end) = (-3.4, 2.2, -14.9, 2.7);
    let at = |across: f64, s: f64| [0.8 * across - 0.6 * s, -half, -0.6 * across - 0.8 * s];
    let corners = [at(near, back), at(near, end), at(far, end), at(far, back)];
    let sides: Vec<Curve> = (0..4)
        .map(|i| line(corners[i], corners[(i + 1) % 4]))
        .collect();
    let bar = extrude(
        &sides,
        [0.0, 1.0, 0.0],
        2.0 * half,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let start = meet(cut(block, hole), bar);
    let (first, again) = (12.3, 14.9);
    let swept = slid(&start, along(first));
    let all = swept.volume(1e-11).unwrap();
    let section = (far - near) * 2.0 * half;
    let pushed_on = slid(&swept, along(again));
    holds("pushed on", &pushed_on, all + section * again);
    let added = slid(&cut(swept, start), along(again));
    // over the wall's y in [-half, half] and z in [bottom, top], x = sqrt(r^2 - y^2):
    // 0.6 (end + 0.6 x + 0.8 z)
    let high = top - bottom;
    let root = half * det::sqrt(r * r - half * half) + r * r * ASIN_14_33;
    let refilled =
        0.6 * (2.0 * half * (end * high + 0.4 * (top * top - bottom * bottom)) + 0.6 * high * root);
    holds("added", &added, section * (first + again) + refilled);
}

/// A round slab pushed aslant, and what it sweeps pushed on the same way: a convex solid adds its
/// shadow along the push, here the slab's end and its silhouette, each time.
#[test]
fn a_slab_pushed_aslant_is_pushed_on() {
    let (r, h, by) = (7.31, 4.93, [1.97, 0.0, 6.83]);
    let slab = PI * r * r * h;
    let step = PI * r * r * by[2] + 2.0 * r * h * by[0];
    let once = slid(&make_cylinder([0.0; 3], r, h).unwrap(), by);
    holds("once", &once, slab + step);
    let twice = slid(&once, by);
    holds("twice", &twice, slab + 2.0 * step);
}
