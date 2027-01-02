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
//! - An offset sheet's curvature is its definition's `S + d n`, not its net's: the offset by 2 of
//!   the parabola `y = 5 - x^2 / 20`, whose radius is `10 (1 + x^2 / 100)^(3/2)`, towards its
//!   centres of curvature bends at that radius less 2, whatever net the face has (#36576).
//! - A cylinder's side face (radius 10 on Z, its seam on x = 10, y = 0): the nearest point of a
//!   point level with the seam, on it, outside or inside it or 1e-9 round from it, searched from
//!   the middle of the face's parameter box (the angle pi, the farthest point of the circle), is
//!   the point of the circle at the query's angle, at the radius's difference (#30531), to 1e-9,
//!   and to the kernel's seam snap (1e-7) where that point is within it of the seam.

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
use solidcore_ops::face_surface::{support_plane, Analytic, Exact, FaceSurface};
use solidcore_ops::session::certifying;
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp, Error};
use solidcore_record::brep::blend::{
    BlendDefinition, NurbsSurfaceRecord, OffsetDefinitionRecord, ParameterMapRecord,
};
use solidcore_record::brep::{Brep as Record, Surface};

const TOL: f64 = 1e-12;

/// A sheet in y = -2.5 whose x runs 0, 9, 3 (Bezier controls) turns at u = 9/15 and runs back:
/// its x covers 0 to 5.4 and then 5.4 to 3, so 30 mm of height gives (5.4 + 2.4) 30 = 234 mm2
/// where its outline encloses 3 x 30 = 90. It lies in a plane but is no flat side of a part.
/// The same net with the turn taken out (0, 1, 3) is one, its area those 90 mm2.
#[test]
fn a_flat_sheet_folded_over_itself_is_no_plane() {
    use solidcore_ops::face_surface::spline_plane;
    let (mut record, _) = make_box([0.0; 3], [1.0; 3]).unwrap().to_record().unwrap();
    for (middle, flat) in [(9.0, false), (1.0, true)] {
        record.faces[0].surface = Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: [0.0, middle, 3.0]
                .map(|x| vec![[x, -2.5, 0.0], [x, -2.5, -30.0]])
                .to_vec(),
        };
        record.faces[0].nurbs = None;
        record.faces[0].domain = [[0.0, 1.0]; 2];
        for forward in [false, true] {
            let plane = spline_plane(&record, 0, forward).unwrap();
            assert_eq!(plane.is_some(), flat, "middle control {middle}");
        }
    }
}

/// A first-leg side of the reported sweep is 8 by 30 mm on y = -2.5.
/// Rational weights change its parameters, but not that supporting plane.
/// A warped corner, even 0.001 mm away, must keep its spline classification.
#[test]
fn a_spline_plane_is_proved_from_its_whole_hull_with_its_shell_sense() {
    use solidcore_ops::face_surface::spline_plane;
    let (mut record, _) = make_box([0.0; 3], [1.0; 3]).unwrap().to_record().unwrap();
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    for rational in [false, true] {
        for warp in [0.0, 0.001] {
            let points = vec![
                vec![[-4.0, -2.5, 0.0], [-4.0, -2.5, -30.0]],
                vec![[4.0, -2.5, 0.0], [4.0, -2.5 + warp, -30.0]],
            ];
            record.faces[0].surface = if rational {
                Surface::RationalSpline {
                    u_knots: knots.clone(),
                    v_knots: knots.clone(),
                    homogeneous: points
                        .iter()
                        .map(|row| {
                            row.iter()
                                .zip([1.0, 2.0])
                                .map(|(&[x, y, z], w)| [x * w, y * w, z * w, w])
                                .collect()
                        })
                        .collect(),
                }
            } else {
                Surface::Spline {
                    u_knots: knots.clone(),
                    v_knots: knots.clone(),
                    points,
                }
            };
            record.faces[0].nurbs = None;
            record.faces[0].domain = [[0.0, 1.0]; 2];
            let before = record.clone();
            for forward in [false, true] {
                let plane = spline_plane(&record, 0, forward).unwrap();
                if warp > 0.0 {
                    assert!(plane.is_none());
                } else {
                    let plane = plane.unwrap();
                    assert!((plane.origin[1] + 2.5).abs() < TOL);
                    let normal = [0.0, if forward { 1.0 } else { -1.0 }, 0.0];
                    assert!(length(sub(plane.normal, normal)) < TOL);
                }
            }
            assert_eq!(record, before, "a plane query must not rewrite the body");
        }
    }
}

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
        f.surface = f.nurbs.take().unwrap().into_inner();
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
fn an_offset_sheets_curvature_is_its_definitions() {
    all_fixes();
    // the quadratic Bezier (-10, 0), (0, 10), (10, 0) extruded 20 along z: y = 5 - x^2 / 20
    let points: Vec<[f64; 3]> = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)]
        .iter()
        .flat_map(|&(x, y)| [[x, y, 0.0], [x, y, 20.0]])
        .collect();
    let (u_knots, v_knots) = (vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 1., 1.]);
    // the face's net is the parabola itself, 2 off the definition, so a reading of the net shows;
    // it is raised to degree 3 each way, the least an offset's proof takes
    let third = 1.0 / 3.0;
    let cubic = vec![0., 0., 0., 0., 1., 1., 1., 1.];
    let net = Surface::Spline {
        u_knots: cubic.clone(),
        v_knots: cubic,
        points: [
            (-10.0, 0.0),
            (-10.0 * third, 20.0 * third),
            (10.0 * third, 20.0 * third),
            (10.0, 0.0),
        ]
        .iter()
        .map(|&(x, y)| {
            [0.0, 20.0 * third, 40.0 * third, 20.0]
                .iter()
                .map(|&z| [x, y, z])
                .collect()
        })
        .collect(),
    };
    let (mut record, _) = make_box([0.0; 3], [1.0; 3]).unwrap().to_record().unwrap();
    let f = &mut record.faces[0];
    f.nurbs = Some(net.into());
    f.domain = [[0.0, 1.0], [0.0, 1.0]];
    f.surface = Surface::Blend {
        definition: Box::new(BlendDefinition::Offset(Box::new(OffsetDefinitionRecord {
            base: NurbsSurfaceRecord {
                u_degree: 2,
                v_degree: 1,
                u_count: 3,
                v_count: 2,
                u_knots,
                v_knots,
                points,
                weights: None,
            },
            distance: 2.0,
            bound: 1e-6,
            map: ParameterMapRecord {
                a: [0.0, 0.0],
                b: [1.0, 1.0],
                swapped: false,
            },
        }))),
    };
    // a reader that proves the net refuses this one; one that takes its bound as stated reads it
    assert!(matches!(
        FaceSurface::of(&record, 0),
        Err(Error::DefinitionNotCertified { face: 0, .. })
    ));
    let s = certifying(false, || FaceSurface::of(&record, 0)).unwrap();
    for a in FRACTIONS {
        let x = -10.0 + 20.0 * a;
        let want = 10.0 * det::powf(1.0 + x * x / 100.0, 1.5) - 2.0;
        let [k1, k2] = s.principal_curvatures(at(&s, a, 0.3)).unwrap();
        let radius = 1.0 / k1.abs().max(k2.abs());
        assert!(
            (radius - want).abs() <= 1e-9,
            "x = {x}: {radius}, want {want}"
        );
        assert!(k1.abs().min(k2.abs()) <= TOL, "straight along z");
        // the point read is the definition's, 2 in along the parabola's normal, not the net's
        let slope = (1.0 + x * x / 100.0).sqrt();
        let on = [
            x - 2.0 * x / (10.0 * slope),
            5.0 - x * x / 20.0 - 2.0 / slope,
            6.0,
        ];
        let p = s.curvature_point(at(&s, a, 0.3)).unwrap();
        assert!(length(sub(p, on)) <= 1e-9, "x = {x}: {p:?}, want {on:?}");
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

#[test]
fn a_point_on_a_cylinders_seam_is_its_own_nearest_from_the_middle() {
    all_fixes();
    // radius 10, height 20, axis Z, base at the origin: the side face's seam is x = 10, y = 0,
    // and the middle of its parameter box is the angle pi, the point (-10, 0, z)
    let (record, _) = make_cylinder([0.0; 3], 10.0, 20.0)
        .unwrap()
        .to_record()
        .unwrap();
    let side = (0..record.faces.len())
        .find(|&i| matches!(record.faces[i].surface, Surface::Cylinder { .. }))
        .map(|i| FaceSurface::of(&record, i).unwrap())
        .unwrap();
    // a point of the circle within the kernel's seam snap of the seam, the default zone
    // tolerance 1e-5 over 100, is inverted, so evaluated, as the seam point: a foot that close
    // to the seam is found to within that snap
    let snap = 1e-5 / 100.0;
    for (rho, angle, bound) in [
        (10.0, 0.0, 1e-9),
        (12.0, 0.0, 1e-9),
        (5.0, 0.0, 1e-9),
        (10.0, 1e-10, snap + 1e-9),
        (10.0, -1e-10, snap + 1e-9),
        (10.0, 1e-8, snap + 1e-9),
        (10.0, -1e-8, snap + 1e-9),
        (10.0, 0.5 * std::f64::consts::PI, 1e-9),
    ] {
        let (c, s) = (f64::cos(angle), f64::sin(angle));
        let q = [rho * c, rho * s, 10.0];
        // the closed form: the point of the circle at the query's angle
        let foot = [10.0 * c, 10.0 * s, 10.0];
        let near = side.closest_point_from_middle(q).unwrap();
        assert!(
            length(sub(near.point, foot)) <= bound,
            "{q:?}: {near:?}, not {foot:?}"
        );
        assert!(
            (near.distance - (rho - 10.0_f64).abs()).abs() <= bound,
            "{q:?}: {near:?}"
        );
    }
}

/// The bilinear net over [0, 40] x [0, 30] in the plane through `o` along `u` and `v` (unit and
/// square), its middle row and column in, and its middle point `bow` off the plane.
fn flat_net(o: [f64; 3], u: [f64; 3], v: [f64; 3], bow: f64) -> Vec<Vec<[f64; 3]>> {
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let point = |i: usize, j: usize| {
        let flat = add(o, add(scale(u, 20.0 * i as f64), scale(v, 15.0 * j as f64)));
        add(flat, scale(n, if (i, j) == (1, 1) { bow } else { 0.0 }))
    };
    (0..3)
        .map(|i| (0..3).map(|j| point(i, j)).collect())
        .collect()
}

fn quadratic(points: Vec<Vec<[f64; 3]>>) -> Surface {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    Surface::Spline {
        u_knots: knots.clone(),
        v_knots: knots,
        points,
    }
}

fn weighted(points: &[Vec<[f64; 3]>], middle: f64) -> Surface {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let homogeneous = points.iter().enumerate().map(|(i, row)| {
        let weigh = |(j, p): (usize, &[f64; 3])| {
            let w = if (i, j) == (1, 1) { middle } else { 1.0 };
            [p[0] * w, p[1] * w, p[2] * w, w]
        };
        row.iter().enumerate().map(weigh).collect()
    });
    Surface::RationalSpline {
        u_knots: knots.clone(),
        v_knots: knots,
        homogeneous: homogeneous.collect(),
    }
}

/// #44226: a spline whose control net lies in a plane is that plane; one bowed off it is not,
/// however little past the rounding of its points.
#[test]
fn a_flat_spline_lies_in_the_plane_of_its_net() {
    // square to the axes, and in the orthonormal frame of thirds away from the origin
    let square = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let third = 1.0 / 3.0;
    let askew = (
        [158.8686, -121.3644, 83.927],
        [third, 2.0 * third, 2.0 * third],
        [2.0 * third, third, -2.0 * third],
    );
    for (o, u, v) in [square, askew] {
        let flat = flat_net(o, u, v, 0.0);
        for surface in [quadratic(flat.clone()), weighted(&flat, 3.0)] {
            let Some(Analytic::Plane { point, normal }) = support_plane(&surface) else {
                panic!("not a plane: {surface:?}");
            };
            let long = length(normal);
            assert!((long - 1.0).abs() < TOL, "{normal:?}");
            assert!(dot(normal, u).abs() < TOL && dot(normal, v).abs() < TOL);
            assert!(dot(normal, sub(point, o)).abs() < 1e-10, "{point:?}");
        }
        for bow in [1e-9, 1e-3, -5.0] {
            let bowed = flat_net(o, u, v, bow);
            assert_eq!(support_plane(&quadratic(bowed.clone())), None, "{bow}");
            assert_eq!(support_plane(&weighted(&bowed, 3.0)), None, "{bow}");
        }
        // a weight that is not positive, a net on one line, and no net
        assert_eq!(support_plane(&weighted(&flat, -0.5)), None);
        assert_eq!(support_plane(&weighted(&flat, 0.0)), None);
        assert_eq!(support_plane(&weighted(&flat, f64::NAN)), None);
        assert_eq!(support_plane(&quadratic(flat_net(o, u, u, 0.0))), None);
        assert_eq!(support_plane(&quadratic(Vec::new())), None);
        assert!(support_plane(&Surface::Plane {
            origin: o,
            u_axis: u,
            v_axis: v
        })
        .is_some());
        assert_eq!(
            support_plane(&Surface::Plane {
                origin: o,
                u_axis: u,
                v_axis: u
            }),
            None
        );
    }
}
