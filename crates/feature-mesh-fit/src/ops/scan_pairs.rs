//! Scan alignment by pairs of points (#14354): what counts as a good fit, and which pair to look
//! at again. The fit itself is `cad_geom::pair_fit`'s.

use cad_geom::affine;
use cad_geom::pair_fit::{self, Pair, PairFitRefused, Side};
use cad_geom::rigid::Rigid3;
use cad_values::Vec3;

/// How far (mm) a pair may stay apart before the alignment warns: about what a good scan is off by.
pub const DEFAULT_PAIR_TOL: f64 = 0.1;

/// Without a wrong pair the others fit much better. One is worth a look when leaving it out at
/// least halves the root mean square distance.
const CHECK_SHARE: f64 = 0.5;

/// How well one pair fits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairResidual {
    /// The distance between its two points after the alignment, in mm.
    pub distance: f64,
    /// The root mean square distance of the other pairs, aligned without this one. `None` when
    /// they can't be aligned without it.
    pub rms_without: Option<f64>,
    /// The distance between this pair's points in that alignment.
    pub distance_without: Option<f64>,
}

/// The rigid alignment over all the pairs (`det(R) = +1`, scale one, every pair weighing the same).
#[derive(Clone, Debug, PartialEq)]
pub struct PairAlignment {
    /// Column-major 4×4 transform (`m[col][row]`, matching `solidcraft_doc::Mat`).
    pub column_major: [[f64; 4]; 4],
    /// Each pair, in the order given. None is ever left out of the alignment.
    pub pairs: Vec<PairResidual>,
    /// The root mean square of the pairs' distances, in mm.
    pub rms: f64,
    /// The largest of the pairs' distances, in mm.
    pub max: f64,
    /// Whether every pair is within the tolerance.
    pub within_tolerance: bool,
    /// The pairs worth checking, counted from zero. Always empty when every pair is within the
    /// tolerance, and with three pairs, where nothing tells a wrong one.
    pub check: Vec<usize>,
    /// How far the scan turns, in degrees, about whichever axis: at most 180.
    pub turn_deg: f64,
    /// Determinant of the 3×3 rotation submatrix (near `+1.0`).
    pub determinant: f64,
    /// Maximum absolute entry of `RᵀR − I` (near `0.0`).
    pub orthogonality_error: f64,
}

/// Aligns the scan's points (`.0`) with the reference's (`.1`).
///
/// # Errors
/// The reason in words, when the pairs fix no single placement.
pub fn align_pairs(pairs: &[([f64; 3], [f64; 3])], tol: f64) -> Result<PairAlignment, &'static str> {
    let pairs: Vec<Pair> = pairs.iter().map(|&(moving, fixed)| Pair { moving, fixed }).collect();
    let fit = pair_fit::fit_pairs(&pairs).map_err(words)?;
    let residuals: Vec<PairResidual> = fit
        .distances
        .iter()
        .zip(pair_fit::without_each(&pairs))
        .map(|(&distance, without)| PairResidual { distance, rms_without: without.map(|w| w.rms), distance_without: without.map(|w| w.distance) })
        .collect();
    let within_tolerance = fit.max <= tol;
    let check = if within_tolerance {
        Vec::new()
    } else {
        let suspect = |r: &PairResidual| r.rms_without.is_some_and(|rms| rms <= CHECK_SHARE * fit.rms);
        residuals.iter().enumerate().filter(|(_, r)| suspect(r)).map(|(k, _)| k).collect()
    };
    let [x, y, _, _] = fit.matrix.map(|[x, y, z, _]| Vec3::new(x, y, z));
    let turn = Rigid3::frame(Vec3::ZERO, x, y).map_or(0.0, |r| r.angle_to(&Rigid3::IDENTITY));
    Ok(PairAlignment {
        column_major: fit.matrix,
        pairs: residuals,
        rms: fit.rms,
        max: fit.max,
        within_tolerance,
        check,
        turn_deg: turn.to_degrees(),
        determinant: affine::linear_determinant(&fit.matrix),
        orthogonality_error: pair_fit::turn_error(&fit.matrix),
    })
}

fn words(refused: PairFitRefused) -> &'static str {
    match refused {
        PairFitRefused::TooFew => "at least three pairs of points are needed. Pick a third point away from the line.",
        PairFitRefused::NotFinite => "a point's coordinates are too large or are not numbers",
        PairFitRefused::Coincident(Side::Moving) => "the points on the scan are all at one place",
        PairFitRefused::Coincident(Side::Fixed) => "the points on the reference are all at one place",
        PairFitRefused::OnOneLine(Side::Moving) => "the points on the scan are nearly on one line. Pick a third point away from the line.",
        PairFitRefused::OnOneLine(Side::Fixed) => "the points on the reference are nearly on one line. Pick a third point away from the line.",
        PairFitRefused::Ambiguous => {
            "the scan can be turned several ways that fit the pairs equally well. Check that each pair is the same place on both."
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The numbers of the issue: a 40 × 24 × 10 mm part turned by 30 degrees and moved.
    const PAIRS: [([f64; 3], [f64; 3]); 4] = [
        ([100.0, 50.0, 20.0], [0.0, 0.0, 0.0]),
        ([134.641, 70.0, 20.0], [40.0, 0.0, 0.0]),
        ([122.641, 90.785, 20.0], [40.0, 24.0, 0.0]),
        ([100.0, 50.0, 30.0], [0.0, 0.0, 10.0]),
    ];

    #[test]
    fn a_pair_picked_a_millimetre_off_is_the_one_to_check() {
        let good = align_pairs(&PAIRS, DEFAULT_PAIR_TOL).unwrap();
        assert!(good.within_tolerance && good.max < 1e-3 && good.check.is_empty(), "{good:?}");
        assert!((good.turn_deg - 30.0).abs() < 1e-3, "{good:?}");

        let mut pairs = PAIRS;
        pairs[2].0[0] += 1.0;
        let off = align_pairs(&pairs, DEFAULT_PAIR_TOL).unwrap();
        assert!(!off.within_tolerance && (off.rms - 0.326).abs() < 1e-3, "{off:?}");
        assert_eq!(off.check, [2]);
        // The same distances are no fault to someone who asks for less.
        assert!(align_pairs(&pairs, 0.5).unwrap().check.is_empty());
        // Three pairs can't tell which of them is wrong.
        let three = align_pairs(&pairs[..3], 1e-6).unwrap();
        assert!(!three.within_tolerance && three.check.is_empty() && three.pairs.iter().all(|p| p.rms_without.is_none()), "{three:?}");
    }

    #[test]
    fn pairs_that_place_nothing_say_what_to_pick() {
        assert!(align_pairs(&PAIRS[..2], 0.1).unwrap_err().contains("third point away from the line"));
        let line = [PAIRS[0], PAIRS[1], (PAIRS[2].0, [20.0, 0.0, 0.0])];
        let says = align_pairs(&line, 0.1).unwrap_err();
        assert!(says.contains("reference") && says.contains("away from the line"), "{says}");
    }
}
