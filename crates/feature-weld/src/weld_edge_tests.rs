//! Edge welds: the cap along a line and along a line and an arc against their closed-form volumes,
//! the flush mark, a corner wrapped round or sharp, legs over a fold; and the weld on plates standing side by side: the cap
//! read from the stack, a step and a gap within and beyond the tolerance, each refusal, the plates
//! unchanged; the weld along a flush joint found between two plates (as on its picks, following the
//! plates turned, moved and read back; an inside corner or a third part refused).

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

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
    let th = 2.0 * (c / r).det_asin();
    r * r / 2.0 * (th - th.det_sin())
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
    std::thread::scope(|sc| {
        let handles: Vec<_> = [(6.0, 1.5), (2.0, 0.5), (6.0, 3.0), (20.0, 1.0)]
            .into_iter()
            .map(|(w, h)| {
                sc.spawn(move || {
                    let e = edge_weld(&straight([-w / 2.0, w / 2.0], EdgeFace::Convex { height: h })).unwrap();
                    check(&e.body, "cap");
                    close(volume(&e.body), segment(w, h) * 30.0, 1e-9, "cap volume");
                    assert!(e.notices.is_empty());
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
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
    assert!(matches!(e.notices[..], [EdgeNotice::Path(SeamNotice::Corner { joint: 1, .. }, _), EdgeNotice::Corner { .. }]), "{:?}", e.notices);
    // two straight caps share at most their overlap at the corner, a w x w x h box; the wrap adds
    // at most a quarter of the segment turned at w / 2
    let two = 2.0 * segment(6.0, 1.5) * 30.0;
    let v = volume(&e.body);
    assert!(v > two - 6.0 * 6.0 * 1.5 && v < two + segment(6.0, 1.5) * 3.0 * FRAC_PI_2, "{v} against {two}");
}

/// The first moment about the path of the outer half of a cap 6 wide: `o × z(o)` over its offsets.
fn outer_moment(face: EdgeFace) -> f64 {
    match face {
        EdgeFace::Flush => FLUSH_MARK * 9.0 / 2.0,
        EdgeFace::Convex { height: h } => {
            let r = (9.0 + h * h) / (2.0 * h);
            (r.det_powi(3) - (r * r - 9.0).det_powf(1.5)) / 3.0 - (r - h) * 9.0 / 2.0
        }
        EdgeFace::Concave { depth: d } => {
            // the toes FLUSH_MARK + d high, the arc's centre above the dip
            let r = (9.0 + d * d) / (2.0 * d);
            (FLUSH_MARK + r) * 9.0 / 2.0 - (r.det_powi(3) - (r * r - 9.0).det_powf(1.5)) / 3.0
        }
        // the corner test takes the three plain faces; NaN fails any comparison
        EdgeFace::Blended { .. } | EdgeFace::Crowned { .. } => f64::NAN,
    }
}

#[test]
fn a_sharp_corner_runs_the_cap_on_to_its_mitre() {
    // up +y, then turning right by `turn` (the outer side the left): at offset o each outer half
    // runs on o × tan(turn / 2) to the mitre, so a sharp corner adds 2 tan(turn / 2) M where the
    // wrap adds turn × M, M the outer half's first moment about the path
    let faces = [EdgeFace::Flush, EdgeFace::Convex { height: 1.5 }, EdgeFace::Concave { depth: 1.5 }];
    let turns_list = [([30.0, 30.0, 0.0], FRAC_PI_2, true), ([30.0, 60.0, 0.0], FRAC_PI_4, false)];
    let cases: Vec<_> = faces.into_iter().flat_map(|face| turns_list.into_iter().map(move |(to, turn, square)| (face, to, turn, square))).collect();
    std::thread::scope(|sc| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(face, to, turn, square)| {
                sc.spawn(move || {
                    let weld = EdgeWeld {
                        start: [0.0, 0.0, 0.0],
                        path: vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Line { to }],
                        normal: [0.0, 0.0, 1.0],
                        across: vec![[-3.0, 3.0]],
                        face,
                    };
                    let wrap = edge_weld(&weld).unwrap();
                    let sharp = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], EdgeCorner::Material).unwrap();
                    check(&sharp.body, "sharp corner");
                    assert_eq!(sharp.body.lumps().unwrap().len(), 1);
                    // the same corners, each saying how its cap was built: a mitre here, a wrap in `edge_weld`
                    // (each corner's place, for the Weld panel to draw, is told beside it)
                    let turns = |e: &Edge, corner: EdgeCorner| -> Vec<SeamNotice> {
                        e.notices
                            .iter()
                            .filter(|n| !matches!(n, EdgeNotice::Corner { .. }))
                            .map(|n| match *n {
                                EdgeNotice::Path(t, c) if c == corner => t,
                                ref other => panic!("{other:?} is not a corner built {corner:?}"),
                            })
                            .collect()
                    };
                    assert_eq!(turns(&sharp, EdgeCorner::Material), turns(&wrap, EdgeCorner::Wrap));
                    let more = (2.0 * (turn / 2.0).det_tan() - turn) * outer_moment(face);
                    close(volume(&sharp.body) - volume(&wrap.body), more, 1e-6, "sharp against wrap");
                    // rounded (pg2): bent round the inner toes' corner, its outside an arc as wide as the
                    // cap, so rounder than the wrap; one piece, the same notices
                    let round = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], EdgeCorner::Round).unwrap();
                    check(&round.body, "rounded corner");
                    assert_eq!(round.body.lumps().unwrap().len(), 1);
                    assert_eq!(turns(&round, EdgeCorner::Round), turns(&wrap, EdgeCorner::Wrap));
                    assert!(volume(&round.body) < volume(&wrap.body) - 1e-3, "rounded against wrap");
                    if square {
                        // the next piece (along +x, its toes at y 27 and 33) is met, not passed
                        let b = round.body.exact_bounds().unwrap();
                        assert!(b.max.y < 33.0 + 1e-6, "{b:?}");
                        // turned about the inner toes' corner (3, 27): nothing swept inside it (no fold)
                        assert!(round.body.face_hits_by_ray([3.5, 26.5, 10.0], [0.0, 0.0, -1.0]).unwrap().is_empty());
                        if face == EdgeFace::Flush {
                            // the plan area: the two pieces, each ending 3 short of the corner where the
                            // bend starts (2 × 27 × 6), and the quarter disc of radius 6 about (3, 27)
                            let area = 324.0 + 9.0 * std::f64::consts::PI;
                            close(volume(&round.body), FLUSH_MARK * area, 1e-6, "rounded corner's volume");
                        }
                    }
                    if square {
                        // the plates' square corner is covered sharp, not wrapped
                        let near = |b: &Body| !b.face_hits_by_ray([-2.9, 32.9, 10.0], [0.0, 0.0, -1.0]).unwrap().is_empty();
                        assert!(near(&sharp.body) && !near(&wrap.body));
                    }
                    if square && matches!(face, EdgeFace::Concave { .. }) {
                        // the inner sides meet at the mitre: past it the next piece's dip, not the first's toe
                        let top = |b: &Body| {
                            b.face_hits_by_ray([2.0, 29.5, 10.0], [0.0, 0.0, -1.0]).unwrap().iter().fold(f64::NEG_INFINITY, |m, h| m.max(h.point[2]))
                        };
                        let want = 3.95 - (3.75_f64.det_powi(2) - 0.25).sqrt();
                        for b in [&sharp.body, &wrap.body] {
                            close(top(b), want, 1e-6, "inner side at the mitre");
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// pg2 W2: a corner clicked on its own turns as asked, the others as the whole weld; each corner
/// is told by its point, for the Weld panel to draw.
#[test]
fn each_corner_turns_as_its_own_point_asks() {
    // up +y, right along +x, down -y: two right turns, at (0, 30) and (30, 30); the first sharp,
    // the second wrapped as the weld, so the cap is one sharp corner's run-on more than all wrapped
    let face = EdgeFace::Convex { height: 1.5 };
    let weld = EdgeWeld {
        start: [0.0, 0.0, 0.0],
        path: vec![SeamPiece::Line { to: [0.0, 30.0, 0.0] }, SeamPiece::Line { to: [30.0, 30.0, 0.0] }, SeamPiece::Line { to: [30.0, 0.0, 0.0] }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face,
    };
    let wrap = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], EdgeCorner::Wrap).unwrap();
    let one = EdgeCorners { all: EdgeCorner::Wrap, at: vec![([0.0, 30.0, 0.0], EdgeCorner::Material)], wrap_sharp: false };
    let mixed = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], one).unwrap();
    check(&mixed.body, "one corner sharp");
    let more = (2.0 * FRAC_PI_4.det_tan() - FRAC_PI_2) * outer_moment(face);
    close(volume(&mixed.body) - volume(&wrap.body), more, 1e-6, "one sharp corner against all wrapped");
    let told: Vec<[f64; 3]> = mixed
        .notices
        .iter()
        .filter_map(|n| match n {
            EdgeNotice::Corner { at, .. } => Some(*at),
            _ => None,
        })
        .collect();
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9);
    assert!(told.len() == 2 && near(told[0], [0.0, 30.0, 0.0]) && near(told[1], [30.0, 30.0, 0.0]), "{told:?}");
}

#[test]
fn legs_over_a_fold_flow_round_it_or_stop_at_its_mitre() {
    // a 12 wide flush cap along a block's top to its end at x 0, then down the end; and along a
    // floor into a wall at x 40, then up the wall
    let leg = |start: [f64; 3], to: [f64; 3], normal: [f64; 3]| EdgeWeld {
        start,
        path: vec![SeamPiece::Line { to }],
        normal,
        across: vec![[-6.0, 6.0]],
        face: EdgeFace::Flush,
    };
    let over = [leg([40.0, 6.0, 0.0], [0.0, 6.0, 0.0], [0.0, 0.0, 1.0]), leg([0.0, 6.0, 0.0], [0.0, 6.0, -40.0], [-1.0, 0.0, 0.0])];
    let into = [leg([0.0, 6.0, 0.0], [40.0, 6.0, 0.0], [0.0, 0.0, 1.0]), leg([40.0, 6.0, 0.0], [40.0, 6.0, 40.0], [-1.0, 0.0, 0.0])];
    let legs = 2.0 * 40.0 * 12.0 * FLUSH_MARK;
    let square = 12.0 * FLUSH_MARK * FLUSH_MARK;
    let flows = edge_weld_folded(&over, [EdgeEnd::Square; 2], EdgeCorner::Wrap).unwrap();
    check(&flows.body, "flows round");
    // the section turned a quarter about its foot: a quarter of a disc as high as the mark, 12 long
    close(volume(&flows.body), legs + FRAC_PI_4 * square, 1e-6, "flows round");
    assert_eq!(flows.body.lumps().unwrap().len(), 1);
    // following the material, the legs' own corners mitre; the fold flows round the same
    let material = edge_weld_folded(&over, [EdgeEnd::Square; 2], EdgeCorner::Material).unwrap();
    close(volume(&material.body), legs + FRAC_PI_4 * square, 1e-6, "following the material");
    // into a fold the legs stop at the mitre, the corner's square once
    let inside = edge_weld_folded(&into, [EdgeEnd::Square; 2], EdgeCorner::Wrap).unwrap();
    check(&inside.body, "into a fold");
    close(volume(&inside.body), legs - square, 1e-6, "into a fold");
    // legs that do not meet are refused
    let apart = [over[0].clone(), leg([0.0, 6.0, -1.0], [0.0, 6.0, -40.0], [-1.0, 0.0, 0.0])];
    assert!(matches!(edge_weld_folded(&apart, [EdgeEnd::Square; 2], EdgeCorner::Wrap), Err(EdgeRefusal::Invalid(_))));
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
    on_two_by(second, gap, face, &WeldSettings::default())
}

/// [`on_two`] of a weld with these settings.
fn on_two_by(second: f64, gap: f64, face: Option<EdgeFace>, settings: &WeldSettings) -> Result<Edge> {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0 + gap, 6.0 + gap, second));
    let (ra, rb) = (a.try_record().unwrap().clone(), b.try_record().unwrap().clone());
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 4.5 + gap, 15.0) }];
    let got = edge_weld_on(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], face, settings, Level::C);
    assert_eq!(a.try_record().unwrap(), &ra, "plate 1 changed");
    assert_eq!(b.try_record().unwrap(), &rb, "plate 2 changed");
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

/// W639: `s` is the weld metal thickness in all, from the face to the bottom of the penetration (ISO 2553:2019 Table 6
/// No. 7). Two 3 mm plates, 6 wide in all and 30 long, `s` 3: under a convex cap 1.5 high lie 1.5 more, 6 x 1.5 x 30 =
/// 270 mm3; under the flush mark of 0.2, 2.8; under a face dipping 1, 0.2 thick in its middle, 2.8 too. `s` 1 under the
/// cap 1.5 high leaves nothing in the plates, and is told.
#[test]
fn an_edge_weld_s_thickness_is_its_face_and_its_depth_together_w639() {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let plates = [EdgePlate { body: &a, end: end(&a, 1.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 4.5, 15.0) }];
    let laid = |face: EdgeFace, s: Option<f64>| {
        let settings = WeldSettings { size: s.map(|s| ("s".to_owned(), s)).into_iter().collect(), ..WeldSettings::default() };
        edge_weld_on(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], Some(face), &settings, Level::C).unwrap()
    };
    let convex = EdgeFace::Convex { height: 1.5 };
    for (what, face, depth) in [("convex", convex, 1.5), ("flush", EdgeFace::Flush, 2.8), ("concave", EdgeFace::Concave { depth: 1.0 }, 2.8)] {
        let deep = laid(face, Some(3.0));
        check(&deep.body, what);
        close(volume(&deep.body) - volume(&laid(face, None).body), 6.0 * depth * 30.0, 1e-6, what);
        assert!((deep.body.exact_bounds().unwrap().min.z + depth).abs() < 1e-6 && deep.notices.is_empty(), "{what}: {:?}", deep.notices);
    }
    assert!(laid(EdgeFace::Convex { height: 1.0 }, Some(1.2)).notices.is_empty(), "0.2 left is drawn");
    let shallow = laid(convex, Some(1.0));
    close(volume(&shallow.body), volume(&laid(convex, None).body), 1e-9, "nothing in the plates");
    assert!(matches!(shallow.notices[..], [EdgeNotice::Shallow { asked, height }] if asked == 1.0 && height == 1.5), "{:?}", shallow.notices);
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
    let (c, s) = (th.det_cos(), th.det_sin());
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

#[test]
fn a_width_asked_for_holds_where_the_stack_is_narrow_at_the_start() {
    // a mitre's walls: the stack 2 wide at the path's start and 7 from y 10, one piece; w 6 is
    // the cap's width, not the narrow start's 2
    let a = box_solid(Vec3::new(0.0, 0.0, -15.0), Vec3::new(1.0, 30.0, 0.0)).unwrap();
    let near = box_solid(Vec3::new(1.0, 0.0, -15.0), Vec3::new(2.0, 10.0, 0.0)).unwrap();
    let wide = box_solid(Vec3::new(1.0, 10.0, -15.0), Vec3::new(7.0, 30.0, 0.0)).unwrap();
    let b = solidcraft_kernel::union_all(&[&near, &wide]).unwrap();
    let plates = [EdgePlate { body: &a, end: end(&a, 0.5, 15.0) }, EdgePlate { body: &b, end: end(&b, 1.5, 5.0) }];
    let mut s = WeldSettings::default();
    s.size.insert("w".into(), 6.0);
    let e = edge_weld_on(&plates, [1.0, 0.0, 0.0], &[SeamPiece::Line { to: [1.0, 30.0, 0.0] }], Some(EdgeFace::Flush), &s, Level::C).unwrap();
    let bb = e.body.exact_bounds().unwrap();
    close(bb.max.x - bb.min.x, 6.0, 1e-6, "the cap's width");
    // the stack goes from 2 to 7, the cap stays 6: no word of a width that changes (B23-9)
    assert!(!e.notices.iter().any(|n| matches!(n, EdgeNotice::Drift { .. })), "{:?}", e.notices);
}

/// Two flat bars 40 wide and 40 deep, tops at z 0, mitred along x = y from the inside corner at
/// (40, 40) to the outside one at the origin; the second's outside corner cut back to (0, `back`).
fn mitred_bars(back: f64) -> [Body; 2] {
    let bar = |outline: &[[f64; 2]]| {
        let at: Vec<[f64; 3]> = outline.iter().map(|&[x, y]| [x, y, -40.0]).collect();
        profiles::extrude_curves(&closed(&at), [0.0, 0.0, 1.0], 40.0, true).unwrap()
    };
    [bar(&[[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [40.0, 40.0]]), bar(&[[0.0, back], [40.0, 40.0], [40.0, 100.0], [0.0, 100.0]])]
}

/// The weld tool's edge weld (each plate melted [`EDGE_MELT`] in) on two plates, in one straight run.
fn melted_on([a, b]: [(&Body, usize); 2], from: [f64; 3], to: [f64; 3]) -> Result<Edge> {
    let plates = [EdgePlate { body: a.0, end: a.1 }, EdgePlate { body: b.0, end: b.1 }];
    let asked = EdgeAsked { melt: true, ..EdgeAsked::default() };
    edge_weld_on_as(&plates, from, &[SeamPiece::Line { to }], &asked, &WeldSettings::default(), Level::C)
}

/// W310: at a mitre's outside corner both bars are a point, nothing wide across the seam. The cap
/// is the one of the rest of the seam, 2 melted into each bar: 4 wide and 1 high, 2.7956 mm² along
/// 40 √2 = 56.569 mm, 158.14 mm³, whichever way the path runs. It was refused, or 0.1 wide with
/// From just inside the corner.
#[test]
fn a_mitre_s_top_seam_is_welded_to_its_outside_corner() {
    let [a, b] = mitred_bars(0.0);
    let on = [(&a, end(&a, 60.0, 20.0)), (&b, end(&b, 20.0, 60.0))];
    let (inside, outside) = ([40.0, 40.0, 0.0], [0.0; 3]);
    for (from, to) in [(inside, outside), (outside, inside)] {
        let e = melted_on(on, from, to).unwrap();
        check(&e.body, "mitre");
        assert!(e.notices.is_empty(), "{:?}", e.notices);
        close(volume(&e.body), segment(4.0, 1.0) * 40.0 * std::f64::consts::SQRT_2, 1e-6, "the whole seam");
    }
    let near = [0.05, 0.05, 0.0];
    for (from, to) in [(inside, near), (near, inside)] {
        let e = melted_on(on, from, to).unwrap();
        close(volume(&e.body), segment(4.0, 1.0) * 39.95 * std::f64::consts::SQRT_2, 1e-6, "to just inside the corner");
    }
}

/// W310: the gap is read at the point too. The second bar's corner cut back to (0, 4) stands
/// 2 √2 = 2.83 square off the first bar's cut, at (2, 2), where the seam they share ends (2.82 to
/// the point of its own cut nearest there).
#[test]
fn a_mitre_that_opens_towards_its_outside_corner_is_checked_there() {
    let [a, b] = mitred_bars(4.0);
    let on = [(&a, end(&a, 60.0, 20.0)), (&b, end(&b, 20.0, 60.0))];
    let got = melted_on(on, [40.0, 40.0, 0.0], [2.0, 2.0, 0.0]);
    assert!(
        matches!(got, Err(EdgeRefusal::GapTooWide { gap, .. }) if (gap - 2.0 * std::f64::consts::SQRT_2).abs() < 0.02),
        "{:?}",
        got.map(|e| e.notices)
    );
}

/// W310: a plate that stops short of the path's end is no point there: still refused.
#[test]
fn a_plate_shorter_than_the_path_is_refused() {
    let a = plate(0.0, 3.0, 0.0);
    let b = box_solid(Vec3::new(3.0, 0.0, -15.0), Vec3::new(6.0, 20.0, 0.0)).unwrap();
    let got = melted_on([(&a, end(&a, 1.5, 15.0)), (&b, end(&b, 4.5, 15.0))], [3.0, 0.0, 0.0], [3.0, 30.0, 0.0]);
    assert!(matches!(got, Err(EdgeRefusal::NotAlongside { plate: 1 })), "{:?}", got.map(|e| e.notices));
}

/// W310: two 2 mm sheets face to face along y = 0, one edge welded: of triangles (corners under
/// 90 degrees, nothing below either end of the edge) and of L shapes, up to the notch's inside
/// corner, whose other leg is 60 high. Each edge is 60 long and its sheets level: 4 wide, 1 high.
#[test]
fn an_edge_that_ends_at_a_sharp_or_an_inside_corner_is_welded_whole() {
    let triangle: &[[f64; 2]] = &[[0.0, 0.0], [60.0, 0.0], [30.0, -40.0]];
    let notched: &[[f64; 2]] = &[[0.0, 100.0], [40.0, 100.0], [40.0, 40.0], [100.0, 40.0], [100.0, 0.0], [0.0, 0.0]];
    for (what, outline, from, to) in
        [("triangles", triangle, [0.0, 0.0, 0.0], [60.0, 0.0, 0.0]), ("notch", notched, [100.0, 0.0, 40.0], [40.0, 0.0, 40.0])]
    {
        // the outline is in x and z, in the order that turns about +y, the way it is extruded
        let sheet = |y: f64| {
            let at: Vec<[f64; 3]> = outline.iter().map(|&[x, z]| [x, y, z]).collect();
            profiles::extrude_curves(&closed(&at), [0.0, 1.0, 0.0], 2.0, true).unwrap()
        };
        let (a, b) = (sheet(-2.0), sheet(0.0));
        let on = [(&a, end(&a, 50.0, -1.0)), (&b, end(&b, 50.0, 1.0))];
        for (from, to) in [(from, to), (to, from)] {
            let e = melted_on(on, from, to).unwrap_or_else(|e| panic!("{what}: {e}"));
            check(&e.body, what);
            assert!(e.notices.is_empty(), "{what}: {:?}", e.notices);
            close(volume(&e.body), segment(4.0, 1.0) * 60.0, 1e-6, what);
        }
    }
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
    // a flat cap fills as much as the 1.5 cap a new weld opens with, and no more
    assert!(matches!(on_two(-2.0, 0.0, Some(EdgeFace::Flush)), Err(EdgeRefusal::EndsApart { step }) if (step - 2.0).abs() < 1e-9));
}

/// W400 (B40-10, B40-11, B5-15): on two 3 mm sheets, 30 long, one end lower, the cap reaches down to
/// both. Flat, 0.3 lower: 0.2 thick on the higher end and 0.5 on the lower, (0.6 + 1.5) · 30 = 63 mm³,
/// within the tolerance and not told; 1 lower: (0.6 + 3.6) · 30 = 126 mm³, told. Convex, 0.3 lower:
/// the whole 1.5 high cap on the higher end and 3 · 0.3 · 30 = 27 mm³ under it.
#[test]
fn a_cap_on_uneven_ends_reaches_down_to_the_lower_one_w400() {
    let cap = segment(6.0, 1.5) * 30.0;
    for (lower, face, want, told) in
        [(0.3, Some(EdgeFace::Flush), 63.0, false), (1.0, Some(EdgeFace::Flush), 126.0, true), (0.3, None, cap + 27.0, false)]
    {
        let what = format!("{lower} lower, {face:?}");
        let e = on_two(-lower, 0.0, face).unwrap();
        check(&e.body, &what);
        close(volume(&e.body), want, 1e-6, &what);
        assert!((e.body.exact_bounds().unwrap().min.z + lower).abs() < 1e-6, "{what}: down to the lower end");
        assert_eq!(e.notices.iter().any(|n| matches!(n, EdgeNotice::Step { .. })), told, "{what}: {:?}", e.notices);
        assert_eq!(e.notices.len(), usize::from(told), "{what}: {:?}", e.notices);
    }
}

/// W400 (B31-3): the ends count under the cap only. The second plate, level for 5 mm, then falls 0.8:
/// its cap melts 2 mm in, so it stands on level ends, 4 wide and 1 high, with nothing to tell.
#[test]
fn an_end_that_falls_away_beside_the_cap_is_no_step_w400() {
    let a = plate(0.0, 3.0, 0.0);
    let b = solidcraft_kernel::union_all(&[&plate(3.0, 8.0, 0.0), &plate(8.0, 13.0, -0.8)]).unwrap();
    let e = melted_on([(&a, end(&a, 1.5, 15.0)), (&b, end(&b, 5.0, 15.0))], [3.0, 0.0, 0.0], [3.0, 30.0, 0.0]).unwrap();
    assert!(e.notices.is_empty(), "{:?}", e.notices);
    close(volume(&e.body), segment(4.0, 1.0) * 30.0, 1e-6, "on level ends");
}

#[test]
fn a_gap_is_bridged_with_a_notice_and_refused_past_the_cap() {
    let e = on_two(0.0, 0.5, None).unwrap();
    check(&e.body, "gap");
    assert!(matches!(e.notices[..], [EdgeNotice::Gap { by }] if (by - 0.5).abs() < 1e-9), "{:?}", e.notices);
    // flat (W400, B40-10): the mark over both sheets and the gap, 6.5 · 0.2 · 30 = 39 mm³; as wide a
    // gap as the cap a new weld opens with, a quarter of 9 mm with the sheets 3 apart
    let flat = on_two(0.0, 0.5, Some(EdgeFace::Flush)).unwrap();
    check(&flat.body, "flat over a gap");
    close(volume(&flat.body), 39.0, 1e-6, "flat over a gap");
    assert!(matches!(flat.notices[..], [EdgeNotice::Gap { by }] if (by - 0.5).abs() < 1e-9), "{:?}", flat.notices);
    let wide = on_two(0.0, 3.0, Some(EdgeFace::Flush));
    assert!(matches!(wide, Err(EdgeRefusal::GapTooWide { fits, .. }) if (fits - 2.25).abs() < 1e-9), "{:?}", wide.map(|e| e.notices));
    assert!(matches!(on_two(0.0, 2.0, Some(EdgeFace::Convex { height: 1.0 })), Err(EdgeRefusal::GapTooWide { .. })));
}

/// W645: plates 3 thick, 0.5 apart: told past 10 % of 3 = 0.3. With an own value of 0.6 it is not, with 0.4 it is. An
/// own value of 10 lets no cap 1 high bridge a gap of 2, nor a flat one, which fills 6 / 4 = 1.5, a step of 2.
/// Nor does an own drift let a joint move out from under the cap.
#[test]
fn an_own_value_silences_a_gap_the_cap_fills_and_no_other_w645() {
    let own = |key: &str, value: f64| WeldSettings { tolerances: [(key.to_owned(), value)].into(), ..Default::default() };
    assert!(on_two_by(0.0, 0.5, None, &own("gap", 0.6)).unwrap().notices.is_empty());
    assert!(matches!(on_two_by(0.0, 0.5, None, &own("gap", 0.4)).unwrap().notices[..], [EdgeNotice::Gap { .. }]));
    let cap = Some(EdgeFace::Convex { height: 1.0 });
    let wide = on_two_by(0.0, 2.0, cap, &own("gap", 10.0));
    assert!(matches!(wide, Err(EdgeRefusal::GapTooWide { .. })), "{:?}", wide.map(|e| e.notices));
    // (as wide as the cap is high: nor that)
    let level = on_two_by(0.0, 1.0, cap, &own("gap", 10.0));
    assert!(!matches!(&level, Ok(edge) if edge.notices.is_empty()), "nothing told");
    let apart = on_two_by(-2.0, 0.0, Some(EdgeFace::Flush), &own("misalignment", 10.0));
    assert!(matches!(apart, Err(EdgeRefusal::EndsApart { .. })), "{:?}", apart.map(|e| e.notices));
    // the joint moves 2, from x 3 to x 5: over half a cap 2 wide, which it leaves, not half of one 5 wide
    let prism = |corners: [[f64; 2]; 4]| {
        let ring: Vec<[f64; 3]> = corners.iter().map(|&[x, y]| [x, y, -15.0]).collect();
        profiles::extrude_curves(&closed(&ring), [0.0, 0.0, 1.0], 15.0, true).unwrap()
    };
    let (a, b) = (prism([[0.0, 0.0], [3.0, 0.0], [5.0, 30.0], [0.0, 30.0]]), prism([[3.0, 0.0], [8.0, 0.0], [8.0, 30.0], [5.0, 30.0]]));
    let plates = [EdgePlate { body: &a, end: end(&a, 1.0, 15.0) }, EdgePlate { body: &b, end: end(&b, 7.0, 15.0) }];
    let moved = |width: f64| {
        let asked = EdgeAsked { width: Some(width), ..EdgeAsked::default() };
        edge_weld_on_as(&plates, [3.0, 0.0, 0.0], &[SeamPiece::Line { to: [3.0, 30.0, 0.0] }], &asked, &own("drift", 10.0), Level::C)
    };
    assert!(matches!(moved(2.0), Err(EdgeRefusal::JointMoves { by, .. }) if (by - 2.0).abs() < 1e-6));
    assert!(moved(5.0).unwrap().notices.is_empty());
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
    let found = edge_weld_found([&a, &b], &found_at([&a, &b], [3.0, 15.0, 0.0]), None, [End::Square; 2], &WeldSettings::default(), Level::C).unwrap();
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
    let moved = |p: &Body| Body::from_record(solidcraft_kernel::transform_matrix(p, m).unwrap().try_record().unwrap().clone()).unwrap();
    let weld = |a: &Body, b: &Body, mid: [f64; 3]| {
        edge_weld_found([a, b], &found_at([a, b], mid), None, [End::Square; 2], &WeldSettings::default(), Level::C).unwrap()
    };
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
    let got = edge_weld_found([&base, &stem], &corner, None, [End::Square; 2], &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(EdgeRefusal::Invalid(_))), "{got:?}");
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    let mut joint = found_at([&a, &b], [3.0, 15.0, 0.0]);
    joint.faces[1].part = 2;
    let got = edge_weld_found([&a, &b], &joint, None, [End::Square; 2], &WeldSettings::default(), Level::C);
    assert!(matches!(got, Err(EdgeRefusal::Invalid(_))), "{got:?}");
}

/// A circular segment `w` wide and `h` high turned a quarter about its chord: its volume (the
/// quarter turn times the segment's first moment about the chord).
fn quarter_turn(w: f64, h: f64) -> f64 {
    let c = w / 2.0;
    let r = (c * c + h * h) / (2.0 * h);
    FRAC_PI_2 * (2.0 * c.det_powi(3) / 3.0 - segment(w, h) * (r - h))
}

/// The runs of an edge weld on plates at x 0..3 and 3..6 (y 0..30, z -15..0), along the flush
/// joints whose runs' middles are `mids`.
fn runs_on(mids: &[[f64; 3]]) -> Vec<EdgeRun> {
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    mids.iter()
        .map(|&mid| {
            let joint = found_at([&a, &b], mid);
            let edge = edge_weld_found([&a, &b], &joint, None, [End::Square; 2], &WeldSettings::default(), Level::C).unwrap();
            EdgeRun { edge, path: joint.path, normal: joint.air, arc: joint.arc }
        })
        .collect()
}

/// How many flat faces of `weld` look away from the middle of those plates: the ends of its
/// caps (a cap's foot looks into the plates).
fn ends_left(weld: &Body) -> usize {
    let middle = Vec3::new(3.0, 15.0, -7.5);
    (0..weld.face_count())
        .filter(|&f| {
            let Some(m) = weld.face_plane_normal(f).unwrap() else { return false };
            weld.face_square_level(f, m.value.into(), middle).unwrap().is_some_and(|l| l.level > 0.0)
        })
        .count()
}

/// The plates' top, the side at y 30, the bottom and the side at y 0: the middles of their runs.
const ROUND: [[f64; 3]; 4] = [[3.0, 15.0, 0.0], [3.0, 30.0, -7.5], [3.0, 15.0, -15.0], [3.0, 0.0, -7.5]];

#[test]
fn two_runs_that_meet_at_the_plates_corner_are_one_weld_round_it() {
    let runs = runs_on(&ROUND[..2]);
    let paths: Vec<[[f64; 3]; 2]> = runs.iter().map(|r| r.path).collect();
    assert!(free_ends(&paths).iter().all(|f| f[0] != f[1]), "each run has one free end: {paths:?}");
    let got = edge_welds_joined(runs, EdgeCorner::Wrap).unwrap();
    assert_eq!(got.len(), 1, "one weld");
    let (e, closed) = &got[0];
    assert!(!*closed, "two free ends");
    check(&e.body, "round the corner");
    close(volume(&e.body), segment(6.0, 1.5) * 45.0 + quarter_turn(6.0, 1.5), 1e-6, "two caps and the turn between them");
    assert_eq!(ends_left(&e.body), 2, "only the two free ends are left");
    // over this fold rounded is the wrapped shape, so the corner is told as one that does not round
    // (W128: "Click to round this corner" did nothing)
    let rounded = edge_welds_joined(runs_on(&ROUND[..2]), EdgeCorner::Round).unwrap();
    close(volume(&rounded[0].0.body), volume(&e.body), 1e-9, "rounded as wrapped");
    assert!(e.notices.iter().any(|n| matches!(n, EdgeNotice::Corner { rounds: false, .. })), "{:?}", e.notices);
    // wrap box off: both caps run on to the mitre and cover the plates' square corner, each
    // run-on the section's first moment about its foot
    let got = edge_welds_joined(runs_on(&ROUND[..2]), EdgeCorner::Material).unwrap();
    assert_eq!(got.len(), 1, "one weld, sharp");
    check(&got[0].0.body, "sharp round the corner");
    let moment = quarter_turn(6.0, 1.5) / FRAC_PI_2;
    close(volume(&got[0].0.body), segment(6.0, 1.5) * 45.0 + 2.0 * moment, 1e-6, "two caps and their run-ons to the mitre");
    assert_eq!(ends_left(&got[0].0.body), 2, "only the two free ends are left");
    // runs that do not meet (the top and the bottom) stay two welds
    let two = edge_welds_joined(runs_on(&[ROUND[0], ROUND[2]]), EdgeCorner::Wrap).unwrap();
    assert_eq!(two.len(), 2);
    assert!(two.iter().all(|(e, closed)| !*closed && ends_left(&e.body) == 2));
}

/// W518: two flat caps 4 wide and 0.2 high, each 60 long, that meet over a 45 degree tip: 0.8 mm2 along 120 = 96.
/// Wrapped for being sharp, the corner adds the section's moment about its foot, 0.08, for each of its 3 pi / 4
/// radians. Where that does not join the caps it is mitred: 0.16 tan 67.5. Where nothing joins them they stay two
/// caps and the turn, the corner told all the same.
#[test]
fn a_sharp_corner_whose_wrap_does_not_join_is_mitred_w518() {
    let runs = || -> Vec<EdgeRun> {
        let far = 60.0 * FRAC_1_SQRT_2;
        [([60.0, 0.0, 0.0], [0.0, -1.0, 0.0]), ([far, far, 0.0], [-FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0])]
            .into_iter()
            .map(|(start, normal)| {
                let path = vec![SeamPiece::Line { to: [0.0; 3] }];
                let edge = edge_weld(&EdgeWeld { start, path, normal, across: vec![[-2.0, 2.0]], face: EdgeFace::Flush }).unwrap();
                EdgeRun { edge, path: [start, [0.0; 3]], normal, arc: None }
            })
            .collect()
    };
    let corners = EdgeCorners { wrap_sharp: true, ..EdgeCorners::default() };
    // (how many unions are refused, from the first on)
    for (refused, bodies, want, turned) in
        [(0, 1, 96.188496, EdgeCorner::Wrap), (1, 1, 96.386274, EdgeCorner::Material), (usize::MAX, 3, 96.188496, EdgeCorner::Wrap)]
    {
        let asked = std::cell::Cell::new(0_usize);
        let unite = |bodies: &[&Body]| {
            asked.set(asked.get() + 1);
            if asked.get() <= refused { Err(KernelError::Failed("not joined".into())) } else { united(bodies) }
        };
        let got = joined_by(runs(), &corners, &unite).unwrap();
        assert_eq!(got.len(), bodies, "{refused} refused");
        close(got.iter().map(|(e, _)| volume(&e.body)).sum::<f64>(), want, 1e-7, "two caps and their corner");
        let corner = |n: &EdgeNotice| if let EdgeNotice::Corner { corner, .. } = n { Some(*corner) } else { None };
        let told: Vec<EdgeCorner> = got.iter().flat_map(|(e, _)| e.notices.iter().filter_map(corner)).collect();
        assert_eq!(told, [turned], "{refused} refused");
    }
}

#[test]
fn four_runs_round_the_plates_are_one_closed_weld_with_no_ends() {
    std::thread::scope(|sc| {
        let h_sharp = sc.spawn(|| {
            let sharp = edge_welds_joined(runs_on(&ROUND), EdgeCorner::Material).unwrap();
            assert_eq!(sharp.len(), 1, "one weld, sharp");
            assert!(sharp[0].1, "all around, sharp");
            close(volume(&sharp[0].0.body), segment(6.0, 1.5) * 90.0 + 8.0 * quarter_turn(6.0, 1.5) / FRAC_PI_2, 1e-6, "four caps and eight run-ons");
        });
        let runs = runs_on(&ROUND);
        let paths: Vec<[[f64; 3]; 2]> = runs.iter().map(|r| r.path).collect();
        assert!(free_ends(&paths).iter().all(|f| *f == [false, false]), "no free end: {paths:?}");
        let got = edge_welds_joined(runs, EdgeCorner::Wrap).unwrap();
        assert_eq!(got.len(), 1, "one weld");
        let (e, closed) = &got[0];
        assert!(*closed, "all around");
        check(&e.body, "all around");
        close(volume(&e.body), segment(6.0, 1.5) * 90.0 + 4.0 * quarter_turn(6.0, 1.5), 1e-6, "four caps and four turns");
        assert_eq!(ends_left(&e.body), 0, "no end is left");
        h_sharp.join().unwrap();
    });
}

/// A sheet 50 high (its end on top at z 50) bent a quarter turn about the z axis between radii
/// `r1` and `r2`: a leg along -x above the bend, the bend in the first quadrant, a leg along -y.
fn bent_sheet(r1: f64, r2: f64) -> Body {
    use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
    let p = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let outer = Loop2 {
        segs: vec![
            line(p(-50.0, r1), p(0.0, r1)),
            Seg2::Arc { center: p(0.0, 0.0), radius: r1, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
            line(p(r1, 0.0), p(r1, -50.0)),
            line(p(r1, -50.0), p(r2, -50.0)),
            line(p(r2, -50.0), p(r2, 0.0)),
            Seg2::Arc { center: p(0.0, 0.0), radius: r2, start: 0.0, sweep: FRAC_PI_2 },
            line(p(0.0, r2), p(-50.0, r2)),
            line(p(-50.0, r2), p(-50.0, r1)),
        ],
    };
    solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 50.0).unwrap()
}

/// ED22: an edge weld on two sheets bent together, their ends flush on top: the joint
/// round the bend carries its arc, and the cap follows it (its middle over the bend at 45°, where
/// the run's chord would lie 3.8 mm inside it), joined with the caps on the legs into one weld
/// with two free ends. The other side is the same weld on the far ends (z 0), joined as well (W402).
#[test]
fn an_edge_weld_bendcap_follows_a_flush_joint_round_a_bend() {
    let (outer, inner) = (bent_sheet(13.0, 16.0), bent_sheet(10.0, 13.0));
    let parts = [&outer, &inner];
    let joints = find_joints(parts, DEFAULT_REACH_MM).unwrap();
    let bend = joints.iter().find(|j| j.kind == JointKind::Flush && j.arc.is_some() && j.air[2] > 0.5).expect("the joint round the bend");
    let cap = edge_weld_found(parts, bend, None, [End::Square; 2], &WeldSettings::default(), Level::C).unwrap();
    check(&cap.body, "round the bend");
    let r = 13.0 * FRAC_PI_4.det_cos();
    let class = cap.body.classify_point(Vec3::new(r, r, 50.05)).unwrap();
    assert!(matches!(class, solidcraft_kernel::PointClass::Inside), "over the bend at 45°: {class:?}");
    let bb = cap.body.exact_bounds().unwrap();
    assert!(bb.min.x > -1e-6 && bb.min.y > -1e-6 && bb.min.z > 50.0 - 1e-6, "on the bend only: {bb:?}");
    // with the legs' caps: one weld round the bend
    let runs: Vec<EdgeRun> = joints
        .iter()
        // on top only: the bottom ends and the legs' far ends are flush joints too
        .filter(|j| j.kind == JointKind::Flush && j.air[2] > 0.5)
        .map(|j| EdgeRun {
            edge: edge_weld_found(parts, j, None, [End::Square; 2], &WeldSettings::default(), Level::C).unwrap(),
            path: j.path,
            normal: j.air,
            arc: j.arc,
        })
        .collect();
    assert_eq!(runs.len(), 3, "two legs and the bend");
    let got = edge_welds_joined(runs, EdgeCorner::Wrap).unwrap();
    assert_eq!(got.len(), 1, "one weld");
    check(&got[0].0.body, "legs and bend");
    assert_eq!(ends_left(&got[0].0.body), 2, "only the two free ends are left");
    let asked = EdgeAsked { side: EdgeSide::Other, ..EdgeAsked::default() };
    let on_top = joints.iter().filter(|j| j.kind == JointKind::Flush && j.air[2] > 0.5);
    let runs: Vec<EdgeRun> = on_top
        .map(|j| {
            let far = far_joint(parts, j).unwrap();
            let edge = edge_weld_found_as(parts, j, &asked, &WeldSettings::default(), Level::C).unwrap().pop().unwrap();
            EdgeRun { edge, path: far.path, normal: far.air, arc: far.arc }
        })
        .collect();
    let other = edge_welds_joined(runs, EdgeCorner::Wrap).unwrap();
    assert_eq!(other.len(), 1, "one weld under the far ends");
    check(&other[0].0.body, "the other side round the bend");
    // two legs of 50 and the bend's 13 π/2 (the section lies evenly about the joint)
    close(volume(&other[0].0.body), segment(6.0, 1.5) * (100.0 + 13.0 * FRAC_PI_2), 1e-6, "legs and bend");
    let bb = other[0].0.body.exact_bounds().unwrap();
    assert!(bb.max.z.abs() < 1e-6 && (bb.min.z + 1.5).abs() < 1e-6, "under z 0: {bb:?}");
}

/// A sheet 60 high between the offsets `d1` and `d2` inside the line x 0, y 0, x 60, y 40, its three
/// bends about centres 6 in: a wall up x 0 to y 40, the bottom, a wall up x 60, a flange back to x 20.
fn curled(d1: f64, d2: f64) -> Body {
    use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::PI;
    let p = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let along = |d: f64| {
        let bend = |x: f64, y: f64, start: f64| Seg2::Arc { center: p(x, y), radius: 6.0 - d, start, sweep: FRAC_PI_2 };
        vec![
            line(p(d, 40.0), p(d, 6.0)),
            bend(6.0, 6.0, PI),
            line(p(6.0, d), p(54.0, d)),
            bend(54.0, 6.0, -FRAC_PI_2),
            line(p(60.0 - d, 6.0), p(60.0 - d, 34.0)),
            bend(54.0, 34.0, 0.0),
            line(p(54.0, 40.0 - d), p(20.0, 40.0 - d)),
        ]
    };
    let mut segs = along(d1);
    segs.push(line(p(20.0, 40.0 - d1), p(20.0, 40.0 - d2)));
    segs.extend(along(d2).into_iter().rev().map(|seg| match seg {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        seg => seg,
    }));
    segs.push(line(p(d2, 40.0), p(d1, 40.0)));
    solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, 60.0).unwrap()
}

/// W402 (B40-13): two 2 mm sheets bent together three times, the first wall's end level with their
/// flange (y 40). Across that end the ray runs along the flange's face and touches the bend it runs
/// into: the outer sheet was read from x -2 to 59.29, "4.00 mm into each other". The cap on that wall
/// is 4 wide and 1 high, 34 long, with nothing to tell.
#[test]
fn a_sheet_s_end_level_with_its_own_flange_is_read_as_wide_as_the_sheet_w402() {
    let (outer, inner) = (curled(-2.0, 0.0), curled(0.0, 2.0));
    let parts = [&outer, &inner];
    let joints = find_joints(parts, DEFAULT_REACH_MM).unwrap();
    let on_wall = |j: &&FoundJoint| j.kind == JointKind::Flush && j.air[2] > 0.5 && j.path.iter().all(|q| q[0].abs() < 1e-6);
    let wall = joints.iter().find(on_wall).expect("the joint on the first wall");
    let asked = EdgeAsked { melt: true, ..EdgeAsked::default() };
    let cap = edge_weld_found_as(parts, wall, &asked, &WeldSettings::default(), Level::C).unwrap().pop().unwrap();
    assert!(cap.notices.is_empty(), "{:?}", cap.notices);
    close(volume(&cap.body), segment(4.0, 1.0) * 34.0, 1e-6, "on the wall");
}

/// W402 (B8-9): the legs of two rolled angles back to back, 5 thick, their toes rounded 3.5 so that 1.5
/// of each end is flat. 2 mm of each is melted all the same: a cap 4 wide and 1 high on the level ends,
/// whose toes lie 3.5 - √(3.5² - 0.5²) = 0.036 over the roundings. It was told "0.76 mm apart".
#[test]
fn rolled_angles_with_rounded_toes_have_level_ends_w402() {
    let leg = |way: f64| {
        let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [way * a[0], 0.0, a[1]], end: [way * b[0], 0.0, b[1]] };
        let toe = Curve::Arc {
            center: [way * 1.5, 0.0, -3.5],
            axis: [0.0, -way, 0.0],
            reference: [way, 0.0, 0.0],
            radius: 3.5,
            start: 0.0,
            end: FRAC_PI_2,
        };
        let outline = [l([0.0, -15.0], [5.0, -15.0]), l([5.0, -15.0], [5.0, -3.5]), toe, l([1.5, 0.0], [0.0, 0.0]), l([0.0, 0.0], [0.0, -15.0])];
        profiles::extrude_curves(&outline, [0.0, 1.0, 0.0], 30.0, true).unwrap()
    };
    let (a, b) = (leg(-1.0), leg(1.0));
    let e = melted_on([(&a, end(&a, -0.7, 15.0)), (&b, end(&b, 0.7, 15.0))], [0.0, 0.0, 0.0], [0.0, 30.0, 0.0]).unwrap();
    assert!(e.notices.is_empty(), "{:?}", e.notices);
    close(volume(&e.body), segment(4.0, 1.0) * 30.0, 1e-6, "on level ends");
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
/// is refused, also round an arc (W402).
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
    // a quarter round as long as the mark is thick: the square less the quarter disc, across 6
    let fall = 6.0 * FLUSH_MARK * FLUSH_MARK * (1.0 - std::f64::consts::FRAC_PI_4);
    close(shaped(EdgeFace::Flush, [EdgeEnd::Round; 2]), mark * 30.0 - 2.0 * fall, 1e-9, "two quarter-round falls");
    // a rounded convex cap: less than square, more than tapered, its whole width to each end (a
    // half round in plan would leave its corners bare)
    let h = 1.5_f64;
    let (tapered, rounded) =
        (shaped(EdgeFace::Convex { height: h }, [EdgeEnd::Taper; 2]), shaped(EdgeFace::Convex { height: h }, [EdgeEnd::Round; 2]));
    assert!(tapered < rounded && rounded < segment(6.0, h) * 30.0, "{tapered} < {rounded} < square");
    let e = edge_weld_shaped(&straight([-3.0, 3.0], EdgeFace::Convex { height: h }), [EdgeEnd::Round; 2]).unwrap();
    for x in [0.5, 5.5] {
        assert!(!e.body.face_hits_by_ray([x, 29.99, 10.0], [0.0, 0.0, -1.0]).unwrap().is_empty(), "covered to the end at x {x}");
    }

    let short = EdgeWeld { path: vec![SeamPiece::Line { to: [3.0, 5.0, 0.0] }], ..straight([-3.0, 3.0], EdgeFace::Convex { height: 3.0 }) };
    assert!(matches!(edge_weld_shaped(&short, [EdgeEnd::Round; 2]), Err(EdgeRefusal::EndTooShort { .. })));
    let arc = EdgeWeld {
        start: [0.0; 3],
        path: vec![SeamPiece::Arc { center: [-10.0, 0.0, 0.0], to: [-10.0, 10.0, 0.0], turn: Turn::Left }],
        normal: [0.0, 0.0, 1.0],
        across: vec![[-3.0, 3.0]],
        face: EdgeFace::Flush,
    };
    // on the arc (a quarter turn, 5π long at its middle) the ramp takes 0.2² / 2ρ along each radius ρ of
    // it, so over the 6 across the same wedge as on a line (within a ten thousandth)
    let bent = edge_weld_shaped(&arc, [EdgeEnd::Taper, EdgeEnd::Square]).unwrap();
    check(&bent.body, "a taper on an arc");
    close(mark * 10.0 * FRAC_PI_2 - volume(&bent.body), wedge, 1e-3, "one taper on an arc");
    // turned so tight that its inner toe has 0.1 to fall over
    let tight = EdgeWeld { path: vec![SeamPiece::Arc { center: [-3.1, 0.0, 0.0], to: [-3.1, 3.1, 0.0], turn: Turn::Left }], ..arc };
    assert!(matches!(edge_weld_shaped(&tight, [EdgeEnd::Taper, EdgeEnd::Square]), Err(EdgeRefusal::EndTooShort { .. })));

    // a rounded end needs a straight piece as long as the cap is high
    let stub = EdgeWeld { path: vec![SeamPiece::Line { to: [3.0, 1.0, 0.0] }], ..straight([-3.0, 3.0], EdgeFace::Convex { height: h }) };
    assert!(matches!(edge_weld_shaped(&stub, [EdgeEnd::Round, EdgeEnd::Square]), Err(EdgeRefusal::EndTooShort { .. })));
}

/// #27530 review: a shaped end is cut from the piece at its end only. Along (0, 0) → (0, 30) →
/// (1, 30) → (1, 0), a flush mark 0.4 wide, the rounded start's cutter reaches the return leg's
/// end; that leg keeps its whole length: the weld loses only the start's quarter-round fall.
#[test]
fn a_crowned_face_takes_its_height_and_its_bulge_or_dip_apart() {
    let v = |face: EdgeFace| volume(&edge_weld(&straight([-3.0, 3.0], face)).unwrap().body);
    // convex: sides 1 high, rising 1 more in the middle; a bulge as high as the face is the convex cap
    close(v(EdgeFace::Crowned { height: 2.0, crown: 1.0 }), (6.0 + segment(6.0, 1.0)) * 30.0, 1e-9, "convex h 2 c 1");
    close(v(EdgeFace::Crowned { height: 1.5, crown: 1.5 }), v(EdgeFace::Convex { height: 1.5 }), 1e-9, "c = h");
    // concave: toes 1.5 high, dipping 1 to 0.5 in the middle; the concave face is one of these
    close(v(EdgeFace::Crowned { height: 1.5, crown: -1.0 }), (6.0 * 1.5 - segment(6.0, 1.0)) * 30.0, 1e-9, "concave h 1.5 c 1");
    close(v(EdgeFace::Crowned { height: 1.2, crown: -1.0 }), v(EdgeFace::Concave { depth: 1.0 }), 1e-9, "the concave face");
    // flat-topped with no crown
    close(v(EdgeFace::Crowned { height: 0.5, crown: 0.0 }), 6.0 * 0.5 * 30.0, 1e-9, "flat top");
    // flat-topped below the flush mark: refused
    assert!(matches!(edge_weld(&straight([-3.0, 3.0], EdgeFace::Crowned { height: 0.1, crown: 0.0 })), Err(EdgeRefusal::Invalid(_))));
    // a bulge past the height, a dip past the mark: refused with what fits
    for (face, fits) in [(EdgeFace::Crowned { height: 1.0, crown: 1.5 }, 1.0), (EdgeFace::Crowned { height: 1.0, crown: -0.9 }, 0.8)] {
        match edge_weld(&straight([-3.0, 3.0], face)) {
            Err(EdgeRefusal::CrownTooLarge { fits: f, .. }) => close(f, fits, 1e-9, "fits"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_width_asked_narrows_the_cap_on_the_joint_or_spans_the_stack_with_a_notice() {
    let path = [SeamPiece::Line { to: [3.0, 30.0, 0.0] }];
    let on = |a: &Body, b: &Body, gap: f64, width: f64| {
        let plates = [EdgePlate { body: a, end: end(a, 1.5, 15.0) }, EdgePlate { body: b, end: end(b, 4.5 + gap, 15.0) }];
        let asked = EdgeAsked { width: Some(width), ..EdgeAsked::default() };
        edge_weld_on_as(&plates, [3.0, 0.0, 0.0], &path, &asked, &WeldSettings::default(), Level::C)
    };
    let (a, b) = (plate(0.0, 3.0, 0.0), plate(3.0, 6.0, 0.0));
    // 2 wide on the joint at x 3, a quarter of that high
    let e = on(&a, &b, 0.0, 2.0).unwrap();
    check(&e.body, "narrow");
    let bb = e.body.exact_bounds().unwrap();
    assert!((bb.min.x - 2.0).abs() < 1e-6 && (bb.max.x - 4.0).abs() < 1e-6, "{bb:?}");
    close(volume(&e.body), segment(2.0, 0.5) * 30.0, 1e-9, "narrow cap");
    assert!(e.notices.is_empty(), "{:?}", e.notices);
    // wider than the stack: the stack, with a notice; as wide as it: no notice
    let e = on(&a, &b, 0.0, 10.0).unwrap();
    close(volume(&e.body), segment(6.0, 1.5) * 30.0, 1e-9, "the stack");
    assert!(
        matches!(e.notices[..], [EdgeNotice::Wider { asked, spans }] if (asked - 10.0).abs() < 1e-9 && (spans - 6.0).abs() < 1e-9),
        "{:?}",
        e.notices
    );
    assert!(on(&a, &b, 0.0, 6.0).unwrap().notices.is_empty());
    // no wider than the gap at the joint: refused
    let c = plate(3.3, 6.3, 0.0);
    match on(&a, &c, 0.3, 0.2) {
        Err(EdgeRefusal::NarrowerThanGap { gap, .. }) => close(gap, 0.3, 1e-6, "the gap"),
        other => panic!("{other:?}"),
    }
    // the joint moving from x 3 to x 5 along the path, the plates 0 to 8: a narrowed cap would
    // leave it, refused; the whole stack still builds
    let prism = |corners: [[f64; 2]; 4]| {
        let ring: Vec<[f64; 3]> = corners.iter().map(|&[x, y]| [x, y, -15.0]).collect();
        profiles::extrude_curves(&closed(&ring), [0.0, 0.0, 1.0], 15.0, true).unwrap()
    };
    let (d, e) = (prism([[0.0, 0.0], [3.0, 0.0], [5.0, 30.0], [0.0, 30.0]]), prism([[3.0, 0.0], [8.0, 0.0], [8.0, 30.0], [5.0, 30.0]]));
    let plates = [EdgePlate { body: &d, end: end(&d, 1.0, 15.0) }, EdgePlate { body: &e, end: end(&e, 7.0, 15.0) }];
    let asked = |width: Option<f64>| EdgeAsked { width, ..EdgeAsked::default() };
    match edge_weld_on_as(&plates, [3.0, 0.0, 0.0], &path, &asked(Some(2.0)), &WeldSettings::default(), Level::C) {
        Err(EdgeRefusal::JointMoves { by, piece: 0, .. }) => close(by, 2.0, 1e-6, "the joint moves"),
        other => panic!("{other:?}"),
    }
    assert!(edge_weld_on_as(&plates, [3.0, 0.0, 0.0], &path, &asked(None), &WeldSettings::default(), Level::C).is_ok());
}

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
    let fall = 0.4 * FLUSH_MARK * FLUSH_MARK * (1.0 - std::f64::consts::FRAC_PI_4);
    close(volume(&e.body), square - fall, 1e-9, "only the start shaped");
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

/// SM18 (B12): a lid let in a box, 0.2 short of its walls each way, its corners a rounding off the
/// found runs' ends (x 2.200000000000003): each flush joint round the lid builds along it, no
/// longer refused as plate 0 (the lid) not beside the box, read through its corner.
#[test]
fn an_edge_weld_on_a_lid_let_in_a_box_reads_the_lid_inside_its_corner() {
    let cut = |a: Body, b: Body| solidcraft_kernel::boolean(&a, &b, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    let boxed = cut(
        box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(120.0, 90.0, 40.0)).unwrap(),
        box_solid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(118.0, 88.0, 41.0)).unwrap(),
    );
    let lid = box_solid(Vec3::new(2.2, 2.2, 38.0), Vec3::new(117.8, 87.8, 40.0)).unwrap();
    let flush: Vec<FoundJoint> = find_joints([&lid, &boxed], DEFAULT_REACH_MM).unwrap().into_iter().filter(|j| j.kind == JointKind::Flush).collect();
    assert_eq!(flush.len(), 4, "a run along each side of the lid");
    // (each plate melted at most 2 mm in from the joint, the weld tool's default)
    let asked = EdgeAsked { melt: true, ..EdgeAsked::default() };
    let lid_rec = lid.try_record().unwrap().clone();
    let boxed_rec = boxed.try_record().unwrap().clone();
    std::thread::scope(|sc| {
        let handles: Vec<_> = flush
            .iter()
            .map(|j| {
                let lid_rec = &lid_rec;
                let boxed_rec = &boxed_rec;
                sc.spawn(move || {
                    let lid_i = Body::from_record(lid_rec.clone()).unwrap();
                    let boxed_i = Body::from_record(boxed_rec.clone()).unwrap();
                    let welds = edge_weld_found_as([&lid_i, &boxed_i], j, &asked, &WeldSettings::default(), Level::C)
                        .unwrap_or_else(|e| panic!("{e:?} for {:?}", j.path));
                    let b = welds[0].body.exact_bounds().unwrap();
                    let (lo, hi) = (b.min.x.min(b.min.y), b.max.x.max(b.max.y));
                    // across: the wall's 2 mm, the 0.2 gap and 2 mm of the lid (4.2), on top of the rim
                    let across = (b.max.x - b.min.x).min(b.max.y - b.min.y);
                    assert!(
                        lo >= -1e-6 && hi <= 120.0 + 1e-6 && (across - 4.2).abs() < 1e-3 && b.min.z >= 40.0 - 1e-6 && b.max.z < 42.0,
                        "on the rim, within the box: {b:?} for {:?}",
                        j.path
                    );
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}
