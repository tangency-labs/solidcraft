//! #32919: a spline face's offset keeps its offset as its definition (the base, the distance and
//! a bound), and a face whose offset has no certified sheet builds as before, named fitted.

use super::*;
use crate::face_debug::{BlendKind, face_debug};
use crate::measure;
use crate::rigor::{Rigor, with_rigor};
use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_geom::prelude::*;

/// A bicubic dome over the square [0, 30]²: its four inner control points 6 up, its rim on z = 0.
fn dome() -> Body {
    let mut points = Vec::new();
    for j in 0..4 {
        for i in 0..4 {
            let inner = (1..3).contains(&i) && (1..3).contains(&j);
            points.push(Vec3::new(10.0 * i as f64, 10.0 * j as f64, if inner { 6.0 } else { 0.0 }));
        }
    }
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let n = NurbsSurface::new([3, 3], [knots.clone(), knots], &points, &[1.0; 16]).unwrap();
    crate::surfaces::tensor_sheet(&n).unwrap()
}

/// The control points of `body`'s face 0, sorted: the spline's own, or its offset definition's
/// base's, whose weights (stored where solidcore's base is flagged rational) are all 1.
fn dome_points(body: &Body) -> Vec<[f64; 3]> {
    use solidcore_record::brep::Surface;
    use solidcore_record::brep::blend::BlendDefinition;
    let mut points: Vec<[f64; 3]> = match &body.record().faces[0].surface {
        Surface::Spline { points, .. } => points.iter().flatten().copied().collect(),
        Surface::RationalSpline { homogeneous, .. } => {
            assert!(homogeneous.iter().flatten().all(|h| h[3] == 1.0), "the dome's weights are all 1");
            homogeneous.iter().flatten().map(|h| [h[0], h[1], h[2]]).collect()
        }
        Surface::Blend { definition } => {
            let BlendDefinition::Offset(stated) = definition.as_ref() else { panic!("an offset's definition") };
            let unit = stated.base.weights.as_ref().is_none_or(|w| w.iter().all(|&w| w == 1.0));
            assert!(unit, "the dome's weights are all 1: {:?}", stated.base.weights);
            stated.base.points.clone()
        }
        other => panic!("a spline or an offset: {other:?}"),
    };
    points.sort_by(|a, b| a.iter().zip(b).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal));
    points
}

/// One face over the cubic profile (0,0) (10,8) (20,12) (30,`ridge`) (40,12) (50,8) (60,0) in
/// x and y, its middle knot 0.5 of multiplicity 3, straight up z from 0 to 30: with `ridge` other
/// than 12 its profile turns at (30, `ridge`) (a crease inside the face), by about
/// `(ridge - 12) / 5` radians.
fn ridge(ridge: f64) -> Body {
    let profile = [(0.0, 0.0), (10.0, 8.0), (20.0, 12.0), (30.0, ridge), (40.0, 12.0), (50.0, 8.0), (60.0, 0.0)];
    let points: Vec<Vec3> = [0.0, 30.0].iter().flat_map(|&z| profile.iter().map(move |&(x, y)| Vec3::new(x, y, z))).collect();
    let u = vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
    let n = NurbsSurface::new([3, 1], [u, vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 14]).unwrap();
    crate::surfaces::tensor_sheet(&n).unwrap()
}

/// Every vertex of `off`'s mesh lies `distance` from `base`'s face 0, within `bound` of the net
/// from the exact offset, `off`'s tolerance (a vertex on an edge lies on the edge's curve, within
/// that of the net) and the projection's own 1e-9.
fn lies_off(base: &Body, off: &Body, distance: f64, bound: f64) {
    let bound = bound + off.tolerance();
    let s = solidcore_ops::eval_surface::ExactSurface::new(&base.record().faces[0].surface).unwrap();
    let mesh = off.mesh(&crate::MeshTolerance::chord(0.05)).unwrap();
    for p in mesh.positions.iter().step_by(3) {
        let uv = s.project(*p, None, f64::INFINITY).unwrap();
        let dist = s.point(uv).unwrap().dist(*p);
        assert!((dist - distance.abs()).abs() <= bound + 1e-9, "{dist} at {p:?}, bound {bound}");
    }
}

/// A spline face moved by ±2 is a net kept with its definition: the dome's own 4 × 4 bicubic net
/// as the base, the distance ±2 (the face runs with its surface's normal), and a proved bound
/// within the dome's tolerance, which every point of the offset keeps from the dome's offset.
/// Nothing is fitted, and the record reads back with the same definition (a saved design's
/// reopen).
#[test]
fn a_spline_face_keeps_its_offset_as_its_definition() {
    let base = dome();
    for d in [2.0, -2.0] {
        let off = offset_surface(&base, &[0], d, 0.01).unwrap();
        assert_eq!(off.face_count(), 1);
        let info = face_debug(&off, 0).unwrap();
        assert_eq!(info.blend, Some(BlendKind::Offset), "{d}: {info:?}");
        let of = info.offset.unwrap();
        assert_eq!(of.distance, d, "{d}: along the dome's normal");
        assert_eq!((of.base.degree, of.base.points), ([3, 3], [4, 4]), "{d}: the dome's net");
        assert_eq!(dome_points(&off), dome_points(&base), "{d}: the dome itself");
        let bound = info.bound.unwrap();
        assert!(bound > 0.0 && bound <= base.tolerance().max(off.tolerance()), "{d}: bound {bound}");
        assert_eq!(info.proved, Some(true), "{d}: built certified");
        assert!(off.fitted_faces().is_empty() && off.unchecked_faces().is_empty(), "{d}");
        lies_off(&base, &off, d, bound);
        let back = Body::from_record(off.record().clone()).unwrap();
        // (its import into the kernel proves the stored definition again, as a reopen does)
        assert!(back.smlib().is_ok(), "{d}: {:?}", back.smlib_refusal());
        let again = face_debug(&back, 0).unwrap();
        assert_eq!((again.blend, again.offset, again.bound), (info.blend, info.offset, info.bound), "{d}: read back");
    }
}

/// The pcurves of `body`'s face 0, each with its use's direction, in loop order.
fn pcurves(body: &Body) -> Vec<(bool, solidcore_record::brep::Curve2)> {
    use solidcore_record::brep::Loop;
    body.record().faces[0]
        .loops
        .iter()
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges.iter().map(|u| (u.forward, u.pcurve.clone())).collect(),
            Loop::Vertex { .. } => Vec::new(),
        })
        .collect()
}

/// The certified offset keeps the dome's parameters, so each use's pcurve on the dome is its
/// pcurve on the offset, exactly: the two uses that run against their edges (`forward: false`)
/// as the two that run with them. Those two were dropped onto the net again before #32919's
/// fix, a 97-point fit up to 1.6e-7 off its iso line, which an offset of the offset then
/// refused with a corner 15 mm off its loop.
#[test]
fn a_certified_spline_offset_keeps_the_base_pcurves_exactly() {
    let base = dome();
    let off = with_rigor(Rigor::Certified, || offset_surface(&base, &[0], 2.0, 0.01)).unwrap();
    let (on_base, on_off) = (pcurves(&base), pcurves(&off));
    assert_eq!(on_base.iter().filter(|(forward, _)| !forward).count(), 2, "two reversed uses");
    assert_eq!(on_off, on_base);
}

/// An offset of an offset is the first base's offset by the total distance, never the offset of
/// the first offset's net (whose own bound the second's would not state): the dome moved 2, then
/// 3 more, keeps the dome's 4 × 4 net as its base and 5 as its distance, every point of it lies 5
/// from the dome within its bound, and nothing is fitted. Under "Certify geometry" off the same
/// holds, sampled. Its area is main's (1105.9016, main 4ed2dc8a70 under both rigors, where the
/// face is fitted).
#[test]
fn an_offset_of_an_offset_is_its_first_base_offset_by_the_total() {
    let base = dome();
    for rigor in [Rigor::Certified, Rigor::Fast] {
        let once = with_rigor(rigor, || offset_surface(&base, &[0], 2.0, 0.01)).unwrap();
        let twice = with_rigor(rigor, || offset_surface(&once, &[0], 3.0, 0.01)).unwrap();
        let info = face_debug(&twice, 0).unwrap();
        let of = info.offset.unwrap_or_else(|| panic!("{rigor:?}: kept as an offset: {info:?}"));
        assert_eq!((of.distance, of.base.points), (5.0, [4, 4]), "{rigor:?}: the dome by 2 + 3");
        assert_eq!(info.proved, Some(rigor == Rigor::Certified), "{rigor:?}");
        lies_off(&base, &twice, 5.0, info.bound.unwrap());
        assert!(twice.fitted_faces().is_empty(), "{rigor:?}: {:?}", twice.fitted_faces());
        let area = measure(&twice).unwrap().area;
        assert!((area - 1105.9016).abs() <= 1e-6 * 1105.9016, "{rigor:?}: main's area, {area}");
    }
}

/// With "Certify geometry" off the net is sampled: its bound stated, not proved, and the face
/// unchecked; a record read back with that mark takes the bound as stated.
#[test]
fn a_fast_spline_offset_is_sampled_and_unchecked() {
    let base = dome();
    let off = with_rigor(Rigor::Fast, || offset_surface(&base, &[0], 2.0, 0.01)).unwrap();
    let info = face_debug(&off, 0).unwrap();
    assert_eq!(info.blend, Some(BlendKind::Offset), "{info:?}");
    assert_eq!(info.proved, Some(false), "sampled, not proved");
    assert_eq!(off.unchecked_faces(), [0]);
    let bound = info.bound.unwrap();
    assert!(bound > 0.0, "{bound}");
    let back = Body::from_record(off.record().clone()).unwrap().with_unchecked_faces(off.unchecked_faces());
    assert!(back.smlib().is_ok(), "taken as stated: {:?}", back.smlib_refusal());
    assert_eq!(face_debug(&back, 0).unwrap().proved, Some(false));
    // a copy (an offset by zero) proves nothing: its face is unchecked as the one it copies
    let copy = offset_surface(&off, &[0], 0.0, 0.01).unwrap();
    assert_eq!((copy.unchecked_faces(), face_debug(&copy, 0).unwrap().proved), (vec![0], Some(false)), "a copy");
    // a body made from the record alone has no mark, and is proved only by its import: a bound
    // the net does not keep is not reported proved for want of a mark
    let mut record = off.record().clone();
    let solidcore_record::brep::Surface::Blend { definition } = &mut record.faces[0].surface else { panic!("an offset face's record is a blend") };
    let solidcore_record::brep::blend::BlendDefinition::Offset(stated) = definition.as_mut() else { panic!("its definition is an offset") };
    stated.bound = 1e-300;
    let understated = Body::from_record(record.clone()).unwrap();
    assert!(understated.unchecked_faces().is_empty());
    assert_eq!(face_debug(&understated, 0).unwrap().proved, Some(false), "a bound no proof keeps");
    // nor once a clone marked unchecked has made its own form first: that form took the face as
    // stated, and the unmarked body does not read it as its own proof
    let unmarked = Body::from_record(record).unwrap();
    let marked = unmarked.clone().with_unchecked_faces(vec![0]);
    assert!(marked.smlib().is_ok(), "taken as stated: {:?}", marked.smlib_refusal());
    assert_eq!(face_debug(&unmarked, 0).unwrap().proved, Some(false), "a clone's unchecked form");
    // offset again from the unchecked face: it goes in as stated, never refused for want of a proof
    let twice = with_rigor(Rigor::Fast, || offset_surface(&off, &[0], 1.0, 0.01)).unwrap();
    assert_eq!(twice.face_count(), 1);
}

/// A face with a crease inside it (its profile turning by about 4e-6 rad at its middle knot) has
/// no certified offset sheet: it builds as before, a net fitted to the offset, and says so (no
/// offset, the fit's bound, not proved). The offset jumps by the distance times that angle at the
/// crease (8e-6 here), which the fit spans within its tolerance; a sharper crease is refused by the
/// fit, as on main (a 1e-4 rad crease built from STEP on 0.64.0, whose sheet's tolerance is
/// looser; #32951). The offset of the extruded profile
/// keeps its closed-form area: 30 × (the profile's length less 2 × the angle it turns through,
/// 2 atan 0.8, on the side it turns away from).
#[test]
fn a_creased_spline_face_builds_as_before_reported_as_fitted() {
    let base = ridge(12.00002);
    let off = offset_surface(&base, &[0], 2.0, 0.01).unwrap();
    assert_eq!(off.face_count(), 1);
    let info = face_debug(&off, 0).unwrap();
    assert_eq!((info.blend, info.offset), (None, None), "{info:?}");
    let fitted = off.fitted_faces();
    let [(0, tol)] = fitted.as_slice() else { panic!("one fitted face: {fitted:?}") };
    assert!(*tol > 0.0 && *tol <= off.tolerance(), "{tol}");
    assert_eq!((info.bound, info.proved), (Some(*tol), Some(false)));
    let turn = 2.0 * 0.8f64.det_atan();
    let (a, b) = (measure(&base).unwrap().area, measure(&off).unwrap().area);
    let other = measure(&offset_surface(&base, &[0], -2.0, 0.01).unwrap()).unwrap().area;
    let shrunk = a - 30.0 * 2.0 * turn;
    let grown = a + 30.0 * 2.0 * turn;
    assert!((b.min(other) - shrunk).abs() < 1e-3 * a && (b.max(other) - grown).abs() < 1e-3 * a, "{a} {b} {other}"); // (measured on meshes)
    // a placed copy keeps the mark, and a body made from the record alone has none to claim
    let moved = crate::transform_matrix(&off, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [5., 0., 0., 1.]]).unwrap();
    assert_eq!(moved.fitted_faces(), fitted);
    assert_eq!(offset_surface(&off, &[0], 0.0, 0.01).unwrap().fitted_faces(), fitted, "a copy fits nothing");
    let bare = Body::from_record(off.record().clone()).unwrap();
    assert!(bare.fitted_faces().is_empty() && face_debug(&bare, 0).unwrap().bound.is_none());
    assert_eq!(bare.with_fitted_faces(fitted.clone()).fitted_faces(), fitted, "a saved model's list is taken back");
}

/// A smooth face whose middle knot has multiplicity 3 (its profile tangent continuous there, the
/// control points either side in line) is offset, and the offset thickened by 1, as before: a
/// certified net keeping that knot C0 is not kept, since a thicken of it could not prove the knot
/// smooth.
#[test]
fn a_smooth_face_with_a_c0_knot_offsets_and_thickens() {
    let base = ridge(12.0);
    let off = offset_surface(&base, &[0], 2.0, 0.01).unwrap();
    let info = face_debug(&off, 0).unwrap();
    assert!(info.offset.is_some() != !off.fitted_faces().is_empty(), "kept or named fitted, never both: {info:?}");
    let slab = crate::thicken(&off, 1.0, false).unwrap();
    assert!(!slab.is_surface(), "a solid slab");
}

/// The zero, NaN and too-far distances and a plane are as before: a copy, a refusal, the plane
/// moved exactly with no bound.
#[test]
fn planes_and_degenerate_distances_are_unchanged() {
    let b = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let top = crate::surfaces::nearest_face(&b, Vec3::new(5.0, 5.0, 10.0)).unwrap();
    let up = offset_surface(&b, &[top], 5.0, 0.01).unwrap();
    let info = face_debug(&up, 0).unwrap();
    assert_eq!((info.offset, info.bound, info.proved), (None, None, None), "{info:?}");
    assert!(up.fitted_faces().is_empty());
    assert!(offset_surface(&b, &[top], f64::NAN, 0.01).is_err());
    assert_eq!(offset_surface(&b, &[top], 0.0, 0.01).unwrap().face_count(), 1);
}

/// A solid's spline face moved by -0.25 keeps its offset as its definition too: the solid offset
/// finishes with the certified sheets the sheet offset does. The dome thickened by 2 is the solid;
/// its dome face, moved into it by 0.25, has the dome's 4 × 4 net as its base, and so has its far
/// face (itself the dome's offset by 2), moved 0.25 back towards the dome: 1.75 in all, never an
/// offset of its own net. The volume is main's (1405.0653, main 4ed2dc8a70). (A grow by 0.25, 0.5
/// or 1 is refused by the writer's fit on main too.)
#[test]
fn a_solid_offset_keeps_its_spline_faces_definitions() {
    let slab = crate::thicken(&dome(), 2.0, false).unwrap();
    assert!(!slab.is_surface(), "a solid slab");
    let moved = crate::offset_solid(&slab, -0.25, false).unwrap();
    let mut on_dome: Vec<f64> = (0..moved.face_count())
        .filter_map(|f| face_debug(&moved, f).and_then(|info| info.offset))
        .filter(|of| of.base.points == [4, 4])
        .map(|of| of.distance.abs())
        .collect();
    on_dome.sort_by(f64::total_cmp);
    assert_eq!(on_dome, [0.25, 1.75], "the dome's face and the far face, the dome's by 2 - 0.25");
    let volume = measure(&moved).unwrap().volume;
    assert!((volume - 1405.0653).abs() <= 1e-6 * 1405.0653, "main's volume, {volume}");
}

/// The creased face of [`a_creased_spline_face_builds_as_before_reported_as_fitted`] with a plane
/// sewn to its end at x = 60, turning sharply there (about 51 degrees), moved by 2 with its
/// corners joined (#32959): the joined sheet is made (no face moved apart) and keeps the creased
/// face's exact offset, its definition proved, so nothing is fitted; the face-by-face offset
/// fits it and names it. Beside a separate L of two planes (a second component, put side by
/// side with the first unsewn), the creased face alone still comes out fitted and named: a mark
/// survives the joining of the components.
#[test]
fn a_joined_offset_keeps_its_exact_faces_and_its_pieces_fitted_marks() {
    use crate::history::FaceOrigin;
    use solidcore_record::brep::Surface;
    use solidcore_record::{Plane, Seg2, Vec2};
    let xy = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let is_plane = |s: &Surface| matches!(s, Surface::Plane { .. } | Surface::PlaneThrough { .. });

    let wall = crate::surfaces::extrude_sheet(&xy, &[vec![line((60.0, 0.0), (60.0, -20.0))]], 0.0, 30.0).unwrap();
    let base = crate::surfaces::stitch(&[&ridge(12.00002), &wall], 0.01).unwrap();
    assert_eq!(base.face_count(), 2);
    let (out, apart) = crate::offset_surface_with(&base, &[0, 1], 2.0, 0.01, crate::OffsetCorners::Extended).unwrap();
    assert!(apart.is_empty(), "joined, nothing moved apart: {apart:?}");
    assert!(out.fitted_faces().is_empty(), "{:?}", out.fitted_faces());
    let creased = (0..2).find(|&f| !is_plane(&out.record().faces[f].surface)).unwrap();
    let info = face_debug(&out, creased).unwrap();
    assert_eq!((info.offset.map(|of| of.distance.abs()), info.proved), (Some(2.0), Some(true)), "{info:?}");
    assert_eq!(crate::offset_surface(&base, &[0, 1], 2.0, 0.01).unwrap().fitted_faces().len(), 1, "face by face it is fitted");

    let l = crate::surfaces::extrude_sheet(&xy, &[vec![line((150.0, 50.0), (100.0, 0.0)), line((100.0, 0.0), (180.0, 0.0))]], 0.0, 30.0).unwrap();
    let both = crate::surfaces::stitch(&[&ridge(12.00002), &l], 0.01).unwrap();
    assert_eq!(both.face_count(), 3);
    let alone = (0..3).find(|&f| !is_plane(&both.record().faces[f].surface)).unwrap();
    let (out, apart) = crate::offset_surface_with(&both, &[0, 1, 2], 2.0, 0.01, crate::OffsetCorners::Extended).unwrap();
    assert!(apart.is_empty(), "{apart:?}");
    let fitted = out.fitted_faces();
    let [(f, tol)] = fitted.as_slice() else { panic!("one fitted face: {fitted:?}") };
    assert!(*tol > 0.0 && *tol <= out.tolerance(), "{tol}");
    let h = out.history().expect("a history");
    assert!(matches!(h.faces[*f].origins.as_slice(), [FaceOrigin::Offset { face, .. }] if *face == alone), "{:?}", h.faces[*f]);
    assert!(!is_plane(&out.record().faces[*f].surface));
}
