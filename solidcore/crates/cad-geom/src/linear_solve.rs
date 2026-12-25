//! Solves a sum `rest + c x` for `x`: which `x` keep it inside a window, how far `x` has to travel
//! when it is set anew for each value of the rest, and how much `x` itself may deviate.
//!
//! The rest is known by the two ends of its range ([`crate::linear_range`]). Every answer carries
//! the rounding bound with it: a window that is reached exactly on paper counts as reached.

/// The values a sum may take. A side that is `None` is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    /// The lowest value allowed.
    pub min: Option<f64>,
    /// The highest value allowed.
    pub max: Option<f64>,
}

/// The range of the part of the sum that is not solved for (`min <= max`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    /// Its lowest value.
    pub min: f64,
    /// Its highest value.
    pub max: f64,
    /// How far either end may be from the exact one.
    pub rounding: f64,
}

/// The one `x` that has to serve the whole range of the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fixed {
    /// Every `x` between these serves. A side that is `None` is open.
    Between {
        /// The lowest `x`.
        min: Option<f64>,
        /// The highest `x`.
        max: Option<f64>,
    },
    /// The rest is wider than the window.
    TooWide {
        /// The `x` that passes both ends of the window equally far, which is the least possible.
        closest: f64,
        /// How far it passes each of them.
        by: f64,
    },
}

/// The way an `x` that is set anew for each value of the rest has to cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Travel {
    /// One fixed `x` serves the whole range.
    NotNeeded,
    /// From one of these to the other, `from < to`. No shorter way serves.
    Between {
        /// The lowest `x` needed.
        from: f64,
        /// The highest `x` needed.
        to: f64,
    },
    /// What `x` itself adds is wider than the window, so no setting serves.
    TooWide {
        /// How far the best setting still passes each end of the window.
        by: f64,
    },
}

/// How far `x` may deviate from where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Allowance {
    /// The deviations the window leaves, each with its sign. A side that is `None` is open.
    Between {
        /// The lowest deviation, at most 0.
        lower: Option<f64>,
        /// The highest deviation, at least 0.
        upper: Option<f64>,
    },
    /// The rest alone passes the window.
    Outside {
        /// How far it passes the window's lower end, 0 when it does not.
        below: f64,
        /// How far it passes the window's upper end, 0 when it does not.
        above: f64,
        /// The rest would fit if it were moved, so it is not too wide.
        fits_when_moved: bool,
    },
}

/// Whether coefficients that were added up cancel but for rounding: 0.1 + 0.2 - 0.3 is 5.6e-17 in
/// doubles and 0 on paper.
#[must_use]
pub fn cancels(coefficients: &[f64]) -> bool {
    let sum: f64 = coefficients.iter().sum();
    let weight: f64 = coefficients.iter().map(|c| c.abs()).sum();
    sum.abs() <= (coefficients.len() as f64 + 1.0) * f64::EPSILON * weight
}

/// The `x` for which `rest + c x` stays inside `window` over the whole range of the rest. `None`
/// when `c` is 0, both sides of the window are open or a number is not finite.
#[must_use]
pub fn fixed(rest: Rest, c: f64, window: Window) -> Option<Fixed> {
    let rounding = check(rest, c, window)?;
    // c x lies between these.
    let low = window.min.map(|min| min - rest.min);
    let high = window.max.map(|max| max - rest.max);
    let found = match (low, high) {
        (Some(low), Some(high)) if low > high => {
            let (middle, by) = (low / 2.0 + high / 2.0, low / 2.0 - high / 2.0);
            let x = middle / c + 0.0;
            if by > rounding {
                Fixed::TooWide { closest: x, by }
            } else {
                Fixed::Between {
                    min: Some(x),
                    max: Some(x),
                }
            }
        }
        _ => {
            let (min, max) = divided(low, high, c);
            Fixed::Between { min, max }
        }
    };
    let finite = match found {
        Fixed::Between { min, max } => ends_finite(min, max),
        Fixed::TooWide { closest, by } => closest.is_finite() && by.is_finite(),
    };
    finite.then_some(found)
}

/// The shortest way of `x` that brings `rest + own + c x` inside `window` for every value of the
/// rest, where `own` is the range `x`'s own deviation adds to the sum whatever it is set to.
/// `None` as for [`fixed`].
#[must_use]
pub fn travel(rest: Rest, own: Rest, c: f64, window: Window) -> Option<Travel> {
    let whole = Rest {
        min: rest.min + own.min,
        max: rest.max + own.max,
        rounding: rest.rounding + own.rounding,
    };
    let Fixed::TooWide { .. } = fixed(whole, c, window)? else {
        return Some(Travel::NotNeeded);
    };
    // Only two closed sides can be too narrow.
    let (min, max) = window.min.zip(window.max)?;
    if let Fixed::TooWide { by, .. } = fixed(own, c, window)? {
        return Some(Travel::TooWide { by });
    }
    // At its highest rest the sum has to come down below `max`, at its lowest up above `min`.
    let (a, b) = ((max - whole.max) / c + 0.0, (min - whole.min) / c + 0.0);
    let (from, to) = (a.min(b), a.max(b));
    (from.is_finite() && to.is_finite()).then_some(Travel::Between { from, to })
}

/// How far `x` may deviate while `rest + c x` stays inside `window`, where the rest includes `x`
/// without deviation. `None` as for [`fixed`].
#[must_use]
pub fn allowance(rest: Rest, c: f64, window: Window) -> Option<Allowance> {
    let rounding = check(rest, c, window)?;
    let low = window.min.map(|min| min - rest.min);
    let high = window.max.map(|max| max - rest.max);
    let below = low.filter(|&by| by > rounding).unwrap_or(0.0);
    let above = high.map(|h| -h).filter(|&by| by > rounding).unwrap_or(0.0);
    if below > 0.0 || above > 0.0 {
        let fits_when_moved = !matches!(fixed(rest, c, window)?, Fixed::TooWide { .. });
        return (below.is_finite() && above.is_finite()).then_some(Allowance::Outside {
            below,
            above,
            fits_when_moved,
        });
    }
    let (lower, upper) = divided(low.map(|v| v.min(0.0)), high.map(|v| v.max(0.0)), c);
    ends_finite(lower, upper).then_some(Allowance::Between { lower, upper })
}

/// Both ends over `c`, the lower one first. `+ 0.0` turns a negative zero into a plain one.
fn divided(low: Option<f64>, high: Option<f64>, c: f64) -> (Option<f64>, Option<f64>) {
    let (low, high) = (low.map(|v| v / c + 0.0), high.map(|v| v / c + 0.0));
    if c < 0.0 { (high, low) } else { (low, high) }
}

fn ends_finite(min: Option<f64>, max: Option<f64>) -> bool {
    [min, max].into_iter().flatten().all(f64::is_finite)
}

/// The rounding of a difference between the window and the rest, or `None` for numbers nothing can
/// be solved with. The window's ends are each stored within half an epsilon of their decimal, and
/// the difference rounds once more.
fn check(rest: Rest, c: f64, window: Window) -> Option<f64> {
    let numbers = [rest.min, rest.max, rest.rounding, c];
    if c == 0.0 || !numbers.iter().all(|v| v.is_finite()) || !ends_finite(window.min, window.max) {
        return None;
    }
    let widest = window
        .min
        .or(window.max)?
        .abs()
        .max(window.max.map_or(0.0, f64::abs));
    let rounding =
        2.0 * rest.rounding + 2.0 * f64::EPSILON * (widest + rest.min.abs().max(rest.max.abs()));
    rounding.is_finite().then_some(rounding)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rest(min: f64, max: f64) -> Rest {
        Rest {
            min,
            max,
            rounding: 1e-15,
        }
    }

    fn window(min: f64, max: f64) -> Window {
        Window {
            min: Some(min),
            max: Some(max),
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    /// 0.40 to 0.60 less x in 0.15 to 0.35: x <= 0.40 - 0.15 and x >= 0.60 - 0.35, so x = 0.25.
    #[test]
    fn a_window_as_wide_as_the_rest_leaves_one_value() {
        let Some(Fixed::Between {
            min: Some(min),
            max: Some(max),
        }) = fixed(rest(0.4, 0.6), -1.0, window(0.15, 0.35))
        else {
            panic!()
        };
        assert!(near(min, 0.25) && near(max, 0.25) && min <= max);
        // With 0.01 more at either end: 0.22 wide against 0.20.
        let Some(Fixed::TooWide { closest, by }) =
            fixed(rest(0.39, 0.61), -1.0, window(0.15, 0.35))
        else {
            panic!()
        };
        assert!(near(closest, 0.25) && near(by, 0.01));
    }

    #[test]
    fn an_open_side_stays_open_and_changes_ends_with_the_sign() {
        let only_min = Window {
            min: Some(1.0),
            max: None,
        };
        assert_eq!(
            fixed(rest(3.0, 4.0), 2.0, only_min),
            Some(Fixed::Between {
                min: Some(-1.0),
                max: None
            })
        );
        assert_eq!(
            fixed(rest(3.0, 4.0), -2.0, only_min),
            Some(Fixed::Between {
                min: None,
                max: Some(1.0)
            })
        );
        assert_eq!(
            travel(rest(3.0, 9.0), rest(0.0, 0.0), 1.0, only_min),
            Some(Travel::NotNeeded)
        );
    }

    /// Rest 0 to 1, window 0.4 to 0.6: x from 0.6 - 1 to 0.4 - 0. With ±0.05 of its own the window
    /// is 0.45 to 0.55 and the way 0.1 longer; ±0.15 passes the window by 0.05 at any setting.
    #[test]
    fn travel_covers_both_ends_of_the_rest() {
        let way = |own: f64, c: f64| {
            travel(rest(0.0, 1.0), rest(-own, own), c, window(0.4, 0.6)).unwrap()
        };
        let Travel::Between { from, to } = way(0.0, 1.0) else {
            panic!()
        };
        assert!(near(from, -0.4) && near(to, 0.4));
        let Travel::Between { from, to } = way(0.05, -2.0) else {
            panic!()
        };
        assert!(near(from, -0.225) && near(to, 0.225));
        let Travel::TooWide { by } = way(0.15, 1.0) else {
            panic!()
        };
        assert!(near(by, 0.05));
    }

    #[test]
    fn an_allowance_is_what_the_window_leaves() {
        let Some(Allowance::Between {
            lower: Some(lower),
            upper: Some(upper),
        }) = allowance(rest(0.5, 0.6), -2.0, window(0.2, 0.8))
        else {
            panic!()
        };
        // 0.2 up and 0.3 down in the sum, halved and turned round.
        assert!(near(lower, -0.1) && near(upper, 0.15));
        for (r, below, above, moved) in [
            (rest(0.1, 0.4), 0.1, 0.0, true),
            (rest(0.1, 0.9), 0.1, 0.1, false),
            (rest(0.7, 1.5), 0.0, 0.7, false),
        ] {
            let Some(Allowance::Outside {
                below: b,
                above: a,
                fits_when_moved,
            }) = allowance(r, 1.0, window(0.2, 0.8))
            else {
                panic!()
            };
            assert!(near(b, below) && near(a, above), "{b} {a}");
            assert_eq!(fits_when_moved, moved);
        }
    }

    #[test]
    fn coefficients_that_cancel_on_paper_cancel() {
        assert!(0.1 + 0.2 - 0.3 != 0.0);
        assert!(cancels(&[0.1, 0.2, -0.3]));
        assert!(cancels(&[]));
        assert!(!cancels(&[1.0, -1.0, 1e-9]));
    }

    #[test]
    fn what_cannot_be_solved_is_none() {
        let (r, w) = (rest(0.0, 1.0), window(0.0, 1.0));
        assert_eq!(fixed(r, 0.0, w), None);
        assert_eq!(fixed(r, f64::NAN, w), None);
        assert_eq!(fixed(rest(f64::NEG_INFINITY, 1.0), 1.0, w), None);
        assert_eq!(fixed(r, 1.0, Window::default()), None);
        assert_eq!(fixed(r, 1e-320, window(0.0, 2.0)), None);
        assert_eq!(fixed(r, 1.0, window(0.0, f64::INFINITY)), None);
        assert_eq!(allowance(r, 1e-320, window(-1.0, 2.0)), None);
        assert_eq!(
            travel(rest(-1e308, 1e308), r, 1.0, window(-1e308, 0.0)),
            None
        );
    }
}
