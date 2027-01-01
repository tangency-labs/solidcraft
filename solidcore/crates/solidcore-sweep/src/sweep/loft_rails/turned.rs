//! What a span's turned stations make of the solid between two polygon sections in parallel
//! planes: how much of it they lose by leaning out of those planes, and how far they turn and
//! change size from one to the next.
//!
//! A flat outline moved by one affine map after another sweeps the volume `∫ a · dm`, where `a`
//! is its area as a vector along its normal and `m` its middle: every point's speed is affine
//! in the point, so its mean over the area is the middle's speed. A station turned about the
//! loft's direction where that leans from the planes' normal tips out of its plane, and what the
//! tipped stations sweep is not what the turned sections hold in their planes. More of them do
//! not mend that. [`stations_apart`] measures it.
//!
//! Between its stations the skin follows a cubic across them. A point turning by `t` and sized
//! by `e^s` from one station to the next has a fourth difference of about `(t² + s²)²` of its
//! distance from the middle, and the cubic strays from it by at most `9/384` of that between
//! two inner stations and `1/24` beside an end. [`stations_step`] is the largest `√(t² + s²)`.

use crate::error::Result;
use crate::math::{det, Point3, Vec3};
use crate::sweep::loft_sections::runs::{check, SectionCurve};

/// The points two guide rails guide on one station of the plain loft, each with its rail's point.
pub type GuidedPair = [(Point3, Point3); 2];

/// How far apart the volumes are that the stations `rows` and `others` sweep (each a span's
/// first section, its stations in order and its last section), as a share of what `others`
/// sweep. `None` where a row is not a polygon of single lines with an area, or `others` sweep
/// nothing.
///
/// # Errors
///
/// `InvalidInput` for a curve that is not valid.
pub fn stations_apart(
    rows: &[Vec<SectionCurve>],
    others: &[Vec<SectionCurve>],
) -> Result<Option<f64>> {
    let (Some(one), Some(other)) = (swept(rows)?, swept(others)?) else {
        return Ok(None);
    };
    let share = (one - other).abs() / other.abs();
    Ok(share.is_finite().then_some(share))
}

/// The most two neighbours of `stations` (in order, the sections among them) turn about `normal`
/// and change size by: `√(t² + s²)` for the turn `t` in radians and the logarithm `s` of the
/// size, those of the station that takes the line between its two guided points onto the line
/// between the rails. `None` where a station's points or its rails are at one place.
#[must_use]
pub fn stations_step(stations: &[GuidedPair], normal: Vec3) -> Option<f64> {
    let flat = |v: Vec3| v - normal * v.dot(normal);
    // The turn and the size of one station as a complex number.
    let turn = |[(p, q), (r, s)]: &GuidedPair| {
        let (a, b) = (flat(*r - *p), flat(*s - *q));
        let long = a.dot(a);
        (a.dot(b) / long, normal.dot(a.cross(b)) / long)
    };
    let mut most = 0.0_f64;
    for (before, after) in stations.iter().zip(stations.iter().skip(1)) {
        let ((x0, y0), (x1, y1)) = (turn(before), turn(after));
        let angle = det::atan2(y1 * x0 - x1 * y0, x1 * x0 + y1 * y0);
        let size = 0.5 * det::ln((x1 * x1 + y1 * y1) / (x0 * x0 + y0 * y0));
        let step = det::hypot(angle, size);
        if !step.is_finite() {
            return None;
        }
        most = most.max(step);
    }
    Some(most)
}

/// The volume the polygons `rows` sweep in order, its sign the outline's way round. `None` for a
/// row that is not a polygon of single lines, or one without an area.
fn swept(rows: &[Vec<SectionCurve>]) -> Result<Option<f64>> {
    let mut sum = 0.0;
    let mut before: Option<(Vec3, Point3)> = None;
    for row in rows {
        let Some(corners) = corners(row)? else {
            return Ok(None);
        };
        let Some((area, middle)) = area_and_middle(&corners) else {
            return Ok(None);
        };
        if let Some((last_area, last_middle)) = before {
            sum += 0.5 * (last_area + area).dot(middle - last_middle);
        }
        before = Some((area, middle));
    }
    Ok(Some(sum))
}

/// Where the lines of `row` start; `None` where one of them is no single line.
fn corners(row: &[SectionCurve]) -> Result<Option<Vec<Point3>>> {
    let mut out = Vec::new();
    for c in row {
        check(c)?;
        let (1, [[x, y, z, w], _]) = (c.degree, c.points.as_slice()) else {
            return Ok(None);
        };
        out.push(Point3::new(x / w, y / w, z / w));
    }
    Ok(Some(out))
}

/// The area of a flat polygon as a vector along its normal, and its middle.
fn area_and_middle(corners: &[Point3]) -> Option<(Vec3, Point3)> {
    let first = *corners.first()?;
    let triangles = || {
        corners
            .iter()
            .zip(corners.iter().skip(1))
            .map(move |(p, q)| (*p - first, *q - first))
    };
    let area = triangles().fold(Vec3::ZERO, |sum, (p, q)| sum + p.cross(q) * 0.5);
    let whole = area.dot(area);
    let moment = triangles().fold(Vec3::ZERO, |sum, (p, q)| {
        sum + (p + q) * (p.cross(q).dot(area) / 6.0)
    });
    let middle = first + moment * (1.0 / whole);
    (whole > 0.0 && middle.length().is_finite()).then_some((area, middle))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, LN_2};

    fn polygon(corners: &[[f64; 3]]) -> Vec<SectionCurve> {
        corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|([x, y, z], [a, b, c])| SectionCurve {
                degree: 1,
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[*x, *y, *z, 1.0], [*a, *b, *c, 1.0]],
            })
            .collect()
    }

    /// A square of side 2 at the height `z`, moved aside by `x`, tipped by `t` along x.
    fn square(x: f64, z: f64, t: f64) -> Vec<SectionCurve> {
        polygon(&[
            [x - 1.0, -1.0, z - t],
            [x + 1.0, -1.0, z + t],
            [x + 1.0, 1.0, z + t],
            [x - 1.0, 1.0, z - t],
        ])
    }

    #[test]
    fn a_leaning_station_sweeps_less_than_a_level_one() {
        // Level: 4 * 6 = 24. The middle one tipped by t has the area vector (-4t, 0, 4), and the
        // middles move by (3, 0, 3) and (0, 0, 3): 24 - 0.5 * 4t * 3 = 24 - 6t.
        let level = [
            square(0.0, 0.0, 0.0),
            square(3.0, 3.0, 0.0),
            square(3.0, 6.0, 0.0),
        ];
        let leaning = [
            square(0.0, 0.0, 0.0),
            square(3.0, 3.0, 0.5),
            square(3.0, 6.0, 0.0),
        ];
        assert!((swept(&level).unwrap().unwrap() - 24.0).abs() < 1e-12);
        let apart = stations_apart(&leaning, &level).unwrap().unwrap();
        assert!((apart - 3.0 / 24.0).abs() < 1e-12, "{apart}");
        assert_eq!(stations_apart(&level, &level).unwrap(), Some(0.0));
    }

    #[test]
    fn a_step_is_the_turn_and_the_size_together() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let (x, y) = (Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 2.0, 0.0));
        let up = Vec3::new(0.0, 0.0, 1.0);
        let plain: GuidedPair = [(o, o), (x, x)];
        let turned: GuidedPair = [(o, o), (x, y)];
        let step = stations_step(&[plain, plain, turned], up).unwrap();
        assert!((step - det::hypot(FRAC_PI_2, LN_2)).abs() < 1e-12, "{step}");
        assert_eq!(stations_step(&[plain, [(o, o), (x, o)]], up), None);
    }
}
