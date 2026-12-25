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
    // either face first: the relation is about the distances between the two, so it holds read
    // from either, the proof then offsetting the other face
    for (first, second) in [(&sa, &sb), (&sb, &sa)] {
        match offset_relation(&k, first, second, 2.0, 0.1).unwrap() {
            Relation::Certified { thickness, bound } => {
                assert_eq!(thickness, 2.0);
                assert!(bound <= 0.1, "{bound}");
            }
            other => panic!("{other:?}"),
        }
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

/// The values the definitions give are each exact: they must agree, and the balls' reading only
/// checks the one they give; it never chooses between values.
#[test]
fn definition_thicknesses_are_taken_only_when_they_agree_with_each_other_and_the_reading() {
    assert_eq!(agreed(&[1.99], 1.99, 0.005, 0.0), Some(1.99));
    assert_eq!(agreed(&[2.0, 2.0], 2.0, 0.01, 0.0), Some(2.0));
    assert_eq!(agreed(&[2.0, 2.0 + 1e-9], 2.0, 0.01, 1e-8), Some(2.0));
    assert_eq!(agreed(&[1.99, 2.01], 2.0, 0.1, 0.0), None);
    assert_eq!(agreed(&[1.99], 2.01, 0.005, 0.0), None);
    assert_eq!(agreed(&[], 2.0, 0.01, 0.0), None);
    assert_eq!(agreed(&[f64::NAN], 2.0, 0.01, 0.0), None);
    assert_eq!(agreed(&[2.0, -2.0], 2.0, 0.01, 0.0), None);
}

/// The face over the unit box of the bicubic patch `f` lifted by `dz` along z (its points
/// reversed in u, which turns its normal, where `reversed`), its surface keeping the definition
/// `base + d n` where one is given.
fn sheet(k: &Kernel, dz: f64, reversed: bool, definition: Option<(&Surface, f64)>) -> FaceSurface {
    let mut r = bezier(|u, v| [40.0 * u, 30.0 * v, 6.0 * u * (1.0 - u) + 4.0 * v * v + dz]);
    if let (true, Record::Spline { points, .. }) = (reversed, &mut r) {
        points.reverse();
    }
    let mut f = face(k, &r, UNIT);
    if let Some((base, d)) = definition {
        f.surface
            .set_offset_definition(OffsetDefinition::new(base.clone(), d, 1e-9).unwrap());
    }
    f
}

/// Two sheets defined on one base, `S + 2 n` and `S + 0.01 n` (#32295's review): the wall between
/// them is 1.99, taken from the definitions alone. A reading of 2.01 within a budget of 0.005 does
/// not turn it into 2.01, the sum: it disagrees with the definitions, and the pair falls through
/// to the proof (here `Unproved`, both faces being kept with definitions). The base given the
/// other way round (its normal turned, `S'` with `n' = -n`) is read by its proved sense: `S' +
/// 0.01 n'` lies on the base's far side, 2.01 away, the sum; `S' - 0.01 n'` is the first sheet
/// again, 1.99. A base not proved the same surface (moved 1e-6) gives no sense, so no exact
/// thickness: the pair falls through.
#[test]
fn two_sheets_on_one_base_take_their_sense_from_the_bases_proof_not_from_the_reading() {
    let k = Kernel::default();
    let base = sheet(&k, 0.0, false, None).surface;
    let turned = sheet(&k, 0.0, true, None).surface;
    let nudged = sheet(&k, 1e-6, false, None).surface;
    let far = sheet(&k, 2.0, false, Some((&base, 2.0)));
    let up = |_: Point3| Vec3::new(0.0, 0.0, 1.0);
    let down = |_: Point3| Vec3::new(0.0, 0.0, -1.0);
    let exact = |r: Relation| match r {
        Relation::Exact { thickness, bound } => {
            assert!(bound <= 1e-8, "{bound}");
            Some(thickness)
        }
        Relation::Unproved => None,
        other @ Relation::Certified { .. } => panic!("{other:?}"),
    };
    let relation = |near: &FaceSurface, estimate: f64| {
        offset_relation(
            &k,
            &side(&k, &far, up),
            &side(&k, near, down),
            estimate,
            0.005,
        )
        .unwrap()
    };
    let same = sheet(&k, 0.01, false, Some((&base, 0.01)));
    let t = exact(relation(&same, 1.99)).unwrap();
    assert!((t - 1.99).abs() <= 1e-12, "{t}");
    assert_eq!(exact(relation(&same, 2.01)), None);
    let below = sheet(&k, -0.01, false, Some((&turned, 0.01)));
    let t = exact(relation(&below, 2.01)).unwrap();
    assert!((t - 2.01).abs() <= 1e-12, "{t}");
    assert_eq!(exact(relation(&below, 1.99)), None);
    let again = sheet(&k, 0.01, false, Some((&turned, -0.01)));
    let t = exact(relation(&again, 1.99)).unwrap();
    assert!((t - 1.99).abs() <= 1e-12, "{t}");
    let unproved = sheet(&k, 0.01, false, Some((&nudged, 0.01)));
    assert_eq!(exact(relation(&unproved, 1.99)), None);
}

/// A kept bound only stated, not proved (a sheet built with "Certify geometry" off), never enters
/// a wall's bound as proved: the wall between a plane and its sheet 2 above is `Unproved` until
/// the sheet's bound is proved, and exact, 2, once it is (on the reader's copy).
#[test]
fn a_sheet_whose_kept_bound_is_only_stated_is_proved_before_its_wall_is_related() {
    let k = Kernel::default();
    // bicubic, as a sheet's net is
    let plane = |z: f64| bezier(|u, v| [40.0 * u, 20.0 * v, z]);
    let base = face(&k, &plane(0.0), UNIT);
    let mut top = face(&k, &plane(2.0), UNIT);
    let mut stated = OffsetDefinition::new(base.surface.clone(), 2.0, 1e-9).unwrap();
    crate::surface::offset_definition::mark_uncertified(&mut stated);
    top.surface.set_offset_definition(stated);
    assert!(!kept_bound_proved(&top.surface));
    let up = |_: Point3| Vec3::new(0.0, 0.0, 1.0);
    let down = |_: Point3| Vec3::new(0.0, 0.0, -1.0);
    let relation = |top: &FaceSurface| {
        offset_relation(&k, &side(&k, top, up), &side(&k, &base, down), 2.0, 0.04).unwrap()
    };
    assert_eq!(relation(&top), Relation::Unproved);
    assert!(prove_kept_bound(&k, &mut top.surface).unwrap());
    assert!(kept_bound_proved(&top.surface));
    match relation(&top) {
        Relation::Exact { thickness, bound } => {
            assert!((thickness - 2.0).abs() <= 1e-12, "{thickness}");
            assert!(bound <= 1e-8, "{bound}");
        }
        other => panic!("{other:?}"),
    }
}

/// #38600: a face trimmed out of a larger sheet and its thickened copy. The face lies on the whole
/// sheet `S` (40 long in u) and keeps its whole box, its trim at u = 0.3. The copy is `S + 2 n` of
/// the part from 0.3 to 1, its net the certified offset of that part, and keeps that definition.
/// The two boxes' patches end 0.3 x 40 = 12 mm apart, past the budget of 0.04, but over the base's
/// box the copy is proved 2 from the face, and so is a piece of it, from 0.5 on. A copy that keeps
/// no definition has no box to go by, and one whose base is another surface gives none: neither is
/// proved. The definition only names the part: a net 2.1 off that states 2 is not proved.
#[test]
fn a_sheet_made_from_a_part_of_a_faces_surface_is_proved_over_that_part() {
    let k = Kernel::default();
    let whole = sheet(&k, 0.0, false, None);
    let SurfaceKind::BSpline(form) = whole.surface.kind() else {
        panic!("a spline record is a B-spline");
    };
    let part = extract_patch(form.gw_nurb().unwrap(), Rectangle::new(0.3, 1.0, 0.0, 1.0)).unwrap();
    let made = certified_offset(&k, &part, 2.0, 1e-4).unwrap();
    let farther = certified_offset(&k, &part, 2.1, 1e-4).unwrap();
    let copy = |net: &Nurb, base: Option<&Surface>, from: f64| {
        let mut surface = Surface::from(BSplineSurface::from_gw_nurb(net));
        if let Some(base) = base {
            surface.set_offset_definition(
                OffsetDefinition::new(base.clone(), 2.0, made.bound).unwrap(),
            );
        }
        FaceSurface {
            surface,
            uv_domain: Extent2d::from_bounds(from, 0.0, 1.0, 1.0),
            trims: true,
            scale: [1.0, 1.0],
        }
    };
    // the copy lies along the face's +n, so its material does and its outward normal is -n
    let face = Side {
        face: &whole,
        outward: -1.0,
    };
    let bound = |b: &FaceSurface| offset_bound(&k, &face, b, 2.0, 0.04).unwrap();
    let base = Surface::from(BSplineSurface::from_gw_nurb(&part));
    for from in [0.3, 0.5] {
        let proved = bound(&copy(&made.surface, Some(&base), from)).unwrap();
        assert!(proved > 0.0 && proved <= 0.04, "{from}: {proved}");
    }
    assert_eq!(bound(&copy(&farther.surface, Some(&base), 0.3)), None);
    assert_eq!(bound(&copy(&made.surface, None, 0.3)), None);
    let elsewhere = sheet(&k, 1.0, false, None).surface;
    assert_eq!(bound(&copy(&made.surface, Some(&elsewhere), 0.3)), None);
}

/// A net refined to another's knots is made only within the cap on its control points, checked
/// before anything is made: a bicubic patch (4 × 4) given the nine interior knots of a net broken
/// at every tenth in u holds 13 × 4 = 52 points, refined at a cap of 52 and not at 51.
#[test]
fn a_refinement_past_the_cap_on_control_points_is_not_made() {
    let k = Kernel::default();
    let coarse_face = face(
        &k,
        &bezier(|u, v| [40.0 * u, 30.0 * v, 6.0 * u * (1.0 - u)]),
        UNIT,
    );
    let SurfaceKind::BSpline(form) = coarse_face.surface.kind() else {
        panic!("a spline record is a B-spline");
    };
    let coarse = form.gw_nurb().unwrap().clone();
    let tenths: Vec<f64> = (1..10).map(|i| f64::from(i) / 10.0).collect();
    let fine = insert_knots(&coarse, &tenths, Direction::U).unwrap();
    assert_eq!((fine.n() + 1, fine.m() + 1), (13, 4));
    let refined = with_knots_of(&coarse, &fine, 52).unwrap();
    assert_eq!((refined.n() + 1, refined.m() + 1), (13, 4));
    assert!(with_knots_of(&coarse, &fine, 51).is_none());
    // the other way, nothing to add: the net as it is
    let same = with_knots_of(&fine, &coarse, 52).unwrap();
    assert_eq!((same.n() + 1, same.m() + 1), (13, 4));
}

/// A wall known by definition is exact only within the budget: the definition's bound (0.01) is
/// the relation's, so a budget of 0.001 proves nothing and one of 0.04 the exact wall.
#[test]
fn a_definition_whose_bound_passes_the_budget_proves_nothing() {
    let k = Kernel::default();
    let plane = |z: f64| bezier(|u, v| [40.0 * u, 20.0 * v, z]);
    let base = face(&k, &plane(0.0), UNIT);
    let mut top = face(&k, &plane(2.0), UNIT);
    top.surface
        .set_offset_definition(OffsetDefinition::new(base.surface.clone(), 2.0, 0.01).unwrap());
    let up = |_: Point3| Vec3::new(0.0, 0.0, 1.0);
    let down = |_: Point3| Vec3::new(0.0, 0.0, -1.0);
    let relation = |budget: f64| {
        offset_relation(&k, &side(&k, &top, up), &side(&k, &base, down), 2.0, budget).unwrap()
    };
    assert_eq!(relation(0.001), Relation::Unproved);
    assert_eq!(
        relation(0.04),
        Relation::Exact {
            thickness: 2.0,
            bound: 0.01
        }
    );
}

/// A net made by another construction may run its parameters the other way or swap them: of the
/// eight ways to run it, the one whose corners match is taken, so the refinement carries each
/// net's knots onto the other's matching direction, and the proof is of the same surface. Here
/// the wavy patch broken at its u-tenths, transposed and reversed in u: aligned, it runs as the
/// patch does again, its u knots the patch's.
#[test]
fn a_net_running_its_parameters_another_way_is_aligned_before_the_proof() {
    let k = Kernel::default();
    let wavy = face(
        &k,
        &bezier(|u, v| [40.0 * u, 30.0 * v, 6.0 * u * (1.0 - u) + 4.0 * v * v]),
        UNIT,
    );
    let SurfaceKind::BSpline(form) = wavy.surface.kind() else {
        panic!("a spline record is a B-spline");
    };
    let tenths: Vec<f64> = (1..10).map(|i| f64::from(i) / 10.0).collect();
    let g = insert_knots(form.gw_nurb().unwrap(), &tenths, Direction::U).unwrap();
    let mut other = g.clone();
    other.swap_uv();
    let other = other.reversed(Direction::U).unwrap();
    assert_ne!(other.u_knots(), g.u_knots());
    let turned = aligned(&g, &other).unwrap();
    assert_eq!(turned.u_knots(), g.u_knots());
    assert_eq!(turned.v_knots(), g.v_knots());
    let e = certify_nurbs_within_tolerance(&g, &turned, 1e-6, true).unwrap();
    assert!(e <= 1e-9, "{e}");
}

/// The points of a profile, at fractions of it: the ends of a line, or eight points of an arc.
fn profile_points(p: &Profile) -> Vec<Point3> {
    match *p {
        Profile::Line { start, end } => (0..=8)
            .map(|i| start + (end - start) * (f64::from(i) / 8.0))
            .collect(),
        Profile::Arc {
            centre,
            normal,
            reference,
            radius,
            start,
            end,
        } => {
            let side = normal.cross(reference);
            (0..=8)
                .map(|i| {
                    let a = start + (end - start) * f64::from(i) / 8.0;
                    centre + (reference * det::cos(a) + side * det::sin(a)) * radius
                })
                .collect()
        }
    }
}

#[test]
fn a_sphere_walls_mid_surface_is_the_concentric_sphere_through_the_mid_point() {
    // a wall of spheres about (1, 2, 3); the mid point 19 from the centre
    let centre = Point3::new(1.0, 2.0, 3.0);
    let s = Implicit::Sphere {
        centre,
        radius: 20.0,
    };
    let mid = centre + Vec3::new(0.0, 0.6, 0.8) * 19.0;
    let r = mid_revolution(&s, mid, [0.0, 0.0]).unwrap();
    assert_eq!((r.origin, r.axis), (centre, Vec3::Z));
    let Profile::Arc {
        centre: c,
        radius,
        start,
        end,
        ..
    } = r.profile
    else {
        panic!("{r:?}")
    };
    assert_eq!(c, centre);
    assert!((radius - 19.0).abs() < 1e-12, "{radius}");
    assert!((end - start - PI).abs() < 1e-15);
    // pole to pole: the arc runs from the top of the sphere to its bottom, all at 19
    let pts = profile_points(&r.profile);
    for p in &pts {
        assert!(((*p - centre).length() - 19.0).abs() < 1e-12, "{p:?}");
    }
    assert!(
        (pts[0] - (centre + Vec3::Z * 19.0)).length() < 1e-12,
        "{:?}",
        pts[0]
    );
    assert!(
        (pts[8] - (centre - Vec3::Z * 19.0)).length() < 1e-12,
        "{:?}",
        pts[8]
    );
    // a mid point on the centre has no sphere
    assert!(mid_revolution(&s, centre, [0.0, 0.0]).is_none());
}

#[test]
fn a_cone_walls_mid_surface_is_the_coaxial_cone_of_its_half_angle_with_the_apex_moved() {
    // the frustum's outer cone: radius 20 at z = 0, 10 at z = 30 (tan = -1/3), wall 1 thick
    let (tan, t) = (-1.0 / 3.0, 1.0);
    let cos = 3.0 / 10f64.sqrt();
    let s = Implicit::Cone {
        origin: Point3::ZERO,
        axis: Vec3::Z,
        radius: 20.0,
        tan_angle: tan,
    };
    // the mid point (t / 2) / cos in from the outer cone at z = 15 (radius 15), along x
    let inset = 0.5 * t / cos;
    let mid = Point3::new(15.0 - inset, 0.0, 15.0);
    let r = mid_revolution(&s, mid, [-1.0, 31.0]).unwrap();
    assert_eq!((r.origin, r.axis), (Point3::ZERO, Vec3::Z));
    let Profile::Line { start, end } = r.profile else {
        panic!("{r:?}")
    };
    // the same half-angle, every radius `inset` less: 20 - inset - z / 3
    for (p, z) in [(start, -1.0), (end, 31.0)] {
        assert!((p.z - z).abs() < 1e-12 && p.y.abs() < 1e-12, "{p:?}");
        assert!((p.x - (20.0 - inset - z / 3.0)).abs() < 1e-12, "{p:?}");
    }
    // a span past the apex (at z = 3 (20 - inset)) stops there
    let apex = 3.0 * (20.0 - inset);
    let Profile::Line { end, .. } = mid_revolution(&s, mid, [0.0, 100.0]).unwrap().profile else {
        panic!()
    };
    assert!((end.z - apex).abs() < 1e-9 && end.x.abs() < 1e-9, "{end:?}");
    // a span all past the apex, and a mid point on the axis, have none
    assert!(mid_revolution(&s, mid, [apex + 1.0, apex + 2.0]).is_none());
    assert!(mid_revolution(&s, Point3::new(0.0, 0.0, 5.0), [0.0, 30.0]).is_none());
}

#[test]
fn a_torus_walls_mid_surface_is_the_torus_of_its_ring_through_the_mid_point() {
    // a ring of radius 30 about z through (0, 0, -2); the mid point 7 from the ring, off its
    // plane: rho = 30 + sqrt(40), h = 3
    let centre = Point3::new(0.0, 0.0, -2.0);
    let s = Implicit::Torus {
        centre,
        axis: Vec3::Z,
        major: 30.0,
        minor: 8.0,
    };
    let rho = 30.0 + 40f64.sqrt();
    let mid = centre + Vec3::new(0.0, rho, 3.0);
    let r = mid_revolution(&s, mid, [0.0, 0.0]).unwrap();
    assert_eq!((r.origin, r.axis), (centre, Vec3::Z));
    let Profile::Arc {
        centre: c,
        radius,
        start,
        end,
        ..
    } = r.profile
    else {
        panic!("{r:?}")
    };
    assert!((c - (centre + Vec3::Y * 30.0)).length() < 1e-12, "{c:?}");
    assert!((radius - 7.0).abs() < 1e-12, "{radius}");
    assert!((end - start - 2.0 * PI).abs() < 1e-15);
    // the whole tube circle, in the half-plane through the axis and the mid point
    for p in profile_points(&r.profile) {
        assert!(p.x.abs() < 1e-12, "{p:?}");
        assert!(((p - c).length() - 7.0).abs() < 1e-12, "{p:?}");
    }
    // the mid point itself lies on it
    assert!(((mid - c).length() - 7.0).abs() < 1e-12);
    // a tube as wide as the ring, and a mid point on the axis, have none
    assert!(mid_revolution(&s, centre + Vec3::new(0.0, 60.0, 0.0), [0.0, 0.0]).is_none());
    assert!(mid_revolution(&s, centre + Vec3::Z, [0.0, 0.0]).is_none());
}

#[test]
fn a_planes_wall_has_no_revolution() {
    let s = Implicit::Plane {
        origin: Point3::ZERO,
        normal: Vec3::Z,
    };
    assert!(mid_revolution(&s, Point3::new(1.0, 2.0, 3.0), [0.0, 1.0]).is_none());
}
