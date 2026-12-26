use super::*;
use cad_geom::det::DetMath;

/// A symmetric positive definite band of `n` rows and half-bandwidth `bw`: entries from a
/// fixed sequence, about a third of them zero (so the factor meets zero multipliers), the
/// diagonal large enough to keep it definite.
fn band(n: usize, bw: usize, seed: u64) -> Band {
    let mut state = seed;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 11) as f64) / ((1u64 << 53) as f64)
    };
    let mut m = Band::new(n, bw).unwrap();
    for r in 0..n {
        m.add(r, r, 2.0 * bw as f64 + 1.0 + next());
        for s in r + 1..(r + bw + 1).min(n) {
            let v = next();
            if v > 0.33 {
                m.add(r, s, v - 0.66);
            }
        }
    }
    m
}

fn bits(m: &Band) -> Vec<u64> {
    m.a.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn a_band_factored_over_threads_is_the_one_factored_alone_bit_for_bit() {
    for (n, bw) in [
        (203, 37),
        (64, 8),
        (9, 3),
        (50, 60),
        (1, 0),
        (300, 7),
        (129, 16),
    ] {
        let alone = bits(&band(n, bw, 7).factor_alone().unwrap());
        for copies in [1, 2, 3, 4, 7, 16] {
            let shared = band(n, bw, 7).factor_shared(copies).unwrap();
            assert_eq!(
                bits(&shared),
                alone,
                "{n} rows, half-bandwidth {bw}, {copies} copies"
            );
        }
    }
}

#[test]
fn a_band_big_enough_to_share_solves_as_the_one_factored_alone() {
    // (2100 rows, half-bandwidth 253: just over the work at which factor_rows shares)
    let (n, bw) = (2100, 253);
    assert!(n * bw * bw >= SHARED_WORK);
    let rhs: Vec<f64> = (0..n).map(|i| ((i * 37) % 101) as f64 - 50.0).collect();
    let alone = band(n, bw, 11).factor_alone().unwrap();
    let rows = band(n, bw, 11).factor_rows().unwrap();
    assert_eq!(bits(&rows), bits(&alone));
    let x = rows.substitute(rhs.clone()).unwrap();
    let y = alone.substitute(rhs).unwrap();
    assert_eq!(
        x.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        y.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}

/// The substitution by rows is the one by columns, bit for bit, and it solves the equations.
#[test]
fn a_substitution_takes_every_subtraction_in_column_order() {
    for (n, bw) in [(1, 0), (5, 9), (40, 1), (203, 37)] {
        let b: Vec<f64> = (0..n).map(|i| ((i * 37) % 101) as f64 - 50.0).collect();
        let u = band(n, bw, 5).factor_alone().unwrap();
        let at = |r: usize, s: usize| u.index(r, s).map_or(0.0, |i| u.a[i]);
        let mut want = b.clone();
        for r in 0..n {
            for k in r.saturating_sub(bw)..r {
                want[r] -= at(k, r) * want[k];
            }
            want[r] /= at(r, r);
        }
        for r in (0..n).rev() {
            for s in r + 1..(r + bw + 1).min(n) {
                want[r] -= at(r, s) * want[s];
            }
            want[r] /= at(r, r);
        }
        let x = u.substitute(b.clone()).unwrap();
        let to_bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(to_bits(&x), to_bits(&want), "{n} rows, half-bandwidth {bw}");
        let a = band(n, bw, 5);
        for (r, b) in b.iter().enumerate() {
            let sum: f64 = (0..n)
                .map(|s| a.index(r, s).map_or(0.0, |i| a.a[i]) * x[s])
                .sum();
            assert!((sum - b).abs() < 1e-10, "row {r} of {n}: {sum} for {b}");
        }
    }
}

#[test]
fn a_band_that_is_not_definite_is_refused_over_threads_as_alone() {
    for bad in [0, 5, 100, 202] {
        let mut m = band(203, 37, 3);
        // (a diagonal entry made negative: that row's pivot is not positive)
        m.add(bad, bad, -1.0e6);
        let mut again = band(203, 37, 3);
        again.add(bad, bad, -1.0e6);
        assert_eq!(
            m.factor_alone().err(),
            Some(LinearSolveFailure::FitSingular)
        );
        assert_eq!(
            again.factor_shared(4).err(),
            Some(LinearSolveFailure::FitSingular),
            "row {bad}"
        );
    }
}

/// `solve_columns` on the blocks (two patches' banded interiors and shared unknowns, eliminated
/// by their Schur complement) against a direct dense Cholesky solve of the same matrix, for three
/// right-hand sides: each column agrees with the direct solve to rounding, and with the
/// one-column block solve bit for bit; the dense and banded storages likewise.
#[test]
fn the_schur_solve_of_several_columns_is_the_direct_solve_and_each_one_column_solve() {
    // 2 patches of 6 interior unknowns each and 3 shared ones; each patch couples to the
    // shared unknowns, never to the other patch: a definite matrix from a fixed sequence
    let n = 15;
    let owner: Vec<Option<usize>> = (0..n)
        .map(|x| match x {
            0..=5 => Some(0),
            6..=11 => Some(1),
            _ => None,
        })
        .collect();
    let mut state = 5u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 11) as f64) / ((1u64 << 53) as f64) - 0.5
    };
    let mut entries: Vec<(usize, usize, f64)> = Vec::new();
    for r in 0..n {
        entries.push((r, r, 8.0 + next()));
        for c in r + 1..n {
            let (a, b) = (owner[r], owner[c]);
            let near = c - r <= 2;
            let allowed = match (a, b) {
                (Some(x), Some(y)) => x == y && near,
                _ => true,
            };
            if allowed {
                let v = next();
                entries.push((r, c, v));
                entries.push((c, r, v));
            }
        }
    }
    let columns: Vec<Vec<f64>> = (0..3)
        .map(|k| {
            (0..n)
                .map(|i| ((i * 7 + k * 3) % 11) as f64 - 5.0)
                .collect()
        })
        .collect();
    let blocks = || {
        let mut m = Normal::blocks(owner.clone()).unwrap();
        for &(r, c, v) in &entries {
            m.add(r, c, v);
        }
        m
    };
    let dense = || {
        let mut m = Normal::new(n, n).unwrap();
        for &(r, c, v) in &entries {
            m.add(r, c, v);
        }
        m
    };
    let bits = |x: &[f64]| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let all = blocks().solve_columns(&columns).unwrap();
    let direct = dense().solve_columns(&columns).unwrap();
    for (k, col) in columns.iter().enumerate() {
        let one = blocks().solve(col.clone()).unwrap();
        assert_eq!(
            bits(&all[k]),
            bits(&one),
            "column {k}: the one-column solve"
        );
        let alone = dense().solve(col.clone()).unwrap();
        assert_eq!(
            bits(&direct[k]),
            bits(&alone),
            "column {k}: dense, one column"
        );
        for (a, b) in all[k].iter().zip(&direct[k]) {
            assert!(
                (a - b).abs() <= 1e-12 * (1.0 + b.abs()),
                "column {k}: {a} against {b}"
            );
        }
    }
    let banded = band(40, 4, 9);
    let rhs: Vec<Vec<f64>> = (0..2)
        .map(|k| (0..40).map(|i| ((i * 5 + k) % 9) as f64 - 4.0).collect())
        .collect();
    let mut normal = Normal::new(40, 4).unwrap();
    for r in 0..40 {
        for s in r..(r + 5).min(40) {
            normal.add(r, s, banded.index(r, s).map_or(0.0, |i| banded.a[i]));
        }
    }
    let both = normal.solve_columns(&rhs).unwrap();
    let factor = band(40, 4, 9).factor_rows().unwrap();
    for (k, b) in rhs.iter().enumerate() {
        assert_eq!(bits(&both[k]), bits(&factor.substitute(b.clone()).unwrap()));
    }
}

/// Twelve points in a row, each held to zero by a weak spring and to the next by springs of
/// stiffness `w` and `3w` in turn. Twelve times a weak spring's load on the first moves all by 1
/// (to `12/w`): the stiffer the springs, the more of the weak ones is lost to rounding.
fn springs(w: f64) -> Normal {
    let mut m = Normal::new(12, 12).unwrap();
    for i in 0..12 {
        m.add(i, i, 1.0);
    }
    for i in 0..11 {
        let w = if i % 2 == 1 { 3.0 * w } else { w };
        for (r, s, v) in [(i, i, w), (i + 1, i + 1, w), (i, i + 1, -w), (i + 1, i, -w)] {
            m.add(r, s, v);
        }
    }
    m
}

#[test]
fn a_well_conditioned_refined_solve_is_the_plain_solve_bit_for_bit() {
    let b: Vec<f64> = (0..40).map(|i| (i as f64 * 0.37).det_sin()).collect();
    // Banded, dense and in blocks, with the same entries.
    let source = band(40, 3, 7);
    let fill = |mut m: Normal| {
        for r in 0..40usize {
            for s in r.saturating_sub(3)..(r + 4).min(40) {
                let v = source.a[source.index(r, s).unwrap()];
                m.add(r, s, v);
            }
        }
        m
    };
    let owner = (0..40)
        .map(|i| match i {
            0..=17 => Some(0),
            18..=21 => None,
            _ => Some(1),
        })
        .collect();
    for m in [
        fill(Normal::new(40, 3).unwrap()),
        fill(Normal::new(40, 39).unwrap()),
        fill(Normal::blocks(owner).unwrap()),
    ] {
        let x = m.clone().solve(b.clone()).unwrap();
        let (measured, moved) = m.clone().solve_measured(&b).unwrap();
        assert!(measured == x && moved < 1e-12, "{moved}");
        let left = m.times(&x);
        for (y, b) in left.iter().zip(&b) {
            assert!((y - b).abs() < 1e-12, "{y} for {b}");
        }
        let refined = m.solve_refined(&b).unwrap();
        assert!(x
            .iter()
            .zip(&refined)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
    }
}

#[test]
fn a_solution_moved_by_rounding_is_refined_and_an_undecided_one_is_refused() {
    let mut load = vec![0.0; 12];
    load[0] = 12.0;
    let far = |x: &[f64]| x.iter().fold(0.0f64, |e, x| e.max((x - 1.0).abs()));
    let plain = far(&springs(3e13).solve(load.clone()).unwrap());
    let refined = far(&springs(3e13).solve_refined(&load).unwrap());
    assert!(plain > 1e-3, "{plain}");
    assert!(refined < 1e-4, "{refined}");
    let (_, moved) = springs(3e13).solve_measured(&load).unwrap();
    assert!(moved > 1e-3, "{moved}");
    // Stiffer still, the plain solve says nothing and is 3 % off; no correction settles it.
    assert!(far(&springs(1e14).solve(load.clone()).unwrap()) > 0.01);
    assert_eq!(
        springs(1e14).solve_refined(&load),
        Err(LinearSolveFailure::PatchSingular)
    );
}
