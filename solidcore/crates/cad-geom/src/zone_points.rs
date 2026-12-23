//! Points with a tolerance each, looked up by place: whether another point is one of them.

/// Points, each with the tolerance it is known to, in order of [`along`].
#[derive(Clone, Debug, Default)]
pub struct ZonePoints {
    points: Vec<([f64; 3], f64)>,
    /// The largest tolerance among them.
    widest: f64,
}

/// How far `p` lies along a direction askew to the usual ones, so that the corners of a plate or a
/// grid, many of them level in x, y or z, are still told apart by it.
fn along(p: [f64; 3]) -> f64 {
    0.359 * p[0] + 0.683 * p[1] + 0.636 * p[2]
}

impl ZonePoints {
    /// The `points`, each with its tolerance.
    #[must_use]
    pub fn new(mut points: Vec<([f64; 3], f64)>) -> Self {
        points.sort_by(|a, b| along(a.0).total_cmp(&along(b.0)));
        let widest = points.iter().fold(0.0, |m: f64, p| m.max(p.1));
        Self { points, widest }
    }

    /// The points with their tolerances, in the order they are kept.
    #[must_use]
    pub fn points(&self) -> &[([f64; 3], f64)] {
        &self.points
    }

    /// Whether `p`, known to `tolerance`, is at one of the points: within the larger of the two
    /// tolerances of it in x, y and z.
    #[must_use]
    pub fn has(&self, p: [f64; 3], tolerance: f64) -> bool {
        // Within a distance in x, y and z is within 1.678 of it along the direction; the rest is
        // room for rounding.
        let size = p.iter().fold(0.0, |m: f64, c| m.max(c.abs()));
        let reach = 2.0 * self.widest.max(tolerance) + 1e-12 * size;
        let at = along(p);
        let from = self.points.partition_point(|q| along(q.0) < at - reach);
        self.points
            .iter()
            .skip(from)
            .take_while(|q| along(q.0) <= at + reach)
            .any(|&(q, t)| {
                let near = tolerance.max(t);
                p.iter().zip(q).all(|(a, b)| (a - b).abs() <= near)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::ZonePoints;

    #[test]
    fn a_point_is_found_within_the_larger_tolerance_only() {
        // a grid level in x, y and z, and one looser point
        let mut points: Vec<_> = (0..20)
            .flat_map(|i| (0..20).map(move |j| ([f64::from(i), f64::from(j), 5.0], 1e-6)))
            .collect();
        points.push(([100.0, 0.0, 0.0], 0.1));
        let set = ZonePoints::new(points.clone());
        assert_eq!(set.points().len(), points.len());
        assert!(points.iter().all(|&(p, t)| set.has(p, t)));
        assert!(set.has([3.0, 4.0 + 5e-7, 5.0], 1e-6));
        assert!(!set.has([3.0, 4.0 + 5e-6, 5.0], 1e-6));
        assert!(set.has([3.0, 4.0 + 5e-6, 5.0], 1e-5));
        // off by the looser point's own tolerance in every direction at once
        assert!(set.has([100.09, 0.09, 0.09], 1e-6));
        assert!(!set.has([100.09, 0.09, 0.11], 1e-6));
        assert!(!ZonePoints::default().has([0.0; 3], 1.0));
    }
}
