//! Floating welds: a fillet along a sketch line on the path's left and above the sketch, each flip
//! and an angle between the legs other than 90°, flat, convex and concave faces and a groove
//! between two sketched walls, all against their closed-form volumes; along an arc turning either
//! way (Pappus), a negative angle the arc about the reversed axis, and an arc tighter than the weld
//! refused; a sketched rectangle with the weld inside (corners united) and outside (corners wrapped
//! round, closed at the start too), and an outside corner of a section far taller than wide wrapped
//! whole; a 3D sketch's corner turning up (united) and down (wrapped), each with its notice; a
//! U-turn split into two welds; along a sketch's conic that is a circle (Pappus) and an S-shaped
//! cubic (its proved arcs' Pappus), a long, wiggly spline of some 320 arcs as one body, a tangent
//! run of lines and an arc swept as one, a spline too tight refused as its own piece, flat or in
//! space (W16); a 3D sketch's curves: an arc in a tilted plane (Pappus), a flat spline the same weld as
//! the sketch's own (W82), a helix's spline one valid weld on the helix, its shaped ends and its parts
//! standing as the whole weld does there; pieces that do not join and an up direction along the
//! path refused; a concave face too deep refused with the depth that builds, which builds; the weld
//! moved and turned with its path (T216); and a spot built from a sketch point and normal, the same
//! spot wherever it is placed.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Contour, PathSeg, SmlibCheck, transform, validity};

use super::*;
use crate::weld_spot::{SpotLook, SpotWeld, spot_weld};

const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// A right triangle of legs 6 and 6: 18 mm².
const LEG: f64 = 6.0;
const AREA: f64 = 18.0;

fn flat() -> FillOptions {
    FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }
}

fn fillet() -> FloatSection {
    FloatSection::Fillet { legs: [LEG, LEG], angle: FRAC_PI_2, flip_side: false, flip_up: false }
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn line(a: Vec3, b: Vec3) -> PathSeg {
    PathSeg::Line { a, b }
}

/// The lines through `points` in order.
fn lines(points: &[Vec3]) -> Vec<PathSeg> {
    points.windows(2).map(|w| line(w[0], w[1])).collect()
}

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The kernel's check: the record's, and the kernel's own at its strictest level.
fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs(), "{what}: volume {got} != {want}");
}

/// As [`close`], for a run of many pieces, swept smoothly within [`SMOOTH_TOL`] of them.
fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-3 * want.abs(), "{what}: volume {got} is not near {want}");
}

/// The one weld of a path that does not double back, checked.
fn one(path: &[PathSeg], section: &FloatSection, options: &FillOptions) -> (Body, Vec<FloatNote>) {
    let got = float_weld(path, UP, section, options).unwrap();
    assert_eq!(got.welds.len(), 1, "one weld");
    let body = got.welds.into_iter().next().unwrap();
    check(&body, "the weld");
    (body, got.notes)
}

/// A circle's segment over chord `c` at sagitta `h`.
fn segment(c: f64, h: f64) -> f64 {
    let r = (c * c / 4.0 + h * h) / (2.0 * h);
    let theta = 4.0 * (2.0 * h / c).det_atan();
    r * r / 2.0 * (theta - theta.det_sin())
}

#[test]
fn a_fillet_along_a_sketch_line_sits_left_of_it_and_above_the_sketch() {
    let (body, notes) = one(&lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]), &fillet(), &flat());
    close(volume(&body), AREA * 100.0, "flat fillet");
    assert!(notes.is_empty());
    let bb = body.exact_bounds().unwrap();
    for (got, want) in [(bb.min.y, 0.0), (bb.max.y, LEG), (bb.min.z, 0.0), (bb.max.z, LEG)] {
        assert!((got - want).abs() < 1e-6, "bounds {bb:?}");
    }
}

#[test]
fn each_flip_puts_the_legs_on_the_other_side() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    for (flip_side, flip_up) in [(true, false), (false, true), (true, true)] {
        let section = FloatSection::Fillet { legs: [LEG, LEG], angle: FRAC_PI_2, flip_side, flip_up };
        let (body, _) = one(&path, &section, &flat());
        close(volume(&body), AREA * 100.0, "flipped fillet");
        let bb = body.exact_bounds().unwrap();
        let (y, z) = (if flip_side { -LEG } else { LEG }, if flip_up { -LEG } else { LEG });
        assert!((bb.min.y - y.min(0.0)).abs() < 1e-6 && (bb.max.y - y.max(0.0)).abs() < 1e-6, "{flip_side} {flip_up}: {bb:?}");
        assert!((bb.min.z - z.min(0.0)).abs() < 1e-6 && (bb.max.z - z.max(0.0)).abs() < 1e-6, "{flip_side} {flip_up}: {bb:?}");
    }
}

#[test]
fn legs_at_120_degrees_and_unequal_legs_have_their_triangle_s_area() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    let angle = 120f64.to_radians();
    let section = FloatSection::Fillet { legs: [4.0, 8.0], angle, flip_side: false, flip_up: false };
    let (body, _) = one(&path, &section, &flat());
    close(volume(&body), 0.5 * 4.0 * 8.0 * angle.det_sin() * 100.0, "120 degrees");
}

#[test]
fn convex_and_concave_faces_add_and_take_their_segment() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    let c = LEG * 2f64.sqrt();
    let convex = FillOptions { run_out: None, face: Contour::Convex { height: 1.0 }, ..flat() };
    close(volume(&one(&path, &fillet(), &convex).0), (AREA + segment(c, 1.0)) * 100.0, "convex 1.0");
    let concave = FillOptions { run_out: None, face: Contour::Concave { depth: 1.0 }, ..flat() };
    close(volume(&one(&path, &fillet(), &concave).0), (AREA - segment(c, 1.0)) * 100.0, "concave 1.0");
}

#[test]
fn a_concave_face_too_deep_is_refused_with_the_depth_that_builds() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    let deep = FillOptions { run_out: None, face: Contour::Concave { depth: 2.0 }, ..flat() };
    let got = float_weld(&path, UP, &fillet(), &deep).unwrap_err();
    let FloatRefusal::Fill { fit: Some(fit), .. } = got else { panic!("{got:?}") };
    // the arc tangent to the legs at the toes: (c / 2) tan(45° / 2)
    let touch = LEG * 2f64.sqrt() / 2.0 * (PI / 8.0).det_tan();
    assert!(fit < touch && fit > touch - 0.01, "fit {fit} against {touch}");
    let fits = FillOptions { run_out: None, face: Contour::Concave { depth: fit }, ..flat() };
    one(&path, &fillet(), &fits);
}

#[test]
fn a_groove_between_two_sketched_walls_fills_them() {
    // a 6 mm V opening 6 at the top, 1 at the root, open at the root: closed flat there
    let walls = [
        vec![Seg2::Line { a: Vec2::new(-3.0, 0.0), b: Vec2::new(-0.5, -6.0) }],
        vec![Seg2::Line { a: Vec2::new(3.0, 0.0), b: Vec2::new(0.5, -6.0) }],
    ];
    let section = FloatSection::Groove { walls, depth_normal: Some(Vec2::new(0.0, 1.0)) };
    let (body, _) = one(&lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]), &section, &flat());
    close(volume(&body), (6.0 + 1.0) / 2.0 * 6.0 * 100.0, "groove");
}

/// The grooves of ISO 9692-1:2004 Table 1 in plates 6 thick along a 100 mm line, at the middle of
/// the table's ranges: a V (α 50°, b 2, c 1) is 2 · 1 below the root face's top and a trapezoid
/// 5 high from 2 wide to 2 + 10 tan 25° above it; a bevel (β 47.5°, b 3, c 1.5) is 3 · 6 and a
/// triangle 4.5 high, 4.5 tan 47.5° wide. Each flip mirrors the section, the same volume. Table
/// 2's, prepared from both faces of plates 20 thick, two bodies, one per face: an X (α 50°, b 2,
/// c 1) each half 2 · 0.5 and a trapezoid 9.5 high from 2 to 2 + 19 tan 25°; a K (β 47.5°, b 2.5,
/// c 1) each half 2.5 · 10 and a triangle 9.5 high. Flare grooves between rounds 10 across:
/// two rounds 2r² - πr²/2, a round and a plate r² - πr²/4. A U, a J, a double U and a double J
/// build valid; an unknown groove and a U too shallow for its radius are refused.
#[test]
fn a_groove_prepared_as_iso_9692_1_fills_its_plates() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    // every section of a groove filled along the path, checked, and their volume
    let filled = |groove: &str, depth: f64, gap: Option<f64>, angle: Option<f64>, flips: (bool, bool)| -> f64 {
        let asked = GrooveAsked { gap, angle, ..GrooveAsked::default() };
        let sections = groove_sections(groove, depth, &asked, flips.0, flips.1).unwrap();
        sections.iter().map(|section| volume(&one(&path, section, &flat()).0)).sum()
    };
    let tan = |deg: f64| deg.to_radians().det_tan();
    let v_area = 2.0 + (2.0 + 2.0 + 10.0 * tan(25.0)) / 2.0 * 5.0;
    let bevel_area = 18.0 + 4.5 * 4.5 * tan(47.5) / 2.0;
    let x_area = 2.0 * (1.0 + (4.0 + 19.0 * tan(25.0)) / 2.0 * 9.5);
    let k_area = 2.0 * (25.0 + 9.5 * 9.5 * tan(47.5) / 2.0);
    let r: f64 = 5.0;
    let flare_v = r * r * (2.0 - PI / 2.0);
    let flare_bevel = r * r * (1.0 - PI / 4.0);
    let grooves = [
        ("v", 6.0, v_area),
        ("bevel", 6.0, bevel_area),
        ("x", 20.0, x_area),
        ("k", 20.0, k_area),
        ("flare_v", 10.0, flare_v),
        ("flare_bevel", 10.0, flare_bevel),
    ];
    let flips_all = [(false, false), (true, false), (false, true), (true, true)];
    let checks: Vec<(&str, f64, f64, (bool, bool))> =
        grooves.into_iter().flat_map(|(g, d, a)| flips_all.into_iter().map(move |fl| (g, d, a, fl))).collect();
    let workers = 4;
    let chunk = checks.len().div_ceil(workers);
    std::thread::scope(|sc| {
        let mut handles: Vec<_> = checks
            .chunks(chunk)
            .map(|part| {
                let filled = &filled;
                sc.spawn(move || {
                    for &(groove, depth, area, flips) in part {
                        close(filled(groove, depth, None, None, flips), area * 100.0, &format!("{groove} {flips:?}"));
                    }
                })
            })
            .collect();
        let h_extra = sc.spawn(|| {
            // an angle typed: a V's α is its whole opening, 60° here
            close(filled("v", 6.0, Some(0.0), Some(60.0), (false, false)), 25.0 * tan(30.0) * 100.0, "a V opened 60° with no gap");
            for groove in ["u", "j", "uu", "jj"] {
                filled(groove, 40.0, None, None, (false, false));
            }
        });
        handles.push(h_extra);
        for h in handles {
            h.join().unwrap();
        }
    });
    let own = GrooveAsked::default();
    assert_eq!(groove_sections("x", 20.0, &own, false, false).unwrap().len(), 2, "an X: one section per face");
    assert!(matches!(groove_sections("w", 6.0, &own, false, false), Err(FloatRefusal::Invalid(_))), "unknown");
    assert!(groove_sections("u", 3.0, &own, false, false).is_err(), "too shallow for its radius");
}

/// FW18: a V groove in plates 6 thick opens on the sketch and runs its depth up off it, as a
/// fillet's second leg; Below the sketch (`flip_up`) hangs it under the sketch.
#[test]
fn a_groove_hangs_under_the_sketch_only_when_asked_groovebelow() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    for (below, sign) in [(false, 1.0), (true, -1.0)] {
        let sections = groove_sections("v", 6.0, &GrooveAsked::default(), false, below).unwrap();
        let bb = one(&path, &sections[0], &flat()).0.exact_bounds().unwrap();
        let (low, high) = if sign > 0.0 { (bb.min.z, bb.max.z) } else { (-bb.max.z, -bb.min.z) };
        assert!(low > -1e-6 && (high - 6.0).abs() < 1e-6, "below {below}: {bb:?}");
    }
}

/// A groove's dimensions with what is not asked filled in, the whole angle its symbol writes (a
/// U's both flanks), its width at the top, and the angle back from that width; a root face and a
/// radius of one's own. Every groove of the list builds at the depth it opens with. A flare's and a
/// square groove's width is no angle's to set.
#[test]
fn a_groove_s_width_and_angle_set_each_other() {
    let own = GrooveAsked::default();
    let v = groove_dims("v", 6.0, &own).unwrap();
    assert_eq!((v.gap, v.angle, v.included, v.root_face, v.radius), (2.0, Some(50.0), Some(50.0), Some(1.0), None));
    assert!((v.width - (2.0 + 10.0 * 25f64.to_radians().det_tan())).abs() < 1e-12, "{v:?}");
    let u = groove_dims("u", 15.0, &own).unwrap();
    assert_eq!((u.angle, u.included, u.radius), (Some(10.0), Some(20.0), Some(6.0)));
    for (groove, angle) in [("v", 50.0), ("x", 50.0), ("bevel", 47.5), ("u", 10.0), ("jj", 15.0)] {
        let depth = basic_depth(groove);
        let width = groove_dims(groove, depth, &own).unwrap().width;
        let back = angle_for_width(groove, depth, &own, width).unwrap();
        assert!((back - angle).abs() < 1e-6, "{groove}: {back}");
        assert!(angle_for_width(groove, depth, &own, 0.5).is_err(), "{groove}: narrower than its gap");
    }
    let asked = GrooveAsked { root_face: Some(0.0), gap: Some(0.0), angle: Some(90.0), radius: None };
    assert!((groove_dims("v", 6.0, &asked).unwrap().width - 12.0).abs() < 1e-9, "flanks at 45 degrees from the root");
    for &groove in crate::weld::ALL_GROOVES {
        let dims = groove_dims(groove, basic_depth(groove), &own).unwrap_or_else(|e| panic!("{groove}: {e}"));
        assert!(dims.width > dims.gap || groove == "square", "{groove}: {dims:?}");
    }
    let flare = groove_dims("flare_v", 10.0, &GrooveAsked { gap: Some(1.0), ..own }).unwrap();
    assert_eq!((flare.width, flare.angle), (11.0, None));
    assert!(angle_for_width("flare_v", 10.0, &own, 12.0).is_err() && angle_for_width("square", 6.0, &own, 12.0).is_err());
}

/// Part of a path over its corner, and a fillet's end shapes as on parts: a taper's 45-degree ramp
/// takes `A · c` off an end, `c = 2√2` the section's centroid out from the root; a round end takes
/// more off than nothing and less than its whole reach; on an arc too, and a weld shorter than its
/// two ends still builds. A closed path has none.
#[test]
fn a_length_of_a_path_and_shaped_ends_build_as_on_parts() {
    let bent = exact_path(&lines(&[v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0), v(40.0, 30.0, 0.0)])).unwrap();
    let part = sub_path(&bent, [30.0, 50.0]).unwrap();
    assert_eq!(part, lines(&[v(30.0, 0.0, 0.0), v(40.0, 0.0, 0.0), v(40.0, 10.0, 0.0)]));
    assert_eq!(sub_path(&bent, [0.0, 70.0]).unwrap(), bent);
    assert!(sub_path(&bent, [80.0, 90.0]).is_err());
    // what the From/To arrows slide on: on the path all along, its corner among the points
    let round = [bent[0], PathSeg::Arc { a: v(40.0, 0.0, 0.0), center: v(40.0, 30.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: PI }];
    for (path, total) in [(&bent[..], 70.0), (&round[..], 40.0 + 30.0 * PI)] {
        let course = path_course(path).unwrap();
        let (first, last) = (course[0], course[course.len() - 1]);
        assert!(first.0 == 0.0 && (last.0 - total).abs() < 1e-9, "{first:?} to {last:?}");
        assert!(course.iter().any(|(s, p)| (s - 40.0).abs() < 1e-9 && len(Vec3::from(*p) - v(40.0, 0.0, 0.0)) < 1e-9), "{course:?}");
        for w in course.windows(2) {
            assert!(w[1].0 > w[0].0 && w[1].0 - w[0].0 <= total / 64.0 + 1e-9, "{w:?}");
        }
        for (s, p) in course {
            assert!(len(Vec3::from(p) - station(path, s).unwrap().0) < 1e-9, "{s}: {p:?}");
        }
    }

    let shaped = |path: &[PathSeg], ends: [End; 2]| -> f64 {
        let got = float_weld_ended(path, UP, &fillet(), &flat(), ends).unwrap();
        assert_eq!(got.welds.len(), 1, "{ends:?}");
        check(&got.welds[0], &format!("{ends:?}"));
        volume(&got.welds[0])
    };
    let straight = lines(&[v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0)]);
    let ramp = AREA * 2.0 * 2f64.sqrt();
    let arc = [PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 }];
    let short_line = lines(&[v(0.0, 0.0, 0.0), v(5.0, 0.0, 0.0)]);
    let square = lines(&[v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0), v(20.0, 20.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 0.0)]);
    std::thread::scope(|sc| {
        let h_straight = sc.spawn(|| {
            close(shaped(&straight, [End::Taper, End::Square]), AREA * 40.0 - ramp, "tapered start");
            close(shaped(&straight, [End::Taper, End::Taper]), AREA * 40.0 - 2.0 * ramp, "both tapered");
            let round = shaped(&straight, [End::Square, End::Round]);
            assert!(round < AREA * 40.0 && round > AREA * (40.0 - LEG), "rounded end: {round}");
        });
        let h_arc_whole = sc.spawn(|| shaped(&arc, [End::Square; 2]));
        let h_arc_taper = sc.spawn(|| {
            let got = shaped(&arc, [End::Taper; 2]);
            let short = shaped(&short_line, [End::Taper; 2]);
            assert!(short > 0.0 && short < 5.0 * AREA, "{:?} on a short weld: {short}", [End::Taper; 2]);
            got
        });
        let h_arc_round = sc.spawn(|| {
            let got = shaped(&arc, [End::Round; 2]);
            let short = shaped(&short_line, [End::Round; 2]);
            assert!(short > 0.0 && short < 5.0 * AREA, "{:?} on a short weld: {short}", [End::Round; 2]);
            got
        });
        let h_sq = sc.spawn(|| {
            let (ends, none) = (shaped(&square, [End::Round; 2]), shaped(&square, [End::Square; 2]));
            assert!((ends - none).abs() < 1e-9, "a closed path has no ends");
        });
        let whole = h_arc_whole.join().unwrap();
        let got_taper = h_arc_taper.join().unwrap();
        let got_round = h_arc_round.join().unwrap();
        assert!(got_taper < whole && got_taper > 0.8 * whole, "{:?} on an arc: {got_taper} of {whole}", [End::Taper; 2]);
        assert!(got_round < whole && got_round > 0.8 * whole, "{:?} on an arc: {got_round} of {whole}", [End::Round; 2]);
        h_straight.join().unwrap();
        h_sq.join().unwrap();
    });
}

/// A floating edge weld's cap 6 wide melted 2 into the edges, flat: 12 mm² along 100. Tacks 10
/// long at 10..20 and 50..60: half ellipsoids ½ · 4/3 π · 5 · r² with r a tack's radius, each valid,
/// standing on the sketch (none of them below it). A layer 2 thick on a 10 mm square, run either
/// way round: 200; an open profile is refused.
#[test]
fn an_edge_cap_tacks_and_a_layer_float_on_a_sketch() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0)]);
    let (cap, _) = one(&path, &edge_section(6.0, 2.0, false).unwrap(), &flat());
    close(volume(&cap), 1200.0, "edge cap");
    let r = crate::weld_tack::RADIUS;
    let tacks = float_tacks(&path, UP, &[[10.0, 20.0], [50.0, 60.0]], r).unwrap();
    assert_eq!(tacks.len(), 2);
    for tack in &tacks {
        check(tack, "tack");
        close(volume(tack), 0.5 * 4.0 / 3.0 * PI * 5.0 * r * r, "tack");
        let bounds = tack.exact_bounds().unwrap();
        assert!(bounds.min.z > -1e-9, "standing on the sketch: {bounds:?}");
    }
    assert!((path_length(&path).unwrap() - 100.0).abs() < 1e-12);
    let square = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0), v(0.0, 10.0, 0.0), v(0.0, 0.0, 0.0)];
    let mut backwards = square;
    backwards.reverse();
    for points in [square, backwards] {
        let layer = float_layer(&lines(&points), UP, 2.0).unwrap();
        check(&layer, "layer");
        close(volume(&layer), 200.0, "layer");
    }
    assert!(float_layer(&lines(&square[..4]), UP, 2.0).is_err(), "an open profile");
}

#[test]
fn along_an_arc_the_weld_is_its_section_turned_either_way() {
    // a quarter circle of radius 50 about the origin from (50, 0, 0): turning left about +Z the
    // leg lies toward the centre, the section's centroid 2 nearer it; turning right, 2 further
    for (axis, distance) in [(v(0.0, 0.0, 1.0), 48.0), (v(0.0, 0.0, -1.0), 52.0)] {
        let path = [PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: Vec3::ZERO, axis, angle: FRAC_PI_2 }];
        let (body, _) = one(&path, &fillet(), &flat());
        close(volume(&body), AREA * distance * FRAC_PI_2, "arc");
    }
}

/// Pieces that carry on one another tangent are swept along together as one body, as exact: a
/// line 50 long, a quarter arc of radius 50 turning left, a line 50 long, `18 (50 + 48 π / 2 + 50)`.
#[test]
fn a_tangent_run_of_lines_and_an_arc_is_one_sweep_as_exact_as_its_pieces() {
    let path = [
        line(v(0.0, 0.0, 0.0), v(50.0, 0.0, 0.0)),
        PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: v(50.0, 50.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 },
        line(v(100.0, 50.0, 0.0), v(100.0, 100.0, 0.0)),
    ];
    let (body, notes) = one(&path, &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    close(volume(&body), AREA * (100.0 + 48.0 * FRAC_PI_2), "a tangent run");
}

#[test]
fn an_arc_with_a_negative_angle_is_the_arc_about_the_reversed_axis() {
    // clockwise about +Z by -90 degrees from (50, 0, 0) to (0, -50, 0), as about -Z by +90: the
    // leg lies outside the bend, between radii 50 and 56, the body where the arc runs (y <= 0)
    let by_angle = [PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle: -FRAC_PI_2 }];
    let by_axis = [PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, -1.0), angle: FRAC_PI_2 }];
    let ((a, _), (b, _)) = (one(&by_angle, &fillet(), &flat()), one(&by_axis, &fillet(), &flat()));
    close(volume(&a), AREA * 52.0 * FRAC_PI_2, "negative angle");
    let (p, q) = (a.exact_bounds().unwrap(), b.exact_bounds().unwrap());
    for (got, want) in [(p.min.x, 0.0), (p.max.x, 56.0), (p.min.y, -56.0), (p.max.y, 0.0), (p.min.z, 0.0), (p.max.z, LEG)] {
        assert!((got - want).abs() < 1e-6, "bounds {p:?}");
    }
    for (s, t) in [(p.min, q.min), (p.max, q.max)] {
        assert!((s.x - t.x).abs() < 1e-6 && (s.y - t.y).abs() < 1e-6 && (s.z - t.z).abs() < 1e-6, "{p:?} against {q:?}");
    }
}

#[test]
fn an_outside_corner_wraps_a_section_taller_than_it_is_wide() {
    // legs 1 along the sketch and 100 up, turning right: the whole 50 mm² section is turned a
    // quarter round the corner's vertical axis, its centroid 1/3 from it
    let tall = FloatSection::Fillet { legs: [1.0, 100.0], angle: FRAC_PI_2, flip_side: false, flip_up: false };
    let (body, notes) = one(&lines(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0), v(100.0, -100.0, 0.0)]), &tall, &flat());
    close(volume(&body), 50.0 * 200.0 + 50.0 / 3.0 * FRAC_PI_2, "outside corner");
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn an_arc_tighter_than_the_weld_is_refused() {
    let path = [PathSeg::Arc { a: v(5.0, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 }];
    let got = float_weld(&path, UP, &fillet(), &flat()).unwrap_err();
    let FloatRefusal::ArcTighterThanSection { piece: 0, radius, reach } = got else { panic!("{got:?}") };
    assert!((radius - 5.0).abs() < 1e-9 && (reach - LEG).abs() < 1e-9, "{radius} {reach}");
}

/// FP09, FP31, FP32, FP01: a convex face's reach is its arc's, not its whole circle's. Legs 6
/// with a face 1 high (its circle of radius 9.5 about (-3.01, -3.01)) reach 6 toward a bend's
/// centre, where the circle would say 6.49: an arc of radius 6.3 builds. Tapered both ends along a
/// line 40 long, the bead runs from end to end, each ramp as long as the section is high (5.24),
/// where the circle would put the ramps' foot 13.8 behind the root and cut 19 mm off each end.
#[test]
fn a_convex_face_reaches_as_far_as_its_arc_convexreach() {
    let convex = FillOptions { face: Contour::Convex { height: 1.0 }, ..flat() };
    let bend = [PathSeg::Arc { a: v(6.3, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 }];
    one(&bend, &fillet(), &convex);
    let straight = lines(&[v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0)]);
    let got = float_weld_ended(&straight, UP, &fillet(), &convex, [End::Taper; 2]).unwrap();
    let [body] = &got.welds[..] else { panic!("one weld: {}", got.welds.len()) };
    check(body, "tapered convex");
    let bb = body.exact_bounds().unwrap();
    assert!(bb.min.x.abs() < 1e-6 && (bb.max.x - 40.0).abs() < 1e-6, "end to end: {bb:?}");
    let section = AREA + segment(LEG * 2f64.sqrt(), 1.0);
    assert!(volume(body) > section * (40.0 - 2.0 * 5.3), "ramps as long as the section is high: {}", volume(body));
}

#[test]
fn a_sketched_rectangle_unites_its_inside_corners_and_wraps_its_outside_ones() {
    // counter-clockwise, 40 x 25, closed: the weld's default side (left) is inside
    let path = lines(&[v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0), v(40.0, 25.0, 0.0), v(0.0, 25.0, 0.0), v(0.0, 0.0, 0.0)]);
    let prisms = AREA * 130.0;
    // inside: at each corner the two pieces overlap by the integral of (6 - max(x, y)) over a 6 x 6 square, 72
    let (inside, notes) = one(&path, &fillet(), &flat());
    close(volume(&inside), prisms - 4.0 * 72.0, "inside");
    assert!(notes.is_empty(), "sketch corners have no notice: {notes:?}");
    // outside: each corner adds a quarter cone of radius and height 6, 18 pi
    let out = FloatSection::Fillet { legs: [LEG, LEG], angle: FRAC_PI_2, flip_side: true, flip_up: false };
    let (outside, notes) = one(&path, &out, &flat());
    close(volume(&outside), prisms + 4.0 * 18.0 * PI, "outside");
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_3d_corner_out_of_the_section_s_plane_is_carried_round_with_a_notice() {
    let start = [v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0)];
    // up: the legs lie inside the bend; the pieces overlap by 72, as at a sketch's inside corner
    let (body, notes) = one(&lines(&[start[0], start[1], v(30.0, 0.0, 20.0)]), &fillet(), &flat());
    close(volume(&body), AREA * 50.0 - 72.0, "turning up");
    assert_eq!(notes, vec![FloatNote::CornerOutOfPlane { joint: 1, angle: FRAC_PI_2 }]);
    // down: outside the bend; the section turned about the corner fills it, a quarter of
    // the triangle turned about its leg: 18 pi
    let (body, notes) = one(&lines(&[start[0], start[1], v(30.0, 0.0, -20.0)]), &fillet(), &flat());
    close(volume(&body), AREA * 50.0 + 18.0 * PI, "turning down");
    assert!(matches!(notes.as_slice(), [FloatNote::CornerOutOfPlane { joint: 1, .. }]), "{notes:?}");
}

#[test]
fn a_path_that_doubles_back_is_split_into_two_welds() {
    let path = lines(&[v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0), v(10.0, 0.0, 0.0)]);
    let got = float_weld(&path, UP, &fillet(), &flat()).unwrap();
    assert_eq!(got.notes, vec![FloatNote::UTurn { joint: 1 }]);
    let volumes: Vec<f64> = got.welds.iter().map(volume).collect();
    assert_eq!(volumes.len(), 2);
    close(volumes[0], AREA * 30.0, "before the U-turn");
    close(volumes[1], AREA * 20.0, "after it");
}

/// A sketch's S-shaped cubic from (0, 0) to (30, 0), leaving and arriving at 45°.
const S_CUBIC: Seg2 = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 10.0), p2: Vec2::new(20.0, -10.0), p3: Vec2::new(30.0, 0.0) };

/// W16: a sketch's conic that is a quarter circle of radius 50 (weight cos 45°) is followed by arcs
/// proved within [`FREE_CURVE_TOL`]; through points on a circle with its tangents they are that
/// circle, so the weld is the arc's: Pappus, 18 · 48 · π / 2.
#[test]
fn along_a_sketch_conic_that_is_a_circle_the_weld_is_the_arc_s() {
    let quarter = Seg2::Conic { a: Vec2::new(50.0, 0.0), apex: Vec2::new(50.0, 50.0), b: Vec2::new(0.0, 50.0), w: FRAC_PI_4.det_cos() };
    let (body, notes) = one(&[PathSeg::Curve { plane: Plane::XY, seg: quarter }], &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    close(volume(&body), AREA * 48.0 * FRAC_PI_2, "a conic quarter circle");
}

/// W16: along a sketch's S-shaped cubic the weld follows the lines and arcs proved within
/// [`FREE_CURVE_TOL`] of it, tangent end to end with no notice. Each arc's piece is its section
/// turned (Pappus: `A (L - x̄ θ)`, the centroid `x̄ = 2` left of the path, `θ` its signed turn) and
/// the cubic arrives as it leaves (at 45°), so the turns add to nothing and the weld is
/// `A` times the fitted pieces' length, which differs from the cubic's by under 0.1 %.
#[test]
fn along_a_sketch_spline_the_weld_follows_its_proved_arcs() {
    let fitted = S_CUBIC.fit_arcs_within(FREE_CURVE_TOL, None, true).expect("the cubic's arcs");
    assert!(fitted.len() > 2, "{fitted:?}");
    let length: f64 = fitted.iter().map(|s| PathSeg::of_sketch(&Plane::XY, s).length().unwrap()).sum();
    let curve = PathSeg::Curve { plane: Plane::XY, seg: S_CUBIC }.length().unwrap();
    assert!((length - curve).abs() < 1e-3 * curve, "{length} against {curve}");
    let (body, notes) = one(&[PathSeg::Curve { plane: Plane::XY, seg: S_CUBIC }], &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    near(volume(&body), AREA * length, "along the cubic's arcs");
}

/// W16: refusals and notes name the piece of the path as given, not of its fitted arcs: a line, then
/// a cubic too tight for the weld (it turns left within about 1 at its end, the legs reach 6)
/// refused as piece 1; a line then the S cubic builds; the S cubic then a line starting 1 off its
/// end is refused at joint 1; a 3D sketch's spline too tight is refused as its own piece too, and one
/// of no length as a curve nothing follows.
#[test]
fn a_spline_too_tight_is_refused_as_its_own_piece() {
    let tight = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0, 1.0), p2: Vec2::new(2.0, -1.0), p3: Vec2::new(3.0, 0.0) };
    let path = [line(v(-10.0, 0.0, 0.0), v(0.0, 0.0, 0.0)), PathSeg::Curve { plane: Plane::XY, seg: tight }];
    let got = float_weld(&path, UP, &fillet(), &flat());
    assert!(matches!(got, Err(FloatRefusal::ArcTighterThanSection { piece: 1, .. })), "{got:?}");
    let path = [line(v(-10.0, -10.0, 0.0), v(0.0, 0.0, 0.0)), PathSeg::Curve { plane: Plane::XY, seg: S_CUBIC }];
    let (_, notes) = one(&path, &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    let apart = [PathSeg::Curve { plane: Plane::XY, seg: S_CUBIC }, line(v(31.0, 0.0, 0.0), v(40.0, 0.0, 0.0))];
    assert_eq!(float_weld(&apart, UP, &fillet(), &flat()).unwrap_err(), FloatRefusal::NotJoined { joint: 1 });
    let tight = cubic([v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.5), v(2.0, -1.0, 0.5), v(3.0, 0.0, 0.0)]);
    let got = float_weld(&[line(v(-10.0, -10.0, 0.0), v(0.0, 0.0, 0.0)), tight], UP, &fillet(), &flat());
    assert!(matches!(got, Err(FloatRefusal::ArcTighterThanSection { piece: 1, .. })), "{got:?}");
    let point = cubic([v(1.0, 0.0, 0.0); 4]);
    assert_eq!(float_weld(&[point], UP, &fillet(), &flat()).unwrap_err(), FloatRefusal::FreeCurve { piece: 0 });
}

/// The cubic over `p` as a 3D sketch's path piece.
fn cubic(p: [Vec3; 4]) -> PathSeg {
    PathSeg::Bezier(cad_geom::bezier::SpaceBezier::cubic(p).unwrap())
}

/// A 3D sketch's arc in a tilted plane, a quarter turn of radius 50: the weld is exact, its section
/// turned about the arc's axis (Pappus), its centroid wherever the sketch's up puts it.
#[test]
fn along_a_3d_arc_in_a_tilted_plane_the_weld_is_its_section_turned() {
    let (center, axis) = (v(5.0, 6.0, 7.0), v(0.6, 0.0, 0.8));
    // from a start along y the arc runs across y, and its weld's left is toward the centre
    let arc = PathSeg::Arc { a: center + v(0.0, 50.0, 0.0), center, axis, angle: FRAC_PI_2 };
    let (body, notes) = one(&[arc], &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    // the direction at the start is axis × y = (-0.8, 0, 0.6): the sketch's up square to it is
    // (0.6, 0, 0.8), the axis itself, so the first leg points at the centre, its centroid 2 nearer
    close(volume(&body), AREA * 48.0 * FRAC_PI_2, "a tilted arc");
}

/// W82: a 3D sketch's spline that lies in a plane is the weld of the same spline drawn on it, on the
/// sketch's plane and on a tilted one.
#[test]
fn along_a_flat_3d_spline_the_weld_is_the_sketch_spline_s() {
    let Seg2::Cubic { p0, p1, p2, p3 } = S_CUBIC else { panic!("a cubic") };
    let tilted = Plane::from_normal(v(3.0, -4.0, 5.0), v(1.0, 2.0, 5.0)).unwrap();
    for plane in [Plane::XY, tilted] {
        let drawn = PathSeg::Curve { plane, seg: S_CUBIC };
        let in_space = cubic([p0, p1, p2, p3].map(|p| plane.to_world(p)));
        let up: [f64; 3] = plane.normal().into();
        let weld = |piece: PathSeg| float_weld(&[piece], up, &fillet(), &flat()).unwrap();
        let (want, got) = (weld(drawn), weld(in_space));
        assert!(got.notes.is_empty() && got.welds.len() == 1, "{:?}", got.notes);
        check(&got.welds[0], "a flat 3D spline");
        near(volume(&got.welds[0]), volume(&want.welds[0]), "a flat 3D spline");
        let (p, q) = (got.welds[0].exact_bounds().unwrap(), want.welds[0].exact_bounds().unwrap());
        assert!(len(p.min - q.min) < 0.02 && len(p.max - q.max) < 0.02, "{p:?} against {q:?}");
    }
}

/// A helix of radius 50 rising 80 a turn, half a turn of it, as four cubics tangent end to end: a
/// spline in no plane.
fn helix() -> Vec<PathSeg> {
    let rise = 80.0 / (2.0 * PI);
    let at = |s: f64| v(50.0 * s.det_cos(), 50.0 * s.det_sin(), rise * s);
    let third = |s: f64| v(-50.0 * s.det_sin(), 50.0 * s.det_cos(), rise) * (PI / 12.0);
    (0..4)
        .map(|i| {
            let (s, e) = (f64::from(i) * PI / 4.0, f64::from(i + 1) * PI / 4.0);
            cubic([at(s), at(s) + third(s), at(e) - third(e), at(e)])
        })
        .collect()
}

/// Along a helix's spline the weld is one valid body with no notice, swept along arcs proved within
/// [`FREE_CURVE_TOL`] of it, so as long as it, and its volume is those arcs' by Pappus to a
/// thousandth, its faces one for each side along all of them. The From/To
/// arrows' points lie on the helix.
#[test]
fn along_a_helix_s_spline_the_weld_is_one_body_on_it() {
    let path = helix();
    let arcs = exact_path(&path).unwrap();
    assert!(arcs.len() > path.len() && arcs.iter().all(|p| matches!(p, PathSeg::Arc { .. } | PathSeg::Line { .. })), "{} pieces", arcs.len());
    let want: f64 = path.iter().map(|p| p.length().unwrap()).sum();
    let length = path_length(&arcs).unwrap();
    assert!((length - want).abs() < 1e-3 * want, "{length} against {want}");
    let (body, notes) = one(&path, &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    // the weld swept as one is its pieces' sections turned, each by Pappus, added up
    let (mut up, mut pappus) = (UP, 0.0);
    for piece in &arcs {
        let (_, along) = station(&[*piece], 0.0).unwrap();
        let [t, n] = affine::orthonormal_axes(along.into(), up).unwrap();
        pappus += match *piece {
            PathSeg::Arc { a, center, angle, .. } => {
                let centroid = a + left_of(t.into(), n.into()).unwrap() * 2.0 + Vec3::from(n) * 2.0;
                // how far the centroid stands from the arc's axis: along its radius alone
                let out = (a - center) * (1.0 / len(a - center));
                let from_center = centroid - center;
                AREA * angle * (from_center.x * out.x + from_center.y * out.y + from_center.z * out.z)
            }
            _ => AREA * piece_length(piece).unwrap(),
        };
        up = up_at(&[*piece], n, piece_length(piece).unwrap(), false).unwrap();
    }
    near(volume(&body), pappus, "the helix's arcs");
    assert_eq!(body.record().faces.len(), 5, "a face a side and one at each end, no line across the bead");
    let rise = 80.0 / (2.0 * PI);
    for (_, p) in path_course(&arcs).unwrap() {
        let on = v(50.0 * (p[2] / rise).det_cos(), 50.0 * (p[2] / rise).det_sin(), p[2]);
        // (the four cubics keep to the helix within 0.05)
        assert!(len(Vec3::from(p) - on) < 0.06, "{p:?} off the helix");
    }
}

/// A 3D spline as drawn by hand: through twelve points some 60 apart, up and down and from side to
/// side, about 700 long, its arcs some hundreds.
fn drawn_spline() -> Vec<PathSeg> {
    let points: Vec<Vec3> = [
        [0.0, 0.0, 0.0],
        [55.0, -24.0, -20.0],
        [110.0, -10.0, 5.0],
        [165.0, 30.0, -4.0],
        [220.0, 14.0, 18.0],
        [275.0, -28.0, 30.0],
        [330.0, -40.0, 8.0],
        [385.0, -6.0, -12.0],
        [440.0, 22.0, 6.0],
        [495.0, -14.0, 24.0],
        [550.0, -30.0, 2.0],
        [605.0, 10.0, -14.0],
    ]
    .map(Vec3::from)
    .to_vec();
    solidcraft_geom::catmull_rom::beziers(&points).unwrap().into_iter().map(cubic).collect()
}

/// Along a long 3D spline the weld is one valid body of five faces, and so is each From/To of it and
/// each with a round face; a closed flat spline contour's is a ring with two faces a side.
#[test]
fn along_a_long_drawn_3d_spline_the_weld_has_a_face_a_side() {
    let arcs = exact_path(&drawn_spline()).unwrap();
    let length = path_length(&arcs).unwrap();
    assert!(arcs.len() > 100, "{} arcs", arcs.len());
    let round = FillOptions { run_out: None, face: Contour::Convex { height: 1.0 }, ..flat() };
    for (span, options) in [([0.0, length], flat()), ([0.0, length], round), ([123.4, 567.8], flat())] {
        let up = up_at(&arcs, UP, span[0], true).unwrap();
        let got = float_weld(&sub_path(&arcs, span).unwrap(), up, &fillet(), &options).unwrap();
        assert!(got.welds.len() == 1 && got.notes.is_empty(), "{:?}", got.notes);
        check(&got.welds[0], "a long 3D spline");
        assert_eq!(got.welds[0].record().faces.len(), 5);
        let bare = (volume(&got.welds[0]) / (span[1] - span[0]) / AREA - 1.0).abs();
        assert!(bare < 0.5, "{bare}");
    }
    // its ends shaped, the weld is still one solid: less off a rounded end than a straight one
    let whole = AREA * length;
    let mut left = Vec::new();
    for (ends, faces) in [([End::Taper; 2], 11), ([End::Round; 2], 5), ([End::Square, End::Taper], 8)] {
        let got = float_weld_ended(&arcs, UP, &fillet(), &flat(), ends).unwrap();
        check(&got.welds[0], &format!("{ends:?}"));
        assert_eq!(got.welds[0].record().faces.len(), faces, "{ends:?}");
        left.push(volume(&got.welds[0]));
    }
    assert!(left[0] < left[2] && left[1] < whole * 1.01 && left.iter().all(|v| *v > 0.9 * whole), "{left:?} of {whole}");
    // a wavy ring of eight spans round a circle of radius 60, the weld on its inside
    let at = |k: i32| f64::from(k) * PI / 4.0;
    let on = |a: f64| v((60.0 + 6.0 * (4.0 * a).det_cos()) * a.det_cos(), (60.0 + 6.0 * (4.0 * a).det_cos()) * a.det_sin(), 0.0);
    let way = |a: f64| {
        let (r, dr) = (60.0 + 6.0 * (4.0 * a).det_cos(), -24.0 * (4.0 * a).det_sin());
        v(dr * a.det_cos() - r * a.det_sin(), dr * a.det_sin() + r * a.det_cos(), 0.0) * (PI / 12.0)
    };
    let ring: Vec<PathSeg> =
        (0..8).map(|k| cubic([on(at(k)), on(at(k)) + way(at(k)), on(at((k + 1) % 8)) - way(at(k + 1)), on(at((k + 1) % 8))])).collect();
    let (body, notes) = one(&ring, &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(body.record().faces.len(), 6, "two faces a side and no ends");
}

/// What a weld along a long drawn 3D spline costs, step by step, against the sweep arc by arc it was
/// built with before, and against the least any bead can cost here: the kernel's plainest solid of
/// the same section (one straight extrusion), and checking and meshing the finished weld. A report,
/// run by name on its own.
#[test]
#[ignore = "a timing, run on its own"]
fn time_a_weld_along_a_long_3d_spline() {
    use std::time::Instant;
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1e3;
    let median = |work: &dyn Fn()| {
        let mut times: Vec<f64> = (0..21)
            .map(|_| {
                let from = Instant::now();
                work();
                ms(from)
            })
            .collect();
        times.sort_by(f64::total_cmp);
        times[10]
    };
    let path = drawn_spline();
    let arcs = exact_path(&path).unwrap();
    let length = path_length(&arcs).unwrap();
    eprintln!("TIME spline: {} arcs, {length:.0} mm", arcs.len());
    let region = fill_section(&fillet(), &flat()).unwrap().region;
    let (start, along) = station(&arcs, 0.0).unwrap();
    let [t, n] = affine::orthonormal_axes(along.into(), UP).unwrap();
    let plane = Plane { origin: start, x: left_of(t.into(), n.into()).unwrap(), y: n.into() };
    let display = |body: &Body| {
        // (a new body each time, so no mesh kept on it is counted)
        let shown = Body::from_record(body.record().clone()).unwrap();
        shown.mesh(&solidcraft_kernel::MeshTolerance::chord(0.02)).unwrap().triangles.len()
    };

    let fit = median(&|| drop(exact_path(&path).unwrap()));
    let section = median(&|| drop(fill_section(&fillet(), &flat()).unwrap()));
    let weld = float_weld(&arcs, UP, &fillet(), &flat()).unwrap().welds.remove(0);
    let solid = median(&|| drop(sweep_smooth(&plane, &region, &arcs, SMOOTH_TOL, [PathEnd::Square; 2]).unwrap().unwrap()));
    let whole = median(&|| drop(float_weld(&exact_path(&path).unwrap(), UP, &fillet(), &flat()).unwrap()));
    let part = sub_path(&arcs, [100.0, length - 100.0]).unwrap();
    let up = up_at(&arcs, UP, 100.0, true).unwrap();
    let dragged = median(&|| drop(float_weld(&part, up, &fillet(), &flat()).unwrap()));
    let checked = median(&|| drop(Body::from_record(weld.record().clone()).unwrap()));
    let drawn = median(&|| assert!(display(&weld) > 0));
    let plainest = median(&|| drop(extrude_planar_regions(&plane, std::slice::from_ref(&region), 0.0, length).unwrap()));
    eprintln!("TIME new: whole weld {whole:.2} ms (arcs with their proof {fit:.2}, section {section:.2}, solid {solid:.2})");
    eprintln!("TIME new: a From/To step {dragged:.2} ms, its picture {drawn:.2} ms ({} triangles)", display(&weld));
    let ended = |ends: [End; 2]| median(&|| drop(float_weld_ended(&arcs, UP, &fillet(), &flat(), ends).unwrap()));
    eprintln!(
        "TIME ends: square {:.2} ms, tapered {:.2} ms, rounded {:.2} ms",
        ended([End::Square; 2]),
        ended([End::Taper; 2]),
        ended([End::Round; 2])
    );
    // as before: the ends cut on their own and united with the rest
    let from = Instant::now();
    let l = 4.0_f64.min(piece_length(&arcs[0]).unwrap());
    let first = sub_path(&arcs, [0.0, l]).unwrap();
    let shape = EndShape::of(&fillet(), &region).unwrap();
    let cut = end_body(first[0], l, UP, &fillet(), &flat(), &shape, End::Round, true);
    let joined = cut.and_then(|tip| united(&[weld.clone(), tip]));
    eprintln!("TIME ends before: one rounded end cut and united {:.0} ms ({})", ms(from), if joined.is_ok() { "built" } else { "refused" });
    eprintln!("TIME limit: the kernel's plainest solid (a straight bar of this section) {plainest:.2} ms, checking a finished weld {checked:.2} ms");

    // the sweep arc by arc, as before: its solid, then its picture
    let mut run = Vec::new();
    let mut up = UP;
    for piece in &arcs {
        let (a, along) = station(&[*piece], 0.0).unwrap();
        let [t, n] = affine::orthonormal_axes(along.into(), up).unwrap();
        run.push((*piece, Plane { origin: a, x: left_of(t.into(), n.into()).unwrap(), y: n.into() }));
        up = up_at(&[*piece], n, piece_length(piece).unwrap(), false).unwrap();
    }
    let from = Instant::now();
    let bodies = exact_bodies(&region, &run);
    let pieces = bodies.as_ref().map_or(0, Vec::len);
    let before = bodies.and_then(|b| united(&b));
    let built = ms(from);
    match before {
        Ok(body) => {
            let from = Instant::now();
            let triangles = display(&body);
            let faces = body.record().faces.len();
            eprintln!("TIME before: {built:.0} ms in {pieces} sweep(s), {faces} faces, its picture {:.0} ms ({triangles} triangles)", ms(from));
        }
        Err(why) => eprintln!("TIME before: {built:.0} ms in {pieces} sweep(s), then refused: {why}"),
    }
    eprintln!("TIME gain: the weld {:.0} times faster", built / whole);
}

/// A part of a path that has turned out of its first plane stands as the whole weld does there: the
/// helix welded from its start to 60 and from 60 on fill what the whole does, with nothing twice;
/// its shaped ends take off no more than a line's do; and up the side of a frame (a corner out of
/// the plane) the section is the corner's.
#[test]
fn a_part_of_a_3d_path_stands_as_the_whole_weld_does() {
    let arcs = exact_path(&helix()).unwrap();
    let length = path_length(&arcs).unwrap();
    let whole = one(&arcs, &fillet(), &flat()).0;
    let part = |span: [f64; 2]| {
        let up = up_at(&arcs, UP, span[0], true).unwrap();
        let got = float_weld(&sub_path(&arcs, span).unwrap(), up, &fillet(), &flat()).unwrap();
        check(&got.welds[0], "a part");
        got.welds[0].clone()
    };
    let (before, after) = (part([0.0, 60.0]), part([60.0, length]));
    near(volume(&before) + volume(&after), volume(&whole), "two parts");
    near(volume(&united(&[before, after]).unwrap()), volume(&whole), "two parts as one");
    let ended = float_weld_ended(&arcs, UP, &fillet(), &flat(), [End::Taper; 2]).unwrap();
    check(&ended.welds[0], "tapered ends");
    let off = volume(&whole) - volume(&ended.welds[0]);
    let ramps = 2.0 * AREA * 2.0 * 2f64.sqrt();
    assert!((off / ramps - 1.0).abs() < 0.1, "the ends take off {off}, {ramps} on a line");
    assert_eq!(ended.welds[0].record().faces.len(), 11, "each side creased where an end starts, and no more");
    // along x, then up z: the sketch's up has turned to -x
    let corner = lines(&[v(0.0, 0.0, 0.0), v(30.0, 0.0, 0.0), v(30.0, 0.0, 20.0)]);
    for (s, ahead, want) in [(10.0, true, UP), (30.0, false, UP), (30.0, true, [-1.0, 0.0, 0.0]), (45.0, false, [-1.0, 0.0, 0.0])] {
        let got = up_at(&corner, UP, s, ahead).unwrap();
        assert!(len(Vec3::from(got) - Vec3::from(want)) < 1e-12, "{s}: {got:?}");
    }
}

/// W16: a spline dragged nearly straight (a sag of 1e-5 over 100, its radius near 5e7) builds as
/// one weld with no notice: the fit's lines meet at turns far under the zone tolerance; the weld is
/// the section along its length (100 to within 1e-9).
#[test]
fn along_a_nearly_straight_spline_the_weld_is_the_straight_one() {
    let flat_cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(33.0, 1e-5), p2: Vec2::new(66.0, -1e-5), p3: Vec2::new(100.0, 0.0) };
    let (body, notes) = one(&[PathSeg::Curve { plane: Plane::XY, seg: flat_cubic }], &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    close(volume(&body), AREA * 100.0, "along a nearly straight spline");
}

#[test]
fn pieces_apart_and_an_up_along_the_path_are_refused() {
    let apart = [line(v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)), line(v(11.0, 0.0, 0.0), v(20.0, 0.0, 0.0))];
    assert_eq!(float_weld(&apart, UP, &fillet(), &flat()).unwrap_err(), FloatRefusal::NotJoined { joint: 1 });
    let along = lines(&[v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0)]);
    assert!(matches!(float_weld(&along, UP, &fillet(), &flat()), Err(FloatRefusal::Invalid(_))));
    assert!(matches!(float_weld(&[], UP, &fillet(), &flat()), Err(FloatRefusal::Invalid(_))));
}

/// `p` turned 37° about the line through the origin along (1, 2, 3), then moved by (10, -20, 5).
fn moved(p: Vec3) -> Vec3 {
    turned(p) + v(10.0, -20.0, 5.0)
}

fn turned(p: Vec3) -> Vec3 {
    let turn = affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    affine::apply_point(&turn, p.into()).into()
}

#[test]
fn a_weld_moved_and_turned_with_its_path_is_the_same_weld_moved() {
    // T216: a line, a quarter arc (radius 30, the leg toward its centre) and a line
    let path = [
        line(v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0)),
        PathSeg::Arc { a: v(40.0, 0.0, 0.0), center: v(40.0, 30.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 },
        line(v(70.0, 30.0, 0.0), v(70.0, 60.0, 0.0)),
    ];
    let (here, _) = one(&path, &fillet(), &flat());
    close(volume(&here), AREA * (40.0 + 28.0 * FRAC_PI_2 + 30.0), "the chain");
    let there_path: Vec<PathSeg> = path
        .iter()
        .map(|p| match *p {
            PathSeg::Line { a, b } => line(moved(a), moved(b)),
            PathSeg::Arc { a, center, axis, angle } => PathSeg::Arc { a: moved(a), center: moved(center), axis: turned(axis), angle },
            _ => panic!("lines and arcs only"),
        })
        .collect();
    let there = float_weld(&there_path, turned(Vec3::from(UP)).into(), &fillet(), &flat()).unwrap();
    assert_eq!(there.welds.len(), 1);
    check(&there.welds[0], "moved weld");
    close(volume(&there.welds[0]), volume(&here), "moved weld");
    // the weld built here and then moved lies where the weld built there does
    let carried = transform(&here, v(10.0, -20.0, 5.0), Vec3::ZERO, v(1.0, 2.0, 3.0), 37f64.to_radians()).unwrap();
    let (a, b) = (carried.exact_bounds().unwrap(), there.welds[0].exact_bounds().unwrap());
    for (p, q) in [(a.min, b.min), (a.max, b.max)] {
        assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{a:?} against {b:?}");
    }
}

#[test]
fn a_spot_from_a_sketch_point_and_normal_is_the_same_spot_wherever_it_is() {
    let style = SpotLook::Marks.style();
    let total = |spot: &SpotWeld| -> f64 { spot_weld(spot).unwrap().iter().map(|p| volume(&p.body)).sum() };
    let here = SpotWeld { at: [0.0; 3], normal: UP, thicknesses: vec![1.5, 1.0], diameter: 5.0, style };
    // a sketch point on a tilted sketch plane, no part anywhere
    let there = SpotWeld { at: [3.0, -4.0, 7.0], normal: [1.0, 2.0, 2.0], ..here.clone() };
    close(total(&there), total(&here), "spot");
}

/// W16 review: a long, wiggly sketch spline, `y = 10 sin(2πx / 80)` over 400 mm as 20 cubic spans,
/// fitted as some 320 arcs, builds as one valid weld: the arcs are swept along together, not
/// united one by one (the kernel did not unite them). Five whole waves arrive as they leave, so
/// the turns add to nothing and the weld is the section's area times the arcs' length.
#[test]
fn along_a_long_wiggly_spline_the_weld_is_one_body() {
    let f = |x: f64| Vec2::new(x, 10.0 * (2.0 * PI * x / 80.0).det_sin());
    let d = |x: f64| Vec2::new(1.0, 10.0 * 2.0 * PI / 80.0 * (2.0 * PI * x / 80.0).det_cos());
    let h = 20.0;
    let path: Vec<PathSeg> = (0..20)
        .map(|i| {
            let (x0, x1) = (f64::from(i) * h, f64::from(i + 1) * h);
            let (p0, p3) = (f(x0), f(x1));
            PathSeg::Curve { plane: Plane::XY, seg: Seg2::Cubic { p0, p1: p0 + d(x0) * (h / 3.0), p2: p3 - d(x1) * (h / 3.0), p3 } }
        })
        .collect();
    let mut length = 0.0;
    for piece in &path {
        let PathSeg::Curve { seg, .. } = piece else { panic!("a sketch curve") };
        for s in seg.fit_arcs_within(FREE_CURVE_TOL, None, true).unwrap() {
            length += PathSeg::of_sketch(&Plane::XY, &s).length().unwrap();
        }
    }
    let (body, notes) = one(&path, &fillet(), &flat());
    assert!(notes.is_empty(), "{notes:?}");
    near(volume(&body), AREA * length, "along a long, wiggly spline");
    assert_eq!(body.record().faces.len(), 5, "a face a side and one at each end");
}

/// #24180 W35: a floating groove weld's root gap, root face, root radius and pass height follow the
/// parameter their expressions name, each field on its own.
#[test]
fn a_groove_s_lengths_follow_their_expressions() {
    let fields = ["root_gap", "root_face", "root_radius", "pass_height"];
    let saved = crate::weld::WeldSettings {
        weld_type: "butt".into(),
        groove: "u".into(),
        size: [("t".to_owned(), 10.0)].into(),
        path: Some(crate::weld::WeldPath { sketch: 1, curves: vec!["c1".into()], contours: Vec::new() }),
        root_gap: Some(1.0),
        root_face: Some(1.0),
        root_radius: Some(1.0),
        pass_height: Some(1.0),
        expressions: fields.iter().zip(1..).map(|(f, n)| ((*f).to_owned(), format!("{n}"))).collect(),
        ..Default::default()
    };
    saved.validate().unwrap();
    let now = saved.followed(|text, _| text.parse().map_err(|_| "no number".into())).unwrap().unwrap();
    assert_eq!([now.root_gap, now.root_face, now.root_radius, now.pass_height], [1.0, 2.0, 3.0, 4.0].map(Some));
}
