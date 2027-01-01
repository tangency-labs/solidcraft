//! A flat contact between two parts as the points where it pushes.

use cad_values::{Plane, Region2, Vec2, Vec3};

use super::{Push, footing, hull};
use crate::Aabb3;
use crate::plane_geom::PlaneGeom as _;
use crate::profile::{Loop2Geom as _, Region2Geom as _};

/// The area two flat faces share, by the corners of its hull. A push spread over the area is
/// worth the same as pushes at those corners, so they stand for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// The unit direction it pushes the part it holds in.
    pub normal: [f64; 3],
    /// The corners.
    pub points: Vec<[f64; 3]>,
}

impl Patch {
    /// The contact over the `shared` regions of `plane` that are larger than `least_area`,
    /// pushing along `normal`. A round outline is followed by corners on it, whose chords stay
    /// within `sag` of it: the patch is never larger than the contact. `None` when no region is
    /// large enough.
    #[must_use]
    pub fn of_regions(
        plane: &Plane,
        shared: &[Region2],
        normal: [f64; 3],
        sag: f64,
        least_area: f64,
    ) -> Option<Self> {
        let mut corners: Vec<[f64; 2]> = Vec::new();
        for region in shared.iter().filter(|r| r.area() > least_area) {
            corners.extend(
                region
                    .outer
                    .polyline(sag)
                    .iter()
                    .map(|p| <[f64; 2]>::from(*p)),
            );
        }
        let points: Vec<[f64; 3]> = hull(&corners)
            .into_iter()
            .map(|p| plane.to_world(Vec2::from(p)).into())
            .collect();
        (!points.is_empty()).then_some(Self { normal, points })
    }

    /// `points` that push straight up.
    #[must_use]
    pub fn up(points: Vec<[f64; 3]>) -> Self {
        let normal = [0.0, 0.0, 1.0];
        Self { normal, points }
    }

    /// Whether `at` is on the patch: within twice `sag` of its outline seen square to it, and
    /// within `tolerance` of its plane.
    #[must_use]
    pub fn holds(&self, at: [f64; 3], tolerance: f64, sag: f64) -> bool {
        let first = self.points.first().copied().map(Vec3::from);
        let Some(plane) = first.and_then(|o| Plane::from_normal(o, Vec3::from(self.normal))) else {
            return false;
        };
        let seen = |p: [f64; 3]| -> [f64; 2] { plane.to_local(Vec3::from(p)).into() };
        let corners: Vec<[f64; 2]> = self.points.iter().map(|p| seen(*p)).collect();
        let on = footing(&corners, seen(at));
        let beside = on.nearest.is_some() && on.margin >= -2.0 * sag;
        plane.height(Vec3::from(at)).abs() <= tolerance && (on.inside || beside)
    }

    /// The box round it.
    #[must_use]
    pub fn bounds(&self) -> Aabb3 {
        let mut bounds = Aabb3::EMPTY;
        for p in &self.points {
            bounds.add(Vec3::from(*p));
        }
        bounds
    }

    /// Its pushes on part `on`, off part `by` ([`Push`]).
    pub fn pushes(&self, on: Option<usize>, by: Option<usize>) -> impl Iterator<Item = Push> + '_ {
        let normal = self.normal;
        self.points.iter().map(move |at| Push {
            at: *at,
            normal,
            on,
            by,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Loop2;

    #[test]
    fn a_square_contact_is_its_corners_and_a_round_one_stays_inside() {
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 7.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let region = |outer| Region2 {
            outer,
            holes: Vec::new(),
        };
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]].map(Vec2::from);
        let up = [0.0, 0.0, 1.0];
        let patch =
            Patch::of_regions(&plane, &[region(Loop2::polygon(&square))], up, 0.01, 1e-4).unwrap();
        assert_eq!(patch.points.len(), 4);
        let bounds = patch.bounds();
        assert!((bounds.max - bounds.min - Vec3::new(4.0, 4.0, 0.0)).z.abs() < 1e-12);
        assert!(patch.points.iter().all(|p| (p[2] - 7.0).abs() < 1e-12));
        // On its edge and inside it is on the patch; above it or past it not.
        let corner = patch.points[0];
        assert!(patch.holds(corner, 1e-6, 1e-6));
        assert!(!patch.holds([corner[0], corner[1], 7.1], 1e-6, 1e-6));
        assert!(!patch.holds([100.0, 0.0, 7.0], 1e-6, 1e-6));

        let round = [region(Loop2::circle(Vec2::new(0.0, 0.0), 5.0))];
        let patch = Patch::of_regions(&plane, &round, up, 0.01, 1e-4).unwrap();
        let far = |p: &[f64; 3]| (p[0] * p[0] + p[1] * p[1]).sqrt();
        assert!(patch.points.iter().all(|p| (far(p) - 5.0).abs() < 1e-9));
        let margin = footing(
            &patch
                .points
                .iter()
                .map(|p| [p[0], p[1]])
                .collect::<Vec<_>>(),
            [0.0; 2],
        )
        .margin;
        assert!((4.99..5.0).contains(&margin));
        // A sliver is no contact.
        assert_eq!(Patch::of_regions(&plane, &round, up, 0.01, 100.0), None);
    }

    #[test]
    fn its_pushes_hold_the_part_on_it() {
        let patch = Patch::up(vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]]);
        let part = [super::super::Load {
            centre: [0.0, 0.0, 3.0],
            mass: 2.0,
        }];
        let pushes: Vec<Push> = patch.pushes(Some(0), None).collect();
        let held =
            super::super::standing(&part, &pushes, &mut super::super::Effort::new(&|| false))
                .unwrap();
        assert_eq!(held[0].standing, super::super::Standing::Stands);
    }
}
