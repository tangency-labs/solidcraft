//! The limits of an ISO 286 fit code, for the codes whose zone starts at the nominal: `H`, a hole
//! that is never smaller, and `h`, a shaft that is never larger, in grades 6 to 11 up to 500 mm. Every
//! other code gives none here: its letter's own deviation isn't known yet.
//!
//! The width of the zone is worked out by the published rule for the standard tolerances: a unit
//! i = 0.45 ∛D + 0.001 D (micrometres, D in millimetres), with D the geometric mean of the size step
//! the nominal is in, times the grade's factor, rounded. The standard's own values are not the rounded
//! rule everywhere ([`KEPT`] lists where), and they are the ones that count.

use cad_geom::det::DetMath;

/// The size steps, each up to and with its value in millimetres. The first one starts at 1 mm for the
/// rule and holds every smaller size.
const STEPS: [f64; 13] = [3.0, 6.0, 10.0, 18.0, 30.0, 50.0, 80.0, 120.0, 180.0, 250.0, 315.0, 400.0, 500.0];

/// How many units wide each grade is.
const GRADES: [(&str, f64); 6] = [("6", 10.0), ("7", 16.0), ("8", 25.0), ("9", 40.0), ("10", 64.0), ("11", 100.0)];

/// Where the standard's value isn't the rounded rule: the grade, the step by its upper end, and the
/// width in micrometres.
const KEPT: [(&str, f64, f64); 20] = [
    ("6", 3.0, 6.0),
    ("6", 6.0, 8.0),
    ("6", 400.0, 36.0),
    ("6", 500.0, 40.0),
    ("7", 3.0, 10.0),
    ("7", 10.0, 15.0),
    ("7", 18.0, 18.0),
    ("7", 500.0, 63.0),
    ("9", 3.0, 25.0),
    ("9", 6.0, 30.0),
    ("10", 3.0, 40.0),
    ("10", 6.0, 48.0),
    ("10", 10.0, 58.0),
    ("10", 18.0, 70.0),
    ("11", 3.0, 60.0),
    ("11", 6.0, 75.0),
    ("11", 50.0, 160.0),
    ("11", 80.0, 190.0),
    ("11", 400.0, 360.0),
    ("11", 500.0, 400.0),
];

/// The lower and the upper deviation of fit `code` at `nominal`, in millimetres: `H7` at 20 is 0 and
/// 0.021. `None` for a code that isn't known here and a size outside the steps.
pub fn fit_deviations(code: &str, nominal: f64) -> Option<[f64; 2]> {
    let hole = code.starts_with('H');
    let grade = code.strip_prefix(['H', 'h'])?;
    let width = width(grade, nominal)? / 1000.0;
    Some(if hole { [0.0, width] } else { [-width, 0.0] })
}

/// How wide `grade`'s zone is at `nominal`, in micrometres.
fn width(grade: &str, nominal: f64) -> Option<f64> {
    if !(nominal.is_finite() && nominal > 0.0) {
        return None;
    }
    let (grade, factor) = GRADES.into_iter().find(|(name, _)| *name == grade)?;
    let at = STEPS.iter().position(|end| nominal <= *end)?;
    let end = *STEPS.get(at)?;
    if let Some((.., kept)) = KEPT.into_iter().find(|(of, step, _)| *of == grade && *step == end) {
        return Some(kept);
    }
    let start = at.checked_sub(1).and_then(|before| STEPS.get(before)).copied().unwrap_or(1.0);
    let mean = (start * end).sqrt();
    let wide = factor * (0.45 * mean.det_cbrt() + 0.001 * mean);
    // Whole micrometres up to 100, then steps of 5, and of 10 from 200.
    let step = if wide <= 100.0 {
        1.0
    } else if wide <= 200.0 {
        5.0
    } else {
        10.0
    };
    Some((wide / step).round() * step)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard tolerances IT6 to IT11 of ISO 286-1, in micrometres, by size step.
    const WIDTHS: [(&str, [f64; 13]); 6] = [
        ("6", [6.0, 8.0, 9.0, 11.0, 13.0, 16.0, 19.0, 22.0, 25.0, 29.0, 32.0, 36.0, 40.0]),
        ("7", [10.0, 12.0, 15.0, 18.0, 21.0, 25.0, 30.0, 35.0, 40.0, 46.0, 52.0, 57.0, 63.0]),
        ("8", [14.0, 18.0, 22.0, 27.0, 33.0, 39.0, 46.0, 54.0, 63.0, 72.0, 81.0, 89.0, 97.0]),
        ("9", [25.0, 30.0, 36.0, 43.0, 52.0, 62.0, 74.0, 87.0, 100.0, 115.0, 130.0, 140.0, 155.0]),
        ("10", [40.0, 48.0, 58.0, 70.0, 84.0, 100.0, 120.0, 140.0, 160.0, 185.0, 210.0, 230.0, 250.0]),
        ("11", [60.0, 75.0, 90.0, 110.0, 130.0, 160.0, 190.0, 220.0, 250.0, 290.0, 320.0, 360.0, 400.0]),
    ];

    #[test]
    fn each_grade_has_its_width_in_each_size_step_and_a_step_holds_its_upper_end() {
        for (grade, widths) in WIDTHS {
            let mut start = 0.0;
            for (end, wide) in STEPS.into_iter().zip(widths) {
                for nominal in [start + 1e-6, (start + end) / 2.0, end] {
                    assert_eq!(fit_deviations(&format!("H{grade}"), nominal), Some([0.0, wide / 1000.0]), "H{grade} at {nominal}");
                    assert_eq!(fit_deviations(&format!("h{grade}"), nominal), Some([-wide / 1000.0, 0.0]), "h{grade} at {nominal}");
                }
                start = end;
            }
        }
    }

    #[test]
    fn a_fit_that_is_not_known_has_no_limits() {
        for code in ["", "H", "h", "G7", "g6", "JS7", "js6", "H5", "H12", "H07", "H7 ", "7", "HH7", "Hh7", "Ⱨ7", "H\u{0}7"] {
            assert_eq!(fit_deviations(code, 20.0), None, "{code:?}");
        }
        for nominal in [0.0, -20.0, 500.1, 1e300, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(fit_deviations("H7", nominal), None, "{nominal}");
        }
    }
}
