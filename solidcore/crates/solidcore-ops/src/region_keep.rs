//! Which regions of a cut body a pick keeps: the region nearest a point ([`NearestRegion`]), and the
//! side of a solid a region lies on ([`RegionSide`]). Both take finished answers, the distances and
//! the point classes, and only compare them. So a trim says the same whichever kernel measured.

use solidcore::geom::tol::are_same_to_tol;

use crate::PointClass;

/// The two regions nearest one point, of those seen so far. A region is as near as the nearest of
/// its faces, seen in any order.
///
/// Two are enough: the second distance never grows, so a region dropped from the pair can only come
/// back by a nearer face, which is seen then.
#[derive(Clone, Copy, Debug, Default)]
pub struct NearestRegion {
    nearest: Option<(usize, f64)>,
    next: Option<(usize, f64)>,
}

/// Which region a point picks ([`NearestRegion::picked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// The region nearest the point.
    Region(usize),
    /// Two regions are as near: the point is on the cut between them.
    OnACut,
    /// No region was seen.
    Nothing,
}

impl NearestRegion {
    /// A face of `region`, `distance` from the point. The distance is finite: whoever measured it
    /// refuses one that is not.
    pub fn see(&mut self, region: usize, distance: f64) {
        let seen = Some((region, distance));
        match self.nearest {
            Some((r, least)) if r == region => self.nearest = Some((r, least.min(distance))),
            Some((_, least)) if least <= distance => {
                if self.next.is_none_or(|(_, next)| distance < next) {
                    self.next = seen;
                }
            }
            _ => {
                self.next = self.nearest;
                self.nearest = seen;
            }
        }
    }

    /// The region the point picks, or that the next one is as near within `tolerance`.
    #[must_use]
    pub fn picked(&self, tolerance: f64) -> Picked {
        match (self.nearest, self.next) {
            (None, _) => Picked::Nothing,
            (Some((_, least)), Some((_, next))) if are_same_to_tol(next, least, tolerance) => {
                Picked::OnACut
            }
            (Some((region, _)), _) => Picked::Region(region),
        }
    }
}

/// The side of a solid a region lies on, told by a point inside each of its faces. A point on the
/// solid's boundary tells nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct RegionSide(Option<PointClass>);

/// Two faces of one region lie on different sides of the solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnBothSides;

impl RegionSide {
    /// A face of the region, with a point inside it of this `class` against the solid.
    ///
    /// # Errors
    /// [`OnBothSides`] where a face seen before is on the other side.
    pub fn see(&mut self, class: PointClass) -> Result<(), OnBothSides> {
        match (class, self.0) {
            (PointClass::OnBoundary, _) => {}
            (class, None) => self.0 = Some(class),
            (class, Some(was)) if class == was => {}
            _ => return Err(OnBothSides),
        }
        Ok(())
    }

    /// [`PointClass::Inside`] or [`PointClass::Outside`]; `None` where every point was on the
    /// solid's boundary.
    #[must_use]
    pub fn told(self) -> Option<PointClass> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(seen: &[(usize, f64)], tolerance: f64) -> Picked {
        let mut near = NearestRegion::default();
        for &(region, distance) in seen {
            near.see(region, distance);
        }
        near.picked(tolerance)
    }

    /// Every order of `items`.
    fn orders<T: Copy>(items: &[T]) -> Vec<Vec<T>> {
        if items.is_empty() {
            return vec![Vec::new()];
        }
        let mut out = Vec::new();
        for i in 0..items.len() {
            let mut rest = items.to_vec();
            let first = rest.remove(i);
            for mut order in orders(&rest) {
                order.insert(0, first);
                out.push(order);
            }
        }
        out
    }

    #[test]
    fn a_point_picks_the_region_of_the_nearest_face_in_any_order() {
        // Region 2 is dropped from the pair by 0 and 1 in some orders, and its nearer face still wins.
        let faces = [(2, 9.0), (0, 3.0), (1, 2.0), (2, 1.0), (0, 8.0)];
        for order in orders(&faces) {
            assert_eq!(picked(&order, 0.5), Picked::Region(2), "{order:?}");
            // 1 and 2 are 1 apart: as near within 1, the bound itself included.
            assert_eq!(picked(&order, 1.0), Picked::OnACut, "{order:?}");
        }
    }

    #[test]
    fn two_faces_of_one_region_as_near_are_no_cut() {
        for order in orders(&[(4, 1.0), (4, 1.0), (7, 2.0)]) {
            assert_eq!(picked(&order, 0.1), Picked::Region(4), "{order:?}");
        }
        assert_eq!(picked(&[(4, 0.0), (7, 0.0)], 0.0), Picked::OnACut);
        assert_eq!(picked(&[(4, 5.0)], 100.0), Picked::Region(4));
        assert_eq!(picked(&[], 1.0), Picked::Nothing);
    }

    #[test]
    fn a_regions_faces_tell_its_side_and_points_on_the_boundary_do_not() {
        use PointClass::{Inside, OnBoundary, Outside};
        let told = |classes: &[PointClass]| {
            let mut side = RegionSide::default();
            classes
                .iter()
                .try_for_each(|c| side.see(*c))
                .map(|()| side.told())
        };
        for order in orders(&[OnBoundary, Inside, Inside]) {
            assert_eq!(told(&order), Ok(Some(Inside)), "{order:?}");
        }
        assert_eq!(told(&[Outside, OnBoundary]), Ok(Some(Outside)));
        assert_eq!(told(&[OnBoundary, OnBoundary]), Ok(None));
        for order in orders(&[OnBoundary, Inside, Outside]) {
            assert_eq!(told(&order), Err(OnBothSides), "{order:?}");
        }
    }
}
