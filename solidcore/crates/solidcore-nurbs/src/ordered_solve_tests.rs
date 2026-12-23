use super::*;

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

/// `[[4, 1], [1, 3]]·x = [1, 2]` has `x = [1/11, 7/11]`. A factor of `[[5, 1], [1, 4]]` in its
/// place leaves an error that shrinks by `M⁻¹` each correction (`M` that matrix, its eigenvalues
/// `(9 ± √5) / 2 > 3`), so refinement against the true equations reaches the solution. With the
/// identity's factor, from `x = [1, 2]` the first correction is `[−5, −5]` and the next
/// `[20, 15]`: not converging, so the first solution comes back.
#[test]
fn refinement_reaches_the_equations_solution_or_keeps_the_first() {
    let factor = |m: [[f64; 2]; 2]| {
        let mut normal = Normal::new(2, 1).unwrap();
        for (r, row) in m.iter().enumerate() {
            for (s, v) in row.iter().enumerate() {
                normal.add(r, s, *v);
            }
        }
        normal.factor().unwrap()
    };
    let gradient = |x: &[f64]| vec![1.0 - 4.0 * x[0] - x[1], 2.0 - x[0] - 3.0 * x[1]];
    let near = factor([[5.0, 1.0], [1.0, 4.0]]);
    let x = near
        .refine(near.solve(vec![1.0, 2.0]).unwrap(), gradient)
        .unwrap();
    assert!((x[0] - 1.0 / 11.0).abs() < 1e-7, "{x:?}");
    assert!((x[1] - 7.0 / 11.0).abs() < 1e-7, "{x:?}");
    let far = factor([[1.0, 0.0], [0.0, 1.0]]);
    let x = far.refine(vec![1.0, 2.0], gradient).unwrap();
    assert_eq!(
        x.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        [1.0_f64.to_bits(), 2.0_f64.to_bits()]
    );
}
