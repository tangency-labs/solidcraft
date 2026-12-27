//! [`super::thicken_tapered`] (tangency-labs/solidcraft#34045): every value is the integral of the
//! thickness over the sheet, `∫ t dA`, worked out in each test's doc comment.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::thicken_tapered;
use crate::body::Body;
use crate::history::FaceOrigin;
use crate::measure::measure;
use crate::{KernelError, thicken};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn square_loop(lo: [f64; 2], hi: [f64; 2]) -> Loop2 {
    Loop2::polygon(&[Vec2::new(lo[0], lo[1]), Vec2::new(hi[0], lo[1]), Vec2::new(hi[0], hi[1]), Vec2::new(lo[0], hi[1])])
}

/// The square `lo…hi` in x and y on z = 0 (normal +Z), with holes `holes`.
fn square_sheet(lo: [f64; 2], hi: [f64; 2], holes: Vec<Loop2>) -> Body {
    crate::patch_region(&Plane::XY, &Region2 { outer: square_loop(lo, hi), holes }).unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

/// The faces of `b`'s history whose origins are exactly `origins`.
fn faces_from(b: &Body, origins: &[FaceOrigin]) -> usize {
    b.history().expect("a history").faces.iter().filter(|f| f.origins == origins).count()
}

/// The issue's example: the 20 × 20 sheet on XY, 1 at x = 0 rising to 3 at x = 20, so
/// t = 1 + x/10 and the wedge's volume is ∫₀²⁰∫₀²⁰ (1 + x/10) dx dy = 400 + 20·(400/2)/10 = 800
/// (as a constant 2 builds), 0 to 3 high (3 over x = 20). It has a constant slab's six faces:
/// its top is the sheet's offset (one face), its bottom the sheet itself, as a constant
/// Thicken's.
#[test]
fn the_issues_square_thickens_from_1_to_3() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0, false).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-9, "{}", m.volume);
    assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 3.0).abs() < 1e-9, "{:?}", m.bbox);
    assert_eq!((wedge.is_surface(), wedge.face_count()), (false, 6));
    let constant = thicken(&sheet, 2.0, false).unwrap();
    let skin = [FaceOrigin::Offset { operand: 0, face: 0 }];
    assert_eq!((faces_from(&wedge, &skin), faces_from(&constant, &skin)), (1, 1), "one top skin, the sheet's offset");
}

/// Half each way: the wedge runs from −t/2 to t/2, so the same 800 and z from −1.5 to 1.5. The
/// skin in front (along +Z) is the sheet's offset and the one behind it the sheet's face itself,
/// as a constant symmetric Thicken names them.
#[test]
fn a_symmetric_taper_puts_half_on_each_side() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0, true).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-9, "{}", m.volume);
    assert!((m.bbox.min.z + 1.5).abs() < 1e-9 && (m.bbox.max.z - 1.5).abs() < 1e-9, "{:?}", m.bbox);
    assert_eq!(faces_from(&wedge, &[FaceOrigin::Offset { operand: 0, face: 0 }]), 1);
    assert_eq!(faces_from(&wedge, &[FaceOrigin::Face { operand: 0, face: 0 }]), 1);
}

/// Against the normal: −1 to −3 is the issue's wedge below the sheet, 800, z from −3 to 0.
#[test]
fn a_negative_taper_grows_against_the_normal() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), -1.0, v(20.0, 0.0, 0.0), -3.0, false).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-9, "{}", m.volume);
    assert!((m.bbox.min.z + 3.0).abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{:?}", m.bbox);
}

/// The issue's sheet turned over (its normal −Z): a positive thickness grows along the normal, so
/// the wedge is below the sheet, 800, z from −3 to 0.
#[test]
fn a_taper_follows_the_normal_of_a_sheet_turned_over() {
    let sheet = crate::surfaces::reverse_faces(&square_sheet([0.0, 0.0], [20.0, 20.0], vec![]), &[]).unwrap();
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0, false).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-9, "{}", m.volume);
    assert!((m.bbox.min.z + 3.0).abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{:?}", m.bbox);
}

/// Half each way with negative thicknesses, −1 to −3, is the wedge of 1 to 3: 800, z from −1.5 to
/// 1.5.
#[test]
fn a_negative_symmetric_taper_puts_half_on_each_side() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), -1.0, v(20.0, 0.0, 0.0), -3.0, true).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-9, "{}", m.volume);
    assert!((m.bbox.min.z + 1.5).abs() < 1e-9 && (m.bbox.max.z - 1.5).abs() < 1e-9, "{:?}", m.bbox);
}

/// The points need not be on the sheet: 0 at x = −10 rising to 4 at x = 30 is the same
/// t = 0.1·(x + 10) = 1 + x/10 on the sheet, so the same 800 (it reaches 0 only off the sheet).
#[test]
fn a_taper_carries_on_at_its_rate_past_its_points() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let wedge = thicken_tapered(&sheet, v(-10.0, 3.0, 7.0), 0.0, v(30.0, 3.0, 7.0), 4.0, false).unwrap();
    assert!(rel(measure(&wedge).unwrap().volume, 800.0) < 1e-9);
}

/// A hole x, y 5…10 takes ∫₅¹⁰∫₅¹⁰ (1 + x/10) dx dy = 25 + 5·(100 − 25)/2/10 = 43.75 from the
/// issue's 800: 756.25.
#[test]
fn a_taper_over_a_sheet_with_a_hole() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![square_loop([5.0, 5.0], [10.0, 10.0])]);
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0, false).unwrap();
    assert!(rel(measure(&wedge).unwrap().volume, 756.25) < 1e-9);
}

/// A disc of radius 10 about the origin, 1 at x = −10 rising to 3 at x = 10: t = 2 + x/10, and
/// x integrates to 0 over the disc, so the volume is 2·π·10² = 200π. The rim's wall meets the
/// tilted skin in an ellipse, 3 high at x = 10.
#[test]
fn a_taper_over_a_disc_meets_its_rim_in_an_ellipse() {
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![] }).unwrap();
    let wedge = thicken_tapered(&disc, v(-10.0, 0.0, 0.0), 1.0, v(10.0, 0.0, 0.0), 3.0, false).unwrap();
    let m = measure(&wedge).unwrap();
    assert!(rel(m.volume, 200.0 * std::f64::consts::PI) < 1e-7, "{}", m.volume);
    assert!((m.bbox.max.z - 3.0).abs() < 1e-7, "{:?}", m.bbox);
}

/// A thickness the same everywhere on the sheet is today's Thicken at it, to the bit: equal
/// thicknesses (2 and 2), or a ramp square to the sheet (2 at z = 0 to 7 at z = 10 is 2 all over
/// z = 0).
#[test]
fn a_taper_the_same_all_over_the_sheet_is_the_constant_thicken() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let want = measure(&thicken(&sheet, 2.0, false).unwrap()).unwrap().volume;
    for (from, to, t_to) in [(v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0), 2.0), (v(5.0, 5.0, 0.0), v(5.0, 5.0, 10.0), 7.0)] {
        let made = thicken_tapered(&sheet, from, 2.0, to, t_to, false).unwrap();
        assert_eq!(measure(&made).unwrap().volume.to_bits(), want.to_bits(), "{from} → {to}");
    }
}

/// A thickness that reaches zero on the sheet (−1 at x = 0 to 3 at x = 20 is 0 at x = 5) is
/// refused, naming its range; so are two points that are one.
#[test]
fn a_taper_through_zero_or_without_a_line_is_refused() {
    let sheet = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let e = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), -1.0, v(20.0, 0.0, 0.0), 3.0, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("from -1 to 3 mm") && m.contains("one side of zero")), "{e}");
    let e = thicken_tapered(&sheet, v(1.0, 1.0, 0.0), 1.0, v(1.0, 1.0, 0.0), 3.0, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("two different points")), "{e}");
}

/// 1 at the origin to 1e13 at (−1e-12, 0, 10) is 1 − x/10 on XY, though the line between the two
/// points all but follows the sheet's normal: over x 0…20 it reaches −1, refused; over x 0…5 it is
/// 1 to 0.5, 20·(5 − 25/20) = 75.
#[test]
fn a_taper_steep_across_the_sheet_is_read_along_it() {
    let [from, to] = [v(0.0, 0.0, 0.0), v(-1e-12, 0.0, 10.0)];
    let e = thicken_tapered(&square_sheet([0.0, 0.0], [20.0, 20.0], vec![]), from, 1.0, to, 1e13, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("one side of zero")), "{e}");
    let wedge = thicken_tapered(&square_sheet([0.0, 0.0], [5.0, 20.0], vec![]), from, 1.0, to, 1e13, false).unwrap();
    let volume = measure(&wedge).unwrap().volume;
    assert!(rel(volume, 75.0) < 1e-9, "{volume}");
}

/// A wall is cut from a slab twice its thickest, and past 500 m from one of the 1000 m Thicken takes.
/// A sheet 200 m square, 400 m thick on one side to 600 m on the other, holds 2e5·2e5·5e5 = 2e16 mm³;
/// 400 m to 1200 m is refused as 1200 m is.
#[test]
fn a_taper_up_to_the_largest_thickness_is_built() {
    for (largest, slab) in [(3.0, 6.0), (-3.0, -6.0), (5e5, 1e6), (6e5, 1e6), (-6e5, -1e6), (1e6, 1e6), (1.2e6, 1.2e6)] {
        assert_eq!(super::slab_thickness(largest), slab, "{largest}");
    }
    let sheet = square_sheet([0.0, 0.0], [2e5, 2e5], vec![]);
    let [from, to] = [v(0.0, 0.0, 0.0), v(2e5, 0.0, 0.0)];
    let volume = measure(&thicken_tapered(&sheet, from, 4e5, to, 6e5, false).unwrap()).unwrap().volume;
    assert!(rel(volume, 2e16) < 1e-9, "{volume}");
    let e = thicken_tapered(&sheet, from, 4e5, to, 1.2e6, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("at most 1000000 mm")), "{e}");
}

/// Not supported yet, by name: a curved face (a twisted bilinear patch, z = xy/10) and faces on
/// two planes (an L of two walls).
#[test]
fn a_taper_over_a_curved_or_bent_sheet_is_not_supported_yet() {
    let corners = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(10.0, 10.0, 10.0)];
    let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
    let twisted = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([1, 1], knots, &corners, &[1.0; 4]).unwrap()).unwrap();
    let e = thicken_tapered(&twisted, v(0.0, 0.0, 0.0), 1.0, v(10.0, 0.0, 0.0), 2.0, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("not supported yet") && m.contains("curved face")), "{e}");
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let segs =
        vec![vec![Seg2::Line { a: Vec2::new(0.0, 20.0), b: Vec2::new(0.0, 0.0) }, Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }]];
    let l = crate::surfaces::extrude_sheet(&plane, &segs, 0.0, 10.0).unwrap();
    let e = thicken_tapered(&l, v(0.0, 0.0, 0.0), 1.0, v(0.0, 0.0, 10.0), 2.0, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("not supported yet") && m.contains("different planes")), "{e}");
}

/// Two squares side by side on XY (x 0…20 and 20…40, y 0…20), sewn into one sheet of two faces:
/// 1 at x = 0 to 3 at x = 40, t = 1 + x/20, ∫ = 800 + 20·(1600/2)/20 = 1600. One plane cuts both,
/// so the top is one face that is the offset of both. The walls along y = 0 and y = 20 are one face
/// each over both squares' edges there, made in place of the two. Half each way is the same 1600,
/// and the skin behind is one face that is both squares, moved.
#[test]
fn a_taper_over_two_faces_on_one_plane() {
    let a = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let b = square_sheet([20.0, 0.0], [40.0, 20.0], vec![]);
    let sheet = crate::stitch(&[&a, &b], 1e-6).unwrap();
    assert_eq!((sheet.is_surface(), sheet.face_count()), (true, 2), "two faces, one sheet");
    let wedge = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(40.0, 0.0, 0.0), 3.0, false).unwrap();
    assert!(rel(measure(&wedge).unwrap().volume, 1600.0) < 1e-9);
    let both = [FaceOrigin::Offset { operand: 0, face: 0 }, FaceOrigin::Offset { operand: 0, face: 1 }];
    assert_eq!(faces_from(&wedge, &both), 1, "one top, both faces' offset");
    let long_walls = |b: &Body| {
        let on_edges = |f: &&crate::history::FaceProv| f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. }));
        b.history().expect("a history").faces.iter().filter(on_edges).filter(|f| f.origins.len() == 2).count()
    };
    assert_eq!(long_walls(&wedge), 2, "each long wall in place of both squares' edges");
    let halved = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(40.0, 0.0, 0.0), 3.0, true).unwrap();
    assert!(rel(measure(&halved).unwrap().volume, 1600.0) < 1e-9);
    let behind = [FaceOrigin::Face { operand: 0, face: 0 }, FaceOrigin::Face { operand: 0, face: 1 }];
    assert_eq!((faces_from(&halved, &both), faces_from(&halved, &behind), long_walls(&halved)), (1, 1, 2));
}

/// A wall that varies and leaves a face of its sheet out is refused with the place that is missing, as
/// one of one thickness is (#41938). Over the two squares above t = 1 + x/20: a wall on the first
/// alone holds ∫₀²⁰ 20·t dx = 400 + 200 = 600 of the 1600, a valid solid that says nothing. The whole
/// wall, whose sides along y = 0 and y = 20 are one face over two edges each, passes as it is. Along
/// the normal, against it and half each way; and with 0.001 mm at the thin end, where t = 0.001 + x/20
/// holds ∫₀⁴⁰ 20·t dx = 0.8 + 800, and 0.4 + 200 on the first.
#[test]
fn a_taper_that_leaves_a_face_out_is_refused_and_a_whole_one_is_not() {
    let a = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let b = square_sheet([20.0, 0.0], [40.0, 20.0], vec![]);
    let sheet = crate::stitch(&[&a, &b], 1e-6).unwrap();
    let [start, end] = [v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0)];
    for (thin, on_first, on_both) in [(1.0, 600.0, 1600.0), (0.001, 200.4, 800.8)] {
        for (side, symmetric) in [(1.0, false), (-1.0, false), (1.0, true)] {
            let case = format!("{thin} at the thin end, side {side}, symmetric {symmetric}");
            let [from, to] = [thin * side, (thin + 2.0) * side];
            let ramp = super::ThicknessRamp::new(start, from, end, to).unwrap();
            let checked = |wall: Body| crate::surfaces::with_every_face(&sheet, &|at| ramp.at(at), symmetric, wall);
            let whole = thicken_tapered(&sheet, start, from, end, to, symmetric).unwrap_or_else(|e| panic!("{case}: {e}"));
            let volume = measure(&checked(whole).unwrap_or_else(|e| panic!("{case}: {e}"))).unwrap().volume;
            assert!(rel(volume, on_both) < 1e-9, "{case}: {volume}");
            let short = thicken_tapered(&a, start, from, end, to, symmetric).unwrap();
            let volume = measure(&short).unwrap().volume;
            assert!(rel(volume, on_first) < 1e-9 && short.validity().is_empty(), "{case}: {volume}");
            let e = checked(short).err().unwrap_or_else(|| panic!("{case}: passed without the second square"));
            assert!(matches!(&e, KernelError::Failed(m) if m.contains("missing the part of the sheet at (")), "{case}: {e}");
        }
    }
}

/// Two squares on XY that touch only at the corner (10, 10), sewn there: two sheets on one vertex
/// (#40594), each thickened on its own. The first (x, y 0…10) is two faces, x 0…5 and 5…10; the
/// second is x, y 10…20. 1 at x = 0 to 3 at x = 20 is t = 1 + x/10: ∫₀¹⁰ 10·t dx = 100 + 50 = 150
/// on the first, ∫₁₀²⁰ 10·t dx = 100 + 150 = 250 on the second, 400 together, along the normal,
/// against it and half each way. The two slabs touch along the corner's upright and stay two
/// solids. Each has four walls, made from its sheet's rim: the first's along y = 0 and y = 10 in
/// place of two edges each, so ten edges in all.
#[test]
fn a_taper_over_two_squares_that_touch_at_a_corner() {
    let halves = [([0.0, 0.0], [5.0, 10.0]), ([5.0, 0.0], [10.0, 10.0])].map(|(lo, hi)| square_sheet(lo, hi, vec![]));
    let other = square_sheet([10.0, 10.0], [20.0, 20.0], vec![]);
    let sheet = crate::stitch(&[&halves[0], &halves[1], &other], 1e-3).unwrap();
    let counts = (sheet.face_count(), sheet.edge_count(), sheet.kernel_record().vertices.len());
    assert_eq!(counts, (3, 7 + 4, 6 + 4 - 1), "sewn to the first at the corner alone");
    for (side, symmetric, z) in [(1.0, false, [0.0, 3.0]), (-1.0, false, [-3.0, 0.0]), (1.0, true, [-1.5, 1.5])] {
        let case = format!("side {side}, symmetric {symmetric}");
        let made = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), side, v(20.0, 0.0, 0.0), 3.0 * side, symmetric);
        let made = made.unwrap_or_else(|e| panic!("{case}: {e}"));
        let m = measure(&made).unwrap();
        assert!(rel(m.volume, 400.0) < 1e-9, "{case}: {}", m.volume);
        assert!((m.bbox.min.z - z[0]).abs() < 1e-9 && (m.bbox.max.z - z[1]).abs() < 1e-9, "{case}: {:?}", m.bbox);
        assert!(made.validity().is_empty(), "{case}: {:?}", made.validity());
        assert_eq!(made.material_region_count(), 2, "{case}");
        let faces = &made.history().expect("a history").faces;
        assert!(faces.iter().all(|f| !f.origins.is_empty()), "{case}: {faces:?}");
        let edge = |o: &FaceOrigin| if let FaceOrigin::Edge { operand: 0, edge } = o { Some(*edge) } else { None };
        let mut walls: Vec<Vec<usize>> = faces.iter().map(|f| f.origins.iter().filter_map(edge).collect()).collect();
        walls.retain(|edges| !edges.is_empty());
        walls.sort_by_key(Vec::len);
        assert_eq!(walls.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1, 1, 1, 1, 2, 2], "{case}: {walls:?}");
        let rim: std::collections::BTreeSet<usize> = walls.concat().into_iter().collect();
        assert_eq!(rim.len(), 10, "{case}: {walls:?}");
    }
}

/// The two squares of `a_taper_over_two_faces_on_one_plane` with the second turned over: each face
/// grows along its own normal, one up and one down, which no single plane cuts back. Refused by
/// name, not built as one wall.
#[test]
fn a_taper_over_faces_turned_opposite_ways_is_not_supported_yet() {
    let a = square_sheet([0.0, 0.0], [20.0, 20.0], vec![]);
    let b = square_sheet([20.0, 0.0], [40.0, 20.0], vec![]);
    let sheet = crate::surfaces::reverse_faces(&crate::stitch(&[&a, &b], 1e-6).unwrap(), &[v(30.0, 10.0, 0.0)]).unwrap();
    let e = thicken_tapered(&sheet, v(0.0, 0.0, 0.0), 1.0, v(40.0, 0.0, 0.0), 3.0, false).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(m) if m.contains("not supported yet") && m.contains("opposite ways")), "{e}");
}
