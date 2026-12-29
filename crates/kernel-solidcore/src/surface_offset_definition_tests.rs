//! #32919: a spline face's offset keeps its offset as its definition (the base, the distance and
//! a bound), and a face whose offset has no certified sheet builds as before, named fitted. That is
//! asked for ([`OffsetRecord::Definition`]): a plain offset is the fitted net it always was.

use super::offset_surface as plain_offset;
use super::{Body, OffsetCorners, OffsetRecord, Result, offset_surface_with, offsets_that_cross};
use crate::face_debug::{BlendKind, face_debug};
use crate::measure;
use crate::rigor::{Rigor, with_rigor};
use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_geom::prelude::*;

/// The faces `faces` of `body` offset each on its own, keeping their definitions: a new Surface
/// Offset's faces.
fn offset_surface(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    offset_surface_with(body, faces, distance, tolerance, OffsetCorners::Apart, OffsetRecord::Definition).map(|(b, _)| b)
}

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
    for p in &mesh.positions {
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
            Loop::Edges { edges } => edges.iter().map(|u| (u.forward, u.pcurve.clone().into_inner())).collect(),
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

/// A spline turned about an axis keeps its offset as its definition too, past a quarter turn as
/// within it (#28775): its certified net is its circles turned, whose knots between the arcs and
/// at the profile's joints turn the normal only as the face's own do. The quintic profile
/// (−10,2) (−10,4) (−5,6) (5,6) (10,4) (10,2) turned 60°, 180° and 360° about x and moved ±0.5 is
/// one face, proved, on a rational base, nothing fitted, and reads back; its widest point (the
/// profile's middle, 5.125 from the axis, on +y where the turn starts) moves by 0.5. The plain
/// offset ([`OffsetRecord::Net`]) states no definition and has its area. Moved 0.3 more it is the
/// face by 0.8, and the half turn's offset thickens to a solid.
#[test]
fn a_turned_spline_keeps_its_offset_as_its_definition() {
    use solidcore_record::brep::Surface;
    use solidcore_record::{Plane, Seg2, Vec2};
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    for (at, (x, y)) in p.iter_mut().zip([(-10.0, 2.0), (-10.0, 4.0), (-5.0, 6.0), (5.0, 6.0), (10.0, 4.0), (10.0, 2.0)]) {
        *at = Vec2::new(x, y);
    }
    let chain = vec![vec![Seg2::Bezier { n: 5, p }]];
    for degrees in [60.0_f64, 180.0, 360.0] {
        let base = crate::surfaces::revolve_sheet(&Plane::XY, &chain, Vec2::ZERO, Vec2::new(1.0, 0.0), 0.0, degrees.to_radians()).unwrap();
        let widest = measure(&base).unwrap().bbox.max.y;
        for d in [0.5, -0.5] {
            let off = offset_surface(&base, &[0], d, 0.01).unwrap_or_else(|e| panic!("{degrees}, {d}: {e}"));
            assert_eq!(off.face_count(), 1, "{degrees}, {d}");
            let info = face_debug(&off, 0).unwrap();
            let of = info.offset.unwrap_or_else(|| panic!("{degrees}, {d}: kept as an offset: {info:?}"));
            assert_eq!((of.distance.abs(), of.base.rational, info.proved), (0.5, true, Some(true)), "{degrees}, {d}");
            assert!(off.fitted_faces().is_empty(), "{degrees}, {d}: {:?}", off.fitted_faces());
            let m = measure(&off).unwrap();
            assert!(((m.bbox.max.y - widest).abs() - 0.5).abs() < 1e-4, "{degrees}, {d}: {} from {widest}", m.bbox.max.y);
            let back = Body::from_record(off.record().clone()).unwrap();
            assert!(back.smlib().is_ok(), "{degrees}, {d}: {:?}", back.smlib_refusal());

            let plain = plain_offset(&base, &[0], d, 0.01).unwrap();
            assert!(!matches!(plain.record().faces[0].surface, Surface::Blend { .. }), "{degrees}, {d}: no definition");
            let area = measure(&plain).unwrap().area;
            assert!((m.area - area).abs() <= 1e-6 * area, "{degrees}, {d}: {area} plain, {} kept", m.area);
        }
        let off = offset_surface(&base, &[0], 0.5, 0.01).unwrap();
        let twice = offset_surface(&off, &[0], 0.3, 0.01).unwrap();
        let of = face_debug(&twice, 0).unwrap().offset.unwrap_or_else(|| panic!("{degrees}: composed"));
        assert!((of.distance.abs() - 0.8).abs() < 1e-12, "{degrees}: {}", of.distance);
        if degrees == 180.0 {
            assert!(!crate::thicken(&off, 0.3, false).unwrap().is_surface(), "a solid slab");
        }
    }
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

/// Without [`OffsetRecord::Definition`] every offset is the net it was before #32919: the dome
/// moved 2 by [`plain_offset`], and with either corners under [`OffsetRecord::Net`], is one spline
/// face, the same record each time, that states no definition and is named fitted. Its area is the
/// kept offset's, each within the dome's tolerance of the one exact offset. A solid offset (a
/// Combine's clearance) keeps nothing either: the dome thickened by 2 and moved by -0.25 has
/// main's volume (1405.0653, main 4ed2dc8a70), and neither of its freeform faces a definition.
#[test]
fn an_offset_not_asked_for_its_definition_is_the_net_it_was() {
    use solidcore_record::brep::Surface;
    let base = dome();
    let plain = plain_offset(&base, &[0], 2.0, 0.01).unwrap();
    assert!(matches!(plain.record().faces[0].surface, Surface::Spline { .. } | Surface::RationalSpline { .. }));
    assert!(plain.record().faces[0].nurbs.is_none());
    let info = face_debug(&plain, 0).unwrap();
    assert_eq!((info.blend, info.offset), (None, None), "{info:?}");
    assert_eq!(plain.fitted_faces().len(), 1);
    for corners in [OffsetCorners::Apart, OffsetCorners::Extended] {
        let (net, notes) = offset_surface_with(&base, &[0], 2.0, 0.01, corners, OffsetRecord::Net).unwrap();
        assert!(notes.is_empty());
        assert_eq!(net.record(), plain.record(), "{corners:?}");
    }
    let kept = offset_surface(&base, &[0], 2.0, 0.01).unwrap();
    let (a, b) = (measure(&plain).unwrap().area, measure(&kept).unwrap().area);
    assert!((a - b).abs() <= 1e-6 * a, "{a} fitted, {b} kept");

    let slab = crate::thicken(&base, 2.0, false).unwrap();
    assert!(!slab.is_surface(), "a solid slab");
    let moved = crate::offset_solid(&slab, -0.25, false).unwrap();
    assert!((0..moved.face_count()).all(|f| face_debug(&moved, f).is_some_and(|info| info.offset.is_none())));
    let volume = measure(&moved).unwrap().volume;
    assert!((volume - 1405.0653).abs() <= 1e-6 * 1405.0653, "main's volume, {volume}");
}

/// The net of face 0 of `b`, the one it lies on or, for a kept offset, the one beside its
/// definition.
fn net(b: &Body) -> solidcore_record::brep::Surface {
    b.record().faces[0].parameters().clone()
}

/// A kept offset is read and edited on its certified net, and only the edited face gives its
/// definition up (#32919). The dome moved 2 reads as that very net, said to stand for an offset;
/// the net is bit for bit the same built again. A field lifting one inner control point by 1 moves
/// that point of the net by 1 and no other, and the face is then a plain spline; two such faces
/// in one body, the other keeps its definition. The same with "Certify geometry" off, where the
/// face left alone stays unchecked, never refused for want of a proof.
#[test]
fn a_kept_offset_is_edited_on_its_certified_net() {
    use crate::backend::Solidcore;
    use solidcraft_kernel_api::ControlNets;
    use solidcraft_kernel_api::nets::{FieldLock, FieldLocks, MAX_NET_POINTS, PointMove};
    let base = dome();
    for rigor in [Rigor::Certified, Rigor::Fast] {
        with_rigor(rigor, || {
            let off = offset_surface(&base, &[0], 2.0, 0.01).unwrap();
            assert_eq!(net(&off), net(&offset_surface(&base, &[0], 2.0, 0.01).unwrap()), "{rigor:?}: the same net again");
            let read = Solidcore.face_net(&off, 0, MAX_NET_POINTS).unwrap();
            assert!(read.offset && !read.trimmed && read.editable.is_ok(), "{rigor:?}: {read:?}");
            assert!(!Solidcore.face_net(&base, 0, MAX_NET_POINTS).unwrap().offset, "the dome is its own net");
            let g0 = FieldLocks { u_min: FieldLock::G0, u_max: FieldLock::G0, v_min: FieldLock::G0, v_max: FieldLock::G0 };
            let lift = [PointMove { at: [1, 1], by: [0.0, 0.0, 1.0] }];

            // beside a second offset, of a dome 100 away
            let far = crate::transform_matrix(&base, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [100., 0., 0., 1.]]).unwrap();
            let domes = crate::surfaces::stitch(&[&base, &far], 0.01).unwrap();
            let two = offset_surface(&domes, &[0, 1], 2.0, 0.01).unwrap();
            assert_eq!(two.face_count(), 2);
            let offsets = |b: &Body| (0..b.face_count()).filter(|&f| face_debug(b, f).unwrap().offset.is_some()).collect::<Vec<_>>();
            assert_eq!(offsets(&two), [0, 1], "{rigor:?}");
            let field = Solidcore.face_field(&two, 0, &lift, g0).unwrap();
            let edited = Solidcore.field_face(&two, 0, &field, true).unwrap();
            assert_eq!(offsets(&edited), [1], "{rigor:?}: only the edited face is a plain spline");
            let still: &[usize] = if rigor == Rigor::Fast { &[1] } else { &[] };
            assert_eq!(edited.unchecked_faces(), still, "{rigor:?}");
            let (was, now) = (Solidcore.face_net(&two, 0, MAX_NET_POINTS).unwrap(), Solidcore.face_net(&edited, 0, MAX_NET_POINTS).unwrap());
            assert!(!now.offset && was.points.len() == now.points.len());
            let gone = was.points.iter().filter(|p| !now.points.iter().any(|q| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-9))).collect::<Vec<_>>();
            let [p] = gone.as_slice() else { panic!("{rigor:?}: one point moved: {gone:?}") };
            assert!(now.points.iter().any(|q| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() + (p[2] + 1.0 - q[2]).abs() < 1e-9), "{rigor:?}: up by 1");
        });
    }
}

/// An edit of a face its sheet's shell uses backward, as Reverse Normal leaves it, keeps the face's
/// u, v, and sense (#36719), and the kept offset beside it keeps its definition and its mark
/// (#32919). The two domes of [`a_kept_offset_is_edited_on_its_certified_net`], each moved 2, then
/// turned over by [`crate::surfaces::reverse_faces`], which leaves their surfaces and marks as they
/// were: a lift by 1 of point (1, 2) of the first one's net moves that point, in its own place, and
/// no other.
#[test]
fn an_edit_of_a_backward_offset_keeps_its_directions_and_the_offset_beside_it() {
    use crate::backend::Solidcore;
    use solidcraft_kernel_api::ControlNets;
    use solidcraft_kernel_api::nets::{FieldLock, FieldLocks, MAX_NET_POINTS, PointMove};
    let base = dome();
    let far = crate::transform_matrix(&base, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [100., 0., 0., 1.]]).unwrap();
    let domes = crate::surfaces::stitch(&[&base, &far], 0.01).unwrap();
    for rigor in [Rigor::Certified, Rigor::Fast] {
        with_rigor(rigor, || {
            let two = offset_surface(&domes, &[0, 1], 2.0, 0.01).unwrap();
            let back = crate::surfaces::reverse_faces(&two, &[]).unwrap();
            assert_eq!(solidcore_ops::backward_sheet_faces(back.record()), [0, 1], "{rigor:?}");
            for f in 0..2 {
                assert_eq!(back.record().faces[f].surface, two.record().faces[f].surface, "{rigor:?}: face {f} keeps its offset");
            }
            assert_eq!(back.unchecked_faces(), two.unchecked_faces(), "{rigor:?}");
            let was = Solidcore.face_net(&back, 0, MAX_NET_POINTS).unwrap();
            assert_eq!((was.offset, was.same_sense), (true, Some(false)), "{rigor:?}");
            let g0 = FieldLocks { u_min: FieldLock::G0, u_max: FieldLock::G0, v_min: FieldLock::G0, v_max: FieldLock::G0 };
            let field = Solidcore.face_field(&back, 0, &[PointMove { at: [1, 2], by: [0.0, 0.0, 1.0] }], g0).unwrap();
            let edited = Solidcore.field_face(&back, 0, &field, true).unwrap();
            let now = Solidcore.face_net(&edited, 0, MAX_NET_POINTS).unwrap();
            assert_eq!((now.offset, now.same_sense, now.count, &now.knots), (false, Some(false), was.count, &was.knots), "{rigor:?}");
            for i in 0..was.count[0] {
                for j in 0..was.count[1] {
                    let (p, q) = (was.point(i, j).unwrap(), now.point(i, j).unwrap());
                    let up = if (i, j) == (1, 2) { 1.0 } else { 0.0 };
                    let off = (p[0] - q[0]).abs() + (p[1] - q[1]).abs() + (p[2] + up - q[2]).abs();
                    assert!(off < 1e-9, "{rigor:?}: ({i}, {j}) at {q:?}, was {p:?}");
                }
            }
            assert!(face_debug(&edited, 0).unwrap().offset.is_none() && face_debug(&edited, 1).unwrap().offset.is_some(), "{rigor:?}");
            assert_eq!(edited.record().faces[1], back.record().faces[1], "{rigor:?}: the other face is as it was");
            let still: &[usize] = if rigor == Rigor::Fast { &[1] } else { &[] };
            assert_eq!(edited.unchecked_faces(), still, "{rigor:?}");
        });
    }
}

/// An edit of one face leaves what is said of the others' nets (#32919). The creased face of
/// [`a_creased_spline_face_builds_as_before_reported_as_fitted`], fitted, beside a kept offset of a
/// dome, each moved 2 in one body: a point of the dome's net lifted, or the dome's net faired,
/// leaves the creased face's net, named fitted by the same tolerance; a point of the creased
/// face's own net lifted ends its mark, and the dome's offset keeps its definition.
#[test]
fn an_edit_of_one_face_leaves_anothers_fitted_mark() {
    use crate::backend::Solidcore;
    use solidcraft_kernel_api::ControlNets;
    use solidcraft_kernel_api::nets::{FieldLock, FieldLocks, PointMove};
    let far = crate::transform_matrix(&dome(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [200., 0., 0., 1.]]).unwrap();
    let base = crate::surfaces::stitch(&[&ridge(12.00002), &far], 0.01).unwrap();
    // a small distance, for a net well inside Fair's size limit
    let off = offset_surface(&base, &[0, 1], 0.05, 0.01).unwrap();
    let fitted = off.fitted_faces();
    let &[(creased, tol)] = fitted.as_slice() else { panic!("the creased face alone: {fitted:?}") };
    let domed = 1 - creased;
    assert!(face_debug(&off, domed).unwrap().offset.is_some(), "the dome's offset is kept");
    let g0 = FieldLocks { u_min: FieldLock::G0, u_max: FieldLock::G0, v_min: FieldLock::G0, v_max: FieldLock::G0 };
    let lifted = |face: usize| {
        let field = Solidcore.face_field(&off, face, &[PointMove { at: [1, 1], by: [0.0, 0.0, 0.5] }], g0).unwrap();
        Solidcore.field_face(&off, face, &field, true).unwrap()
    };
    let beside = lifted(domed);
    assert!(face_debug(&beside, domed).unwrap().offset.is_none(), "the dome's was edited");
    assert_eq!(beside.record().faces[creased].surface, off.record().faces[creased].surface, "the creased face's net is as it was");
    assert_eq!(beside.fitted_faces(), [(creased, tol)], "and still named fitted");
    let faired = crate::fair_faces(&off, &[domed], &crate::FairOptions::new(1.0, 1, true, 1.0).unwrap()).unwrap().0;
    assert_eq!(faired.fitted_faces(), [(creased, tol)], "Fair of the dome's leaves it too");
    let itself = lifted(creased);
    assert!(itself.fitted_faces().is_empty(), "an edited net is no fit of the offset: {:?}", itself.fitted_faces());
    assert!(face_debug(&itself, domed).unwrap().offset.is_some());
}

/// Convert to NURBS puts a kept offset on the net it counts as and takes its definition away
/// (#32919), and leaves the faces beside it as they are: the fitted one named fitted by the same
/// tolerance, the other dome's its offset, and unchecked where it was sampled. The converted face
/// states no bound, so it is unchecked no more. The body is the fitted face of
/// [`an_edit_of_one_face_leaves_anothers_fitted_mark`] beside the offsets of two domes.
#[test]
fn a_conversion_of_a_kept_offset_leaves_the_other_faces_marks() {
    use crate::backend::Solidcore;
    use solidcraft_kernel_api::ControlNets;
    let at = |x: f64| crate::transform_matrix(&dome(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, 0., 0., 1.]]).unwrap();
    let base = crate::surfaces::stitch(&[&ridge(12.00002), &at(200.0), &at(400.0)], 0.01).unwrap();
    for rigor in [Rigor::Certified, Rigor::Fast] {
        with_rigor(rigor, || {
            let off = offset_surface(&base, &[0, 1, 2], 0.05, 0.01).unwrap();
            let kept = |b: &Body| (0..b.face_count()).filter(|&f| face_debug(b, f).unwrap().offset.is_some()).collect::<Vec<_>>();
            let domes = kept(&off);
            let &[picked, other] = domes.as_slice() else { panic!("{rigor:?}: both domes' offsets are kept: {domes:?}") };
            let fitted = off.fitted_faces();
            assert_eq!(fitted.len(), 1, "{rigor:?}: the creased face: {fitted:?}");
            assert_eq!(off.unchecked_faces(), if rigor == Rigor::Fast { domes.clone() } else { vec![] }, "{rigor:?}");

            let (made, report) = Solidcore.convert_to_nurbs(&off, &[picked]).unwrap();
            assert_eq!((report[0].face, report[0].was, report[0].already()), (picked, "offset", false), "{rigor:?}");
            let (was, now) = (&off.record().faces, &made.record().faces);
            assert_eq!((Some(&now[picked].surface), &now[picked].nurbs), (was[picked].nurbs.as_deref(), &None), "{rigor:?}: its own net");
            assert_eq!((&now[picked].domain, &now[picked].loops), (&was[picked].domain, &was[picked].loops), "{rigor:?}");
            for f in (0..was.len()).filter(|&f| f != picked) {
                assert_eq!(now[f], was[f], "{rigor:?}: face {f}");
            }
            assert_eq!(kept(&made), [other], "{rigor:?}");
            assert_eq!(made.fitted_faces(), fitted, "{rigor:?}");
            assert_eq!(made.unchecked_faces(), if rigor == Rigor::Fast { vec![other] } else { vec![] }, "{rigor:?}");
            assert!(made.smlib().is_ok(), "{rigor:?}: {:?}", made.smlib_refusal());
        });
    }
}

/// Fair of one face leaves a kept offset beside it as built (#32919): two domes moved 0.05 with
/// "Certify geometry" off are two unchecked offsets; the first faired is a plain spline, and the
/// second keeps its definition and is still unchecked, taken with its bound as stated and not
/// proved on the way, whichever way Fair itself runs. Built certified, neither is unchecked.
#[test]
fn fair_leaves_an_untouched_offset_unchecked() {
    let base = dome();
    let far = crate::transform_matrix(&base, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [100., 0., 0., 1.]]).unwrap();
    let domes = crate::surfaces::stitch(&[&base, &far], 0.01).unwrap();
    let two = |rigor| with_rigor(rigor, || offset_surface(&domes, &[0, 1], 0.05, 0.01).unwrap());
    for (built, faired_under, marks) in
        [(Rigor::Fast, Rigor::Fast, &[0, 1][..]), (Rigor::Fast, Rigor::Certified, &[0, 1][..]), (Rigor::Certified, Rigor::Certified, &[][..])]
    {
        let what = format!("built {built:?}, faired {faired_under:?}");
        let two = two(built);
        assert_eq!(two.unchecked_faces(), marks, "{what}");
        let opts = crate::FairOptions::new(1.0, 1, true, 1.0).unwrap();
        let faired = with_rigor(faired_under, || crate::fair_faces(&two, &[0], &opts));
        let faired = faired.unwrap_or_else(|e| panic!("{what}: Fair refused for the face it leaves alone: {e}")).0;
        assert_ne!(net(&faired), net(&two), "{what}: the first is faired");
        assert!(face_debug(&faired, 1).unwrap().offset.is_some(), "{what}: the second is still the offset");
        let still: Vec<usize> = marks.iter().copied().filter(|&f| f == 1).collect();
        assert_eq!(faired.unchecked_faces(), still, "{what}, the second as built");
    }
}

/// A stitch keeps a fitted face's net and proves nothing of its fit, so the face is still named
/// fitted, by the same tolerance, wherever the stitch put it (#32919): the creased face's offset
/// stitched after a plane, as a solid's stitch and as a surface's, and beside a second fitted one.
#[test]
fn a_stitch_keeps_its_operands_fitted_marks() {
    let off = offset_surface(&ridge(12.00002), &[0], 2.0, 0.01).unwrap();
    let marked = off.fitted_faces();
    let &[(0, tol)] = marked.as_slice() else { panic!("one fitted face: {marked:?}") };
    let block = crate::box_solid(Vec3::new(200.0, 0.0, 0.0), Vec3::new(210.0, 10.0, 10.0)).unwrap();
    let plane = crate::copy_faces(&block, &[Vec3::new(205.0, 5.0, 10.0)]).unwrap();
    let creased = |b: &Body| {
        (0..b.face_count()).filter(|&f| matches!(b.record().faces[f].surface, solidcore_record::brep::Surface::Spline { .. })).collect::<Vec<_>>()
    };
    let both = [&plane, &off];
    for (what, sewn) in [
        ("a stitch", crate::surfaces::stitch(&both, 0.01).unwrap()),
        ("a stitch as a surface", crate::surfaces::stitch_as_surface(&both, 0.01, false, false).unwrap()),
        ("sheets facing one way", crate::surfaces::stitch_as_surface(&both, 0.01, false, true).unwrap()),
    ] {
        let on = creased(&sewn);
        let &[f] = on.as_slice() else { panic!("{what}: one spline face of two: {on:?}") };
        assert_eq!((sewn.face_count(), sewn.fitted_faces()), (2, vec![(f, tol)]), "{what}");
        let info = face_debug(&sewn, f).unwrap();
        assert_eq!((info.bound, info.proved), (Some(tol), Some(false)), "{what}");
    }
    let far = crate::transform_matrix(&off, [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [400., 0., 0., 1.]]).unwrap();
    let three = crate::surfaces::stitch(&[&off, &plane, &far], 0.01).unwrap();
    let want: Vec<(usize, f64)> = creased(&three).into_iter().map(|f| (f, tol)).collect();
    assert_eq!((want.len(), three.fitted_faces()), (2, want.clone()), "both, and not the plane");
}

/// Fair takes a kept offset as its net too, and leaves a definition to a face it does not change.
#[test]
fn a_kept_offset_is_faired_as_its_net() {
    // a small distance, for a net well inside Fair's size limit
    let off = offset_surface(&dome(), &[0], 0.05, 0.01).unwrap();
    assert!(face_debug(&off, 0).unwrap().offset.is_some(), "kept as an offset");
    let (faired, report) = crate::fair_faces(&off, &[0], &crate::FairOptions::new(1.0, 1, true, 1.0).unwrap()).unwrap();
    assert_eq!(faired.face_count(), 1);
    assert!(report.energy_after <= report.energy_before);
    let changed = net(&faired) != net(&off);
    assert_eq!(face_debug(&faired, 0).unwrap().offset.is_none(), changed, "a plain spline exactly where it changed");
}

/// A Fair too weak to move the net past rounding (a strength of 1e-300) takes no step, so a kept
/// offset is still the offset, with its definition.
#[test]
fn fair_that_takes_no_step_leaves_a_kept_offset_its_definition() {
    let off = offset_surface(&dome(), &[0], 0.05, 0.01).unwrap();
    let was = face_debug(&off, 0).unwrap().offset;
    assert!(was.is_some(), "kept as an offset");
    let (faired, report) = crate::fair_faces(&off, &[0], &crate::FairOptions::new(1e-300, 4, true, 1.0).unwrap()).unwrap();
    assert_eq!((report.steps, report.movement), (0, 0.0));
    assert_eq!(face_debug(&faired, 0).unwrap().offset, was, "the definition goes");
    assert_eq!(net(&faired), net(&off));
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
    let (out, apart) = offset_surface_with(&base, &[0, 1], 2.0, 0.01, OffsetCorners::Extended, OffsetRecord::Definition).unwrap();
    assert!(apart.is_empty(), "joined, nothing moved apart: {apart:?}");
    assert!(out.fitted_faces().is_empty(), "{:?}", out.fitted_faces());
    let creased = (0..2).find(|&f| !is_plane(&out.record().faces[f].surface)).unwrap();
    let info = face_debug(&out, creased).unwrap();
    assert_eq!((info.offset.map(|of| of.distance.abs()), info.proved), (Some(2.0), Some(true)), "{info:?}");
    assert_eq!(offset_surface(&base, &[0, 1], 2.0, 0.01).unwrap().fitted_faces().len(), 1, "face by face it is fitted");

    let l = crate::surfaces::extrude_sheet(&xy, &[vec![line((150.0, 50.0), (100.0, 0.0)), line((100.0, 0.0), (180.0, 0.0))]], 0.0, 30.0).unwrap();
    let both = crate::surfaces::stitch(&[&ridge(12.00002), &l], 0.01).unwrap();
    assert_eq!(both.face_count(), 3);
    let alone = (0..3).find(|&f| !is_plane(&both.record().faces[f].surface)).unwrap();
    let (out, apart) = offset_surface_with(&both, &[0, 1, 2], 2.0, 0.01, OffsetCorners::Extended, OffsetRecord::Definition).unwrap();
    assert!(apart.is_empty(), "{apart:?}");
    let fitted = out.fitted_faces();
    let [(f, tol)] = fitted.as_slice() else { panic!("one fitted face: {fitted:?}") };
    assert!(*tol > 0.0 && *tol <= out.tolerance(), "{tol}");
    let h = out.history().expect("a history");
    assert!(matches!(h.faces[*f].origins.as_slice(), [FaceOrigin::Offset { face, .. }] if *face == alone), "{:?}", h.faces[*f]);
    assert!(!is_plane(&out.record().faces[*f].surface));
}

/// A dome, the creased face of [`a_creased_spline_face_builds_as_before_reported_as_fitted`] and an
/// L of two planes at 45 degrees, all apart, moved by 2 to either side. Leg a is 2 (1 + √2) long, so
/// inside the L its free end (2 + √2, 2 + √2) goes 2 along (1, -1)/√2 to (2 + 2√2, 2): onto leg
/// b's moved plane y = 2. One stitch of all the faces welds the legs there, so they are stitched
/// again in groups and put side by side (#33587); outside the L nothing meets and the one stitch
/// stands. Either way four sheets of one face, the same marks: the dome's offset keeps its
/// definition, unchecked exactly where Certify geometry is off, and the creased face's is
/// fitted (#32919).
#[test]
fn faces_stitched_again_in_groups_keep_their_marks() {
    use crate::history::FaceOrigin;
    use solidcore_record::brep::Surface;
    use solidcore_record::{Plane, Seg2, Vec2};
    let xy = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let end = 2.0 + std::f64::consts::SQRT_2;
    let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
    let l =
        crate::surfaces::extrude_sheet(&xy, &[vec![line((100.0 + end, end), (100.0, 0.0)), line((100.0, 0.0), (110.0, 0.0))]], 0.0, 30.0).unwrap();
    let far = crate::transform_matrix(&dome(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 200., 0., 1.]]).unwrap();
    let base = crate::surfaces::stitch(&[&ridge(12.00002), &far, &l], 0.01).unwrap();
    assert_eq!(base.face_count(), 4);
    let splines: Vec<usize> =
        (0..4).filter(|&f| !matches!(base.record().faces[f].surface, Surface::Plane { .. } | Surface::PlaneThrough { .. })).collect();
    let domed = |f: usize| face_debug(&base, f).unwrap().net.is_some_and(|n| n.points == [4, 4]);
    let (dome, creased) = match splines.as_slice() {
        [a, b] if domed(*a) => (*a, *b),
        [a, b] if domed(*b) => (*b, *a),
        other => panic!("the dome and the creased face: {other:?}"),
    };
    for rigor in [Rigor::Certified, Rigor::Fast] {
        for d in [2.0, -2.0] {
            let out = with_rigor(rigor, || offset_surface(&base, &[0, 1, 2, 3], d, 0.01)).unwrap();
            assert_eq!((out.face_count(), out.shell_count()), (4, 4), "{rigor:?} {d}");
            let h = out.history().expect("a history");
            let of = |source: usize| {
                let from = |f: &usize| matches!(h.faces[*f].origins.as_slice(), [FaceOrigin::Offset { face, .. }] if *face == source);
                (0..4).find(from).unwrap_or_else(|| panic!("{rigor:?} {d}: no offset of face {source}"))
            };
            let fitted: Vec<usize> = out.fitted_faces().into_iter().map(|(f, _)| f).collect();
            assert_eq!(fitted, [of(creased)], "{rigor:?} {d}");
            let kept = face_debug(&out, of(dome)).unwrap();
            assert_eq!(kept.offset.map(|o| o.distance.abs()), Some(2.0), "{rigor:?} {d}");
            assert_eq!(out.unchecked_faces().contains(&of(dome)), rigor == Rigor::Fast, "{rigor:?} {d}: {:?}", out.unchecked_faces());
        }
    }
}

/// A 100 × 60 × 4 block's top (z = 4, facing up) and bottom (z = 0, facing down) and a dome 200
/// away, one body of three sheets, moved by -2: both planes land on z = 2, one exactly on the
/// other. No two of the sheets share an edge, so they come out side by side unsewn: each plane
/// whole, 100 · 60 = 6000 mm² round z = 2, and the dome's offset what `record` asks for, its
/// definition (the dome's 4 × 4 net, 2 off), unchecked exactly where Certify geometry is off, or
/// the net fitted to it as before #32919, named so. Both corner modes give it.
///
/// Two ways lead there. The stitch of the planes alone is refused, and the sheets are offset one
/// by one (`components_apart`, #34218). With the dome beside them the stitch was refused too until
/// #41128: the search for the outside region had nothing but edges with two faces on each other to
/// aim at first, and now it also asks rays at the dome's edges. That stitch joins the planes along
/// edges their sources do not share, so the sheets are put apart after it (`offsets_apart`,
/// #33587). The first way is asked for here with the refusal given, so the marks are checked on
/// both whichever the stitch takes.
#[test]
fn faces_offset_onto_each_other_keep_their_definition() {
    use crate::KernelError;
    let block = crate::box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 4.0)).unwrap();
    let planes = crate::copy_faces(&block, &[Vec3::new(50.0, 30.0, 4.0), Vec3::new(50.0, 30.0, 0.0)]).unwrap();
    let far = crate::transform_matrix(&dome(), [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [200., 0., 0., 1.]]).unwrap();
    let base = crate::surfaces::stitch(&[&planes, &far], 0.01).unwrap();
    assert_eq!((base.face_count(), base.shell_count()), (3, 3));
    let domed = (0..3).find(|&f| face_debug(&base, f).unwrap().net.is_some_and(|n| n.points == [4, 4])).expect("the dome");
    let refused =
        crate::surfaces::offset_faces_as_stitched(&planes, &[0, 1], -2.0, 0.01).expect_err("the stitch refuses the planes alone").to_string();
    assert!(refused.contains("stitch"), "{refused}");
    for rigor in [Rigor::Certified, Rigor::Fast] {
        for record in [OffsetRecord::Definition, OffsetRecord::Net] {
            for corners in [OffsetCorners::Apart, OffsetCorners::Extended] {
                let what = format!("{rigor:?} {corners:?} {record:?}");
                let made = with_rigor(rigor, || offset_surface_with(&base, &[0, 1, 2], -2.0, 0.01, corners, record));
                let (out, apart) = made.unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(apart.is_empty(), "{what}: {apart:?}");
                planes_and_dome_side_by_side(&out, domed, rigor, record, &what);
            }
            let what = format!("{rigor:?} {record:?}, the stitch refused");
            let e = KernelError::Failed("SMLib stitch: SMLib failed (status 1001)".into());
            let made = with_rigor(rigor, || crate::surfaces::components_apart(e, &base, &[0, 1, 2], -2.0, 0.01, record));
            planes_and_dome_side_by_side(&made.unwrap_or_else(|e| panic!("{what}: {e}")), domed, rigor, record, &what);
        }
    }
}

/// `out` is the three sheets of [`faces_offset_onto_each_other_keep_their_definition`] offset, each
/// in a shell of its own, with the marks `rigor` and `record` give the offset of face `domed`.
fn planes_and_dome_side_by_side(out: &Body, domed: usize, rigor: Rigor, record: OffsetRecord, what: &str) {
    use crate::history::FaceOrigin;
    assert_eq!((out.face_count(), out.shell_count()), (3, 3), "{what}");
    let sources: Vec<usize> = out
        .history()
        .expect("a history")
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Offset { operand: 0, face }] => *face,
            o => panic!("{what}: not one offset face: {o:?}"),
        })
        .collect();
    for (f, &source) in sources.iter().enumerate() {
        if source == domed {
            let info = face_debug(out, f).unwrap();
            let kept = info.offset.map(|o| (o.distance.abs(), o.base.points));
            assert_eq!(kept, (record == OffsetRecord::Definition).then_some((2.0, [4, 4])), "{what}");
            if record == OffsetRecord::Definition {
                assert_eq!(out.unchecked_faces().contains(&f), rigor == Rigor::Fast, "{what}: {:?}", out.unchecked_faces());
            }
        } else {
            let (area, at) = out.face_centroid(f).unwrap().expect("a plane's area");
            assert!((area - 6000.0).abs() < 1e-6 && (at.z - 2.0).abs() < 1e-9, "{what}: {area} mm2 at {at:?}");
        }
    }
    // the plain net is fitted and says so, the mark on the dome's own face
    let fitted: Vec<usize> = out.fitted_faces().into_iter().map(|(f, _)| f).collect();
    let want: Vec<usize> = (0..3).filter(|&f| record == OffsetRecord::Net && sources[f] == domed).collect();
    assert_eq!(fitted, want, "{what}");
    let mut each = sources;
    each.sort_unstable();
    assert_eq!(each, [0, 1, 2], "{what}: every face once");
}

/// A moved body still names its fitted face, and its bound is a length that moves with it (#32919):
/// as it was by a rigid move and by a mirror, twice it by a scale of 2 (mirrored too), and three
/// times it by scales of 1, 3 and 0.5 along the axes, rounded up and never down. The creased face's
/// offset alone is moved by mapping its record; beside a cylinder's wall, which no such map keeps,
/// SMLib moves it (but for the rigid move).
#[test]
fn a_moved_fitted_face_keeps_its_mark_and_its_bound_moves_with_it() {
    use crate::placement::{mapped, reflected};
    let alone = offset_surface(&ridge(12.00002), &[0], 2.0, 0.01).unwrap();
    let &[(0, tol)] = alone.fitted_faces().as_slice() else { panic!("one fitted face: {:?}", alone.fitted_faces()) };
    let rod = crate::cylinder(Vec3::new(400.0, 0.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
    let wall = crate::copy_faces(&rod, &[Vec3::new(405.0, 0.0, 5.0)]).unwrap();
    let beside = crate::surfaces::stitch(&[&wall, &alone], 0.01).unwrap();
    assert_eq!((beside.face_count(), beside.fitted_faces().len()), (2, 1));
    let [x, y, z] = alone.record().vertices[0].point;
    let scale = |x: f64, y: f64, z: f64| [[x, 0., 0., 0.], [0., y, 0., 0.], [0., 0., z, 0.], [9., 8., 7., 1.]];
    let turn = [[0., 1., 0., 0.], [-1., 0., 0., 0.], [0., 0., 1., 0.], [9., 8., 7., 1.]];
    for (what, m, grown) in [
        ("a rigid move", turn, 1.0),
        ("a mirror", scale(-1., 1., 1.), 1.0),
        ("a scale of 2", scale(2., 2., 2.), 2.0),
        ("a scale of 2, mirrored", scale(-2., 2., 2.), 2.0),
        ("a scale by axis", scale(1., 3., 0.5), 3.0),
    ] {
        for (which, body) in [("alone", &alone), ("beside a cylinder", &beside)] {
            let exact = mapped(body.record(), &m).is_some() || reflected(body.record(), &m).is_some();
            let expected = which == "alone" && what != "a scale of 2, mirrored";
            assert_eq!(exact, expected, "{what}, {which}: the way it is moved");
            let moved = crate::transform_matrix(body, m).unwrap();
            let at = |i: usize| m[0][i] * x + m[1][i] * y + m[2][i] * z + m[3][i];
            let on = crate::surfaces::nearest_face(&moved, Vec3::new(at(0), at(1), at(2))).unwrap();
            let fitted = moved.fitted_faces();
            let &[(f, bound)] = fitted.as_slice() else { panic!("{what}, {which}: one fitted face: {fitted:?}") };
            assert_eq!(f, on, "{what}, {which}: on the creased face");
            let want = grown * tol;
            let held = if grown == 1.0 { bound == want } else { bound > want && bound <= want * (1.0 + 1e-14) };
            assert!(held, "{what}, {which}: {bound}, not {want}");
            let info = face_debug(&moved, f).unwrap();
            assert_eq!((info.bound, info.proved), (Some(bound), Some(false)), "{what}, {which}");
        }
    }
}

/// What copies a body's faces as they are keeps their fitted marks and bounds (#32919): the body as
/// a surface, as a closed surface for an export and filled again, two of them joined unsewn, and the
/// pieces such a join is cut into.
#[test]
fn a_copy_of_a_bodys_faces_keeps_its_fitted_marks() {
    let marked = |x: f64, tol: f64| {
        let block = crate::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 10.0)).unwrap();
        let top = crate::surfaces::nearest_face(&block, Vec3::new(x + 5.0, 5.0, 10.0)).unwrap();
        block.with_fitted_faces(vec![(top, tol)])
    };
    let on_top = |b: &Body, x: f64| crate::surfaces::nearest_face(b, Vec3::new(x + 5.0, 5.0, 10.0)).unwrap();
    let (one, two) = (marked(0.0, 0.001), marked(50.0, 0.002));
    let sheet = crate::as_surface(&one).unwrap();
    assert!(sheet.is_surface());
    assert_eq!(sheet.fitted_faces(), one.fitted_faces(), "as a surface");
    assert_eq!(crate::fill_closed_shells(&sheet).unwrap().fitted_faces(), one.fitted_faces(), "filled again");
    let closed = one.as_closed_surface().unwrap();
    assert!(closed.is_surface());
    assert_eq!(closed.fitted_faces(), one.fitted_faces(), "as a closed surface");
    let joined = crate::join_apart(&[one, two]).unwrap().unwrap();
    let mut want = vec![(on_top(&joined, 0.0), 0.001), (on_top(&joined, 50.0), 0.002)];
    want.sort_by_key(|&(f, _)| f);
    assert_eq!(joined.fitted_faces(), want, "joined");
    let pieces = joined.parts(&[vec![0], vec![1]]).unwrap();
    let mut bounds = Vec::new();
    for piece in &pieces {
        let fitted = piece.fitted_faces();
        let &[(f, tol)] = fitted.as_slice() else { panic!("one fitted face a piece: {fitted:?}") };
        assert_eq!(f, on_top(piece, if tol == 0.001 { 0.0 } else { 50.0 }), "its own top");
        bounds.push(tol);
    }
    bounds.sort_by(f64::total_cmp);
    assert_eq!(bounds, [0.001, 0.002], "each piece its own");
}

/// A face that keeps its offset counts as the spline face its net is, wherever a face's kind is
/// asked: the dome moved 2 is labelled as the same offset held as a net alone, and no analytic
/// surface is found on either. A flat net moved 2 is flat, on the plane 2 up, as its plain offset
/// is. A round keeps its own kind: its net only draws it.
#[test]
fn a_kept_offset_counts_as_its_net() {
    use crate::surface_kind::{FaceLabel, FaceSurfaceKind, face_label, face_surface_kind};
    let kinds = |b: &Body| (face_label(b, 0), face_surface_kind(b, 0));
    let kept = offset_surface(&dome(), &[0], 2.0, 0.01).unwrap();
    assert!(kept.record().faces[0].keeps_offset());
    assert_eq!(kinds(&kept), (FaceLabel::Spline, FaceSurfaceKind::Spline));
    assert_eq!(kinds(&kept), kinds(&plain_offset(&dome(), &[0], 2.0, 0.01).unwrap()));

    let points: Vec<Vec3> = (0..16).map(|k| Vec3::new(10.0 * f64::from(k % 4), 10.0 * f64::from(k / 4), 1.0)).collect();
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let net = NurbsSurface::new([3, 3], [knots.clone(), knots], &points, &[1.0; 16]).unwrap();
    let flat = crate::surfaces::tensor_sheet(&net).unwrap();
    let up = offset_surface(&flat, &[0], 2.0, 0.01).unwrap();
    assert!(up.record().faces[0].keeps_offset());
    let plain = plain_offset(&flat, &[0], 2.0, 0.01).unwrap();
    for (what, body) in [("kept", &up), ("plain", &plain)] {
        let plane = body.planar_face(0).unwrap_or_else(|| panic!("{what}: flat"));
        let normal = plane.normal();
        assert!((plane.origin.z - 1.0).abs() > 2.0 - 1e-9 && normal.z.abs() > 1.0 - 1e-9, "{what}: {plane:?}");
    }

    let rod = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let rounded = crate::fillet(&rod, &[Vec3::new(5.0, 0.0, 10.0)], 2.0).unwrap();
    for face in &rounded.record().faces {
        assert!(!face.keeps_offset() && face.modelled() == &face.surface);
    }
}

/// A torus held as a spline is one still where its offset is kept (#38605's reading, of the net that
/// stands for the offset): the side of a barrel, an arc of radius 24 about a point 10 past the axis,
/// turned half round it and moved 1 to either side. The arcs of 25 and 23 about the same point make
/// the tori of tube radius 25 and 23 about the ring of radius 10, read from across the axis, so -10.
#[test]
fn a_kept_offset_of_a_torus_is_a_torus() {
    use crate::surface_kind::{FaceSurface, face_surface};
    use solidcore_record::{Plane, Seg2, Vec2};
    let (centre, angle) = (Vec2::new(-10.0, 13.0), (13.0_f64 / 24.0).det_asin());
    let chain = vec![vec![Seg2::Arc { center: centre, radius: 24.0, start: -angle, sweep: 2.0 * angle }]];
    let side = crate::surfaces::revolve_sheet(&Plane::XY, &chain, Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, std::f64::consts::PI).unwrap();
    let mut tubes = Vec::new();
    for d in [1.0, -1.0] {
        let kept = offset_surface(&side, &[0], d, 0.01).unwrap();
        assert!(kept.record().faces[0].keeps_offset(), "{d}");
        let found = face_surface(&kept, 0);
        let Some(FaceSurface::Torus { center, axis, major, minor }) = found else { panic!("{d}: a torus: {found:?}") };
        assert!((major + 10.0).abs() < 1e-3 && center.dist(Vec3::new(0.0, 13.0, 0.0)) < 1e-3, "{d}: {major} about {center:?}");
        assert!(axis.vec().y.abs() > 1.0 - 1e-6, "{d}: {axis:?}");
        tubes.push(minor);
    }
    tubes.sort_by(f64::total_cmp);
    assert!((tubes[0] - 23.0).abs() < 1e-3 && (tubes[1] - 25.0).abs() < 1e-3, "{tubes:?}");
}

/// The seam of a kept offset gives way to the rims it ends on, as any seam does (#41013): a closed
/// quartic from (0, 0) round (12, 0) and back, smooth where it closes, is extruded 10 and moved 0.5,
/// one face each time, which meets itself at an upright line. Picked at either end of that line, as
/// Ruled Surface, Surface Patch and Surface Extend pick, the edge is the rim there.
#[test]
fn a_kept_offsets_seam_gives_way_to_its_rims() {
    use crate::smooth_edges::runs_down_its_face;
    use crate::surfaces::nearest_rim_edge;
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcore_record::{Plane, Seg2, Vec2};
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    for (at, (x, y)) in p.iter_mut().zip([(0.0, 0.0), (0.0, -5.0), (12.0, 0.0), (0.0, 5.0), (0.0, 0.0)]) {
        *at = Vec2::new(x, y);
    }
    let tube = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Bezier { n: 4, p }]], 0.0, 10.0).unwrap();
    let kept = offset_surface(&tube, &[0], 0.5, 0.01).unwrap();
    assert!(kept.face_count() == 1 && kept.record().faces[0].keeps_offset());
    for (what, body) in [("source", &tube), ("kept", &kept)] {
        let record = body.record();
        let seams: Vec<usize> = (0..record.edges.len()).filter(|&e| record.edges[e].uses.len() == 2).collect();
        let [seam] = seams[..] else { panic!("{what}: one upright line: {seams:?}") };
        assert!(runs_down_its_face(record, seam), "{what}");
        let edge = &record.edges[seam];
        let line = ExactCurve::read(edge.parameters()).unwrap();
        for t in edge.interval {
            let end = line.point(t).unwrap();
            let taken = nearest_rim_edge(record, end, body.size() * 0.05).map(|(_, e)| e);
            assert!(taken.is_some_and(|e| e != seam), "{what} at {end:?}: {taken:?}");
        }
    }
}

/// The two halves of a turned face, offset, are two faces, as in every release: the profile of
/// [`a_turned_spline_keeps_its_offset_as_its_definition`] turned 0-90 and 90-180 degrees about x,
/// sewn along the edge they share and moved 0.5, each half kept as its offset. A pick of one half
/// takes that half alone, so Delete Face can take it, and the edge between them shows, as on the
/// same offset held as a net for each half (0.75.0's). The face they were offset from is one, as is
/// each side Thicken gives it, there too.
#[test]
fn the_offset_halves_of_a_turned_face_stay_two_faces() {
    use solidcore_record::{Plane, Seg2, Vec2};
    let mut p = [Vec2::ZERO; solidcore_record::MAX_BEZIER_CTRL];
    for (at, (x, y)) in p.iter_mut().zip([(-10.0, 2.0), (-10.0, 4.0), (-5.0, 6.0), (5.0, 6.0), (10.0, 4.0), (10.0, 2.0)]) {
        *at = Vec2::new(x, y);
    }
    let chain = vec![vec![Seg2::Bezier { n: 5, p }]];
    let quarter = std::f64::consts::FRAC_PI_2;
    let turned = |from: f64| crate::surfaces::revolve_sheet(&Plane::XY, &chain, Vec2::ZERO, Vec2::new(1.0, 0.0), from, quarter).unwrap();
    let halves = crate::surfaces::stitch(&[&turned(0.0), &turned(quarter)], 0.01).unwrap();
    assert_eq!(halves.face_count(), 2);
    let kept = offset_surface(&halves, &[0, 1], 0.5, 0.01).unwrap();
    assert!(kept.record().faces.len() == 2 && kept.record().faces.iter().all(|f| f.keeps_offset()));
    let plain = plain_offset(&halves, &[0, 1], 0.5, 0.01).unwrap();
    let mesh = solidcraft_geom::Mesh::default();
    for (what, body, one) in [("source", &halves, true), ("kept", &kept, false), ("plain", &plain, false)] {
        let mut same = crate::with_same_surface(body, &[0]);
        same.sort_unstable();
        assert_eq!(same, if one { vec![0, 1] } else { vec![0] }, "{what}: the faces a pick of one half takes");
        let uses = |e: usize| body.record().edges[e].uses.len();
        let shared: Vec<usize> = (0..body.record().edges.len()).filter(|&e| uses(e) == 2).collect();
        assert_eq!(shared.len(), 1, "{what}");
        let seams: Vec<usize> = crate::seam_flags(body, &mesh).iter().enumerate().filter_map(|(e, s)| s.then_some(e)).collect();
        assert_eq!(seams, if one { shared.clone() } else { vec![] }, "{what}: the edge between the halves");
        // The rims' quarter circles, two on each side of that edge: they end on it.
        let ends = body.record().edges[shared[0]].vertices;
        let rims: Vec<usize> =
            (0..body.record().edges.len()).filter(|&e| e != shared[0] && body.record().edges[e].vertices.iter().any(|v| ends.contains(v))).collect();
        assert_eq!(rims.len(), 4, "{what}");
        for e in rims {
            assert_eq!(crate::topo::whole_rim(body, e).len(), if one { 2 } else { 1 }, "{what}: the rim edge {e} is part of");
        }
        assert_eq!(measure(body).unwrap().merged.faces, if one { 1 } else { 2 }, "{what}: the faces counted");
    }
    let left = crate::surfaces::remove_faces(&kept, &[0]).unwrap();
    assert!(left.face_count() == 1 && left.record().faces[0].keeps_offset(), "the other half is left, with its offset");
    let slab = crate::thicken(&halves, 0.5, false).unwrap();
    let splines: Vec<usize> = (0..slab.face_count()).filter(|&f| crate::surface_kind::face_label(&slab, f) == crate::FaceLabel::Spline).collect();
    assert_eq!(splines.len(), 4, "two halves on each side");
    for f in splines {
        assert_eq!(crate::with_same_surface(&slab, &[f]).len(), 2, "Thicken's face {f}");
    }
}

/// A sheet that keeps its offset ends inside a block: Split Body carries it on, on its net, as it
/// does the same offset held as a net alone. The dome's rim moved 2 is within [-2, 32]², so it ends
/// inside a block over [-10, 40]²; both cuts give two pieces of the same volumes, which make up
/// the block. Within the scope a feature saved before that is built in, it is taken as it reaches: it
/// cuts nothing off, and the scope says that it was left so; the net alone is carried on there too.
#[test]
fn a_kept_offset_that_ends_inside_a_block_cuts_as_its_net_does() {
    use crate::splitface::SplitTool;
    let block = crate::box_solid(Vec3::new(-10.0, -10.0, -20.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let cut = |sheet: &Body| {
        let parts = crate::splitface::split_body(&block, &SplitTool::Face { body: sheet, face: 0 }).unwrap();
        let mut volumes: Vec<f64> = parts.iter().map(|p| measure(p).unwrap().volume).collect();
        volumes.sort_by(f64::total_cmp);
        volumes
    };
    let kept = offset_surface(&dome(), &[0], 2.0, 0.01).unwrap();
    assert!(kept.record().faces[0].keeps_offset());
    let plain = plain_offset(&dome(), &[0], 2.0, 0.01).unwrap();
    let (now, was) = (cut(&kept), cut(&plain));
    assert_eq!((now.len(), was.len()), (2, 2));
    assert!(now.iter().zip(&was).all(|(a, b)| (a - b).abs() < 1e-4 * b), "{now:?}, {was:?} by the net alone");
    assert!((now.iter().sum::<f64>() - 100_000.0).abs() < 1e-3, "{now:?}");

    {
        let scope = crate::offset_tools_as_reached_scope(true);
        assert_eq!(cut(&plain), was);
        assert!(!scope.left_one(), "a net is no kept offset");
        let parts = crate::splitface::split_body(&block, &SplitTool::Face { body: &kept, face: 0 });
        assert!(!parts.is_ok_and(|p| p.len() > 1) && scope.left_one());

        let dropped = crate::offset_tools_as_reached_scope(true);
        assert!(!dropped.left_one(), "a scope counts its own");
        let _ = crate::splitface::split_body(&block, &SplitTool::Face { body: &kept, face: 0 });
        assert!(dropped.left_one());
        dropped.forget();
        let outer = crate::offset_tools_as_reached_scope(true);
        {
            let dropped = crate::offset_tools_as_reached_scope(true);
            let _ = crate::splitface::split_body(&block, &SplitTool::Face { body: &kept, face: 0 });
            dropped.forget();
        }
        assert!(!outer.left_one(), "what a dropped build left is taken back");
    }
    assert_eq!(cut(&kept), now, "the scope is over");
}

/// Two walls 10 high that face each other over the parabolas x = ±(3.5 + s²/32), y = s, for s from
/// -20 to 20, all of it turned about z by the angle with cosine 0.8 and sine 0.6, so that the boxes
/// of the two overlap wherever they stand: one body, unsewn.
fn facing_parabolas() -> Body {
    let wall = |side: f64| {
        // the parabola's Bezier points (16, 20), (-9, 0), (16, -20) as a cubic's; the wall at +x runs
        // down y and the one at -x up it, so that each faces the other
        let profile = [(16.0, 20.0), (-2.0 / 3.0, 20.0 / 3.0), (-2.0 / 3.0, -20.0 / 3.0), (16.0, -20.0)];
        let at = |(x, y): (f64, f64), z: f64| {
            let (x, y) = (side * x, side * y);
            Vec3::new(0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y, z)
        };
        let points: Vec<Vec3> = [0.0, 10.0].iter().flat_map(|&z| profile.iter().map(move |&p| at(p, z))).collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let n = NurbsSurface::new([3, 1], [u, vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 8]).unwrap();
        crate::surfaces::tensor_sheet(&n).unwrap()
    };
    let both = crate::surfaces::stitch(&[&wall(1.0), &wall(-1.0)], 0.01).unwrap();
    assert_eq!(both.face_count(), 2);
    both
}

/// The crossing of two offsets (#40106) is found where both keep their definition, as where they are
/// the nets a Surface Offset saved before #32919 gets. Moved toward each other by 10, the point s of
/// [`facing_parabolas`]' wall comes to 3.5 + s²/32 - 10 / √(1 + (s/16)²) from the middle plane: 0 at
/// s = ±12, where the root is 5/4 (3.5 + 4.5 - 8). The offsets cross there, at ±(12 + 10 · 0.6) = ±18
/// along that plane. By 3.4 they stay 0.2 apart at s = 0, their nearest, with their boxes overlapping:
/// nothing crosses. So with "Certify geometry" on and off, the corners joined and moved apart.
#[test]
fn offsets_that_keep_their_definition_cross_where_the_exact_ones_do() {
    let walls = facing_parabolas();
    for rigor in [Rigor::Certified, Rigor::Fast] {
        for corners in [OffsetCorners::Extended, OffsetCorners::Apart] {
            for record in [OffsetRecord::Definition, OffsetRecord::Net] {
                let which = format!("{rigor:?}, {corners:?}, {record:?}");
                let moved = |d: f64| {
                    with_rigor(rigor, || {
                        let (out, notes) = offset_surface_with(&walls, &[0, 1], d, 0.01, corners, record).unwrap();
                        assert!(out.face_count() == 2 && notes.is_empty(), "{which}, by {d}: {notes:?}");
                        for face in 0..2 {
                            let kept = face_debug(&out, face).unwrap().offset.is_some();
                            assert_eq!(kept, record == OffsetRecord::Definition, "{which}, by {d}: face {face}");
                        }
                        offsets_that_cross(&walls, &out).unwrap()
                    })
                };
                let cross = moved(10.0).unwrap_or_else(|| panic!("{which}: they cross"));
                assert_eq!(cross.faces, [0, 1], "{which}");
                // the place, turned back
                let (x, y) = (0.8 * cross.at.x + 0.6 * cross.at.y, 0.8 * cross.at.y - 0.6 * cross.at.x);
                assert!(x.abs() < 0.02 && (y.abs() - 18.0).abs() < 0.02, "{which}: {cross:?}");
                assert!(cross.at.z > 0.0 && cross.at.z < 10.0, "{which}: {cross:?}");
                assert_eq!(moved(3.4), None, "{which}: they stay clear");
            }
        }
    }
}
