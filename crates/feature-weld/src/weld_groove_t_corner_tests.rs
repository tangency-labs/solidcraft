//! T and corner joints: a beveled corner, outside and flush, and a beveled T on a through plate
//! longer than the stem, each filled flat to its groove's closed-form volume whichever part is
//! passed first, the parts only read, an outer face facing into the corner refused, and a stem
//! standing off its through plate filled over the gap, refused past what is bridged; a 135° corner, and a stem on a chamfered through
//! plate's edge, filled; a fillet over the T's groove (Q23) as one weld, its legs past the groove
//! or short of it, flat and convex, and a leg off its face and a fillet with no groove under it
//! refused.

use super::*;
use cad_geom::det::DetMath;

/// The pick of `faces` on `plate`, its outer face the one facing `outer`.
fn picked<'a>(plate: &'a Body, faces: &'a [usize], outer: [f64; 3]) -> GroovePick<'a> {
    GroovePick { part: plate, faces, outer: facing(plate, outer)[0] }
}

/// The volume of the weld filling the groove between `picks` flat.
fn volume(picks: [&GroovePick<'_>; 2]) -> f64 {
    groove_weld(picks, &flat()).unwrap().body.volume_at(1e-9).unwrap()
}

const RIGHT: [f64; 3] = [1.0, 0.0, 0.0];

#[test]
fn a_beveled_corner_joint_is_filled_to_its_groove() {
    // outside corner: a lying plate 8 thick, its square end at x = 0, on an upright plate 8
    // thick whose top is beveled 45° from its outer face x = 8 down to the lying plate's
    // corner; the groove is the triangle (0, 0), (8, 0), (0, -8), outer faces at 90°
    let lying = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, 0.0)]);
    let upright = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, -8.0)]);
    let (lf, uf) = (facing(&lying, RIGHT), facing(&upright, unit(-1.0, 1.0)));
    let (l, u) = (picked(&lying, &lf, UP), picked(&upright, &uf, RIGHT));
    // flush corner: a lying plate beveled 45° (root face 2) against an upright plate's side,
    // tops flush; the upright's side runs on 42 past the groove's root, where the weld ends:
    // the triangle (-6, 0), (0, 0), (0, -6)
    let beveled = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, -6.0), (-6.0, 0.0)]);
    let side = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, 0.0)]);
    let (bf, sf) = (facing(&beveled, unit(1.0, 1.0)), facing(&side, [-1.0, 0.0, 0.0]));
    let (b, s) = (picked(&beveled, &bf, UP), picked(&side, &sf, UP));
    for (name, picks, area) in
        [("outside", [&l, &u], 32.0), ("outside swapped", [&u, &l], 32.0), ("flush", [&b, &s], 18.0), ("flush swapped", [&s, &b], 18.0)]
    {
        let got = volume(picks);
        assert!((got - 120.0 * area).abs() <= 1e-6 * got, "{name}: {got} != {}", 120.0 * area);
    }
    // the upright's inside as its outer face: it meets the bevel at the groove's root, but faces
    // into the joint
    let inside = picked(&upright, &uf, [-1.0, 0.0, 0.0]);
    let got = groove_weld([&l, &inside], &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::OuterFaceWrongSide { part: JointPart::Right, face: inside.outer });
}

/// A beveled T: a through plate 8 thick and 200 long, from z = -40, under a stem 10 thick and
/// 120 long whose left side is beveled 45° from 6 up down to the plate, its root face 4 on the
/// plate; `lift` raises the stem off the plate. The through plate, the stem, and the stem's
/// bevel.
fn t_joint(lift: f64) -> (Body, Body, Vec<usize>) {
    let from = Plane { origin: Vec3::new(0.0, 0.0, -40.0), ..Plane::XY };
    let through = swept_by(&from, &[(-40.0, -8.0), (40.0, -8.0), (40.0, 0.0), (-40.0, 0.0)], 200.0);
    let stem = plate(&[(6.0, lift), (10.0, lift), (10.0, 60.0), (0.0, 60.0), (0.0, 6.0 + lift)]);
    let bevel = facing(&stem, unit(-1.0, -1.0));
    assert_eq!(bevel.len(), 1);
    (through, stem, bevel)
}

#[test]
fn a_beveled_t_joint_is_filled_flush_with_the_stem_along_the_stem_only() {
    let (through, stem, bevel) = t_joint(0.0);
    let before: Vec<_> = [&through, &stem].iter().map(|b| b.try_record().unwrap().clone()).collect();
    let top = facing(&through, UP);
    let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
    // the groove from the stem's toe (0, 6) flush with its side down to the plate at (0, 0), and
    // along the plate to the root (6, 0)
    for picks in [[&s, &t], [&t, &s]] {
        let got = groove_weld(picks, &flat()).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - 18.0 * 120.0).abs() <= 1e-6 * volume, "{volume}");
        let (lo, hi) = bounds(&got.body);
        assert!(lo[2].abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }
    // the parts are only read
    let after: Vec<_> = [&through, &stem].iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(after, before);
}

/// W534: a depth fills the lowest part of a T's or a corner's groove, as between plates (AlexanderMech, 22 Dec
/// 2026), measured across the stem (ISO 2553:2019 Table 6 No. 1.2) or square to the line between the toes.
/// By hand, over 120:
/// - a stem 10 thick cut right through at 45°, 1 off its plate, 3 deep: from its far side x = 10 back to
///   x = 7 the opening grows from 1 to 4, 3 · (1 + 4) / 2 = 7.5;
/// - an outside corner's triangle with legs 8, 3 deep: the triangle with legs 3 at its root, 4.5;
/// - the 135° corner's 16 mm², 4√2 deep, filled half as deep: a quarter of it, 4.
#[test]
fn a_depth_at_a_t_or_corner_joint_fills_the_bottom_of_its_groove_w534() {
    let (through, _, _) = t_joint(0.0);
    let stem = plate(&[(10.0, 1.0), (10.0, 60.0), (0.0, 60.0), (0.0, 11.0)]);
    let lying = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, 0.0)]);
    let upright = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, -8.0)]);
    let sloped = plate(&[(0.0, -8.0), (28.0, -36.0), (32.0, -32.0), (4.0, -4.0)]);
    let (top, bevel) = (facing(&through, UP), facing(&stem, unit(-1.0, -1.0)));
    let (end, cut, slant) = (facing(&lying, RIGHT), facing(&upright, unit(-1.0, 1.0)), facing(&sloped, unit(-1.0, 1.0)));
    let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
    let (l, u, d) = (picked(&lying, &end, UP), picked(&upright, &cut, RIGHT), picked(&sloped, &slant, unit(1.0, 1.0)));
    let half = 8.0_f64.sqrt();
    for (name, [p, q], depth, area, lo, hi) in [
        ("T", [&s, &t], 3.0, 7.5, [7.0, 0.0], [10.0, 4.0]),
        ("corner", [&l, &u], 3.0, 4.5, [0.0, -8.0], [3.0, -5.0]),
        ("135°", [&l, &d], half, 4.0, [0.0, -8.0], [2.0, -4.0]),
    ] {
        for picks in [[p, q], [q, p]] {
            let got = groove_weld_to_part_end(picks, &FillOptions { depth: Some(depth), ..flat() }).unwrap();
            let volume = got.body.volume_at(1e-9).unwrap();
            assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{name}: {volume} != {}", 120.0 * area);
            let (from, to) = bounds(&got.body);
            let mut ends = [from[0], from[1], to[0], to[1]].into_iter().zip([lo[0], lo[1], hi[0], hi[1]]);
            assert!(ends.all(|(a, b)| (a - b).abs() < 1e-6), "{name}: {from:?} {to:?}");
        }
    }
    // blended toes have no part beside them there: an arc 0.5 high over the 4 between sharp toes, of radius
    // (2² + 0.5²) / (2 · 0.5) = 4.25, told
    let blended = FillOptions { face: Contour::ConvexBlended { height: 0.5, overlap: 1.0 }, depth: Some(3.0), ..flat() };
    let got = groove_weld_to_part_end([&s, &t], &blended).unwrap();
    let crest = 4.25 * 4.25 * (3.75_f64 / 4.25).det_acos() - 3.75 * 2.0;
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - 120.0 * (7.5 + crest)).abs() <= 1e-6 * volume, "{volume} != {}", 120.0 * (7.5 + crest));
    assert!(got.notes().iter().any(|n| n.text.contains("sharp toes")), "{:?}", got.notes());
}

/// brett19's point 2 on #22504: a corner of 135° (an octagonal frame's), the second outer face
/// at 45° to both of the frame's axes. A lying plate 8 thick, its square end at x = 0, and a plate
/// 4√2 thick running down at 45° from it, its square end from (4, -4) down to the lying plate's
/// corner (0, -8): the triangle (0, 0), (4, -4), (0, -8), 16 mm² over 120, whichever part is
/// first.
#[test]
fn a_135_degree_corner_is_filled_whichever_part_is_first() {
    let lying = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, 0.0)]);
    let sloped = plate(&[(0.0, -8.0), (28.0, -36.0), (32.0, -32.0), (4.0, -4.0)]);
    let (lf, sf) = (facing(&lying, RIGHT), facing(&sloped, unit(-1.0, 1.0)));
    assert_eq!((lf.len(), sf.len()), (1, 1), "{lf:?} {sf:?}");
    let (l, s) = (picked(&lying, &lf, UP), picked(&sloped, &sf, unit(1.0, 1.0)));
    for picks in [[&l, &s], [&s, &l]] {
        let got = volume(picks);
        assert!((got - 16.0 * 120.0).abs() <= 1e-6 * got, "{got}");
    }
}

/// brett19's point 3 on #22504: the beveled T of [`t_joint`] on a through plate whose top ends at
/// x = 0 in a 45° chamfer, right under the stem's side: the ray from the stem's toe meets the top
/// and the chamfer at one point, (0, 0). The top counts whatever the record's face order.
#[test]
fn a_stem_flush_with_a_chamfered_edge_of_its_through_plate_is_filled() {
    let (_, stem, bevel) = t_joint(0.0);
    let from = Plane { origin: Vec3::new(0.0, 0.0, -40.0), ..Plane::XY };
    let through = swept_by(&from, &[(-8.0, -8.0), (40.0, -8.0), (40.0, 0.0), (0.0, 0.0)], 200.0);
    let top = facing(&through, UP);
    let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
    for picks in [[&s, &t], [&t, &s]] {
        let got = volume(picks);
        assert!((got - 18.0 * 120.0).abs() <= 1e-6 * got, "{got}");
    }
}

/// B21-1: 1 mm off the plate the groove is the bevel's triangle, 6 x 6 / 2, and the gap under it, 6 x 1:
/// 24 mm2 along 120. 21 mm off is past the 20 mm a groove weld bridges at most (AWS D1.1:2025 7.21.4.2).
#[test]
fn a_stem_standing_off_its_through_plate_is_filled_over_the_gap_it_can_bridge() {
    let (through, stem, bevel) = t_joint(1.0);
    let top = facing(&through, UP);
    let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
    for picks in [[&s, &t], [&t, &s]] {
        let got = volume(picks);
        assert!((got - 24.0 * 120.0).abs() <= 1e-6 * got, "{got}");
    }
    let (through, stem, bevel) = t_joint(21.0);
    let top = facing(&through, UP);
    let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
    assert_eq!(groove_weld([&t, &s], &flat()).unwrap_err(), GrooveRefusal::StemOffThroughPart { part: JointPart::Right });
}

/// H123: a root gap asked on a T moves the stem's wall alone, whichever part is first; by hand, over 120:
/// - touching, 2 asked: the bevel's 18 and 10 x 2 under the whole stem, 38, from the plate up to the toe at 8; 0 asked: 18;
/// - 1 off, 3 asked: 18 and 6 x 3 under the bevel picked, 36; 0 asked: 18;
/// - a stem leaning 45 degrees, touching from (0, 0) to (10, 0), cut from (6, 0) to (4, 4): 12, and 2 asked 10 x 2 more, 32;
/// - with a fillet of 8 x 8 on it: 8 x 8 / 2 and the 38, 70.
#[test]
fn a_t_joint_is_built_at_the_root_gap_asked_w979zd() {
    let at = |picks: [&GroovePick<'_>; 2], gap: f64| groove_weld_to_part_end_at_gap(picks, &flat(), Some(gap), false).unwrap().body;
    let right = |what: &str, body: &Body, area: f64, lo: [f64; 2], hi: [f64; 2]| {
        let volume = body.volume_at(1e-9).unwrap();
        assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{what}: {volume} != {}", 120.0 * area);
        let (from, to) = bounds(body);
        let mut ends = [from[0], from[1], to[0], to[1]].into_iter().zip([lo[0], lo[1], hi[0], hi[1]]);
        assert!(ends.all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {from:?} {to:?}");
    };
    for (lift, gap, area, hi) in
        [(0.0, 2.0, 38.0, [10.0, 8.0]), (0.0, 0.0, 18.0, [6.0, 6.0]), (1.0, 3.0, 36.0, [6.0, 9.0]), (1.0, 0.0, 18.0, [6.0, 6.0])]
    {
        let (through, stem, bevel) = t_joint(lift);
        let top = facing(&through, UP);
        let [t, s] = t_picks(&through, &stem, &top, &bevel);
        for picks in [[&s, &t], [&t, &s]] {
            right(&format!("{lift} off, {gap} asked"), &at(picks, gap), area, [0.0, 0.0], hi);
        }
    }
    let (through, stem, bevel) = t_joint(0.0);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    let got = groove_fillet_weld([&s, &t], &flat(), TFillet { gap: Some(2.0), ..legs(8.0, 8.0) }).unwrap();
    right("a fillet over it", &got.body, 70.0, [-8.0, 0.0], [10.0, 8.0]);
    let leaning = plate(&[(6.0, 0.0), (10.0, 0.0), (50.0, 40.0), (40.0, 40.0), (4.0, 4.0)]);
    let cut = facing(&leaning, unit(-2.0, -1.0));
    let s = picked(&leaning, &cut, unit(-1.0, 1.0));
    for picks in [[&s, &t], [&t, &s]] {
        right("leaning", &at(picks, 2.0), 32.0, [0.0, 0.0], [12.0, 6.0]);
    }
}

/// H123: a root gap of 2 asked on corner joints, whichever part is first; by hand, over 120:
/// - the outside corner's triangle with legs 8, touching along its root only: each plate goes back root 2 along its own outer
///   face, corners (-r, 0), (-r, -8), (0, -8 - r), (8, -r): 32 + 12 root 2 = 48.970563;
/// - a lying plate with its end against an upright's side, beveled 6 over a root face of 2, the upright's top at the root: the
///   lying plate alone goes back 2, corners (-8, 0), (-2, -6), (-2, -8), (0, -8), (0, -6), (8, -6): 30 + 4 = 34;
/// - the outside corner with the lying plate 1 off, 3 asked: it alone goes back 2 more, 32 + 8 x 3 = 56.
#[test]
fn a_corner_joint_is_built_at_the_root_gap_asked_w979zd() {
    let r = 2.0_f64.sqrt();
    let lying = |x: f64| plate(&[(-40.0, 0.0), (-40.0, -8.0), (x, -8.0), (x, 0.0)]);
    let upright = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, -8.0)]);
    let beveled = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, -6.0), (-6.0, 0.0)]);
    let low = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, -6.0), (0.0, -6.0)]);
    let slant = unit(-1.0, 1.0);
    for (what, left, end, other, cut, gap, area, lo, hi) in [
        ("root to root", &lying(0.0), RIGHT, &upright, slant, 2.0, 32.0 + 12.0 * r, [-r, -8.0 - r], [8.0, 0.0]),
        ("root faces", &beveled, unit(1.0, 1.0), &low, UP, 2.0, 34.0, [-8.0, -8.0], [8.0, 0.0]),
        ("1 off", &lying(-1.0), RIGHT, &upright, slant, 3.0, 56.0, [-3.0, -8.0], [8.0, 0.0]),
    ] {
        let (lf, uf) = (facing(left, end), facing(other, cut));
        let (l, u) = (picked(left, &lf, UP), picked(other, &uf, RIGHT));
        for picks in [[&l, &u], [&u, &l]] {
            let body = groove_weld_to_part_end_at_gap(picks, &flat(), Some(gap), false).unwrap_or_else(|e| panic!("{what}: {e}")).body;
            let volume = body.volume_at(1e-9).unwrap();
            assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{what}: {volume} != {}", 120.0 * area);
            let (from, to) = bounds(&body);
            let mut ends = [from[0], from[1], to[0], to[1]].into_iter().zip([lo[0], lo[1], hi[0], hi[1]]);
            assert!(ends.all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {from:?} {to:?}");
        }
    }
}

// ---- a fillet over a T joint's groove (Q23) ----

/// The beveled T of [`t_joint`] standing on its plate: the through plate's and the stem's picks.
fn t_picks<'a>(through: &'a Body, stem: &'a Body, top: &'a [usize], bevel: &'a [usize]) -> [GroovePick<'a>; 2] {
    [picked(through, top, UP), picked(stem, bevel, [-1.0, 0.0, 0.0])]
}

fn legs(stem: f64, through: f64) -> TFillet {
    TFillet { stem, through, gap: None }
}

#[test]
fn a_fillet_over_a_t_joints_groove_is_one_weld_with_legs_past_the_groove_or_short_of_it() {
    let (through, stem, bevel) = t_joint(0.0);
    let before: Vec<_> = [&through, &stem].iter().map(|b| b.try_record().unwrap().clone()).collect();
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    // the groove's 18 under the fillet's z1 z2 / 2, legs from C at the origin: up the stem's side
    // past the groove's 6, or short of it (the groove flush with the stem's side from its toe
    // down to the fillet's, Q101)
    for ((z1, z2), area) in [((8.0, 8.0), 50.0), ((4.0, 4.0), 26.0), ((4.0, 10.0), 38.0)] {
        for picks in [[&s, &t], [&t, &s]] {
            let got = groove_fillet_weld(picks, &flat(), legs(z1, z2)).unwrap();
            let volume = got.body.volume_at(1e-9).unwrap();
            assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{z1} {z2}: {volume} != {}", 120.0 * area);
            // from the fillet's toe on the plate (x = -z2) to the root (x = 6), from the plate up
            // to the higher of the fillet's toe and the stem's toe, along the stem only
            let (lo, hi) = bounds(&got.body);
            let want = ([-z2, 0.0, 0.0], [6.0, f64::max(z1, 6.0), 120.0]);
            assert!(lo.iter().zip(want.0).chain(hi.iter().zip(want.1)).all(|(&a, b)| (a - b).abs() < 1e-6), "{z1} {z2}: {lo:?} {hi:?}");
        }
    }
    // the parts are only read
    let after: Vec<_> = [&through, &stem].iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(after, before);
}

#[test]
fn a_convex_fillet_over_a_t_joints_groove_adds_its_crest() {
    let (through, stem, bevel) = t_joint(0.0);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    // the crest 1 high over the chord 8√2 between the toes: a circular segment of radius r
    let (c, h) = (128.0_f64.sqrt(), 1.0);
    let r = (c * c / 4.0 + h * h) / (2.0 * h);
    let crest = r * r * (1.0 - h / r).det_acos() - (r - h) * (h * (2.0 * r - h)).sqrt();
    let convex = FillOptions { run_out: None, face: Contour::Convex { height: h }, ..flat() };
    for picks in [[&s, &t], [&t, &s]] {
        let volume = groove_fillet_weld(picks, &convex, legs(8.0, 8.0)).unwrap().body.volume_at(1e-9).unwrap();
        let want = 120.0 * (50.0 + crest);
        assert!((volume - want).abs() <= 1e-6 * volume, "{volume} != {want}");
    }
}

#[test]
fn a_fillet_leg_off_its_face_or_a_fillet_off_a_t_joint_is_refused() {
    let (through, stem, bevel) = t_joint(0.0);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    // the plate runs 40 from C, the stem's side 60
    let off = |picks, z1: f64, z2: f64| groove_fillet_weld(picks, &flat(), legs(z1, z2)).unwrap_err();
    assert_eq!(off([&s, &t], 4.0, 50.0), GrooveRefusal::LegPastFace { part: JointPart::Right });
    assert_eq!(off([&t, &s], 4.0, 50.0), GrooveRefusal::LegPastFace { part: JointPart::Left });
    assert_eq!(off([&s, &t], 70.0, 4.0), GrooveRefusal::LegPastFace { part: JointPart::Left });
    // a leg of no length, and a butt joint
    assert!(matches!(off([&s, &t], 0.0, 4.0), GrooveRefusal::Invalid(_)));
    let (parts, faces) = y_groove();
    let butt = groove_fillet_weld([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], &flat(), legs(4.0, 4.0));
    assert!(matches!(butt, Err(GrooveRefusal::Invalid(_))), "{butt:?}");
}

/// W642: a fillet over a T's groove lies on the groove's face, so whatever depth is asked the groove, 6 deep
/// across the stem, is filled whole under it: 6 · 6 / 2 = 18 and the fillet's 4 · 4 / 2 = 8 along 120. Less than
/// the 6 is told, more is told as without a fillet, just the 6 is as asked.
#[test]
fn a_fillet_over_a_groove_fills_it_whole_whatever_depth_is_asked_w642() {
    let (through, stem, bevel) = t_joint(0.0);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    for (depth, told) in [(3.0, Some("deeper than the 3.00 mm asked")), (6.0, None), (8.0, Some("deeper than the groove (6.00 mm)"))] {
        for picks in [[&s, &t], [&t, &s]] {
            let got = groove_fillet_weld(picks, &FillOptions { depth: Some(depth), ..flat() }, legs(4.0, 4.0)).unwrap();
            let volume = got.body.volume_at(1e-9).unwrap();
            assert!((volume - 120.0 * 26.0).abs() <= 1e-6 * volume, "{depth} deep: {volume}");
            let notes = got.notes();
            assert!(notes.len() == usize::from(told.is_some()) && notes.iter().all(|n| told.is_some_and(|told| n.text.contains(told))), "{notes:?}");
        }
    }
}

/// w876c (W95): the plate ends 80 along the stem's 120. The groove's 6 · 6 / 2 = 18 and the fillet's 4 · 4 / 2 = 8 lie over
/// those 80, told; a length of 50 asked within them is laid as asked, one that runs on past the plate is refused with
/// the stretch there is.
#[test]
fn a_fillet_over_a_groove_is_laid_in_a_length_and_to_the_plates_end_w876c() {
    let (_, stem, bevel) = t_joint(0.0);
    let from = Plane { origin: Vec3::new(0.0, 0.0, -40.0), ..Plane::XY };
    let through = swept_by(&from, &[(-40.0, -8.0), (40.0, -8.0), (40.0, 0.0), (-40.0, 0.0)], 120.0);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    for picks in [[&s, &t], [&t, &s]] {
        let whole = groove_fillet_weld(picks, &flat(), legs(4.0, 4.0)).unwrap();
        let volume = whole.body.volume_at(1e-9).unwrap();
        assert!((volume - 80.0 * 26.0).abs() <= 1e-6 * volume, "{volume}");
        assert!(whole.notes().iter().any(|n| n.text.contains("80.00 mm of the joint's 120.00 mm")), "{:?}", whole.notes());
        // (the joint runs from either of its ends: the stretch there is, told by the refusal)
        let past = groove_fillet_weld_over(picks, &flat(), legs(4.0, 4.0), Stretch { from: 0.0, to: 120.0 }).unwrap_err();
        let GrooveRefusal::SectionChanges { stretches } = &past else { panic!("{past:?}") };
        let [there] = stretches[..] else { panic!("{stretches:?}") };
        assert!((there.to - there.from - 80.0).abs() < 1e-6, "{there:?}");
        let over = Stretch { from: there.from + 10.0, to: there.from + 60.0 };
        let length = groove_fillet_weld_over(picks, &flat(), legs(4.0, 4.0), over).unwrap();
        let volume = length.body.volume_at(1e-9).unwrap();
        assert!((volume - 50.0 * 26.0).abs() <= 1e-6 * volume, "{volume}");
    }
}

/// brett19's point 4 on #22504: a square-ended stem standing on the plate, its end picked as its
/// groove face: the stem's toe is on the plate, so no groove lies under the fillet, refused before
/// any leg is placed.
#[test]
fn a_fillet_over_a_square_ended_stem_is_refused() {
    let from = Plane { origin: Vec3::new(0.0, 0.0, -40.0), ..Plane::XY };
    let through = swept_by(&from, &[(-40.0, -8.0), (40.0, -8.0), (40.0, 0.0), (-40.0, 0.0)], 200.0);
    let stem = plate(&[(0.0, 0.0), (10.0, 0.0), (10.0, 60.0), (0.0, 60.0)]);
    let (top, end) = (facing(&through, UP), facing(&stem, [0.0, -1.0, 0.0]));
    let [t, s] = t_picks(&through, &stem, &top, &end);
    for picks in [[&s, &t], [&t, &s]] {
        assert_eq!(groove_fillet_weld(picks, &flat(), legs(4.0, 4.0)).unwrap_err(), GrooveRefusal::NoGrooveUnderFillet);
    }
}

// ---- the through part's face under the weld (CodeRabbit on #22504) ----

/// A through plate 8 thick from y = -8 to 0, its top's outline `outline` (x, z, counter-clockwise
/// seen from below) less `holes` (each clockwise), swept up to the top: the plate of [`t_joint`]
/// when the outline is its rectangle.
fn through_plate(outline: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Body {
    // x along x, y along -z: its normal is +y, so the plate runs from y = -8 up to 0; the plane's
    // y is -z, so each loop is reversed to keep its turn
    let plane = Plane { origin: Vec3::new(0.0, -8.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, -1.0) };
    let poly = |c: &[(f64, f64)]| Loop2::polygon(&c.iter().rev().map(|&(x, z)| Vec2::new(x, -z)).collect::<Vec<_>>());
    let region = Region2 { outer: poly(outline), holes: holes.iter().map(|&h| poly(h)).collect() };
    extrude_planar_regions(&plane, &[region], 0.0, 8.0).unwrap()
}

/// The rectangle of [`t_joint`]'s through plate, x from -40 to 40, z from -40 to 160.
const THROUGH: [(f64, f64); 4] = [(-40.0, -40.0), (40.0, -40.0), (40.0, 160.0), (-40.0, 160.0)];

/// A square hole 2 by 4 through the plate, x from `x` to `x + 2`, z from `z` to `z + 4`.
fn hole(x: f64, z: f64) -> [(f64, f64); 4] {
    [(x, z), (x, z + 4.0), (x + 2.0, z + 4.0), (x + 2.0, z)]
}

/// The beveled T of [`t_joint`] on a through plate with holes: one under the weld but past the
/// stem's end (z = -20), one beside the stem away from the weld (x = -30): both filled as without
/// them; one under the weld beside the stem (x from 2 to 4, z = 50), and one past the stem's end
/// that reaches 0.04 or 0.005 under it (z from -3.96 or -3.995, CodeRabbit on #22504): refused as interrupted,
/// naming the through part whichever part is first.
#[test]
fn a_hole_in_the_through_plate_matters_only_under_the_weld() {
    let (_, stem, bevel) = t_joint(0.0);
    for (holes, builds) in
        [(hole(2.0, -20.0), true), (hole(-30.0, 50.0), true), (hole(2.0, 50.0), false), (hole(2.0, -3.96), false), (hole(2.0, -3.995), false)]
    {
        let through = through_plate(&THROUGH, &[&holes]);
        let top = facing(&through, UP);
        assert_eq!(top.len(), 1, "{holes:?}");
        let (t, s) = (picked(&through, &top, UP), picked(&stem, &bevel, [-1.0, 0.0, 0.0]));
        for (picks, part) in [([&s, &t], JointPart::Right), ([&t, &s], JointPart::Left)] {
            let got = groove_weld(picks, &flat());
            if builds {
                let volume = got.unwrap().body.volume_at(1e-9).unwrap();
                assert!((volume - 18.0 * 120.0).abs() <= 1e-6 * volume, "{holes:?}: {volume}");
            } else {
                assert_eq!(got.unwrap_err(), GrooveRefusal::GrooveFaceInterrupted { part, face: top[0] }, "{holes:?}");
            }
        }
    }
}

/// The T of [`t_joint`] on a through plate whose top narrows: its edge on the fillet's side runs
/// from x = -40 at z = -40 to x = 2 at z = 160, so it is at -19 at the stem's middle and -6.4 at
/// its end. A through leg of 8 is on the face in the middle but runs off it near the end: refused;
/// a leg of 4 stays on it all along and builds (the groove's 18 under 4 · 4 / 2).
#[test]
fn a_fillet_leg_that_runs_off_a_narrowing_through_face_is_refused() {
    let (_, stem, bevel) = t_joint(0.0);
    let through = through_plate(&[(-40.0, -40.0), (40.0, -40.0), (40.0, 160.0), (2.0, 160.0)], &[]);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    for (picks, part) in [([&s, &t], JointPart::Right), ([&t, &s], JointPart::Left)] {
        assert_eq!(groove_fillet_weld(picks, &flat(), legs(4.0, 8.0)).unwrap_err(), GrooveRefusal::LegPastFace { part });
        let volume = groove_fillet_weld(picks, &flat(), legs(4.0, 4.0)).unwrap().body.volume_at(1e-9).unwrap();
        assert!((volume - 120.0 * 26.0).abs() <= 1e-6 * volume, "{volume}");
    }
}

/// CodeRabbit on #22504: the T of [`t_joint`] on a through plate whose edge on the fillet's side
/// reaches x = -8 only 0.04 short of the stem's end (from x = -40 at z = -40 to x = 0.01 at
/// z = 160): a through leg of 8 is on the face but for its last 0.04, by less than a skin of volume,
/// and is refused at the end.
#[test]
fn a_fillet_leg_that_leaves_the_through_face_only_at_its_end_is_refused() {
    let (_, stem, bevel) = t_joint(0.0);
    let through = through_plate(&[(-40.0, -40.0), (40.0, -40.0), (40.0, 160.0), (0.01, 160.0)], &[]);
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    for (picks, part) in [([&s, &t], JointPart::Right), ([&t, &s], JointPart::Left)] {
        assert_eq!(groove_fillet_weld(picks, &flat(), legs(4.0, 8.0)).unwrap_err(), GrooveRefusal::LegPastFace { part });
    }
}

/// CodeRabbit on #24129: a stem whose bevel drifts about 4 mm over the 120 (it runs
/// `x + y = 8 / cos a + z tan a`, `tan a = -1/30`), its side and the through plate straight: the
/// joint's direction comes from the side and the plate, the bevel is read as drifting past
/// [`DRIFT`], and the groove follows it (W25): triangles `b` up the stem, 8 and `8 - 4 cos a` at its ends, and `b / cos a` along the plate, so
/// `120 / 6 (b1² + b1 b2 + b2²) / cos a`, 2241.96 mm³. A fillet over it with legs of 10 lies on it all along, 10 × 10 / 2 × 120 =
/// 6000 mm³ more; one of 8 meets the bevel's own toe on the way (8 up at one end, 4.002 at the other): 8 × 8 / 2 × 120 =
/// 3840 more, one body (N3), and refused with blended toes, naming the bevel. Blended toes on the groove's own face, 1 high and run out 1, build too, with more metal than its flat face.
#[test]
fn a_stem_bevel_drifting_past_the_tolerance_is_followed_under_a_fillet_and_blended_toes() {
    let from = Plane { origin: Vec3::new(0.0, 0.0, -40.0), ..Plane::XY };
    let through = swept_by(&from, &[(-40.0, -8.0), (40.0, -8.0), (40.0, 0.0), (-40.0, 0.0)], 200.0);
    let block = plate(&[(0.0, 0.0), (10.0, 0.0), (10.0, 60.0), (0.0, 60.0)]);
    let a = -(1.0_f64 / 30.0).det_atan();
    let (c, s) = (a.det_cos(), a.det_sin());
    let tilted = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(c, 0.0, -s), y: Vec3::new(0.0, 1.0, 0.0) };
    let wedge = Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(13.0, -5.0), Vec2::new(-5.0, 13.0)]);
    let wedge = extrude_planar_regions(&tilted, &[Region2 { outer: wedge, holes: Vec::new() }], -10.0, 140.0).unwrap();
    let stem = boolean(&block, &wedge, BoolOp::Cut).unwrap().unwrap();
    let bevel: Vec<usize> = (0..stem.try_record().unwrap().faces.len())
        .filter(|&f| stem.face_plane_normal(f).unwrap().is_some_and(|n| n.value[0] < -0.5 && n.value[1] < -0.5))
        .collect();
    assert_eq!(bevel.len(), 1, "{bevel:?}");
    let top = facing(&through, UP);
    let [t, s] = t_picks(&through, &stem, &top, &bevel);
    for picks in [[&s, &t], [&t, &s]] {
        let (one, other) = (8.0, 8.0 - 4.0 * c);
        let (got, want) = (volume(picks), 20.0 * (one * one + one * other + other * other) / c);
        assert!((got - want).abs() <= 1e-4 * want, "{got} != {want}");
        let body = groove_fillet_weld(picks, &flat(), legs(8.0, 8.0)).unwrap().body;
        let (laid, all) = (body.volume_at(1e-9).unwrap(), want + 3840.0);
        assert!((laid - all).abs() <= 1e-4 * all && body.lumps().unwrap().len() == 1, "legs of 8: {laid} != {all}");
        let run_out = FillOptions { face: Contour::ConvexBlended { height: 1.0, overlap: 1.0 }, ..flat() };
        let got = groove_fillet_weld(picks, &run_out, legs(8.0, 8.0)).unwrap_err();
        assert!(matches!(got, GrooveRefusal::GrooveFaceNotStraight { face, .. } if face == bevel[0]), "{got:?}");
        let got = groove_fillet_weld(picks, &flat(), legs(10.0, 10.0)).unwrap();
        let (laid, all) = (got.body.volume_at(1e-9).unwrap(), want + 6000.0);
        assert!((laid - all).abs() <= 1e-4 * all, "{laid} != {all}");
        assert!(got.notes().iter().any(|n| n.text.contains("the weld follows it")), "{:?}", got.notes());
        let blended = FillOptions { face: Contour::ConvexBlended { height: 1.0, overlap: 1.0 }, ..flat() };
        let laid = groove_weld(picks, &blended).unwrap().body.volume_at(1e-9).unwrap();
        assert!(laid > want + 1.0, "{laid}");
        // H124: 2 asked: the triangles as they are and 10 x 2 under the whole stem, 2400 more, the plate's face kept (y 0);
        // legs of 12 pass the groove's toe, 8 + 2 up, all along: 12 x 12 / 2 x 120 = 8640 on that
        let body = groove_weld_to_part_end_at_gap(picks, &flat(), Some(2.0), false).unwrap().body;
        let (laid, all) = (body.volume_at(1e-9).unwrap(), want + 2400.0);
        assert!((laid - all).abs() <= 1e-4 * all, "2 asked: {laid} != {all}");
        assert!(bounds(&body).0[1].abs() < 1e-6, "2 asked: {:?}", bounds(&body));
        let fillet = TFillet { gap: Some(2.0), ..legs(12.0, 12.0) };
        let (laid, all) = (groove_fillet_weld(picks, &flat(), fillet).unwrap().body.volume_at(1e-9).unwrap(), all + 8640.0);
        assert!((laid - all).abs() <= 1e-4 * all, "2 asked under a fillet: {laid} != {all}");
    }
}

/// Guide BT10: a fillet a 5 on both sides of a stem K-bevelled under it (12 thick, root face 2
/// from x 5 to 7, bevels up to y 6), picked on the stem's +x face above the groove and on the
/// base behind the stem, as its own weld: one bead on each groove weld's flush face (legs 7.07
/// from x 12 and from x 0), not both down in one bevel's root.
#[test]
fn a_fillet_on_both_sides_of_a_k_bevelled_t_sits_on_each_groove() {
    use crate::weld::{WeldPick, WeldSettings};
    let base = plate(&[(-40.0, -12.0), (52.0, -12.0), (52.0, 0.0), (-40.0, 0.0)]);
    let stem = plate(&[(5.0, 0.0), (7.0, 0.0), (12.0, 6.0), (12.0, 60.0), (0.0, 60.0), (0.0, 6.0)]);
    let pick = |body: &str, index: usize, p: [f64; 3]| WeldPick {
        point: None,
        edge: None,
        face: Some(p),
        body: Some(body.into()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let (side, behind) = ([12.0, 30.0, 60.0], [-20.0, 0.0, 60.0]);
    let line = vec![pick("stem", facing(&stem, RIGHT)[0], side), pick("base", facing(&base, UP)[0], behind)];
    let s = WeldSettings {
        weld_type: "fillet".into(),
        size: [("a".to_owned(), 5.0)].into_iter().collect(),
        picks: [("line".to_owned(), line)].into_iter().collect(),
        face: "flat".into(),
        both_sides: true,
        ..WeldSettings::default()
    };
    let got = crate::weld_build::build_weld(&s, &[("stem", &stem), ("base", &base)]).unwrap_or_else(|e| panic!("{e}"));
    let leg = 5.0 * std::f64::consts::SQRT_2;
    let boxes: Vec<([f64; 3], [f64; 3])> = got.bodies.iter().map(bounds).collect();
    for (lo, hi) in &boxes {
        assert!(lo[1].abs() < 1e-6 && (hi[1] - leg).abs() < 1e-6 && lo[2].abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }
    let mut xs: Vec<(f64, f64)> = boxes.iter().map(|(lo, hi)| (lo[0], hi[0])).collect();
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [far, near] = xs[..] else { panic!("{} bodies: {xs:?}", xs.len()) };
    assert!((far.0 + leg).abs() < 1e-6 && far.1.abs() < 1e-6, "behind: {far:?}");
    assert!((near.0 - 12.0).abs() < 1e-6 && (near.1 - 12.0 - leg).abs() < 1e-6, "in front: {near:?}");
    for bead in &got.bodies {
        let v = bead.volume_at(1e-9).unwrap();
        assert!((v - leg * leg / 2.0 * 120.0).abs() <= 1e-6 * v, "{v}");
    }
}
