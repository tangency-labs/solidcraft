//! `surface::recognise`: a NURBS form of a plane, cylinder, cone, sphere or torus is
//! recognised as that surface with its numbers, wherever it lies and however its frame is
//! tilted; a form moved off its shape is recognised only within a tolerance that covers the
//! move; a free-form surface is not recognised.
//!
//! The forms are quarter surfaces of revolution about an axis tilted off every world axis: a
//! meridian (a line or a rational quadratic quarter circle) swept a quarter turn by the
//! rational quadratic quarter circle, so each is exactly its shape.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::math::det;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::math::CPoint;
use solidcore::nurbs::srf_basic::Direction;
use solidcore::nurbs::srf_tool::p2::elevate_degree;
use solidcore::surface::implicit::Implicit;
use solidcore::surface::recognise::{analytic_of_form, revolved_arc_of, torus_of, RecognisedTorus};
use solidcore::surface::surface::{Surface, SurfaceKind};

/// A frame tilted off every world axis: its axis along (1, 2, 3), its x square to it.
fn tilted() -> (Vec3, Vec3, Vec3) {
    let z = Vec3::new(1.0, 2.0, 3.0);
    let z = z * (1.0 / z.length());
    let x = Vec3::new(3.0, -1.0, 0.0);
    let x = x - z * x.dot(z);
    let x = x * (1.0 / x.length());
    (x, z.cross(x), z)
}

const W: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The meridian `(rho, height, weight)` control points, of degree `degree` with clamped knots
/// on one span, swept a quarter turn about the tilted axis through `origin`: rows along the
/// meridian, columns the quarter circle.
fn revolve(origin: Vec3, meridian: &[(f64, f64, f64)], degree: usize) -> BSplineSurface {
    let mut u_knots = vec![0.0; degree + 1];
    u_knots.extend(vec![1.0; degree + 1]);
    revolve_on(origin, meridian, degree, u_knots)
}

/// [`revolve`] with the meridian's knots `u_knots`, of as many spans as they give.
fn revolve_on(
    origin: Vec3,
    meridian: &[(f64, f64, f64)],
    degree: usize,
    u_knots: Vec<f64>,
) -> BSplineSurface {
    let (x, y, z) = tilted();
    let rows: Vec<Vec<CPoint>> = meridian
        .iter()
        .map(|&(rho, h, wm)| {
            [(1.0, 0.0, 1.0), (1.0, 1.0, W), (0.0, 1.0, 1.0)]
                .iter()
                .map(|&(a, b, wa)| {
                    let p = origin + x * (rho * a) + y * (rho * b) + z * h;
                    let wt = wm * wa;
                    CPoint::new(p.x * wt, p.y * wt, p.z * wt, wt)
                })
                .collect()
        })
        .collect();
    let nurb = solidcore::nurbs::srf_basic::Surface::new(
        rows,
        degree,
        2,
        u_knots,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    BSplineSurface::from_nurb(nurb, true)
}

/// The meridian quarter circle about `(rho0, h0)` of radius `r`, from its outer point up.
fn arc(rho0: f64, h0: f64, r: f64) -> Vec<(f64, f64, f64)> {
    vec![
        (rho0 + r, h0, 1.0),
        (rho0 + r, h0 + r, W),
        (rho0, h0 + r, 1.0),
    ]
}

fn close(a: f64, b: f64, size: f64) -> bool {
    (a - b).abs() <= 1e-9 * size
}

fn axis_along(a: Vec3) -> bool {
    axis_along_within(a, 1e-9)
}

/// Whether `a` is along the tilted axis, its cosine with it within `tol` of 1.
fn axis_along_within(a: Vec3, tol: f64) -> bool {
    let (_, _, z) = tilted();
    (a.dot(z).abs() - 1.0).abs() <= tol
}

/// The distance from `p` to the tilted axis through `origin`.
fn off_axis(p: Vec3, origin: Vec3) -> f64 {
    let (_, _, z) = tilted();
    let d = p - origin;
    (d - z * d.dot(z)).length()
}

#[test]
fn a_cylinder_form_is_its_cylinder_far_from_the_origin() {
    let k = Kernel::default();
    for origin in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0e3, -2.0e3, 3.0e3)] {
        let form = revolve(origin, &[(5.0, 0.0, 1.0), (5.0, 8.0, 1.0)], 1);
        let r = analytic_of_form(&k, &form, 1e-6).unwrap().unwrap();
        assert!(r.exact);
        let Implicit::Cone {
            origin: o,
            axis,
            radius,
            tan_angle,
        } = r.implicit
        else {
            panic!("not a cylinder: {r:?}");
        };
        assert!(tan_angle == 0.0 && close(radius, 5.0, 10.0) && axis_along(axis));
        assert!(off_axis(o, origin) <= 1e-9 * (1.0 + origin.length()));
    }
}

/// The cylinder of radius `r` about `z` through `origin`, `half` to each side of it, from
/// `-past` to `90 + past` degrees: its quarter turn and an arc past each end, on one spline.
fn quarter_and_past(
    origin: Vec3,
    (x, y, z): (Vec3, Vec3, Vec3),
    r: f64,
    half: f64,
    past: f64,
) -> BSplineSurface {
    let turns = [-past, 0.0, 90.0, 90.0 + past].map(f64::to_radians);
    let mut circle = vec![(det::cos(turns[0]), det::sin(turns[0]), 1.0)];
    for arc in turns.windows(2) {
        let (middle, w) = (0.5 * (arc[0] + arc[1]), det::cos(0.5 * (arc[1] - arc[0])));
        circle.push((det::cos(middle) / w, det::sin(middle) / w, w));
        circle.push((det::cos(arc[1]), det::sin(arc[1]), 1.0));
    }
    let rows: Vec<Vec<CPoint>> = [-half, half]
        .iter()
        .map(|&h| {
            circle
                .iter()
                .map(|&(a, b, w)| {
                    let p = origin + x * (r * a) + y * (r * b) + z * h;
                    CPoint::new(p.x * w, p.y * w, p.z * w, w)
                })
                .collect()
        })
        .collect();
    let nurb = solidcore::nurbs::srf_basic::Surface::new(
        rows,
        1,
        2,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 0.0, 0.1, 0.1, 0.9, 0.9, 1.0, 1.0, 1.0],
    )
    .unwrap();
    BSplineSurface::from_nurb(nurb, true)
}

/// Two lines answer the search for a cylinder's axis equally well: the axis, and one at
/// infinity. Rounding alone says which comes first, and it leaves the fitted numbers further off
/// than the form's own rounding, so a cylinder is met at many sizes and places, along the world's
/// axes and off them, and is exact at each.
#[test]
fn a_cylinder_form_is_its_cylinder_whichever_line_the_search_meets_first() {
    let k = Kernel::default();
    let world = (
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, -1.0, 0.0),
    );
    for frame in [world, tilted()] {
        for origin in [Vec3::new(4.0, 0.0, 4.0), Vec3::new(-20.0, 11.0, 40.0)] {
            for r in [1.0, 4.0, 12.5] {
                for half in [2.0, 7.0, 30.0] {
                    for past in [2.0, 7.0, 30.0] {
                        let at = format!("{frame:?} {origin:?} r {r} half {half} past {past}");
                        let form = quarter_and_past(origin, frame, r, half, past);
                        let found = analytic_of_form(&k, &form, 1e-6).unwrap();
                        let found = found.unwrap_or_else(|| panic!("{at}: not recognised"));
                        assert!(found.exact, "{at}: {found:?}");
                        let Implicit::Cone {
                            origin: o,
                            axis,
                            radius,
                            tan_angle,
                        } = found.implicit
                        else {
                            panic!("{at}: not a cylinder: {found:?}");
                        };
                        assert!(
                            tan_angle == 0.0 && close(radius, r, 60.0),
                            "{at}: {found:?}"
                        );
                        assert!(axis.cross(frame.2).length() < 1e-9, "{at}: {found:?}");
                        assert!(
                            (o - origin).cross(frame.2).length() < 1e-7,
                            "{at}: {found:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_cone_form_is_its_cone() {
    let k = Kernel::default();
    let origin = Vec3::new(-40.0, 7.0, 12.0);
    let form = revolve(origin, &[(5.0, 0.0, 1.0), (3.0, 8.0, 1.0)], 1);
    let r = analytic_of_form(&k, &form, 1e-6).unwrap().unwrap();
    assert!(r.exact);
    let Implicit::Cone {
        origin: o,
        axis,
        radius,
        tan_angle,
    } = r.implicit
    else {
        panic!("not a cone: {r:?}");
    };
    assert!(axis_along(axis));
    // the radius shrinks by 2 over 8 along the axis, whichever way the axis points
    let (_, _, z) = tilted();
    let t = tan_angle * axis.dot(z).signum();
    assert!(close(t, -0.25, 1.0), "{t}");
    // the radius at the origin is the cone's there
    let h = (o - origin).dot(z);
    assert!(close(radius, 5.0 - 0.25 * h, 10.0), "{radius} at {h}");
}

#[test]
fn a_sphere_form_through_its_pole_is_its_sphere() {
    let k = Kernel::default();
    let centre = Vec3::new(20.0, 30.0, -10.0);
    let form = revolve(centre, &arc(0.0, 0.0, 4.0), 2);
    let r = analytic_of_form(&k, &form, 1e-6).unwrap().unwrap();
    let Implicit::Sphere { centre: c, radius } = r.implicit else {
        panic!("not a sphere: {r:?}");
    };
    assert!(
        (c - centre).length() <= 1e-8 && close(radius, 4.0, 10.0),
        "{r:?}"
    );
}

#[test]
fn a_torus_form_is_its_torus() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let form = revolve(centre, &arc(10.0, 0.0, 2.0), 2);
    let r = analytic_of_form(&k, &form, 1e-6).unwrap().unwrap();
    let Implicit::Torus {
        centre: c,
        axis,
        major,
        minor,
    } = r.implicit
    else {
        panic!("not a torus: {r:?}");
    };
    assert!(axis_along(axis) && (c - centre).length() <= 1e-8, "{r:?}");
    assert!(close(major, 10.0, 10.0) && close(minor, 2.0, 10.0), "{r:?}");
}

/// A turned barrel's side: the meridian arc of radius 24 about the point 10 across the axis,
/// from its point farthest out (14 from the axis) through 60 degrees, to 24 cos 60° - 10 = 2
/// from the axis at height 24 sin 60°. Its control points are the arc's ends and the meeting
/// of its end tangents, 24 / cos 30° from the arc's centre at 30 degrees, of weight cos 30°.
/// It is the torus of ring radius 10 and tube radius 24 on the part past the axis from its
/// tube's centre (each point 24 from the ring point across the axis), proved on the form; a
/// ring torus's form lies on its tube centre's side.
#[test]
fn a_lemon_form_is_its_torus_past_the_axis() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let (s30, c30) = det::sin_cos(30.0_f64.to_radians());
    let (r, c0) = (24.0, -10.0);
    let lemon = revolve(
        centre,
        &[
            (c0 + r, 0.0, 1.0),
            (c0 + r, r * s30 / c30, c30),
            (c0 + r * (2.0 * c30 * c30 - 1.0), r * 2.0 * s30 * c30, 1.0),
        ],
        2,
    );
    let ring = revolve(centre, &arc(10.0, 0.0, 2.0), 2);
    for (form, major, minor, past) in [(lemon, 10.0, 24.0, true), (ring, 10.0, 2.0, false)] {
        let domain = form.natural_uv_domain();
        let found = torus_of(&k, &Surface::from(form), &domain).unwrap();
        let Some(RecognisedTorus {
            implicit:
                Implicit::Torus {
                    centre: c,
                    axis,
                    major: m,
                    minor: n,
                },
            past_axis,
            exact: true,
        }) = found
        else {
            panic!("not a torus: {found:?}");
        };
        assert!(
            axis_along(axis) && (c - centre).length() <= 1e-8,
            "{found:?}"
        );
        assert!(close(m, major, 10.0) && close(n, minor, 10.0), "{found:?}");
        assert_eq!(past_axis, past, "{found:?}");
    }
}

/// The torus of `form` over `domain`, proved, as its centre, axis, ring and tube radii and its
/// part; `None` where none is proved.
fn torus_over(k: &Kernel, form: BSplineSurface, domain: &Extent2d) -> Option<Found> {
    found_over(k, form, domain).and_then(|(found, exact)| exact.then_some(found))
}

/// A torus found: its centre, axis, ring and tube radii and its part (past the axis).
type Found = (Vec3, Vec3, f64, f64, bool);

/// The torus of `form` over `domain`, as [`torus_over`] gives it, and whether it is proved.
fn found_over(k: &Kernel, form: BSplineSurface, domain: &Extent2d) -> Option<(Found, bool)> {
    match torus_of(k, &Surface::from(form), domain).unwrap() {
        Some(RecognisedTorus {
            implicit:
                Implicit::Torus {
                    centre,
                    axis,
                    major,
                    minor,
                },
            past_axis,
            exact,
        }) => Some(((centre, axis, major, minor, past_axis), exact)),
        _ => None,
    }
}

/// `form` with each control point's coordinates and weight written with `digits` significant
/// digits and read back, as a STEP file with fewer digits holds them.
fn written_with(form: &BSplineSurface, digits: usize) -> BSplineSurface {
    let round = |x: f64| -> f64 { format!("{:.*e}", digits - 1, x).parse().unwrap() };
    let nurb = form.gw_nurb().unwrap();
    let rows: Vec<Vec<CPoint>> = nurb
        .rows()
        .map(|row| {
            row.iter()
                .map(|c| {
                    let w = round(c.w);
                    let at = |x: f64| round(x / c.w) * w;
                    CPoint::new(at(c.x), at(c.y), at(c.z), w)
                })
                .collect()
        })
        .collect();
    let (p, q) = nurb.degrees();
    let rounded = solidcore::nurbs::srf_basic::Surface::new(
        rows,
        p,
        q,
        nurb.u_knots().to_vec(),
        nurb.v_knots().to_vec(),
    )
    .unwrap();
    BSplineSurface::from_nurb(rounded, true)
}

/// A torus's form written with 8 significant digits, as some STEP files hold it, is still that
/// torus, though not to the rounding of its numbers: its control points (at most 112 from the
/// origin here) move by at most half a unit in their 8th digit, 5e-6 in each coordinate, so
/// its points by no more than √3 × 5e-6 = 8.7e-6, inside the zone tolerance of 1e-5. The ring
/// torus and the lemon of the tests above keep their radii within 1e-4 and their parts; a
/// sphere's form written so is a sphere, not a torus of ring radius 0.
#[test]
fn a_torus_form_written_with_8_digits_is_that_torus() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let (s30, c30) = det::sin_cos(30.0_f64.to_radians());
    let lemon = [
        (14.0, 0.0, 1.0),
        (14.0, 24.0 * s30 / c30, c30),
        (
            -10.0 + 24.0 * (2.0 * c30 * c30 - 1.0),
            48.0 * s30 * c30,
            1.0,
        ),
    ];
    for (meridian, major, minor, past) in [
        (arc(10.0, 0.0, 2.0), 10.0, 2.0, false),
        (lemon.to_vec(), 10.0, 24.0, true),
    ] {
        let form = written_with(&revolve(centre, &meridian, 2), 8);
        let domain = form.natural_uv_domain();
        let found = found_over(&k, form, &domain);
        let Some(((c, axis, m, n, past_axis), exact)) = found else {
            panic!("ring {major} tube {minor}: not a torus");
        };
        assert!(!exact, "{found:?}");
        assert!(
            axis_along_within(axis, 1e-6) && (c - centre).length() <= 1e-4,
            "{found:?}"
        );
        assert!(
            (m - major).abs() <= 1e-4 && (n - minor).abs() <= 1e-4 && past_axis == past,
            "{found:?}"
        );
    }
    let sphere = written_with(&revolve(centre, &arc(0.0, 0.0, 4.0), 2), 8);
    let domain = sphere.natural_uv_domain();
    let found = found_over(&k, sphere, &domain);
    assert!(found.is_none(), "{found:?}");
}

/// A torus's form raised by one degree along its meridian (u), along its turn (v) and along
/// both is the same surface, so it is the same torus: the ring torus of
/// `a_torus_form_is_its_torus` and the lemon of `a_lemon_form_is_its_torus_past_the_axis`,
/// each with its own radii and part. Raising a degree only adds control points (the NURBS
/// Book, A5.9), so the form at (3, 2), (2, 3) and (3, 3) holds the circles of degree 2 that
/// the torus is read off, and the whole raised form is proved on it.
#[test]
fn a_torus_form_raised_in_degree_is_the_same_torus() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let (s30, c30) = det::sin_cos(30.0_f64.to_radians());
    let lemon = [
        (14.0, 0.0, 1.0),
        (14.0, 24.0 * s30 / c30, c30),
        (
            -10.0 + 24.0 * (2.0 * c30 * c30 - 1.0),
            48.0 * s30 * c30,
            1.0,
        ),
    ];
    for (meridian, major, minor, past) in [
        (arc(10.0, 0.0, 2.0), 10.0, 2.0, false),
        (lemon.to_vec(), 10.0, 24.0, true),
    ] {
        for (du, dv) in [(1, 0), (0, 1), (1, 1)] {
            let mut nurb = revolve(centre, &meridian, 2).gw_nurb().unwrap().clone();
            if du > 0 {
                nurb = elevate_degree(&nurb, du, Direction::U).unwrap();
            }
            if dv > 0 {
                nurb = elevate_degree(&nurb, dv, Direction::V).unwrap();
            }
            assert_eq!(nurb.degrees(), (2 + du, 2 + dv));
            let form = BSplineSurface::from_nurb(nurb, true);
            let domain = form.natural_uv_domain();
            let found = torus_over(&k, form, &domain);
            let Some((c, axis, m, n, past_axis)) = found else {
                panic!("raised by ({du}, {dv}): not a torus");
            };
            assert!(
                axis_along(axis) && (c - centre).length() <= 1e-8,
                "raised by ({du}, {dv}): {found:?}"
            );
            assert!(
                close(m, major, 10.0) && close(n, minor, 10.0) && past_axis == past,
                "raised by ({du}, {dv}): {found:?}"
            );
        }
    }
}

/// A form whose meridian is the torus's quarter circle on its first span and a straight run
/// on its second (from (10, 2) on to (8, 2), across the axis's square at height 2: a flat
/// ring, not on the torus), joined where the knot 1 is doubled, so each span is its own
/// Bézier curve. A face on the first span alone, the parameter box u 0 to 1, is the ring
/// torus of `a_torus_form_is_its_torus`; over the whole form, with the flat ring, it is none.
#[test]
fn a_face_on_the_torus_span_of_a_longer_form_is_that_torus() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let mut meridian = arc(10.0, 0.0, 2.0);
    meridian.extend([(9.0, 2.0, 1.0), (8.0, 2.0, 1.0)]);
    let form = || {
        revolve_on(
            centre,
            &meridian,
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        )
    };
    let whole = form().natural_uv_domain();
    assert_eq!((whole.min().x, whole.max().x), (0.0, 2.0));
    assert!(found_over(&k, form(), &whole).is_none());
    let face = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
    let found = torus_over(&k, form(), &face);
    let Some((c, axis, major, minor, past_axis)) = found else {
        panic!("the face's span is not a torus");
    };
    assert!(
        axis_along(axis) && (c - centre).length() <= 1e-8,
        "{found:?}"
    );
    assert!(
        close(major, 10.0, 10.0) && close(minor, 2.0, 10.0) && !past_axis,
        "{found:?}"
    );
}

/// A torus's form with the middle control point of its meridian moved by `d` out is a conic's
/// arc turned about the axis, not a circle's. The meridian's point at `t` moves by
/// `d B₁(t) W / Σ Bᵢ(t) wᵢ` outwards, at most `(√2 − 1) d` at its middle, and leaves its circle
/// by at most 0.322 `d` (measured along the arc); a least-squares circle through the moved arc
/// still misses it by 0.099 `d`. Moved 1e-6, it is within 3.3e-7 of the torus, inside the zone
/// tolerance of 1e-5: the torus, not proved. Moved 1e-2, it is 1e-3 from every circle, a
/// hundred times the zone tolerance: no torus. Within a tolerance that covers the first move,
/// `analytic_of_form` too gives the torus, not proved.
#[test]
fn a_form_near_a_torus_is_one_only_within_the_zone_tolerance() {
    let k = Kernel::default();
    let centre = Vec3::new(5.0, -5.0, 100.0);
    let moved = |d: f64| {
        let mut meridian = arc(10.0, 0.0, 2.0);
        meridian[1].0 += d;
        revolve(centre, &meridian, 2)
    };
    let loose = analytic_of_form(&k, &moved(1e-6), 1e-4).unwrap().unwrap();
    assert!(
        !loose.exact && matches!(loose.implicit, Implicit::Torus { .. }),
        "{loose:?}"
    );
    let form = moved(1e-6);
    let domain = form.natural_uv_domain();
    let near = found_over(&k, form, &domain);
    let Some(((_, _, major, minor, false), false)) = near else {
        panic!("moved 1e-6: {near:?}");
    };
    assert!(
        (major - 10.0).abs() <= 1e-5 && (minor - 2.0).abs() <= 1e-5,
        "{near:?}"
    );
    let form = moved(1e-2);
    let domain = form.natural_uv_domain();
    let far = found_over(&k, form, &domain);
    assert!(far.is_none(), "moved 1e-2: {far:?}");
}

#[test]
fn a_nearly_straight_arc_is_read_where_it_carries_on() {
    // tangency-labs/solidcraft#41154: a barrel's wall whose meridian is an arc 0.00002 mm off its
    // chord from (rho, h) = (18.760948, 0) to (18.36179, 6.097183), a circle of radius some 223 m
    // whose centre is past the axis. The polygon (p0, p1, p2) with p1 at `t` from the chord's
    // middle, square to the chord and away from the axis, and the middle weight
    // a / sqrt(a^2 + t^2), a the half chord, is the arc of the circle centred a^2 / t from the
    // middle on the other side, of radius (a / t) sqrt(a^2 + t^2): it passes p0 and p2 square to
    // the polygon's legs there, and its sagitta is about t / 2.
    let k = Kernel::default();
    let ((r0, h0), (r2, h2)) = ((18.760_948_f64, 0.0_f64), (18.361_79_f64, 6.097_183_f64));
    let t = 4.2e-5_f64;
    let (dr, dh) = (r2 - r0, h2 - h0);
    let a = 0.5 * (dr * dr + dh * dh).sqrt();
    let (along, out) = (
        (dr / (2.0 * a), dh / (2.0 * a)),
        (dh / (2.0 * a), -dr / (2.0 * a)),
    );
    let middle = (0.5 * (r0 + r2), 0.5 * (h0 + h2));
    let p1 = (middle.0 + out.0 * t, middle.1 + out.1 * t);
    let weight = a / (a * a + t * t).sqrt();
    let origin = Vec3::new(5.0, -5.0, 100.0);
    let form = revolve(
        origin,
        &[(r0, h0, 1.0), (p1.0, p1.1, weight), (r2, h2, 1.0)],
        2,
    );
    let read = revolved_arc_of(&k, &Surface::new(SurfaceKind::BSpline(form)), 0.0).unwrap();
    let Some(arc @ Implicit::Torus { major, .. }) = read else {
        panic!("not read as an arc: {read:?}");
    };
    assert!(major < 0.0, "{arc:?}");
    // The circle's points on the wall and carried on 1.4 and 2.8 mm past each end, on both
    // sides of the quarter turn: the read arc holds them to a tenth of the 1e-7 mm an arc carried
    // on is held to (the offset's `stays_on`). Read about the axis, it missed them by more.
    let (x, y, z) = tilted();
    let (off, radius) = (a * a / t, (a / t) * (a * a + t * t).sqrt());
    let centre = (middle.0 - out.0 * off, middle.1 - out.1 * off);
    let half = det::atan2(a, off);
    for turn in [
        -half - 2.8 / radius,
        -half - 1.4 / radius,
        -half,
        0.0,
        half,
        half + 1.4 / radius,
        half + 2.8 / radius,
    ] {
        let (s, c) = det::sin_cos(turn);
        let rho = centre.0 + radius * (out.0 * c + along.0 * s);
        let h = centre.1 + radius * (out.1 * c + along.1 * s);
        for p in [origin + x * rho + z * h, origin + y * rho + z * h] {
            let missed = arc.distance(p).abs();
            assert!(missed <= 1e-8, "{missed} at {turn}: {arc:?}");
        }
    }
}

#[test]
fn a_flat_form_is_its_plane() {
    let k = Kernel::default();
    // a cone of half-angle 90 degrees: an annulus in the plane square to the axis
    let origin = Vec3::new(3.0, 4.0, 5.0);
    let form = revolve(origin, &[(2.0, 0.0, 1.0), (6.0, 0.0, 1.0)], 1);
    let r = analytic_of_form(&k, &form, 1e-6).unwrap().unwrap();
    let Implicit::Plane { origin: o, normal } = r.implicit else {
        panic!("not a plane: {r:?}");
    };
    let (_, _, z) = tilted();
    assert!(
        r.exact && axis_along(normal) && (o - origin).dot(z).abs() <= 1e-9,
        "{r:?}"
    );
}

#[test]
fn a_form_off_its_cylinder_is_one_only_within_a_tolerance_covering_the_move() {
    let k = Kernel::default();
    // the cylinder's middle meridian row moved 1e-5 outwards: a degree 2 meridian whose middle
    // control point bulges, so the surface leaves the cylinder by about half that
    let bulge = 1e-5;
    let form = revolve(
        Vec3::new(0.0, 0.0, 0.0),
        &[(5.0, 0.0, 1.0), (5.0 + bulge, 4.0, 1.0), (5.0, 8.0, 1.0)],
        2,
    );
    let loose = analytic_of_form(&k, &form, 1e-4).unwrap().unwrap();
    assert!(
        !loose.exact && matches!(loose.implicit, Implicit::Cone { .. }),
        "{loose:?}"
    );
    // tighter than the bulge, it is no cylinder (a gently curved meridian may still be a
    // circle's arc to within it, a torus)
    let tight = analytic_of_form(&k, &form, 1e-7).unwrap();
    assert!(
        !matches!(
            tight.as_ref().map(|r| r.implicit),
            Some(Implicit::Cone { .. })
        ),
        "{tight:?}"
    );
}

#[test]
fn a_free_form_is_not_recognised() {
    let k = Kernel::default();
    // a meridian that is no line, circle or cone: a cubic wiggle
    let form = revolve(
        Vec3::new(0.0, 0.0, 0.0),
        &[
            (5.0, 0.0, 1.0),
            (7.0, 2.0, 1.0),
            (3.0, 5.0, 1.0),
            (6.0, 8.0, 1.0),
        ],
        3,
    );
    assert!(analytic_of_form(&k, &form, 1e-3).unwrap().is_none());
}

#[test]
fn an_extruded_non_circular_profile_is_no_torus_at_any_rotation() {
    // #30527: a cubic Bezier profile (not a circle, curvature 1.8e-3 1/mm at its middle)
    // extruded 100 mm and turned about z came back an exact torus of major radius 1e15 to
    // 1e17 at some rotations and not at others, though a rigid motion changes what a surface
    // is. It is none of the five kinds at every rotation.
    let k = Kernel::default();
    let profile = [[0.0, 0.0], [10.0, 30.0], [5.0, 60.0], [20.0, 90.0]];
    for degrees in [0.0_f64, 91.0, 181.0, 268.0] {
        let (s, c) = det::sin_cos(degrees.to_radians());
        let rows: Vec<Vec<CPoint>> = [0.0, 100.0]
            .iter()
            .map(|&x| {
                profile
                    .iter()
                    .map(|&[y, z]| CPoint::new(x * c - y * s, x * s + y * c, z, 1.0))
                    .collect()
            })
            .collect();
        let nurb = solidcore::nurbs::srf_basic::Surface::new(
            rows,
            1,
            3,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let form = BSplineSurface::from_nurb(nurb, true);
        let r = analytic_of_form(&k, &form, 0.0).unwrap();
        assert!(
            r.is_none(),
            "turned {degrees}°: recognised as {:?}",
            r.map(|r| r.implicit)
        );
    }
}
