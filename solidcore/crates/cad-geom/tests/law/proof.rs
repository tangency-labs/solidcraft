//! A posteriori certificate for the actual double-knot control nets.
//! All polynomial computations on stored binary coefficients are outward
//! rounded. No assumption about floating-point accuracy of the fitter.
use cad_geom::{
    interval::Ivl as I,
    law::{
        Chart, Error, Patch, Scalar, fit,
        runtime::{Law, Reason, Value},
    },
};
use std::{
    array::from_fn,
    ops::{Add, Mul, Sub},
};

const Z: I = I::new(0., 0.);
const ONE: I = I::new(1., 1.);
// Reserve a nanometre for canonicalization. The adapter snaps a
// boundary control by at most 1e-7 mm. Positive basis weights sum to one.
const TARGET: f64 = 0.004999;

// Univariate Taylor coefficients f^(j)/j! over a parameter box.
#[derive(Clone, Copy)]
struct Series([I; 5]);

impl From<f64> for Series {
    fn from(x: f64) -> Self {
        Self([x.into(), Z, Z, Z, Z])
    }
}
impl Add for Series {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(from_fn(|i| self.0[i] + b.0[i]))
    }
}
impl Sub for Series {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(from_fn(|i| self.0[i] - b.0[i]))
    }
}
impl Mul for Series {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self(from_fn(|i| {
            (0..=i).fold(Z, |s, j| s + self.0[j] * b.0[i - j])
        }))
    }
}
impl Series {
    fn compose(mut self, f: [I; 5]) -> Self {
        self.0[0] = Z;
        f.into_iter().rev().fold(Self::from(0.), |mut acc, a| {
            acc = acc * self;
            acc.0[0] = a;
            acc
        })
    }
}
impl Value for Series {
    fn valid(self) -> bool {
        self.0.into_iter().all(I::is_finite)
    }
    fn ln_value(self) -> Result<Self, Reason> {
        let x = self.0[0];
        let y = x.ln_value()?;
        let a = ONE / x;
        let b = a * a;
        // f^(j) / j! for log at x.
        Ok(self.compose([
            y,
            a,
            (Z - b) / I::from(2.),
            b * a / I::from(3.),
            (Z - b * b) / I::from(4.),
        ]))
    }
    fn exp_value(self) -> Result<Self, Reason> {
        let y = self.0[0].exp_value()?;
        Ok(self.compose([y, y, y / I::from(2.), y / I::from(6.), y / I::from(24.)]))
    }
}

impl Scalar for Series {
    fn trig(self) -> (Self, Self) {
        let (s, c) = self.0[0].trig();
        (
            self.compose([
                s,
                c,
                (Z - s) * I::from(0.5),
                (Z - c) / I::from(6.),
                s / I::from(24.),
            ]),
            self.compose([
                c,
                Z - s,
                (Z - c) * I::from(0.5),
                s / I::from(6.),
                c / I::from(24.),
            ]),
        )
    }
    fn inv_root(self) -> Result<Self, Error> {
        let x = self.0[0];
        let a = x.inv_root()?;
        let b = a / x;
        let c = b / x;
        let d = c / x;
        Ok(self.compose([
            a,
            b * I::from(-0.5),
            c * I::from(0.375),
            d * I::from(-0.3125),
            d / x * I::from(35. / 128.),
        ]))
    }
}

type Point = [I; 3];
type Block = [[Point; 4]; 4];
type Domain = [[I; 2]; 2];

#[test]
fn runtime_chart_uses_the_same_hermite_fit_and_interval_checker() {
    use cad_geom::law::{hermite, normal};
    let domain = [[0., 1.]; 2];
    let patch = Law::parse(["40*u", "30*v", "10+48*u*(1-u)*v*(1-v)"], domain, &[]).unwrap();
    let chart = patch.surface().unwrap();
    let controls = hermite(&chart, domain).unwrap();
    let net = controls.map(|row| row.map(|p| p.map(I::from)));
    let upper = bound(chart, [[Z, ONE]; 2], &net);
    eprintln!("Runtime box lid position bound {upper:e} mm");
    assert!(upper < 1e-9);
    let height_sum: f64 = controls.iter().flatten().map(|p| p[2]).sum();
    // Each cubic Bernstein basis function integrates to 1/4.
    assert!((1200. * height_sum / 16. - 13600.).abs() < 1e-9);
    let center = chart.derivatives(0.5, 0.5).unwrap();
    assert_eq!(normal(center).unwrap(), [0., 0., 1.]);
    let reversed = Law::parse(["40*v", "30*u", "10"], domain, &[]).unwrap();
    assert_eq!(
        normal(reversed.derivatives([0.5; 2]).unwrap()).unwrap(),
        [0., 0., -1.]
    );
    let fold = Law::parse(["(u-0.5)*(u-0.5)", "v", "0"], domain, &[]).unwrap();
    assert_eq!(
        normal(fold.derivatives([0.5; 2]).unwrap()),
        Err(Error::Singular)
    );
    let end = std::f64::consts::TAU;
    let strips = Law::parse(["u", "v", "0"], [[0., end], [0., 1.]], &[]).unwrap();
    let strip = strips.surface().unwrap();
    assert_eq!(
        hermite(&strip, strip.domain()).unwrap()[3][3],
        [end, 1., 0.]
    );
}

#[test]
fn runtime_fourth_coefficients_include_the_analytic_values() {
    let expr = Law::parse(["ln(1+u)", "exp(v)", "exp(ln(1+u))"], [[0., 1.]; 2], &[]).unwrap();
    let chart = expr.surface().unwrap();
    let t = Series([Z, ONE, Z, Z, Z]);
    let [log, exp, id] = chart.formula(t, t).unwrap();
    for (series, expected) in [
        (log, [0., 1., -0.5, 1. / 3., -0.25]),
        (exp, [1., 1., 0.5, 1. / 6., 1. / 24.]),
        (id, [1., 1., 0., 0., 0.]),
    ] {
        for (box_, x) in series.0.into_iter().zip(expected) {
            assert!(
                box_.lo <= x && box_.hi >= x && box_.hi - box_.lo < 1e-10,
                "{box_:?} {x}"
            );
        }
    }
}
fn lerp(a: I, b: I, t: I) -> I {
    a + (b - a) * t
}

// Insert a double knot once. Take the actual knot ratio, which may
// differ from 1/2 even on a mathematically uniform grid.
fn extract(k: &[f64], row: &[Point]) -> Vec<Point> {
    let mut out = row[..2].to_vec();
    for i in (2..row.len() - 2).step_by(2) {
        let [a, b, c] = [k[i + 1], k[i + 2], k[i + 4]].map(I::from);
        assert!(a.hi < b.lo && b.hi < c.lo && k[i + 2] == k[i + 3]);
        let t = (b - a) / (c - a);
        out.extend([
            row[i],
            from_fn(|j| lerp(row[i][j], row[i + 1][j], t)),
            row[i + 1],
        ]);
    }
    out.extend_from_slice(&row[row.len() - 2..]);
    out
}

// Bound a cubic from its values at 0, 1/4, 3/4, 1 by solving for its
// four Bernstein coefficients. Repeat along the other axis.
fn controls([a, b, c, d]: [I; 4]) -> [I; 4] {
    let p = I::from(64.) * b - I::from(27.) * a - d;
    let q = I::from(64.) * c - I::from(27.) * d - a;
    [
        a,
        (I::from(3.) * p - q) / I::from(72.),
        (I::from(3.) * q - p) / I::from(72.),
        d,
    ]
}

fn curve([a, b, c, d]: [Point; 4], t: I) -> Point {
    let s = ONE - t;
    from_fn(|i| {
        s * s * (s * a[i] + I::from(3.) * t * b[i]) + t * t * (I::from(3.) * s * c[i] + t * d[i])
    })
}

fn fourth(chart: &impl Patch, dom: Domain, axis: usize) -> Point {
    let [u, v] = from_fn(|i| {
        let [a, b] = dom[i];
        Series([a.hull(b), if i == axis { b - a } else { Z }, Z, Z, Z])
    });
    chart.formula(u, v).unwrap().map(|x| I::from(x.0[4].mag()))
}

// The 1D interpolation nodal product is z(z-3/16), z=t(1-t),
// hence bounded by 1/64. The Lebesgue constant is at most 2:
// on the middle interval the two negative end weights sum to >= -1/3,
// on the outer intervals the lone negative weight is >= -1/6.
// Apply (1-Lu) + Lu(1-Lv) to the residual. The spline's fourth
// partials vanish on each closed polynomial piece.
fn bound(chart: impl Patch + Copy, dom: Domain, net: &Block) -> f64 {
    let nodes = [0., 0.25, 0.75, 1.].map(I::from);
    let [[a, b], [c, d]] = dom;
    let errors = nodes.map(|u| {
        nodes.map(|v| {
            let p = chart.formula(lerp(a, b, u), lerp(c, d, v)).unwrap();
            let q = curve(net.map(|row| curve(row, v)), u);
            [0, 1, 2].map(|i| p[i] - q[i])
        })
    });
    let m = fourth(&chart, dom, 0);
    let n = fourth(&chart, dom, 1);
    let mut sq = Z;
    for i in 0..3 {
        let rows = errors.map(|row| controls(row.map(|p| p[i])));
        let mut max = Z;
        for j in 0..4 {
            for x in controls(rows.map(|r| r[j])) {
                max = max.hull(x);
            }
        }
        let r = I::from(max.mag()) + (m[i] + I::from(2.) * n[i]) * I::from(1. / 64.);
        sq = sq + r.square();
    }
    sq.sqrt_ulp().hi
}

fn split([a, b, c, d]: [Point; 4]) -> [[Point; 4]; 2] {
    let mid = |x: Point, y: Point| from_fn(|i| (x[i] + y[i]) * I::from(0.5));
    let (p, q, r) = (mid(a, b), mid(b, c), mid(c, d));
    let (s, t) = (mid(p, q), mid(q, r));
    let m = mid(s, t);
    [[a, p, s, m], [m, t, r, d]]
}

// Each partial lies in the hull of its forward differences (times a
// positive constant). Test against the radial direction at the *fitted*
// point. On the torus subtract the closest point on the major circle.
fn outward(net: &Block, major: Option<f64>) -> bool {
    let hull = |a: Point, b: Point| from_fn(|k| a[k].hull(b[k]));
    let p = net.iter().flatten().copied().fold(net[0][0], hull);
    let mut radial = p;
    if let Some(r) = major {
        let len = (p[0].square() + p[1].square()).sqrt_ulp();
        if !len.is_positive() {
            return false;
        }
        let s = ONE - I::from(r) / len;
        radial = [s * p[0], s * p[1], p[2]];
    }
    let diff = |a: Point, b: Point| from_fn(|i| b[i] - a[i]);
    let mut du = diff(net[0][0], net[1][0]);
    let mut dv = diff(net[0][0], net[0][1]);
    for i in 0..3 {
        for j in 0..4 {
            du = hull(du, diff(net[i][j], net[i + 1][j]));
            dv = hull(dv, diff(net[j][i], net[j][i + 1]));
        }
    }
    let dot = (0..3).fold(Z, |s, i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        s + radial[i] * (du[j] * dv[k] - du[k] * dv[j])
    });
    dot.is_positive() && dot.is_finite()
}

#[derive(Debug)]
enum Refusal {
    Budget,
    Unresolved,
}

struct Limits {
    boxes: usize,
    budget: usize,
    target: f64,
}

fn certify(
    chart: Chart,
    major: Option<f64>,
    dom: Domain,
    net: &Block,
    depth: u8,
    limits: &mut Limits,
) -> Result<f64, Refusal> {
    if limits.boxes >= limits.budget {
        return Err(Refusal::Budget);
    }
    limits.boxes += 1;
    let r = bound(chart, dom, net);
    if r.is_finite() && r <= limits.target && outward(net, major) {
        return Ok(r);
    }
    if depth >= 5 || !r.is_finite() {
        return Err(Refusal::Unresolved);
    }
    let halves = dom.map(|[a, b]| {
        let m = (a + b) * I::from(0.5);
        [[a, m], [m, b]]
    });
    let rows = net.map(split);
    let mut max = 0_f64;
    for j in 0..2 {
        let cols: [[[Point; 4]; 2]; 4] = from_fn(|k| split(rows.map(|row| row[j][k])));
        for i in 0..2 {
            let child = from_fn(|k| cols.map(|c| c[i][k]));
            max = max.max(certify(
                chart,
                major,
                [halves[0][i], halves[1][j]],
                &child,
                depth + 1,
                limits,
            )?);
        }
    }
    Ok(max)
}

#[test]
fn certify_fitted_positions() {
    super::cases(|recipe, counts, sectors| {
        let major = match recipe {
            cad_geom::law::Recipe::Torus { major, .. } => Some(major),
            _ => None,
        };
        let mut limits = Limits {
            boxes: 0,
            budget: 500_000,
            target: TARGET,
        };
        let mut max = 0_f64;
        let mut worst = [0; 3];
        for (face, f) in fit(recipe, counts).unwrap().into_iter().enumerate() {
            let chart = recipe
                .chart(if sectors == 1 { face as u8 } else { 0 })
                .unwrap();
            let rows: Vec<_> = f
                .points
                .iter()
                .map(|row| {
                    let pts: Vec<_> = row
                        .iter()
                        .map(|p| p.map(|x| I::from(x) + I::new(-1e-7, 1e-7)))
                        .collect();
                    extract(&f.v_knots, &pts)
                })
                .collect();
            let cols: Vec<_> = (0..rows[0].len())
                .map(|j| {
                    let col: Vec<_> = rows.iter().map(|r| r[j]).collect();
                    extract(&f.u_knots, &col)
                })
                .collect();
            let axis = |k: &[f64], s: usize, i: usize| {
                [k[3 + 2 * i], k[4 + 2 * i]].map(|x| {
                    if sectors == 1 {
                        I::from(x) * I::from(2.) - ONE
                    } else {
                        let tau = std::f64::consts::TAU;
                        (I::from(s as f64) + I::from(x)) * I::checked(tau, tau) * I::from(0.25)
                    }
                })
            };
            for i in 0..usize::from(counts[0]) / sectors {
                for j in 0..usize::from(counts[1]) / sectors {
                    let dom = [
                        axis(&f.u_knots, face / sectors, i),
                        axis(&f.v_knots, face % sectors, j),
                    ];
                    let net = from_fn(|a| from_fn(|b| cols[3 * j + b][3 * i + a]));
                    let r =
                        certify(chart, major, dom, &net, 0, &mut limits).unwrap_or_else(|why| {
                            panic!(
                                "{why:?} for {recipe:?}, face {face}, span {i},{j}, domain {dom:?}"
                            )
                        });
                    if r > max {
                        max = r;
                        worst = [face, i, j];
                    }
                }
            }
        }
        eprintln!(
            "{recipe:?} position upper bound {max:e} mm over {} boxes, worst [face,u,v] {worst:?}",
            limits.boxes
        );
        assert!(max <= TARGET);
    });
}

#[test]
fn aliased_tube_and_corrupt_controls_are_not_certified() {
    use cad_geom::law::{Recipe, hermite};
    // Exactly one modulation period per span. Every corner sees the
    // maximum radius with zero modulation slope.
    let chart = Recipe::Torus {
        major: 30.,
        minor: 10.,
        amplitude: 3.,
        n: 8,
        m: 0,
        phase: 0.,
    }
    .chart(0)
    .unwrap();
    let h = std::f64::consts::FRAC_PI_4;
    let span = [[0., h]; 2];
    let net = hermite(&chart, span).unwrap();
    for (i, u) in [(0, 0.), (3, h)] {
        for (j, v) in [(0, 0.), (3, h)] {
            assert_eq!(net[i][j], chart.point(u, v).unwrap());
        }
    }
    let block = net.map(|row| row.map(|p| p.map(I::from)));
    let half = I::from(0.5);
    let mid = curve(block.map(|row| curve(row, half)), half);
    let point = chart.point(h / 2., h / 2.).unwrap();
    assert!(mid[0].lo - point[0] > 4.);
    let mut limits = Limits {
        boxes: 0,
        budget: 1,
        target: TARGET,
    };
    let dom = span.map(|v| v.map(I::from));
    assert!(matches!(
        certify(chart, Some(30.), dom, &block, 0, &mut limits),
        Err(Refusal::Budget)
    ));
    limits.budget = 10000;
    assert!(matches!(
        certify(chart, Some(30.), dom, &block, 0, &mut limits),
        Err(Refusal::Unresolved)
    ));

    let small = [[0., h / 16.]; 2];
    let dom = small.map(|v| v.map(I::from));
    let mut fine = hermite(&chart, small)
        .unwrap()
        .map(|row| row.map(|p| p.map(I::from)));
    assert!(certify(chart, Some(30.), dom, &fine, 0, &mut limits).unwrap() <= TARGET);
    let mut reversed = fine;
    reversed.reverse();
    assert!(!outward(&reversed, Some(30.)));
    fine[0][0][1] = fine[0][0][1] + I::from(0.01);
    assert!(matches!(
        certify(chart, Some(30.), dom, &fine, 0, &mut limits),
        Err(Refusal::Unresolved)
    ));
}
