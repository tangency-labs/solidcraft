use super::*;
use crate::math::det;
use core::f64::consts::{FRAC_PI_2, PI, TAU};

fn k() -> Kernel {
    Kernel::default()
}

fn frame(o: [f64; 3]) -> Frame {
    Frame {
        origin: o,
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

fn at(k: &Kernel, c: &Curve, t: f64) -> Vec3 {
    c.evaluate_point(k, t).unwrap()
}

fn near(a: Vec3, b: [f64; 3], tol: f64) {
    assert!(a.distance(p3(b)) <= tol, "{a:?} != {b:?}");
}

#[test]
fn a_line_runs_through_its_two_points() {
    let k = k();
    let e = from_parameters(
        &k,
        &Record::Line {
            start: [1.0, 2.0, 3.0],
            end: [4.0, 6.0, 3.0],
        },
        [0.0, 1.0],
    )
    .unwrap();
    near(at(&k, &e.curve, 0.0), [1.0, 2.0, 3.0], 0.0);
    near(at(&k, &e.curve, 1.0), [4.0, 6.0, 3.0], 0.0);
    assert_eq!((e.interval.min(), e.interval.max()), (0.0, 1.0));
}

/// The closed form: a circle's point at angle t is `o + r (cos t x + sin t y)`. The kernel's
/// parameter is its NURBS's, set to the interval in degrees, which is the angle on the quarter
/// grid (each quarter one rational span) and on the circle between; a quarter turn in radians is
/// exactly 90 degrees.
#[test]
fn a_circle_is_its_closed_form_in_degrees() {
    let k = k();
    let r = 3.0;
    let e = from_parameters(
        &k,
        &Record::Circle {
            frame: frame([1.0, 1.0, 2.0]),
            radius: r,
        },
        [0.0, FRAC_PI_2 * 3.0],
    )
    .unwrap();
    assert_eq!((e.interval.min(), e.interval.max()), (0.0, 270.0));
    for (deg, want) in [
        (0.0, [4.0, 1.0, 2.0]),
        (90.0, [1.0, 4.0, 2.0]),
        (180.0, [-2.0, 1.0, 2.0]),
        (270.0, [1.0, -2.0, 2.0]),
    ] {
        near(at(&k, &e.curve, deg), want, 1e-15 * 8.0);
    }
    for deg in [30.0, 200.0] {
        let p = at(&k, &e.curve, deg);
        assert!(
            (p.distance(Point3::new(1.0, 1.0, 2.0)) - r).abs() <= 1e-15 * 8.0 && p.z == 2.0,
            "{p:?}"
        );
    }
}

#[test]
fn an_arc_past_a_turn_moves_back_by_whole_turns() {
    let k = k();
    let e = from_parameters(
        &k,
        &Record::Circle {
            frame: frame([0.0; 3]),
            radius: 1.0,
        },
        [TAU, TAU + FRAC_PI_2],
    )
    .unwrap();
    assert_eq!((e.interval.min(), e.interval.max()), (0.0, 90.0));
    let e = from_parameters(
        &k,
        &Record::Ellipse {
            frame: frame([0.0; 3]),
            radii: [2.0, 1.0],
        },
        [-TAU - PI, -TAU],
    )
    .unwrap();
    assert_eq!((e.interval.min(), e.interval.max()), (-180.0, 0.0));
    near(at(&k, &e.curve, -90.0), [0.0, -1.0, 0.0], 1e-15 * 8.0);
}

/// The record's parameter comes back from the kernel's: on a circle or ellipse the angle at
/// which the record evaluates the kernel's point, in the turn of the interval (the kernel's
/// rational parameter in degrees is not that angle off the quarter turns); unchanged elsewhere.
#[test]
fn the_record_parameter_inverts_the_kernel_parameter() {
    let k = k();
    let close = |a: f64, b: f64| assert!((a - b).abs() <= 1e-15 * 8.0, "{a} != {b}");
    // the record's ellipse at its own parameter
    let on = |o: [f64; 3], [rx, ry]: [f64; 2], r: f64| {
        [o[0] + rx * det::cos(r), o[1] + ry * det::sin(r), o[2]]
    };
    for (record, o, radii) in [
        (
            Record::Circle {
                frame: frame([1.0, 2.0, 3.0]),
                radius: 10.0,
            },
            [1.0, 2.0, 3.0],
            [10.0, 10.0],
        ),
        (
            Record::Ellipse {
                frame: frame([0.0; 3]),
                radii: [3.0, 1.0],
            },
            [0.0; 3],
            [3.0, 1.0],
        ),
    ] {
        for interval in [[0.0, TAU], [TAU, TAU + FRAC_PI_2], [-PI, 0.0]] {
            let e = from_parameters(&k, &record, interval).unwrap();
            for i in 0..=16 {
                let t =
                    e.interval.min() + (e.interval.max() - e.interval.min()) * f64::from(i) / 16.0;
                let p = at(&k, &e.curve, t);
                let r = record_parameter(&record, interval, t, p);
                assert!(
                    interval[0] - 1e-12 <= r && r <= interval[1] + 1e-12,
                    "{r} outside {interval:?}"
                );
                near(p, on(o, radii, r), 1e-12);
            }
        }
    }
    // a quarter turn is exact, as is a whole turn's end
    let circle = Record::Circle {
        frame: frame([0.0; 3]),
        radius: 1.0,
    };
    let e = from_parameters(&k, &circle, [0.0, TAU]).unwrap();
    close(
        record_parameter(&circle, [0.0, TAU], 90.0, at(&k, &e.curve, 90.0)),
        FRAC_PI_2,
    );
    close(
        record_parameter(&circle, [0.0, TAU], 360.0, at(&k, &e.curve, 360.0)),
        TAU,
    );
    let line = Record::Line {
        start: [0.0; 3],
        end: [1.0, 0.0, 0.0],
    };
    assert_eq!(
        record_parameter(&line, [0.0, 1.0], 0.25, p3([0.25, 0.0, 0.0])),
        0.25
    );
}

/// A parameter a solve rounds just past an end (one ulp past 1, as a cone's silhouette end
/// came back) is on that end; one past it by more than `EFF_ZERO` is outside.
#[test]
fn a_parameter_rounded_past_an_end_is_on_it() {
    let past = 1.0 + f64::EPSILON;
    assert_eq!(on_interval([0.0, 1.0], past), Some(1.0));
    assert_eq!(on_interval([0.0, 1.0], -1e-13), Some(0.0));
    assert_eq!(on_interval([0.0, 1.0], 0.5), Some(0.5));
    assert_eq!(on_interval([0.0, 1.0], 1.0 + 1e-9), None);
    assert_eq!(on_interval([0.0, 1.0], f64::NAN), None);
}

/// A frame not orthonormal is refused (the kernel would silently rebuild it), as is a radius
/// of no length.
#[test]
fn a_skew_frame_or_no_radius_is_refused() {
    let k = k();
    let skew = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.1, 1.0, 0.0],
    };
    assert!(from_parameters(
        &k,
        &Record::Circle {
            frame: skew,
            radius: 1.0
        },
        [0.0, 1.0]
    )
    .is_err());
    assert!(from_parameters(
        &k,
        &Record::Circle {
            frame: frame([0.0; 3]),
            radius: 0.0
        },
        [0.0, 1.0]
    )
    .is_err());
    assert!(from_parameters(
        &k,
        &Record::Line {
            start: [0.0; 3],
            end: [1.0, 0.0, 0.0]
        },
        [1.0, 0.0]
    )
    .is_err());
}

/// A rational spline keeps the record's homogeneous points as they are.
#[test]
fn a_rational_spline_keeps_its_homogeneous_points() {
    let k = k();
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let h = vec![[1.0, 0.0, 0.0, 1.0], [w, w, 0.0, w], [0.0, 1.0, 0.0, 1.0]];
    let e = from_parameters(
        &k,
        &Record::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: h.clone(),
        },
        [0.0, 1.0],
    )
    .unwrap();
    let crate::curve::curve::CurveKind::BSpline(b) = e.curve.kind() else {
        panic!("not a B-spline")
    };
    let got: Vec<[f64; 4]> = b
        .gw_nurb()
        .unwrap()
        .cpts()
        .iter()
        .map(|c| [c.x, c.y, c.z, c.w])
        .collect();
    assert_eq!(got, h);
    near(at(&k, &e.curve, 0.5), [w, w, 0.0], 1e-15 * 4.0);
}

#[test]
fn a_polyline_has_a_segment_per_unit() {
    let k = k();
    let e = from_parameters(
        &k,
        &Record::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 2.0, 0.0]],
        },
        [0.0, 2.0],
    )
    .unwrap();
    near(at(&k, &e.curve, 1.0), [1.0, 0.0, 0.0], 0.0);
    near(at(&k, &e.curve, 1.5), [1.0, 1.0, 0.0], 0.0);
}

fn quarter_form(o: [f64; 3], r: f64) -> Record {
    quarter_ellipse_form(o, r, r)
}

/// The quarter of the ellipse of radii `rx` and `ry` along x and y about `o` from its x end to its
/// y end, as the exact rational quadratic.
fn quarter_ellipse_form(o: [f64; 3], rx: f64, ry: f64) -> Record {
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let h = vec![
        [o[0] + rx, o[1], o[2], 1.0],
        [(o[0] + rx) * w, (o[1] + ry) * w, o[2] * w, w],
        [o[0], o[1] + ry, o[2], 1.0],
    ];
    Record::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: h,
    }
}

/// A circle on its NURBS form keeps that NURBS, over the angles of its ends; the bound is 0
/// (proved on the record's circle). A form moved off the circle is refused.
#[test]
fn a_circle_on_its_form_keeps_it_and_a_moved_form_is_refused() {
    let k = k();
    let circle = Record::Circle {
        frame: frame([1.0, 2.0, 0.0]),
        radius: 2.0,
    };
    let c = conic_on_form(&k, &circle, &quarter_form([1.0, 2.0, 0.0], 2.0)).unwrap();
    let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
        panic!("not a conic")
    };
    let ivl = e.base().natural_interval();
    near(at(&k, &c, ivl.min()), [3.0, 2.0, 0.0], 1e-15 * 8.0);
    near(at(&k, &c, ivl.max()), [1.0, 4.0, 0.0], 1e-15 * 8.0);
    assert!(conic_on_form(&k, &circle, &quarter_form([1.0, 2.0, 1e-9], 2.0)).is_err());
    assert!(conic_on_form(&k, &circle, &quarter_form([1.0, 2.0, 0.0], 2.0 + 1e-9)).is_err());
    // #23062: a reader that drops a label its form is not proved on is told so, not refused
    let moved = quarter_form([1.0, 2.0, 0.0], 2.0 + 1e-9);
    assert!(conic_on_form_if_proved(&k, &circle, &moved)
        .unwrap()
        .is_none());
    let on = quarter_form([1.0, 2.0, 0.0], 2.0);
    assert!(conic_on_form_if_proved(&k, &circle, &on).unwrap().is_some());
    // what is not about the form being off the conic is still refused
    let line = Record::Line {
        start: [0.0; 3],
        end: [1.0, 0.0, 0.0],
    };
    assert!(conic_on_form_if_proved(&k, &line, &on).is_err());
}

/// An ellipse on its NURBS form keeps it, over the angles of its ends, as a circle does. A form
/// of the radii the other way round, or of one radius 1e-9 smaller, is not proved on the record's
/// ellipse, and a reader drops the label (#23062).
#[test]
fn an_ellipse_on_its_form_keeps_it_and_a_form_off_it_is_not_proved() {
    let k = k();
    let ellipse = |radii: [f64; 2]| Record::Ellipse {
        frame: frame([1.0, 2.0, 0.0]),
        radii,
    };
    let on = quarter_ellipse_form([1.0, 2.0, 0.0], 3.0, 1.25);
    let c = conic_on_form(&k, &ellipse([3.0, 1.25]), &on).unwrap();
    let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
        panic!("not a conic")
    };
    let ivl = e.base().natural_interval();
    near(at(&k, &c, ivl.min()), [4.0, 2.0, 0.0], 1e-14);
    near(at(&k, &c, ivl.max()), [1.0, 3.25, 0.0], 1e-14);
    for radii in [[1.25, 3.0], [3.0 + 1e-9, 1.25], [3.0, 1.25 + 1e-9]] {
        assert!(
            conic_on_form_if_proved(&k, &ellipse(radii), &on)
                .unwrap()
                .is_none(),
            "{radii:?}"
        );
    }
}

/// A pcurve's knots go affinely onto its edge's kernel interval; its points are the record's.
#[test]
fn a_trim_runs_over_its_edges_kernel_interval() {
    let k = k();
    let c = Record2::Spline {
        knots: vec![1.0, 1.0, 3.0, 3.0],
        points: vec![[0.0, 0.0], [2.0, 4.0]],
    };
    let t = uv_trim(&c, &Extent1d::from_raw(0.0, 90.0), [1.0, 1.0]).unwrap();
    let crate::curve::curve::CurveKind::BSpline(b) = t.kind() else {
        panic!("not a B-spline")
    };
    assert_eq!(b.gw_nurb().unwrap().knots(), &[0.0, 0.0, 90.0, 90.0]);
    let p = at(&k, &t, 45.0);
    assert_eq!((p.x, p.y), (1.0, 2.0));
}

/// The pcurve of the line u = 1/4 of a twisted bilinear patch over [0, 1] x [0, 2]: straight in the
/// surface's parameters, over the line's own interval, its ends exact. On the same patch with u and
/// v exchanged it runs between the exchanged ends. A line of another patch has none, nor has this
/// one between the ends of the other way round, or past the patch.
#[test]
fn a_parameter_line_s_pcurve_is_straight_and_exact() {
    use crate::eval::Surface as RecordSurface;
    let k = k();
    // corners (0, 0, 0), (0, 2, 1) at u = 0 and (4, 0, 0), (4, 2, 5) at u = 1
    let (low, high) = (
        [[0.0, 0.0, 0.0], [0.0, 2.0, 1.0]],
        [[4.0, 0.0, 0.0], [4.0, 2.0, 5.0]],
    );
    let (one, two) = (vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 2.0, 2.0]);
    let made = |record: &RecordSurface, domain: [[f64; 2]; 2]| {
        crate::surface::from_parameters::from_parameters(&k, record, domain)
            .unwrap()
            .0
    };
    let patch = made(
        &RecordSurface::Spline {
            u_knots: one.clone(),
            v_knots: two.clone(),
            points: vec![low.to_vec(), high.to_vec()],
        },
        [[0.0, 1.0], [0.0, 2.0]],
    );
    let exchanged = made(
        &RecordSurface::Spline {
            u_knots: two.clone(),
            v_knots: one,
            points: vec![vec![low[0], high[0]], vec![low[1], high[1]]],
        },
        [[0.0, 2.0], [0.0, 1.0]],
    );
    let line = |z: f64| {
        let record = Record::Spline {
            knots: two.clone(),
            points: vec![[1.0, 0.0, 0.0], [1.0, 2.0, z]],
        };
        from_parameters(&k, &record, [0.0, 2.0]).unwrap().curve
    };
    let ends = [[0.25, 0.0], [0.25, 2.0]];
    let turned = ends.map(|[u, v]| [v, u]);
    for (surface, ends, other) in [(&patch, ends, turned), (&exchanged, turned, ends)] {
        let on = |z: f64, ends| uv_line_on(&k, surface, &line(z), ends, 1e-9).unwrap();
        let uv = on(2.0, ends).expect("the line is on the patch");
        for t in [0.0, 0.5, 2.0] {
            let p = at(&k, &uv, t);
            let share = t / 2.0;
            let want = [0, 1].map(|i| ends[0][i] + share * (ends[1][i] - ends[0][i]));
            assert_eq!([p.x, p.y], want);
        }
        assert!(on(2.1, ends).is_none());
        assert!(on(2.0, other).is_none());
        assert!(on(2.0, ends.map(|[u, v]| [2.0 * u, 2.0 * v])).is_none());
    }
}

/// A line is on a surface along the whole of a run, not at places of it: S(u, v) = (u + v, e v, z(u))
/// with e = 1e-9 and z a zigzag, 0 at every quarter and 1 half way between two. Its line u = 1/4 is
/// (1/4 + t, e t, 0). The run v = 1/4 of it is (1/4 + t, e / 4, z(t)): within 1e-9 of the line at
/// both ends and at every quarter, and 1 off it between them.
#[test]
fn a_run_near_the_line_at_places_only_is_not_the_line_s() {
    use crate::eval::Surface as RecordSurface;
    let k = k();
    let e = 1e-9;
    let mut u_knots = vec![0.0];
    u_knots.extend((0..=8).map(|i| f64::from(i) / 8.0));
    u_knots.push(1.0);
    let points = (0..=8).map(|i| {
        let (u, z) = (f64::from(i) / 8.0, f64::from(i % 2));
        vec![[u, 0.0, z], [u + 1.0, e, z]]
    });
    let folded = RecordSurface::Spline {
        u_knots,
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: points.collect(),
    };
    let domain = [[0.0, 1.0], [0.0, 1.0]];
    let surface = crate::surface::from_parameters::from_parameters(&k, &folded, domain)
        .unwrap()
        .0;
    let line = Record::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.25, 0.0, 0.0], [1.25, e, 0.0]],
    };
    let line = from_parameters(&k, &line, [0.0, 1.0]).unwrap().curve;
    let on = |ends| uv_line_on(&k, &surface, &line, ends, 1e-6).unwrap();
    assert!(on([[0.25, 0.0], [0.25, 1.0]]).is_some());
    assert!(on([[0.0, 0.25], [1.0, 0.25]]).is_none());
}

/// A kernel line goes to the record as the kernel holds it, its point and its point plus its
/// vector, over the STEP parameters of its interval (#3137: as SolidCraft's flat export wrote
/// it), and back again unchanged.
#[test]
fn a_line_goes_back_as_the_kernel_holds_it() {
    let k = k();
    let line = Curve::from(Line::create_canonical(
        Point3::new(1.0, 2.0, 3.0),
        Vec3::new(2.0, 0.0, 0.0),
    ));
    let r = record_of(&k, &line, &Extent1d::from_raw(0.5, 2.0)).unwrap();
    assert_eq!(
        r.curve,
        Record::Line {
            start: [1.0, 2.0, 3.0],
            end: [3.0, 2.0, 3.0],
        }
    );
    assert_eq!((&r.nurbs, r.interval), (&None, [0.5, 2.0]));
    let back = from_parameters(&k, &r.curve, r.interval).unwrap();
    assert_eq!(record_of(&k, &back.curve, &back.interval).unwrap(), r);
}

/// A line whose STEP parameter runs against its NURBS parameter (`inside_out`: `s = -t`) goes to
/// the record with its vector reversed and its interval negated, so the interval increases; the
/// record's point at each end of it is the kernel's at that end, bit for bit, and the round
/// trip is the identity.
#[test]
fn a_reversed_line_goes_back_with_its_vector_turned() {
    let k = k();
    let line = Curve::from(Line::infinite(
        Point3::new(1.0, 2.0, 3.0),
        Vec3::new(2.0, 0.0, 0.0),
        3,
        true,
    ));
    let (lo, hi) = (0.5, 2.0);
    let r = record_of(&k, &line, &Extent1d::from_raw(lo, hi)).unwrap();
    let Record::Line { start, end } = r.curve else {
        panic!("not a line: {:?}", r.curve)
    };
    assert!(r.interval[0] < r.interval[1], "{:?}", r.interval);
    let on = |s: f64| {
        Point3::new(
            start[0] + s * (end[0] - start[0]),
            start[1] + s * (end[1] - start[1]),
            start[2] + s * (end[2] - start[2]),
        )
    };
    // the record's interval runs the kernel's ends in order
    assert_eq!(on(r.interval[0]), at(&k, &line, lo));
    assert_eq!(on(r.interval[1]), at(&k, &line, hi));
    let back = from_parameters(&k, &r.curve, r.interval).unwrap();
    assert_eq!(record_of(&k, &back.curve, &back.interval).unwrap(), r);
}

/// A circle goes to the record as its label on its own frame with its NURBS as its form, proved
/// on each other (bound 0), and comes back through `conic_on_form` to the same record. A circle
/// whose NURBS runs against its angle reverses the frame's y; a NURBS moved off its circle is
/// refused.
#[test]
fn a_circle_goes_back_as_its_label_on_its_form() {
    let k = k();
    let circle = Record::Circle {
        frame: frame([1.0, 2.0, 0.0]),
        radius: 2.0,
    };
    let c = conic_on_form(&k, &circle, &quarter_form([1.0, 2.0, 0.0], 2.0)).unwrap();
    let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
        panic!("not a conic")
    };
    let ivl = e.base().natural_interval();
    let r = record_of(&k, &c, &ivl).unwrap();
    assert_eq!(r.curve, circle);
    assert_eq!(r.nurbs, Some(quarter_form([1.0, 2.0, 0.0], 2.0)));
    assert_eq!(r.interval, [ivl.min(), ivl.max()]);
    let again = conic_on_form(&k, &r.curve, r.nurbs.as_ref().unwrap()).unwrap();
    assert_eq!(record_of(&k, &again, &ivl).unwrap(), r);

    // the same quarter, its NURBS running clockwise about the frame's z
    let opts = EllipseOptions {
        dim: 3,
        nurb: None,
        inside_out: true,
    };
    let x = Vec3::new(1.0, 0.0, 0.0);
    let y = Vec3::new(0.0, 1.0, 0.0);
    let turned = Ellipse::new_circle(
        &k,
        Point3::new(1.0, 2.0, 0.0),
        x,
        y,
        Extent1d::from_raw(0.0, 90.0),
        2.0,
        &opts,
    )
    .unwrap();
    let turned = Curve::from(turned);
    let crate::curve::curve::CurveKind::Ellipse(e) = turned.kind() else {
        panic!("not a conic")
    };
    let r = record_of(&k, &turned, &e.base().natural_interval()).unwrap();
    let Record::Circle { frame: f, .. } = &r.curve else {
        panic!("{:?}", r.curve)
    };
    assert_eq!(f.y_axis, [-0.0, -1.0, -0.0]);
    conic_on_form(&k, &r.curve, r.nurbs.as_ref().unwrap()).unwrap();

    // a NURBS 1e-9 off the circle's plane
    let Record::RationalSpline { knots, homogeneous } = quarter_form([1.0, 2.0, 1e-9], 2.0) else {
        unreachable!()
    };
    let moved = spline(&knots, &homogeneous, 3, true, OP).unwrap();
    let opts = EllipseOptions {
        dim: 3,
        nurb: Some(&moved),
        inside_out: false,
    };
    let off = Ellipse::new_circle(
        &k,
        Point3::new(1.0, 2.0, 0.0),
        x,
        y,
        Extent1d::from_raw(0.0, 90.0),
        2.0,
        &opts,
    )
    .unwrap();
    let off = Curve::from(off);
    assert!(record_of(&k, &off, &moved.natural_interval()).is_err());
}

/// A trim's record keeps its knots where the edge's record interval is its kernel one, maps
/// them onto [0, 1] for a line's, and scales its points by a plane's scales; `uv_trim` takes it
/// back to the same trim.
#[test]
fn a_trim_goes_back_onto_its_edges_record_interval() {
    let k = k();
    let c = Record2::Spline {
        knots: vec![0.0, 0.0, 4.0, 4.0],
        points: vec![[0.0, 0.0], [2.0, 4.0]],
    };
    let kernel = Extent1d::from_raw(0.0, 4.0);
    let t = uv_trim(&c, &kernel, [1.0, 1.0]).unwrap();
    assert_eq!(
        record_trim(&k, &t, &kernel, [0.0, 4.0], [1.0, 1.0]).unwrap(),
        c
    );
    let on_line = record_trim(&k, &t, &kernel, [0.0, 1.0], [2.0, 0.5]).unwrap();
    assert_eq!(
        on_line,
        Record2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [4.0, 2.0]],
        }
    );
    let back = uv_trim(&on_line, &kernel, [0.5, 2.0]).unwrap();
    assert_eq!(
        record_trim(&k, &back, &kernel, [0.0, 4.0], [1.0, 1.0]).unwrap(),
        c
    );
}

/// A trim whose ends are inside its edge's by less than the scaled zero covers its edge in the
/// record; one that stops farther in keeps its own ends, for the reader to refuse.
#[test]
fn a_trim_a_hair_short_of_its_edge_covers_it() {
    let k = k();
    let ends = |short: f64| {
        let trim = Record2::Spline {
            knots: vec![short, short, 1.0, 1.0],
            points: vec![[0.0, 0.0], [0.0, 1.0]],
        };
        let own = Extent1d::from_raw(short, 1.0);
        let t = uv_trim(&trim, &own, [1.0, 1.0]).unwrap();
        let edge = Extent1d::from_raw(0.0, 1.0 + short);
        let made = record_trim(&k, &t, &edge, [0.0, 1.0 + short], [1.0, 1.0]).unwrap();
        made.interval().unwrap()
    };
    let hair = 32.0 * f64::EPSILON;
    assert_eq!(ends(hair), [0.0, 1.0 + hair]);
    assert_eq!(ends(1e-9), [1e-9, 1.0]);
}

/// The unit circle about the origin of `frame([0, 0, 0])`, as the rational form of
/// `((1 - s²), 2 s, 0) / (1 + s²)` with `s(t) = (t - a)²` over [0, 1]: degree 4 in t, its
/// Bernstein coefficients from the power ones. `s` runs back from `a²` to 0 on [0, a]
/// and out to `(1 - a)²` after: the form turns clockwise, then anticlockwise.
fn backtracking_form(a: f64) -> Record {
    // power coefficients of s = t² - 2a t + a²
    let s = [a * a, -2.0 * a, 1.0];
    let mul = |p: &[f64], q: &[f64]| {
        let mut r = vec![0.0; p.len() + q.len() - 1];
        for (i, x) in p.iter().enumerate() {
            for (j, y) in q.iter().enumerate() {
                r[i + j] += x * y;
            }
        }
        r
    };
    let s2 = mul(&s, &s);
    let pad = |p: &[f64]| {
        (0..5)
            .map(|i| p.get(i).copied().unwrap_or(0.0))
            .collect::<Vec<_>>()
    };
    let one = pad(&[1.0]);
    let (s2, s1) = (pad(&s2), pad(&s));
    let xh: Vec<f64> = one.iter().zip(&s2).map(|(o, q)| o - q).collect();
    let yh: Vec<f64> = s1.iter().map(|v| 2.0 * v).collect();
    let wh: Vec<f64> = one.iter().zip(&s2).map(|(o, q)| o + q).collect();
    // power to Bernstein of degree 4: b_i = sum_{j<=i} C(i, j) / C(4, j) a_j
    let c = |n: usize, k: usize| -> f64 {
        (0..k).fold(1.0, |r, i| r * (n - i) as f64 / (i + 1) as f64)
    };
    let bern = |p: &[f64]| -> Vec<f64> {
        (0..5)
            .map(|i| (0..=i).map(|j| c(i, j) / c(4, j) * p[j]).sum())
            .collect()
    };
    let (bx, by, bw) = (bern(&xh), bern(&yh), bern(&wh));
    Record::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        homogeneous: (0..5).map(|i| [bx[i], by[i], 0.0, bw[i]]).collect(),
    }
}

/// The unit circle about the origin as `arcs` rational quadratic arcs of `deg` degrees each
/// from the x axis, on the knots `breaks` (`arcs + 1` of them).
fn arcs_form(deg: f64, breaks: &[f64]) -> Record {
    let arcs = breaks.len() - 1;
    let half = (deg / 2.0).to_radians();
    let w = det::cos(half);
    let mut h = Vec::new();
    for i in 0..arcs {
        let t0 = (deg * i as f64).to_radians();
        if i == 0 {
            h.push([det::cos(t0), det::sin(t0), 0.0, 1.0]);
        }
        h.push([det::cos(t0 + half), det::sin(t0 + half), 0.0, w]);
        let t1 = t0 + 2.0 * half;
        h.push([det::cos(t1), det::sin(t1), 0.0, 1.0]);
    }
    let mut knots = vec![breaks[0]; 3];
    for b in &breaks[1..arcs] {
        knots.extend([*b, *b]);
    }
    knots.extend([breaks[arcs]; 3]);
    Record::RationalSpline {
        knots,
        homogeneous: h,
    }
}

fn unit_circle() -> Record {
    Record::Circle {
        frame: frame([0.0, 0.0, 0.0]),
        radius: 1.0,
    }
}

/// B1: a form that turns back between two of sixteen even samples of its parameter (on
/// [0, 0.02], where every sample after the first is further round) is refused: its angular
/// speed's Bernstein coefficients are proved negative on a piece, not sampled. Its point set is
/// on the circle, so only the sense check can refuse it.
#[test]
fn a_form_that_turns_back_between_samples_is_refused() {
    let k = k();
    let form = backtracking_form(0.02);
    let Record::RationalSpline { knots, homogeneous } = &form else {
        unreachable!()
    };
    let nurbs = spline(knots, homogeneous, 3, true, OP).unwrap();
    let (o, x, y) = axes(&frame([0.0, 0.0, 0.0])).unwrap();
    assert!(curve_on_quadrics(&nurbs, &quadrics(o, x, y, 1.0, 1.0, true)).unwrap());
    let err = conic_on_form(&k, &unit_circle(), &form).unwrap_err();
    assert!(err.to_string().contains("anticlockwise"), "{err}");
}

/// B1: a form that runs 400° round (five 80° arcs, each step of sixteen less than half a
/// turn) is refused, not read as a 40° arc.
#[test]
fn a_form_past_a_whole_turn_is_refused() {
    let k = k();
    let form = arcs_form(80.0, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    let err = conic_on_form(&k, &unit_circle(), &form).unwrap_err();
    assert!(err.to_string().contains("anticlockwise"), "{err}");
    // three of them, 240°, go
    let c = conic_on_form(&k, &unit_circle(), &arcs_form(80.0, &[0.0, 1.0, 2.0, 3.0])).unwrap();
    let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
        panic!("not a conic")
    };
    let d = e.step_interval();
    assert!((d.max() - d.min() - 240.0).abs() < 1e-9, "{d:?}");
}

/// An arc that needs five quarters of its frame's grid (it ends 0.02° past the quarter line a
/// turn on from the quarter it starts in, as an edge of a face that ends within its tolerance of
/// that line) has its form cut to it ([`crate::eval::form::curve`]), so the form is taken: the
/// conic over the arc's 330°, from the arc's start to its end. Five whole quarters were refused
/// as a form past a whole turn, and with them every body that had such an edge.
#[test]
fn an_arc_that_needs_five_quarters_of_its_grid_is_taken_on_its_form() {
    let k = k();
    let (o, r) = ([1.0, 2.0, 0.0], 2.0);
    let circle = Record::Circle {
        frame: frame(o),
        radius: r,
    };
    let point = |t: f64| [o[0] + r * det::cos(t), o[1] + r * det::sin(t), o[2]];
    for [t0, t1] in [
        [30.02_f64.to_radians(), 360.02_f64.to_radians()],
        [89.98_f64.to_radians(), 419.98_f64.to_radians()],
        [1.0, 6.5],
        // A whole turn from inside a quarter.
        [-2.5, -2.5 + TAU],
    ] {
        let (form, [a, b]) = crate::eval::form::curve(&circle, [t0, t1]).unwrap();
        let c = conic_on_form(&k, &circle, &form).unwrap();
        let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
            panic!("not a conic")
        };
        let d = e.step_interval();
        let sweep = (t1 - t0).to_degrees();
        assert!((d.max() - d.min() - sweep).abs() < 1e-9, "{d:?}");
        let ivl = e.base().natural_interval();
        assert_eq!((ivl.min(), ivl.max()), (a, b));
        near(at(&k, &c, a), point(t0), 1e-14 * 8.0);
        near(at(&k, &c, b), point(t1), 1e-14 * 8.0);
        let mid = 0.5 * (t0 + t1);
        near(
            at(&k, &c, crate::eval::form::param(mid)),
            point(mid),
            1e-14 * 8.0,
        );
    }
}

/// B1: a closed form on strongly uneven knots (three quarters on [0, 0.03], the last on
/// [0.03, 1]: one sixteenth of the parameter spans 270°) is the whole turn, not refused.
#[test]
fn an_unevenly_parameterised_closed_form_is_the_whole_turn() {
    let k = k();
    let form = arcs_form(90.0, &[0.0, 0.01, 0.02, 0.03, 1.0]);
    let c = conic_on_form(&k, &unit_circle(), &form).unwrap();
    let crate::curve::curve::CurveKind::Ellipse(e) = c.kind() else {
        panic!("not a conic")
    };
    let d = e.step_interval();
    assert_eq!(d.max() - d.min(), 360.0, "{d:?}");
}

/// Polynomial splines, polylines and UV trims build non-rational curves (`w = NOW`, matching
/// `BSplineCurve::create_canonical`) whether clamped or unclamped, so `certified_hausdorff`
/// accepts them; rational splines keep their weights (#20422).
#[test]
fn a_polynomial_spline_and_polyline_are_non_rational() {
    use crate::curve::curve::CurveKind;
    use crate::nurbs::crv_deviation::certified_hausdorff;

    let k = k();
    let assert_poly_3d = |record: Record, interval: [f64; 2]| {
        let e = from_parameters(&k, &record, interval).unwrap();
        let CurveKind::BSpline(b) = e.curve.kind() else {
            panic!("not a B-spline")
        };
        let nurb = b.gw_nurb().unwrap();
        assert!(nurb.cpts().iter().all(|p| p.w == NOW), "{:?}", nurb.cpts());
        let bound = certified_hausdorff(nurb, interval, nurb, interval).unwrap();
        assert!(bound <= 1e-12, "self-deviation {bound}");
    };
    assert_poly_3d(
        Record::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.2]],
        },
        [0.0, 1.0],
    );
    assert_poly_3d(
        Record::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 1.0]],
        },
        [0.0, 1.0],
    );
    assert_poly_3d(
        Record::Spline {
            knots: vec![-1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 1.0]],
        },
        [1.0, 2.0],
    );
    assert_poly_3d(
        Record::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 2.0, 0.0]],
        },
        [0.0, 2.0],
    );

    let poly_trim = uv_trim(
        &Record2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [2.0, 4.0]],
        },
        &Extent1d::from_raw(0.0, 1.0),
        [1.0, 1.0],
    )
    .unwrap();
    let CurveKind::BSpline(b) = poly_trim.kind() else {
        panic!("not a B-spline")
    };
    assert!(b
        .gw_nurb()
        .unwrap()
        .cpts()
        .iter()
        .all(|p| p.w == NOW && p.z == NOZ));

    let w = core::f64::consts::FRAC_1_SQRT_2;
    let rat_trim = uv_trim(
        &Record2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 1.0], [w, w, w], [0.0, 1.0, 1.0]],
        },
        &Extent1d::from_raw(0.0, 1.0),
        [1.0, 1.0],
    )
    .unwrap();
    let CurveKind::BSpline(b) = rat_trim.kind() else {
        panic!("not a B-spline")
    };
    assert!(b
        .gw_nurb()
        .unwrap()
        .cpts()
        .iter()
        .all(|p| p.w != NOW && p.z == NOZ));
}

/// #3384: a flat arc about a far centre (chord 40 on radius 4e5, the world origin at the
/// chord's middle, one rational quadratic piece) is proved on its circle by [`on_conic`]: the
/// sphere's constant `|o|^2 - r^2` cancels there and counts at the size of `|o|^2` and `r^2`.
/// The same arc with its middle pole moved out by 1e-11 of the radius (its middle about
/// 5e-12 of the radius off the circle) is still refused: the bound is rounding, not a tolerance.
#[test]
fn a_flat_arc_about_a_far_centre_is_proved_on_its_circle_and_no_further() {
    let (h, r) = (20.0_f64, 4e5_f64);
    let cy = -(r * r - h * h).sqrt();
    let w = det::cos(det::asin(h / r));
    let arc = |lift: f64| {
        // the middle pole, where the end tangents meet, r / w above the centre (homogeneous)
        let top = cy + r / w + lift;
        spline(
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[
                [h, 0.0, 0.0, 1.0],
                [0.0, w * top, 0.0, w],
                [-h, 0.0, 0.0, 1.0],
            ],
            3,
            true,
            OP,
        )
        .unwrap()
    };
    let (o, x, y) = axes(&frame([0.0, cy, 0.0])).unwrap();
    assert!(on_conic(&arc(0.0), o, x, y, r, r, true).unwrap());
    assert!(!on_conic(&arc(1e-11 * r), o, x, y, r, r, true).unwrap());
}

/// A spline whose last span is shorter than the scaled zero of its end knots: the kernel's
/// knot fix-up makes its knots one (knot 1 three times at degree 1, `u_2 = u_4`), and the
/// record of it, as an edge curve and as a trim, leaves out the control point that bears on
/// no parameter, so no knot repeats more than degree + 1 times (WR-23969). The trim left ends at
/// knot 1, short of its edge's end `1 + d` by less than the scaled zero: its end knots are the
/// edge's end, so that it covers its edge (a reader that evaluates it over the edge's interval
/// refuses it otherwise). Its point there is still the one at 1, `d` from where it was.
#[test]
fn a_record_leaves_out_a_control_point_of_an_emptied_span() {
    let k = k();
    let d = 1.278_532_835_158_330_3e-12;
    let pw = vec![
        CPoint::new(0.0, 0.0, 0.0, NOW),
        CPoint::new(1.0, 0.0, 0.0, NOW),
        CPoint::new(1.0 + d, 0.0, 0.0, NOW),
    ];
    let nurb = NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0 + d, 1.0 + d]).unwrap();
    let c = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
    assert_eq!(
        b_spline_part(&k, &c)
            .unwrap()
            .unwrap()
            .gw_nurb()
            .unwrap()
            .knots(),
        [0.0, 0.0, 1.0, 1.0, 1.0]
    );
    let made = record_of(&k, &c, &Extent1d::from_raw(0.0, 1.0)).unwrap();
    assert_eq!(
        made.curve,
        Record::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
        }
    );
    let trim = Record2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0 + d, 1.0 + d],
        points: vec![[0.0, 0.0], [1.0, 0.0], [1.0 + d, 0.0]],
    };
    let edge = Extent1d::from_raw(0.0, 1.0 + d);
    let kernel_trim = Curve::from(BSplineCurve::from_gw_nurb(
        2,
        b_spline_part(&k, &uv_trim(&trim, &edge, [1.0, 1.0]).unwrap())
            .unwrap()
            .unwrap()
            .gw_nurb()
            .unwrap(),
    ));
    assert_eq!(
        record_trim(&k, &kernel_trim, &edge, [0.0, 1.0 + d], [1.0, 1.0]).unwrap(),
        Record2::Spline {
            knots: vec![0.0, 0.0, 1.0 + d, 1.0 + d],
            points: vec![[0.0, 0.0], [1.0, 0.0]],
        }
    );
    // a rational trim, its knots mapped from the kernel's interval onto one twice as long and
    // its points scaled as a plane's: the same point is left out, and the knot it ends on is the
    // interval's end, 2 + 2 d
    let rational = Record2::RationalSpline {
        knots: vec![0.0, 0.0, 1.0, 1.0 + d, 1.0 + d],
        homogeneous: vec![[0.0, 0.0, 1.0], [2.0, 0.0, 2.0], [2.0 + 2.0 * d, 0.0, 2.0]],
    };
    let kernel_trim = Curve::from(BSplineCurve::from_gw_nurb(
        2,
        b_spline_part(&k, &uv_trim(&rational, &edge, [1.0, 1.0]).unwrap())
            .unwrap()
            .unwrap()
            .gw_nurb()
            .unwrap(),
    ));
    assert_eq!(
        record_trim(&k, &kernel_trim, &edge, [0.0, 2.0 + 2.0 * d], [2.0, 0.5]).unwrap(),
        Record2::RationalSpline {
            knots: vec![0.0, 0.0, 2.0 + 2.0 * d, 2.0 + 2.0 * d],
            homogeneous: vec![[0.0, 0.0, 1.0], [4.0, 0.0, 2.0]],
        }
    );
}
