//! The joint plate recipe (`frame_joint_plate`): which plates and packers a joint gets, the planes
//! they sit on and the ranges they extrude over, and the reaches hole fitting chooses. The layout
//! itself is `joint_plate`'s, on `cad_geom::plate_layout`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]

use std::f64::consts::PI;

use cad_values::{Loop2, Plane, Region2, Vec3};
use solidcraft_feature_frames::frames_api::JointPlateFailure as Error;
use solidcraft_feature_frames::joint_plate as kj;
use solidcraft_feature_frames::ops::frame_joint_plate::{
    Edges, HoleSettings, Joint, Layout, Lines, Measured, Settings, Sides, Slab, bore_point, find_joints, joint, layout, stagger_gauge, stagger_pair,
};
use solidcraft_kernel::{BoolOp as BooleanOp, planar_regions_boolean};
use solidcraft_math::prelude::*;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The plane z = 0, x = (1, 0, 0), y = (0, 1, 0): the members' top face.
fn face() -> Plane {
    Plane { origin: v(0.0, 0.0, 0.0), x: v(1.0, 0.0, 0.0), y: v(0.0, 1.0, 0.0) }
}

/// A chord along x through J at the origin and braces from J at 45° and 135°.
fn k_joint() -> Joint {
    let lines = [(v(-500.0, 0.0, 0.0), v(500.0, 0.0, 0.0)), (v(0.0, 0.0, 0.0), v(300.0, 300.0, 0.0)), (v(0.0, 0.0, 0.0), v(-300.0, 300.0, 0.0))];
    joint(&face(), &lines).unwrap()
}

/// The chord (x −500..500, z −100..0) and the braces (x 0..400, z `brace`), all 100 wide with
/// 10 mm corners and a 260 mm reach, each section as deep as its z span.
fn measured(brace: (f64, f64)) -> Vec<Measured> {
    let body = |x: (f64, f64), z: (f64, f64)| Measured {
        lo: v(x.0, -50.0, z.0),
        hi: v(x.1, 50.0, z.1),
        width: 100.0,
        height: z.1 - z.0,
        outer_radius: 10.0,
        wall: 5.0,
        reach: 260.0,
    };
    vec![body((-500.0, 500.0), (-100.0, 0.0)), body((0.0, 400.0), brace), body((0.0, 400.0), brace)]
}

const PLAIN: Settings =
    Settings { edges: Edges::Straight, setback: 0.0, cutback: 0.0, thickness: 10.0, sides: Sides::One, holes: None, fit_holes: None };

const HOLES: HoleSettings = HoleSettings { d0: 22.0, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One };

fn area(r: &Region2) -> f64 {
    r.outer.signed_area() + r.holes.iter().map(|h| h.signed_area()).sum::<f64>()
}

/// The area of member `i`'s kernel packer pieces under the plate of `ms` for `gaps`, and their
/// count.
fn packer_area(ms: &[kj::Member], i: usize, gaps: &[f64]) -> (f64, usize) {
    let boundary = kj::outline(ms, &STRAIGHT).unwrap().boundary;
    let ps = kj::packer_region(ms, i, gaps, &boundary).unwrap();
    let total = ps.iter().map(|p| p.signed_area()).sum();
    (total, ps.len())
}

/// `slab`'s plane is the face's moved to `z`, and it extrudes `from..to`.
fn assert_slab(slab: &Slab, z: f64, from: f64, to: f64) {
    let o = slab.plane.origin;
    assert!(o.x.abs() < 1e-9 && o.y.abs() < 1e-9 && (o.z - z).abs() < 1e-9, "{slab:?}");
    assert_eq!((slab.plane.x, slab.plane.y), (face().x, face().y));
    assert_eq!((slab.from, slab.to), (from, to), "{slab:?}");
}

/// The kernel's layout members of `k_joint` with `measured`'s sizes.
fn members(j: &Joint) -> Vec<kj::Member> {
    j.axes
        .iter()
        .map(|a| kj::Member { dir: a.dir, side: 0.0, width: 100.0, flat: 80.0, through: a.through, start: 0.0, ends: None, reach: 260.0 })
        .collect()
}

const STRAIGHT: kj::OutlineSpec = kj::OutlineSpec { edges: Edges::Straight, setback: 0.0, cutback: 0.0 };

#[test]
fn k_joint_one_plate() {
    let l = layout(&k_joint(), &measured((-100.0, 0.0)), &PLAIN).unwrap();
    assert_eq!(l.plates.len(), 1, "{l:?}");
    let plate = &l.plates[0];
    assert_slab(plate, 0.0, 0.0, 10.0);
    assert!(plate.region.holes.is_empty());
    let s = area(&plate.region);
    assert!((s - 103792.8066).abs() < 1e-3, "{s} vs 103792.8066");
    assert!(l.packers.is_empty(), "{l:?}");
    assert!(l.notes.is_empty() && l.short.is_empty(), "{l:?}");
    assert_eq!(l.reaches, [260.0; 3]);
}

#[test]
fn smaller_braces_get_packers() {
    let j = k_joint();
    let l = layout(&j, &measured((-90.0, -10.0)), &PLAIN).unwrap();
    assert_eq!(l.plates.len(), 1, "{l:?}");
    assert_slab(&l.plates[0], 0.0, 0.0, 10.0);
    // One slab per brace, its kernel pieces merged.
    assert_eq!(l.packers.len(), 2, "{l:?}");
    let ms = members(&j);
    let gaps = [0.0, 10.0, 10.0];
    for (&(i, ref slab), want) in l.packers.iter().zip([1, 2]) {
        assert_eq!(i, want);
        assert_slab(slab, 0.0, -10.0, 0.0);
        let (want, _) = packer_area(&ms, i, &gaps);
        let s = area(&slab.region);
        assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    }
    // Equal gaps: the first brace keeps its whole band on the plate, the second loses the
    // diamond they share past the chord, so the two packers don't overlap.
    let (whole, _) = packer_area(&ms, 1, &[0.0, 10.0, 20.0]);
    let (a, b) = (area(&l.packers[0].1.region), area(&l.packers[1].1.region));
    assert!((a - whole).abs() < 1e-3, "{a} vs {whole}");
    assert!(b < a - 1.0, "{b} vs {a}");
    let union = planar_regions_boolean(&[l.packers[0].1.region.clone()], &[l.packers[1].1.region.clone()], BooleanOp::Union, 1e-7).unwrap();
    let u: f64 = union.iter().map(area).sum();
    assert!((u - (a + b)).abs() < 1e-3, "{u} vs {}", a + b);
}

#[test]
fn chord_packer_round_a_branch_is_one_slab() {
    // A T: the chord 80 deep (top -10), a 100 deep branch from J along y on top of it.
    let lines = [(v(-500.0, 0.0, 0.0), v(500.0, 0.0, 0.0)), (v(0.0, 0.0, 0.0), v(0.0, 300.0, 0.0))];
    let j = joint(&face(), &lines).unwrap();
    let mut ms = measured((-100.0, 0.0));
    ms.truncate(2);
    ms[0].lo.z = -90.0;
    ms[0].hi.z = -10.0;
    ms[0].height = 80.0;
    let l = layout(&j, &ms, &PLAIN).unwrap();
    // The kernel's three pieces (either side of the branch and behind its start) touch: one slab.
    let (_, pieces) = packer_area(&members(&j), 0, &[10.0, 0.0]);
    assert_eq!(pieces, 3);
    assert_eq!(l.packers.len(), 1, "{l:?}");
    let (i, slab) = &l.packers[0];
    assert_eq!(*i, 0);
    assert_slab(slab, 0.0, -10.0, 0.0);
    // The chord's band on the plate less the branch's 100 x 50 on it (stage 1's
    // `chord_packer_goes_round_a_deeper_branch`).
    let want = 52000.0 - 2.0 * (260.0 / 310.0) * 5000.0 - 5000.0;
    let s = area(&slab.region);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
}

#[test]
fn both_sides_get_far_packers() {
    let settings = Settings { sides: Sides::Both, ..PLAIN };
    let l = layout(&k_joint(), &measured((-90.0, -10.0)), &settings).unwrap();
    assert_eq!(l.plates.len(), 2, "{l:?}");
    assert_slab(&l.plates[1], -100.0, -10.0, 0.0);
    let members = |ps: &[(usize, Slab)]| ps.iter().map(|(i, _)| *i).collect::<Vec<_>>();
    assert_eq!(members(&l.packers), [1, 2]);
    assert_eq!(members(&l.far_packers), [1, 2]);
    for (_, slab) in &l.packers {
        assert_slab(slab, 0.0, -10.0, 0.0);
    }
    for (_, slab) in &l.far_packers {
        assert_slab(slab, 0.0, -100.0, -90.0);
    }
    for (near, far) in l.packers.iter().zip(&l.far_packers) {
        assert_eq!(near.1.region, far.1.region);
    }
    assert!(l.thin.is_empty() && l.far_thin.is_empty(), "{l:?}");
    // One side: nothing on the far side.
    let l = layout(&k_joint(), &measured((-90.0, -10.0)), &PLAIN).unwrap();
    assert!(l.far_packers.is_empty() && l.far_thin.is_empty(), "{l:?}");
}

/// Gaps under 0.5 mm get no packer and are listed, near and far; flush faces aren't.
#[test]
fn thin_gaps_are_listed_not_packed() {
    let settings = Settings { sides: Sides::Both, ..PLAIN };
    let mut ms = measured((-99.8, -0.3));
    // The second brace: flush on top but for bound noise, 0.2 mm short underneath.
    ms[2].hi.z = -1e-9;
    ms[2].height = 99.8 - 1e-9;
    let l = layout(&k_joint(), &ms, &settings).unwrap();
    assert!(l.packers.is_empty() && l.far_packers.is_empty(), "{l:?}");
    assert_eq!(l.thin.len(), 1, "{l:?}");
    assert_eq!(l.thin[0].0, 1);
    assert!((l.thin[0].1 - 0.3).abs() < 1e-12, "{l:?}");
    let far: Vec<usize> = l.far_thin.iter().map(|t| t.0).collect();
    assert_eq!(far, [1, 2]);
    assert!((l.far_thin[0].1 - 0.2).abs() < 1e-12, "{l:?}");
    // A member turned about its axis: bounds wider than its section.
    let mut ms = measured((-100.0, 0.0));
    ms[1].lo.y = -70.0;
    ms[1].hi.y = 70.0;
    let e = layout(&k_joint(), &ms, &PLAIN).unwrap_err();
    assert!(e.to_string().contains("turned off square"), "{e}");
}

#[test]
fn packers_lose_the_hole_circles() {
    let j = k_joint();
    let settings = Settings { holes: Some(HOLES), ..PLAIN };
    let l = layout(&j, &measured((-90.0, -10.0)), &settings).unwrap();
    assert_eq!(l.packers.len(), 2, "{l:?}");
    let ms = members(&j);
    let boundary = kj::outline(&ms, &STRAIGHT).unwrap().boundary;
    let spec = kj::HoleSpec { d0: 22.0, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: kj::Band::Flat };
    let hs = kj::holes(&ms, &boundary, &spec).unwrap();
    for (i, slab) in &l.packers {
        // A brace's holes sit on its axis, 30 mm clear of the other members: wholly in its packer.
        let n = hs.iter().filter(|h| h.member == *i).count();
        assert!(n > 0, "{hs:?}");
        assert_eq!(slab.region.holes.len(), n, "{slab:?}");
        let (piece, _) = packer_area(&ms, *i, &[0.0, 10.0, 10.0]);
        let want = piece - n as f64 * PI * 11.0 * 11.0;
        let s = area(&slab.region);
        assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    }
}

#[test]
fn both_sides_and_holes() {
    let settings = Settings { sides: Sides::Both, holes: Some(HOLES), ..PLAIN };
    let l = layout(&k_joint(), &measured((-100.0, 0.0)), &settings).unwrap();
    assert_eq!(l.plates.len(), 2, "{l:?}");
    let (near, far) = (&l.plates[0], &l.plates[1]);
    assert_slab(near, 0.0, 0.0, 10.0);
    assert_eq!(near.region.holes.len(), 12);
    assert_slab(far, -100.0, -10.0, 0.0);
    assert_eq!(far.region, near.region);
    assert!(l.packers.is_empty(), "{l:?}");
}

/// The kernel's hole centres on `k_joint`'s plate (`HOLES`, no set-back).
fn k_holes(j: &Joint) -> Vec<kj::Hole> {
    let ms = members(j);
    let boundary = kj::outline(&ms, &STRAIGHT).unwrap().boundary;
    let spec = kj::HoleSpec { d0: 22.0, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: kj::Band::Flat };
    kj::holes(&ms, &boundary, &spec).unwrap()
}

#[test]
fn holes_come_with_their_axes_and_depths() {
    let j = k_joint();
    let both = Settings { sides: Sides::Both, holes: Some(HOLES), ..PLAIN };
    let l = layout(&j, &measured((-100.0, 0.0)), &both).unwrap();
    let hs = k_holes(&j);
    assert_eq!(l.holes.len(), hs.len());
    for (c, h) in l.holes.iter().zip(&hs) {
        assert_eq!(c.member, h.member);
        // On the plate's outer face: the face z = 0 plus the 10 mm plate.
        let o = c.origin;
        assert!((o.x - h.at.x).abs() < 1e-9 && (o.y - h.at.y).abs() < 1e-9 && (o.z - 10.0).abs() < 1e-9, "{c:?}");
        assert_eq!(c.dir, v(0.0, 0.0, -1.0));
        assert_eq!(c.plate, (0.0, 10.0));
        assert_eq!(c.far_plate, Some((110.0, 120.0)));
        assert_eq!((c.near_wall, c.far_wall), ((10.0, 15.0), (105.0, 110.0)));
    }
    // One side, braces under 10 mm packers: no far plate, their walls 10 deeper and 20 higher.
    let one = Settings { holes: Some(HOLES), ..PLAIN };
    let l = layout(&j, &measured((-90.0, -10.0)), &one).unwrap();
    assert_eq!(l.holes.len(), hs.len());
    for c in &l.holes {
        assert_eq!(c.far_plate, None);
        let want = if c.member == 0 { ((10.0, 15.0), (105.0, 110.0)) } else { ((20.0, 25.0), (95.0, 100.0)) };
        assert_eq!((c.near_wall, c.far_wall), want, "{c:?}");
    }
    // A point on a 5 mm bore half way through the near wall, and the kernel's refusal of a bore
    // of no radius.
    let c = l.holes[0];
    let p = bore_point(&c, 5.0, c.near_wall).unwrap();
    let (dx, dy) = (p.x - c.origin.x, p.y - c.origin.y);
    assert!((p.z - (10.0 - 12.5)).abs() < 1e-9 && (dx * dx + dy * dy - 25.0).abs() < 1e-9, "{p:?}");
    assert!(matches!(bore_point(&c, 0.0, c.near_wall), Err(Error::Refused { .. })));
    // No holes, none to cut; a wall over half the member's depth is the kernel's refusal.
    let l = layout(&j, &measured((-100.0, 0.0)), &PLAIN).unwrap();
    assert!(l.holes.is_empty(), "{l:?}");
    let mut ms = measured((-100.0, 0.0));
    ms[1].wall = 60.0;
    let e = layout(&j, &ms, &PLAIN).unwrap_err();
    assert!(e.to_string().contains("within half its member's depth"), "{e}");
}

#[test]
fn fit_holes_sets_the_reaches() {
    let settings = Settings { setback: 8.0, cutback: 15.0, holes: Some(HOLES), fit_holes: Some(3), ..PLAIN };
    let l = layout(&k_joint(), &measured((-100.0, 0.0)), &settings).unwrap();
    assert_eq!(l.reaches.len(), 3, "{l:?}");
    for (g, w) in l.reaches.iter().zip([100.0, 320.0, 320.0]) {
        assert!((g - w).abs() < 1e-3, "{:?}", l.reaches);
    }
    assert!(l.short.is_empty(), "{l:?}");
    // The plate is built to the fitted reaches, not the measured 260: three holes a member, and
    // the braces' corners 60 mm farther out.
    let top = |r: &Region2| {
        let ys = r.outer.segs.iter().filter_map(|s| match *s {
            cad_values::Seg2::Line { a, .. } => Some(a.y),
            _ => None,
        });
        ys.fold(f64::NEG_INFINITY, f64::max)
    };
    let typed = layout(&k_joint(), &measured((-100.0, 0.0)), &Settings { fit_holes: None, ..settings }).unwrap();
    let (fitted, typed) = (&l.plates[0].region, &typed.plates[0].region);
    assert_eq!(fitted.holes.len(), 9, "{fitted:?}");
    assert_ne!(typed.holes.len(), 9, "{typed:?}");
    assert!(top(fitted) > top(typed) + 40.0, "{} vs {}", top(fitted), top(typed));
}

/// A branch shorter than the reach gets no packer past its end: a T whose lower branch runs
/// 50 to 170 along y under a 260 mm reach.
/// A chord along x and a branch along y whose body runs only from 50 to 170, 10 mm under the plate.
fn short_branch() -> (Joint, Vec<Measured>) {
    let lines = [(v(-500.0, 0.0, 0.0), v(500.0, 0.0, 0.0)), (v(0.0, 0.0, 0.0), v(0.0, 300.0, 0.0))];
    let mut ms = measured((-90.0, -10.0));
    ms.truncate(2);
    ms[1].lo.x = 50.0;
    ms[1].hi.x = 170.0;
    (joint(&face(), &lines).unwrap(), ms)
}

/// The branch's hole centres along it: those off the chord's width.
fn branch_holes(l: &Layout) -> Vec<f64> {
    let centre = |h: &Loop2| h.segs.iter().find_map(|s| if let cad_values::Seg2::Arc { center, .. } = s { Some(center.y) } else { None });
    l.plates[0].region.holes.iter().map(|h| centre(h).unwrap()).filter(|y| *y > 50.0).collect()
}

#[test]
fn a_short_branchs_holes_stop_at_its_end() {
    let (j, ms) = short_branch();
    let l = layout(&j, &ms, &Settings { holes: Some(HOLES), ..PLAIN }).unwrap();
    let ys = branch_holes(&l);
    assert!(!ys.is_empty() && ys.iter().all(|y| *y <= 170.0 - HOLES.edge + 1e-6), "{ys:?}");

    // Three holes don't fit on it: it is short, and the plate doesn't run on past it.
    let l = layout(&j, &ms, &Settings { holes: Some(HOLES), fit_holes: Some(3), ..PLAIN }).unwrap();
    let ys = branch_holes(&l);
    assert!(ys.len() < 3 && ys.iter().all(|y| *y <= 170.0 - HOLES.edge + 1e-6), "{ys:?}");
    assert_eq!(l.short, [1], "{l:?}");
    assert_eq!(l.reaches[1], 170.0, "{l:?}");
}

/// A chord's holes stop at both its ends.
#[test]
fn a_short_chords_holes_stop_at_its_ends() {
    let mut ms = measured((-100.0, 0.0));
    (ms[0].lo.x, ms[0].hi.x) = (-120.0, 200.0);
    let l = layout(&k_joint(), &ms, &Settings { holes: Some(HOLES), ..PLAIN }).unwrap();
    let arc = |h: &Loop2| h.segs.iter().find_map(|s| if let cad_values::Seg2::Arc { center, .. } = s { Some(*center) } else { None });
    let xs: Vec<f64> = l.plates[0].region.holes.iter().map(|h| arc(h).unwrap()).filter(|c| c.y.abs() < 1e-6).map(|c| c.x).collect();
    assert!(xs.len() > 1 && xs.iter().all(|x| (-90.0 - 1e-6..=170.0 + 1e-6).contains(x)), "{xs:?}");
}

#[test]
fn a_short_branch_packer_stops_at_its_end() {
    let (j, ms) = short_branch();
    let l = layout(&j, &ms, &PLAIN).unwrap();
    assert!(!l.packers.is_empty(), "{l:?}");
    for (i, slab) in &l.packers {
        assert_eq!(*i, 1);
        for s in &slab.region.outer.segs {
            let cad_values::Seg2::Line { a, b } = *s else { panic!("{s:?}") };
            assert!(a.y <= 170.0 + 1e-6 && b.y <= 170.0 + 1e-6, "{slab:?}");
        }
    }
}

#[test]
fn refusals_name_the_recipe() {
    let j = k_joint();
    let refused = |e: Error<_>| matches!(e, Error::Refused(_));
    // One body short, a plate of no thickness, a hole count with no holes or of 0, and a body
    // bound that is not finite (the kernel's refusal).
    let two = &measured((-100.0, 0.0))[..2];
    assert!(refused(layout(&j, two, &PLAIN).unwrap_err()));
    let flat = Settings { thickness: 0.0, ..PLAIN };
    assert!(refused(layout(&j, &measured((-100.0, 0.0)), &flat).unwrap_err()));
    let fit = Settings { fit_holes: Some(2), ..PLAIN };
    assert!(refused(layout(&j, &measured((-100.0, 0.0)), &fit).unwrap_err()));
    let none = Settings { holes: Some(HOLES), fit_holes: Some(0), ..PLAIN };
    assert!(refused(layout(&j, &measured((-100.0, 0.0)), &none).unwrap_err()));
    assert!(refused(layout(&j, &measured((f64::NAN, 0.0)), &PLAIN).unwrap_err()));
    assert!(refused(joint(&face(), &[(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0))]).unwrap_err()));
}

/// A hole wider than a member's flat face (100 wide, 10 mm corners: 80) leaves that member
/// without holes and the plate built, as before members were drilled; one as wide as the flat
/// still goes on its centre line (at a pitch and edge distances it fits).
#[test]
fn a_hole_as_wide_as_the_flat_leaves_that_member_bare() {
    let at = |d0: f64| Settings { holes: Some(HoleSettings { d0, pitch: 100.0, edge: 50.0, end_clear: 50.0, ..HOLES }), ..PLAIN };
    let l = layout(&k_joint(), &measured((-100.0, 0.0)), &at(80.01)).unwrap();
    assert_eq!(l.bare, [0, 1, 2], "{l:?}");
    assert!(l.holes.is_empty() && !l.plates.is_empty(), "{l:?}");
    let l = layout(&k_joint(), &measured((-100.0, 0.0)), &at(80.0)).unwrap();
    assert!(!l.holes.is_empty(), "{l:?}");
}

#[test]
fn find_joints_maps_the_k_joint() {
    // The K joint's lines 50 below the face, and a top line joining the braces' far ends.
    let low = |ax: f64, ay: f64, bx: f64, by: f64| (v(ax, ay, -50.0), v(bx, by, -50.0));
    let lines = [low(-500.0, 0.0, 500.0, 0.0), low(0.0, 0.0, 300.0, 300.0), low(0.0, 0.0, -300.0, 300.0), low(-300.0, 300.0, 300.0, 300.0)];
    let got = find_joints(&face(), &lines, 100.0, v(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(got, [vec![0, 1, 2], vec![1, 3], vec![2, 3]]);
    let refused = |e: solidcraft_feature_frames::ops::frame_joint_plate::Error| matches!(e, Error::Refused(_));
    assert!(refused(find_joints(&face(), &lines, f64::NAN, v(0.0, 0.0, 0.0)).unwrap_err()));
}

/// Staggered lines 36 apart at pitch 54: neighbouring holes are √(36² + 27²) = 45 apart.
#[test]
fn stagger_pair_is_the_distance_between_the_lines_holes() {
    assert_eq!(stagger_pair(36.0, 54.0), 45.0);
}

/// Neighbouring holes 45 apart at pitch 54 need lines √(45² − 27²) = 36 apart; a half pitch of 50
/// already past a pair of 45 needs none.
#[test]
fn stagger_gauge_is_the_inverse_of_the_pair() {
    assert_eq!(stagger_gauge(45.0, 54.0), 36.0);
    assert_eq!(stagger_gauge(45.0, 100.0), 0.0);
}
