//! Where a curve crosses or touches another curve, a plane or a trimmed face, with the directions
//! the two have there ([`curves_meet`], [`curve_meets_plane`], [`curve_meets_face`]).
//!
//! The places are those of the curve intersections ([`curve_contacts`], [`curve_face_contacts`],
//! [`curve_plane_section`](crate::intersect::api_intersectors::curve_plane_section)'s solve),
//! within the model's zone tolerance, so curves that only come near each other do not meet, and a
//! stretch the two share is told from a place where they cross.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::api_intersectors::{
    curve_contacts, curve_face_contacts, curve_plane_contacts,
};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::query::api_queries::face_parameters_at_point;
use crate::query::brep::evaluate_surface_normal;
use crate::query::face::calculate_bounding_box;
use crate::topology::face::p2::{outer_faceuse, surface, upward_faceuse};
use crate::topology::{Brep, FaceId};

const OP: &str = "query::curve_meets";

/// One piece of a curve: a kernel curve over an interval. A line over an interval that is not
/// finite is the whole line.
#[derive(Debug, Clone)]
pub struct Piece {
    /// The curve.
    pub curve: Curve,
    /// Its part.
    pub interval: Extent1d,
}

impl Piece {
    fn unbounded(&self) -> bool {
        !(self.interval.min().is_finite() && self.interval.max().is_finite())
    }
}

/// A place where a curve meets something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meet {
    /// The first curve's point.
    pub at: Point3,
    /// The first curve's unit tangent.
    pub along: Vec3,
    /// The second curve's unit tangent, or the unit normal of the plane or of the face, out of
    /// its body; zero where the face has none.
    pub across: Vec3,
    /// How far along the first curve it is and how far along the second one, from 0 to 1; zero for
    /// a line without ends and for what is no curve.
    pub own: [f64; 2],
}

/// Where a curve meets something.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meets {
    /// The places, in order along the first curve, each once.
    pub points: Vec<Meet>,
    /// The ends of each stretch the first curve shares with the other.
    pub shared: Vec<[Point3; 2]>,
    /// Whether the first curve closes on itself.
    pub closed: bool,
    /// Whether the second one does.
    pub second_closed: bool,
}

impl Meets {
    /// Adds `meet` unless it is already there within `tolerance`: a place where two pieces join,
    /// or the seam of a closed curve or face, is found from both sides.
    fn add(&mut self, meet: Meet, tolerance: f64) {
        if !self
            .points
            .iter()
            .any(|m| m.at.distance(meet.at) <= tolerance)
        {
            self.points.push(meet);
        }
    }

    /// Adds the stretch from `from` to `to` unless it is already there: one along the seam of a
    /// closed face is found from both sides.
    fn share(&mut self, from: Point3, to: Point3, tolerance: f64) {
        let there = |[a, b]: &[Point3; 2]| {
            (a.distance(from) <= tolerance && b.distance(to) <= tolerance)
                || (a.distance(to) <= tolerance && b.distance(from) <= tolerance)
        };
        if !self.shared.iter().any(there) {
            self.shared.push([from, to]);
        }
    }

    /// Drops the places at an end of a shared stretch: they are the stretch's.
    fn done(mut self, tolerance: f64) -> Self {
        let shared = &self.shared;
        self.points.retain(|m| {
            !shared
                .iter()
                .flatten()
                .any(|e| e.distance(m.at) <= tolerance)
        });
        self
    }
}

/// Where the curve of `first`'s pieces and that of `second`'s cross or touch. Of a line without
/// ends the part beside the other curve is taken.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a side with no piece, a curve other than a line without ends,
/// or two of them; those of the curve intersection and the evaluations.
pub fn curves_meet(k: &Kernel, first: &[Piece], second: &[Piece]) -> Result<Meets> {
    let tolerance = zone_tol3d(k, USE_DEFAULT);
    let ends = [first, second].map(|pieces| !pieces.iter().any(Piece::unbounded));
    let (first, second) = (
        bounded(k, first, |k| curve_box(k, second))?,
        bounded(k, second, |k| curve_box(k, first))?,
    );
    let mut meets = Meets {
        closed: closes(k, &first, tolerance)?,
        second_closed: closes(k, &second, tolerance)?,
        ..Meets::default()
    };
    let [first_ends, second_ends] = ends;
    for (i, a) in first.iter().enumerate() {
        let mut found = Vec::new();
        for (j, b) in second.iter().enumerate() {
            let c = curve_contacts(k, &a.curve, &a.interval, &b.curve, &b.interval, tolerance)?;
            for (ta, tb) in c.points {
                let on_b = if second_ends {
                    part(&second, j, tb)
                } else {
                    0.0
                };
                found.push((ta, tangent(k, b, tb)?, on_b));
            }
            for [(from, _), (to, _)] in c.stretches {
                let (from, to) = (
                    a.curve.evaluate_point(k, from)?,
                    a.curve.evaluate_point(k, to)?,
                );
                meets.share(from, to, tolerance);
            }
        }
        found.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (t, across, on_b) in found {
            let on_a = if first_ends { part(&first, i, t) } else { 0.0 };
            let meet = Meet {
                at: a.curve.evaluate_point(k, t)?,
                along: tangent(k, a, t)?,
                across,
                own: [on_a, on_b],
            };
            meets.add(meet, tolerance);
        }
    }
    Ok(meets.done(tolerance))
}

/// Where the curve of `pieces` crosses or touches the plane through `point` square to `normal`.
/// A stretch of it in the plane is shared.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for no piece, a piece without ends or a zero normal; those of the
/// intersection and the evaluations.
pub fn curve_meets_plane(
    k: &Kernel,
    pieces: &[Piece],
    point: Point3,
    normal: Vec3,
) -> Result<Meets> {
    let tolerance = zone_tol3d(k, USE_DEFAULT);
    let across = normal.unitize()?;
    let pieces = bounded(k, pieces, |_| Err(endless()))?;
    let mut meets = Meets {
        closed: closes(k, &pieces, tolerance)?,
        ..Meets::default()
    };
    for (i, piece) in pieces.iter().enumerate() {
        let found = curve_plane_contacts(k, &piece.curve, &piece.interval, point, normal)?;
        let mut ts = found.points;
        for [from, to] in found.stretches {
            let (start, end) = (
                piece.curve.evaluate_point(k, from)?,
                piece.curve.evaluate_point(k, to)?,
            );
            // a whole closed curve ends where it starts and is no point for that
            let middle = piece.curve.evaluate_point(k, 0.5 * (from + to))?;
            if start.distance(end).max(start.distance(middle)) > tolerance {
                meets.share(start, end, tolerance);
            } else {
                ts.push(from);
            }
        }
        ts.sort_by(f64::total_cmp);
        for t in ts {
            let at = piece.curve.evaluate_point(k, t)?;
            let meet = Meet {
                at,
                along: tangent(k, piece, t)?,
                across,
                own: [part(&pieces, i, t), 0.0],
            };
            meets.add(meet, tolerance);
        }
    }
    Ok(meets.done(tolerance))
}

/// Where the curve of `pieces` crosses or touches face `f` of `b`, inside its boundary or on it.
/// Of a line without ends the part beside the face is taken.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for no piece or a curve other than a line without ends; those of
/// the curve and face intersection, the face's box and the evaluations.
pub fn curve_meets_face(k: &Kernel, pieces: &[Piece], b: &mut Brep, f: FaceId) -> Result<Meets> {
    let tolerance = zone_tol3d(k, USE_DEFAULT);
    let ends = !pieces.iter().any(Piece::unbounded);
    let pieces = bounded(k, pieces, |k| calculate_bounding_box(k, &mut *b, f, false))?;
    let mut meets = Meets {
        closed: closes(k, &pieces, tolerance)?,
        ..Meets::default()
    };
    for (i, piece) in pieces.iter().enumerate() {
        // the face solve takes the whole curve: give it the part alone
        let mut curve = piece.curve.copy(k)?;
        let mut interval = piece.interval;
        curve.trim(k, &mut interval, TrimMode::Notify)?;
        for contact in curve_face_contacts(k, &curve, b, f, tolerance)? {
            let [from, to] = contact.t;
            let at = curve.evaluate_point(k, from)?;
            let end = curve.evaluate_point(k, to)?;
            if at.distance(end) > tolerance || to - from > 0.5 * (interval.max() - interval.min()) {
                meets.share(at, end, tolerance);
                continue;
            }
            let normal = match face_parameters_at_point(k, b, f, at, tolerance)? {
                Some(uv) => outward(k, b, f, uv)?,
                None => None,
            };
            let across = normal.unwrap_or(Vec3::ZERO);
            let on = if ends { part(&pieces, i, from) } else { 0.0 };
            let meet = Meet {
                at,
                along: tangent(k, piece, from)?,
                across,
                own: [on, 0.0],
            };
            meets.add(meet, tolerance);
        }
    }
    Ok(meets.done(tolerance))
}

/// The unit normal of face `f` at `uv`, out of its body; `None` where it has none.
///
/// # Errors
///
/// Those of the face's uses and surface.
pub(super) fn outward(k: &Kernel, b: &Brep, f: FaceId, uv: Point2) -> Result<Option<Vec3>> {
    // the surface's normal points out of the body where the upward use is the outer one
    let inward = outer_faceuse(b, f)? != upward_faceuse(b, f)?;
    let normal = evaluate_surface_normal(k, surface(b, f)?, uv)
        .and_then(Vec3::unitize)
        .ok();
    Ok(normal.map(|n| if inward { -n } else { n }))
}

fn endless() -> SolidError {
    SolidError::invalid_input(OP, "the curve has no ends")
}

/// The pieces with a line without ends cut to the part beside the box `near` gives.
fn bounded(
    k: &Kernel,
    pieces: &[Piece],
    near: impl FnOnce(&Kernel) -> Result<Extent3d>,
) -> Result<Vec<Piece>> {
    let [first, rest @ ..] = pieces else {
        return Err(SolidError::invalid_input(OP, "the curve has no piece"));
    };
    if !pieces.iter().any(Piece::unbounded) {
        return Ok(pieces.to_vec());
    }
    if !rest.is_empty() || !matches!(first.curve.kind(), CurveKind::Line(_)) {
        return Err(endless());
    }
    let near = near(k)?;
    let start = first.curve.evaluate_point(k, 0.0)?;
    let step = first.curve.evaluate_point(k, 1.0)? - start;
    let size = near.min.distance(near.max);
    let length = step.length();
    if !(length > 0.0 && size.is_finite()) {
        return Err(SolidError::invalid_input(OP, "the line has no direction"));
    }
    let middle = near.min + (near.max - near.min) * 0.5;
    let at = (middle - start).dot(step) / (length * length);
    // the box lies within half its diagonal of its middle; the other half keeps the line's ends
    // clear of what it meets
    let reach = (size + 1.0) / length;
    Ok(vec![Piece {
        curve: first.curve.copy(k)?,
        interval: Extent1d::from_min_max(at - reach, at + reach),
    }])
}

/// How far along the curve of `pieces` parameter `t` of piece `index` is, from 0 to 1, each piece
/// being as long as the others.
fn part(pieces: &[Piece], index: usize, t: f64) -> f64 {
    let Some(piece) = pieces.get(index) else {
        return 0.0;
    };
    let (min, max) = (piece.interval.min(), piece.interval.max());
    let on = ((t - min) / (max - min)).clamp(0.0, 1.0);
    let part = (index as f64 + on) / pieces.len() as f64;
    if part.is_finite() {
        part
    } else {
        0.0
    }
}

/// The box of the pieces' curve.
fn curve_box(k: &Kernel, pieces: &[Piece]) -> Result<Extent3d> {
    let request = BoundingBoxRequest {
        normal: true,
        ..BoundingBoxRequest::default()
    };
    let mut all: Option<Extent3d> = None;
    for piece in pieces {
        if piece.unbounded() {
            return Err(endless());
        }
        let boxes = piece
            .curve
            .calculate_bounding_box(k, &piece.interval, request, false)?;
        let own = boxes.normal.unwrap_or_default();
        all = Some(all.map_or(own, |a| a.union(&own)));
    }
    all.ok_or_else(|| SolidError::invalid_input(OP, "the curve has no piece"))
}

/// Whether the pieces' curve ends where it starts.
fn closes(k: &Kernel, pieces: &[Piece], tolerance: f64) -> Result<bool> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Ok(false);
    };
    let start = first.curve.evaluate_point(k, first.interval.min())?;
    let end = last.curve.evaluate_point(k, last.interval.max())?;
    Ok(start.distance(end) <= tolerance)
}

/// The unit tangent of `piece` at `t`, the way it runs; at its far end the way it arrives.
fn tangent(k: &Kernel, piece: &Piece, t: f64) -> Result<Vec3> {
    let mut out = [Vec3::UNDEF; 2];
    let from_left = t < piece.interval.max();
    piece.curve.evaluate_into(k, t, from_left, true, &mut out)?;
    let [_, d] = out;
    d.unitize()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::curve::from_parameters::from_parameters;
    use crate::curve::line::Line;
    use crate::eval::{self, Frame};
    use crate::primitive::api_primitives::{create_cylinder, create_sphere};

    fn segment(a: [f64; 3], b: [f64; 3]) -> Piece {
        let (a, b) = (Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2]));
        Piece {
            curve: Curve::from(Line::create_canonical(a, b - a)),
            interval: Extent1d::from_min_max(0.0, 1.0),
        }
    }

    /// The face of `b` whose normal at `p` is not along z: the cylinder's side.
    fn side(k: &Kernel, b: &mut Brep, p: Point3) -> FaceId {
        b.face_list()
            .to_vec()
            .into_iter()
            .find(|&f| {
                face_parameters_at_point(k, b, f, p, 1e-5)
                    .unwrap()
                    .is_some()
            })
            .unwrap()
    }

    /// #36620: the segment (-15, y, 4) to (15, y, 4) and the side of the cylinder of radius 10
    /// about z from 0 to 8. It crosses at `x = ±sqrt(100 - y²)`.
    #[test]
    fn a_segment_crosses_a_cylinder_twice_then_touches_then_misses() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 10.0, 8.0).unwrap();
        let f = side(&k, &mut b, Point3::new(6.0, 8.0, 4.0));
        for (y, xs) in [
            (6.0, vec![-8.0, 8.0]),
            (8.0, vec![-6.0, 6.0]),
            (0.0, vec![-10.0, 10.0]),
            (10.0, vec![0.0]),
            (10.001, vec![]),
            (11.0, vec![]),
        ] {
            let line = segment([-15.0, y, 4.0], [15.0, y, 4.0]);
            let m = curve_meets_face(&k, &[line], &mut b, f).unwrap();
            assert_eq!(m.points.len(), xs.len(), "y = {y}: {m:?}");
            assert!(m.shared.is_empty() && !m.closed, "y = {y}: {m:?}");
            for (p, x) in m.points.iter().zip(&xs) {
                assert!(
                    p.at.distance(Point3::new(*x, y, 4.0)) < 1e-6,
                    "y = {y}: {p:?}"
                );
                assert!((p.along - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-12);
                let out = Vec3::new(x / 10.0, y / 10.0, 0.0);
                assert!((p.across - out).length() < 1e-6, "out of the solid: {p:?}");
            }
        }
        // above the cylinder's top the face is not there, though its surface is
        let above = segment([-15.0, 6.0, 9.0], [15.0, 6.0, 9.0]);
        assert!(curve_meets_face(&k, &[above], &mut b, f)
            .unwrap()
            .points
            .is_empty());
        // a segment that ends inside has the way in only
        let short = segment([-15.0, 6.0, 4.0], [0.0, 6.0, 4.0]);
        assert_eq!(
            curve_meets_face(&k, &[short], &mut b, f)
                .unwrap()
                .points
                .len(),
            1
        );
        // the whole line through the same two points
        let mut whole = segment([200.0, 6.0, 4.0], [201.0, 6.0, 4.0]);
        whole.interval = Extent1d::from_min_max(f64::NEG_INFINITY, f64::INFINITY);
        let m = curve_meets_face(&k, &[whole], &mut b, f).unwrap();
        assert_eq!(m.points.len(), 2, "{m:?}");
    }

    /// #36620: a segment on a generator of the cylinder shares its whole length with the side.
    #[test]
    fn a_segment_on_the_cylinder_is_shared() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 10.0, 8.0).unwrap();
        let f = side(&k, &mut b, Point3::new(6.0, 8.0, 4.0));
        for (x, y) in [(10.0, 0.0), (6.0, 8.0)] {
            let on = segment([x, y, 1.0], [x, y, 7.0]);
            let m = curve_meets_face(&k, &[on], &mut b, f).unwrap();
            assert!(m.points.is_empty(), "{m:?}");
            let [[from, to]] = m.shared[..] else {
                panic!("{m:?}")
            };
            assert!(from.distance(Point3::new(x, y, 1.0)) < 1e-6, "{m:?}");
            assert!(to.distance(Point3::new(x, y, 7.0)) < 1e-6, "{m:?}");
        }
    }

    #[test]
    fn a_segment_through_a_sphere_and_past_it() {
        let mut k = Kernel::default();
        let mut b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let f = b.face_list()[0];
        let through = segment([-15.0, 6.0, 0.0], [15.0, 6.0, 0.0]);
        let m = curve_meets_face(&k, &[through], &mut b, f).unwrap();
        let xs: Vec<f64> = m.points.iter().map(|p| p.at.x).collect();
        assert!(
            xs.len() == 2 && (xs[0] + 8.0).abs() < 1e-6 && (xs[1] - 8.0).abs() < 1e-6,
            "{m:?}"
        );
        let past = segment([-15.0, 10.01, 0.0], [15.0, 10.01, 0.0]);
        assert_eq!(
            curve_meets_face(&k, &[past], &mut b, f).unwrap(),
            Meets::default()
        );
    }

    #[test]
    fn curves_meet_where_they_cross_and_not_where_they_come_near() {
        let k = Kernel::default();
        let a = segment([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
        let across = segment([4.0, -5.0, 0.0], [4.0, 5.0, 0.0]);
        let m = curves_meet(&k, std::slice::from_ref(&a), &[across]).unwrap();
        let [p] = m.points[..] else { panic!("{m:?}") };
        assert!(p.at.distance(Point3::new(4.0, 0.0, 0.0)) < 1e-9, "{p:?}");
        assert!(
            (p.across - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-9,
            "{p:?}"
        );
        // a hundredth above it, short of it, and along part of it
        let near = segment([4.0, -5.0, 0.01], [4.0, 5.0, 0.01]);
        assert!(curves_meet(&k, std::slice::from_ref(&a), &[near])
            .unwrap()
            .points
            .is_empty());
        let short = segment([4.0, -5.0, 0.0], [4.0, -1.0, 0.0]);
        assert!(curves_meet(&k, std::slice::from_ref(&a), &[short])
            .unwrap()
            .points
            .is_empty());
        let part = segment([6.0, 0.0, 0.0], [20.0, 0.0, 0.0]);
        let m = curves_meet(&k, &[a], &[part]).unwrap();
        assert!(m.points.is_empty() && m.shared.len() == 1, "{m:?}");
    }

    /// The whole circle of radius 5 about `origin`, in the plane of the x axis and `y_axis`.
    fn circle(k: &Kernel, origin: [f64; 3], y_axis: [f64; 3]) -> Piece {
        let frame = Frame {
            origin,
            x_axis: [1.0, 0.0, 0.0],
            y_axis,
        };
        let round = eval::Curve::Circle { frame, radius: 5.0 };
        let made = from_parameters(k, &round, [0.0, std::f64::consts::TAU]).unwrap();
        Piece {
            curve: made.curve,
            interval: made.interval,
        }
    }

    /// A whole circle in the plane ends where it starts, which is no place where it meets it.
    #[test]
    fn a_circle_in_a_plane_is_shared_and_one_across_it_is_not() {
        let k = Kernel::default();
        let (o, n) = (Point3::ZERO, Vec3::new(0.0, 0.0, 1.0));
        let flat = circle(&k, [0.0; 3], [0.0, 1.0, 0.0]);
        let m = curve_meets_plane(&k, &[flat], o, n).unwrap();
        assert!(m.points.is_empty() && !m.shared.is_empty(), "{m:?}");
        // upright about (0, 0, 3) it goes through z = 0 at x = ±4, and about (0, 0, 5) touches it
        let upright = |z: f64| circle(&k, [0.0, 0.0, z], [0.0, 0.0, 1.0]);
        let m = curve_meets_plane(&k, &[upright(3.0)], o, n).unwrap();
        assert!(m.shared.is_empty() && m.points.len() == 2, "{m:?}");
        assert!(
            m.points.iter().all(|p| (p.at.x.abs() - 4.0).abs() < 1e-6),
            "{m:?}"
        );
        let m = curve_meets_plane(&k, &[upright(5.0)], o, n).unwrap();
        assert!(m.shared.is_empty() && m.points.len() == 1, "{m:?}");
    }

    #[test]
    fn a_polyline_meets_a_plane_at_each_crossing_and_shares_what_lies_in_it() {
        let k = Kernel::default();
        let (o, n) = (Point3::ZERO, Vec3::new(0.0, 0.0, 1.0));
        let zigzag = [
            segment([0.0, 0.0, -1.0], [2.0, 0.0, 1.0]),
            segment([2.0, 0.0, 1.0], [4.0, 0.0, -1.0]),
            segment([4.0, 0.0, -1.0], [6.0, 0.0, 1.0]),
        ];
        let m = curve_meets_plane(&k, &zigzag, o, n).unwrap();
        let xs: Vec<f64> = m.points.iter().map(|p| p.at.x).collect();
        assert_eq!(xs.len(), 3, "{m:?}");
        for (x, want) in xs.iter().zip([1.0, 3.0, 5.0]) {
            assert!((x - want).abs() < 1e-9, "{m:?}");
        }
        let flat = [segment([0.0, 0.0, 0.0], [2.0, 0.0, 0.0])];
        let m = curve_meets_plane(&k, &flat, o, n).unwrap();
        assert!(m.points.is_empty() && m.shared.len() == 1, "{m:?}");
    }
}
