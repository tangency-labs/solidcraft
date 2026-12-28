//! Stud welds: the proposed collars against ISO 13918's table and the proportions; the collar
//! against its revolved volume; the same collar from the foot edge, the side face and a point; a
//! foot within and beyond the tolerance off the face, a leaning stud; the parts unchanged.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::Vec3;
use solidcraft_kernel::{SmlibCheck, box_solid, cylinder, validity};

use super::*;
use crate::weld::WeldSettings;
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

/// The collar's volume by Pappus, its outside the circle `stud_weld` draws, integrated finely.
fn collar_volume(d: f64, c: StudCollar) -> f64 {
    let (r, ro, h) = (d / 2.0, c.outer / 2.0, c.height);
    let w = ro - r;
    // z at radius rho on the arc
    let z = |rho: f64| -> f64 {
        if w < h {
            let cc = (ro * ro - r * r - h * h) / (2.0 * w);
            let rad = ro - cc;
            (rad * rad - (rho - cc).det_powi(2)).max(0.0).sqrt()
        } else {
            let k = (h * h - w * w) / (2.0 * h);
            let rad = h - k;
            k + (rad * rad - (rho - r).det_powi(2)).max(0.0).sqrt()
        }
    };
    let n = 200_000;
    let step = w / f64::from(n);
    // Simpson's rule on 2 pi rho z(rho)
    let f = |i: u32| {
        let rho = r + step * f64::from(i);
        2.0 * PI * rho * z(rho)
    };
    let mut sum = f(0) + f(n);
    for i in 1..n {
        sum += f(i) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * step / 3.0
}

#[test]
fn the_proposed_collar_follows_iso_13918_for_drawn_arc_studs() {
    let c = |d: f64| proposed_collar(d, StudProcess::DrawnArc);
    assert_eq!(c(10.0), StudCollar { outer: 13.0, height: 4.0 });
    assert_eq!(c(14.6), StudCollar { outer: 18.5, height: 6.0 });
    let mid = c(11.0);
    close(mid.outer, 14.5, 1e-12, "between 10 and 12");
    close(mid.height, 4.5, 1e-12, "between 10 and 12");
    let big = c(20.0);
    close(big.outer, 21.0 * 20.0 / 16.0, 1e-12, "past the table");
    close(big.height, 7.0 * 20.0 / 16.0, 1e-12, "past the table");
    let small = c(3.0);
    close(small.outer, 4.25, 1e-12, "below the table");
    close(small.height, 2.0, 1e-12, "below the table");
    assert_eq!(proposed_collar(10.0, StudProcess::ShortCycle), StudCollar { outer: 1.15 * 10.0, height: 0.15 * 10.0 });
    assert_eq!(proposed_collar(10.0, StudProcess::TipIgnition), StudCollar { outer: 1.05 * 10.0, height: 0.05 * 10.0 });
}

#[test]
fn a_collar_is_its_profile_revolved() {
    for (d, process) in
        [(10.0, StudProcess::DrawnArc), (6.0, StudProcess::DrawnArc), (16.0, StudProcess::ShortCycle), (8.0, StudProcess::TipIgnition)]
    {
        let collar = proposed_collar(d, process);
        let body = stud_weld(&StudWeld { at: [1.0, 2.0, 3.0], axis: [0.0, 0.0, 1.0], diameter: d, collar }).unwrap();
        check(&body, "collar");
        close(volume(&body), collar_volume(d, collar), 1e-7, "collar volume");
        let bb = body.exact_bounds().unwrap();
        close(bb.max.x - bb.min.x, collar.outer, 1e-9, "collar width");
        close(bb.max.z - bb.min.z, collar.height, 1e-9, "collar height");
    }
    // a wide flat collar: its arc centred on the stud's side line
    let collar = StudCollar { outer: 20.0, height: 1.0 };
    let body = stud_weld(&StudWeld { at: [0.0; 3], axis: [0.0, 0.0, 1.0], diameter: 10.0, collar }).unwrap();
    check(&body, "flat collar");
    close(volume(&body), collar_volume(10.0, collar), 1e-7, "flat collar volume");
}

/// A row of studs is one collar moved: the second's volume is the closed form, its box round its own
/// place and axis (a stud along x, its collar standing from x = 50).
#[test]
fn a_second_stud_s_collar_is_the_first_moved() {
    let _repeats = weld_repeat::Repeats::start();
    let collar = StudCollar { outer: 14.0, height: 3.0 };
    let build = |at: [f64; 3], axis: [f64; 3]| stud_weld(&StudWeld { at, axis, diameter: 10.0, collar }).unwrap();
    let first = build([0.0; 3], [0.0, 0.0, 1.0]);
    let second = build([50.0, 5.0, 0.0], [1.0, 0.0, 0.0]);
    assert_eq!(second.face_count(), first.face_count());
    close(volume(&second), collar_volume(10.0, collar), 1e-6, "the moved collar");
    let bb = second.exact_bounds().unwrap();
    let off = [bb.min.x - 50.0, bb.max.x - 53.0, bb.min.y + 2.0, bb.max.y - 12.0, bb.min.z + 7.0, bb.max.z - 7.0];
    assert!(off.iter().all(|d| d.abs() < 1e-6), "{bb:?}");
}

#[test]
fn a_collar_no_wider_than_the_stud_is_refused() {
    let w = StudWeld { at: [0.0; 3], axis: [0.0, 0.0, 1.0], diameter: 10.0, collar: StudCollar { outer: 10.0, height: 1.0 } };
    assert!(matches!(stud_weld(&w), Err(StudRefusal::Invalid(_))));
}

/// A plate's top at z 0 and a stud of diameter 10 standing at `foot` (its base's height) on it.
fn scene(foot: f64) -> (Body, Body) {
    let plate = box_solid(Vec3::new(-15.0, -15.0, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let stud = cylinder(Vec3::new(0.0, 0.0, foot), Vec3::new(0.0, 0.0, 1.0), 5.0, 14.0).unwrap();
    (plate, stud)
}

fn top(b: &Body) -> usize {
    b.face_hits_by_ray([10.0, 10.0, 100.0], [0.0, 0.0, -1.0]).unwrap()[0].face
}

fn foot_edge(stud: &Body, z: f64) -> usize {
    stud.edges(0.01).unwrap().iter().find(|e| (e.mid.z - z).abs() < 1e-6).unwrap().index
}

fn side(stud: &Body) -> usize {
    stud.face_hits_by_ray([20.0, 0.0, 7.0], [-1.0, 0.0, 0.0]).unwrap()[0].face
}

#[test]
fn the_collar_is_the_same_from_the_foot_edge_the_side_face_and_a_point() {
    let (plate, stud) = scene(0.0);
    let (rp, rs) = (plate.try_record().unwrap().clone(), stud.try_record().unwrap().clone());
    let want = collar_volume(10.0, StudCollar { outer: 13.0, height: 4.0 });
    let face = top(&plate);
    let from_edge =
        stud_site_from_edge(&stud, foot_edge(&stud, 0.0), &plate, face, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
    let from_side = stud_site_from_side(&stud, side(&stud), &plate, face, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
    let at_point = stud_site_at_point(&plate, face, [0.0, 0.0, 0.0], 10.0, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
    for (s, what) in [(&from_edge, "edge"), (&from_side, "side"), (&at_point, "point")] {
        check(&s.body, what);
        close(volume(&s.body), want, 1e-7, what);
        assert!(s.notices.is_empty(), "{what}: {:?}", s.notices);
        let bb = s.body.exact_bounds().unwrap();
        assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 4.0).abs() < 1e-9, "{what}: {bb:?}");
    }
    assert_eq!(plate.try_record().unwrap(), &rp, "plate changed");
    assert_eq!(stud.try_record().unwrap(), &rs, "stud changed");
}

#[test]
fn a_foot_off_the_face_is_bridged_by_the_collar_and_refused_past_it() {
    let s = |foot: f64| {
        let (plate, stud) = scene(foot);
        stud_site_from_edge(&stud, foot_edge(&stud, foot), &plate, top(&plate), StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C)
    };
    assert!(s(0.05).unwrap().notices.is_empty(), "within the gap band");
    let bridged = s(0.6).unwrap();
    check(&bridged.body, "bridged");
    assert!(matches!(bridged.notices[..], [StudNotice::Gap { by }] if (by - 0.6).abs() < 1e-9), "{:?}", bridged.notices);
    // the collar is 4 high (ISO 13918 UD, d 10)
    let got = s(4.5);
    assert!(matches!(got, Err(StudRefusal::OffFace { gap, .. }) if (gap - 4.5).abs() < 1e-9), "{got:?}");
}

#[test]
fn a_raised_foot_reads_the_same_from_the_side_face_as_from_the_foot_edge() {
    let s = |foot: f64| {
        let (plate, stud) = scene(foot);
        stud_site_from_side(&stud, side(&stud), &plate, top(&plate), StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C)
    };
    let bridged = s(0.6).unwrap();
    assert!(matches!(bridged.notices[..], [StudNotice::Gap { by }] if (by - 0.6).abs() < 1e-9), "{:?}", bridged.notices);
    let got = s(4.5);
    assert!(matches!(got, Err(StudRefusal::OffFace { gap, .. }) if (gap - 4.5).abs() < 1e-9), "{got:?}");
}

#[test]
fn a_foot_past_the_collar_is_refused_whatever_the_gap_band() {
    let (plate, stud) = scene(4.5);
    let mut settings = WeldSettings::default();
    settings.tolerances.insert("gap".into(), 10.0);
    let got = stud_site_from_edge(&stud, foot_edge(&stud, 4.5), &plate, top(&plate), StudProcess::DrawnArc, None, &settings, Level::C);
    assert!(matches!(got, Err(StudRefusal::OffFace { .. })), "{got:?}");
}

#[test]
fn a_foot_outside_the_face_is_refused() {
    let (plate, _) = scene(0.0);
    let got = stud_site_at_point(&plate, top(&plate), [30.0, 0.0, 0.0], 10.0, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(StudRefusal::FootOffFace)), "{got:?}");
}

#[test]
fn a_collar_past_the_face_s_edge_is_refused_with_the_diameter_that_fits() {
    let (plate, _) = scene(0.0);
    let got = stud_site_at_point(&plate, top(&plate), [12.0, 0.0, 0.0], 10.0, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(StudRefusal::CollarPastEdge { fits }) if (fits - 6.0).abs() < 1e-6), "{got:?}");
}

/// The metal between the plane of a collar's foot and a bar of radius `big`, over the ring from `r` to `ro`: the integral
/// of big - root(big² - y²), y = rho sin(phi), by the midpoint rule.
fn under(big: f64, r: f64, ro: f64) -> f64 {
    let n = 400_u32;
    let (step, turn) = ((ro - r) / f64::from(n), 2.0 * PI / f64::from(n));
    let mut sum = 0.0;
    for i in 0..n {
        let rho = r + step * (f64::from(i) + 0.5);
        for k in 0..n {
            let y = rho * (turn * (f64::from(k) + 0.5)).det_sin();
            sum += rho * (big - (big * big - y * y).sqrt());
        }
    }
    sum * step * turn
}

/// w831: a stud of 10 on a bar of radius 30: the flat collar (13 across, 4 high, 144.8021 mm3) and under it the metal
/// down to the bar, 15.2957 mm3 ([`under`]; by hand to second order y² / 60 over the ring, pi (6.5⁴ - 5⁴) / 240 = 15.185).
/// The same at a point, from the foot edge, from the side, and of a stud cut to the bar. On a bar of radius 9 the
/// collar passes an eighth of a turn (6.5 > 6.364): refused.
#[test]
fn a_stud_on_a_round_bar_has_its_collar_down_to_the_bar_w831() {
    let bar = |r: f64| cylinder(Vec3::new(-40.0, 0.0, -r), Vec3::new(1.0, 0.0, 0.0), r, 80.0).unwrap();
    let crest = |bar: &Body| bar.face_hits_by_ray([0.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
    let (thick, thin) = (bar(30.0), bar(9.0));
    let on = crest(&thick);
    let want = collar_volume(10.0, StudCollar { outer: 13.0, height: 4.0 }) + under(30.0, 5.0, 6.5);
    let set = WeldSettings::default();
    let upright = |from: f64| cylinder(Vec3::new(0.0, 0.0, from), Vec3::new(0.0, 0.0, 1.0), 5.0, 14.0 - from).unwrap();
    let whole = upright(0.0);
    let cut = boolean(&upright(-5.0), &thick, BoolOp::Cut).unwrap().unwrap();
    let from_side = |stud: &Body| stud_site_from_side(stud, side(stud), &thick, on, StudProcess::DrawnArc, None, &set, Level::C).unwrap();
    let cases = [
        ("point", stud_site_at_point(&thick, on, [0.0; 3], 10.0, StudProcess::DrawnArc, None, &set, Level::C).unwrap()),
        ("edge", stud_site_from_edge(&whole, foot_edge(&whole, 0.0), &thick, on, StudProcess::DrawnArc, None, &set, Level::C).unwrap()),
        ("side", from_side(&whole)),
        ("cut to the bar", from_side(&cut)),
    ];
    for (what, s) in &cases {
        check(&s.body, what);
        close(volume(&s.body), want, 1e-5, what);
        assert!(s.notices.is_empty(), "{what}: {:?}", s.notices);
        let bb = s.body.exact_bounds().unwrap();
        let low = (900.0_f64 - 6.5 * 6.5).sqrt() - 30.0;
        assert!((bb.max.z - 4.0).abs() < 1e-6 && (bb.min.z - low).abs() < 1e-4, "{what}: {bb:?}");
    }
    let got = stud_site_at_point(&thin, crest(&thin), [0.0; 3], 10.0, StudProcess::DrawnArc, None, &set, Level::C);
    assert!(matches!(got, Err(StudRefusal::FaceTooTight)), "{got:?}");
}

/// w831: inside a hollow of radius 40 the wall rises beside the stud and ends the collar: of the flat collar's 144.8021
/// mm3 it takes what lies under the wall, 11.3834 of the 11.4352 there ([`under`]; the rest is over the collar's low toe).
/// 4 high still, its foot on the wall. 1 mm off the wall it is told so.
#[test]
fn a_stud_inside_a_round_hollow_ends_at_its_wall_w831() {
    let block = box_solid(Vec3::new(-30.0, -50.0, -50.0), Vec3::new(30.0, 50.0, 50.0)).unwrap();
    let hole = cylinder(Vec3::new(-31.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 40.0, 62.0).unwrap();
    let hollow = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let wall = hollow.face_hits_by_ray([0.0; 3], [0.0, 0.0, -1.0]).unwrap()[0].face;
    let on =
        |z: f64| stud_site_at_point(&hollow, wall, [0.0, 0.0, z], 10.0, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
    let s = on(-40.0);
    check(&s.body, "in a hollow");
    close(volume(&s.body), collar_volume(10.0, StudCollar { outer: 13.0, height: 4.0 }) - 11.3834, 1e-5, "in a hollow");
    let bb = s.body.exact_bounds().unwrap();
    assert!((bb.min.z + 40.0).abs() < 1e-4 && (bb.max.z + 36.0).abs() < 1e-6, "{bb:?}");
    let off = on(-39.0);
    assert!(matches!(off.notices[..], [StudNotice::Gap { by }] if (by - 1.0).abs() < 1e-9), "{:?}", off.notices);
}

#[test]
fn a_leaning_stud_builds_round_its_axis_with_a_notice() {
    let plate = box_solid(Vec3::new(-15.0, -15.0, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let lean = 2.0_f64.to_radians();
    let stud = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(lean.det_sin(), 0.0, lean.det_cos()), 5.0, 14.0).unwrap();
    let foot = stud.edges(0.01).unwrap().iter().find(|e| e.mid.z.abs() < 0.5).unwrap().index;
    let s = stud_site_from_edge(&stud, foot, &plate, top(&plate), StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
    check(&s.body, "leaning");
    assert!(matches!(s.notices[..], [StudNotice::Tilted { degrees }] if (degrees - 2.0).abs() < 1e-9), "{:?}", s.notices);
}

#[test]
fn a_face_that_is_not_round_is_refused() {
    let (plate, stud) = scene(0.0);
    let face = top(&plate);
    assert!(matches!(
        stud_site_from_side(&plate, face, &plate, face, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C),
        Err(StudRefusal::NotRound(_))
    ));
    let straight = stud.edges(0.01).unwrap().iter().find(|e| (e.mid.z - 7.0).abs() < 1e-6).map(|e| e.index);
    if let Some(e) = straight {
        assert!(matches!(
            stud_site_from_edge(&stud, e, &plate, face, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C),
            Err(StudRefusal::NotRound(_))
        ));
    }
}
