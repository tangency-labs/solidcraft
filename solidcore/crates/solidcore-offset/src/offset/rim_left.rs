//! Not upstream: a thickened wall held to the rim of the sheet it stands on.
//!
//! A one-sided wall stands on the whole sheet, so each rim edge of the sheet is an edge of it. The
//! wall built back from the moved sheet can cut a corner off at the end of a fold whose rims slant
//! (solidcraft#45140): it is a closed solid all the same, and the edge it no longer has is what
//! tells it.

use std::collections::VecDeque;

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::edge::{closest_point, ClosestPoint};
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, vertex, Brep, EdgeId};

/// The points of an edge looked at before it is left open whether it runs along another
/// ([`runs_along`]). Two lines need two, and two arcs of radius 10 and length 20 about 1000
/// at a tolerance of 1e-5.
const MOST_POINTS: usize = 2048;

/// Whether `wall`, the flat or curved `sheet` thickened to one side, has left the sheet's rim at the
/// end of a fold: a rim edge at a corner of the sheet where a fold ends, with a vertex of the wall on
/// that corner and no edge of the wall from there along the rim edge.
///
/// # Errors
///
/// A cancellation; those of the topology queries and of the curves' evaluations.
pub fn leaves_the_rim(k: &Kernel, sheet: &Brep, wall: &Brep) -> Result<bool> {
    let bodies = sheet.tolerance().max(wall.tolerance());
    for &corner in sheet.vertex_list() {
        k.check_cancelled("wall_leaves_the_rim")?;
        let mut rims = Vec::new();
        let mut folds = false;
        for e in vertex::edges(sheet, corner, None)? {
            if edge_is_lamina(sheet, e)? {
                rims.push(e);
            } else {
                folds = true;
            }
        }
        if !folds || rims.is_empty() {
            continue;
        }
        let at = vertex::point(sheet, corner)?;
        let mut there = Vec::new();
        for &v in wall.vertex_list() {
            let within = bodies.max(vertex::tolerance(wall, v)?);
            if vertex::point(wall, v)?.distance(at) <= within {
                there.extend(vertex::edges(wall, v, None)?);
            }
        }
        if there.is_empty() {
            continue;
        }
        for rim in rims {
            let mut kept = false;
            for &e in &there {
                // (the wall's edge can be a part of the rim's, or run on past its other end)
                if edge_lies_along(k, wall, e, sheet, rim)?
                    || edge_lies_along(k, sheet, rim, wall, e)?
                {
                    kept = true;
                    break;
                }
            }
            if !kept {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether edge `e` of `b` lies on edge `on` of `other`, within the bodies' and the two edges'
/// tolerances ([`runs_along`]). An edge without a curve lies on none. One that can't be told lies
/// on it: every point looked at does, and nothing shows that the wall has left the rim.
fn edge_lies_along(k: &Kernel, b: &Brep, e: EdgeId, other: &Brep, on: EdgeId) -> Result<bool> {
    let within = b
        .tolerance()
        .max(other.tolerance())
        .max(edge::tolerance(b, e)?)
        .max(edge::tolerance(other, on)?);
    let (Some(curve), Some(along)) = (edge::curve(b, e)?, edge::curve(other, on)?) else {
        return Ok(false);
    };
    let nearest = |p: Point3| closest_point(k, other, on, p);
    let told = runs_along(k, curve, edge::interval(b, e)?, along, nearest, within)?;
    Ok(told != Some(false))
}

/// Whether `curve` over `interval` runs along the curve `along`: `Some(false)` where a point of it
/// is farther than `within` from `along`, or has no nearest point there; `Some(true)` where all of
/// it is proved to be within twice that; `None` where neither shows in [`MOST_POINTS`] points, or
/// a curve has no bound on its second derivative ([`Curve::accel_bound`]). `nearest` gives the
/// point of `along` nearest to a point.
///
/// Proof, for a piece of `curve` of parameter length h whose two ends are within `within` of points
/// of `along` a parameter length g apart. A curve with a second derivative of at most A is within
/// A h^2 / 8 of its chord, at the same share of the way. So is `along`, with its own bound B, within
/// B g^2 / 8 of the chord of its two points, and two chords are nowhere farther apart than at their
/// ends. Each point of the piece is then within `within` + (A h^2 + B g^2) / 8 of `along`. A piece
/// for which the second term is more than `within` is halved.
fn runs_along(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    along: &Curve,
    nearest: impl Fn(Point3) -> Result<Option<ClosestPoint>>,
    within: f64,
) -> Result<Option<bool>> {
    // the parameter on `along` of the point nearest to that of `curve` at `t`, where it is on it
    let on_it = |t: f64| -> Result<Option<f64>> {
        let near = nearest(curve.evaluate_point(k, t)?)?;
        Ok(near.filter(|n| n.distance <= within).map(|n| n.parameter))
    };
    let (from, to) = (interval.min(), interval.max());
    let (Some(first), Some(last)) = (on_it(from)?, on_it(to)?) else {
        return Ok(Some(false));
    };
    // the widest pieces first: a curve that leaves shows it at the coarsest points
    let mut pieces = VecDeque::from([((from, first), (to, last))]);
    let mut points = 2_usize;
    while let Some((start, end)) = pieces.pop_front() {
        k.check_cancelled("wall_leaves_the_rim")?;
        let bulge = |c: &Curve, a: f64, b: f64| {
            let bound = c.accel_bound(&Extent1d::from_min_max(a, b))?;
            Some(bound * (b - a) * (b - a) / 8.0)
        };
        let bulges = bulge(curve, start.0, end.0).zip(bulge(along, start.1, end.1));
        if bulges.is_some_and(|(a, b)| a + b <= within) {
            continue;
        }
        if points >= MOST_POINTS {
            return Ok(None);
        }
        points += 1;
        let middle = f64::midpoint(start.0, end.0);
        let Some(there) = on_it(middle)? else {
            return Ok(Some(false));
        };
        pieces.push_back((start, (middle, there)));
        pieces.push_back(((middle, there), end));
    }
    Ok(Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::hermite_curve::HermiteCurve;
    use crate::primitive::api_curves::create_line_segment;

    /// y = t (t - 1/2) (t - 1) over x = 10 t meets its chord at both ends and in the middle, and is
    /// 0.046875 off it a quarter of the way along: it does not run along the chord. It runs along
    /// itself, and the chord along the chord.
    #[test]
    fn a_curve_that_meets_its_chord_in_three_points_does_not_run_along_it() {
        let k = Kernel::default();
        let (start, end) = (Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0));
        let slope = Point3::new(10.0, 0.5, 0.0);
        let wave = Curve::from(HermiteCurve::new(start, slope, end, slope, 3));
        let chord = Curve::from(create_line_segment(start, end).unwrap());
        let (over, whole) = (wave.natural_interval(), chord.natural_interval());
        let on_the_chord = |p: Point3| {
            Ok(Some(ClosestPoint {
                parameter: whole.evaluate(p.x / 10.0),
                distance: p.y.abs(),
            }))
        };
        // (the point straight above or below, no nearer than the nearest one)
        let on_the_wave = |p: Point3| {
            let parameter = over.evaluate(p.x / 10.0);
            let distance = wave.evaluate_point(&k, parameter)?.distance(p);
            Ok(Some(ClosestPoint {
                parameter,
                distance,
            }))
        };
        let at = |t: f64| wave.evaluate_point(&k, over.evaluate(t)).unwrap().y;
        assert!((at(0.25) - 0.046_875).abs() < 1e-12 && at(0.5).abs() < 1e-12);

        let within = 1e-4;
        let told = runs_along(&k, &wave, over, &chord, on_the_chord, within).unwrap();
        assert_eq!(told, Some(false));
        let told = runs_along(&k, &chord, whole, &wave, on_the_wave, within).unwrap();
        assert_eq!(told, Some(false));
        let told = runs_along(&k, &wave, over, &wave, on_the_wave, within).unwrap();
        assert_eq!(told, Some(true));
        let told = runs_along(&k, &chord, whole, &chord, on_the_chord, within).unwrap();
        assert_eq!(told, Some(true));
    }
}
