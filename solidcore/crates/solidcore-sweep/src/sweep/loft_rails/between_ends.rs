//! A station of an open loft moved along one rail while its two ends keep their places.
//!
//! The two outlines of a wing's tip meet at both ends, and a rail joins them somewhere between
//! ([`crate::sweep::loft_rails::warp_rail_station`] with three points: the rail's and the two
//! ends). Three points fix an affine map of the station's plane. Where the rail's point goes along
//! the line between the ends as well as away from it, that map is a shear, and a blunt end leans
//! out over its own end point: the loft runs past both of its sections. So the way along that line
//! is not made by the map. Each control point slides along the line instead, by
//! `4 t (1 - t)` of one amount, `t` its place between the ends: nothing at the ends or past them.
//! The amount is the one that lands the rail's point, solved from the curve, so the point is as
//! exact as the map's. The slide keeps the order of the points along the line while four times
//! the amount is below the line's length; past [`MOST_SLIDE`] the shear takes the rest.

use super::{invalid, plain_of, section_curve, warp_rail_station, wire_point, Plain};
use crate::error::Result;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::sweep::loft_sections::runs::SectionCurve;

/// Most the slide brings two neighbouring points together, as a share of how far apart they are:
/// at 1 they would meet.
const MOST_SLIDE: f64 = 0.8;

/// `station` moved so that the point one rail guides and its two ends land on their points
/// (`pairs` in that order, at wire parameters `gs`), without leaning out over the ends (module
/// docs). `normal`, `size` and `leaning` are [`warp_rail_station`]'s, which makes the rest of the
/// move; give the curves spans first, as for that.
///
/// # Errors
///
/// `InvalidInput` for other than three pairs, and [`warp_rail_station`]'s.
pub fn move_station_between_ends(
    station: &[SectionCurve],
    gs: &[f64],
    pairs: &[(Point3, Point3)],
    normal: Vec3,
    size: f64,
    leaning: bool,
) -> Result<Vec<SectionCurve>> {
    let (&[g, _, _], &[(p, q), (a, to_a), (b, to_b)]) = (gs, pairs) else {
        return Err(invalid(
            "a station moved between its ends: one rail and two ends",
        ));
    };
    let (from, line) = (b - a, to_b - to_a);
    if !(from.length() > 1e-6 * size && line.length() > 1e-6 * size) {
        return warp_rail_station(station, gs, pairs, normal, size, leaning);
    }
    // Where along the line between the ends a point is: 0 at one, 1 at the other.
    let along = |x: Point3, start: Point3, line: Vec3| (x - start).dot(line) / line.dot(line);
    // How much of the slide a point there makes: all of it halfway, none at the ends or past them.
    let part = |x: Point3| {
        let t = along(x, to_a, line).clamp(0.0, 1.0);
        4.0 * t * (1.0 - t)
    };
    let way = along(q, to_a, line) - along(p, a, from);
    // The station with the shear taking `1 - share` of the way, and the amount that makes the rest.
    let split = |share: f64| -> Result<(Vec<Plain>, f64)> {
        let to = q - line * (way * share);
        let moved = warp_rail_station(
            station,
            gs,
            &[(p, to), (a, to_a), (b, to_b)],
            normal,
            size,
            leaning,
        )?;
        let moved = moved.iter().map(plain_of).collect::<Result<Vec<_>>>()?;
        let parts: Vec<(Plain, NurbCurve)> = moved
            .iter()
            .map(|c| {
                let c = c.with(
                    c.points
                        .iter()
                        .map(|x| Vec3::new(part(*x), 0.0, 0.0))
                        .collect(),
                );
                let nurb = c.nurb()?;
                Ok((c, nurb))
            })
            .collect::<Result<_>>()?;
        Ok((moved, way * share / wire_point(&parts, g)?.x))
    };
    let (mut moved, mut amount) = split(1.0)?;
    if !(4.0 * amount.abs() <= MOST_SLIDE) {
        let share = MOST_SLIDE / (4.0 * amount.abs());
        (moved, amount) = split(if share.is_finite() { share } else { 0.0 })?;
    }
    if amount.is_finite() {
        for c in &mut moved {
            for x in &mut c.points {
                *x = *x + line * (amount * part(*x));
            }
        }
    }
    Ok(moved.iter().map(section_curve).collect())
}

#[cfg(test)]
mod tests {
    use super::super::refine_for_rails;
    use super::*;

    /// A blunt station: a half circle of radius 10 in four spans, from (-10, 0) by (0, -10) to
    /// (10, 0), whose tangents at both ends stand square to the line between them.
    fn half_circle() -> Vec<SectionCurve> {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = |a: [f64; 2], c: [f64; 2], b: [f64; 2]| SectionCurve {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![
                [a[0], a[1], 0.0, 1.0],
                [c[0] * s, c[1] * s, 0.0, s],
                [b[0], b[1], 0.0, 1.0],
            ],
        };
        let columns = [
            vec![quarter([-10.0, 0.0], [-10.0, -10.0], [0.0, -10.0])],
            vec![quarter([0.0, -10.0], [10.0, -10.0], [10.0, 0.0])],
        ];
        let refined = refine_for_rails(&columns, 3).unwrap();
        refined.into_iter().flatten().collect()
    }

    /// The station's points at 201 places along its wire.
    fn followed(curves: &[SectionCurve]) -> Vec<Point3> {
        let curves: Vec<_> = curves.iter().map(|c| plain_of(c).unwrap()).collect();
        let curves: Vec<_> = curves
            .into_iter()
            .map(|c| (c.clone(), c.nurb().unwrap()))
            .collect();
        (0..=200)
            .map(|i| wire_point(&curves, f64::from(i) / 100.0).unwrap())
            .collect()
    }

    #[test]
    fn a_point_that_goes_along_the_line_leaves_blunt_ends_where_they_are() {
        let station = half_circle();
        let at = followed(&station);
        let (a, b) = (at[0], at[200]);
        // The point an eighth of a turn from an end, a fifth further from the line and 1.5 along it,
        // each way: within what the points can slide.
        for (i, along) in [(50, 1.5), (150, -1.5), (150, 1.5), (100, 0.0)] {
            let (p, g) = (at[i], i as f64 / 100.0);
            let q = Vec3::new(p.x + along, p.y * 1.2, 0.0);
            let pairs = [(p, q), (a, a), (b, b)];
            let gs = [g, 0.0, 2.0];
            let made =
                move_station_between_ends(&station, &gs, &pairs, Vec3::Z, 20.0, false).unwrap();
            let made = followed(&made);
            for (got, want) in [(made[i], q), (made[0], a), (made[200], b)] {
                assert!(
                    (got - want).length() < 1e-9,
                    "{i} {along}: {got:?} is not {want:?}"
                );
            }
            let past = |pts: &[Point3]| pts.iter().map(|x| x.x.abs()).fold(0.0, f64::max) - 10.0;
            assert!(
                past(&made) < 1e-9,
                "{i} {along}: {} past the ends",
                past(&made)
            );
            // The map alone leans it over one of them.
            let leant = warp_rail_station(&station, &gs, &pairs, Vec3::Z, 20.0, false).unwrap();
            assert!(along == 0.0 || past(&followed(&leant)) > 0.2, "{i} {along}");
        }
        // Further than the points can slide: it still lands, the shear taking the rest.
        let q = Vec3::new(9.0, -12.0, 0.0);
        let far = [(at[50], q), (a, a), (b, b)];
        let made =
            move_station_between_ends(&station, &[0.5, 0.0, 2.0], &far, Vec3::Z, 20.0, false)
                .unwrap();
        assert!((followed(&made)[50] - q).length() < 1e-9);
        assert!(
            move_station_between_ends(&station, &[0.5], &far[..1], Vec3::Z, 20.0, false).is_err()
        );
    }
}
