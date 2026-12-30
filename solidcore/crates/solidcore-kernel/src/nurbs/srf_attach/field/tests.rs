//! The neighbour fields: an iso line's rows are the surface's own one-sided partials, each
//! analytic field stays on its surface to second order, and each on-surface predicate tells a
//! curve on the surface from one 1e-6 off it. The neighbour's quantities: a plane's normal, the
//! way into a face, a cone's apex, and a sampled station by the chain rule, with a pcurve whose
//! parameter is not the edge's.

use super::*;
use crate::math::det;

/// A curve through homogeneous control points `(p w, w)`.
fn rat(pts: &[([f64; 3], f64)], p: usize, knots: &[f64]) -> Curve {
    let cpts = pts
        .iter()
        .map(|(c, w)| CPoint::new(c[0] * w, c[1] * w, c[2] * w, *w))
        .collect();
    Curve::new(cpts, p, knots.to_vec()).unwrap()
}

/// `c` moved by `d`.
fn moved(c: &Curve, d: Vec3) -> Curve {
    map_pts(&homog(c).unwrap(), |p| {
        CPoint::new(p.x + p.w * d.x, p.y + p.w * d.y, p.z + p.w * d.z, p.w)
    })
    .unwrap()
}

/// `(value, derivative)` of an explicit curve at `s`, homogeneous.
fn at(c: &Curve, s: f64) -> (CPoint, CPoint) {
    let (_, hi) = c.param_bounds();
    let side = if s >= hi { Side::Right } else { Side::Left };
    let d = c.derivs_at_knot(s, side, 1).unwrap();
    (d[0], d[1])
}

/// The Euclidean `N, N_u, N_uu, N_us` of a field at `s`, by the quotient rule.
fn euclid(f: &CrossField, s: f64) -> [Vec3; 4] {
    let (a, a_s) = at(&f.e, s);
    let (b, b_s) = at(f.n_u.as_ref().unwrap(), s);
    let (c, _) = at(f.n_uu.as_ref().unwrap(), s);
    let (bs, _) = at(f.n_us.as_ref().unwrap(), s);
    // the field's N_us is the hodograph of its N_u
    assert!((xyz(bs) - xyz(b_s)).length() <= 1e-9 * (1.0 + xyz(b_s).length()));
    let w = a.w;
    let n = xyz(a) / w;
    let ns = (xyz(a_s) - n * a_s.w) / w;
    let nu = (xyz(b) - n * b.w) / w;
    let nuu = (xyz(c) - nu * (2.0 * b.w) - n * c.w) / w;
    let nus = (xyz(bs) - n * bs.w - ns * b.w - nu * a_s.w) / w;
    [n, nu, nuu, nus]
}

fn close(a: Vec3, b: Vec3, scale: f64) -> bool {
    (a - b).length() <= 1e-11 * scale
}

/// Checks an iso field of `s` at `value` (across u) against `s`'s own partials there, from the
/// face's side, at 21 parameters of `range`. Returns `N_uu` at the middle.
fn check_iso(s: &Surface, value: f64, range: [f64; 2], sense: Sense) -> Vec3 {
    let f = iso(s, Direction::U, value, range, 1e-9, sense, 2, None).unwrap();
    assert_eq!(f.kind, FieldKind::Iso);
    let ufl = match sense {
        Sense::Natural => Side::Left,
        Sense::Reversed => Side::Right,
    };
    let sg = sense.factor();
    let mut mid = Vec3::ZERO;
    for k in 0..=20 {
        let v = range[0] + (range[1] - range[0]) * f64::from(k) / 20.0;
        let vfl = if v >= range[1] {
            Side::Right
        } else {
            Side::Left
        };
        let d = s.derivs(value, v, ufl, vfl, false, 2, 1).unwrap();
        let [n, nu, nuu, nus] = euclid(&f, v);
        let scale = 1.0 + d[0][0].length() + d[1][0].length() + d[2][0].length();
        assert!(close(n, d[0][0], scale), "point at v = {v}");
        assert!(
            close(nu, d[1][0] * sg, scale),
            "N_u at v = {v}: {nu:?} {:?}",
            d[1][0]
        );
        assert!(
            close(nuu, d[2][0], scale),
            "N_uu at v = {v}: {nuu:?} {:?}",
            d[2][0]
        );
        assert!(
            close(nus, d[1][1] * sg, scale),
            "N_us at v = {v}: {nus:?} {:?}",
            d[1][1]
        );
        if k == 10 {
            mid = nuu;
        }
    }
    mid
}

/// The iso rows of a rational cylinder patch (a half circle of two quarter arcs, along a line)
/// and of a polynomial bicubic with a double knot across are the surfaces' own partials, to
/// rounding, at a knot and between knots; at the double knot the two sides' second derivatives
/// differ, and each side gets its own.
#[test]
fn iso_rows_are_the_surface_s_one_sided_partials() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let arc = [
        ([2.0, 0.0], 1.0),
        ([2.0, 2.0], w),
        ([0.0, 2.0], 1.0),
        ([-2.0, 2.0], w),
        ([-2.0, 0.0], 1.0),
    ];
    let net: Vec<Vec<CPoint>> = arc
        .iter()
        .map(|(c, wt)| {
            [0.0, 3.0]
                .iter()
                .map(|z| CPoint::new(c[0] * wt, c[1] * wt, z * wt, *wt))
                .collect()
        })
        .collect();
    let cyl = Surface::new(
        net,
        2,
        1,
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    for value in [0.0, 0.3, 0.5] {
        check_iso(&cyl, value, [0.0, 1.0], Sense::Natural);
    }
    for value in [0.3, 0.5, 1.0] {
        check_iso(&cyl, value, [0.2, 0.9], Sense::Reversed);
    }

    let net: Vec<Vec<CPoint>> = (0..6)
        .map(|i| {
            (0..5)
                .map(|j| {
                    let (x, y) = (f64::from(i), f64::from(j));
                    let z = det::sin(0.7 * x + 0.3 * y) + 0.2 * x * y - 0.1 * y * y;
                    CPoint::from_point(Vec3::new(x + 0.1 * y * y, y - 0.05 * x * x, z))
                })
                .collect()
        })
        .collect();
    let bicubic = Surface::new(
        net,
        3,
        3,
        vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.4, 1.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    check_iso(&bicubic, 0.7, [0.0, 1.0], Sense::Natural);
    let right = check_iso(&bicubic, 0.4, [0.1, 0.8], Sense::Natural);
    let left = check_iso(&bicubic, 0.4, [0.1, 0.8], Sense::Reversed);
    assert!((right - left).length() > 1e-3, "{right:?} {left:?}");
}

/// A line and a range read a hair beside the surface's knots are on them, so the field is bit for
/// bit the one read on the knots, at every size of the surface; read further off than the
/// tolerance they stay, and the field keeps its short span.
#[test]
fn an_iso_line_a_hair_beside_a_knot_is_on_it() {
    for size in [1.0, 13.0, 500.0] {
        let net: Vec<Vec<CPoint>> = (0..5)
            .map(|i| {
                (0..5)
                    .map(|j| {
                        let (x, y) = (f64::from(i), f64::from(j));
                        CPoint::from_point(Vec3::new(x, y, 0.1 * x * y * (4.0 - x)) * size)
                    })
                    .collect()
            })
            .collect();
        let knots = || vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let s = Surface::new(net, 2, 2, knots(), knots()).unwrap();
        let tol = 1e-6;
        // the surface's speed is at most 8 sizes a unit across and along, so a place this far
        // beside a knot is within the tolerance of it, and one a thousand times as far is not
        let hair = tol / (20.0 * size);
        for sense in [Sense::Natural, Sense::Reversed] {
            let at = |value: f64, from: f64| {
                iso(&s, Direction::U, value, [from, 1.0], tol, sense, 2, None).unwrap()
            };
            let on = at(0.5, 0.5);
            for off in [-hair, hair] {
                let near = at(0.5 + off, 0.5 + off);
                assert_eq!(format!("{near:?}"), format!("{on:?}"), "size {size}");
                let far = at(0.5, 0.5 + 1e3 * off);
                assert_eq!(far.e.param_bounds().0, 0.5 + 1e3 * off);
            }
        }
    }
}

/// A truncated Taylor polynomial in `u`: `c0 + c1 u + c2 u^2`.
#[derive(Clone, Copy, Debug)]
struct J([f64; 3]);

impl std::ops::Add for J {
    type Output = J;
    fn add(self, o: J) -> J {
        J([self.0[0] + o.0[0], self.0[1] + o.0[1], self.0[2] + o.0[2]])
    }
}

impl std::ops::Sub for J {
    type Output = J;
    fn sub(self, o: J) -> J {
        J([self.0[0] - o.0[0], self.0[1] - o.0[1], self.0[2] - o.0[2]])
    }
}

impl std::ops::Mul for J {
    type Output = J;
    fn mul(self, o: J) -> J {
        let (a, b) = (self.0, o.0);
        J([
            a[0] * b[0],
            a[0] * b[1] + a[1] * b[0],
            a[0] * b[2] + a[1] * b[1] + a[2] * b[0],
        ])
    }
}

fn k(c: f64) -> J {
    J([c, 0.0, 0.0])
}

/// `N(s, 0) + u N_u + u^2 / 2 N_uu`, a coordinate at a time, less `c`.
fn taylor(f: &CrossField, s: f64, c: Vec3) -> [J; 3] {
    let [n, nu, nuu, _] = euclid(f, s);
    let q = n - c;
    [
        J([q.x, nu.x, nuu.x / 2.0]),
        J([q.y, nu.y, nuu.y / 2.0]),
        J([q.z, nu.z, nuu.z / 2.0]),
    ]
}

fn dot(a: [J; 3], b: Vec3) -> J {
    a[0] * k(b.x) + a[1] * k(b.y) + a[2] * k(b.z)
}

fn sq(a: [J; 3]) -> J {
    a[0] * a[0] + a[1] * a[1] + a[2] * a[2]
}

/// Asserts that the implicit equation `g` of a surface vanishes with its first two
/// derivatives in `u` along the field, at 11 parameters.
fn stays_on(f: &CrossField, g: impl Fn(f64) -> J, scale: f64) {
    let (a, b) = f.e.param_bounds();
    for i in 0..=10 {
        let s = a + (b - a) * f64::from(i) / 10.0;
        let j = g(s);
        for (order, c) in j.0.iter().enumerate() {
            assert!(c.abs() <= 1e-10 * scale, "order {order} at s = {s}: {c}");
        }
    }
}

/// Each analytic field (plane, cylinder, cone, sphere, torus) stays on its surface to second
/// order along a curve on it; each on-surface predicate takes the curve and refuses it moved
/// 1e-6 off; on the sphere `N_u` is square to the curve.
#[test]
fn analytic_fields_stay_on_their_surfaces_to_second_order() {
    let off = Vec3::new(0.6, -0.48, 0.64) * 1e-6;
    let w = std::f64::consts::FRAC_1_SQRT_2;

    // plane z = 0.3 x + 0.1 y + 1 under a cubic
    let n = Vec3::new(0.3, 0.1, -1.0);
    let o = Vec3::new(0.0, 0.0, 1.0);
    let z = |x: f64, y: f64| 0.3 * x + 0.1 * y + 1.0;
    let e = rat(
        &[
            ([0.0, 0.0, z(0.0, 0.0)], 1.0),
            ([1.0, 2.0, z(1.0, 2.0)], 1.0),
            ([2.0, 1.0, z(2.0, 1.0)], 1.0),
            ([3.0, 3.0, z(3.0, 3.0)], 1.0),
        ],
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    assert!(on_plane(&e, o, n).unwrap());
    assert!(!on_plane(&moved(&e, off), o, n).unwrap());
    let f = plane(&e, n, Sense::Natural, 2).unwrap();
    stays_on(&f, |s| dot(taylor(&f, s, o), n), 10.0);

    // cylinder of axis z and radius 2, cut by the plane z = x / 2: an ellipse
    let e = rat(
        &[
            ([2.0, 0.0, 1.0], 1.0),
            ([2.0, 2.0, 1.0], w),
            ([0.0, 2.0, 0.0], 1.0),
        ],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    let (c, a) = (Vec3::ZERO, Vec3::Z);
    assert!(on_cylinder(&e, c, a, 2.0).unwrap());
    assert!(!on_cylinder(&moved(&e, off), c, a, 2.0).unwrap());
    assert!(ruling_crosses(&e, Ruling::Axis(a), None).unwrap());
    let f = ruled(&e, Ruling::Axis(a), Sense::Natural, 2).unwrap();
    stays_on(
        &f,
        |s| {
            let q = taylor(&f, s, c);
            sq(q) - dot(q, a) * dot(q, a) - k(4.0)
        },
        10.0,
    );

    // cone of apex 0, axis z, half angle 30 degrees: a circle's numerators under other weights
    let t = det::sin(30f64.to_radians()) / det::cos(30f64.to_radians());
    let e = Curve::new(
        vec![
            CPoint::new(t, 0.0, 1.0, 1.0),
            CPoint::new(t * w, t * w, w, 0.6),
            CPoint::new(0.0, t, 1.0, 1.4),
        ],
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let half = 30f64.to_radians();
    assert!(on_cone(&e, c, a, half).unwrap());
    assert!(!on_cone(&moved(&e, off), c, a, half).unwrap());
    assert!(ruling_crosses(&e, Ruling::Apex(c), None).unwrap());
    let f = ruled(&e, Ruling::Apex(c), Sense::Natural, 2).unwrap();
    let c2 = det::cos(half) * det::cos(half);
    stays_on(
        &f,
        |s| {
            let q = taylor(&f, s, c);
            dot(q, a) * dot(q, a) - sq(q) * k(c2)
        },
        10.0,
    );

    // sphere of centre (1, 2, 3) and radius 2: a great circle turned off the axes
    let (sn, cs) = (det::sin(0.7), det::cos(0.7));
    let turn = |p: [f64; 3]| [p[0], cs * p[1] - sn * p[2], sn * p[1] + cs * p[2]];
    let centre = Vec3::new(1.0, 2.0, 3.0);
    let at_c = |p: [f64; 3]| {
        let q = turn(p);
        [q[0] + centre.x, q[1] + centre.y, q[2] + centre.z]
    };
    let e = rat(
        &[
            (at_c([2.0, 0.0, 0.0]), 1.0),
            (at_c([2.0, 2.0, 0.0]), w),
            (at_c([0.0, 2.0, 0.0]), 1.0),
        ],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    assert!(on_sphere(&e, centre, 2.0).unwrap());
    assert!(!on_sphere(&moved(&e, off), centre, 2.0).unwrap());
    let f = sphere(&e, centre, Sense::Natural, 2).unwrap();
    stays_on(&f, |s| sq(taylor(&f, s, centre)) - k(4.0), 10.0);
    for i in 0..=10 {
        let s = f64::from(i) / 10.0;
        let [_, nu, _, _] = euclid(&f, s);
        let (p, d) = at(&f.e, s);
        let tangent = (xyz(d) - xyz(p) / p.w * d.w) / p.w;
        let sin = nu.cross(tangent).length() / (nu.length() * tangent.length());
        assert!(sin > 0.999, "N_u along E' at s = {s}: sin = {sin}");
    }

    // torus of radii 3 and 1 about z: a meridian quarter turned 25 degrees about the axis
    let (sn, cs) = (det::sin(25f64.to_radians()), det::cos(25f64.to_radians()));
    let spin = |p: [f64; 3]| [cs * p[0] - sn * p[1], sn * p[0] + cs * p[1], p[2]];
    let e = rat(
        &[
            (spin([4.0, 0.0, 0.0]), 1.0),
            (spin([4.0, 0.0, 1.0]), w),
            (spin([3.0, 0.0, 1.0]), 1.0),
        ],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    assert!(on_torus(&e, c, a, 3.0, 1.0).unwrap());
    assert!(!on_torus(&moved(&e, off), c, a, 3.0, 1.0).unwrap());
    assert!(crosses_parallels(&e, c, a, None).unwrap());
    let f = revolution(&e, c, a, Sense::Natural, 2).unwrap();
    stays_on(
        &f,
        |s| {
            let q = taylor(&f, s, c);
            let g = sq(q) + k(8.0);
            g * g - k(36.0) * (sq(q) - dot(q, a) * dot(q, a))
        },
        1000.0,
    );
}

#[test]
fn the_neighbours_quantities_are_its_own() {
    assert_eq!(plane_normal(Vec3::X, Vec3::Y), Vec3::Z);
    // the face left of a loop running along +u in its (u, v): into it is +v
    assert_eq!(
        into_face(Vec3::X, Vec3::Y, [2.0, 0.0], true),
        Vec3::new(0.0, 2.0, 0.0)
    );
    assert_eq!(
        into_face(Vec3::X, Vec3::Y, [2.0, 0.0], false),
        Vec3::new(0.0, -2.0, 0.0)
    );
    // radius 2 + 0.5 h: 0 at h = -4
    assert_eq!(
        cone_apex(Vec3::ZERO, Vec3::Z, 2.0, 0.5),
        Some(Vec3::new(0.0, 0.0, -4.0))
    );
    assert_eq!(cone_apex(Vec3::ZERO, Vec3::Z, 2.0, 0.0), None);
}

/// The face `S(u, v) = (u, v, u^2 + u v)` across the pcurve `c(r) = (r, r^2)`, with the edge's
/// parameter `s` and `r = s^2 + s`: the station's `N_u` and `N_uu` are the face's
/// parametrisation `N(s, u) = S(c(r(s)) + u d(s))` differentiated in `u`, and its `N_us` the
/// derivative of its `N_u` along the edge.
#[test]
fn a_station_is_the_faces_parametrisation_across_the_pcurve() {
    let surf = |u: f64, v: f64| Vec3::new(u, v, u * u + u * v);
    let partials = |u: f64, v: f64| {
        [
            Vec3::new(1.0, 0.0, 2.0 * u + v),
            Vec3::new(0.0, 1.0, u),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::ZERO,
        ]
    };
    let at = |s: f64, forward: bool| {
        let r = s * s + s;
        station(
            s,
            partials(r, r * r),
            [1.0, 2.0 * r],
            [0.0, 2.0],
            [2.0 * s + 1.0, 2.0],
            forward,
        )
    };
    for forward in [true, false] {
        let s = 0.4;
        let st = at(s, forward);
        // N(s, u) directly
        let r = s * s + s;
        let rd = 2.0 * s + 1.0;
        let (a, b) = (rd, 2.0 * r * rd);
        // `E'`, and `N_u` a quarter turn of it in the face's tangent plane, towards the face
        let e = Vec3::new(a, b, (2.0 * r + r * r) * a + r * b);
        assert!(st.n_u.dot(e).abs() <= 1e-12 * e.dot(e), "{forward}");
        assert!((st.n_u.length() - e.length()).abs() <= 1e-12 * e.length());
        let left = if forward { [-b, a] } else { [b, -a] };
        assert!(st.n_u.x * left[0] + st.n_u.y * left[1] > 0.0, "{forward}");
        // the face's `x` and `y` are its parameters, so `N_u`'s are the direction `d`
        let d = [st.n_u.x, st.n_u.y];
        let n = |u: f64| surf(r + u * d[0], r * r + u * d[1]);
        let h = 1e-4;
        let nu = (n(h) - n(-h)) / (2.0 * h);
        let nuu = (n(h) - n(0.0) * 2.0 + n(-h)) / (h * h);
        assert!(
            (st.n_u - nu).length() <= 1e-7,
            "{forward}: {:?} {nu:?}",
            st.n_u
        );
        assert!(
            (st.n_uu - nuu).length() <= 1e-5,
            "{forward}: {:?} {nuu:?}",
            st.n_uu
        );
        let k = 1e-5;
        let nus = (at(s + k, forward).n_u - at(s - k, forward).n_u) / (2.0 * k);
        assert!(
            (st.n_us - nus).length() <= 1e-6,
            "{forward}: {:?} {nus:?}",
            st.n_us
        );
    }
}
