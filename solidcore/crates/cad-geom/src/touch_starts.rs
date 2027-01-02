//! Places beside a free-form curve from which a sketch solver can look for a touch when the solve from
//! where the line or circle was drawn finds none.

use cad_values::Vec2;

use crate::prelude::*;
use crate::touch::Partner;

/// Spots along the curve the places are taken at, evenly spread over its points.
const SPOTS: usize = 24;

/// Spots spread along the curve through `points`, each with the curve's unit direction there. Empty
/// for fewer than two points.
fn spots(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    let steps = points.len().saturating_sub(1);
    let count = steps.min(SPOTS);
    // The middle of each of `count` even shares of the curve's steps.
    (0..count).filter_map(move |k| {
        let i = (2 * k + 1) * steps / (2 * count);
        let (from, to) = (*points.get(i)?, *points.get(i + 1)?);
        Some(((from + to) * 0.5, (to - from).normalized()?))
    })
}

/// Centres from which a circle of `radius` touches the curve through `points`, on either side of it,
/// the nearest to `centre` first.
pub fn round_starts(points: &[Vec2], centre: Vec2, radius: f64) -> Vec<Vec2> {
    let mut found: Vec<Vec2> = spots(points)
        .flat_map(|(spot, along)| [radius, -radius].map(|off| spot + along.perp() * off))
        .filter(|c| c.dist(centre).is_finite())
        .collect();
    found.sort_by(|a, b| a.dist(centre).total_cmp(&b.dist(centre)));
    found
}

/// Endless lines that meet the curve through `points`, each as a point on it and its unit direction:
/// along the curve at a spot, or from `pin` through the spot where the line can't leave `pin`.
pub fn line_starts(points: &[Vec2], pin: Option<Vec2>) -> Vec<(Vec2, Vec2)> {
    spots(points)
        .filter_map(|(spot, along)| match pin {
            Some(pin) => Some((pin, (spot - pin).normalized()?)),
            None => Some((spot, along)),
        })
        .collect()
}

/// Whether `other` goes through a curve's end `end` at an angle to the curve, which runs along `along`
/// there: the two meet, but don't touch.
pub fn passes_through_end(end: Vec2, along: Vec2, other: Partner) -> bool {
    let size = match other {
        Partner::Line(..) => 1.0,
        Partner::Round(centre, _) => end.dist(centre),
    };
    // (`rate` is the sine of the angle between the two, times `size`)
    other.gap(end).abs() < 1e-6 && other.rate(end, along).abs() > 1e-3 * size
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Along the x axis from 0 to 48.
    fn axis() -> Vec<Vec2> {
        (0..=48).map(|i| Vec2::new(f64::from(i), 0.0)).collect()
    }

    /// Beside a straight run of points every centre of a circle of radius 2 is 2 off it, on both sides,
    /// and the first is the nearest to where the circle was.
    #[test]
    fn circles_lie_their_radius_off_the_curve_nearest_first() {
        let drawn = Vec2::new(30.0, 9.0);
        let centres = round_starts(&axis(), drawn, 2.0);
        assert_eq!(centres.len(), 2 * SPOTS);
        assert!(centres.iter().all(|c| (c.y.abs() - 2.0).abs() < 1e-12));
        assert!(centres.iter().any(|c| c.y < 0.0));
        let far: Vec<f64> = centres.iter().map(|c| c.dist(drawn)).collect();
        assert!(far.windows(2).all(|w| w[0] <= w[1]));
        // The spots are 2 apart, so one is within 1 of x = 30.
        assert!((centres[0].x - 30.0).abs() <= 1.0 && centres[0].y > 0.0);
    }

    /// A free line runs along the curve, a pinned one from its pin through the curve.
    #[test]
    fn lines_run_along_the_curve_or_from_their_pin_through_it() {
        for (on, along) in line_starts(&axis(), None) {
            assert!(on.y == 0.0 && along == Vec2::new(1.0, 0.0));
        }
        let pin = Vec2::new(10.0, 6.0);
        let lines = line_starts(&axis(), Some(pin));
        assert_eq!(lines.len(), SPOTS);
        for (on, along) in lines {
            // It reaches the axis, 6 below, between the curve's ends.
            let x = on.x - along.x * (on.y / along.y);
            assert!(on == pin && (0.0..=48.0).contains(&x), "{along:?}");
        }
    }

    /// The x axis's end at the origin: a line or circle through it at an angle passes through, one that
    /// runs along the axis there, or misses the end, doesn't.
    #[test]
    fn only_what_meets_the_end_at_an_angle_passes_through_it() {
        let x = Vec2::new(1.0, 0.0);
        let line = |to: Vec2| Partner::Line(Vec2::ZERO, to);
        for (other, passes) in [
            (line(Vec2::new(3.0, 4.0)), true),
            (line(Vec2::new(5.0, 0.0)), false),
            (
                Partner::Line(Vec2::new(0.0, 1.0), Vec2::new(3.0, 5.0)),
                false,
            ),
            (Partner::Round(Vec2::new(3.0, 4.0), 5.0), true),
            (Partner::Round(Vec2::new(0.0, 5.0), 5.0), false),
            (Partner::Round(Vec2::new(3.0, 4.0), 4.0), false),
        ] {
            assert_eq!(
                passes_through_end(Vec2::ZERO, x, other),
                passes,
                "{other:?}"
            );
        }
    }

    /// No curve, or one that stays on a point, gives no place and doesn't fail.
    #[test]
    fn a_curve_without_length_has_no_places() {
        for points in [vec![], vec![Vec2::ZERO], vec![Vec2::ZERO; 5]] {
            assert!(round_starts(&points, Vec2::ZERO, 2.0).is_empty());
            assert!(line_starts(&points, None).is_empty());
        }
    }
}
