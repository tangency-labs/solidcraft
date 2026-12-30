//! A fillet between two parts that do not quite touch: an 8 mm plate standing on a 5 mm base, legs
//! 6 along its 40 mm side. Touching, a gap within the silent band, a gap past it (legs grown by
//! the whole gap), a gap past the standard's limit (ISO 5817 level D; AWS's 5 mm), an overlap,
//! a leg off its face, a notch under a leg; volumes against (legs² / 2) × 40; the parts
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
    // AWS D1.1 7.21.1: past 1.6 the legs grow by the whole gap, up to 5 mm
    let p = parts(3.0, 40.0);
    check(&weld(&p, &joint(&p, DEFAULT_REACH_MM), &aws()).unwrap(), 9.0, "AWS gap 3");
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
            assert!(e.to_string().contains("past ISO 5817:2023") && e.to_string().contains("level D"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    // AWS: past 5 mm
    let p = parts(5.5, 40.0);
    assert!(matches!(weld(&p, &joint(&p, 6.0), &aws()), Err(FilletRefusal::GapPastStandard { limit, .. }) if limit == 5.0));
}

/// #40780: ISO symbols with AWS D1.1's limits, and the other way round. A 3 mm gap is past ISO 5817
/// level D for these legs and within AWS D1.1's 5 mm: which one decides is the design's choice, not
/// the symbols'. With symbols of a standard that has no limits here it is built, whatever its size
/// within reach, and no document is named.
#[test]
fn the_design_s_limits_judge_the_gap_not_its_symbols() {
    use crate::weld_acceptance::Acceptance;
    let by = |symbols: &str, acceptance| WeldSettings { symbol_standard: symbols.into(), acceptance, ..WeldSettings::default() };
    let p = parts(3.0, 40.0);
    let j = joint(&p, DEFAULT_REACH_MM);
    let aws_limits = by("iso2553_2019_a", Acceptance::AwsD11);
    let w = weld(&p, &j, &aws_limits).unwrap();
    check(&w, 9.0, "ISO symbols, AWS D1.1's limits");
    assert!(matches!(w.notices.as_slice(), [FilletNotice::Gap { band: 1.6, standard, .. }] if standard.starts_with("AWS D1.1")), "{:?}", w.notices);
    let refused = weld(&p, &j, &by("aws_a2_4_2020", Acceptance::Iso5817)).unwrap_err();
    assert!(matches!(refused, FilletRefusal::GapPastStandard { .. }), "{refused:?}");
    assert!(refused.to_string().contains("past ISO 5817:2023") && refused.to_string().contains("level D"), "{refused}");
    let w = weld(&p, &j, &by("jis_z_3021", Acceptance::FromSymbols)).unwrap();
    check(&w, 9.0, "no limits");
    let told = w.notices[0].to_string();
    assert!(!told.contains("ISO") && !told.contains("AWS") && told.contains("from 6.00 to 9.00 mm"), "{told}");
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
fn a_notch_under_a_leg_between_the_joint_s_ends_is_refused() {
    // a slot across the base from x 9 to its edge, y 6..8: under the leg on the base (x 4..10),
    // away from the joint's ends and middle
    let [base, plate] = parts(0.0, 40.0);
    let base = boolean(&base, &cuboid([9.0, 6.0, -1.0], [31.0, 8.0, 1.0]), BoolOp::Cut).unwrap().unwrap();
    let p = [base, plate];
    assert!(matches!(weld(&p, &joint(&p, DEFAULT_REACH_MM), &iso()), Err(FilletRefusal::LegPastFace { part: 0, .. })));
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
