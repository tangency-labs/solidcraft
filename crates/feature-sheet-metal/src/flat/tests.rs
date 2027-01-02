//! The development's cases, graded against closed forms: bend deductions, neutral lengths,
//! sectors, folds and their inverses (moved with the module from SolidCraft's `crates/feature-sheet-metal`).

// The cases are kept as they were written in SolidCraft.
#![allow(clippy::cast_lossless, clippy::doc_markdown)]
use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

use super::cut_holes;
use super::{
    Anchor, Bend, Corner, CornerRelief, Datum, Development, EdgeFrom, HoleBend, HolePanel, HoleRefusal, Joint, JointKind, JointRefusal, Lap, Panel,
    Refusal, Relief, Rigid2, Rigid3, Rip, RuleRefusal, Sheet, Surface, Tail, Zone, ZoneEnds, develop, flat_hole_masses, fold, hole_masses,
    overlap_across, shared_edge_ways, zone_middle, zones_cross,
};
use cad_values::Vec2;
use cad_values::Vec3;
use cad_values::{Loop2, Region2, Seg2};
use solidcraft_math::Box2;
use solidcraft_math::prelude::*;

const T: f64 = 2.0;
const R: f64 = 2.0;
const K: f64 = 0.5;

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
    Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
}

fn bounds(r: &Region2) -> Box2 {
    super::layout::loop_box(&r.outer)
}

fn near(a: Vec2, b: Vec2) -> bool {
    a.dist(b) < 1e-9
}

fn same_motion(a: &Rigid2, b: &Rigid2) -> bool {
    near(a.point(Vec2::ZERO), b.point(Vec2::ZERO)) && near(a.point(Vec2::X), b.point(Vec2::X))
}

/// The edges of panel `panel`'s flat outline that are joint `joint`'s rip.
fn rip_edges(dev: &Development, panel: usize, joint: usize) -> Vec<Seg2> {
    let Some(Some(flat)) = dev.panels.get(panel) else {
        return Vec::new();
    };
    let loops = std::iter::once(&flat.region.outer).chain(&flat.region.holes);
    loops.zip(&flat.origins).flat_map(|(l, from)| l.segs.iter().zip(from)).filter(|(_, o)| **o == EdgeFrom::Rip(joint)).map(|(s, _)| *s).collect()
}

/// A straight rip along a joint's anchors, `length` long, the sheet turning `turn` across it.
fn rip_along(joint: &Joint, length: f64, turn: f64, lap: Lap) -> JointKind {
    let line = |a: &Anchor| vec![a.origin, a.origin + a.dir * length];
    JointKind::Rip(Rip { edges: (line(&joint.a), line(&joint.b)), curves: (Vec::new(), Vec::new()), turns: vec![turn, turn], lap, source: None })
}

fn bend(angle: f64, datum: Datum, span: (f64, f64)) -> Bend {
    Bend {
        angle,
        radius: R,
        toward_material: true,
        datum,
        length: span.1,
        ends: ZoneEnds { near: span, far: span },
        tails: (Tail::Keep, Tail::Trim),
        relief: (Relief::None, Relief::None),
        k_factor: None,
        keeps_overhang: [[false; 2]; 2],
    }
}

/// An L bracket: a 100 x 60 base whose virtual sharp runs along y = 0, and a 20 mm flange drawn
/// in a chart of its own, turned and shifted so that nothing about its flat place is given
/// away. The flange's material lies on the right of its anchor.
fn bracket(b: Bend) -> Sheet {
    let chart = Rigid2::onto(Vec2::ZERO, Vec2::X, Vec2::new(7.0, -3.0), Vec2::from_angle(1.1)).unwrap_or(Rigid2::IDENTITY);
    Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![
            Panel { name: "base".into(), region: rect(0.0, 0.0, 100.0, 60.0), ..Panel::default() },
            Panel { name: "flange".into(), region: chart.region(&rect(0.0, -20.0, 100.0, 0.0)), ..Panel::default() },
        ],
        joints: vec![Joint {
            a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: 1, origin: chart.point(Vec2::ZERO), dir: chart.vector(Vec2::X) },
            kind: JointKind::Bend(b),
        }],
        corners: Vec::new(),
        cuts: Vec::new(),
    }
}

#[test]
fn a_rigid_motion_maps_every_kind_of_segment_exactly() {
    let m = Rigid2::onto(Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0), Vec2::new(-5.0, 0.5), Vec2::new(-1.0, 2.0)).unwrap_or(Rigid2::IDENTITY);
    let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
    for (i, q) in p.iter_mut().take(5).enumerate() {
        *q = Vec2::new(i as f64, (i * i) as f64 * 0.3);
    }
    let segs = [
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(4.0, 1.0) },
        Seg2::Arc { center: Vec2::new(2.0, -1.0), radius: 3.0, start: 0.4, sweep: -2.2 },
        Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(1.0, 3.0), p2: Vec2::new(4.0, -2.0), p3: Vec2::new(5.0, 1.0) },
        Seg2::Conic { a: Vec2::new(1.0, 0.0), apex: Vec2::new(1.0, 1.0), b: Vec2::new(0.0, 1.0), w: 0.5f64.sqrt() },
        Seg2::Bezier { n: 4, p },
    ];
    for s in &segs {
        for t in [0.0, 0.25, 0.6, 1.0] {
            assert!(near(m.seg(s).point_at(t), m.point(s.point_at(t))), "{s:?} at {t}");
        }
    }
    assert!(same_motion(&m.then(&m.inverse()), &Rigid2::IDENTITY));
    assert!(same_motion(&m.inverse().then(&m), &Rigid2::IDENTITY));
}

/// A 90 degree bend toward the material, anchored at the outer virtual sharp: each panel is
/// set back (R + T) tan 45 = 4 from the sharp, the zone is (pi / 2)(R + K T) wide, and the
/// flat is the outside lengths less the bend deduction 2 x 4 - pi / 2 x 3.
#[test]
fn an_l_bracket_lays_out_with_its_bend_deduction() {
    let sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let ba = FRAC_PI_2 * (R + K * T);
    let Some(Some(flange)) = dev.placements.get(1) else { panic!("the flange is placed: {dev:?}") };
    let Some(region) = sheet.panels.get(1).map(|p| flange.region(&p.region)) else { panic!() };
    // The flange's sharp lands 8 - BA below the base's (the flat frame's y runs into the base).
    let b = bounds(&region);
    assert!((b.max.y - (8.0 - ba)).abs() < 1e-9 && (b.min.y - (8.0 - ba - 20.0)).abs() < 1e-9, "{b:?}");
    assert!(b.min.x.abs() < 1e-9 && (b.max.x - 100.0).abs() < 1e-9, "{b:?}");
    // The whole flat: 60 + 20 less the deduction.
    assert!(((60.0 - b.min.y) - (80.0 - (8.0 - ba))).abs() < 1e-9);
    // The zone runs from the base's tangent line, 4 into the base, BA toward the flange.
    let [zone] = dev.zones.as_slice() else { panic!("one zone: {dev:?}") };
    assert_eq!(zone.joint, 0);
    let z = bounds(&zone.region);
    assert!((z.max.y - 4.0).abs() < 1e-9 && (z.min.y - (4.0 - ba)).abs() < 1e-9 && (zone.region.area() - 100.0 * ba).abs() < 1e-9, "{z:?}");
    // The base loses what lies between its tangent line and the sharp along the zone, and keeps
    // its tail; the flange loses its own along the zone and past both ends.
    let base: Vec<&Region2> = dev.trims.iter().filter(|t| t.panel == 0).map(|t| &t.region).collect();
    let [band] = base.as_slice() else { panic!("one trim of the base: {:?}", dev.trims) };
    let bb = bounds(band);
    assert!((bb.max.y - 4.0).abs() < 1e-9 && bb.min.y < 0.0, "{bb:?}");
    let flange: Vec<&Region2> = dev.trims.iter().filter(|t| t.panel == 1).map(|t| &t.region).collect();
    let [band] = flange.as_slice() else { panic!("one trim of the flange: {:?}", dev.trims) };
    let fb = bounds(band);
    assert!(fb.min.x < 0.0 && fb.max.x > 100.0 && (fb.min.y - (4.0 - ba)).abs() < 1e-9, "{fb:?}");
    assert!(dev.loops.is_empty());
}

/// #32315: a bend with a K-factor of its own lays out by it, whatever the sheet's (0.5 here): the
/// flange's sharp lands 8 - BA below the base's and the zone is BA wide, BA = pi / 2 x (2 + K x 2).
/// A K-factor outside 0 to 1, as a measured bend allowance gives (1.59, or -0.4), lays out the
/// same way. One that leaves no neutral arc (R + K T at 0 or below), or is not finite, is refused.
#[test]
fn a_bend_with_a_k_factor_of_its_own_lays_out_by_it() {
    let own = |k: f64| bracket(Bend { k_factor: Some(k), ..bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)) });
    for k in [0.0, 0.3, 0.9, 1.59, -0.4] {
        let sheet = own(k);
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let ba = FRAC_PI_2 * (R + k * T);
        let Some(Some(flange)) = dev.placements.get(1) else { panic!("K {k}: the flange is placed: {dev:?}") };
        let Some(region) = sheet.panels.get(1).map(|p| flange.region(&p.region)) else { panic!() };
        let b = bounds(&region);
        assert!((b.max.y - (8.0 - ba)).abs() < 1e-9 && (b.min.y - (8.0 - ba - 20.0)).abs() < 1e-9, "K {k}: {b:?}");
        let [zone] = dev.zones.as_slice() else { panic!("K {k}: one zone: {dev:?}") };
        assert!((zone.region.area() - 100.0 * ba).abs() < 1e-9, "K {k}: {}", zone.region.area());
    }
    // The sheet's own K-factor still has to be one: a bend's own does not excuse it.
    for k in [-R / T, -2.0, f64::NAN, f64::INFINITY] {
        let refused = develop(&own(k), &[(0, Rigid2::IDENTITY)]);
        assert_eq!(refused, Err(Refusal::Joint { joint: 0, why: JointRefusal::BendNeutral }), "K {k}");
    }
}

/// Laid out from the flange instead, the base lands where the flange's chart puts it: the two
/// layouts differ by one rigid motion.
#[test]
fn any_panel_can_be_the_root() {
    let sheet = bracket(bend(1.2, Datum::Sharp, (10.0, 90.0)));
    let from_base = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let from_flange = develop(&sheet, &[(1, Rigid2::IDENTITY)]).unwrap_or_default();
    let (Some(Some(flange)), Some(Some(base))) = (from_base.placements.get(1), from_flange.placements.first()) else { panic!() };
    assert!(same_motion(base, &flange.inverse()));
}

/// A hem has no virtual sharp: anchored at its tangent lines, the flange's starts BA past the
/// base's. Anchored at a sharp it is refused.
#[test]
fn a_hem_is_anchored_at_its_tangent_lines() {
    let mut hem = bend(PI, Datum::Tangent, (0.0, 100.0));
    hem.radius = 0.01;
    let sheet = bracket(hem.clone());
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let ba = PI * (0.01 + K * T);
    let Some(Some(flange)) = dev.placements.get(1) else { panic!() };
    let Some(region) = sheet.panels.get(1).map(|p| flange.region(&p.region)) else { panic!() };
    assert!((bounds(&region).max.y + ba).abs() < 1e-9, "{:?}", bounds(&region));
    hem.datum = Datum::Sharp;
    assert!(matches!(develop(&bracket(hem), &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, .. })));
}

/// A torn end: the zone's edge on the flange side ends where the flange's panel does, so the
/// zone is a trapezoid.
#[test]
fn a_torn_end_slants_the_zone() {
    let mut b = bend(FRAC_PI_2, Datum::Sharp, (5.0, 95.0));
    b.ends.far = (0.0, 95.0);
    let dev = develop(&bracket(b), &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let ba = FRAC_PI_2 * (R + K * T);
    let [zone] = dev.zones.as_slice() else { panic!() };
    assert!((zone.region.area() - ba * (90.0 + 95.0) / 2.0).abs() < 1e-9, "{}", zone.region.area());
}

/// A zone that stops short of the base's edge: past it the base keeps its tail, out to its sharp,
/// unless that end is a corner relief, where the base stops at its tangent line.
#[test]
fn a_relieved_end_stops_the_base_at_its_tangent_line() {
    let base_band = |relief: (Relief, Relief)| {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (5.0, 95.0));
        b.relief = relief;
        let dev = develop(&bracket(b), &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let bands: Vec<Box2> = dev.trims.iter().filter(|t| t.panel == 0).map(|t| bounds(&t.region)).collect();
        let [band] = bands.as_slice() else { panic!("one trim of the base: {:?}", dev.trims) };
        (band.min.x, band.max.x)
    };
    let (kept, relieved) = (base_band((Relief::None, Relief::None)), base_band((Relief::Notch, Relief::None)));
    assert!((kept.0 - 5.0).abs() < 1e-9 && (kept.1 - 95.0).abs() < 1e-9, "{kept:?}");
    assert!(relieved.0 < 0.0 && (relieved.1 - 95.0).abs() < 1e-9, "{relieved:?}");
}

/// Four walls of a square tube joined by four bends close a ring: the layout follows three of
/// them and reports how far the fourth is from fitting, since a ring only flattens with a rip.
#[test]
fn a_ring_of_bends_is_reported_not_forced() {
    let wall = |i: usize| Panel { name: format!("wall {i}"), region: rect(0.0, 0.0, 100.0, 40.0), ..Panel::default() };
    let joint = |a: usize, b: usize| Joint {
        a: Anchor { panel: a, origin: Vec2::new(100.0, 40.0), dir: Vec2::new(-1.0, 0.0) },
        b: Anchor { panel: b, origin: Vec2::new(100.0, 0.0), dir: Vec2::new(-1.0, 0.0) },
        kind: JointKind::Bend(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0))),
    };
    let sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: (0..4).map(wall).collect(),
        joints: vec![joint(0, 1), joint(1, 2), joint(2, 3), joint(3, 0)],
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    assert!(dev.placements.iter().all(Option::is_some));
    let [miss] = dev.loops.as_slice() else { panic!("one loop: {:?}", dev.loops) };
    // Laid out from wall 0 both ways round, walls 1 and 2 go one way and wall 3 the other, so
    // the bend between walls 2 and 3 closes the ring: through it, wall 3 would lie four walls
    // and four bends from where the other way put it.
    let step = 40.0 + FRAC_PI_2 * (R + K * T) - 8.0;
    assert!(miss.joint == 2 && (miss.distance - 4.0 * step).abs() < 1e-9 && miss.angle < 1e-12, "{miss:?}");
    let ring_free = Sheet { joints: sheet.joints.iter().take(3).cloned().collect(), ..sheet.clone() };
    assert!(develop(&ring_free, &[(0, Rigid2::IDENTITY)]).unwrap_or_default().loops.is_empty());
}

/// A rip is not followed: its panels are laid out as pieces of their own, the second beside the
/// first, and each loses its cut along the rip.
#[test]
fn a_rip_lays_its_panels_out_apart_and_bad_joints_are_refused() {
    let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    if let Some(j) = sheet.joints.get_mut(0) {
        j.kind = rip_along(j, 100.0, FRAC_PI_2, Lap::Cut(0.5, 0.25));
    }
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    assert_eq!(dev.pieces, vec![vec![0], vec![1]]);
    assert!(dev.zones.is_empty() && dev.loops.is_empty());
    // The flange lies ten thicknesses to the right of the base, level with its lowest edge.
    let (Some(Some(place)), Some(flange)) = (dev.placements.get(1), sheet.panels.get(1)) else { panic!("the flange is laid out: {dev:?}") };
    let fb = bounds(&place.region(&flange.region));
    assert!((fb.min.x - 120.0).abs() < 1e-9 && fb.min.y.abs() < 1e-9, "{fb:?}");
    // The base loses 0.5 along the rip, into its material above y = 0: its edge there is the
    // rip's, and nothing is left to trim.
    assert!(dev.trims.is_empty(), "{:?}", dev.trims);
    let cut = rip_edges(&dev, 0, 0);
    let [Seg2::Line { a, b }] = cut.as_slice() else { panic!("one cut edge: {cut:?}") };
    assert!((a.y - 0.5).abs() < 1e-9 && (b.y - 0.5).abs() < 1e-9 && (a.x - b.x).abs() > 100.0 - 1e-9, "{a:?} {b:?}");
    let Some(Some(base)) = dev.panels.first() else { panic!("the base is laid out") };
    assert!((bounds(&base.region).min.y - 0.5).abs() < 1e-9, "{:?}", bounds(&base.region));
    assert_eq!(develop(&sheet, &[(5, Rigid2::IDENTITY)]), Err(Refusal::NoPanel(5)));
    if let Some(j) = sheet.joints.get_mut(0) {
        j.b.dir = Vec2::new(2.0, 0.0);
    }
    assert!(matches!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, .. })));
}

/// A rip curve with a number that is not finite anywhere in it, not only at its ends, is refused:
/// the rip of `a_rip_lays_its_panels_out_apart_and_bad_joints_are_refused` given, on the base, a
/// cubic from its start to its end whose inner control point is NaN.
#[test]
fn a_rip_curve_not_finite_inside_is_refused() {
    let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    if let Some(j) = sheet.joints.get_mut(0) {
        let mut kind = rip_along(j, 100.0, FRAC_PI_2, Lap::Cut(0.5, 0.25));
        if let JointKind::Rip(rip) = &mut kind {
            let (Some(&p0), Some(&p3)) = (rip.edges.0.first(), rip.edges.0.last()) else { panic!("the rip has its points: {rip:?}") };
            rip.curves.0 = vec![Seg2::Cubic { p0, p1: Vec2::new(f64::NAN, 0.0), p2: p0.lerp(p3, 2.0 / 3.0), p3 }];
        }
        j.kind = kind;
    }
    assert_eq!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::RipNotFinite }));
}

/// A rip whose edge on a panel runs the opposite way to the panel's outline there (its material
/// on the wrong side) is refused as running against the outline (#33844): the rip of
/// `a_rip_lays_its_panels_out_apart_and_bad_joints_are_refused` with its base's points reversed.
#[test]
fn a_rip_against_its_panels_outline_is_refused() {
    let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    if let Some(j) = sheet.joints.get_mut(0) {
        let mut kind = rip_along(j, 100.0, FRAC_PI_2, Lap::Cut(0.5, 0.25));
        if let JointKind::Rip(rip) = &mut kind {
            rip.edges.0.reverse();
        }
        j.kind = kind;
    }
    assert_eq!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::RipAgainstOutline }));
}

/// A cut that took part of a rip's edge out to the rip's line leaves the panel's outline along the
/// line in stretches, and each is cut back on its own; the cut keeps its shape. The base of the
/// rip of `a_rip_lays_its_panels_out_apart_and_bad_joints_are_refused` (cut back 0.5 along y = 0)
/// with a notch 20 wide and 10 deep in that edge, from x `x0`: across the rip's middle (x = 50) or
/// beside it. By hand: the base keeps 6000 − 20 · 10 = 5800 less 0.5 along the 80 of the edge left,
/// 5760; its edges along the rip are two lines at y = 0.5, 80 long in all, and the notch's sides
/// run from y = 0.5 to 10.
#[test]
fn a_rip_cuts_back_each_stretch_of_its_edge_a_cut_left() {
    for x0 in [40.0, 10.0] {
        let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
        if let Some(j) = sheet.joints.get_mut(0) {
            j.kind = rip_along(j, 100.0, FRAC_PI_2, Lap::Cut(0.5, 0.25));
        }
        let pts = [(0.0, 0.0), (x0, 0.0), (x0, 10.0), (x0 + 20.0, 10.0), (x0 + 20.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)];
        if let Some(base) = sheet.panels.get_mut(0) {
            base.region = Region2 { outer: (Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y)))).ccw(), holes: Vec::new() };
        }
        let dev = match develop(&sheet, &[(0, Rigid2::IDENTITY)]) {
            Ok(dev) => dev,
            Err(e) => panic!("notch from {x0}: {e}"),
        };
        let Some(Some(base)) = dev.panels.first() else { panic!("the base is laid out") };
        assert!((base.region.area() - 5760.0).abs() < 1e-9, "notch from {x0}: {}", base.region.area());
        let cut = rip_edges(&dev, 0, 0);
        let on_line = |s: &Seg2| matches!(s, Seg2::Line { a, b } if (a.y - 0.5).abs() < 1e-9 && (b.y - 0.5).abs() < 1e-9);
        let length: f64 = cut.iter().map(Seg2::length).sum();
        assert!(cut.len() == 2 && cut.iter().all(on_line) && (length - 80.0).abs() < 1e-9, "notch from {x0}: {cut:?}");
        let side = |s: &&Seg2| matches!(s, Seg2::Line { a, b } if (a.x - b.x).abs() < 1e-9 && (a.x - x0).abs().min((a.x - x0 - 20.0).abs()) < 1e-9);
        let sides: Vec<&Seg2> = base.region.outer.segs.iter().filter(side).collect();
        assert!(sides.len() == 2 && sides.iter().all(|s| (s.length() - 9.5).abs() < 1e-9), "notch from {x0}: {:?}", base.region.outer.segs);
    }
}

/// A roll `length` long along its axis, turning through `angle` (radians) round it.
fn roll(radius: f64, material_inward: bool, length: f64, angle: f64) -> Panel {
    Panel { name: "roll".into(), surface: Surface::Cylinder { radius, material_inward }, region: rect(0.0, 0.0, length, angle) }
}

/// Panels 100 long whose seams run along x: `a`'s at `ya` with its material below, `b`'s at
/// `yb` with its material above.
fn seam(a: usize, ya: f64, b: usize, yb: f64) -> Joint {
    Joint {
        a: Anchor { panel: a, origin: Vec2::new(100.0, ya), dir: Vec2::new(-1.0, 0.0) },
        b: Anchor { panel: b, origin: Vec2::new(100.0, yb), dir: Vec2::new(-1.0, 0.0) },
        kind: JointKind::Seam,
    }
}

/// A floor, a quarter roll and a wall joined by seams: the roll flattens to its neutral arc's
/// length, a quarter turn at K x T out from the inside of the roll. With the sheet on the inside
/// of the roll the neutral surface lies further out than the sheet; with it on the outside,
/// further in.
#[test]
fn a_roll_flattens_through_its_neutral_surface() {
    let r = 30.0;
    for (inward, neutral_radius) in [(false, r + K * T), (true, r - (1.0 - K) * T)] {
        let sheet = Sheet {
            thickness: T,
            k_factor: K,
            panels: vec![
                Panel { name: "floor".into(), region: rect(0.0, 0.0, 100.0, 40.0), ..Panel::default() },
                roll(r, inward, 100.0, FRAC_PI_2),
                Panel { name: "wall".into(), region: rect(0.0, 0.0, 100.0, 30.0), ..Panel::default() },
            ],
            joints: vec![seam(0, 40.0, 1, 0.0), seam(1, FRAC_PI_2, 2, 0.0)],
            corners: Vec::new(),
            cuts: Vec::new(),
        };
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        assert!(dev.loops.is_empty() && dev.zones.is_empty() && dev.trims.is_empty() && dev.pieces.len() == 1);
        let Some(Some(wall)) = dev.panels.get(2) else { panic!("the wall is laid out: {dev:?}") };
        let flat = bounds(&wall.region).max.y;
        assert!((flat - (40.0 + FRAC_PI_2 * neutral_radius + 30.0)).abs() < 1e-9, "{flat}");
    }
}

/// A cone opened along a ruling flattens to a sector of a ring. Drawn in its parameters
/// (distance from the apex, angle round the axis), the panel is a rectangle: its rulings stay
/// lines, and its circles round the axis become arcs about the apex that keep their sweep
/// (a whole turn times the sine of the half angle) and move by the neutral surface's offset along
/// the rulings, K x T / tan(half angle).
#[test]
fn a_cone_flattens_to_a_sector_at_its_neutral_radii() {
    let half_angle: f64 = 0.5;
    let turn = std::f64::consts::TAU;
    let sweep = turn * half_angle.det_sin();
    let sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![Panel {
            name: "hopper".into(),
            surface: Surface::Cone { half_angle, material_inward: false },
            region: rect(40.0, 0.0, 90.0, turn),
        }],
        joints: Vec::new(),
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let Some(Some(flat)) = dev.panels.first() else { panic!("laid out: {dev:?}") };
    let d = K * T / half_angle.det_tan();
    let arcs: Vec<(f64, f64)> =
        flat.region.outer.segs.iter().filter_map(|s| if let Seg2::Arc { radius, sweep, .. } = s { Some((*radius, *sweep)) } else { None }).collect();
    assert_eq!(arcs.len(), 2, "{:?}", flat.region.outer.segs);
    assert!(arcs.iter().any(|&(r, s)| (r - (90.0 + d)).abs() < 1e-12 && (s - sweep).abs() < 1e-12), "{arcs:?}");
    assert!(arcs.iter().any(|&(r, s)| (r - (40.0 + d)).abs() < 1e-12 && (s + sweep).abs() < 1e-12), "{arcs:?}");
    assert_eq!(flat.region.outer.segs.len(), 4, "the rulings stay single lines");
}

/// Two half rolls joined along both their edges close a tube: the layout reports the ring. With
/// one seam a rip, the tube opens flat, a whole turn of the neutral circle wide.
#[test]
fn a_tube_of_rolls_opens_with_a_rip() {
    let r = 25.0;
    let mut sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![roll(r, true, 100.0, PI), roll(r, true, 100.0, PI)],
        joints: vec![seam(0, PI, 1, 0.0), seam(1, PI, 0, 0.0)],
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    assert_eq!(develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default().loops.len(), 1);
    if let Some(j) = sheet.joints.get_mut(1) {
        j.kind = rip_along(j, 100.0, 0.0, Lap::Cut(0.0, 0.0));
    }
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    assert!(dev.loops.is_empty() && dev.pieces.len() == 1, "{dev:?}");
    let Some(Some(second)) = dev.panels.get(1) else { panic!() };
    let around = std::f64::consts::TAU * (r - (1.0 - K) * T);
    assert!((bounds(&second.region).max.y - around).abs() < 1e-9, "{:?}", bounds(&second.region));
}

/// A round hole on a roll, 10 mm across the sheet, is an ellipse in the roll's parameters (the
/// angle round it is length over the radius). Flattened, it lies on the neutral circle: still an
/// exact ellipse, as conics that each say which of the hole's segments they came from.
#[test]
fn a_hole_in_a_roll_flattens_to_an_exact_ellipse() {
    let (r, c, hole) = (40.0, Vec2::new(50.0, 30.0), 10.0);
    let on_surface = |p: Vec2| Vec2::new(p.x, p.y / r);
    let at = |h: [f64; 3]| on_surface(Vec2::new(h[0] / h[2], h[1] / h[2]));
    let quarters: Vec<Seg2> =
        solidcraft_kernel::profiles::seg_spans(&Seg2::Arc { center: c, radius: hole, start: 0.0, sweep: std::f64::consts::TAU })
            .unwrap_or_default()
            .into_iter()
            .map(|s| match s.as_slice() {
                &[a, apex, b] => Seg2::Conic { a: at(a), apex: at(apex), b: at(b), w: apex[2] },
                other => panic!("{other:?}"),
            })
            .collect();
    let mut panel = roll(r, false, 100.0, 60.0 / r);
    panel.region.holes.push(Loop2 { segs: quarters }.reversed());
    let sheet = Sheet { thickness: T, k_factor: K, panels: vec![panel], joints: Vec::new(), corners: Vec::new(), cuts: Vec::new() };
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let Some(Some(flat)) = dev.panels.first() else { panic!("laid out: {dev:?}") };
    let (Some(ellipse), Some(from)) = (flat.region.holes.first(), flat.origins.get(1)) else { panic!("{flat:?}") };
    let k = (r + K * T) / r;
    assert!(ellipse.segs.iter().all(|s| matches!(s, Seg2::Conic { .. })), "{ellipse:?}");
    assert_eq!(from, &[0, 1, 2, 3].map(EdgeFrom::Own), "each quarter stays one conic");
    for s in &ellipse.segs {
        for t in [0.0, 0.3, 0.7, 1.0] {
            let p = s.point_at(t);
            let e = ((p.x - c.x) / hole).det_powi(2) + ((p.y - c.y * k) / (hole * k)).det_powi(2);
            assert!((e - 1.0).abs() < 1e-12, "{e}");
        }
    }
}

#[test]
fn a_bend_on_the_edge_of_a_roll_is_refused() {
    let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    if let Some(p) = sheet.panels.get_mut(1) {
        p.surface = Surface::Cylinder { radius: 50.0, material_inward: false };
    }
    assert!(matches!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, .. })));
}

fn near3(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// Folded, the bracket's flange stands square on its base: turned toward the material it rises
/// on the material's side with its material toward the base, turned away it drops with its
/// material away from it. Its zone wraps from the base's tangent line to the flange's round an
/// axis the sheet's radius from both, and each zone edge the flat shares with a panel lands where
/// that panel's own does, at every depth.
#[test]
fn an_l_bracket_folds_square_round_its_bend() {
    for toward in [true, false] {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
        b.toward_material = toward;
        let sheet = bracket(b);
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
        let side = if toward { 1.0 } else { -1.0 };
        // 30 along the sharp and 20 into the flange, from the `b` anchor.
        let Some(at) = sheet.joints.first().map(|j| j.b) else { panic!() };
        let q = at.origin + at.dir * 30.0 + Vec2::new(at.dir.y, -at.dir.x) * 20.0;
        for depth in [0.0, T] {
            let got = folded.surface_point(1, q, depth).unwrap_or_else(|| panic!("the flange is folded"));
            assert!(near3(got, Vec3::new(30.0, side * depth, side * 20.0)), "{toward}: {got:?} at {depth}");
        }
        let Some(Some(bent)) = folded.bends.first() else { panic!("the bend is folded") };
        let surface_r = if toward { R + T } else { R };
        let (axis_at, axis) = bent.axis();
        assert!(
            (axis_at.y - surface_r).abs() < 1e-9 && (axis_at.z - side * surface_r).abs() < 1e-9 && near3(axis, Vec3::X * -side),
            "{axis_at:?} {axis:?}"
        );
        let [zone] = dev.zones.as_slice() else { panic!("one zone") };
        for depth in [0.0, T] {
            for k in 0..2 {
                let (n, f) = (zone.near[k], zone.far[k]);
                let (Some(base), Some(flange)) = (folded.panel_point(0, n, depth), folded.panel_point(1, f, depth)) else { panic!() };
                assert!(near3(bent.point(n, depth), base) && near3(bent.point(f, depth), flange), "{toward}: zone end {k} at {depth}");
            }
            // Halfway round, the metal lies its radius at that depth from the axis.
            let (along, _) = bent.wrapped(zone.near[0]);
            let p = bent.at(along, FRAC_PI_4, depth);
            let rho = (p - axis_at) - axis * (p - axis_at).dot(axis);
            assert!((rho.len() - (surface_r - side * depth)).abs() < 1e-9, "{toward}: {rho:?} at {depth}");
        }
    }
}

/// Folded, a floor, a quarter roll and a wall joined by seams stand as drawn: the roll curls up
/// round an axis on the material's side when its material is inward, down when it is outward,
/// and the wall runs on square from its end. The seams' flat lines land as one at every depth.
#[test]
fn a_roll_folds_onto_its_cylinder_between_its_neighbours() {
    let r = 30.0;
    for (inward, rise) in [(true, 1.0), (false, -1.0)] {
        let sheet = Sheet {
            thickness: T,
            k_factor: K,
            panels: vec![
                Panel { name: "floor".into(), region: rect(0.0, 0.0, 100.0, 40.0), ..Panel::default() },
                roll(r, inward, 100.0, FRAC_PI_2),
                Panel { name: "wall".into(), region: rect(0.0, 0.0, 100.0, 30.0), ..Panel::default() },
            ],
            joints: vec![seam(0, 40.0, 1, 0.0), seam(1, FRAC_PI_2, 2, 0.0)],
            corners: Vec::new(),
            cuts: Vec::new(),
        };
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
        assert!(folded.loops.is_empty() && folded.bends.iter().all(Option::is_none));
        let (Some(Some(roll)), Some(Some(wall))) = (dev.panels.get(1), dev.panels.get(2)) else { panic!("laid out: {dev:?}") };
        let (seam_a, seam_b, top) = (40.0, bounds(&roll.region).max.y, bounds(&wall.region).max.y);
        for depth in [0.0, T] {
            let at = |i: usize, y: f64| folded.panel_point(i, Vec2::new(50.0, y), depth).unwrap_or_else(|| panic!("panel {i} is folded"));
            assert!(near3(at(0, seam_a), at(1, seam_a)) && near3(at(1, seam_b), at(2, seam_b)), "{inward}: seams at {depth}");
        }
        let got = folded.panel_point(2, Vec2::new(50.0, top), 0.0).unwrap_or_default();
        assert!(near3(got, Vec3::new(50.0, 40.0 + r, rise * (r + 30.0))), "{inward}: {got:?}");
        let Some((o, axis)) = folded.axis(1) else { panic!("the roll has an axis") };
        let p = folded.panel_point(1, Vec2::new(50.0, (seam_a + seam_b) / 2.0), 0.0).unwrap_or_default();
        assert!((((p - o) - axis * (p - o).dot(axis)).len() - r).abs() < 1e-9 && (axis.x.abs() - 1.0).abs() < 1e-12, "{inward}: {p:?}");
    }
}

/// A cone's flat sector maps back to the parameters it came from, whichever way round its angle
/// runs, and a depth into the material moves square off the cone by that much.
#[test]
fn a_cones_flat_maps_back_to_its_parameters() {
    let half_angle: f64 = 0.5;
    for inward in [true, false] {
        let surface = Surface::Cone { half_angle, material_inward: inward };
        let sheet = Sheet {
            thickness: T,
            k_factor: K,
            panels: vec![Panel { name: "hopper".into(), surface: surface.clone(), region: rect(40.0, 0.5, 90.0, 5.5) }],
            joints: Vec::new(),
            corners: Vec::new(),
            cuts: Vec::new(),
        };
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
        let (Ok(map), Some(Some(place))) = (super::chart::Flatten::of(&surface, &sheet), dev.placements.first()) else { panic!() };
        for q in [Vec2::new(40.0, 0.5), Vec2::new(90.0, 5.5), Vec2::new(65.0, 3.0)] {
            let p = place.point(map.point(q).unwrap());
            let back = folded.param(0, p).unwrap_or_default();
            assert!(near(back, q), "{inward}: {back:?} vs {q:?}");
            let (Some(surface_p), Some(deep)) = (folded.panel_point(0, p, 0.0), folded.panel_point(0, p, T)) else { panic!() };
            assert!((surface_p.len() - q.x).abs() < 1e-9 && (deep.dist(surface_p) - T).abs() < 1e-9, "{inward}: {surface_p:?} {deep:?}");
        }
    }
}

/// A square tube's four walls and four bends close a ring that the flat can't, but space can:
/// folded, the bend the layout left out fits where the other three put its walls. A fold needs
/// a place for each piece of the flat.
#[test]
fn a_ring_of_bends_closes_in_space() {
    let wall = |i: usize| Panel { name: format!("wall {i}"), region: rect(0.0, 0.0, 100.0, 40.0), ..Panel::default() };
    let joint = |a: usize, b: usize| Joint {
        a: Anchor { panel: a, origin: Vec2::new(100.0, 40.0), dir: Vec2::new(-1.0, 0.0) },
        b: Anchor { panel: b, origin: Vec2::new(100.0, 0.0), dir: Vec2::new(-1.0, 0.0) },
        kind: JointKind::Bend(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0))),
    };
    let sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: (0..4).map(wall).collect(),
        joints: vec![joint(0, 1), joint(1, 2), joint(2, 3), joint(3, 0)],
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
    let [miss] = folded.loops.as_slice() else { panic!("one ring: {:?}", folded.loops) };
    assert!(miss.distance < 1e-9 && miss.angle < 1e-9, "{miss:?}");
    assert_eq!(fold(&sheet, &dev, &[]), Err(Refusal::Roots(1)));
}

/// The base's trims for the bracket's bend other than its band along the zone: its reliefs.
fn reliefs(dev: &Development) -> Vec<&Region2> {
    dev.trims.iter().filter(|t| t.panel == 0).skip(1).map(|t| &t.region).collect()
}

/// A floor 100 x 60 bent up along y = 0 and along x = 100, the bends meeting at the corner (100,
/// 0): their zones end where the floor's tangent lines cross, (96, 4) in the flat, and with
/// `flip` the second bend's joint runs the other way, from its wall to the floor.
fn corner(round: bool, flip: bool) -> Sheet {
    let ends = |near: (f64, f64)| ZoneEnds { near, far: near };
    let mut a = bend(FRAC_PI_2, Datum::Sharp, (0.0, 96.0));
    a.relief = (Relief::None, Relief::Notch);
    let mut b = bend(FRAC_PI_2, Datum::Sharp, (4.0, 60.0));
    b.relief = (Relief::Notch, Relief::None);
    let second = if flip {
        b.ends = ends((0.0, 56.0));
        b.relief = (Relief::None, Relief::Notch);
        Joint {
            a: Anchor { panel: 2, origin: Vec2::new(60.0, 0.0), dir: Vec2::new(-1.0, 0.0) },
            b: Anchor { panel: 0, origin: Vec2::new(100.0, 60.0), dir: Vec2::new(0.0, -1.0) },
            kind: JointKind::Bend(b),
        }
    } else {
        Joint {
            a: Anchor { panel: 0, origin: Vec2::new(100.0, 0.0), dir: Vec2::Y },
            b: Anchor { panel: 2, origin: Vec2::ZERO, dir: Vec2::X },
            kind: JointKind::Bend(b),
        }
    };
    Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![
            Panel { name: "floor".into(), region: rect(0.0, 0.0, 100.0, 60.0), ..Panel::default() },
            Panel { name: "wall a".into(), region: rect(0.0, -30.0, 100.0, 0.0), ..Panel::default() },
            Panel { name: "wall b".into(), region: rect(0.0, -30.0, 60.0, 0.0), ..Panel::default() },
        ],
        joints: vec![
            Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(a),
            },
            second,
        ],
        corners: vec![Corner { joints: [0, 1], relief: if round { CornerRelief::Round } else { CornerRelief::Square }, size: 8.0 }],
        cuts: Vec::new(),
    }
}

/// A corner relief 8 across belongs to the corner, not to either panel: centered where the two
/// zones' center lines cross, BA / 2 out from the floor's tangent lines both ways, it is cut
/// from the flat wherever it reaches, whichever way the joints run.
#[test]
fn a_corner_relief_is_centered_where_the_bends_cross() {
    let ba = FRAC_PI_2 * (R + K * T);
    let center = Vec2::new(96.0 + ba / 2.0, 4.0 - ba / 2.0);
    for (round, want) in [(true, PI * 16.0), (false, 64.0)] {
        let cut = |flip: bool| {
            let dev = develop(&corner(round, flip), &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
            let [cut] = dev.cuts.as_slice() else { panic!("one cut: {:?}", dev.cuts) };
            cut.clone()
        };
        let (plain, flipped) = (cut(false), cut(true));
        for c in [&plain, &flipped] {
            let b = bounds(c);
            assert!((c.area() - want).abs() < 1e-9, "{round}: {}", c.area());
            assert!(b.min.dist(center - Vec2::new(4.0, 4.0)) < 1e-5 && b.max.dist(center + Vec2::new(4.0, 4.0)) < 1e-5, "{round}: {b:?}");
        }
    }
}

/// A bend relief: where the base runs on past the bend's end at x = 80, a slot 2 wide past it,
/// from 1 inside the base's tangent line (y = 4) out through the base's edge. At the end at
/// x = 20 the base runs on less far than a slot 30 wide: no slot is cut, and the base's band
/// goes from its tangent line out, past its edge at x = 0, so nothing of it lies against the
/// zone's end.
#[test]
fn a_bend_relief_is_cut_where_the_base_runs_on_past_the_end() {
    let mut b = bend(FRAC_PI_2, Datum::Sharp, (20.0, 80.0));
    b.relief = (Relief::Slot { width: 30.0, depth: 1.0 }, Relief::Slot { width: 2.0, depth: 1.0 });
    let dev = develop(&bracket(b), &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let cuts = reliefs(&dev);
    let [slot] = cuts.as_slice() else { panic!("one relief: {:?}", dev.trims) };
    let band = dev.trims.iter().find(|t| t.panel == 0).map(|t| bounds(&t.region));
    assert!(band.is_some_and(|b| b.min.x < 0.0 && (b.max.y - 4.0).abs() < 1e-9), "{band:?}");
    let sb = bounds(slot);
    assert!((sb.min.x - 80.0).abs() < 1e-9 && (sb.max.x - 82.0).abs() < 1e-9 && (sb.max.y - 5.0).abs() < 1e-9 && sb.min.y < 0.0, "{sb:?}");
    // What the band takes of the base past the end at x = 20 is a corner, held by the base beside its
    // tangent line (#42857). The end with the slot leaves none.
    let corners: Vec<_> = dev.corners.iter().filter(|c| c.panel == 0).collect();
    let [corner] = corners.as_slice() else { panic!("one corner: {:?}", dev.corners) };
    let (cb, holds) = (bounds(&corner.region), corner.slot.as_ref().map(bounds).unwrap_or_else(|| panic!("nothing holds the corner")));
    assert!(cb.min.x.abs() < 1e-9 && (cb.max.x - 20.0).abs() < 1e-9 && cb.min.y < 0.0 && (cb.max.y - 4.0).abs() < 1e-9, "{cb:?}");
    assert!(holds.min.x.abs() < 1e-9 && (holds.max.x - 20.0).abs() < 1e-9 && (holds.min.y - 4.0).abs() < 1e-9 && holds.max.y > 4.0, "{holds:?}");
}

/// Two strips on a panel: x = 20..40 and x = 40 + gap..60 + gap reach the sharp at y = 0.
/// Between them the panel ends at `edge`; the first strip bends on its top, tangent at y = 4.
fn strips_beside_a_bend(edge: f64, gap: f64, relief: Relief) -> Sheet {
    let points = [
        (0.0, edge),
        (20.0, edge),
        (20.0, 0.0),
        (40.0, 0.0),
        (40.0, edge),
        (40.0 + gap, edge),
        (40.0 + gap, 0.0),
        (60.0 + gap, 0.0),
        (60.0 + gap, edge),
        (100.0, edge),
        (100.0, 60.0),
        (0.0, 60.0),
    ];
    let mut b = bend(FRAC_PI_2, Datum::Sharp, (20.0, 40.0));
    b.relief = (Relief::None, relief);
    Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![
            Panel { region: Region2 { outer: Loop2::polygon(&points.map(|(x, y)| Vec2::new(x, y))).ccw(), holes: Vec::new() }, ..Panel::default() },
            Panel { region: rect(20.0, -15.0, 40.0, 0.0), ..Panel::default() },
        ],
        joints: vec![Joint {
            a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
            kind: JointKind::Bend(b),
        }],
        ..Sheet::default()
    }
}

#[test]
fn a_distant_strip_does_not_cut_a_relief_on_a_tangent_line_edge() {
    for relief in [
        Relief::Slot { width: 2.0, depth: 1.0 },
        Relief::Obround { width: 2.0, depth: 1.0 },
        Relief::Lean { width: 2.0, depth: 1.0, round: false },
        Relief::Slot { width: 0.0, depth: 1.0 },
    ] {
        let sheet = strips_beside_a_bend(4.0, 20.0, relief);
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
        assert!(reliefs(&dev).is_empty(), "{relief:?}: {:?}", dev.trims);
        assert!(dev.unrelieved.is_empty() && dev.trimmed_corners.is_empty() && dev.overhangs.is_empty(), "{relief:?}: {dev:?}");
        // The band takes just the first strip's 20 x 4 mm. The distant strip is untouched;
        // no relief removes the 2 x 1 x T = 4 mm³ under the tangent line beside the bend.
        let band = dev.trims.iter().find(|t| t.panel == 0).unwrap();
        assert!((bounds(&band.region).max.x - 40.0).abs() < 1e-9);
    }
}

#[test]
fn an_arm_beyond_the_band_keeps_the_relief_that_clears_it() {
    // The second strip runs down to y = -10, well past the band, beside the 15 mm wall. Straight,
    // it stays clear of the slot at x = 40..42. With an arm back to x = 41 at y = -10..-5, it
    // lies in the slot's far part only, and the slot still has to clear it.
    for (arm, cuts) in [(false, 0), (true, 1)] {
        let mut sheet = strips_beside_a_bend(4.0, 20.0, Relief::Slot { width: 2.0, depth: 1.0 });
        let mut points = vec![(0.0, 4.0), (20.0, 4.0), (20.0, 0.0), (40.0, 0.0), (40.0, 4.0), (60.0, 4.0)];
        if arm {
            points.extend([(60.0, -5.0), (41.0, -5.0), (41.0, -10.0)]);
        } else {
            points.push((60.0, -10.0));
        }
        points.extend([(80.0, -10.0), (80.0, 4.0), (100.0, 4.0), (100.0, 60.0), (0.0, 60.0)]);
        let points: Vec<Vec2> = points.into_iter().map(|(x, y)| Vec2::new(x, y)).collect();
        sheet.panels[0].region.outer = Loop2::polygon(&points).ccw();
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
        let found = reliefs(&dev);
        assert_eq!(found.len(), cuts, "arm {arm}: {:?}", dev.trims);
        assert!(found.iter().all(|r| bounds(r).min.y < -10.0), "arm {arm}: {found:?}");
    }
}

#[test]
fn a_strip_half_a_millimetre_inside_the_band_keeps_its_relief() {
    let sheet = strips_beside_a_bend(3.5, 20.0, Relief::Slot { width: 2.0, depth: 1.0 });
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
    let cuts = reliefs(&dev);
    let [slot] = cuts.as_slice() else { panic!("one relief: {:?}", dev.trims) };
    let b = bounds(slot);
    // The same slot as before: x = 40..42 and y up to 5. It removes 2 x (0.5 + 1) x T
    // = 6 mm³, including the half millimetre of the panel inside the band.
    assert!((b.min.x - 40.0).abs() < 1e-9 && (b.max.x - 42.0).abs() < 1e-9 && (b.max.y - 5.0).abs() < 1e-9);
    assert!(dev.unrelieved.is_empty() && dev.trimmed_corners.is_empty());
}

#[test]
fn reliefs_still_reach_material_after_a_narrow_gap_and_inside_a_deeper_gap() {
    for (edge, gap, top, volume) in [(4.0, 1.0, 5.0, 12.0), (4.5, 20.0, 5.0, 2.0), (6.0, 20.0, 5.0, 0.0)] {
        let sheet = strips_beside_a_bend(edge, gap, Relief::Slot { width: 2.0, depth: 1.0 });
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
        let cuts = reliefs(&dev);
        let [slot] = cuts.as_slice() else { panic!("edge {edge}, gap {gap}: {:?}", dev.trims) };
        let b = bounds(slot);
        assert!((b.min.x - 40.0).abs() < 1e-9 && (b.max.x - 42.0).abs() < 1e-9 && (b.max.y - top).abs() < 1e-9);
        // A 1 mm gap leaves one mm of the second strip in the slot: (1 x 1 + 1 x 5) x T
        // = 12 mm³. A gap 0.5 deeper than the tangent still loses 2 x 0.5 x T = 2 mm³
        // to the inward part of the old slot. At y = 6 the whole slot is in air (0 mm³).
        // All three existing trims stay unchanged.
        let removed = if gap < 2.0 {
            (gap * (b.max.y - edge) + (b.max.x - b.min.x - gap) * b.max.y) * T
        } else {
            (b.max.x - b.min.x) * (b.max.y - edge).max(0.0) * T
        };
        assert!((removed - volume).abs() < 1e-9);
    }
}

#[test]
fn a_curved_or_partly_deeper_gap_keeps_the_existing_relief() {
    for curved in [false, true] {
        for relief in [
            Relief::Slot { width: 2.0, depth: 1.0 },
            Relief::Obround { width: 2.0, depth: 1.0 },
            Relief::Lean { width: 2.0, depth: 1.0, round: false },
            Relief::Lean { width: 2.0, depth: 1.0, round: true },
        ] {
            let mut sheet = strips_beside_a_bend(4.0, 20.0, relief);
            let segs = &mut sheet.panels[0].region.outer.segs;
            if curved {
                // The gap's ends lie on the tangent line, but the cubic enters the band:
                // at t = 0.1 it is (40.56, 3.73), strictly inside the 40..42 slot.
                segs[4] = Seg2::Cubic { p0: Vec2::new(40.0, 4.0), p1: Vec2::new(40.0, 3.0), p2: Vec2::new(60.0, 3.0), p3: Vec2::new(60.0, 4.0) };
            } else {
                // Half the rectangular slot lies on the tangent-line edge, half over a
                // floor 0.5 deeper. The old cut takes (1 x 1 + 1 x 0.5) x T = 3 mm³.
                // A tangent-line edge over only part of a slot must not cancel that cut.
                let pts = [Vec2::new(40.0, 4.0), Vec2::new(41.0, 4.0), Vec2::new(41.0, 4.5), Vec2::new(60.0, 4.5), Vec2::new(60.0, 0.0)];
                segs.splice(4..6, pts.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }));
            }
            let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
            assert_eq!(reliefs(&dev).len(), 1, "curved {curved}, {relief:?}: {:?}", dev.trims);
            assert!(dev.unrelieved.is_empty() && dev.trimmed_corners.is_empty(), "{dev:?}");
        }
    }
}

/// A torn end follows its plane tight all the way round the bend. At the corner of the floor of
/// [`corner`], its first bend is torn against the plane halfway between the two walls (x + y =
/// 100), from the floor's corner, where its metal touches the plane, to the wall's end, a gap of
/// 0.5 cut off the plane: a couple of cubic spans in the flat that, folded, keep its metal,
/// through the whole thickness, off the plane by the gap's share for how far it has turned,
/// within a micron.
#[test]
fn a_torn_end_follows_its_plane_tight_round_the_bend() {
    let gap = 0.5;
    let wall_end = 100.0 - T - gap / std::f64::consts::SQRT_2;
    let mut sheet = corner(true, false);
    sheet.corners.clear();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    if let Some(JointKind::Bend(b)) = sheet.joints.first_mut().map(|j| &mut j.kind) {
        // The plane in the bend's frame at the floor's anchor: x along the joint, y up into the
        // material, z toward the wall (-y on the floor).
        b.relief = (Relief::None, Relief::Tear { normal: Vec3::new(-s, 0.0, s), offset: -100.0 * s });
        b.ends = ZoneEnds { near: (0.0, 96.0), far: (0.0, wall_end) };
    }
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
    let (Some(zone), Some(Some(bent))) = (dev.zones.iter().find(|z| z.joint == 0), folded.bends.first()) else {
        panic!("the bend is laid out and folded")
    };
    let torn: Vec<&Seg2> = zone.region.outer.segs.iter().filter(|s| !matches!(s, Seg2::Line { .. })).collect();
    assert!(
        (1..=3).contains(&torn.len()) && torn.iter().all(|s| matches!(s, Seg2::Cubic { .. })),
        "a couple of cubic spans: {:?}",
        zone.region.outer.segs
    );
    let theta = bent.angle();
    let mut widest: f64 = 0.0;
    for seg in torn {
        for k in 0..=8 {
            let p = seg.point_at(k as f64 / 8.0);
            let (_, phi) = bent.wrapped(p);
            let off = |depth: f64| {
                let q = bent.point(p, depth);
                (100.0 - q.x - q.y) * s
            };
            let least = off(0.0).min(off(T));
            let want = gap / 2.0 * phi / theta;
            assert!((least - want).abs() < 1e-3, "at {phi}: {least} off the plane, not {want}");
            widest = widest.max(least);
        }
    }
    assert!((widest - gap / 2.0).abs() < 1e-9, "{widest}");
}

/// A mitered rip keeps each panel's metal, through its whole thickness, half the gap off the
/// plane halfway between them: at a square corner turning toward the material each is cut back
/// T + gap / sqrt 2, at one turning away gap / sqrt 2, and through a flat panel each side half the
/// gap. Turned either way the two sides swap.
#[test]
fn a_mitered_rip_keeps_both_panels_off_the_plane_between_them() {
    let gap = 0.5;
    let lap = Lap::Miter { gap };
    let close = |(a, b): (f64, f64), want: (f64, f64)| (a - want.0).abs() < 1e-12 && (b - want.1).abs() < 1e-12;
    let toward = T + gap / std::f64::consts::SQRT_2;
    assert!(close(lap.cuts(FRAC_PI_2, T), (toward, toward)), "{:?}", lap.cuts(FRAC_PI_2, T));
    let away = gap / std::f64::consts::SQRT_2;
    assert!(close(lap.cuts(-FRAC_PI_2, T), (away, away)), "{:?}", lap.cuts(-FRAC_PI_2, T));
    assert!(close(lap.cuts(0.0, T), (gap / 2.0, gap / 2.0)), "{:?}", lap.cuts(0.0, T));
    assert!(close(Lap::Cut(1.0, 2.0).cuts(0.3, T), (1.0, 2.0)));
}

/// A lapped rip cuts each panel square to the edge on its own surface: the covering panel to
/// `amount` past the other's near face, the covered one to `gap` short of the covering one's. At
/// a square corner toward the material those are T - amount and T + gap; away from it the
/// covering panel runs on `amount` past the edge (a cut below 0) and the covered one stops `gap`
/// short. At an obtuse turn the offset to the facing plane is divided by the sine, with the
/// thickness leaning over the edge by its cosine. Either panel may be the one that covers.
#[test]
fn a_lapped_rip_covers_one_panel_with_the_other() {
    let (amount, gap) = (1.0, 0.5);
    let angle = 72.0_f64.to_radians();
    let (sin, cos) = angle.det_sin_cos();
    for (turn, covering, covered) in [
        (FRAC_PI_2, T - amount, T + gap),
        (-FRAC_PI_2, -amount, gap),
        (PI - angle, (T * (1.0 + cos) - amount) / sin, (T * (1.0 + cos) + gap) / sin),
        (angle - PI, -amount / sin, gap / sin),
    ] {
        for covering_a in [true, false] {
            let lap = Lap::Overlap { covering_a, amount: Some(amount), gap };
            let got = lap.cuts(turn, T);
            let want = if covering_a { (covering, covered) } else { (covered, covering) };
            assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{turn}: {got:?}, not {want:?}");
        }
    }
}

#[test]
fn an_acute_overlap_keeps_the_requested_gap_between_the_cut_walls() {
    fn point_to_wall(point: Vec2, base: Vec2, normal: Vec2) -> f64 {
        let depth = (point - base).dot(normal).clamp(0.0, 1.0);
        point.dist(base + normal * depth)
    }

    let gap = 0.5;
    for angle in [10.0_f64, 41.4, 60.0, 75.5, 89.99] {
        for turn in [angle.to_radians(), -angle.to_radians()] {
            let (sin, cos) = turn.det_sin_cos();
            let normal_a = Vec2::new(1.0, 0.0);
            let normal_b = Vec2::new(cos, -sin);
            for amount in [None, Some(0.5), Some(0.1)] {
                for covering_a in [true, false] {
                    let (cut_a, cut_b) = Lap::Overlap { covering_a, amount, gap }.cuts(turn, 1.0);
                    let base_a = Vec2::new(0.0, -cut_a);
                    let base_b = Vec2::new(sin, cos) * cut_b;
                    let distance = point_to_wall(base_a, base_b, normal_b)
                        .min(point_to_wall(base_a + normal_a, base_b, normal_b))
                        .min(point_to_wall(base_b, base_a, normal_a))
                        .min(point_to_wall(base_b + normal_b, base_a, normal_a));
                    assert!((distance - gap).abs() < 1e-9, "{turn}, {amount:?}, {covering_a}: {distance}");
                    let expected_cover = (if turn > 0.0 { 1.0 } else { cos } - amount.unwrap_or(1.0)) / sin.abs();
                    let actual_cover = if covering_a { cut_a } else { cut_b };
                    assert!((actual_cover - expected_cover).abs() < 1e-9);
                }
            }
        }
    }
}

/// A lap with no amount covers the other panel's whole thickness, whatever the sheet's is: at a
/// square corner toward the material the covering panel is cut nothing and the covered one
/// T + gap; away from it the covering panel runs on T past the edge.
#[test]
fn a_full_lap_follows_the_sheets_thickness() {
    let gap = 0.5;
    for thickness in [1.0, 2.0, 4.0] {
        for (turn, covering, covered) in [(FRAC_PI_2, 0.0, thickness + gap), (-FRAC_PI_2, -thickness, gap)] {
            for covering_a in [true, false] {
                let lap = Lap::Overlap { covering_a, amount: None, gap };
                let got = lap.cuts(turn, thickness);
                let want = if covering_a { (covering, covered) } else { (covered, covering) };
                assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{thickness} at {turn}: {got:?}, not {want:?}");
            }
        }
    }
}

/// A lapped rip moves each panel's own edge in the flat: the 100 x 60 base and the 100 x 20
/// flange of the bracket each lose their cut along the rip, and a cut below 0 adds that much.
#[test]
fn a_lapped_rip_moves_each_panels_own_edge() {
    for turn in [FRAC_PI_2, -FRAC_PI_2] {
        for amount in [Some(1.0), None] {
            for covering_a in [true, false] {
                let lap = Lap::Overlap { covering_a, amount, gap: 0.5 };
                let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
                if let Some(j) = sheet.joints.get_mut(0) {
                    j.kind = rip_along(j, 100.0, turn, lap);
                    if let JointKind::Rip(rip) = &mut j.kind {
                        let line = |edge: &[Vec2]| match edge {
                            [a, b] => vec![Seg2::Line { a: *a, b: *b }],
                            _ => Vec::new(),
                        };
                        rip.curves = (line(&rip.edges.0), line(&rip.edges.1));
                    }
                }
                let dev = match develop(&sheet, &[(0, Rigid2::IDENTITY)]) {
                    Ok(dev) => dev,
                    Err(why) => panic!("{lap:?} at {turn}: {why}"),
                };
                let (Some(Some(base)), Some(Some(flange))) = (dev.panels.first(), dev.panels.get(1)) else {
                    panic!("both panels are laid out: {dev:?}")
                };
                let (a, b) = lap.cuts(turn, T);
                assert!((base.region.area() - 100.0 * (60.0 - a)).abs() < 1e-9, "{lap:?} at {turn}: the base is {}", base.region.area());
                assert!((flange.region.area() - 100.0 * (20.0 - b)).abs() < 1e-9, "{lap:?} at {turn}: the flange is {}", flange.region.area());
                assert!((bounds(&base.region).min.y - a).abs() < 1e-9, "{lap:?} at {turn}: {:?}", bounds(&base.region));
            }
        }
    }
}

/// A lap is refused, saying which, where its gap is not more than 0, where it covers nothing or
/// more than the sheet's thickness, and where the sheet runs straight on or turns a half turn
/// and so has no corner to lap.
#[test]
fn a_lapped_rip_out_of_range_is_refused() {
    let lapped = |amount: f64, gap: f64| Lap::Overlap { covering_a: true, amount: Some(amount), gap };
    let laid = |turn: f64, lap: Lap| {
        let mut sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
        if let Some(j) = sheet.joints.get_mut(0) {
            j.kind = rip_along(j, 100.0, turn, lap);
        }
        develop(&sheet, &[(0, Rigid2::IDENTITY)])
    };
    let refused = |why: JointRefusal| Err(Refusal::Joint { joint: 0, why });
    for lap in [
        lapped(0.0, 0.5),
        lapped(-1.0, 0.5),
        lapped(T + 1.0, 0.5),
        lapped(f64::INFINITY, 0.5),
        lapped(f64::NAN, 0.5),
        lapped(1.0, 0.0),
        lapped(1.0, -0.5),
        lapped(1.0, f64::NAN),
    ] {
        assert_eq!(laid(FRAC_PI_2, lap), refused(JointRefusal::OverlapRange), "{lap:?}");
    }
    for turn in [0.0, PI, -PI] {
        assert_eq!(laid(turn, lapped(1.0, 0.5)), refused(JointRefusal::OverlapTurn), "{turn}");
    }
    for turn in [f64::NAN, f64::INFINITY] {
        assert_eq!(laid(turn, lapped(1.0, 0.5)), refused(JointRefusal::RipNotFinite), "{turn}");
    }
}

/// A plate whose top is a half round of radius 27.5 about (0, 23), ripped from a roll along
/// that arc and cut back 3, its edge given at 33 points and, where `exact`, as the arc itself:
/// the plate's flat outline, each edge with what it is.
fn half_round_sheet(exact: bool, lap: Lap) -> Sheet {
    let (r, c) = (27.5, Vec2::new(0.0, 23.0));
    let arc = Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI };
    let plate = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-r, 23.0), b: Vec2::new(-r, -23.0) },
                Seg2::Line { a: Vec2::new(-r, -23.0), b: Vec2::new(r, -23.0) },
                Seg2::Line { a: Vec2::new(r, -23.0), b: Vec2::new(r, 23.0) },
                arc,
            ],
        }
        .ccw(),
        holes: Vec::new(),
    };
    let n = 33;
    let along: Vec<Vec2> = (0..n).map(|k| arc.point_at(k as f64 / (n - 1) as f64)).collect();
    let round: Vec<Vec2> = (0..n).map(|k| Vec2::new(0.0, PI * k as f64 / (n - 1) as f64)).collect();
    let curves = (if exact { vec![arc] } else { Vec::new() }, Vec::new());
    Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![Panel { name: "plate".into(), region: plate, ..Panel::default() }, roll(r, true, 36.0, PI)],
        joints: vec![Joint {
            a: Anchor { panel: 0, origin: Vec2::new(r, 23.0), dir: Vec2::new(-1.0, 0.0) },
            b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::Y },
            kind: JointKind::Rip(Rip { edges: (along, round), curves, turns: vec![-FRAC_PI_2; n], lap, source: None }),
        }],
        corners: Vec::new(),
        cuts: Vec::new(),
    }
}

fn half_round_cut(exact: bool) -> Vec<(Seg2, EdgeFrom)> {
    let sheet = half_round_sheet(exact, Lap::Cut(3.0, 0.0));
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    assert!(dev.trims.is_empty(), "{:?}", dev.trims);
    let Some(Some(plate)) = dev.panels.first() else { panic!("the plate is laid out: {dev:?}") };
    let from = plate.origins.first().cloned().unwrap_or_default();
    plate.region.outer.segs.iter().copied().zip(from).collect()
}

#[test]
fn full_overlap_rejects_a_collapsed_exact_arc_and_mixed_turns() {
    let lap = Lap::Overlap { covering_a: false, amount: None, gap: 30.0 };
    let mut sheet = half_round_sheet(true, lap);
    assert!(matches!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::OverlapArcRadius })));
    let JointKind::Rip(rip) = &mut sheet.joints[0].kind else { panic!("expected rip") };
    rip.turns[1] = FRAC_PI_2;
    assert_eq!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::OverlapTurn }));
}

/// A rip follows its edge wherever it runs: given only as points along the half round, the
/// plate's new edge is a spline through the cut points within a micron of the arc 3 inside.
#[test]
fn a_rip_follows_a_curved_edge() {
    let (r, c) = (27.5, Vec2::new(0.0, 23.0));
    let cut = half_round_cut(false);
    let curved: Vec<&Seg2> = cut.iter().filter(|(s, o)| matches!(s, Seg2::Cubic { .. }) && *o == EdgeFrom::Rip(0)).map(|(s, _)| s).collect();
    assert_eq!(curved.len(), 32);
    for s in curved {
        for k in 0..=8 {
            let d = s.point_at(k as f64 / 8.0).dist(c);
            assert!((d - (r - 3.0)).abs() < 1e-3, "{d}");
        }
    }
}

/// Where the edge is known exactly, an even cut moves it exactly: the half round cut back 3 is
/// one arc, 3 inside it about the same center. The plate's sides, not ripped, keep their whole
/// length: the cut steps square in from each to the arc, and both steps are the rip's. Nothing
/// else is cut, and no edge is in pieces.
#[test]
fn a_rip_along_a_known_arc_cuts_an_arc() {
    let (r, c) = (27.5, Vec2::new(0.0, 23.0));
    let cut = half_round_cut(true);
    let rip: Vec<&Seg2> = cut.iter().filter(|(_, o)| *o == EdgeFrom::Rip(0)).map(|(s, _)| s).collect();
    let arcs: Vec<&&Seg2> = rip.iter().filter(|s| !matches!(s, Seg2::Line { .. })).collect();
    let [Seg2::Arc { center, radius, sweep, .. }] = arcs.as_slice() else { panic!("one arc: {rip:?}") };
    assert!(center.dist(c) < 1e-12 && (radius - (r - 3.0)).abs() < 1e-12 && (sweep.abs() - PI).abs() < 1e-12, "{rip:?}");
    let steps = rip
        .iter()
        .filter(|s| matches!(s, Seg2::Line { a, b } if (a.y - 23.0).abs() < 1e-12 && (b.y - 23.0).abs() < 1e-12 && (a.dist(*b) - 3.0).abs() < 1e-12));
    assert_eq!(steps.count(), 2, "{rip:?}");
    let own: Vec<&Seg2> = cut.iter().filter(|(_, o)| matches!(o, EdgeFrom::Own(_))).map(|(s, _)| s).collect();
    assert_eq!(own.len(), 3, "the plate's sides and bottom, whole: {own:?}");
    assert!(own.iter().all(|s| (s.length() - 46.0).abs() < 1e-12 || (s.length() - 2.0 * r).abs() < 1e-12), "{own:?}");
}

/// On a roll the cut is measured on the roll: a rip along its straight edge, cut back 2, takes
/// 2 / r of a turn off it, which lies 2 x (neutral radius) / r into its flat.
#[test]
fn a_rip_on_a_roll_is_cut_back_on_the_roll() {
    let r = 30.0;
    let mut sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![roll(r, true, 100.0, FRAC_PI_2), Panel { name: "wall".into(), region: rect(0.0, 0.0, 100.0, 30.0), ..Panel::default() }],
        joints: vec![seam(0, FRAC_PI_2, 1, 0.0)],
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    if let Some(j) = sheet.joints.get_mut(0) {
        j.kind = rip_along(j, 100.0, 0.0, Lap::Cut(2.0, 0.0));
    }
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let neutral = r - (1.0 - K) * T;
    let want = (FRAC_PI_2 - 2.0 / r) * neutral;
    let cut = rip_edges(&dev, 0, 0);
    let [Seg2::Line { a, b }] = cut.as_slice() else { panic!("one cut edge: {cut:?}") };
    assert!((a.y - want).abs() < 1e-6 && (b.y - want).abs() < 1e-6, "{a:?} {b:?} vs {want}");
}

/// A point of the folded sheet maps back to the flat: through a bend, to the point of its zone,
/// its depth and the way deeper; through a panel, from its parameters, a roll's included.
#[test]
fn a_point_of_the_folded_sheet_maps_back_to_the_flat() {
    for toward in [true, false] {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
        b.toward_material = toward;
        let sheet = bracket(b);
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
        let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
        let (Some(Some(bent)), [zone]) = (folded.bends.first(), dev.zones.as_slice()) else { panic!("one bend") };
        for (u, v) in [(0.2, 0.1), (0.5, 0.5), (0.9, 0.97)] {
            let p = zone.near[0].lerp(zone.near[1], u).lerp(zone.far[0].lerp(zone.far[1], u), v);
            for depth in [0.0, 0.4 * T, T] {
                let Some((back, w, deeper)) = bent.unwrapped(bent.point(p, depth)) else { panic!("{toward}: on the axis") };
                let step = (bent.point(p, depth + 1e-6) - bent.point(p, depth)) * 1e6;
                assert!(
                    near(back, p) && (w - depth).abs() < 1e-9 && near3(deeper, step),
                    "{toward}: {back:?} {w} {deeper:?} vs {p:?} {depth} {step:?}"
                );
            }
        }
    }
    let sheet = Sheet {
        thickness: T,
        k_factor: K,
        panels: vec![Panel { name: "floor".into(), region: rect(0.0, 0.0, 100.0, 40.0), ..Panel::default() }, roll(30.0, true, 100.0, FRAC_PI_2)],
        joints: vec![seam(0, 40.0, 1, 0.0)],
        corners: Vec::new(),
        cuts: Vec::new(),
    };
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_default();
    let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
    for (i, p) in [(0, Vec2::new(30.0, 20.0)), (1, Vec2::new(60.0, 50.0)), (1, Vec2::new(10.0, 80.0))] {
        let back = folded.param(i, p).and_then(|q| folded.flat_point(i, q)).unwrap_or_default();
        assert!(near(back, p), "panel {i}: {back:?} vs {p:?}");
    }
}

/// Two points the line test misses still make one curve, and no third point is read from either
/// end (the third from the end of two was read at an index below 0). From a = 0 to b = (1e12,
/// 34 300 000 000 003), the cross of b - a with its own direction is the difference of two
/// products near 1e12, each rounded to a multiple of 2^-13: it reads -2^-13 (-0.000122...), not
/// 0, far over RIP_TOL's 1e-9, so a spline is drawn. Through two points its ends' way is b - a,
/// so its one cubic runs straight from a to b, its inner control points a third of b - a in from
/// each end.
#[test]
fn two_points_the_line_test_misses_make_one_straight_cubic() {
    let (a, b) = (Vec2::ZERO, Vec2::new(1e12, 34_300_000_000_003.0));
    let third = (b - a) * (1.0 / 3.0);
    assert_eq!(super::curve_through(&[a, b]), vec![Seg2::Cubic { p0: a, p1: a + third, p2: b - third, p3: b }]);
}

/// The sheet's rule is bounded as the rule's own check bounds it: a thickness of more than 0, and
/// a K-factor from 0 to 1. Past that a bend's zone, as wide as angle x (R + K x T), is no number
/// wide (a NaN thickness or K: the bracket's would be π/2 x (2 + NaN)), its neutral surface lies
/// outside the sheet (K -0.1 or 1.5), or there is no sheet (T 0, -2 or infinite): develop and
/// fold both refuse it, naming the value. K at either end, 0 or 1, lays out, the bracket's zone
/// π/2 x (2 + 0) = 3.14 or π/2 x (2 + 2) = 6.28 wide.
#[test]
fn a_rule_no_sheet_can_have_is_refused() {
    let sheet = bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_else(|e| panic!("{e}"));
    let named = |e: Option<Refusal>| match e {
        Some(Refusal::Rule(RuleRefusal::Thickness)) => "thickness",
        Some(Refusal::Rule(RuleRefusal::KFactor)) => "K-factor",
        _ => "",
    };
    let bad = [
        (f64::NAN, K, "thickness"),
        (0.0, K, "thickness"),
        (-T, K, "thickness"),
        (f64::INFINITY, K, "thickness"),
        (T, f64::NAN, "K-factor"),
        (T, -0.1, "K-factor"),
        (T, 1.5, "K-factor"),
    ];
    for (t, k, what) in bad {
        let ruled = Sheet { thickness: t, k_factor: k, ..sheet.clone() };
        assert!(named(develop(&ruled, &[(0, Rigid2::IDENTITY)]).err()).contains(what), "develop: T {t}, K {k}");
        assert!(named(fold(&ruled, &dev, &[Rigid3::IDENTITY]).err()).contains(what), "fold: T {t}, K {k}");
    }
    for k in [0.0, 1.0] {
        let dev = develop(&Sheet { k_factor: k, ..sheet.clone() }, &[(0, Rigid2::IDENTITY)]).unwrap_or_else(|e| panic!("K {k}: {e}"));
        let [zone] = dev.zones.as_slice() else { panic!("K {k}: one zone: {:?}", dev.zones) };
        let width = zone.near[0].dist(zone.far[0]);
        assert!((width - FRAC_PI_2 * (R + k * T)).abs() < 1e-9, "K {k}: {width}");
    }
}

/// A torn end that no spline of the most spans keeps within its tolerance of the curve it
/// follows is refused, never laid out off it. The bracket's bend (90°, R 2, T 2, K ½, toward the
/// material: the sheet round it at radius 4, its anchors 4 tan 45° = 4 from its tangent lines)
/// torn at its end against a plane all but along the joint, its normal (1e-6, 0, 1), offset 0:
/// turned φ, the face a thickness in (radius 2) keeps the metal off the plane, and the end lies
/// 100 + 1e6 (4φ/π - 2 sin φ) along the joint, a million times what the metal rises. It swings
/// 421 m back (at cos φ = 2/π) and returns. Sixteen even cubic spans, h = π/32, miss it by up to
/// h^4 x 2e6 / 384 = 0.48 mm (2e6 the most its fourth derivative, -2e6 sin φ, reaches), nearly
/// 500 times the 0.001 mm tolerance. A plane at no number (offset NaN) puts every point of the
/// end at none, which no spline keeps within anything.
#[test]
fn a_torn_end_no_spline_follows_within_its_tolerance_is_refused() {
    for offset in [0.0, f64::NAN] {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
        b.relief.1 = Relief::Tear { normal: Vec3::new(1e-6, 0.0, 1.0), offset };
        let dev = develop(&bracket(b), &[(0, Rigid2::IDENTITY)]);
        assert!(matches!(&dev, Err(Refusal::Joint { joint: 0, why: JointRefusal::TornEnd })), "offset {offset}: {dev:?}");
    }
}

/// A plate whose side runs at a slant to its bend, the flange's side carrying the plate's on
/// straight across the sharp (the two surfaces unfolded about it): 0.75 along the bend for every
/// mm toward the flange. T 2, R 2, K 0.44, a right angle toward the material, so the surfaces lie
/// `r = R + T = 4` from the bend's axis and each tangent line lies `4 tan 45° = 4` from the sharp.
/// The plate is the `a` panel, its sharp along x from (0, 0) and its material above, its side
/// through (0, 0) and (−45, 60); the flange is drawn in a chart of its own, its side through its
/// anchor's origin and (15, −20) there. The side crosses the plate's tangent line at −3 along the
/// bend and the flange's at +3.
fn slanted_bracket(relief: Relief) -> Sheet {
    let chart = Rigid2::onto(Vec2::ZERO, Vec2::X, Vec2::new(7.0, -3.0), Vec2::from_angle(1.1)).unwrap_or(Rigid2::IDENTITY);
    let poly = |pts: &[(f64, f64)]| Region2 {
        outer: (Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>())).ccw(),
        holes: Vec::new(),
    };
    let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
    b.ends = ZoneEnds { near: (-3.0, 100.0), far: (3.0, 100.0) };
    b.tails = (Tail::Keep, Tail::Keep);
    b.relief = (relief, Relief::Notch);
    Sheet {
        thickness: T,
        k_factor: 0.44,
        panels: vec![
            Panel { name: "plate".into(), region: poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0)]), ..Panel::default() },
            Panel {
                name: "flange".into(),
                region: chart.region(&poly(&[(0.0, 0.0), (15.0, -20.0), (100.0, -20.0), (100.0, 0.0)])),
                ..Panel::default()
            },
        ],
        joints: vec![Joint {
            a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: 1, origin: chart.point(Vec2::ZERO), dir: chart.vector(Vec2::X) },
            kind: JointKind::Bend(b),
        }],
        corners: Vec::new(),
        cuts: Vec::new(),
    }
}

/// The points of a zone's outline at its start (x below 50), strictly between its tangent lines.
fn zone_start_points(zone: &Zone, near_y: f64, far_y: f64) -> Vec<Vec2> {
    zone.region
        .outer
        .segs
        .iter()
        .flat_map(|s| (0..=40).map(move |k| s.point_at(k as f64 / 40.0)))
        .filter(|p| p.x < 50.0 && p.y < near_y - 1e-6 && p.y > far_y + 1e-6)
        .collect()
}

/// The zone's free end follows both sides through the bend, square through the sheet: a point of
/// the plate's side `q` past its tangent line toward the sharp lies on the ray `φ = atan(q / 4)`
/// round the bend, which the neutral arc puts `(R + K T) φ = 2.88 φ` past the tangent line in the
/// flat. So the end runs from (−3, 4) on the plate's tangent line through (0, 4 − BA/2) where the
/// sharp lands, mid-zone, to (3, 4 − BA) on the flange's: it rises 6 along the bend across the
/// BA = 1.44π = 4.524 wide zone, where a straight line from end to end would keep the side's
/// slant. It leaves the plate's side turned by atan(0.75 · 4 / 2.88) − atan(0.75) = 9.30°.
#[test]
fn a_free_end_follows_both_panels_outlines_through_the_bend() {
    let (r, rn) = (R + T, R + 0.44 * T);
    let ba = FRAC_PI_2 * rn;
    let dev = develop(&slanted_bracket(Relief::Outline), &[(0, Rigid2::IDENTITY)]);
    let dev = match dev {
        Ok(d) => d,
        Err(e) => panic!("the bracket lays out: {e:?}"),
    };
    let [zone] = dev.zones.as_slice() else { panic!("one zone: {dev:?}") };
    // The flat frame's y runs into the plate: across the joint toward the flange is −y.
    let (near_y, far_y) = (4.0, 4.0 - ba);
    let pts = zone_start_points(zone, near_y, far_y);
    assert!(pts.len() > 40, "the end is drawn: {pts:?}");
    for p in &pts {
        let across = -p.y;
        // On the plate's half, `q` past its tangent line; on the flange's, past the flange's.
        let along = if across <= ba / 2.0 - 4.0 {
            -3.0 + 0.75 * r * ((across + 4.0) / rn).det_tan()
        } else {
            3.0 - 0.75 * r * (((ba - 4.0) - across) / rn).det_tan()
        };
        assert!((p.x - along).abs() < 2e-3, "({}, {}) is {} along the bend, not {along}", p.x, p.y, p.x);
    }
    let has = |q: Vec2| pts.iter().any(|p| p.dist(q) < 2e-3);
    assert!(has(Vec2::new(0.0, 4.0 - ba / 2.0)), "through the sharp's place");
    let ends = zone.near.iter().chain(&zone.far).copied().collect::<Vec<_>>();
    assert!(ends.iter().any(|p| p.dist(Vec2::new(-3.0, 4.0)) < 1e-9) && ends.iter().any(|p| p.dist(Vec2::new(3.0, 4.0 - ba)) < 1e-9), "{ends:?}");
    // Leaving the plate's tangent line the end turns 9.30° off the side's slant.
    let turn = (0.75 * r / rn).det_atan() - (0.75f64).det_atan();
    assert!((turn.to_degrees() - 9.2992).abs() < 1e-3, "{}", turn.to_degrees());
}

/// A tapered end runs straight across the zone, from (−3, 4) on the plate's tangent line to
/// (3, 4 − BA) on the flange's, whichever way the bend turns: one line, with no corner at the
/// sharp's place mid-zone.
#[test]
fn a_tapered_free_end_runs_straight_across_the_zone() {
    let ba = FRAC_PI_2 * (R + 0.44 * T);
    for toward in [true, false] {
        let mut sheet = slanted_bracket(Relief::Taper);
        if let Some(Joint { kind: JointKind::Bend(b), .. }) = sheet.joints.first_mut() {
            b.toward_material = toward;
        }
        let dev = match develop(&sheet, &[(0, Rigid2::IDENTITY)]) {
            Ok(d) => d,
            Err(e) => panic!("the bracket lays out (toward {toward}): {e:?}"),
        };
        let [zone] = dev.zones.as_slice() else { panic!("one zone: {dev:?}") };
        // Turned away from the material the setback is R, not R + T.
        let near_y = if toward { R + T } else { R };
        let (from, to) = (Vec2::new(-3.0, near_y), Vec2::new(3.0, near_y - ba));
        let ends: Vec<&Seg2> = zone.region.outer.segs.iter().filter(|s| s.start().x < 50.0 && s.end().x < 50.0).collect();
        let [Seg2::Line { a, b }] = ends.as_slice() else { panic!("one line at the start (toward {toward}): {ends:?}") };
        let (hi, lo) = if a.y > b.y { (a, b) } else { (b, a) };
        assert!(hi.dist(from) < 1e-9 && lo.dist(to) < 1e-9, "toward {toward}: {hi:?} to {lo:?}");
    }
}

/// The bracket of [`slanted_bracket`] with its plate's slanted side made a slit's, as where a
/// flange stands on a hole's edge between slits (#11903): the plate runs on round a hole, whose
/// top edge lies on the band's far line (y = −2, T past the sharp), and the slit's side runs
/// from the hole's corner at (1.5, −2) up through (−3, 4) on the plate's tangent line to its
/// tip at (−13.5, 18), the plate past it. `split` puts a vertex in that side at (−1.5, 2),
/// halfway across the band.
fn slit_bracket(split: bool) -> Sheet {
    let mut sheet = slanted_bracket(Relief::Outline);
    let mut hole = vec![(1.5, -2.0)];
    if split {
        hole.push((-1.5, 2.0));
    }
    hole.extend([(-13.5, 18.0), (-15.0, 18.0), (0.0, -2.0), (0.0, -60.0), (100.0, -60.0), (100.0, -2.0)]);
    let ring = |pts: &[(f64, f64)]| (Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>())).ccw();
    if let Some(plate) = sheet.panels.get_mut(0) {
        plate.region = Region2 { outer: ring(&[(-60.0, -80.0), (140.0, -80.0), (140.0, 60.0), (-60.0, 60.0)]), holes: vec![ring(&hole).reversed()] };
    }
    sheet
}

/// A straight side split at a vertex of its loop (an edge of the part split there) bounds the
/// band as the side whole does. The slit's side of [`slit_bracket`] runs straight across the
/// plate's band, so the band's end follows it, from (−3, 4) on the plate's tangent line to
/// (1.5, −2) on its far line, and the plate past the slit keeps its band. Split halfway across
/// the band, the side still does: a square end at −3 would cross the slit and take a triangle
/// of the plate past it.
#[test]
fn a_straight_side_split_at_a_vertex_bounds_the_band_as_one_side() {
    let trim = |split: bool| {
        let dev = match develop(&slit_bracket(split), &[(0, Rigid2::IDENTITY)]) {
            Ok(d) => d,
            Err(e) => panic!("the bracket lays out (split {split}): {e:?}"),
        };
        dev.trims.iter().find(|t| t.panel == 0).map(|t| t.region.outer.segs.iter().map(Seg2::start).collect::<Vec<_>>()).unwrap_or_default()
    };
    let (whole, split) = (trim(false), trim(true));
    assert!(
        whole.iter().any(|p| p.dist(Vec2::new(-3.0, 4.0)) < 2e-3) && whole.iter().any(|p| p.dist(Vec2::new(1.5, -2.0)) < 2e-3),
        "the side whole: the band's end follows it across: {whole:?}"
    );
    assert!(
        whole.len() == split.len() && whole.iter().zip(&split).all(|(a, b)| a.dist(*b) < 1e-9),
        "the side split cuts the same band: {whole:?} vs {split:?}"
    );
}

/// A free end square to its bend follows both sides straight across: the zone is the one a notch
/// gives, a rectangle of the zone's width.
#[test]
fn a_square_free_end_follows_its_outlines_straight_across() {
    let dev = |relief: Relief| {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
        b.relief = (relief, relief);
        develop(&bracket(b), &[(0, Rigid2::IDENTITY)]).unwrap_or_default()
    };
    let (outline, notch) = (dev(Relief::Outline), dev(Relief::Notch));
    let ([a], [b]) = (outline.zones.as_slice(), notch.zones.as_slice()) else { panic!("one zone each: {outline:?} {notch:?}") };
    assert_eq!(a.region, b.region);
    assert!(a.region.outer.segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
}

/// A free end where the plate's side, from its tangent line, turns back out of the band under the
/// bend before it reaches the sharp (a V cut into the plate's side there: in 1 mm past the tangent
/// line, back out 1 mm before it) can't follow it, and is refused, naming the joint.
#[test]
fn an_outline_that_turns_back_before_the_sharp_is_refused() {
    let mut sheet = slanted_bracket(Relief::Outline);
    if let Some(p) = sheet.panels.first_mut() {
        let pts = [(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (-45.0, 60.0), (-3.0, 4.0), (-2.0, 3.0), (-1.0, 5.0)];
        p.region = Region2 { outer: (Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>())).ccw(), holes: Vec::new() };
    }
    assert!(matches!(develop(&sheet, &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::OutlineEnd })));
}

/// Laid out 1e12 mm from the flat frame's origin, the slanted bracket's free end can't be carried
/// within its tolerance: its points are taken off and put back on a frame that far away, whose
/// rounding (64 units in the last place of 1e12, about 1.4e-2 mm) is over the quarter of the
/// tolerance the carry leaves for it. It is refused, naming the joint, rather than built from
/// rounded numbers. Near the origin the same bracket lays out.
#[test]
fn a_free_end_laid_out_too_far_to_carry_within_its_tolerance_is_refused() {
    let sheet = slanted_bracket(Relief::Outline);
    let far = Rigid2::onto(Vec2::ZERO, Vec2::X, Vec2::new(1e12, 0.0), Vec2::X).unwrap_or(Rigid2::IDENTITY);
    assert!(matches!(develop(&sheet, &[(0, far)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::OutlineFit })));
    assert!(develop(&sheet, &[(0, Rigid2::IDENTITY)]).is_ok());
}

/// Two circles are one hole when their centres and radii are each less than the tolerance apart; a
/// tolerance of nothing, or a number that is none, makes no circle the same as any.
#[test]
fn circles_are_one_hole_within_a_tolerance_of_centre_and_radius() {
    use super::{Circle, same_circle};
    let hole: Circle = (Vec2::new(30.0, 40.0), 2.125);
    assert!(same_circle(hole, hole, 1e-6));
    assert!(same_circle(hole, (Vec2::new(30.0 + 5e-7, 40.0 - 5e-7), 2.125 + 5e-7), 1e-6));
    assert!(!same_circle(hole, (Vec2::new(30.0 + 2e-6, 40.0), 2.125), 1e-6), "centres apart");
    assert!(!same_circle(hole, (Vec2::new(30.0, 40.0), 2.125 + 2e-6), 1e-6), "radii apart");
    assert!(!same_circle(hole, hole, 0.0), "less than nothing apart is no hole");
    assert!(!same_circle(hole, hole, f64::NAN));
    assert!(!same_circle(hole, (Vec2::new(f64::NAN, 40.0), 2.125), 1e-6));
}

/// A note beside a hole stands level with its centre, a half height clear of its rim on the right:
/// its lower left corner is half a height below the centre's level, so its middle is on it.
#[test]
fn a_note_beside_a_hole_stands_level_with_its_centre_clear_of_its_rim() {
    use super::note_beside;
    let at = note_beside((Vec2::new(30.0, 40.0), 2.125), 3.0);
    assert_eq!((at.x, at.y), (30.0 + 2.125 + 1.5, 40.0 - 1.5));
    let at = note_beside((Vec2::new(-5.0, 0.0), 1.0), 5.0);
    assert_eq!((at.x, at.y), (-5.0 + 1.0 + 2.5, -2.5));
}

/// A bracket's panels, their material in the flat, its bend's zone as holes reach it, and the
/// zone itself ([`perforated_bracket`]).
type PerforatedBracket = (Vec<HolePanel>, Vec<(usize, Region2)>, Vec<HoleBend>, Zone);

/// The bracket's base and flange as panels a perforation hole may lie on (each panel's frame in
/// space and its place in the flat), each panel's material in the flat, and its bend's zone: the
/// bracket laid out from its base and folded with the base where it is drawn.
fn perforated_bracket(b: Bend) -> PerforatedBracket {
    let sheet = bracket(b);
    let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap_or_else(|e| panic!("{e}"));
    let folded = fold(&sheet, &dev, &[Rigid3::IDENTITY]).unwrap_or_else(|e| panic!("{e}"));
    let panels = (0..2)
        .map(|i| HolePanel { planar: true, place: folded.places.get(i).copied().flatten().zip(dev.placements.get(i).copied().flatten()) })
        .collect();
    let material = dev.panels.iter().enumerate().filter_map(|(i, p)| p.as_ref().map(|p| (i, p.region.clone()))).collect();
    let (Some(zone), Some(Some(bent))) = (dev.zones.first(), folded.bends.first()) else { panic!("one bend") };
    let bends = vec![HoleBend { zone: zone.clone(), bent: *bent, tabs: Vec::new() }];
    (panels, material, bends, zone.clone())
}

/// Holes of two cut fields that touch are refused ([`cut_holes`]) whatever their sizes and
/// wherever they fall on its grids: two of radius 1 just within the contact distance whose
/// centres lie two diameters' cells apart, and a wide hole that touches one of a field of narrow
/// ones beside it (each a hole's width apart), which the wide hole's cells must not hide.
#[test]
fn cut_holes_meet_across_a_grids_cells_and_sizes() {
    let (panels, material, bends, _) = perforated_bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let cut = |holes: &[((Vec2, f64), u64, bool)]| cut_holes(&panels, &material, &bends, holes, &[]);
    let pair = [((Vec2::new(49.999_999_75, 40.0), 1.0), 1, true), ((Vec2::new(52.000_000_25, 40.0), 1.0), 2, true)];
    assert_eq!(cut(&pair), Err(HoleRefusal::Meet { fields: [1, 2] }));
    let narrow: Vec<((Vec2, f64), u64, bool)> = (0..20)
        .flat_map(|i| {
            (0..20).map(move |j| {
                let at = Vec2::new(49.0 + 0.1 * f64::from(i), 39.0 + 0.1 * f64::from(j));
                ((at, 0.04), 1, true)
            })
        })
        .collect();
    let with_wide = |gap: f64| {
        let mut holes = narrow.clone();
        holes.push(((Vec2::new(49.0 + 1.9 + 0.04 + 2.0 + gap, 40.0), 2.0), 2, true));
        cut(&holes)
    };
    assert_eq!(with_wide(0.0), Err(HoleRefusal::Meet { fields: [1, 2] }), "touching");
    let clear = with_wide(0.01).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(clear.iter().all(|h| h.as_ref().map(|h| h.0) == Some(0)), "{clear:?}");
}

/// A perforation hole through a flat panel is a cylinder through the thickness: its volume
/// π r² t, its walls 2π r t less the two disks it opens, its centroid mid-depth over its centre,
/// and its inertia the cylinder's, V (3r² + t²)/12 across its axis and V r²/2 about it, turned
/// with the panel. Here the panel's normal is the world's x.
#[test]
fn a_perforation_hole_through_a_flat_panel_is_a_cylinder() {
    let (r, t) = (1.5, T);
    let Some(frame) = Rigid3::frame(Vec3::new(1.0, 2.0, 3.0), Vec3::Y, Vec3::Z) else { panic!("a frame") };
    let masses = flat_hole_masses(&frame, &[(Vec2::new(10.0, 20.0), r)], t).unwrap_or_else(|e| panic!("{e:?}"));
    let [hole] = masses.as_slice() else { panic!("one hole") };
    let v = PI * r * r * t;
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs().max(1.0);
    assert!(close(hole.volume, v), "{}", hole.volume);
    assert!(close(hole.area, 2.0 * PI * r * t - 2.0 * PI * r * r), "{}", hole.area);
    assert!(near3(hole.centroid, Vec3::new(1.0 + t / 2.0, 12.0, 23.0)), "{:?}", hole.centroid);
    let (across, about) = (v * (3.0 * r * r + t * t) / 12.0, v * r * r / 2.0);
    let want = [[about, 0.0, 0.0], [0.0, across, 0.0], [0.0, 0.0, across]];
    for (row, want_row) in hole.inertia.iter().zip(want) {
        for (got, want) in row.iter().zip(want_row) {
            assert!(close(*got, want), "{:?}", hole.inertia);
        }
    }
    assert_eq!(flat_hole_masses(&frame, &[(Vec2::ZERO, r)], 0.0), Err(HoleRefusal::Thickness));
}

/// A bend that runs through a perforation hole bends it with the sheet, and the hole's volume
/// stays π r² t when the neutral fiber lies mid-thickness (K = 0.5): the bend stretches the
/// metal by its distance from the axis over the neutral radius, which averages 1 through the
/// thickness. A hole wider than the zone has parts on both panels too; a hole beside the bend is
/// the cylinder through its panel.
#[test]
fn a_perforation_hole_a_bend_runs_through_keeps_its_volume() {
    for toward in [true, false] {
        let mut b = bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0));
        b.toward_material = toward;
        let (panels, material, bends, zone) = perforated_bracket(b);
        let [n0, n1] = zone.near;
        let [f0, f1] = zone.far;
        let middle = (n0 + n1 + f0 + f1) * 0.25;
        // One inside the zone, one across it onto both panels, one clear of it on the base.
        let width = f0.dist(n0);
        let beside = middle + (n0 - f0) * (12.0 / width);
        let holes = [(middle, 0.4 * width), (middle, 2.0 * width), (beside, 2.0)];
        let masses = hole_masses(&panels, &material, &bends, &holes, T).unwrap_or_else(|e| panic!("{e:?}"));
        for ((_, r), hole) in holes.iter().zip(&masses) {
            let v = PI * r * r * T;
            assert!((hole.volume - v).abs() <= 1e-9 * v, "{toward}: {} against {v}", hole.volume);
        }
        let Some(cylinder) = masses.get(2) else { panic!("three holes") };
        let Some(base) = panels.first().and_then(|p| p.place) else { panic!("the base is placed") };
        let on_base = flat_hole_masses(&base.0, &[(base.1.inverse().point(beside), 2.0)], T).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(on_base.first(), Some(cylinder), "{toward}");
    }
}

/// What the holes' masses are not found for: a hole a bend's end runs through, a hole on a panel
/// that is not on a plane, a hole on no panel's material, a thickness that is no number, and a
/// hole whose centre or radius is no number or whose radius is not positive.
#[test]
fn perforation_holes_the_masses_are_refused_for() {
    let (mut panels, material, bends, zone) = perforated_bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let [n0, _] = zone.near;
    let [f0, _] = zone.far;
    let end = (n0 + f0) * 0.5;
    let refused = |panels: &[HolePanel], c: Vec2, t: f64| hole_masses(panels, &material, &bends, &[(c, 1.0)], t).err();
    assert_eq!(refused(&panels, end, T), Some(HoleRefusal::AcrossBendEnd));
    assert_eq!(refused(&panels, Vec2::new(500.0, 500.0), T), Some(HoleRefusal::NoPanel));
    assert_eq!(refused(&panels, Vec2::new(50.0, 40.0), f64::NAN), Some(HoleRefusal::Thickness));
    for hole in [
        (Vec2::new(50.0, 40.0), f64::NAN),
        (Vec2::new(50.0, 40.0), -1.0),
        (Vec2::new(50.0, 40.0), 0.0),
        (Vec2::new(f64::INFINITY, 40.0), 1.0),
        (Vec2::new(50.0, f64::NAN), 1.0),
    ] {
        assert_eq!(hole_masses(&panels, &material, &bends, &[hole], T).err(), Some(HoleRefusal::Hole), "{hole:?}");
        let flat = Rigid3::frame(Vec3::ZERO, Vec3::X, Vec3::Y);
        if let Some(flat) = flat {
            assert_eq!(flat_hole_masses(&flat, &[hole], T), Err(HoleRefusal::Hole), "{hole:?}");
        }
    }
    if let Some(base) = panels.first_mut() {
        base.planar = false;
    }
    assert_eq!(refused(&panels, Vec2::new(50.0, 40.0), T), Some(HoleRefusal::OnRoll));
}

/// The bracket with its base's region `base`: its sharp still runs along y = 0 from x 0 to 100.
fn bracket_with_base(b: Bend, base: Region2) -> Sheet {
    let mut sheet = bracket(b);
    if let Some(p) = sheet.panels.first_mut() {
        p.region = base;
    }
    sheet
}

/// The base, 100 x 60, with the given holes (each made to run clockwise, round no material).
fn base_with_holes(holes: Vec<Loop2>) -> Region2 {
    Region2 { outer: rect(0.0, 0.0, 100.0, 60.0).outer, holes: holes.into_iter().map(|h| h.ccw().reversed()).collect() }
}

/// A circle as two half arcs.
fn circle_loop(c: Vec2, r: f64) -> Loop2 {
    Loop2 { segs: vec![Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI }, Seg2::Arc { center: c, radius: r, start: PI, sweep: PI }] }
}

/// The bracket's one zone, laid out from its base.
fn only_zone(sheet: &Sheet) -> Zone {
    let dev = match develop(sheet, &[(0, Rigid2::IDENTITY)]) {
        Ok(d) => d,
        Err(e) => panic!("the bracket lays out: {e:?}"),
    };
    match dev.zones.as_slice() {
        [zone] => zone.clone(),
        _ => panic!("one zone: {dev:?}"),
    }
}

/// Points along every segment of a region's outline.
fn outline_points(r: &Region2) -> Vec<Vec2> {
    r.outer.segs.iter().flat_map(|s| (0..=40).map(move |k| s.point_at(k as f64 / 40.0))).collect()
}

/// A slot through the base under the bend (x 40 to 46, from y 10 down to y 1, past the base's
/// tangent line at y = (R + T) tan 45° = 4) runs on into the zone, square through the sheet: the
/// ray that meets the base's surface at the slot's end, 3 past the tangent line, is atan(3/4) round
/// the bend, which the neutral arc puts (R + K T) atan(3/4) = 3 × 0.6435 = 1.9305 past the tangent
/// line in the flat, at y 2.0695. Its sides, square across the joint, stay straight; before the
/// tangent line it lies as the base has it.
#[test]
fn a_slot_under_a_bend_runs_on_into_its_zone() {
    let slot = Loop2::polygon(&[Vec2::new(40.0, 1.0), Vec2::new(46.0, 1.0), Vec2::new(46.0, 10.0), Vec2::new(40.0, 10.0)]).ccw();
    let zone = only_zone(&bracket_with_base(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)), base_with_holes(vec![slot])));
    let [cut] = zone.cuts.as_slice() else { panic!("one cut: {:?}", zone.cuts) };
    let b = bounds(cut);
    let end = 4.0 - 3.0 * 0.75_f64.det_atan();
    assert!(near(b.min, Vec2::new(40.0, end)) && near(b.max, Vec2::new(46.0, 10.0)), "{b:?}, the slot's end at y {end}");
    assert!(cut.outer.segs.iter().all(|s| matches!(s, Seg2::Line { .. })));
}

/// A round hole through the base under the bend (Ø4 at (60, 3), reaching 3 past the base's tangent
/// line at y 4) is carried into the zone square through the sheet: each point of its outline in the
/// zone, `d` past the tangent line in the flat, lies on the ray d / (R + K T) round the bend, which
/// meets the base's surface (R + T) tan(d / (R + K T)) past the tangent line, on the hole's circle
/// there. Its deepest point lands 3 atan(3/4) = 1.9305 past the tangent line.
#[test]
fn a_round_hole_under_a_bend_is_carried_into_its_zone_square_through_the_sheet() {
    let zone =
        only_zone(&bracket_with_base(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)), base_with_holes(vec![circle_loop(Vec2::new(60.0, 3.0), 2.0)])));
    let [cut] = zone.cuts.as_slice() else { panic!("one cut: {:?}", zone.cuts) };
    let pts: Vec<Vec2> = outline_points(cut).into_iter().filter(|p| p.y < 4.0 - 1e-6).collect();
    assert!(pts.len() > 20, "the hole reaches the zone: {pts:?}");
    for p in &pts {
        let on_base = 4.0 - 4.0 * ((4.0 - p.y) / 3.0).det_tan();
        let off = (Vec2::new(p.x, on_base) - Vec2::new(60.0, 3.0)).len() - 2.0;
        assert!(off.abs() < 2e-3, "({}, {}) is {off} off the circle", p.x, p.y);
    }
    let deepest = pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    assert!((deepest - (4.0 - 3.0 * 0.75_f64.det_atan())).abs() < 2e-3, "{deepest}");
}

/// A notch in the base from the sharp (x 40 to 46, 2 deep) and one in the flange at the same place
/// (a hole cut through the bend's sharp, as the two panels hold it) are each carried into the
/// zone, and meet in its middle, where the sharp lands from both sides: 3 × π/4 = 2.3562 past
/// either tangent line, at y 4 − 2.3562 = 1.6438. The base's runs from there to 3 atan(2/4) =
/// 1.3909 past its tangent line (y 2.6091), the flange's to as far past the flange's (at
/// y 4 − BA = −0.7124), y 0.6785.
#[test]
fn notches_in_from_the_sharp_on_both_sides_meet_in_the_middle_of_the_zone() {
    let chart = Rigid2::onto(Vec2::ZERO, Vec2::X, Vec2::new(7.0, -3.0), Vec2::from_angle(1.1)).unwrap_or(Rigid2::IDENTITY);
    let notched = |pts: &[(f64, f64)]| Region2 {
        outer: Loop2::polygon(&pts.iter().map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()).ccw(),
        holes: Vec::new(),
    };
    let mut sheet = bracket_with_base(
        bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)),
        notched(&[(0.0, 0.0), (40.0, 0.0), (40.0, 2.0), (46.0, 2.0), (46.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)]),
    );
    if let Some(p) = sheet.panels.get_mut(1) {
        p.region =
            chart.region(&notched(&[(0.0, -20.0), (100.0, -20.0), (100.0, 0.0), (46.0, 0.0), (46.0, -2.0), (40.0, -2.0), (40.0, 0.0), (0.0, 0.0)]));
    }
    let zone = only_zone(&sheet);
    let [a, b] = zone.cuts.as_slice() else { panic!("a cut from each panel: {:?}", zone.cuts) };
    let mid = 4.0 - 3.0 * FRAC_PI_4;
    let (ba, bb) = (bounds(a), bounds(b));
    assert!(near(ba.min, Vec2::new(40.0, mid)) && near(ba.max, Vec2::new(46.0, 4.0 - 3.0 * 0.5_f64.det_atan())), "the base's: {ba:?}");
    assert!(
        near(bb.min, Vec2::new(40.0, 4.0 - 3.0 * FRAC_PI_2 + 3.0 * 0.5_f64.det_atan())) && near(bb.max, Vec2::new(46.0, mid)),
        "the flange's: {bb:?}"
    );
}

/// A hole under the base's sharp past the zone's end along the joint (the bend runs x 0 to 50; the
/// hole lies at x 70 to 76, in the base's kept tail) is no cut of the zone.
#[test]
fn a_hole_beside_a_bend_past_its_end_is_no_cut_of_its_zone() {
    let hole = Loop2::polygon(&[Vec2::new(70.0, 1.0), Vec2::new(76.0, 1.0), Vec2::new(76.0, 10.0), Vec2::new(70.0, 10.0)]).ccw();
    let zone = only_zone(&bracket_with_base(bend(FRAC_PI_2, Datum::Sharp, (0.0, 50.0)), base_with_holes(vec![hole])));
    assert!(zone.cuts.is_empty(), "{:?}", zone.cuts);
}

/// Laid out 1e12 mm from the flat frame's origin, a round hole under the bend can't be carried
/// within the tolerance (see
/// `a_free_end_laid_out_too_far_to_carry_within_its_tolerance_is_refused`): it is refused,
/// naming the joint. Near the origin the same bracket lays out.
#[test]
fn a_hole_under_a_bend_laid_out_too_far_to_carry_is_refused() {
    let sheet = bracket_with_base(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)), base_with_holes(vec![circle_loop(Vec2::new(60.0, 3.0), 2.0)]));
    let far = Rigid2::onto(Vec2::ZERO, Vec2::X, Vec2::new(1e12, 0.0), Vec2::X).unwrap_or(Rigid2::IDENTITY);
    assert!(matches!(develop(&sheet, &[(0, far)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::CutFit })));
    assert!(develop(&sheet, &[(0, Rigid2::IDENTITY)]).is_ok());
}

/// A hole under the bend whose arc, kept as the base has it, starts `gap` off where the carried
/// side before it ends (the hole x 40 to 46 from y 1 to its tangent line at y 4, its top an arc
/// over to y 7) is refused where the arc can't be moved onto it and the booleans wouldn't close
/// the loop: 1e-5 off, though a line's or a cubic's start is moved as far as 2.5e-4 (the
/// layout's `TEAR_TOL` / 4). Within a rounding it lays out, cut into the zone.
#[test]
fn a_hole_under_a_bend_whose_kept_arc_starts_off_its_carried_side_is_refused() {
    let hole = |gap: f64| Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(46.0, 1.0), b: Vec2::new(46.0, 4.0) },
            // Counter-clockwise from (46, 4) over the top to `gap` short of (40, 4); the base
            // holds the hole the other way round, so the arc then starts there.
            Seg2::Arc { center: Vec2::new(43.0 - gap / 2.0, 4.0), radius: 3.0 + gap / 2.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(40.0, 4.0), b: Vec2::new(40.0, 1.0) },
            Seg2::Line { a: Vec2::new(40.0, 1.0), b: Vec2::new(46.0, 1.0) },
        ],
    };
    let sheet = |gap: f64| bracket_with_base(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)), base_with_holes(vec![hole(gap)]));
    assert!(matches!(develop(&sheet(1e-5), &[(0, Rigid2::IDENTITY)]), Err(Refusal::Joint { joint: 0, why: JointRefusal::CutFit })));
    let zone = only_zone(&sheet(1e-12));
    assert_eq!(zone.cuts.len(), 1, "{:?}", zone.cuts);
}

/// A bend's zone `w` wide along x from 0 to `len`, its near edge on y = 0.
fn zone_along_x(len: f64, w: f64) -> Zone {
    Zone {
        joint: 0,
        region: rect(0.0, 0.0, len, w),
        near: [Vec2::new(0.0, 0.0), Vec2::new(len, 0.0)],
        far: [Vec2::new(0.0, w), Vec2::new(len, w)],
        panels: [0, 1],
        cuts: Vec::new(),
    }
}

/// A zone whose near edge has no length.
fn zone_of_no_length() -> Zone {
    Zone { near: [Vec2::new(3.0, 3.0); 2], ..zone_along_x(10.0, 2.0) }
}

#[test]
fn a_zones_middle_and_whether_two_bends_lines_cross() {
    let z = zone_along_x(10.0, 2.0);
    assert!(near(zone_middle(&z), Vec2::new(5.0, 1.0)));
    // A bend across it crosses it; one along it, either way, does not, nor one of no length.
    let across = Zone { near: [Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0)], far: [Vec2::new(-2.0, 0.0), Vec2::new(-2.0, 10.0)], ..z.clone() };
    let back = Zone { near: [Vec2::new(10.0, 5.0), Vec2::new(0.0, 5.0)], far: [Vec2::new(10.0, 7.0), Vec2::new(0.0, 7.0)], ..z.clone() };
    assert!(zones_cross(&z, &across) && zones_cross(&across, &z));
    assert!(!zones_cross(&z, &back) && !zones_cross(&z, &z));
    let none = zone_of_no_length();
    assert!(!zones_cross(&z, &none) && !zones_cross(&none, &across));
}

#[test]
fn a_piece_running_into_another_across_its_bend_reads_its_overrun_and_their_overlap() {
    // A flange 10 long hanging from the zone, from y 2 to 12, meets the far side of a hole that
    // holds y 9 to 11 of it: its far end lies 3 past where they first meet, and they overlap by 2.
    let z = zone_along_x(10.0, 2.0);
    let flange = rect(1.0, 2.0, 9.0, 12.0);
    assert_eq!(overlap_across(&flange, &[rect(1.0, 9.0, 9.0, 11.0)], &z), Some((3.0, 2.0)));
    // A flange hanging the other way is read away from the bend on its own side.
    let below = rect(1.0, -10.0, 9.0, 0.0);
    assert_eq!(overlap_across(&below, &[rect(1.0, -10.0, 9.0, -7.0)], &z), Some((3.0, 3.0)));
    assert_eq!(overlap_across(&flange, &[rect(1.0, 9.0, 9.0, 11.0)], &zone_of_no_length()), None);
}

#[test]
fn a_curved_pieces_overrun_across_its_bend_is_read_off_the_curve_not_its_control_points() {
    // A piece from y 2 to the top of a cubic whose control points reach y 22: the curve itself
    // reaches only 17 (2 + ¾ × 20, at its middle), so where it meets a part held from y 3 to 4 its
    // far end lies 14 past where they first meet, not 19.
    let z = zone_along_x(10.0, 2.0);
    let piece = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(1.0, 2.0), b: Vec2::new(9.0, 2.0) },
                Seg2::Cubic { p0: Vec2::new(9.0, 2.0), p1: Vec2::new(9.0, 22.0), p2: Vec2::new(1.0, 22.0), p3: Vec2::new(1.0, 2.0) },
            ],
        },
        holes: Vec::new(),
    };
    let read = overlap_across(&piece, &[rect(4.0, 3.0, 6.0, 4.0)], &z);
    assert!(read.is_some_and(|(past, overlap)| (past - 14.0).abs() < 1e-6 && (overlap - 1.0).abs() < 1e-12), "{read:?}");
}

#[test]
fn the_edges_two_pieces_share_are_read_along_and_across_the_bend() {
    let z = zone_along_x(10.0, 2.0);
    let flange = rect(1.0, 2.0, 9.0, 12.0);
    // Its tip on an edge along the bend: 8 along.
    assert_eq!(shared_edge_ways(&flange, &rect(0.0, 12.0, 10.0, 20.0), &z), Some((8.0, 0.0)));
    // Its side on an edge across the bend: 10 across; the corner they also touch at is no edge.
    assert_eq!(shared_edge_ways(&flange, &rect(9.0, 0.0, 15.0, 12.0), &z), Some((0.0, 10.0)));
    // Apart, they share nothing.
    assert_eq!(shared_edge_ways(&flange, &rect(20.0, 0.0, 30.0, 12.0), &z), Some((0.0, 0.0)));
    assert_eq!(shared_edge_ways(&flange, &rect(0.0, 12.0, 10.0, 20.0), &zone_of_no_length()), None);
}

/// Which perforation holes go into the solid ([`cut_holes`]): those of a field cut into the solid
/// that lie on a flat panel clear of the bend, each through its panel. One the bend reaches, and
/// every hole of a field that is not cut, stay out (their masses are [`hole_masses`]'s). Holes of
/// two cut fields that meet or touch, and a cut hole that meets a keep-out region, are refused;
/// holes that keep clear of both are not.
#[test]
fn perforation_holes_cut_into_the_solid_are_those_on_a_flat_panel() {
    let (panels, material, bends, zone) = perforated_bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let [n0, n1] = zone.near;
    let [f0, f1] = zone.far;
    let middle = (n0 + n1 + f0 + f1) * 0.25;
    let base = Vec2::new(50.0, 40.0);
    let holes = [((base, 1.0), 7, true), ((middle, 0.5), 7, true), ((base + Vec2::new(5.0, 0.0), 1.0), 8, false)];
    let cut = cut_holes(&panels, &material, &bends, &holes, &[]).unwrap_or_else(|e| panic!("{e:?}"));
    let on: Vec<Option<usize>> = cut.iter().map(|h| h.as_ref().map(|h| h.0)).collect();
    assert_eq!(on, vec![Some(0), None, None]);
    // The hole through the base as a cut-out: two half circles round it, clockwise.
    let Some((_, outline)) = &cut[0] else { panic!("the hole through the base") };
    assert_eq!(outline.segs.len(), 2);
    assert!((outline.signed_area() + PI).abs() < 1e-9);
    assert!(outline.segs.iter().all(|g| matches!(g, Seg2::Arc { center, radius, sweep, .. }
        if center.dist(base) < 1e-12 && (radius - 1.0).abs() < 1e-12 && (sweep + PI).abs() < 1e-12)));
    let pair = |dx: f64| [((base, 1.0), 9, true), ((base + Vec2::new(dx, 0.0), 1.0), 7, true)];
    assert_eq!(cut_holes(&panels, &material, &bends, &pair(1.5), &[]), Err(HoleRefusal::Meet { fields: [7, 9] }));
    assert_eq!(cut_holes(&panels, &material, &bends, &pair(2.0), &[]), Err(HoleRefusal::Meet { fields: [7, 9] }), "touching");
    assert!(cut_holes(&panels, &material, &bends, &pair(2.5), &[]).is_ok());
    // A bead's footprint 3 wide beside the hole: one 1.5 from the hole's edge is clear of it.
    let footprint = |x: f64| Region2 {
        outer: Loop2::polygon(&[Vec2::new(x, 30.0), Vec2::new(x + 3.0, 30.0), Vec2::new(x + 3.0, 50.0), Vec2::new(x, 50.0)]),
        holes: Vec::new(),
    };
    let one = [((base, 1.0), 7, true)];
    assert_eq!(cut_holes(&panels, &material, &bends, &one, &[footprint(50.5)]), Err(HoleRefusal::KeepOut { field: 7 }));
    assert!(cut_holes(&panels, &material, &bends, &one, &[footprint(52.5)]).is_ok());
}

/// A perforation hole whose edge touches a bend's zone, on either panel, stays out of the solid
/// ([`cut_holes`]): its outline would meet the panel's edge there. No bend runs through it, so what
/// it takes off the measure ([`hole_masses`]) is still the whole cylinder through its panel,
/// π r² t. One a hundredth of a millimetre clear of the zone goes into the solid.
#[test]
fn a_perforation_hole_that_touches_a_bend_stays_out_of_the_solid() {
    let (panels, material, bends, zone) = perforated_bracket(bend(FRAC_PI_2, Datum::Sharp, (0.0, 100.0)));
    let [n0, n1] = zone.near;
    let [f0, f1] = zone.far;
    let across = (f0 - n0) * (1.0 / f0.dist(n0));
    let r = 2.0;
    for (panel, line, away) in [(0, (n0 + n1) * 0.5, across * -1.0), (1, (f0 + f1) * 0.5, across)] {
        for (gap, on) in [(0.0, None), (5e-7, None), (0.01, Some(panel))] {
            let hole = (line + away * (r + gap), r);
            let cut = cut_holes(&panels, &material, &bends, &[(hole, 7, true)], &[]).unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(cut.iter().map(|h| h.as_ref().map(|h| h.0)).collect::<Vec<_>>(), [on], "panel {panel}, {gap} clear");
            let masses = hole_masses(&panels, &material, &bends, &[hole], T).unwrap_or_else(|e| panic!("{e:?}"));
            let [mass] = masses.as_slice() else { panic!("one hole") };
            let v = PI * r * r * T;
            assert!((mass.volume - v).abs() <= 1e-9 * v, "panel {panel}, {gap} clear: {} against {v}", mass.volume);
        }
    }
}

/// #34871: a slanted panel edge that widens into a bend's band past the bend's end, with nothing
/// supporting it past the bend relief's width on the kept side of the tangent line, must be
/// trimmed off by the band trim with no relief slot; cutting a relief slot through an unsupported
/// triangular overhang would sever its tip into a loose piece. When the kept side does reach past
/// the relief width, the slot is still cut and the band stops at the bend's end.
#[test]
fn slanted_overhang_unsupported_outside_band_is_trimmed_without_relief_slot() {
    let build = |bend_end: f64, keeps: bool| {
        // Panel 0 widens at 45° toward the anchor y = 0: x = 100 at y = 30, x = 125 at the tangent
        // line y = 5 (setback = R + T = 5), and x = 130 at the anchor y = 0.
        let panel_a = Panel {
            name: "end".into(),
            surface: Surface::Plane,
            region: Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(130.0, 0.0), Vec2::new(100.0, 30.0), Vec2::new(0.0, 30.0)]).ccw(),
                holes: Vec::new(),
            },
        };
        let panel_b = Panel { name: "flange".into(), surface: Surface::Plane, region: rect(0.0, -14.5, bend_end, 0.0) };
        let b = Bend {
            angle: FRAC_PI_2,
            radius: 2.5,
            toward_material: true,
            datum: Datum::Sharp,
            length: bend_end,
            ends: ZoneEnds { near: (0.0, bend_end), far: (0.0, bend_end) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::Outline, Relief::Slot { width: 2.5, depth: 1.25 }),
            k_factor: None,
            keeps_overhang: [[false, keeps], [false; 2]],
        };
        let sheet = Sheet {
            thickness: 2.5,
            k_factor: 0.44,
            panels: vec![panel_a, panel_b],
            joints: vec![Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(b),
            }],
            ..Sheet::default()
        };
        develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap()
    };

    // Bend ends at x = 125 (where the 45° side meets the tangent line y = 5) and x = 122 (where
    // the tangent line reaches 125 > 122 + 2.5, but the 1.25 mm relief depth reaches y = 6.25 where
    // the slanted edge is only at x = 123.75 < 124.5): in both cases cutting the relief slot would
    // sever the triangular overhang, so the band trim must extend past x = 130 with no relief slot.
    for bend_end in [125.0, 122.0] {
        let unsupported = build(bend_end, false);
        let trims_a: Vec<_> = unsupported.trims.iter().filter(|tr| tr.panel == 0).collect();
        assert_eq!(trims_a.len(), 1, "bend_end={bend_end}: no relief slot cut through unsupported overhang: {trims_a:?}");
        let max_x = trims_a[0].region.outer.segs.iter().map(|s| s.start().x).fold(f64::NEG_INFINITY, f64::max);
        assert!(max_x > 130.0, "bend_end={bend_end}: band trim must extend past x = 130, got {max_x}");
        assert_eq!(unsupported.overhangs, [(0, 0, 1)], "bend_end={bend_end}: the trimmed overhang is listed");
        assert_eq!(unsupported.trimmed_corners, [(0, 0, bend_end)], "bend_end={bend_end}: a corner of the panel's own");
        // Left there by a cut (#37295), the overhang stays: the band stops at the bend's end, and the
        // relief slot is cut beside it.
        let kept = build(bend_end, true);
        let trims_a: Vec<_> = kept.trims.iter().filter(|tr| tr.panel == 0).collect();
        assert_eq!(trims_a.len(), 2, "bend_end={bend_end}: a kept overhang has its relief slot: {trims_a:?}");
        assert!(kept.overhangs.is_empty(), "bend_end={bend_end}: {:?}", kept.overhangs);
    }

    // Control: bend ends at x = 120 (at y = 6.25 past the relief depth, the slanted edge is at
    // x = 123.75 > 120 + 2.5 = 122.5): the kept side supports material past the full relief
    // footprint, so the band stops at 120 and the relief slot is cut.
    let supported = build(120.0, false);
    let trims_a: Vec<_> = supported.trims.iter().filter(|tr| tr.panel == 0).collect();
    assert_eq!(trims_a.len(), 2, "supported panel keeps its relief slot: {trims_a:?}");
}

/// An outline that a cut took back to an obround relief 8 wide and 2 deep, the relief with it: the
/// slivers beside its half round run on past the bend's end at x = 50 by the relief's width. The
/// bend trims them unless it keeps them, and lists the end either way.
#[test]
fn slivers_beside_a_relief_cut_into_the_outline_stay_where_the_bend_keeps_them() {
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    // The bend's line is y = 4 (radius and thickness), the half round's middle y = 2.
    let segs = vec![
        line((0.0, 0.0), (50.0, 0.0)),
        line((50.0, 0.0), (50.0, 2.0)),
        Seg2::Arc { center: Vec2::new(54.0, 2.0), radius: 4.0, start: PI, sweep: -PI },
        line((58.0, 2.0), (58.0, 40.0)),
        line((58.0, 40.0), (0.0, 40.0)),
        line((0.0, 40.0), (0.0, 0.0)),
    ];
    for keeps in [false, true] {
        let plate =
            Panel { name: "plate".into(), surface: Surface::Plane, region: Region2 { outer: Loop2 { segs: segs.clone() }, holes: Vec::new() } };
        let flange = Panel { name: "flange".into(), surface: Surface::Plane, region: rect(0.0, -12.0, 50.0, 0.0) };
        let b = Bend {
            angle: FRAC_PI_2,
            radius: 2.0,
            toward_material: true,
            datum: Datum::Sharp,
            length: 50.0,
            ends: ZoneEnds { near: (0.0, 50.0), far: (0.0, 50.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::Outline, Relief::Obround { width: 8.0, depth: 2.0 }),
            k_factor: None,
            keeps_overhang: [[false, keeps], [false; 2]],
        };
        let sheet = Sheet {
            thickness: 2.0,
            k_factor: 0.44,
            panels: vec![plate, flange],
            joints: vec![Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(b),
            }],
            ..Sheet::default()
        };
        let dev = develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap();
        assert_eq!(dev.narrow, [(0, 0, 1)], "keeps: {keeps}");
        assert!(dev.overhangs.is_empty() && dev.trimmed_corners.is_empty(), "keeps: {keeps}");
        let trims: Vec<_> = dev.trims.iter().filter(|t| t.panel == 0).collect();
        let [band] = trims.as_slice() else { panic!("keeps: {keeps}: the band alone, no slot: {trims:?}") };
        let reaches = bounds(&band.region).max.x;
        assert!(if keeps { (reaches - 50.0).abs() < 1e-9 } else { reaches > 58.0 }, "keeps: {keeps}: the band runs to {reaches}");
    }
}

/// #37295: a cut-out beside the bend's end leaves a strip of the panel under the bend's band, made
/// before the bend. The strip has an end of its own there, so it stays, with the bend's relief slot
/// beside it, where a corner that widens towards the bend is trimmed.
#[test]
fn a_strip_beside_a_cut_out_stays_past_a_bends_end() {
    let build_of = |region: Region2| {
        let panel_a = Panel { name: "plate".into(), surface: Surface::Plane, region };
        let panel_b = Panel { name: "flange".into(), surface: Surface::Plane, region: rect(0.0, -12.0, 100.0, 0.0) };
        let b = Bend {
            angle: FRAC_PI_2,
            radius: 1.0,
            toward_material: true,
            datum: Datum::Sharp,
            length: 100.0,
            ends: ZoneEnds { near: (0.0, 100.0), far: (0.0, 100.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::Outline, Relief::Slot { width: 2.0, depth: 1.0 }),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let sheet = Sheet {
            thickness: 2.0,
            k_factor: 0.44,
            panels: vec![panel_a, panel_b],
            joints: vec![Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(b),
            }],
            ..Sheet::default()
        };
        develop(&sheet, &[(0, Rigid2::IDENTITY)]).unwrap()
    };
    let build = |outline: &[Vec2]| build_of(Region2 { outer: Loop2::polygon(outline).ccw(), holes: Vec::new() });
    // The band is 3 mm deep (radius and thickness): strips 1 mm deep, square, cut slanting at
    // their tip, and running out to a point.
    let past = |strip: &[(f64, f64)]| {
        let mut outline = vec![Vec2::new(0.0, 0.0)];
        outline.extend(strip.iter().map(|&(x, y)| Vec2::new(x, y)));
        outline.extend([Vec2::new(100.0, 40.0), Vec2::new(0.0, 40.0)]);
        outline
    };
    for (what, strip) in [
        ("square", &[(150.0, 0.0), (150.0, 1.0), (100.0, 1.0)][..]),
        ("slanting", &[(150.0, 0.0), (148.0, 1.0), (100.0, 1.0)][..]),
        ("pointed", &[(150.0, 0.0), (100.0, 1.0)][..]),
        ("split", &[(150.0, 0.0), (150.0, 0.5), (150.0, 1.0), (125.0, 1.0), (100.0, 1.0)][..]),
        ("past the tangent line", &[(150.0, 0.0), (150.0, 3.5), (100.0, 3.5)][..]),
        ("cut out from inside the relief's width on", &[(150.0, 0.0), (150.0, 1.0), (100.5, 1.0), (100.5, 40.0)][..]),
        ("rising past the tangent line in the bend", &[(150.0, 0.0), (150.0, 1.0), (60.0, 5.0), (60.0, 20.0)][..]),
        ("with a peak past the band", &[(150.0, 0.0), (150.0, 1.0), (104.0, 6.0), (103.0, 2.0), (98.0, 1.0), (98.0, 20.0)][..]),
        ("cut into the bend", &[(150.0, 0.0), (150.0, 1.0), (90.0, 1.0), (90.0, 20.0)][..]),
    ] {
        let dev = build(&past(strip));
        assert!(dev.overhangs.is_empty() && dev.trimmed_corners.is_empty(), "{what}: {:?}", dev.overhangs);
        assert_eq!(dev.trims.iter().filter(|t| t.panel == 0).count(), 2, "{what}: the band to the bend's end, and the slot");
        let reaches = dev.trims.iter().filter(|t| t.panel == 0).flat_map(|t| &t.region.outer.segs).map(|s| s.start().x).fold(0.0, f64::max);
        assert!((reaches - 102.0).abs() < 1e-9, "{what}: nothing is taken past the 2 mm slot: {reaches}");
    }
    // A corner that starts at the bend's end on its tangent line (y = 3) and widens towards the bend,
    // the panel stepping back past it: no strip, but cut away whole (#34871).
    let corner = build(&past(&[(105.0, 0.0), (100.0, 3.0), (102.0, 3.0), (102.0, 40.0)]));
    assert_eq!(corner.overhangs, [(0, 0, 1)]);
    assert!(corner.trimmed_corners.is_empty(), "nothing to say of a corner closed at the bend's end");
    let reaches = corner.trims.iter().filter(|t| t.panel == 0).flat_map(|t| &t.region.outer.segs).map(|s| s.start().x).fold(0.0, f64::max);
    assert!(reaches > 105.0, "the corner goes with the band: {reaches}");

    // A corner whose side runs on into the panel is cut away however its outline is drawn: sharp, with
    // a point more on its side, chamfered, rounded by 0.5 mm, and with its side crossing the bend's
    // end inside the band, with a point more too.
    let corner = |side: &[Seg2]| {
        let (first, last) = (side.first().unwrap().start(), side.last().unwrap().end());
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let mut segs = vec![line(Vec2::ZERO, first)];
        segs.extend(side);
        segs.extend([line(last, Vec2::new(0.0, 40.0)), line(Vec2::new(0.0, 40.0), Vec2::ZERO)]);
        build_of(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
    };
    let lines = |pts: &[(f64, f64)]| -> Vec<Seg2> {
        pts.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0].0, w[0].1), b: Vec2::new(w[1].0, w[1].1) }).collect()
    };
    // A side at 45 degrees from (105, 0) to (65, 40): a 0.5 mm round there touches it and the front
    // 0.5 (1 + sqrt 2) from the corner.
    let back = 0.5 * (1.0 + SQRT_2);
    let on_the_side = Vec2::new(105.0 - back * FRAC_1_SQRT_2, back * FRAC_1_SQRT_2);
    let round = [
        Seg2::Arc { center: Vec2::new(105.0 - back, 0.5), radius: 0.5, start: -FRAC_PI_2, sweep: 0.75 * PI },
        Seg2::Line { a: on_the_side, b: Vec2::new(65.0, 40.0) },
    ];
    for (what, side) in [
        ("sharp", lines(&[(105.0, 0.0), (65.0, 40.0)])),
        ("split", lines(&[(105.0, 0.0), (104.0, 1.0), (65.0, 40.0)])),
        ("chamfered", lines(&[(104.0, 0.0), (104.3, 0.7), (65.0, 40.0)])),
        ("rounded", round.to_vec()),
        ("chamfered, over the bend's end in the band", lines(&[(102.6, 0.0), (102.9, 0.7), (63.6, 40.0)])),
    ] {
        let dev = corner(&side);
        assert_eq!((dev.overhangs, dev.trimmed_corners), (vec![(0, 0, 1)], vec![(0, 0, 100.0)]), "{what}");
    }
    for (what, side) in
        [("crossing", &[(103.0, 0.0), (63.0, 40.0)][..]), ("crossing, split", &[(103.0, 0.0), (101.0, 2.0), (99.0, 4.0), (63.0, 40.0)][..])]
    {
        assert_eq!(corner(&lines(side)).overhangs, [(0, 0, 1)], "{what}");
    }

    // So is one whose side bows into the panel: a concave arc of 70 mm from (104, 0) at 45 degrees up
    // to 65 degrees, whole and as six lines, the same behind a 0.4 mm chamfer, a shallow one of
    // 420 mm from (112, 0) at 14 to 20 degrees with the panel's side square up from its end, and a side
    // with a 10 degree kink. Each turns in by less than 6 degrees in the 3 mm under the bend, or by 10.
    let deg = PI / 180.0;
    let bow = |x: f64, r: f64, from: f64, to: f64| {
        // Its center lies square off the side, away from the panel; the side runs up to the left.
        let center = Vec2::new(x + r * (from * deg).det_sin(), r * (from * deg).det_cos());
        let at = move |a: f64| center - Vec2::new((a * deg).det_sin(), (a * deg).det_cos()) * r;
        (Seg2::Arc { center, radius: r, start: -(90.0 + from) * deg, sweep: (from - to) * deg }, at)
    };
    let (arc, at) = bow(104.0, 70.0, 45.0, 65.0);
    let as_lines: Vec<(f64, f64)> = (0..=6).map(|i| at(45.0 + f64::from(i) * 20.0 / 6.0)).map(|p| (p.x, p.y)).collect();
    let (shallow, shallow_at) = bow(112.0, 420.0, 14.0, 20.0);
    let end = shallow_at(20.0);
    let mut chamfered = vec![(103.5, 0.0), (103.6, 0.4)];
    chamfered.extend(&as_lines[1..]);
    for (what, side) in [
        ("concave", vec![arc]),
        ("concave, as lines", lines(&as_lines)),
        ("concave, its tip cut off", lines(&chamfered)),
        ("shallow", vec![shallow, Seg2::Line { a: end, b: Vec2::new(end.x, 40.0) }]),
        ("kinked", lines(&[(103.0, 0.0), (101.0, 2.0), (81.0, 2.0 + 20.0 * (55.0 * deg).det_tan())])),
    ] {
        let dev = corner(&side);
        assert_eq!((dev.overhangs, dev.trimmed_corners), (vec![(0, 0, 1)], vec![(0, 0, 100.0)]), "{what}");
    }
    // A cut-out's inner corner rounded by 1 mm and by 5 mm still leaves a strip, 1 mm deep. So does
    // one just under the tangent line (y = 3), rounded by about the bend's size (#38093): one of 4.5 mm
    // is at y = 7.4 - sqrt(4.5^2 - 2.5^2) = 3.66 where it crosses the relief's far side (x = 102), inside
    // the relief, which reaches y = 4, and has turned by only 12 degrees at the tangent line.
    for (deep, r) in [(1.0, 1.0), (1.0, 5.0), (2.9, 1.8), (2.9, 3.0), (2.9, 3.5), (2.9, 4.5), (2.9, 6.0), (2.9, 12.0)] {
        let dev = corner(&[
            Seg2::Line { a: Vec2::new(150.0, 0.0), b: Vec2::new(150.0, deep) },
            Seg2::Line { a: Vec2::new(150.0, deep), b: Vec2::new(100.0 + r, deep) },
            Seg2::Arc { center: Vec2::new(100.0 + r, deep + r), radius: r, start: -FRAC_PI_2, sweep: -FRAC_PI_2 },
            Seg2::Line { a: Vec2::new(100.0, deep + r), b: Vec2::new(100.0, 40.0) },
        ]);
        assert!(dev.overhangs.is_empty() && dev.trimmed_corners.is_empty(), "{deep} deep, rounded by {r}: {:?}", dev.overhangs);
        assert_eq!(dev.trims.iter().filter(|t| t.panel == 0).count(), 2, "{deep} deep, rounded by {r}: the band, and the slot");
    }
    // And one whose side leans on by 30 degrees from the end of a 3 mm round (60 degrees of it).
    let (center, turned) = (Vec2::new(103.5, 5.9), PI / 3.0);
    let end = center - Vec2::new(3.0 * turned.det_sin(), 3.0 * turned.det_cos());
    let dev = corner(&[
        Seg2::Line { a: Vec2::new(150.0, 0.0), b: Vec2::new(150.0, 2.9) },
        Seg2::Line { a: Vec2::new(150.0, 2.9), b: Vec2::new(103.5, 2.9) },
        Seg2::Arc { center, radius: 3.0, start: -FRAC_PI_2, sweep: -turned },
        Seg2::Line { a: end, b: end + Vec2::new(-20.0 * turned.det_cos(), 20.0 * turned.det_sin()) },
    ]);
    assert!(dev.overhangs.is_empty() && dev.trimmed_corners.is_empty(), "a leaning side: {:?}", dev.overhangs);
    // So does one rounded by 3 mm and drawn as four lines from the strip's top on, each turning 11 or
    // 22 degrees, cut 4 mm into the bend.
    let mut drawn = vec![(150.0, 0.0), (150.0, 1.0)];
    drawn.extend((0..=4).map(|i| f64::from(i) * PI / 8.0).map(|a| (99.0 - 3.0 * a.det_sin(), 4.0 - 3.0 * a.det_cos())));
    drawn.push((96.0, 40.0));
    let dev = corner(&lines(&drawn));
    assert!(dev.overhangs.is_empty() && dev.trimmed_corners.is_empty(), "rounded, as lines: {:?}", dev.overhangs);
}
