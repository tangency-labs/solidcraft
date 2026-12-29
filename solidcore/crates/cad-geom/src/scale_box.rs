//! The box around shapes that are scaled about a fixed point, and the grips on it that pull the
//! factors: one at the corner farthest from the point for the same factor every way, or one on
//! each of the three faces away from it for a factor per axis. The box's own axes are the
//! directions the factors run along; the caller places them in its space.

use cad_values::Vec3;

use crate::{Aabb3, vec_geom::Vec3Geom};

/// A distance under this share of the box's size counts as none: a base point worked out from a
/// face's boundary lies on that face to rounding.
const NONE: f64 = 1e-9;
/// A factor stays below this, as a Scale takes it. A pull stops one step short.
const LIMIT: f64 = 1e6;
/// What a free pull is rounded to.
const FREE_STEP: f64 = 1e-3;

/// Which factor a grip pulls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    /// The same factor on every axis, by the corner farthest from the base point.
    Corner,
    /// The factor along one axis (0 = x, 1 = y, 2 = z), by the face away from the base point.
    Face(usize),
}

/// The box around the shapes before they are scaled, and the point they are scaled about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleBox {
    bounds: Aabb3,
    base: Vec3,
}

/// A grip and the line it is pulled along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grip {
    /// Where the line starts: where the grip would be at factor 0.
    pub from: Vec3,
    /// The unit direction a growing factor moves the grip.
    pub along: Vec3,
    /// How far from `from` the grip is at factor 1.
    pub reach: f64,
    /// Where the grip is at the factors asked for.
    pub at: Vec3,
}

impl ScaleBox {
    /// `None` for an empty box and for numbers that are not finite.
    #[must_use]
    pub fn new(bounds: Aabb3, base: Vec3) -> Option<ScaleBox> {
        let finite = bounds.min.is_finite() && bounds.max.is_finite() && base.is_finite();
        (finite && !bounds.is_empty()).then_some(ScaleBox { bounds, base })
    }

    /// The box's sides along each axis from the base point, the lower and the upper one.
    fn sides(&self) -> [[f64; 2]; 3] {
        let (lo, hi) = (self.bounds.min - self.base, self.bounds.max - self.base);
        [[lo.x, hi.x], [lo.y, hi.y], [lo.z, hi.z]]
    }

    /// The side farther from the base point along each axis; the upper one where both are as far.
    fn far(&self) -> Vec3 {
        let level = self.bounds.size().len() * NONE;
        let [x, y, z] = self.sides().map(
            |[lo, hi]| {
                if hi.abs() + level >= lo.abs() { hi } else { lo }
            },
        );
        Vec3::new(x, y, z)
    }

    /// The point `from_base` away from the base point, scaled by `factors`.
    fn scaled(&self, from_base: Vec3, factors: [f64; 3]) -> Vec3 {
        let [x, y, z] = factors;
        self.base + Vec3::new(from_base.x * x, from_base.y * y, from_base.z * z)
    }

    /// The scaled box's edges: the four along x, those along y and those along z, each from its
    /// lower end to its upper one.
    #[must_use]
    pub fn edges(&self, factors: [f64; 3]) -> [[[Vec3; 2]; 4]; 3] {
        let [xs, ys, zs] = self.sides();
        let corner = |x: f64, y: f64, z: f64| self.scaled(Vec3::new(x, y, z), factors);
        let pairs = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [(a, c), (a, d), (b, c), (b, d)];
        [
            pairs(ys, zs).map(|(y, z)| xs.map(|x| corner(x, y, z))),
            pairs(xs, zs).map(|(x, z)| ys.map(|y| corner(x, y, z))),
            pairs(xs, ys).map(|(x, y)| zs.map(|z| corner(x, y, z))),
        ]
    }

    /// The grip that pulls `pull` with the box scaled by `factors`. `None` where the box has no
    /// extent that way from the base point: nothing there grows with the factor.
    #[must_use]
    pub fn grip(&self, pull: Pull, factors: [f64; 3]) -> Option<Grip> {
        let far = self.far();
        let middle = self.bounds.center() - self.base;
        let [x, y, z] = factors;
        // Where the line starts, from the base point, the way from there to the grip at factor 1,
        // and the factor.
        let (from, way, factor) = match pull {
            Pull::Corner => (Vec3::ZERO, far, x),
            Pull::Face(0) => (
                Vec3::new(0.0, middle.y, middle.z),
                Vec3::new(far.x, 0.0, 0.0),
                x,
            ),
            Pull::Face(1) => (
                Vec3::new(middle.x, 0.0, middle.z),
                Vec3::new(0.0, far.y, 0.0),
                y,
            ),
            Pull::Face(2) => (
                Vec3::new(middle.x, middle.y, 0.0),
                Vec3::new(0.0, 0.0, far.z),
                z,
            ),
            Pull::Face(_) => return None,
        };
        let from = self.scaled(from, factors);
        let reach = way.len();
        if !(reach.is_finite() && reach > self.bounds.size().len().max(1.0) * NONE) {
            return None;
        }
        let along = way * (1.0 / reach);
        let at = from + way * factor;
        at.is_finite().then_some(Grip {
            from,
            along,
            reach,
            at,
        })
    }
}

impl Grip {
    /// The factor that puts the grip `distance` along its line: to the nearest multiple of `step`,
    /// or freely (to a thousandth) without one. Never less than one step, so a pull past the base
    /// point is not zero and does not mirror.
    #[must_use]
    pub fn factor(&self, distance: f64, step: Option<f64>) -> f64 {
        let step = step
            .filter(|step| step.is_finite() && *step > 0.0)
            .unwrap_or(FREE_STEP);
        let greatest = LIMIT - step;
        let wanted = distance / self.reach;
        if !wanted.is_finite() {
            return if distance > 0.0 { greatest } else { step };
        }
        // Counted in steps to the unit, so that 30 steps of 0.05 are 1.5 and not its neighbour.
        let per_unit = (1.0 / step).round();
        let stepped = if (per_unit * step - 1.0).abs() < NONE {
            (wanted * per_unit).round() / per_unit
        } else {
            (wanted / step).round() * step
        };
        stepped.min(greatest).max(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Option<f64> = Some(0.05);

    fn boxed(min: [f64; 3], max: [f64; 3], base: [f64; 3]) -> ScaleBox {
        let bounds = Aabb3 {
            min: Vec3::from(min),
            max: Vec3::from(max),
        };
        ScaleBox::new(bounds, Vec3::from(base)).unwrap()
    }

    fn near(a: Vec3, b: [f64; 3]) -> bool {
        a.dist(Vec3::from(b)) < 1e-9
    }

    /// A 20 mm cube about its corner: the grip is on the opposite corner, and pulled to where the
    /// edge is 30 mm it says 1.5.
    #[test]
    fn the_corner_grip_pulls_a_cube_to_its_factor() {
        let b = boxed([0.0; 3], [20.0; 3], [0.0; 3]);
        let grip = b.grip(Pull::Corner, [1.0; 3]).unwrap();
        assert!(near(grip.at, [20.0; 3]) && near(grip.from, [0.0; 3]));
        let to = Vec3::new(30.0, 30.0, 30.0).len();
        assert_eq!(grip.factor(to, STEP), 1.5);
        assert!(near(b.grip(Pull::Corner, [1.5; 3]).unwrap().at, [30.0; 3]));
    }

    /// Each face grip pulls its own axis and sits in the middle of its scaled face.
    #[test]
    fn a_face_grip_pulls_its_axis_alone() {
        let b = boxed([0.0; 3], [20.0; 3], [0.0; 3]);
        let factors = [1.0, 2.0, 0.5];
        let grip = b.grip(Pull::Face(0), factors).unwrap();
        assert!(near(grip.from, [0.0, 20.0, 5.0]) && near(grip.along, [1.0, 0.0, 0.0]));
        assert!(near(grip.at, [20.0, 20.0, 5.0]));
        assert_eq!(grip.factor(40.0, STEP), 2.0);
        assert!(near(
            b.grip(Pull::Face(2), factors).unwrap().at,
            [10.0, 20.0, 10.0]
        ));
        assert!(b.grip(Pull::Face(3), factors).is_none());
    }

    /// The grips are on the sides away from the base point; on the upper ones where the base is in
    /// the middle, whatever rounding its place carries.
    #[test]
    fn the_grips_stand_away_from_the_base_point() {
        let b = boxed([0.0; 3], [20.0; 3], [20.0, 0.0, 20.0]);
        assert!(near(
            b.grip(Pull::Corner, [1.0; 3]).unwrap().at,
            [0.0, 20.0, 0.0]
        ));
        let x = b.grip(Pull::Face(0), [1.0; 3]).unwrap();
        assert!(near(x.at, [0.0, 10.0, 10.0]) && near(x.along, [-1.0, 0.0, 0.0]));
        for off in [-1e-12, 0.0, 1e-12] {
            let b = boxed([0.0; 3], [20.0; 3], [10.0 + off; 3]);
            let grip = b.grip(Pull::Corner, [0.5; 3]).unwrap();
            assert!(near(grip.at, [15.0; 3]), "{off}: {:?}", grip.at);
        }
    }

    /// A box with no thickness has no grip that way, and one far from the base point still has.
    #[test]
    fn no_grip_where_nothing_grows() {
        let flat = boxed([0.0; 3], [20.0, 20.0, 0.0], [0.0; 3]);
        assert!(flat.grip(Pull::Face(2), [1.0; 3]).is_none());
        assert!(flat.grip(Pull::Face(0), [1.0; 3]).is_some());
        let raised = boxed([0.0, 0.0, 5.0], [20.0, 20.0, 5.0], [0.0; 3]);
        assert!(raised.grip(Pull::Face(2), [1.0; 3]).is_some());
        let empty = ScaleBox::new(Aabb3::EMPTY, Vec3::ZERO);
        assert!(empty.is_none());
        let point = boxed([0.0; 3], [0.0; 3], [0.0; 3]);
        assert!(point.grip(Pull::Corner, [1.0; 3]).is_none());
    }

    /// A Scale takes every factor below a million: a small pull at a large one is a small change,
    /// and none reaches the limit.
    #[test]
    fn a_small_pull_at_a_large_factor_is_a_small_change() {
        let b = boxed([0.0; 3], [20.0; 3], [0.0; 3]);
        let grip = b.grip(Pull::Face(0), [200_000.0, 1.0, 1.0]).unwrap();
        assert_eq!(grip.factor(20.0 * 200_000.0 + 2.0, STEP), 200_000.1);
        assert_eq!(grip.factor(20.0 * 1e6, STEP), 999_999.95);
        assert_eq!(grip.factor(20.0 * 1e6, None), 999_999.999);
    }

    /// No pull reaches zero, a negative factor or a number that is not finite.
    #[test]
    fn a_factor_is_never_zero_or_negative() {
        let b = boxed([0.0; 3], [20.0; 3], [0.0; 3]);
        let grip = b.grip(Pull::Face(0), [1.0; 3]).unwrap();
        for distance in [0.0, 0.01, -1.0, -500.0, f64::NEG_INFINITY, f64::NAN] {
            assert_eq!(grip.factor(distance, STEP), 0.05, "{distance}");
            let free = grip.factor(distance, None);
            assert!(free > 0.0 && free < 0.05, "{distance}: {free}");
        }
        assert_eq!(grip.factor(f64::INFINITY, STEP), 999_999.95);
        assert_eq!(grip.factor(1e300, None), 999_999.999);
    }

    #[test]
    fn a_pull_steps_by_a_twentieth_unless_free() {
        let b = boxed([0.0; 3], [20.0; 3], [0.0; 3]);
        let grip = b.grip(Pull::Face(0), [1.0; 3]).unwrap();
        assert_eq!(grip.factor(24.7, STEP), 1.25);
        assert_eq!(grip.factor(24.7, None), 1.235);
        assert_eq!(grip.factor(22.0, STEP).to_string(), "1.1");
    }

    /// The twelve edges are those of the scaled box: four along each axis, each as long as the
    /// side it is on, and every corner met by three.
    #[test]
    fn the_edges_are_the_scaled_boxes() {
        let b = boxed([0.0; 3], [20.0, 10.0, 5.0], [0.0; 3]);
        let edges = b.edges([2.0, 1.0, 3.0]);
        for (axis, length) in [(0, 40.0), (1, 10.0), (2, 15.0)] {
            for [a, b] in &edges[axis] {
                let way = [b.x - a.x, b.y - a.y, b.z - a.z];
                assert!((way[axis] - length).abs() < 1e-9, "{axis}: {way:?}");
                assert!((a.dist(*b) - length).abs() < 1e-9);
            }
        }
        for corner in [[0.0; 3], [40.0, 10.0, 15.0], [40.0, 0.0, 15.0]] {
            let met = edges
                .iter()
                .flatten()
                .flatten()
                .filter(|p| near(**p, corner))
                .count();
            assert_eq!(met, 3, "{corner:?}");
        }
    }
}
