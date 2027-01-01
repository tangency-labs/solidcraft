//! NACA 4- and 5-digit airfoils from their number, by the formulas NACA published (Reports 460, 537
//! and 610; NASA TM 4741 collects them). The section comes back as an [`Airfoil`], as if its
//! coordinates had been read from a file: chord units, in Selig order.
//!
//! - **4 digits**, `2412`: camber 2 % of the chord, at 40 % of it, thickness 12 %.
//! - **5 digits**, `23012`: design lift coefficient 0.15 × 2, camber's highest point at 30/2 % of the
//!   chord, 0 for a plain or 1 for a reflexed camber line, thickness 12 %.
//!
//! The thickness is laid off square to the camber line, so the nose of a cambered section reaches
//! a hair before `x = 0` and its trailing edge stands square to the camber line at `x = 1`.

use cad_geom::det::DetMath;
use cad_values::Vec2;

use crate::{Airfoil, AirfoilFormat, IoError, Result};

/// Points on each side from the nose to the trailing edge, the nose not counted. They are spaced
/// by equal steps of the angle whose cosine is the chord position, closest at the nose.
const STEPS: usize = 40;

/// The plain camber lines of the 5-digit sections for a design lift coefficient of 0.3: where the
/// cubic front ends, and its factor k1. The second digit, 1 to 5, picks the row.
const PLAIN: [(f64, f64); 5] = [(0.0580, 361.400), (0.1260, 51.640), (0.2025, 15.957), (0.2900, 6.643), (0.3910, 3.230)];

/// The reflexed camber lines, with the ratio k2/k1 of the rear to the front. Digits 2 to 5.
#[allow(clippy::approx_constant)] // 0.318 is a chord position from the published table, not 1/π
const REFLEXED: [(f64, f64, f64); 4] = [(0.1300, 51.990, 0.000764), (0.2170, 15.793, 0.00677), (0.3180, 6.520, 0.0303), (0.4410, 3.191, 0.1355)];

/// A camber line in chord units.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Camber {
    None,
    /// Two parabolas that meet level at `at`, `height` above the chord.
    Four {
        height: f64,
        at: f64,
    },
    /// A cubic up to `end`, then a straight line (`rear` 0) or another cubic; `k` is k1 / 6.
    Five {
        end: f64,
        k: f64,
        rear: Option<f64>,
    },
}

impl Camber {
    /// The height and the slope at `x`.
    fn at(self, x: f64) -> (f64, f64) {
        match self {
            Camber::None => (0.0, 0.0),
            Camber::Four { height, at } => {
                let (below, k) = if x < at { (0.0, height / (at * at)) } else { (1.0 - 2.0 * at, height / ((1.0 - at) * (1.0 - at))) };
                (k * (below + 2.0 * at * x - x * x), 2.0 * k * (at - x))
            }
            Camber::Five { end: m, k, rear: None } => {
                if x < m {
                    (k * x * (x * x - 3.0 * m * x + m * m * (3.0 - m)), k * (3.0 * x * x - 6.0 * m * x + m * m * (3.0 - m)))
                } else {
                    (k * m * m * m * (1.0 - x), -k * m * m * m)
                }
            }
            Camber::Five { end: m, k, rear: Some(ratio) } => {
                let share = if x < m { 1.0 } else { ratio };
                let (d, fall) = (x - m, ratio * (1.0 - m) * (1.0 - m) * (1.0 - m) + m * m * m);
                (k * (share * d * d * d - fall * x + m * m * m), k * (3.0 * share * d * d - fall))
            }
        }
    }
}

/// The camber line and the thickness (a share of the chord) that `digits` stand for.
fn section(digits: &[u8]) -> Result<(Camber, f64)> {
    let invalid = |why: &str| Err(IoError::Invalid(why.to_string()));
    let (camber, tens, ones) = match *digits {
        [0, _, tens, ones] => (Camber::None, tens, ones),
        [_, 0, _, _] => return invalid("the second digit says where the camber is highest: 1 to 9"),
        [height, at, tens, ones] => (Camber::Four { height: f64::from(height) / 100.0, at: f64::from(at) / 10.0 }, tens, ones),
        [0, ..] => return invalid("a 5-digit number starts with 1 to 9"),
        [lift, at, reflex, tens, ones] => {
            // The tables are for a design lift coefficient of 0.3, which the digit 2 stands for.
            let k = |k1: f64| k1 * f64::from(lift) / 2.0 / 6.0;
            let camber = match reflex {
                0 => usize::from(at).checked_sub(1).and_then(|i| PLAIN.get(i)).map(|&(end, k1)| Camber::Five { end, k: k(k1), rear: None }),
                1 => usize::from(at).checked_sub(2).and_then(|i| REFLEXED.get(i)).map(|&(end, k1, ratio)| Camber::Five {
                    end,
                    k: k(k1),
                    rear: Some(ratio),
                }),
                _ => return invalid("the third digit of a 5-digit number is 0, or 1 for a reflexed camber line"),
            };
            match camber {
                Some(camber) => (camber, tens, ones),
                None if reflex == 0 => return invalid("the second digit of a 5-digit number is 1 to 5"),
                None => return invalid("the second digit of a reflexed 5-digit number is 2 to 5"),
            }
        }
        _ => return invalid("a NACA number has 4 or 5 digits, such as 2412 or 23012"),
    };
    let thickness = f64::from(10 * tens + ones) / 100.0;
    if thickness <= 0.0 {
        return invalid("the last two digits are the thickness: 01 to 99");
    }
    Ok((camber, thickness))
}

/// The NACA airfoil `number` stands for, `NACA 2412` or just `2412`. Its trailing edge is open, as the
/// published formula leaves it (0.252 % of the chord for a 12 % section), or `sharp`: the last factor
/// of the thickness is then 0.1036, the usual one that brings both sides together.
pub fn naca_airfoil(number: &str, sharp: bool) -> Result<Airfoil> {
    let text = number.trim();
    let text = match text.get(..4) {
        Some(word) if word.eq_ignore_ascii_case("naca") => text.get(4..).unwrap_or_default().trim_start(),
        _ => text,
    };
    // A longer number is refused by its length; six digits are enough to tell.
    let digits: Vec<u8> = text.chars().take(6).map(|c| c.to_digit(10).and_then(|d| u8::try_from(d).ok())).collect::<Option<_>>().unwrap_or_default();
    let (camber, thickness) = section(&digits)?;
    let last = if sharp { 0.1036 } else { 0.1015 };
    let side = |step: usize, up: f64| {
        let x: f64 = 0.5 * (1.0 - (std::f64::consts::PI * step as f64 / STEPS as f64).det_cos());
        let half = 5.0 * thickness * (0.2969 * x.sqrt() + x * (-0.1260 + x * (-0.3516 + x * (0.2843 - x * last))));
        // The four factors add up to 0.1036 only as written, not to the last bit.
        let half = if sharp && step == STEPS { 0.0 } else { half * up };
        let (height, slope) = camber.at(x);
        let square = half / (1.0 + slope * slope).sqrt();
        Vec2::new(x - square * slope, height + square)
    };
    let points: Vec<Vec2> = (0..=STEPS).rev().map(|i| side(i, 1.0)).chain((1..=STEPS).map(|i| side(i, -1.0))).collect();
    let te_gap = if sharp { 0.0 } else { 10.0 * thickness * 0.0021 };
    Ok(Airfoil { name: format!("NACA {text}"), format: AirfoilFormat::Selig, points, leading_edge: STEPS, te_gap })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::vec_geom::Vec2Geom;

    fn camber(number: &str) -> Camber {
        section(&number.bytes().map(|b| b - b'0').collect::<Vec<_>>()).unwrap().0
    }

    /// The two integrals thin-airfoil theory reads a camber line with: 2/π ∫ slope · cos(nθ) dθ.
    fn harmonic(c: Camber, n: f64) -> f64 {
        let steps = 20_000;
        let sum: f64 = (0..steps)
            .map(|i| {
                let a = std::f64::consts::PI * (f64::from(i) + 0.5) / f64::from(steps);
                c.at(0.5 * (1.0 - a.det_cos())).1 * (n * a).det_cos()
            })
            .sum();
        2.0 * sum / f64::from(steps)
    }

    /// NACA 0012: symmetric, 12.00 % thick at 30 % of the chord, open by 0.252 % at the end.
    #[test]
    fn a_symmetric_section_has_the_formulas_thickness() {
        let a = naca_airfoil("0012", false).unwrap();
        assert_eq!((a.name.as_str(), a.points.len(), a.leading_edge), ("NACA 0012", 2 * STEPS + 1, STEPS));
        assert_eq!(a.points[STEPS], Vec2::ZERO);
        for i in 0..=STEPS {
            let (up, down) = (a.points[i], a.points[2 * STEPS - i]);
            assert!((up.x - down.x).abs() < 1e-15 && (up.y + down.y).abs() < 1e-15, "{up:?} {down:?}");
        }
        let thickest = a.points.iter().map(|p| p.y).fold(0.0, f64::max);
        assert!((thickest - 0.06).abs() < 5e-5, "{thickest}");
        assert!((a.te_gap - 0.00252).abs() < 1e-12 && (a.points[0].dist(a.points[2 * STEPS]) - a.te_gap).abs() < 1e-12);
    }

    /// The camber line of 2412: 0 at both ends, 2 % high and level at 40 %, one curve on both sides of it.
    #[test]
    fn a_four_digit_camber_line_peaks_where_its_digits_say() {
        let c = camber("2412");
        assert_eq!(c.at(0.0).0, 0.0);
        assert!(c.at(1.0).0.abs() < 1e-15);
        for x in [0.4 - 1e-12, 0.4] {
            let (height, slope) = c.at(x);
            assert!((height - 0.02).abs() < 1e-12 && slope.abs() < 1e-11, "{height} {slope}");
        }
    }

    /// The published factors give what the digits promise by thin-airfoil theory: a design lift
    /// coefficient of 0.15 per unit of the first digit, the highest point at a twentieth of the chord
    /// per unit of the second, and for the reflexed lines no pitching moment about the quarter chord.
    #[test]
    fn five_digit_camber_lines_give_their_design_lift() {
        use std::f64::consts::PI;
        for (number, lift, highest, reflexed) in [
            ("21012", 0.3, 0.05, false),
            ("22012", 0.3, 0.10, false),
            ("23012", 0.3, 0.15, false),
            ("24012", 0.3, 0.20, false),
            ("25012", 0.3, 0.25, false),
            ("43012", 0.6, 0.15, false),
            ("22112", 0.3, 0.10, true),
            ("23112", 0.3, 0.15, true),
            ("24112", 0.3, 0.20, true),
            ("25112", 0.3, 0.25, true),
        ] {
            let c = camber(number);
            let (first, second) = (harmonic(c, 1.0), harmonic(c, 2.0));
            assert!((PI * first - lift).abs() < 0.03 * lift, "{number}: lift {}", PI * first);
            assert!(c.at(highest).1.abs() < 2e-3, "{number}: slope {} at {highest}", c.at(highest).1);
            assert!(c.at(1.0).0.abs() < 1e-5, "{number}: ends at {}", c.at(1.0).0);
            let moment = PI / 4.0 * (second - first);
            assert!(if reflexed { moment.abs() < 1.5e-3 } else { moment < -3e-3 }, "{number}: moment {moment}");
        }
    }

    /// The half thickness of a cambered section is measured square to its camber line.
    #[test]
    fn thickness_is_laid_off_square_to_the_camber_line() {
        let (plain, bent) = (naca_airfoil("0012", false).unwrap(), naca_airfoil("NACA 4412", false).unwrap());
        assert_eq!(bent.name, "NACA 4412");
        let c = camber("4412");
        for i in 0..STEPS {
            let (up, down) = (bent.points[i], bent.points[2 * STEPS - i]);
            assert!((up.dist(down) - 2.0 * plain.points[i].y).abs() < 1e-14);
            let middle = (up + down) * 0.5;
            let (height, slope) = c.at(middle.x);
            assert!((middle.y - height).abs() < 1e-14, "{middle:?}");
            assert!(((up.x - down.x) + (up.y - down.y) * slope).abs() < 1e-14);
        }
    }

    #[test]
    fn a_sharp_trailing_edge_ends_in_one_point() {
        for number in ["0012", "6409", "23112"] {
            let a = naca_airfoil(number, true).unwrap();
            assert_eq!(a.points.first(), a.points.last(), "{number}");
            assert_eq!(a.te_gap, 0.0);
        }
    }

    #[test]
    fn a_number_that_names_no_section_says_why() {
        for (number, why) in [
            ("", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("241", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("24123456789", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("24a2", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("naca", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("éé12", "a NACA number has 4 or 5 digits, such as 2412 or 23012"),
            ("2012", "the second digit says where the camber is highest: 1 to 9"),
            ("2400", "the last two digits are the thickness: 01 to 99"),
            ("03012", "a 5-digit number starts with 1 to 9"),
            ("26012", "the second digit of a 5-digit number is 1 to 5"),
            ("21112", "the second digit of a reflexed 5-digit number is 2 to 5"),
            ("23212", "the third digit of a 5-digit number is 0, or 1 for a reflexed camber line"),
        ] {
            let e = naca_airfoil(number, false).unwrap_err().to_string();
            assert!(e.contains(why), "{number}: {e}");
        }
        assert!(naca_airfoil(" naca 2412 ", false).is_ok() && naca_airfoil("NACA23012", true).is_ok());
    }
}
