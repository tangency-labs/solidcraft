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

/// The settings of a weld-on part's weld.
fn on_part(what: OnPartWhat, outside: Outside, under: Option<Under>) -> WeldSettings {
    let part = OnPart { what, name: "M8".into(), outside, under };
    WeldSettings { weld_type: "stud".into(), on_part: Some(part), ..WeldSettings::default() }
}

/// What is told of the one foot: its middle, how far it reaches on every side and at most, and the volume melted under it.
fn told_foot(s: &Stud) -> ([f64; 3], [f64; 3]) {
    let foot = s.notices.iter().find_map(|n| match n {
        StudNotice::Foot { at, inner, outer, melted, .. } => Some((*at, [*inner, *outer, *melted])),
        _ => None,
    });
    foot.unwrap_or_else(|| panic!("{:?}", s.notices))
}

/// A stud of 10 with a ring 0.25 wide and 0.5 high and a layer of 0.3 under its foot (W207): the collar of 10.5 x 0.5 and
/// a disc of 5² pi x 0.3 = 23.5619 mm3, half of it below the face, in one body. The same stud with nothing outside: the disc
/// alone. Over a hole a stud is refused, as before.
#[test]
fn a_weld_on_stud_has_its_ring_and_the_layer_under_its_foot_w909() {
    let (plate, stud) = scene(0.0);
    let (edge, face) = (foot_edge(&stud, 0.0), top(&plate));
    let layer = 25.0 * PI * 0.3;
    for (outside, ring, high) in
        [(Outside::Ring([0.25, 0.5]), collar_volume(10.0, StudCollar { outer: 10.5, height: 0.5 }), 0.5), (Outside::None, 0.0, 0.15)]
    {
        let s = on_part(OnPartWhat::Stud, outside, Some(Under::Layer(0.3)));
        let got = stud_site_from_edge(&stud, edge, &plate, face, StudProcess::TipIgnition, None, &s, Level::C).unwrap();
        check(&got.body, "ring and layer");
        close(volume(&got.body), ring + layer, 1e-6, "ring and layer");
        let bb = got.body.exact_bounds().unwrap();
        assert!((bb.min.z + 0.15).abs() < 1e-9 && (bb.max.z - high).abs() < 1e-9, "{bb:?}");
        let (at, [inner, outer, melted]) = told_foot(&got);
        assert!(len(at) < 1e-9 && (inner - 5.0).abs() < 1e-9 && (outer - 5.0).abs() < 1e-9 && (melted - layer).abs() < 1e-9, "{:?}", got.notices);
    }
    let hole = cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 6.0).unwrap();
    let holed = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    let s = on_part(OnPartWhat::Stud, Outside::Ring([0.25, 0.5]), None);
    let refused = stud_site_from_edge(&stud, edge, &holed, top(&holed), StudProcess::TipIgnition, None, &s, Level::C);
    assert!(matches!(refused, Err(StudRefusal::FootOffFace)));
}

/// An earth tab with a foot 10 x 4, a ring 0.3 wide and 0.6 high round it and a layer of 0.3 under it. The ring's section
/// is under the arc of radius 0.75 about 0.45 inside the tab, 0.1258018 mm2: along the sides, 28, it has 3.5224498 mm3,
/// and its four quarter turns at the corners 0.0966932 together; the layer has 40 x 0.3 = 12. In all 15.619143.
#[test]
fn a_tab_has_a_ring_round_its_rectangle_and_a_layer_w909() {
    let plate = box_solid(Vec3::new(-15.0, -15.0, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let tab = box_solid(Vec3::new(-5.0, -2.0, 0.0), Vec3::new(5.0, 2.0, 8.0)).unwrap();
    let edge = |x: f64, y: f64| {
        let edges = tab.edges(0.01).unwrap();
        edges.iter().find(|e| e.mid.z.abs() < 1e-6 && (e.mid.x - x).abs() < 1e-6 && (e.mid.y - y).abs() < 1e-6).unwrap().index
    };
    let s = on_part(OnPartWhat::Tab, Outside::Ring([0.3, 0.6]), Some(Under::Layer(0.3)));
    // (picked by either side)
    for edge in [edge(0.0, -2.0), edge(5.0, 0.0)] {
        let got = part_site_from_side(&tab, edge, &plate, top(&plate), StudProcess::ShortCycle, &s, Level::C).unwrap();
        check(&got.body, "a tab's ring");
        close(volume(&got.body), 15.619_143, 1e-6, "a tab's ring and layer");
        let bb = got.body.exact_bounds().unwrap();
        let off = [bb.min.x + 5.3, bb.max.x - 5.3, bb.min.y + 2.3, bb.max.y - 2.3, bb.min.z + 0.15, bb.max.z - 0.6];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "{bb:?}");
        let (at, [inner, outer, melted]) = told_foot(&got);
        // to a corner: the root of 5² + 2²
        assert!(
            len(at) < 1e-9 && (inner - 2.0).abs() < 1e-9 && (outer - 5.385_164_807).abs() < 1e-6 && (melted - 12.0).abs() < 1e-9,
            "{:?}",
            got.notices
        );
    }
    // a ring of 3 where the plate ends 0.2 beside the tab
    let narrow = box_solid(Vec3::new(-15.0, -2.2, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let wide = on_part(OnPartWhat::Tab, Outside::Ring([3.0, 0.6]), None);
    let refused = part_site_from_side(&tab, edge(0.0, -2.0), &narrow, top(&narrow), StudProcess::ShortCycle, &wide, Level::C);
    assert!(matches!(refused, Err(StudRefusal::CollarPastEdge { .. })));
}

/// The tab above with its foot's corners rounded by 1. The ring's section, 0.12580178 mm2 with its middle 0.12232896 out,
/// runs along 28 - 8 = 20 of sides and once round at 1 from the arcs' middles: 2.5160356 + 2 pi x 0.12580178 x 1.12232896 =
/// 3.4031647 mm3. The layer has (40 - 4 + pi) x 0.3 = 11.7424778. In all 15.1456425. Picked by a rounding it is the same.
#[test]
fn a_tab_with_rounded_corners_has_its_ring_and_layer_w909b() {
    let plate = box_solid(Vec3::new(-15.0, -15.0, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    // (counter-clockwise: a side's two ends, then the middle of the rounding after it)
    let p = |x: f64, y: f64| [x, y, 0.0];
    let half = 0.5_f64.sqrt();
    let round = [
        [p(-4.0, -2.0), p(4.0, -2.0), p(4.0 + half, -1.0 - half)],
        [p(5.0, -1.0), p(5.0, 1.0), p(4.0 + half, 1.0 + half)],
        [p(4.0, 2.0), p(-4.0, 2.0), p(-4.0 - half, 1.0 + half)],
        [p(-5.0, 1.0), p(-5.0, -1.0), p(-4.0 - half, -1.0 - half)],
    ];
    let mut rim: Vec<Curve> = Vec::new();
    for (i, [from, to, tip]) in round.into_iter().enumerate() {
        rim.push(line(from, to));
        rim.extend(profiles::curve_pieces(&curve::arc_through([to, tip, round[(i + 1) % 4][0]]).unwrap(), [0.0, 1.0]).unwrap());
    }
    let tab = profiles::extrude_curves(&rim, [0.0, 0.0, 1.0], 8.0, true).unwrap();
    let edges = tab.edges(0.01).unwrap();
    let edge =
        |x: f64, y: f64| edges.iter().find(|e| e.mid.z.abs() < 1e-6 && (e.mid.x - x).abs() < 0.05 && (e.mid.y - y).abs() < 0.05).unwrap().index;
    let s = on_part(OnPartWhat::Tab, Outside::Ring([0.3, 0.6]), Some(Under::Layer(0.3)));
    // (a rounding's middle point: 4 + 1 / √2, 1 + 1 / √2)
    for edge in [edge(0.0, -2.0), edge(4.7071, 1.7071)] {
        let got = part_site_from_side(&tab, edge, &plate, top(&plate), StudProcess::ShortCycle, &s, Level::C).unwrap();
        check(&got.body, "a rounded tab's ring");
        close(volume(&got.body), 15.145_642, 1e-5, "a rounded tab's ring and layer");
        let (at, [inner, outer, melted]) = told_foot(&got);
        let off = [len(at), inner - 2.0, outer - 5.123_105_6, melted - 11.742_477_8];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "{:?}", got.notices);
    }
}

/// A strip 4 wide and 0.8 thick, flat on the plate for 10 and bent up beside it, 1 outside and 0.2 inside: the ring of the first tab
/// goes round the three other sides only, 24 x 0.1258018 + 2 x 0.0241733 = 3.0675898, and ends where the bend begins. Bent up at both
/// ends it is two runs, 20 x 0.1258018 = 2.516036. The layer under the flat part has 12 as before.
#[test]
fn a_bent_tab_has_no_ring_at_its_bends() {
    let plate = box_solid(Vec3::new(-15.0, -15.0, -4.0), Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let s = on_part(OnPartWhat::Tab, Outside::Ring([0.3, 0.6]), Some(Under::Layer(0.3)));
    let half = 0.5_f64.sqrt();
    let p = |x: f64, z: f64| [x, -2.0, z];
    let round = |way: f64, r: f64, up: bool| {
        let on = [p(way * 5.0, 1.0 - r), p(way * (5.0 + r * half), 1.0 - r * half), p(way * (5.0 + r), 1.0)];
        let [a, b, c] = if up { on } else { [on[2], on[1], on[0]] };
        profiles::curve_pieces(&curve::arc_through([a, b, c]).unwrap(), [0.0, 1.0]).unwrap()
    };
    for (both, ring) in [(false, 3.067_589_8), (true, 2.516_036)] {
        let mut rim = vec![line(p(-5.0, 0.0), p(5.0, 0.0))];
        rim.extend(round(1.0, 1.0, true));
        rim.extend([line(p(6.0, 1.0), p(6.0, 8.0)), line(p(6.0, 8.0), p(5.2, 8.0)), line(p(5.2, 8.0), p(5.2, 1.0))]);
        rim.extend(round(1.0, 0.2, false));
        rim.push(line(p(5.0, 0.8), p(-5.0, 0.8)));
        if both {
            rim.extend(round(-1.0, 0.2, true));
            rim.extend([line(p(-5.2, 1.0), p(-5.2, 8.0)), line(p(-5.2, 8.0), p(-6.0, 8.0)), line(p(-6.0, 8.0), p(-6.0, 1.0))]);
            rim.extend(round(-1.0, 1.0, false));
        } else {
            rim.push(line(p(-5.0, 0.8), p(-5.0, 0.0)));
        }
        let tab = profiles::extrude_curves(&rim, [0.0, 1.0, 0.0], 4.0, true).unwrap();
        let edges = tab.edges(0.01).unwrap();
        // (picked by a long side, and by the one a bend rises from)
        for (x, y) in [(0.0, -2.0), (5.0, 0.0)] {
            let edge = edges.iter().find(|e| e.mid.z.abs() < 1e-6 && (e.mid.x - x).abs() < 1e-6 && (e.mid.y - y).abs() < 1e-6).unwrap().index;
            let got = part_site_from_side(&tab, edge, &plate, top(&plate), StudProcess::TipIgnition, &s, Level::C).unwrap();
            check(&got.body, "a bent tab's ring");
            close(volume(&got.body), 12.0 + ring, 1e-5, "a bent tab's ring and layer");
            let bb = got.body.exact_bounds().unwrap();
            let low = if both { -5.0 } else { -5.3 };
            let off = [bb.min.x - low, bb.max.x - 5.0, bb.min.y + 2.3, bb.max.y - 2.3, bb.max.z - 0.6];
            assert!(off.iter().all(|d| d.abs() < 1e-6), "{bb:?}");
        }
    }
}

/// A hexagon nut 14 across flats (its corners 14 / 2 / cos 30° = 8.0829 out) over a hole of 11: nothing outside, three
/// spots 2.6 across and 1.1 thick on a circle of 13.33. They would reach 5.365 in, over the hole of radius 5.5: held off
/// it they are 2.465 across on 13.465, each pi / 6 x 2.465² x 1.1 = 3.499654 mm3, 10.498963 together, all of it melted
/// metal of the parts. Each lies 13.465 / 2 = 6.7325 out, under every other corner. A hole as wide as the flats is refused.
#[test]
fn a_nut_over_its_hole_has_three_melted_spots_and_nothing_outside_w909() {
    // (out by `far` towards corner `i`)
    let towards = |i: u32, far: f64| {
        let turn = f64::from(i) * PI / 3.0;
        [far * turn.det_cos(), far * turn.det_sin(), 0.0]
    };
    let corner = |i: u32| towards(i % 6, 8.082_903_768_654_76);
    let rim: Vec<Curve> = (0..6).map(|i| line(corner(i), corner(i + 1))).collect();
    let up = Vec3::new(0.0, 0.0, 1.0);
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), up, 3.4, 10.0).unwrap();
    let nut = boolean(&profiles::extrude_curves(&rim, [0.0, 0.0, 1.0], 6.5, true).unwrap(), &bore, BoolOp::Cut).unwrap().unwrap();
    let plate = |r: f64| {
        let block = box_solid(Vec3::new(-20.0, -20.0, -2.0), Vec3::new(20.0, 20.0, 0.0)).unwrap();
        boolean(&block, &cylinder(Vec3::new(0.0, 0.0, -3.0), up, r, 4.0).unwrap(), BoolOp::Cut).unwrap().unwrap()
    };
    let edges = nut.edges(0.01).unwrap();
    let edge = edges.iter().find(|e| e.mid.z.abs() < 1e-6 && (len([e.mid.x, e.mid.y, 0.0]) - 7.0).abs() < 1e-6).unwrap().index;
    let spots = crate::weld::MeltedSpots { count: 3, circle: 13.33, size: [2.6, 1.1] };
    let s = on_part(OnPartWhat::Nut, Outside::None, Some(Under::Spots(spots)));
    let site = |plate: &Body| {
        let on = plate.face_hits_by_ray([15.0, 15.0, 100.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
        part_site_from_side(&nut, edge, plate, on, StudProcess::TipIgnition, &s, Level::C)
    };
    let got = site(&plate(5.5)).unwrap();
    close(volume(&got.body), 10.498_963, 1e-5, "three spots");
    let (at, [inner, _, melted]) = told_foot(&got);
    assert!(len(at) < 1e-6 && (inner - 7.0).abs() < 1e-6 && (melted - 10.498_963).abs() < 1e-5, "{:?}", got.notices);
    let lumps = got.body.lumps().unwrap();
    assert_eq!(lumps.len(), 3);
    for lump in &lumps {
        let bb = lump.exact_bounds().unwrap();
        let middle = [f64::midpoint(bb.min.x, bb.max.x), f64::midpoint(bb.min.y, bb.max.y), 0.0];
        assert!((0..6).any(|i| len(sub(middle, towards(i, 6.7325))) < 1e-4), "{bb:?}");
        assert!((bb.min.z + 0.55).abs() < 1e-4 && (bb.max.z - 0.55).abs() < 1e-4, "{bb:?}");
    }
    assert!(matches!(site(&plate(7.0)), Err(StudRefusal::HoleTooWide { .. })));
}

/// A nut on a flange 26 long, its ends arcs about its middle, and 18 wide, its corners at the root of 13² - 9² = 9.3808315: four spots
/// 2.6 across and 1.1 thick on a circle of 13, 4 x pi / 6 x 2.6² x 1.1 = 15.573922 mm3, reach 6.5 + 1.3 = 7.8 out, within the 9 of its
/// sides. The plate's end 12.8 from the middle (0.1 over is let pass) cuts the round end off between its corners,
/// 9.3808 out: refused, and at 13.1 not. A ring round this foot is refused.
#[test]
fn a_nut_with_an_oval_flange_has_its_spots_inside_its_foot() {
    let half = 88.0_f64.sqrt();
    let p = |x: f64, y: f64| [x, y, 0.0];
    let round = |ends: [[f64; 3]; 3]| profiles::curve_pieces(&curve::arc_through(ends).unwrap(), [0.0, 1.0]).unwrap();
    let mut rim = vec![line(p(-half, -9.0), p(half, -9.0))];
    rim.extend(round([p(half, -9.0), p(13.0, 0.0), p(half, 9.0)]));
    rim.push(line(p(half, 9.0), p(-half, 9.0)));
    rim.extend(round([p(-half, 9.0), p(-13.0, 0.0), p(-half, -9.0)]));
    let up = Vec3::new(0.0, 0.0, 1.0);
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), up, 4.0, 10.0).unwrap();
    let nut = boolean(&profiles::extrude_curves(&rim, [0.0, 0.0, 1.0], 1.8, true).unwrap(), &bore, BoolOp::Cut).unwrap().unwrap();
    let edges = nut.edges(0.01).unwrap();
    let spots = crate::weld::MeltedSpots { count: 4, circle: 13.0, size: [2.6, 1.1] };
    let site = |end: f64, side: f64, outside: Outside| {
        let plate = box_solid(Vec3::new(-30.0, -30.0, -2.0), Vec3::new(end, 30.0, 0.0)).unwrap();
        let top = plate.face_hits_by_ray([-20.0, 0.0, 100.0], [0.0, 0.0, -1.0]).unwrap()[0].face;
        let edge = edges.iter().find(|e| e.mid.z.abs() < 1e-6 && e.mid.x.abs() < 1e-6 && (e.mid.y - side).abs() < 1e-6).unwrap().index;
        let s = on_part(OnPartWhat::Nut, outside, Some(Under::Spots(spots)));
        part_site_from_side(&nut, edge, &plate, top, StudProcess::TipIgnition, &s, Level::C)
    };
    for side in [-9.0, 9.0] {
        let got = site(30.0, side, Outside::None).unwrap();
        close(volume(&got.body), 15.573_922, 1e-5, "four spots");
        let bb = got.body.exact_bounds().unwrap();
        assert!([bb.min.x + 7.8, bb.max.x - 7.8, bb.min.y + 7.8, bb.max.y - 7.8].iter().all(|d| d.abs() < 1e-4), "{bb:?}");
        let (at, [inner, outer, _]) = told_foot(&got);
        assert!(len(at) < 1e-6 && (inner - 9.0).abs() < 1e-6 && (outer - 13.0).abs() < 1e-6, "{:?}", got.notices);
    }
    assert!(site(13.1, 9.0, Outside::None).is_ok());
    assert!(matches!(site(12.8, 9.0, Outside::None), Err(StudRefusal::CollarPastEdge { fits }) if (fits - 25.6).abs() < 1e-6));
    assert!(matches!(site(9.0, 9.0, Outside::None), Err(StudRefusal::FootOffFace | StudRefusal::CollarPastEdge { .. })));
    assert!(matches!(site(30.0, 9.0, Outside::Ring([0.5, 1.0])), Err(StudRefusal::FootShape)));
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

/// An earth tab stands on a round disc: 4.8 wide on the plate, it has the ring a round foot of 4.8 has, by the same pick.
#[test]
fn a_tab_on_a_round_disc_is_welded_round_it() {
    let up = Vec3::new(0.0, 0.0, 1.0);
    let plate = box_solid(Vec3::new(-20.0, -20.0, -2.0), Vec3::new(20.0, 20.0, 0.0)).unwrap();
    let disc = cylinder(Vec3::ZERO, up, 2.4, 0.3).unwrap();
    let edge = disc.edges(0.01).unwrap().iter().find(|e| e.mid.z.abs() < 1e-6).unwrap().index;
    let s = on_part(OnPartWhat::Tab, Outside::Ring([0.12, 0.24]), Some(Under::Layer(0.15)));
    let got = part_site_from_side(&disc, edge, &plate, top(&plate), StudProcess::TipIgnition, &s, Level::C).unwrap();
    let round = stud_site_from_edge(&disc, edge, &plate, top(&plate), StudProcess::TipIgnition, None, &s, Level::C).unwrap();
    assert!((got.diameter - 4.8).abs() < 1e-9, "{}", got.diameter);
    close(volume(&got.body), volume(&round.body), 1e-9, "a tab's ring round its disc");
}
