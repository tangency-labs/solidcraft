//! A fillet's size taken up to picked geometry instead of typed (T355): measured once and written
//! as a number. A leg reaches an edge, a point or a face, flat or curved (W136), measured from the
//! face the weld rises against; the leg lies on the joint's other face. Plain numbers here; the
//! faces' planes, the edge's line and the points on curved picks come from the kernel.

use solidcraft_math::det::DetMath;

/// A plane: a point on it and two axes spanning it, `x × y` pointing out of the material.
pub type Plane = [[f64; 3]; 3];

/// An edge or a face that leans out of parallel by more than this (its sine) is not parallel: no
/// one distance reaches it.
pub const ALONG: f64 = 1e-6;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The plane's unit normal, out of the material; `None` for axes that span no plane.
fn normal(plane: &Plane) -> Option<[f64; 3]> {
    let n = cross(plane[1], plane[2]);
    let l = length(n);
    (l > 0.0 && l.is_finite()).then(|| n.map(|v| v / l))
}

/// How far `p` lies in front of `plane` (out of the material): `None` behind it, on it, or for a
/// number that is not finite.
pub fn point_off_plane(plane: &Plane, p: [f64; 3]) -> Option<f64> {
    let d = dot(sub(p, plane[0]), normal(plane)?);
    (d.is_finite() && d > 0.0).then_some(d)
}

/// How far the straight edge through `at`, running `along`, lies in front of `plane`: `None` when
/// the edge does not run along the plane (within [`ALONG`]) or is not in front of it.
pub fn edge_off_plane(plane: &Plane, at: [f64; 3], along: [f64; 3]) -> Option<f64> {
    let a = length(along);
    if !(a > 0.0 && a.is_finite()) || (dot(normal(plane)?, along) / a).abs() > ALONG {
        return None;
    }
    point_off_plane(plane, at)
}

/// How far the flat face on `other` lies in front of `plane`: `None` when it is not parallel to it
/// (within [`ALONG`]) or is not in front of it.
pub fn plane_off_plane(plane: &Plane, other: &Plane) -> Option<f64> {
    let (n, m) = (normal(plane)?, normal(other)?);
    if length(cross(n, m)) > ALONG {
        return None;
    }
    point_off_plane(plane, other[0])
}

/// The sine of the angle between the two faces' outward normals, and of its half; `None` where the
/// faces are parallel (no corner between them).
fn corner(rising: &Plane, lying: &Plane) -> Option<(f64, f64)> {
    let (n, m) = (normal(rising)?, normal(lying)?);
    let angle = length(cross(n, m)).det_atan2(dot(n, m));
    let sine = angle.det_sin();
    (sine > ALONG).then(|| (sine, (angle / 2.0).det_sin()))
}

/// The leg along the `lying` face whose toe lies `offset` in front of the `rising` face: the offset
/// itself at a right angle, longer where the faces meet at another angle.
pub fn leg_along(offset: f64, rising: &Plane, lying: &Plane) -> Option<f64> {
    let (sine, _) = corner(rising, lying)?;
    let leg = offset / sine;
    (leg.is_finite() && leg > 0.0).then_some(leg)
}

/// The throat of a fillet with two legs `leg` between the faces: `leg · sin(φ/2)`, φ the angle
/// between their outward normals (`leg / √2` at a right angle).
pub fn throat_of_legs(leg: f64, rising: &Plane, lying: &Plane) -> Option<f64> {
    let (_, half) = corner(rising, lying)?;
    let a = leg * half;
    (a.is_finite() && a > 0.0).then_some(a)
}

/// A unit direction within the plane `from` that crosses the plane `to`, square to the line they
/// meet along: a line through a point of `from` along it stays in `from` and meets `to`. `None` for
/// parallel planes.
pub fn across_to(from: &Plane, to: &Plane) -> Option<[f64; 3]> {
    let (n, m) = (normal(from)?, normal(to)?);
    let d = cross(n, cross(n, m));
    let l = length(d);
    (l > ALONG && l.is_finite()).then(|| d.map(|v| v / l))
}

/// Whether `p` lies on `plane` within `tol` and, with `along`, the line through it running that way
/// stays in the plane (within [`ALONG`]): a pick on any part where one of the joint's faces lies.
pub fn on_plane(plane: &Plane, p: [f64; 3], along: Option<[f64; 3]>, tol: f64) -> bool {
    let Some(n) = normal(plane) else { return false };
    let d = dot(sub(p, plane[0]), n);
    let flat = along.is_none_or(|a| {
        let l = length(a);
        l > 0.0 && l.is_finite() && (dot(n, a) / l).abs() <= ALONG
    });
    d.is_finite() && d.abs() <= tol && flat
}

/// Where the line through `from` running `along` meets `plane`; `None` for a line along it.
pub fn line_meets_plane(from: [f64; 3], along: [f64; 3], plane: &Plane) -> Option<[f64; 3]> {
    let n = normal(plane)?;
    let k = dot(n, along);
    if !k.is_finite() || k.abs() <= ALONG * length(along) {
        return None;
    }
    // the meeting point itself is scx's (`scx_algo` datum `line_meets_plane`, through the kernel)
    let v = |a: [f64; 3]| solidcraft_values::Vec3::new(a[0], a[1], a[2]);
    let on = solidcraft_values::Plane { origin: v(plane[0]), x: v(plane[1]), y: v(plane[2]) };
    let q = solidcraft_kernel::datum::line_meets_plane((v(from), v(along)), &on).ok()?;
    let q = [q.x, q.y, q.z];
    q.iter().all(|v| v.is_finite()).then_some(q)
}

/// The point of `plane` straight under `p`.
pub fn foot(plane: &Plane, p: [f64; 3]) -> Option<[f64; 3]> {
    line_meets_plane(p, normal(plane)?, plane)
}

/// Which of the joint's two faces `planes` the leg up to the point `p` lies on (W136): the one whose
/// plane holds `p` within `tol`; else `leg`, the one asked for; else the one `p` stands nearer in
/// front of, or beside where it is in front of the other alone. `None` where neither is told: on
/// both, as near to both, or behind both.
pub fn leg_face(planes: &[Plane; 2], p: [f64; 3], leg: Option<usize>, tol: f64) -> Option<usize> {
    match planes.map(|plane| on_plane(&plane, p, None, tol)) {
        [true, true] => return None,
        [true, false] => return Some(0),
        [false, true] => return Some(1),
        [false, false] => {}
    }
    leg.or(match planes.map(|plane| point_off_plane(&plane, p)) {
        [Some(a), Some(b)] if (a - b).abs() > tol => Some(usize::from(b < a)),
        [Some(_), None] => Some(1),
        [None, Some(_)] => Some(0),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_math::det::DetMath;

    /// A web's right face, x = 4 facing +x, and a plate's top, z = 8 facing +z.
    const WEB: Plane = [[4.0, 0.0, 20.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    const TOP: Plane = [[0.0, 0.0, 8.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-12)
    }

    #[test]
    fn an_edge_a_point_or_a_face_in_front_of_the_face_lies_its_distance_off_it() {
        assert!(near(edge_off_plane(&WEB, [12.0, -7.0, 8.0], [0.0, 1.0, 0.0]), 8.0));
        assert!(near(point_off_plane(&WEB, [12.0, 20.0, 8.0]), 8.0));
        let end = [[12.0, 0.0, 4.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]];
        assert!(near(plane_off_plane(&WEB, &end), 8.0));
        // axes not of unit length
        let web = [WEB[0], [0.0, 3.0, 0.0], [0.0, 0.0, 2.0]];
        assert!(near(edge_off_plane(&web, [14.0, 1.0, 8.0], [0.0, 2.0, 0.0]), 10.0));
    }

    #[test]
    fn what_leans_lies_on_or_behind_the_face_gives_none() {
        assert_eq!(edge_off_plane(&WEB, [12.0, 0.0, 8.0], [0.01, 1.0, 0.0]), None);
        assert_eq!(edge_off_plane(&WEB, [4.0, 0.0, 8.0], [0.0, 1.0, 0.0]), None);
        assert_eq!(edge_off_plane(&WEB, [-12.0, 0.0, 8.0], [0.0, 1.0, 0.0]), None);
        assert_eq!(point_off_plane(&WEB, [f64::NAN, 0.0, 8.0]), None);
        assert_eq!(plane_off_plane(&WEB, &TOP), None);
        let flat = [WEB[0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(point_off_plane(&flat, [12.0, 0.0, 8.0]), None);
    }

    #[test]
    fn a_leg_and_its_throat_follow_the_angle_between_the_faces() {
        // a right angle: the leg is the offset, the throat the leg over √2
        assert!(near(leg_along(8.0, &WEB, &TOP), 8.0));
        assert!(near(throat_of_legs(8.0, &WEB, &TOP), 8.0 / 2f64.sqrt()));
        // a web leaning at 60° to the plate: its face's normal 120° from the plate's
        let (c, s) = (60f64.to_radians().det_cos(), 60f64.to_radians().det_sin());
        let leaning = [[0.0, 0.0, 8.0], [0.0, 1.0, 0.0], [c, 0.0, s]];
        assert!(near(leg_along(8.0, &leaning, &TOP), 8.0 / s));
        assert!(near(throat_of_legs(8.0, &leaning, &TOP), 8.0 * 60f64.to_radians().det_sin()));
        // parallel faces meet nowhere
        assert_eq!(leg_along(8.0, &TOP, &TOP), None);
    }

    #[test]
    fn a_direction_within_one_face_crosses_the_other() {
        // down the web's face to the plate, and along the plate's top to the web
        assert_eq!(across_to(&WEB, &TOP), Some([0.0, 0.0, -1.0]));
        assert_eq!(across_to(&TOP, &WEB), Some([-1.0, 0.0, 0.0]));
        assert_eq!(across_to(&TOP, &TOP), None);
    }

    #[test]
    fn a_pick_on_a_joint_face_s_plane_counts_wherever_it_lies() {
        // a step's foot edge on the plate's top, far past the web's own faces; a point above it
        assert!(on_plane(&TOP, [300.0, -50.0, 8.0], Some([1.0, 0.0, 0.0]), 1e-9));
        assert!(!on_plane(&TOP, [300.0, -50.0, 8.0], Some([0.0, 0.1, 1.0]), 1e-9));
        assert!(!on_plane(&TOP, [300.0, -50.0, 9.0], None, 1e-9));
        // straight down the step's face onto the plate
        assert_eq!(line_meets_plane([10.0, 3.0, 13.0], [0.0, 0.0, -1.0], &TOP), Some([10.0, 3.0, 8.0]));
        assert_eq!(line_meets_plane([10.0, 3.0, 13.0], [1.0, 0.0, 0.0], &TOP), None);
    }

    #[test]
    fn a_point_off_both_faces_takes_the_leg_on_the_nearer_one() {
        let planes = [WEB, TOP];
        // 12 off the web and 10 off the plate: along the plate; asked for the web's leg, up the web
        assert_eq!(leg_face(&planes, [16.0, 0.0, 18.0], None, 1e-6), Some(1));
        assert_eq!(leg_face(&planes, [16.0, 0.0, 18.0], Some(0), 1e-6), Some(0));
        // on the plate's plane, whichever leg is asked for; under the plate, in front of the web alone
        assert_eq!(leg_face(&planes, [16.0, 0.0, 8.0], Some(0), 1e-6), Some(1));
        assert_eq!(leg_face(&planes, [16.0, 0.0, 0.0], None, 1e-6), Some(1));
        // as near to both, on both, behind both
        for p in [[24.0, 0.0, 28.0], [4.0, 0.0, 8.0], [0.0, 0.0, 0.0]] {
            assert_eq!(leg_face(&planes, p, None, 1e-6), None, "{p:?}");
        }
        assert_eq!(foot(&TOP, [16.0, 3.0, 18.0]), Some([16.0, 3.0, 8.0]));
    }
}
