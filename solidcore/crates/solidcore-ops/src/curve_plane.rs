//! The plane a set of free curves lies in: the kernel's certified
//! [`solidcore::curve::plane_of::plane_of`] at the model's zone tolerance, for an extrusion
//! along a profile's normal or a section's plane. Ops checks the records and converts.

use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::Vec3Geom;
use solidcore::curve::plane_of::plane_of as kernel_plane_of;
use solidcore::curve::spline_projection::segment;
use solidcore::geom::tol::{context_zone_tol_3d, SmallTopoType};
use solidcore_record::brep::{check_curve, Budget, Curve};
use solidcore_record::curve_query::CurvesPlane;
use solidcore_record::{Plane, Vec3};

use crate::eval_curve::ExactCurve;
use crate::session::run;
use crate::{Error, Result};

/// A plane: a point of it and its unit normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePlane {
    /// A point of the plane (the curves' first point).
    pub origin: [f64; 3],
    /// The plane's unit normal.
    pub normal: [f64; 3],
}

/// The plane every point of `curves` lies within the model's zone tolerance of, certified by
/// the kernel ([`solidcore::curve::plane_of::plane_of`]: the points whose convex hulls hold
/// the curves, each distance bounded with its rounding); `None` when the curves are not
/// proved planar to it, or span no plane (all within it of one point or one line). A line is
/// read as its segment from `start` to `end`; a circle or an ellipse as the whole conic.
///
/// # Errors
/// [`Error::Argument`] for no curves, a curve the record refuses or a traced intersection
/// curve; the kernel's status otherwise.
pub fn plane_of(curves: &[Curve]) -> Result<Option<CurvePlane>> {
    if curves.is_empty() {
        return Err(Error::Argument);
    }
    let mut kernel_curves = Vec::new();
    for c in curves {
        if matches!(c, Curve::SurfaceIntersection { .. }) {
            return Err(Error::Argument);
        }
        check_curve(c, &mut Budget::input()).map_err(|_| Error::Argument)?;
        kernel_curves.push(solidcore_convert::curve(c).map_err(|_| Error::Argument)?);
    }
    run("curve_plane::plane_of", |k| {
        let tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
        Ok(kernel_plane_of(&kernel_curves, tol)?.map(|p| CurvePlane {
            origin: [p.origin.x, p.origin.y, p.origin.z],
            normal: [p.normal.x, p.normal.y, p.normal.z],
        }))
    })
}

/// Directions this close (radians) are the same: how far the plane of the curves may be turned
/// from the one a direction asks for.
const SAME_WAY: f64 = 1e-6;

/// The plane `pieces` lie in, curves each over its interval, for walls to grow from them
/// ([`plane_of`]): what a curve does outside its interval does not count. It faces to the side
/// of `facing`, a direction square to the plane asked for; without one, along the positive part of
/// its normal's largest component, so that the order of the curves does not turn it over. Curves
/// along one line lie in many planes: `facing` picks one, and has to be square to the line.
///
/// # Errors
/// Those of [`plane_of`], and [`Error::Argument`] for a `facing` with no length.
pub fn growth_plane(pieces: &[(Curve, [f64; 2])], facing: Option<Vec3>) -> Result<CurvesPlane> {
    let cut: Vec<Curve> = pieces.iter().map(|(c, over)| piece(c, *over)).collect();
    let curves = cut.as_slice();
    let facing = match facing {
        Some(f) => Some(f.normalized().ok_or(Error::Argument)?),
        None => None,
    };
    let faced = |origin, normal: Vec3| {
        Plane::from_normal(origin, normal)
            .map(CurvesPlane::In)
            .ok_or(Error::Argument)
    };
    if let Some(CurvePlane { origin, normal }) = plane_of(curves)? {
        let normal = Vec3::from(normal);
        let Some(facing) = facing else {
            let normal = cad_geom::affine::canonical_axis_direction(normal.into());
            return faced(origin.into(), normal.into());
        };
        let turned = facing
            .cross(normal)
            .len()
            .det_atan2(facing.dot(normal).abs());
        if turned > SAME_WAY {
            return Ok(CurvesPlane::Tilted(turned));
        }
        let normal = if facing.dot(normal) < 0.0 {
            -normal
        } else {
            normal
        };
        return faced(origin.into(), normal);
    }
    let Some((origin, along)) = one_line(curves)? else {
        return Ok(CurvesPlane::Apart);
    };
    let Some(facing) = facing else {
        return Ok(CurvesPlane::AlongOneLine);
    };
    let turned = facing.dot(along).abs().det_atan2(facing.cross(along).len());
    if turned > SAME_WAY {
        return Ok(CurvesPlane::Tilted(turned));
    }
    faced(origin, facing - along * facing.dot(along))
}

/// The part of `curve` over the interval `[a, b]`. The whole curve for a circle or an ellipse, whose
/// arcs lie in one plane whichever they are, and where the interval cannot be cut out of it: a plane
/// that holds the whole curve holds the piece.
fn piece(curve: &Curve, [a, b]: [f64; 2]) -> Curve {
    let (a, b) = (a.min(b), a.max(b));
    let whole = || curve.clone();
    let plain = |p: &[f64; 3]| {
        let [x, y, z] = *p;
        [x, y, z, 1.0]
    };
    let (knots, controls): (Vec<f64>, Vec<[f64; 4]>) = match curve {
        Curve::Line { .. } => {
            let ends = ExactCurve::new(curve)
                .ok()
                .and_then(|c| c.point(a).zip(c.point(b)));
            return match ends {
                Some((p, q)) if (a, b) != (0.0, 1.0) => Curve::Line {
                    start: [p.x, p.y, p.z],
                    end: [q.x, q.y, q.z],
                },
                _ => whole(),
            };
        }
        Curve::Polyline { points } => {
            let last = points.len().saturating_sub(1);
            let knots = std::iter::once(0).chain(0..=last).chain([last]);
            (
                knots.map(|i| i as f64).collect(),
                points.iter().map(plain).collect(),
            )
        }
        Curve::Spline { knots, points } => (knots.clone(), points.iter().map(plain).collect()),
        Curve::RationalSpline { knots, homogeneous } => (knots.clone(), homogeneous.clone()),
        Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::SurfaceIntersection { .. } => {
            return whole()
        }
    };
    let Some(degree) = knots.len().checked_sub(controls.len() + 1) else {
        return whole();
    };
    if knots.get(degree) == Some(&a) && knots.get(controls.len()) == Some(&b) {
        return whole();
    }
    match segment(degree, &knots, &controls, a, b) {
        Ok((_, cut)) if matches!(curve, Curve::Polyline { .. }) => Curve::Polyline {
            points: cut
                .iter()
                .map(|[x, y, z, w]| (Vec3::new(*x, *y, *z) / *w).into())
                .collect(),
        },
        Ok((knots, homogeneous)) => Curve::RationalSpline { knots, homogeneous },
        Err(_) => whole(),
    }
}

/// The line `curves` all run along: its first point and unit direction. `None` when a point that
/// holds one of them lies off it by more than the model's zone tolerance, or they have no length.
fn one_line(curves: &[Curve]) -> Result<Option<(Vec3, Vec3)>> {
    let mut points: Vec<Vec3> = Vec::new();
    for curve in curves {
        match curve {
            Curve::Line { start, end } => points.extend([Vec3::from(*start), Vec3::from(*end)]),
            Curve::Polyline { points: p } | Curve::Spline { points: p, .. } => {
                points.extend(p.iter().copied().map(Vec3::from));
            }
            Curve::RationalSpline { homogeneous, .. } => points.extend(
                homogeneous
                    .iter()
                    .map(|[x, y, z, w]| Vec3::new(*x, *y, *z) / *w),
            ),
            Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::SurfaceIntersection { .. } => {
                return Ok(None)
            }
        }
    }
    let Some(&first) = points.first() else {
        return Ok(None);
    };
    let farthest = points
        .iter()
        .copied()
        .max_by(|a, b| a.dist(first).total_cmp(&b.dist(first)));
    let Some(along) = farthest.and_then(|p| (p - first).normalized()) else {
        return Ok(None);
    };
    let tol = run("curve_plane::one_line", |k| {
        Ok(context_zone_tol_3d(k, None, SmallTopoType::NormalSize))
    })?;
    let on = |p: &Vec3| (*p - first).cross(along).len() <= tol;
    Ok(points.iter().all(on).then_some((first, along)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
        Curve::Line { start, end }
    }

    /// [`growth_plane`] of whole curves, all of them over 0 to 1 here.
    fn grow(curves: &[Curve], facing: Option<Vec3>) -> Result<CurvesPlane> {
        let pieces: Vec<_> = curves.iter().map(|c| (c.clone(), [0.0, 1.0])).collect();
        growth_plane(&pieces, facing)
    }

    /// An L in the plane x = 4, whichever leg comes first and whichever way it is drawn, faces +x;
    /// asked to face the other way it does, and asked for the ground plane it is a right angle off.
    #[test]
    fn a_bent_chain_has_one_growth_plane_however_it_is_listed() {
        let leg = line([4.0, 0.0, 0.0], [4.0, 9.0, 0.0]);
        let up = line([4.0, 0.0, 7.0], [4.0, 0.0, 0.0]);
        for chain in [[leg.clone(), up.clone()], [up.clone(), leg.clone()]] {
            let CurvesPlane::In(p) = grow(&chain, None).unwrap() else {
                panic!("one plane")
            };
            assert_eq!(p.origin.x, 4.0);
            assert!(p.normal().dist(Vec3::X) < 1e-12, "{p:?}");
            let CurvesPlane::In(p) = grow(&chain, Some(Vec3::new(-2.0, 0.0, 0.0))).unwrap() else {
                panic!("the same plane from behind")
            };
            assert!(p.normal().dist(-Vec3::X) < 1e-12, "{p:?}");
            let Ok(CurvesPlane::Tilted(by)) = grow(&chain, Some(Vec3::Z)) else {
                panic!("not the ground")
            };
            assert!((by - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{by}");
        }
    }

    /// A 3-4-5 line in the ground plane: any plane through it until one is asked for, and one that
    /// it leaves is told by the angle, asin(3/5) for the plane square to x.
    #[test]
    fn one_line_takes_the_plane_it_is_given() {
        let run = [
            line([0.0, 0.0, 2.0], [3.0, 4.0, 2.0]),
            line([6.0, 8.0, 2.0], [3.0, 4.0, 2.0]),
        ];
        assert_eq!(grow(&run, None), Ok(CurvesPlane::AlongOneLine));
        let CurvesPlane::In(p) = grow(&run, Some(Vec3::Z)).unwrap() else {
            panic!("the plane facing up")
        };
        assert!(
            p.normal().dist(Vec3::Z) < 1e-12 && p.origin.z == 2.0,
            "{p:?}"
        );
        let Ok(CurvesPlane::Tilted(by)) = grow(&run, Some(Vec3::X)) else {
            panic!("the line leaves the plane")
        };
        assert!((by - 0.6f64.det_asin()).abs() < 1e-12, "{by}");
        assert!(grow(&run, Some(Vec3::ZERO)).is_err());
    }

    /// Three edges of a box that meet in a corner, and two skew lines, share no plane, whatever is
    /// asked for.
    #[test]
    fn curves_in_no_plane_are_apart() {
        let corner = [
            line([0.0; 3], [5.0, 0.0, 0.0]),
            line([0.0; 3], [0.0, 5.0, 0.0]),
            line([0.0; 3], [0.0, 0.0, 5.0]),
        ];
        let skew = [
            line([0.0; 3], [5.0, 0.0, 0.0]),
            line([0.0, 1.0, 5.0], [0.0, 6.0, 5.0]),
        ];
        for facing in [None, Some(Vec3::Z)] {
            assert_eq!(grow(&corner, facing), Ok(CurvesPlane::Apart));
            assert_eq!(grow(&skew, facing), Ok(CurvesPlane::Apart));
        }
    }

    fn spline(points: &[[f64; 3]]) -> Curve {
        Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: points.to_vec(),
        }
    }

    #[test]
    fn a_planar_spline_and_line_give_their_plane() {
        let wave = spline(&[
            [0.0, 0.0, 5.0],
            [10.0, 4.0, 5.0],
            [20.0, -3.0, 5.0],
            [30.0, 2.0, 5.0],
        ]);
        let line = Curve::Line {
            start: [30.0, 2.0, 5.0],
            end: [0.0, 0.0, 5.0],
        };
        let plane = plane_of(&[wave, line]).unwrap().unwrap();
        assert_eq!(plane.origin, [0.0, 0.0, 5.0]);
        assert!(plane.normal[2].abs() > 1.0 - 1e-15, "{:?}", plane.normal);
    }

    #[test]
    fn a_twisted_spline_or_collinear_lines_give_none() {
        let twisted = spline(&[
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 1.0],
        ]);
        assert_eq!(plane_of(&[twisted]), Ok(None));
        let a = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 1.0, 1.0],
        };
        let b = Curve::Line {
            start: [2.0, 2.0, 2.0],
            end: [5.0, 5.0, 5.0],
        };
        assert_eq!(plane_of(&[a, b]), Ok(None));
        assert_eq!(plane_of(&[]), Err(Error::Argument));
    }

    /// A straight curve with a weight of 2 in its middle: its control points are (0, 3), (2, 3), (6, 3)
    /// and (10, 3) once divided by their weights, on the line y = 3, so any plane through it will do.
    #[test]
    fn a_weighted_curve_along_a_line_is_read_at_its_points() {
        let straight = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [0.0, 3.0, 0.0, 1.0],
                [4.0, 6.0, 0.0, 2.0],
                [12.0, 6.0, 0.0, 2.0],
                [10.0, 3.0, 0.0, 1.0],
            ],
        };
        let chain = [straight];
        assert_eq!(grow(&chain, None).unwrap(), CurvesPlane::AlongOneLine);
        let CurvesPlane::In(p) = grow(&chain, Some(Vec3::Y)).unwrap() else {
            panic!("one plane")
        };
        assert!(
            p.origin.y == 3.0 && p.normal().dist(Vec3::Y) < 1e-12,
            "{p:?}"
        );
    }

    /// Only the picked piece counts. The first span of the spline has its control points at z = 0
    /// and the second climbs to z = 5; the polyline turns upward after its corner at (4, 3, 0); the
    /// line is drawn from (0, 0, 7) to (1, 0, 7) and used from x = 2 to 6.
    #[test]
    fn a_curve_outside_its_piece_does_not_tilt_the_plane() {
        let climbs = |second: [f64; 3]| Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
            points: vec![
                [0.0, 0.0, 0.0],
                second,
                [6.0, 0.0, 0.0],
                [9.0, 0.0, 0.0],
                [12.0, 0.0, 5.0],
            ],
        };
        let bent = climbs([3.0, 4.0, 0.0]);
        for over in [[0.0, 1.0], [1.0, 0.0], [0.25, 0.5]] {
            let CurvesPlane::In(p) = growth_plane(&[(bent.clone(), over)], None).unwrap() else {
                panic!("the ground plane over {over:?}")
            };
            assert!(p.normal().dist(Vec3::Z) < 1e-12, "{p:?}");
        }
        let whole = [(bent, [0.0, 2.0])];
        assert_eq!(growth_plane(&whole, None), Ok(CurvesPlane::Apart));
        let straight = [(climbs([3.0, 0.0, 0.0]), [0.0, 1.0])];
        assert_eq!(growth_plane(&straight, None), Ok(CurvesPlane::AlongOneLine));

        let corner = Curve::Polyline {
            points: vec![[0.0; 3], [4.0, 0.0, 0.0], [4.0, 3.0, 0.0], [4.0, 3.0, 9.0]],
        };
        let CurvesPlane::In(p) = growth_plane(&[(corner.clone(), [0.5, 2.0])], None).unwrap()
        else {
            panic!("the ground plane")
        };
        assert!(
            p.normal().dist(Vec3::Z) < 1e-12 && p.origin.x == 2.0,
            "{p:?}"
        );
        assert_eq!(
            growth_plane(&[(corner, [0.0, 3.0])], None),
            Ok(CurvesPlane::Apart)
        );

        let long = [(line([0.0, 0.0, 7.0], [1.0, 0.0, 7.0]), [2.0, 6.0])];
        let CurvesPlane::In(p) = growth_plane(&long, Some(Vec3::Y)).unwrap() else {
            panic!("the plane facing y")
        };
        assert_eq!((p.origin.x, p.origin.z), (2.0, 7.0));
    }
}
