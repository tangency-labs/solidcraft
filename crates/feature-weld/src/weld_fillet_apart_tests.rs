//! A fillet between two parts that do not quite touch: an 8 mm plate standing on a 5 mm base, legs
//! 6 along its 40 mm side. Touching, a gap within the silent band, a gap past it (legs grown by
//! the whole gap), a gap past the standard's limit (ISO 5817 level D; AWS's 5 mm), an overlap,
//! a leg off its face, a notch under a leg built over; volumes against (legs² / 2) × 40; the parts
//! unchanged; the weld moving and turning with the parts (T216); a tab through a slot welded
//! round on top in one piece, its corners wrapped (T264); beads along joints over a thick and a
//! thin part, each gap refused by its own limit and all grown by one silent band.

use cad_geom::det::DetMath;
use std::f64::consts::SQRT_2;

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Contour, PointClass, SmlibCheck, box_solid, transform_matrix, validity};

use super::*;
use crate::weld_joints::{DEFAULT_REACH_MM, find_joints};

fn cuboid(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// The 5 mm base and an 8 mm plate standing on it, `h` high, its foot at height `z`.
fn parts(z: f64, h: f64) -> [Body; 2] {
    [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), cuboid([-4.0, -20.0, z], [4.0, 20.0, h + z])]
}

/// The joint along the plate's 40 mm side facing +x.
fn joint(p: &[Body; 2], reach: f64) -> FoundJoint {
    let joints = find_joints([&p[0], &p[1]], reach).unwrap();
    joints
        .into_iter()
        .find(|j| {
            let n = p[1].face_plane_normal(j.faces[1].face).unwrap().unwrap().value;
            n[0] > 0.5 && Vec3::from(j.path[0]).dist(Vec3::from(j.path[1])) > 39.0
        })
        .unwrap()
}

fn flat() -> FillOptions {
    FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }
}

fn iso() -> WeldSettings {
    WeldSettings::default()
}

fn aws() -> WeldSettings {
    WeldSettings { symbol_standard: "aws_a2_4_2020".into(), ..Default::default() }
}

fn weld(p: &[Body; 2], j: &FoundJoint, settings: &WeldSettings) -> Result<FilletBetween> {
    fillet_weld_between([&p[0], &p[1]], j, 6.0, &flat(), settings, Level::C)
}

fn check(w: &FilletBetween, legs: f64, what: &str) {
    let v = validity(&w.body);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
    let (got, want) = (w.body.volume_at(1e-9).unwrap(), legs * legs / 2.0 * 40.0);
    assert!((got - want).abs() <= 1e-6 * want, "{what}: volume {got} against {want}");
    assert!((w.legs - legs).abs() < 1e-9, "{what}: legs {}", w.legs);
}

#[test]
fn touching_and_within_the_silent_band_the_legs_are_as_asked_with_no_notice() {
    // ISO 5817 level C, t 5 > 3, a = 6 / √2: silent up to 0.5 + 0.2a = 1.35
    for z in [0.0, 0.5, 1.3] {
        let p = parts(z, 40.0);
        let (ra, rb) = (p[0].try_record().unwrap().clone(), p[1].try_record().unwrap().clone());
        let w = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
        check(&w, 6.0, &format!("gap {z}"));
        assert!(w.notices.is_empty(), "gap {z}: {:?}", w.notices);
        assert_eq!((p[0].try_record().unwrap(), p[1].try_record().unwrap()), (&ra, &rb), "gap {z}: a part changed");
    }
}

#[test]
fn past_the_silent_band_both_legs_grow_by_the_whole_gap_with_a_notice() {
    let p = parts(2.0, 40.0);
    let w = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
    check(&w, 8.0, "ISO gap 2");
    let silent = 0.5 + 0.2 * 6.0 / SQRT_2;
    assert!(
        matches!(w.notices.as_slice(), [FilletNotice::Gap { largest, band, asked, legs, .. }]
            if (largest - 2.0).abs() < 1e-6 && (band - silent).abs() < 1e-9 && *asked == 6.0 && (legs - 8.0).abs() < 1e-6),
        "{:?}",
        w.notices
    );
    // AWS D1.1 7.21.1: past 2 the legs grow by the whole gap, up to 5 mm
    let p = parts(3.0, 40.0);
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &aws()).unwrap(), 9.0, "AWS gap 3");
    // in a design in inches past 1/16 in, 1.5875, up to 3/16 in, 4.7625
    let inch = WeldSettings { inches: true, ..aws() };
    let p = parts(1.8, 40.0);
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &aws()).unwrap(), 6.0, "AWS gap 1.8, mm");
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &inch).unwrap(), 7.8, "AWS gap 1.8, inches");
    let p = parts(4.9, 40.0);
    assert!(weld(&p, &joint(&p, DEFAULT_REACH_MM), &aws()).is_ok());
    assert!(
        matches!(weld(&p, &joint(&p, DEFAULT_REACH_MM), &inch), Err(FilletRefusal::GapPastStandard { limit, .. }) if (limit - 4.7625).abs() < 1e-9)
    );
}

#[test]
fn past_the_standard_s_limit_the_gap_is_refused_naming_how_far_to_close_it() {
    // ISO: past level D, 1 + 0.3a = 2.27
    let p = parts(3.0, 40.0);
    let d = 1.0 + 0.3 * 6.0 / SQRT_2;
    match weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()) {
        Err(e @ FilletRefusal::GapPastStandard { gap, limit, .. }) => {
            assert!((gap - 3.0).abs() < 1e-6 && (limit - d).abs() < 1e-9, "{e:?}");
            assert!(e.to_string().contains(&format!("close it by {:.2}", 3.0 - d)), "{e}");
        }
        other => panic!("{other:?}"),
    }
    // AWS: past 5 mm
    let p = parts(5.5, 40.0);
    assert!(matches!(weld(&p, &joint(&p, 6.0), &aws()), Err(FilletRefusal::GapPastStandard { limit, .. }) if limit == 5.0));
}

/// W30: how thick the sheet is whose end a joint is on, a sheet lapped 0.5 over a part, its end looking along x: as its sides
/// are apart, with a chamfer or a bevel on the end too, on one 0.6 thick, on one bent up 10 behind its end, and cut off at 45
/// degrees (2 thick, its end 2.83 high), and on one rolled to R 50. A plate's face is no end, nor the side of a plate standing on edge.
#[test]
fn a_sheet_is_as_thick_as_its_sides_are_apart_w30() {
    use solidcraft_kernel::profiles::ProfileCurve as Curve;
    let sheet = |outline: &[[f64; 2]]| {
        let at = |i: usize| [outline[i % outline.len()][0], -20.0, outline[i % outline.len()][1]];
        let lines: Vec<Curve> = (0..outline.len()).map(|i| Curve::Line { start: at(i), end: at(i + 1) }).collect();
        profiles::extrude_curves(&lines, [0.0, 1.0, 0.0], 40.0, true).unwrap()
    };
    let plate = || cuboid([-50.0, -30.0, -5.0], [30.0, 30.0, 0.0]);
    // (a rolled sheet's skins have no one normal: [`joint`] asks for one)
    let on_end = |p: &[Body; 2]| {
        let ahead = |j: &FoundJoint| {
            let rising = j.faces[1];
            rising.part == 1 && p[1].face_plane_normal(rising.face).unwrap().is_some_and(|n| n.value[0] > 0.5)
        };
        find_joints([&p[0], &p[1]], 1.0).unwrap().into_iter().find(ahead).unwrap()
    };
    let ends = |p: &[Body; 2]| {
        let joint = on_end(p);
        let normals = joint_normals([&p[0], &p[1]], &joint).unwrap();
        ([0, 1].map(|i| sheet_end([&p[0], &p[1]], &joint, normals, i).unwrap()), joint)
    };
    for (what, outline, want) in [
        ("square", vec![[-40.0, 0.5], [-40.0, 3.5], [0.0, 3.5], [0.0, 0.5]], 3.0),
        ("chamfered", vec![[-40.0, 0.5], [-40.0, 3.5], [-1.0, 3.5], [0.0, 2.5], [0.0, 0.5]], 3.0),
        ("bevelled to a nose of 2", vec![[-40.0, 0.5], [-40.0, 10.5], [-8.0, 10.5], [0.0, 2.5], [0.0, 0.5]], 10.0),
        ("thin", vec![[-40.0, 0.5], [-40.0, 1.1], [0.0, 1.1], [0.0, 0.5]], 0.6),
        ("bent up", vec![[-10.0, 0.5], [-10.0, 20.0], [-8.0, 20.0], [-8.0, 2.5], [0.0, 2.5], [0.0, 0.5]], 2.0),
        ("cut off at 45 degrees", vec![[-40.0, 0.5], [-40.0, 2.5], [-2.0, 2.5], [0.0, 0.5]], 2.0),
    ] {
        let (got, _) = ends(&[plate(), sheet(&outline)]);
        assert!(got[0].is_none() && got[1].is_some_and(|t| (t - want).abs() < 1e-6), "{what}: {got:?}, not {want}");
    }
    assert_eq!(ends(&parts(0.5, 40.0)).0, [None, None]);
    // 2 thick, bent up behind its end about y through (0, 52.5), inside 50, outside 52, 30 degrees of it
    let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
    let at = |r: f64| [-r * sin, -20.0, 52.5 - r * cos];
    let arc = |radius: f64, turn: f64, reference: [f64; 3]| Curve::Arc {
        center: [0.0, -20.0, 52.5],
        axis: [0.0, turn, 0.0],
        reference,
        radius,
        start: 0.0,
        end: 30.0_f64.to_radians(),
    };
    let lines = [
        Curve::Line { start: [0.0, -20.0, 2.5], end: [0.0, -20.0, 0.5] },
        arc(52.0, 1.0, [0.0, 0.0, -1.0]),
        Curve::Line { start: at(52.0), end: at(50.0) },
        arc(50.0, -1.0, [-sin, 0.0, -cos]),
    ];
    let rolled = [plate(), profiles::extrude_curves(&lines, [0.0, 1.0, 0.0], 40.0, true).unwrap()];
    // (no joint is found along an edge of a round skin: the one of a flat sheet with its end in the same place)
    let as_flat = on_end(&[plate(), sheet(&[[-40.0, 0.5], [-40.0, 2.5], [0.0, 2.5], [0.0, 0.5]])]);
    let end = crate::weld_joints::PartFace { part: 1, face: rolled[1].nearest_face([0.0, 0.0, 1.5].into()).unwrap().1 };
    let on_rolled = FoundJoint { faces: [as_flat.faces[0], end], ..as_flat };
    let normals = joint_normals([&rolled[0], &rolled[1]], &on_rolled).unwrap();
    let got = [0, 1].map(|i| sheet_end([&rolled[0], &rolled[1]], &on_rolled, normals, i).unwrap());
    assert!(got[0].is_none() && got[1].is_some_and(|t| (t - 2.0).abs() < 1e-3), "rolled: {got:?}");

    // AWS D1.3: a lap takes t/2, 1.5 on the chamfered sheet of 3. A bar 30 wide and 40 deep is no sheet welded on its end: 2
    // thick on its narrow side is a lap too, 1, not a corner's t/4
    let silent = |p: &[Body; 2], joint: &FoundJoint| {
        let zone = profiles::zone_tolerance().unwrap();
        bands([&p[0], &p[1]], joint, 1.5, &flat(), &aws(), Level::C, zone).unwrap()[0]
    };
    let chamfered = sheet(&[[-40.0, 0.5], [-40.0, 3.5], [-1.0, 3.5], [0.0, 2.5], [0.0, 0.5]]);
    let chamfered = [plate(), chamfered];
    assert!((silent(&chamfered, &on_end(&chamfered)).silent - 1.5).abs() < 1e-6);
    assert!((silent(&rolled, &on_rolled).silent - 1.0).abs() < 1e-3);
    let bar = [cuboid([-10.0, -20.0, -40.0], [20.0, 20.0, 0.0]), cuboid([-40.0, -20.0, 0.5], [0.0, 20.0, 2.5])];
    let got = ends(&bar).0;
    assert!(got[0].is_some_and(|t| (t - 30.0).abs() < 1e-6) && got[1].is_some_and(|t| (t - 2.0).abs() < 1e-6), "{got:?}");
    let band = silent(&bar, &on_end(&bar));
    assert!((band.silent - 1.0).abs() < 1e-6 && band.source.contains("5.2B"), "{band:?}");
}

/// ISO 5817:2023 row 3.2 goes by the thinner part: a sheet 2 thick and 40 long, lapped 0.5 over a 5 mm plate and welded on
/// its end with legs of 1.5 (a = 1.0607), is in the row up to 3 mm: at level C 0.3 + 0.1 a = 0.4061 passes, up to level D's
/// 0.5 + 0.1 a = 0.6061. So 0.5 is told and both legs grow to 2: 2 x 2 / 2 x 40 = 80 mm3; at 0.7 it is refused. By the
/// sheet's length, 40, both built untold (0.5 + 0.2 a = 0.7121).
#[test]
fn a_thin_sheet_welded_on_its_end_takes_iso_s_row_for_thin_sheets_l4() {
    let lap = |gap: f64| [cuboid([-50.0, -30.0, -5.0], [30.0, 30.0, 0.0]), cuboid([-40.0, -20.0, gap], [0.0, 20.0, gap + 2.0])];
    let laid = |p: &[Body; 2]| {
        let ahead = |j: &FoundJoint| {
            let rising = j.faces[1];
            rising.part == 1 && p[1].face_plane_normal(rising.face).unwrap().is_some_and(|n| n.value[0] > 0.5)
        };
        let joint = find_joints([&p[0], &p[1]], 1.0).unwrap().into_iter().find(ahead).unwrap();
        fillet_weld_between([&p[0], &p[1]], &joint, 1.5, &flat(), &iso(), Level::C)
    };
    let throat = 1.5 / SQRT_2;
    let built = laid(&lap(0.5)).unwrap();
    check(&built, 2.0, "0.5 off");
    assert!(
        matches!(built.notices.as_slice(), [FilletNotice::Gap { largest, band, .. }]
            if (largest - 0.5).abs() < 1e-6 && (band - (0.3 + 0.1 * throat)).abs() < 1e-9),
        "{:?}",
        built.notices
    );
    let refused = laid(&lap(0.7));
    assert!(matches!(refused, Err(FilletRefusal::GapPastStandard { limit, .. }) if (limit - (0.5 + 0.1 * throat)).abs() < 1e-9), "{refused:?}");
}

/// A face of its own on each half, on legs grown from 6 to 8 by a gap of 2: flat beside the base, convex 1 high
/// beside the plate. 32 mm2 and the segment 1 high over half the chord, 4 root 2 (R 4.5): 3.86390, along 40.
#[test]
fn past_the_silent_band_two_halves_lie_on_the_grown_legs_w505() {
    let p = parts(2.0, 40.0);
    let halves = Some((0, [FilletFace::Flat, FilletFace::Convex { height: 1.0 }]));
    let w = fillet_weld_between_shaped([&p[0], &p[1]], &joint(&p, DEFAULT_REACH_MM), [6.0; 2], &flat(), halves, &iso(), Level::C, [End::Square; 2]);
    let w = w.unwrap();
    let (got, want) = (w.body.volume_at(1e-9).unwrap(), 1434.555996);
    assert!((got - want).abs() <= 1e-6 * want, "{got} against {want}");
    assert!(matches!(w.notices.as_slice(), [FilletNotice::Gap { .. }]), "{:?}", w.notices);
    // the half leaves the plate at 135 - 2 atan(1 / (2 root 2)) = 96.058 degrees, under level C's 100 (W536)
    assert!(
        matches!(w.crown.as_slice(), [(0, CrownNotice::ToeAngleUnderStandard { joint: 1, degrees, least, half: Some(2), .. })]
            if (degrees - 96.058).abs() < 1e-2 && *least == 100.0),
        "{:?}",
        w.crown
    );
}

/// B14-14: a gap at the limit (ISO 5817 level D, 1 + 0.3 a = 2.27), read a hair past it, was refused with
/// "close it by 0.00 mm".
#[test]
fn a_gap_at_the_standard_s_limit_builds() {
    let d = 1.0 + 0.3 * 6.0 / SQRT_2;
    let p = parts(d + 0.005, 40.0);
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap(), 6.0 + d + 0.005, "at the limit");
    let p = parts(d + 0.02, 40.0);
    assert!(matches!(weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()), Err(FilletRefusal::GapPastStandard { .. })));
}

/// W537 (AlexanderMech, 22 Dec 2026): the plate tilted 6 degrees along its joints, 0 to 40 sin 6 = 4.18 mm off its base:
/// both beads, by both joints in one weld, stop where the gap reaches ISO's 1 + 0.3 a = 2.2728 and keep their
/// legs of 6: 18 mm2 along 2.2728 / (sin 6 cos 6) on the base each.
#[test]
fn beads_on_both_sides_of_a_tilted_plate_stop_at_the_standard_s_limit_w537() {
    let tilted = |degrees: f64| {
        let turn = affine::rotation([0.0, -20.0, 0.0], [1.0, 0.0, 0.0], degrees.to_radians()).unwrap();
        let [base, plate] = parts(0.0, 40.0);
        let p = [base, transform_matrix(&plate, turn).unwrap()];
        let long = |j: &FoundJoint| Vec3::from(j.path[0]).dist(Vec3::from(j.path[1])) > 39.0;
        let joints: Vec<FoundJoint> =
            find_joints([&p[0], &p[1]], DEFAULT_REACH_MM).unwrap().into_iter().filter(|j| j.kind == JointKind::InsideCorner && long(j)).collect();
        assert_eq!(joints.len(), 2, "{joints:?}");
        (p, joints)
    };
    let (sin, cos) = 6.0_f64.to_radians().det_sin_cos();
    let limit = 1.0 + 0.3 * 6.0 / SQRT_2;
    let (p, joints) = tilted(6.0);
    let w = fillet_weld_between_joints([&p[0], &p[1]], &joints, 6.0, &flat(), &iso(), Level::C).unwrap();
    let (got, want) = (w.body.volume_at(1e-9).unwrap(), 2.0 * 18.0 * limit / (sin * cos));
    assert!((got - want).abs() < 1e-3, "{got} against {want}");
    assert!((w.legs - 6.0).abs() < 1e-9, "legs {}", w.legs);
    let bare = 40.0 - limit / sin;
    assert!(
        !w.notices.is_empty()
            && w.notices.iter().all(|n| matches!(n, FilletNotice::StopsAtLimit { bare: b, kept: true, .. } if (b - bare).abs() < 1e-3)),
        "{:?}",
        w.notices
    );
    // (legs of 1 would end under the plate where its gap reaches their limit, 1 + 0.3 / root 2 = 1.21)
    let small = fillet_weld_between([&p[0], &p[1]], &joints[0], 1.0, &flat(), &iso(), Level::C);
    assert!(matches!(small, Err(FilletRefusal::GapGrowsPast { .. })), "{:?}", small.map(|w| w.legs));
}

/// W537 (the desk, 24 Dec 2026): a 40 mm post sawn off askew, its foot 0.075 (x + y) mm off the base. The bead along y,
/// legs 5 at level C, stops where the gap is 1 + 0.3 a = 2.0607. One beside it from x 4 to 20, 0.3 to 1.5 off, past the
/// 0.5 + 0.2 a = 1.21 let pass, has legs of 6.5 all the same. From x 0 it runs round the corner into the other: both 5, told with the
/// 6.5, and a quarter cone between, 125 pi / 12 mm3. A stretch is its rise times (1 + 0.075^2) / 0.075 long on the base.
#[test]
fn a_joint_beside_one_that_stops_has_the_size_its_own_gap_asks_w537() {
    let slope = 0.075;
    let up = affine::directed_unit([-slope, -slope, 1.0]).unwrap();
    let [x, y] = affine::frame_axes(up, [1.0, 0.0, 0.0]).unwrap();
    let sawn = Plane { origin: Vec3::from([0.0; 3]), x: Vec3::from(x), y: Vec3::from(y) };
    let post = half_space(&cuboid([0.0; 3], [40.0, 40.0, 60.0]), &sawn, true).unwrap().0.unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [60.0, 60.0, 0.0]), post];
    let joints = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM).unwrap();
    let facing = |k: usize| {
        let on = |j: &&FoundJoint| j.kind == JointKind::InsideCorner && p[1].face_plane_normal(j.faces[1].face).unwrap().unwrap().value[k] < -0.5;
        joints.iter().find(on).unwrap().clone()
    };
    let front = |from: f64| {
        let path = [[from, 0.0, slope * from], [20.0, 0.0, slope * 20.0]];
        FoundJoint { path, gap: [slope * from, slope * 20.0], ..facing(1) }
    };
    let limit = 1.0 + 0.3 * 5.0 / SQRT_2;
    let long = |rise: f64| rise * (1.0 + slope * slope) / slope;
    for (from, want, held) in [
        (4.0, 12.5 * long(limit) + 6.5 * 6.5 / 2.0 * long(1.2), false),
        (0.0, 12.5 * (long(limit) + long(1.5)) + 125.0 * std::f64::consts::PI / 12.0, true),
    ] {
        let w = fillet_weld_between_joints([&p[0], &p[1]], &[facing(0), front(from)], 5.0, &flat(), &iso(), Level::C).unwrap();
        let got = w.body.volume_at(1e-9).unwrap();
        assert!((got - want).abs() < 1e-2, "from {from}: {got} against {want}, {:?}", w.notices);
        let grown = w.notices.iter().any(|n| matches!(n, FilletNotice::Gap { legs, .. } if (legs - 6.5).abs() < 1e-6));
        let told = w.notices.iter().any(|n| matches!(n, FilletNotice::SizeHeld { asked, legs, .. } if (asked - 6.5).abs() < 1e-6 && *legs == 5.0));
        assert_eq!((grown, told), (!held, held), "from {from}: {:?}", w.notices);
    }
}

/// W670: the plate's foot bevelled 45 degrees, rising into it from the edge 0.5 mm off its base on the side welded: 18 mm2
/// along 40. Looked for square to its side, 0.2 mm in, the foot read as a side cut away at the root, and no bead was laid.
#[test]
fn a_plate_with_a_bevelled_foot_is_welded_across_its_gap_w670() {
    let up = affine::directed_unit([1.0, 0.0, 1.0]).unwrap();
    let [x, y] = affine::frame_axes(up, [1.0, 0.0, 0.0]).unwrap();
    let bevel = Plane { origin: Vec3::from([4.0, 0.0, 0.5]), x: Vec3::from(x), y: Vec3::from(y) };
    let [base, plate] = parts(0.5, 40.0);
    let p = [base, half_space(&plate, &bevel, true).unwrap().0.unwrap()];
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap(), 6.0, "a bevelled foot");
}

/// W537: a 20 x 40 post, 1.5 mm up along its front and tilted 2 degrees about it. The front's bead has legs of 6.5, at
/// 88 degrees and 20 long; the two at its sides keep 5 and stop at 2.0607, (2.0607 - 1.5) / (sin 2 cos 2) = 16.08 along. No corner
/// is wrapped, the post leans: they touch the front's at one point each, and are one weld all the same.
#[test]
fn beads_of_two_sizes_that_only_touch_at_a_corner_are_one_weld_w537() {
    let t = 2.0_f64.to_radians();
    let turn = affine::rotation([0.0, 0.0, 1.5], [1.0, 0.0, 0.0], t).unwrap();
    let post = transform_matrix(&cuboid([0.0, 0.0, 1.5], [20.0, 40.0, 41.5]), turn).unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [60.0, 60.0, 0.0]), post];
    let found = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM).unwrap();
    let facing = |k: usize, sense: f64| {
        let on =
            |j: &&FoundJoint| j.kind == JointKind::InsideCorner && p[1].face_plane_normal(j.faces[1].face).unwrap().unwrap().value[k] * sense > 0.9;
        found.iter().find(on).unwrap().clone()
    };
    let joints = [facing(1, -1.0), facing(0, -1.0), facing(0, 1.0)];
    let w = fillet_weld_between_joints([&p[0], &p[1]], &joints, 5.0, &flat(), &iso(), Level::C).unwrap();
    let (sin, cos) = t.det_sin_cos();
    let along = (0.3 * 5.0 / SQRT_2 - 0.5) / (sin * cos);
    let (got, want) = (w.body.volume_at(1e-9).unwrap(), 6.5 * 6.5 / 2.0 * cos * 20.0 + 2.0 * 12.5 * along);
    assert!((got - want).abs() < 1e-2, "{got} against {want}, {:?}", w.notices);
    assert!(w.notices.iter().any(|n| matches!(n, FilletNotice::Gap { legs, .. } if (legs - 6.5).abs() < 1e-6)), "{:?}", w.notices);
    assert!(!w.notices.iter().any(|n| matches!(n, FilletNotice::SizeHeld { .. })), "{:?}", w.notices);
}

#[test]
fn the_standard_s_limit_holds_past_the_user_s_own_silent_band() {
    // the user's silent band (6) past AWS's 5 mm: a 5.5 mm gap is still refused
    let mut settings = aws();
    settings.tolerances.insert(Deviation::Gap.key().into(), 6.0);
    let p = parts(5.5, 40.0);
    assert!(matches!(weld(&p, &joint(&p, 6.0), &settings), Err(FilletRefusal::GapPastStandard { limit, .. }) if limit == 5.0));
}

#[test]
fn legs_shorter_than_a_gap_within_the_silent_band_never_reach_the_rising_face_and_are_refused() {
    // the user's silent band (5) covers a 4 mm gap under AWS's 5 mm limit: 1 mm legs stay 1 mm and
    // end 3 mm below where the rising face starts
    let mut settings = aws();
    settings.tolerances.insert(Deviation::Gap.key().into(), 5.0);
    let p = parts(4.0, 40.0);
    let got = fillet_weld_between([&p[0], &p[1]], &joint(&p, DEFAULT_REACH_MM), 1.0, &flat(), &settings, Level::C);
    assert!(matches!(got, Err(FilletRefusal::LegPastFace { part: 1, .. })), "{:?}", got.map(|w| w.legs));
}

#[test]
fn an_overlap_builds_on_the_outer_faces_with_a_notice() {
    let p = parts(-0.3, 40.0);
    let w = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
    check(&w, 6.0, "overlap 0.3");
    assert!(matches!(w.notices.as_slice(), [FilletNotice::Overlap { by }] if (by - 0.3).abs() < 1e-6), "{:?}", w.notices);
}

#[test]
fn a_leg_off_its_face_is_refused() {
    // a plate 4 mm high: the leg up it (6) runs off its face
    let p = parts(0.0, 4.0);
    assert!(matches!(weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()), Err(FilletRefusal::LegPastFace { part: 1, .. })));
}

#[test]
fn a_face_ending_at_the_root_is_given_no_legs_that_fit() {
    // a plate 0.15 mm high, less than the 0.2 mm flush mark: no legs to build instead; 3 mm high,
    // legs of 3
    let fits = |h: f64| {
        let p = parts(0.0, h);
        match weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()) {
            Err(FilletRefusal::LegPastFace { part: 1, fits, .. }) => fits,
            got => panic!("{h} high: {:?}", got.map(|w| w.legs)),
        }
    };
    assert_eq!(fits(0.15), None);
    assert!(fits(3.0).is_some_and(|f| (f - 3.0).abs() < 1e-3), "{:?}", fits(3.0));
}

#[test]
fn a_leg_past_its_face_s_oblique_end_is_trimmed_along_it() {
    // a plate turned 30° stands across the 60 mm base and past it, so the joint meets the base's
    // sides obliquely and at one end the leg on the base (6) runs 3 mm past its side (Test_Frame:
    // a mitred tube on a rounded tube's flat): that end is cut along the side, a wedge of
    // tan 30° × legs² / 2 × the section's reach from the plate (legs / 3) less
    let turn = affine::rotation([0.0; 3], [0.0, 0.0, 1.0], 30f64.to_radians()).unwrap();
    let plate = transform_matrix(&cuboid([-4.0, -60.0, 0.0], [4.0, 60.0, 40.0]), turn).unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), plate];
    let j = joint(&p, DEFAULT_REACH_MM);
    let length = 60.0 / 30f64.to_radians().det_cos();
    assert!((Vec3::from(j.path[0]).dist(Vec3::from(j.path[1])) - length).abs() < 1e-6, "{:?}", j.path);
    let w = weld(&p, &j, &iso()).unwrap();
    let v = validity(&w.body);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{v:?}");
    let want = 18.0 * length - 30f64.to_radians().det_tan() * 18.0 * 2.0;
    let got = w.body.volume_at(1e-9).unwrap();
    assert!((got - want).abs() <= 1e-6 * want, "volume {got} against {want}");
}

#[test]
fn a_plate_ending_in_an_acute_edge_at_the_joint_s_end_builds() {
    // the plate's +y end cut upright at 75° to its welded side (a brace mitred in plan,
    // Test_Frame): at that end the plate is a 75° wedge, the weld its whole 40 mm
    let turn = affine::rotation([4.0, 20.0, 0.0], [0.0, 0.0, 1.0], 15f64.to_radians()).unwrap();
    let beyond = transform_matrix(&cuboid([-46.0, 20.0, -10.0], [54.0, 70.0, 60.0]), turn).unwrap();
    let plate = boolean(&cuboid([-4.0, -20.0, 0.0], [4.0, 30.0, 40.0]), &beyond, BoolOp::Cut).unwrap().unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), plate];
    let w = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
    check(&w, 6.0, "acute end");
}

#[test]
fn a_leg_off_its_face_on_a_joint_shorter_than_the_check_s_end_stand_off_is_refused() {
    // a plate 0.3 mm long and 4 mm high (Test_Frame's 0.36 mm slivers): the leg up it (6) runs off
    let p = [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), cuboid([-4.0, -0.15, 0.0], [4.0, 0.15, 4.0])];
    let j = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM)
        .unwrap()
        .into_iter()
        .find(|j| j.kind == JointKind::InsideCorner && p[1].face_plane_normal(j.faces[1].face).unwrap().unwrap().value[0] > 0.5)
        .unwrap();
    assert!(matches!(weld(&p, &j, &iso()), Err(FilletRefusal::LegPastFace { part: 1, .. })));
}

#[test]
fn a_face_too_narrow_to_keep_the_leg_anywhere_is_still_refused() {
    // the turned plate on a base only 3 mm wide: a trim would leave no stretch with the whole leg
    let turn = affine::rotation([0.0; 3], [0.0, 0.0, 1.0], 30f64.to_radians()).unwrap();
    let plate = transform_matrix(&cuboid([-4.0, -60.0, 0.0], [4.0, 60.0, 40.0]), turn).unwrap();
    let p = [cuboid([-30.0, -1.5, -5.0], [30.0, 1.5, 0.0]), plate];
    let j = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM)
        .unwrap()
        .into_iter()
        .find(|j| j.kind == JointKind::InsideCorner && p[1].face_plane_normal(j.faces[1].face).unwrap().unwrap().value[0] > 0.5)
        .unwrap();
    assert!(matches!(weld(&p, &j, &iso()), Err(FilletRefusal::LegPastFace { part: 0, .. })));
}

#[test]
fn a_leg_past_its_rising_face_s_leaning_end_is_trimmed_along_it() {
    // a plate leaning 30° along the joint, its foot cut flat on the base: its side face ends in
    // leaning edges, so at one end the leg up it (6) runs 3.46 mm past its end (Test_Frame: a
    // leaning brace's flat side) and that end is cut along the edge, the same wedge less
    let turn = affine::rotation([0.0; 3], [1.0, 0.0, 0.0], 30f64.to_radians()).unwrap();
    let leaning = transform_matrix(&cuboid([-4.0, -20.0, -20.0], [4.0, 20.0, 60.0]), turn).unwrap();
    let web = boolean(&leaning, &cuboid([-60.0, -60.0, -40.0], [60.0, 60.0, 0.0]), BoolOp::Cut).unwrap().unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), web];
    let j = joint(&p, DEFAULT_REACH_MM);
    let length = 40.0 / 30f64.to_radians().det_cos();
    assert!((Vec3::from(j.path[0]).dist(Vec3::from(j.path[1])) - length).abs() < 1e-6, "{:?}", j.path);
    let w = weld(&p, &j, &iso()).unwrap();
    let v = validity(&w.body);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{v:?}");
    let want = 18.0 * length - 30f64.to_radians().det_tan() * 18.0 * 2.0;
    let got = w.body.volume_at(1e-9).unwrap();
    assert!((got - want).abs() <= 1e-6 * want, "volume {got} against {want}");
}

#[test]
fn an_obtuse_corner_at_a_leaning_plate_s_flat_cut_foot_builds() {
    // the plate leans 34° and its foot is cut flat on the base (a mitred tube end): on its far
    // side the corner opens to 124° and the plate's material at the root is a 56° wedge (Test_Frame)
    let lean = 34f64.to_radians();
    let turn = affine::rotation([0.0; 3], [0.0, 1.0, 0.0], lean).unwrap();
    let leaning = transform_matrix(&cuboid([-4.0, -20.0, -20.0], [4.0, 20.0, 60.0]), turn).unwrap();
    let web = boolean(&leaning, &cuboid([-60.0, -30.0, -40.0], [60.0, 30.0, 0.0]), BoolOp::Cut).unwrap().unwrap();
    let p = [cuboid([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]), web];
    let j = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM)
        .unwrap()
        .into_iter()
        .find(|j| {
            let rising = j.faces.iter().find(|f| f.part == 1);
            rising.is_some_and(|f| p[1].face_plane_normal(f.face).unwrap().unwrap().value[0] < -0.5) && j.kind == JointKind::InsideCorner
        })
        .unwrap();
    let w = weld(&p, &j, &iso()).unwrap_or_else(|e| panic!("{e}"));
    let (got, want) = (w.body.volume_at(1e-9).unwrap(), 6.0 * 6.0 / 2.0 * (90f64.to_radians() + lean).det_sin() * 40.0);
    assert!((got - want).abs() <= 1e-6 * want, "volume {got} against {want}");
}

#[test]
fn a_notch_under_a_leg_between_the_joint_s_ends_is_built_over_w586() {
    // a slot across the base from x 9 to its edge, y 6..8: under the leg on the base (x 4..10),
    // away from the joint's ends and middle. It leaves the joint whole: 18 x 40 = 720 mm3
    let [base, plate] = parts(0.0, 40.0);
    let base = boolean(&base, &cuboid([9.0, 6.0, -1.0], [31.0, 8.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
    let p = [base, plate];
    let w = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
    check(&w, 6.0, "over a slot");
    assert!(w.notices.is_empty(), "{:?}", w.notices);
}

#[test]
fn past_a_notch_the_legs_that_fit_end_on_the_face_s_own_edge_w586() {
    // 1 mm under the plate, legs of 35 on a base 30 wide beside it (x 4..34), a slot in it, y 6..8, to 5 from the
    // plate: the legs that fit are 30, as without the slot (it was 5), and they build, 30 x 30 / 2 x 40 = 18000 mm3.
    // The same up a plate 30 high over the base (z 1..31) with a window in it from z 6 up: 31 from the root
    let legs = |p: &[Body; 2], legs: f64| fillet_weld_between([&p[0], &p[1]], &joint(p, DEFAULT_REACH_MM), legs, &flat(), &iso(), Level::C);
    let [_, tall] = parts(1.0, 60.0);
    let base = cuboid([-30.0, -30.0, -5.0], [34.0, 30.0, 0.0]);
    let slotted = boolean(&base, &cuboid([9.0, 6.0, -6.0], [35.0, 8.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
    let [wide, low] = [cuboid([-30.0, -30.0, -5.0], [60.0, 30.0, 0.0]), cuboid([-4.0, -20.0, 1.0], [4.0, 20.0, 31.0])];
    let windowed = boolean(&low, &cuboid([-5.0, 6.0, 6.0], [5.0, 8.0, 20.0]), BoolOp::Cut).unwrap().unwrap();
    for (what, p, off, want) in [
        ("no slot", [base, tall.clone()], 0, 30.0),
        ("a slot", [slotted, tall], 0, 30.0),
        ("low", [wide.clone(), low], 1, 31.0),
        ("a window", [wide, windowed], 1, 31.0),
    ] {
        match legs(&p, 35.0) {
            Err(FilletRefusal::LegPastFace { part, fits: Some(fits), .. }) => {
                assert!(part == off && (fits - want).abs() < 1e-3, "{what}: {fits} on part {part}");
            }
            got => panic!("{what}: {:?}", got.map(|w| w.legs)),
        }
        check(&legs(&p, want).unwrap_or_else(|e| panic!("{what}: {e}")), want, what);
    }
}

#[test]
fn the_weld_moves_and_turns_with_the_parts() {
    let p = parts(2.0, 40.0);
    let m = affine::rotation([7.0, -3.0, 11.0], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let moved = [transform_matrix(&p[0], m).unwrap(), transform_matrix(&p[1], m).unwrap()];
    let before = weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()).unwrap();
    // the joint along the side that was facing +x, now turned
    let side = joint(&p, DEFAULT_REACH_MM);
    let after_joint =
        find_joints([&moved[0], &moved[1]], DEFAULT_REACH_MM).unwrap().into_iter().find(|j| j.edge == side.edge && j.faces == side.faces).unwrap();
    let after = weld(&moved, &after_joint, &iso()).unwrap();
    check(&after, 8.0, "turned");
    assert_eq!(after.notices.len(), before.notices.len());
    // a point inside the weld before (a third of the legs out from C, mid-run) is inside it after
    let inside = [4.0 + 8.0 / 3.0, 0.0, 8.0 / 3.0];
    assert_eq!(before.body.classify_point(Vec3::from(inside)).unwrap(), PointClass::Inside);
    assert_eq!(after.body.classify_point(Vec3::from(affine::apply_point(&m, inside))).unwrap(), PointClass::Inside);
}

/// A 20 × 6 tab through a 6 mm plate, 3 mm out on top, the slot `c` wider all round.
fn tab_in_slot(c: f64) -> [Body; 2] {
    let plate = cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]);
    let slot = cuboid([-10.0 - c, -3.0 - c, -7.0], [10.0 + c, 3.0 + c, 1.0]);
    [boolean(&plate, &slot, BoolOp::Cut).unwrap().unwrap(), cuboid([-10.0, -3.0, -40.0], [10.0, 3.0, 3.0])]
}

/// The legs-2.5 triangle along the tab's four sides on top (6 + 6 + 20 + 20 long), and at each of its
/// four corners the triangle turned a quarter round the tab's upright edge (Pappus: π/2 × area
/// 3.125 × its centroid 2.5/3 out): 162.5 + 16.362_461_737_446_84.
const RING: f64 = 178.862_461_737_446_84;

#[test]
fn a_tab_through_a_slot_is_welded_round_on_top_in_one_piece() {
    // T264: touching, and across a clearance within the silent band, the four beads on the plate's
    // top are one ring wrapped round the tab's corners; the parts unchanged.
    for c in [0.0, 0.3] {
        let p = tab_in_slot(c);
        let (ra, rb) = (p[0].try_record().unwrap().clone(), p[1].try_record().unwrap().clone());
        let top: Vec<FoundJoint> =
            find_joints([&p[0], &p[1]], DEFAULT_REACH_MM).unwrap().into_iter().filter(|j| j.path.iter().all(|q| q[2].abs() < 1e-6)).collect();
        assert_eq!(top.len(), 4, "clearance {c}: {top:?}");
        let w = fillet_weld_between_joints([&p[0], &p[1]], &top, 2.5, &flat(), &iso(), Level::C).unwrap();
        let v = validity(&w.body);
        assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "clearance {c}: {v:?}");
        let got = w.body.volume_at(1e-9).unwrap();
        assert!((got - RING).abs() <= 1e-6 * RING, "clearance {c}: volume {got} against {RING}");
        assert_eq!(w.body.lumps().unwrap().len(), 1, "clearance {c}: one piece");
        assert!(w.notices.is_empty(), "clearance {c}: {:?}", w.notices);
        assert_eq!((p[0].try_record().unwrap(), p[1].try_record().unwrap()), (&ra, &rb), "clearance {c}: a part changed");
    }
    // one joint alone is the bead fillet_weld_between builds
    let p = tab_in_slot(0.3);
    let side = find_joints([&p[0], &p[1]], DEFAULT_REACH_MM).unwrap().into_iter().find(|j| j.path.iter().all(|q| q[2].abs() < 1e-6)).unwrap();
    let one = fillet_weld_between_joints([&p[0], &p[1]], std::slice::from_ref(&side), 2.5, &flat(), &iso(), Level::C).unwrap();
    let alone = fillet_weld_between([&p[0], &p[1]], &side, 2.5, &flat(), &iso(), Level::C).unwrap();
    assert!((one.body.volume_at(1e-9).unwrap() - alone.body.volume_at(1e-9).unwrap()).abs() < 1e-9);
    assert!(matches!(fillet_weld_between_joints([&p[0], &p[1]], &[], 2.5, &flat(), &iso(), Level::C), Err(FilletRefusal::Invalid(_))));
}

/// A 20 × 8 block standing on a base 5 thick left of x = 0 and 2 thick right of it, the base's
/// right part's top at `right_top`, the block's foot at `foot`; the block's two 8 mm sides along y,
/// over the thick part (x = −10) and over the thin one (x = 10).
fn on_step(right_top: f64, foot: f64) -> ([Body; 2], [FoundJoint; 2]) {
    let left = cuboid([-30.0, -30.0, -5.0], [0.0, 30.0, 0.0]);
    let right = cuboid([0.0, -30.0, right_top - 2.0], [30.0, 30.0, right_top]);
    let base = solidcraft_kernel::boolean(&left, &right, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let block = cuboid([-10.0, -4.0, foot], [10.0, 4.0, foot + 40.0]);
    let joints = find_joints([&base, &block], DEFAULT_REACH_MM).unwrap();
    let side = |x: f64| {
        joints
            .iter()
            .find(|j| j.path.iter().all(|q| (q[0] - x).abs() < 1e-6) && Vec3::from(j.path[0]).dist(Vec3::from(j.path[1])) > 7.9)
            .cloned()
            .unwrap()
    };
    let pair = [side(-10.0), side(10.0)];
    ([base, block], pair)
}

/// Each joint's gap is refused by its own limit: legs 6, the thin side touching (its limit at ISO
/// 5817 level D 0.5 + 0.1 a ≈ 0.92), the thick side 1 mm apart (its limit 1 + 0.3 a ≈ 2.27). The
/// weld builds, both beads grown by the 1 mm past the tighter silent band (0.3 + 0.1 a ≈ 0.72).
#[test]
fn each_joint_s_gap_is_refused_by_its_own_limit() {
    let (p, pair) = on_step(1.0, 1.0);
    let w = fillet_weld_between_joints([&p[0], &p[1]], &pair, 6.0, &flat(), &iso(), Level::C).unwrap();
    assert!((w.legs - 7.0).abs() < 1e-9, "legs {}", w.legs);
    let b = w.body.exact_bounds().unwrap();
    assert!((b.min.x + 17.0).abs() < 1e-6 && (b.max.x - 17.0).abs() < 1e-6, "{b:?}");
}

/// One silent band for the whole weld: legs 2.5, both sides 0.6 apart. The thin side's band
/// (0.3 + 0.1 a ≈ 0.48) is passed, the thick side's (0.5 + 0.2 a ≈ 0.85) is not; both beads grow
/// to 3.1 alike, and that is the size reported.
#[test]
fn one_silent_band_sizes_every_bead_alike() {
    let (p, pair) = on_step(0.0, 0.6);
    let w = fillet_weld_between_joints([&p[0], &p[1]], &pair, 2.5, &flat(), &iso(), Level::C).unwrap();
    assert!((w.legs - 3.1).abs() < 1e-9, "legs {}", w.legs);
    let b = w.body.exact_bounds().unwrap();
    assert!((b.min.x + 13.1).abs() < 1e-6, "the thick side's toe: {b:?}");
    assert!((b.max.x - 13.1).abs() < 1e-6, "the thin side's toe: {b:?}");
    assert!(w.notices.iter().any(|n| matches!(n, FilletNotice::Gap { .. })), "{:?}", w.notices);
}
