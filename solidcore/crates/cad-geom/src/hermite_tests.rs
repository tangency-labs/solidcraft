use cad_values::{Vec2, Vec3};

use super::{arriving_along, blend_bezier, hermite_bezier, unit_speed_derivatives};
use crate::profile::binom;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
    (a - b).len() <= tol * (1.0 + b.len())
}

/// Derivatives 1..=k of the Bézier over `c` at its start (`at_end` false) or its end: the
/// endpoint identity `P⁽ʲ⁾(0) = n!/(n − j)! · Σᵢ (−1)^(j−i) C(j,i) cᵢ`, and at 1 the same over
/// the controls read backwards with `(−1)^i`.
fn bezier_end(c: &[Vec3], k: usize, at_end: bool) -> Vec<Vec3> {
    let n = c.len() - 1;
    (1..=k)
        .map(|j| {
            let falling = (0..j).fold(1.0, |acc, i| acc * (n - i) as f64);
            let sum = (0..=j).fold(Vec3::ZERO, |acc, i| {
                let (p, sign) = if at_end {
                    (c[n - i], if i % 2 == 0 { 1.0 } else { -1.0 })
                } else {
                    (c[i], if (j - i) % 2 == 0 { 1.0 } else { -1.0 })
                };
                acc + p * (sign * binom(j, i))
            });
            sum * falling
        })
        .collect()
}

/// The helix `(a cos t, a sin t, b t)` and its derivatives 1..=4 at `t`:
/// `(−a sin, a cos, b)`, `(−a cos, −a sin, 0)`, `(a sin, −a cos, 0)`, `(a cos, a sin, 0)`.
fn helix(a: f64, b: f64, t: f64) -> (Vec3, [Vec3; 4]) {
    let (s, c) = (crate::det::sin(t), crate::det::cos(t));
    (
        Vec3::new(a * c, a * s, b * t),
        [
            Vec3::new(-a * s, a * c, b),
            Vec3::new(-a * c, -a * s, 0.0),
            Vec3::new(a * s, -a * c, 0.0),
            Vec3::new(a * c, a * s, 0.0),
        ],
    )
}

fn cube(x: f64) -> f64 {
    x * x * x
}

/// Curvature `|r'×r''|/|r'|³` and torsion `(r'×r'')·r'''/|r'×r''|²` from a curve's first three
/// derivatives in any parameter.
fn curvature_torsion(d: &[Vec3]) -> (f64, f64) {
    let b = d[0].cross(d[1]);
    (b.len() / cube(d[0].len()), b.dot(d[2]) / b.dot(b))
}

#[test]
fn hermite_bezier_meets_space_derivative_data_at_both_ends() {
    let (p0, p1) = (Vec3::new(1.0, -2.0, 0.5), Vec3::new(9.0, 3.0, -4.0));
    let d0 = [
        Vec3::new(3.0, 1.0, 2.0),
        Vec3::new(-1.0, 4.0, 0.0),
        Vec3::new(2.0, 2.0, -7.0),
        Vec3::new(0.5, -3.0, 1.0),
    ];
    let d1 = [
        Vec3::new(-2.0, 5.0, 1.0),
        Vec3::new(6.0, 0.0, 3.0),
        Vec3::new(-4.0, 1.0, 2.0),
        Vec3::new(1.0, 1.0, 1.0),
    ];
    for k in 1..=4 {
        let c = hermite_bezier(p0, p1, &d0[..k], &d1[..k]).unwrap();
        assert_eq!(c.len(), 2 * k + 2, "degree 2k + 1");
        assert_eq!((c[0], c[c.len() - 1]), (p0, p1));
        for (got, want) in bezier_end(&c, k, false).iter().zip(&d0) {
            assert!(
                close(*got, *want, 1e-9),
                "start, k = {k}: {got} against {want}"
            );
        }
        for (got, want) in bezier_end(&c, k, true).iter().zip(&d1) {
            assert!(
                close(*got, *want, 1e-9),
                "end, k = {k}: {got} against {want}"
            );
        }
    }
    assert!(
        hermite_bezier(p0, p1, &d0[..2], &d1[..1]).is_none(),
        "the ends must agree on the order"
    );
    assert!(
        hermite_bezier(p0, p1, &[Vec3::ZERO; 5], &[Vec3::ZERO; 5]).is_none(),
        "order above G4"
    );
    // The plane's construction is the same function.
    let c2 = hermite_bezier(
        Vec2::ZERO,
        Vec2::new(3.0, 0.0),
        &[Vec2::new(1.0, 1.0)],
        &[Vec2::new(1.0, -1.0)],
    )
    .unwrap();
    assert_eq!(
        c2,
        vec![
            Vec2::ZERO,
            Vec2::new(1.0 / 3.0, 1.0 / 3.0),
            Vec2::new(3.0 - 1.0 / 3.0, 1.0 / 3.0),
            Vec2::new(3.0, 0.0)
        ]
    );
}

/// The helix has the constant speed `c = √(a² + b²)`, so its derivatives along its arc length are
/// its own divided by `cʲ`: `T = h'/c`, `κN = h''/c²` (κ = a/c²), `h'''/c³ = −κ²T + κτB` with
/// τ = b/c², and `h''''/c⁴`.
#[test]
fn unit_speed_derivatives_of_a_helix_are_its_frenet_terms() {
    let (a, b): (f64, f64) = (3.0, 1.5);
    let c = (a * a + b * b).sqrt();
    for t in [0.0, 0.7, 2.0] {
        let (_, d) = helix(a, b, t);
        let e = unit_speed_derivatives(&d).unwrap();
        for (j, (got, want)) in e.iter().zip(&d).enumerate() {
            let want = *want * (1.0 / (0..=j).fold(1.0, |acc, _| acc * c));
            assert!(
                close(*got, want, 1e-13),
                "order {}: {got} against {want}",
                j + 1
            );
        }
        let (kappa, tau) = curvature_torsion(&e);
        assert!((kappa - a / (c * c)).abs() < 1e-14 && (tau - b / (c * c)).abs() < 1e-14);
    }
}

/// The same helix read in the parameter `u` with `t = u²`: by the chain rule at `u = 1`,
/// `r' = 2h'`, `r'' = 2h' + 4h''`, `r''' = 12h'' + 8h'''`, `r'''' = 12h'' + 48h''' + 16h''''`.
/// Its arc-length derivatives are the helix's: they do not depend on the parameter.
#[test]
fn unit_speed_derivatives_do_not_depend_on_the_parameter() {
    let (a, b) = (2.0, -0.75);
    let (_, [h1, h2, h3, h4]) = helix(a, b, 1.0);
    let r = [
        h1 * 2.0,
        h1 * 2.0 + h2 * 4.0,
        h2 * 12.0 + h3 * 8.0,
        h2 * 12.0 + h3 * 48.0 + h4 * 16.0,
    ];
    let want = unit_speed_derivatives(&[h1, h2, h3, h4]).unwrap();
    for k in 1..=4 {
        let got = unit_speed_derivatives(&r[..k]).unwrap();
        for (g, w) in got.iter().zip(&want) {
            assert!(close(*g, *w, 1e-12), "k = {k}: {g} against {w}");
        }
    }
    assert!(
        unit_speed_derivatives(&[Vec3::ZERO, h2]).is_none(),
        "no tangent"
    );
    assert!(unit_speed_derivatives::<Vec3>(&[]).is_none());
    assert!(unit_speed_derivatives(&[h1; 5]).is_none(), "above G4");
    assert!(unit_speed_derivatives(&[Vec3::new(f64::NAN, 0.0, 0.0)]).is_none());
}

/// At G1 the blend is the cubic `p0, p0 + T₀L/3, p1 − T₁L/3, p1`, whatever the derivatives'
/// lengths; reading a curve backwards (`flip`) turns its tangent round.
#[test]
fn blend_bezier_at_g1_is_the_third_of_the_chord_cubic() {
    let (p0, p1) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 5.0, 5.0));
    let l = 150f64.sqrt();
    let c = blend_bezier(
        p0,
        &[Vec3::new(7.0, 0.0, 0.0)],
        false,
        p1,
        &[Vec3::new(0.0, 0.0, 2.0)],
        false,
    )
    .unwrap();
    let want = [
        p0,
        p0 + Vec3::new(l / 3.0, 0.0, 0.0),
        p1 - Vec3::new(0.0, 0.0, l / 3.0),
        p1,
    ];
    for (g, w) in c.iter().zip(&want) {
        assert!(close(*g, *w, 1e-14), "{g} against {w}");
    }
    let flipped = blend_bezier(
        p0,
        &[Vec3::new(-7.0, 0.0, 0.0)],
        true,
        p1,
        &[Vec3::new(0.0, 0.0, -2.0)],
        true,
    )
    .unwrap();
    for (g, w) in flipped.iter().zip(&want) {
        assert!(close(*g, *w, 1e-14), "{g} against {w}");
    }
    assert!(
        blend_bezier(p0, &[Vec3::X], false, p0, &[Vec3::X], false).is_none(),
        "ends at one place"
    );
    assert!(
        blend_bezier(p0, &[Vec3::X], false, p1, &[Vec3::X, Vec3::Y], false).is_none(),
        "orders differ"
    );
}

/// A G2/G3/G4 blend from the end of a right-handed helix (κ = a/c², τ = b/c²) to the start of a
/// left-handed one elsewhere (κ = a₂/c₂², τ = −b₂/c₂²): at each joint the blend's arc-length
/// derivatives are the helix's, so its curvature and torsion there are the helix's.
#[test]
fn blend_bezier_meets_curvature_and_torsion_of_both_curves() {
    let (a, b, a2, b2) = (3.0, 1.0, 1.5, 2.0);
    let (q0, d0) = helix(a, b, 1.0);
    let (q1, d1) = helix(a2, -b2, 0.0);
    let shift = Vec3::new(12.0, -4.0, 9.0);
    let q1 = q1 + shift;
    let (c, c2) = (a * a + b * b, a2 * a2 + b2 * b2);
    for k in 2..=4 {
        let ctrl = blend_bezier(q0, &d0[..k], false, q1, &d1[..k], false).unwrap();
        assert_eq!(ctrl.len(), 2 * k + 2);
        for (at_end, d) in [(false, &d0), (true, &d1)] {
            let got = unit_speed_derivatives(&bezier_end(&ctrl, k, at_end)).unwrap();
            let want = unit_speed_derivatives(&d[..k]).unwrap();
            for (g, w) in got.iter().zip(&want) {
                assert!(
                    close(*g, *w, 1e-9),
                    "k = {k}, end {at_end}: {g} against {w}"
                );
            }
        }
        let [s1, s2] = [bezier_end(&ctrl, 2, false), bezier_end(&ctrl, 2, true)]
            .map(|d| d[0].cross(d[1]).len() / cube(d[0].len()));
        assert!(
            (s1 - a / c).abs() < 1e-9 && (s2 - a2 / c2).abs() < 1e-9,
            "κ at the ends, k = {k}: {s1}, {s2}"
        );
        if k >= 3 {
            let (kappa0, tau0) = curvature_torsion(&bezier_end(&ctrl, 3, false));
            let (kappa1, tau1) = curvature_torsion(&bezier_end(&ctrl, 3, true));
            assert!(
                (kappa0 - a / c).abs() < 1e-9 && (tau0 - b / c).abs() < 1e-9,
                "start: κ {kappa0}, τ {tau0}"
            );
            assert!(
                (kappa1 - a2 / c2).abs() < 1e-9 && (tau1 + b2 / c2).abs() < 1e-9,
                "end: κ {kappa1}, τ {tau1}"
            );
        }
    }
}

/// A G4 blend between two lines along +Y with a 1 mm gap along X is made about each end, so it
/// does not depend on where it is: far from the origin (x = 500000000.1) its control points
/// still leave each end straight along +Y with no X in any derivative to the fourth (made over
/// the absolute coordinates, the fourth X derivative was about −3.6e-4 there), and its Y
/// derivatives are the ones it has at the origin.
#[test]
fn blend_bezier_does_not_depend_on_where_it_is() {
    let along = [Vec3::Y, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO];
    let ends = |x: f64| {
        let (p0, p1) = (Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0));
        let c = blend_bezier(p0, &along, false, p1, &along, false).unwrap();
        assert_eq!(
            (c[0], c[c.len() - 1]),
            (p0, p1),
            "the ends are the curves' ends exactly"
        );
        let about = |p: Vec3| c.iter().map(|q| *q - p).collect::<Vec<_>>();
        (
            bezier_end(&about(p0), 4, false),
            bezier_end(&about(p1), 4, true),
        )
    };
    let (near_start, near_end) = ends(0.0);
    let (far_start, far_end) = ends(500_000_000.1);
    for (far, near) in far_start
        .iter()
        .chain(&far_end)
        .zip(near_start.iter().chain(&near_end))
    {
        assert_eq!(far.x, 0.0, "{far}");
        assert!(close(*far, *near, 1e-6), "{far} against {near}");
    }
}

/// A cubic turned at its end arrives along the line it runs on into: its ends, the way it starts and
/// the length of its last leg (a 3-4-5 triangle's hypotenuse here) stay, and only the way that leg
/// points changes. A way with no direction, or a value that isn't finite, gives nothing.
#[test]
fn a_cubic_turned_at_its_end_arrives_along_the_way_given() {
    let v = Vec2::new;
    let p = [v(0.0, 0.0), v(2.0, 6.0), v(9.0, 6.0), v(12.0, 10.0)];
    for (way, before) in [
        (v(1.0, 0.0), v(7.0, 10.0)),
        (v(250.0, 0.0), v(7.0, 10.0)),
        (v(-1.0, 0.0), v(17.0, 10.0)),
        (v(0.0, -2.0), v(12.0, 15.0)),
        (v(3.0, 4.0), v(9.0, 6.0)),
    ] {
        let [start, out, leg, end] = arriving_along(p, way).unwrap();
        assert_eq!([start, out, end], [p[0], p[1], p[3]], "{way:?}");
        assert!((leg - before).len() <= 1e-12, "{way:?}: {leg:?}");
    }
    // A last leg with no length has nothing to turn.
    let flat = [p[0], p[1], p[3], p[3]];
    assert_eq!(arriving_along(flat, v(1.0, 0.0)), Some(flat));
    assert_eq!(arriving_along(p, Vec2::ZERO), None);
    assert_eq!(arriving_along(p, v(f64::NAN, 1.0)), None);
    assert_eq!(
        arriving_along([p[0], v(f64::INFINITY, 0.0), p[2], p[3]], v(1.0, 0.0)),
        None
    );
}
