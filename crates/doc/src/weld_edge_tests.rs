//! Edge welds: the cap along a line and along a line and an arc against their closed-form volumes,
//! the flush mark, a corner wrapped round; and the weld on plates standing side by side: the cap
//! read from the stack, a step and a gap within and beyond the tolerance, each refusal, the plates
//! unchanged; the weld along a flush joint found between two plates (as on its picks, following the
//! plates turned, moved and read back; an inside corner or a third part refused).

use std::f64::consts::FRAC_PI_2;

use cad_values::Vec3;
use solidcraft_kernel::{SmlibCheck, box_solid, validity};

use super::*;
use crate::weld::WeldSettings;
use crate::weld_joints::{DEFAULT_REACH_MM, find_joints};
use crate::weld_seam::Turn;
use crate::weld_tolerance::Level;

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!((a - b).abs() <= rel * b.abs(), "{what}: {a} against {b}");
}

/// A circular segment `w` wide and `h` high: its area.
fn segment(w: f64, h: f64) -> f64 {
    let c = w / 2.0;
    let r = (c * c + h * h) / (2.0 * h);
    let th = 2.0 * (c / r).asin();
    r * r / 2.0 * (th - th.sin())
}

fn plate(x0: f64, x1: f64, top: f64) -> Body {
    box_solid(Vec3::new(x0, 0.0, top - 15.0), Vec3::new(x1, 30.0, top)).unwrap()
}

/// The record face a ray straight down at `(x, y)` meets first: a plate's end.
fn end(b: &Body, x: f64, y: f64) -> usize {
    b.face_hits_by_ray([x, y, 100.0], [0.0, 0.0, -1.0]).unwrap()[0].face
}

fn straight(across: [f64; 2], face: EdgeFace) -> EdgeWeld {
    EdgeWeld { start: [3.0, 0.0, 0.0], path: vec![SeamPiece::Line { to: [3.0, 30.0, 0.0] }], normal: [0.0, 0.0, 1.0], across: vec![across], face }
}

#[test]
fn a_convex_cap_along_a_line_is_a_circular_segment_extruded() {
    for (w, h) in [(6.0, 1.5), (2.0, 0.5), (6.0, 3.0), (20.0, 1.0)] {
        let e = edge_weld(&straight([-w / 2.0, w / 2.0], EdgeFace::Convex { height: h })).unwrap();
        check(&e.body, "cap");
        close(volume(&e.body), segment(w, h) * 30.0, 1e-9, "cap volume");
        assert!(e.notices.is_empty());
    }
}

#[test]
fn a_flush_edge_weld_is_a_mark_flush_mark_thick() {
    let e = edge_weld(&straight([-3.0, 3.0], EdgeFace::Flush)).unwrap();
    check(&e.body, "flush");
    close(volume(&e.body), 6.0 * FLUSH_MARK * 30.0, 1e-9, "flush volume");
}

#[test]
fn a_cap_along_a_line_then_an_arc_follows_the_path() {
    // the arc turns left about +z round (-10, 30): radius 10, a quarter turn; the cap's centroid
    // lies on the path, so the arc's part is the segment turned at radius 10 (Pappus)
    let weld = EdgeWeld {
        start: [0.0, 0.0, 0.0],
        path: vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Arc { center: [-10.0, 30.0, 0.0], to: [-10.0, 40.0, 0.0], turn: Turn::Left }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face: EdgeFace::Convex { height: 1.5 },
    };
    let e = edge_weld(&weld).unwrap();
    check(&e.body, "line + arc");
    close(volume(&e.body), segment(6.0, 1.5) * (30.0 + 10.0 * FRAC_PI_2), 1e-9, "line + arc volume");
    assert!(e.notices.is_empty(), "{:?}", e.notices);
}

#[test]
fn a_cap_wraps_round_a_corner_with_a_notice() {
    // up +y, then turning right along +x: the cap turned about the corner on its outer side
    let weld = EdgeWeld {
        start: [0.0, 0.0, 0.0],
        path: vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Line { to: [30.0, 30.0, 0.0] }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face: EdgeFace::Convex { height: 1.5 },
    };
    let e = edge_weld(&weld).unwrap();
    check(&e.body, "corner");
    assert!(matches!(e.notices[..], [EdgeNotice::Path(SeamNotice::Corner { joint: 1, .. })]), "{:?}", e.notices);
    // two straight caps share at most their overlap at the corner, a w x w x h box; the wrap adds
    // at most a quarter of the segment turned at w / 2
    let two = 2.0 * segment(6.0, 1.5) * 30.0;
    let v = volume(&e.body);
    assert!(v > two - 6.0 * 6.0 * 1.5 && v < two + segment(6.0, 1.5) * 3.0 * FRAC_PI_2, "{v} against {two}");
}

#[test]
fn an_arc_tighter_than_the_cap_is_refused() {
    let weld = EdgeWeld {
        start: [0.0, 0.0, 0.0],
        path: vec![SeamPiece::Arc { center: [-2.0, 0.0, 0.0], to: [-2.0, 2.0, 0.0], turn: Turn::Left }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face: EdgeFace::Convex { height: 1.0 },
    };
    assert!(matches!(edge_weld(&weld), Err(EdgeRefusal::ArcTighterThanCap { piece: 0 })));
}

#[test]
fn bad_input_is_refused() {
    assert!(matches!(edge_weld(&straight([1.0, 1.0], EdgeFace::Flush)), Err(EdgeRefusal::Invalid(_))));
    assert!(matches!(edge_weld(&straight([-1.0, 1.0], EdgeFace::Convex { height: 0.0 })), Err(EdgeRefusal::Invalid(_))));
    let mut w = straight([-1.0, 1.0], EdgeFace::Flush);
    w.normal = [0.0; 3];
    assert!(matches!(edge_weld(&w), Err(EdgeRefusal::Invalid(_))));
}

/// The weld along the seam between plates at x 0..3 and 3..6 (ends at z 0 and `second`), and the
/// plates, compared before and after.
fn on_two(second: f64, gap: f64, face: Option<EdgeFace>) -> Result<Edge> {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0 + gap, 6.0 + gap, second));
    let (ra, rb) = (a.record().clone(), b.record().clone());
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 4.5 + gap, 15.0) }];
    let got = edge_weld_on(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], face, &WeldSettings::default(), Level::C);
    assert_eq!(a.record(), &ra, "plate 1 changed");
    assert_eq!(b.record(), &rb, "plate 2 changed");
    got
}

#[test]
fn the_weld_on_two_plates_spans_the_stack_at_a_quarter_of_its_width() {
    let e = on_two(0.0, 0.0, None).unwrap();
    check(&e.body, "on two plates");
    close(volume(&e.body), segment(6.0, 1.5) * 30.0, 1e-9, "cap over the stack");
    assert!(e.notices.is_empty(), "{:?}", e.notices);
    let bb = e.body.exact_bounds().unwrap();
    assert!(bb.min.x.abs() < 1e-6 && (bb.max.x - 6.0).abs() < 1e-6, "toes at x 0 and 6: {bb:?}");
}

#[test]
fn three_plates_take_one_cap() {
    let (a, b, c) = (plate(0.0, 1.0, 0.0), plate(1.0, 2.0, 0.0), plate(2.0, 3.0, 0.0));
    let plates = [
        EdgePlate { body: &a, end: end(&a, 0.5, 15.0) },
        EdgePlate { body: &b, end: end(&b, 1.5, 15.0) },
        EdgePlate { body: &c, end: end(&c, 2.5, 15.0) },
    ];
    let e = edge_weld_on(&plates, [0.0, 0.0, 0.0], &[SeamPiece::Line { to: [0.0, 30.0, 0.0] }], None, &WeldSettings::default(), Level::C).unwrap();
    close(volume(&e.body), segment(3.0, 0.75) * 30.0, 1e-9, "three plates");
}

#[test]
fn ends_apart_within_the_tolerance_are_flush() {
    let e = on_two(-0.05, 0.0, None).unwrap();
    assert!(e.notices.is_empty(), "{:?}", e.notices);
}

#[test]
fn a_step_less_than_the_cap_is_filled_with_a_notice() {
    let e = on_two(-0.8, 0.0, None).unwrap();
    check(&e.body, "step");
    // ISO 5817 row 3.1 at level C on 3 thick plates: 0.2 + 0.15 t = 0.65 silent; level D's 0.95 not passed
    assert!(matches!(e.notices[..], [EdgeNotice::Step { by, outside: None }] if (by - 0.8).abs() < 1e-9), "{:?}", e.notices);
    // the cap stands on the lower end and never runs into the higher plate
    let higher = plate(0.0, 3.0, 0.0);
    let into = solidcraft_kernel::boolean(&e.body, &higher, BoolOp::Intersect).unwrap();
    assert!(into.is_none_or(|b| volume(&b) < 1e-9), "the cap runs into the higher plate");
}

#[test]
fn a_step_past_level_d_names_the_standard() {
    let e = on_two(-1.0, 0.0, None).unwrap();
    assert!(matches!(e.notices[..], [EdgeNotice::Step { outside: Some(s), .. }] if s.contains("ISO 5817")), "{:?}", e.notices);
}

#[test]
fn a_gap_within_a_tenth_of_the_thinner_plate_is_silent() {
    let e = on_two(0.0, 0.2, None).unwrap();
    assert!(e.notices.is_empty(), "{:?}", e.notices);
}

#[test]
fn plates_reaching_into_each_other_give_a_notice() {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(2.7, 5.7, 0.0));
    let plates = [EdgePlate { body: &a, end: end(&a, 1.0, 15.0) }, EdgePlate { body: &b, end: end(&b, 5.0, 15.0) }];
    let e = edge_weld_on(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], None, &WeldSettings::default(), Level::C).unwrap();
    check(&e.body, "overlap");
    assert!(matches!(e.notices[..], [EdgeNotice::Overlap { by }] if (by - 0.3).abs() < 1e-9), "{:?}", e.notices);
}

#[test]
fn a_leaning_end_gives_a_notice() {
    // plate 2 turned 2 degrees about the y axis through the middle of its end
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let th = 2.0_f64.to_radians();
    let (c, s) = (th.cos(), th.sin());
    let turn = [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [4.5 - 4.5 * c, 0.0, 4.5 * s, 1.0]];
    let b = solidcraft_kernel::transform_matrix(&b, turn).unwrap();
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 4.5, 15.0) }];
    let e = edge_weld_on(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], None, &WeldSettings::default(), Level::C).unwrap();
    check(&e.body, "leaning end");
    assert!(e.notices.iter().any(|n| matches!(n, EdgeNotice::Tilt { degrees } if (degrees - 2.0).abs() < 1e-6)), "{:?}", e.notices);
}

#[test]
fn a_stack_that_widens_along_the_path_takes_each_width_with_a_notice() {
    // plate 2 is 3 wide for y below 10 and 3.5 wide above; the path turns into its second piece at 15
    let a = plate(0.0, 3.0, 0.0);
    let near = box_solid(Vec3::new(3.0, 0.0, -15.0), Vec3::new(6.0, 10.0, 0.0)).unwrap();
    let wide = box_solid(Vec3::new(3.0, 10.0, -15.0), Vec3::new(6.5, 30.0, 0.0)).unwrap();
    let b = solidcraft_kernel::union_all(&[&near, &wide]).unwrap();
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 4.5, 5.0) }];
    let path = [SeamPiece::Line { to: [3.0, 15.0, 0.0] }, SeamPiece::Line { to: [3.0, 30.0, 0.0] }];
    let e = edge_weld_on(&plates, [3.0, 0.0, 0.0], &path, None, &WeldSettings::default(), Level::C).unwrap();
    check(&e.body, "widening");
    assert!(matches!(e.notices[..], [EdgeNotice::Drift { by }] if (by - 0.5).abs() < 1e-9), "{:?}", e.notices);
    close(volume(&e.body), segment(6.0, 1.5) * 15.0 + segment(6.5, 1.5) * 15.0, 1e-9, "each piece its own width");
}

/// Plate 2 as `near` for y below 10 and `beyond` above, on a path that turns into its second piece at 15.
fn on_two_changing(near: Body, beyond: Body) -> Result<Edge> {
    let a = plate(0.0, 3.0, 0.0);
    let b = solidcraft_kernel::union_all(&[&near, &beyond]).unwrap();
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 5.5, 5.0) }];
    let path = [SeamPiece::Line { to: [3.0, 15.0, 0.0] }, SeamPiece::Line { to: [3.0, 30.0, 0.0] }];
    edge_weld_on(&plates, [3.0, 0.0, 0.0], &path, None, &WeldSettings::default(), Level::C)
}

#[test]
fn a_gap_that_opens_along_the_path_is_checked_where_it_opens() {
    // touching at the start, 2 apart from y 10: past the 1.5 cap
    let near = box_solid(Vec3::new(3.0, 0.0, -15.0), Vec3::new(6.0, 10.0, 0.0)).unwrap();
    let beyond = box_solid(Vec3::new(5.0, 10.0, -15.0), Vec3::new(6.0, 30.0, 0.0)).unwrap();
    let got = on_two_changing(near, beyond);
    assert!(matches!(got, Err(EdgeRefusal::GapTooWide { gap, .. }) if (gap - 2.0).abs() < 1e-9), "{:?}", got.map(|e| e.notices));
}

#[test]
fn an_end_that_falls_along_the_path_is_checked_where_it_falls() {
    // 0.8 below at the start (filled), 3.2 below from y 10: past the 1.5 cap
    let near = box_solid(Vec3::new(3.0, 0.0, -15.8), Vec3::new(6.0, 10.0, -0.8)).unwrap();
    let beyond = box_solid(Vec3::new(3.0, 10.0, -15.8), Vec3::new(6.0, 30.0, -3.2)).unwrap();
    let got = on_two_changing(near, beyond);
    assert!(matches!(got, Err(EdgeRefusal::EndsApart { step }) if (step - 3.2).abs() < 1e-9), "{:?}", got.map(|e| e.notices));
}

#[test]
fn a_step_past_the_cap_is_refused() {
    assert!(matches!(on_two(-3.0, 0.0, None), Err(EdgeRefusal::NotAlongside { .. } | EdgeRefusal::EndsApart { .. })));
    assert!(matches!(on_two(-1.0, 0.0, Some(EdgeFace::Flush)), Err(EdgeRefusal::EndsApart { .. })));
}

#[test]
fn a_gap_is_bridged_with_a_notice_and_refused_past_the_cap() {
    let e = on_two(0.0, 0.5, None).unwrap();
    check(&e.body, "gap");
    assert!(matches!(e.notices[..], [EdgeNotice::Gap { by }] if (by - 0.5).abs() < 1e-9), "{:?}", e.notices);
    assert!(matches!(on_two(0.0, 0.5, Some(EdgeFace::Flush)), Err(EdgeRefusal::GapTooWide { .. })));
    assert!(matches!(on_two(0.0, 2.0, Some(EdgeFace::Convex { height: 1.0 })), Err(EdgeRefusal::GapTooWide { .. })));
}

#[test]
fn one_plate_is_refused() {
    let a = plate(0.0, 3.0, 0.0);
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }];
    assert!(matches!(
        edge_weld_on(&plates, [0.0, 0.0, 0.0], &[SeamPiece::Line { to: [0.0, 30.0, 0.0] }], None, &WeldSettings::default(), Level::C),
        Err(EdgeRefusal::OnePlate)
    ));
}

/// The joint `find_joints` finds between the two parts whose run's middle is `mid`.
fn found_at(parts: [&Body; 2], mid: [f64; 3]) -> FoundJoint {
    find_joints(parts, DEFAULT_REACH_MM)
        .unwrap()
        .into_iter()
        .find(|j| (0..3).all(|i| ((j.path[0][i] + j.path[1][i]) / 2.0 - mid[i]).abs() < 1e-6))
        .unwrap()
}

#[test]
fn the_weld_on_a_flush_joint_found_between_two_plates_is_the_one_on_its_picks() {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let found = edge_weld_found([&a, &b], &found_at([&a, &b], [3.0, 15.0, 0.0]), None, &WeldSettings::default(), Level::C).unwrap();
    let picked = on_two(0.0, 0.0, None).unwrap();
    check(&found.body, "found");
    close(volume(&found.body), volume(&picked.body), 1e-9, "found against picked");
    assert!(found.notices.is_empty(), "{:?}", found.notices);
}

/// T216: the weld on the joint found between two plates, both turned 37° about (1, 2, 3), moved by
/// (10, -20, 5) and read back from their records, is the weld here moved.
#[test]
fn the_weld_on_a_found_joint_follows_the_plates_turned_and_read_back() {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let m = solidcraft_kernel::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let m = [m[0], m[1], m[2], [m[3][0] + 10.0, m[3][1] - 20.0, m[3][2] + 5.0, 1.0]];
    let moved = |p: &Body| Body::from_record(solidcraft_kernel::transform_matrix(p, m).unwrap().record().clone()).unwrap();
    let weld = |a: &Body, b: &Body, mid: [f64; 3]| edge_weld_found([a, b], &found_at([a, b], mid), None, &WeldSettings::default(), Level::C).unwrap();
    let here = weld(&a, &b, [3.0, 15.0, 0.0]);
    let there = weld(&moved(&a), &moved(&b), solidcraft_kernel::affine::apply_point(&m, [3.0, 15.0, 0.0]));
    close(volume(&there.body), volume(&here.body), 1e-9, "moved");
    let (p, q) = (moved(&here.body).exact_bounds().unwrap(), there.body.exact_bounds().unwrap());
    for (u, v) in [(p.min, q.min), (p.max, q.max)] {
        assert!((u.x - v.x).abs() < 1e-6 && (u.y - v.y).abs() < 1e-6 && (u.z - v.z).abs() < 1e-6, "{p:?} against {q:?}");
    }
}

#[test]
fn an_inside_corner_or_a_joint_naming_a_third_part_is_refused() {
    // a plate standing on another: an inside corner, a fillet's joint
    let base = box_solid(Vec3::new(-20.0, 0.0, -5.0), Vec3::new(20.0, 30.0, 0.0)).unwrap();
    let stem = plate(-1.5, 1.5, 15.0);
    let corner = found_at([&base, &stem], [1.5, 15.0, 0.0]);
    assert_eq!(corner.kind, JointKind::InsideCorner);
    let got = edge_weld_found([&base, &stem], &corner, None, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(EdgeRefusal::Invalid(_))), "{got:?}");
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let mut joint = found_at([&a, &b], [3.0, 15.0, 0.0]);
    joint.faces[1].part = 2;
    let got = edge_weld_found([&a, &b], &joint, None, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(EdgeRefusal::Invalid(_))), "{got:?}");
}

#[test]
fn a_flush_joint_round_a_bend_is_refused() {
    // T347: the weld's path is the run's straight chord, which round a bend would cut inside the
    // seam: a flush joint carrying an arc is refused.
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let mut bend = found_at([&a, &b], [3.0, 15.0, 0.0]);
    bend.arc = Some(solidcraft_kernel::RunArc { centre: [3.0, 15.0, -13.0], axis: [1.0, 0.0, 0.0], radius: 13.0, sweep: FRAC_PI_2 });
    let got = edge_weld_found([&a, &b], &bend, None, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(EdgeRefusal::Invalid(_))), "{got:?}");
}

/// T344: a concave face dips its depth in the middle and stands `FLUSH_MARK` thick there: along a
/// line, along a line and an arc (its section is symmetric about the path, so Pappus holds), and
/// round a corner, where it wraps as a convex cap does; a depth of zero is refused.
#[test]
fn a_concave_cap_dips_its_depth_in_the_middle() {
    let area = 6.0 * (1.0 + FLUSH_MARK) - segment(6.0, 1.0);
    let e = edge_weld(&straight([-3.0, 3.0], EdgeFace::Concave { depth: 1.0 })).unwrap();
    check(&e.body, "concave");
    close(volume(&e.body), area * 30.0, 1e-9, "concave volume");
    let bb = e.body.exact_bounds().unwrap();
    assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 1.2).abs() < 1e-9, "toes 1.2 high: {bb:?}");
    let along = |path: Vec<SeamPiece>| {
        edge_weld(&EdgeWeld { start: [0.0; 3], path, normal: [0.0, 0.0, 1.0], across: vec![[-3.0, 3.0]], face: EdgeFace::Concave { depth: 1.0 } })
    };
    let arc = along(vec![
        SeamPiece::Line { to: [0.0, 30.0, 0.0] },
        SeamPiece::Arc { center: [-10.0, 30.0, 0.0], to: [-10.0, 40.0, 0.0], turn: Turn::Left },
    ])
    .unwrap();
    check(&arc.body, "concave line + arc");
    close(volume(&arc.body), area * (30.0 + 10.0 * FRAC_PI_2), 1e-9, "concave line + arc volume");
    let corner = along(vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Line { to: [30.0, 30.0, 0.0] }]).unwrap();
    check(&corner.body, "concave corner");
    let (two, v) = (2.0 * area * 30.0, volume(&corner.body));
    assert!(v > two - 6.0 * 6.0 * 1.2 && v < two + area * 3.0 * FRAC_PI_2, "{v} against {two}");
    assert!(matches!(edge_weld(&straight([-1.0, 1.0], EdgeFace::Concave { depth: 0.0 })), Err(EdgeRefusal::Invalid(_))));
}

/// T344: shaped ends. A tapered flush mark loses the wedge above a 45° ramp as long as the mark is
/// thick at each tapered end; a rounded one ends in half discs, half its width long; a rounded
/// convex cap ends in the halves of the cap turned round its middle (the solid of revolution of
/// the segment, in closed form). Every shape stays within the path; a path too short for its ends
/// and a shaped end on an arc are refused.
#[test]
fn tapered_and_rounded_ends_shape_the_cap_within_its_path() {
    let shaped = |face: EdgeFace, ends: [EdgeEnd; 2]| {
        let weld = straight([-3.0, 3.0], face);
        let e = edge_weld_shaped(&weld, ends).unwrap();
        check(&e.body, "shaped");
        let bb = e.body.exact_bounds().unwrap();
        assert!(bb.min.y > -1e-9 && bb.max.y < 30.0 + 1e-9, "within the path: {bb:?}");
        volume(&e.body)
    };
    let mark = 6.0 * FLUSH_MARK;
    // the wedge over a ramp as long as the mark is thick: half the mark's section times its thickness
    let wedge = mark * FLUSH_MARK / 2.0;
    close(shaped(EdgeFace::Flush, [EdgeEnd::Taper, EdgeEnd::Square]), mark * 30.0 - wedge, 1e-9, "one taper");
    close(shaped(EdgeFace::Flush, [EdgeEnd::Taper; 2]), mark * 30.0 - 2.0 * wedge, 1e-9, "two tapers");
    close(shaped(EdgeFace::Flush, [EdgeEnd::Round; 2]), mark * 24.0 + std::f64::consts::PI * 9.0 * FLUSH_MARK, 1e-9, "two half discs");
    // the segment 6 wide and 1.5 high turned a whole turn about its middle
    let (c, h) = (3.0_f64, 1.5_f64);
    let r = (c * c + h * h) / (2.0 * h);
    let k = r - h;
    let dome = 2.0 * std::f64::consts::PI / 3.0 * (r.powi(3) - k.powi(3)) - std::f64::consts::PI * k * c * c;
    close(shaped(EdgeFace::Convex { height: h }, [EdgeEnd::Round; 2]), segment(6.0, h) * 24.0 + dome, 1e-9, "two rounded convex ends");

    let short = EdgeWeld { path: vec![SeamPiece::Line { to: [3.0, 5.0, 0.0] }], ..straight([-3.0, 3.0], EdgeFace::Flush) };
    assert!(matches!(edge_weld_shaped(&short, [EdgeEnd::Round; 2]), Err(EdgeRefusal::EndTooShort { .. })));
    let arc = EdgeWeld {
        start: [0.0; 3],
        path: vec![SeamPiece::Arc { center: [-10.0, 0.0, 0.0], to: [-10.0, 10.0, 0.0], turn: Turn::Left }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face: EdgeFace::Flush,
    };
    assert!(matches!(edge_weld_shaped(&arc, [EdgeEnd::Taper, EdgeEnd::Square]), Err(EdgeRefusal::Invalid(_))));

    // a rounded end with no straight rest (a 6 wide cap on a line 3 long): the half round alone,
    // half the segment's solid of revolution
    let stub = EdgeWeld { path: vec![SeamPiece::Line { to: [3.0, 3.0, 0.0] }], ..straight([-3.0, 3.0], EdgeFace::Convex { height: h }) };
    let e = edge_weld_shaped(&stub, [EdgeEnd::Round, EdgeEnd::Square]).unwrap();
    check(&e.body, "half round alone");
    close(volume(&e.body), dome / 2.0, 1e-9, "half round alone");
}

/// #27530 review: a shaped end is cut from the piece at its end only. Along (0, 0) → (0, 30) →
/// (1, 30) → (1, 0), a flush mark 0.4 wide, the rounded start's cutter reaches the return leg's
/// end; that leg keeps its whole length: the weld loses the start's last 0.2 and gains a half disc.
#[test]
fn a_shaped_end_never_cuts_another_piece_of_the_path() {
    let weld = EdgeWeld {
        start: [0.0; 3],
        path: vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Line { to: [1.0, 30.0, 0.0] }, SeamPiece::Line { to: [1.0, 0.0, 0.0] }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-0.2, 0.2]],
        face: EdgeFace::Flush,
    };
    let square = volume(&edge_weld(&weld).unwrap().body);
    let e = edge_weld_shaped(&weld, [EdgeEnd::Round, EdgeEnd::Square]).unwrap();
    check(&e.body, "rounded start");
    let half_disc = std::f64::consts::PI * 0.2 * 0.2 / 2.0 * FLUSH_MARK;
    close(volume(&e.body), square - 0.4 * 0.2 * FLUSH_MARK + half_disc, 1e-9, "only the start shaped");
}

/// #27530 review: a concave face deeper than half the cap's width would cross the cap's sides:
/// refused with the depth that fits; a half circle (depth half the width) builds.
#[test]
fn a_concave_face_deeper_than_half_the_width_is_refused() {
    let got = edge_weld(&straight([-0.5, 0.5], EdgeFace::Concave { depth: 1.0 }));
    assert!(matches!(got, Err(EdgeRefusal::ConcaveTooDeep { depth, fits }) if (depth - 1.0).abs() < 1e-12 && (fits - 0.5).abs() < 1e-12), "{got:?}");
    let e = edge_weld(&straight([-1.0, 1.0], EdgeFace::Concave { depth: 1.0 })).unwrap();
    check(&e.body, "half circle");
    close(volume(&e.body), (2.0 * (1.0 + FLUSH_MARK) - std::f64::consts::PI / 2.0) * 30.0, 1e-9, "half circle");
}

/// T344: on a flush joint found between two plates, the other side is the plates' far ends (z -15):
/// the same weld laid there, facing down; both sides give one weld on each, the arrow side first.
/// A plate whose far end is not flat has no other side.
#[test]
fn the_other_side_of_a_found_joint_is_the_plates_far_ends() {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let on = |a: &Body, b: &Body, side: EdgeSide| {
        let joint = found_at([a, b], [3.0, 15.0, 0.0]);
        edge_weld_found_as([a, b], &joint, &EdgeAsked { side, ..EdgeAsked::default() }, &WeldSettings::default(), Level::C)
    };
    let other = on(&a, &b, EdgeSide::Other).unwrap();
    assert_eq!(other.len(), 1);
    check(&other[0].body, "other side");
    close(volume(&other[0].body), segment(6.0, 1.5) * 30.0, 1e-9, "other side volume");
    let bb = other[0].body.exact_bounds().unwrap();
    assert!((bb.max.z + 15.0).abs() < 1e-6 && (bb.min.z + 16.5).abs() < 1e-6, "under the far ends: {bb:?}");
    let both = on(&a, &b, EdgeSide::Both).unwrap();
    assert_eq!(both.len(), 2);
    assert!(both[0].body.exact_bounds().unwrap().min.z > -1e-6, "the arrow side first");
    // plate b's far end with a round bar along y under its middle
    let round = solidcraft_kernel::cylinder(Vec3::new(4.5, 0.0, -15.0), Vec3::new(0.0, 1.0, 0.0), 1.0, 30.0).unwrap();
    let b_round = solidcraft_kernel::union_all(&[&b, &round]).unwrap();
    let got = on(&a, &b_round, EdgeSide::Other);
    assert!(matches!(got, Err(EdgeRefusal::NoOtherSide { plate: 1 })), "{:?}", got.map(|w| w.len()));
}
