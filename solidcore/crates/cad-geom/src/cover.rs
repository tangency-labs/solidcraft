//! Whether the first thing a pick's ray meets hides a point behind it.

use std::cell::LazyCell;

use cad_values::{Plane, Vec3};

use crate::plane_geom::PlaneGeom as _;
use crate::vec_geom::Vec3Geom as _;

/// The part of a point's slack that is left behind a flat cover: room for the rounding of an edge
/// that lies on the plane, far under the thickness of any part.
const FLAT_SHARE: f64 = 0.01;

/// The first thing a pick's ray meets, a face or a section's cut.
///
/// A display mesh lies off its surface by up to its chord tolerance, so a point counts as on the
/// cover, not hidden by it, up to a slack behind it. That slack is a share of the size of the
/// point's body, and for a long body it is deeper than a thin panel in front of it is thick. A
/// flat cover needs no such room: its mesh lies on it exactly. What is behind its plane is
/// hidden, and its own edges and corners are on that plane however steeply the ray meets it.
pub struct Cover<'a> {
    origin: Vec3,
    direction: Vec3,
    depth: f64,
    plane: LazyCell<Option<Plane>, Box<dyn FnOnce() -> Option<Plane> + 'a>>,
}

impl<'a> Cover<'a> {
    /// The cover `depth` along the ray from `origin` in the unit `direction`. `plane` gives its
    /// plane, facing either way, or `None` when it is not flat; it is asked at most once, and
    /// only when a point lies within its slack behind the cover.
    pub fn new(
        origin: Vec3,
        direction: Vec3,
        depth: f64,
        plane: impl FnOnce() -> Option<Plane> + 'a,
    ) -> Self {
        Self {
            origin,
            direction,
            depth,
            plane: LazyCell::new(Box::new(plane)),
        }
    }

    /// Whether the cover hides `point`, which counts as on it up to `slack` behind it.
    pub fn hides(&self, point: Vec3, slack: f64) -> bool {
        let behind = (point - self.origin).dot(self.direction) - self.depth;
        if behind <= 0.0 {
            return false;
        }
        if behind > slack {
            return true;
        }
        (*self.plane).is_some_and(|plane| {
            let away = plane.normal().dot(self.direction).signum();
            plane.height(point) * away > slack * FLAT_SHARE
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const DOWN: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: -1.0,
    };

    fn above() -> Vec3 {
        Vec3::new(0.0, 0.0, 100.0)
    }

    /// A 28.5 mm panel in front of a body whose slack is 66 mm (#37946): its back is hidden by a
    /// flat face, whichever way the plane faces, and counts as on a face not known to be flat.
    #[test]
    fn a_flat_cover_hides_what_is_within_the_slack_behind_it() {
        let back = Vec3::new(0.0, 0.0, -28.5);
        for normal in [Vec3::Z, DOWN] {
            let flat = Cover::new(above(), DOWN, 100.0, || {
                Plane::from_normal(Vec3::ZERO, normal)
            });
            assert!(flat.hides(back, 66.0), "{normal:?}");
            assert!(flat.hides(Vec3::new(0.0, 0.0, -70.0), 66.0), "{normal:?}");
            assert!(!flat.hides(Vec3::new(3.0, 0.0, 0.0), 66.0), "{normal:?}");
            assert!(!flat.hides(Vec3::new(0.0, 0.0, 5.0), 66.0), "{normal:?}");
        }
        let curved = Cover::new(above(), DOWN, 100.0, || None);
        assert!(!curved.hides(back, 66.0));
        assert!(curved.hides(Vec3::new(0.0, 0.0, -70.0), 66.0));
    }

    /// A face seen steeply: its far edge lies 3 mm deeper than the point the ray meets, and is
    /// not hidden, while a point as deep but under the face is.
    #[test]
    fn a_point_on_the_plane_of_a_sloped_cover_is_not_hidden() {
        // Falls 1 for every 1 along x, so z = −x on it.
        let sloped = Cover::new(above(), DOWN, 100.0, || {
            Plane::from_normal(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0))
        });
        assert!(!sloped.hides(Vec3::new(3.0, 0.0, -3.0), 10.0));
        assert!(sloped.hides(Vec3::new(0.0, 0.0, -3.0), 10.0));
    }

    /// The plane can be slow to find, so it is asked once, and only for a point it decides.
    #[test]
    fn the_plane_is_asked_once_and_only_within_the_slack() {
        let asked = Cell::new(0);
        let cover = Cover::new(above(), DOWN, 100.0, || {
            asked.set(asked.get() + 1);
            Plane::from_normal(Vec3::ZERO, Vec3::Z)
        });
        assert!(!cover.hides(Vec3::new(0.0, 0.0, 1.0), 2.0));
        assert!(cover.hides(Vec3::new(0.0, 0.0, -9.0), 2.0));
        assert_eq!(asked.get(), 0);
        assert!(cover.hides(Vec3::new(0.0, 0.0, -1.0), 2.0));
        assert!(cover.hides(Vec3::new(1.0, 0.0, -1.0), 2.0));
        assert_eq!(asked.get(), 1);
    }
}
