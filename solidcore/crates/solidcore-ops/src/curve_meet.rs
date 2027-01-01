//! Where a curve made of pieces crosses or touches another one, a plane or a trimmed face of a
//! body ([`curves_meet`], [`curve_meets_plane`], [`Body::curve_meets_face`]): the kernel's exact
//! intersections and the directions there ([`solidcore::query::curve_meets`]); and where a point is
//! straight over a face ([`Body::face_feet`]). Ops checks the records and converts.

use solidcore::curve::from_parameters::from_parameters;
use solidcore::geom::vector3d::Vec3 as KVec3;
use solidcore::kernel::Kernel;
use solidcore::query::curve_meets::{self as kernel, Piece};
use solidcore::{Point3, SolidError};
use solidcore_record::brep::{check_curve, Budget, Curve};
use solidcore_record::curve_query::{Feet, Meet, Meets};
use solidcore_record::{Plane, Vec3};

use crate::body::Body;
use crate::order::{self, Order};
use crate::session::{run, with_body};
use crate::sweep::coord_ok;
use crate::{Error, Result};

/// A curve as its pieces end to end, each over an interval of its record's parameter. One
/// [`Curve::Line`] over `[-inf, inf]` is the whole line through its two points.
pub type Pieces<'a> = &'a [(&'a Curve, [f64; 2])];

type Records = Vec<(solidcore::eval::Curve, [f64; 2])>;

fn records(pieces: Pieces) -> Result<Records> {
    if pieces.is_empty() {
        return Err(Error::Argument);
    }
    let mut out = Vec::with_capacity(pieces.len());
    for &(curve, interval) in pieces {
        let whole = interval == [f64::NEG_INFINITY, f64::INFINITY]
            && matches!(curve, Curve::Line { .. })
            && pieces.len() == 1;
        if !(whole || interval.iter().all(|t| t.is_finite()))
            || check_curve(curve, &mut Budget::input()).is_err()
        {
            return Err(Error::Argument);
        }
        let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        out.push((record, interval));
    }
    Ok(out)
}

fn made(k: &Kernel, records: &Records) -> solidcore::Result<Vec<Piece>> {
    records
        .iter()
        .map(|(record, interval)| {
            let made = from_parameters(k, record, *interval)?;
            Ok(Piece {
                curve: made.curve,
                interval: made.interval,
            })
        })
        .collect()
}

/// The kernel's answer as data; its refusal of the input as [`Error::Argument`].
fn answer(
    found: solidcore::Result<kernel::Meets>,
    on_surface: bool,
) -> solidcore::Result<Result<Meets>> {
    let found = match found {
        Ok(found) => found,
        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
        Err(e) => return Err(e),
    };
    let vec = |v: KVec3| Vec3::new(v.x, v.y, v.z);
    let points = found.points.into_iter().map(|m| {
        let (along, across) = (vec(m.along), vec(m.across));
        Meet {
            at: vec(m.at),
            along,
            across,
            touch: cad_geom::curve_meet::touches(along, across, on_surface),
            own: m.own,
        }
    });
    Ok(Ok(Meets {
        points: points.collect(),
        shared: found.shared.into_iter().map(|s| s.map(vec)).collect(),
        on_surface,
        closed: found.closed,
        round: [found.closed, found.second_closed],
        ..Meets::default()
    }))
}

/// Where the curve of the pieces `a` crosses or touches that of `b`, within the model's zone
/// tolerance.
///
/// # Errors
/// [`Error::Argument`] for no pieces, a curve the record refuses, an interval that is not finite
/// (but a whole line's) or two whole lines; the kernel's status otherwise.
pub fn curves_meet(a: Pieces, b: Pieces) -> Result<Meets> {
    let (a, b) = (records(a)?, records(b)?);
    run("curve_meet::curves_meet", |k| {
        let found = made(k, &a)
            .and_then(|a| Ok((a, made(k, &b)?)))
            .and_then(|(a, b)| kernel::curves_meet(k, &a, &b));
        answer(found, false)
    })?
}

/// Where the curve of `pieces` crosses or touches `plane`.
///
/// # Errors
/// As [`curves_meet`], and [`Error::Argument`] for a plane that is not finite.
pub fn curve_meets_plane(pieces: Pieces, plane: &Plane) -> Result<Meets> {
    let axes = [plane.origin, plane.x, plane.y].map(<[f64; 3]>::from);
    if !axes.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    let pieces = records(pieces)?;
    let [origin, ..] = axes;
    let (origin, normal) = (
        Point3::from(origin),
        cad_geom::constraint::frame_normal(plane.x.into(), plane.y.into()).into(),
    );
    run("curve_meet::curve_meets_plane", |k| {
        let found = made(k, &pieces)
            .and_then(|pieces| kernel::curve_meets_plane(k, &pieces, origin, normal));
        answer(found, true)
    })?
}

impl Body {
    /// Where the curve of `pieces` crosses or touches record face `face`, inside its boundary or
    /// on it. The normals point out of the body.
    ///
    /// # Errors
    /// As [`curves_meet`], and [`Error::Argument`] for a face past the body's.
    pub fn curve_meets_face(&self, order: &Order, face: usize, pieces: Pieces) -> Result<Meets> {
        let (f, pieces) = (order::face(order, face)?, records(pieces)?);
        with_body("curve_meets_face", self, |k, b| {
            let found = made(k, &pieces).and_then(|p| kernel::curve_meets_face(k, &p, b, f));
            answer(found, true)
        })?
    }

    /// Where point `p` is straight over record face `face`
    /// ([`solidcore::query::face_feet::face_feet`]), the nearest place first. The normals point out
    /// of the body.
    ///
    /// # Errors
    /// [`Error::Argument`] for a face past the body's or a point that is not finite; the kernel's
    /// status otherwise.
    pub fn face_feet(&self, order: &Order, face: usize, p: [f64; 3]) -> Result<Feet> {
        let f = order::face(order, face)?;
        if !coord_ok(&p) {
            return Err(Error::Argument);
        }
        let vec = |v: KVec3| Vec3::new(v.x, v.y, v.z);
        with_body("face_feet", self, |k, b| {
            let feet = solidcore::query::face_feet::face_feet(k, b, f, Point3::from(p))?;
            let points = feet.places.iter().map(|foot| Meet {
                at: vec(foot.at),
                along: Vec3::ZERO,
                across: vec(foot.normal),
                touch: true,
                own: foot.own,
            });
            Ok(Ok(Feet {
                meets: Meets {
                    points: points.collect(),
                    on_surface: true,
                    round: feet.round,
                    ..Meets::default()
                },
                tied: feet.tied,
                beside: feet.beside,
                around: feet.around,
            }))
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
        Curve::Line { start, end }
    }

    #[test]
    fn a_whole_line_and_a_segment_meet_a_circle() {
        // x² + y² = 100 at y = 6: x = ±8
        let circle = Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let round = [(&circle, [0.0, std::f64::consts::TAU])];
        let l = line([100.0, 6.0, 0.0], [101.0, 6.0, 0.0]);
        let whole = [(&l, [f64::NEG_INFINITY, f64::INFINITY])];
        let m = curves_meet(&whole, &round).unwrap();
        let xs: Vec<f64> = m.points.iter().map(|p| p.at.x).collect();
        assert!(xs.len() == 2 && (xs[0] + 8.0).abs() < 1e-6 && (xs[1] - 8.0).abs() < 1e-6);
        assert!(!m.on_surface && m.points.iter().all(|p| !p.touch));
        assert_eq!(curves_meet(&[(&l, [0.0, 1.0])], &round).unwrap().points, []);
        assert_eq!(curves_meet(&whole, &whole), Err(Error::Argument));
        assert_eq!(curves_meet(&[], &round), Err(Error::Argument));
    }

    #[test]
    fn a_touch_on_a_plane_says_so() {
        // the top of the circle of radius 5 about (0, 0, 5) in the xz plane touches z = 10
        let circle = Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, 5.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 5.0,
        };
        let round = [(&circle, [0.0, std::f64::consts::TAU])];
        let at = |z: f64| Plane {
            origin: Vec3::new(0.0, 0.0, z),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        };
        let m = curve_meets_plane(&round, &at(10.0)).unwrap();
        assert!(m.closed && m.on_surface && m.points.len() == 1, "{m:?}");
        assert!(m.points[0].touch, "{m:?}");
        // at z = 8 it is crossed 4 to either side: 5² = 3² + 4²
        let m = curve_meets_plane(&round, &at(8.0)).unwrap();
        let mut xs: Vec<f64> = m.points.iter().map(|p| p.at.x).collect();
        xs.sort_by(f64::total_cmp);
        assert!(xs.len() == 2 && (xs[0] + 4.0).abs() < 1e-6 && (xs[1] - 4.0).abs() < 1e-6);
    }

    /// Circles of radius 10 about (0, 0) and (12, 0) cross at (6, ±8). A quarter of a circle is the
    /// curve ((1 - t)² + √2 t (1 - t), t² + √2 t (1 - t)) over its weight, which has the slope 8 / 6 at
    /// t = 2 - √2: (6, 8) is (2 - √2) / 4 along the first circle and, mirrored, that much before the
    /// half of the second. Moved, the crossings stay there.
    #[test]
    fn a_crossing_says_where_it_is_on_each_curve() {
        let circle = |x: f64| Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [x, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let round = [0.0, std::f64::consts::TAU];
        let q = (1.0 - std::f64::consts::FRAC_1_SQRT_2) / 2.0;
        for by in [0.0, 50.0] {
            let (a, b) = (circle(by), circle(12.0 + by));
            let m = curves_meet(&[(&a, round)], &[(&b, round)]).unwrap();
            assert!(m.round == [true; 2] && m.points.len() == 2, "{m:?}");
            for p in &m.points {
                let want = if p.at.y > 0.0 {
                    [q, 0.5 - q]
                } else {
                    [1.0 - q, 0.5 + q]
                };
                let off = |i: usize| (p.own[i] - want[i]).abs();
                assert!(off(0) < 1e-6 && off(1) < 1e-6, "{p:?}, not {want:?}");
            }
        }
        // a line without ends has no such place, a segment has
        let l = line([-20.0, 6.0, 0.0], [20.0, 6.0, 0.0]);
        let c = circle(0.0);
        let whole = [f64::NEG_INFINITY, f64::INFINITY];
        for (interval, want) in [(whole, [0.0, 0.0]), ([0.0, 1.0], [0.3, 0.7])] {
            let m = curves_meet(&[(&l, interval)], &[(&c, round)]).unwrap();
            let own: Vec<f64> = m.points.iter().map(|p| p.own[0]).collect();
            assert!(own.len() == 2 && own.iter().zip(want).all(|(o, w)| (o - w).abs() < 1e-6));
        }
    }
}
