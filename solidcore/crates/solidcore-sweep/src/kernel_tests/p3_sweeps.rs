//! The tests of `primitive::primitive_creation::p3::sweeps` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point3;
use crate::math::Vec3;
use crate::primitive::api_curves;
use crate::sweep::api_brep::create_rotational_sweep;

fn segment(a: [f64; 3], b: [f64; 3]) -> Curve {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Curve::from(
        api_curves::create_line_segment(Point3::new(ax, ay, az), Point3::new(bx, by, bz))
            .expect("segment"),
    )
}

/// #21671 (goldens `primitive.primitive_creation_p3`
/// `capped_rot_square_axis_tilted_through_face_{90,270}`): a capped partial revolve
/// whose axis crosses the profile's plane inside the profile is refused with
/// `AxisInsideFace`. The square [2,4] x [0,2] at z 0 about the axis (1, 0, 1)
/// through its centre (3, 1, 0): the rotation fixes the centre, so both caps contain
/// it; after 90 degrees the end cap's normal is (1/2, -1/sqrt 2, 1/2), at 60 degrees
/// to the start cap's, and the caps cross along a segment of length sqrt 6 through
/// the centre that is no edge. Before, the 90 degree turn returned that body. The
/// axis (0, 0, 1) through the centre turns the square in its own plane: the caps
/// overlap, refused the same way.
/// Controls that still build, by Pappus (an axis in the profile's plane, a quarter
/// turn: volume = area 4 * centroid distance * pi / 2): the y axis outside the square
/// (centroid 3 from it, 6 pi), and the y axis along the edge x 0 of [0,2]^2
/// (centroid 1 from it, 2 pi).
#[test]
fn issue_21671_an_axis_through_the_capped_profile_is_refused() {
    use crate::error::primitive::PrimitiveFailure;
    use crate::mass::integrator::properties::brep_volume_default;

    let square = |x0: f64| {
        [
            segment([x0, 0.0, 0.0], [x0 + 2.0, 0.0, 0.0]),
            segment([x0 + 2.0, 0.0, 0.0], [x0 + 2.0, 2.0, 0.0]),
            segment([x0 + 2.0, 2.0, 0.0], [x0, 2.0, 0.0]),
            segment([x0, 2.0, 0.0], [x0, 0.0, 0.0]),
        ]
    };
    let off = square(2.0);
    let curves: Vec<Option<&Curve>> = off.iter().map(Some).collect();
    let centre = Point3::new(3.0, 1.0, 0.0);
    let mut k = Kernel::default();
    for (axis, angle) in [
        (Vec3::new(1.0, 0.0, 1.0), 90.0),
        (Vec3::new(1.0, 0.0, 1.0), 270.0),
        (Vec3::new(-1.0, 0.0, 1.0), 45.0),
        (Vec3::new(0.0, 0.0, 1.0), 90.0),
    ] {
        let got = create_rotational_sweep(&mut k, &curves, centre, axis, angle, true);
        assert_eq!(
            got.as_ref()
                .err()
                .and_then(|e| e.primitive_failure())
                .copied(),
            Some(PrimitiveFailure::AxisInsideFace),
            "axis {axis:?} through the centre, {angle} degrees: {:?}",
            got.map(|_| ())
        );
    }

    // #22035 review: a profile of two loops in one plane gives two cap faces; the axis
    // through the second square's centre (7, 1, 0) is refused as well
    let two: Vec<Curve> = square(2.0).into_iter().chain(square(6.0)).collect();
    let two: Vec<Option<&Curve>> = two.iter().map(Some).collect();
    let got = create_rotational_sweep(
        &mut k,
        &two,
        Point3::new(7.0, 1.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
        90.0,
        true,
    );
    assert_eq!(
        got.as_ref()
            .err()
            .and_then(|e| e.primitive_failure())
            .copied(),
        Some(PrimitiveFailure::AxisInsideFace),
        "the axis through the second square: {:?}",
        got.map(|_| ())
    );

    let pi = std::f64::consts::PI;
    let on_edge = square(0.0);
    let on_edge: Vec<Option<&Curve>> = on_edge.iter().map(Some).collect();
    let (o, y) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    for (curves, want, what) in [
        (&curves, 6.0 * pi, "outside"),
        (&on_edge, 2.0 * pi, "on edge"),
    ] {
        let mut body = create_rotational_sweep(&mut k, curves, o, y, 90.0, true)
            .unwrap_or_else(|e| panic!("y axis {what}: {e}"));
        assert!(
            crate::topology::brep::p2::is_manifold_solid(&body).unwrap(),
            "{what}"
        );
        // signed: an inward-facing solid fails too
        let volume = brep_volume_default(&k, &mut body, 1e-8).unwrap();
        assert!(
            (volume - want).abs() < 1e-6 * want,
            "y axis {what}: volume {volume}, want {want}"
        );
    }
}

/// #22036 (goldens `primitive.primitive_creation_p3`
/// `capped_rot_square_axis_z_outside_{90,270}`): a capped partial revolve whose axis is
/// square to the profile's plane and meets it outside the profile turns the profile in
/// its own plane, and is refused with `AxisNormalToProfile`. The square [2,4] x [0,2]
/// at z 0 about the z axis: every point keeps z 0, so both caps lie in z 0 and the body
/// between them has no volume. Before, the 90 degree turn returned that body. The same
/// is refused about the reversed axis through a base off the plane, (0, 0, 5), and about
/// an axis tilted 1e-12 rad from the normal, which lifts no point by more than
/// (1 + sqrt 2) * 1e-12 * (sqrt 10 + sqrt 2), about 1.1e-11, far within the tolerance.
/// Control that still builds: the axis (sin e, 0, cos e) through the origin, tilted
/// e = 0.4 degrees (inside the kernel's 0.5 degree parallel tolerance, so the check is
/// not an angle test). A rigid turn by theta about the unit axis a through P sweeps
/// the planar region F of unit normal n through the volume theta * area(F) *
/// (c - P) . (n x a), c its centroid (the flux of the velocity a x (p - P) through F,
/// the same at every instant as the turn moves F and n together; Pappus' theorem when a
/// lies in the plane). Here n x a = (0, sin e, 0) and c - P = (3, 1, 0), and the flux
/// y sin e is nowhere negative on F, so the swept body is the turned region once over:
/// a quarter turn gives pi / 2 * 4 * sin e = 2 pi sin e, about 0.0439.
#[test]
fn issue_22036_an_axis_square_to_the_capped_profile_outside_it_is_refused() {
    use crate::error::primitive::PrimitiveFailure;
    use crate::mass::integrator::properties::brep_volume_default;

    let square = [
        segment([2.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
        segment([4.0, 0.0, 0.0], [4.0, 2.0, 0.0]),
        segment([4.0, 2.0, 0.0], [2.0, 2.0, 0.0]),
        segment([2.0, 2.0, 0.0], [2.0, 0.0, 0.0]),
    ];
    let curves: Vec<Option<&Curve>> = square.iter().map(Some).collect();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut k = Kernel::default();
    for (base, axis, angle) in [
        (origin, Vec3::new(0.0, 0.0, 1.0), 90.0),
        (origin, Vec3::new(0.0, 0.0, 1.0), 270.0),
        (Point3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0), 90.0),
        (origin, Vec3::new(1e-12, 0.0, 1.0), 90.0),
    ] {
        let got = create_rotational_sweep(&mut k, &curves, base, axis, angle, true);
        assert_eq!(
            got.as_ref()
                .err()
                .and_then(|e| e.primitive_failure())
                .copied(),
            Some(PrimitiveFailure::AxisNormalToProfile),
            "axis {axis:?} through {base:?}, {angle} degrees: {:?}",
            got.map(|_| ())
        );
    }

    let e = 0.4_f64.to_radians();
    let tilted = Vec3::new(det::sin(e), 0.0, det::cos(e));
    let mut body = create_rotational_sweep(&mut k, &curves, origin, tilted, 90.0, true)
        .unwrap_or_else(|e| panic!("axis tilted 0.4 degrees: {e}"));
    assert!(crate::topology::brep::p2::is_manifold_solid(&body).unwrap());
    // signed: an inward-facing solid fails too
    let want = 2.0 * std::f64::consts::PI * det::sin(e);
    let volume = brep_volume_default(&k, &mut body, 1e-8).unwrap();
    assert!(
        (volume - want).abs() < 1e-6 * want,
        "axis tilted 0.4 degrees: volume {volume}, want {want}"
    );
}

/// #30535: a full revolution (`360°`) bypasses the partial-turn cap checks, so a closed
/// profile lying in a plane square to the axis must still be refused with
/// `AxisNormalToProfile` rather than building a broken flat self-overlapping sheet.
/// Controls that still build: a torus (circle in XZ about Z), a circle in `z = 0` about an
/// axis tilted 0.4 degrees in YZ (volume `2 pi^2 R r^2 sin e`), and an open radial line in
/// `z = 0` revolved a full turn into a flat annular face.
#[test]
fn issue_30535_full_turn_revolve_of_closed_profile_normal_to_axis_is_refused() {
    use crate::curve::ellipse::Ellipse;
    use crate::error::primitive::PrimitiveFailure;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent1d::Extent1d;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::nurbs::b_spline_curve::p1::BSplineCurve;
    use crate::nurbs::crv_fit::p1::ParamMethod;

    let mut k = Kernel::default();
    let origin = Point3::new(0.0, 0.0, 0.0);

    // Whole circle in z = 0, radius 1 centred at (5, 0, 0).
    let xy_frame = Axis2Placement::new(
        Point3::new(5.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let circle_xy =
        Curve::from(Ellipse::create_canonical_circle(&k, &xy_frame, 1.0, None, None).unwrap());
    for (base, axis, cap) in [
        (origin, Vec3::new(0.0, 0.0, 1.0), true),
        (origin, Vec3::new(0.0, 0.0, 1.0), false),
        (Point3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0), true),
        (origin, Vec3::new(1e-12, 0.0, 1.0), true),
        (Point3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), true),
    ] {
        let got = create_rotational_sweep(&mut k, &[Some(&circle_xy)], base, axis, 360.0, cap);
        assert_eq!(
            got.as_ref()
                .err()
                .and_then(|e| e.primitive_failure())
                .copied(),
            Some(PrimitiveFailure::AxisNormalToProfile),
            "circle in z=0, axis {axis:?} through {base:?}, cap={cap}: {:?}",
            got.map(|_| ())
        );
    }

    // Closed square in z = 0.
    let square = [
        segment([4.0, -1.0, 0.0], [6.0, -1.0, 0.0]),
        segment([6.0, -1.0, 0.0], [6.0, 1.0, 0.0]),
        segment([6.0, 1.0, 0.0], [4.0, 1.0, 0.0]),
        segment([4.0, 1.0, 0.0], [4.0, -1.0, 0.0]),
    ];
    let square_refs: Vec<Option<&Curve>> = square.iter().map(Some).collect();
    let got_sq = create_rotational_sweep(
        &mut k,
        &square_refs,
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        360.0,
        true,
    );
    assert_eq!(
        got_sq
            .as_ref()
            .err()
            .and_then(|e| e.primitive_failure())
            .copied(),
        Some(PrimitiveFailure::AxisNormalToProfile)
    );

    // Closed two-semicircle loop in z = 0.
    let semi_a_dom = Extent1d::from_min_max(0.0, 180.0);
    let semi_b_dom = Extent1d::from_min_max(180.0, 360.0);
    let semi_a = Curve::from(
        Ellipse::create_canonical_circle(&k, &xy_frame, 1.0, Some(&semi_a_dom), None).unwrap(),
    );
    let semi_b = Curve::from(
        Ellipse::create_canonical_circle(&k, &xy_frame, 1.0, Some(&semi_b_dom), None).unwrap(),
    );
    let got_semi = create_rotational_sweep(
        &mut k,
        &[Some(&semi_a), Some(&semi_b)],
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        360.0,
        true,
    );
    assert_eq!(
        got_semi
            .as_ref()
            .err()
            .and_then(|e| e.primitive_failure())
            .copied(),
        Some(PrimitiveFailure::AxisNormalToProfile)
    );

    // Closed cubic B-spline far off the origin (z = 1000).
    let bsp = Curve::from(
        BSplineCurve::interpolate_points(
            &[
                Point3::new(6.0, 0.0, 1000.0),
                Point3::new(5.0, 1.0, 1000.0),
                Point3::new(4.0, 0.0, 1000.0),
                Point3::new(5.0, -1.0, 1000.0),
                Point3::new(6.0, 0.0, 1000.0),
            ],
            None,
            3,
            None,
            None,
            true,
            ParamMethod::ChordLength,
        )
        .unwrap(),
    );
    let got_bsp = create_rotational_sweep(
        &mut k,
        &[Some(&bsp)],
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        360.0,
        true,
    );
    assert_eq!(
        got_bsp
            .as_ref()
            .err()
            .and_then(|e| e.primitive_failure())
            .copied(),
        Some(PrimitiveFailure::AxisNormalToProfile)
    );

    // Positive control 1: torus (circle in XZ plane revolved 360° about Z).
    let xz_frame = Axis2Placement::new(
        Point3::new(5.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let circle_xz =
        Curve::from(Ellipse::create_canonical_circle(&k, &xz_frame, 1.0, None, None).unwrap());
    let mut torus = create_rotational_sweep(
        &mut k,
        &[Some(&circle_xz)],
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        360.0,
        true,
    )
    .expect("torus circle in XZ about Z");
    assert!(crate::topology::brep::p2::is_manifold_solid(&torus).unwrap());
    let want_torus = 2.0 * std::f64::consts::PI * std::f64::consts::PI * 5.0;
    let torus_vol = brep_volume_default(&k, &mut torus, 1e-8).unwrap();
    assert!(
        (torus_vol - want_torus).abs() < 1e-6 * want_torus,
        "torus volume {torus_vol}, want {want_torus}"
    );

    // Positive control 2: circle in z = 0 revolved 360° about an axis tilted 0.4° in YZ
    // (flux x sin e > 0 everywhere on the disc; volume = 2 pi^2 R r^2 sin e).
    let e = 0.4_f64.to_radians();
    let tilted = Vec3::new(0.0, det::sin(e), det::cos(e));
    let mut tilted_body =
        create_rotational_sweep(&mut k, &[Some(&circle_xy)], origin, tilted, 360.0, true)
            .expect("circle in z=0 about axis tilted 0.4 degrees in YZ");
    assert!(crate::topology::brep::p2::is_manifold_solid(&tilted_body).unwrap());
    let want_tilted = want_torus * det::sin(e);
    let tilted_vol = brep_volume_default(&k, &mut tilted_body, 1e-8).unwrap();
    assert!(
        (tilted_vol - want_tilted).abs() < 1e-5 * want_tilted,
        "tilted torus volume {tilted_vol}, want {want_tilted}"
    );

    // Positive control 3: open radial segment in z = 0 revolved 360° about Z builds a valid
    // flat annular sheet (must not be refused).
    let radial = segment([2.0, 0.0, 0.0], [5.0, 0.0, 0.0]);
    let washer = create_rotational_sweep(
        &mut k,
        &[Some(&radial)],
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        360.0,
        false,
    )
    .expect("open radial segment in z=0 revolves to flat washer");
    assert_eq!(washer.faces().len(), 1);
}

/// WR-776: a line skew to the axis sweeps a hyperboloid of one sheet. Every point of
/// the result is as far from the axis as the profile's point at the same axial
/// coordinate, both measured here from the profile's and the axis's own numbers.
/// Upstream's one-curve special case made the cone through the end circles, 3.85 mm
/// off its hyperboloid half way along this line; the analytic rule leaves the line
/// its surface of revolution.
#[test]
fn a_line_skew_to_the_axis_revolves_onto_its_hyperboloid() {
    let (p0, p1) = ([600.0, 0.0, 0.0], [700.0, 0.0, 200.0]);
    let o = [500.0, -50.0, 0.0];
    let n = (40.0_f64 * 40.0 + 80.0 * 80.0 + 300.0 * 300.0).sqrt();
    let a = [40.0 / n, 80.0 / n, 300.0 / n];
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    // the axial coordinate of p and its distance from the axis
    let polar = |p: [f64; 3]| {
        let q = [p[0] - o[0], p[1] - o[1], p[2] - o[2]];
        let h = dot(q, a);
        (h, (dot(q, q) - h * h).max(0.0).sqrt())
    };
    let ((h0, _), (h1, _)) = (polar(p0), polar(p1));
    let profile = segment(p0, p1);
    let mut k = Kernel::default();
    let sheet = create_rotational_sweep(
        &mut k,
        &[Some(&profile)],
        Point3::new(o[0], o[1], o[2]),
        Vec3::new(a[0], a[1], a[2]),
        360.0,
        false,
    )
    .unwrap();
    let faces = crate::topology::brep::p1::faces(&sheet, None).unwrap();
    assert!(!faces.is_empty());
    let mut worst = 0.0_f64;
    for f in faces {
        let surface = crate::topology::face::p2::surface(&sheet, f)
            .unwrap()
            .expect("a surface");
        let d = surface.natural_uv_domain_with_nurb(&k).unwrap();
        for i in 0..=24 {
            for j in 0..=24 {
                let uv = crate::geom::vector2d::Point2::new(
                    d.u_min() + (d.u_max() - d.u_min()) * f64::from(i) / 24.0,
                    d.v_min() + (d.v_max() - d.v_min()) * f64::from(j) / 24.0,
                );
                let x = surface.evaluate_point(&k, uv).unwrap();
                let (h, r) = polar([x.x, x.y, x.z]);
                let t = (h - h0) / (h1 - h0);
                assert!((-1e-9..=1.0 + 1e-9).contains(&t), "past the profile: {x:?}");
                let on = [0, 1, 2].map(|c| p0[c] + t * (p1[c] - p0[c]));
                worst = worst.max((r - polar(on).1).abs());
            }
        }
    }
    assert!(worst <= 1e-6, "{worst} mm off the hyperboloid");
}

/// A full turn of a half annulus about its diameter is a hollow ball; upstream
/// makes the inner ball a second solid.
#[test]
fn issue_478_full_turn_nested_shell_is_a_cavity() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};

    let (o, x) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    let arc = |r: f64| Curve::from(api_curves::create_arc(o, r, 0.0, 180.0).unwrap());
    let profile = [
        segment([18.5, 0.0, 0.0], [40.0, 0.0, 0.0]),
        arc(40.0),
        segment([-40.0, 0.0, 0.0], [-18.5, 0.0, 0.0]),
        arc(18.5),
    ];
    let curves: Vec<Option<&Curve>> = profile.iter().map(Some).collect();

    let mut k = Kernel::default();
    let mut ball = create_rotational_sweep(&mut k, &curves, o, x, 360.0, true).unwrap();
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let volume = brep_volume(&k, &mut ball, 1e-6, &attributes).unwrap();
    // 4/3 pi (40^3 - 18.5^3)
    let want = 4.0 / 3.0 * std::f64::consts::PI * (det::powi(40.0_f64, 3) - det::powi(18.5_f64, 3));
    assert!(
        (volume - want).abs() < 1e-3 * want,
        "volume {volume}, want {want}"
    );
    assert!(crate::topology::brep::p2::is_manifold_solid(&ball).unwrap());

    // WR-443: a difference with the hollow ball as the tool keeps what lies in the
    // hollow. A block wholly inside it keeps its 512; one crossing the inner sphere
    // loses only its part outside r 18.5 (the reference's sphere-difference control).
    for (corner, size, want) in [
        ([-4.0, -4.0, -4.0], 8.0, 512.0),
        ([8.0, -4.0, -4.0], 12.0, 653.342_908_027_093_8),
    ] {
        let [x0, y0, z0] = corner;
        let block = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(x0, y0, z0),
            size,
            8.0,
            8.0,
        )
        .unwrap();
        let mut cut = crate::boolean::api_brep::boolean_difference(
            &mut k,
            block,
            ball.clone_standing_for_self().unwrap(),
        )
        .unwrap();
        let got = brep_volume(&k, &mut cut, 1e-8, &attributes).unwrap();
        assert!(
            (got - want).abs() < 1e-6 * want,
            "block at {corner:?} minus the hollow ball: volume {got}, want {want}"
        );
    }
}

/// A dome turned a whole turn about z: a cubic Bezier from the pole on the axis down
/// to the rim at r 10, a line across the base and one up the axis. With the spline's
/// pole a hair past the axis (3.4e-11 mm on the far side, as a sketch solver leaves
/// it; SolidCraft puts the lines' ends on the axis, not a spline's, #17204), well
/// within the B-rep's tolerance, the body is the one built with the pole on the axis:
/// the surface of revolution's frame faces the profile.
/// Before, the frame faced the pole's side, half a turn from the profile, and the
/// check found the face's edges 10.7 mm off its surface.
#[test]
fn issue_17204_dome_pole_a_hair_past_the_axis() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};

    let dome = |x: f64| {
        let pts = [
            [x, 0.0, 5.0],
            [5.0, 0.0, 5.0],
            [10.0, 0.0, 3.0],
            [10.0, 0.0, 0.0],
        ];
        let pw = pts
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let nurb = NurbCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let profile = [
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false)),
            segment([10.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            segment([0.0, 0.0, 0.0], [0.0, 0.0, 5.0]),
        ];
        let curves: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
        let (o, z) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        // with the fixes SolidCraft runs
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = create_rotational_sweep(&mut k, &curves, o, z, 360.0, true).unwrap();
        let check = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut b,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap();
        assert_eq!(
            check.failure_count(),
            0,
            "pole at x {x}: {:?}",
            check.lines()
        );
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        brep_volume(&k, &mut b, 1e-8, &attributes).unwrap()
    };
    let on = dome(0.0);
    let past = dome(-3.4e-11);
    assert!(on > 0.0, "volume {on}");
    assert!(
        (past - on).abs() <= 1e-6 * on,
        "volume {past}, on the axis {on}"
    );
}

/// A square with a square hole (20 x 20 at r 10 to 30, the hole 8 x 8 centred in it)
/// turned a whole turn about z is a ring with a ring-shaped void: with the opt-ins
/// (WR-529, the fork's tangency-labs/smlib@38b4212) the void is not counted as
/// material, and the volume is Pappus's, area 336 about the centroid at r 20.
#[test]
fn holed_profile_full_turn_leaves_the_hole_a_void() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};

    let square = |x0: f64, z0: f64, side: f64| {
        let (x1, z1) = (x0 + side, z0 + side);
        [
            segment([x0, 0.0, z0], [x1, 0.0, z0]),
            segment([x1, 0.0, z0], [x1, 0.0, z1]),
            segment([x1, 0.0, z1], [x0, 0.0, z1]),
            segment([x0, 0.0, z1], [x0, 0.0, z0]),
        ]
    };
    let mut profile = square(10.0, 0.0, 20.0).to_vec();
    profile.extend(square(16.0, 6.0, 8.0));
    let curves: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let (o, z) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));

    let mut k = Kernel::default();
    let mut ring = create_rotational_sweep(&mut k, &curves, o, z, 360.0, true).unwrap();
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let volume = brep_volume(&k, &mut ring, 1e-6, &attributes).unwrap();
    let want = (400.0 - 64.0) * 2.0 * std::f64::consts::PI * 20.0;
    assert!(
        (volume - want).abs() < 1e-3 * want,
        "volume {volume}, want {want}"
    );
    let check = crate::topology::brep::validation::check_brep(
        &mut k,
        &mut ring,
        crate::topology::brep::validation::CheckLevel::Level2,
    )
    .unwrap();
    assert_eq!(check.failure_count(), 0, "{:?}", check.lines());
}

/// An open chain of two lines (out from r 6 to 8, then up 2) revolved half a turn into
/// a sheet joins at its meeting vertex (WR-409): two faces, the flat ring sector and
/// the cylinder, of area (8^2 - 6^2) pi / 2 + 8 pi 2. Upstream left the two wires
/// apart and the sweep failed.
#[test]
fn issue_1113_open_chain_revolves_into_a_joined_sheet() {
    use crate::mass::integrator::properties::{face_area, face_properties};
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::face::p2::PPF_AREA;

    let chain = [
        segment([6.0, 0.0, 0.0], [8.0, 0.0, 0.0]),
        segment([8.0, 0.0, 0.0], [8.0, 0.0, 2.0]),
    ];
    let curves: Vec<Option<&Curve>> = chain.iter().map(Some).collect();
    let (o, z) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));

    let mut k = Kernel::default();
    let mut sheet = create_rotational_sweep(&mut k, &curves, o, z, 180.0, false).unwrap();
    let faces = crate::topology::brep::p1::faces(&sheet, None)
        .unwrap()
        .len();
    assert_eq!(faces, 2);
    // Joined at (8, 0, 0): the profile's three vertices and their copies at 180
    // degrees (unjoined, the coincident ends are two vertices and the sweep fails).
    let vertices = crate::topology::brep::p1::vertices(&sheet, None)
        .unwrap()
        .len();
    assert_eq!(vertices, 6);
    let edges = crate::topology::brep::p1::edges(&sheet, None)
        .unwrap()
        .len();
    assert_eq!(edges, 7);
    // The area is 14 pi (the half annulus) plus 16 pi (the half cylinder), per face
    // through `face_properties` at accuracy 1e-9: `brep_area` / `face_area` clamp the
    // accuracy to [1e-4, 1e-1] (`SmApiFaceComputeArea`), which allows 7.7e-5 here.
    // The bound 1e-8 relative is ten times the integration accuracy.
    let pi = std::f64::consts::PI;
    let mut areas = Vec::new();
    for f in crate::topology::brep::p1::faces(&sheet, None).unwrap() {
        let est = face_area(&k, &mut sheet, f, 1e-4).unwrap();
        let a = face_properties(
            &k,
            &mut sheet,
            f,
            OrientType::Same,
            1e-9,
            Point3::new(0.0, 0.0, 0.0),
            est,
            0.0,
            PPF_AREA,
        )
        .unwrap()
        .area
        .abs();
        areas.push(a);
    }
    cad_geom::sort::f64_total(&mut areas);
    for (got, want) in areas.iter().zip([14.0 * pi, 16.0 * pi]) {
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "face area {got}, want {want}"
        );
    }
}

/// Goldens `sweep.api_brep` `issue1463_drilled_hole_{pz,mz}_120` (WR-409): a drilled
/// hole's open profile, the wall r 2 from z 5 down to 1 and the cone from there to the
/// axis at the origin, turned 120 degrees about +z and about -z, is a sheet of two
/// cone faces (the wall's of half-angle 0) meeting at the profile's middle vertex:
/// 5 vertices (the apex is one), 6 edges, valid at Level 2.
/// By Pappus the wall is 2 pi / 3 * 2 * 4 = 16 pi / 3 and the cone, slant sqrt 5
/// about radius 1, is 2 pi sqrt 5 / 3. Upstream left the two wires apart and both
/// sweeps failed (1001).
#[test]
fn issue_1463_drilled_hole_profile_revolves_part_way_into_a_joined_sheet() {
    use crate::mass::integrator::properties::{face_area, face_properties};
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::validation::{check_brep, CheckLevel};
    use crate::topology::face::p2::PPF_AREA;

    let chain = [
        segment([2.0, 0.0, 5.0], [2.0, 0.0, 1.0]),
        segment([2.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
    ];
    let curves: Vec<Option<&Curve>> = chain.iter().map(Some).collect();
    let pi = std::f64::consts::PI;
    let want = [2.0 * pi * 5.0_f64.sqrt() / 3.0, 16.0 * pi / 3.0];
    for z in [1.0, -1.0] {
        let mut k = Kernel::default();
        let (o, axis) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, z));
        let mut sheet = create_rotational_sweep(&mut k, &curves, o, axis, 120.0, false)
            .unwrap_or_else(|e| panic!("axis z {z}: {e}"));
        let faces = crate::topology::brep::p1::faces(&sheet, None).unwrap();
        assert_eq!(faces.len(), 2, "axis z {z}");
        let edges = crate::topology::brep::p1::edges(&sheet, None).unwrap();
        assert_eq!(edges.len(), 6, "axis z {z}");
        let vertices = crate::topology::brep::p1::vertices(&sheet, None).unwrap();
        assert_eq!(vertices.len(), 5, "axis z {z}");
        // The profile's top end (2, 0, 5) turned 120 degrees the axis's way round.
        let top = Point3::new(-1.0, z * 3.0_f64.sqrt(), 5.0);
        let turned = vertices.iter().any(|&v| {
            crate::topology::vertex::point(&sheet, v).is_ok_and(|p| p.distance(top) < 1e-9)
        });
        assert!(turned, "axis z {z}: no vertex at {top:?}");
        let check = check_brep(&mut k, &mut sheet, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "axis z {z}: {:?}", check.lines());
        let mut areas = Vec::new();
        for &f in &faces {
            let surface = crate::topology::face::p2::surface(&sheet, f)
                .unwrap()
                .expect("face surface");
            assert!(
                matches!(surface.kind(), SurfaceKind::Cone(_)),
                "axis z {z}: face {f:?} is not a cone"
            );
            // `face_properties` at accuracy 1e-9, as in the test above.
            let est = face_area(&k, &mut sheet, f, 1e-4).unwrap();
            let a = face_properties(
                &k,
                &mut sheet,
                f,
                OrientType::Same,
                1e-9,
                Point3::new(0.0, 0.0, 0.0),
                est,
                0.0,
                PPF_AREA,
            )
            .unwrap()
            .area
            .abs();
            areas.push(a);
        }
        cad_geom::sort::f64_total(&mut areas);
        for (got, want) in areas.iter().zip(want) {
            assert!(
                (got - want).abs() <= 1e-8 * want,
                "axis z {z}: face area {got}, want {want}"
            );
        }
    }
}

/// #21672: a capped revolve by 0 degrees, or by less than the circle builder's
/// `CONIC_ANGLE_TOL_DEG`, is refused by name. Before, every rail and side face came
/// out a full turn (an arc below 1e-6 degrees is a whole circle) while the end cap was
/// the start cap in place: for the unit square [0,1]^2 at z 0 about the x axis through
/// (0, -5, 0), a ring of volume 11 pi with both caps on its seam (6 faces, 8 edges,
/// 4 vertices), for a request of no volume. A partial sphere of radius 1e6 turned
/// 2e-12 degrees was a whole sphere with two half discs through its axis. Turns of
/// 90 and 360 degrees still build, with their closed-form volumes: the square is 5 to
/// 6 from the axis, so a turn of t radians sweeps t / 2 (6^2 - 5^2) = 5.5 t.
#[test]
fn issue_21672_a_revolve_by_almost_nothing_is_refused() {
    use crate::error::primitive::PrimitiveFailure;
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use crate::nurbs::crv_basic::CONIC_ANGLE_TOL_DEG;
    use crate::primitive::api_primitives::create_partial_sphere;

    let square = [
        segment([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        segment([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        segment([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        segment([0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    let curves: Vec<Option<&Curve>> = square.iter().map(Some).collect();
    let (base, axis) = (Point3::new(0.0, -5.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    let too_small = |angle: f64| PrimitiveFailure::SweepAngleTooSmall {
        angle,
        minimum: CONIC_ANGLE_TOL_DEG,
    };

    let mut k = Kernel::default();
    for angle in [0.0, 1e-7, -1e-7, 2e-12, 0.99e-6] {
        for cap in [true, false] {
            let got = create_rotational_sweep(&mut k, &curves, base, axis, angle, cap);
            let failure = got
                .as_ref()
                .err()
                .and_then(|e| e.primitive_failure())
                .copied();
            assert_eq!(
                failure,
                Some(too_small(angle)),
                "a turn of {angle} degrees (caps {cap}): {:?}",
                got.map(|_| ())
            );
        }
    }
    let got = create_partial_sphere(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        1e6,
        30.0,
        30.000000000002,
    );
    assert!(
        matches!(
            got.as_ref().err().and_then(|e| e.primitive_failure()),
            Some(PrimitiveFailure::SweepAngleTooSmall { angle, minimum })
                if *angle < 1e-11 && *minimum == CONIC_ANGLE_TOL_DEG
        ),
        "a partial sphere turned 2e-12 degrees: {:?}",
        got.map(|_| ())
    );

    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    for (angle, cap) in [(90.0, true), (360.0, true)] {
        let mut ring = create_rotational_sweep(&mut k, &curves, base, axis, angle, cap)
            .unwrap_or_else(|e| panic!("a turn of {angle} degrees: {e}"));
        assert!(crate::topology::brep::p2::is_manifold_solid(&ring).unwrap());
        let volume = brep_volume(&k, &mut ring, 1e-8, &attributes).unwrap();
        let want = 5.5 * f64::to_radians(angle);
        assert!(
            (volume - want).abs() < 1e-6 * want,
            "a turn of {angle} degrees: volume {volume}, want {want}"
        );
    }
    // a quarter of the unit ball, pi / 3
    let mut wedge =
        create_partial_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 0.0, 90.0).unwrap();
    let volume = brep_volume(&k, &mut wedge, 1e-8, &attributes).unwrap();
    let want = std::f64::consts::PI / 3.0;
    assert!(
        (volume - want).abs() < 1e-6 * want,
        "volume {volume}, want {want}"
    );
}

/// tangency-labs/solidcore#3689: a triangle with two corners on the x axis, (0, 0, 0)
/// and (50, 0, 0), and its third at (x, 0, 100), turned a whole turn about the x axis.
/// The side from (50, 0, 0) to the third corner sweeps a cone that ends on its apex;
/// for x a little below 50 it leaves the axis almost square (49.9: the radius falls
/// 1000 times faster than the height) and the cone is nearly flat. Before, the cone's
/// radius at its apex came out about -7e-12, past the cone check's 1e-12
/// (`Bad Cone Radius`), and the whole revolve was refused. In the mirrored triangle
/// (corners (50, 0, 0), (100, 0, 0), (100 - x, 0, 100)) the nearly flat cone has its
/// apex at its low end and built before. Every triangle also has a steep cone with its
/// apex at the other end, and x 40 makes both cones ordinary. Each triangle is taken
/// in both senses, so every side is swept both rising and falling along the axis.
/// Every triangle has area 2500 and its centroid 100 / 3 from the axis, so by Pappus
/// a turn of t radians sweeps t (100 / 3) 2500. A whole turn is two cones meeting at
/// the circle of radius 100: two faces, the circle and each cone's seam (three edges),
/// the two apexes and the third corner (three vertices). A quarter turn, which makes
/// its cones on the partial sweep's path, adds the two caps: four faces; the side on
/// the axis, the two other sides at each cap and the third corner's arc (six edges);
/// the apexes and the third corner at each cap (four vertices).
#[test]
fn issue_3689_a_side_leaving_the_axis_almost_square_sweeps_a_valid_cone() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let (o, x_axis) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    for (angle, topology) in [(360.0, (2, 3, 3)), (90.0, (4, 6, 4))] {
        let want = f64::to_radians(angle) * (100.0 / 3.0) * 2500.0;
        for x in [40.0, 49.0, 49.5, 49.9, 49.99] {
            for (shape, corners, sense) in [
                (
                    "corners 0 and 50",
                    [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0], [x, 0.0, 100.0]],
                ),
                (
                    "corners 50 and 100",
                    [[50.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0 - x, 0.0, 100.0]],
                ),
            ]
            .into_iter()
            .flat_map(|(shape, corners)| {
                [(shape, corners, "forward"), (shape, corners, "backward")]
            }) {
                let name = format!("{shape} {sense}");
                let [a, b, c] = corners;
                let profile = if sense == "forward" {
                    [segment(a, b), segment(b, c), segment(c, a)]
                } else {
                    [segment(a, c), segment(c, b), segment(b, a)]
                };
                let curves: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
                // with the fixes SolidCraft runs
                let mut k = Kernel {
                    fixes: crate::kernel::UpstreamFixes::all(),
                    ..Kernel::default()
                };
                let mut body = create_rotational_sweep(&mut k, &curves, o, x_axis, angle, true)
                    .unwrap_or_else(|e| panic!("{name}, x {x}, {angle} degrees: {e}"));
                let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                assert_eq!(
                    check.failure_count(),
                    0,
                    "{name}, x {x}, {angle} degrees: {:?}",
                    check.lines()
                );
                let faces = crate::topology::brep::p1::faces(&body, None).unwrap();
                let edges = crate::topology::brep::p1::edges(&body, None).unwrap();
                let vertices = crate::topology::brep::p1::vertices(&body, None).unwrap();
                assert_eq!(
                    (faces.len(), edges.len(), vertices.len()),
                    topology,
                    "{name}, x {x}, {angle} degrees"
                );
                let cones = faces
                    .into_iter()
                    .filter(|&f| {
                        let surface = crate::topology::face::p2::surface(&body, f)
                            .unwrap()
                            .expect("a surface");
                        matches!(surface.kind(), SurfaceKind::Cone(c) if !c.is_cylinder_class())
                    })
                    .count();
                assert_eq!(cones, 2, "{name}, x {x}, {angle} degrees");
                assert!(crate::topology::brep::p2::is_manifold_solid(&body).unwrap());
                let volume = brep_volume(&k, &mut body, 1e-8, &attributes).unwrap();
                assert!(
                    (volume - want).abs() < 1e-6 * want,
                    "{name}, x {x}, {angle} degrees: volume {volume}, want {want}"
                );
            }
        }
    }
}

/// #35634: negative full turns (`angle_deg <= -359.99999`) must dispatch to the full-revolution
/// builder with a negated axis (matching positive `angle_deg >= 359.99999`), rather than falling
/// through into the capped partial-sweep path where coincident start/end caps or >360° turns
/// produce invalid topology, and must still run `refuse_overlapping_revolution`.
#[test]
fn issue_35634_negative_full_turn_dispatches_full_revolution() {
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    let square = [
        segment([2.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
        segment([4.0, 0.0, 0.0], [4.0, 2.0, 0.0]),
        segment([4.0, 2.0, 0.0], [2.0, 2.0, 0.0]),
        segment([2.0, 2.0, 0.0], [2.0, 0.0, 0.0]),
    ];
    let curves: Vec<Option<&Curve>> = square.iter().map(Some).collect();
    let (origin, y_axis) = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    // Pappus: area 4, centroid at r = 3 -> volume = 2 * pi * 3 * 4 = 24 * pi.
    let want_vol = 24.0 * std::f64::consts::PI;

    let mut k = Kernel::default();
    let pos_ref = create_rotational_sweep(&mut k, &curves, origin, -y_axis, 360.0, true).unwrap();
    let pos_faces = crate::topology::brep::p1::faces(&pos_ref, None)
        .unwrap()
        .len();
    assert_eq!(pos_faces, 4, "full revolution of a square has 4 faces");

    for angle in [-359.99999, -360.0, -400.0] {
        let mut body = create_rotational_sweep(&mut k, &curves, origin, y_axis, angle, true)
            .unwrap_or_else(|e| panic!("angle {angle}: {e}"));
        let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        assert_eq!(
            check.failure_count(),
            0,
            "angle {angle}: {:?}",
            check.lines()
        );
        let faces = crate::topology::brep::p1::faces(&body, None).unwrap().len();
        assert_eq!(
            faces, pos_faces,
            "angle {angle}: expected {pos_faces} full-revolution faces (no seam caps), got {faces}"
        );
        assert!(
            crate::topology::brep::p2::is_manifold_solid(&body).unwrap(),
            "angle {angle} must be a manifold solid"
        );
        let vol = brep_volume_default(&k, &mut body, 1e-8).unwrap();
        assert!(
            (vol - want_vol).abs() < 1e-6 * want_vol,
            "angle {angle}: volume {vol}, want {want_vol}"
        );
    }

    // Open profile revolved -360° about +Y must match +360° about -Y (negated axis).
    let wall = segment([2.0, 0.0, 0.0], [2.0, 2.0, 0.0]);
    let mut neg_sheet =
        create_rotational_sweep(&mut k, &[Some(&wall)], origin, y_axis, -360.0, false).unwrap();
    let check = check_brep(&mut k, &mut neg_sheet, CheckLevel::Level2).unwrap();
    assert_eq!(check.failure_count(), 0, "{:?}", check.lines());
    let neg_faces = crate::topology::brep::p1::faces(&neg_sheet, None).unwrap();
    assert_eq!(neg_faces.len(), 1);
    let pos_sheet =
        create_rotational_sweep(&mut k, &[Some(&wall)], origin, -y_axis, 360.0, false).unwrap();
    let pos_sheet_faces = crate::topology::brep::p1::faces(&pos_sheet, None).unwrap();
    assert_eq!(pos_sheet_faces.len(), 1);
    let neg_surf = crate::topology::face::p2::surface(&neg_sheet, neg_faces[0])
        .unwrap()
        .unwrap();
    let pos_surf = crate::topology::face::p2::surface(&pos_sheet, pos_sheet_faces[0])
        .unwrap()
        .unwrap();
    let (SurfaceKind::Cone(neg_cone), SurfaceKind::Cone(pos_cone)) =
        (neg_surf.kind(), pos_surf.kind())
    else {
        panic!("expected cylinder surfaces for both -360° about +Y and +360° about -Y");
    };
    assert!(neg_cone.is_cylinder_class() && pos_cone.is_cylinder_class());
    assert!(
        (neg_cone.rev.position.z_axis() - pos_cone.rev.position.z_axis()).length() < 1e-12,
        "negative full turn axis {:?} must match positive full turn with negated axis {:?}",
        neg_cone.rev.position.z_axis(),
        pos_cone.rev.position.z_axis()
    );

    // Crossing axial section must still be refused on negative full turns (matching +360°).
    let crossing = [
        segment([-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        segment([2.0, 0.0, 0.0], [2.0, 2.0, 0.0]),
        segment([2.0, 2.0, 0.0], [-1.0, 2.0, 0.0]),
        segment([-1.0, 2.0, 0.0], [-1.0, 0.0, 0.0]),
    ];
    let crossing_refs: Vec<Option<&Curve>> = crossing.iter().map(Some).collect();
    assert!(
        create_rotational_sweep(&mut k, &crossing_refs, origin, y_axis, -360.0, true).is_err(),
        "crossing axial section at -360° must be refused"
    );
    assert!(
        crate::sweep::api_brep::create_rotational_sweep_with_repetitions(
            &mut k,
            &crossing_refs,
            origin,
            y_axis,
            -360.0,
            1,
            true,
        )
        .is_err(),
        "crossing axial section at -360° (with repetitions) must be refused"
    );

    // Non-finite angles must never dispatch to the full-revolution builder.
    for bad in [f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
        assert!(
            create_rotational_sweep(&mut k, &curves, origin, y_axis, bad, true).is_err(),
            "non-finite angle {bad} must be refused"
        );
    }
}
