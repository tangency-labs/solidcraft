//! Closed-form cases for [`super::medial_ball`], [`super::analytic_thickness`] and
//! [`super::offset_relation`]: two planes straight apart and tilted, concentric spheres, coaxial
//! cones and tori, a B-spline wall and its certified offset, the same net moved, and a wall whose
//! thickness runs from 2.00 to 2.10. No expected value is read from a run.

use super::*;
use crate::eval::{Frame, Surface as Record};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::surface::face_surface::face_surface;
use crate::surface::surface::SurfaceKind;
use core::f64::consts::PI;

const BEZIER: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

/// The bicubic Bézier patch over `[0, 1]²` whose control points are `f` at the thirds: `f` itself
/// where `f` is affine (a cubic's linear precision).
fn bezier(f: impl Fn(f64, f64) -> [f64; 3]) -> Record {
    let points = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| f(f64::from(i) / 3.0, f64::from(j) / 3.0))
                .collect()
        })
        .collect();
    Record::Spline {
        u_knots: BEZIER.to_vec(),
        v_knots: BEZIER.to_vec(),
        points,
    }
}

fn face(k: &Kernel, r: &Record, domain: [[f64; 2]; 2]) -> FaceSurface {
    face_surface(k, r, None, domain, &[]).unwrap()
}

const UNIT: [[f64; 2]; 2] = [[0.0, 1.0], [0.0, 1.0]];

/// The face's parameters at fractions `s` and `t` of its box.
fn at(f: &FaceSurface, s: f64, t: f64) -> [f64; 2] {
    let [[u0, u1], [v0, v1]] = fe::face_domain(f);
    [u0 + s * (u1 - u0), v0 + t * (v1 - v0)]
}

/// The side of `f` whose outward normal at the middle of its box points along `away(p)`.
fn side<'a>(k: &Kernel, f: &'a FaceSurface, away: impl Fn(Point3) -> Vec3) -> Side<'a> {
    let uv = at(f, 0.5, 0.5);
    let (p, n) = (fe::point(k, f, uv).unwrap(), fe::normal(k, f, uv).unwrap());
    let outward = if n.dot(away(p)) > 0.0 { 1.0 } else { -1.0 };
    Side { face: f, outward }
}

fn frame(origin: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

/// A 10 × 10 plate, 3 thick: material between z = 0 (its outward normal down, against the
/// patch's +z) and z = 3 (out along +z). The ball at any point is 1.5, straight across.
#[test]
fn two_planes_straight_apart_give_a_ball_of_half_the_gap() {
    let k = Kernel::default();
    let a = face(&k, &bezier(|u, v| [10.0 * u, 10.0 * v, 0.0]), UNIT);
    let b = face(&k, &bezier(|u, v| [10.0 * u, 10.0 * v, 3.0]), UNIT);
    let (sa, sb) = (
        Side {
            face: &a,
            outward: -1.0,
        },
        Side {
            face: &b,
            outward: 1.0,
        },
    );
    let ball = medial_ball(&k, &sa, [0.25, 0.75], &sb, [0.5, 0.5], 10.0, 1e-9)
        .unwrap()
        .unwrap();
    assert!((ball.radius - 1.5).abs() <= 1e-12, "{ball:?}");
    assert!((ball.centre - Point3::new(2.5, 7.5, 1.5)).length() <= 1e-12);
    assert!((ball.opposed + 1.0).abs() <= 1e-12);
    assert!(ball.square);
    // too short a reach finds no face across
    assert!(
        medial_ball(&k, &sa, [0.25, 0.75], &sb, [0.5, 0.5], 1.0, 1e-9)
            .unwrap()
            .is_none()
    );
}

/// The far plane tilted by θ (slope 0.2): at a point whose chord along the near plane's normal is
/// `L` long, the ball tangent to both has `r = L cos θ / (1 + cos θ)` (its centre is `r` from the
/// near plane and `(L - r) cos θ` from the far one).
#[test]
fn a_tilted_plane_gives_the_bisectors_ball() {
    let k = Kernel::default();
    let a = face(&k, &bezier(|u, v| [10.0 * u, 10.0 * v, 0.0]), UNIT);
    let b = face(
        &k,
        &bezier(|u, v| [10.0 * u, 10.0 * v, 3.0 + 0.2 * 10.0 * u]),
        UNIT,
    );
    let (sa, sb) = (
        Side {
            face: &a,
            outward: -1.0,
        },
        Side {
            face: &b,
            outward: 1.0,
        },
    );
    let ball = medial_ball(&k, &sa, [0.5, 0.5], &sb, [0.5, 0.5], 10.0, 1e-9)
        .unwrap()
        .unwrap();
    let l = 3.0 + 0.2 * 5.0;
    let cos = 1.0 / (1.0_f64 + 0.04).sqrt();
    assert!(
        (ball.radius - l * cos / (1.0 + cos)).abs() <= 1e-10,
        "{ball:?}"
    );
    assert!((ball.opposed + cos).abs() <= 1e-12);
}

/// A shell of a sphere, outside radius 20 (its normal out from the centre, the sphere's own) and
/// inside 18 (out of the material toward the centre): every ball is 1, its centre on the sphere of
/// radius 19; the closed form names the wall 2 thick.
#[test]
fn concentric_spheres_give_balls_on_the_mean_sphere() {
    let k = Kernel::default();
    let patch = [[0.1, 1.2], [-0.6, 0.7]];
    let outer = face(
        &k,
        &Record::Sphere {
            frame: frame([1.0, 2.0, 3.0]),
            radius: 20.0,
        },
        patch,
    );
    let inner = face(
        &k,
        &Record::Sphere {
            frame: frame([1.0, 2.0, 3.0]),
            radius: 18.0,
        },
        patch,
    );
    let centre = Point3::new(1.0, 2.0, 3.0);
    let (so, si) = (
        side(&k, &outer, |p| p - centre),
        side(&k, &inner, |p| centre - p),
    );
    for (s, t) in [(0.3, 0.5), (0.9, 0.2), (0.6, 0.8)] {
        let uv = at(&outer, s, t);
        let ball = medial_ball(&k, &so, uv, &si, at(&inner, s, t), 5.0, 1e-9)
            .unwrap()
            .unwrap();
        assert!((ball.radius - 1.0).abs() <= 1e-10, "{ball:?}");
        let c = ball.centre - centre;
        assert!((c.length() - 19.0).abs() <= 1e-10);
    }
    assert_eq!(
        analytic_thickness(&k, &outer.surface, &inner.surface),
        Some(2.0)
    );
    let relation = offset_relation(&k, &so, &si, 2.0, 0.1).unwrap();
    assert_eq!(
        relation,
        Relation::Exact {
            thickness: 2.0,
            bound: 0.0
        }
    );
    // off centre: not an offset of the other
    let moved = face(
        &k,
        &Record::Sphere {
            frame: frame([1.5, 2.0, 3.0]),
            radius: 18.0,
        },
        patch,
    );
    assert_eq!(analytic_thickness(&k, &outer.surface, &moved.surface), None);
    // 5e-6 off centre, within the zone tolerance: still a closed form, but its bound is the
    // centres' distance (the gap runs from 1.999995 to 2.000005), not 0
    let nudged = face(
        &k,
        &Record::Sphere {
            frame: frame([1.0 + 5e-6, 2.0, 3.0]),
            radius: 18.0,
        },
        patch,
    );
    let sn = side(&k, &nudged, |p| centre - p);
    match offset_relation(&k, &so, &sn, 2.0, 0.1).unwrap() {
        Relation::Exact { thickness, bound } => {
            assert!((thickness - 2.0).abs() < 1e-12);
            assert!((bound - 5e-6).abs() < 1e-9, "{bound}");
        }
        other => panic!("{other:?}"),
    }
}

/// Coaxial cones of one half-angle α are offsets of each other: radii `r_a` and `r_b` at one
/// point of the axis are `|r_b - r_a| cos α` apart, square to their lines. Another half-angle is
/// not an offset; nor is a torus of another major radius. Tori of one centre, axis and major
/// radius are `|r_a - r_b|` apart.
#[test]
fn coaxial_cones_and_tori_of_one_ring_are_offsets_in_closed_form() {
    let k = Kernel::default();
    let alpha: f64 = PI / 6.0;
    let cone = |r: f64, half: f64| {
        face(
            &k,
            &Record::Cone {
                frame: frame([0.0; 3]),
                radius_at_origin: r,
                half_angle: half,
            },
            [[0.0, PI], [0.0, 10.0]],
        )
    };
    let (a, b) = (cone(10.0, alpha), cone(12.0, alpha));
    let t = analytic_thickness(&k, &a.surface, &b.surface).unwrap();
    assert!((t - 2.0 * det::cos(alpha)).abs() <= 1e-12, "{t}");
    assert_eq!(
        analytic_thickness(&k, &a.surface, &cone(12.0, alpha + 0.1).surface),
        None
    );
    let torus = |major: f64, minor: f64| {
        face(
            &k,
            &Record::Torus {
                frame: frame([0.0; 3]),
                major_radius: major,
                minor_radius: minor,
                tube_start: 0.0,
            },
            [[0.0, PI], [0.0, PI]],
        )
    };
    let (ta, tb) = (torus(30.0, 8.0), torus(30.0, 6.0));
    assert_eq!(analytic_thickness(&k, &ta.surface, &tb.surface), Some(2.0));
    assert_eq!(
        analytic_thickness(&k, &ta.surface, &torus(31.0, 6.0).surface),
        None
    );
}

/// The general rule gives the plane and cylinder closed forms the existing pairing uses: parallel
/// planes the distance between them, coaxial cylinders the difference of their radii.
#[test]
fn the_rule_reproduces_the_plane_and_cylinder_closed_forms() {
    let k = Kernel::default();
    let p = |z: f64| {
        face(
            &k,
            &Record::Plane {
                origin: [0.0, 0.0, z],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            [[0.0, 10.0], [0.0, 10.0]],
        )
    };
    assert_eq!(
        analytic_thickness(&k, &p(0.0).surface, &p(4.0).surface),
        Some(4.0)
    );
    let cyl = |r: f64| {
        face(
            &k,
            &Record::Cylinder {
                frame: frame([0.0; 3]),
                radius: r,
            },
            [[0.0, PI], [0.0, 10.0]],
        )
    };
    let (outer, inner) = (cyl(10.0), cyl(7.0));
    assert_eq!(
        analytic_thickness(&k, &outer.surface, &inner.surface),
        Some(3.0)
    );
    // and the ball between the two cylinders is 1.5 wherever it is read
    // radially out from the z axis, and in toward it
    let radial = |p: Point3| Vec3::new(p.x, p.y, 0.0);
    let (so, si) = (
        side(&k, &outer, radial),
        side(&k, &inner, |p| radial(p) * -1.0),
    );
    let ball = medial_ball(
        &k,
        &so,
        at(&outer, 0.3, 0.4),
        &si,
        at(&inner, 0.3, 0.4),
        5.0,
        1e-9,
    )
    .unwrap()
    .unwrap();
    assert!((ball.radius - 1.5).abs() <= 1e-10, "{ball:?}");
}

/// A wavy bicubic sheet over 60 × 40 and its certified offset by 2 into the material, written as a
/// plain net (no definition, as an import would bring it): the balls are 1 within the offset's
/// fit, and the wall is proved an offset wall 2 thick within the budget.
#[test]
fn a_b_spline_and_its_offset_written_as_a_plain_net_are_a_certified_wall() {
    let k = Kernel::default();
    let wavy = bezier(|u, v| {
        let bump = if (1.0 / 3.0..=2.0 / 3.0).contains(&u) && (1.0 / 3.0..=2.0 / 3.0).contains(&v) {
            4.0
        } else {
            0.0
        };
        [60.0 * u, 40.0 * v, bump]
    });
    let a = face(&k, &wavy, UNIT);
    let SurfaceKind::BSpline(form) = a.surface.kind() else {
        panic!("a spline record is a B-spline: {:?}", a.surface.kind());
    };
    let nurb = form.gw_nurb().unwrap().clone();
    // material on the +z side of the patch: the form's normal runs into it
    let g = certified_offset(&k, &nurb, 2.0, 1e-4).unwrap();
    let b = FaceSurface {
        surface: Surface::from(BSplineSurface::from_nurb(g.surface.clone(), false)),
        uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        trims: true,
        scale: [1.0, 1.0],
    };
    let (sa, sb) = (
        Side {
            face: &a,
            outward: -1.0,
        },
        Side {
            face: &b,
            outward: 1.0,
        },
    );
    let ball = medial_ball(&k, &sa, [0.5, 0.5], &sb, [0.5, 0.5], 10.0, 1e-9)
        .unwrap()
        .unwrap();
    assert!((ball.radius - 1.0).abs() <= 1e-4, "{ball:?}");
    match offset_relation(&k, &sa, &sb, 2.0, 0.1).unwrap() {
        Relation::Certified { thickness, bound } => {
            assert_eq!(thickness, 2.0);
            assert!(bound <= 0.1, "{bound}");
        }
        other => panic!("{other:?}"),
    }
    // The same net moved along z, as a re-fitted or exchanged face drifts: the wall is then 2
    // thick within the move (and the fits). At the default tolerance of a 2 mm wall, 1% of it,
    // 0.02 (budget 0.04), a drift of 3 micrometres is proved, its bound reported; three times the
    // tolerance, 0.06, is not, and is at a stated tolerance of 0.05 (budget 0.1).
    let moved = |dz: f64| {
        let mut net = g.surface.clone();
        let all: Vec<((usize, usize), f64)> = (0..=net.n())
            .flat_map(|i| (0..=net.m()).map(move |j| ((i, j), 1.0)))
            .collect();
        net.displace_cpts(&all, Vec3::new(0.0, 0.0, dz)).unwrap();
        FaceSurface {
            surface: Surface::from(BSplineSurface::from_nurb(net, false)),
            ..b.clone()
        }
    };
    let drift = moved(0.003);
    let sd = Side {
        face: &drift,
        outward: 1.0,
    };
    match offset_relation(&k, &sa, &sd, 2.0, 0.04).unwrap() {
        Relation::Certified { bound, .. } => assert!((0.0029..=0.04).contains(&bound), "{bound}"),
        other => panic!("{other:?}"),
    }
    let far = moved(0.06);
    let sf = Side {
        face: &far,
        outward: 1.0,
    };
    assert_eq!(
        offset_relation(&k, &sa, &sf, 2.0, 0.04).unwrap(),
        Relation::Unproved
    );
    match offset_relation(&k, &sa, &sf, 2.0, 0.1).unwrap() {
        Relation::Certified { bound, .. } => assert!((0.059..=0.1).contains(&bound), "{bound}"),
        other => panic!("{other:?}"),
    }
}

/// A wall 100 long whose thickness runs from 2.00 to 2.10 along it (the far face a plane tilted by
/// 0.001): read at its mean, 2.05, it is proved within 0.05 of that (the face lies exactly
/// ±0.05 off the offset at its two ends), so a stated tolerance of 0.05 (budget 0.1) builds it,
/// its mid-sheet within 0.025 of the true one, and a tolerance of 0.01 (budget 0.02) does not.
#[test]
fn a_wall_from_2_00_to_2_10_is_proved_at_a_loose_tolerance_and_not_a_tight_one() {
    let k = Kernel::default();
    let a = face(&k, &bezier(|u, v| [100.0 * u, 20.0 * v, 0.0]), UNIT);
    let b = face(
        &k,
        &bezier(|u, v| [100.0 * u, 20.0 * v, 2.0 + 0.1 * u]),
        UNIT,
    );
    let (sa, sb) = (
        Side {
            face: &a,
            outward: -1.0,
        },
        Side {
            face: &b,
            outward: 1.0,
        },
    );
    match offset_relation(&k, &sa, &sb, 2.05, 0.1).unwrap() {
        Relation::Certified { thickness, bound } => {
            assert_eq!(thickness, 2.05);
            assert!((0.05 - 1e-9..=0.05 + 1e-6).contains(&bound), "{bound}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        offset_relation(&k, &sa, &sb, 2.05, 0.02).unwrap(),
        Relation::Unproved
    );
}

/// Hostile input is refused, never a panic.
#[test]
fn hostile_reach_and_senses_are_refused() {
    let k = Kernel::default();
    let a = face(&k, &bezier(|u, v| [u, v, 0.0]), UNIT);
    let b = face(&k, &bezier(|u, v| [u, v, 1.0]), UNIT);
    let good = Side {
        face: &a,
        outward: -1.0,
    };
    let other = Side {
        face: &b,
        outward: 1.0,
    };
    for (reach, slack) in [
        (f64::NAN, 1e-9),
        (0.0, 1e-9),
        (1.0, -1.0),
        (f64::INFINITY, 1e-9),
    ] {
        assert!(medial_ball(&k, &good, [0.5, 0.5], &other, [0.5, 0.5], reach, slack).is_err());
    }
    let bad = Side {
        face: &a,
        outward: 0.5,
    };
    assert!(medial_ball(&k, &bad, [0.5, 0.5], &other, [0.5, 0.5], 1.0, 1e-9).is_err());
    assert!(offset_relation(&k, &good, &other, f64::NAN, 0.1).is_err());
    assert!(offset_relation(&k, &good, &other, 1.0, 0.0).is_err());
}

/// Knots carried from one clamped vector onto another by the map of their ends, each new one
/// once, none already there and none at an end.
#[test]
fn knots_are_carried_onto_another_vector_once() {
    let fine = [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
    let coarse = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    assert_eq!(knots_to_add(&fine, &coarse), vec![0.5, 1.5]);
    assert!(knots_to_add(&coarse, &coarse).is_empty());
    assert!(knots_to_add(&[], &coarse).is_empty());
    assert!(knots_to_add(&[1.0, 1.0], &coarse).is_empty());
}

/// Of the thicknesses two definitions give, one is taken only when it alone lies within the
/// budget (and bounds) of the balls' reading: the sum and the difference both near it cannot be
/// told apart.
#[test]
fn a_definition_thickness_is_taken_only_when_one_alone_is_near() {
    assert_eq!(one_near(&[1.99, 2.01], 2.001, 0.012, 0.0), None);
    assert_eq!(one_near(&[1.99, 2.01], 1.99, 0.005, 0.0), Some(1.99));
    assert_eq!(one_near(&[2.0, 2.0], 2.0, 0.01, 0.0), Some(2.0));
    assert_eq!(one_near(&[2.0, 6.0], 4.0, 0.01, 0.0), None);
    assert_eq!(one_near(&[], 2.0, 0.01, 0.0), None);
    assert_eq!(one_near(&[f64::NAN, -2.0, 2.0], 2.0, 0.01, 0.0), Some(2.0));
}
