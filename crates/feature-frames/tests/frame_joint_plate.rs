//! The joint plate recipe (`frame_joint_plate`): which plates and packers a joint gets, the planes
//! they sit on and the ranges they extrude over, and the reaches hole fitting chooses. The layout
//! itself is `joint_plate`'s, on `cad_geom::plate_layout`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_frames::frames_api::JointPlateFailure as Error;
use solidcraft_feature_frames::joint_plate as kj;
use solidcraft_feature_frames::ops::frame_joint_plate::{
    Band, BevelFace, BevelSettings, BevelTool, Edges, HoleSettings, Joint, Layout, Lines, Measured, Settings, Sides, Slab, bore_point, find_joints,
    joint, layout, stagger_gauge, stagger_pair,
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
        faces: Vec::new(),
    };
    vec![body((-500.0, 500.0), (-100.0, 0.0)), body((0.0, 400.0), brace), body((0.0, 400.0), brace)]
}

const PLAIN: Settings = Settings {
    edges: Edges::Straight,
    setback: 0.0,
    cutback: 0.0,
    sharp_corner_angle: 0.0,
    sharp_corner_cutback: 0.0,
    thickness: 10.0,
    sides: Sides::One,
    holes: None,
    fit_holes: None,
    bevel: None,
};

const HOLES: HoleSettings =
    HoleSettings { d0: 22.0, member_d0: None, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: Band::Flat, pilot_depth: None };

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
        .map(|a| kj::Member { dir: a.dir, side: 0.0, width: 100.0, flat: 80.0, through: a.through, start: 0.0, reach: 260.0, ends: None })
        .collect()
}

const STRAIGHT: kj::OutlineSpec = kj::OutlineSpec { edges: Edges::Straight, setback: 0.0, cutback: 0.0, sharp_angle: 0.0, sharp_cutback: 0.0 };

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
    let spec = kj::HoleSpec { d0: 22.0, member_d0: None, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: Band::Flat };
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
    let spec = kj::HoleSpec { d0: 22.0, member_d0: None, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: Band::Flat };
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

/// `k_joint`'s members as solid bars: a 100 x 100 chord (z -100..0) and 80 x 80 braces centred
/// on it (z -90..-10), square-cornered, each wall its whole depth.
fn bars() -> Vec<Measured> {
    let bar = |x: (f64, f64), side: f64| Measured {
        lo: v(x.0, -0.5 * side, -50.0 - 0.5 * side),
        hi: v(x.1, 0.5 * side, -50.0 + 0.5 * side),
        width: side,
        height: side,
        outer_radius: 0.0,
        wall: side,
        reach: 260.0,
        faces: Vec::new(),
    };
    vec![bar((-500.0, 500.0), 100.0), bar((0.0, 400.0), 80.0), bar((0.0, 400.0), 80.0)]
}

/// Each hole's (member, offset across its member's axis), from its origin on the plate.
fn across(j: &Joint, l: &solidcraft_feature_frames::ops::frame_joint_plate::Layout) -> Vec<(usize, f64)> {
    l.holes
        .iter()
        .map(|c| {
            let d = j.axes.get(c.member).unwrap().dir;
            (c.member, c.origin.y * d.x - c.origin.x * d.y)
        })
        .collect()
}

#[test]
fn the_timber_band_keeps_holes_off_the_sides() {
    let j = k_joint();
    let at = |gauge: f64, band: Band| Settings {
        holes: Some(HoleSettings { edge: 15.0, lines: Lines::Two { gauge, staggered: false }, band, ..HOLES }),
        ..PLAIN
    };
    // On the flat face (all 80 of a square bar's), lines 25 off the axis fit the braces.
    let l = layout(&j, &bars(), &at(50.0, Band::Flat)).unwrap();
    let flat = across(&j, &l);
    assert!(flat.iter().any(|&(m, a)| m > 0 && (a.abs() - 25.0).abs() < 1e-9), "{flat:?}");
    // 18 in from the sides: the braces' holes stay within 40 - 18 = 22 of the axis, so lines 25
    // off it go on the chord (within 32) only, and lines 22 off it go on the braces too.
    let l = layout(&j, &bars(), &at(50.0, Band::WholeLess(18.0))).unwrap();
    let off = across(&j, &l);
    assert!(!off.is_empty() && off.iter().all(|&(m, a)| m == 0 && (a.abs() - 25.0).abs() < 1e-9), "{off:?}");
    let l = layout(&j, &bars(), &at(44.0, Band::WholeLess(18.0))).unwrap();
    let on = across(&j, &l);
    assert!(on.iter().any(|&(m, _)| m > 0), "{on:?}");
    assert!(on.iter().all(|&(_, a)| (a.abs() - 22.0).abs() < 1e-9), "{on:?}");
    // A side distance over half the braces' 80 is refused by name; half of it puts holes on the axis.
    let e = layout(&j, &bars(), &at(44.0, Band::WholeLess(40.5))).unwrap_err();
    assert!(matches!(&e, Error::Refused(_)) && e.to_string().contains("a side distance over half a member's width"), "{e}");
    let one = Settings { holes: Some(HoleSettings { edge: 15.0, band: Band::WholeLess(40.0), ..HOLES }), ..PLAIN };
    let l = layout(&j, &bars(), &one).unwrap();
    let centred = across(&j, &l);
    assert!(centred.iter().any(|&(m, a)| m > 0 && a.abs() < 1e-9), "{centred:?}");
    // A side distance not finite or under half the 22 mm hole would let a hole break out.
    for x in [10.9, 0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let e = layout(&j, &bars(), &at(44.0, Band::WholeLess(x))).unwrap_err();
        assert!(e.to_string().contains("a side distance not finite or under half the hole's diameter"), "{x}: {e}");
    }
    assert!(layout(&j, &bars(), &at(44.0, Band::WholeLess(11.0))).is_ok());
}

#[test]
fn solid_bars_pass_their_pilots() {
    let j = k_joint();
    let pilot = |depth: f64| Settings { sides: Sides::Both, holes: Some(HoleSettings { pilot_depth: Some(depth), ..HOLES }), ..PLAIN };
    let l = layout(&j, &bars(), &pilot(30.0)).unwrap();
    assert!(!l.holes.is_empty(), "{l:?}");
    for c in &l.holes {
        // Under the 10 mm plate, the chord spans 10..110 and the braces (under packers) 20..100.
        let (top, bottom) = if c.member == 0 { (10.0, 110.0) } else { (20.0, 100.0) };
        assert_eq!((c.near_wall, c.far_wall), ((top, bottom), (top, bottom)), "{c:?}");
        assert_eq!(c.pilot, Some((top, top + 30.0)), "{c:?}");
        assert_eq!(c.far_pilot, Some((bottom - 30.0, bottom)), "{c:?}");
    }
    // Without a pilot depth, none; pilots meeting in the 80 mm braces are the kernel's refusal.
    let l = layout(&j, &bars(), &Settings { holes: Some(HOLES), ..pilot(30.0) }).unwrap();
    assert!(l.holes.iter().all(|c| c.pilot.is_none() && c.far_pilot.is_none()));
    let e = layout(&j, &bars(), &pilot(40.0)).unwrap_err();
    assert!(e.to_string().contains("would meet"), "{e}");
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

/// `p` is `want` (in the plate's plane) at height `z`.
fn assert_at(p: Vec3, want: Vec2, z: f64) {
    assert!((p.x - want.x).abs() < 1e-9 && (p.y - want.y).abs() < 1e-9 && (p.z - z).abs() < 1e-9, "{p:?} vs {want:?} at {z}");
}

/// The kernel's frame of the members' top face moved to `z`.
fn frame_at(z: f64) -> kj::Frame {
    kj::Frame::from_plane(&Plane { origin: v(0.0, 0.0, z), ..face() })
}

#[test]
fn layout_gives_the_edge_runs_on_each_plate() {
    let j = k_joint();
    let ms = members(&j);
    let boundary = kj::outline(&ms, &STRAIGHT).unwrap().boundary;
    let kernel = kj::edge_runs(&ms, &boundary).unwrap();
    let n = kernel.runs.len();
    assert!(n > 1, "{kernel:?}");
    // One side: the kernel's runs on plate 0, at its underside z = 0, on no one member.
    let l = layout(&j, &measured((-100.0, 0.0)), &PLAIN).unwrap();
    assert_eq!(l.edges.len(), n, "{l:?}");
    let total: f64 = l.edges.iter().map(|r| r.length).sum();
    let want: f64 = kernel.runs.iter().map(|r| r.length).sum();
    assert_eq!(total, want);
    assert_eq!(l.edge_per_member, kernel.per_member);
    for (r, k) in l.edges.iter().zip(&kernel.runs) {
        assert_eq!((r.plate, r.member, r.length), (0, None, k.length));
        // Straight pieces: each one's start, then the last one's end.
        let ends: Vec<_> = k.segs.iter().map(Seg2::start).collect();
        let last = k.segs.last().unwrap().end();
        assert_eq!(r.points.len(), ends.len() + 1, "{r:?}");
        for (&p, &w) in r.points.iter().zip(ends.iter().chain([&last])) {
            assert_at(p, w, 0.0);
        }
    }
    // The outline's edge points: one in each edge of the outer face, z = 10.
    assert_eq!(l.outline_points.len(), 1, "{l:?}");
    let (plate, points) = &l.outline_points[0];
    assert_eq!((*plate, points.len()), (0, boundary.segs.len()));
    for (&p, s) in points.iter().zip(&boundary.segs) {
        assert_at(p, s.point_at(0.5), 10.0);
    }
    // Both sides: the same runs on plate 1 at its face against the members, z = -100, and its
    // outline points on its outer face, z = -110.
    let both = Settings { sides: Sides::Both, ..PLAIN };
    let l2 = layout(&j, &measured((-100.0, 0.0)), &both).unwrap();
    assert_eq!(l2.edges.len(), 2 * n, "{l2:?}");
    let (near, far) = l2.edges.split_at(n);
    assert_eq!(near, &l.edges[..]);
    for (a, b) in near.iter().zip(far) {
        assert_eq!((b.plate, b.member, b.length), (1, None, a.length));
        assert_eq!(a.points.len(), b.points.len());
        for (p, q) in a.points.iter().zip(&b.points) {
            assert_at(*q, Vec2::new(p.x, p.y), -100.0);
        }
    }
    assert_eq!(l2.edge_per_member, kernel.per_member);
    assert_eq!(l2.outline_points.len(), 2, "{l2:?}");
    let (plate, points) = &l2.outline_points[1];
    assert_eq!((*plate, points.len()), (1, boundary.segs.len()));
    for (&p, s) in points.iter().zip(&boundary.segs) {
        assert_at(p, s.point_at(0.5), -110.0);
    }
}

#[test]
fn layout_gives_the_overhang_runs_on_a_narrow_member() {
    // Braces 80 deep (z -90..-10) under 10 mm packers: their side edges under the overhang are
    // drawn at their own faces, -10 under the near plate and -90 over the far one; the chord's
    // at 0 and -100.
    let j = k_joint();
    let ms = members(&j);
    let boundary = kj::outline(&ms, &STRAIGHT).unwrap().boundary;
    let kernel = kj::overhang_runs(&ms, &boundary).unwrap();
    let n = kernel.len();
    let both = Settings { sides: Sides::Both, ..PLAIN };
    let l = layout(&j, &measured((-90.0, -10.0)), &both).unwrap();
    assert_eq!(l.overhangs.len(), 2 * n, "{l:?}");
    let sides = [(0, [0.0, -10.0, -10.0]), (1, [-100.0, -90.0, -90.0])];
    for (runs, (plate, faces)) in l.overhangs.chunks(n).zip(sides) {
        for (r, k) in runs.iter().zip(&kernel) {
            assert_eq!((r.plate, r.member, r.length), (plate, Some(k.member), k.length));
            assert_eq!(r.points.len(), 2, "{r:?}");
            for (&p, w) in r.points.iter().zip([k.seg.start(), k.seg.end()]) {
                assert_at(p, w, faces[k.member]);
            }
        }
    }
    // The first brace (at 45 degrees, 100 wide) is narrower than the plate: one run along each of
    // its side edges, 50 either side of its axis.
    let brace: Vec<_> = l.overhangs[..n].iter().filter(|r| r.member == Some(1)).collect();
    assert_eq!(brace.len(), 2, "{brace:?}");
    let mut offsets: Vec<f64> = brace
        .iter()
        .map(|r| {
            let across: Vec<f64> = r.points.iter().map(|p| (p.y - p.x) * FRAC_1_SQRT_2).collect();
            assert!((across[0] - across[1]).abs() < 1e-9, "{r:?}");
            assert!(r.length > 1.0, "{r:?}");
            across[0]
        })
        .collect();
    offsets.sort_by(f64::total_cmp);
    assert!((offsets[0] + 50.0).abs() < 1e-9 && (offsets[1] - 50.0).abs() < 1e-9, "{offsets:?}");
}

/// The heights of a loft section's triangle in the world, ascending.
fn section_heights(plane: &Plane, l: &Loop2) -> Vec<f64> {
    assert_eq!(l.segs.len(), 3, "{l:?}");
    let mut zs: Vec<f64> = l
        .segs
        .iter()
        .map(|s| {
            let q = s.start();
            plane.origin.z + plane.x.z * q.x + plane.y.z * q.y
        })
        .collect();
    zs.sort_by(f64::total_cmp);
    zs
}

#[test]
fn layout_gives_bevel_tools_only_when_asked() {
    let j = k_joint();
    let ms = measured((-100.0, 0.0));
    let both = Settings { sides: Sides::Both, ..PLAIN };
    // Square edges: no tools.
    assert!(layout(&j, &ms, &both).unwrap().bevels.is_empty());
    let bevel = |land: f64, face: BevelFace| Settings { bevel: Some(BevelSettings { land, angle: PI / 4.0, face }), ..both };
    // The kernel's tools on the near plate's outer face, z = 10.
    let kms = members(&j);
    let boundary = kj::outline(&kms, &STRAIGHT).unwrap().boundary;
    let runs = kj::edge_runs(&kms, &boundary).unwrap().runs;
    let spec = kj::BevelSpec { thickness: 10.0, land: 2.0, angle: PI / 4.0, face: BevelFace::Outer };
    let n = kj::bevel_tools(&frame_at(10.0), &boundary, &runs, &spec).unwrap().len();
    assert!(n > 1);
    // Each plate's triangle, named from its outer face: an outer bevel opens onto z = 10 on the
    // near plate and z = -110 on the far one, leaving the 2 mm land at the face against the
    // members; an inner bevel opens onto that face.
    let cases = [(BevelFace::Outer, [[2.0, 10.0, 10.0], [-110.0, -110.0, -102.0]]), (BevelFace::Inner, [[0.0, 0.0, 8.0], [-108.0, -100.0, -100.0]])];
    let mut tools = Vec::new();
    for (face, want) in cases {
        let l = layout(&j, &ms, &bevel(2.0, face)).unwrap();
        assert_eq!(l.bevels.len(), 2 * n, "{l:?}");
        tools.push(l.bevels.clone());
        for (k, (plate, tool)) in l.bevels.iter().enumerate() {
            assert_eq!(*plate, usize::from(k >= n));
            let BevelTool::Loft { sections } = tool else {
                panic!("a straight edge's tool is a loft: {tool:?}");
            };
            for (plane, triangle) in sections {
                let zs = section_heights(plane, triangle);
                for (z, w) in zs.iter().zip(want[*plate]) {
                    assert!((z - w).abs() < 1e-9, "{face:?} plate {plate}: {zs:?}");
                }
            }
        }
    }
    // The far plate's tools are the near plate's for the other named face (the same kernel face on
    // their frames), moved 110 down: the same axes and triangles, only the origins' z shifted.
    for (named, other) in [(0, 1), (1, 0)] {
        for ((_, far), (_, near)) in tools[named][n..].iter().zip(&tools[other][..n]) {
            let (BevelTool::Loft { sections: f }, BevelTool::Loft { sections: m }) = (far, near) else {
                panic!("lofts: {far:?} {near:?}");
            };
            for ((fp, fl), (mp, ml)) in f.iter().zip(m) {
                assert_eq!((fp.x, fp.y), (mp.x, mp.y));
                assert_eq!(fl, ml);
                let (a, b) = (fp.origin, mp.origin);
                assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.z - (b.z - 110.0)).abs() < 1e-9, "{a:?} vs {b:?}");
            }
        }
    }
    // One side: the near plate's only.
    let one = Settings { sides: Sides::One, ..bevel(2.0, BevelFace::Outer) };
    let l = layout(&j, &ms, &one).unwrap();
    assert_eq!(l.bevels.len(), n);
    assert!(l.bevels.iter().all(|(p, _)| *p == 0));
    // Arc edges, both sides: the kernel's revolves in the record's types, the near plate's on its
    // outer face, the far plate's on its face against the members (z = -100) with the kernel's
    // inner face for an outer bevel.
    let arcs = Settings { edges: Edges::Arc, ..bevel(2.0, BevelFace::Outer) };
    let l = layout(&j, &ms, &arcs).unwrap();
    let spec_arc = kj::OutlineSpec { edges: Edges::Arc, ..STRAIGHT };
    let boundary = kj::outline(&kms, &spec_arc).unwrap().boundary;
    let runs = kj::edge_runs(&kms, &boundary).unwrap().runs;
    let near = kj::bevel_tools(&frame_at(10.0), &boundary, &runs, &spec).unwrap();
    let far_spec = kj::BevelSpec { face: BevelFace::Inner, ..spec };
    let far = kj::bevel_tools(&frame_at(-100.0), &boundary, &runs, &far_spec).unwrap();
    assert_eq!(l.bevels.len(), near.len() + far.len());
    let kernel: Vec<_> = near.iter().map(|t| (0, t)).chain(far.iter().map(|t| (1, t))).collect();
    let mut revolves = [0, 0];
    for ((p, got), (plate, want)) in l.bevels.iter().zip(&kernel) {
        assert_eq!(p, plate);
        if matches!(want, kj::BevelTool::Loft { .. }) {
            assert!(matches!(got, BevelTool::Loft { .. }), "{got:?}");
        }
        if let kj::BevelTool::Revolve { frame, profile, axis, angle } = want {
            revolves[*plate] += 1;
            let BevelTool::Revolve { plane, region, axis_origin, axis_dir, angle: a } = got else {
                panic!("an arc's tool is a revolve: {got:?}");
            };
            assert_eq!(*plane, frame.to_plane());
            assert_eq!(region.outer, *profile);
            assert!(region.holes.is_empty());
            assert_eq!((axis_origin.x, axis_origin.y), (axis.0.x, axis.0.y));
            assert_eq!((axis_dir.x, axis_dir.y), (axis.1.x, axis.1.y));
            assert_eq!(a, angle);
        }
    }
    assert!(revolves[0] > 0 && revolves[0] == revolves[1], "{revolves:?}");
    // A land as thick as the plate is the kernel's refusal.
    let e = layout(&j, &ms, &bevel(10.0, BevelFace::Outer)).unwrap_err();
    assert!(matches!(&e, Error::Refused(_)), "{e}");
}

#[test]
fn layout_contact_areas_match_the_kernel() {
    let j = k_joint();
    let ms = members(&j);
    let boundary = kj::outline(&ms, &STRAIGHT).unwrap().boundary;
    let want: Vec<f64> = (0..3).map(|i| kj::contact_area(&ms, i, &boundary).unwrap()).collect();
    assert!(want.iter().all(|&a| a > 1000.0), "{want:?}");
    let l = layout(&j, &measured((-100.0, 0.0)), &PLAIN).unwrap();
    assert_eq!(l.contact, want);
}
