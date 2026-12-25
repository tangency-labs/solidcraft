//! What a group of separate bodies being gathered into one needs known of the bodies already
//! in it, to tell that the next one changes no tolerance (not upstream).
//!
//! [`matched_tolerances`](super::operand_tolerances::matched_tolerances) compares every edge,
//! vertex and face of both operands. A group of `n` bodies gathered one at a time had all it
//! already held read again for each body, `n` squared in all. Its rules look for places of the
//! two operands a hair apart: two corners, a corner and an edge, two rims about one centre. A
//! body whose box is well clear of the box of every body in the group has none. Only the
//! rule for parallel planes reaches further, since it compares the planes and not the faces:
//! those are kept in a list.

use super::operand_tolerances::{
    clearance_is_enough, parallel_separation, plane_supports, PlaneSupport, FEATURE_MARGIN,
};
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::topology::brep::p2::widest_tolerance;
use crate::topology::Brep;

/// The bodies gathered so far.
#[derive(Debug)]
pub(super) struct Gathered {
    /// The tolerance they share.
    tolerance: f64,
    bodies: Vec<Held>,
}

/// One body: a box that is clear of every place its features could be mistaken for, and its
/// planes.
#[derive(Debug)]
pub(super) struct Held {
    clear: Extent3d,
    planes: Vec<PlaneSupport>,
}

impl Held {
    /// `body`, whose certified box is `held`. Two such boxes apart hold no two places within
    /// the widest reach of the rules: the feature window of the shared tolerance, or a
    /// tolerance of either body.
    pub(super) fn of(body: &Brep, held: &Extent3d) -> Result<Self> {
        let mut clear = *held;
        clear.expand_absolute(body.tolerance() / FEATURE_MARGIN + widest_tolerance(body)?);
        Ok(Self {
            clear,
            planes: plane_supports(body)?,
        })
    }
}

impl Gathered {
    pub(super) fn new(first: &Brep, held: &Extent3d) -> Result<Self> {
        Ok(Self {
            tolerance: first.tolerance(),
            bodies: vec![Held::of(first, held)?],
        })
    }

    /// Whether [`matched_tolerances`](super::operand_tolerances::matched_tolerances) of the
    /// group `target` and `source` leaves both as they are. `false` where that isn't shown.
    ///
    /// # Errors
    /// A cancellation.
    pub(super) fn stays_as_it_is(
        &self,
        k: &Kernel,
        target: &Brep,
        source: &Brep,
        next: &Held,
    ) -> Result<bool> {
        let shared = |b: &Brep| b.tolerance().to_bits() == self.tolerance.to_bits();
        // planes at least this far apart need no finer tolerance
        let enough = 16.0 * self.tolerance;
        if !(shared(target) && shared(source) && clearance_is_enough(enough, self.tolerance)) {
            return Ok(false);
        }
        for body in &self.bodies {
            k.check_cancelled("boolean::gathered::stays_as_it_is")?;
            if !body.clear.are_disjoint(&next.clear, 0.0) {
                return Ok(false);
            }
            for a in &body.planes {
                for b in &next.planes {
                    if parallel_separation(k, a, b, enough).is_some() {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// Adds a body.
    pub(super) fn add(&mut self, next: Held) {
        self.bodies.push(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::apart::certified_union_box;
    use crate::boolean::operand_tolerances::matched_tolerances;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// The tolerance of the pins.
    const ZONE: f64 = 1e-5;

    /// A square pin of side 1 and height 1 standing at `at`, and its box.
    fn pin(k: &mut Kernel, at: Point3) -> (Brep, Extent3d) {
        let mut b = create_box(k, at, 1.0, 1.0, 1.0).unwrap();
        b.set_tolerance(ZONE);
        let held = certified_union_box(k, &mut b).unwrap().unwrap();
        (b, held)
    }

    /// Whether the rules are shown to leave a pin at the origin and one at `at` alone, and
    /// whether they do.
    fn shown_and_true(at: Point3) -> [bool; 2] {
        let mut k = Kernel::default();
        let (mut a, a_box) = pin(&mut k, Point3::ZERO);
        let (mut b, b_box) = pin(&mut k, at);
        let group = Gathered::new(&a, &a_box).unwrap();
        let next = Held::of(&b, &b_box).unwrap();
        let shown = group.stays_as_it_is(&k, &a, &b, &next).unwrap();
        let before = [a.tolerance(), b.tolerance()].map(f64::to_bits);
        matched_tolerances(&mut k, &mut a, &mut b).unwrap();
        let after = [a.tolerance(), b.tolerance()].map(f64::to_bits);
        [shown, before == after]
    }

    /// tangency-labs/solidcraft#35333: pins 1 apart are shown to need no finer tolerance,
    /// with their ends level or far off level. Ends 5 tolerances off level are two places the
    /// tolerance mixes up (a clearance `c` asks for `c / 8`), however far apart the pins stand.
    #[test]
    fn separate_pins_are_shown_to_keep_their_tolerances() {
        let step = 5.0 * ZONE;
        assert_eq!(shown_and_true(Point3::new(2.0, 0.0, 0.0)), [true, true]);
        assert_eq!(shown_and_true(Point3::new(2.0, 0.0, 0.3)), [true, true]);
        assert_eq!(shown_and_true(Point3::new(2.0, 0.0, step)), [false, false]);
        assert_eq!(
            shown_and_true(Point3::new(900.0, 0.0, step)),
            [false, false]
        );
        // so are sides 3 tolerances apart
        let beside = Point3::new(1.0 + 3.0 * ZONE, 0.0, 0.0);
        assert!(!shown_and_true(beside)[0]);
    }
}
