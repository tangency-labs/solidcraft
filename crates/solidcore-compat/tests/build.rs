// Written for solidcorex. Apache-2.0.
//! Records to the kernel's geometry and draft (research 86 `IS2`), against closed forms: the
//! volume and area of a tetrahedron, a body with a void, a sheet and a cylinder with its seam;
//! each record surface's normal against the record's own `dS/du x dS/dv`; each conic form's
//! interval against the angle; and the typed refusals.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)]

mod common;

use core::f64::consts::{FRAC_PI_2, PI, TAU};

use common::fixtures::*;
use scx_brep::op::{Cx, NoTrace, Scratch, Settings};
use scx_brep::{Brep, Document, EdgeShape, UseGeom};
use scx_curve::Curve;
use solidcraft_solidcore_compat::build::{
    BuildCause, BuildError, Built, Kept, Why, build, curve, offset_bound, surface,
};
use solidcraft_solidcore_compat::record::blend::{
    BlendDefinition, NurbsSurfaceRecord, OffsetDefinitionRecord, ParameterMapRecord,
};
use solidcraft_solidcore_compat::record::{
    self, Face, Frame, Loop, OrientedFace, Shell, Site, StructureCause, Surface,
};
use scx_mass::{MassSpec, RelAccuracy, mass};
use scx_num::budget::{Budget, Stop};
use scx_num::cert::Owed;
use scx_num::error::ErrorKind;
use scx_num::extent2d::Extent2d;
use scx_num::fmath::{cos, ln, sin, tan};
use scx_num::units::Length;
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3};
use scx_nurbs::{Approach, KnotVector};
use scx_nurbs_surface::{Net, NurbsSurface, ParamAxis};
use scx_surface::{Offset, ProceduralError};

fn run<R>(f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
    let (doc, settings, stop) = (Document::default(), Settings::new(), Stop::new());
    let mut scratch = Scratch::default();
    let mut cx = Cx::new(&doc, &settings, &mut scratch, &stop, &NoTrace);
    f(&mut cx)
}

fn build_it(b: &record::Brep) -> Result<Built, BuildError> {
    build(
        b,
        &Document::default(),
        &mut Budget::unlimited(),
        &Stop::new(),
    )
}

fn finished(b: &record::Brep) -> Brep {
    let built = build_it(b).unwrap_or_else(|e| panic!("{e:?}"));
    built
        .draft
        .finish(&Document::default())
        .unwrap_or_else(|u| panic!("{u:?}"))
        .0
}

/// (volume, area) of `b`.
fn measures(b: &Brep) -> (f64, f64) {
    run(|cx| {
        let spec = MassSpec::new(RelAccuracy::new(1e-10).unwrap()).with_about(Point3::ORIGIN);
        let m = mass(b, &spec, cx.scratch, &mut cx.budget(), cx.stop).unwrap();
        (m.volume, m.area)
    })
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} against {b}");
}

#[test]
fn a_tetrahedron_has_its_closed_form_volume_and_area() {
    let b = finished(&tetra());
    let (v, a) = measures(&b);
    near(v, 1.0 / 6.0, 1e-12, "volume");
    near(a, 1.5 + 3f64.sqrt() / 2.0, 1e-12, "area");
}

/// SolidCraft's `a_stored_body_with_a_tolerance_over_the_limit_is_still_a_body`
/// (`crates/kernel-solidcore/src/native.rs`, #37498) and
/// `a_loose_step_part_saved_by_an_older_version_can_be_measured`: 0.70.0 stored loose parts with
/// edge and vertex tolerances past the 1 mm a body of the pin may have, so that nothing could
/// measure them. Here a tolerance is what the entity states of itself, with no most: a
/// tetrahedron of legs 10 with one edge and its ends stating 1.04 opens, keeps that
/// statement (half of it, a radius) and measures its closed form.
#[test]
fn a_stored_body_with_a_tolerance_past_a_millimetre_opens_and_measures() {
    let small = tetra();
    let mut b = faceted(
        &TETRA.map(|p| p.map(|x| 10.0 * x)),
        &[&TETRA_FACES],
        small.regions,
    );
    b.edges[0].tolerance = 1.04;
    for v in b.edges[0].vertices {
        b.vertices[v as usize].tolerance = 1.04;
    }
    let body = finished(&b);
    let (v, a) = measures(&body);
    near(v, 1000.0 / 6.0, 1e-9, "volume");
    near(a, 100.0 * (1.5 + 3f64.sqrt() / 2.0), 1e-9, "area");
    let stating: Vec<f64> = body
        .edges()
        .filter_map(|e| e.accuracy().map(|r| r.acc.length().mm()))
        .collect();
    assert_eq!(stating, [0.52]);
}

#[test]
fn a_void_is_taken_out_of_the_volume() {
    let b = finished(&hollow());
    let (v, a) = measures(&b);
    near(v, (1.0 - 1e-3) / 6.0, 1e-12, "volume");
    // The cavity's faces count in the area too.
    let outer = 1.5 + 3f64.sqrt() / 2.0;
    near(a, outer * (1.0 + 1e-2), 1e-12, "area");
}

#[test]
fn a_sheet_is_its_area() {
    let b = finished(&sheet());
    let (_, a) = measures(&b);
    near(a, 1.0, 1e-12, "area");
}

#[test]
fn record_positions_are_ids() {
    let r = hollow();
    let built = build_it(&r).unwrap();
    let i = &built.index;
    assert_eq!(i.regions.len(), r.regions.len());
    assert_eq!(i.shells.len(), r.shells.len());
    assert_eq!(i.faces.len(), r.faces.len());
    assert_eq!(i.edges.len(), r.edges.len());
    assert_eq!(i.vertices.len(), r.vertices.len());
    for (k, f) in i.faces.iter().enumerate() {
        assert_eq!(f.raw() as usize, k);
    }
    for (k, e) in i.edges.iter().enumerate() {
        assert_eq!(e.raw() as usize, k);
    }
    for (k, v) in i.vertices.iter().enumerate() {
        assert_eq!(v.raw() as usize, k);
    }
    // Both shells are closed: two kernel shells each.
    assert!(i.shells.iter().all(|s| s.outside.is_some()));
    assert!(built.forms.is_empty() && built.stored.is_empty());
}

#[test]
fn a_cylinder_with_its_seam_is_pi_r_squared_h() {
    let (r, h) = (2.0, 3.0);
    let b = finished(&cylinder(r, h));
    let (v, a) = measures(&b);
    near(v, PI * r * r * h, 1e-9, "volume");
    near(a, TAU * r * (r + h), 1e-9, "area");
}

#[test]
fn a_conic_edge_is_its_label_over_the_angles_its_form_turns() {
    let r = 2.0;
    let rec = cylinder(r, 3.0);
    // The bottom circle (edge 0 after the canonical renumbering) over its whole form.
    let whole = curve(&rec.edges[0], 1e-9).unwrap();
    assert!(matches!(whole.curve, Curve::Circle(_)));
    near(whole.interval.min(), 0.0, 1e-12, "start");
    near(whole.interval.length(), TAU, 1e-12, "turn");
    // A part of it: the form's parameter is a quarter per unit, so [1, 3] is half a turn from
    // the quarter.
    let mut part = rec.edges[0].clone();
    part.interval = [1.0, 3.0];
    let c = curve(&part, 1e-9).unwrap();
    near(c.interval.min(), FRAC_PI_2, 1e-9, "start");
    near(c.interval.length(), PI, 1e-9, "turn");
    // And the ends are where the form is.
    let record::Curve::RationalSpline { .. } = part.nurbs.as_ref().unwrap() else {
        panic!("a rational form")
    };
    let p0 = c.curve.point(c.interval.min());
    near(p0.x, 0.0, 1e-9, "x");
    near(p0.y, r, 1e-9, "y");
    // One that crosses the angle -pi: a form starting at its back.
    let mut back = rec.edges[0].clone();
    back.interval = [2.0, 4.0];
    let c = curve(&back, 1e-9).unwrap();
    near(c.interval.length(), PI, 1e-9, "turn");
    let p = c.curve.point(c.interval.min());
    near(p.x, -r, 1e-9, "x");
}

#[test]
fn an_ellipse_form_turns_in_its_own_angle() {
    let (a, b) = (3.0, 1.5);
    let mut e = cylinder(1.0, 1.0).edges[0].clone();
    // The unit circle's form squeezed to the ellipse of semi-axes a and b about the z axis.
    let record::Curve::RationalSpline { knots, homogeneous } = e.nurbs.clone().unwrap() else {
        panic!()
    };
    e.nurbs = Some(record::Curve::RationalSpline {
        knots,
        homogeneous: homogeneous
            .iter()
            .map(|h| [h[0] * a, h[1] * b, h[2], h[3]])
            .collect(),
    });
    e.curve = record::Curve::Ellipse {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radii: [a, b],
    };
    e.interval = [0.0, 1.0];
    let c = curve(&e, 1e-9).unwrap();
    near(c.interval.min(), 0.0, 1e-12, "start");
    // A quarter of the form is a quarter of the angle: the ellipse's own angle, not the polar one.
    near(c.interval.length(), FRAC_PI_2, 1e-9, "turn");
    let end = c.curve.point(c.interval.max());
    near(end.x, 0.0, 1e-9, "x");
    near(end.y, b, 1e-9, "y");
}

#[test]
fn a_form_off_its_label_or_turning_the_wrong_way_is_refused() {
    let rec = cylinder(2.0, 3.0);
    // The label's radius is not the form's.
    let mut e = rec.edges[0].clone();
    if let record::Curve::Circle { radius, .. } = &mut e.curve {
        *radius = 2.001;
    }
    match curve(&e, 1e-6).unwrap_err().cause {
        BuildCause::FormOffLabel {
            distance,
            allowance,
        } => {
            near(distance, 1e-3, 1e-6, "distance");
            assert_eq!(allowance, 1e-6);
        }
        other => panic!("{other:?}"),
    }
    // The same radius within the allowance.
    curve(&e, 2e-3).unwrap();

    // A clockwise form: the points reversed, the knots mirrored.
    let mut e = rec.edges[0].clone();
    if let Some(record::Curve::RationalSpline { knots, homogeneous }) = &mut e.nurbs {
        homogeneous.reverse();
        let top = *knots.last().unwrap();
        *knots = knots.iter().rev().map(|k| top - k).collect();
    }
    let err = curve(&e, 1e-9).unwrap_err();
    assert_eq!(
        (err.cause, err.kind()),
        (BuildCause::FormDirection, ErrorKind::Refused)
    );

    // A line whose form runs the other way.
    let mut l = tetra().edges[0].clone();
    l.nurbs = Some(record::Curve::Spline {
        knots: vec![0., 0., 1., 1.],
        points: match &l.curve {
            record::Curve::Line { start, end } => vec![*end, *start],
            _ => panic!("a line"),
        },
    });
    assert_eq!(curve(&l, 1e-9).unwrap_err().cause, BuildCause::FormBackward);

    // An intersection curve has only its leader.
    let mut x = tetra().edges[0].clone();
    x.curve = record::Curve::SurfaceIntersection {
        surfaces: Box::new([
            Surface::Plane {
                origin: [0.; 3],
                u_axis: [1., 0., 0.],
                v_axis: [0., 1., 0.],
            },
            Surface::Plane {
                origin: [0.; 3],
                u_axis: [0., 1., 0.],
                v_axis: [0., 0., 1.],
            },
        ]),
        leader: Box::new(record::Curve::Polyline {
            points: vec![[0.0; 3], [1., 0., 0.]],
        }),
        tolerance: 1e-6,
    };
    let err = curve(&x, 1e-9).unwrap_err();
    assert_eq!(
        (err.cause, err.kind()),
        (BuildCause::IntersectionCurve, ErrorKind::Unsupported)
    );
}

/// `P(u, v)` of a record surface as its documentation gives it, and its natural normal by
/// central differences.
fn natural_normal(p: &dyn Fn(f64, f64) -> [f64; 3], u: f64, v: f64) -> ([f64; 3], Vec3) {
    let h = 1e-6;
    let d = |a: [f64; 3], b: [f64; 3]| {
        Vec3::new(a[0] - b[0], a[1] - b[1], a[2] - b[2]) * (1.0 / (2.0 * h))
    };
    let pu = d(p(u + h, v), p(u - h, v));
    let pv = d(p(u, v + h), p(u, v - h));
    (p(u, v), pu.cross(pv).normalized().unwrap().as_vec())
}

fn face_of(surface: Surface) -> Face {
    Face {
        surface,
        nurbs: None,
        domain: [[0.0, 1.0], [0.0, 1.0]],
        loops: vec![],
    }
}

/// A frame turned: x along +y, y along +z (so z along +x), about `origin`.
fn turned(origin: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis: [0., 1., 0.],
        y_axis: [0., 0., 1.],
    }
}

/// The frame's rows: world coordinates of `a x + b y + c z`.
fn world(f: &Frame, a: f64, b: f64, c: f64) -> [f64; 3] {
    let x = f.x_axis;
    let y = f.y_axis;
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    [0, 1, 2].map(|k| f.origin[k] + a * x[k] + b * y[k] + c * z[k])
}

/// The kernel's normal at the foot of `P(u, v)` is the record's `dS/du x dS/dv`, and `P` is on
/// the kernel's surface.
fn agrees(s: Surface, p: &dyn Fn(f64, f64) -> [f64; 3], samples: &[(f64, f64)], what: &str) {
    let (surf, kept) = surface(&face_of(s), 1e-9).unwrap();
    assert_eq!(kept, Kept::Exact { owed: vec![] }, "{what}");
    for &(u, v) in samples {
        let (point, n) = natural_normal(p, u, v);
        let at = Point3::new(point[0], point[1], point[2]);
        let foot = surf
            .invert(at, None, None, &mut Budget::unlimited(), &Stop::new())
            .unwrap();
        let foot = foot.foot();
        assert!(
            foot.distance < 1e-9,
            "{what} ({u}, {v}): off by {}",
            foot.distance
        );
        let got = surf.normal(foot.at, [Approach::Above; 2]).unwrap().as_vec();
        assert!(
            got.dot(n) > 1.0 - 1e-6,
            "{what} ({u}, {v}): normals {got:?} and {n:?}"
        );
    }
}

#[test]
fn each_surface_has_the_normal_the_record_says() {
    let fr = turned([1.0, -2.0, 0.5]);
    let id = Frame {
        origin: [0.0; 3],
        x_axis: [1., 0., 0.],
        y_axis: [0., 1., 0.],
    };
    for frame in [id.clone(), fr] {
        let f = frame.clone();
        // A cylinder: origin + v z + r (cos u x + sin u y).
        let r = 1.5;
        agrees(
            Surface::Cylinder {
                frame: frame.clone(),
                radius: r,
            },
            &|u, v| world(&f, r * cos(u), r * sin(u), v),
            &[(0.3, 0.2), (2.0, -1.0), (4.5, 3.0)],
            "cylinder",
        );
        // A cone narrowing along z (negative) and widening (positive).
        for half in [-0.3, 0.4] {
            let (r0, f) = (2.0, frame.clone());
            agrees(
                Surface::Cone {
                    frame: frame.clone(),
                    radius_at_origin: r0,
                    half_angle: half,
                },
                &|u, v| {
                    let rr = r0 + v * tan(half);
                    world(&f, rr * cos(u), rr * sin(u), v)
                },
                &[(0.3, 0.2), (2.0, -0.5), (5.0, 0.7)],
                "cone",
            );
        }
        // A sphere: u the longitude, v the latitude.
        let f = frame.clone();
        let r = 2.5;
        agrees(
            Surface::Sphere {
                frame: frame.clone(),
                radius: r,
            },
            &|u, v| world(&f, r * cos(v) * cos(u), r * cos(v) * sin(u), r * sin(v)),
            &[(0.3, 0.2), (2.0, -0.9), (5.0, 1.2)],
            "sphere",
        );
        // A torus: (R + r cos w) D(u) + r sin w z, w = v + tube_start.
        let f = frame.clone();
        let (big, small, start) = (4.0, 1.0, 0.7);
        agrees(
            Surface::Torus {
                frame: frame.clone(),
                major_radius: big,
                minor_radius: small,
                tube_start: start,
            },
            &|u, v| {
                let w = v + start;
                world(
                    &f,
                    (big + small * cos(w)) * cos(u),
                    (big + small * cos(w)) * sin(u),
                    small * sin(w),
                )
            },
            &[(0.3, 0.2), (2.0, 3.0), (5.0, 5.5)],
            "torus",
        );
    }
    // Planes: u x v is the normal, however long and skew the axes.
    let (o, a, b) = ([1.0, 2.0, 3.0], [2.0, 0.0, 0.0], [1.0, 3.0, 0.0]);
    let at = move |u: f64, v: f64| [0, 1, 2].map(|k| o[k] + u * a[k] + v * b[k]);
    agrees(
        Surface::Plane {
            origin: o,
            u_axis: a,
            v_axis: b,
        },
        &at,
        &[(0.0, 0.0), (1.0, 2.0), (-1.0, 0.5)],
        "plane",
    );
    let through = Surface::PlaneThrough {
        origin: o,
        u_point: [o[0] + a[0], o[1] + a[1], o[2] + a[2]],
        v_point: [o[0] + b[0], o[1] + b[1], o[2] + b[2]],
    };
    agrees(
        through,
        &at,
        &[(0.0, 0.0), (1.0, 2.0)],
        "plane through three points",
    );
}

#[test]
fn a_frame_that_is_not_right_handed_or_not_square_is_refused() {
    let bad = |x: [f64; 3], y: [f64; 3]| {
        let s = Surface::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: y,
            },
            radius: 1.0,
        };
        surface(&face_of(s), 1e-9).unwrap_err().cause
    };
    assert!(
        matches!(bad([1., 0., 0.], [1., 0., 0.]), BuildCause::Frame(_)),
        "parallel"
    );
    assert!(
        matches!(bad([2., 0., 0.], [0., 1., 0.]), BuildCause::Frame(_)),
        "not unit"
    );
    // Axes square and unit, but y is not the one the cross of x and y gives: y is its own
    // cross product's witness, so a left-handed pair cannot arise from two unit square axes.
    // What can arise is a y that is not square to x within the kernel's tolerance.
    assert!(matches!(
        bad([1., 0., 0.], [0.0, 0.6, 0.8 + 1e-9]),
        BuildCause::Frame(_)
    ));
    let flat = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1., 0., 0.],
        v_axis: [2., 0., 0.],
    };
    assert_eq!(
        surface(&face_of(flat), 1e-9).unwrap_err().cause,
        BuildCause::DegeneratePlane
    );
}

#[test]
fn a_label_the_kernel_refuses_is_a_name_for_its_form() {
    // The wall of the cylinder fixture, relabelled as a cone of no angle: it is that
    // cylinder exactly (PF1247).
    let rec = cylinder(2.0, 3.0);
    let mut face = rec.faces[0].clone();
    face.surface = Surface::Cone {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radius_at_origin: 2.0,
        half_angle: 0.0,
    };
    let (s, kept) = surface(&face, 1e-9).unwrap();
    let scx_surface::Surface::Cylinder(c) = &s else {
        panic!("{s:?}")
    };
    assert_eq!(c.radius().mm(), 2.0);
    assert_eq!(kept, Kept::Exact { owed: vec![] });
    // A torus whose tube reaches the axis keeps its form.
    face.surface = Surface::Torus {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        major_radius: 1.0,
        minor_radius: 2.0,
        tube_start: 0.0,
    };
    assert_eq!(surface(&face, 1e-9).unwrap().1, Kept::Form(Why::Degenerate));
    // A spline is its net.
    let spline = rec.faces[0].nurbs.clone().unwrap();
    let (s, kept) = surface(&face_of(spline), 1e-9).unwrap();
    assert!(matches!(s, scx_surface::Surface::Nurbs(_)));
    assert_eq!(kept, Kept::Form(Why::Spline));
}

#[test]
fn a_wall_whose_form_is_off_its_cylinder_is_refused() {
    let rec = cylinder(2.0, 3.0);
    let mut face = rec.faces[0].clone();
    if let Surface::Cylinder { radius, .. } = &mut face.surface {
        *radius = 2.01;
    }
    match surface(&face, 1e-6).unwrap_err().cause {
        BuildCause::FormOffLabel { distance, .. } => near(distance, 0.01, 1e-6, "distance"),
        other => panic!("{other:?}"),
    }
}

/// Row `PF2537`: the wall's form turned along its axis (`u` up, `v` round) has the inward
/// normal over the whole face, so the cylinder is built reversed, its normal the form's.
#[test]
fn a_wall_whose_form_runs_the_other_way_is_its_cylinder_reversed() {
    let rec = cylinder(2.0, 3.0);
    let mut face = rec.faces[0].clone();
    let Some(Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    }) = face.nurbs.clone()
    else {
        panic!()
    };
    let swapped: Vec<Vec<[f64; 4]>> = (0..homogeneous[0].len())
        .map(|j| homogeneous.iter().map(|row| row[j]).collect())
        .collect();
    face.nurbs = Some(Surface::RationalSpline {
        u_knots: v_knots,
        v_knots: u_knots,
        homogeneous: swapped,
    });
    face.domain = [[0.0, 3.0], [0.0, 4.0]];
    let (s, kept) = surface(&face, 1e-9).unwrap();
    assert_eq!(kept, Kept::Exact { owed: vec![] });
    let scx_surface::Surface::Cylinder(c) = &s else {
        panic!("{s:?}")
    };
    assert_eq!(c.sense(), scx_num::frame::Sense::Reversed);
}

/// Row `PF2537`: a wall whose form runs three quarters round and then back over the last
/// quarter lies on its cylinder exactly, and its normal at the middle of its domain is the
/// outward one; over the last quarter it is inward. One point read the outward side for the
/// whole face; the side is proved over the face, and a form folded over its label is refused.
#[test]
fn a_wall_whose_form_folds_back_over_its_cylinder_is_refused() {
    let rec = cylinder(2.0, 3.0);
    let mut face = rec.faces[0].clone();
    let (r, w) = (2.0, std::f64::consts::FRAC_1_SQRT_2);
    let ring = |z: f64| -> Vec<[f64; 4]> {
        [
            [r, 0.0, 1.0],
            [r, r, w],
            [0.0, r, 1.0],
            [-r, r, w],
            [-r, 0.0, 1.0],
            [-r, -r, w],
            [0.0, -r, 1.0],
            [-r, -r, w],
            [-r, 0.0, 1.0],
        ]
        .iter()
        .map(|p| [p[0] * p[2], p[1] * p[2], z * p[2], p[2]])
        .collect()
    };
    face.nurbs = Some(Surface::RationalSpline {
        u_knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        v_knots: vec![0., 0., 3., 3.],
        homogeneous: ring(0.0)
            .into_iter()
            .zip(ring(3.0))
            .map(|(a, b)| vec![a, b])
            .collect(),
    });
    assert_eq!(
        surface(&face, 1e-9).unwrap_err().cause,
        BuildCause::FormSide
    );
    // The first three quarters alone take one side.
    face.domain = [[0., 3.], [0., 3.]];
    assert_eq!(
        surface(&face, 1e-9).unwrap().1,
        Kept::Exact { owed: vec![] }
    );
}

/// Row `PF2537`: a form within the allowance of its cylinder but square to it (a strip
/// narrower than the allowance across, in a plane through the axis) has no side against it.
#[test]
fn a_form_square_to_its_cylinder_within_the_allowance_is_refused() {
    let rec = cylinder(2.0, 3.0);
    let mut face = rec.faces[0].clone();
    let d = 2.5e-7;
    face.nurbs = Some(Surface::Spline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![
            vec![[2.0 - d, 0.0, 0.0], [2.0 - d, 0.0, 3.0]],
            vec![[2.0 + d, 0.0, 0.0], [2.0 + d, 0.0, 3.0]],
        ],
    });
    face.domain = [[0., 1.], [0., 1.]];
    assert_eq!(
        surface(&face, 1e-6).unwrap_err().cause,
        BuildCause::FormSide
    );
}

/// Row `PF2537`: a sphere's face trimmed a hair (`6e-8`, `1.1e-5`) off its form's poles, as
/// the pin's rim round tests write it (`a_round_on_a_sphere_s_rim_with_its_poles_beside_the_
/// rim_builds`, `a_round_on_a_turned_spheres_rim_builds`), has a normal too short near its
/// sides to enclose; the extent runs on to the poles, whose mean-value form is read, and the
/// side is proved there. The sphere is built as is.
#[test]
fn a_sphere_face_a_hair_off_its_forms_pole_takes_its_side() {
    let fr =
        scx_num::frame::Frame::new(Point3::ORIGIN, Vec3::new(0., 0., 1.), Vec3::new(1., 0., 0.))
            .unwrap();
    let k = scx_surface::Surface::Sphere(
        scx_surface::Sphere::new(fr, Length::from_mm(0.975), scx_num::frame::Sense::Forward)
            .unwrap(),
    );
    let n = k
        .to_nurbs(&Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0).unwrap())
        .unwrap();
    let (w, p) = (n.weights().unwrap(), n.weighted_points().unwrap());
    let homogeneous: Vec<Vec<[f64; 4]>> = p
        .rows()
        .zip(w.rows())
        .map(|(ps, ws)| {
            ps.iter()
                .zip(ws)
                .map(|(q, &w)| [q[0], q[1], q[2], w])
                .collect()
        })
        .collect();
    let d = n.domain();
    let mut face = face_of(Surface::Sphere {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radius: 0.975,
    });
    face.nurbs = Some(Surface::RationalSpline {
        u_knots: n.knots(ParamAxis::U).to_vec(),
        v_knots: n.knots(ParamAxis::V).to_vec(),
        homogeneous,
    });
    face.domain = [
        [d.x_min(), d.x_max()],
        [d.y_min() + 6e-8, d.y_max() - 1.1e-5],
    ];
    let (s, kept) = surface(&face, 1e-6).unwrap();
    assert!(matches!(kept, Kept::Exact { .. }), "{kept:?}");
    assert!(matches!(s, scx_surface::Surface::Sphere(_)), "{s:?}");
}

/// Rows `PF6775`, `PF6664`: a form turned over beside a light line by less than the allowance. Its first
/// line runs `2^-30` mm backwards round the wall and is a point for its small weight, or `2^-52` mm with
/// no weight. The wall is its cylinder, and the sign it has no
/// proof of is owed where the face reaches the line, whichever way the form runs; a face that stops
/// clear of the strip owes nothing. It was exact with nothing owed in both.
#[test]
fn a_form_turned_over_at_a_light_line_owes_its_side_there() {
    let light = 1.0 / (1_u64 << 28) as f64;
    let first = |bits: u32| -1.0 / (1_u64 << bits) as f64;
    let forms = [(light, first(30)), (1.0, first(52))];
    let ways = forms.iter().flat_map(|&f| [(f, false), (f, true)]);
    for ((light, first), backwards) in ways {
        let mut face = face_of(Surface::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1., 0., 0.],
                y_axis: [0., 1., 0.],
            },
            radius: 100.0,
        });
        let row = |end: f64| -> Vec<[f64; 4]> {
            (0..7)
                .map(|j| {
                    let w = if j < 5 { light } else { 1.0 };
                    let run = if j == 0 { first } else { 1.0 / 64.0 };
                    [100.0 * w, end * run * w, 10.0 * f64::from(j) * w, w]
                })
                .collect()
        };
        let ends = if backwards { [1.0, 0.0] } else { [0.0, 1.0] };
        face.nurbs = Some(Surface::RationalSpline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 0., 0., 0., 0., 1., 2., 2., 2., 2., 2., 2.],
            homogeneous: ends.map(row).to_vec(),
        });
        for (from, owes) in [(0.0, vec![Owed::RoundedPole]), (0.5, vec![])] {
            face.domain = [[0., 1.], [from, 2.]];
            let (s, kept) = surface(&face, 1e-5).unwrap();
            let scx_surface::Surface::Cylinder(c) = &s else {
                panic!("{s:?}")
            };
            let reversed = c.sense() == scx_num::frame::Sense::Reversed;
            assert_eq!(reversed, backwards, "{first} from {from}");
            assert_eq!(kept, Kept::Exact { owed: owes }, "{first} from {from}");
        }
    }
}

/// Row `PF6664`: a ball whose form's poles are points to rounding, off the origin on a turned frame, is
/// its sphere, exact by its record's own word. The sign the form has no proof of at such a pole is owed
/// where the face runs to it, and by a face clear of its poles nothing is.
#[test]
fn a_ball_whose_poles_were_rounded_owes_its_side_there() {
    let x = [0.6, 0.0, -0.8];
    let y = [0.48, 0.8, 0.36];
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let origin = [2000.0, 0.3, -1.7];
    let mut rounded = 0;
    for r in [0.7, 4.1, 33.3] {
        let at = Point3::new(origin[0], origin[1], origin[2]);
        let fr = scx_num::frame::Frame::new(at, v(x).cross(v(y)), v(x)).unwrap();
        let sense = scx_num::frame::Sense::Forward;
        let ball = scx_surface::Sphere::new(fr, Length::from_mm(r), sense).unwrap();
        let over = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0).unwrap();
        let n = scx_surface::Surface::Sphere(ball).to_nurbs(&over).unwrap();
        let d = n.domain();
        let ends = [d.y_min(), d.y_max()];
        let by_rounding = ends.iter().any(|&v| !n.one_point_exactly(ParamAxis::U, v));
        rounded += usize::from(by_rounding);
        let (w, p) = (n.weights().unwrap(), n.weighted_points().unwrap());
        let homogeneous: Vec<Vec<[f64; 4]>> = p
            .rows()
            .zip(w.rows())
            .map(|(ps, ws)| {
                let h = |(q, &w): (&[f64; 3], &f64)| [q[0], q[1], q[2], w];
                ps.iter().zip(ws).map(h).collect()
            })
            .collect();
        let mut face = face_of(Surface::Sphere {
            frame: Frame {
                origin,
                x_axis: x,
                y_axis: y,
            },
            radius: r,
        });
        face.nurbs = Some(Surface::RationalSpline {
            u_knots: n.knots(ParamAxis::U).to_vec(),
            v_knots: n.knots(ParamAxis::V).to_vec(),
            homogeneous,
        });
        let clear = 0.01 * d.y_length();
        for (off, owes) in [(0.0, by_rounding), (clear, false)] {
            face.domain = [[d.x_min(), d.x_max()], [d.y_min() + off, d.y_max() - off]];
            let (s, kept) = surface(&face, 1e-5).unwrap();
            assert!(matches!(s, scx_surface::Surface::Sphere(_)), "{s:?}");
            let owed = if owes {
                vec![Owed::RoundedPole]
            } else {
                vec![]
            };
            assert_eq!(kept, Kept::Exact { owed }, "radius {r}, {off} off");
        }
    }
    assert!(rounded > 0, "no pole here is one by rounding alone");
}

/// Row `PF8525`: a ball saved as its net alone, off the origin on a turned frame. Its record holds the
/// homogeneous points, whose quotients along a pole's side are points a rounding apart, and does not
/// say that such a side is a point. The surface built has every number of the record, its side marked
/// for what is not known, and its offset is the ball `0.25` larger, or smaller, at the poles too, and
/// owes the pole's normal. A pole the numbers show owes nothing.
#[test]
fn a_ball_saved_as_its_net_is_offset_at_its_poles() {
    let (x, y) = (Vec3::new(0.6, 0.0, -0.8), Vec3::new(0.48, 0.8, 0.36));
    let mut apart = 0;
    for (r, x0) in [
        (0.7, 20.0),
        (4.1, 2.3),
        (33.3, 7.1),
        (5.3, 0.0),
        (9.7, 11.9),
    ] {
        let at = Point3::new(x0, 0.3, -1.7);
        let fr = scx_num::frame::Frame::new(at, x.cross(y), x).unwrap();
        let sense = scx_num::frame::Sense::Forward;
        let ball = scx_surface::Sphere::new(fr, Length::from_mm(r), sense).unwrap();
        let over = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0).unwrap();
        let n = scx_surface::Surface::Sphere(ball).to_nurbs(&over).unwrap();
        let (w, p) = (n.weights().unwrap(), n.weighted_points().unwrap());
        let homogeneous: Vec<Vec<[f64; 4]>> = p
            .rows()
            .zip(w.rows())
            .map(|(ps, ws)| {
                let h = |(q, &w): (&[f64; 3], &f64)| [q[0], q[1], q[2], w];
                ps.iter().zip(ws).map(h).collect()
            })
            .collect();
        let spline = Surface::RationalSpline {
            u_knots: n.knots(ParamAxis::U).to_vec(),
            v_knots: n.knots(ParamAxis::V).to_vec(),
            homogeneous,
        };
        let (s, _) = surface(&face_of(spline), 1e-5).unwrap();
        let scx_surface::Surface::Nurbs(built) = &s else {
            panic!("{s:?}")
        };
        assert_eq!(
            built.weighted_points(),
            Some(p),
            "radius {r}: no number moves"
        );
        assert_eq!(built.weights(), Some(w), "radius {r}");
        let older = (built.side_origins().iter())
            .filter(|s| **s == scx_nurbs_surface::SideOrigin::Older)
            .count();
        apart += older;
        // a pole known for certain is one the numbers show
        assert_eq!(built.pole_factors().len(), 2 - older, "radius {r}");
        assert_eq!(built.smooth_poles().len(), 2, "radius {r}");
        let d = built.domain();
        let grid = |i: u32, d: (f64, f64)| d.0 + (d.1 - d.0) * f64::from(i) / 8.0;
        for by in [0.25, -0.25] {
            let moved = Offset::implicit(s.clone(), Length::from_mm(by), d)
                .and_then(scx_surface::Procedural::new)
                .unwrap();
            let moved = scx_surface::Surface::Procedural(std::sync::Arc::new(moved));
            let owes = (older > 0).then_some(Owed::LegacyPole);
            assert_eq!(moved.rests_on(), owes, "{r} by {by}");
            let far = |s: &scx_surface::Surface, uv| s.point(uv).distance(at);
            let mid = Point2::new(
                grid(3, (d.x_min(), d.x_max())),
                grid(4, (d.y_min(), d.y_max())),
            );
            let want = if far(&moved, mid) > r {
                r + 0.25
            } else {
                r - 0.25
            };
            for (i, j) in (0..=8).flat_map(|i| (0..=8).map(move |j| (i, j))) {
                let uv = Point2::new(
                    grid(i, (d.x_min(), d.x_max())),
                    grid(j, (d.y_min(), d.y_max())),
                );
                assert!((far(&s, uv) - r).abs() < 1e-12, "{r}: {uv:?}");
                let got = far(&moved, uv);
                assert!((got - want).abs() < 1e-9, "{r} by {by}: {uv:?} at {got}");
            }
        }
    }
    assert!(apart > 0, "every pole here came back one point");
}

/// Row `PF6775`: a strip of a cylinder's wall whose form crosses over itself. Its first line runs
/// `2^-12` mm backwards round the wall, 24 times the allowance, and the next `2^-6` forwards, and that
/// line's small weight makes it one point to rounding: the wall was built with one side over
/// all of it, exact and with nothing owed. The axis at the origin and at `x` 2000.
#[test]
fn a_form_crossing_over_itself_at_a_light_line_is_refused() {
    let light = 1.0 / (1_u64 << 28) as f64;
    for x0 in [0.0, 2000.0] {
        let mut face = face_of(Surface::Cylinder {
            frame: Frame {
                origin: [x0, 0.0, 0.0],
                x_axis: [1., 0., 0.],
                y_axis: [0., 1., 0.],
            },
            radius: 100.0,
        });
        let row = |end: f64| -> Vec<[f64; 4]> {
            (0..7)
                .map(|j| {
                    let w = if j < 5 { light } else { 1.0 };
                    let run = if j == 0 { -1.0 / 4096.0 } else { 1.0 / 64.0 };
                    [(x0 + 100.0) * w, end * run * w, 10.0 * f64::from(j) * w, w]
                })
                .collect()
        };
        face.nurbs = Some(Surface::RationalSpline {
            u_knots: vec![0., 0., 1., 1.],
            v_knots: vec![0., 0., 0., 0., 0., 0., 1., 2., 2., 2., 2., 2., 2.],
            homogeneous: vec![row(0.0), row(1.0)],
        });
        face.domain = [[0., 1.], [0., 2.]];
        assert_eq!(
            surface(&face, 1e-5).unwrap_err().cause,
            BuildCause::FormSide,
            "x {x0}"
        );
    }
}

#[test]
fn definitions_a_face_keeps_are_returned_as_data() {
    // The cylinder's wall as a ball patch, a placed revolution and a blend, each with the
    // wall's form: the form is the geometry and the record's surface is kept.
    let mut rec = cylinder(2.0, 3.0);
    let identity = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    // (A polyline profile: no line, circle or spline, so no quadric is read from it.)
    let revolution = Surface::PlacedRevolution {
        profile: Box::new(record::Curve::Polyline {
            points: vec![[2., 0., 0.], [2., 0., 3.]],
        }),
        origin: [0.0; 3],
        axis: [0., 0., 1.],
        matrix: identity,
        forward: true,
    };
    rec.faces[0].surface = revolution.clone();
    let built = build_it(&rec).unwrap();
    assert_eq!(built.stored.len(), 1);
    assert_eq!(
        (built.stored[0].face, &built.stored[0].surface),
        (0, &revolution)
    );
    assert_eq!(built.forms.len(), 1);
    assert_eq!(built.forms[0].why, Why::PlacedRevolution);
    // A screw sweep likewise (the pin builds it on its net and keeps the definition as a label
    // no evaluation reads).
    let sweep = Surface::Sweep {
        definition: Box::new(common::record_samples::sweep()),
    };
    rec.faces[0].surface = sweep.clone();
    let built = build_it(&rec).unwrap();
    assert_eq!(
        (built.stored[0].face, &built.stored[0].surface),
        (0, &sweep)
    );
    assert_eq!(built.forms[0].why, Why::Sweep);
}

#[test]
fn a_record_that_is_not_well_formed_is_refused_before_anything_is_built() {
    let mut b = tetra();
    b.edges[0].uses.pop();
    let e = build_it(&b).unwrap_err();
    assert_eq!(e.site, Site::Edge(0));
    assert_eq!(e.cause, BuildCause::Structure(StructureCause::UseList));
    assert_eq!(e.kind(), ErrorKind::Refused);
}

/// The sheet seen from below: its one use backward, edges and vertices renumbered into the
/// order the backward walk meets them (the canonical order the record requires).
fn backward_sheet() -> record::Brep {
    let mut b = sheet();
    if let Shell::Faces { faces, .. } = &mut b.shells[0] {
        faces[0].forward = false;
    }
    in_walk_order(&mut b);
    b
}

/// `b` renumbered as the record's walk meets it: edges in first appearance walking faces,
/// loops and edge uses (a face its shell uses backward walked from its last use), each edge's
/// uses in that order; vertices in first appearance walking the edges.
fn in_walk_order(b: &mut record::Brep) {
    let mut backward = vec![false; b.faces.len()];
    for sh in &b.shells {
        if let Shell::Faces { faces, .. } = sh {
            for f in faces {
                backward[f.face as usize] = !f.forward;
            }
        }
    }
    let mut walked: Vec<(u32, record::EdgeUseRef)> = Vec::new();
    for (fi, f) in b.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            let Loop::Edges { edges } = l else { continue };
            let mut at: Vec<usize> = (0..edges.len()).collect();
            if backward[fi] {
                at.reverse();
            }
            for p in at {
                let u = &edges[p];
                let r = record::EdgeUseRef {
                    face: fi as u32,
                    r#loop: li as u32,
                    position: p as u32,
                    upper: !u.forward,
                };
                walked.push((u.edge, r));
            }
        }
    }
    let mut order: Vec<u32> = Vec::new();
    for (e, _) in &walked {
        if !order.contains(e) {
            order.push(*e);
        }
    }
    let new_of = |e: u32| order.iter().position(|&o| o == e).unwrap() as u32;
    let old_edges = b.edges.clone();
    b.edges = order
        .iter()
        .map(|&e| old_edges[e as usize].clone())
        .collect();
    for f in &mut b.faces {
        for l in &mut f.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    u.edge = new_of(u.edge);
                }
            }
        }
    }
    let mut seen: Vec<u32> = Vec::new();
    for e in &b.edges {
        for v in e.vertices {
            if !seen.contains(&v) {
                seen.push(v);
            }
        }
    }
    b.vertices = seen
        .iter()
        .map(|&v| b.vertices[v as usize].clone())
        .collect();
    for e in &mut b.edges {
        e.vertices = e
            .vertices
            .map(|v| seen.iter().position(|&s| s == v).unwrap() as u32);
        e.uses.clear();
    }
    for (e, r) in walked {
        b.edges[new_of(e) as usize].uses.push(r);
    }
}

/// The normal of `b`'s face `f` (a plane's) on its front.
fn front(b: &Brep, f: usize) -> Vec3 {
    let face = b.faces().nth(f).unwrap();
    face.surface()
        .normal(Point2::ORIGIN, [Approach::Above; 2])
        .unwrap()
        .as_vec()
}

/// The pin's reader turns a face its sheet's shell uses backward over (#21074:
/// `backward_sheet_faces`, `Brep::sided`, `Body::turn_over_listed`): the face's front is the
/// record's side, the other way from its record surface's natural normal.
#[test]
fn a_sheets_face_used_backward_is_turned_over_to_the_record_side() {
    let back = backward_sheet();
    back.validate().unwrap();
    let built = build_it(&back).unwrap();
    assert_eq!(built.turned, vec![0]);
    let b = built.draft.finish(&Document::default()).unwrap().0;
    assert!(front(&b, 0).dot(Vec3::new(0.0, 0.0, -1.0)) > 1.0 - 1e-12);
    near(measures(&b).1, 1.0, 1e-12, "area");
    // Read forward, the same face keeps its surface's side.
    let fwd = finished(&sheet());
    assert!(front(&fwd, 0).dot(Vec3::new(0.0, 0.0, 1.0)) > 1.0 - 1e-12);
}

/// Two squares sharing an edge, the second's record surface facing down (its loop wound about
/// -z) and its shell using it backward: turned over, both faces face up and the shared edge's
/// two fins run opposite ways, as a sheet's must (the draft finishes, its checks passing).
#[test]
fn a_sheet_with_one_face_used_backward_is_one_side_throughout() {
    // Face 1 is wound 1 -> 2 -> 5 -> 4, so faceted gives it its own edge 1 -> 2 (edge 4); it is
    // made to use face 0's edge 1, forward, as the record's walk of a face facing down has it.
    let points = [
        SQUARE[0],
        SQUARE[1],
        SQUARE[2],
        SQUARE[3],
        [2.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
    ];
    let mut b = faceted(
        &points,
        &[&[&[0, 1, 2, 3], &[1, 2, 5, 4]]],
        vec![infinite(vec![0])],
    );
    let Loop::Edges { edges } = &mut b.faces[1].loops[0] else {
        panic!("an edge loop")
    };
    assert_eq!(edges[0].edge, 4);
    edges[0].edge = 1;
    for u in edges.iter_mut().skip(1) {
        u.edge -= 1;
    }
    b.edges.remove(4);
    if let Shell::Faces { faces, .. } = &mut b.shells[0] {
        faces[1].forward = false;
    }
    in_walk_order(&mut b);
    b.validate().unwrap();
    let built = build_it(&b).unwrap();
    assert_eq!(built.turned, vec![1]);
    let body = built.draft.finish(&Document::default()).unwrap().0;
    for f in 0..2 {
        assert!(
            front(&body, f).dot(Vec3::new(0.0, 0.0, 1.0)) > 1.0 - 1e-12,
            "face {f}"
        );
    }
    near(measures(&body).1, 2.0, 1e-12, "area");
}

#[test]
fn a_face_two_shells_use_is_refused() {
    let mut two = sheet();
    two.shells.push(Shell::Faces {
        faces: vec![OrientedFace {
            face: 0,
            forward: false,
        }],
        wires: vec![],
    });
    two.regions[0].shells.push(1);
    two.validate().unwrap();
    let e = build_it(&two).unwrap_err();
    assert_eq!((e.site, e.cause), (Site::Face(0), BuildCause::SharedFace));
    assert_eq!(e.kind(), ErrorKind::Unsupported);
}

#[test]
fn a_sheet_with_lower_forms_builds_what_the_kernel_accepts() {
    // A wire shell, a vertex shell and a vertex loop in the sheet's face: each reaches the
    // draft; what finishing says is the kernel's own.
    let b = sheet_with_lower_forms();
    let built = build_it(&b).unwrap();
    assert_eq!(built.index.shells.len(), 3);
    assert_eq!(built.index.edges.len(), 5);
    assert_eq!(built.index.vertices.len(), 8);
    let _ = built.draft.finish(&Document::default());
    // The edge is its line over its interval.
    let e = curve(&b.edges[4], 1e-7).unwrap();
    assert_eq!((e.interval.min(), e.interval.max()), (0.0, 1.0));
    let _ = EdgeShape::Collapsed;
}

/// The pin's real file: #17016's pre-fillet body (tests/data/README.md).
const ISSUE_17016: &[u8] = include_bytes!("data/issue_17016_six_section_loft_boss.brep");

#[test]
fn the_real_body_validates_and_builds() {
    let saved = solidcraft_solidcore_compat::read(ISSUE_17016, &solidcraft_solidcore_compat::Limits::FORMAT).unwrap();
    saved.solid.validate().unwrap();
    let built = build_it(&saved.solid).unwrap();
    assert_eq!(built.index.faces.len(), 16);
    let r = built.draft.finish(&Document::default());
    let (b, _) = r.unwrap_or_else(|u| panic!("{u:?}"));
    let (v, a) = measures(&b);
    // Outward normals: a positive volume, and an area with a^3 >= 36 pi v^2 (the isoperimetric
    // bound).
    assert!(v > 0.0);
    assert!(a * a * a >= 36.0 * PI * v * v * (1.0 - 1e-9));
}

// ---- the pin's curve-record rows (research 81 §33, TP-curve-c): a record's curve and interval
// as the kernel's. Rows that go the other way (the kernel's curve back to a record) have no
// counterpart: the library reads solidcore's records and writes none (86 R23).

fn circle_edge(radius: f64, origin: [f64; 3]) -> record::Edge {
    let mut e = cylinder(radius, 1.0).edges[0].clone();
    if let Some(record::Curve::RationalSpline { homogeneous, .. }) = &mut e.nurbs {
        for h in homogeneous {
            // Homogeneous [x w, y w, z w, w]: moving the point by `o` adds `o w`.
            for k in 0..3 {
                h[k] += origin[k] * h[3];
            }
        }
    }
    if let record::Curve::Circle { frame, .. } = &mut e.curve {
        frame.origin = origin;
    }
    e
}

#[test]
fn a_flat_arc_about_a_far_centre_is_on_its_circle_and_no_further() {
    // A small arc of a circle whose centre is far away: the form is the circle to rounding,
    // and a form off by a hundredth of the allowance's scale beyond it is not.
    let (radius, origin) = (1.0e5, [-1.0e5, 0.0, 0.0]);
    let mut e = circle_edge(radius, origin);
    e.interval = [0.0, 0.01];
    // The arc leaves (0, 0, 0) at angle 0 along +y: a form quarter unit 0.01 is 0.9 degrees.
    let c = curve(&e, 1e-8).unwrap();
    near(c.interval.min(), 0.0, 1e-12, "start");
    assert!(c.interval.length() > 0.0 && c.interval.length() < 0.02);
    // The circle is made 1e-6 smaller than its form.
    if let record::Curve::Circle { radius, .. } = &mut e.curve {
        *radius -= 1e-6;
    }
    assert!(matches!(
        curve(&e, 1e-8).unwrap_err().cause,
        BuildCause::FormOffLabel { .. }
    ));
}

#[test]
fn a_form_past_a_whole_turn_or_turning_back_is_refused() {
    let base = cylinder(2.0, 1.0).edges[0].clone();
    // A form of one and a quarter turns: the circle's four quarters and one more.
    let mut e = base.clone();
    let r = 2.0;
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        [r, 0.0, 1.0],
        [r, r, w],
        [0.0, r, 1.0],
        [-r, r, w],
        [-r, 0.0, 1.0],
        [-r, -r, w],
        [0.0, -r, 1.0],
        [r, -r, w],
        [r, 0.0, 1.0],
        [r, r, w],
        [0.0, r, 1.0],
    ];
    e.nurbs = Some(record::Curve::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 5., 5., 5.],
        homogeneous: ring
            .iter()
            .map(|p| [p[0] * p[2], p[1] * p[2], 0.0, p[2]])
            .collect(),
    });
    e.interval = [0.0, 5.0];
    assert_eq!(
        curve(&e, 1e-9).unwrap_err().cause,
        BuildCause::FormDirection
    );

    // A form that goes forward and then back: its samples step backward. A polyline through
    // points on the circle, the chords allowed (a wide allowance), so only the direction is
    // in question.
    let on = |deg: f64| {
        let a = deg.to_radians();
        [r * cos(a), r * sin(a), 0.0]
    };
    let mut e = base;
    e.nurbs = Some(record::Curve::Spline {
        knots: vec![0., 0., 1., 2., 3., 3.],
        points: vec![on(0.0), on(40.0), on(80.0), on(40.0)],
    });
    e.interval = [0.0, 3.0];
    assert_eq!(curve(&e, 1.0).unwrap_err().cause, BuildCause::FormDirection);
}

#[test]
fn an_arc_of_three_hundred_and_fifteen_degrees_and_an_uneven_whole_turn() {
    let rec = cylinder(2.0, 1.0);
    // Five quarters of the grid touched: from the middle of the first to the end of the last.
    let mut e = rec.edges[0].clone();
    e.interval = [0.5, 4.0];
    let c = curve(&e, 1e-9).unwrap();
    near(c.interval.min(), PI / 4.0, 1e-9, "start");
    near(c.interval.length(), TAU - PI / 4.0, 1e-9, "turn");

    // The same circle parameterised unevenly (its knots moved, its points kept): the whole
    // form is the whole turn, whatever its speed.
    let mut e = rec.edges[0].clone();
    if let Some(record::Curve::RationalSpline { knots, .. }) = &mut e.nurbs {
        *knots = vec![0., 0., 0., 0.5, 0.5, 2., 2., 3., 3., 4., 4., 4.];
    }
    let c = curve(&e, 1e-9).unwrap();
    near(c.interval.length(), TAU, 1e-12, "turn");
    near(c.interval.min(), 0.0, 1e-12, "start");
}

#[test]
fn polylines_and_splines_are_their_numbers_as_written() {
    let pts = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [1.0, 2.0, 3.0],
    ];
    let mut e = tetra().edges[0].clone();
    e.curve = record::Curve::Polyline {
        points: pts.clone(),
    };
    e.interval = [0.0, 3.0];
    let c = curve(&e, 1e-9).unwrap();
    let Curve::Nurbs(n) = &c.curve else {
        panic!("a spline")
    };
    // A segment per unit: segment i is on [i, i + 1].
    assert!(n.weights().is_none());
    for (i, w) in pts.windows(2).enumerate() {
        let mid = c.curve.point(i as f64 + 0.5);
        for k in 0..3 {
            near(
                [mid.x, mid.y, mid.z][k],
                (w[0][k] + w[1][k]) / 2.0,
                1e-15,
                "midpoint",
            );
        }
    }
    // A polynomial spline is not rational; a rational one keeps its homogeneous points to the bit.
    e.curve = record::Curve::Spline {
        knots: vec![0., 0., 1., 1.],
        points: vec![[0.0; 3], [1., 2., 3.]],
    };
    e.interval = [0.0, 1.0];
    let Curve::Nurbs(n) = curve(&e, 1e-9).unwrap().curve else {
        panic!("a spline")
    };
    assert!(n.weights().is_none());
    let hom = vec![[0.0, 0.0, 0.0, 1.0], [2.0 * 0.3, 4.0 * 0.3, 6.0 * 0.3, 0.3]];
    e.curve = record::Curve::RationalSpline {
        knots: vec![0., 0., 1., 1.],
        homogeneous: hom.clone(),
    };
    let Curve::Nurbs(n) = curve(&e, 1e-9).unwrap().curve else {
        panic!("a spline")
    };
    assert_eq!(n.weights().unwrap(), &[1.0, 0.3]);
    let kept: Vec<[f64; 3]> = hom.iter().map(|h| [h[0], h[1], h[2]]).collect();
    assert_eq!(n.weighted_points().unwrap(), &kept[..]);
    // A line is its two points over the interval as given.
    let l = curve(&tetra().edges[0], 1e-9).unwrap();
    assert_eq!((l.interval.min(), l.interval.max()), (0.0, 1.0));
    let p = l.curve.point(0.25);
    near(p.y, 0.25, 1e-15, "line at a quarter");
}

/// A tetrahedron whose bottom face is a degenerate bilinear patch (a quad whose `v = 1` side is
/// one point: the triangle as spline surfaces write it). The record's loop jumps along that
/// side while its 3-D ends meet, so the build puts a collapsed edge there.
fn triangle_patch_tetra(collapsed: bool) -> record::Brep {
    let mut rec = tetra();
    let a = [0.0, 0.0, 0.0];
    let (b, c) = ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let d = if collapsed { c } else { [1.0, 1.0, 0.0] };
    rec.faces[0].surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![a, c], vec![b, d]],
    };
    rec.faces[0].domain = [[0.0, 1.0], [0.0, 1.0]];
    // Uses walk A -> B, B -> C, C -> A.
    let walk = [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ];
    let Loop::Edges { edges } = &mut rec.faces[0].loops[0] else {
        panic!("edges")
    };
    for (u, (from, to)) in edges.iter_mut().zip(walk) {
        let (p, q) = if u.forward { (from, to) } else { (to, from) };
        u.pcurve = segment2(p, q, 0.0, 1.0);
    }
    rec
}

#[test]
fn a_loop_across_a_collapsed_side_of_a_spline_patch_gets_a_collapsed_edge() {
    let built = build_it(&triangle_patch_tetra(true)).unwrap_or_else(|e| panic!("{e:?}"));
    let b = built
        .draft
        .finish(&Document::default())
        .unwrap_or_else(|u| panic!("{u:?}"))
        .0;
    let (v, a) = measures(&b);
    near(v, 1.0 / 6.0, 1e-9, "volume");
    near(a, 1.5 + 3f64.sqrt() / 2.0, 1e-9, "area");
}

/// Half of a square pyramid's sides as one spline face (the pin's SolidCraft test
/// `pyramid_past_a_near_pole`, `display_plan_tests.rs`, row PF3180): degree 1, closed round
/// the square (u in [0, 4], a corner at each whole u) and from the base (v = 0) up to a top
/// side collapsed to a square `top` across, not to a point. Its loop runs down the side at
/// u = 0, along the base to u = 2 and up again, then across the top back to the corner it
/// started at, half a period along; the top vertex's tolerance is `pole_tolerance`.
fn pyramid_past_a_near_pole(top: f64, pole_tolerance: f64) -> record::Brep {
    use record::{Curve as C, Curve2, Edge, OrientedEdge, Region, Vertex};
    let corner = |u: usize, r: f64, z: f64| {
        let [x, y] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][u % 4];
        [r * x, r * y, z]
    };
    let points = (0..5)
        .map(|u| vec![corner(u, 1.0, 0.0), corner(u, top, 1.0)])
        .collect();
    let edge = |curve: C, interval: [f64; 2], vertices: [u32; 2]| Edge {
        nurbs: None,
        curve,
        interval,
        vertices,
        tolerance: 1e-6,
        uses: Vec::new(),
    };
    let edges = vec![
        edge(
            C::Line {
                start: corner(0, 1.0, 0.0),
                end: corner(0, top, 1.0),
            },
            [0.0, 1.0],
            [1, 0],
        ),
        edge(
            C::Polyline {
                points: vec![
                    corner(0, 1.0, 0.0),
                    corner(1, 1.0, 0.0),
                    corner(2, 1.0, 0.0),
                ],
            },
            [0.0, 2.0],
            [1, 2],
        ),
        edge(
            C::Line {
                start: corner(2, 1.0, 0.0),
                end: corner(2, top, 1.0),
            },
            [0.0, 1.0],
            [2, 0],
        ),
    ];
    let line = |t: [f64; 2], a: [f64; 2], z: [f64; 2]| Curve2::Spline {
        knots: vec![t[0], t[0], t[1], t[1]],
        points: vec![a, z],
    };
    let uses = vec![
        OrientedEdge {
            edge: 0,
            forward: false,
            pcurve: line([0.0, 1.0], [0.0, 0.0], [0.0, 1.0]),
        },
        OrientedEdge {
            edge: 1,
            forward: true,
            pcurve: line([0.0, 2.0], [0.0, 0.0], [2.0, 0.0]),
        },
        OrientedEdge {
            edge: 2,
            forward: true,
            pcurve: line([0.0, 1.0], [2.0, 0.0], [2.0, 1.0]),
        },
    ];
    let face = Face {
        nurbs: None,
        surface: Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        },
        domain: [[0.0, 2.0], [0.0, 1.0]],
        loops: vec![Loop::Edges { edges: uses }],
    };
    let vertex = |point: [f64; 3], tolerance: f64| Vertex { point, tolerance };
    let mut b = record::Brep {
        tolerance: 1e-7,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        faces: vec![face],
        edges,
        vertices: vec![
            vertex([0.0, 0.0, 1.0], pole_tolerance),
            vertex(corner(0, 1.0, 0.0), 1e-7),
            vertex(corner(2, 1.0, 0.0), 1e-7),
        ],
    };
    in_walk_order(&mut b);
    b
}

/// Row PF3180, the pin's SolidCraft test `a_loop_corner_within_its_tolerance_of_a_pole_is_a_pole`:
/// the corner of [`pyramid_past_a_near_pole`] within its vertex's reach of the collapsed top
/// side is a pole: the build puts a collapsed edge across the top, and the face is two of the
/// pyramid's sides, each a triangle of area `sqrt 3 / 2` (to the top's sliver). The pin reads
/// a top `1e-7` across, its vertex's tolerance `1e-6`, as a pole and refuses it at `1e-8` ("winds
/// around the surface"); here the reach is never under the resolution's zone, so a top under
/// it is one point at either tolerance (the 12-12 sub-resolution rule: thinner than the
/// resolution is gone), and only a top past the reach is no pole: the loop's jump along it
/// does not collapse and the writer refuses it, as the pin does.
#[test]
fn a_loop_corner_within_its_reach_of_a_near_pole_is_a_pole() {
    for tolerance in [1e-6, 1e-8] {
        let b = finished(&pyramid_past_a_near_pole(1e-7, tolerance));
        let (_, area) = measures(&b);
        near(area, 3f64.sqrt(), 1e-6, "two sides");
    }
    let e = build_it(&pyramid_past_a_near_pole(1e-3, 1e-6)).unwrap_err();
    assert!(matches!(e.cause, BuildCause::Pcurve(_)), "{e:?}");
}

#[test]
fn a_jump_along_a_side_that_does_not_collapse_is_still_refused() {
    // The patch is a true quad: the jump does not lie on one point.
    let e = build_it(&triangle_patch_tetra(false)).unwrap_err();
    assert!(matches!(e.cause, BuildCause::Pcurve(_)), "{e:?}");
}

/// An offset's definition as the pin writes it, its net made here: a parabolic wall
/// `(u, u^2 / 2, v)` over `[0, 1]^2`, offset by `0.25` along its normal `(u, -1, 0) / |..|`.
fn parabola_offset() -> (OffsetDefinitionRecord, NurbsSurface<3>) {
    parabola_offset_within(1e-5)
}

/// [`parabola_offset`] whose net is stated to be within `bound` of it.
fn parabola_offset_within(bound: f64) -> (OffsetDefinitionRecord, NurbsSurface<3>) {
    let base = NurbsSurfaceRecord {
        u_degree: 2,
        v_degree: 1,
        u_count: 3,
        v_count: 2,
        u_knots: vec![0., 0., 0., 1., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![
            [0., 0., 0.],
            [0., 0., 1.],
            [0.5, 0., 0.],
            [0.5, 0., 1.],
            [1., 0.5, 0.],
            [1., 0.5, 1.],
        ],
        weights: None,
    };
    let kernel = NurbsSurface::new(
        KnotVector::new(2, base.u_knots.clone()).unwrap(),
        KnotVector::new(1, base.v_knots.clone()).unwrap(),
        Net::new(3, 2, base.points.clone()).unwrap(),
        None,
    )
    .unwrap();
    let o = Offset::new(
        scx_surface::Surface::Nurbs(std::sync::Arc::new(kernel)),
        Length::from_mm(0.25),
        Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0).unwrap(),
        bound,
        &mut Budget::unlimited(),
        &Stop::new(),
    )
    .unwrap();
    let record = OffsetDefinitionRecord {
        base,
        distance: 0.25,
        bound,
        map: ParameterMapRecord {
            a: [0.0; 2],
            b: [1.0; 2],
            swapped: false,
        },
    };
    (record, o.net().clone())
}

/// A face on the offset `o` with `net` as its form.
fn offset_face(o: &OffsetDefinitionRecord, net: &NurbsSurface<3>) -> Face {
    let rows = net.points().nrows();
    let cols = net.points().ncols();
    let all = net.points().points();
    let points = (0..rows)
        .map(|i| all[i * cols..(i + 1) * cols].to_vec())
        .collect();
    let mut f = face_of(Surface::Blend {
        definition: Box::new(BlendDefinition::Offset(Box::new(o.clone()))),
    });
    f.nurbs = Some(Surface::Spline {
        u_knots: net.knots(ParamAxis::U).to_vec(),
        v_knots: net.knots(ParamAxis::V).to_vec(),
        points,
    });
    f
}

/// The sheet that is the whole of [`parabola_offset_within`] 9e-6, its two curved sides the net's own
/// but for the first, which slides by about `off` at its middle along the wall (`v`), so that
/// it stays on the surface and leaves its own pcurve.
fn parabola_offset_sheet(off: f64) -> record::Brep {
    let (o, net) = parabola_offset_within(9e-6);
    let (n, m, points) = (
        net.points().nrows(),
        net.points().ncols(),
        net.points().points(),
    );
    let side = |j: usize| -> Vec<[f64; 3]> { (0..n).map(|i| points[m * i + j]).collect() };
    let mut r = sheet();
    let on_offset = offset_face(&o, &net);
    r.faces[0].surface = on_offset.surface;
    r.faces[0].nurbs = on_offset.nurbs;
    r.faces[0].domain = [[0.0, 1.0], [0.0, 1.0]];
    let (mut low, high) = (side(0), side(m - 1));
    for (i, p) in low.iter_mut().enumerate() {
        let s = i as f64 / (n - 1) as f64;
        p[2] += off * 4.0 * s * (1.0 - s);
    }
    let corners = [low[0], low[n - 1], high[n - 1], high[0]];
    for (v, at) in r.vertices.iter_mut().zip(corners) {
        v.point = at;
    }
    // Every edge runs with the surface's parameter, as the saved designs' do: the loop takes the
    // last two backward.
    let knots = net.knots(ParamAxis::U).to_vec();
    let straight = |start, end| record::Curve::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![start, end],
    };
    let curves = [
        record::Curve::Spline {
            knots: knots.clone(),
            points: low,
        },
        straight(corners[1], corners[2]),
        record::Curve::Spline {
            knots,
            points: high,
        },
        straight(corners[0], corners[3]),
    ];
    for (e, curve) in curves.into_iter().enumerate() {
        r.edges[e].curve = curve;
        r.edges[e].interval = [0.0, 1.0];
    }
    r.edges[2].vertices.reverse();
    r.edges[3].vertices.reverse();
    let Loop::Edges { edges } = &mut r.faces[0].loops[0] else {
        panic!("the square's loop is a chain")
    };
    let flat = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for (u, (from, to, forward)) in
        edges
            .iter_mut()
            .zip([(0, 1, true), (1, 2, true), (3, 2, false), (0, 3, false)])
    {
        u.pcurve = segment2(flat[from], flat[to], 0.0, 1.0);
        u.forward = forward;
    }
    in_walk_order(&mut r);
    r
}

/// `r` ([`parabola_offset_sheet`]) as a record keeps an offset whose face runs its parameters the
/// other way about: the net and each pcurve with `u` and `v` changed over, the loop turned.
fn swapped(mut r: record::Brep) -> record::Brep {
    let (mut o, net) = parabola_offset_within(9e-6);
    o.map.swapped = true;
    let f = offset_face(&o, &net.swapped());
    r.faces[0].surface = f.surface;
    r.faces[0].nurbs = f.nurbs;
    let Loop::Edges { edges } = &mut r.faces[0].loops[0] else {
        panic!("the square's loop is a chain")
    };
    edges.reverse();
    for u in edges {
        u.forward = !u.forward;
        let record::Curve2::Spline { points, .. } = &mut u.pcurve else {
            panic!("a side is straight in uv")
        };
        for p in points {
            p.reverse();
        }
    }
    in_walk_order(&mut r);
    r
}

/// PF7470 (SolidCraft's `thickened-loft-*-0.69.0` designs): a saved offset face whose trim runs
/// along a side of the surface, 5e-6 off its pcurve along the wall. That gap is read through the
/// offset's net, so it is proved only to it and the net's stated bound (9e-6) together, past the
/// edge's reach (1e-5): refused as written. A heal keeps the trim with the proved gap as its
/// stated bound; it used to be refused too, since the writer found the trim's own exact form and
/// did not read the bound the heal had given it, and a face with its parameters swapped had no
/// pcurve to carry it.
#[test]
fn a_trim_along_an_offset_faces_side_opens_with_the_gap_proved() {
    let sheet = parabola_offset_sheet(5e-6);
    for r in [sheet.clone(), swapped(sheet)] {
        let refused =
            run(|cx| solidcraft_solidcore_compat::open(&r, solidcraft_solidcore_compat::Trust::Exact, cx)).unwrap_err();
        assert!(format!("{refused:?}").contains("PastReach"), "{refused:?}");

        let o = run(|cx| solidcraft_solidcore_compat::open(&r, solidcraft_solidcore_compat::Trust::Heal, cx)).unwrap();
        let face = |r: &&scx_brep::op::Raise| matches!(r.entity, scx_brep::Entity::Face(_));
        let raise = o.report.raised.iter().find(face).unwrap();
        let after = raise.after.length().mm();
        assert!(after > 1e-5 && after < 1.5e-5, "{raise:?}");
        // The offset of an arc of length `(sqrt 2 + asinh 1) / 2` that turns by `pi / 4`.
        let area = (2f64.sqrt() + ln(1.0 + 2f64.sqrt())) / 2.0 + 0.25 * PI / 4.0;
        assert!((measures(&o.body).1 - area).abs() < 4e-5);
        let found = run(|cx| scx_check::check(&o.body, cx, scx_check::Scope::Full)).unwrap();
        assert!(found.list.is_empty(), "{:?}", found.list);
    }
}

/// Whatever the slide, no use states less than it stands off: each side is held to its pcurve on
/// the true surface, the parabola's offset `(u + d u / w, u^2 / 2 - d / w, v)` with
/// `w = sqrt(1 + u^2)` and `d = 0.25`.
#[test]
fn a_healed_trim_never_states_less_than_its_gap() {
    for slide in [
        0.0, 2e-6, 5e-6, 8e-6, 9.2e-6, 1e-5, 1.1e-5, 1.2e-5, 1.3e-5, 2e-5,
    ] {
        let r = parabola_offset_sheet(slide);
        let o = run(|cx| solidcraft_solidcore_compat::open(&r, solidcraft_solidcore_compat::Trust::Heal, cx)).unwrap();
        let face = o.body.faces().next().unwrap();
        for u in face.loops().flat_map(scx_brep::Loop::uses) {
            let edge = u.edge();
            let EdgeShape::Curve { curve, interval } = &edge.geometry().shape else {
                panic!("a side is a curve")
            };
            let UseGeom::Pcurve { curve: pc, .. } = u.geom() else {
                panic!("a side has a pcurve")
            };
            let reach = edge
                .accuracy()
                .map_or(1e-5, |r| r.acc.length().mm().max(1e-5));
            let stated = u.bound().map_or(reach, |b| b.acc.length().mm());
            let gap = (0..=64)
                .map(|k| {
                    let t =
                        interval.min() + (interval.max() - interval.min()) * f64::from(k) / 64.0;
                    let uv = pc.point(t);
                    let w = (1.0 + uv.x * uv.x).sqrt();
                    let on = [uv.x + 0.25 * uv.x / w, uv.x * uv.x / 2.0 - 0.25 / w, uv.y];
                    (curve.point(t) - Point3::new(on[0], on[1], on[2])).length()
                })
                .fold(0.0, f64::max);
            assert!(gap <= stated, "slide {slide}: {gap} past {stated}");
        }
    }
}

/// PF7470 (SolidCraft's `imported-band-rims-wind-alike-0.69.0`): an open shell whose faces
/// share no vertex, as 0.69.0 kept the two ends of a tube whose wall it could not read. It is
/// one shell per piece here, and every face is there: two unit squares, 2 apart.
#[test]
fn an_open_shell_in_pieces_opens_as_a_shell_a_piece() {
    let mut points = SQUARE.to_vec();
    points.extend(SQUARE.map(|p| [p[0], p[1], 2.0]));
    let r = faceted(
        &points,
        &[&[&[0, 1, 2, 3], &[4, 5, 6, 7]]],
        vec![infinite(vec![0])],
    );
    for trust in [solidcraft_solidcore_compat::Trust::Exact, solidcraft_solidcore_compat::Trust::Heal] {
        let o = run(|cx| solidcraft_solidcore_compat::open(&r, trust, cx)).unwrap();
        assert!(o.report.raised.is_empty() && o.stitched.is_none());
        assert_eq!((o.body.faces().len(), o.body.shells().count()), (2, 2));
        assert_eq!(o.index.shells.len(), 1);
        assert_eq!(measures(&o.body), (0.0, 2.0));
        let found = run(|cx| scx_check::check(&o.body, cx, scx_check::Scope::Full)).unwrap();
        assert!(found.list.is_empty(), "{:?}", found.list);
    }
}

/// `net` with its knots along `axis` at `(k - a) / b`, `b > 0`: the pin's reparametrised net.
fn remapped(net: &NurbsSurface<3>, axis: ParamAxis, a: f64, b: f64) -> NurbsSurface<3> {
    let k = |of| {
        let kv = net.knot_vector(of);
        let knots = kv.knots().iter();
        let moved = |k: &f64| if of == axis { (k - a) / b } else { *k };
        KnotVector::new(kv.degree(), knots.map(moved).collect()).unwrap()
    };
    NurbsSurface::new(k(ParamAxis::U), k(ParamAxis::V), net.points().clone(), None).unwrap()
}

/// An offset's face is the offset itself, not its net: every point the closed form's, the bound
/// the record's, and the normal the net's own whichever way the map takes the net's parameters
/// (a swap or a reversal turns the net's normal against the base's).
#[test]
fn an_offset_is_built_by_its_definition() {
    let (o, net) = parabola_offset();
    let (u, v) = (ParamAxis::U, ParamAxis::V);
    let cases = [
        (net.clone(), [0.0, 0.0], [1.0, 1.0], false, true),
        (net.reversed(u), [0.0, 0.0], [-1.0, 1.0], false, true),
        (
            net.reversed(u).reversed(v),
            [0.0, 0.0],
            [-1.0, -1.0],
            false,
            true,
        ),
        (net.swapped(), [0.0, 0.0], [1.0, 1.0], true, false),
        (
            net.reversed(v).swapped(),
            [0.0, 0.0],
            [1.0, -1.0],
            true,
            false,
        ),
        (
            remapped(&net, u, 0.5, 0.25),
            [0.5, 0.0],
            [0.25, 1.0],
            false,
            false,
        ),
        (
            remapped(&net, v, -1.0, 4.0).reversed(v),
            [0.0, -1.0],
            [1.0, -4.0],
            false,
            false,
        ),
    ];
    for (form, a, b, swapped, same_uv) in cases {
        let what = format!("{a:?} {b:?} {swapped}");
        let mut o = o.clone();
        o.map = ParameterMapRecord { a, b, swapped };
        let (surf, kept) = surface(&offset_face(&o, &form), 1e-9).unwrap();
        assert_eq!(kept, Kept::Defined { same_uv }, "{what}");
        let scx_surface::Surface::Procedural(p) = &surf else {
            panic!("{what}: not by its definition")
        };
        assert_eq!(p.bound(), 1e-5, "{what}");
        let d = form.domain();
        for (s, t) in [(0.1, 0.3), (0.5, 0.5), (0.8, 0.9)] {
            let uv = [
                d.x_min() + s * (d.x_max() - d.x_min()),
                d.y_min() + t * (d.y_max() - d.y_min()),
            ];
            let at = form.point(uv, [Approach::Above; 2]).unwrap();
            let at = Point3::new(at[0], at[1], at[2]);
            let foot = surf
                .invert(at, None, None, &mut Budget::unlimited(), &Stop::new())
                .unwrap();
            let foot = foot.foot();
            assert!(foot.distance <= 1e-5, "{what}: {}", foot.distance);
            if same_uv {
                let q = surf.point(Point2::new(uv[0], uv[1]));
                assert!(q.distance(at) <= 1e-5, "{what}");
            }
            // The definition's closed form: the foot's parabola parameter x solves
            // x + x / (4 sqrt(1 + x^2)) = X.
            let q = surf.point(foot.at);
            let mut x = q.x;
            for _ in 0..60 {
                x = q.x - 0.25 * x / (1.0 + x * x).sqrt();
            }
            let y = 0.5 * x * x - 0.25 / (1.0 + x * x).sqrt();
            assert!((q.y - y).abs() < 1e-12, "{what}: {} for {y}", q.y);
            let n = scx_surface::Surface::Nurbs(std::sync::Arc::new(form.clone()))
                .normal(Point2::new(uv[0], uv[1]), [Approach::Above; 2])
                .unwrap()
                .as_vec();
            let got = surf.normal(foot.at, [Approach::Above; 2]).unwrap().as_vec();
            assert!(got.dot(n) > 1.0 - 1e-6, "{what}: {got:?} and {n:?}");
        }
    }
}

/// The pin's `a_moved_sheet_stores_its_readers_proof_of_the_moved_numbers` (#24991, through
/// `blend_definition::offset_bound`): a record moved outside the kernel (here every number of
/// the base and the net translated 10 000 along x, rounded by the move) stores the bound this
/// reader proves for the moved numbers, and the face reads back with that bound, bit for bit.
/// The unmoved record's bound is its stated one; a net that is no spline is refused.
#[test]
fn a_moved_offset_stores_its_readers_proof_of_the_moved_numbers() {
    let (o, net) = parabola_offset();
    let numbers = |o: &OffsetDefinitionRecord, net: &NurbsSurface<3>| {
        offset_face(o, net).nurbs.expect("a net")
    };
    assert_eq!(
        offset_bound(&o, &numbers(&o, &net)).unwrap().to_bits(),
        o.bound.to_bits()
    );
    let shift = |p: [f64; 3]| [p[0] + 10_000.0, p[1], p[2]];
    let mut moved = o.clone();
    moved.base.points = o.base.points.iter().map(|&p| shift(p)).collect();
    let moved_net = NurbsSurface::new(
        net.knot_vector(ParamAxis::U).clone(),
        net.knot_vector(ParamAxis::V).clone(),
        Net::new(
            net.points().nrows(),
            net.points().ncols(),
            net.points().points().iter().map(|&p| shift(p)).collect(),
        )
        .unwrap(),
        None,
    )
    .unwrap();
    let bound = offset_bound(&moved, &numbers(&moved, &moved_net)).unwrap();
    assert!(bound.is_finite() && bound >= o.bound, "{bound}");
    moved.bound = bound;
    let (surf, kept) = surface(&offset_face(&moved, &moved_net), 1e-9).unwrap();
    assert_eq!(kept, Kept::Defined { same_uv: true });
    let scx_surface::Surface::Procedural(p) = &surf else {
        panic!("not by its definition")
    };
    assert_eq!(p.bound().to_bits(), bound.to_bits());
    let e = offset_bound(
        &o,
        &Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        },
    )
    .unwrap_err();
    assert_eq!(
        e.cause,
        BuildCause::Structure(StructureCause::FormOnWrongKind)
    );
}

/// The pin's `solidcore_convert::blend::net` refuses a net whose rows differ in length. One
/// whose points would still fill its first row's shape (one point moved from the second row
/// to the third) is refused as ragged, not read as another net.
#[test]
fn an_offset_bound_on_a_ragged_net_is_refused() {
    let (o, net) = parabola_offset();
    let mut ragged = offset_face(&o, &net).nurbs.expect("a net");
    let rows = match &mut ragged {
        Surface::Spline { points, .. } => points.len(),
        Surface::RationalSpline { homogeneous, .. } => {
            assert!(homogeneous.len() >= 3);
            let p = homogeneous[1].pop().unwrap();
            homogeneous[2].push(p);
            homogeneous.len()
        }
        other => panic!("{other:?}"),
    };
    if let Surface::Spline { points, .. } = &mut ragged {
        assert!(points.len() >= 3);
        let p = points[1].pop().unwrap();
        points[2].push(p);
    }
    assert!(rows >= 3);
    let e = offset_bound(&o, &ragged).unwrap_err();
    assert_eq!(e.cause, BuildCause::Structure(StructureCause::RaggedNet));
}

/// An offset's net must be what its record says: one moved past the stated bound, one past the
/// base's end, and a distance the offset folds at are refused with the kernel's cause.
#[test]
fn an_offset_whose_net_is_not_it_is_refused() {
    let (o, net) = parabola_offset();
    let cause = |o: &OffsetDefinitionRecord, net: &NurbsSurface<3>| match surface(
        &offset_face(o, net),
        1e-9,
    ) {
        Err(BuildError {
            cause: cause @ BuildCause::Offset(e),
            ..
        }) => {
            assert_eq!(cause.kind(), ErrorKind::Refused);
            e
        }
        other => panic!("{other:?}"),
    };
    let moved = net.points().map(|p| [p[0], p[1] + 2e-5, p[2]]);
    let far = net.with_points(moved).unwrap();
    assert!(matches!(
        cause(&o, &far),
        ProceduralError::NotAsStated { stated: 1e-5, bound } if bound >= 1.9e-5
    ));
    let mut past = o.clone();
    past.map.a[0] = 0.5;
    assert_eq!(
        cause(&past, &net),
        ProceduralError::PastBase { axis: ParamAxis::U }
    );
    let mut folded = o.clone();
    folded.distance = -1.5;
    assert!(matches!(
        cause(&folded, &net),
        ProceduralError::SelfIntersecting { .. }
    ));
}

/// A rigid placement: columns `c0, c1, c2` turned and `t` moved, column-major.
fn placing(c: [[f64; 3]; 3], t: [f64; 3]) -> [[f64; 4]; 4] {
    [
        [c[0][0], c[0][1], c[0][2], 0.0],
        [c[1][0], c[1][1], c[1][2], 0.0],
        [c[2][0], c[2][1], c[2][2], 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// The record's placed revolution at `(u, v)`: the profile's point at its parameter turned by
/// the angle right-handed about the axis, then placed by `m`; `(u, v)` is (profile, angle)
/// when `forward`.
fn placed_point(
    profile: &dyn Fn(f64) -> [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    m: [[f64; 4]; 4],
    forward: bool,
) -> impl Fn(f64, f64) -> [f64; 3] {
    move |u, v| {
        let (t, a) = if forward { (u, v) } else { (v, u) };
        let q = profile(t);
        let k = Vec3::new(axis[0], axis[1], axis[2])
            .normalized()
            .unwrap()
            .as_vec();
        let w = Vec3::new(q[0] - origin[0], q[1] - origin[1], q[2] - origin[2]);
        let r = w * cos(a) + k.cross(w) * sin(a) + k * (k.dot(w) * (1.0 - cos(a)));
        let l = [origin[0] + r.x, origin[1] + r.y, origin[2] + r.z];
        [0, 1, 2].map(|i| m[0][i] * l[0] + m[1][i] * l[1] + m[2][i] * l[2] + m[3][i])
    }
}

/// SolidCraft's placed revolutions are the quadrics they sweep (the pin SolidCraft's `smlib`
/// import `analytic`, through `scx_surface::revolved`): a line along the axis a cylinder,
/// square to it a plane, slanted through it a cone, a circle centred on it a sphere and one in
/// a plane through it a torus; placed by a rigid motion (a mirror among them), either way
/// round, each with the record's normal.
#[test]
fn placed_revolutions_are_the_quadrics_they_sweep() {
    let identity = placing([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], [0.0; 3]);
    let turned = placing(
        [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]],
        [1.0, -2.0, 0.5],
    );
    let tipped = placing([[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]], [0.0, 3.0, 0.0]);
    let mirror = placing([[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], [0.0; 3]);
    let line = |a: [f64; 3], b: [f64; 3]| {
        (
            record::Curve::Line { start: a, end: b },
            Box::new(move |t: f64| [0, 1, 2].map(|i| a[i] + t * (b[i] - a[i])))
                as Box<dyn Fn(f64) -> [f64; 3]>,
        )
    };
    let circle = |c: [f64; 3], r: f64| {
        // In the plane x z: x along +x, y along +z.
        (
            record::Curve::Circle {
                frame: Frame {
                    origin: c,
                    x_axis: [1., 0., 0.],
                    y_axis: [0., 0., 1.],
                },
                radius: r,
            },
            Box::new(move |t: f64| [c[0] + r * cos(t), c[1], c[2] + r * sin(t)])
                as Box<dyn Fn(f64) -> [f64; 3]>,
        )
    };
    let cases = [
        ("cylinder", line([2., 0., 0.], [2., 0., 3.])),
        ("plane", line([1., 0., 1.], [3., 0., 1.])),
        ("cone", line([1., 0., 0.], [2., 0., 2.])),
        ("sphere", circle([0., 0., 1.], 1.5)),
        ("torus", circle([4., 0., 0.], 1.0)),
    ];
    let samples = [(0.3, 0.4), (0.6, 2.0), (0.9, 5.0)];
    for (what, (profile, at)) in &cases {
        for (m, placed) in [
            (identity, "identity"),
            (turned, "turned"),
            (tipped, "tipped"),
            (mirror, "mirror"),
        ] {
            for forward in [true, false] {
                let s = Surface::PlacedRevolution {
                    profile: Box::new(profile.clone()),
                    origin: [0.0; 3],
                    axis: [0., 0., 1.],
                    matrix: m,
                    forward,
                };
                let p = placed_point(at, [0.0; 3], [0., 0., 1.], m, forward);
                let uv: Vec<(f64, f64)> = samples
                    .iter()
                    .map(|&(t, a)| if forward { (t, a) } else { (a, t) })
                    .collect();
                let how = format!("{what} {placed} forward {forward}");
                agrees(s.clone(), &p, &uv, &how);
                let (got, _) = surface(&face_of(s), 1e-9).unwrap();
                let kind = match got {
                    scx_surface::Surface::Plane(_) => "plane",
                    scx_surface::Surface::Cylinder(_) => "cylinder",
                    scx_surface::Surface::Cone(_) => "cone",
                    scx_surface::Surface::Sphere(_) => "sphere",
                    scx_surface::Surface::Torus(_) => "torus",
                    _ => "other",
                };
                assert_eq!(kind, *what, "{how}");
            }
        }
    }
}

/// A placed revolution that is no quadric, or placed by a matrix that is no rigid motion,
/// keeps its form and its definition as before; one that is a quadric is built exactly, its
/// definition not kept.
#[test]
fn a_placed_revolution_keeps_its_form_only_where_it_is_no_quadric() {
    let mut rec = cylinder(2.0, 3.0);
    let identity = placing([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], [0.0; 3]);
    let wall = |matrix, start: [f64; 3], end: [f64; 3]| Surface::PlacedRevolution {
        profile: Box::new(record::Curve::Line { start, end }),
        origin: [0.0; 3],
        axis: [0., 0., 1.],
        matrix,
        forward: true,
    };
    rec.faces[0].surface = wall(identity, [2., 0., 0.], [2., 0., 3.]);
    let built = build_it(&rec).unwrap();
    assert!(built.forms.is_empty() && built.stored.is_empty());
    let (s, kept) = surface(&rec.faces[0], 1e-9).unwrap();
    assert_eq!(kept, Kept::Exact { owed: vec![] });
    assert!(matches!(s, scx_surface::Surface::Cylinder(_)));
    let v = measures(&finished(&rec)).0;
    near(v, PI * 4.0 * 3.0, 1e-7, "volume");
    // A scaled placement (the profile at half size, doubled) is no rigid motion: kept.
    let scaled = placing([[2., 0., 0.], [0., 2., 0.], [0., 0., 2.]], [0.0; 3]);
    rec.faces[0].surface = wall(scaled, [1., 0., 0.], [1., 0., 1.5]);
    let built = build_it(&rec).unwrap();
    assert_eq!(built.forms[0].why, Why::PlacedRevolution);
    assert_eq!(built.stored.len(), 1);
    // A skew line sweeps a hyperboloid, no quadric the kernel holds: kept on its form.
    rec.faces[0].surface = wall(identity, [2., -1., 0.], [2., 1., 3.]);
    let built = build_it(&rec).unwrap();
    assert_eq!(built.forms[0].why, Why::PlacedRevolution);
}
