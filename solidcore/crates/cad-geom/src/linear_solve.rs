//! Solves a sum `rest + c x` for `x`: which `x` keep it inside a window, whether one of them serves
//! the whole range of the rest, and what `x` has to reach when it is set anew for each value of it.
//!
//! The rest is known by the two ends of its range ([`crate::linear_range`]). Every answer allows
//! for rounding: a window that is reached exactly on paper counts as reached.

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

/// What the window asks of `x` over the whole range of the rest: at least `min` and at most `max`.
///
/// When `min <= max`, each `x` between them serves every value of the rest. When `min > max`, no
/// single `x` does, and an `x` set anew for each value has to reach from `max` up to `min`: either
/// way it must be able to come down to `max` and to go up to `min`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The lowest `x` that serves the most demanding value of the rest. `None` when any low one does.
    pub min: Option<f64>,
    /// The highest `x` that does. `None` when any high one does.
    pub max: Option<f64>,
    /// How far `min` and `max` move over the range of the rest: its width over `|c|`.
    pub slide: f64,
    /// Differences of `x` up to this are rounding.
    pub rounding: f64,
}

/// A closed range of `x`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// The value in the middle.
    pub middle: f64,
    /// How far the ends are from it.
    pub half: f64,
    /// How far they are from each other.
    pub width: f64,
}

/// Whether coefficients that were added up cancel but for rounding: 0.1 + 0.2 - 0.3 is 5.6e-17 in
/// doubles and 0 on paper.
#[must_use]
pub fn cancels(coefficients: &[f64]) -> bool {
    let sum: f64 = coefficients.iter().sum();
    let weight: f64 = coefficients.iter().map(|c| c.abs()).sum();
    sum.abs() <= (coefficients.len() as f64 + 1.0) * f64::EPSILON * weight
}

/// What `window` asks of `x`. `None` when `c` is 0, both sides of the window are open, a number is
/// not finite or the answer grows past a double.
///
/// The rounding: each end of the window and of the rest is off by at most `rest.rounding` or half
/// an epsilon of itself, and their difference and the division round once more each. Twice the sum
/// of these covers both ends together.
#[must_use]
pub fn bounds(rest: Rest, c: f64, window: Window) -> Option<Bounds> {
    if c == 0.0 || !c.is_finite() || (window.min.is_none() && window.max.is_none()) {
        return None;
    }
    let low = window.min.map(|min| (min - rest.min) / c + 0.0);
    let high = window.max.map(|max| (max - rest.max) / c + 0.0);
    let (min, max) = if c < 0.0 { (high, low) } else { (low, high) };
    let ends = [window.min, window.max].into_iter().flatten().map(f64::abs);
    let largest = ends.fold(rest.min.abs().max(rest.max.abs()), f64::max);
    let found = Bounds {
        min,
        max,
        slide: (rest.max - rest.min) / c.abs(),
        rounding: (4.0 * rest.rounding + 8.0 * f64::EPSILON * largest) / c.abs(),
    };
    let numbers = [min, max, Some(found.slide), Some(found.rounding)];
    numbers
        .into_iter()
        .flatten()
        .all(f64::is_finite)
        .then_some(found)
}

impl Bounds {
    /// How much further apart the two demands are than one `x` can serve. 0 when one can.
    #[must_use]
    pub fn short_by(&self) -> f64 {
        self.min
            .zip(self.max)
            .map_or(0.0, |(min, max)| past(min - max, self.rounding))
    }

    /// The middle of `min` and `max`, or the one there is when the other side is open.
    #[must_use]
    pub fn middle(&self) -> f64 {
        match (self.min, self.max) {
            (Some(min), Some(max)) => f64::midpoint(min, max),
            (min, max) => min.or(max).unwrap_or(0.0),
        }
    }

    /// The `x` that serve the whole range of the rest, `min <= max`, or `None` when none does.
    #[must_use]
    pub fn one_for_all(&self) -> Option<(Option<f64>, Option<f64>)> {
        if self.short_by() > 0.0 {
            return None;
        }
        // A single value, a hair turned round by rounding.
        let turned = self.min.zip(self.max).is_some_and(|(min, max)| min > max);
        Some(if turned {
            (Some(self.middle()), Some(self.middle()))
        } else {
            (self.min, self.max)
        })
    }

    /// The same as a band. `None` when no `x` serves the whole range or a side of it is open.
    #[must_use]
    pub fn band(&self) -> Option<Band> {
        let (min, max) = self.one_for_all()?;
        let (min, max) = min.zip(max)?;
        let width = max - min;
        Some(Band {
            middle: f64::midpoint(min, max),
            half: width / 2.0,
            width,
        })
    }

    /// What an `x` between `from` and `to` lacks at its low and at its high end, 0 for nothing.
    #[must_use]
    pub fn missing(&self, from: f64, to: f64) -> (f64, f64) {
        let low = self
            .max
            .map_or(0.0, |max| past(from - max, self.rounding_at(from)));
        let high = self
            .min
            .map_or(0.0, |min| past(min - to, self.rounding_at(to)));
        (low, high)
    }

    /// Whether `x` serves at least one value of the rest.
    #[must_use]
    pub fn serves_some(&self, x: f64) -> bool {
        let rounding = self.rounding_at(x);
        self.min.is_none_or(|min| min - self.slide - x <= rounding)
            && self.max.is_none_or(|max| x - max - self.slide <= rounding)
    }

    /// How far the value of the rest that is served worst by the `values` between two of them
    /// misses the nearer one, 0 for not at all. `values` are in ascending order, and `room` is the
    /// width of the `x` that serve one value of the rest.
    #[must_use]
    pub fn missing_between(&self, values: &[f64], room: f64) -> f64 {
        let Some(highest) = self.min else { return 0.0 };
        // One value of the rest is served from `start` to `start + room`.
        let lowest = highest - self.slide;
        let mut worst: f64 = 0.0;
        for pair in values.windows(2) {
            let &[a, b] = pair else { continue };
            let start = f64::midpoint(a, b - room).max(lowest).min(highest);
            let by = (start - a).min(b - room - start);
            worst = worst.max(past(by, self.rounding_at(a.abs().max(b.abs()))));
        }
        worst
    }

    fn rounding_at(&self, x: f64) -> f64 {
        self.rounding + 2.0 * f64::EPSILON * x.abs()
    }
}

fn past(by: f64, rounding: f64) -> f64 {
    if by > rounding { by } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(rest: (f64, f64), c: f64, min: Option<f64>, max: Option<f64>) -> Bounds {
        let rest = Rest {
            min: rest.0,
            max: rest.1,
            rounding: 1e-15,
        };
        bounds(rest, c, Window { min, max }).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    /// 0.40 to 0.60 less x in 0.15 to 0.35: x <= 0.40 - 0.15 and x >= 0.60 - 0.35, so x = 0.25.
    /// With 0.01 more at either end the rest is 0.02 wider than the window.
    #[test]
    fn a_window_as_wide_as_the_rest_leaves_one_value() {
        let one = at((0.4, 0.6), -1.0, Some(0.15), Some(0.35));
        let Some((Some(min), Some(max))) = one.one_for_all() else {
            panic!()
        };
        assert!(near(min, 0.25) && near(max, 0.25) && min <= max);
        let none = at((0.39, 0.61), -1.0, Some(0.15), Some(0.35));
        assert_eq!((none.one_for_all(), none.band()), (None, None));
        assert!(near(none.short_by(), 0.02) && near(none.middle(), 0.25));
    }

    /// 9 to 11 less x must be 1: x from 8 to 10. Turned round and halved: 9 to 11 plus 2 x.
    #[test]
    fn a_travel_lacks_what_its_ends_do_not_reach() {
        let b = at((9.0, 11.0), -1.0, Some(1.0), Some(1.0));
        assert_eq!((b.max, b.min), (Some(8.0), Some(10.0)));
        assert_eq!(b.missing(8.5, 10.0), (0.5, 0.0));
        assert_eq!(b.missing(8.0, 9.75), (0.0, 0.25));
        assert_eq!(b.missing(0.0, 20.0), (0.0, 0.0));
        let b = at((9.0, 11.0), 2.0, Some(1.0), Some(1.0));
        assert_eq!((b.max, b.min), (Some(-5.0), Some(-4.0)));
    }

    /// 0.75 to 1 less x in 0 to 0.5: x from 0.5 to 0.75.
    #[test]
    fn a_window_wider_than_the_rest_leaves_a_band() {
        let b = at((0.75, 1.0), -1.0, Some(0.0), Some(0.5));
        let (middle, half, width) = (0.625, 0.125, 0.25);
        assert_eq!(
            b.band(),
            Some(Band {
                middle,
                half,
                width
            })
        );
    }

    #[test]
    fn an_open_side_stays_open_and_changes_ends_with_the_sign() {
        let b = at((3.0, 4.0), 2.0, Some(1.0), None);
        assert_eq!(b.one_for_all(), Some((Some(-1.0), None)));
        assert_eq!(b.band(), None);
        assert_eq!(b.missing(-3.0, -2.0), (0.0, 1.0));
        let b = at((3.0, 4.0), -2.0, Some(1.0), None);
        assert_eq!(b.one_for_all(), Some((None, Some(1.0))));
        assert_eq!(b.missing_between(&[0.0, 9.0], 0.0), 0.0);
        // The rest at 4 allows up to 1.5.
        assert!(b.serves_some(1.5) && !b.serves_some(1.51));
    }

    /// 9 to 11 less x in 0.8 to 1.2: each value takes x in a room of 0.4, the first from 7.8 to 8.2
    /// and the last from 9.8 to 10.2.
    #[test]
    fn steps_wider_than_the_room_leave_values_out() {
        let b = at((9.0, 11.0), -1.0, Some(0.8), Some(1.2));
        assert!(near(
            b.missing_between(&[8.0, 8.4, 8.8, 9.2, 9.6, 10.0], 0.4),
            0.0
        ));
        // Between 8 and 9 the worst value needs 8.3 to 8.7: 0.3 from either.
        assert!(near(b.missing_between(&[8.0, 9.0, 10.0], 0.4), 0.3));
        // From 5 to 8 only the first value is asked for, which 8 serves.
        assert!(near(b.missing_between(&[5.0, 8.0], 0.4), 0.0));
        assert!(b.serves_some(7.8) && b.serves_some(10.2));
        assert!(!b.serves_some(7.79) && !b.serves_some(10.21));
    }

    #[test]
    fn coefficients_that_cancel_on_paper_cancel() {
        assert!(cancels(&[0.1, 0.2, -0.3]));
        assert!(cancels(&[]));
        assert!(!cancels(&[1.0, -1.0, 1e-9]));
    }

    #[test]
    fn what_cannot_be_solved_is_none() {
        let rest = |min: f64, max: f64| Rest {
            min,
            max,
            rounding: 0.0,
        };
        let window = |min: f64, max: f64| Window {
            min: Some(min),
            max: Some(max),
        };
        let (r, w) = (rest(0.0, 1.0), window(0.0, 2.0));
        assert_eq!(bounds(r, 0.0, w), None);
        assert_eq!(bounds(r, f64::NAN, w), None);
        assert_eq!(bounds(r, 1e-320, w), None);
        assert_eq!(bounds(r, 1.0, Window::default()), None);
        assert_eq!(bounds(r, 1.0, window(0.0, f64::INFINITY)), None);
        assert_eq!(bounds(rest(f64::NEG_INFINITY, 1.0), 1.0, w), None);
        assert_eq!(bounds(rest(-1e308, 1e308), 1.0, w), None);
    }
}
