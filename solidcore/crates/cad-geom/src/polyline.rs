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

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length.
#[must_use]
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    point_and_tangent_at(line, t).map(|(p, _)| p)
}

fn point_and_tangent_at(line: &[Vec3], t: f64) -> Option<(Vec3, Vec3)> {
    let total: f64 = pieces(line).map(|(a, b)| a.dist(b)).sum();
    if !(total > 0.0 && t.is_finite()) {
        return None;
    }
    let goal = total * t.clamp(0.0, 1.0);
    let mut acc = 0.0;
    for (a, b) in pieces(line) {
        let l = a.dist(b);
        if l > 0.0 && acc + l >= goal {
            return Some((a + (b - a) * ((goal - acc) / l), (b - a) / l));
        }
        acc += l;
    }
    None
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

/// Half-length point and the direction of its segment.
pub fn polyline_middle_frame(line: &[Vec3]) -> Option<(Vec3, Vec3)> {
    point_and_tangent_at(line, 0.5)
}

/// Direction away from the end at `p`, ignoring repeated samples at that end.
pub fn polyline_leaving(line: &[Vec3], p: Vec3, tolerance: f64) -> Option<Vec3> {
    let (first, last) = (*line.first()?, *line.last()?);
    if first.dist(p) <= tolerance {
        (*line.iter().find(|q| q.dist(first) > tolerance * 0.5)? - first).normalized()
    } else if last.dist(p) <= tolerance {
        (*line.iter().rev().find(|q| q.dist(last) > tolerance * 0.5)? - last).normalized()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{polyline_fraction_at, polyline_point_at};
    use crate::vec_geom::Vec3Geom;
    use cad_values::Vec3;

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
