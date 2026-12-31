//! A miss of a target seen along a line of sight: how much of it shows, and how much runs along
//! the line, where the viewer sees nothing of it.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// The unit direction of a line of sight that runs along `dir`; `None` for a `dir` without one.
pub fn sight(dir: Vec3) -> Option<Vec3> {
    dir.normalized()
}

/// The miss `d` with its part along the unit direction `sight` counted `weight` times: 1 leaves
/// it as it is, 0 leaves only what runs across the line.
pub fn weighed_along(d: Vec3, sight: Vec3, weight: f64) -> Vec3 {
    d - sight * (d.dot(sight) * (1.0 - weight))
}

/// The nearest the eye of a perspective view is taken to come to a point it looks at, as a share of how far
/// it stands from the target: nearer still, or behind the eye, there is no place on the screen to go by.
const NEAREST: f64 = 0.05;

/// The farthest (mm) an eye may stand from its target: past the 1e15 mm a camera may stand from what it looks at.
pub const FARTHEST_EYE: f64 = 1e16;

/// The line a target is seen along: the way a view looks through the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    /// The unit direction of the line, away from the viewer.
    pub dir: Vec3,
    /// How far (mm) in front of the target the eye of a perspective view stands; `None` where every line of
    /// sight runs the same way.
    pub eye: Option<f64>,
}

impl Sight {
    /// The line along `dir`; `None` for a `dir` without a direction or an eye that is not in front.
    pub fn new(dir: Vec3, eye: Option<f64>) -> Option<Self> {
        let in_front = eye.is_none_or(|e| e.is_finite() && e > 0.0);
        sight(dir).filter(|_| in_front).map(|dir| Self { dir, eye })
    }

    /// The line from the eye of a view, at `eye`, along `dir` to `target`, which lies on it: with the eye's
    /// distance in a perspective view, without it where every line of sight runs the same way.
    pub fn from_eye(eye: Vec3, dir: Vec3, target: Vec3, perspective: bool) -> Option<Self> {
        Self::new(dir, perspective.then(|| target.dist(eye)))
    }

    /// How large a miss `d` shows against one as far from the eye as the target, and how fast that changes
    /// with the depth: a perspective view shows what is nearer larger.
    fn shown(&self, d: Vec3) -> (f64, f64) {
        let Some(eye) = self.eye else {
            return (1.0, 0.0);
        };
        let depth = eye + d.dot(self.dir);
        if depth > NEAREST * eye {
            // (not over the square of the depth, which is 0 for an eye next to the target)
            (eye / depth, -(eye / depth) / depth)
        } else {
            (1.0 / NEAREST, 0.0)
        }
    }

    /// The miss `d` as it shows: its part across the line as large as it is on the screen, and its part
    /// along it, where the viewer sees nothing of it, counted `weight` times.
    pub fn weighed(&self, d: Vec3, weight: f64) -> Vec3 {
        weighed_along(d, self.dir, 0.0) * self.shown(d).0 + self.dir * (d.dot(self.dir) * weight)
    }

    /// How fast [`Sight::weighed`] changes where the miss is `d` and changes at `rate`.
    pub fn weighed_rate(&self, d: Vec3, rate: Vec3, weight: f64) -> Vec3 {
        let (size, change) = self.shown(d);
        let along = rate.dot(self.dir);
        weighed_along(rate, self.dir, 0.0) * size
            + weighed_along(d, self.dir, 0.0) * (change * along)
            + self.dir * (along * weight)
    }

    /// How far (mm) a miss `d` of the target is from the line.
    pub fn off(&self, d: Vec3) -> f64 {
        weighed_along(d, self.dir, 0.0).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In perspective the miss across the line is the one seen on the screen: a point twice as far from the
    /// eye as the target, twice as far off the line, shows as far off. A parallel view shows both as they
    /// are, and the distance from the line stays in millimetres in either.
    #[test]
    fn a_perspective_miss_is_the_one_seen_on_the_screen() {
        let line = |eye| Sight::new(Vec3::new(0.0, 0.0, -2.0), eye).unwrap();
        let near = Vec3::new(3.0, 4.0, 0.0);
        let far = Vec3::new(6.0, 8.0, -100.0);
        assert_eq!(line(Some(100.0)).weighed(near, 0.0), near);
        assert_eq!(line(Some(100.0)).weighed(far, 0.0), near);
        assert_eq!(line(None).weighed(far, 0.0), Vec3::new(6.0, 8.0, 0.0));
        assert_eq!(
            (line(Some(100.0)).off(far), line(None).off(far)),
            (10.0, 10.0)
        );
        // Beside the eye and behind it nothing shows: the size stays bounded.
        for z in [96.0, 100.0, 300.0] {
            assert_eq!(
                line(Some(100.0)).weighed(near + Vec3::new(0.0, 0.0, z), 0.0),
                near * 20.0
            );
        }
        assert!(
            Sight::new(Vec3::ZERO, None).is_none()
                && Sight::new(Vec3::X, Some(0.0)).is_none()
                && Sight::new(Vec3::X, Some(f64::NAN)).is_none()
        );
    }

    /// A view's line of sight holds how far its eye is from the target only where that changes how large
    /// things show.
    #[test]
    fn a_line_from_the_eye_holds_its_distance_in_perspective() {
        let (eye, target) = (Vec3::new(1.0, 2.0, 50.0), Vec3::new(1.0, 2.0, -30.0));
        let line = |perspective| {
            Sight::from_eye(eye, Vec3::new(0.0, 0.0, -3.0), target, perspective).unwrap()
        };
        assert_eq!((line(true).eye, line(false).eye), (Some(80.0), None));
        assert_eq!(line(true).dir, Vec3::new(0.0, 0.0, -1.0));
        // An eye in the target sees nothing of it.
        assert!(Sight::from_eye(target, Vec3::X, target, true).is_none());
    }

    /// An eye next to its target still has a rate that is a number (#42172 review).
    #[test]
    fn an_eye_next_to_the_target_has_a_finite_rate() {
        let line = Sight::new(Vec3::Z, Some(1e-200)).unwrap();
        assert_eq!(line.shown(Vec3::X), (1.0, -1e200));
        assert_eq!(line.shown(Vec3::ZERO), (1.0, -1e200));
    }

    /// The rate of a weighed miss is the derivative of the miss, in both kinds of view.
    #[test]
    fn a_weighed_rate_is_the_derivative_of_the_miss() {
        let (d, rate, h) = (Vec3::new(12.0, -7.0, 31.0), Vec3::new(0.3, 1.1, -0.8), 1e-4);
        for eye in [None, Some(80.0), Some(400.0)] {
            let line = Sight::new(Vec3::new(1.0, -2.0, 4.0), eye).unwrap();
            let by_difference =
                (line.weighed(d + rate * h, 0.02) - line.weighed(d - rate * h, 0.02)) * (0.5 / h);
            let off = line.weighed_rate(d, rate, 0.02) - by_difference;
            assert!(off.len() < 1e-8, "{eye:?}: {off:?}");
        }
    }

    /// Only the part along a tilted line is weighed; the part across it stays whole.
    #[test]
    fn a_miss_is_weighed_only_along_the_line() {
        let line = sight(Vec3::new(3.0, 0.0, 4.0)).unwrap();
        let across = Vec3::new(4.0, 2.0, -3.0);
        let d = across + line * 10.0;
        for (weight, left) in [(1.0, 10.0), (0.02, 0.2), (0.0, 0.0)] {
            let miss = weighed_along(d, line, weight) - (across + line * left);
            assert!(miss.dot(miss) < 1e-24, "weight {weight}: {miss:?}");
        }
    }

    /// A direction of no length gives no line.
    #[test]
    fn no_direction_has_no_line() {
        assert!(sight(Vec3::ZERO).is_none());
    }
}
