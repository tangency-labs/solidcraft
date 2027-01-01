//! Groove welds round an axis (T49): two tubes end to end (bore 40, wall 8), each made by turning
//! its section a whole turn about x. A 60° V with a land 2 and a gap 2, and a square butt with a
//! gap 2, filled flush: the weld's volume against Pappus (2π times the section's centroid radius
//! times its area), the picks in both orders, the parts only read; a tube off the axis, a tube
//! turned only half way, an inside weld, and a tube whose seam is turned about the axis.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, Contour, FaceSurface, FillOptions, face_surface, revolve};

use super::{RevolvedRefusal, revolved_groove_weld};
use crate::weld_groove::{GroovePick, JointPart};

/// A tube turned `turn` about the line through `(0, axis_y)` along x, from its section corners
/// (x along the axis, y the radius) in the XY plane.
fn tube(corners: &[(f64, f64)], axis_y: f64, turn: f64) -> Body {
    let pts: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y + axis_y)).collect();
    let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
    let mut made = revolve(&Plane::XY, &[region], Vec2::new(0.0, axis_y), Vec2::new(1.0, 0.0), turn).unwrap();
    assert_eq!(made.len(), 1);
    made.remove(0)
}

/// The tube of [`tube`] (on the axis, a whole turn) with its seam turned `by` about x: its
/// section drawn in the plane through x that the XY plane turns into.
fn turned_tube(corners: &[(f64, f64)], by: f64) -> Body {
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, by.det_cos(), by.det_sin()) };
    let pts: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
    let mut made = revolve(&plane, &[region], Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), TAU).unwrap();
    assert_eq!(made.len(), 1);
    made.remove(0)
}

/// The bevel's run across the wall: (8 - 2) tan 30°.
fn bevel() -> f64 {
    6.0 * 30.0_f64.to_radians().det_tan()
}

/// Two tubes end to end with a 60° V, a land 2 and a gap 2; the right one's axis `lift` above the
/// left one's, turned `turn`.
fn v_tubes(lift: f64, turn: f64) -> (Body, Body) {
    let o = bevel();
    let left = tube(&[(-30.0, 40.0), (-1.0, 40.0), (-1.0, 42.0), (-1.0 - o, 48.0), (-30.0, 48.0)], 0.0, TAU);
    let right = tube(&[(1.0, 40.0), (30.0, 40.0), (30.0, 48.0), (1.0 + o, 48.0), (1.0, 42.0)], lift, turn);
    (left, right)
}

/// Two tubes end to end with square ends 2 apart.
fn square_tubes() -> (Body, Body) {
    let left = tube(&[(-30.0, 40.0), (-1.0, 40.0), (-1.0, 48.0), (-30.0, 48.0)], 0.0, TAU);
    let right = tube(&[(1.0, 40.0), (30.0, 40.0), (30.0, 48.0), (1.0, 48.0)], 0.0, TAU);
    (left, right)
}

/// The faces of `b` whose surface `keep` takes.
fn faces_where(b: &Body, keep: impl Fn(&FaceSurface) -> bool) -> Vec<usize> {
    (0..b.try_record().unwrap().faces.len()).filter(|&f| face_surface(b, f).as_ref().is_some_and(&keep)).collect()
}

fn cylinder(b: &Body, r: f64) -> usize {
    let got = faces_where(b, |s| matches!(*s, FaceSurface::Cylinder { radius, .. } if (radius - r).abs() < 1e-9));
    assert_eq!(got.len(), 1, "{got:?}");
    got[0]
}

fn plane_at(b: &Body, x: f64) -> usize {
    let got = faces_where(b, |s| matches!(*s, FaceSurface::Plane { point, .. } if (point.x - x).abs() < 1e-9));
    assert_eq!(got.len(), 1, "{got:?}");
    got[0]
}

fn cone(b: &Body) -> usize {
    let got = faces_where(b, |s| matches!(s, FaceSurface::Cone { .. }));
    assert_eq!(got.len(), 1, "{got:?}");
    got[0]
}

fn flush() -> FillOptions {
    FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }
}

/// Pappus: the volume of `corners` (x, radius) turned a whole turn about x.
fn pappus(corners: &[(f64, f64)]) -> f64 {
    let n = corners.len();
    let mut m = 0.0;
    for i in 0..n {
        let ((x0, y0), (x1, y1)) = (corners[i], corners[(i + 1) % n]);
        m += (y0 + y1) * (x0 * y1 - x1 * y0);
    }
    // 2π r_c A, with r_c A = m / 6
    (TAU * m / 6.0).abs()
}

#[test]
fn a_v_groove_between_two_tubes_is_filled_all_the_way_round() {
    let (left, right) = v_tubes(0.0, TAU);
    let before = [left.try_record().unwrap().clone(), right.try_record().unwrap().clone()];
    let (lf, rf) = ([cone(&left), plane_at(&left, -1.0)], [cone(&right), plane_at(&right, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
    let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 48.0) };
    let o = bevel();
    let want = pappus(&[(-1.0 - o, 48.0), (-1.0, 42.0), (-1.0, 40.0), (1.0, 40.0), (1.0, 42.0), (1.0 + o, 48.0)]);
    assert!((want - 10_430.665_950_598).abs() < 1e-6, "{want}");
    for picks in [[&l, &r], [&r, &l]] {
        let got = revolved_groove_weld(picks, &flush()).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
        assert!(got.notes().is_empty(), "{:?}", got.notes());
    }
    assert_eq!([left.try_record().unwrap().clone(), right.try_record().unwrap().clone()], before, "the parts are only read");
}

#[test]
fn a_tube_turned_about_the_axis_gives_the_same_weld() {
    // CodeRabbit on #23817: each toe is read on the section's meridian, wherever the tube's seam is
    let (left, _) = v_tubes(0.0, TAU);
    let o = bevel();
    let corners = [(1.0, 40.0), (30.0, 40.0), (30.0, 48.0), (1.0 + o, 48.0), (1.0, 42.0)];
    let want = pappus(&[(-1.0 - o, 48.0), (-1.0, 42.0), (-1.0, 40.0), (1.0, 40.0), (1.0, 42.0), (1.0 + o, 48.0)]);
    for by in [1.0, 3.0] {
        let right = turned_tube(&corners, by);
        let (lf, rf) = ([cone(&left), plane_at(&left, -1.0)], [cone(&right), plane_at(&right, 1.0)]);
        let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
        let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 48.0) };
        for picks in [[&l, &r], [&r, &l]] {
            let got = revolved_groove_weld(picks, &flush()).unwrap();
            let volume = got.body.volume_at(1e-9).unwrap();
            assert!((volume - want).abs() <= 1e-6 * want, "turned {by}: {volume} != {want}");
        }
    }
}

#[test]
fn square_ends_two_apart_are_filled_by_their_planes_alone() {
    let (left, right) = square_tubes();
    let (lf, rf) = ([plane_at(&left, -1.0)], [plane_at(&right, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
    let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 48.0) };
    let got = revolved_groove_weld([&l, &r], &flush()).unwrap();
    // a ring 2 wide from radius 40 to 48: π (48² - 40²) 2
    let want = PI * (48.0 * 48.0 - 40.0 * 40.0) * 2.0;
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
}

/// H132: a tube 2 mm off one that flares at 60 degrees, a blended face 1 high run out 2: from 1 + 2 + 2/4 = 3.5 back on the tube to
/// 3.5 on along the cone (x 2.75, r 51.031), whose ways meet at the cone's edge, 3.5 and 5.5 off. Between them and the curve
/// (a 60 degree arc drawn aslant) lie 0.37240 of the triangle's 8.33550, 3.10415 mm2 about r 48.6360: 948.593 mm3 over the ring.
#[test]
fn a_blended_face_comes_round_onto_a_steep_cone_h132() {
    let left = square_tubes().0;
    let far = 48.0 + 30.0 * 3.0_f64.sqrt();
    let flared = tube(&[(1.0, 40.0), (31.0, 40.0), (31.0, far), (1.0, 48.0)], 0.0, TAU);
    let end = |b: &Body, x: f64| faces_where(b, |s| matches!(*s, FaceSurface::Plane { point, .. } if (point.x - x).abs() < 1e-9))[0];
    let (lf, rf) = ([end(&left, -1.0)], [end(&flared, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
    let r = GroovePick { part: &flared, faces: &rf, outer: cone(&flared) };
    let options = FillOptions { face: Contour::ConvexBlended { height: 1.0, overlap: 2.0 }, ..flush() };
    let want = PI * (48.0 * 48.0 - 40.0 * 40.0) * 2.0 + 948.593;
    for picks in [[&l, &r], [&r, &l]] {
        let got = revolved_groove_weld(picks, &options).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() <= 1e-5 * want, "{volume} != {want}");
        let bb = got.body.exact_bounds().unwrap();
        assert!((bb.min.x + 4.5).abs() < 1e-3 && (bb.max.x - 2.75).abs() < 1e-3 && (bb.max.y - 51.031).abs() < 1e-3, "{bb:?}");
    }
}

#[test]
fn a_square_butt_welded_from_the_bore_fills_inwards() {
    let (left, right) = square_tubes();
    let (lf, rf) = ([plane_at(&left, -1.0)], [plane_at(&right, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 40.0) };
    let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 40.0) };
    let got = revolved_groove_weld([&l, &r], &flush()).unwrap();
    let want = PI * (48.0 * 48.0 - 40.0 * 40.0) * 2.0;
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
}

#[test]
fn a_tube_off_the_axis_is_named() {
    let (left, right) = v_tubes(0.01, TAU);
    let (lf, rf) = ([cone(&left), plane_at(&left, -1.0)], [cone(&right), plane_at(&right, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
    let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 48.0) };
    let got = revolved_groove_weld([&l, &r], &flush()).unwrap_err();
    assert!(matches!(got, RevolvedRefusal::NotAboutTheAxis { part: JointPart::Right, .. }), "{got:?}");
}

#[test]
fn a_tube_turned_half_way_is_not_built_yet() {
    let (left, right) = v_tubes(0.0, PI);
    let (lf, rf) = ([cone(&left), plane_at(&left, -1.0)], [cone(&right), plane_at(&right, 1.0)]);
    let l = GroovePick { part: &left, faces: &lf, outer: cylinder(&left, 48.0) };
    let r = GroovePick { part: &right, faces: &rf, outer: cylinder(&right, 48.0) };
    let got = revolved_groove_weld([&l, &r], &flush()).unwrap_err();
    assert!(matches!(got, RevolvedRefusal::NotAllRound { part: JointPart::Right, .. }), "{got:?}");
}
