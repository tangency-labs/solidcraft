//! Whether a plane is one of the planes square to a direction at a given height along it
//! (not upstream, #16713): the test of a prism's planar cap, which an extrusion's start and
//! end faces are. And whether a point, or a planar face by its corners, lies on such a plane
//! (not upstream, #16864): Delete Face extending a neighbour's plane across a gap.
//!
//! For a loft (not upstream, #17580): whether a section faces back from the one before it
//! ([`faces_back`]), and where a polyline leaves a plane ([`plane_departures`]): a closed guide
//! rail is opened where it leaves the first section.

use crate::geom::geom_utility::p1::{determinant_3_vectors, intersect_three_planes};
use crate::geom::vector3d::Vec3;

/// How far from parallel two unit normals may be for their planes to be square to each other:
/// the length of their cross product.
const SQUARE_TO: f64 = 1.0e-9;

/// Whether the plane through `face_origin` with unit normal `face_normal` is square to the unit
/// direction `normal` (the length of the cross product of the two normals under `1e-9`, so
/// either way round) and lies at `height` along `normal` from `origin`, to within `tol`. A
/// value that is not finite is no plane square to anything: `false`.
#[must_use]
pub fn is_square_plane_at(
    face_origin: Vec3,
    face_normal: Vec3,
    origin: Vec3,
    normal: Vec3,
    height: f64,
    tol: f64,
) -> bool {
    face_normal.cross(normal).length() < SQUARE_TO
        && ((face_origin - origin).dot(normal) - height).abs() <= tol
}

/// How far from the same direction two unit normals may be for their planes to face the same
/// way: one less their dot product.
const SAME_WAY: f64 = 1.0e-9;

/// Whether `point` lies within `tol` of the plane at `height` along the unit direction `normal`
/// from the world origin. A value that is not finite is on no plane: `false`.
#[must_use]
pub fn is_point_at(point: Vec3, normal: Vec3, height: f64, tol: f64) -> bool {
    (point.dot(normal) - height).abs() <= tol
}

/// Whether a planar face with unit normal `face_normal`, whose boundary has the corners
/// `corners`, lies on the plane at `height` along the unit direction `normal` from the world
/// origin, within `tol`: the normals point the same way (their dot within `1e-9` of one) and
/// every corner is on the plane ([`is_point_at`]). The normals alone do not settle it on a
/// large face: two within `1e-9` in dot (4.5e-5 rad) still part by 0.045 across a metre. No
/// corners, or a value that is not finite: `false`.
#[must_use]
pub fn is_face_on_plane_at(
    face_normal: Vec3,
    corners: &[Vec3],
    normal: Vec3,
    height: f64,
    tol: f64,
) -> bool {
    face_normal.dot(normal) > 1.0 - SAME_WAY
        && !corners.is_empty()
        && corners.iter().all(|p| is_point_at(*p, normal, height, tol))
}

/// Whether a loft section with plane normal `normal` and middle `middle` faces back from the
/// section before it, with normal `before_normal` (as turned to face along the loft) and middle
/// `before_middle`: whether the two normals point to opposite sides of the step from the one
/// middle to the other, one along the loft and the other against it. The rule is the same at
/// every angle between the planes: parallel planes face the same way when their normals do,
/// and at a quarter turn, where the normals are square whichever way the sections were drawn,
/// only the step tells. A normal square to the step faces neither way, and a section with it
/// does not face back; so does a value that is not finite.
#[must_use]
pub fn faces_back(before_normal: Vec3, before_middle: Vec3, normal: Vec3, middle: Vec3) -> bool {
    let step = middle - before_middle;
    let (a, b) = (before_normal.dot(step), normal.dot(step));
    (a < 0.0 && b > 0.0) || (a > 0.0 && b < 0.0)
}

/// `v` turned by the least rotation taking the unit normal `from` onto the unit normal `to`;
/// as it is where the two are parallel or opposite.
#[must_use]
pub fn turned_between(v: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    let k = from.cross(to);
    let (sin, cos) = (k.dot(k).sqrt(), from.dot(to));
    if sin > 1e-12 {
        let k = k * (1.0 / sin);
        v * cos + k.cross(v) * sin + k * (k.dot(v) * (1.0 - cos))
    } else {
        v
    }
}

/// `axis` (perpendicular to unit normal `from`) carried to the plane with unit normal
/// `to` by the least rotation taking `from` onto `to`. Shared by closed-section matching
/// and the skin's automatic seam alignment. Opposite normals keep the in-plane axis.
#[must_use]
pub fn carry_section_axis(axis: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    let unit = |v: Vec3| {
        let length = v.dot(v).sqrt();
        (length > 1e-300 && length.is_finite()).then(|| v * (1.0 / length))
    };
    let turned = turned_between(axis, from, to);
    unit(turned - to * to.dot(turned)).unwrap_or_else(|| {
        let other = if to.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        unit(to.cross(other)).unwrap_or(Vec3::X)
    })
}

/// Where the polyline `points` leaves the plane through `origin` with unit normal `normal`, in
/// order along it: each as the index of the segment it is on and the point. A segment leaves
/// the plane where it crosses it (its ends on opposite sides, each farther than `tol`: the
/// point where the segment meets the plane) or where it starts on the plane (within `tol`) and
/// ends off it (its start). A run along the plane leaves it at its last point; a segment that
/// ends on the plane arrives and does not leave.
#[must_use]
pub fn plane_departures(
    points: &[Vec3],
    origin: Vec3,
    normal: Vec3,
    tol: f64,
) -> Vec<(usize, Vec3)> {
    let side = |q: Vec3| (q - origin).dot(normal);
    points
        .windows(2)
        .enumerate()
        .filter_map(|(k, w)| {
            let [a, b] = w else { return None };
            let (fa, fb) = (side(*a), side(*b));
            if fa.abs() <= tol && fb.abs() > tol {
                Some((k, *a))
            } else if fa.abs() > tol && fb.abs() > tol && (fa < 0.0) != (fb < 0.0) {
                Some((k, *a + (*b - *a) * (fa / (fa - fb))))
            } else {
                None
            }
        })
        .collect()
}

/// The triple product of three unit normals under which their planes share a line (or two
/// are parallel) instead of meeting in one point.
const DEPENDENT: f64 = 1.0e-9;

/// Where the planes `n · x = d` of `planes` (unit normals) meet: one point when the normals'
/// triple product is at least [`DEPENDENT`] ([`intersect_three_planes`]), else `None`. Delete
/// Face's corner across a gap, where three neighbours' planes meet.
#[must_use]
pub fn three_planes_meet(planes: [(Vec3, f64); 3]) -> Option<Vec3> {
    let [(a, da), (b, db), (c, dc)] = planes;
    if determinant_3_vectors(a, b, c).abs() < DEPENDENT {
        return None;
    }
    intersect_three_planes(a * da, a, b * db, b, c * dc, c)
        .ok()
        .filter(|x| x.x.is_finite() && x.y.is_finite() && x.z.is_finite())
}

/// Where the line through `from` and `to` meets each plane `normal · x = height` of `planes`
/// (unit normals), with each point's distance from `from`: none for a plane the line runs
/// along (`|normal · (to − from)|` within 1e-9 of the segment's length), and none at all when
/// `from` and `to` lie within `close` of each other.
#[must_use]
pub fn line_planes_meet(
    from: Vec3,
    to: Vec3,
    planes: &[(Vec3, f64)],
    close: f64,
) -> Vec<(f64, Vec3)> {
    let dir = to - from;
    let len = dir.length();
    if len.is_nan() || len <= close {
        return Vec::new();
    }
    planes
        .iter()
        .filter_map(|&(n, d)| {
            let along = n.dot(dir);
            if along.abs() <= 1e-9 * len {
                return None;
            }
            let x = from + dir * ((d - n.dot(from)) / along);
            (x.x.is_finite() && x.y.is_finite() && x.z.is_finite()).then(|| (x.distance(from), x))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Carrying X about Z from the XZ plane to the radial plane at 120 degrees
    /// gives (-1/2, sqrt(3)/2, 0), not the axis of the nearer, oppositely facing plane.
    #[test]
    fn a_section_axis_is_carried_through_obtuse_turns_and_back() {
        let sin = 3.0_f64.sqrt() / 2.0;
        let from = -Vec3::Y;
        let to = Vec3::new(sin, 0.5, 0.0);
        let expected = Vec3::new(-0.5, sin, 0.0);
        let carried = carry_section_axis(Vec3::X, from, to);
        assert!((carried - expected).length() < 1e-14);
        assert!((carry_section_axis(carried, to, from) - Vec3::X).length() < 1e-14);
        assert_eq!(carry_section_axis(Vec3::X, from, from), Vec3::X);
        assert_eq!(carry_section_axis(Vec3::X, from, -from), Vec3::X);
        assert_eq!(carry_section_axis(Vec3::Z, from, to), Vec3::Z);
    }

    #[test]
    fn a_line_meets_the_planes_it_crosses_and_not_one_it_runs_along() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        // The line along x through (0, 1, 2): it crosses x = 5 at distance 5, runs along
        // y = 1 and z = 0.
        let met = line_planes_meet(
            Vec3::new(0.0, 1.0, 2.0),
            Vec3::new(1.0, 1.0, 2.0),
            &[(x, 5.0), (y, 1.0), (z, 0.0)],
            1e-9,
        );
        assert_eq!(met, vec![(5.0, Vec3::new(5.0, 1.0, 2.0))]);
        // A segment of no length meets nothing.
        assert!(line_planes_meet(
            Vec3::new(0.0, 1.0, 2.0),
            Vec3::new(0.0, 1.0, 2.0),
            &[(x, 5.0)],
            1e-9
        )
        .is_empty());
    }

    #[test]
    fn three_planes_meet_at_a_box_corner_and_not_along_a_ridge() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        assert_eq!(
            three_planes_meet([(x, 2.0), (y, 3.0), (z, 4.0)]),
            Some(Vec3::new(2.0, 3.0, 4.0))
        );
        // Three planes through the z axis share it: no corner.
        let s = 0.5_f64.sqrt();
        assert_eq!(
            three_planes_meet([(x, 0.0), (y, 0.0), (Vec3::new(s, s, 0.0), 0.0)]),
            None
        );
    }

    #[test]
    fn a_section_faces_back_when_its_normal_and_the_one_before_part_along_the_step() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let o = Vec3::new(0.0, 0.0, 0.0);
        // Parallel planes: the normals decide, whichever way the step runs.
        assert!(!faces_back(z, o, z, Vec3::new(3.0, 0.0, 10.0)));
        assert!(faces_back(z, o, -z, Vec3::new(3.0, 0.0, 10.0)));
        assert!(!faces_back(z, o, z, Vec3::new(3.0, 0.0, -10.0)));
        // A quarter turn about z (#17580): a section on y = 0 facing +y, then one on x = 20
        // beyond it, its middle ahead along both: facing +x it faces along, facing -x back.
        let (m0, m1) = (Vec3::new(-15.0, 0.0, 5.0), Vec3::new(0.0, 15.0, 5.0));
        assert!(faces_back(y, m0, -x, m1), "facing -x, against the step");
        assert!(!faces_back(y, m0, x, m1), "facing +x, along the step");
        // A normal square to the step faces neither way.
        assert!(!faces_back(z, o, -z, Vec3::new(5.0, 0.0, 0.0)));
        assert!(!faces_back(z, o, -z, Vec3::new(0.0, 0.0, f64::NAN)));
    }

    #[test]
    fn a_polyline_leaves_a_plane_where_it_crosses_it_or_a_run_along_it_ends() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let o = Vec3::new(0.0, 0.0, 0.0);
        let p = |x: f64, zz: f64| Vec3::new(x, 0.0, zz);
        // Down through the plane, along it, up off it, back down onto it.
        let line = [
            p(0.0, 2.0),
            p(1.0, -2.0),
            p(2.0, 0.0),
            p(3.0, 0.0),
            p(4.0, 1.0),
            p(5.0, 0.0),
        ];
        let left = plane_departures(&line, o, z, 1.0e-9);
        assert_eq!(left.len(), 2, "{left:?}");
        assert_eq!(left[0].0, 0);
        assert!((left[0].1 - p(0.5, 0.0)).length() < 1.0e-12, "{left:?}");
        assert_eq!(left[1].0, 3);
        assert!(
            (left[1].1 - p(3.0, 0.0)).length() < 1.0e-12,
            "the run along the plane leaves at its end"
        );
        assert!(plane_departures(&line[..1], o, z, 1.0e-9).is_empty());
    }

    #[test]
    fn a_plane_square_to_the_direction_at_its_height_is_found() {
        let (o, n) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.0, 1.0));
        let at = |z: f64, face_n: Vec3| {
            is_square_plane_at(Vec3::new(9.0, -4.0, 3.0 + z), face_n, o, n, 5.0, 1.0e-6)
        };
        assert!(at(5.0, n));
        assert!(
            at(5.0, -n),
            "a plane facing the other way is the same plane"
        );
        assert!(at(5.0 + 0.5e-6, n));
        assert!(!at(5.0 + 2.0e-6, n), "past the tolerance");
        assert!(!at(0.0, n), "at another height");
        assert!(
            !at(5.0, Vec3::new(1.0, 0.0, 0.0)),
            "not square to the direction"
        );
        assert!(!at(5.0, Vec3::new(1.0e-8, 0.0, 1.0)), "tilted past 1e-9");
    }

    #[test]
    fn a_value_that_is_not_finite_is_no_such_plane() {
        let (o, n) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        assert!(!is_square_plane_at(
            Vec3::new(0.0, 0.0, f64::NAN),
            n,
            o,
            n,
            0.0,
            1.0
        ));
        assert!(!is_square_plane_at(
            Vec3::new(0.0, 0.0, 0.0),
            n,
            o,
            n,
            f64::NAN,
            1.0
        ));
    }

    #[test]
    fn a_face_is_on_the_plane_only_when_every_corner_is() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let flat = [
            Vec3::new(0.0, 0.0, 10.0),
            Vec3::new(1000.0, 0.0, 10.0),
            Vec3::new(1000.0, 1000.0, 10.0),
            Vec3::new(0.0, 1000.0, 10.0),
        ];
        assert!(is_face_on_plane_at(z, &flat, z, 10.0, 1.0e-3));
        assert!(
            !is_face_on_plane_at(-z, &flat, z, 10.0, 1.0e-3),
            "facing the other way"
        );
        assert!(!is_face_on_plane_at(z, &[], z, 10.0, 1.0e-3), "no corners");
        assert!(is_point_at(
            Vec3::new(5.0, 5.0, 10.0 + 5.0e-4),
            z,
            10.0,
            1.0e-3
        ));
        // Tilted 4e-5 rad about x through (0, 0, 10) (sin, 1 - cos and tan to 1e-14): the
        // normals pass a 1e-9 dot test and the planes agree at (0, 0, 10), but the far side
        // of the 1000 face is 0.04 off.
        let (sin, cos, tan) = (4.0e-5, 1.0 - 8.0e-10, 4.0e-5);
        let tilted_n = Vec3::new(0.0, -sin, cos);
        assert!(z.dot(tilted_n) > 1.0 - SAME_WAY);
        let tilted: Vec<Vec3> = flat
            .iter()
            .map(|p| Vec3::new(p.x, p.y, 10.0 + p.y * tan))
            .collect();
        assert!(is_point_at(
            Vec3::new(0.0, 0.0, 10.0),
            tilted_n,
            10.0 * cos,
            1.0e-9
        ));
        assert!(!is_face_on_plane_at(tilted_n, &tilted, z, 10.0, 1.0e-3));
        assert!(!is_point_at(tilted[2], z, 10.0, 1.0e-3));
        assert!(!is_point_at(Vec3::new(0.0, 0.0, f64::NAN), z, 10.0, 1.0));
    }
}
