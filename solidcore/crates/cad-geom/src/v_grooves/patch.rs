//! Analytic patch boundaries for a V-grooved band between intact cylinder rims.

use cad_values::{Plane, Vec3};
use std::f64::consts::PI;

use super::{Profile, polar};
use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;

/// Exact geometry of the cut below one window of an interior V-groove.
#[derive(Clone, Copy, Debug)]
pub struct GrooveWindow {
    /// Lower and upper transverse sections, each in left mouth, root, right mouth order.
    pub vertices: [[Vec3; 3]; 2],
    /// Increasing angles at the ends of either circular mouth arc, in the source frame.
    pub mouth_interval: [f64; 2],
    /// Centres of the lower and upper mouth circles. Their axes and radius are the source
    /// cylinder's, even if a new seam is placed on its periodic skin.
    pub mouth_centres: [Vec3; 2],
    /// Outward planes of the first flank, second flank, lower stop and upper stop.
    pub planes: [Plane; 4],
}

/// The turn about the cylinder axis that puts its rim vertex halfway between grooves.
/// The vertex must lie on a certified original rim. Groove zero stays at the source
/// frame's zero angle, independent of the skin's new representation seam.
pub fn interior_seam_turn(profile: Profile, frame: &Plane, stock_rim_vertex: Vec3) -> f64 {
    let p = frame.to_local(stock_rim_vertex);
    -profile.step / 2.0 - p.y.det_atan2(p.x)
}

/// Plan the groove windows in angular order without tessellating or assembling a skin.
///
/// With the section arrays flattened, the outward boundary cycles are
/// `[0, 1, 4, 3]`, `[1, 2, 5, 4]`, `[0, 2, 1]` and `[3, 4, 5]`.
/// The lower cycle follows the increasing mouth arc and the upper cycle reverses it.
pub fn interior_windows(
    profile: Profile,
    frame: &Plane,
    height: f64,
    [lo, hi]: [f64; 2],
) -> Option<impl Iterator<Item = GrooveWindow>> {
    if !(0.0 < lo && lo < hi && hi < height && height.is_finite()) {
        return None;
    }
    let lower = frame.offset(lo);
    let upper = frame.offset(hi);
    let sections = [lower, upper];
    let axial = frame.normal();
    Some(profile.grooves().map(move |g| {
        let transverse = [
            polar(profile.radius, g.left),
            g.root,
            polar(profile.radius, g.right),
        ];
        let vertices = sections.map(|section| transverse.map(|point| section.to_world(point)));
        let [[left, root, _], _] = vertices;
        let centre = (g.left + g.right) / 2.0;
        // The flank at the left mouth points inward and the one at the root
        // points outward. Their normals point from material into the groove.
        let direction = |angle| frame.dir_to_world(polar(1.0, angle));
        GrooveWindow {
            vertices,
            mouth_interval: [g.left, g.right],
            mouth_centres: sections.map(|section| section.origin),
            planes: [
                Plane {
                    origin: left,
                    x: direction(centre + PI - profile.half_angle),
                    y: axial,
                },
                Plane {
                    origin: root,
                    x: direction(centre + profile.half_angle),
                    y: axial,
                },
                lower,
                upper.flipped(false),
            ],
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cylinder::radial_distance;
    use crate::vec_geom::Vec3Geom;
    use std::f64::consts::TAU;

    #[test]
    fn periodic_windows_follow_exact_circle_support_and_outward_face_cycles() {
        let profile = Profile::new(10.0, TAU * 2.0, 0.3, 73.0, 1e-5, 500).unwrap();
        let frame = Plane::new(
            Vec3::new(23.0, -11.0, 71.0),
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.48, 0.36, 0.8),
        )
        .unwrap();
        let original_seam = frame.to_world(polar(10.0, -0.74));
        let seam = (-0.74 + interior_seam_turn(profile, &frame, original_seam)).rem_euclid(TAU);
        let windows: Vec<_> = interior_windows(profile, &frame, 20.0, [3.0, 17.0])
            .unwrap()
            .collect();
        assert_eq!(windows.len(), 5);
        assert!(interior_windows(profile, &frame, 20.0, [0.0, 17.0]).is_none());
        for window in windows {
            let [[a, b, c], [d, e, f]] = window.vertices;
            let [left, right] = window.mouth_interval;
            assert!((right - left - 2.0 * profile.mouth()).abs() < 1e-12);
            assert!((seam - left).rem_euclid(TAU) > right - left);
            for ([mouth_l, root, mouth_r], centre) in
                window.vertices.into_iter().zip(window.mouth_centres)
            {
                let circle = Plane {
                    origin: centre,
                    ..frame
                };
                assert!(mouth_l.dist(circle.to_world(polar(10.0, left))) < 1e-10);
                assert!(mouth_r.dist(circle.to_world(polar(10.0, right))) < 1e-10);
                assert!((radial_distance(&frame, root) - 9.7).abs() < 1e-10);
            }
            for (plane, cycle) in window.planes.into_iter().zip([
                vec![a, b, e, d],
                vec![b, c, f, e],
                vec![a, c, b],
                vec![d, e, f],
            ]) {
                let normal = (cycle[1] - cycle[0]).cross(cycle[2] - cycle[0]);
                assert!(normal.dot(plane.normal()) > 0.0);
                assert!(cycle.iter().all(|p| plane.height(*p).abs() < 1e-10));
            }
        }
    }
}
