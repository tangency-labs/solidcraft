//! Check the multi-span fit against the single-cell construction, including
//! the whole control hull rather than just samples on the resulting surface.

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
