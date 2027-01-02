//! Tack welds: the spans of each placement (the first tack at the start, count + length from end
//! to end, one tack in the middle, a short joint, tacks that overlap in any order, a tack rounded
//! past the end, input refused); the domes on a T joint, a thin stem, a butt joint and a tube
//! standing on a plate against their volumes (the tube's tack meeting it along its length), the
//! parts unchanged; picked points moved onto the joint or refused; a free curve tacked as a
//! line is, broken paths refused; tacks on a joint found between two parts (as on its drawn path, and following the
//! parts turned, moved and read back; a joint naming a third part refused); tacks bridging a gap
//! with a notice (found or drawn, a butt's gap evenly, following the parts moved), the gap the
//! parts' distance wherever the path is drawn, a tack held at its place where the gap widens along
//! the joint, a gap wider than the tack and a path inside a part
//! refused, a stem sunk into its plate tacked in the corner it shows; and the tack's weld symbol.

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use cad_values::Vec3;
use solidcraft_kernel::{box_solid, cylinder};

use super::*;
use crate::weld::WeldSettings;
use crate::weld_joints::{DEFAULT_REACH_MM, find_joints};

const L: f64 = 20.0;

fn bx(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(Vec3::from(a), Vec3::from(b)).unwrap()
}

fn vol(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The face of `b` that holds `p`.
fn face_at(b: &Body, p: [f64; 3]) -> usize {
    (0..b.face_count()).find(|&f| b.face_normal_at(f, p.into()).unwrap().is_some()).unwrap()
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// A quarter of the tack's ellipsoid: `length` long, [`RADIUS`] across whatever its length
/// (Test change: the section no longer grows with the length, 12 Dec).
fn quarter(length: f64) -> f64 {
    let r = RADIUS;
    PI * (length / 2.0) * r * r / 3.0
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "{what}: {got} != {want}");
}

fn same(before: &[(f64, usize)], parts: &[&Body]) {
    for (&(v, f), p) in before.iter().zip(parts) {
        assert!((vol(p) - v).abs() <= 1e-12 * v && p.face_count() == f, "a part changed");
    }
}

#[test]
fn length_and_pitch_start_at_the_joint_s_start() {
    let (spans, notices) = tack_spans(200.0, &TackPlacement::Pitch { length: L, pitch: 50.0 }).unwrap();
    assert_eq!(spans, vec![[0.0, 20.0], [50.0, 70.0], [100.0, 120.0], [150.0, 170.0]]);
    assert!(notices.is_empty());
    // the last tack ends right at the joint's end
    let (spans, _) = tack_spans(170.0, &TackPlacement::Pitch { length: L, pitch: 50.0 }).unwrap();
    assert_eq!(spans.last(), Some(&[150.0, 170.0]));
}

#[test]
fn count_and_length_run_from_end_to_end_and_one_tack_sits_in_the_middle() {
    let (spans, notices) = tack_spans(200.0, &TackPlacement::Count { count: 4, length: L }).unwrap();
    assert_eq!(spans, vec![[0.0, 20.0], [60.0, 80.0], [120.0, 140.0], [180.0, 200.0]]);
    assert!(notices.is_empty());
    let (spans, _) = tack_spans(200.0, &TackPlacement::Count { count: 1, length: L }).unwrap();
    assert_eq!(spans, vec![[90.0, 110.0]]);
}

/// B49-8: a row whose last tack ends a rounding past the joint's end (3 · (96.3 / 3) + 10 against 106.3)
/// is not told cut, nor tacks end to end (20 long every 20) told to overlap.
#[test]
fn a_row_that_ends_at_the_joint_s_end_is_not_told_cut() {
    for count in [4, 7] {
        let (spans, notices) = tack_spans(106.3, &TackPlacement::Count { count, length: 10.0 }).unwrap();
        assert_eq!(spans.len(), count);
        assert!(notices.is_empty(), "{count}: {notices:?}");
    }
    let (spans, notices) = tack_spans(100.0, &TackPlacement::Pitch { length: L, pitch: 20.0 }).unwrap();
    assert_eq!((spans.len(), notices.len()), (5, 0), "{notices:?}");
}

#[test]
fn a_joint_shorter_than_a_tack_gets_one_tack_cut_to_it() {
    let (spans, notices) = tack_spans(15.0, &TackPlacement::Pitch { length: L, pitch: 50.0 }).unwrap();
    assert_eq!(spans, vec![[0.0, 15.0]]);
    assert_eq!(notices, vec![TackNotice::Cut { tack: 0, length: 15.0 }]);
}

#[test]
fn tacks_closer_than_their_length_overlap_with_a_notice() {
    let (spans, notices) = tack_spans(50.0, &TackPlacement::Pitch { length: L, pitch: 10.0 }).unwrap();
    assert_eq!(spans.len(), 4);
    assert_eq!(notices, (0..4).map(|tack| TackNotice::Overlap { tack }).collect::<Vec<_>>());
}

#[test]
fn overlaps_are_found_whatever_the_order_of_the_tacks() {
    let (_, notices) = clip([0.0, 200.0], vec![[150.0, 170.0], [30.0, 50.0]]);
    assert!(notices.is_empty(), "{notices:?}");
    let (spans, notices) = clip([0.0, 300.0], vec![[0.0, 100.0], [200.0, 210.0], [50.0, 60.0]]);
    assert_eq!(spans, vec![[0.0, 100.0], [200.0, 210.0], [50.0, 60.0]]);
    assert_eq!(notices, vec![TackNotice::Overlap { tack: 0 }, TackNotice::Overlap { tack: 2 }]);
}

#[test]
fn a_tack_rounded_to_start_past_the_joint_s_end_is_not_made() {
    let (spans, notices) = tack_spans(10_000.0, &TackPlacement::Pitch { length: 1e-6, pitch: 10_000.000_005 }).unwrap();
    assert_eq!(spans, vec![[0.0, 1e-6]]);
    assert!(notices.is_empty(), "{notices:?}");
}

#[test]
fn spans_out_of_range_are_refused() {
    for (length, placement) in [
        (200.0, TackPlacement::Pitch { length: L, pitch: 0.0 }),
        (200.0, TackPlacement::Pitch { length: f64::NAN, pitch: 50.0 }),
        (200.0, TackPlacement::Pitch { length: L, pitch: 1e-9 }),
        (200.0, TackPlacement::Count { count: 0, length: L }),
        (-1.0, TackPlacement::Count { count: 2, length: L }),
    ] {
        assert!(matches!(tack_spans(length, &placement), Err(TackRefusal::Invalid(_))), "{placement:?}");
    }
}

/// A plate 200 long and a stem `thick` thick standing on it; the joint at the stem's -y face.
fn tee(thick: f64) -> (Body, Body, Vec<Curve>) {
    let plate = bx([-100.0, -30.0, -8.0], [100.0, 30.0, 0.0]);
    let stem = bx([-100.0, -thick / 2.0, 0.0], [100.0, thick / 2.0, 40.0]);
    (plate, stem, vec![line([-100.0, -thick / 2.0, 0.0], [100.0, -thick / 2.0, 0.0])])
}

#[test]
fn tacks_on_a_t_joint_are_quarter_domes_and_leave_the_parts_alone() {
    let (plate, stem, path) = tee(8.0);
    let before = [(vol(&plate), plate.face_count()), (vol(&stem), stem.face_count())];
    let joint = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))] };
    let tacks = tack_weld(&joint, &TackPlacement::Pitch { length: L, pitch: 50.0 }).unwrap();
    assert_eq!(tacks.bodies.len(), 4);
    near(tacks.length, 80.0, "length");
    for b in &tacks.bodies {
        near(vol(b), quarter(L), "a tack");
    }
    assert!(tacks.notices.is_empty());
    same(&before, &[&plate, &stem]);
}

/// The dome turned in one step ([`wedge`]) is the ellipsoid cut by the planes and the parts: a T
/// joint's quarter and a butt joint's half, the same volume and box either way.
#[test]
fn a_tack_turned_in_one_step_is_the_dome_cut_by_the_planes_and_parts() {
    let (plate, stem, path) = tee(8.0);
    let tee_joint = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))] };
    let a = bx([-50.0, -30.0, -8.0], [0.0, 30.0, 0.0]);
    let b = bx([0.0, -30.0, -8.0], [50.0, 30.0, 0.0]);
    let butt = TackJoint {
        path: vec![line([0.0, -30.0, 0.0], [0.0, 30.0, 0.0])],
        faces: [(&a, face_at(&a, [-10.0, 0.0, 0.0])), (&b, face_at(&b, [10.0, 0.0, 0.0]))],
    };
    let tol = profiles::zone_tolerance().unwrap();
    for (joint, s) in [(&tee_joint, 30.0), (&butt, 20.0)] {
        let path = Path::new(&joint.path, tol).unwrap();
        let built = |quick: bool| dome(joint, &path, 0, s, L, RADIUS, tol, quick).unwrap().0;
        let (turned, cut) = (built(true), built(false));
        near(vol(&turned), vol(&cut), "volume");
        let (bt, bc) = (turned.exact_bounds().unwrap(), cut.exact_bounds().unwrap());
        for (got, want) in [(bt.min, bc.min), (bt.max, bc.max)] {
            let off = [got.x - want.x, got.y - want.y, got.z - want.z];
            assert!(off.iter().all(|d| d.abs() <= 1e-6), "the box is off by {off:?}");
        }
    }
}

/// Tacks of one length along a joint are one tack moved, along a line and round a ring: each is the one
/// built there on its own. Round a rod cut off flat at y = 3 the first and the last tack (their middles
/// half a radian from the ring's ends, at y = 4.8) reach that flat, 1.8 off, where the rod does not run on
/// alike: they are built from what is there, with more room than the middle one has.
#[test]
fn tacks_after_the_first_are_the_first_one_moved() {
    let (plate, stem, path) = tee(8.0);
    let tee_joint = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))] };
    let base = bx([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]);
    let rod = cylinder(Vec3::from([0.0, 0.0, 0.0]), Vec3::from([0.0, 0.0, 1.0]), 10.0, 30.0).unwrap();
    // (turned a quarter back: the rod's own seam, 35 degrees round it, lies under no tack. It splits the wall
    // it crosses in two faces, and a moved tack brings that line along)
    let rod = solidcraft_kernel::transform_matrix(&rod, affine::rotation([0.0; 3], [0.0, 0.0, 1.0], -FRAC_PI_2).unwrap()).unwrap();
    let flat = Plane::from_normal([0.0, 3.0, 0.0].into(), [0.0, 1.0, 0.0]).unwrap();
    let cut = half_space(&rod, &flat, true).unwrap().0.unwrap();
    let ring = |rod| TackJoint {
        path: vec![Curve::Arc { center: [0.0; 3], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 10.0, start: 0.0, end: PI }],
        faces: [(&base, face_at(&base, [30.0, 30.0, 0.0])), (rod, face_at(rod, [0.0, 10.0, 15.0]))],
    };
    let tol = profiles::zone_tolerance().unwrap();
    for (joint, length, whole) in [(tee_joint, L, true), (ring(&rod), 10.0, true), (ring(&cut), 10.0, false)] {
        let tacks = tack_weld(&joint, &TackPlacement::Count { count: 3, length }).unwrap();
        let path = Path::new(&joint.path, tol).unwrap();
        for (i, b) in tacks.bodies.iter().enumerate() {
            let s = length / 2.0 + i as f64 * (path.length - length) / 2.0;
            // (nothing is kept outside `tack_weld`: this one is built)
            let alone = dome(&joint, &path, i, s, length, RADIUS, tol, true).unwrap().0;
            assert!((vol(b) - vol(&alone)).abs() <= 1e-5 * vol(&alone), "tack {i}: {} against {}", vol(b), vol(&alone));
            assert_eq!(b.face_count(), alone.face_count(), "tack {i}");
            let (got, want) = (b.exact_bounds().unwrap(), alone.exact_bounds().unwrap());
            for (g, w) in [(got.min, want.min), (got.max, want.max)] {
                assert!([g.x - w.x, g.y - w.y, g.z - w.z].iter().all(|d| d.abs() <= 1e-4), "tack {i}: {got:?} against {want:?}");
            }
        }
        let [first, middle, _] = [0, 1, 2].map(|i| vol(&tacks.bodies[i]));
        assert_eq!((first - middle).abs() <= 1e-5 * middle, whole, "{first} and {middle}");
    }
}

/// B26-7: a tack on two 60 x 4 pipes butted end to end, outside and in the bore, is the dome cut by the
/// one round wall they make: the same body as cut by the two pipes, `RADIUS` off the wall at its middle
/// (34.243 and 21.757 from the axis), and not through the wall. A hole within its reach, or a gap, leaves
/// the pipes to cut it.
#[test]
fn a_tack_on_a_pipe_butt_is_cut_by_one_wall() {
    let up = [0.0, 0.0, 1.0];
    let rod = |z: f64, r: f64, h: f64| cylinder([0.0, 0.0, z].into(), up.into(), r, h).unwrap();
    let less = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let pipe = |z: f64| less(&rod(z, 30.0, 50.0), &rod(z - 1.0, 26.0, 52.0));
    let (below, above) = (pipe(-50.0), pipe(0.0));
    let drill = cylinder([20.0, 0.0, 4.0].into(), [1.0, 0.0, 0.0].into(), 2.0, 20.0).unwrap();
    let drilled = less(&above, &drill);
    let tol = profiles::zone_tolerance().unwrap();
    for (r, top) in [(30.0, 30.0 + RADIUS), (26.0, 26.0 - RADIUS)] {
        // (10 along the arc's middle at x = r)
        let arc = Curve::Arc { center: [0.0; 3], axis: up, reference: [1.0, 0.0, 0.0], radius: r, start: -1.0, end: 1.0 };
        let on = |upper| TackJoint {
            path: vec![arc.clone()],
            faces: [(&below, face_at(&below, [r, 0.0, -25.0])), (upper, face_at(upper, [r, 0.0, 25.0]))],
        };
        let joint = on(&above);
        let path = Path::new(&joint.path, tol).unwrap();
        let built = |joint: &TackJoint, quick: bool| dome(joint, &path, 0, r, 15.0, RADIUS, tol, quick).unwrap().0;
        let (wall, pipes) = (built(&joint, true), built(&joint, false));
        assert!((vol(&wall) - vol(&pipes)).abs() <= 1e-5 * vol(&pipes), "{} against {}", vol(&wall), vol(&pipes));
        assert_eq!(wall.lumps().unwrap().len(), 1);
        let side = |x: f64| wall.classify_point([x, 0.0, 0.0].into()).unwrap();
        let hair = 0.01 * (top - r).signum();
        assert_eq!([r + hair, r - hair, top - hair, top + hair].map(|x| side(x) == PointClass::Inside), [true, false, true, false]);

        let station = |joint: &TackJoint| {
            let out = [(top - r).signum(), 0.0, 0.0];
            let p = [r, 0.0, 0.0];
            let at = Station { p, t: [0.0, 1.0, 0.0], into: out, side: up, feet: [p; 2], normals: [out; 2], flat: [false; 2] };
            flush_wall(joint, &at, &[joint.faces[0].0, joint.faces[1].0], [7.5 + tol, 0.0], tol).is_some()
        };
        assert!(station(&joint) && !station(&on(&drilled)), "the hole's wall is 2 off the joint");
    }
}

/// A bevelled plate lies behind its bevel's plane though its box does not: read by its vertices.
#[test]
fn a_bevelled_plate_lies_behind_its_bevel_by_its_vertices() {
    let n = [FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2];
    let bevel = Plane::from_normal([-4.0, 0.0, 0.0].into(), n).unwrap();
    let plate = half_space(&bx([-50.0, -30.0, -8.0], [0.0, 30.0, 0.0]), &bevel, false).unwrap().0.unwrap();
    let tol = profiles::zone_tolerance().unwrap();
    assert!(vertices_behind(&plate, &[([-4.0, 0.0, 0.0], n)], tol));
    assert!(!vertices_behind(&plate, &[([-6.0, 0.0, 0.0], n)], tol), "a plane through the plate");
}

#[test]
fn a_thin_stem_does_not_let_the_tack_through_to_its_far_side() {
    let (plate, stem, path) = tee(2.0);
    let joint = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -1.0, 20.0]))] };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L }).unwrap();
    near(vol(&tacks.bodies[0]), quarter(L), "the tack by a 2 mm stem");
    assert_eq!(tacks.bodies[0].lumps().unwrap().len(), 1);
}

#[test]
fn a_tack_s_height_stays_whatever_its_length() {
    // 12 Dec (pg2-1 #5): a longer tack is longer, not higher
    let (plate, stem, path) = tee(8.0);
    let joint = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))] };
    let high = |length: f64| {
        let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length }).unwrap();
        tacks.bodies[0].exact_bounds().unwrap().max.z
    };
    let (short, long) = (high(10.0), high(30.0));
    assert!((short - RADIUS).abs() < 1e-6 && (long - RADIUS).abs() < 1e-6, "10 long: {short}, 30 long: {long}");
}

#[test]
fn a_tack_on_a_butt_joint_is_half_a_dome() {
    let a = bx([-50.0, -30.0, -8.0], [0.0, 30.0, 0.0]);
    let b = bx([0.0, -30.0, -8.0], [50.0, 30.0, 0.0]);
    let joint = TackJoint {
        path: vec![line([0.0, -30.0, 0.0], [0.0, 30.0, 0.0])],
        faces: [(&a, face_at(&a, [-10.0, 0.0, 0.0])), (&b, face_at(&b, [10.0, 0.0, 0.0]))],
    };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L }).unwrap();
    near(vol(&tacks.bodies[0]), 2.0 * quarter(L), "the tack across the seam");
}

/// B39-10: a square cut along its diagonal, the line a hair off two of its corners by rounding,
/// either way, leaves the three corners of half of it, no fourth beside one of them.
#[test]
fn a_section_cut_through_its_corners_has_no_side_of_no_length() {
    let square = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let k = std::f64::consts::FRAC_1_SQRT_2;
    for off in [-1e-15, 0.0, 1e-15] {
        for turn in [-1e-16, 1e-16] {
            let half = clip_to_half_plane(&square, [k + turn, k - turn], [off, 0.0], 1e-5);
            assert_eq!(half, [[1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]], "off {off}, turned {turn}");
        }
    }
}

/// Across a root gap the faces' planes miss the dome's axis (no `wedge`), so the ellipsoid is cut
/// by the prism of the section between them: the tack is its slab between the two faces.
#[test]
fn a_tack_across_a_root_gap_is_the_slab_of_the_dome_between_the_faces() {
    let g = 2.0;
    let a = bx([-50.0, -30.0, -8.0], [-g / 2.0, 30.0, 0.0]);
    let b = bx([g / 2.0, -30.0, -8.0], [50.0, 30.0, 0.0]);
    let joint = TackJoint {
        path: vec![line([0.0, -30.0, 0.0], [0.0, 30.0, 0.0])],
        faces: [(&a, face_at(&a, [-g / 2.0, 0.0, -4.0])), (&b, face_at(&b, [g / 2.0, 0.0, -4.0]))],
    };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L }).unwrap();
    // the ellipsoid's section at x across the gap is an ellipse of area π (L/2) r (1 - x²/r²)
    let r = RADIUS;
    near(vol(&tacks.bodies[0]), PI * (L / 2.0) * r * (g - g.det_powi(3) / (12.0 * r * r)), "the tack in the gap");
}

#[test]
fn a_point_off_the_joint_is_moved_onto_it_and_one_too_far_is_refused() {
    let (plate, stem, path) = tee(8.0);
    let faces = [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))];
    let joint = TackJoint { path, faces };
    let tacks = tack_weld(&joint, &TackPlacement::Points { length: L, points: vec![[0.0, -6.0, 0.0], [95.0, -4.0, 0.0]] }).unwrap();
    assert_eq!(tacks.bodies.len(), 2);
    assert!(matches!(tacks.notices[0], TackNotice::Moved { tack: 0, distance } if (distance - 2.0).abs() < 1e-9), "{:?}", tacks.notices);
    assert!(matches!(tacks.notices[1], TackNotice::Cut { tack: 1, length } if (length - 15.0).abs() < 1e-9), "{:?}", tacks.notices);
    near(vol(&tacks.bodies[0]), quarter(L), "the moved tack");
    near(vol(&tacks.bodies[1]), quarter(15.0), "the cut tack");
    let far = tack_weld(&joint, &TackPlacement::Points { length: L, points: vec![[0.0, -30.0, 0.0]] });
    assert!(matches!(far, Err(TackRefusal::PointOffJoint { point: 0, distance }) if (distance - 26.0).abs() < 1e-9), "{far:?}");
}

#[test]
fn tacks_follow_a_tube_standing_on_a_plate() {
    let plate = bx([-40.0, -40.0, -8.0], [40.0, 40.0, 0.0]);
    let rod = cylinder(Vec3::from([0.0, 0.0, 0.0]), Vec3::from([0.0, 0.0, 1.0]), 10.0, 30.0).unwrap();
    let before = [(vol(&plate), plate.face_count()), (vol(&rod), rod.face_count())];
    let arc = Curve::Arc { center: [0.0; 3], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 10.0, start: 0.0, end: PI };
    let joint = TackJoint { path: vec![arc], faces: [(&plate, face_at(&plate, [30.0, 30.0, 0.0])), (&rod, face_at(&rod, [0.0, 10.0, 15.0]))] };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 3, length: 10.0 }).unwrap();
    assert_eq!(tacks.bodies.len(), 3);
    // no closed form: the tube curving away leaves a little more room than a flat wall
    let flat = PI * 5.0 * RADIUS.det_powi(2) / 3.0;
    for b in &tacks.bodies {
        let v = vol(b);
        assert!(v > 0.5 * flat && v < 1.5 * flat, "a tack by the tube: {v} against {flat}");
    }
    // the middle tack (centred at y = 10) meets the tube 4 either side, not only at its middle
    for side in [-1.0, 1.0] {
        let (sin, cos) = (side * 0.4_f64).det_sin_cos();
        let on = [-10.0 * sin, 10.0 * cos, 1.0];
        let by = [-10.05 * sin, 10.05 * cos, 1.0];
        assert_eq!(tacks.bodies[1].classify_point(on.into()).unwrap(), PointClass::OnBoundary, "on the tube at {side}");
        assert_eq!(tacks.bodies[1].classify_point(by.into()).unwrap(), PointClass::Inside, "by the tube at {side}");
    }
    same(&before, &[&plate, &rod]);
}

#[test]
fn a_free_curve_takes_tacks_as_a_line_does_and_broken_paths_are_refused() {
    let (plate, stem, path) = tee(8.0);
    // the joint's own line as one cubic: the same tacks, by pitch and at a point 25 along
    let points = [-100.0, -40.0, 60.0, 100.0].map(|x| [x, -4.0, 0.0, 1.0]).to_vec();
    let free = vec![Curve::Nurbs { degree: 3, points, knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0] }];
    let own = [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))];
    let at = TackPlacement::Points { length: L, points: vec![[-75.0, -4.0, 0.0]] };
    for placement in [TackPlacement::Pitch { length: L, pitch: 50.0 }, at] {
        let lay = |path: &[Curve]| tack_weld(&TackJoint { path: path.to_vec(), faces: own }, &placement).unwrap();
        let (line, free) = (lay(&path), lay(&free));
        assert_eq!((free.bodies.len(), free.notices.len()), (line.bodies.len(), 0));
        for (a, b) in free.places.iter().zip(&line.places) {
            assert!((0..2).all(|k| len(sub(a[k], b[k])) < 1e-4), "{a:?} {b:?}");
        }
        free.bodies.iter().for_each(|tack| near(vol(tack), quarter(L), "a tack on a free curve"));
    }
    let faces = [(&plate, 0), (&stem, 0)];
    let placement = TackPlacement::Count { count: 1, length: L };
    let broken = vec![line([-50.0, -4.0, 0.0], [0.0, -4.0, 0.0]), line([1.0, -4.0, 0.0], [50.0, -4.0, 0.0])];
    let got = tack_weld(&TackJoint { path: broken, faces }, &placement);
    assert_eq!(got.err(), Some(TackRefusal::Invalid("joint pieces that do not meet end to end")));
}

#[test]
fn a_tack_s_symbol_is_the_basic_symbol_with_tack_after_the_process() {
    let mut settings = WeldSettings { weld_type: "tack".into(), process: Some("135".into()), ..Default::default() };
    let symbol = settings.symbol().unwrap();
    assert_eq!((symbol.arrow_side, symbol.other_side, symbol.tail.as_deref()), (None, None, Some("135/tack")));
    settings.process = None;
    assert_eq!(settings.symbol().unwrap().tail.as_deref(), Some("tack"));
    // its lengths follow "tack" as an intermittent weld writes them, n × l (e), e the gap
    // (ISO 2553:2019 4.8 e, 5.3.2.1): a pitch of 40 between tacks 10 long leaves 30
    settings.process = Some("135".into());
    settings.size = [("l".to_owned(), 10.0), ("e".to_owned(), 40.0)].into();
    assert_eq!(settings.symbol().unwrap().tail.as_deref(), Some("135/tack 10 (30)"));
    settings.tack_mode = "count".into();
    settings.size = [("l".to_owned(), 10.0), ("n".to_owned(), 5.0)].into();
    assert_eq!(settings.symbol().unwrap().tail.as_deref(), Some("135/tack 5\u{d7}10"));
}

/// The joint `find_joints` finds between the two parts along `side` (its run's middle).
fn found_at(parts: [&Body; 2], side: [f64; 3]) -> FoundJoint {
    find_joints(parts, DEFAULT_REACH_MM)
        .unwrap()
        .into_iter()
        .find(|j| {
            let m = [0, 1, 2].map(|i| (j.path[0][i] + j.path[1][i]) / 2.0);
            (0..3).all(|i| (m[i] - side[i]).abs() < 1e-6)
        })
        .unwrap()
}

#[test]
fn tacks_on_a_joint_found_between_two_parts_are_those_on_its_drawn_path() {
    let (plate, stem, path) = tee(8.0);
    let given = TackJoint { path, faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))] };
    let found = TackJoint::found([&plate, &stem], &found_at([&plate, &stem], [0.0, -4.0, 0.0])).unwrap();
    let placement = TackPlacement::Count { count: 3, length: L };
    let (a, b) = (tack_weld(&given, &placement).unwrap(), tack_weld(&found, &placement).unwrap());
    assert_eq!(b.bodies.len(), 3);
    for (x, y) in a.bodies.iter().zip(&b.bodies) {
        near(vol(y), quarter(L), "a found tack");
        near(vol(x), vol(y), "the drawn path's tack");
    }
    // a butt joint found between two plates: half a dome across the seam
    let (l, r) = (bx([-50.0, -30.0, -8.0], [0.0, 30.0, 0.0]), bx([0.0, -30.0, -8.0], [50.0, 30.0, 0.0]));
    let butt = TackJoint::found([&l, &r], &found_at([&l, &r], [0.0, 0.0, 0.0])).unwrap();
    near(vol(&tack_weld(&butt, &TackPlacement::Count { count: 1, length: L }).unwrap().bodies[0]), 2.0 * quarter(L), "a found butt's tack");
}

/// T216: the tacks on the joint found between a stem and a plate, both turned 37° about (1, 2, 3),
/// moved by (10, -20, 5) and read back from their records, are the tacks here moved.
#[test]
fn tacks_on_a_found_joint_follow_the_parts_turned_and_read_back() {
    let (plate, stem, _) = tee(8.0);
    let m = solidcraft_kernel::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let m = [m[0], m[1], m[2], [m[3][0] + 10.0, m[3][1] - 20.0, m[3][2] + 5.0, 1.0]];
    let moved = |b: &Body| Body::from_record(solidcraft_kernel::transform_matrix(b, m).unwrap().try_record().unwrap().clone()).unwrap();
    let at = |p: [f64; 3]| solidcraft_kernel::affine::apply_point(&m, p);
    let placement = TackPlacement::Pitch { length: L, pitch: 50.0 };
    let here = tack_weld(&TackJoint::found([&plate, &stem], &found_at([&plate, &stem], [0.0, -4.0, 0.0])).unwrap(), &placement).unwrap();
    let (p2, s2) = (moved(&plate), moved(&stem));
    let there = tack_weld(&TackJoint::found([&p2, &s2], &found_at([&p2, &s2], at([0.0, -4.0, 0.0]))).unwrap(), &placement).unwrap();
    assert_eq!(here.bodies.len(), 4);
    assert_eq!(there.bodies.len(), here.bodies.len());
    for (h, t) in here.bodies.iter().zip(&there.bodies) {
        near(vol(t), vol(h), "a moved tack");
        let (a, b) = (moved(h).exact_bounds().unwrap(), t.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{a:?} against {b:?}");
        }
    }
}

#[test]
fn a_found_joint_naming_a_third_part_is_refused() {
    let (plate, stem, _) = tee(8.0);
    let mut joint = found_at([&plate, &stem], [0.0, -4.0, 0.0]);
    joint.faces[1].part = 2;
    assert!(matches!(TackJoint::found([&plate, &stem], &joint), Err(TackRefusal::Invalid(_))));
}

/// A plate 200 long and a stem 8 thick standing `lift` above it (below it: sunk into it).
fn lifted(lift: f64) -> (Body, Body) {
    (bx([-100.0, -30.0, -8.0], [100.0, 30.0, 0.0]), bx([-100.0, -4.0, lift], [100.0, 4.0, 40.0 + lift]))
}

#[test]
fn tacks_bridge_a_gap_with_a_notice_whether_the_joint_is_found_or_drawn() {
    // the stem lifted 1 off the plate: the joint is found within reach, its run on the stem's edge
    let (found, drawn_vols) = std::thread::scope(|sc| {
        let h_drawn: Vec<_> = [1.0, 0.0]
            .into_iter()
            .map(|z| {
                sc.spawn(move || {
                    let (plate, stem) = lifted(1.0);
                    let faces = [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))];
                    let placement = TackPlacement::Count { count: 3, length: L };
                    let drawn = TackJoint { path: vec![line([-100.0, -4.0, z], [100.0, -4.0, z])], faces };
                    tack_weld(&drawn, &placement).unwrap().bodies.iter().map(vol).collect::<Vec<_>>()
                })
            })
            .collect();
        let (plate, stem) = lifted(1.0);
        let placement = TackPlacement::Count { count: 3, length: L };
        let found = tack_weld(&TackJoint::found([&plate, &stem], &found_at([&plate, &stem], [0.0, -4.0, 1.0])).unwrap(), &placement).unwrap();
        let drawn_vols: Vec<_> = h_drawn.into_iter().map(|h| h.join().unwrap()).collect();
        (found, drawn_vols)
    });
    assert_eq!(found.bodies.len(), 3);
    assert_eq!(found.notices.len(), 3, "{:?}", found.notices);
    for (i, n) in found.notices.iter().enumerate() {
        assert!(matches!(*n, TackNotice::Gap { tack, gap } if tack == i && (gap - 1.0).abs() < 1e-6), "{n:?}");
    }
    for b in &found.bodies {
        // from the plate's face up the stem's side, through the gap's mouth, not under the stem
        let bb = b.exact_bounds().unwrap();
        assert!(bb.min.z.abs() < 1e-6 && bb.max.z > 2.0 && bb.max.y <= -4.0 + 1e-6, "{bb:?}");
        assert_eq!(b.lumps().unwrap().len(), 1);
    }
    let mouth = found.bodies[1].classify_point(Vec3::new(0.0, -4.5, 0.5)).unwrap();
    assert_eq!(mouth, solidcraft_kernel::PointClass::Inside, "the gap's mouth");
    // the same tacks on a path drawn along the stem's edge or along the plate
    for got_vols in drawn_vols {
        for (a, bv) in found.bodies.iter().zip(got_vols) {
            near(bv, vol(a), "a drawn path's tack");
        }
    }
}

#[test]
fn a_tack_bridges_a_butt_joint_s_gap_evenly() {
    let (a, b) = (bx([-50.0, -30.0, -8.0], [-0.5, 30.0, 0.0]), bx([0.5, -30.0, -8.0], [50.0, 30.0, 0.0]));
    let tacks = tack_weld(&TackJoint::found([&a, &b], &found_at([&a, &b], [-0.5, 0.0, 0.0])).unwrap(), &TackPlacement::Count { count: 1, length: L })
        .unwrap();
    assert!(matches!(tacks.notices[..], [TackNotice::Gap { tack: 0, gap }] if (gap - 1.0).abs() < 1e-6), "{:?}", tacks.notices);
    let bb = tacks.bodies[0].exact_bounds().unwrap();
    assert!((bb.min.x + bb.max.x).abs() < 1e-6, "not even across the gap: {bb:?}");
}

#[test]
fn a_gap_wider_than_the_tack_or_a_part_reaching_into_the_other_is_refused() {
    // 10 apart: wider than a tack's radius
    let (plate, stem) = lifted(10.0);
    let joint = TackJoint {
        path: vec![line([-100.0, -4.0, 10.0], [100.0, -4.0, 10.0])],
        faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 30.0]))],
    };
    let got = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L });
    let r = RADIUS;
    assert!(matches!(got, Err(TackRefusal::Gap { tack: 0, gap, bridges }) if (gap - 10.0).abs() < 1e-6 && (bridges - r).abs() < 1e-12), "{got:?}");
    // the stem sunk 1 into the plate, its run on the stem's edge inside the plate
    let (plate, stem) = lifted(-1.0);
    let joint = TackJoint::found([&plate, &stem], &found_at([&plate, &stem], [0.0, -4.0, -1.0])).unwrap();
    let got = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L });
    assert!(matches!(got, Err(TackRefusal::Gap { tack: 0, gap, .. }) if (gap + 1.0).abs() < 1e-6), "{got:?}");
}

/// W538: a post 40 square on a plate, a tack of 10 with its middle on the corner of two sides of its foot. It bends
/// round it: the quarter ellipsoid cut in half there, and between the halves an eighth of the ball of radius r,
/// 1/6 π r³; from 15 along the first side to 5 up the second. The post 0.5 off the plate (W679): the same round the
/// middle of the gap, c = 0.25 over the plate, and down to it: ½ π 5 r (⅔ r + c - c³ / 3r²) and ¼ π (⅔ r³ + r² c - c³ / 3),
/// 146.08; the gap is told. A foot cut askew, 0.5 off at that side and 4.5 at the far one: not bent, but whole on
/// the first side, 5 back, and told.
#[test]
fn a_tack_over_a_foot_s_corner_bends_round_it_or_is_told_w538() {
    let plate = bx([-50.0, -50.0, -8.0], [50.0, 50.0, 0.0]);
    let floor = face_at(&plate, [0.0, -35.0, 0.0]);
    let tack = |z: f64, far: f64| {
        let foot = [[-20.0, z], [20.0, far], [20.0, 60.0], [-20.0, 60.0]].map(|[y, z]| [-20.0, y, z]);
        let sides: Vec<Curve> = (0..4).map(|k| line(foot[k], foot[(k + 1) % 4])).collect();
        let post = profiles::extrude_curves(&sides, [1.0, 0.0, 0.0], 40.0, true).unwrap();
        let side = |start: [f64; 3], end: [f64; 3], on: [f64; 3]| {
            (TackJoint { path: vec![line(start, end)], faces: [(&plate, floor), (&post, face_at(&post, on))] }, false)
        };
        let corner = [20.0, -20.0, z];
        let round = [side([-20.0, -20.0, z], corner, [0.0, -20.0, 30.0]), side(corner, [20.0, 20.0, far], [20.0, 0.0, 30.0])];
        tacks_at(&round[0].0, &round, (vec![[35.0, 45.0]], Vec::new()), RADIUS).unwrap()
    };
    let bent = tack(0.0, 0.0);
    assert!(bent.notices.is_empty(), "{:?}", bent.notices);
    let want = quarter(10.0) + PI * RADIUS.det_powi(3) / 6.0;
    assert!((vol(&bent.bodies[0]) - want).abs() < 1e-4 * want, "{} for {want}", vol(&bent.bodies[0]));
    let b = bent.bodies[0].exact_bounds().unwrap();
    let is = |got: f64, want: f64| assert!((got - want).abs() < 1e-3, "{got} for {want}: {b:?}");
    is(b.min.x, 15.0);
    is(b.max.x, 20.0 + RADIUS);
    is(b.min.y, -20.0 - RADIUS);
    is(b.max.y, -15.0);
    is(b.min.z, 0.0);
    is(b.max.z, RADIUS);
    let [p, q] = bent.places[0];
    assert!(len(sub(p, [15.0, -20.0, 0.0])) < 1e-6 && len(sub(q, [20.0, -15.0, 0.0])) < 1e-6, "{p:?} {q:?}");
    let off = tack(0.5, 0.5);
    assert!(matches!(off.notices[..], [TackNotice::Gap { tack: 0, gap }] if (gap - 0.5).abs() < 1e-6), "{:?}", off.notices);
    let (r, c) = (RADIUS, 0.25_f64);
    let want = PI / 2.0 * 5.0 * r * (2.0 * r / 3.0 + c - c.det_powi(3) / (3.0 * r * r))
        + PI / 4.0 * (2.0 * r.det_powi(3) / 3.0 + r * r * c - c.det_powi(3) / 3.0);
    assert!((vol(&off.bodies[0]) - want).abs() < 1e-4 * want, "{} for {want}", vol(&off.bodies[0]));
    let b = off.bodies[0].exact_bounds().unwrap();
    assert!(b.min.z.abs() < 1e-6 && (b.max.z - c - r).abs() < 1e-3 && (b.min.y + 20.0 + r).abs() < 1e-3, "{b:?}");
    let off = tack(0.5, 4.5);
    let told = |n: &TackNotice| matches!(n, TackNotice::NotRound { tack: 0, by: Some(by) } if (by - 5.0).abs() < 1e-9);
    assert!(off.notices.iter().any(told), "{:?}", off.notices);
    let b = off.bodies[0].exact_bounds().unwrap();
    assert!((b.min.x - 10.0).abs() < 1e-3 && (b.max.x - 20.0).abs() < 1e-3, "{b:?}");
}

/// W679: the post above with its side at x 20 leaning, the tack as before over the corner of an upright side and that
/// one. Between plate and wall lie 90° + `lean`: half of ⅔ 5 r² (π / 2 + `lean`) beside it, half of 30 π beside the
/// upright one, 1/6 π r³ outside. Leaning out by 30°, 118.53; leaning in, 149.94 and the little of the first side's
/// dome over the second's beside the post's edge, 150.06 summed on a fine grid.
/// A post 3 square with a tack of 15 round it, 12: 11.95 long, told. Sides 3 √2 high, ⅓ π 5.975 18, and outside the
/// corners 1.5 and 4.5 from its middle 1/6 π h³, h = 3 √2 √(1 - (s / 5.975)²): 207.93.
#[test]
fn a_tack_bends_round_a_leaning_wall_and_all_round_a_small_post_w679() {
    let plate = bx([-50.0, -50.0, -8.0], [50.0, 50.0, 0.0]);
    let floor = face_at(&plate, [0.0, -35.0, 0.0]);
    for (lean, want) in [(-30.0_f64, 118.53), (30.0, 150.06)] {
        let out = |z: f64| 20.0 - z * lean.to_radians().det_tan();
        let front = [[-20.0, 0.0], [20.0, 0.0], [out(30.0), 30.0], [-20.0, 30.0]].map(|[x, z]| [x, -20.0, z]);
        let sides: Vec<Curve> = (0..4).map(|k| line(front[k], front[(k + 1) % 4])).collect();
        let post = profiles::extrude_curves(&sides, [0.0, 1.0, 0.0], 40.0, true).unwrap();
        let side = |start: [f64; 3], end: [f64; 3], on: [f64; 3]| {
            (TackJoint { path: vec![line(start, end)], faces: [(&plate, floor), (&post, face_at(&post, on))] }, false)
        };
        let corner = [20.0, -20.0, 0.0];
        let round = [side([-20.0, -20.0, 0.0], corner, [0.0, -20.0, 15.0]), side(corner, [20.0, 20.0, 0.0], [out(15.0), 0.0, 15.0])];
        let got = tacks_at(&round[0].0, &round, (vec![[35.0, 45.0]], Vec::new()), RADIUS).unwrap();
        assert!(got.notices.is_empty(), "{lean}: {:?}", got.notices);
        let v = vol(&got.bodies[0]);
        assert!((v - want).abs() < 1e-3 * want, "{lean}: {v} for {want}");
        assert!(got.bodies[0].exact_bounds().unwrap().min.z > -1e-6, "{lean}: in the plate");
    }
    let post = bx([0.0; 3], [3.0, 3.0, 40.0]);
    let at = [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 3.0, 0.0], [0.0, 3.0, 0.0]];
    let on = [[1.5, 0.0, 20.0], [3.0, 1.5, 20.0], [1.5, 3.0, 20.0], [0.0, 1.5, 20.0]];
    let round = [0, 1, 2, 3]
        .map(|k| (TackJoint { path: vec![line(at[k], at[(k + 1) % 4])], faces: [(&plate, floor), (&post, face_at(&post, on[k]))] }, false));
    let got = tacks_at(&round[0].0, &round, (vec![[-6.0, 9.0]], Vec::new()), RADIUS).unwrap();
    assert!(matches!(got.notices[..], [TackNotice::Cut { tack: 0, length }] if (length - 11.95).abs() < 1e-9), "{:?}", got.notices);
    let outside = |s: f64| PI / 6.0 * (RADIUS * (1.0 - (s / 5.975) * (s / 5.975)).sqrt()).det_powi(3);
    let want = PI / 3.0 * 5.975 * 18.0 + 2.0 * (outside(1.5) + outside(4.5));
    assert!((vol(&got.bodies[0]) - want).abs() < 1e-3 * want, "{} for {want}", vol(&got.bodies[0]));
}

/// W679 (check10-rows-tacks.md): two bars 4 wide end to end, a tack of 10 on the top side, the bottom one the only other: it
/// bends to none and is laid 4 long, told so once. It was told cut to 7.95, the two sides together, as well.
#[test]
fn a_tack_longer_than_a_splice_s_two_sides_is_told_cut_once_w679() {
    let (a, b) = (bx([-20.0, 0.0, 0.0], [0.0, 4.0, 5.0]), bx([0.0, 0.0, 0.0], [20.0, 4.0, 5.0]));
    let side = |z: f64| {
        let faces = [(&a, face_at(&a, [-10.0, 2.0, z])), (&b, face_at(&b, [10.0, 2.0, z]))];
        TackJoint { path: vec![line([0.0, 0.0, z], [0.0, 4.0, z])], faces }
    };
    let round = [(side(5.0), false), (side(0.0), true)];
    let got = tacks_at(&round[0].0, &round, (vec![[-3.0, 7.0]], Vec::new()), RADIUS).unwrap();
    assert!(matches!(got.notices[..], [TackNotice::Cut { tack: 0, length }] if (length - 4.0).abs() < 1e-9), "{:?}", got.notices);
}

/// T216: tacks across the gap of a stem lifted 1 off its plate follow both parts turned 37° about
/// (1, 2, 3), moved by (10, -20, 5) and read back from their records.
#[test]
fn tacks_across_a_gap_follow_the_parts_turned_and_read_back() {
    let (plate, stem) = lifted(1.0);
    let m = solidcraft_kernel::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let m = [m[0], m[1], m[2], [m[3][0] + 10.0, m[3][1] - 20.0, m[3][2] + 5.0, 1.0]];
    let moved = |b: &Body| Body::from_record(solidcraft_kernel::transform_matrix(b, m).unwrap().try_record().unwrap().clone()).unwrap();
    let placement = TackPlacement::Count { count: 2, length: L };
    let tacks = |p: &Body, s: &Body, mid: [f64; 3]| tack_weld(&TackJoint::found([p, s], &found_at([p, s], mid)).unwrap(), &placement).unwrap();
    let here = tacks(&plate, &stem, [0.0, -4.0, 1.0]);
    let (p2, s2) = (moved(&plate), moved(&stem));
    let there = tacks(&p2, &s2, solidcraft_kernel::affine::apply_point(&m, [0.0, -4.0, 1.0]));
    assert_eq!(there.notices.len(), 2, "{:?}", there.notices);
    for (h, t) in here.notices.iter().zip(&there.notices) {
        let (TackNotice::Gap { tack: i, gap: g }, TackNotice::Gap { tack: j, gap: k }) = (*h, *t) else { panic!("{h:?} {t:?}") };
        assert!(i == j && (g - k).abs() < 1e-6, "{h:?} against {t:?}");
    }
    assert_eq!(there.bodies.len(), 2);
    for (h, t) in here.bodies.iter().zip(&there.bodies) {
        near(vol(t), vol(h), "a moved tack");
        let (a, b) = (moved(h).exact_bounds().unwrap(), t.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{a:?} against {b:?}");
        }
    }
}

#[test]
fn the_gap_is_the_parts_distance_wherever_the_path_is_drawn() {
    // the stem 3 above the plate (under the tack's radius 4.24), the path drawn off the corner: 6
    // out from the stem, halfway up the gap; from there the faces lie 1.5 and 6.2 away
    // (Test change: the gap was 7, past the fixed radius since 12 Dec)
    let (plate, stem) = lifted(3.0);
    let faces = [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))];
    let placement = TackPlacement::Count { count: 1, length: L };
    let off = tack_weld(&TackJoint { path: vec![line([-100.0, -10.0, 1.5], [100.0, -10.0, 1.5])], faces }, &placement).unwrap();
    assert!(matches!(off.notices[..], [TackNotice::Gap { tack: 0, gap }] if (gap - 3.0).abs() < 1e-6), "{:?}", off.notices);
    let at_corner = tack_weld(&TackJoint { path: vec![line([-100.0, -4.0, 0.0], [100.0, -4.0, 0.0])], faces }, &placement).unwrap();
    near(vol(&off.bodies[0]), vol(&at_corner.bodies[0]), "the tack drawn off the corner");
}

/// 4 / √17 and 1 / √17: the cosine and sine of the stem's slope, rising 1 in 4 along x.
const SLOPE: [f64; 2] = [0.970_142_500_145_332, 0.242_535_625_036_333];

#[test]
fn a_tack_stays_at_its_place_where_the_gap_widens_along_the_joint() {
    // a stem whose lower edge rises 1 in 4 along x (z = 3 + x / 4), its -y side at y = -4, over a
    // plate; the path on that edge, one tack 10 long in its middle at (0, -4, 3). In the section
    // there the plate lies at (0.75, -4, 0), 3√17 / 4 away: the gap, under the tack's radius 4.24.
    // Nearest points free to move along the joint would draw the tack down the slope, off its place.
    // (Test change: the edge was 8 up, a gap of 2√17 past the fixed radius since 12 Dec; the stem
    // 22 long, its lowest corner 0.33 above the plate)
    let [c, s] = SLOPE;
    let turned = [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 3.0, 1.0]];
    let stem = solidcraft_kernel::transform_matrix(&bx([-11.0, -4.0, 0.0], [11.0, 4.0, 40.0]), turned).unwrap();
    let plate = bx([-100.0, -30.0, -8.0], [100.0, 30.0, 0.0]);
    let joint = TackJoint {
        path: vec![line([-10.0, -4.0, 0.5], [10.0, -4.0, 5.5])],
        faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))],
    };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length: 10.0 }).unwrap();
    let want = 3.0 * 17f64.sqrt() / 4.0;
    assert!(matches!(tacks.notices[..], [TackNotice::Gap { tack: 0, gap }] if (gap - want).abs() < 1e-6), "{:?}", tacks.notices);
    assert_eq!(tacks.bodies[0].lumps().unwrap().len(), 1);
    // under the tack's middle, between the plate and the stem's side
    let under = tacks.bodies[0].classify_point(Vec3::new(1.0, -4.5, 0.5)).unwrap();
    assert_eq!(under, solidcraft_kernel::PointClass::Inside, "the tack's place");
}

#[test]
fn a_stem_sunk_into_its_plate_takes_the_tack_in_the_corner_it_shows() {
    let (plate, stem) = lifted(-1.0);
    let joint = TackJoint {
        path: vec![line([-100.0, -4.0, 0.0], [100.0, -4.0, 0.0])],
        faces: [(&plate, face_at(&plate, [0.0, -20.0, 0.0])), (&stem, face_at(&stem, [0.0, -4.0, 20.0]))],
    };
    let tacks = tack_weld(&joint, &TackPlacement::Count { count: 1, length: L }).unwrap();
    assert!(tacks.notices.is_empty(), "{:?}", tacks.notices);
    near(vol(&tacks.bodies[0]), quarter(L), "the tack in the corner the parts show");
}

/// TA18: a gap too wide for the tack is told counting the tacks from 1, both sizes in mm to two
/// places (never "tack 0" or 4.242640687119286).
#[test]
fn a_gap_too_wide_for_a_tack_is_told_rounded_and_counted_from_one() {
    let why = TackRefusal::Gap { tack: 0, gap: 8.0, bridges: 4.242_640_687_119_286 }.to_string();
    assert!(why.contains("at tack 1 ") && why.contains("8.00 mm apart") && why.contains("at most 4.24 mm"), "{why}");
}
