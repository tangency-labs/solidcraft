//! A skin through sections on parallel planes stays between its first and last planes.
//!
//! The skin takes upstream's chord-length parameters across the sections. Only where that
//! skin's control points leave the slab between the first and last planes does it take the
//! planes' distances from the first instead (`SectionPlanes` in
//! `primitive_creation::p3::construct`): every section's height above the first plane is then
//! one linear function of the parameter, which the interpolating skin reproduces exactly, so
//! every control point of the side faces lies between the two end planes and, by the convex
//! hull, so does the skin. Checked on the control points, never on samples. A skin whose
//! chord-length control points stay in the slab is built as before, bit for bit.
//!
//! The carved top's sections take wide steps sideways for small steps up near the first
//! section (0.6 high, up to 16 in), larger ones after. Chord-length parameters come from the
//! whole motion of the control points, so the first step's parameter is far larger than its
//! share of the height; the cubic interpolant of the height overshoots: control points fall
//! 0.24 below the first plane, the skin dips behind it and crosses its own start cap, and its
//! union with a slab whose top is that cap's plane comes out with a negative volume.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::boolean::api_brep::boolean_union;
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::extent1d::Extent1d;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use solidcore::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
use solidcore::nurbs::crv_fit::p1::ParamMethod;
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::{brep_bounding_box, brep_material_census};
use solidcore::surface::surface::SurfaceKind;
use solidcore::sweep::api_surfaces::create_skin_primitive;
use solidcore::topology::brep::p1::shells;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::Brep;
use solidcore::Kernel;

/// (height, half-length, half-width, shift along x) of each section, as a carved top's.
const SECTIONS: [(f64, f64, f64, f64); 6] = [
    (0.0, 200.0, 150.0, 0.0),
    (0.6, 184.0, 132.0, 6.0),
    (3.2, 160.0, 105.0, 23.0),
    (6.4, 120.0, 68.0, 43.0),
    (8.8, 90.0, 45.0, 58.0),
    (10.0, 66.0, 30.0, 68.0),
];

/// A closed cubic through 16 points of an ellipse bulging toward -x (the waist of a
/// body), at height `z`.
fn section(z: f64, a: f64, b: f64, dx: f64) -> Curve {
    let mut pts: Vec<Point3> = (0..16)
        .map(|j| {
            let t = 2.0 * std::f64::consts::PI * f64::from(j) / 16.0;
            let r = 1.0 + 0.12 * det::cos(2.0 * t);
            Point3::new(dx + a * r * det::cos(t), b * r * det::sin(t), z)
        })
        .collect();
    pts.extend(pts.first().copied());
    Curve::from(
        BSplineCurve::interpolate_points(&pts, None, 3, None, None, true, ParamMethod::ChordLength)
            .unwrap(),
    )
}

fn carved_top(k: &mut Kernel) -> Brep {
    let cs: Vec<Curve> = SECTIONS
        .iter()
        .map(|&(z, a, b, dx)| section(z, a, b, dx))
        .collect();
    let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
    create_skin_primitive(k, &vec![1; cs.len()], &refs, 3, true)
        .unwrap()
        .brep
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-9, &attrs).unwrap()
}

#[test]
fn a_skin_through_parallel_sections_stays_between_its_end_planes() {
    let mut k = Kernel::default();
    let b = carved_top(&mut k);
    let top = SECTIONS[5].0;
    // the heights' rounding: a few ulps of the largest coordinate
    let slack = 64.0 * f64::EPSILON * 300.0;
    let mut sides = 0;
    for &f in b.face_list() {
        let Some(s) = b.face(f).unwrap().surface.clone() else {
            continue;
        };
        let SurfaceKind::BSpline(bs) = s.kind() else {
            continue;
        };
        sides += 1;
        // cubic across the six sections, and polynomial: its hull is its control points'
        assert!(bs.degree(SurfParamType::U).max(bs.degree(SurfParamType::V)) >= 3);
        assert!(!bs.is_rational(), "{f:?}");
        let (_, _, cps) = bs.control_points().unwrap();
        for p in cps {
            let p = p.to_euclid();
            assert!(
                p.z >= -slack && p.z <= top + slack,
                "{f:?}: a control point at height {} leaves the slab [0, {top}]",
                p.z
            );
        }
    }
    assert!(sides > 0, "no B-spline side face");
}

#[test]
fn a_skin_through_parallel_sections_joins_a_slab_under_its_first_section() {
    // The slab's top face is the skin's start cap's plane; they share only that face, so
    // the union's volume is the sum of theirs.
    let mut k = Kernel::default();
    let mut skin = carved_top(&mut k);
    let v_skin = volume(&k, &mut skin);
    let slab = create_box(&mut k, Point3::new(-260.0, -200.0, -5.0), 520.0, 400.0, 5.0).unwrap();
    let mut u = boolean_union(&mut k, slab, skin).unwrap();
    let v = volume(&k, &mut u);
    let want = 520.0 * 400.0 * 5.0 + v_skin;
    assert!(
        (v - want).abs() <= 1e-7 * want,
        "union volume {v} against slab + skin {want}"
    );
}

/// A closed cubic through 16 points of the circle of radius `r` about the z axis at height
/// `z`.
fn circle(z: f64, r: f64) -> Curve {
    let mut pts: Vec<Point3> = (0..16)
        .map(|j| {
            let t = 2.0 * std::f64::consts::PI * f64::from(j) / 16.0;
            Point3::new(r * det::cos(t), r * det::sin(t), z)
        })
        .collect();
    pts.extend(pts.first().copied());
    Curve::from(
        BSplineCurve::interpolate_points(&pts, None, 3, None, None, true, ParamMethod::ChordLength)
            .unwrap(),
    )
}

/// The capped skin through circles given as (height, radius), and its volume.
fn round_loft(sections: &[(f64, f64)]) -> f64 {
    let mut k = Kernel::default();
    let cs: Vec<Curve> = sections.iter().map(|&(z, r)| circle(z, r)).collect();
    let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
    let mut b = create_skin_primitive(&mut k, &vec![1; cs.len()], &refs, 3, true)
        .unwrap()
        .brep;
    volume(&k, &mut b)
}

/// The volumes of the chord-length skins below, measured with the skin as it was before
/// plane distances (solidcore at origin/main of 2026-11-11).
const WAIST_VOLUME: f64 = 16791.357595192487;
const BULGE_VOLUME: f64 = 272283.3927004977;

/// Lofts whose chord-length skins stay between their end planes keep their shape: a waist
/// (r 20, 10, 20 at z 0, 5, 40) that plane distances would pinch through its axis, and four
/// unevenly spaced sections that plane distances would grow by 29%. Their volumes are the
/// chord-length skins', as built before plane distances existed.
#[test]
fn lofts_that_stay_between_their_end_planes_keep_their_chord_length_shape() {
    let waist = round_loft(&[(0.0, 20.0), (5.0, 10.0), (40.0, 20.0)]);
    assert!(
        (waist - WAIST_VOLUME).abs() <= 1e-9 * WAIST_VOLUME,
        "waist {waist}"
    );
    let bulge = round_loft(&[(0.0, 30.0), (10.0, 50.0), (60.0, 15.0), (80.0, 25.0)]);
    assert!(
        (bulge - BULGE_VOLUME).abs() <= 1e-9 * BULGE_VOLUME,
        "bulge {bulge}"
    );
}

/// A large radius change over the first millimetre must not send the wall below its cap.
/// The dimensions are the four circular sections from SolidCraft #27243.
#[test]
fn a_circular_loft_that_widens_at_its_base_stays_above_its_first_section() {
    // At plane-distance parameters the cubic radius is 30 + 5/4 (z-1)(z-2)(z-4).
    // Integrating pi times its square from 0 to 4 gives 67840 pi / 21 mm^3.
    check_circular_slab(
        &[(0.0, 20.0), (1.0, 30.0), (2.0, 30.0), (4.0, 30.0)],
        3,
        67840.0 * std::f64::consts::PI / 21.0,
    );
}

/// With three of the issue's sections the quadratic still needs a slab check near the first cap.
#[test]
fn a_three_circle_loft_stays_above_its_first_section() {
    // The radius is 20 + 29z/2 - 9z^2/2. Its squared integral over [0, 2] is 24724/15.
    check_circular_slab(
        &[(0.0, 20.0), (1.0, 30.0), (2.0, 31.0)],
        2,
        24724.0 * std::f64::consts::PI / 15.0,
    );
}

/// The sides of a five-cornered outline at height `z`, its corner in the notch `lift` higher.
fn notched(z: f64, lift: f64) -> Vec<Curve> {
    let corners = [
        Point3::new(0.0, 0.0, z),
        Point3::new(200.0, 0.0, z),
        Point3::new(200.0, 100.0, z),
        Point3::new(190.0, 90.0, z + lift),
        Point3::new(0.0, 100.0, z),
    ];
    let ends = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(ends)
        .map(|(&p, &q)| Curve::from(BSplineCurve::create_line_segment(3, p, q).unwrap()))
        .collect()
}

/// A section between the ends may be off its plane by about the tolerance (SolidCraft #41951).
///
/// The middle section's notch corner is 0.018 above its other four. About the plane through
/// those four, half the section's thickness is 0.009, inside the 0.01 a section may be off a
/// plane, so the skin called it flat. The face builder measures from the mean plane of the
/// corners and the sides' middles, 0.018 (1 + 1/2 + 1/2) / 10 = 0.0036 up at the middle of
/// them and leaning a little towards the notch: the corner is 0.0114 from it, so no face was
/// made and the skin was refused.
///
/// Lifting a corner along z leaves every wall in its upright plane, so the solid is the
/// straight prism whatever the skin does with z between the ends: by the shoelace formula the
/// outline's area is (200*100 + (200*90 - 190*100) + 190*100) / 2 = 19000, times the height
/// 100.
#[test]
fn a_middle_section_a_hair_off_its_plane_is_skinned() {
    let mut k = Kernel::default();
    let skin = |k: &mut Kernel, lifts: [f64; 3]| {
        let cs: Vec<Curve> = [0.0, 50.0, 100.0]
            .into_iter()
            .zip(lifts)
            .flat_map(|(z, lift)| notched(z, lift))
            .collect();
        let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
        create_skin_primitive(k, &[5, 5, 5], &refs, 3, true)
    };
    for lift in [0.0, 0.018, 0.05] {
        let mut b = skin(&mut k, [0.0, lift, 0.0]).unwrap().brep;
        let v = volume(&k, &mut b);
        assert!((v - 1_900_000.0).abs() <= 1e-3, "lift {lift}: volume {v}");
    }
    // An end that gets a flat cap has to be flat.
    assert!(skin(&mut k, [0.0, 0.0, 0.018]).is_err());
}

/// (x of the plane, half-width along y, half-height along z) of the six sections of
/// SolidCraft #15863: elliptic loops whose centres are at z = 20 but the first's.
const OFF_CENTRE: [(f64, f64, f64); 6] = [
    (-30.0, 2.5, 1.25),
    (-29.5, 7.0, 3.5),
    (-27.8, 12.0, 6.0),
    (-24.5, 16.0, 8.0),
    (-15.0, 19.0, 10.0),
    (0.0, 20.0, 12.0),
];

/// (x of the plane, half-width along y, half-height along z, z of the centre) of an elliptic
/// section.
type Loop = (f64, f64, f64, f64);

/// The sections of SolidCraft #15863, the first centred on z = `first_centre`, the others on
/// z = 20.
fn issue_loops(first_centre: f64) -> Vec<Loop> {
    OFF_CENTRE
        .iter()
        .enumerate()
        .map(|(i, &(x, a, b))| (x, a, b, if i == 0 { first_centre } else { 20.0 }))
        .collect()
}

/// The sections of SolidCraft #15863 as [`loop_sections`] makes them.
fn off_centre_sections(first_centre: f64) -> Vec<BSplineCurve> {
    loop_sections(&issue_loops(first_centre))
}

/// Each loop a closed cubic through 12 points of its ellipse in its plane x = const.
fn loop_sections(loops: &[Loop]) -> Vec<BSplineCurve> {
    loops
        .iter()
        .map(|&(x, a, b, c)| {
            let mut pts: Vec<Point3> = (0..12)
                .map(|j| {
                    let t = std::f64::consts::PI * f64::from(j) / 6.0;
                    Point3::new(x, a * det::sin(t), c - b * det::cos(t))
                })
                .collect();
            pts.extend(pts.first().copied());
            BSplineCurve::interpolate_points(
                &pts,
                None,
                3,
                None,
                None,
                true,
                ParamMethod::ChordLength,
            )
            .unwrap()
        })
        .collect()
}

/// The capped cubic skin through `sections`.
fn off_centre_loft(k: &mut Kernel, sections: &[BSplineCurve]) -> Brep {
    let curves: Vec<Curve> = sections.iter().cloned().map(Curve::from).collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_skin_primitive(k, &vec![1; curves.len()], &refs, 3, true)
        .unwrap()
        .brep
}

/// The B-spline side faces' surfaces of `b`.
fn side_surfaces(b: &Brep) -> Vec<solidcore::surface::surface::Surface> {
    b.face_list()
        .iter()
        .filter_map(|&f| b.face(f).unwrap().surface.clone())
        .filter(|s| matches!(s.kind(), SurfaceKind::BSpline(_)))
        .collect()
}

/// (z of the first section's centre, the loft's volume) for the small end section moved off
/// centre, measured with the first end leaving toward the second section: regression values of
/// this skin, held to 1e-9. [`trapezoid_volume`] brackets them independently. The same loft
/// centred (z = 20) is 15994.549541622666 mm³, and 16024.320305173522 mm³ with the first
/// section centred on z = 17. (Centred on z = 15, these sections' chord-ends net still goes
/// about 1 µm behind the first plane, so that offset is not listed: the chord end condition
/// does not bound the interior rows, see the PR's follow-up. The engine's loft of the same
/// loops, drawn as sketch splines, builds clean at 15.)
const OFF_CENTRE_VOLUMES: [(f64, f64); 1] = [(16.0, 16087.51230325524)];

/// The trapezoid rule over the loops' ellipse areas, π a b, between their planes: an estimate
/// of the loft's volume that does not come from the skin. The skin's sections are cubics
/// through 12 points of each ellipse and its area between the planes is not linear, so the
/// skin's volume is held within 2 % of it (the centred loft is 1.2 % below it).
fn trapezoid_volume(loops: &[Loop]) -> f64 {
    loops
        .windows(2)
        .map(|w| {
            let ((x0, a0, b0, _), (x1, a1, b1, _)) = (w[0], w[1]);
            std::f64::consts::PI * (a0 * b0 + a1 * b1) / 2.0 * (x1 - x0).abs()
        })
        .sum()
}

/// A small end section half a millimetre before the next and 4 mm off its centre line
/// (SolidCraft #15863). Its chord-length skin dips behind the first plane, and the check
/// refused the loft (an edge 7.6 µm off its faces); its plane-distance skin swings many
/// millimetres past every section. With its first end leaving toward the second section, on
/// sections made compatible on the union of their knots (at the kernel's knot resolution: the
/// 2:1 ellipses' knots that differ by rounding are one knot), the skin stays between the end
/// planes: no interior control point is behind either, so the skin ends on its first and last
/// sections' planes. It passes through every section and the check accepts it.
#[test]
fn a_small_end_section_off_centre_keeps_the_skin_between_its_end_planes() {
    for (first_centre, want) in OFF_CENTRE_VOLUMES {
        let what = format!("centre {first_centre}");
        let v = issue_loft_stays_between_its_end_planes(&what, &issue_loops(first_centre));
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "{what}: volume {v}, not {want}"
        );
    }
}

/// The same lofts with their sections in the other order: the small section is the last, so
/// its end is the one that leaves toward its neighbour, and the last plane is below the first
/// along the first's normal. The chord-length parameters and the natural cubic interpolant are
/// symmetric under reversal, so the wall is the same surface and its volume the same as in
/// that order.
#[test]
fn a_small_last_section_off_centre_keeps_the_skin_between_its_end_planes() {
    for (first_centre, want) in OFF_CENTRE_VOLUMES {
        let what = format!("reversed, centre {first_centre}");
        let mut loops = issue_loops(first_centre);
        loops.reverse();
        let v = issue_loft_stays_between_its_end_planes(&what, &loops);
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "{what}: volume {v}, not {want} as in the other order"
        );
    }
}

/// The volume of [`small_sections_off_centre_at_both_ends_keep_the_skin_between_its_end_planes`]'s
/// loft, a regression value of this skin.
const BOTH_ENDS_VOLUME: f64 = 33252.32285218703;

/// Small off-centre sections at both ends: the issue's sections (the first centred on z = 16)
/// and their mirror image through x = 0, the large section shared. Both ends' chord-length
/// skins dip behind their planes, so both leave toward their neighbours. The list read
/// backwards is the loft's mirror image, so it builds the same volume. (The area of this loft
/// is not near linear between the sections around its widest one: it is 2.7 % above the
/// trapezoid estimate, which is not held here.)
#[test]
fn small_sections_off_centre_at_both_ends_keep_the_skin_between_its_end_planes() {
    let half = issue_loops(16.0);
    let mut loops = half.clone();
    loops.extend(half.iter().rev().skip(1).map(|&(x, a, b, c)| (-x, a, b, c)));
    let v = loft_stays_between_its_end_planes("both ends", &loops);
    assert!(
        (v - BOTH_ENDS_VOLUME).abs() <= 1e-9 * BOTH_ENDS_VOLUME,
        "both ends: volume {v}, not {BOTH_ENDS_VOLUME}"
    );
    loops.reverse();
    let mirrored = loft_stays_between_its_end_planes("both ends, read backwards", &loops);
    assert!(
        (mirrored - v).abs() <= 1e-9 * v,
        "both ends: volume {mirrored} read backwards, {v} forwards"
    );
}

/// The volume of [`a_small_end_section_off_centre_on_nearly_equal_knots_is_one_wall`]'s loft,
/// a regression value of this skin.
const NEARLY_EQUAL_KNOTS_VOLUME: f64 = 16087.520008508365;

/// The issue's sections (the first centred on z = 16) with the second ellipse's height changed
/// by a millionth. The second, third and fourth are 2:1 ellipses, so their chord-length knots
/// agree to rounding; with the change, the second's differ from the others' by 1.9e-8, just
/// over the kernel's knot resolution, and the union of all the sections' knots keeps those very
/// short spans. The skin is still one wall between its end planes.
#[test]
fn a_small_end_section_off_centre_on_nearly_equal_knots_is_one_wall() {
    let mut loops = issue_loops(16.0);
    loops[1].2 *= 1.0 + 1e-6;
    let gap = knot_gap(&loops);
    assert!(
        (solidcore::math::EFF_ZERO_PARAM..1e-7).contains(&gap),
        "the second and third sections' knots differ by {gap}"
    );
    let v = issue_loft_stays_between_its_end_planes("nearly equal knots", &loops);
    assert!(
        (v - NEARLY_EQUAL_KNOTS_VOLUME).abs() <= 1e-9 * NEARLY_EQUAL_KNOTS_VOLUME,
        "nearly equal knots: volume {v}, not {NEARLY_EQUAL_KNOTS_VOLUME}"
    );
}

/// The issue's sections (the first centred on z = 16) with the second ellipse's height changed
/// by a billionth: its knots then differ from the third section's by less than the kernel's
/// knot resolution, `EFF_ZERO_PARAM` (1.2e-8), closer than any B-spline surface the kernel
/// holds may keep two distinct knots (its knot fix-up spreads them apart without moving the
/// control points). The union of the sections' knots merges such knots before the skin is
/// built, so the skin's knots are the ones it was made on, and the wall is still one wall
/// between its end planes through every section.
#[test]
fn a_small_end_section_off_centre_on_knots_closer_than_the_knot_resolution_is_one_wall() {
    let mut loops = issue_loops(16.0);
    loops[1].2 *= 1.0 + 1e-9;
    let gap = knot_gap(&loops);
    assert!(
        gap > 0.0 && gap < solidcore::math::EFF_ZERO_PARAM,
        "the second and third sections' knots differ by {gap}"
    );
    let v = issue_loft_stays_between_its_end_planes("knots closer than the resolution", &loops);
    assert!(
        (v - CLOSE_KNOTS_VOLUME).abs() <= 1e-9 * CLOSE_KNOTS_VOLUME,
        "knots closer than the resolution: volume {v}, not {CLOSE_KNOTS_VOLUME}"
    );
}

/// The volume of [`a_small_end_section_off_centre_on_knots_closer_than_the_knot_resolution_is_one_wall`]'s
/// loft, a regression value of this skin.
const CLOSE_KNOTS_VOLUME: f64 = 16087.512302871306;

/// The most the second and third sections' knots of `loops` differ by, knot for knot.
fn knot_gap(loops: &[Loop]) -> f64 {
    let sections = loop_sections(loops);
    let (second, _) = sections[1].knots(None).unwrap();
    let (third, _) = sections[2].knots(None).unwrap();
    assert_eq!(second.len(), third.len());
    second
        .iter()
        .zip(&third)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f64, f64::max)
}

/// The checks shared by the lofts above, `what` naming the case: one wall and two caps, every
/// control point of the wall between the end planes, the bounding box ending on them to 1e-9,
/// every section on the wall to 1e-9 and the check clean. Returns the volume.
fn loft_stays_between_its_end_planes(what: &str, loops: &[Loop]) -> f64 {
    let mut k = Kernel::default();
    let sections = loop_sections(loops);
    let mut b = off_centre_loft(&mut k, &sections);
    let (first_x, last_x) = (loops[0].0, loops[loops.len() - 1].0);
    let (low, high) = (first_x.min(last_x), first_x.max(last_x));
    assert_eq!(b.face_list().len(), 3, "{what}: one wall and two caps");
    // the sections' coordinates' rounding: a few ulps of the largest
    let slack = 64.0 * f64::EPSILON * 32.0;
    let sides = side_surfaces(&b);
    assert_eq!(sides.len(), 1);
    let wall = &sides[0];
    let SurfaceKind::BSpline(bs) = wall.kind() else {
        unreachable!()
    };
    let (_, _, cps) = bs.control_points().unwrap();
    for p in cps {
        let p = p.to_euclid();
        assert!(
            p.x >= low - slack && p.x <= high + slack,
            "{what}: a control point at x = {} leaves the slab [{low}, {high}]",
            p.x
        );
    }
    let bounds = brep_bounding_box(&k, &b, true).unwrap();
    assert!(
        (bounds.min().x - low).abs() <= 1e-9 && (bounds.max().x - high).abs() <= 1e-9,
        "{what}: x from {} to {}",
        bounds.min().x,
        bounds.max().x
    );
    // Every section is a U isoparameter of the wall: its control points share one x, so the
    // wall's x depends on U alone (checked at two V where each section is found); at the U
    // where it is the section's plane, each point of the section is a point of the wall's
    // isoparameter, near the same fraction of its domain (the wall runs along it at its own
    // speed): the nearest within a 48th of the domain is found by ternary search on the squared
    // distance, which is unimodal there.
    let domain = wall.natural_uv_domain_with_nurb(&k).unwrap();
    let (u0, u1) = (domain.min().x, domain.max().x);
    let (v0, v1) = (domain.min().y, domain.max().y);
    let x_at = |u: f64, v: f64| {
        wall.evaluate_point(&k, solidcore::math::Point2::new(u, v))
            .unwrap()
            .x
    };
    let rising = x_at(u1, v0) > x_at(u0, v0);
    let last = sections.len() - 1;
    for (i, (section, &(x, _, _, _))) in sections.iter().zip(loops).enumerate() {
        // the end sections are the wall's ends, the others found by bisection on x along U
        let u = match i {
            0 => u0,
            i if i == last => u1,
            _ => {
                let (mut lo, mut hi) = (u0, u1);
                for _ in 0..200 {
                    let mid = lo.midpoint(hi);
                    if (x_at(mid, v0) < x) == rising {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                lo.midpoint(hi)
            }
        };
        for v in [v0, v0.midpoint(v1)] {
            let off = (x_at(u, v) - x).abs();
            assert!(
                off <= 1e-9,
                "{what}: section {i} at x = {x}: the wall's isoparameter is {off} off its plane at v {v}"
            );
        }
        let range = section.natural_interval();
        for j in 0..=48 {
            let f = f64::from(j) / 48.0;
            let on_section = section
                .evaluate_point(range.min() + (range.max() - range.min()) * f)
                .unwrap();
            let gap = |v: f64| {
                let p = wall
                    .evaluate_point(&k, solidcore::math::Point2::new(u, v))
                    .unwrap();
                let d = p - on_section;
                d.dot(d)
            };
            let width = (v1 - v0) / 48.0;
            let seed = v0 + (v1 - v0) * f;
            let (mut a, mut b) = ((seed - width).max(v0), (seed + width).min(v1));
            for _ in 0..300 {
                let (l, r) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
                if gap(l) <= gap(r) {
                    b = r;
                } else {
                    a = l;
                }
            }
            let away = det::sqrt(gap(a.midpoint(b)));
            assert!(
                away <= 1e-9,
                "{what}: section at x = {x}, fraction {f}: the wall is {away} away"
            );
        }
    }
    b.refresh_cached_topology();
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{what}: check_brep: {lines:?}");
    volume(&k, &mut b)
}

/// [`loft_stays_between_its_end_planes`] for the issue's one-sided lofts, whose volume is also
/// held within 2 % of [`trapezoid_volume`].
fn issue_loft_stays_between_its_end_planes(what: &str, loops: &[Loop]) -> f64 {
    let v = loft_stays_between_its_end_planes(what, loops);
    let estimate = trapezoid_volume(loops);
    assert!(
        (v - estimate).abs() <= 0.02 * estimate,
        "{what}: volume {v}, the trapezoid estimate {estimate}"
    );
    v
}

/// The same loft with its small end section centred on the others, or 3 mm off centre: its
/// chord-length skin stays between its end planes and is built as before, bit for bit, the
/// chord-length skin of its sections, and the check accepts it.
#[test]
fn a_small_end_section_near_centre_keeps_its_chord_length_skin() {
    for (first_centre, want) in [(20.0, 15994.549541622666), (17.0, 16024.320305173522)] {
        chord_length_skin_is_kept(first_centre, want);
    }
}

/// The checks of [`a_small_end_section_near_centre_keeps_its_chord_length_skin`] for the first
/// section centred on z = `first_centre`, whose loft's volume is `want`.
fn chord_length_skin_is_kept(first_centre: f64, want: f64) {
    let mut k = Kernel::default();
    let sections = off_centre_sections(first_centre);
    let mut b = off_centre_loft(&mut k, &sections);
    b.refresh_cached_topology();
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(
        lines.is_empty(),
        "centre {first_centre}: check_brep: {lines:?}"
    );
    let v = volume(&k, &mut b);
    assert!(
        (v - want).abs() <= 1e-9 * want,
        "centre {first_centre}: volume {v}, not {want}"
    );
    let estimate = trapezoid_volume(&issue_loops(first_centre));
    assert!(
        (v - estimate).abs() <= 0.02 * estimate,
        "centre {first_centre}: volume {v}, the trapezoid estimate {estimate}"
    );
    let sides = side_surfaces(&b);
    assert_eq!(sides.len(), 1);
    let SurfaceKind::BSpline(built) = sides[0].kind() else {
        unreachable!()
    };
    let chord = BSplineSurface::create_skinned_surface(
        &k,
        &sections,
        SkinnedSurfaceOptions {
            degree: 3,
            deriv_surfs: Some([None, None]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        built.control_points().unwrap(),
        chord.control_points().unwrap(),
        "centre {first_centre}"
    );
}

fn check_circular_slab(sections: &[(f64, f64)], degree: usize, expected: f64) {
    let mut k = Kernel::default();
    let curves: Vec<_> = sections
        .iter()
        .map(|&(z, r)| {
            Curve::from(
                Ellipse::new_circle(
                    &k,
                    Point3::new(0.0, 0.0, z),
                    Vec3::X,
                    Vec3::Y,
                    Extent1d::from_min_max(0.0, 360.0),
                    r,
                    &EllipseOptions::default(),
                )
                .unwrap(),
            )
        })
        .collect();
    let refs: Vec<_> = curves.iter().map(Some).collect();
    let mut body = create_skin_primitive(&mut k, &vec![1; curves.len()], &refs, degree, true)
        .unwrap()
        .brep;
    let bounds = brep_bounding_box(&k, &body, true).unwrap();
    let measured = volume(&k, &mut body);
    let (top, _) = sections.last().copied().unwrap();
    // Rounding floor for parts tens of millimetres across (definitions-and-certificates.md §5).
    let height_rounding = 1e-10;
    assert!(
        bounds.min().z.abs() <= height_rounding && (bounds.max().z - top).abs() <= height_rounding,
        "z from {} to {}, volume {measured} mm^3",
        bounds.min().z,
        bounds.max().z,
    );
    // Half the last decimal place of the issue's reported 10,148.8 mm^3.
    assert!(
        (measured - expected).abs() < 0.05,
        "{measured} vs {expected}"
    );
    assert_eq!(body.face_list().len(), 3); // one wall and two caps
    assert_eq!(body.edge_list().len(), 3); // two rims and one seam
    assert_eq!(body.vertex_list().len(), 2); // one seam endpoint on each rim
    assert_eq!(brep_material_census(&body).unwrap(), (1, 0));
    // Both sides of the same closed boundary have a shell: material and infinite void.
    assert_eq!(shells(&mut k, &body, None).unwrap().len(), 2);
}
