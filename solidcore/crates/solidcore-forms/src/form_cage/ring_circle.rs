//! Fit to circle: a closed ring of cage points goes onto a circle, evenly spaced.
//!
//! The circle lies in the plane through the ring's middle (the mean of its points) in which the
//! ring covers the largest area: the normal is the ring's vector area ([`face_areas`]), which also
//! tells the way round. In that plane its centre is that of the points' least-squares circle
//! ([`circle_fit`]) and its radius their mean distance from there, which is the nearest to them all:
//! a ring that lies on a circle keeps its circle, however its points are spread. A diameter that is
//! asked for replaces the fitted one about the same centre.
//!
//! The points sit at equal steps around the circle, in the order of the ring. The turn they start
//! with is the one that moves them least (the sum of the squared ways): with `z[k]` the point `k`
//! as a complex number about the centre and `w = e^(2πi/n)` one step, that is the direction of
//! `sum(z[k] / w^k)`. Every part of this goes with a mirror or a turn of the ring, so the circle
//! of a ring that is its own image is its own image too.

use super::projection::bounded;
use super::{bad, face_areas, perpendicular, unit, MAX_POINTS};
use cad_geom::plate_layout::circle_fit;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::Vec2;
use solidcore_kernel::math::det;
use solidcore_kernel::{Result, Vec3};
use std::f64::consts::TAU;

/// A ring covers less than this share of the square of its reach where its points lie on one line
/// or it crosses itself into halves that cancel.
const FLAT: f64 = 1e-6;

/// A ring on its circle.
#[derive(Clone, Debug, PartialEq)]
pub struct RingCircle {
    /// The middle of the circle.
    pub center: Vec3,
    /// The unit normal of its plane, about which the ring runs anticlockwise.
    pub normal: Vec3,
    /// The diameter: as asked for, else that of the circle nearest the ring.
    pub diameter: f64,
    /// Where each point of the ring goes, in the ring's order.
    pub points: Vec<Vec3>,
}

/// The circle for the points of `ring`, which goes on from its last point to its first, with
/// `diameter` in place of the fitted one when given.
pub fn ring_circle(ring: &[Vec3], diameter: Option<f64>) -> Result<RingCircle> {
    if !(3..=MAX_POINTS).contains(&ring.len()) || ring.iter().any(|&point| !bounded(point)) {
        return Err(bad(
            "a circle takes a closed loop of three or more points within the Form coordinate budget",
        ));
    }
    if diameter.is_some_and(|d| !(d.is_finite() && d > 0.0)) {
        return Err(bad("the diameter must be greater than 0"));
    }
    let folded = || {
        bad("the loop encloses no area to put a circle in: its points lie on one line or it crosses itself")
    };
    let count = ring.len() as f64;
    let middle = ring.iter().fold(Vec3::ZERO, |sum, &point| sum + point) / count;
    let reach = ring
        .iter()
        .map(|&point| (point - middle).length())
        .fold(0.0_f64, f64::max);
    if reach < 1e-9 {
        return Err(folded());
    }
    // In units of the reach, so that a small ring is measured like a large one.
    let local: Vec<Vec3> = ring.iter().map(|&point| (point - middle) / reach).collect();
    let twice_area = face_areas(&local, &[(0..ring.len()).collect()])?
        .into_iter()
        .fold(Vec3::ZERO, |sum, area| sum + area);
    if twice_area.length() < 2.0 * FLAT {
        return Err(folded());
    }
    let normal = unit(twice_area).ok_or_else(folded)?;
    // Any two directions of the plane, the second a quarter turn on the way the ring runs.
    let u = perpendicular(normal)?;
    let v = normal.cross(u);
    let flat: Vec<Vec2> = local
        .iter()
        .map(|p| Vec2::new(p.dot(u), p.dot(v)))
        .collect();
    // The fit takes the squares of the distances, so its own radius is too large for a long ring.
    let (center, _, _) = circle_fit(&flat).ok_or_else(folded)?;
    let mean = flat.iter().map(|&p| (p - center).length()).sum::<f64>() / count;
    let radius = diameter.map_or(mean, |diameter| 0.5 * diameter / reach);
    let steps: Vec<Vec2> = (0..ring.len())
        .map(|k| {
            let (sin, cos) = det::sin_cos(TAU * k as f64 / count);
            Vec2::new(cos, sin)
        })
        .collect();
    let start = flat
        .iter()
        .zip(&steps)
        .fold(Vec2::new(0.0, 0.0), |sum, (&p, w)| {
            let z = p - center;
            sum + Vec2::new(z.x * w.x + z.y * w.y, z.y * w.x - z.x * w.y)
        });
    // Nothing tells the points of a ring that winds round twice where to start.
    let length = start.length();
    if length < FLAT * count {
        return Err(folded());
    }
    let start = start * (radius / length);
    let place = |at: Vec2| middle + (u * at.x + v * at.y) * reach;
    let points: Vec<Vec3> = steps
        .iter()
        .map(|w| {
            place(center + Vec2::new(start.x * w.x - start.y * w.y, start.x * w.y + start.y * w.x))
        })
        .collect();
    if points.iter().any(|&point| !bounded(point)) {
        return Err(bad("the circle exceeds the Form coordinate budget"));
    }
    let next = points.iter().cycle().skip(1);
    if points
        .iter()
        .zip(next)
        .any(|(&a, &b)| (a - b).length() < 1e-9)
    {
        return Err(bad(
            "the circle is too small to keep the points of the loop apart",
        ));
    }
    Ok(RingCircle {
        center: place(center),
        normal,
        diameter: 2.0 * radius * reach,
        points,
    })
}

/// The farthest any of `places` is from the circle itself (mm), 0 for none.
#[must_use]
pub fn off_circle(center: Vec3, normal: Vec3, diameter: f64, places: &[Vec3]) -> f64 {
    let off = |&place: &Vec3| {
        let from = place - center;
        let height = from.dot(normal);
        let radial = (from - normal * height).length() - 0.5 * diameter;
        (radial * radial + height * height).sqrt()
    };
    places.iter().map(off).fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-9
    }
    /// Points at `degrees` on a circle of radius 5 about (1, 2, 3), in the XY plane.
    fn on_circle(degrees: &[f64]) -> Vec<Vec3> {
        let at = |d: &f64| {
            Vec3::new(
                5.0 * det::cos(d.to_radians()),
                5.0 * det::sin(d.to_radians()),
                0.0,
            )
        };
        degrees
            .iter()
            .map(|d| Vec3::new(1.0, 2.0, 3.0) + at(d))
            .collect()
    }
    /// Eight points around a square of 20 mm: its corners and the middles of its sides.
    fn square() -> Vec<Vec3> {
        [
            [10, 0],
            [10, 10],
            [0, 10],
            [-10, 10],
            [-10, 0],
            [-10, -10],
            [0, -10],
            [10, -10],
        ]
        .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0))
        .to_vec()
    }

    #[test]
    fn a_square_ring_goes_onto_the_nearest_circle_without_a_turn() {
        // Four points at 10 and four at 10 √2 from the middle: the radius is the mean, 5 + 5 √2.
        let circle = ring_circle(&square(), None).unwrap();
        let radius = 5.0 + 50.0_f64.sqrt();
        assert!((circle.diameter - 2.0 * radius).abs() < 1e-9);
        assert!(close(circle.center, Vec3::ZERO) && close(circle.normal, Vec3::Z));
        // The even steps of 45 degrees are the directions the points had already.
        for (to, from) in circle.points.iter().zip(square()) {
            assert!(close(*to, from * (radius / from.length())), "{to:?}");
        }
        // A long loop: two points at 100 and two at 1.
        let long = [[100, 0], [0, 1], [-100, 0], [0, -1]]
            .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        let circle = ring_circle(&long, None).unwrap();
        assert!((circle.diameter - 101.0).abs() < 1e-9 && close(circle.center, Vec3::ZERO));
    }

    #[test]
    fn a_diameter_replaces_the_fitted_one_about_the_same_centre() {
        let moved: Vec<Vec3> = square()
            .into_iter()
            .map(|p| p + Vec3::new(3.0, -4.0, 7.0))
            .collect();
        let circle = ring_circle(&moved, Some(30.0)).unwrap();
        assert!((circle.diameter - 30.0).abs() < 1e-12);
        assert!(close(circle.center, Vec3::new(3.0, -4.0, 7.0)));
        assert!(close(circle.points[0], Vec3::new(18.0, -4.0, 7.0)));
        assert!(circle
            .points
            .iter()
            .all(|p| ((*p - circle.center).length() - 15.0).abs() < 1e-9));
    }

    #[test]
    fn a_ring_on_a_circle_keeps_it_and_evens_out_with_the_least_way() {
        // Uneven steps, the mean of the ways each point is ahead of an even ring is
        // (0 + 10 - 20 + 6) / 4 = -1 degree. For small ways the turn is their mean; exactly it is
        // the direction of the sum of the unit vectors at 0, 10, -20 and 6 degrees.
        let circle = ring_circle(&on_circle(&[0.0, 100.0, 160.0, 276.0]), None).unwrap();
        assert!(
            (circle.diameter - 10.0).abs() < 1e-9 && close(circle.center, Vec3::new(1.0, 2.0, 3.0))
        );
        let ahead = [0.0_f64, 10.0, -20.0, 6.0].map(f64::to_radians);
        let turn = det::atan2(
            ahead.iter().map(|&a| det::sin(a)).sum(),
            ahead.iter().map(|&a| det::cos(a)).sum(),
        );
        let turn = turn.to_degrees();
        assert!((-1.1..-0.9).contains(&turn));
        let even = on_circle(&[turn, 90.0 + turn, 180.0 + turn, 270.0 + turn]);
        assert!(circle.points.iter().zip(&even).all(|(a, b)| close(*a, *b)));
        // Once more it moves nothing.
        let again = ring_circle(&circle.points, None).unwrap();
        assert!(again
            .points
            .iter()
            .zip(&circle.points)
            .all(|(a, b)| close(*a, *b)));
    }

    #[test]
    fn a_ring_out_of_plane_lies_flat_in_its_plane_and_a_mirrored_ring_on_the_mirrored_circle() {
        // The square's corners 3 mm up and the middles of its sides 3 mm down, tilted: the saddle
        // evens out, so the circle is that of the flat square.
        let tilt = |p: Vec3| Vec3::new(p.x, 0.6 * p.y - 0.8 * p.z, 0.8 * p.y + 0.6 * p.z);
        let ring: Vec<Vec3> = square()
            .into_iter()
            .enumerate()
            .map(|(k, p)| tilt(p + Vec3::Z * if k % 2 == 0 { -3.0 } else { 3.0 }))
            .collect();
        let circle = ring_circle(&ring, None).unwrap();
        assert!(close(circle.normal, tilt(Vec3::Z)));
        assert!(circle
            .points
            .iter()
            .all(|p| (*p - circle.center).dot(circle.normal).abs() < 1e-9));
        assert!((circle.diameter - 10.0 - 200.0_f64.sqrt()).abs() < 1e-9);
        // An uneven ring and its mirror image across x = 0.
        let mirror = |p: Vec3| Vec3::new(-p.x, p.y, p.z);
        let mut uneven = ring;
        uneven[1] += Vec3::new(2.0, 1.0, 0.5);
        uneven[4] += Vec3::new(-1.0, 3.0, 0.0);
        let circle = ring_circle(&uneven, None).unwrap();
        let image: Vec<Vec3> = uneven.iter().copied().map(mirror).collect();
        let mirrored = ring_circle(&image, None).unwrap();
        assert!(circle
            .points
            .iter()
            .zip(&mirrored.points)
            .all(|(a, b)| close(mirror(*a), *b)));
    }

    #[test]
    fn a_place_is_as_far_off_the_circle_as_from_its_nearest_point() {
        let off = |places: &[Vec3]| off_circle(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, 10.0, places);
        assert_eq!(off(&[]), 0.0);
        // On it; 2 mm inside; 3 mm outside and 4 mm above, 5 mm away.
        let on = Vec3::new(6.0, 2.0, 3.0);
        assert_eq!(off(&[on]), 0.0);
        assert_eq!(off(&[on, Vec3::new(1.0, 5.0, 3.0)]), 2.0);
        assert_eq!(off(&[Vec3::new(9.0, 2.0, 7.0), on]), 5.0);
    }

    #[test]
    fn a_ring_without_area_and_a_bad_diameter_are_refused_in_words() {
        let line: Vec<Vec3> = [0.0, 1.0, 2.0, 5.0]
            .map(|x| Vec3::new(x, 0.0, 0.0))
            .to_vec();
        // A bow tie: its two halves run opposite ways round.
        let bow = [[0, 0], [2, 2], [2, 0], [0, 2]]
            .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        // Twice around a triangle: no start moves its points less than another.
        let twice = on_circle(&[0.0, 120.0, 240.0, 0.0, 120.0, 240.0]);
        for ring in [&line[..], &bow, &twice, &[Vec3::new(1.0, 1.0, 1.0); 4]] {
            let error = ring_circle(ring, None).unwrap_err().to_string();
            assert!(error.contains("the loop encloses no area"), "{error}");
        }
        for ring in [&square()[..2], &[]] {
            assert!(ring_circle(ring, None)
                .unwrap_err()
                .to_string()
                .contains("three or more points"));
        }
        for diameter in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let error = ring_circle(&square(), Some(diameter))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("the diameter must be greater than 0"),
                "{error}"
            );
        }
        // So small that rounding puts the points in one place, or its radius at 0.
        for diameter in [1e-20, f64::from_bits(1)] {
            let error = ring_circle(&square(), Some(diameter))
                .unwrap_err()
                .to_string();
            assert!(error.contains("too small to keep the points"), "{error}");
        }
        assert!(ring_circle(&square(), Some(1e6))
            .unwrap_err()
            .to_string()
            .contains("coordinate budget"));
    }
}
