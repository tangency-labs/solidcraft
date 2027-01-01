//! Rounds and chamfers of bodies scx holds, and the two questions the app asks of an edge before one.

use solidcraft_kernel_api::history::FaceProv;
use solidcraft_kernel_api::{BlendChoices, ChamferSide, FilletOverflow, FilletTurn, FirstFace, HeldCurveKind, Place};

use super::*;

/// The middle of the edge of [`BOX`] between its top and its side at x = 11.
const TOP_EDGE: Vec3 = Vec3::new(11.0, 12.0, 33.0);
/// The middle of its upright edge at (11, 22).
const UPRIGHT: Vec3 = Vec3::new(11.0, 22.0, 18.0);

fn rounded(body: &dyn HeldBody, edges: &[Vec3], radii: &[f64], choices: BlendChoices) -> Result<Arc<dyn HeldBody>, BackendError> {
    ScxKernel.fillet_each(body, edges, radii, FilletTurn::Mitre, &choices).expect("scx takes it")
}

fn sides(body: &dyn HeldBody, edge: Vec3, first: FirstFace) -> Result<Arc<dyn HeldBody>, BackendError> {
    ScxKernel.chamfer_sides_carrying_face(body, &[edge], 2.0, ChamferSide::Distance(3.0), first, &BlendChoices::default()).expect("scx takes it")
}

/// The radii of the cylinders of `body`, smallest first.
fn radii(body: &dyn HeldBody) -> Vec<f64> {
    let mut all: Vec<f64> = model(body)
        .surfaces
        .iter()
        .filter_map(|s| if let SurfaceCarrier::Cylinder { radius, .. } = s.carrier { Some(radius) } else { None })
        .collect();
    all.sort_by(f64::total_cmp);
    all
}

/// A round is traced to its edge, and every face of the box to itself.
#[test]
fn a_round_comes_from_its_edge() {
    let body = made(BOX);
    let round = rounded(&*body, &[TOP_EDGE], &[2.0], BlendChoices::default()).unwrap();
    let history = round.history().unwrap().unwrap();
    let new = |(_, prov): &&(u64, FaceProv)| matches!(prov.origins[..], [FaceOrigin::Edge { operand: 0, .. }]) && prov.change == Change::Generated;
    assert_eq!(history.faces.iter().filter(new).count(), 1, "{:?}", history.faces);
    let old = |(_, prov): &&(u64, FaceProv)| matches!(prov.origins[..], [FaceOrigin::Face { operand: 0, .. }]);
    assert_eq!(history.faces.iter().filter(old).count(), 6, "{:?}", history.faces);
    assert_eq!(radii(&*round), [2.0]);
    assert!(round.notes().is_empty(), "{:?}", round.notes());
}

/// Each edge has its own radius, and of two picks of one edge the last one's holds.
#[test]
fn each_edge_has_its_own_radius() {
    let body = made(BOX);
    let other = v(1.0, 12.0, 33.0);
    let round = rounded(&*body, &[TOP_EDGE, other, TOP_EDGE], &[2.0, 3.0, 1.0], BlendChoices::default()).unwrap();
    assert_eq!(radii(&*round), [1.0, 3.0]);
    assert!(matches!(rounded(&*body, &[TOP_EDGE], &[1.0, 2.0], BlendChoices::default()), Err(BackendError::Invalid(_))));
}

/// Sizes and picks that solidcore refuses are refused, each by its own reason.
#[test]
fn a_size_or_a_pick_that_is_none_is_refused() {
    let body = made(BOX);
    for size in [0.0, -1.0, 1e-9, 1e7, f64::NAN, f64::INFINITY] {
        let e = rounded(&*body, &[TOP_EDGE], &[size], BlendChoices::default()).unwrap_err();
        assert!(matches!(&e, BackendError::Invalid(why) if why.contains("size")), "{size}: {e:?}");
    }
    let e = rounded(&*body, &[], &[], BlendChoices::default()).unwrap_err();
    assert!(matches!(&e, BackendError::Invalid(why) if why.contains("edges")), "{e:?}");
    for angle in [0.0, 4.0, f64::NAN] {
        let cut = ScxKernel.chamfer_sides(&*body, &[TOP_EDGE], 1.0, ChamferSide::Angle(angle), false, &BlendChoices::default()).unwrap();
        assert!(matches!(&cut, Err(BackendError::Invalid(why)) if why.contains("angle")), "{angle}: {cut:?}");
    }
}

/// The choice scx doesn't build is refused by name, and no other shape is built for it.
#[test]
fn a_choice_scx_does_not_build_is_refused() {
    let choices = BlendChoices { overflow: FilletOverflow::RideEdges, ..BlendChoices::default() };
    let e = rounded(&*made(BOX), &[TOP_EDGE], &[2.0], choices).unwrap_err();
    assert!(matches!(e, BackendError::Unsupported(_)), "{e:?}");
}

/// Where a chamfer's two distances go: the first along the face that leans most the way asked. Of two
/// that lean alike it is the first one scx names, and the other with `flip`; along a direction of its own
/// that is refused, as the wrong one would be another shape.
#[test]
fn the_first_distance_runs_along_the_face_asked() {
    let body = made(BOX);
    let cut = |first| corners(&*sides(&*body, TOP_EDGE, first).unwrap());
    let has = |corners: &[[f64; 3]], x: f64, z: f64| corners.iter().any(|c| (c[0] - x).abs() < 1e-9 && (c[2] - z).abs() < 1e-9);
    let up = cut(FirstFace::default());
    assert!(has(&up, 9.0, 33.0) && has(&up, 11.0, 30.0), "{up:?}");
    for first in [FirstFace { flip: true, ..FirstFace::default() }, FirstFace { along: Some(Vec3::X), ..FirstFace::default() }] {
        let side = cut(first);
        assert!(has(&side, 8.0, 33.0) && has(&side, 11.0, 31.0), "{first:?}: {side:?}");
    }
    // At the corner (11, 22), what the chamfer leaves of the two sides.
    let ends = |flip| {
        let at = corners(&*sides(&*body, UPRIGHT, FirstFace { flip, ..FirstFace::default() }).unwrap());
        (has_at(&at, 9.0, 22.0) && has_at(&at, 11.0, 19.0), has_at(&at, 8.0, 22.0) && has_at(&at, 11.0, 20.0))
    };
    assert!(
        matches!((ends(false), ends(true)), ((true, false), (false, true)) | ((false, true), (true, false))),
        "{:?} {:?}",
        ends(false),
        ends(true)
    );
    let e = sides(&*body, UPRIGHT, FirstFace { along: Some(Vec3::Z), ..FirstFace::default() }).unwrap_err();
    assert!(matches!(&e, BackendError::Failed(why) if why.contains("lean alike")), "{e:?}");
}

/// Round an enclosed hollow solidcore doesn't take the first of scx's two faces, so a chamfer of two
/// distances is refused there where both lean alike, and built where one leans more.
#[test]
fn in_a_hollow_the_first_distance_needs_a_face_that_leans_more() {
    let inner = Primitive::Box { a: v(4.0, 7.0, 8.0), b: v(8.0, 17.0, 28.0) };
    let body = combined(BOX, inner, BoolOp::Cut).unwrap().unwrap();
    let e = sides(&*body, v(4.0, 7.0, 18.0), FirstFace::default()).unwrap_err();
    assert!(matches!(&e, BackendError::Failed(why) if why.contains("lean alike")), "{e:?}");
    sides(&*body, v(4.0, 12.0, 28.0), FirstFace::default()).unwrap();
}

/// A chamfer whose plane touches an enclosed hollow along its edge, and nothing more, is refused with the
/// place: scx keeps that edge as a line in the chamfer's face, which solidcore can't read. One a little
/// smaller leaves the hollow alone, and one a little larger opens it.
#[test]
fn a_chamfer_that_only_touches_a_hollow_is_refused() {
    let inner = Primitive::Box { a: v(4.0, 7.0, 8.0), b: v(8.0, 17.0, 28.0) };
    let body = combined(BOX, inner, BoolOp::Cut).unwrap().unwrap();
    let cut = |distance| ScxKernel.chamfer(&*body, &[UPRIGHT], distance, &BlendChoices::default()).expect("scx takes it");
    let BackendError::Located { error, at } = cut(8.0).unwrap_err() else { panic!("no place") };
    assert!(matches!(&*error, BackendError::Failed(why) if why.contains("only touches")), "{error:?}");
    assert!(
        matches!(at[..], [Place { point: Some(p), edge: None, .. }] if [p.x - 8.0, p.y - 17.0, p.z - 18.0].iter().all(|d| d.abs() < 1e-6)),
        "{at:?}"
    );
    for (distance, regions) in [(7.9, 3), (8.1, 2)] {
        assert_eq!(cut(distance).unwrap().topology().unwrap().unwrap().regions.len(), regions, "{distance}");
    }
}

/// A round at the end of a mitre of two earlier rounds is refused with the place, as solidcore makes that
/// corner anew from all three. One at the end of a single earlier round is built, and so is one at the other
/// end of the box.
#[test]
fn a_round_where_earlier_rounds_meet_is_refused() {
    let (body, beside) = (made(BOX), v(6.0, 22.0, 33.0));
    let two = rounded(&*body, &[TOP_EDGE, beside], &[2.0, 2.0], BlendChoices::default()).unwrap();
    for radius in [1.0, 2.0, 3.0] {
        let e = rounded(&*two, &[UPRIGHT], &[radius], BlendChoices::default()).unwrap_err();
        let BackendError::Located { error, at } = e else { panic!("{radius}: {e:?}") };
        assert!(matches!(&*error, BackendError::Failed(why) if why.contains("earlier rounds meet")), "{error:?}");
        assert!(matches!(at[..], [Place { edge: Some(_), .. }]), "{at:?}");
        let gone = ScxKernel.fillet_removing(&*two, &[UPRIGHT], radius, FilletTurn::Mitre, &BlendChoices::default()).expect("scx takes it");
        assert!(gone.is_err(), "{radius}");
    }
    rounded(&*two, &[v(1.0, 2.0, 18.0)], &[1.0], BlendChoices::default()).unwrap();
    let one = rounded(&*body, &[TOP_EDGE], &[2.0], BlendChoices::default()).unwrap();
    rounded(&*one, &[UPRIGHT], &[1.0], BlendChoices::default()).unwrap();
}

/// The same at a corner that goes inwards, and where the two earlier radii differ: the larger round cuts the
/// wall beside the smaller one in a sharp arc there, and only the smaller one ends smoothly.
#[test]
fn a_round_at_any_corner_of_earlier_rounds_is_refused() {
    let refused = |body: &dyn HeldBody, at: Vec3, radius: f64| {
        let e = rounded(body, &[at], &[radius], BlendChoices::default()).unwrap_err();
        assert!(matches!(e.kind(), BackendError::Failed(why) if why.contains("earlier rounds meet")), "{at:?} {radius}: {e:?}");
    };
    let cube = Primitive::Box { a: Vec3::ZERO, b: v(20.0, 20.0, 20.0) };
    let notched = combined(cube, Primitive::Box { a: v(10.0, 10.0, -1.0), b: v(21.0, 21.0, 21.0) }, BoolOp::Cut).unwrap().unwrap();
    let two = rounded(&*notched, &[v(10.0, 15.0, 20.0), v(15.0, 10.0, 20.0)], &[2.0, 2.0], BlendChoices::default()).unwrap();
    for radius in [1.0, 2.0, 3.0] {
        refused(&*two, v(10.0, 10.0, 9.0), radius);
    }
    let uneven = rounded(&*made(cube), &[v(20.0, 10.0, 20.0), v(10.0, 20.0, 20.0)], &[2.0, 4.0], BlendChoices::default()).unwrap();
    let (sin, cos) = 15.0_f64.to_radians().sin_cos();
    refused(&*uneven, v(20.0, 16.0 + 4.0 * cos, 16.0 + 4.0 * sin), 1.0);
}

/// The edges between a shaft's wall and a flat on it: both faces lean alike, and the first distance goes by the
/// way the wall was swept. It is on the shaft at one end of the flat and on the flat at the other, and the other
/// way round for a shaft that was drawn downward and with `flip`. The expected sides are solidcore's in
/// SolidCraft 0.77.0, as brett19 measured them.
#[test]
fn beside_a_shafts_wall_the_first_distance_goes_by_its_axis() {
    for (base, axis, at_right) in [(Vec3::ZERO, Vec3::Z, 3.0), (v(0.0, 0.0, 20.0), -Vec3::Z, 1.0)] {
        let shaft = Primitive::Cylinder { base, axis, radius: 10.0, height: 20.0 };
        let body = combined(shaft, Primitive::Box { a: v(-20.0, -20.0, -1.0), b: v(20.0, -6.0, 21.0) }, BoolOp::Cut).unwrap().unwrap();
        for (x, on_the_flat) in [(8.0, at_right), (-8.0, 4.0 - at_right)] {
            for flip in [false, true] {
                let made = ScxKernel
                    .chamfer_sides(&*body, &[v(x, -6.0, 10.0)], 1.0, ChamferSide::Distance(3.0), flip, &BlendChoices::default())
                    .expect("scx takes it")
                    .unwrap();
                let want = if flip { 4.0 - on_the_flat } else { on_the_flat };
                let at = corners(&*made);
                assert!(has_at(&at, x - want * x.signum(), -6.0), "{axis:?} {x} flip {flip}: {at:?}");
            }
        }
    }
}

/// A round of half the rod's radius is part of a torus that touches its own axis. scx doesn't write that
/// surface in the neutral model yet, so the round is refused, and no body comes out that nothing could show.
#[test]
fn a_round_that_can_not_be_handed_on_is_refused() {
    let rod = made(Primitive::Cylinder { base: Vec3::ZERO, axis: Vec3::Z, radius: 4.0, height: 15.0 });
    let rim = v(4.0, 0.0, 15.0);
    let e = rounded(&*rod, &[rim], &[2.0], BlendChoices::default()).unwrap_err();
    assert!(matches!(e.kind(), BackendError::Unsupported(_)), "{e:?}");
    assert!(rounded(&*rod, &[rim], &[1.5], BlendChoices::default()).unwrap().to_neutral().unwrap().is_ok());
}

/// Whether one of `corners` is at `x`, `y`, at any height.
fn has_at(corners: &[[f64; 3]], x: f64, y: f64) -> bool {
    corners.iter().any(|c| (c[0] - x).abs() < 1e-9 && (c[1] - y).abs() < 1e-9)
}

/// A blend with no room is too large, and where scx names a size that builds, it does build.
#[test]
fn a_blend_with_no_room_is_too_large() {
    let body = made(BOX);
    let e = rounded(&*body, &[TOP_EDGE], &[500.0], BlendChoices::default()).unwrap_err().into_kind();
    let BackendError::TooLarge { why, largest } = e else { panic!("{e:?}") };
    assert!(why.starts_with("the fillet is larger than the faces beside its edges allow"), "{why}");
    assert!(!why.contains("(row "), "{why}");
    if let Some(fits) = largest {
        rounded(&*body, &[TOP_EDGE], &[fits], BlendChoices::default()).unwrap_or_else(|e| panic!("{fits}: {e}"));
    }
}

/// The normal of a face at a point of it, out of the material: none off the face, and refused at a
/// point where the face has none.
#[test]
fn a_face_has_its_normal_at_its_own_points() {
    let body = made(BOX);
    let edge = body.topology().unwrap().unwrap();
    let normals: Vec<[f64; 3]> = edge.faces.iter().filter_map(|f| body.face_normal_at(f.id, [11.0, 12.0, 20.0]).unwrap().unwrap()).collect();
    assert_eq!(normals, [[1.0, 0.0, 0.0]]);
    assert!(matches!(body.face_normal_at(99, [11.0, 12.0, 20.0]).unwrap(), Err(BackendError::Invalid(_))));
}

/// The curve of each edge runs from its start to its end, and a rim says what circle it is.
#[test]
fn an_edge_has_its_curve() {
    for body in [made(BOX), made(CYLINDER)] {
        let (at, m) = (body.topology().unwrap().unwrap(), model(&*body));
        let corner = |p: [f64; 3]| m.vertices.iter().any(|w| w.point.iter().zip(p).all(|(a, b)| (a - b).abs() <= ROUNDING));
        for edge in &at.edges {
            let curve = body.edge_curve(edge.id).unwrap().unwrap();
            let [start, end] = curve.interval();
            assert!(start < end && corner(curve.point(start).unwrap()) && corner(curve.point(end).unwrap()), "{curve:?}");
            assert_eq!(curve.point(f64::NAN), None);
            let along = curve.tangent(0.5 * (start + end)).unwrap();
            assert!((along.iter().map(|c| c * c).sum::<f64>() - 1.0).abs() <= ROUNDING, "{along:?}");
        }
    }
    let rod = made(CYLINDER);
    let edges = rod.topology().unwrap().unwrap().edges;
    let mut heights = Vec::new();
    for edge in edges {
        if let HeldCurveKind::Circle { center, axis, radius, span } = rod.edge_curve(edge.id).unwrap().unwrap().kind() {
            assert_eq!((center[0], center[1], radius), (1.0, 2.0, 4.0));
            assert!((axis[2].abs() - 1.0).abs() <= ROUNDING && (span - std::f64::consts::TAU).abs() <= ROUNDING);
            heights.push(center[2]);
        }
    }
    heights.sort_by(f64::total_cmp);
    assert_eq!(heights, [3.0, 8.0]);
}
