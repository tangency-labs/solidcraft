//! `face_surface::FaceSurface`: a body face's exact surface and its point, normal and nearest
//! point, against closed forms.
//!
//! - The round of a bore's rim (the plane z = 10 square to a Z bore of radius 5, a round of 0.3):
//!   the torus whose centre circle has radius 5.3 at z = 9.7 and whose tube is 0.3. Every point
//!   is on it, every normal is its normal and every nearest point is its nearest point, to 1e-12.
//! - The round at a boss's root (a Z boss of radius 5 on the plane z = 10, a round of 0.3): the
//!   torus of centre circle radius 5.3 at z = 10.3 and tube 0.3, the same way.
//! - A variable round (a general procedural blend): the nearest point on its definition S of a
//!   point of its net is within the certified bound, its residual along S's normal; a point off
//!   S along its normal has that point for its nearest.
//! - A NURBS face that is exactly an analytic surface is reported as that surface, to 1e-9: the
//!   rational quadratic cylinder of radius 5 about the Z line through (10, 0), the cone of radius
//!   5 at z = 0 and 3 at z = 10, the plane z = 3. A surface that is not (an oval of radii 5 and
//!   5.01, a cylinder with one control point 1e-3 off, a freeform patch) is never reported as
//!   one; degenerate knots, zero weights and a NaN control point are refused or left as NURBS,
//!   and never panic.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test
use solidcore::math::det;

mod common;

use common::{all_fixes, edge_at, vertex_at};
use solidcore_ops::blend::{blend, fillet_variable, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::face_surface::{Analytic, Exact, FaceSurface};
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp, Error};
use solidcore_record::brep::{Brep as Record, Surface};

const TOL: f64 = 1e-12;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The record of `b` and the indices of its faces kept as their blend definition.
fn blend_faces(b: &Body) -> (Record, Vec<usize>) {
    let (record, _) = b.to_record().unwrap();
    let faces = record
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| matches!(f.surface, Surface::Blend { .. }))
        .map(|(i, _)| i)
        .collect();
    (record, faces)
}

/// The (u, v) at fractions `(a, c)` of the face's parameter box.
fn at(s: &FaceSurface, a: f64, c: f64) -> [f64; 2] {
    let [[u0, u1], [v0, v1]] = s.domain();
    [u0 + a * (u1 - u0), v0 + c * (v1 - v0)]
}

/// The interior fractions sampled.
const FRACTIONS: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];

/// A torus about the Z axis through `centre`: its centre circle of radius `major` in
/// z = `centre[2]`, its tube `minor`.
struct Torus {
    centre: [f64; 3],
    major: f64,
    minor: f64,
}

impl Torus {
    /// The point of the centre circle nearest `p` (off the axis).
    fn spine(&self, p: [f64; 3]) -> [f64; 3] {
        let d = [p[0] - self.centre[0], p[1] - self.centre[1], 0.0];
        add(self.centre, scale(d, self.major / length(d)))
    }

    /// The point of the torus nearest `p` (off the axis and the centre circle).
    fn nearest(&self, p: [f64; 3]) -> [f64; 3] {
        let c = self.spine(p);
        let d = sub(p, c);
        add(c, scale(d, self.minor / length(d)))
    }
}

/// Every round face of `b` is the torus `t`: the exact surface it reports, and its points,
/// normals and nearest points, to [`TOL`].
fn check_round(b: &Body, t: &Torus) {
    let (record, faces) = blend_faces(b);
    assert!(!faces.is_empty(), "the round kept no definition");
    for face in faces {
        let s = FaceSurface::of(&record, face).unwrap();
        let Exact::Torus {
            centre,
            axis,
            major,
            minor,
        } = *s.exact()
        else {
            panic!("face {face}: {:?}, not a torus", s.exact());
        };
        assert!(length(sub(centre, t.centre)) <= TOL, "centre {centre:?}");
        assert!(
            axis[0].abs() <= TOL && axis[1].abs() <= TOL && (axis[2].abs() - 1.0).abs() <= TOL,
            "axis {axis:?}"
        );
        assert!((major - t.major).abs() <= TOL, "major {major}");
        assert!((minor - t.minor).abs() <= TOL, "minor {minor}");
        // the face's normal is the torus's, on one side throughout
        let mut side = 0.0;
        for a in FRACTIONS {
            for c in FRACTIONS {
                let uv = at(&s, a, c);
                let p = s.point(uv).unwrap();
                let off = sub(p, t.spine(p));
                assert!(
                    (length(off) - t.minor).abs() <= TOL,
                    "{uv:?}: {p:?} is {} off the torus",
                    length(off) - t.minor
                );
                let n = s.normal(uv).unwrap();
                let m = scale(off, 1.0 / length(off));
                if side == 0.0 {
                    side = dot(n, m).signum();
                }
                assert!(
                    length(sub(n, scale(m, side))) <= TOL,
                    "{uv:?}: normal {n:?}, the torus's {m:?}"
                );
                // a point 0.1 off along the normal, from a guess beside the point
                let q = add(p, scale(n, 0.1));
                let guess = at(&s, a + 0.04, c - 0.04);
                let near = s.closest_point(q, guess).unwrap();
                let want = t.nearest(q);
                assert!(
                    length(sub(near.point, want)) <= TOL,
                    "{uv:?}: nearest {:?}, the torus's {want:?}",
                    near.point
                );
                assert!((near.distance - length(sub(q, want))).abs() <= TOL);
                assert!(length(sub(s.point(near.uv).unwrap(), near.point)) <= TOL);
                // the same inputs give the same answer, bit for bit
                assert_eq!(s.closest_point(q, guess).unwrap(), near);
            }
        }
    }
}

/// The 30 x 30 x 10 block at the origin.
fn plate() -> Body {
    make_box([0.0; 3], [30.0, 30.0, 10.0]).unwrap()
}

/// A point of the circle of radius 5 about (15, 15) at height `z`, off any seam.
fn on_rim(z: f64) -> [f64; 3] {
    let a = std::f64::consts::FRAC_PI_4;
    [15.0 + 5.0 * det::cos(a), 15.0 + 5.0 * det::sin(a), z]
}

#[test]
fn a_bore_rims_round_is_its_torus() {
    all_fixes();
    let bore = make_cylinder([15.0, 15.0, 0.0], 5.0, 10.0).unwrap();
    let b = boolean(plate(), bore, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let e = edge_at(&b, on_rim(10.0));
    blend(&b, Blend::Round, &[e], &[0.3], &[], Corners::Filled).unwrap();
    check_round(
        &b,
        &Torus {
            centre: [15.0, 15.0, 9.7],
            major: 5.3,
            minor: 0.3,
        },
    );
}

#[test]
fn a_boss_roots_round_is_its_torus() {
    all_fixes();
    let boss = make_cylinder([15.0, 15.0, 10.0], 5.0, 5.0).unwrap();
    let b = boolean(plate(), boss, BooleanOp::Union).unwrap().unwrap();
    let e = edge_at(&b, on_rim(10.0));
    blend(&b, Blend::Round, &[e], &[0.3], &[], Corners::Filled).unwrap();
    check_round(
        &b,
        &Torus {
            centre: [15.0, 15.0, 10.3],
            major: 5.3,
            minor: 0.3,
        },
    );
}

#[test]
fn a_variable_rounds_definition_is_within_its_bound_of_its_net() {
    all_fixes();
    // the round of radius 2 to 5 along the block's edge x = 10, z = 30 (tests/blend.rs)
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = edge_at(&b, [10.0, 10.0, 30.0]);
    let start = vertex_at(&b, [10.0, 0.0, 30.0]);
    fillet_variable(&b, e, start, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 5.0]).unwrap();
    let (record, faces) = blend_faces(&b);
    assert!(!faces.is_empty(), "the round kept no definition");
    for face in faces {
        let s = FaceSurface::of(&record, face).unwrap();
        let Exact::Blend { bound } = *s.exact() else {
            panic!("face {face}: {:?}, not a procedural blend", s.exact());
        };
        assert!(bound.is_finite() && bound >= 0.0, "bound {bound}");
        // the same face as its net alone: its NURBS, in the same (u, v)
        let mut bare = record.clone();
        let f = &mut bare.faces[face];
        f.surface = f.nurbs.take().unwrap();
        let net = FaceSurface::of(&bare, face).unwrap();
        assert_eq!(*net.exact(), Exact::Nurbs);
        assert_eq!(net.domain(), s.domain());
        for a in FRACTIONS {
            for c in FRACTIONS {
                let uv = at(&s, a, c);
                // a point of the net: S's nearest is within the bound, along S's normal
                let n_point = net.point(uv).unwrap();
                let near = s.closest_point(n_point, uv).unwrap();
                assert!(
                    near.distance <= bound,
                    "{uv:?}: the net is {} off S, its bound {bound}",
                    near.distance
                );
                let r = sub(n_point, near.point);
                let n = s.normal(near.uv).unwrap();
                let along = sub(r, scale(n, dot(r, n)));
                assert!(
                    length(along) <= TOL,
                    "{uv:?}: residual {r:?} is {} off S's normal",
                    length(along)
                );
                // a point 0.05 off S along its normal has that point for its nearest (the
                // round's radius is 2 at least)
                let p = s.point(uv).unwrap();
                let q = add(p, scale(s.normal(uv).unwrap(), 0.05));
                let near = s.closest_point(q, at(&s, a + 0.04, c - 0.04)).unwrap();
                assert!(
                    length(sub(near.point, p)) <= 1e-9,
                    "{uv:?}: nearest {:?}, want {p:?}",
                    near.point
                );
                assert!((near.distance - 0.05).abs() <= 1e-9);
            }
        }
    }
}

#[test]
fn a_face_past_the_records_is_refused() {
    all_fixes();
    let (record, _) = plate().to_record().unwrap();
    let past = record.faces.len();
    assert!(matches!(
        FaceSurface::of(&record, past),
        Err(Error::Argument)
    ));
}

#[test]
fn two_faces_on_one_plane_are_one_surface_inside_their_box_and_an_inverted_box_is_refused() {
    use solidcore_ops::face_surface::{same_surface, Analytic};
    let floor = Analytic::Plane {
        point: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    // the same plane given by another point and the other way round
    let under = Analytic::Plane {
        point: [7.0, -2.0, 0.0],
        normal: [0.0, 0.0, -3.0],
    };
    // 1e-5 above it
    let above = Analytic::Plane {
        point: [0.0, 0.0, 1e-5],
        normal: [0.0, 0.0, 1.0],
    };
    let (lo, hi) = ([-10.0, -10.0, -1.0], [10.0, 10.0, 1.0]);
    assert!(same_surface(floor, under, 1e-9, lo, hi).unwrap());
    assert!(!same_surface(floor, above, 1e-6, lo, hi).unwrap());
    assert!(same_surface(floor, above, 2e-5, lo, hi).unwrap());
    // the corners the other way round are not a box
    assert!(matches!(
        same_surface(floor, under, 1e-9, hi, lo),
        Err(Error::Refused { .. })
    ));
}

/// The rational quadratic circle of radius `r` about (`cx`, `cy`), nine control points of
/// weights 1 and sqrt(1/2) alternately (ISO 10303-42), at height `z`: `[x w, y w, z w, w]`.
fn circle_row(cx: f64, cy: f64, rx: f64, ry: f64, z: f64) -> Vec<[f64; 4]> {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let unit = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    unit.iter()
        .map(|&(x, y, w)| [(cx + rx * x) * w, (cy + ry * y) * w, z * w, w])
        .collect()
}

/// A rational NURBS face, u round the circle (knots 0..4), v along z (0..1), with the rows at
/// the two ends given: the first face of a plate with its surface replaced.
fn nurbs_face(rows: [Vec<[f64; 4]>; 2]) -> Record {
    let (mut record, _) = plate().to_record().unwrap();
    let [lo, hi] = rows;
    let homogeneous = lo.into_iter().zip(hi).map(|(a, b)| vec![a, b]).collect();
    let face = &mut record.faces[0];
    face.nurbs = None;
    face.surface = Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous,
    };
    face.domain = [[0.0, 4.0], [0.0, 1.0]];
    record
}

/// The control net of a rational NURBS face.
type Net = Vec<Vec<[f64; 4]>>;

/// An edit of a face's `u_knots`, `v_knots` and control net.
type Edit<'a> = &'a dyn Fn(&mut Vec<f64>, &mut Vec<f64>, &mut Net);

fn recognised(record: &Record) -> Option<Analytic> {
    match FaceSurface::of(record, 0).map(|s| s.exact().clone()) {
        Ok(Exact::Recognised(a)) => Some(a),
        _ => None,
    }
}

#[test]
fn a_nurbs_cylinder_is_reported_as_its_cylinder() {
    all_fixes();
    // radius 5 about the line x = 10, y = 0, from z = 0 to 20
    let record = nurbs_face([
        circle_row(10.0, 0.0, 5.0, 5.0, 0.0),
        circle_row(10.0, 0.0, 5.0, 5.0, 20.0),
    ]);
    let Some(Analytic::Cylinder {
        origin,
        axis,
        radius,
    }) = recognised(&record)
    else {
        panic!(
            "not a cylinder: {:?}",
            FaceSurface::of(&record, 0).map(|s| s.exact().clone())
        );
    };
    assert!((radius - 5.0).abs() <= 1e-9, "radius {radius}");
    assert!(
        axis[0].abs() <= 1e-9 && axis[1].abs() <= 1e-9,
        "axis {axis:?}"
    );
    assert!((length(axis) - 1.0).abs() <= 1e-9 && (axis[2].abs() - 1.0).abs() <= 1e-9);
    // a point of the axis: on the line x = 10, y = 0
    assert!(
        (origin[0] - 10.0).abs() <= 1e-9 && origin[1].abs() <= 1e-9,
        "origin {origin:?}"
    );
    // the face keeps its own (u, v): the range is the NURBS's, and u = 0, v = 1/2 is (15, 0, 10)
    let s = FaceSurface::of(&record, 0).unwrap();
    assert_eq!(s.domain(), [[0.0, 4.0], [0.0, 1.0]]);
    let p = s.point([0.0, 0.5]).unwrap();
    assert!(length(sub(p, [15.0, 0.0, 10.0])) <= 1e-9, "{p:?}");
}

#[test]
fn a_nurbs_cone_is_reported_as_its_cone() {
    all_fixes();
    // radius 5 at z = 0 and 3 at z = 10: the apex is at z = 25, the half-angle atan(0.2)
    let record = nurbs_face([
        circle_row(0.0, 0.0, 5.0, 5.0, 0.0),
        circle_row(0.0, 0.0, 3.0, 3.0, 10.0),
    ]);
    let Some(Analytic::Cone {
        apex,
        axis,
        half_angle,
    }) = recognised(&record)
    else {
        panic!(
            "not a cone: {:?}",
            FaceSurface::of(&record, 0).map(|s| s.exact().clone())
        );
    };
    assert!(
        apex[0].abs() <= 1e-9 && apex[1].abs() <= 1e-9 && (apex[2] - 25.0).abs() <= 1e-9,
        "apex {apex:?}"
    );
    assert!(
        (half_angle - 0.2_f64.atan()).abs() <= 1e-9,
        "half-angle {half_angle}"
    );
    // the axis points into the cone, away from the apex: -z
    assert!(length(sub(axis, [0.0, 0.0, -1.0])) <= 1e-9, "axis {axis:?}");
}

#[test]
fn a_nurbs_plane_is_reported_as_its_plane_and_a_freeform_patch_is_not() {
    all_fixes();
    let (mut record, _) = plate().to_record().unwrap();
    let face = &mut record.faces[0];
    face.nurbs = None;
    face.surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 3.0], [0.0, 4.0, 3.0]],
            vec![[6.0, 0.0, 3.0], [6.0, 4.0, 3.0]],
        ],
    };
    face.domain = [[0.0, 1.0], [0.0, 1.0]];
    let Some(Analytic::Plane { point, normal }) = recognised(&record) else {
        panic!(
            "not a plane: {:?}",
            FaceSurface::of(&record, 0).map(|s| s.exact().clone())
        );
    };
    assert!((point[2] - 3.0).abs() <= 1e-9, "point {point:?}");
    assert!(
        normal[0].abs() <= 1e-9 && normal[1].abs() <= 1e-9 && (normal[2].abs() - 1.0).abs() <= 1e-9
    );

    // a doubly curved bicubic patch is no analytic surface
    let bump = |i: usize, j: usize| {
        let (x, y) = (i as f64, j as f64);
        [x, y, 0.4 * x * x - 0.3 * y * y * y + 0.1 * x * y]
    };
    let face = &mut record.faces[0];
    face.surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: (0..4)
            .map(|i| (0..4).map(|j| bump(i, j)).collect())
            .collect(),
    };
    assert_eq!(recognised(&record), None);
    assert_eq!(*FaceSurface::of(&record, 0).unwrap().exact(), Exact::Nurbs);
}

#[test]
fn a_nurbs_that_only_nearly_is_a_cylinder_is_not_reported_as_one() {
    all_fixes();
    let straight = |rx, ry| {
        nurbs_face([
            circle_row(0.0, 0.0, rx, ry, 0.0),
            circle_row(0.0, 0.0, rx, ry, 20.0),
        ])
    };
    // radii (5, 5): the cylinder; an oval of radii 5 and 5.01 is not
    assert!(matches!(
        recognised(&straight(5.0, 5.0)),
        Some(Analytic::Cylinder { .. })
    ));
    assert_eq!(recognised(&straight(5.0, 5.01)), None);
    // a cylinder with one control point of the top ring 1e-3 off
    let mut record = straight(5.0, 5.0);
    if let Surface::RationalSpline { homogeneous, .. } = &mut record.faces[0].surface {
        homogeneous[2][1][0] += 1e-3;
    }
    assert_eq!(recognised(&record), None);
    assert_eq!(*FaceSurface::of(&record, 0).unwrap().exact(), Exact::Nurbs);
}

#[test]
fn hostile_nurbs_are_never_reported_and_never_panic() {
    all_fixes();
    let good = || {
        nurbs_face([
            circle_row(0.0, 0.0, 5.0, 5.0, 0.0),
            circle_row(0.0, 0.0, 5.0, 5.0, 20.0),
        ])
    };
    let edit = |f: Edit| {
        let mut r = good();
        if let Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } = &mut r.faces[0].surface
        {
            f(u_knots, v_knots, homogeneous);
        }
        r
    };
    let cases = [
        edit(&|u, _, _| u.iter_mut().for_each(|k| *k = 0.0)),
        edit(&|_, v, _| v.iter_mut().for_each(|k| *k = 1.0)),
        edit(&|u, _, _| u.iter_mut().for_each(|k| *k = f64::NAN)),
        edit(&|u, _, _| u.truncate(3)),
        edit(&|_, _, h| h.iter_mut().flatten().for_each(|p| p[3] = 0.0)),
        edit(&|_, _, h| h[1][0][3] = 0.0),
        edit(&|_, _, h| h[3][1][3] = -1.0),
        edit(&|_, _, h| h[4][0][1] = f64::NAN),
        edit(&|_, _, h| h[2][1][0] = f64::INFINITY),
        edit(&|_, _, h| h.truncate(1)),
        edit(&|_, _, h| h.clear()),
    ];
    for (i, record) in cases.iter().enumerate() {
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            FaceSurface::of(record, 0).map(|s| s.exact().clone())
        }));
        let got = got.unwrap_or_else(|_| panic!("case {i} panicked"));
        assert!(
            !matches!(got, Ok(Exact::Recognised(_))),
            "case {i} reported {got:?}"
        );
    }
}

/// A degree-1 net of `n` x `n` control points on the square [0, 10]^2 at height 3, the point
/// (3, 3) raised by `bump`: the net's own points are the surface's at the knots k / (n - 1).
fn bumped_plane(n: usize, bump: f64) -> Record {
    let last = (n - 1) as f64;
    let knots: Vec<f64> = std::iter::once(0.0)
        .chain((0..n).map(|i| i as f64 / last))
        .chain(std::iter::once(1.0))
        .collect();
    let (mut record, _) = plate().to_record().unwrap();
    let face = &mut record.faces[0];
    face.nurbs = None;
    face.surface = Surface::Spline {
        u_knots: knots.clone(),
        v_knots: knots,
        points: (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| {
                        let z = if i == 3 && j == 3 { 3.0 + bump } else { 3.0 };
                        [10.0 * i as f64 / last, 10.0 * j as f64 / last, z]
                    })
                    .collect()
            })
            .collect(),
    };
    face.domain = [[0.0, 1.0], [0.0, 1.0]];
    record
}

#[test]
fn a_nurbs_plane_with_a_bump_between_samples_is_not_a_plane() {
    all_fixes();
    // control point (3, 3) sits at (u, v) = (3/24, 3/24), where a degree-1 surface is that
    // control point: z = 3 + bump. Not one of the 7 x 7 or the recogniser's fixed samples.
    assert!(matches!(
        recognised(&bumped_plane(25, 0.0)),
        Some(Analytic::Plane { .. })
    ));
    for bump in [1e-3, 1.0] {
        let record = bumped_plane(25, bump);
        let s = FaceSurface::of(&record, 0).unwrap();
        let p = s.point([3.0 / 24.0, 3.0 / 24.0]).unwrap();
        assert!((p[2] - (3.0 + bump)).abs() <= 1e-9, "{p:?}");
        assert_eq!(*s.exact(), Exact::Nurbs, "bump {bump}");
    }
}

/// A rational face from knots and a homogeneous net, its domain the knots' range.
fn rational_face(u: Vec<f64>, v: Vec<f64>, net: Net) -> Record {
    let (mut record, _) = plate().to_record().unwrap();
    let face = &mut record.faces[0];
    face.nurbs = None;
    face.domain = [[u[0], u[u.len() - 1]], [v[0], v[v.len() - 1]]];
    face.surface = Surface::RationalSpline {
        u_knots: u,
        v_knots: v,
        homogeneous: net,
    };
    record
}

#[test]
fn a_recogniser_that_fails_leaves_the_face_a_nurbs_not_a_refusal() {
    all_fixes();
    let strip = vec![0.0, 0.0, 1.0, 1.0];
    // a degree-200 freeform strip, and a degree-40 plane strip
    for (deg, freeform) in [(200usize, true), (40, false)] {
        let mut u = vec![0.0; deg + 1];
        u.extend(vec![1.0; deg + 1]);
        let net: Net = (0..=deg)
            .map(|i| {
                let x = i as f64;
                let z = if freeform { 1e-3 * x * x } else { 0.0 };
                vec![[x, z, 0.0, 1.0], [x, 5.0, z + 1.0, 1.0]]
            })
            .collect();
        let got =
            FaceSurface::of(&rational_face(u, strip.clone(), net), 0).map(|s| s.exact().clone());
        match got {
            // the degree-40 strip is a plane: either answer, never a refusal
            Ok(Exact::Nurbs | Exact::Recognised(_)) if !freeform => {}
            Ok(Exact::Nurbs) => {}
            other => panic!("degree {deg}: {other:?}"),
        }
    }
    // control points all at one point, and a ring of radius 0
    let net: Net = (0..9).map(|_| vec![[0.0, 0.0, 0.0, 1.0]; 2]).collect();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    let got = FaceSurface::of(&rational_face(knots, strip, net), 0).map(|s| s.exact().clone());
    assert!(matches!(got, Ok(Exact::Nurbs)), "{got:?}");
}

/// The standard 9 x 9 rational biquadratic torus about the Z axis through (0, 0, 0): the circle
/// of radius `small` about (`big`, 0) in the (rho, z) plane, revolved.
fn torus_face(big: f64, small: f64) -> Record {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let unit = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    let net: Net = unit
        .iter()
        .map(|&(x, y, wi)| {
            unit.iter()
                .map(|&(c, s, wj)| {
                    let (rho, z, w) = (big + small * c, small * s, wi * wj);
                    [rho * x * w, rho * y * w, z * w, w]
                })
                .collect()
        })
        .collect();
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    rational_face(knots.clone(), knots, net)
}

#[test]
fn a_nurbs_torus_is_reported_as_its_torus() {
    all_fixes();
    for (big, small) in [(10.0, 2.0), (10.0, 1e-3), (2.0, 2.0)] {
        let record = torus_face(big, small);
        let Some(Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        }) = recognised(&record)
        else {
            panic!(
                "R{big} r{small} not a torus: {:?}",
                FaceSurface::of(&record, 0).map(|s| s.exact().clone())
            );
        };
        assert!(length(centre) <= 1e-9, "centre {centre:?}");
        assert!(
            axis[0].abs() <= 1e-9 && axis[1].abs() <= 1e-9 && (axis[2].abs() - 1.0).abs() <= 1e-9
        );
        assert!((major - big).abs() <= 1e-9 && (minor - small).abs() <= 1e-9);
    }
}

#[test]
fn a_nurbs_sphere_is_reported_as_its_sphere() {
    all_fixes();
    // a sphere of radius 5 about (1, 2, 3): the semicircle profile (rho, z) = 5 (cos t, sin t),
    // t in [-90, 90] degrees, as two quarter arcs (knots 0 0 0 1 1 2 2 2), revolved about Z
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let unit = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    let profile = [
        (0.0, -5.0, 1.0),
        (5.0, -5.0, w),
        (5.0, 0.0, 1.0),
        (5.0, 5.0, w),
        (0.0, 5.0, 1.0),
    ];
    let net: Net = unit
        .iter()
        .map(|&(x, y, wi)| {
            profile
                .iter()
                .map(|&(rho, z, wj)| {
                    let w = wi * wj;
                    [(1.0 + rho * x) * w, (2.0 + rho * y) * w, (3.0 + z) * w, w]
                })
                .collect()
        })
        .collect();
    let record = rational_face(
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        net,
    );
    let Some(Analytic::Sphere { centre, radius }) = recognised(&record) else {
        panic!(
            "not a sphere: {:?}",
            FaceSurface::of(&record, 0).map(|s| s.exact().clone())
        );
    };
    assert!(length(sub(centre, [1.0, 2.0, 3.0])) <= 1e-9 && (radius - 5.0).abs() <= 1e-9);
}

#[test]
fn a_nurbs_plane_in_another_parameterisation_is_its_plane() {
    all_fixes();
    let bilinear = |p: [[[f64; 3]; 2]; 2]| {
        let (mut record, _) = plate().to_record().unwrap();
        let face = &mut record.faces[0];
        face.nurbs = None;
        face.surface = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![p[0][0], p[0][1]], vec![p[1][0], p[1][1]]],
        };
        face.domain = [[0.0, 1.0], [0.0, 1.0]];
        record
    };
    // a parallelogram and a trapezoid at z = 3: their corners are coplanar
    for record in [
        bilinear([[[0., 0., 3.], [2., 4., 3.]], [[6., 0., 3.], [8., 4., 3.]]]),
        bilinear([[[0., 0., 3.], [1., 4., 3.]], [[6., 0., 3.], [5., 4., 3.]]]),
    ] {
        let Some(Analytic::Plane { point, normal }) = recognised(&record) else {
            panic!(
                "not a plane: {:?}",
                FaceSurface::of(&record, 0).map(|s| s.exact().clone())
            );
        };
        assert!((point[2] - 3.0).abs() <= 1e-9);
        assert!(
            normal[0].abs() <= 1e-9
                && normal[1].abs() <= 1e-9
                && (normal[2].abs() - 1.0).abs() <= 1e-9
        );
    }
}

#[test]
fn a_cylinder_with_a_slight_taper_is_a_cylinder_and_a_real_taper_is_a_cone() {
    all_fixes();
    // the radius differs by d over 20: the largest distance to the cylinder of radius 5 + d / 2
    // is d / 2, far below the zone tolerance 1e-5 for d <= 1e-6
    for d in [1e-12, 1e-9, 1e-7, 1e-6] {
        let record = nurbs_face([
            circle_row(0.0, 0.0, 5.0, 5.0, 0.0),
            circle_row(0.0, 0.0, 5.0 + d, 5.0 + d, 20.0),
        ]);
        let Some(Analytic::Cylinder { radius, axis, .. }) = recognised(&record) else {
            panic!(
                "d {d}: {:?}",
                FaceSurface::of(&record, 0).map(|s| s.exact().clone())
            );
        };
        assert!(
            (radius - (5.0 + d / 2.0)).abs() <= 1e-9 + 1e-12,
            "d {d} radius {radius}"
        );
        assert!(axis[0].abs() <= 1e-9 && axis[1].abs() <= 1e-9);
    }
    // 1e-3 over 20 is a cone of half-angle atan(5e-5): 5e-4 from the cylinder of the middle radius
    let record = nurbs_face([
        circle_row(0.0, 0.0, 5.0, 5.0, 0.0),
        circle_row(0.0, 0.0, 5.001, 5.001, 20.0),
    ]);
    let Some(Analytic::Cone { half_angle, .. }) = recognised(&record) else {
        panic!(
            "{:?}",
            FaceSurface::of(&record, 0).map(|s| s.exact().clone())
        );
    };
    assert!((half_angle - (5e-5_f64).atan()).abs() <= 1e-9);
}

/// A rational biquadratic net of the cylinder about Z whose three rows, at z = 0, 10, 20, have
/// radii 5, 5 + `b`, 5 (control rows, v knots 0 0 0 1 1 1): a bulged barrel.
fn barrel_face(b: f64) -> Record {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let unit = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    let net: Net = unit
        .iter()
        .map(|&(x, y, w)| {
            [(5.0, 0.0), (5.0 + b, 10.0), (5.0, 20.0)]
                .iter()
                .map(|&(r, z)| [r * x * w, r * y * w, z * w, w])
                .collect()
        })
        .collect();
    let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    rational_face(u, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], net)
}

#[test]
fn a_bulged_barrel_is_not_a_spindle_torus_and_stays_a_nurbs() {
    all_fixes();
    // The profile rho(v) is the parabola through the control rows: at v = 1/2 it is
    // 0.25 * 5 + 0.5 * (5 + b) + 0.25 * 5 = 5 + b / 2, at z = 10, on the u = 0 meridian.
    for b in [1e-5, 1e-4, 1e-3] {
        let record = barrel_face(b);
        let s = FaceSurface::of(&record, 0).unwrap();
        let p = s.point([0.0, 0.5]).unwrap();
        assert!(
            (p[0] - (5.0 + b / 2.0)).abs() <= 1e-9 && p[1].abs() <= 1e-9,
            "{p:?}"
        );
        assert_eq!(*s.exact(), Exact::Nurbs, "b {b}");
        // and the nearest point of a point on the face is that point, not its mirror
        let c = s.closest_point(p, [0.0, 0.5]).unwrap();
        assert!(c.distance <= 1e-9, "b {b}: {c:?}");
    }
}

#[test]
fn an_exact_lemon_is_not_reported_as_a_torus() {
    all_fixes();
    // the circle of radius 18.03 about (10, 0) in the (rho, z) plane revolved: major 10 below
    // minor 18.03, a spindle torus whose inner sheet is a face the ring-torus model has no
    // nearest point for
    let record = torus_face(10.0, 18.03);
    assert_eq!(recognised(&record), None);
    assert!(matches!(
        FaceSurface::of(&record, 0).map(|s| s.exact().clone()),
        Ok(Exact::Nurbs)
    ));
}

/// A degree-3 net of `n` x `n` control points on the square [0, 10]^2 at height 3, uniform
/// knots.
fn planar_cubic(n: usize) -> Record {
    let knots = |n: usize| -> Vec<f64> {
        let spans = (n - 3) as f64;
        let mut k = vec![0.0; 4];
        k.extend((1..n - 3).map(|i| i as f64 / spans));
        k.extend([1.0; 4]);
        k
    };
    let last = (n - 1) as f64;
    let (mut record, _) = plate().to_record().unwrap();
    let face = &mut record.faces[0];
    face.nurbs = None;
    face.surface = Surface::Spline {
        u_knots: knots(n),
        v_knots: knots(n),
        points: (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| [10.0 * i as f64 / last, 10.0 * j as f64 / last, 3.0])
                    .collect()
            })
            .collect(),
    };
    face.domain = [[0.0, 1.0], [0.0, 1.0]];
    record
}

#[test]
fn a_large_planar_net_is_recognised_by_its_control_points() {
    all_fixes();
    // No wall-clock bound (a loaded runner would flake): the answers of the large-net path, the
    // control-point plane test, are asserted. Before it, every Bezier patch of a 100 x 100 net
    // was decomposed and checked (0.9 s there, 14.9 s at 400 x 400).
    let record = planar_cubic(100);
    let got = recognised(&record);
    let Some(Analytic::Plane { point, normal }) = got else {
        panic!("not a plane: {got:?}");
    };
    assert!((point[2] - 3.0).abs() <= 1e-9 && (normal[2].abs() - 1.0).abs() <= 1e-9);

    assert!(matches!(
        recognised(&planar_cubic(400)),
        Some(Analytic::Plane { .. })
    ));
    // a net of either size with one interior control point lifted is no plane
    for n in [100, 400] {
        let mut lifted = planar_cubic(n);
        if let Surface::Spline { points, .. } = &mut lifted.faces[0].surface {
            points[n / 2][n / 2][2] += 1e-3;
        }
        assert_eq!(recognised(&lifted), None, "{n} x {n}");
    }
}

#[test]
fn a_near_horn_spindle_torus_stays_a_nurbs_but_the_horn_is_a_torus() {
    all_fixes();
    // R = 1e4, r = R (1 + 9e-10): the tube is wider than the ring by 9e-6, past half the zone
    // tolerance (1e-5), so the inner sheet is off the ring torus by more than the zone and the
    // face is no torus; the nearest point of a ring torus there was 1.8e-5 off.
    let big = 1e4;
    let record = torus_face(big, big * (1.0 + 9e-10));
    assert_eq!(recognised(&record), None);
    assert!(matches!(
        FaceSurface::of(&record, 0).map(|s| s.exact().clone()),
        Ok(Exact::Nurbs)
    ));
    // the horn, tube equal to ring, is the whole of one revolved circle and is a torus
    assert!(matches!(
        recognised(&torus_face(big, big)),
        Some(Analytic::Torus { .. })
    ));
}
