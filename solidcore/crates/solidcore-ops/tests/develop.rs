//! `solidcore_ops::develop`: faces laid flat, against closed forms.
#![allow(
    missing_docs,
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::PI;

use cad_geom::profile::Seg2Geom;

use solidcore::develop::DevelopFailure;
use solidcore_ops::datum::face_foot_and_normal;
use solidcore_ops::develop::{chart_jacobian, chart_param, chart_point, flatten_curves};
use solidcore_ops::develop::{flatten, flatten_faces, DevelopRefusal, Flat, FlatEdge, Placement};
use solidcore_ops::develop::{flatten_drawn, flatten_onto, Drawn, DrawnEdge, Onto};
use solidcore_ops::develop::{fold, fold_point, fold_sew, Development};
use solidcore_ops::develop::{tangent_cylinder, tangent_plane, AxisSide};
use solidcore_ops::label::form_turns;
use solidcore_ops::prism::region_area;
use solidcore_ops::CheckLevel;
use solidcore_ops::{make_box, make_cone, make_cylinder, make_sphere, Error};
use solidcore_record::brep::{Brep, Curve, Frame, Loop, Shell, Surface};
use solidcore_record::Seg2;
use solidcore_record::{Loop2, Region2, Vec2};

fn record(b: &solidcore_ops::Body) -> Brep {
    b.to_record().unwrap().0
}

fn face_where(r: &Brep, pred: impl Fn(&Surface) -> bool) -> usize {
    r.faces.iter().position(|f| pred(&f.surface)).unwrap()
}

/// The signed area of a flat's first loop of lines and arcs, and its proved bound.
fn area(flat: &Flat) -> (f64, f64) {
    let segs = flat.loops[0]
        .iter()
        .map(|e| match e {
            FlatEdge::Seg { seg, .. } => *seg,
            other => panic!("not a line or an arc: {other:?}"),
        })
        .collect();
    let a = region_area(&Region2 {
        outer: Loop2 { segs },
        holes: vec![],
    })
    .unwrap();
    (a.value, a.bound)
}

/// A cylinder's wall laid flat at a depth is the rectangle of its neutral circumference by its height.
#[test]
fn a_cylinder_wall_lies_flat_at_its_neutral_radius() {
    let r = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    for (depth, radius) in [(0.0, 10.0), (0.5, 10.5), (-2.0, 8.0)] {
        let flat = flatten(&r, face, depth, 1e-6).unwrap();
        assert_eq!(flat.loops.len(), 1);
        assert_eq!(flat.loops[0].len(), 4);
        let want = 2.0 * PI * radius * 20.0;
        let (got, bound) = area(&flat);
        assert!(
            (got - want).abs() <= bound + 1e-12 * want,
            "depth {depth}: {got} vs {want}"
        );
        assert!(flat.bound <= 1e-12, "{}", flat.bound);
        assert_eq!(flat.development.depth, depth);
        assert_eq!(flat.development.placement, Placement::IDENTITY);
        assert!(!flat.development.mirrored);
    }
}

/// A box's face lies flat as itself, whatever the depth: a plane's chart does not depend on it.
#[test]
fn a_plane_face_lies_flat_as_itself() {
    let r = record(&make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap());
    for depth in [0.0, 3.0] {
        let (got, bound) = area(&flatten(&r, 0, depth, 1e-6).unwrap());
        assert!((got - 800.0).abs() <= bound + 1e-12 * 800.0, "{got}");
    }
}

/// A sphere's face is refused with its Gaussian curvature 1 / R², naming the face; bad numbers are arguments.
#[test]
fn a_sphere_is_refused_with_its_curvature_and_its_face() {
    let r = record(&make_sphere([0.0, 0.0, 0.0], 5.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Sphere { .. }));
    assert_eq!(
        flatten(&r, face, 0.0, 1e-6).unwrap_err(),
        Error::Develop(DevelopRefusal {
            face: Some(face),
            why: DevelopFailure::NotDevelopable { curvature: 0.04 }
        })
    );
    assert_eq!(flatten(&r, 99, 0.0, 1e-6).unwrap_err(), Error::Argument);
    assert_eq!(
        flatten(&r, face, f64::NAN, 1e-6).unwrap_err(),
        Error::Argument
    );
    assert_eq!(flatten(&r, face, 0.0, 0.0).unwrap_err(), Error::Argument);
}

/// A cylinder's neutral radius not above 0 is refused as the kernel states it.
#[test]
fn a_depth_past_the_axis_is_refused() {
    let r = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    assert_eq!(
        flatten(&r, face, -10.0, 1e-6).unwrap_err(),
        Error::Develop(DevelopRefusal {
            face: Some(face),
            why: DevelopFailure::NeutralRadius { radius: 0.0 }
        })
    );
}

const W: f64 = 5.5 * std::f64::consts::FRAC_PI_2; // the bend's neutral arc: (R + depth) θ

fn rect(x0: f64, x1: f64) -> Region2 {
    Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(x0, 0.0),
            Vec2::new(x1, 0.0),
            Vec2::new(x1, 20.0),
            Vec2::new(x0, 20.0),
        ]),
        holes: vec![],
    }
}

/// A strip 20 wide: a plane 30 long (z = 0), a quarter bend of radius 5 about the line through
/// (0, *, 5), a plane 20 long (x = 5); laid flat along x at the neutral depth 0.5.
/// The bend is S(u, v) = (5 sin u, 20 - v, 5 - 5 cos u); every natural normal is on one side.
fn strip() -> Vec<(Development, Region2)> {
    let piece = |surface, x0: f64| Development {
        surface,
        depth: 0.5,
        placement: Placement::shifted([x0, 0.0]),
        mirrored: false,
    };
    vec![
        (
            piece(
                Surface::Plane {
                    origin: [-30.0, 20.0, 0.0],
                    u_axis: [1.0, 0.0, 0.0],
                    v_axis: [0.0, -1.0, 0.0],
                },
                0.0,
            ),
            rect(0.0, 30.0),
        ),
        (
            piece(
                Surface::Cylinder {
                    frame: Frame {
                        origin: [0.0, 20.0, 5.0],
                        x_axis: [0.0, 0.0, -1.0],
                        y_axis: [1.0, 0.0, 0.0],
                    },
                    radius: 5.0,
                },
                30.0,
            ),
            rect(30.0, 30.0 + W),
        ),
        (
            piece(
                Surface::Plane {
                    origin: [5.0, 20.0, 5.0],
                    u_axis: [0.0, 0.0, 1.0],
                    v_axis: [0.0, -1.0, 0.0],
                },
                30.0 + W,
            ),
            rect(30.0 + W, 50.0 + W),
        ),
    ]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-12)
}

/// Flat points fold to the closed forms of the plane and the cylinder, on the surface and a depth off it.
#[test]
fn flat_points_fold_onto_their_surfaces() {
    let s = strip();
    assert!(near(
        fold_point(&s[0].0, [0.0, 0.0], 0.0).unwrap(),
        [-30.0, 20.0, 0.0]
    ));
    assert!(near(
        fold_point(&s[1].0, [30.0, 0.0], 0.0).unwrap(),
        [0.0, 20.0, 0.0]
    ));
    assert!(near(
        fold_point(&s[1].0, [30.0 + W, 20.0], 0.0).unwrap(),
        [5.0, 0.0, 5.0]
    ));
    assert!(near(
        fold_point(&s[1].0, [30.0, 0.0], 1.0).unwrap(),
        [0.0, 20.0, -1.0]
    ));
    assert!(near(
        fold_point(&s[2].0, [50.0 + W, 0.0], 0.0).unwrap(),
        [5.0, 20.0, 25.0]
    ));
    assert_eq!(
        fold_point(&s[1].0, [f64::NAN, 0.0], 0.0).unwrap_err(),
        Error::Argument
    );
}

/// Each piece folds to a one-face sheet of four edges, and the bend laid flat again is its neutral rectangle.
#[test]
fn a_flat_rectangle_folds_to_a_face_and_flattens_back() {
    for (dev, region) in strip() {
        let body = fold(&dev, &region, 0.0, 1e-6).unwrap();
        assert_eq!(body.counts().unwrap(), [1, 4, 4]);
        assert!(body.check(CheckLevel::All).unwrap().is_valid());
    }
    let s = strip();
    let (dev, region) = &s[1];
    let r = record(&fold(dev, region, 0.0, 1e-6).unwrap());
    assert!(matches!(r.faces[0].surface, Surface::Cylinder { radius, .. } if radius == 5.0));
    let (got, bound) = area(&flatten(&r, 0, 0.5, 1e-6).unwrap());
    let want = W * 20.0;
    assert!(
        (got.abs() - want).abs() <= bound + 1e-9 * want,
        "{got} vs {want}"
    );
    let deep = record(&fold(dev, region, 1.0, 1e-6).unwrap());
    assert!(matches!(deep.faces[0].surface, Surface::Cylinder { radius, .. } if radius == 6.0));
}

/// The strip's three faces sew into one sheet: 12 edges less the 2 shared, 8 vertices, 8 open edges; on the surface and a depth off it.
#[test]
fn folded_faces_sew_into_one_sheet() {
    for at in [0.0, 1.0] {
        let sewn = fold_sew(&strip(), at, 1e-6).unwrap();
        assert!(!sewn.closed);
        assert_eq!(sewn.body.counts().unwrap(), [3, 10, 8], "at {at}");
        assert_eq!(sewn.open_edges.len(), 8);
        assert!(sewn.body.check(CheckLevel::All).unwrap().is_valid());
    }
    assert_eq!(fold_sew(&[], 0.0, 1e-6).unwrap_err(), Error::Argument);
}

/// A slanted line across the bend folds to a helix: refused as the certified fold's, naming the piece.
#[test]
fn a_slanted_edge_across_a_cylinder_is_refused() {
    let mut s = strip();
    s[1].1 = Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(30.0, 0.0),
            Vec2::new(30.0 + W, 0.0),
            Vec2::new(30.0, 20.0),
        ]),
        holes: vec![],
    };
    assert_eq!(
        fold_sew(&s, 0.0, 1e-6).unwrap_err(),
        Error::Develop(DevelopRefusal {
            face: Some(1),
            why: DevelopFailure::NoExactImage
        })
    );
}

/// The sewn strip unfolds to one rectangle: 20 wide, its length the two planes and the bend's arc at
/// the depth on the sheet's side; the faces neither overlap nor part.
#[test]
fn a_sewn_strip_unfolds_to_one_rectangle() {
    let r = record(&fold_sew(&strip(), 0.0, 1e-6).unwrap().body);
    let bend = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    let forward = r
        .shells
        .iter()
        .find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|f| f.face as usize == bend)
                .map(|f| f.forward),
            _ => None,
        })
        .unwrap();
    let outward = forward != form_turns(&r.faces[bend]).unwrap();
    let rho = if outward { 5.5 } else { 4.5 };
    let length = 50.0 + rho * std::f64::consts::FRAC_PI_2;
    let flats = flatten_faces(&r, &[0, 1, 2], 0.5, 1e-6).unwrap();
    assert_eq!(flats.len(), 3);
    let total: f64 = flats.iter().map(|f| area(f).0.abs()).sum();
    assert!(
        (total - 20.0 * length).abs() <= 1e-9 * 20.0 * length,
        "{total} vs {}",
        20.0 * length
    );
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for e in flats.iter().flat_map(|f| f.loops.iter().flatten()) {
        let FlatEdge::Seg {
            seg: Seg2::Line { a, b },
            ..
        } = e
        else {
            panic!("not a line: {e:?}")
        };
        for p in [a, b] {
            lo = [lo[0].min(p.x), lo[1].min(p.y)];
            hi = [hi[0].max(p.x), hi[1].max(p.y)];
        }
    }
    let mut size = [hi[0] - lo[0], hi[1] - lo[1]];
    size.sort_by(f64::total_cmp);
    assert!(
        (size[0] - 20.0).abs() <= 1e-9 && (size[1] - length).abs() <= 1e-9,
        "{size:?}"
    );
    assert_eq!(
        flatten_faces(&r, &[], 0.5, 1e-6).unwrap_err(),
        Error::Argument
    );
    assert_eq!(
        flatten_faces(&r, &[0, 0], 0.5, 1e-6).unwrap_err(),
        Error::Argument
    );
}

fn floor() -> Development {
    Development {
        surface: Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
        depth: 0.5,
        placement: Placement::IDENTITY,
        mirrored: false,
    }
}

fn near3(a: [f64; 3], b: [f64; 3]) {
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-12),
        "{a:?} != {b:?}"
    );
}

/// A plate, a quarter bend of radius 2 below it along x = 1, and the flange tangent at the bend's
/// end, each laid edge to edge: the neutral surface (depth 0.5) rolls round the axis (1, y, -2) and
/// runs straight down from (3.5, y, -2).
#[test]
fn a_bend_and_its_flange_lie_edge_to_edge() {
    let plate = floor();
    let bend =
        tangent_cylinder(&plate, [[1.0, 0.0], [1.0, 2.0]], 0.0, 2.0, AxisSide::Minus).unwrap();
    assert!(!bend.mirrored);
    assert_eq!(bend.depth, 0.5);
    assert!(matches!(bend.surface, Surface::Cylinder { radius, .. } if radius == 2.0));
    let w = 1.0 + 2.5 * PI / 2.0;
    near3(fold_point(&bend, [1.0, 3.0], 0.5).unwrap(), [1.0, 3.0, 0.5]);
    near3(fold_point(&bend, [w, 3.0], 0.5).unwrap(), [3.5, 3.0, -2.0]);
    let flange = tangent_plane(&bend, [[w, 0.0], [w, 2.0]], 0.0).unwrap();
    near3(
        fold_point(&flange, [w, 1.0], 0.5).unwrap(),
        [3.5, 1.0, -2.0],
    );
    near3(
        fold_point(&flange, [w + 4.0, 1.0], 0.5).unwrap(),
        [3.5, 1.0, -6.0],
    );
}

/// A bend whose axis lies on the sheet's positive side is the cylinder's mirror image, its depth
/// along its outward normal -0.5.
#[test]
fn a_bend_up_is_mirrored() {
    let bend =
        tangent_cylinder(&floor(), [[1.0, 0.0], [1.0, 2.0]], 0.0, 2.0, AxisSide::Plus).unwrap();
    assert!(bend.mirrored);
    assert_eq!(bend.depth, -0.5);
}

/// A bend up folds where it lies: its first ruling on the plate's neutral line, its end a quarter
/// turn up about the axis (1, y, 2) at the neutral radius 1.5; its sheet, used against the
/// cylinder's normal, sews to the plate's.
#[test]
fn a_bend_up_folds_and_sews_to_its_plate() {
    let plate = floor();
    let bend =
        tangent_cylinder(&plate, [[1.0, 0.0], [1.0, 2.0]], 0.0, 2.0, AxisSide::Plus).unwrap();
    let w = 1.0 + 1.5 * PI / 2.0;
    near3(
        fold_point(&bend, [1.0, 3.0], -0.5).unwrap(),
        [1.0, 3.0, 0.5],
    );
    near3(fold_point(&bend, [w, 3.0], -0.5).unwrap(), [2.5, 3.0, 2.0]);
    let poly = |x0: f64, x1: f64| Region2 {
        outer: Loop2::polygon(&[
            Vec2::new(x0, 0.0),
            Vec2::new(x1, 0.0),
            Vec2::new(x1, 2.0),
            Vec2::new(x0, 2.0),
        ]),
        holes: vec![],
    };
    // The sheet's side, the flat's +z, faces the bend's axis (along y through x = 1, z = 2): the
    // bend's face, the record's one face that is no plane, is used with its normal towards it.
    let mid = fold_point(&bend, [0.5 * (1.0 + w), 1.0], -0.5).unwrap();
    let inward = |r: &Brep| {
        let face = face_where(r, |s| {
            !matches!(s, Surface::Plane { .. } | Surface::PlaneThrough { .. })
        });
        let forward = r
            .shells
            .iter()
            .find_map(|s| match s {
                Shell::Faces { faces, .. } => faces
                    .iter()
                    .find(|f| f.face as usize == face)
                    .map(|f| f.forward),
                _ => None,
            })
            .unwrap();
        let (foot, normal) = face_foot_and_normal(r, face, mid).unwrap();
        let to_axis = [1.0 - foot[0], 0.0, 2.0 - foot[2]];
        // `normal` is the label's; `forward` is the use against the form's, turned from the
        // label's where `form_turns` says.
        let towards = normal[0] * to_axis[0] + normal[2] * to_axis[2];
        (towards > 0.0) == (forward != form_turns(&r.faces[face]).unwrap())
    };
    let body = fold(&bend, &poly(1.0, w), -0.5, 1e-6).unwrap();
    assert_eq!(body.counts().unwrap(), [1, 4, 4]);
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert!(inward(&record(&body)));
    let sewn = fold_sew(&[(plate, poly(-1.0, 1.0)), (bend, poly(1.0, w))], 0.0, 1e-6).unwrap();
    assert_eq!(sewn.body.counts().unwrap(), [2, 7, 6]);
    assert!(sewn.body.check(CheckLevel::All).unwrap().is_valid());
    assert!(inward(&record(&sewn.body)));
}

/// The plane face at a box's corner whose normal runs along `axis`.
fn corner_face(r: &Brep, axis: usize) -> usize {
    face_where(r, |s| match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => {
            let n = [
                u_axis[1] * v_axis[2] - u_axis[2] * v_axis[1],
                u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2],
                u_axis[0] * v_axis[1] - u_axis[1] * v_axis[0],
            ];
            origin[axis] == 0.0 && (0..3).all(|k| (k == axis) == (n[k] != 0.0))
        }
        _ => false,
    })
}

/// Three faces at a box's corner do not lie flat in one piece: the edge between the two laid
/// against the first has two images apart; two of them do.
#[test]
fn a_boxs_corner_is_refused_where_its_third_edge_parts() {
    let r = record(&make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap());
    let [x, y, z] = [0, 1, 2].map(|k| corner_face(&r, k));
    assert_eq!(flatten_faces(&r, &[z, x], 0.0, 1e-6).unwrap().len(), 2);
    let got = flatten_faces(&r, &[z, x, y], 0.0, 1e-6);
    assert!(
        matches!(
            got,
            Err(Error::Develop(DevelopRefusal {
                why: DevelopFailure::ImagesApart { .. },
                ..
            }))
        ),
        "{got:?}"
    );
}

/// Face `face` of `r`, a plane, replaced by its bilinear B-spline form over its domain.
fn as_bilinear_spline(r: &mut Brep, face: usize) {
    let Surface::Plane {
        origin,
        u_axis,
        v_axis,
    } = r.faces[face].surface
    else {
        panic!("not a plane")
    };
    let [[u0, u1], [v0, v1]] = r.faces[face].domain;
    let at = |u: f64, v: f64| [0, 1, 2].map(|k| origin[k] + u * u_axis[k] + v * v_axis[k]);
    r.faces[face].surface = Surface::Spline {
        u_knots: vec![u0, u0, u1, u1],
        v_knots: vec![v0, v0, v1, v1],
        points: vec![vec![at(u0, v0), at(u0, v1)], vec![at(u1, v0), at(u1, v1)]],
    };
}

/// A box's face as its bilinear B-spline form lies flat as the certified class's: its loop
/// closes, and its sides are the face's 40 by 20 within their bounds.
#[test]
fn a_flat_spline_face_lies_flat() {
    let mut r = record(&make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap());
    as_bilinear_spline(&mut r, 0);
    let flat = flatten(&r, 0, 0.0, 1e-6).unwrap();
    assert_eq!(flat.loops.len(), 1);
    let ends: Vec<([f64; 2], [f64; 2])> = flat.loops[0]
        .iter()
        .map(|e| match e {
            FlatEdge::Spans { spans, .. } => {
                let (a, b) = (spans.first().unwrap(), spans.last().unwrap());
                let p = |s: &Seg2, end: bool| match s {
                    Seg2::Cubic { p0, p3, .. } => {
                        let q = if end { p3 } else { p0 };
                        [q.x, q.y]
                    }
                    other => panic!("not a span: {other:?}"),
                };
                (p(&a.seg, false), p(&b.seg, true))
            }
            other => panic!("not spans: {other:?}"),
        })
        .collect();
    assert_eq!(ends.len(), 4);
    let mut sides: Vec<f64> = ends
        .iter()
        .map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]))
        .collect();
    sides.sort_by(f64::total_cmp);
    let want = [20.0, 20.0, 40.0, 40.0];
    for (got, want) in sides.iter().zip(want) {
        assert!((got - want).abs() <= flat.bound * 2.0, "{sides:?}");
    }
}

/// The size of the box bounding every end of the flats' lines and spans, smaller side first.
fn laid_size(flats: &[Flat]) -> [f64; 2] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut take = |p: &Vec2| {
        lo = [lo[0].min(p.x), lo[1].min(p.y)];
        hi = [hi[0].max(p.x), hi[1].max(p.y)];
    };
    for e in flats.iter().flat_map(|f| f.loops.iter().flatten()) {
        match e {
            FlatEdge::Seg {
                seg: Seg2::Line { a, b },
                ..
            } => [a, b].into_iter().for_each(&mut take),
            FlatEdge::Spans { spans, .. } => {
                for s in spans {
                    let Seg2::Cubic { p0, p3, .. } = &s.seg else {
                        panic!("not a span: {s:?}")
                    };
                    [p0, p3].into_iter().for_each(&mut take);
                }
            }
            FlatEdge::Curve { .. } | FlatEdge::Seg { .. } => {}
        }
    }
    let mut size = [hi[0] - lo[0], hi[1] - lo[1]];
    size.sort_by(f64::total_cmp);
    size
}

/// Two faces of one plane split by a cubic edge lie flat together: the edge's two images are one
/// curve by their control points.
#[test]
fn a_spline_edge_between_planes_lies_flat() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let line = |a, b| Seg2::Line { a, b };
    let (q0, q1, q2, q3) = (p(10.0, 0.0), p(14.0, 7.0), p(6.0, 13.0), p(10.0, 20.0));
    let left = Region2 {
        outer: Loop2 {
            segs: vec![
                line(p(0.0, 0.0), q0),
                Seg2::Cubic {
                    p0: q0,
                    p1: q1,
                    p2: q2,
                    p3: q3,
                },
                line(q3, p(0.0, 20.0)),
                line(p(0.0, 20.0), p(0.0, 0.0)),
            ],
        },
        holes: vec![],
    };
    let right = Region2 {
        outer: Loop2 {
            segs: vec![
                line(q0, p(30.0, 0.0)),
                line(p(30.0, 0.0), p(30.0, 20.0)),
                line(p(30.0, 20.0), q3),
                Seg2::Cubic {
                    p0: q3,
                    p1: q2,
                    p2: q1,
                    p3: q0,
                },
            ],
        },
        holes: vec![],
    };
    let r = record(
        &fold_sew(&[(floor(), left), (floor(), right)], 0.0, 1e-6)
            .unwrap()
            .body,
    );
    assert_eq!(r.faces.len(), 2);
    let flats = flatten_faces(&r, &[0, 1], 0.5, 1e-6).unwrap();
    assert_eq!(flats.len(), 2);
    let size = laid_size(&flats);
    assert!(
        (size[0] - 20.0).abs() <= 1e-9 && (size[1] - 30.0).abs() <= 1e-9,
        "{size:?}"
    );
}

/// The strip's bend made a cubic B-spline cylinder (the quarter circle's Bézier swept along the
/// axis, developable and no plane) lies flat between its plates: each plate's line meets the
/// bend's certified spans within their bounds, and the strip's length lies between the bend's
/// chord and its control polygon.
#[test]
fn a_certified_bend_lies_flat_beside_its_plates() {
    let mut r = record(&fold_sew(&strip(), 0.0, 1e-6).unwrap().body);
    let bend = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    let turns = form_turns(&r.faces[bend]).unwrap();
    let Surface::Cylinder { frame, radius } = r.faces[bend].surface.clone() else {
        panic!("not a cylinder")
    };
    let (x, y) = (frame.x_axis, frame.y_axis);
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    // The domain is the face's form's parameter box; the angles are read off its corners.
    let [[u0, u1], [v0, v1]] = r.faces[bend].domain;
    let dot =
        |p: [f64; 3], d: [f64; 3]| (0..3).map(|k| (p[k] - frame.origin[k]) * d[k]).sum::<f64>();
    let on_bend: Vec<[f64; 3]> = r
        .vertices
        .iter()
        .map(|v| v.point)
        .filter(|&c| (dot(c, x).hypot(dot(c, y)) - radius).abs() <= 1e-9)
        .collect();
    assert_eq!(on_bend.len(), 4);
    let angle = |c: [f64; 3]| dot(c, y).atan2(dot(c, x));
    let (a0, a1) = on_bend
        .iter()
        .map(|&c| angle(c))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), a| {
            (lo.min(a), hi.max(a))
        });
    let (h0, h1) = on_bend
        .iter()
        .map(|&c| dot(c, z))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
            (lo.min(h), hi.max(h))
        });
    // A corner is the record's own vertex, bit for bit, so the rulings are the surface's rows.
    let corner = |a: f64, h: f64| {
        *on_bend
            .iter()
            .find(|&&c| (angle(c) - a).abs() <= 1e-9 && (dot(c, z) - h).abs() <= 1e-9)
            .unwrap()
    };
    // The quarter circle's cubic Bézier: its handles along the ends' tangents, 4/3 tan(sweep/4) R.
    let handle = 4.0 / 3.0 * ((a1 - a0) / 4.0).tan() * radius;
    let tangent = |a: f64| [0, 1, 2].map(|k| -a.sin() * x[k] + a.cos() * y[k]);
    let row = |h: f64| {
        let (p, q) = (corner(a0, h), corner(a1, h));
        let (tp, tq) = (tangent(a0), tangent(a1));
        [
            p,
            [0, 1, 2].map(|k| p[k] + handle * tp[k]),
            [0, 1, 2].map(|k| q[k] - handle * tq[k]),
            q,
        ]
    };
    let dist = |p: [f64; 3], q: [f64; 3]| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt();
    let profile = row(h0);
    let chord = dist(profile[0], profile[3]);
    let polygon: f64 = profile.windows(2).map(|w| dist(w[0], w[1])).sum();
    // The spline is the face's own form: its rows run against the angle where the old form
    // turned, so the shell's `forward` keeps its side.
    let mut points: Vec<Vec<[f64; 3]>> = (0..4).map(|i| vec![row(h0)[i], row(h1)[i]]).collect();
    if turns {
        points.reverse();
    }
    r.faces[bend].surface = Surface::Spline {
        u_knots: vec![u0, u0, u0, u0, u1, u1, u1, u1],
        v_knots: vec![v0, v0, v1, v1],
        points,
    };
    r.faces[bend].nurbs = None;
    // Its arcs become the surface's own boundary rows, each from its start vertex.
    let edges: Vec<usize> = r.faces[bend]
        .loops
        .iter()
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect(),
            Loop::Vertex { .. } => vec![],
        })
        .collect();
    for e in edges {
        if !matches!(r.edges[e].curve, Curve::Circle { .. }) {
            continue;
        }
        let start = r.vertices[r.edges[e].vertices[0] as usize].point;
        let mut points = [h0, h1]
            .iter()
            .map(|&h| row(h).to_vec())
            .find(|p| p[0] == start || p[3] == start)
            .unwrap();
        if points[0] != start {
            points.reverse();
        }
        r.edges[e].curve = Curve::Spline {
            knots: vec![u0, u0, u0, u0, u1, u1, u1, u1],
            points,
        };
        r.edges[e].nurbs = None;
        r.edges[e].interval = [u0, u1];
    }
    let flats = flatten_faces(&r, &[0, 1, 2], 0.5, 1e-6).unwrap();
    assert_eq!(flats.len(), 3);
    assert!(matches!(flats[bend].loops[0][0], FlatEdge::Spans { .. }));
    let bound: f64 = flats.iter().map(|f| f.bound).sum();
    let size = laid_size(&flats);
    assert!(
        (size[0] - 20.0).abs() <= 2.0 * bound,
        "{size:?} within {bound}"
    );
    assert!(
        size[1] >= 50.0 + chord - 2.0 * bound && size[1] <= 50.0 + polygon + 2.0 * bound,
        "{size:?}: 50 + [{chord}, {polygon}]"
    );
}

/// Two faces of a box as their bilinear B-spline forms lie flat along their shared edge: its two
/// images are spans on one node set, one curve by their hulls.
#[test]
fn two_spline_faces_lie_flat_along_their_shared_edge() {
    let mut r = record(&make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap());
    let [x, z] = [0, 2].map(|k| corner_face(&r, k));
    as_bilinear_spline(&mut r, x);
    as_bilinear_spline(&mut r, z);
    let flats = flatten_faces(&r, &[z, x], 0.0, 1e-6).unwrap();
    assert_eq!(flats.len(), 2);
    let bound: f64 = flats.iter().map(|f| f.bound).sum();
    let size = laid_size(&flats);
    assert!(
        (size[0] - 30.0).abs() <= 2.0 * bound && (size[1] - 60.0).abs() <= 2.0 * bound,
        "{size:?} within {bound}"
    );
}

/// A line across a cylinder's rulings is refused as no ruling; numbers not finite are arguments.
#[test]
fn a_tangent_off_a_ruling_is_refused() {
    let r = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    let dev = flatten(&r, face, 0.0, 1e-6).unwrap().development;
    let got = tangent_plane(&dev, [[0.0, 0.0], [1.0, 5.0]], 0.0);
    assert!(
        matches!(
            got,
            Err(Error::Develop(DevelopRefusal {
                face: None,
                why: DevelopFailure::NotRuling { .. }
            }))
        ),
        "{got:?}"
    );
    assert!(matches!(
        tangent_plane(&dev, [[f64::NAN, 0.0], [0.0, 5.0]], 0.0),
        Err(Error::Argument)
    ));
    assert!(matches!(
        tangent_cylinder(&dev, [[0.0, 0.0], [0.0, 5.0]], -1.0, 2.0, AxisSide::Minus),
        Err(Error::Argument)
    ));
}

fn cylinder10() -> Surface {
    Surface::Cylinder {
        frame: Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 10.0,
    }
}

fn line2(a: [f64; 2], b: [f64; 2]) -> solidcore_record::brep::Curve2 {
    solidcore_record::brep::Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![a, b],
    }
}

/// A cylinder of radius 10 laid at depth 0.5 maps (u, v) to (10.5 u, v) and back, exact at
/// u = 1/4; its Jacobian is diag(10.5, 1).
#[test]
fn a_cylinder_chart_is_its_neutral_unrolling() {
    let s = cylinder10();
    assert_eq!(chart_point(&s, 0.5, [0.25, 4.0]).unwrap(), [2.625, 4.0]);
    assert_eq!(
        chart_param(&s, 0.5, [2.625, 4.0], 0.0).unwrap(),
        [0.25, 4.0]
    );
    assert_eq!(
        chart_jacobian(&s, 0.5, [0.25, 4.0]).unwrap(),
        [[10.5, 0.0], [0.0, 1.0]]
    );
    assert!(matches!(
        chart_point(&s, f64::NAN, [0.0, 0.0]),
        Err(Error::Argument)
    ));
    assert!(matches!(
        chart_param(&s, 0.5, [0.0, 0.0], f64::INFINITY),
        Err(Error::Argument)
    ));
}

/// Curves laid flat one by one need not meet: a cylinder line is a line, a cone ruling a line, a
/// cone line across both parameters spans within the target; a sphere is refused.
#[test]
fn curves_lie_flat_each_as_its_class_gives() {
    let got = flatten_curves(
        &cylinder10(),
        0.5,
        &[line2([0.0, 0.0], [0.5, 3.0]), line2([1.0, 9.0], [1.0, 7.0])],
        1e-6,
    )
    .unwrap();
    assert_eq!(got.len(), 2);
    match &got[0] {
        FlatEdge::Seg {
            seg: Seg2::Line { a, b },
            ..
        } => {
            assert_eq!((a.x, a.y, b.x, b.y), (0.0, 0.0, 5.25, 3.0));
        }
        e => panic!("{e:?}"),
    }
    let cone = Surface::Cone {
        frame: Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius_at_origin: 5.0,
        half_angle: 0.3,
    };
    let got = flatten_curves(
        &cone,
        0.0,
        &[line2([0.4, 0.0], [0.4, 3.0]), line2([0.0, 0.0], [1.0, 3.0])],
        1e-6,
    )
    .unwrap();
    assert!(matches!(
        got[0],
        FlatEdge::Seg {
            seg: Seg2::Line { .. },
            ..
        }
    ));
    match &got[1] {
        FlatEdge::Spans { spans, bound } => {
            assert!(!spans.is_empty() && *bound <= 1e-6, "{bound}");
        }
        e => panic!("{e:?}"),
    }
    let sphere = Surface::Sphere {
        frame: Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 5.0,
    };
    assert!(matches!(
        flatten_curves(&sphere, 0.0, &[line2([0.0, 0.0], [1.0, 1.0])], 1e-6),
        Err(Error::Develop(DevelopRefusal {
            face: None,
            why: DevelopFailure::NotDevelopable { .. }
        }))
    ));
    assert!(matches!(
        flatten_curves(&cone, 0.0, &[], 0.0),
        Err(Error::Argument)
    ));
}

/// The plane through the origin of the world's XY.
fn xy(at: [f64; 3]) -> Onto {
    Onto {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
        at,
        along: None,
        inside: false,
    }
}

/// The box of a flat's points, sampled at the ends of its edges.
fn flat_box(flat: &Flat) -> [[f64; 2]; 2] {
    let mut b = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    let mut take = |p: Vec2| {
        b[0] = [b[0][0].min(p.x), b[0][1].min(p.y)];
        b[1] = [b[1][0].max(p.x), b[1][1].max(p.y)];
    };
    for e in flat.loops.iter().flatten() {
        match e {
            FlatEdge::Seg {
                seg: Seg2::Line { a, b },
                ..
            } => {
                take(*a);
                take(*b);
            }
            FlatEdge::Seg { seg, .. } => {
                (0..=64).for_each(|i| take(seg.point_at(f64::from(i) / 64.0)));
            }
            FlatEdge::Spans { spans, .. } => spans
                .iter()
                .for_each(|s| (0..=8).for_each(|i| take(s.seg.point_at(f64::from(i) / 8.0)))),
            FlatEdge::Curve { .. } => panic!("a curve's image"),
        }
    }
    b
}

fn near_box(flat: &Flat, want: [[f64; 2]; 2], tol: f64) {
    let got = flat_box(flat);
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() <= tol, "{got:?} vs {want:?}");
    }
}

/// A standing cylinder's wall laid onto the plane it touches: the picked point stays at its foot,
/// the axis keeps its direction, and the wall is seen from outside.
#[test]
fn a_cylinder_wall_is_laid_on_a_plane_by_the_picked_point() {
    let r = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    // The plane x = 10, seen from +x: its x axis runs along +y, its y axis up.
    let mut onto = Onto {
        origin: [10.0, 0.0, 0.0],
        x: [0.0, 1.0, 0.0],
        y: [0.0, 0.0, 1.0],
        ..xy([10.0, 0.0, 5.0])
    };
    let flat = flatten_onto(&r, face, &onto, 1e-6).unwrap();
    let round = 20.0 * PI;
    let [[x0, y0], [x1, y1]] = flat_box(&flat);
    assert!((x1 - x0 - round).abs() < 1e-9 && y0.abs() < 1e-9 && (y1 - 20.0).abs() < 1e-9);
    // Picked a quarter turn on: that point's foot on the plane is (10, 5), so the wall moves on by
    // 10 less a quarter of its length.
    onto.at = [0.0, 10.0, 5.0];
    onto.along = Some([-1.0, 0.0, 0.0]);
    let turned = flatten_onto(&r, face, &onto, 1e-6).unwrap();
    near_box(
        &turned,
        [
            [x0 + 10.0 - round / 4.0, 0.0],
            [x1 + 10.0 - round / 4.0, 20.0],
        ],
        1e-9,
    );
    // Seen from inside, the way round the wall runs the other way.
    onto.inside = true;
    let inside = flatten_onto(&r, face, &onto, 1e-6).unwrap();
    assert!(!turned.development.mirrored && inside.development.mirrored);
    assert!((area(&turned).0.abs() - round * 20.0).abs() < 1e-6);
    assert!(area(&turned).0 * area(&inside).0 < 0.0);
}

/// A direction on the face becomes the flat's +x: the axis of a wall, for one.
#[test]
fn a_direction_on_the_face_turns_its_flat() {
    let r = record(&make_cylinder([0.0, 0.0, 0.0], 10.0, 20.0).unwrap());
    let face = face_where(&r, |s| matches!(s, Surface::Cylinder { .. }));
    let onto = Onto {
        along: Some([0.0, 0.0, 1.0]),
        ..xy([10.0, 0.0, 5.0])
    };
    let [[x0, y0], [x1, y1]] = flat_box(&flatten_onto(&r, face, &onto, 1e-6).unwrap());
    // The picked point, 5 up the wall, comes to its foot (10, 0).
    assert!(
        (x0 - 5.0).abs() < 1e-9 && (x1 - 25.0).abs() < 1e-9,
        "{x0} {x1}"
    );
    assert!((y1 - y0 - 20.0 * PI).abs() < 1e-9);
    let square = Onto {
        along: Some([1.0, 0.0, 0.0]),
        ..onto
    };
    match flatten_onto(&r, face, &square, 1e-6) {
        Err(Error::Develop(d)) => assert_eq!(d.why, DevelopFailure::NoUnitDirection),
        other => panic!("{other:?}"),
    }
}

/// A plane face laid onto its own plane is where it was, as a plane and as a B-spline surface.
#[test]
fn a_plane_face_laid_on_its_own_plane_stays() {
    let mut r = record(&make_box([1.0, 2.0, -3.0], [4.0, 6.0, 3.0]).unwrap());
    let top = (0..r.faces.len())
        .find(|&i| {
            let (foot, n) = face_foot_and_normal(&r, i, [2.0, 3.0, 0.0]).unwrap();
            foot[2].abs() < 1e-9 && n[2].abs() > 0.5
        })
        .unwrap();
    for at in [[2.0, 3.0, 0.0], [1.0, 2.0, 0.0], [5.0, 8.0, 0.0]] {
        let flat = flatten_onto(&r, top, &xy(at), 1e-6).unwrap();
        near_box(&flat, [[1.0, 2.0], [5.0, 8.0]], 1e-9);
    }
    // A plane face is read in the plane it lies in, which its flat's axes run along.
    let Drawn::Plane([o, x, y]) = flatten_drawn(&r, top, &xy([2.0, 3.0, 0.0]), 1e-6).unwrap()
    else {
        panic!("not a plane")
    };
    for (got, want) in [(o, [0.0; 3]), (x, [1.0, 0.0, 0.0]), (y, [0.0, 1.0, 0.0])] {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9));
    }
    as_bilinear_spline(&mut r, top);
    for at in [[2.0, 3.0, 0.0], [1.0, 2.0, 0.0], [5.0, 8.0, 0.0]] {
        let flat = flatten_onto(&r, top, &xy(at), 1e-6).unwrap();
        near_box(&flat, [[1.0, 2.0], [5.0, 8.0]], 1e-6);
        // Its straight sides are drawn as lines, not as the spans they are proved by.
        let Drawn::Loops(loops) = flatten_drawn(&r, top, &xy(at), 1e-6).unwrap() else {
            panic!("a spline surface is no plane")
        };
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
        for e in &loops[0] {
            assert!(matches!(e, DrawnEdge::Seg(Seg2::Line { .. })), "{e:?}");
        }
    }
}

/// A cone's wall, cut open at its seam, is the sector of its slant length and base round; the
/// picked point and the ruling through it keep their place, and a pointed cone lies flat too.
#[test]
fn a_cones_wall_is_laid_by_a_point_and_its_ruling() {
    for top in [0.0, 3.0] {
        let r = record(&make_cone([0.0; 3], 6.0, top, 8.0).unwrap());
        let face = face_where(&r, |s| matches!(s, Surface::Cone { .. }));
        // Up the ruling at +x, half way.
        let onto = Onto {
            along: Some([top - 6.0, 0.0, 8.0]),
            ..xy([0.5 * (6.0 + top), 0.0, 4.0])
        };
        let flat = flatten_onto(&r, face, &onto, 1e-6).unwrap();
        let slant = 8.0f64.hypot(6.0 - top);
        let want = PI * (6.0 + top) * slant;
        let (got, bound) = area(&flat);
        assert!((got.abs() - want).abs() <= bound + 1e-9, "{got} vs {want}");
        let apex = 0.5 * (6.0 + top) + slant * (0.5 * (6.0 + top)) / (6.0 - top);
        for e in flat.loops.iter().flatten() {
            if let FlatEdge::Seg {
                seg: Seg2::Arc { center, .. },
                ..
            } = e
            {
                assert!((center.x - apex).abs() < 1e-9 && center.y.abs() < 1e-9);
            }
        }
    }
}
