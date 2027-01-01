//! Check the multi-span fit against the single-cell construction, including
//! the whole control hull rather than just samples on the resulting surface.

#![cfg(test)]

use cad_geom::law::{Recipe, SplineFace, fit, visit_grid};
use std::collections::BTreeSet;

#[path = "law/proof.rs"]
mod proof;

type Point = [f64; 3];

// Insert each internal knot once on the unit grid. A double knot then
// has multiplicity three and the exposed coefficients are Bezier rows.
fn extract(knots: &[f64], points: &[Point]) -> Vec<Point> {
    assert_eq!(knots.len(), points.len() + 4);
    assert_eq!(knots[..4], [0.; 4]);
    assert_eq!(knots[points.len()..], [1.; 4]);
    let mut out = points[..2].to_vec();
    for i in (2..points.len() - 2).step_by(2) {
        let [a, b, c, d] = [knots[i + 1], knots[i + 2], knots[i + 3], knots[i + 4]];
        assert!(a < b && b == c && c < d);
        let t = (b - a) / (d - a);
        let p = points[i];
        let q = points[i + 1];
        out.extend([
            p,
            std::array::from_fn(|axis| p[axis] + t * (q[axis] - p[axis])),
            q,
        ]);
    }
    out.extend_from_slice(&points[points.len() - 2..]);
    out
}

fn coefficients(f: &SplineFace) -> Vec<Vec<Point>> {
    let rows: Vec<_> = f.points.iter().map(|r| extract(&f.v_knots, r)).collect();
    (0..rows[0].len())
        .map(|j| {
            let col: Vec<_> = rows.iter().map(|r| r[j]).collect();
            extract(&f.u_knots, &col)
        })
        .collect()
}

fn check(recipe: Recipe, counts: [u16; 2], sectors: usize) {
    let faces = fit(recipe, counts).unwrap();
    assert_eq!(faces.len(), if sectors == 4 { 16 } else { 6 });
    let mut sides = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    for face in &faces {
        for j in 0..4 {
            let a = face.corners[j];
            let b = face.corners[(j + 1) % 4];
            vertices.insert(a);
            assert!(sides.insert((a, b)));
        }
    }
    assert_eq!(vertices.len(), if sectors == 4 { 16 } else { 8 });
    assert!(sides.iter().all(|&(a, b)| sides.contains(&(b, a))));
    let nets: Vec<_> = faces.iter().map(coefficients).collect();
    let [nu, nv] = counts.map(usize::from);
    let (su, sv) = (nu / sectors, nv / sectors);
    let mut count = 0;
    let mut max = 0_f64;
    visit_grid(recipe, counts, |chart, _, cell| {
        let i = (count / nv) % nu;
        let j = count % nv;
        let face = usize::from(chart) + sectors * (i / su) + j / sv;
        let net = &nets[face];
        assert_eq!(net.len(), 3 * sv + 1);
        for (a, row) in cell.into_iter().enumerate() {
            for (b, p) in row.into_iter().enumerate() {
                let q = net[3 * (j % sv) + b][3 * (i % su) + a];
                for (x, y) in p.into_iter().zip(q) {
                    max = max.max((x - y).abs());
                }
            }
        }
        count += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 6144);
    eprintln!(
        "{recipe:?}: {count} spans, {} faces, largest coefficient change {max:e} mm",
        faces.len()
    );
    assert!(max < 1e-11);
}

#[test]
fn a_double_knot_preserves_each_of_the_original_bicubics() {
    cases(check);
}

fn cases(check: impl Fn(Recipe, [u16; 2], usize)) {
    for (major, minor, amplitude, n, m, phase) in [
        (30., 10., 0., 7, 2, 0.),
        (30., 10., 3., 7, 2, 0.),
        (34., 10., 3.5, 5, 3, std::f64::consts::PI / 6.),
        (30., 10., 3., 7, -2, 0.),
    ] {
        check(
            Recipe::Torus {
                major,
                minor,
                amplitude,
                n,
                m,
                phase,
            },
            [96, 64],
            4,
        );
    }
    for (amplitude, k, phase) in [
        (0., 5, 0.),
        (5., 5, 0.),
        (6., 3, std::f64::consts::FRAC_PI_4),
        (4., 8, 0.),
    ] {
        check(
            Recipe::Sphere {
                radius: 25.,
                amplitude,
                k,
                phase,
            },
            [32, 32],
            1,
        );
    }
    check(
        Recipe::Latitude {
            radius: 25.,
            amplitude: 5.,
            k: 5,
            phase: 0.,
            elevation: 3.,
            bands: 5,
        },
        [32, 32],
        1,
    );
}

#[test]
fn mismatched_or_excessive_grids_fail_before_construction() {
    let sphere = Recipe::Sphere {
        radius: 25.,
        amplitude: 5.,
        k: 5,
        phase: 0.,
    };
    let ring = Recipe::Torus {
        major: 30.,
        minor: 10.,
        amplitude: 3.,
        n: 7,
        m: 2,
        phase: 0.,
    };
    for shape in [sphere, ring] {
        for grid in [[0, 0], [u16::MAX; 2], [7, 9]] {
            assert!(fit(shape, grid).is_err());
        }
    }
    assert!(fit(sphere, [32, 64]).is_err());
    assert!(fit(ring, [96, 65]).is_err());
}

// Pair chart boundaries by measured position, independently of the cube
// orientation table. Include both signs of t for reversed edge parameters.
#[test]
fn seeded_chart_joins_and_enclosures() {
    use cad_geom::law::{Patch, normal};
    use std::f64::consts::TAU;

    let mut seed = 0x5eed_2026_u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    let unit = |x: u32| f64::from(x) / f64::from(u32::MAX);
    let near = |a: Point, b: Point| a.into_iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-8);
    for index in 0..128 {
        let phase = TAU * (unit(draw()) - 0.5);
        let amplitude = 16. * unit(draw()) - 8.;
        let k = (1 + (draw() >> 27)) as u8;
        let radius = 16. + 80. * unit(draw());
        let t = 0.05 + 0.9 * unit(draw());
        let minor = 10. + 10. * unit(draw());
        let ring = Recipe::Torus {
            major: minor + 10. + 40. * unit(draw()),
            minor,
            amplitude,
            n: (1 + (draw() >> 27)) as u8,
            m: (draw() % 65) as i8 - 32,
            phase,
        };
        let sphere = Recipe::Sphere {
            radius,
            amplitude,
            k,
            phase,
        };
        let latitude = Recipe::Latitude {
            radius,
            amplitude,
            k,
            phase,
            elevation: 12. * unit(draw()) - 6.,
            bands: (1 + (draw() >> 28)) as u8,
        };
        for recipe in [ring, sphere, latitude] {
            let torus = matches!(recipe, Recipe::Torus { .. });
            let mut edges = Vec::new();
            let mut corners = Vec::new();
            for face in 0..if torus { 1 } else { 6 } {
                let chart = recipe.chart(face).unwrap();
                let [[a, b], _] = chart.domain();
                let sample = |u: f64, v: f64| {
                    let jet = chart.derivatives(u, v).unwrap();
                    let p = chart.point(u, v).unwrap();
                    let bounds = chart
                        .bounds(
                            [[u - 0.001, u + 0.001], [v - 0.001, v + 0.001]]
                                .map(|[lo, hi]| [lo.max(a), hi.min(b)]),
                        )
                        .unwrap();
                    assert!(near(p, jet.map(|j| j.value)), "{index} {recipe:?} {u} {v}");
                    for (x, interval) in p.into_iter().zip(bounds) {
                        assert!(
                            interval.lo <= x && x <= interval.hi,
                            "{index} {recipe:?} {u} {v}"
                        );
                    }
                    (p, normal(jet).unwrap())
                };
                sample(a + (b - a) * unit(draw()), a + (b - a) * unit(draw()));
                for end in [a, b] {
                    for other in [a, b] {
                        corners.push(sample(end, other));
                    }
                    for q in [0.5 * (a + b - t * (b - a)), 0.5 * (a + b + t * (b - a))] {
                        edges.push(sample(end, q));
                        edges.push(sample(q, end));
                    }
                }
            }
            for (samples, count) in [(&edges, 2), (&corners, if torus { 4 } else { 3 })] {
                for &(p, n) in samples {
                    let mut matches = 0;
                    for &(q, m) in samples {
                        if near(p, q) {
                            assert!(near(n, m), "{index} {recipe:?} {p:?}");
                            matches += 1;
                        }
                    }
                    assert_eq!(matches, count, "{index} {recipe:?} {p:?}");
                }
            }
        }
    }
}
