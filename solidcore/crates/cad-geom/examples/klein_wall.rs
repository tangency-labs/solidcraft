//! Sectional wall around the immersed figure-eight Klein bottle. Its
//! double circle is interior material. No global surface normal is needed.
use cad_geom::det::{cos, hypot, sin};
use cad_geom::law::runtime::{Law, Parameter};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_PI_2, TAU};

const R: f64 = 3.;
const HALF: f64 = 0.08;
const N: usize = 24;
const XYZ: [&str; 3] = [
    "(r+cos(0.5*u)*sin(v)-sin(0.5*u)*sin(2*v))*cos(u)",
    "(r+cos(0.5*u)*sin(v)-sin(0.5*u)*sin(2*v))*sin(u)",
    "sin(0.5*u)*sin(v)+cos(0.5*u)*sin(2*v)",
];
type Point = [f64; 2];
type Span = [Point; 4];
type Source<'a> = Law<'a, 2, 3>;

// In the untwisted meridian the right lobe runs clockwise. The left
// normal points out. Differentiate the unit normal to fit the offset.
fn offset(law: &Source<'_>, v: f64, d: f64) -> Result<(Point, Point), String> {
    let [x, _, z] = law.derivatives([0., v]).map_err(|e| format!("{e:?}"))?;
    let speed = hypot(x.v, z.v);
    let scale = 1. - d * (x.v * z.vv - z.v * x.vv) / (speed * speed * speed);
    if !(scale > 0. && speed > 0.) {
        return Err("Offset cusp".into());
    }
    Ok((
        [x.value - R - d * z.v / speed, z.value + d * x.v / speed],
        [scale * x.v, scale * z.v],
    ))
}

// Upper right quadrant. The outer offset starts on the vertical axis
// where the two lobes meet. The inner one starts on the horizontal axis.
fn quadrant(law: &Source<'_>, d: f64) -> Result<[Span; N], String> {
    let axis = |[x, y]: Point| if d < 0. { y } else { x };
    let (mut a, mut b) = (0., 0.25);
    for _ in 0..55 {
        let mid = (a + b) * 0.5;
        if axis(offset(law, mid, d)?.0) < 0. {
            a = mid;
        } else {
            b = mid;
        }
    }
    let step = (FRAC_PI_2 - b) / N as f64;
    let mut spans = [[[0.; 2]; 4]; N];
    let (mut p, mut t) = offset(law, b, d)?;
    if axis(p).abs() > 1e-12 {
        return Err("Missing section join".into());
    }
    if d < 0. {
        p[1] = 0.;
    } else {
        p[0] = 0.;
    }
    for (j, span) in spans.iter_mut().enumerate() {
        let i = j + 1;
        let (mut q, mut s) = offset(law, b + step * i as f64, d)?;
        if i == N {
            q[1] = 0.;
            s[0] = 0.;
        }
        let arc = [
            p,
            [p[0] + step * t[0] / 3., p[1] + step * t[1] / 3.],
            [q[0] - step * s[0] / 3., q[1] - step * s[1] / 3.],
            q,
        ];
        if arc.iter().zip(arc.iter().skip(1)).any(|(a, b)| a[0] > b[0])
            || p[0] >= q[0]
            || arc
                .iter()
                .any(|&[x, y]| x < 0. || y < 0. || hypot(x, y) >= R)
            || arc[1][1] <= 0.
            || arc[2][1] <= 0.
        {
            return Err("Section left its quadrant or reversed".into());
        }
        *span = arc;
        (p, t) = (q, s);
    }
    Ok(spans)
}

fn split([a, b, c, d]: Span) -> [Span; 2] {
    let mid = |p: Point, q: Point| [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
    let (e, f, g) = (mid(a, b), mid(b, c), mid(c, d));
    let (h, i) = (mid(e, f), mid(f, g));
    let j = mid(h, i);
    [[a, e, h, j], [j, i, g, d]]
}

// Convex hull separation in the generating plane suffices because
// azimuth is unique at positive radius and each twist is a rotation.
fn separate(a: Span, b: Span, depth: u8) -> bool {
    let before = |p: Span, q: Span| {
        p.iter().all(|x| q.iter().all(|y| x[0] + 1e-8 < y[0]))
            || p.iter().all(|x| q.iter().all(|y| x[1] + 1e-8 < y[1]))
    };
    if before(a, b) || before(b, a) {
        return true;
    }
    depth > 0 && split(a).into_iter().all(|s| separate(b, s, depth - 1))
}

// Integrate y dx exactly for cubics by three-point Gauss quadrature.
// Opposite lobes cancel the radial first moment at every azimuth.
fn volume(spans: &[Span; N]) -> f64 {
    let mut area = 0.;
    let h = 0.5 * f64::sqrt(0.6);
    for [a, b, c, d] in spans {
        for (t, w) in [(0.5 - h, 5.), (0.5, 8.), (0.5 + h, 5.)] {
            let s = 1. - t;
            let y = s * s * s * a[1] + 3. * s * t * (s * b[1] + t * c[1]) + t * t * t * d[1];
            let dx =
                3. * (s * s * (b[0] - a[0]) + 2. * s * t * (c[0] - b[0]) + t * t * (d[0] - c[0]));
            area += w * y * dx / 18.;
        }
    }
    4. * area * TAU * R
}

// In z=t/(1-t), the quadratic rational arc for u/2 has numerators
// c,s and denominator w. Compose the double angle and the twist with
// this arc. All homogeneous coordinates have degree six, denominator w³.
fn sector(i: usize, spans: &[Span; N], sx: f64, sy: f64) -> Value {
    let angle = |k: usize| k as f64 * TAU / 16.;
    let arc = [0, 1, 2].map(|j| {
        let t = angle(2 * i + j);
        if j == 1 {
            (2. * cos(t), 2. * sin(t), 2. * cos(angle(1)))
        } else {
            (cos(t), sin(t), 1.)
        }
    });
    let mut rows = [[0.; 9]; 7];
    for (a, (ca, sa, wa)) in arc.into_iter().enumerate() {
        for (b, (cb, sb, wb)) in arc.into_iter().enumerate() {
            let x = ca * cb - sa * sb;
            let y = ca * sb + sa * cb;
            let den = wa * wb;
            for (row, (c, s, w)) in rows.iter_mut().skip(a + b).zip(arc) {
                let terms = [
                    x * w,
                    x * c,
                    -x * s,
                    y * w,
                    y * c,
                    -y * s,
                    den * s,
                    den * c,
                    den * w,
                ];
                for (p, t) in row.iter_mut().zip(terms) {
                    *p += t;
                }
            }
        }
    }
    // C1 joins have a double knot. The shared endpoint is the mean
    // of its neighbours because every interval has the same width.
    let mut section = vec![spans[0][0]];
    let mut knots = vec![0.; 4];
    for (j, arc) in spans.iter().enumerate() {
        section.extend([arc[1], arc[2]]);
        knots.extend([((j + 1) as f64) / N as f64; 2]);
    }
    section.push(spans[N - 1][3]);
    knots.extend([1., 1.]);
    if sx == sy {
        section.reverse();
    }
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for ([x, xc, xs, y, yc, ys, zs, zc, den], binom) in
        rows.into_iter().zip([1., 6., 15., 20., 15., 6., 1.])
    {
        weights.push(vec![den / binom; section.len()]);
        points.push(
            section
                .iter()
                .map(|&[a, b]| {
                    let (p, q) = (sx * a, sy * b);
                    [
                        (R * x + p * xc + q * xs) / den,
                        (R * y + p * yc + q * ys) / den,
                        (p * zs + q * zc) / den,
                    ]
                })
                .collect::<Vec<_>>(),
        );
    }
    json!({"degree":{"u":6,"v":3},"control_points":points,"weights":weights,
        "knots":{"u":[0.,0.,0.,0.,0.,0.,0.,1.,1.,1.,1.,1.,1.,1.],"v":knots}})
}

fn shell(spans: &[Span; N]) -> Value {
    let mut nets = Vec::new();
    for i in 0..4 {
        for (x, y) in [(1., 1.), (1., -1.), (-1., -1.), (-1., 1.)] {
            nets.push(sector(i, spans, x, y));
        }
    }
    json!({"nets":nets,"volume_mm3":volume(spans)})
}

fn source() -> Result<Source<'static>, String> {
    Law::parse(
        XYZ,
        [[0., TAU]; 2],
        &[Parameter {
            name: "r",
            value: R,
            bounds: [R, R],
        }],
    )
    .map_err(|e| format!("{e:?}"))
}

fn main() -> Result<(), String> {
    let law = source()?;
    let outer = quadrant(&law, HALF)?;
    let inner = quadrant(&law, -HALF)?;
    if inner[N - 1][3][0] >= outer[N - 1][3][0]
        || outer
            .iter()
            .any(|&p| inner.iter().any(|&q| !separate(p, q, 20)))
    {
        return Err("Could not separate the two walls".into());
    }
    let result = json!({"source":{"coordinates":XYZ,"u":[0.,TAU],"v":[0.,TAU],"r":R},
        "section_thickness_mm":2.*HALF,"outer":shell(&outer),"passage":shell(&inner)});
    serde_json::to_writer(std::io::stdout().lock(), &result).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_crossing_is_material_and_passage_is_clear() {
        let law = source().unwrap();
        let outer = quadrant(&law, HALF).unwrap();
        let inner = quadrant(&law, -HALF).unwrap();
        assert_eq!(outer[0][0][0], 0.);
        assert!(outer[0][0][1] > HALF);
        assert_eq!(inner[0][0][1], 0.);
        assert!(inner[0][0][0] > HALF);
        assert!(
            outer
                .iter()
                .all(|&p| inner.iter().all(|&q| separate(p, q, 20)))
        );
        assert!(!separate(inner[0], inner[0], 20));
        assert!((volume(&outer) - volume(&inner) - 27.8357932).abs() < 1e-6);
    }

    #[test]
    fn rational_sweep_tracks_both_lobes_through_the_half_twist() {
        let law = source().unwrap();
        for d in [HALF, -HALF] {
            let spans = quadrant(&law, d).unwrap();
            for i in 0..4 {
                for (sign, v) in [(1., FRAC_PI_2), (-1., 3. * FRAC_PI_2)] {
                    let net = sector(i, &spans, sign, sign);
                    // Rational Bernstein evaluation at the sector midpoint,
                    // at the tip of each lobe. The v order here is reversed.
                    let u = (i as f64 + 0.5) * FRAC_PI_2;
                    let p = law.point([u, v]).unwrap();
                    let n = [cos(u / 2.) * cos(u), cos(u / 2.) * sin(u), sin(u / 2.)];
                    let mut sum = 0.;
                    let mut xyz = [0.; 3];
                    for (j, b) in [1., 6., 15., 20., 15., 6., 1.].into_iter().enumerate() {
                        let w = net["weights"][j][0].as_f64().unwrap() * b;
                        sum += w;
                        for (k, x) in xyz.iter_mut().enumerate() {
                            *x += w * net["control_points"][j][0][k].as_f64().unwrap();
                        }
                    }
                    for k in 0..3 {
                        assert!((xyz[k] / sum - p[k] - sign * d * n[k]).abs() < 1e-12);
                    }
                }
            }
        }
    }
}
