//! Where one part's foot ends against another part's face: the points a caller reads to tell a
//! T joint from a corner joint. At a T the foot ends inside the other face, so just past the
//! foot's far side, under that face, lies the other part's material; at a corner the other part
//! ends there too. The caller reads the faces' outward normals, the material at the points and
//! the ray across the foot on the bodies themselves; this module only places the points:
//! [`foot_probe`] a point in the foot and the way across it, [`past_far_side`] the point just
//! past the foot's far side.
//!
//! Not upstream (solidcore's). No recursion.

use crate::geom::vector3d::{Point3, Vec3};

/// How far the probe points stand off the joint's faces: `least` (mm), or ten times the larger
/// of the two bodies' `tolerances` where that is more.
pub fn probe_distance(tolerances: [f64; 2], least: f64) -> f64 {
    let [a, b] = tolerances;
    (10.0 * a.max(b)).max(least)
}

/// A probe into a foot at a joint ([`foot_probe`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootProbe {
    /// A point in the foot, the probe distance off both faces.
    pub inside: Point3,
    /// The unit direction along the other face across the foot, away from the joint's inside
    /// corner.
    pub away: Vec3,
}

/// The probe into the foot whose face has the outward normal `nf` at `p`, a point of the joint,
/// against the other face of outward normal `no` there: a point `probe` off both faces, between
/// them, and the way across the foot. `None` where the faces meet flat (no joint to probe).
pub fn foot_probe(nf: Vec3, no: Vec3, p: Point3, probe: f64) -> Option<FootProbe> {
    let along = nf.cross(no);
    let length = along.length();
    // into the foot: between the other face's outward normal and the foot face's inward one;
    // its length 2 cos(θ / 2) for the angle θ between the faces
    let into = no - nf;
    let spread = into.dot(into);
    if !(length.is_finite() && spread.is_finite()) || length < 1e-9 || spread < 1e-12 {
        return None;
    }
    // along the other face across the joint, away from the inside corner (where `nf` points)
    let away = along.cross(no);
    let sense = if away.dot(nf) > 0.0 { -1.0 } else { 1.0 };
    Some(FootProbe {
        inside: p + into * (2.0 * probe / spread),
        away: away * (sense / length),
    })
}

/// The point just past the far side of the foot `foot` probes, `probe` under the other face (of
/// outward normal `no`): `exit` is where the probe's ray leaves the foot, on its far face of
/// outward normal `n` there. A far face that leans over the other face meets it further on than
/// where the ray left the foot. `None` where the far face runs along the ray.
pub fn past_far_side(
    foot: FootProbe,
    exit: Point3,
    n: Vec3,
    no: Vec3,
    probe: f64,
) -> Option<Point3> {
    let run = n.dot(foot.away);
    if !run.is_finite() || run.abs() < 1e-9 {
        return None;
    }
    // down the far face to the other face, then `probe` past it and under the other face
    let far_foot = exit - no * probe + foot.away * (probe * n.dot(no) / run);
    Some(far_foot + foot.away * probe - no * probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-12
    }

    /// A web on a base plate (a T): the probe stands in the web's foot and crosses it; past its
    /// far side, under the plate's top, is the plate.
    #[test]
    fn a_web_on_a_plate_is_probed_across_its_foot() {
        let (nf, no) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let foot = foot_probe(nf, no, Point3::new(45.0, 50.0, 10.0), 0.01).unwrap();
        assert!(
            near(foot.inside, Point3::new(45.01, 50.0, 10.01)),
            "{foot:?}"
        );
        assert!(near(foot.away, Vec3::new(1.0, 0.0, 0.0)), "{foot:?}");
        let past = past_far_side(
            foot,
            Point3::new(55.0, 50.0, 10.01),
            Vec3::new(1.0, 0.0, 0.0),
            no,
            0.01,
        );
        assert!(
            near(past.unwrap(), Point3::new(55.01, 50.0, 9.99)),
            "{past:?}"
        );
    }

    #[test]
    fn flat_faces_and_a_far_face_along_the_ray_are_not_probed() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(foot_probe(up, up, Point3::ZERO, 0.01), None);
        let foot = FootProbe {
            inside: Point3::ZERO,
            away: Vec3::new(1.0, 0.0, 0.0),
        };
        assert_eq!(
            past_far_side(foot, Point3::ZERO, Vec3::new(0.0, 1.0, 0.0), up, 0.01),
            None
        );
    }

    #[test]
    fn the_probe_distance_is_ten_tolerances_at_least() {
        assert_eq!(probe_distance([1e-6, 1e-5], 0.01), 0.01);
        assert!((probe_distance([0.01, 0.002], 0.01) - 0.1).abs() < 1e-15);
    }
}
