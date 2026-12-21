//! Points along a polyline by length: the point a share of the way along it, and how far along
//! it the point nearest a given one lies (a drawing leader's end on an edge, #22195). Points are
//! [`Vec3`].

use cad_values::Vec3;

use crate::affine::distance_along;
use crate::vec_geom::Vec3Geom;

/// The polyline's pieces, each from one point to the next.
fn pieces(line: &[Vec3]) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
    line.iter().copied().zip(line.iter().skip(1).copied())
}

/// A polyline with the arc length of each of its points from the first, measured once to find
/// any number of points along it.
pub(crate) struct Measured<'a> {
    points: &'a [Vec3],
    /// How far along the polyline each point lies.
    marks: Vec<f64>,
}

impl<'a> Measured<'a> {
    pub(crate) fn new(points: &'a [Vec3]) -> Self {
        let mut walked = 0.0;
        let further = pieces(points).map(|(a, b)| {
            walked += (b - a).len();
            walked
        });
        let first = points.first().map(|_| 0.0);
        Self {
            marks: first.into_iter().chain(further).collect(),
            points,
        }
    }

    /// The length of the polyline: zero with fewer than two points.
    pub(crate) fn length(&self) -> f64 {
        self.marks.last().copied().unwrap_or(0.0)
    }

    /// How far along the polyline each of its points lies, in order.
    pub(crate) fn marks(&self) -> &[f64] {
        &self.marks
    }

    /// The point at the arc length `length` from the first point: an end beyond either of
    /// them. `None` without points.
    pub(crate) fn along(&self, length: f64) -> Option<Vec3> {
        // The first piece that ends no sooner, and from there the first that has length.
        let ends = self.marks.get(1..).unwrap_or_default();
        let reached = ends.partition_point(|end| *end < length);
        let rest = pieces(self.points).zip(&self.marks).skip(reached);
        for ((from, to), start) in rest {
            let long = (to - from).len();
            if long > 0.0 {
                let share = ((length - start) / long).max(0.0);
                return Some(from + (to - from) * share);
            }
        }
        self.points.last().copied()
    }
}

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length.
#[must_use]
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    let measured = Measured::new(line);
    let total = measured.length();
    if !(total > 0.0 && t.is_finite()) {
        return None;
    }
    measured.along(total * t.clamp(0.0, 1.0))
}

/// Where a point `end` stops along a sampled path (`line`, with its direction `tangents` at each
/// sample), measured by length along the path: `(total, stop, reached)`. `total` is the path's
/// length; `reached` how far along it sample `i - 1` lies (0 for `i == 0`). `stop` is where `end`
/// lies when it is past sample `i - 1`'s plane (square to the path there) and short of sample
/// `i`'s, read linearly between the two; `None` otherwise. A guide rail that ends between two
/// stations says how far short of the path's end it stops (#33928).
#[must_use]
pub fn polyline_stop_between(
    line: &[Vec3],
    tangents: &[Vec3],
    i: usize,
    end: Vec3,
) -> (f64, Option<f64>, f64) {
    let mut run = Vec::with_capacity(line.len());
    let mut total = 0.0;
    for (k, p) in line.iter().enumerate() {
        if let Some(prev) = k.checked_sub(1).and_then(|j| line.get(j)) {
            total += prev.dist(*p);
        }
        run.push(total);
    }
    let reached = i
        .checked_sub(1)
        .and_then(|h| run.get(h))
        .copied()
        .unwrap_or(0.0);
    let stop = i.checked_sub(1).and_then(|h| {
        let along = |k: usize| Some((end - *line.get(k)?).dot(tangents.get(k)?.normalized()?));
        let (a, b) = (along(h)?, along(i)?);
        let (ra, rb) = (*run.get(h)?, *run.get(i)?);
        (a >= 0.0 && b < 0.0).then(|| ra + (rb - ra) * a / (a - b))
    });
    (total, stop, reached)
}

/// How far along polyline `line` its point nearest `at` lies, as a part of its length (0 to 1);
/// `None` when the polyline has no length. A drawing leader picked on an edge keeps this fraction
/// so it follows the edge when the model changes.
#[must_use]
pub fn polyline_fraction_at(line: &[Vec3], at: Vec3) -> Option<f64> {
    let total: f64 = pieces(line).map(|(a, b)| a.dist(b)).sum();
    if total.is_nan() || total <= 0.0 {
        return None;
    }
    let (mut acc, mut best) = (0.0, None::<(f64, f64)>);
    for (a, b) in pieces(line) {
        let d = b - a;
        let l = a.dist(b);
        if l > 0.0 {
            // How far along the segment the pick's foot is.
            let s = (distance_along(a.into(), d.into(), at.into()) / (l * l)).clamp(0.0, 1.0);
            let gap = (a + d * s).dist(at);
            if best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, (acc + s * l) / total));
            }
        }
        acc += l;
    }
    best.map(|(_, f)| f.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::{Measured, polyline_fraction_at, polyline_point_at};
    use crate::vec_geom::Vec3Geom;
    use cad_values::Vec3;

    #[test]
    fn a_point_along_a_measured_polyline_is_found_by_its_arc_length() {
        // 3 along X, a piece without length, and 4 along Y.
        let points = [
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(3.0, 4.0, 0.0),
        ];
        let measured = Measured::new(&points);
        assert_eq!(measured.length(), 7.0);
        let at = |length: f64| measured.along(length).unwrap();
        assert_eq!(at(0.0), Vec3::ZERO);
        assert_eq!(at(1.5), Vec3::new(1.5, 0.0, 0.0));
        assert_eq!(at(3.0), Vec3::new(3.0, 0.0, 0.0));
        assert_eq!(at(5.0), Vec3::new(3.0, 2.0, 0.0));
        assert_eq!(at(7.0), Vec3::new(3.0, 4.0, 0.0));
        // Beyond either end it is that end.
        assert_eq!(at(-1.0), Vec3::ZERO);
        assert_eq!(at(9.0), Vec3::new(3.0, 4.0, 0.0));
        assert_eq!(Measured::new(&points[..1]).along(1.0), Some(Vec3::ZERO));
        assert_eq!(Measured::new(&points[..1]).length(), 0.0);
        assert_eq!(Measured::new(&[]).along(0.0), None);
        // A piece without length at the start is passed over.
        let stalled = [Vec3::ZERO, Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)];
        let measured = Measured::new(&stalled);
        assert_eq!(measured.along(0.0), Some(Vec3::ZERO));
        assert_eq!(measured.along(1.0), Some(Vec3::new(1.0, 0.0, 0.0)));
        // The point a share of the way along is the one at that share of its length.
        let share = polyline_point_at(&points, 5.0 / 7.0).unwrap();
        assert!(share.dist(Vec3::new(3.0, 2.0, 0.0)) < 1e-12, "{share:?}");
    }

    /// A drawing leader on an edge's polyline (#22195): the fraction of its length nearest a
    /// picked point, and the point a fraction along it, are each other's inverse and measure by
    /// length.
    #[test]
    fn polyline_fraction_and_point_measure_by_length() {
        let line = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 30.0, 0.0),
        ];
        let f = polyline_fraction_at(&line, Vec3::new(12.0, 10.0, 5.0)).unwrap();
        assert!((f - 0.5).abs() < 1e-12, "{f}");
        let p = polyline_point_at(&line, f).unwrap();
        assert!(p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-12, "{p:?}");
        assert_eq!(
            polyline_fraction_at(&line, Vec3::new(-5.0, 1.0, 0.0)),
            Some(0.0)
        );
        assert_eq!(polyline_point_at(&line, 2.0), Some(line[2]));
        let still = [Vec3::new(1.0, 1.0, 1.0); 2];
        assert_eq!(polyline_fraction_at(&still, Vec3::new(0.0, 0.0, 0.0)), None);
        assert_eq!(polyline_point_at(&still, 0.5), None);
        assert_eq!(polyline_point_at(&line, f64::NAN), None);
    }

    /// #33928: a point between two samples' planes is read linearly between them; one before
    /// the first plane, or past the last, has no stop.
    #[test]
    fn a_point_between_two_stations_stops_between_them() {
        let line: Vec<Vec3> = (0..=10)
            .map(|k| Vec3::new(f64::from(k) * 10.0, 0.0, 0.0))
            .collect();
        let tangents = vec![Vec3::new(1.0, 0.0, 0.0); line.len()];
        let (total, stop, reached) =
            super::polyline_stop_between(&line, &tangents, 10, Vec3::new(99.9, 5.0, 0.0));
        assert!((total - 100.0).abs() < 1e-12 && (reached - 90.0).abs() < 1e-12);
        assert!(stop.is_some_and(|s| (s - 99.9).abs() < 1e-9), "{stop:?}");
        assert_eq!(
            super::polyline_stop_between(&line, &tangents, 10, Vec3::new(85.0, 0.0, 0.0)).1,
            None
        );
        assert_eq!(
            super::polyline_stop_between(&line, &tangents, 0, Vec3::new(5.0, 0.0, 0.0)),
            (100.0, None, 0.0)
        );
    }
}
