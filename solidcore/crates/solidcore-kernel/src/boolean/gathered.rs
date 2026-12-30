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

use super::operand_tolerances::{clearance_is_enough, FEATURE_MARGIN};
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::coincidence_reach_3d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::probe;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::widest_tolerance;
use crate::topology::Brep;

/// The bodies gathered so far.
#[derive(Debug)]
pub(super) struct Gathered {
    /// The tolerance they share.
    tolerance: f64,
    bodies: Vec<Held>,
    /// A box every point of theirs is in.
    within: Extent3d,
    /// The box of their vertices: any box they are in holds it.
    corners: Extent3d,
}

/// One body.
#[derive(Debug)]
pub(super) struct Held {
    /// A box clear of every place its features could be mistaken for.
    clear: Extent3d,
    within: Extent3d,
    corners: Extent3d,
    planes: Vec<Plane>,
}

/// The plane of a planar face.
#[derive(Debug, Clone, Copy)]
struct Plane {
    origin: Point3,
    /// How far `origin` is from the world's, which bounds the rounding of its coordinates.
    size: f64,
    /// Of length 1.
    normal: Point3,
    tolerance: f64,
}

impl Held {
    /// `body`, whose certified box is `held`. Two `clear` boxes apart hold no two places
    /// within the widest reach of the rules: the feature window of the shared tolerance, or a
    /// tolerance of either body. `None` for a body with a plane that has no direction, with
    /// planes and no vertex, or that can't be measured: the full comparison then decides, as it
    /// would without this.
    ///
    /// # Errors
    /// A cancellation.
    pub(super) fn of(k: &Kernel, body: &Brep, held: &Extent3d) -> Result<Option<Self>> {
        let Some(widest) = probe(widest_tolerance(body))? else {
            return Ok(None);
        };
        let mut clear = *held;
        clear.expand_absolute(body.tolerance() / FEATURE_MARGIN + widest);
        let mut corners = Extent3d::new();
        for (_, vertex) in body.vertices().iter() {
            corners.add_point(vertex.point);
        }
        let mut planes = Vec::new();
        for (_, face) in body.faces().iter() {
            let Some(SurfaceKind::Plane(plane)) = face.surface.as_ref().map(Surface::kind) else {
                continue;
            };
            let position = plane.position();
            let length = position.z_axis().length();
            if !(length.is_finite() && length > 0.0) {
                return Ok(None);
            }
            planes.push(Plane {
                origin: position.origin(),
                size: position.origin().length(),
                normal: position.z_axis() * (1.0 / length),
                tolerance: face.tolerance,
            });
        }
        if !planes.is_empty() && body.vertices().is_empty() {
            return Ok(None);
        }
        let loose = calculate_bounding_box(k, body, BoundingBoxOptions::default());
        let Some(loose) = probe(loose)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            clear,
            within: held.union(&loose),
            corners,
            planes,
        }))
    }
}

impl Gathered {
    pub(super) fn new(first: &Brep, held: Held) -> Self {
        Self {
            tolerance: first.tolerance(),
            within: held.within,
            corners: held.corners,
            bodies: vec![held],
        }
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
        }
        for plane in &next.planes {
            k.check_cancelled("boolean::gathered::stays_as_it_is")?;
            let reach =
                [&self.corners, &self.within].map(|b| b.max_distance_to_point(plane.origin));
            for body in &self.bodies {
                if body
                    .planes
                    .iter()
                    .any(|held| may_be_a_hair_apart(k, held, plane, reach, enough))
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Adds a body.
    pub(super) fn add(&mut self, next: Held) {
        self.within = self.within.union(&next.within);
        self.corners = self.corners.union(&next.corners);
        self.bodies.push(next);
    }
}

/// Whether the planes `a`, of a body in the group, and `b` may stay apart all over the group,
/// by less than `enough` and by more than makes them one place. `reach` is the least and the
/// most that the group's farthest point can be from `b`'s origin.
///
/// A point `x` of `a` is `gap + (x - q)·(m - n)` from `b`, with `gap` the distance of `q`,
/// `b`'s origin, from `a` and `n`, `m` the unit normals turned the same way. So planes that
/// lean by `|m - n|` are at least `gap - |m - n| |x - q|` apart, which is nothing for two that
/// cross inside the group. That is worked out from both ends, since a rule may box the group
/// more or less tightly, or count parallel planes only.
fn may_be_a_hair_apart(
    k: &Kernel,
    a: &Plane,
    b: &Plane,
    [near, far]: [f64; 2],
    enough: f64,
) -> bool {
    /// More than the roundings of either end, each a few times 2^-53 of a length in it.
    const ROUNDING: f64 = 1e-14;
    let gap = (b.origin - a.origin).dot(a.normal).abs();
    let lean = (b.normal - a.normal)
        .length()
        .min((b.normal + a.normal).length());
    let round = ROUNDING * (a.size + b.size + far);
    if gap - lean * far - round >= enough {
        return false;
    }
    let most = gap - lean * near + round;
    most > coincidence_reach_3d(k, a.tolerance, b.tolerance, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::apart::certified_union_box;
    use crate::boolean::operand_tolerances::matched_tolerances;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::brep::p5::transform;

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
        shown_and_true_turned(at, Point3::X, Point3::Y)
    }

    /// The same with the second pin turned to stand along `x` and `y`.
    fn shown_and_true_turned(at: Point3, x: Point3, y: Point3) -> [bool; 2] {
        let mut k = Kernel::default();
        let (mut a, a_box) = pin(&mut k, Point3::ZERO);
        let (mut b, _) = pin(&mut k, Point3::ZERO);
        transform(&mut k, &mut b, &Axis2Placement::new(at, x, y), None, false).unwrap();
        let b_box = certified_union_box(&mut k, &mut b).unwrap().unwrap();
        let group = Gathered::new(&a, Held::of(&k, &a, &a_box).unwrap().unwrap());
        let next = Held::of(&k, &b, &b_box).unwrap().unwrap();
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

    /// A body whose loose box can't be worked out (here a face has lost its surface) is left to
    /// the full comparison. It is no reason to stop the union.
    #[test]
    fn a_body_without_a_loose_box_is_left_to_the_rule() {
        let mut k = Kernel::default();
        let (mut b, held) = pin(&mut k, Point3::ZERO);
        assert!(Held::of(&k, &b, &held).unwrap().is_some());
        let face = b.face_list()[0];
        b.face_mut(face).unwrap().surface = None;
        assert!(calculate_bounding_box(&k, &b, BoundingBoxOptions::default()).is_err());
        assert!(Held::of(&k, &b, &held).unwrap().is_none());
    }

    /// A pin that leans by a rounding has its ends as near level as one that doesn't, and one
    /// whose sides cross the other pin's planes has none near them. Whether planes that lean
    /// count is for the rule itself to say, so ends a step off level are not shown.
    #[test]
    fn a_pin_that_leans_by_a_rounding_is_left_to_the_rule() {
        let leaning = |z: f64| {
            let at = Point3::new(2.0, 0.0, z);
            shown_and_true_turned(at, Point3::new(1.0, 0.0, 1e-12), Point3::Y)
        };
        assert_eq!(leaning(0.0), [true, true]);
        assert_eq!(leaning(0.3), [true, true]);
        assert!(!leaning(5.0 * ZONE)[0]);
        let (x, y) = (Point3::new(0.8, 0.6, 0.0), Point3::new(-0.6, 0.8, 0.0));
        let turned = |z: f64| shown_and_true_turned(Point3::new(3.0, 0.0, z), x, y);
        assert_eq!(turned(0.0), [true, true]);
        assert_eq!(turned(5.0 * ZONE), [false, false]);
    }
}
