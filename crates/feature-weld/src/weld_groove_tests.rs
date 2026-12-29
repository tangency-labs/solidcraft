//! Groove welds: each part's groove faces read as one chain from the toe on a Y groove and an I
//! groove, the same chain whatever the order of the picks, the parts only read, and every typed
//! refusal of picks that are not one chain from the toe; the joint's frame on both grooves, the
//! same whatever the order of the picks, mirrored when the parts swap (also off the world axes),
//! signed by the toe on an outer face that is not convex, along the axis of a round groove, the
//! parts only read, and a plate not straight along the joint (naming its wall), an outer face that
//! is no plane, a right outer face off the arrow side or turned back over the groove by 45° or more
//! (on and off the world axes), a round groove whose walls are no cylinders and faces past the
//! direction search's budget refused, and a right outer face square to the left one read as a
//! corner and filled (on and off the world axes); the weld filling a Y groove and a round groove
//! flat (their volumes in closed form), a fill the groove cannot take refused with the size that
//! builds; parts of different length, a gap that steps along the joint and a plate whose ends lean
//! (both, or one with the other square) refused with the stretches that keep one section, each of
//! which builds on its own, and parts of different length welded up to the shorter one's end with
//! a note when the saved weld asks it (T208); a wall whose runs never overlap refused as never whole; a wall with a
//! hole or a notch refused as interrupted; a square end read in two pieces and a stretch asked a
//! hair past its ends still built as they should; two halves of one circle not taken for one
//! section; a pick off the chain refused naming it; the fill's notes and refusals in weld words
//! (ISO 6520-1 no. 511 as a warning on the weld face, no. 515 on the root side, full penetration).
//! Plates not level filled from toe to toe with a notice past ISO 5817 level B, plates of
//! different thickness with none; square ends touching with a step no groove, the mark following
//! the step; a wall drawn with a draft followed from end to end, with a notice past the drift tolerance;
//! plates that taper in thickness, and both plates cut at a slant; a plate a little off straight read as
//! drifting; a weld that follows its
//! parts when they move (T202, T203, T216).
//! Ported from the second groove PR's first slice (solidcore `weld::groove::joint`, never pushed)
//! onto ops reads, now through the kernel interface (#18500).

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, Contour, extrude_planar_regions};

use super::*;

#[path = "weld_groove_t_corner_tests.rs"]
mod t_corner;

/// A plate: the polygon `corners` (x, y, counter-clockwise) swept 120 along z.
fn plate(corners: &[(f64, f64)]) -> Body {
    swept(&Plane::XY, corners)
}

/// The polygon `corners` in `plane`, swept 120 along its normal.
fn swept(plane: &Plane, corners: &[(f64, f64)]) -> Body {
    swept_by(plane, corners, 120.0)
}

/// The polygon `corners` in `plane`, swept `length` along its normal.
fn swept_by(plane: &Plane, corners: &[(f64, f64)], length: f64) -> Body {
    let pts: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    swept_loop(plane, Loop2::polygon(&pts), length)
}

/// The region inside `outline` in `plane`, swept `length` along its normal by the kernel, as the
/// app makes a body: an arc swept square to its plane is a cylinder, which gives a direction.
fn swept_loop(plane: &Plane, outline: Loop2, length: f64) -> Body {
    let region = Region2 { outer: outline, holes: Vec::new() };
    extrude_planar_regions(plane, &[region], 0.0, length).unwrap()
}

/// The kernel's zone tolerance.
fn zone() -> f64 {
    solidcraft_kernel::profiles::zone_tolerance().unwrap()
}

/// The record faces of `plate` whose outward normal is `n` (a unit vector).
fn facing(b: &Body, n: [f64; 3]) -> Vec<usize> {
    (0..b.try_record().unwrap().faces.len())
        .filter(|&f| b.face_plane_normal(f).unwrap().is_some_and(|m| m.value.iter().zip(n).all(|(a, b)| (a - b).abs() < 1e-9)))
        .collect()
}

fn unit(x: f64, y: f64) -> [f64; 3] {
    let l = x.det_hypot(y);
    [x / l, y / l, 0.0]
}

const UP: [f64; 3] = [0.0, 1.0, 0.0];

/// A 60° V with a root face 1 and a gap 1 on 8 mm plates: the left and right plates, and each
/// one's groove faces (bevel, then root face).
fn y_groove() -> ([Body; 2], [Vec<usize>; 2]) {
    y_groove_of(120.0)
}

/// [`y_groove`] with the right plate `length` long (the left one 120).
fn y_groove_of(length: f64) -> ([Body; 2], [Vec<usize>; 2]) {
    let t = 30.0_f64.to_radians().det_tan();
    let top = 0.5 + 7.0 * t;
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, -7.0), (-top, 0.0)]);
    let right = swept_by(&Plane::XY, &[(top, 0.0), (0.5, -7.0), (0.5, -8.0), (40.0, -8.0), (40.0, 0.0)], length);
    let lf = [facing(&left, unit(1.0, t)), facing(&left, [1.0, 0.0, 0.0])].concat();
    let rf = [facing(&right, unit(-1.0, t)), facing(&right, [-1.0, 0.0, 0.0])].concat();
    assert_eq!((lf.len(), rf.len()), (2, 2), "{lf:?} {rf:?}");
    ([left, right], [lf, rf])
}

/// The pick of `faces` on `plate`, its outer face the one facing +y.
fn pick<'a>(plate: &'a Body, faces: &'a [usize]) -> GroovePick<'a> {
    GroovePick { part: plate, faces, outer: facing(plate, UP)[0] }
}

#[test]
fn a_y_groove_gives_each_parts_chain_from_the_toe() {
    let (parts, faces) = y_groove();
    let before: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    for ((plate, f), part) in parts.iter().zip(&faces).zip([JointPart::Left, JointPart::Right]) {
        let got = chain(&pick(plate, f), part).unwrap();
        // the bevel first (it meets the outer face), then the root face
        assert_eq!(&got.faces, f);
        // the toe: one edge, on both the bevel and the outer face
        let outer = facing(plate, UP)[0];
        assert_eq!(got.toe.len(), 1, "{got:?}");
        for face in [f[0], outer] {
            assert!(plate.rim_edges(&[face]).unwrap().contains(&got.toe[0]));
        }
    }
    // the parts are only read
    let after: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(after, before);
}

/// W203: a plain plate is told to hold a point without a cut; a point out of it, and any point of a
/// plate with a step in it (not convex: the kernel's cut is asked), are not told so.
#[test]
fn a_plain_plate_holds_a_point_told_without_a_cut_w203convex() {
    let plain = plate(&[(0.0, -8.0), (40.0, -8.0), (40.0, 0.0), (0.0, 0.0)]);
    let stepped = plate(&[(0.0, -8.0), (40.0, -8.0), (40.0, -4.0), (20.0, -4.0), (20.0, 0.0), (0.0, 0.0)]);
    let inside = [[1.0, -0.1, 1.0], [39.0, -7.9, 119.0]];
    assert!(in_convex(&plain, &inside, zone()).unwrap());
    assert!(!in_convex(&plain, &[inside[0], [41.0, -1.0, 1.0]], zone()).unwrap());
    assert!(!in_convex(&stepped, &inside[..1], zone()).unwrap());
}

#[test]
fn the_order_of_the_picks_changes_nothing() {
    let (parts, faces) = y_groove();
    for (plate, f) in parts.iter().zip(&faces) {
        let reversed: Vec<usize> = f.iter().rev().copied().collect();
        let twice = [f.as_slice(), f.as_slice()].concat();
        let want = chain(&pick(plate, f), JointPart::Left).unwrap();
        assert_eq!(chain(&pick(plate, &reversed), JointPart::Left).unwrap(), want);
        assert_eq!(chain(&pick(plate, &twice), JointPart::Left).unwrap(), want);
    }
}

#[test]
fn an_i_groove_is_a_chain_of_its_square_wall() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-1.0, 0.0)]);
    let wall = facing(&left, [1.0, 0.0, 0.0]);
    let got = chain(&pick(&left, &wall), JointPart::Left).unwrap();
    assert_eq!(got.faces, wall);
    assert_eq!(got.toe.len(), 1);
}

#[test]
fn picks_that_are_not_one_chain_from_the_toe_are_refused() {
    let (parts, faces) = y_groove();
    let [left, right] = &parts;
    let refused = |plate: &Body, f: &[usize], part: JointPart| chain(&pick(plate, f), part).unwrap_err();
    // the root face alone: it does not meet the outer face
    let outer = facing(left, UP)[0];
    assert_eq!(refused(left, &[faces[0][1]], JointPart::Left), GrooveRefusal::ArrowFaceNotAtToe { part: JointPart::Left, face: outer });
    // the bevel and the bottom face, which share no edge
    let bottom = facing(left, [0.0, -1.0, 0.0])[0];
    assert_eq!(refused(left, &[faces[0][0], bottom], JointPart::Left), GrooveRefusal::PicksNotOneChain { part: JointPart::Left, face: bottom });
    // the bevel, the root face, the bottom and the end cap at z = 0: the cap meets all three
    let cap = facing(left, [0.0, 0.0, -1.0])[0];
    let got = refused(left, &[faces[0][0], faces[0][1], bottom, cap], JointPart::Left);
    assert!(matches!(got, GrooveRefusal::PicksNotOneChain { part: JointPart::Left, .. }), "{got:?}");
    // the outer face among the groove faces: a T joint
    let up = facing(right, UP)[0];
    assert_eq!(refused(right, &[faces[1][0], up], JointPart::Right), GrooveRefusal::TJoint { part: JointPart::Right });
    // nothing picked, or a face the part does not have
    assert!(matches!(refused(left, &[], JointPart::Left), GrooveRefusal::Invalid(_)));
    assert!(matches!(refused(left, &[999], JointPart::Left), GrooveRefusal::Invalid(_)));
}

// ---- the joint's frame ----

/// The joint's frame, the outer faces the ones facing +y.
fn joint(parts: &[Body; 2], faces: [&[usize]; 2]) -> Result<Plane> {
    joint_frame([&pick(&parts[0], faces[0]), &pick(&parts[1], faces[1])])
}

/// The farthest any point of a test's parts lies from its frame's origin, rounded up to 300 mm:
/// the L-shaped plate's far corner (200, -8, 240) is 269.9 mm from its toe's middle (-1, 0, 60);
/// the 40 by 120 plates' corners are about 75 mm from theirs.
const REACH: f64 = 300.0;

/// How far each of a frame's unit axes may be off what the test expects, as a vector length: half
/// the zone tolerance over `√3 REACH`. A point `o + a x + b y + c n` with `|(a, b, c)| <= L` moves
/// with the axes by at most `L sqrt(|Δx|² + |Δy|² + |Δn|²) <= √3 L axes()`, `zone / 2` for
/// `L <= REACH`, and with the origin by at most [`points`], the other half: so every point within
/// [`REACH`] of the origin is within the zone tolerance ([`zone`], the kernel's
/// own bound for two points being the same), whatever the axes' errors (brett19 on #22033).
fn axes() -> f64 {
    zone() / (2.0 * 3.0_f64.sqrt() * REACH)
}

/// How far the frame's origin may be off, as a vector length: half the zone tolerance (the other
/// half is the axes', [`axes`]).
fn points() -> f64 {
    zone() / 2.0
}

/// Whether `a` is within `tol` of `b`, as a vector length.
fn within(a: Vec3, b: [f64; 3], tol: f64) -> bool {
    let d = [a.x - b[0], a.y - b[1], a.z - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= tol
}

/// Whether the unit axis `a` is within [`axes`] of `b`.
fn near(a: Vec3, b: [f64; 3]) -> bool {
    within(a, b, axes())
}

/// The plane's normal, x × y: the joint's direction.
fn normal(p: &Plane) -> [f64; 3] {
    let (x, y) = (p.x, p.y);
    [x.y * y.z - x.z * y.y, x.z * y.x - x.x * y.z, x.x * y.y - x.y * y.x]
}

#[test]
fn a_y_groove_runs_along_z_its_frame_towards_the_toe() {
    let (parts, faces) = y_groove();
    let frame = joint(&parts, [&faces[0], &faces[1]]).unwrap();
    // x out of the left part towards its toe, y its outer face's normal, so the joint runs +z
    assert!(near(frame.x, [1.0, 0.0, 0.0]) && near(frame.y, [0.0, 1.0, 0.0]), "{frame:?}");
    assert!(near(Vec3::new(normal(&frame)[0], normal(&frame)[1], normal(&frame)[2]), [0.0, 0.0, 1.0]));
    // the origin: the middle of the left toe line
    let top = 0.5 + 7.0 * 30.0_f64.to_radians().det_tan();
    assert!(within(frame.origin, [-top, 0.0, 60.0], points()), "{:?}", frame.origin);
    // the same frame again, and the parts only read
    let before: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(joint(&parts, [&faces[0], &faces[1]]).unwrap(), frame);
    let after: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(after, before);
}

#[test]
fn the_order_of_the_picks_changes_nothing_and_swapped_parts_mirror_the_frame() {
    let (parts, faces) = y_groove();
    let frame = joint(&parts, [&faces[0], &faces[1]]).unwrap();
    let reversed: [Vec<usize>; 2] = [faces[0].iter().rev().copied().collect(), faces[1].iter().rev().copied().collect()];
    assert_eq!(joint(&parts, [&reversed[0], &reversed[1]]).unwrap(), frame);
    let [l, r] = parts;
    let swapped = joint(&[r, l], [&faces[1], &faces[0]]).unwrap();
    let (x, n) = (frame.x, normal(&frame));
    assert!(near(swapped.x, [-x.x, -x.y, -x.z]), "{swapped:?}");
    assert!(near(swapped.y, [frame.y.x, frame.y.y, frame.y.z]), "{swapped:?}");
    let m = normal(&swapped);
    assert!(near(Vec3::new(m[0], m[1], m[2]), [-n[0], -n[1], -n[2]]), "{swapped:?}");
}

#[test]
fn an_i_groove_takes_its_direction_from_a_wall_and_its_outer_face() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-1.0, 0.0)]);
    let right = plate(&[(1.0, 0.0), (1.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    let frame = joint(&[left, right], [&lf, &rf]).unwrap();
    let n = normal(&frame);
    assert!(near(Vec3::new(n[0], n[1], n[2]), [0.0, 0.0, 1.0]), "{frame:?}");
}

/// T203: an I groove whose left plate is swept along a direction 0.01 rad off the right one's. No
/// direction runs both walls straight, so one wall is set aside as drifting (1.2 mm over the 120):
/// the right one, and the joint runs along the left plate.
#[test]
fn a_plate_a_little_off_straight_along_the_joint_has_the_other_wall_read_as_drifting() {
    let (c, s) = (0.01_f64.det_cos(), 0.01_f64.det_sin());
    let tilted = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(c, 0.0, s), y: Vec3::new(0.0, 1.0, 0.0) };
    let left = swept(&tilted, &[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-1.0, 0.0)]);
    let right = plate(&[(1.0, 0.0), (1.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [c, 0.0, s]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1));
    let frame = joint(&[left, right], [&lf, &rf]).unwrap();
    // along the left plate's sweep, x × y of `tilted`: (-s, 0, c), either way
    let n = normal(&frame);
    let along = |sign: f64| (n[0] + sign * s).abs() < 1e-6 && n[1].abs() < 1e-6 && (n[2] - sign * c).abs() < 1e-6;
    assert!(along(1.0) || along(-1.0), "{frame:?}");
}

#[test]
fn a_right_outer_face_off_the_arrow_side_is_refused() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-1.0, 0.0)]);
    let right = plate(&[(1.0, 0.0), (1.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    // the right plate's bottom as its outer face: it meets the wall, but faces away from the
    // left plate's top
    let down = [0.0, -1.0, 0.0];
    let got = frame_of([pick(&left, &lf), pick_up(&right, &rf, down)]).unwrap_err();
    assert_eq!(got, GrooveRefusal::OuterFaceWrongSide { part: JointPart::Right, face: facing(&right, down)[0] });
    let got = groove_weld([&pick(&left, &lf), &pick_up(&right, &rf, down)], &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::OuterFaceWrongSide { part: JointPart::Right, face: facing(&right, down)[0] });
}

/// brett19's point 3 on #22033 review 5, at a corner: a right outer face square to the left one is
/// read as a corner joint's whatever the rounding, on the world axes and off them (the plane of
/// [`a_joint_off_the_world_axes_takes_its_plane_and_mirrors_within_the_allowance`]): the frame is
/// the left plate's, and the weld fills the groove (brett19's point 8 on #22504). A lying plate 8
/// thick, its square end at x = 0, on an upright plate 8 thick whose top is beveled 45° from its
/// outer face x = 8 down to the lying plate's corner: the triangle (0, 0), (8, 0), (0, -8), 32 mm²
/// over 120.
#[test]
fn a_right_outer_face_square_to_the_left_one_is_read_as_a_corner_on_and_off_the_world_axes() {
    let r5 = 5.0_f64.sqrt();
    let off = Plane { origin: Vec3::new(3.0, -2.0, 7.0), x: Vec3::new(2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0), y: Vec3::new(-1.0 / r5, 2.0 / r5, 0.0) };
    let h = 0.5_f64.sqrt();
    for plane in [Plane::XY, off] {
        let (ex, ey) = (plane.x, plane.y);
        let world = |a: f64, b: f64| [a * ex.x + b * ey.x, a * ex.y + b * ey.y, a * ex.z + b * ey.z];
        let left = swept(&plane, &[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (0.0, 0.0)]);
        let right = swept(&plane, &[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, -8.0)]);
        let (lf, rf) = (facing(&left, world(1.0, 0.0)), facing(&right, world(-h, h)));
        assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
        let picks = [pick_up(&left, &lf, world(0.0, 1.0)), pick_up(&right, &rf, world(1.0, 0.0))];
        let frame = joint_frame([&picks[0], &picks[1]]).unwrap();
        let (x, y) = (world(1.0, 0.0), world(0.0, 1.0));
        assert!(near(frame.x, x) && near(frame.y, y), "{frame:?}");
        let volume = groove_weld([&picks[0], &picks[1]], &flat()).unwrap().body.volume_at(1e-9).unwrap();
        assert!((volume - 32.0 * 120.0).abs() <= 1e-6 * volume, "{volume}");
    }
}

/// brett19's point A on #22033 review 6: a right plate turned up from the left one about its toe, so
/// the plates meet at 180° less the turn and its outer face faces back over the groove, on the
/// world axes and off them. At 40° it is a butt joint; at 45° (two equal components, decided by
/// the margin, not the rounding) and at 50° it is refused as a face off the arrow side.
#[test]
fn a_right_outer_face_turned_back_45_degrees_or_more_is_refused_on_and_off_the_world_axes() {
    let r5 = 5.0_f64.sqrt();
    let off = Plane { origin: Vec3::new(3.0, -2.0, 7.0), x: Vec3::new(2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0), y: Vec3::new(-1.0 / r5, 2.0 / r5, 0.0) };
    for plane in [Plane::XY, off] {
        let (ex, ey) = (plane.x, plane.y);
        let world = |a: f64, b: f64| [a * ex.x + b * ey.x, a * ex.y + b * ey.y, a * ex.z + b * ey.z];
        let left = swept(&plane, &[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-1.0, 0.0)]);
        let lf = facing(&left, world(1.0, 0.0));
        for degrees in [40.0, 45.0, 50.0_f64] {
            let (s, c) = degrees.to_radians().det_sin_cos();
            // the 6 mm plate's toe at (1, 0), its top running 40 along (c, s)
            let bottom = (1.0 + 6.0 * s, -6.0 * c);
            let right = swept(&plane, &[(1.0, 0.0), bottom, (bottom.0 + 40.0 * c, bottom.1 + 40.0 * s), (1.0 + 40.0 * c, 40.0 * s)]);
            let (rf, up) = (facing(&right, world(-c, -s)), world(-s, c));
            assert_eq!((lf.len(), rf.len(), facing(&right, up).len()), (1, 1, 1), "{degrees}: {rf:?}");
            let got = frame_of([pick_up(&left, &lf, world(0.0, 1.0)), pick_up(&right, &rf, up)]);
            if degrees < 45.0 {
                assert!(got.is_ok(), "{degrees}: {got:?}");
                continue;
            }
            let got = got.unwrap_err();
            assert_eq!(got, GrooveRefusal::OuterFaceWrongSide { part: JointPart::Right, face: facing(&right, up)[0] }, "{degrees}");
            assert!(got.to_string().contains("turned back over the groove"), "{got}");
        }
    }
}

/// The pick of `faces` on `plate`, its outer face the one facing `up`.
fn pick_up<'a>(plate: &'a Body, faces: &'a [usize], up: [f64; 3]) -> GroovePick<'a> {
    GroovePick { part: plate, faces, outer: facing(plate, up)[0] }
}

/// The joint's frame of two picks.
fn frame_of(picks: [GroovePick<'_>; 2]) -> Result<Plane> {
    joint_frame([&picks[0], &picks[1]])
}

/// brett19's probe on #22033: the left plate's top runs past its toe (x = -1, z 0..120) on a tab
/// out to x = 200 (z 120..240), so the top face's centroid lies at x about 66, beyond the toe. The
/// frame is still signed from the toe: x out of the left part, +x, and the joint runs +z.
#[test]
fn an_outer_face_that_is_not_convex_still_signs_the_frame_from_its_toe() {
    let above = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let left = swept_by(&above, &[(-40.0, 0.0), (-1.0, 0.0), (-1.0, 120.0), (200.0, 120.0), (200.0, 240.0), (-40.0, 240.0)], 8.0);
    let right = swept_by(&above, &[(1.0, 0.0), (40.0, 0.0), (40.0, 110.0), (1.0, 110.0)], 8.0);
    let lf: Vec<usize> = facing(&left, [1.0, 0.0, 0.0])
        .into_iter()
        .filter(|&f| {
            left.face_square_level(f, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)).unwrap().is_some_and(|l| (l.level + 1.0).abs() < 1e-6)
        })
        .collect();
    let rf = facing(&right, [-1.0, 0.0, 0.0]);
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let frame = joint(&[left, right], [&lf, &rf]).unwrap();
    assert!(near(frame.x, [1.0, 0.0, 0.0]) && near(frame.y, [0.0, 1.0, 0.0]), "{frame:?}");
    let n = normal(&frame);
    assert!(near(Vec3::new(n[0], n[1], n[2]), [0.0, 0.0, 1.0]), "{frame:?}");
}

fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
}

fn arc(center: (f64, f64), radius: f64, start: f64, sweep: f64) -> Seg2 {
    Seg2::Arc { center: Vec2::new(center.0, center.1), radius, start, sweep }
}

/// A round groove on 8 mm plates: each plate's wall a quarter circle of radius 8 from its toe on
/// the surface (x = -9 and 9) down to the root (x = -1 and 1). The only planes among the picked
/// faces are the two outer faces, which are parallel, so the walls' axis gives the direction.
fn round_groove() -> ([Body; 2], [Vec<usize>; 2]) {
    round_groove_of(arc((-1.0, 0.0), 8.0, -FRAC_PI_2, -FRAC_PI_2), arc((1.0, 0.0), 8.0, 0.0, -FRAC_PI_2))
}

/// [`round_groove`] with its walls `left_wall` (from (-1, -8) to (-9, 0)) and `right_wall` (from
/// (9, 0) to (1, -8)).
fn round_groove_of(left_wall: Seg2, right_wall: Seg2) -> ([Body; 2], [Vec<usize>; 2]) {
    let left = swept_loop(
        &Plane::XY,
        Loop2 { segs: vec![line((-40.0, 0.0), (-40.0, -8.0)), line((-40.0, -8.0), (-1.0, -8.0)), left_wall, line((-9.0, 0.0), (-40.0, 0.0))] },
        120.0,
    );
    let right = swept_loop(
        &Plane::XY,
        Loop2 { segs: vec![line((1.0, -8.0), (40.0, -8.0)), line((40.0, -8.0), (40.0, 0.0)), line((40.0, 0.0), (9.0, 0.0)), right_wall] },
        120.0,
    );
    let wall = |b: &Body| -> Vec<usize> { (0..b.try_record().unwrap().faces.len()).filter(|&f| b.face_plane_normal(f).unwrap().is_none()).collect() };
    let (lf, rf) = (wall(&left), wall(&right));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    ([left, right], [lf, rf])
}

#[test]
fn a_round_groove_runs_along_its_walls_axis() {
    let (parts, faces) = round_groove();
    let frame = joint(&parts, [&faces[0], &faces[1]]).unwrap();
    assert!(near(frame.x, [1.0, 0.0, 0.0]) && near(frame.y, [0.0, 1.0, 0.0]), "{frame:?}");
    let n = normal(&frame);
    assert!(near(Vec3::new(n[0], n[1], n[2]), [0.0, 0.0, 1.0]), "{frame:?}");
    assert!(within(frame.origin, [-9.0, 0.0, 60.0], points()), "{:?}", frame.origin);
}

/// brett19 on #22033 (reviews 4 and 5): the round groove of [`round_groove`] with its quarter
/// circles drawn as cubic Béziers (control points 0.5523 r along the tangents), so its walls are
/// extrusions of a free-form curve, not cylinders, whatever the kernel's fixes: the only planes are
/// the parallel outer faces and no face gives an axis, so the joint has no direction.
#[test]
fn a_round_groove_whose_walls_are_no_cylinders_has_no_direction() {
    let k = 0.5523 * 8.0;
    let cubic = |p: [(f64, f64); 4]| Seg2::Cubic {
        p0: Vec2::new(p[0].0, p[0].1),
        p1: Vec2::new(p[1].0, p[1].1),
        p2: Vec2::new(p[2].0, p[2].1),
        p3: Vec2::new(p[3].0, p[3].1),
    };
    let (parts, faces) = round_groove_of(
        cubic([(-1.0, -8.0), (-1.0 - k, -8.0), (-9.0, -k), (-9.0, 0.0)]),
        cubic([(9.0, 0.0), (9.0, -k), (1.0 + k, -8.0), (1.0, -8.0)]),
    );
    assert_eq!(joint(&parts, [&faces[0], &faces[1]]).unwrap_err(), GrooveRefusal::DirectionUndetermined);
}

/// brett19 on #22033: faces past the ops search's budget (#22066's sixty 10 mm plates, their tops
/// spread round y, each tilted off square to y by 0.9 of what the zone allows) give no proved
/// direction, and the joint is refused as undecided, not as a face that is not straight.
#[test]
fn faces_past_the_direction_search_s_budget_are_undecided() {
    let zone = zone();
    let alpha = 0.9 * zone / (2.0 * 10.0 * 2.0_f64.sqrt());
    let plates: Vec<(Body, usize)> = (0..60)
        .map(|k| {
            let (sin, cos) = (TAU * f64::from(k) / 60.0).det_sin_cos();
            let l = (1.0 + alpha * alpha).sqrt();
            let n = [cos / l, alpha / l, sin / l];
            let x = [-sin, 0.0, cos];
            let y = [n[1] * x[2] - n[2] * x[1], n[2] * x[0] - n[0] * x[2], n[0] * x[1] - n[1] * x[0]];
            let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(x[0], x[1], x[2]), y: Vec3::new(y[0], y[1], y[2]) };
            let plate = swept_by(&plane, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], 1.0);
            let top = facing(&plate, n);
            assert_eq!(top.len(), 1, "{k}: {top:?}");
            (plate, top[0])
        })
        .collect();
    let picks: Vec<GroovePick<'_>> = plates.iter().map(|(p, f)| GroovePick { part: p, faces: &[], outer: *f }).collect();
    let faces: Vec<(JointPart, &GroovePick<'_>, usize)> = picks.iter().map(|p| (JointPart::Left, p, p.outer)).collect();
    assert_eq!(direction(&faces).unwrap_err(), GrooveRefusal::DirectionUndecided);
}

#[test]
fn an_outer_face_that_is_no_plane_is_refused() {
    let (parts, faces) = round_groove();
    let [left, right] = &parts;
    // the left plate's round wall as its outer face, its top as the groove face
    let top = facing(left, UP);
    let picks = [GroovePick { part: left, faces: &top, outer: faces[0][0] }, pick(right, &faces[1])];
    assert_eq!(frame_of(picks).unwrap_err(), GrooveRefusal::OuterFaceNotPlane { part: JointPart::Left, face: faces[0][0] });
}

/// The Y groove of [`y_groove`] laid in a plane off the world axes (x along (2, 1, 2) / 3, y along
/// (-1, 2, 0) / sqrt 5, through (3, -2, 7)): the frame is that plane's, and swapping the parts
/// mirrors x and the normal, within [`axes`].
#[test]
fn a_joint_off_the_world_axes_takes_its_plane_and_mirrors_within_the_allowance() {
    let r5 = 5.0_f64.sqrt();
    let (ex, ey) = ([2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0], [-1.0 / r5, 2.0 / r5, 0.0]);
    let plane = Plane { origin: Vec3::new(3.0, -2.0, 7.0), x: Vec3::new(ex[0], ex[1], ex[2]), y: Vec3::new(ey[0], ey[1], ey[2]) };
    let world = |a: f64, b: f64| -> [f64; 3] {
        let l = a.det_hypot(b);
        [(a * ex[0] + b * ey[0]) / l, (a * ex[1] + b * ey[1]) / l, (a * ex[2] + b * ey[2]) / l]
    };
    let t = 30.0_f64.to_radians().det_tan();
    let top = 0.5 + 7.0 * t;
    let left = swept(&plane, &[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, -7.0), (-top, 0.0)]);
    let right = swept(&plane, &[(top, 0.0), (0.5, -7.0), (0.5, -8.0), (40.0, -8.0), (40.0, 0.0)]);
    let lf = [facing(&left, world(1.0, t)), facing(&left, world(1.0, 0.0))].concat();
    let rf = [facing(&right, world(-1.0, t)), facing(&right, world(-1.0, 0.0))].concat();
    assert_eq!((lf.len(), rf.len()), (2, 2), "{lf:?} {rf:?}");
    let ez = [ex[1] * ey[2] - ex[2] * ey[1], ex[2] * ey[0] - ex[0] * ey[2], ex[0] * ey[1] - ex[1] * ey[0]];
    let frame = frame_of([pick_up(&left, &lf, ey), pick_up(&right, &rf, ey)]).unwrap();
    assert!(near(frame.x, ex) && near(frame.y, ey), "{frame:?}");
    let n = normal(&frame);
    assert!(near(Vec3::new(n[0], n[1], n[2]), ez), "{frame:?}");
    let swapped = frame_of([pick_up(&right, &rf, ey), pick_up(&left, &lf, ey)]).unwrap();
    assert!(near(swapped.x, ex.map(|v| -v)) && near(swapped.y, ey), "{swapped:?}");
    let m = normal(&swapped);
    assert!(near(Vec3::new(m[0], m[1], m[2]), ez.map(|v| -v)), "{swapped:?}");
}

// ---- the weld ----

/// A body's box (the kernel's, SMLib's tight box, so a test allows it 1e-6 mm), its low and high
/// corners.
fn bounds(b: &Body) -> ([f64; 3], [f64; 3]) {
    let bb = b.exact_bounds().unwrap();
    ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z])
}

fn flat() -> FillOptions {
    FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }
}

fn weld(parts: &[Body; 2], faces: &[Vec<usize>; 2], options: &FillOptions) -> Result<GrooveWeld> {
    groove_weld([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], options)
}

#[test]
fn a_y_groove_is_filled_flat_along_the_whole_joint() {
    let (parts, faces) = y_groove();
    let before: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    let got = weld(&parts, &faces, &flat()).unwrap();
    // the groove's section: the V from the surface down to the root face, 1 wide, then the gap
    // between the root faces, 1 deep: (1 + (1 + 14 tan 30°)) / 2 · 7 + 1
    let area = 8.0 + 49.0 * 30.0_f64.to_radians().det_tan();
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{volume} != {}", 120.0 * area);
    assert!((got.fill.channel_depth - 8.0).abs() < 1e-9, "{:?}", got.fill);
    let (lo, hi) = bounds(&got.body);
    assert!(lo[2].abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    assert!(lo[1] > -8.0 - 1e-6 && hi[1] < 1e-6, "{lo:?} {hi:?}");
    // the parts are only read
    let after: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
    assert_eq!(after, before);
}

/// "Weld Bead Geometry" p35 (not a standard): a V groove 6 deep, a 2 root opening, each wall 30°
/// from the depth: A = g h + h² tan β = 32.785 mm², filled flat over 120, the root opening kept at
/// its real width (p15).
#[test]
fn a_v_groove_s_fill_is_g_h_plus_h_squared_tan_beta() {
    let t = 30.0_f64.to_radians().det_tan();
    let top = 1.0 + 6.0 * t;
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-1.0, -6.0), (-top, 0.0)]);
    let right = plate(&[(top, 0.0), (1.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, unit(1.0, t)), facing(&right, unit(-1.0, t)));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let got = weld(&[left, right], &[lf, rf], &flat()).unwrap();
    let area = 2.0 * 6.0 + 36.0 * t;
    assert!((area - 32.785).abs() < 1e-3, "{area}");
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - 120.0 * area).abs() <= 1e-6 * volume, "{volume} != {}", 120.0 * area);
    let (lo, hi) = bounds(&got.body);
    assert!((lo[0] + top).abs() < 1e-6 && (hi[0] - top).abs() < 1e-6, "the mouth 8.928 wide: {lo:?} {hi:?}");
}

#[test]
fn a_fill_the_groove_cannot_take_is_refused_with_the_size_that_builds() {
    let (parts, faces) = y_groove();
    let deep = FillOptions { run_out: None, face: Contour::Concave { depth: 50.0 }, ..flat() };
    let got = weld(&parts, &faces, &deep).unwrap_err();
    let GrooveRefusal::Fill { fit: Some(fit), .. } = got else {
        panic!("not a fill refusal with a fit: {got:?}");
    };
    let fits = FillOptions { run_out: None, face: Contour::Concave { depth: fit }, ..flat() };
    assert!(weld(&parts, &faces, &fits).is_ok());
}

/// The stretches of a [`GrooveRefusal::SectionChanges`], checked against `want` (from, to).
fn stretches_of(got: &GrooveRefusal, want: &[(f64, f64)]) {
    let GrooveRefusal::SectionChanges { stretches } = got else {
        panic!("not a section refusal: {got:?}");
    };
    assert_eq!(stretches.len(), want.len(), "{stretches:?}");
    for (s, &(from, to)) in stretches.iter().zip(want) {
        assert!((s.from - from).abs() < 1e-9 && (s.to - to).abs() < 1e-9, "{stretches:?}");
    }
}

fn weld_over(parts: &[Body; 2], faces: &[Vec<usize>; 2], from: f64, to: f64) -> Result<GrooveWeld> {
    groove_weld_over([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], &flat(), Stretch { from, to }, None, false)
}

#[test]
fn parts_of_different_length_are_refused_with_the_stretch_they_share_which_builds() {
    let (parts, faces) = y_groove_of(100.0);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    stretches_of(&got, &[(0.0, 100.0)]);
    assert!(got.to_string().contains("weld 0.00 to 100.00 mm"), "{got}");
    let area = 8.0 + 49.0 * 30.0_f64.to_radians().det_tan();
    let volume = weld_over(&parts, &faces, 0.0, 100.0).unwrap().body.volume_at(1e-9).unwrap();
    assert!((volume - 100.0 * area).abs() <= 1e-6 * volume, "{volume} != {}", 100.0 * area);
}

/// T208: a right plate 100 long beside a left one 120 long is welded up to the right plate's end
/// with a note naming 100 of 120 mm, in either order of the picks; plates of one length get no
/// note, and a gap that steps along the joint (no part ends there) is still refused, with both
/// walls of its stepped plate picked or one of them only.
#[test]
fn a_groove_weld_past_a_part_s_end_stops_there_with_a_note() {
    let (parts, faces) = y_groove_of(100.0);
    let area = 8.0 + 49.0 * 30.0_f64.to_radians().det_tan();
    let (l, r) = (pick(&parts[0], &faces[0]), pick(&parts[1], &faces[1]));
    for picks in [[&l, &r], [&r, &l]] {
        let got = groove_weld_to_part_end(picks, &flat()).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - 100.0 * area).abs() <= 1e-6 * volume, "{volume} != {}", 100.0 * area);
        let (lo, hi) = bounds(&got.body);
        assert!(lo[2].abs() < 1e-6 && (hi[2] - 100.0).abs() < 1e-6, "{lo:?} {hi:?}");
        let notes = got.notes();
        assert!(matches!(notes.as_slice(), [n] if n.text.contains("100.00 mm of the joint's 120.00 mm") && !n.warning), "{notes:?}");
    }
    let (parts, faces) = y_groove();
    let got = groove_weld_to_part_end([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], &flat()).unwrap();
    assert!(!got.notes().iter().any(|n| n.text.contains("ends before")), "{:?}", got.notes());
    let (parts, faces) = stepped_gap();
    let got = groove_weld_to_part_end([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], &flat()).unwrap_err();
    stretches_of(&got, &[(0.0, 60.0), (60.0, 120.0)]);
    // one of the left plate's two walls picked: its one stretch is where the picks run alongside,
    // but the plate goes on past it, so it is no part's end (CodeRabbit on #27997)
    for wall in &faces[0] {
        let one = [*wall];
        let got = groove_weld_to_part_end([&pick(&parts[0], &one), &pick(&parts[1], &faces[1])], &flat());
        let Err(GrooveRefusal::SectionChanges { stretches }) = &got else { panic!("face {wall} alone: {:?}", got.map(|w| w.notes())) };
        assert!(matches!(stretches.as_slice(), [s] if (s.to - s.from - 60.0).abs() < 1e-6), "{stretches:?}");
    }
}

/// A part whose kernel does not give where a vertex lies has no known end: only the other part's
/// reach is read.
#[test]
fn a_part_with_an_unread_vertex_has_no_known_end() {
    use solidcraft_kernel::api::{BackendError, BackendId, Exported, HeldBody, HeldTopology};
    #[derive(Debug)]
    struct Unread(HeldTopology);
    impl HeldBody for Unread {
        fn backend(&self) -> BackendId {
            BackendId("unread")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Err(BackendError::Invalid("no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, BackendError>> {
            Some(Ok(self.0.clone()))
        }
        // Every vertex but the first the kernel names.
        fn vertex_point(&self, vertex: u64) -> Option<std::result::Result<[f64; 3], BackendError>> {
            (vertex > 0).then_some(Ok([0.0, 0.0, 100.0]))
        }
    }
    let (parts, faces) = y_groove_of(100.0);
    let (l, r) = (pick(&parts[0], &faces[0]), pick(&parts[1], &faces[1]));
    let joint = cut([&l, &r], [JointPart::Left, JointPart::Right], false, 1e-3).unwrap();
    assert_eq!(joint.reach([&l, &r]).len(), 2);
    let unread = Body::held(std::sync::Arc::new(Unread(solidcraft_kernel::api::topology::of_record(parts[1].record()))));
    assert_eq!(unread.topology().vertex_count(), parts[1].topology().vertex_count());
    let r = GroovePick { part: &unread, ..r };
    assert_eq!(joint.reach([&l, &r]).len(), 1);
}

/// An I groove whose left plate's wall steps back 1 at z = 60 (a gap of 1, then 2) on 8 mm
/// plates, swept down from y = 0: the plates, and each one's wall faces (the left one's two).
fn stepped_gap() -> ([Body; 2], [Vec<usize>; 2]) {
    let above = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let left = swept_by(&above, &[(-40.0, 0.0), (-0.5, 0.0), (-0.5, 60.0), (-1.5, 60.0), (-1.5, 120.0), (-40.0, 120.0)], 8.0);
    let right = swept_by(&above, &[(0.5, 0.0), (40.0, 0.0), (40.0, 120.0), (0.5, 120.0)], 8.0);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (2, 1), "{lf:?} {rf:?}");
    ([left, right], [lf, rf])
}

#[test]
fn a_gap_that_steps_along_the_joint_is_refused_with_its_two_stretches_each_of_which_builds() {
    let (parts, faces) = stepped_gap();
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    stretches_of(&got, &[(0.0, 60.0), (60.0, 120.0)]);
    assert!(got.to_string().contains("weld 0.00 to 60.00 mm, 60.00 to 120.00 mm"), "{got}");
    // each stretch filled flat: the gap times the plates' 8 times its 60
    for (from, to, gap) in [(0.0, 60.0, 1.0), (60.0, 120.0, 2.0)] {
        let built = weld_over(&parts, &faces, from, to).unwrap();
        let volume = built.body.volume_at(1e-9).unwrap();
        assert!((volume - gap * 8.0 * 60.0).abs() <= 1e-6 * volume, "{from}: {volume}");
        let (lo, hi) = bounds(&built.body);
        assert!((lo[2] - from).abs() < 1e-6 && (hi[2] - to).abs() < 1e-6, "{lo:?} {hi:?}");
    }
    // a part of one stretch builds; a span across the step does not
    assert!(weld_over(&parts, &faces, 10.0, 50.0).is_ok());
    stretches_of(&weld_over(&parts, &faces, 50.0, 70.0).unwrap_err(), &[(0.0, 60.0), (60.0, 120.0)]);
}

/// brett19's point 1 on #22033 review 5: plate ends not square to the joint. An I groove (gap 1 on
/// 8 mm plates) whose right plate is swept along x from a parallelogram, so both its ends lean:
/// its top runs z 0 to 120, its bottom z 8 tan 30° to 120 - 8 tan 30°. Its wall's ends read no line
/// across the joint and its span is where its whole section is present, so the joint is refused
/// with that stretch (not with none), and the stretch builds: the gap times 8 times its length.
#[test]
fn plate_ends_not_square_to_the_joint_give_the_stretch_where_the_groove_is_whole() {
    let lean = 8.0 * 30.0_f64.to_radians().det_tan();
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)]);
    let along_x = Plane { origin: Vec3::new(0.5, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let right = swept_by(&along_x, &[(-8.0, lean), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0 - lean)], 39.5);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (parts, faces) = ([left, right], [lf, rf]);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    stretches_of(&got, &[(lean, 120.0 - lean)]);
    let built = weld_over(&parts, &faces, lean, 120.0 - lean).unwrap();
    let volume = built.body.volume_at(1e-9).unwrap();
    let want = 8.0 * (120.0 - 2.0 * lean);
    assert!((volume - want).abs() <= 1e-6 * volume, "{volume} != {want}");
}

/// brett19's point B on #22033 review 6: the plate of
/// [`plate_ends_not_square_to_the_joint_give_the_stretch_where_the_groove_is_whole`] with only its
/// near end leaning: its top runs z 0 to 120, its bottom z 8 tan 30° to 120. Its wall's square end
/// is the one line read across the joint ([`planar_edges`]), so its section comes from that end, not
/// from the line between its runs; the joint is refused with the stretch where the wall is whole,
/// which builds.
#[test]
fn a_plate_with_one_end_square_reads_its_section_from_that_end() {
    let lean = 8.0 * 30.0_f64.to_radians().det_tan();
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)]);
    let along_x = Plane { origin: Vec3::new(0.5, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let right = swept_by(&along_x, &[(-8.0, lean), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0)], 39.5);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (parts, faces) = ([left, right], [lf, rf]);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    stretches_of(&got, &[(lean, 120.0)]);
    // the saved weld does not stop at the leaning end either: the plate reaches past where its
    // wall is whole (T208 covers square ends only)
    let saved = groove_weld_to_part_end([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], &flat()).unwrap_err();
    stretches_of(&saved, &[(lean, 120.0)]);
    let built = weld_over(&parts, &faces, lean, 120.0).unwrap();
    let volume = built.body.volume_at(1e-9).unwrap();
    let want = 8.0 * (120.0 - lean);
    assert!((volume - want).abs() <= 1e-6 * volume, "{volume} != {want}");
}

/// W25 (second reader, 24 Dec): plates 120 long, 20 thick at first and 10 further on, the top stepping down at z 60 or
/// sloping down over z 50 to 70, or both faces so. The wall's long edges never run side by side all along: refused as
/// before, not welded up to the step with no word.
#[test]
fn a_seam_between_plates_that_step_in_thickness_is_refused_not_half_welded_w025thick() {
    let step = [(0.0, 0.0), (0.0, 60.0), (-10.0, 60.0), (-10.0, 120.0), (-20.0, 120.0), (-20.0, 0.0)];
    let slope = [(0.0, 0.0), (0.0, 50.0), (-10.0, 70.0), (-10.0, 120.0), (-20.0, 120.0), (-20.0, 0.0)];
    let both = [(0.0, 0.0), (0.0, 50.0), (-5.0, 70.0), (-5.0, 120.0), (-15.0, 120.0), (-15.0, 70.0), (-20.0, 50.0), (-20.0, 0.0)];
    for (what, corners) in [("step", &step[..]), ("slope", &slope[..]), ("both faces", &both[..])] {
        let from = |x: f64| Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let plates = [swept_by(&from(-41.0), corners, 40.0), swept_by(&from(1.0), corners, 40.0)];
        let walls = [facing(&plates[0], [1.0, 0.0, 0.0]), facing(&plates[1], [-1.0, 0.0, 0.0])];
        let got = weld(&plates, &walls, &flat()).map(|got| got.body.volume_at(1e-9)).unwrap_err();
        assert!(matches!(got, GrooveRefusal::GrooveFaceNeverWhole { .. }), "{what}: {got:?}");
    }
}

/// W25 (second reader, 24 Dec): both faces step in at z 50, 5 each, with a rounding of 3 at the foot of each step. The
/// thin part's two long edges both begin at an arc, at z 53, but the arcs' centres are 16 apart: no bend. It was
/// welded from there on, 2 × 10 × 67 = 1340 mm³, with no word; refused, as with sharp steps.
#[test]
fn a_seam_between_plates_that_step_with_rounded_feet_is_refused_too_w025thick() {
    let segs = [
        line((0.0, 0.0), (0.0, 50.0)),
        line((0.0, 50.0), (-2.0, 50.0)),
        arc((-2.0, 53.0), 3.0, 3.0 * FRAC_PI_2, -FRAC_PI_2),
        line((-5.0, 53.0), (-5.0, 120.0)),
        line((-5.0, 120.0), (-15.0, 120.0)),
        line((-15.0, 120.0), (-15.0, 53.0)),
        arc((-18.0, 53.0), 3.0, 0.0, -FRAC_PI_2),
        line((-18.0, 50.0), (-20.0, 50.0)),
        line((-20.0, 50.0), (-20.0, 0.0)),
        line((-20.0, 0.0), (0.0, 0.0)),
    ];
    let half = |x: f64| {
        let from = Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        swept_loop(&from, Loop2 { segs: segs.to_vec() }, 40.0)
    };
    let plates = [half(-41.0), half(1.0)];
    let walls = [facing(&plates[0], [1.0, 0.0, 0.0]), facing(&plates[1], [-1.0, 0.0, 0.0])];
    let outer = [0, 1].map(|i: usize| {
        let x = if i == 0 { -20.0 } else { 20.0 };
        plates[i].nearest_face(Vec3::new(x, -5.0, 90.0)).unwrap().1
    });
    let picks = [0, 1].map(|i: usize| GroovePick { part: &plates[i], faces: &walls[i], outer: outer[i] });
    let got = groove_weld([&picks[0], &picks[1]], &flat()).map(|got| got.body.volume_at(1e-9)).unwrap_err();
    assert!(matches!(got, GrooveRefusal::GrooveFaceNeverWhole { .. }), "{got:?}");
}

/// brett19's point D on #22033 review 6: a plate swept from a parallelogram whose top runs z 0 to 10
/// and whose bottom runs z 12 to 22. Its wall is a plane straight along z, but its runs never
/// overlap, so it has its whole section nowhere: refused as such, not as a face not straight.
#[test]
fn a_wall_whose_runs_never_overlap_is_refused_as_never_whole() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)]);
    let along_x = Plane { origin: Vec3::new(0.5, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let right = swept_by(&along_x, &[(-8.0, 12.0), (0.0, 0.0), (0.0, 10.0), (-8.0, 22.0)], 39.5);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let got = weld(&[left, right], &[lf, rf.clone()], &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::GrooveFaceNeverWhole { part: JointPart::Right, face: rf[0] });
}

/// brett19's point C on #22033 review 6: the round groove of [`round_groove`] built, so its arc walls
/// go through [`face_read`] and [`wall_of`] and its walls' tangent meeting with the plates' bottoms
/// at (∓1, -8) reads within [`ALLOWANCE`]. Filled flat: the 2 by 8 gap and two quarter circles of
/// radius 8, 16 + 32π, along the 120.
#[test]
fn a_round_groove_is_filled_flat_along_its_arc_walls() {
    let (parts, faces) = round_groove();
    let got = weld(&parts, &faces, &flat()).unwrap();
    let want = 120.0 * (16.0 + 32.0 * std::f64::consts::PI);
    let volume = got.body.volume_at(1e-9).unwrap();
    assert!((volume - want).abs() <= 1e-6 * volume, "{volume} != {want}");
    assert!((got.fill.channel_depth - 8.0).abs() < 1e-9, "{:?}", got.fill);
}

/// brett19's point 5 on #22033 review 5: a pick off the chain (the left plate's bottom with its
/// bevel, which share no edge) leaves no piece of the joint with one section; the refusal names it,
/// not a joint with no stretch.
#[test]
fn a_pick_off_the_chain_is_refused_naming_it() {
    let (parts, faces) = y_groove();
    let bottom = facing(&parts[0], [0.0, -1.0, 0.0])[0];
    let picks = [vec![faces[0][0], bottom], faces[1].clone()];
    let got = weld(&parts, &picks, &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::PicksNotOneChain { part: JointPart::Left, face: bottom });
}

#[test]
fn a_concave_face_below_the_plate_surface_is_a_warning_in_weld_words() {
    let (parts, faces) = y_groove();
    let got = weld(&parts, &faces, &FillOptions { run_out: None, face: Contour::Concave { depth: 0.5 }, ..flat() }).unwrap();
    let notes = got.notes();
    let warning = notes.iter().find(|n| n.warning).unwrap_or_else(|| panic!("no warning: {notes:?}"));
    assert!(warning.text.contains("ISO 6520-1 no. 511") && warning.text.contains("ISO 5817"), "{warning:?}");
    assert!(warning.text.contains("0.50 mm below the left plate's surface"), "{warning:?}");
}

#[test]
fn a_depth_past_the_root_is_full_penetration() {
    let (parts, faces) = y_groove();
    let got = weld(&parts, &faces, &FillOptions { run_out: None, depth: Some(20.0), ..flat() }).unwrap();
    let notes = got.notes();
    assert!(notes.iter().any(|n| !n.warning && n.text.contains("full penetration")), "{notes:?}");
}

#[test]
fn a_fill_refusal_says_what_is_wrong_in_weld_words_and_the_size_that_builds() {
    let (parts, faces) = y_groove();
    let got = weld(&parts, &faces, &FillOptions { run_out: None, face: Contour::Concave { depth: 50.0 }, ..flat() }).unwrap_err();
    let text = got.to_string();
    assert!(text.starts_with("the groove cannot be filled as asked: a concave weld face 50.00 mm deep"), "{text}");
    assert!(text.ends_with("mm builds"), "{text}");
}

/// brett19 on #22033: the Y groove's frame tests cannot show which way the direction was found
/// (the plane pair's is within a few ulps of every other), so the faces `joint_frame` reads are
/// asked directly: the two plane normals furthest from parallel give it.
#[test]
fn a_y_groove_takes_its_direction_from_a_plane_pair() {
    use solidcraft_kernel::{StraightBy, straight_direction};
    let (parts, faces) = y_groove();
    let mut reads: Vec<(&Body, usize)> = Vec::new();
    for (part, f) in parts.iter().zip(&faces) {
        let outer = facing(part, UP)[0];
        reads.extend(f.iter().chain([&outer]).map(|&face| (part, face)));
    }
    let got = straight_direction(&reads).unwrap();
    assert!(matches!(got, Straight::Along { by: StraightBy::Planes(..), .. }), "{got:?}");
}

/// The I groove's left plate (gap 1 with a right wall at x = 0.5, 8 mm plates).
fn i_groove_left() -> Body {
    plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)])
}

/// A right plate swept 39.5 along x from x = 0.5, from the region of `outline` (y, z) less `holes`:
/// its wall is the face at x = 0.5, facing -x.
fn along_x(outline: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Body {
    let plane = Plane { origin: Vec3::new(0.5, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let poly = |c: &[(f64, f64)]| Loop2::polygon(&c.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>());
    let region = Region2 { outer: poly(outline), holes: holes.iter().map(|&h| poly(h)).collect() };
    extrude_planar_regions(&plane, &[region], 0.0, 39.5).unwrap()
}

/// The I groove with `right` as its right plate: the parts and each one's wall.
fn i_groove_with(right: Body) -> ([Body; 2], [Vec<usize>; 2]) {
    let left = i_groove_left();
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    ([left, right], [lf, rf])
}

/// CodeRabbit on #22033: a concave root-side face below the plates' root-side surfaces is root
/// concavity (ISO 6520-1 no. 515), still a warning, but not an incompletely filled groove (511)
/// and not said to fail every quality level.
#[test]
fn a_concave_root_side_face_is_root_concavity_not_an_incompletely_filled_groove() {
    let (parts, faces) = y_groove();
    let through = FillOptions { run_out: None, face: Contour::Flat, second_face: Some(Contour::Concave { depth: 0.3 }), depth: Some(20.0) };
    let notes = weld(&parts, &faces, &through).unwrap().notes();
    let root = notes.iter().find(|n| n.text.contains("root-side weld face dips")).unwrap_or_else(|| panic!("no root-side note: {notes:?}"));
    assert!(root.warning && root.text.contains("root concavity (ISO 6520-1 no. 515)"), "{root:?}");
    assert!(notes.iter().all(|n| !n.text.contains("no. 511") && !n.text.contains("no quality level")), "{notes:?}");
}

/// CodeRabbit on #22033 (major): an I groove whose right plate has a square hole through it along
/// x, 50 to 70 along the joint: its wall has a second loop, so it is not whole all along its span
/// and is refused, not swept across the hole.
#[test]
fn a_wall_with_a_hole_inside_is_refused_as_interrupted() {
    let right = along_x(&[(-8.0, 0.0), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0)], &[&[(-5.0, 50.0), (-5.0, 70.0), (-3.0, 70.0), (-3.0, 50.0)]]);
    let (parts, faces) = i_groove_with(right);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::GrooveFaceInterrupted { part: JointPart::Right, face: faces[1][0] });
}

/// W882: a hole of 4 drilled 20 deep into that wall, its bottom inside the plate, and a square pocket as deep: the
/// weld closes the mouth and is whole, the gap 1 × 8 × 120 = 960 mm³, told once.
#[test]
fn a_wall_with_a_blind_hole_is_welded_over_and_told_w882() {
    use solidcraft_kernel::{BoolOp, boolean};
    let from = Plane { origin: Vec3::new(-1.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let whole = || along_x(&[(-8.0, 0.0), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0)], &[]);
    let drill = solidcraft_kernel::cylinder([-1.0, -4.0, 60.0].into(), [1.0, 0.0, 0.0].into(), 2.0, 21.5).unwrap();
    let square = [(-6.0, 50.0), (-2.0, 50.0), (-2.0, 70.0), (-6.0, 70.0)].map(|(y, z)| Vec2::new(y, z));
    let pocket = extrude_planar_regions(&from, &[Region2 { outer: Loop2::polygon(&square), holes: Vec::new() }], 0.0, 21.5).unwrap();
    for (what, tool) in [("a drilled hole", drill), ("a pocket", pocket)] {
        let right = boolean(&whole(), &tool, BoolOp::Cut).unwrap().unwrap();
        let wall = facing(&right, [-1.0, 0.0, 0.0]);
        // (the hole's bottom looks the same way: the wall is the face at x 0.5)
        let wall: Vec<usize> = wall.into_iter().filter(|&f| right.planar_face(f).is_some_and(|p| p.origin.x < 1.0)).collect();
        let left = i_groove_left();
        let faces = [facing(&left, [1.0, 0.0, 0.0]), wall];
        let got = weld(&[left, right], &faces, &flat()).unwrap_or_else(|e| panic!("{what}: {e}"));
        let volume = got.body.volume_at(1e-9).unwrap();
        assert!((volume - 960.0).abs() < 1e-3, "{what}: {volume}");
        assert_eq!(got.notes().iter().filter(|n| n.text.contains("closes its mouth")).count(), 1, "{what}: {:?}", got.notes());
    }
}

/// W882b: a box section 120 x 8 with walls of 2, closed by its own metal 20 behind its end: its bore (2 to 118) stops 2 from
/// both ends of the end face, no more than twice the wall of 2 over it, so it is no pocket to be welded over.
#[test]
fn a_box_section_closed_behind_its_end_is_not_welded_over_w882b() {
    use solidcraft_kernel::{BoolOp, boolean};
    let from = Plane { origin: Vec3::new(-1.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
    let bore = [(-6.0, 2.0), (-2.0, 2.0), (-2.0, 118.0), (-6.0, 118.0)].map(|(y, z)| Vec2::new(y, z));
    let bore = extrude_planar_regions(&from, &[Region2 { outer: Loop2::polygon(&bore), holes: Vec::new() }], 0.0, 21.5).unwrap();
    let whole = along_x(&[(-8.0, 0.0), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0)], &[]);
    let right = boolean(&whole, &bore, BoolOp::Cut).unwrap().unwrap();
    // (the bore's bottom looks the same way: the end is the face at x 0.5)
    let end: Vec<usize> = facing(&right, [-1.0, 0.0, 0.0]).into_iter().filter(|&f| right.planar_face(f).is_some_and(|p| p.origin.x < 1.0)).collect();
    let left = i_groove_left();
    let faces = [facing(&left, [1.0, 0.0, 0.0]), end];
    let got = weld(&[left, right], &faces, &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::GrooveFaceInterrupted { part: JointPart::Right, face: faces[1][0] });
}

/// The same with a notch 2 deep cut into the right plate's top, 40 to 60 along the joint: one loop,
/// but the wall's toe run has a gap, so it is whole from 0 to 40 and from 60 to 120 only (W882b), whichever end
/// the joint is read from.
#[test]
fn a_wall_with_a_notch_in_its_edge_is_whole_on_both_sides_of_it() {
    let right = along_x(&[(-8.0, 0.0), (0.0, 0.0), (0.0, 40.0), (-2.0, 40.0), (-2.0, 60.0), (0.0, 60.0), (0.0, 120.0), (-8.0, 120.0)], &[]);
    let (parts, faces) = i_groove_with(right);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    let GrooveRefusal::SectionChanges { stretches } = &got else { panic!("{got:?}") };
    let is = |want: [f64; 4]| {
        let ends: Vec<f64> = stretches.iter().flat_map(|s| [s.from, s.to]).collect();
        ends.len() == 4 && ends.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3)
    };
    assert!(is([0.0, 40.0, 60.0, 120.0]) || is([0.0, 60.0, 80.0, 120.0]), "{got:?}");
}

/// W882c: a notch 2 deep in the top of the right plate, z 40 to 60. The round groove, (16 + 32 pi) mm2: a bead on 0 to 40 and on
/// 60 to 120, 100 of it, one arc each. The bevel that drifts 4 over the 120: the same two, each as large as its middle section is
/// long, 40 of it at z 20 and 60 at z 90.
#[test]
fn a_notch_in_a_round_or_a_drifting_wall_leaves_both_its_sides_w882c() {
    let notched = |part: &Body| {
        let from = Plane { origin: Vec3::new(0.0, 0.0, 40.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let corners = [(0.0, -2.0), (50.0, -2.0), (50.0, 1.0), (0.0, 1.0)].map(|(x, y)| Vec2::new(x, y));
        let tool = swept_loop(&from, Loop2::polygon(&corners), 20.0);
        boolean(part, &tool, BoolOp::Cut).unwrap().unwrap()
    };
    let top = |b: &Body| facing(b, UP).into_iter().find(|&f| b.planar_face(f).is_some_and(|p| p.origin.y.abs() < 1e-6)).unwrap();
    let laid = |left: &Body, lf: &[usize], right: &Body, rf: &[usize]| -> Vec<f64> {
        let picks = [GroovePick { part: left, faces: lf, outer: top(left) }, GroovePick { part: right, faces: rf, outer: top(right) }];
        let open = interrupted([&picks[0], &picks[1]]).unwrap().expect("two stretches");
        let bead = |s: &Stretch| groove_weld_over([&picks[0], &picks[1]], &flat(), *s, None, false).unwrap().body.volume_at(1e-9).unwrap();
        open.iter().map(bead).collect()
    };
    let check = |what: &str, mut got: Vec<f64>, want: [f64; 2], share: f64| {
        got.sort_by(f64::total_cmp);
        assert!(got.len() == 2 && got.iter().zip(want).all(|(v, w)| (v - w).abs() <= share * w), "{what}: {got:?}, by hand {want:?}");
    };

    let ([left, right], [lf, _]) = round_groove();
    let right = notched(&right);
    let rf: Vec<usize> = (0..right.face_count()).filter(|&f| right.face_plane_normal(f).unwrap().is_none()).collect();
    let area = 16.0 + 32.0 * std::f64::consts::PI;
    check("a round wall", laid(&left, &lf, &right, &rf), [40.0 * area, 60.0 * area], 1e-6);

    let a = (4.0_f64 / 120.0).det_atan();
    let ([left, _], [lf, _]) = y_groove();
    let right = notched(&drafted_right(a).0);
    let t = 30.0_f64.to_radians().det_tan();
    let close = |n: [f64; 3]| {
        (0..right.face_count())
            .filter(|&f| right.face_plane_normal(f).unwrap().is_some_and(|m| m.value.iter().zip(n).all(|(a, b)| (a - b).abs() < 0.05)))
            .collect::<Vec<_>>()
    };
    let rf = [close(unit(-1.0, t)), close([-1.0, 0.0, 0.0])].concat();
    assert_eq!(rf.len(), 2, "{rf:?}");
    check("a drifting wall", laid(&left, &lf, &right, &rf), [40.0 * drafted_area(a, 20.0), 60.0 * drafted_area(a, 90.0)], 1e-4);
}

/// CodeRabbit on #22033: the right wall's square end at z = 0 is two collinear edges, so its reads
/// disagree; the wall is a plane, so its section is the line between its runs and the whole joint
/// builds: the gap 1 times 8 times 120.
#[test]
fn a_square_end_read_in_two_pieces_still_gives_the_wall_its_section() {
    let right = along_x(&[(-8.0, 0.0), (-4.0, 0.0), (0.0, 0.0), (0.0, 120.0), (-8.0, 120.0)], &[]);
    let (parts, faces) = i_groove_with(right);
    let volume = weld(&parts, &faces, &flat()).unwrap().body.volume_at(1e-9).unwrap();
    assert!((volume - 960.0).abs() <= 1e-6 * volume, "{volume} != 960");
}

/// CodeRabbit on #22033: the parts of different length, welded over their stretch asked half a zone
/// tolerance past each end: the weld is held to the stretch, 0 to 100, not past the plates' faces.
#[test]
fn a_stretch_asked_a_hair_past_its_ends_is_held_to_them() {
    let (parts, faces) = y_groove_of(100.0);
    let z = zone();
    let built = weld_over(&parts, &faces, -z / 2.0, 100.0 + z / 2.0).unwrap();
    let (lo, hi) = bounds(&built.body);
    assert!(lo[2] >= -1e-6 && hi[2] <= 100.0 + 1e-6, "{lo:?} {hi:?}");
}

/// CodeRabbit on #22033 (major): two halves of one circle have the same ends, centre and radius, but
/// are not one section; an arc and itself the other way round are.
#[test]
fn two_halves_of_one_circle_are_not_one_section() {
    let half = |start: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start, sweep: std::f64::consts::PI };
    let (upper, lower) = (half(0.0), half(std::f64::consts::PI));
    assert!(!same(&upper, &lower, 1e-9));
    assert!(same(&upper, &upper, 1e-9) && same(&upper, &reversed(&upper), 1e-9));
}

// ---- no groove modelled ----

/// Two plates 6 thick edge to edge, the right one `gap` off the left, and each one's square end.
fn square_butt(gap: f64) -> ([Body; 2], [Vec<usize>; 2]) {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let right = plate(&[(gap, 0.0), (gap, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let faces = [facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0])];
    ([left, right], faces)
}

#[test]
fn plates_edge_to_edge_have_no_groove_and_a_seam_mark_on_each_side() {
    let (parts, faces) = square_butt(0.0);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    let GrooveRefusal::NoGroove(no) = got else {
        panic!("not NoGroove: {got:?}");
    };
    let (top, under) = (no.arrow, no.other.expect("a seam under the plates"));
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // the seam on the surface at the left toe, and under the plates 6 below it
    assert!(close(top.at.x, 0.0) && close(top.at.y, 0.0) && close(top.normal.y, 1.0) && close(top.thickness, 6.0), "{top:?}");
    assert!(close(under.at.x, 0.0) && close(under.at.y, -6.0) && close(under.normal.y, -1.0) && close(under.thickness, 6.0), "{under:?}");
    // the default marks: 6 wide (the plates' thickness), 0.2 high, along the whole joint
    for (seam, [y0, y1]) in [(top, [0.0, MARK_HEIGHT]), (under, [-6.0 - MARK_HEIGHT, -6.0])] {
        let mark = no.mark(&seam, seam.mark_width(), MARK_HEIGHT).unwrap();
        let volume = mark.volume_at(1e-9).unwrap();
        assert!((volume - 6.0 * MARK_HEIGHT * 120.0).abs() <= 1e-6 * volume, "{volume}");
        let (lo, hi) = bounds(&mark);
        let want = ([-3.0, y0, 0.0], [3.0, y1, 120.0]);
        assert!(lo.iter().zip(want.0).chain(hi.iter().zip(want.1)).all(|(&a, b)| (a - b).abs() < 1e-6), "{lo:?} {hi:?}");
    }
    // plates over 10 thick get a mark 5 wide; a mark of no width is refused
    assert!(close(Seam { thickness: 12.0, ..top }.mark_width(), 5.0));
    assert!(matches!(no.mark(&top, 0.0, MARK_HEIGHT), Err(GrooveRefusal::Invalid(_))));
}

#[test]
fn plates_just_apart_are_a_sliver() {
    let zone = zone();
    let (parts, faces) = square_butt(1.5 * zone);
    let got = weld(&parts, &faces, &flat()).unwrap_err();
    assert!(matches!(got, GrooveRefusal::Sliver { gap } if (gap - 1.5 * zone).abs() <= 0.01 * zone), "{got:?} (zone {zone})");
}

/// brett19's point 1 on #22504: a 12 mm plate against a 6 mm one, tops flush and square ends
/// touching, and a lying plate's square end against an upright plate's side, tops flush. Each is
/// no groove, its seam on the tops, but with no seam under it: the thicker plate, or the upright,
/// runs on below the root, where that seam's mark would go into it. Both orders.
#[test]
fn no_groove_beside_a_thicker_plate_or_an_upright_has_no_seam_under_it() {
    let thick = plate(&[(-40.0, 0.0), (-40.0, -12.0), (0.0, -12.0), (0.0, 0.0)]);
    let thin = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let lying = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let upright = plate(&[(0.0, -48.0), (8.0, -48.0), (8.0, 0.0), (0.0, 0.0)]);
    let (right, left) = ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    let (tf, nf, lf, uf) = (facing(&thick, right), facing(&thin, left), facing(&lying, right), facing(&upright, left));
    assert_eq!((tf.len(), nf.len(), lf.len(), uf.len()), (1, 1, 1, 1));
    let (t, n, l, u) = (pick(&thick, &tf), pick(&thin, &nf), pick(&lying, &lf), pick(&upright, &uf));
    for (name, picks) in [("thick, thin", [&t, &n]), ("thin, thick", [&n, &t]), ("lying, upright", [&l, &u]), ("upright, lying", [&u, &l])] {
        let got = groove_weld(picks, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("{name}: not NoGroove: {got:?}");
        };
        let top = no.arrow;
        assert!(top.at.x.abs() < 1e-9 && top.at.y.abs() < 1e-9 && (top.thickness - 6.0).abs() < 1e-9, "{name}: {top:?}");
        assert_eq!(no.other, None, "{name}");
    }
}

/// CodeRabbit on #22504: the left plate of [`square_butt`] with a rib 1 deep under it, 1 to 2
/// from the joint, inside the default mark (6 wide, 3 each side). The undersides beside the root
/// are flat out to the mark's edges, but the mark would go into the rib: no seam under the root.
#[test]
fn a_rib_under_a_plate_inside_the_mark_leaves_no_seam_under_the_root() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-2.0, -6.0), (-1.5, -7.0), (-1.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let right = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (l, r) = (pick(&left, &lf), pick(&right, &rf));
    for picks in [[&l, &r], [&r, &l]] {
        let got = groove_weld(picks, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("not NoGroove: {got:?}");
        };
        assert_eq!(no.other, None);
    }
}

/// CodeRabbit on #22504: the left plate's square end split into two coplanar faces at 2 deep,
/// both picked, against the right plate's one: the walls coincide, so no groove, with both seams.
#[test]
fn a_square_end_split_into_coplanar_faces_still_has_no_groove() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, -2.0), (0.0, 0.0)]);
    let right = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (2, 1), "{lf:?} {rf:?}");
    let got = weld(&[left, right], &[lf, rf], &flat()).unwrap_err();
    let GrooveRefusal::NoGroove(no) = got else {
        panic!("not NoGroove: {got:?}");
    };
    assert!(no.arrow.at.x.abs() < 1e-9 && no.arrow.at.y.abs() < 1e-9 && no.other.is_some(), "{no:?}");
}

/// CodeRabbit on #22504: `apart` joins lines that carry straight on, and tells two arcs with the
/// same ends, centre and radius apart by the way they turn: the halves of one circle around a
/// hole (each bowing into its own plate) are not one wall; the same arc is.
#[test]
fn walls_apart_join_straight_lines_and_tell_the_halves_of_a_circle_apart() {
    let tol = zone() * ALLOWANCE;
    let whole = [line((0.0, 0.0), (0.0, -6.0))];
    let split = [line((0.0, 0.0), (0.0, -2.0)), line((0.0, -2.0), (0.0, -6.0))];
    assert_eq!(apart(&whole, &split, tol), Some(0.0));
    // a wall that turns is not joined
    let turned = [line((0.0, 0.0), (0.0, -2.0)), line((0.0, -2.0), (1.0, -6.0))];
    assert!(apart(&whole, &turned, tol).is_none_or(|gap| gap > 0.5), "{:?}", apart(&whole, &turned, tol));
    // from the toe (0, 0) down to the root (0, -6) about (0, -3): through (-3, -3), and through (3, -3)
    let into_left = arc((0.0, -3.0), 3.0, FRAC_PI_2, std::f64::consts::PI);
    let into_right = arc((0.0, -3.0), 3.0, FRAC_PI_2, -std::f64::consts::PI);
    assert_eq!(apart(&[into_left], &[into_right], tol), None);
    assert_eq!(apart(&[into_left], &[into_left], tol), Some(0.0));
}

/// CodeRabbit on #22504: the rib of [`a_rib_under_a_plate_inside_the_mark_leaves_no_seam_under_the_root`]
/// only over the last 0.04 of the joint (z from 119.96 to 120), joined to the left plate: still
/// inside the mark, so still no seam under the root.
#[test]
fn a_rib_inside_the_mark_only_at_the_joint_s_end_leaves_no_seam_under_the_root() {
    let plain = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let end = Plane { origin: Vec3::new(0.0, 0.0, 119.96), ..Plane::XY };
    let rib = swept_by(&end, &[(-2.0, -6.0), (-1.5, -7.0), (-1.0, -6.0)], 0.04);
    let left = solidcraft_kernel::boolean(&plain, &rib, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let right = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (l, r) = (pick(&left, &lf), pick(&right, &rf));
    for picks in [[&l, &r], [&r, &l]] {
        let got = groove_weld(picks, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("not NoGroove: {got:?}");
        };
        assert_eq!(no.other, None);
    }
}

/// CodeRabbit on #22504: the rib of [`a_rib_under_a_plate_inside_the_mark_leaves_no_seam_under_the_root`]
/// only 0.04 deep (a fifth of the mark's height), between the points where the undersides are read
/// flat: still inside the mark, so still no seam under the root.
#[test]
fn a_shallow_rib_inside_the_mark_leaves_no_seam_under_the_root() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (-2.0, -6.0), (-1.5, -6.04), (-1.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let right = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (l, r) = (pick(&left, &lf), pick(&right, &rf));
    for picks in [[&l, &r], [&r, &l]] {
        let got = groove_weld(picks, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("not NoGroove: {got:?}");
        };
        assert_eq!(no.other, None);
    }
}

/// CodeRabbit on #22504: the shallow rib of [`a_shallow_rib_inside_the_mark_leaves_no_seam_under_the_root`]
/// (1 wide, 0.04 deep) only over the joint's last 0.005, joined to the left plate: a rib that small
/// inside the mark still leaves no seam under the root.
#[test]
fn a_tiny_rib_inside_the_mark_at_the_joint_s_end_leaves_no_seam_under_the_root() {
    let plain = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let end = Plane { origin: Vec3::new(0.0, 0.0, 119.995), ..Plane::XY };
    let rib = swept_by(&end, &[(-2.0, -6.0), (-1.5, -6.04), (-1.0, -6.0)], 0.005);
    let left = solidcraft_kernel::boolean(&plain, &rib, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let right = plate(&[(0.0, 0.0), (0.0, -6.0), (40.0, -6.0), (40.0, 0.0)]);
    let (lf, rf) = (facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0]));
    assert_eq!((lf.len(), rf.len()), (1, 1), "{lf:?} {rf:?}");
    let (l, r) = (pick(&left, &lf), pick(&right, &rf));
    for picks in [[&l, &r], [&r, &l]] {
        let got = groove_weld(picks, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("not NoGroove: {got:?}");
        };
        assert_eq!(no.other, None);
    }
}

// ---- groove extras: plates not level (T202), walls a little off straight (T203), moved parts (T216) ----

/// The Y groove of [`y_groove`] with the right plate `drop` lower (higher where negative).
fn y_groove_dropped(drop: f64) -> ([Body; 2], [Vec<usize>; 2]) {
    let t = 30.0_f64.to_radians().det_tan();
    let top = 0.5 + 7.0 * t;
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, -7.0), (-top, 0.0)]);
    let right = plate(&[(top, -drop), (0.5, -7.0 - drop), (0.5, -8.0 - drop), (40.0, -8.0 - drop), (40.0, -drop)]);
    let lf = [facing(&left, unit(1.0, t)), facing(&left, [1.0, 0.0, 0.0])].concat();
    let rf = [facing(&right, unit(-1.0, t)), facing(&right, [-1.0, 0.0, 0.0])].concat();
    assert_eq!((lf.len(), rf.len()), (2, 2), "{lf:?} {rf:?}");
    ([left, right], [lf, rf])
}

/// The notes of a weld that speak of linear misalignment.
fn offset_notes(notes: &[WeldNote]) -> Vec<&WeldNote> {
    notes.iter().filter(|n| n.text.contains("ISO 6520-1 no. 507")).collect()
}

/// T202: butt plates not level are filled from toe to toe, from the higher toe down to the lower
/// plate's underside; a notice says where the offset is past ISO 5817 level B (0.8 mm on 8 mm
/// plates), never a warning. The depth s runs from the lower plate's surface (Q59), and blended
/// toes are built on the two levels (T142, #23749).
#[test]
fn plates_not_level_are_filled_toe_to_toe_with_a_notice_past_iso_5817_level_b() {
    for (drop, notice) in [(0.6, false), (2.0, true), (-2.0, true)] {
        let (parts, faces) = y_groove_dropped(drop);
        let before: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
        let got = weld(&parts, &faces, &flat()).unwrap();
        let (lo, hi) = bounds(&got.body);
        assert!((hi[1] - (-drop).max(0.0)).abs() < 1e-6 && (lo[1] - (-8.0 + (-drop).min(0.0))).abs() < 1e-6, "{drop}: {lo:?} {hi:?}");
        let notes = got.notes();
        let offset = offset_notes(&notes);
        assert_eq!(offset.len(), usize::from(notice), "{drop}: {notes:?}");
        if let Some(note) = offset.first() {
            assert!(note.text.contains("offset by 2.00 mm") && note.text.contains("0.80 mm for plates 8.00 mm thick") && !note.warning, "{note:?}");
        }
        let after: Vec<_> = parts.iter().map(|b| b.try_record().unwrap().clone()).collect();
        assert_eq!(after, before);
    }
    let (parts, faces) = y_groove_dropped(2.0);
    // s = 4 from the lower plate's surface, 2 below the left one's
    let partial = FillOptions { run_out: None, depth: Some(4.0), ..flat() };
    let (lo, _) = bounds(&weld(&parts, &faces, &partial).unwrap().body);
    assert!((lo[1] + 6.0).abs() < 1e-6, "{lo:?}");
    // blended toes on plates at two levels (T142, #23749): built, over the flat face and the upper toe
    let blended = FillOptions { run_out: None, face: Contour::ConvexBlended { height: 1.0, overlap: 2.0 }, ..flat() };
    let got = weld(&parts, &faces, &blended).unwrap();
    let flush = weld(&parts, &faces, &flat()).unwrap();
    let (volume, flat_volume) = (got.body.volume_at(1e-9).unwrap(), flush.body.volume_at(1e-9).unwrap());
    let (_, hi) = bounds(&got.body);
    assert!(volume > flat_volume && hi[1] > 1e-6, "{volume} {flat_volume} {hi:?}");
}

/// T202: plates of different thickness (8 and 10, an I groove with a gap of 1) whose tops are 1 apart
/// get no misalignment notice: ISO 5817 measures from the centrelines unless otherwise specified,
/// and the model specifies where they sit.
#[test]
fn plates_of_different_thickness_get_no_misalignment_notice() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)]);
    let right = plate(&[(0.5, -1.0), (0.5, -11.0), (40.0, -11.0), (40.0, -1.0)]);
    let faces = [facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0])];
    let got = weld(&[left, right], &faces, &flat()).unwrap();
    assert!(offset_notes(&got.notes()).is_empty(), "{:?}", got.notes());
}

/// T202, Q214: square ends touching with a step between them are no groove. The arrow side's mark
/// lies on each plate's own surface and climbs the step at 45° (its section the two strips, 6 wide
/// in all, and the triangle the slope adds, step² / 2); the seam under the plates, whose undersides
/// step the other way, likewise (item 24: it was dropped with no word); a notice past level B
/// (0.6 mm on 6 mm plates).
#[test]
fn square_ends_touching_with_a_step_are_no_groove_their_mark_following_it() {
    for (step, notice) in [(-0.4, false), (0.4, false), (-1.0, true)] {
        let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
        let right = plate(&[(0.0, step), (0.0, step - 6.0), (40.0, step - 6.0), (40.0, step)]);
        let faces = [facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0])];
        let got = weld(&[left, right], &faces, &flat()).unwrap_err();
        let GrooveRefusal::NoGroove(no) = got else {
            panic!("{step}: not NoGroove: {got:?}");
        };
        assert!((no.arrow.step - step).abs() < 1e-9 && (no.arrow.thickness - 6.0).abs() < 1e-9, "{no:?}");
        let under = no.other.unwrap_or_else(|| panic!("{step}: no seam under the plates: {no:?}"));
        assert!((under.step + step).abs() < 1e-9 && (under.at.y + 6.0).abs() < 1e-9, "{under:?}");
        let want = 120.0 * (6.0 * MARK_HEIGHT + step * step / 2.0);
        let mark = no.mark(&no.arrow, no.arrow.mark_width(), MARK_HEIGHT).unwrap();
        let below = no.mark(&under, under.mark_width(), MARK_HEIGHT).unwrap();
        for m in [&mark, &below] {
            let volume = m.volume_at(1e-9).unwrap();
            assert!((volume - want).abs() <= 1e-6 * want, "{step}: {volume} != {want}");
        }
        let (lo, hi) = bounds(&mark);
        assert!((lo[0] + 3.0).abs() < 1e-6 && (hi[0] - 3.0).abs() < 1e-6, "{step}: {lo:?} {hi:?}");
        assert!((lo[1] - step.min(0.0)).abs() < 1e-6 && (hi[1] - (step.max(0.0) + MARK_HEIGHT)).abs() < 1e-6, "{step}: {lo:?} {hi:?}");
        let (lo, hi) = bounds(&below);
        assert!((lo[1] - (step.min(0.0) - 6.0 - MARK_HEIGHT)).abs() < 1e-6 && (hi[1] - (step.max(0.0) - 6.0)).abs() < 1e-6, "{step}: {lo:?} {hi:?}");
        let offset = offset_notes(&no.notes);
        assert_eq!(offset.len(), usize::from(notice), "{step}: {:?}", no.notes);
        if let Some(note) = offset.first() {
            assert!(note.text.contains("offset by 1.00 mm") && note.text.contains("0.60 mm for plates 6.00 mm thick"), "{note:?}");
        }
    }
}

/// Two plates 8 thick, their square ends 1 apart at the top, the right one turned up by `degrees` about that
/// end's top edge: the plates, each one's end, and the way the right one's top looks.
fn right_turned_up(degrees: f64) -> ([Body; 2], [Vec<usize>; 2], [f64; 3]) {
    let (s, c) = (degrees.to_radians().det_sin(), degrees.to_radians().det_cos());
    let at = |along: f64, down: f64| (0.5 + along * c + down * s, along * s - down * c);
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-0.5, -8.0), (-0.5, 0.0)]);
    let right = plate(&[at(0.0, 0.0), at(0.0, 8.0), at(39.5, 8.0), at(39.5, 0.0)]);
    let faces = [facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-c, -s, 0.0])];
    ([left, right], faces, [-s, c, 0.0])
}

/// W30: plates off flat by less than ISO 13920:2023's class B (45' where the shorter reaches 400 mm at most) are
/// welded as level ones. The right one turned up by 0.5°, its root lies 8 sin 0.5° = 0.0698 farther out and at
/// 8 cos 0.5° = 7.9997 deep: the gap as modelled is the four-sided section -0.5 to 0.5 at the top, -0.5 to 0.5698
/// at the root, 8.27910 mm² by 120 = 993.4916 mm³; at a root gap of 2 asked each end moves 0.46509 out:
/// 1886.4548 mm³. The flat run on its back is as wide as the thinner plate is deep and 0.2 high along both
/// undersides: 7.99970 x 0.2 x 120 = 191.9927 mm³. Blended toes build. Turned by 2° they meet
/// at an angle, as a corner's do (H123): their roots lie 1.27921 apart, and at 2 asked each plate goes back 0.3606
/// along its own top, 14.88036 mm² by 120 = 1785.6436 mm³.
#[test]
fn plates_a_little_off_flat_are_welded_as_level_ones_w30flat() {
    let (parts, faces, up) = right_turned_up(0.5);
    let picks = [pick(&parts[0], &faces[0]), pick_up(&parts[1], &faces[1], up)];
    let picks = [&picks[0], &picks[1]];
    let holds = |what: &str, body: &Body, want: f64| {
        let volume = body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() < 1e-3, "{what}: {volume} not {want}");
    };
    let plain = groove_weld(picks, &flat()).unwrap();
    holds("as modelled", &plain.body, 993.4916);
    holds("its backing run", &plain.back_run(picks, false, None).unwrap().expect("a run under both plates"), 191.9927);
    let asked = |picks| groove_weld_to_part_end_at_gap(picks, &flat(), Some(2.0), false);
    holds("at a root gap of 2", &asked(picks).unwrap().body, 1886.4548);
    let blended = FillOptions { face: Contour::ConvexBlended { height: 0.5, overlap: 2.0 }, ..flat() };
    assert!(groove_weld(picks, &blended).unwrap().body.volume_at(1e-9).unwrap() > 993.5);
    let (parts, faces, up) = right_turned_up(2.0);
    let picks = [pick(&parts[0], &faces[0]), pick_up(&parts[1], &faces[1], up)];
    holds("turned by 2°, at a root gap of 2", &asked([&picks[0], &picks[1]]).unwrap().body, 1785.6436);
}

/// W30: a V of 45° bevels in plates 8 thick, the right one falling away by 0.5° about its root. Touching there, the
/// flat run on the back is laid under both: each root was put into its outline, one point twice, and the kernel
/// refused the weld. The groove is 128 cos 0.5° / 2 = 63.99756 mm² by 120 = 7679.7076 mm³; the run 8 wide and 0.2
/// high along both undersides, 192 mm³. 17 apart at the root is refused as between level plates, by a limit that is
/// named: twice the thinner side, 8 cos 0.5° - 8 sin 0.5° = 7.93 deep.
#[test]
fn a_shut_v_between_plates_a_little_off_flat_has_its_backing_run_w30flat() {
    let (s, c) = (0.5f64.to_radians().det_sin(), 0.5f64.to_radians().det_cos());
    let half = 0.5f64.sqrt();
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (-8.0, 0.0)]);
    let left_faces = facing(&left, [half, half, 0.0]);
    let right = |gap: f64| {
        let at = |x: f64, y: f64| (gap + x * c + y * s, -8.0 - x * s + y * c);
        let body = plate(&[at(0.0, 0.0), at(40.0, 0.0), at(40.0, 8.0), at(8.0, 8.0)]);
        let faces = facing(&body, [(s - c) * half, (s + c) * half, 0.0]);
        (body, faces)
    };
    let (shut, faces) = right(0.0);
    let (left, shut) = (pick(&left, &left_faces), pick_up(&shut, &faces, [s, c, 0.0]));
    let weld = groove_weld([&left, &shut], &flat()).unwrap();
    let run = weld.back_run([&left, &shut], true, None).unwrap().expect("a run under both plates");
    for (what, body, want) in [("the groove", &weld.body, 7679.7076), ("its backing run", &run, 192.0)] {
        let volume = body.volume_at(1e-9).unwrap();
        assert!((volume - want).abs() < 1e-3, "{what}: {volume} not {want}");
    }
    let (wide, faces) = right(17.0);
    let refused = groove_weld([&left, &pick_up(&wide, &faces, [s, c, 0.0])], &flat()).unwrap_err();
    assert!(matches!(refused, GrooveRefusal::RootOpeningPastLimit { .. }), "{refused:?}");
    assert!(refused.to_string().contains("15.86 mm") && refused.to_string().contains("AWS D1.1:2025 7.21.4.2"), "{refused}");
}

/// W632: that V with the right plate RISING about its root: its underside was read 9 out from the root, 0.07 higher
/// than the root's, and the weld was built with no run on its back. The groove is 64 cos a mm² by 120; the run 8 wide
/// and 0.2 high along both undersides, 192 mm³.
#[test]
fn a_shut_v_whose_plate_rises_a_little_has_its_backing_run_w632() {
    let half = 0.5f64.sqrt();
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (0.0, -8.0), (-8.0, 0.0)]);
    let left_faces = facing(&left, [half, half, 0.0]);
    let left = pick(&left, &left_faces);
    for degrees in [0.5f64, 0.7] {
        let (s, c) = (degrees.to_radians().det_sin(), degrees.to_radians().det_cos());
        let at = |x: f64, y: f64| (x * c - y * s, -8.0 + x * s + y * c);
        let right = plate(&[at(0.0, 0.0), at(40.0, 0.0), at(40.0, 8.0), at(8.0, 8.0)]);
        let faces = facing(&right, [(-s - c) * half, (c - s) * half, 0.0]);
        let right = pick_up(&right, &faces, [-s, c, 0.0]);
        let weld = groove_weld([&left, &right], &flat()).unwrap();
        let run = weld.back_run([&left, &right], true, None).unwrap().expect("a run under both plates");
        for (what, body, want) in [("the groove", &weld.body, 7680.0 * c), ("its backing run", &run, 192.0)] {
            let volume = body.volume_at(1e-9).unwrap();
            assert!((volume - want).abs() < 1e-3, "{what} at {degrees}°: {volume} not {want}");
        }
    }
}

/// CodeRabbit on #24129: square ends on one line that do not touch (the right plate 1 mm above
/// the left one's top) are apart, not a step: no groove is not what they get.
#[test]
fn square_ends_on_one_line_apart_are_not_a_step() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -6.0), (0.0, -6.0), (0.0, 0.0)]);
    let right = plate(&[(0.0, 7.0), (0.0, 1.0), (40.0, 1.0), (40.0, 7.0)]);
    let faces = [facing(&left, [1.0, 0.0, 0.0]), facing(&right, [-1.0, 0.0, 0.0])];
    let got = weld(&[left, right], &faces, &flat());
    assert!(!matches!(got, Err(GrooveRefusal::NoGroove(_))), "{got:?}");
}

/// The right plate of [`y_groove`] drawn with a draft: swept along a direction tilted by `a` about
/// y, then cut square at z = 0 and z = 120, so its bevel and root face drift `120 tan a` across
/// the joint (T203); at z its points stand `x / cos a + z tan a` along x. The plate and its groove
/// faces (bevel, then root face).
fn drafted_right(a: f64) -> (Body, Vec<usize>) {
    drafted_right_apart(a, 0.0)
}

/// [`drafted_right`] with the plate `apart` farther to the right (along its tilted section).
fn drafted_right_apart(a: f64, apart: f64) -> (Body, Vec<usize>) {
    let t = 30.0_f64.to_radians().det_tan();
    let top = 0.5 + 7.0 * t;
    let (c, s) = (a.det_cos(), a.det_sin());
    let tilted = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(c, 0.0, -s), y: Vec3::new(0.0, 1.0, 0.0) };
    let pts: Vec<Vec2> = [(top, 0.0), (0.5, -7.0), (0.5, -8.0), (40.0, -8.0), (40.0, 0.0)].iter().map(|&(x, y)| Vec2::new(x + apart, y)).collect();
    let prism = extrude_planar_regions(&tilted, &[Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() }], -10.0, 140.0).unwrap();
    let block = plate(&[(0.0, 1.0), (0.0, -9.0), (50.0 + apart, -9.0), (50.0 + apart, 1.0)]);
    let right = boolean(&prism, &block, BoolOp::Intersect).unwrap().unwrap();
    let close = |n: [f64; 3]| {
        (0..right.try_record().unwrap().faces.len())
            .filter(|&f| right.face_plane_normal(f).unwrap().is_some_and(|m| m.value.iter().zip(n).all(|(a, b)| (a - b).abs() < 0.05)))
            .collect::<Vec<_>>()
    };
    let faces = [close(unit(-1.0, t)), close([-1.0, 0.0, 0.0])].concat();
    assert_eq!(faces.len(), 2, "{faces:?}");
    (right, faces)
}

/// The groove section's area of [`y_groove`] with its right wall where [`drafted_right`] puts it at
/// z: moved `x (1 / cos a - 1) + z tan a` along x at each point x of it.
fn drafted_area(a: f64, z: f64) -> f64 {
    let t = 30.0_f64.to_radians().det_tan();
    let top = 0.5 + 7.0 * t;
    // ∫ x dy over the right wall: the bevel from x = top down to 0.5 over 7, the root face at 0.5 over 1
    let wall = 3.5 * (top + 0.5) + 0.5;
    8.0 + 49.0 * t + (1.0 / a.det_cos() - 1.0) * wall + 8.0 * z * a.det_tan()
}

/// T203, Q223: a right plate whose bevel drifts 1.2 mm over the 120 (within the 1.6 mm of [`DRIFT`]) is
/// followed from end to end with no notice: the middle section's area times 120, out to the far end's toe.
#[test]
fn a_wall_drawn_with_a_draft_within_the_tolerance_is_followed_with_no_notice() {
    let a = 0.01_f64.det_atan();
    let ([left, _], [lf, _]) = y_groove();
    let (right, rf) = drafted_right(a);
    let got = weld(&[left, right], &[lf, rf], &flat()).unwrap();
    assert!(got.notes().is_empty(), "{:?}", got.notes());
    let volume = got.body.volume_at(1e-9).unwrap();
    let want = 120.0 * drafted_area(a, 60.0);
    assert!((volume - want).abs() <= 1e-4 * want, "{volume} != {want}");
    let (lo, hi) = bounds(&got.body);
    let top = 0.5 + 7.0 * 30.0_f64.to_radians().det_tan();
    assert!(lo[2].abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    assert!((lo[0] + top).abs() < 1e-6 && (hi[0] - (top / a.det_cos() + 120.0 * a.det_tan())).abs() < 1e-6, "{lo:?} {hi:?}");
}

/// The volume of the flat weld between `parts`, that it runs z 0 to 120, and its one note.
fn followed(parts: &[Body; 2], faces: &[Vec<usize>; 2], up: [usize; 2]) -> (f64, String) {
    let picks = [0, 1].map(|i| GroovePick { part: &parts[i], faces: &faces[i], outer: up[i] });
    let got = groove_weld([&picks[0], &picks[1]], &flat()).unwrap();
    let (lo, hi) = bounds(&got.body);
    assert!(lo[2].abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{lo:?} {hi:?}");
    let notes = got.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    (got.body.volume_at(1e-9).unwrap(), note.text.clone())
}

/// Q269: two plates that taper in thickness along the joint, 8 at one end and 12 at the other, their tops
/// sloping, a gap of 1 between their square ends: 1 x 10 x 120 = 1200 mm³, square to the plates' ends.
#[test]
fn plates_that_taper_in_thickness_are_welded_from_end_to_end_w025taper() {
    let outline: Vec<Vec2> = [(-8.0, 0.0), (0.0, 0.0), (4.0, 120.0), (-8.0, 120.0)].iter().map(|&(y, z)| Vec2::new(y, z)).collect();
    let tapering = |x: f64| {
        let plane = Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        extrude_planar_regions(&plane, &[Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() }], 0.0, 39.5).unwrap()
    };
    let parts = [tapering(-40.0), tapering(0.5)];
    let faces = [facing(&parts[0], [1.0, 0.0, 0.0]), facing(&parts[1], [-1.0, 0.0, 0.0])];
    let l = 120.0_f64.det_hypot(4.0);
    let up = [0, 1].map(|i| facing(&parts[i], [0.0, 120.0 / l, -4.0 / l])[0]);
    let (volume, note) = followed(&parts, &faces, up);
    assert!((volume - 1200.0).abs() <= 1e-4 * 1200.0, "{volume}");
    assert!(note.contains("drifts 4.00 mm") && !note.contains("root gap"), "{note}");
}

/// W25: a bevel whose angle opens from 25° to 35° along the joint, no plane, beside a square end, the gap 2 and
/// the plates 8 thick: 8 x 2 + 32 tan of the angle, and the tangent runs evenly along the ruled face, so
/// (16 + 16 (tan 25° + tan 35°)) x 120 = 4159.7 mm³. The toe moves 8 (tan 35° - tan 25°) = 1.87 mm.
#[test]
fn a_bevel_whose_angle_changes_along_the_joint_is_followed_w025twist() {
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-1.0, -8.0), (-1.0, 0.0)]);
    let [near, far] = [25.0_f64, 35.0].map(|angle| angle.to_radians().det_tan());
    let end = |z: f64, t: f64| {
        let corners = [(1.0, -8.0), (40.0, -8.0), (40.0, 0.0), (1.0 + 8.0 * t, 0.0)].map(|(x, y)| Vec2::new(x, y));
        (Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY }, Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() })
    };
    let right = crate::weld_contact::loft_pinned(&[end(0.0, near), end(120.0, far)]).unwrap();
    let twisted: Vec<usize> = (0..right.face_count()).filter(|&f| right.face_plane_normal(f).unwrap().is_none()).collect();
    assert_eq!(twisted.len(), 1, "{twisted:?}");
    let up = [facing(&left, UP)[0], facing(&right, UP)[0]];
    let faces = [facing(&left, [1.0, 0.0, 0.0]), twisted];
    let (volume, note) = followed(&[left, right], &faces, up);
    let want = 120.0 * (16.0 + 16.0 * (near + far));
    assert!((volume - want).abs() <= 1e-4 * want, "{volume} != {want}");
    assert!(note.contains("drifts 1.87 mm") && !note.contains("root gap"), "{note}");
}

/// Q269: a V with a root face 1 on plates 8 thick, both cut at a slant along their edges so that the gap
/// opens from 2 to 6: four drifting faces. Its section is 8 g + 49 tan 30°, the gap 4 half way:
/// (8 x 4 + 49 tan 30°) x 120 = 7234.8 mm³.
#[test]
fn a_v_between_two_plates_cut_at_a_slant_is_welded_from_end_to_end_w025splay() {
    use solidcraft_geom::PlaneGeom;
    let t = 30.0_f64.to_radians().det_tan();
    // the plate on the side `s` of x = 0: past its root face, x = s (1 + z / 60), and its bevel, 7 tan 30°
    // farther at the top
    let plate = |s: f64| {
        let (lo, hi) = if s > 0.0 { (0.0, 40.0) } else { (-40.0, 0.0) };
        let block = plate(&[(lo, 0.0), (lo, -8.0), (hi, -8.0), (hi, 0.0)]);
        let ways = [[s, 0.0, -1.0 / 60.0], [s, -t, -1.0 / 60.0]];
        let mut kept = block;
        for n in ways {
            let across = Plane::from_normal(Vec3::new(s, -7.0, 0.0), Vec3::new(n[0], n[1], n[2])).unwrap();
            kept = solidcraft_kernel::half_space(&kept, &across, true).unwrap().0.unwrap();
        }
        let unit = |n: [f64; 3]| affine::directed_unit(n.map(|c| -c)).unwrap();
        let faces = [facing(&kept, unit(ways[1])), facing(&kept, unit(ways[0]))].concat();
        assert_eq!(faces.len(), 2, "{s}: {faces:?}");
        (kept, faces)
    };
    let ((left, lf), (right, rf)) = (plate(-1.0), plate(1.0));
    let up = [facing(&left, UP)[0], facing(&right, UP)[0]];
    let (volume, note) = followed(&[left, right], &[lf, rf], up);
    let want = 120.0 * (32.0 + 49.0 * t);
    assert!((volume - want).abs() <= 1e-4 * want, "{volume} != {want}");
    assert!(note.contains("drifts 2.00 mm") && note.contains("(root gap 2.00 to 6.00 mm)"), "{note}");
}

/// T203, Q215: a bevel drifting 4 mm over the 120, past [`DRIFT`]: the weld is lofted between the
/// fills at its two ends and follows the wall, with a notice naming the face and its drift. Its
/// section grows evenly along the joint, so its volume is the middle section's times 120.
#[test]
fn a_wall_drifting_past_the_tolerance_is_lofted_end_to_end_with_a_notice() {
    let a = (4.0_f64 / 120.0).det_atan();
    let ([left, _], [lf, _]) = y_groove();
    let (right, rf) = drafted_right(a);
    let got = weld(&[left, right], &[lf, rf.clone()], &flat()).unwrap();
    let notes = got.notes();
    assert!(notes.iter().any(|n| n.text.contains("of the Right part drifts 4.00 mm") && !n.warning), "{notes:?}");
    assert!(rf.iter().any(|f| notes.iter().any(|n| n.text.starts_with(&format!("face {f} ")))), "{notes:?}");
    let volume = got.body.volume_at(1e-9).unwrap();
    let want = 120.0 * drafted_area(a, 60.0);
    assert!((volume - want).abs() <= 1e-4 * want, "{volume} != {want}");
    let (_, hi) = bounds(&got.body);
    let top = 0.5 + 7.0 * 30.0_f64.to_radians().det_tan();
    assert!((hi[0] - (top / a.det_cos() + 120.0 * a.det_tan())).abs() < 1e-6 && (hi[2] - 120.0).abs() < 1e-6, "{hi:?}");
}

/// #35749: a lofted groove's ends are measured against the AWS root-opening cap (twice the 8 mm
/// plate, 16 mm) as its middle is. The right plate stands 11.5 mm farther off and drifts 0.04 per
/// mm along the 120: its root is 0.5 + 12 / cos a + 0.04 z from the left one's, 14.91 in the middle
/// (under the cap) and 17.31 at the far end (past it). It still builds, as main built it, with a
/// warning giving the end's opening and the cap.
#[test]
fn a_lofted_groove_whose_end_opens_past_the_cap_builds_with_a_warning() {
    let a = 0.04_f64.det_atan();
    let ([left, _], [lf, _]) = y_groove();
    let (right, rf) = drafted_right_apart(a, 11.5);
    let middle = 0.5 + 12.0 / a.det_cos() + 60.0 * 0.04;
    assert!(middle < 16.0, "{middle}");
    let got = weld(&[left, right], &[lf, rf], &flat()).unwrap();
    let end = 0.5 + 12.0 / a.det_cos() + 120.0 * 0.04;
    let want = format!("an end section opens {end:.2} mm at the root, past the 16.00 mm");
    let notes = got.notes();
    assert!(notes.iter().any(|n| n.warning && n.text.starts_with(&want)), "{want}: {notes:?}");
    assert_eq!(notes.iter().filter(|n| n.text.starts_with("an end section opens")).count(), 1, "only the far end: {notes:?}");
}

/// T216: parts turned and moved together give the weld turned and moved with them (the same body
/// within 1e-6 of its volume), the picks by record index as the app keeps them.
#[test]
fn a_groove_weld_follows_its_parts_when_they_move() {
    let (parts, faces) = y_groove();
    let outer = [facing(&parts[0], UP)[0], facing(&parts[1], UP)[0]];
    let before = weld(&parts, &faces, &flat()).unwrap();
    let moved =
        |b: &Body| solidcraft_kernel::transform(b, Vec3::new(10.0, -5.0, 3.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 1.0, 1.0), 0.7).unwrap();
    let parts_moved = [moved(&parts[0]), moved(&parts[1])];
    let picks = [
        GroovePick { part: &parts_moved[0], faces: &faces[0], outer: outer[0] },
        GroovePick { part: &parts_moved[1], faces: &faces[1], outer: outer[1] },
    ];
    let after = groove_weld([&picks[0], &picks[1]], &flat()).unwrap();
    let want = moved(&before.body);
    let volume = want.volume_at(1e-9).unwrap();
    for (a, b) in [(&after.body, &want), (&want, &after.body)] {
        let left = boolean(a, b, BoolOp::Cut).unwrap().map_or(0.0, |rest| rest.volume_at(1e-9).unwrap());
        assert!(left <= 1e-6 * volume, "{left} of {volume}");
    }
}

// ---- a groove on a backing strip (T50) ----

/// A 60° V with no root face and a gap 4 on 8 mm plates, and each one's bevel.
fn v_on_backing() -> ([Body; 2], [Vec<usize>; 2]) {
    let top = 2.0 + 8.0 * 30.0_f64.to_radians().det_tan();
    let left = plate(&[(-40.0, 0.0), (-40.0, -8.0), (-2.0, -8.0), (-top, 0.0)]);
    let right = plate(&[(top, 0.0), (2.0, -8.0), (40.0, -8.0), (40.0, 0.0)]);
    let t = 30.0_f64.to_radians().det_tan();
    let faces = [facing(&left, unit(1.0, t)), facing(&right, unit(-1.0, t))];
    assert_eq!((faces[0].len(), faces[1].len()), (1, 1), "{faces:?}");
    ([left, right], faces)
}

/// A strip 6 thick under the plates, from `x0` to `x1`, `length` long, and its face up.
fn strip(x0: f64, x1: f64, length: f64) -> (Body, usize) {
    let strip = swept_by(&Plane::XY, &[(x0, -14.0), (x1, -14.0), (x1, -8.0), (x0, -8.0)], length);
    let up = facing(&strip, UP)[0];
    (strip, up)
}

fn on_backing(parts: &[Body; 2], faces: &[Vec<usize>; 2], backing: Backing<'_>, options: &FillOptions) -> Result<GrooveWeld> {
    groove_weld_on_backing([&pick(&parts[0], &faces[0]), &pick(&parts[1], &faces[1])], options, backing)
}

/// The V filled flat through the gap down to the strip: the gap 4 by 8 and the two bevels' 8 by
/// 8 tan 30° halves, over 120; none of it inside the strip.
#[test]
fn a_groove_on_a_backing_strip_is_filled_through_to_it() {
    let (parts, faces) = v_on_backing();
    let (bar, face) = strip(-15.0, 15.0, 120.0);
    let got = on_backing(&parts, &faces, Backing { part: &bar, face }, &flat()).unwrap();
    let volume = got.body.volume_at(1e-9).unwrap();
    let want = 120.0 * (32.0 + 64.0 * 30.0_f64.to_radians().det_tan());
    assert!((volume - want).abs() <= 1e-6 * want, "{volume} != {want}");
    let inside = boolean(&got.body, &bar, BoolOp::Intersect).unwrap().map_or(0.0, |b| b.volume_at(1e-9).unwrap());
    assert!(inside <= 1e-6 * want, "{inside}");
}

/// W642: a depth on a strip fills the lowest part of the groove, from the strip up, as in every groove open
/// right through (AlexanderMech, 22 Dec 2026): 3 deep the gap's 4 · 3 and the two bevels' 3 · 3 tan 30° halves, over
/// 120, from y = -8 to -5. A depth past the plates' 8 fills it whole, told.
#[test]
fn a_depth_on_a_backing_strip_fills_the_groove_from_the_strip_up_w642() {
    let (parts, faces) = v_on_backing();
    let (bar, face) = strip(-15.0, 15.0, 120.0);
    let slope = 30.0_f64.to_radians().det_tan();
    for (depth, deep) in [(3.0, 3.0), (10.0, 8.0)] {
        let got = on_backing(&parts, &faces, Backing { part: &bar, face }, &FillOptions { depth: Some(depth), ..flat() }).unwrap();
        let volume = got.body.volume_at(1e-9).unwrap();
        let want = 120.0 * (4.0 * deep + deep * deep * slope);
        assert!((volume - want).abs() <= 1e-6 * want, "{depth} deep: {volume} != {want}");
        let (lo, hi) = bounds(&got.body);
        assert!((lo[1] + 8.0).abs() < 1e-6 && (hi[1] - (deep - 8.0)).abs() < 1e-6, "{depth} deep: {lo:?} {hi:?}");
        assert_eq!(got.notes().iter().any(|n| n.text.contains("filled through")), depth > 8.0, "{:?}", got.notes());
    }
}

/// A strip narrower than the gap, shorter than the joint, or picked by its face away from the
/// plates is not under the root; a second face or a face the strip does not have is refused.
#[test]
fn a_backing_strip_not_under_the_root_is_refused() {
    let (parts, faces) = v_on_backing();
    let narrow = strip(-1.5, 1.5, 120.0);
    let short = strip(-15.0, 15.0, 100.0);
    let wide = strip(-15.0, 15.0, 120.0);
    let under = facing(&wide.0, [0.0, -1.0, 0.0])[0];
    for (bar, face) in [(&narrow.0, narrow.1), (&short.0, short.1), (&wide.0, under)] {
        let got = on_backing(&parts, &faces, Backing { part: bar, face }, &flat()).unwrap_err();
        assert_eq!(got, GrooveRefusal::BackingNotUnderRoot { face });
    }
    let backing = Backing { part: &wide.0, face: wide.1 };
    let second = FillOptions { second_face: Some(Contour::Flat), ..flat() };
    assert!(matches!(on_backing(&parts, &faces, backing, &second), Err(GrooveRefusal::Invalid(_))));
    assert!(matches!(on_backing(&parts, &faces, Backing { face: 999, ..backing }, &flat()), Err(GrooveRefusal::Invalid(_))));
}

/// CodeRabbit on #24131: a strip in the gap, from the roots up to y = -6, picked by its face
/// down at the roots' level (both roots on it, but it faces away from the groove), and a strip
/// whose face is a cylinder through both roots rising into the gap, are refused.
#[test]
fn a_backing_face_facing_away_or_curved_is_refused() {
    let (parts, faces) = v_on_backing();
    let inside = plate(&[(-2.0, -8.0), (2.0, -8.0), (2.0, -6.0), (-2.0, -6.0)]);
    let down = facing(&inside, [0.0, -1.0, 0.0])[0];
    let r = 8.0_f64.sqrt();
    let quarter = std::f64::consts::FRAC_PI_4;
    let outline = Loop2 {
        segs: vec![
            arc((0.0, -10.0), r, quarter, 2.0 * quarter),
            line((-2.0, -8.0), (-2.0, -14.0)),
            line((-2.0, -14.0), (2.0, -14.0)),
            line((2.0, -14.0), (2.0, -8.0)),
        ],
    };
    let round = swept_loop(&Plane::XY, outline, 120.0);
    let crown = (0..round.try_record().unwrap().faces.len()).find(|&f| round.face_plane_normal(f).unwrap().is_none()).unwrap();
    for (bar, face) in [(&inside, down), (&round, crown)] {
        let got = on_backing(&parts, &faces, Backing { part: bar, face }, &flat()).unwrap_err();
        assert_eq!(got, GrooveRefusal::BackingNotUnderRoot { face });
    }
}

/// CodeRabbit on #24131: the drafted right plate of [`drafted_right`] (its root drifting from
/// x = 0.5 to about 4.5 over the 120, past [`DRIFT`]) on a strip out to x = 3.5 has its middle
/// roots on the strip but its root at z = 120 off it: refused. A strip out to x = 10 takes it.
#[test]
fn a_backing_strip_under_a_drifting_root_at_only_one_end_is_refused() {
    let a = (4.0_f64 / 120.0).det_atan();
    let ([left, _], [lf, _]) = y_groove();
    let (right, rf) = drafted_right(a);
    let (parts, faces) = ([left, right], [lf, rf]);
    let short = strip(-5.0, 3.5, 120.0);
    let got = on_backing(&parts, &faces, Backing { part: &short.0, face: short.1 }, &flat()).unwrap_err();
    assert_eq!(got, GrooveRefusal::BackingNotUnderRoot { face: short.1 });
    let wide = strip(-5.0, 10.0, 120.0);
    assert!(on_backing(&parts, &faces, Backing { part: &wide.0, face: wide.1 }, &flat()).is_ok());
}
