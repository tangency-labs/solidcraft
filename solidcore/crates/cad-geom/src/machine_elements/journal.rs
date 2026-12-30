//! A journal in a plain bushing: the clearance that is left when both are warm, and the oil film
//! that carries the load in a short one.

use std::f64::consts::PI;

use super::{finite, sliding_speed};

/// A round part whose diameter is known at one temperature and that has since become warmer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarmPart {
    /// At the temperature it was measured at.
    pub diameter: f64,
    /// How much of its length a length grows by for each kelvin, 1/K.
    pub expansion: f64,
    /// How much warmer it is now, K; negative when it is colder.
    pub rise: f64,
}

/// What is left between a bore and the journal in it when both are warm, on the diameter:
/// `D(1 + α·ΔT)` of the bore less that of the journal. Negative when the journal has outgrown the
/// bore. Both grow freely: nothing around the bushing holds it back.
#[must_use]
pub fn warm_clearance(bore: WarmPart, journal: WarmPart) -> Option<f64> {
    // The growth on its own, so that a small clearance keeps its digits.
    let grown = |p: WarmPart| {
        let share = p.expansion * p.rise;
        (p.diameter > 0.0 && share > -1.0).then_some(p.diameter * share)
    };
    finite((bore.diameter - journal.diameter) + (grown(bore)? - grown(journal)?))
}

/// The longest bushing the short solution is given for, as a share of its diameter.
pub const SHORT_LENGTH: f64 = 0.5;
/// The farthest off centre it is given for, as a share of the way to the wall.
pub const SHORT_OFF_CENTRE: f64 = 0.7;
/// The share by which its film comes out too thick at most within those two limits, against a
/// solution of the whole Reynolds equation (`the_short_film_is_up_to_a_fifth_too_thick`).
pub const SHORT_TOO_THICK: f64 = 0.2;

/// A short plain bushing full of oil, with a journal that turns in it under a steady load.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortBushing {
    /// Of the bore, mm.
    pub diameter: f64,
    /// Along the axis, mm.
    pub length: f64,
    /// The clearance on the diameter.
    pub clearance: f64,
    /// The oil's dynamic viscosity in the film, mPa·s.
    pub viscosity: f64,
    /// How fast the journal turns, turns a minute.
    pub rpm: f64,
}

/// The film between a journal and its bushing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OilFilm {
    /// How far the journal is off centre, as a share of the way to the wall.
    pub off_centre: f64,
    /// The film where it is thinnest, mm, by the short solution.
    pub thinnest: f64,
    /// What is left of it when that solution is as far off as [`SHORT_TOO_THICK`] allows.
    pub at_least: f64,
}

/// Why there is no film to name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoFilm {
    /// The bushing is longer than [`SHORT_LENGTH`] of its diameter.
    TooLong,
    /// The journal would be farther off centre than [`SHORT_OFF_CENTRE`].
    TooFarOff,
    /// A size, the clearance, the viscosity or the speed is nothing, or no finite number.
    Nothing,
}

impl ShortBushing {
    /// The load it carries with its journal `off_centre`, a share from 0 to 1 of the way to the
    /// wall, N.
    ///
    /// Short means that the oil gets out at the ends and hardly along the way round. The Reynolds
    /// equation then gives, `θ` from where the film is thickest and `z` from the middle,
    /// `p = 3μU/(R·c²)·(l²/4 − z²)·e·sin θ/(1 + e·cos θ)³` on the half where the film narrows, and
    /// nothing on the other, where the oil tears off. Summed over the journal that is
    /// `μ·U·l³/(4c²) · e/(1 − e²)² · √(16e² + π²(1 − e²))`, with `c` half the clearance.
    #[must_use]
    pub fn load_at(&self, off_centre: f64) -> Option<f64> {
        let (e, c) = (off_centre, self.clearance / 2.0);
        let slides = 1000.0 * sliding_speed(self.diameter, self.rpm)?;
        let left = 1.0 - e * e;
        // 1 mPa·s is 1e-9 N·s/mm².
        let slender = self.length / c;
        let scale = 1e-9 * self.viscosity * slides / 4.0 * self.length * slender * slender;
        finite(scale * e / (left * left) * (16.0 * e * e + PI * PI * left).sqrt())
    }

    /// The film that carries `load`.
    ///
    /// # Errors
    /// Why there is none to name: the short solution holds only so far.
    pub fn film(&self, load: f64) -> Result<OilFilm, NoFilm> {
        let sizes = [
            self.diameter,
            self.length,
            self.clearance,
            self.viscosity,
            self.rpm.abs(),
        ];
        if !sizes.iter().all(|x| *x > 0.0 && x.is_finite()) || !load.is_finite() {
            return Err(NoFilm::Nothing);
        }
        if self.length > SHORT_LENGTH * self.diameter * (1.0 + 1e-9) {
            return Err(NoFilm::TooLong);
        }
        let load = load.abs();
        if self.load_at(SHORT_OFF_CENTRE).ok_or(NoFilm::Nothing)? < load {
            return Err(NoFilm::TooFarOff);
        }
        // The farther off centre, the more it carries: close in on the one place for the load.
        let (mut low, mut high) = (0.0, SHORT_OFF_CENTRE);
        loop {
            let middle = low + (high - low) / 2.0;
            if middle <= low || middle >= high {
                break;
            }
            if self.load_at(middle).ok_or(NoFilm::Nothing)? < load {
                low = middle;
            } else {
                high = middle;
            }
        }
        let thinnest = finite(self.clearance / 2.0 * (1.0 - high)).ok_or(NoFilm::Nothing)?;
        let at_least = thinnest / (1.0 + SHORT_TOO_THICK);
        Ok(OilFilm {
            off_centre: high,
            thinnest,
            at_least,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;

    fn cube(x: f64) -> f64 {
        x * x * x
    }

    /// By hand: 40 K more on a 20 mm steel journal at 12e-6 1/K is 9.6 µm, on a bronze bore of
    /// 20.05 mm at 18e-6 1/K 14.436 µm, so 50 µm become 54.836 µm. With the journal alone warm by
    /// 250 K, 60 µm of growth use up more than there is.
    #[test]
    fn a_warm_journal_and_bore_each_grow_by_their_own_share() {
        let bore = |rise| WarmPart {
            diameter: 20.05,
            expansion: 18e-6,
            rise,
        };
        let journal = |rise| WarmPart {
            diameter: 20.0,
            expansion: 12e-6,
            rise,
        };
        let close =
            |got: Option<f64>, want: f64| assert!((got.unwrap() - want).abs() < 1e-12, "{got:?}");
        close(warm_clearance(bore(0.0), journal(0.0)), 0.05);
        close(warm_clearance(bore(40.0), journal(40.0)), 0.054_836);
        close(warm_clearance(bore(0.0), journal(250.0)), -0.01);
        close(warm_clearance(bore(-40.0), journal(-40.0)), 0.045_164);
        assert_eq!(warm_clearance(bore(f64::NAN), journal(0.0)), None);
        assert_eq!(warm_clearance(bore(-1e5), journal(0.0)), None);
        assert_eq!(
            warm_clearance(
                WarmPart {
                    diameter: 0.0,
                    ..bore(0.0)
                },
                journal(0.0)
            ),
            None
        );
    }

    const BUSHING: ShortBushing = ShortBushing {
        diameter: 50.0,
        length: 25.0,
        clearance: 0.1,
        viscosity: 30.0,
        rpm: 1200.0,
    };

    /// By hand, half off centre: `U = π·50·20` = 1000π mm/s, `μ·U·l³/(4c²)` =
    /// 3e-8 · 1000π · 15625/0.01 = 46.875π N, and the shape gives 0.5/0.5625 · √(4 + 0.75π²).
    /// The film under that load is half of 0.05 mm.
    #[test]
    fn a_short_bushings_load_and_film_by_hand() {
        let load = 46.875 * PI * 0.5 / 0.5625 * (4.0 + 0.75 * PI * PI).sqrt();
        assert!((BUSHING.load_at(0.5).unwrap() / load - 1.0).abs() < 1e-12);
        for load in [load, -load] {
            let film = BUSHING.film(load).unwrap();
            assert!(
                (film.off_centre - 0.5).abs() < 1e-12 && (film.thinnest - 0.025).abs() < 1e-13,
                "{film:?}"
            );
            assert!((film.at_least - 0.025 / 1.2).abs() < 1e-13, "{film:?}");
        }
        let backwards = ShortBushing {
            rpm: -1200.0,
            ..BUSHING
        };
        assert_eq!(backwards.film(load), BUSHING.film(load));
        // Without a load the journal runs in the middle.
        assert!((BUSHING.film(0.0).unwrap().thinnest - 0.05).abs() < 1e-15);
    }

    #[test]
    fn a_film_is_named_only_where_the_short_solution_holds() {
        let long = ShortBushing {
            length: 25.1,
            ..BUSHING
        };
        assert_eq!(long.film(10.0), Err(NoFilm::TooLong));
        let most = BUSHING.load_at(SHORT_OFF_CENTRE).unwrap();
        assert!(BUSHING.film(most * 0.999).is_ok());
        assert_eq!(BUSHING.film(most * 1.001), Err(NoFilm::TooFarOff));
        for nothing in [
            ShortBushing {
                rpm: 0.0,
                ..BUSHING
            },
            ShortBushing {
                viscosity: 0.0,
                ..BUSHING
            },
            ShortBushing {
                clearance: -0.01,
                ..BUSHING
            },
            ShortBushing {
                diameter: f64::NAN,
                ..BUSHING
            },
            ShortBushing {
                clearance: 1e-200,
                ..BUSHING
            },
        ] {
            assert_eq!(nothing.film(10.0), Err(NoFilm::Nothing), "{nothing:?}");
        }
        assert_eq!(BUSHING.film(f64::INFINITY), Err(NoFilm::Nothing));
    }

    /// The pressure in the doc comment of [`ShortBushing::load_at`], summed up over the journal
    /// step by step, gives its closed form. Over the length `(l²/4 − z²)` sums to `l³/6`.
    #[test]
    fn the_short_solutions_load_is_the_sum_of_its_pressure() {
        for e in [0.05, 0.3, 0.7] {
            let steps = 2000;
            let (mut along, mut across) = (0.0, 0.0);
            for i in 0..steps {
                let angle = PI * (f64::from(i) + 0.5) / f64::from(steps);
                let (sin, cos) = det::sin_cos(angle);
                let pressure = e * sin / cube(1.0 + e * cos);
                along += pressure * cos;
                across += pressure * sin;
            }
            // 3μU/(R·c²) · l³/6 · R per radian, in μ·U·l³/(4c²): twice the sum.
            let shape = 2.0 * det::hypot(along, across) * PI / f64::from(steps);
            let scale = 46.875 * PI;
            assert!(
                (BUSHING.load_at(e).unwrap() / (shape * scale) - 1.0).abs() < 1e-5,
                "{e}"
            );
        }
    }

    /// The load of a journal `e` off centre in a bushing `share` of its diameter long, from the
    /// whole Reynolds equation `∂(H³·∂p/∂θ)/∂θ + (d/l)²·∂(H³·∂p/∂ζ)/∂ζ = −6e·sin θ` with
    /// `H = 1 + e·cos θ`, solved on a grid with no pressure below nothing. In the unit of
    /// [`ShortBushing::load_at`]'s shape.
    fn whole(e: f64, share: f64) -> f64 {
        const ROUND: usize = 120;
        const ALONG: usize = 12;
        let (turn, step) = (2.0 * PI / ROUND as f64, 1.0 / ALONG as f64);
        let gap = |i: f64| cube(1.0 + e * det::cos(i * turn));
        // From the middle of the bushing (0, mirrored) to its end (ALONG, no pressure).
        let mut p = vec![[0.0_f64; ALONG + 1]; ROUND];
        for _ in 0..4000 {
            let mut change = 0.0_f64;
            for i in 0..ROUND {
                let at = i as f64;
                let (next, last) = (gap(at + 0.5) / (turn * turn), gap(at - 0.5) / (turn * turn));
                let side = gap(at) / (share * step * share * step);
                let drive = 6.0 * e * det::sin(at * turn);
                for j in 0..ALONG {
                    let sum = next * p[(i + 1) % ROUND][j]
                        + last * p[(i + ROUND - 1) % ROUND][j]
                        + side * (p[i][j + 1] + p[i][j.abs_diff(1)])
                        + drive;
                    let new =
                        (p[i][j] + 1.7 * (sum / (next + last + 2.0 * side) - p[i][j])).max(0.0);
                    change = change.max((new - p[i][j]).abs());
                    p[i][j] = new;
                }
            }
            if change < 1e-9 {
                break;
            }
        }
        let (mut along, mut across) = (0.0, 0.0);
        for (i, row) in p.iter().enumerate() {
            let mean = (row[0] / 2.0 + row[1..].iter().sum::<f64>()) * step;
            along += mean * det::cos(i as f64 * turn) * turn;
            across += mean * det::sin(i as f64 * turn) * turn;
        }
        det::hypot(along, across) / (share * share)
    }

    /// Where the two agree the short bushing is very short; at its limits its film is the
    /// thickest beside the whole solution's, and never a fifth too thick.
    #[test]
    fn the_short_film_is_up_to_a_fifth_too_thick() {
        let one = 46.875 * PI;
        let too_thick = |share: f64, e: f64| {
            // `load_at` divided by its scale is the shape alone, for any length.
            let film = BUSHING.film(whole(e, share) * one).unwrap();
            (1.0 - film.off_centre) / (1.0 - e) - 1.0
        };
        assert!(too_thick(0.1, 0.4).abs() < 0.01);
        let mut most = 0.0_f64;
        for share in [0.25, SHORT_LENGTH] {
            for e in [0.2, 0.5, SHORT_OFF_CENTRE] {
                let more = too_thick(share, e);
                assert!(more > 0.0 && more < SHORT_TOO_THICK, "{share} {e}: {more}");
                most = most.max(more);
            }
        }
        assert!((0.15..0.18).contains(&most), "{most}");
    }
}
