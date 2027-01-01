//! Two lobes of the specified Roman surface. Split the domain by sign
//! of b, where (a,b,c)=(sin u sin v, cos u sin v, cos v). Then
//! (x,y,z)=(ac,ab,bc). Trim the three singular axes and bridge the lobes.
use cad_geom::det::{cos, sin};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

const A: f64 = 0.73; // each azimuth stays inside its own quadrant
const T: f64 = 0.16; // trim both tips of every elliptical meridian
const XYZ: [&str; 3] = [
    "0.5*sin(u)*sin(2*v)",
    "0.5*sin(2*u)*sin(v)*sin(v)",
    "0.5*cos(u)*sin(2*v)",
];

// In the rotated yz frame, p=(y+z)/sqrt(2), q=(y-z)/sqrt(2).
// The sign swaps lobes and reflects azimuth so both have matching q.
fn world(x: f64, p: f64, q: f64) -> [f64; 3] {
    [x, (p + q) * FRAC_1_SQRT_2, (p - q) * FRAC_1_SQRT_2]
}

fn point(sign: f64, phi: f64, t: f64) -> [f64; 3] {
    world(
        cos(2. * phi) * (1. + cos(t)) * 0.25,
        sign * cos(phi) * sin(t) * 0.5,
        sin(phi) * sin(t) * 0.5,
    )
}

// Homogeneous quadratic circle, coefficients in ascending powers
// of z=t/(1-t). Divide by binomial coefficients for Bernstein form.
fn arc(a: f64, b: f64) -> [[f64; 3]; 3] {
    let m = (a + b) * 0.5;
    [
        [cos(a), sin(a), 1.],
        [2. * cos(m), 2. * sin(m), 2. * cos((b - a) * 0.5)],
        [cos(b), sin(b), 1.],
    ]
}

// Four homogeneous polynomials for cos(2 phi), cos(phi), sin(phi), 1.
// Squaring the circle denominator gives degree four in azimuth.
fn azimuth() -> [[f64; 4]; 5] {
    let mut rows = [[0.; 4]; 5];
    let circle = arc(-A, A);
    for (i, [c, s, w]) in circle.into_iter().enumerate() {
        for (row, [x, y, d]) in rows.iter_mut().skip(i).zip(circle) {
            for (v, t) in row.iter_mut().zip([c * x - s * y, c * d, s * d, w * d]) {
                *v += t;
            }
        }
    }
    rows
}

// A row gives x multiplier, radial multiplier for p and q, and weight.
// Holding theta fixed and varying the sign linearly gives the two
// ruled bridge surfaces. No curve sampling enters the B-rep.
fn patch(section: &[[f64; 4]]) -> Value {
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for ([x, p, q, d], binom) in azimuth().into_iter().zip([1., 4., 6., 4., 1.]) {
        points.push(
            section
                .iter()
                .map(|&[a, b, c, _]| world(a * x / d, b * p / d, c * q / d))
                .collect::<Vec<_>>(),
        );
        weights.push(section.iter().map(|r| r[3] * d / binom).collect::<Vec<_>>());
    }
    json!({"control_points":points,"weights":weights,"degree":{"u":4,"v":section.len()-1}})
}

fn generate() -> Value {
    let mut nets = Vec::new();
    let mut caps = Vec::new();
    for sign in [1., -1.] {
        for (a, b) in [(T, FRAC_PI_2), (FRAC_PI_2, PI - T)] {
            let mut section = arc(a, b)
                .map(|[c, s, w]| [(1. + c / w) * 0.25, sign * s / w * 0.5, s / w * 0.5, w]);
            section[1][3] *= 0.5;
            nets.push(patch(&section));
        }
        for phi in [-A, A] {
            let a = point(sign, phi, T);
            let b = point(sign, phi, PI - T);
            let mid = [(a[0] + b[0]) * 0.5, a[1], a[2]];
            caps.push([
                point(sign, phi, (T + FRAC_PI_2) * 0.5),
                point(sign, phi, (PI - T + FRAC_PI_2) * 0.5),
                mid,
            ]);
        }
    }
    let r = 0.5 * sin(T);
    for t in [T, PI - T] {
        let x = (1. + cos(t)) * 0.25;
        nets.push(patch(&[[x, -r, r, 1.], [x, r, r, 1.]]));
    }
    for phi in [-A, A] {
        let points = [T, PI - T].map(|t| [-1., 1.].map(|sign| point(sign, phi, t)));
        nets.push(json!({"control_points":points,"degree":{"u":1,"v":1}}));
    }
    // Integrate the x interval in polar coordinates in each lobe,
    // then across the bridge at q=r sin(phi).
    let c = cos(T);
    let volume = sin(2. * A) * c * c * c / 12.
        + r * r * c * (sin(2. * A) * 0.5 + A * 0.5 + sin(4. * A) / 8.);
    json!({"source":{"coordinates":XYZ,"u":[0.,PI],"v":[0.,FRAC_PI_2]},
        "azimuth_limit":A,"tip_trim":T,"nets":nets,"caps":caps,"volume_mm3":volume})
}

fn main() -> Result<(), String> {
    serde_json::to_writer(std::io::stdout().lock(), &generate()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::{
        det::{acos, atan2},
        law::runtime::Law,
    };

    fn eval(net: &Value, u: f64, v: f64) -> [f64; 3] {
        let mut xyz = [0.; 3];
        let mut sum = 0.;
        let (a, b) = (1. - u, 1. - v);
        let bu = [
            a * a * a * a,
            4. * u * a * a * a,
            6. * u * u * a * a,
            4. * u * u * u * a,
            u * u * u * u,
        ];
        let bv = if net["degree"]["v"] == 1 {
            vec![b, v]
        } else {
            vec![b * b, 2. * v * b, v * v]
        };
        for (i, h) in bu.into_iter().enumerate() {
            for (j, k) in bv.iter().enumerate() {
                let w = h * k * net["weights"][i][j].as_f64().unwrap();
                sum += w;
                for (axis, x) in xyz.iter_mut().enumerate() {
                    *x += w * net["control_points"][i][j][axis].as_f64().unwrap();
                }
            }
        }
        xyz.map(|x| x / sum)
    }

    #[test]
    fn four_curved_faces_lie_on_the_supplied_law_in_its_domain() {
        let law = Law::parse(XYZ, [[0., PI], [0., FRAC_PI_2]], &[]).unwrap();
        let data = generate();
        for face in 0..4 {
            for i in 0..=8 {
                for j in 0..=8 {
                    let [x, y, z] = eval(&data["nets"][face], i as f64 / 8., j as f64 / 8.);
                    assert!(x > 0. && (y > 0.) == (face < 2) && y * z > 0.);
                    // Recover the requested parameters independently of
                    // the sweep and evaluate the original expressions.
                    let a = (x * y / z).sqrt();
                    let (b, c) = (y / a, x / a);
                    let original = law.point([atan2(a, b), acos(c)]).unwrap();
                    for (actual, want) in [x, y, z].into_iter().zip(original) {
                        assert!((actual - want).abs() < 1e-12);
                    }
                }
            }
        }
    }

    #[test]
    fn bridge_and_lobes_share_the_same_end_curves() {
        let data = generate();
        for (lobe, bridge, t) in [(0, 4, 0.), (1, 5, 1.)] {
            for i in 0..=8 {
                let u = i as f64 / 8.;
                for (side, end) in [(0, 1.), (2, 0.)] {
                    let p = eval(&data["nets"][lobe + side], u, t);
                    let q = eval(&data["nets"][bridge], u, end);
                    for (a, b) in p.into_iter().zip(q) {
                        assert!((a - b).abs() < 1e-12);
                    }
                }
            }
        }
    }
}
