//! The axis a set of surfaces of revolution share (`geom::axial_section::common_axis`), and a
//! plane's section by a plane its normal lies in (`Revolved::Plane`): two tubes' cylinders,
//! bevel cone, land plane, a torus and a sphere on the axis share it; a cylinder moved off it, or
//! a plane leaning across it, is named; planes and spheres alone give none; a land's section by a
//! plane through the axis is its two lines, kept where the face is (T49, #18500).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // test helpers
use solidcore::geom::axial_section::{
    axial_section, common_axis, holds_axis, points_round_axis, spread_about_axis, AxialPiece,
    CommonAxis, Revolved,
};
use solidcore::geom::vector3d::Vec3;
use solidcore::math::det;

const TOL: f64 = 1e-5;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The corners of the box from (-30, -48, -48) to (30, 48, 48): two tubes end to end.
fn tube_box() -> Vec<Vec3> {
    let mut out = Vec::new();
    for x in [-30.0, 30.0] {
        for y in [-48.0, 48.0] {
            for z in [-48.0, 48.0] {
                out.push(v(x, y, z));
            }
        }
    }
    out
}

fn cylinder(y: f64, radius: f64) -> Revolved {
    Revolved::Cylinder {
        origin: v(-30.0, y, 0.0),
        axis: v(1.0, 0.0, 0.0),
        radius,
    }
}

fn land(normal: Vec3) -> Revolved {
    Revolved::Plane {
        point: v(-1.0, 0.0, 0.0),
        normal,
    }
}

fn shared() -> Vec<Revolved> {
    vec![
        cylinder(0.0, 48.0),
        Revolved::Cone {
            apex: v(23.248_711_305_964_28, 0.0, 0.0),
            axis: v(-1.0, 0.0, 0.0),
            half_angle: 60.0_f64.to_radians(),
        },
        land(v(1.0, 0.0, 0.0)),
        cylinder(0.0, 40.0),
        Revolved::Torus {
            centre: v(5.0, 0.0, 0.0),
            axis: v(-1.0, 0.0, 0.0),
            major: 44.0,
            minor: 3.0,
        },
        Revolved::Sphere {
            centre: v(12.0, 0.0, 0.0),
            radius: 10.0,
        },
    ]
}

fn boxed(surfaces: Vec<Revolved>) -> Vec<(Revolved, Vec<Vec3>)> {
    surfaces.into_iter().map(|s| (s, tube_box())).collect()
}

#[test]
fn surfaces_about_one_axis_share_it() {
    match common_axis(&boxed(shared()), TOL) {
        CommonAxis::About { origin, axis, by } => {
            assert_eq!(by, 0);
            assert!(
                origin.y.abs() < 1e-12 && origin.z.abs() < 1e-12,
                "{origin:?}"
            );
            assert!((axis.x.abs() - 1.0).abs() < 1e-12, "{axis:?}");
        }
        other => panic!("{other:?}"),
    }
    // the order of the surfaces changes which gives the axis, not the answer
    let mut turned = shared();
    turned.rotate_left(2);
    assert!(matches!(
        common_axis(&boxed(turned), TOL),
        CommonAxis::About { by: 1, .. }
    ));
}

#[test]
fn a_surface_off_the_axis_is_named() {
    // the bore moved 0.01 off the axis
    let mut off = shared();
    off[3] = cylinder(0.01, 40.0);
    assert_eq!(
        common_axis(&boxed(off), TOL),
        CommonAxis::NotAbout { surface: 3 }
    );
    // within the tolerance it is on it
    let mut near = shared();
    near[3] = cylinder(0.5 * TOL, 40.0);
    assert!(matches!(
        common_axis(&boxed(near), TOL),
        CommonAxis::About { .. }
    ));
    // the land leaning 0.001 rad across the axis: 0.06 off over the box's reach
    let mut leaning = shared();
    leaning[2] = land(v(1.0, 0.001, 0.0));
    assert_eq!(
        common_axis(&boxed(leaning), TOL),
        CommonAxis::NotAbout { surface: 2 }
    );
    // a sphere whose centre is off the axis
    let mut ball = shared();
    ball[5] = Revolved::Sphere {
        centre: v(12.0, 0.0, 0.01),
        radius: 10.0,
    };
    assert_eq!(
        common_axis(&boxed(ball), TOL),
        CommonAxis::NotAbout { surface: 5 }
    );
}

#[test]
fn planes_and_spheres_alone_give_no_axis() {
    let only = vec![
        land(v(1.0, 0.0, 0.0)),
        Revolved::Sphere {
            centre: v(12.0, 0.0, 0.0),
            radius: 10.0,
        },
    ];
    assert_eq!(common_axis(&boxed(only), TOL), CommonAxis::Undetermined);
    assert_eq!(common_axis(&[], TOL), CommonAxis::Undetermined);
}

#[test]
fn a_land_cut_through_the_axis_is_its_two_lines() {
    // the land x = -1 between the bore (r 40) and the bevel's foot (r 42), cut by z = 0
    let cuts = [
        v(-1.0, 40.0, 0.0),
        v(-1.0, 42.0, 0.0),
        v(-1.0, -40.0, 0.0),
        v(-1.0, -42.0, 0.0),
    ];
    let on_face = |p: Vec3| -> Result<bool, ()> {
        let r = det::hypot(p.y, p.z);
        Ok((40.0..=42.0).contains(&r) && (p.x + 1.0).abs() < 1e-9)
    };
    let pieces = axial_section(
        &land(v(1.0, 0.0, 0.0)),
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 1.0),
        &tube_box(),
        TOL,
        &cuts,
        on_face,
    )
    .unwrap()
    .unwrap();
    let mut ys: Vec<[f64; 2]> = pieces
        .iter()
        .map(|p| match *p {
            AxialPiece::Line { start, end } => {
                assert!(
                    (start.x + 1.0).abs() < 1e-12 && (end.x + 1.0).abs() < 1e-12,
                    "{p:?}"
                );
                [start.y.min(end.y), start.y.max(end.y)]
            }
            _ => panic!("{p:?}"),
        })
        .collect();
    ys.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(ys, vec![[-42.0, -40.0], [40.0, 42.0]]);
    // a cutting plane the land's normal leaves gives none
    let none = axial_section(
        &land(v(1.0, 0.0, 0.0)),
        v(0.0, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        &tube_box(),
        TOL,
        &cuts,
        on_face,
    );
    assert_eq!(none.unwrap(), None);
}

#[test]
fn a_plane_section_that_overflows_gives_none_and_keeps_the_axis_verdict() {
    // CodeRabbit on #23751: a plane at z = -1e308 cut through z = 1e308 overflows to NaN
    let far = Revolved::Plane {
        point: v(0.0, 0.0, -1e308),
        normal: v(1.0, 0.0, 0.0),
    };
    let (at, n, extent) = (v(0.0, 0.0, 1e308), v(0.0, 0.0, 1.0), [v(0.0, 0.0, 0.0)]);
    assert!(holds_axis(&far, at, n, &extent, TOL));
    let got = axial_section(&far, at, n, &extent, TOL, &[], |_| -> Result<bool, ()> {
        panic!("no point reaches on_face")
    });
    assert_eq!(got.unwrap(), None);
}

/// `n` points evenly round a circle of radius `r` about the line through (1, 2, 3) along z, at
/// height `z`, over the half turn from angle 0 when `half`.
fn circle(n: usize, r: f64, z: f64, half: bool) -> Vec<Vec3> {
    let turn = if half {
        std::f64::consts::PI
    } else {
        2.0 * std::f64::consts::PI
    };
    let steps = if half { n - 1 } else { n };
    (0..n)
        .map(|i| {
            let (sin, cos) = det::sin_cos(turn * i as f64 / steps as f64);
            v(1.0 + r * cos, 2.0 + r * sin, z)
        })
        .collect()
}

/// Points on a circle about the axis lie at its radius; a full circle of `n` leaves a gap of
/// one `n`th of a turn, a half circle half a turn; a normal along the axis leans 1, one square
/// to it 0, one at 60 degrees to it a half (T49, #24786).
#[test]
fn points_about_an_axis_spread_in_closed_form() {
    let (o, z) = (v(1.0, 2.0, 0.0), v(0.0, 0.0, 2.0));
    let tau = 2.0 * std::f64::consts::PI;
    let full = spread_about_axis(o, z, &circle(12, 3.0, 5.0, false), &[]).unwrap();
    assert!(
        (full.near - 3.0).abs() < 1e-12 && (full.far - 3.0).abs() < 1e-12,
        "{full:?}"
    );
    assert!(
        (full.gap - tau / 12.0).abs() < 1e-12 && full.lean == 0.0,
        "{full:?}"
    );
    let half = spread_about_axis(o, z, &circle(7, 4.0, -1.0, true), &[]).unwrap();
    assert!(
        (half.gap - tau / 2.0).abs() < 1e-12 && (half.far - 4.0).abs() < 1e-12,
        "{half:?}"
    );
    // A point on the axis counts toward the distances only.
    let mut on = circle(12, 3.0, 0.0, false);
    on.push(v(1.0, 2.0, 7.0));
    let with = spread_about_axis(o, z, &on, &[]).unwrap();
    assert!(
        with.near == 0.0 && (with.far - 3.0).abs() < 1e-12,
        "{with:?}"
    );
    assert!((with.gap - tau / 12.0).abs() < 1e-12, "{with:?}");
    let s = spread_about_axis(o, z, &[v(4.0, 2.0, 0.0)], &[v(0.0, 0.0, -5.0)]).unwrap();
    assert!(s.gap == tau && (s.lean - 1.0).abs() < 1e-12, "{s:?}");
    let square = spread_about_axis(o, z, &[v(4.0, 2.0, 0.0)], &[v(1.0, 1.0, 0.0)]).unwrap();
    assert!(square.lean.abs() < 1e-12, "{square:?}");
    let sixty = spread_about_axis(o, z, &[v(4.0, 2.0, 0.0)], &[v(3f64.sqrt(), 0.0, 1.0)]).unwrap();
    assert!((sixty.lean - 0.5).abs() < 1e-12, "{sixty:?}");
}

/// No points, a direction of no length or a number that is not finite give none.
#[test]
fn points_about_no_axis_have_no_spread() {
    let p = [v(1.0, 0.0, 0.0)];
    assert!(spread_about_axis(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), &[], &[]).is_none());
    assert!(spread_about_axis(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0), &p, &[]).is_none());
    assert!(spread_about_axis(v(f64::NAN, 0.0, 0.0), v(0.0, 0.0, 1.0), &p, &[]).is_none());
    assert!(spread_about_axis(
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 1.0),
        &[v(f64::NAN, 0.0, 0.0)],
        &[]
    )
    .is_none());
    assert!(points_round_axis(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 1.0, 2.0, 4).is_none());
}

/// Probe points lie at the radius from the axis, at the level along it, a quarter turn apart.
#[test]
fn points_round_an_axis_lie_at_its_radius_and_level() {
    let (o, z) = (v(1.0, 2.0, 3.0), v(0.0, 0.0, 4.0));
    let pts = points_round_axis(o, z, 2.5, 6.0, 4).unwrap();
    assert_eq!(pts.len(), 4);
    for p in &pts {
        assert!((p.z - 5.5).abs() < 1e-12, "{p:?}");
        assert!(
            (((p.x - 1.0) * (p.x - 1.0) + (p.y - 2.0) * (p.y - 2.0)).sqrt() - 6.0).abs() < 1e-12,
            "{p:?}"
        );
    }
    let s = spread_about_axis(o, z, &pts, &[]).unwrap();
    assert!((s.gap - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{s:?}");
}

/// Two faces' lines that end a few millionths apart at the vertex they share (each found it from
/// an edge held near their circle) end at one point, where the two lines meet; an arc's end
/// stands and a line end near it moves onto it; ends further apart than the gap, and a gap that
/// is not a positive number, move nothing.
#[test]
fn section_piece_ends_near_each_other_become_one_point() {
    use solidcore::geom::axial_section::weld_piece_ends;
    let gap = 16.0 * TOL;
    // The wall x = -5 from z = 9 down to its corner (-5, 0, 3), and a slope through that corner
    // along (2, 0, -1), its end found 2e-6 down the slope.
    let slipped = v(
        -5.0 + 2.0 * 2e-6 / 5f64.sqrt(),
        0.0,
        3.0 - 2e-6 / 5f64.sqrt(),
    );
    let mut pieces = vec![
        AxialPiece::Line {
            start: v(-5.0, 0.0, 9.0),
            end: v(-5.0, 0.0, 3.0),
        },
        AxialPiece::Line {
            start: v(1.0, 0.0, 0.0),
            end: slipped,
        },
        AxialPiece::Line {
            start: v(-5.0, 0.0, -9.0),
            end: v(-5.0, 0.0, -3.0),
        },
    ];
    weld_piece_ends(&mut pieces, gap);
    let AxialPiece::Line { end: wall, .. } = pieces[0] else {
        panic!("{pieces:?}")
    };
    let AxialPiece::Line {
        start: far,
        end: slope,
        ..
    } = pieces[1]
    else {
        panic!("{pieces:?}")
    };
    assert_eq!(wall, slope, "{pieces:?}");
    assert!(wall.distance(v(-5.0, 0.0, 3.0)) < 1e-12, "{pieces:?}");
    assert_eq!(far, v(1.0, 0.0, 0.0));
    assert_eq!(
        pieces[2],
        AxialPiece::Line {
            start: v(-5.0, 0.0, -9.0),
            end: v(-5.0, 0.0, -3.0)
        }
    );
    // An arc's end stands; the line end near it moves onto it.
    let rim = v(4.0, 0.0, 0.0);
    let mut pieces = vec![
        AxialPiece::Line {
            start: v(4.0 + 1e-6, 0.0, 0.0),
            end: v(4.0, 0.0, 5.0),
        },
        AxialPiece::Arc {
            centre: v(0.0, 0.0, 0.0),
            start: rim,
            end: v(0.0, 0.0, 4.0),
        },
    ];
    let arc = pieces[1];
    weld_piece_ends(&mut pieces, gap);
    assert_eq!(pieces[1], arc);
    assert_eq!(
        pieces[0],
        AxialPiece::Line {
            start: rim,
            end: v(4.0, 0.0, 5.0)
        }
    );
    // Ends further apart than the gap, or no usable gap: nothing moves.
    let apart = vec![
        AxialPiece::Line {
            start: v(0.0, 0.0, 0.0),
            end: v(1.0, 0.0, 0.0),
        },
        AxialPiece::Line {
            start: v(1.0 + 2.0 * gap, 0.0, 0.0),
            end: v(1.0, 0.0, 5.0),
        },
    ];
    for g in [gap, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut pieces = apart.clone();
        weld_piece_ends(&mut pieces, g);
        assert_eq!(pieces, apart, "gap {g}");
    }
}

/// Closed-form transverse and general plane sections (`plane_section` / `has_plane_section`):
/// cylinders, cones and tori cut square to their axis, spheres at any offset, tilted planes,
/// disjoint parallel planes (empty), and coplanar/tilted-curved rejections (`None`).
#[test]
fn plane_section_cuts_transverse_revolved_and_tilted_planes() {
    use solidcore::geom::axial_section::{has_plane_section, plane_section};

    let extent = [
        v(-10.0, -10.0, 0.0),
        v(10.0, -10.0, 0.0),
        v(-10.0, 10.0, 0.0),
        v(10.0, 10.0, 0.0),
        v(-10.0, -10.0, 20.0),
        v(10.0, -10.0, 20.0),
        v(-10.0, 10.0, 20.0),
        v(10.0, 10.0, 20.0),
    ];
    let z10 = v(0.0, 0.0, 10.0);
    let nz = v(0.0, 0.0, 1.0);

    // Quarter-circle vertical fillet cylinder centred at (5, 5, 0), radius 5, cut at z = 10.
    let fillet = Revolved::Cylinder {
        origin: v(5.0, 5.0, 0.0),
        axis: nz,
        radius: 5.0,
    };
    assert!(has_plane_section(&fillet, z10, nz, &extent, TOL));
    let cuts = [v(0.0, 5.0, 10.0), v(5.0, 0.0, 10.0)];
    let got = plane_section(
        &fillet,
        z10,
        nz,
        &extent,
        TOL,
        &cuts,
        |p| -> Result<bool, ()> { Ok(p.x < 5.0 && p.y < 5.0) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Arc { centre, start, end } => {
            assert!(centre.distance(v(5.0, 5.0, 10.0)) < 1e-12, "{centre:?}");
            assert!(start.distance(v(0.0, 5.0, 10.0)) < 1e-12, "{start:?}");
            assert!(end.distance(v(5.0, 0.0, 10.0)) < 1e-12, "{end:?}");
        }
        other => panic!("expected quarter-circle arc, got {other:?}"),
    }

    // Full vertical cylinder with a single seam cut gives a whole circle.
    let seam = [v(10.0, 5.0, 10.0)];
    let got = plane_section(
        &fillet,
        z10,
        nz,
        &extent,
        TOL,
        &seam,
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { centre, radius } => {
            assert!(centre.distance(v(5.0, 5.0, 10.0)) < 1e-12, "{centre:?}");
            assert!((radius - 5.0).abs() < 1e-12, "{radius}");
        }
        other => panic!("expected whole circle, got {other:?}"),
    }

    // Vertical cone with 45 deg half-angle, apex at origin, cut at z = 10 -> circle r = 10;
    // cut below apex at z = -2 -> empty.
    let cone = Revolved::Cone {
        apex: v(0.0, 0.0, 0.0),
        axis: nz,
        half_angle: std::f64::consts::FRAC_PI_4,
    };
    let got = plane_section(&cone, z10, nz, &extent, TOL, &[], |_| -> Result<bool, ()> {
        Ok(true)
    })
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { centre, radius } => {
            assert!(centre.distance(z10) < 1e-12, "{centre:?}");
            assert!((radius - 10.0).abs() < 1e-12, "{radius}");
        }
        other => panic!("expected cone circle, got {other:?}"),
    }
    let missed = plane_section(
        &cone,
        v(0.0, 0.0, -2.0),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert!(missed.is_empty(), "{missed:?}");

    // Off-center sphere r = 10 cut at z = 4 -> circle r = sqrt(84).
    let sphere = Revolved::Sphere {
        centre: v(0.0, 0.0, 0.0),
        radius: 10.0,
    };
    let got = plane_section(
        &sphere,
        v(0.0, 0.0, 4.0),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { centre, radius } => {
            assert!(centre.distance(v(0.0, 0.0, 4.0)) < 1e-12, "{centre:?}");
            assert!((radius - 84.0f64.sqrt()).abs() < 1e-12, "{radius}");
        }
        other => panic!("expected sphere circle, got {other:?}"),
    }

    // Horizontal torus R = 10, r = 3 cut at z = 0 -> concentric circles r = 13 and r = 7.
    let torus = Revolved::Torus {
        centre: v(0.0, 0.0, 0.0),
        axis: nz,
        major: 10.0,
        minor: 3.0,
    };
    let got = plane_section(
        &torus,
        v(0.0, 0.0, 0.0),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    let mut radii: Vec<f64> = got
        .iter()
        .map(|p| match *p {
            AxialPiece::Circle { radius, .. } => radius,
            other => panic!("expected torus circle, got {other:?}"),
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    assert_eq!(radii.len(), 2, "{radii:?}");
    assert!(
        (radii[0] - 7.0).abs() < 1e-12 && (radii[1] - 13.0).abs() < 1e-12,
        "{radii:?}"
    );

    // Tilted 45 deg plane x + z = 15 cut by z = 10 -> line x = 5.
    let chamfer = Revolved::Plane {
        point: v(15.0, 0.0, 0.0),
        normal: v(1.0, 0.0, 1.0),
    };
    let cuts = [v(5.0, -4.0, 10.0), v(5.0, 4.0, 10.0)];
    let got = plane_section(
        &chamfer,
        z10,
        nz,
        &extent,
        TOL,
        &cuts,
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Line { start, end } => {
            assert!((start.x - 5.0).abs() < 1e-12 && (end.x - 5.0).abs() < 1e-12);
            assert!((start.distance(end) - 8.0).abs() < 1e-12);
        }
        other => panic!("expected chamfer line, got {other:?}"),
    }

    // Disjoint parallel plane gives empty Some([]); coplanar plane and tilted cylinder give None.
    let top = Revolved::Plane {
        point: v(0.0, 0.0, 20.0),
        normal: nz,
    };
    assert_eq!(
        plane_section(&top, z10, nz, &extent, TOL, &[], |_| -> Result<bool, ()> {
            Ok(true)
        })
        .unwrap(),
        Some(Vec::new())
    );
    let coplanar = Revolved::Plane {
        point: z10,
        normal: nz,
    };
    assert!(!has_plane_section(&coplanar, z10, nz, &extent, TOL));
    let tilted = Revolved::Cylinder {
        origin: v(0.0, 0.0, 0.0),
        axis: v(1.0, 0.0, 1.0),
        radius: 5.0,
    };
    assert!(!has_plane_section(&tilted, z10, nz, &extent, TOL));

    // Tangent / near-tangent transverse cuts keep their nonzero circle sections:
    // 1. Torus (R = 10, r = 3) cut tangent at z = 3 -> single circle of radius 10.
    let got = plane_section(
        &torus,
        v(0.0, 0.0, 3.0),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { centre, radius } => {
            assert!(centre.distance(v(0.0, 0.0, 3.0)) < 1e-12, "{centre:?}");
            assert!((radius - 10.0).abs() < 1e-12, "{radius}");
        }
        other => panic!("expected single tangent torus circle, got {other:?}"),
    }
    // 2. Sphere (r = 10) cut at d = 9.999995 (within TOL of pole, but r_sec ≈ 0.01 > TOL).
    let got = plane_section(
        &sphere,
        v(0.0, 0.0, 9.999_995),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { radius, .. } => {
            let want = (100.0 - 9.999_995_f64 * 9.999_995_f64).sqrt();
            assert!((radius - want).abs() < 1e-12, "{radius} vs {want}");
        }
        other => panic!("expected near-tangent sphere circle, got {other:?}"),
    }
    // 3. Wide cone (half_angle = 1.4 rad) cut 5e-6 above apex (t < TOL, but radius ≈ 2.9e-5 > TOL).
    let wide_cone = Revolved::Cone {
        apex: v(0.0, 0.0, 0.0),
        axis: nz,
        half_angle: 1.4,
    };
    let got = plane_section(
        &wide_cone,
        v(0.0, 0.0, 5.0e-6),
        nz,
        &extent,
        TOL,
        &[],
        |_| -> Result<bool, ()> { Ok(true) },
    )
    .unwrap()
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    match got[0] {
        AxialPiece::Circle { radius, .. } => {
            let (s, c) = det::sin_cos(1.4);
            let want = 5.0e-6 * (s / c);
            assert!((radius - want).abs() < 1e-12, "{radius} vs {want}");
        }
        other => panic!("expected wide-cone circle near apex, got {other:?}"),
    }
    // 4. Near-parallel plane separated by > TOL at a distant reference point, but crossing the
    //    cutting plane inside `extent` -> must return None (not disjoint empty).
    let near_parallel = Revolved::Plane {
        point: v(1.0e6, 0.0, 10.0 + 1.0e6 * 1.0e-7),
        normal: v(-1.0e-7, 0.0, 1.0),
    };
    assert!(!has_plane_section(&near_parallel, z10, nz, &extent, TOL));
}
