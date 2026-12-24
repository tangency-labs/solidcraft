//! How far a part runs back to keep a clearance from a plate beside it: read off a plane square to
//! some way across, the clearance past the farthest the plate reaches that way. Whichever the way,
//! nothing past that plane is nearer the plate than the clearance.

use cad_values::{Vec2, Vec3};

use crate::rigid::Rigid3;
use crate::vec_geom::Vec3Geom as _;

/// The least a unit run may gain on a plane and still be said to lead past it.
const LEADS: f64 = 1e-9;

/// Everything the clearance or more past a plate's farthest point along a way.
#[derive(Clone, Copy, Debug)]
pub struct Past {
    way: Vec3,
    from: f64,
}

impl Past {
    /// What lies `clearance` or more past the farthest of `points` along `way`, which may have any
    /// length. `None` where there is no point, or `way` has no length.
    #[must_use]
    pub fn farthest(
        points: impl IntoIterator<Item = Vec3>,
        way: Vec3,
        clearance: f64,
    ) -> Option<Self> {
        let way = way.normalized()?;
        let far = points
            .into_iter()
            .map(|x| x.dot(way))
            .fold(f64::NEG_INFINITY, f64::max);
        far.is_finite().then_some(Self {
            way,
            from: far + clearance,
        })
    }

    /// The way, as a unit.
    #[must_use]
    pub const fn way(&self) -> Vec3 {
        self.way
    }

    /// How far past `x` lies: 0 at the clearance, less where it is nearer.
    #[must_use]
    pub fn depth(&self, x: Vec3) -> f64 {
        x.dot(self.way) - self.from
    }

    /// How far to go from `x` along the unit `run` to be past: 0 where `x` is past already, and
    /// `None` where `run` leads no farther past.
    #[must_use]
    pub fn run_from(&self, x: Vec3, run: Vec3) -> Option<f64> {
        let gain = run.dot(self.way);
        (gain > LEADS).then(|| (-self.depth(x) / gain).max(0.0))
    }
}

/// `way` less its part along the unit `normal`: how it runs in a plane square to that.
#[must_use]
pub fn in_plane(way: Vec3, normal: Vec3) -> Vec3 {
    way - normal * way.dot(normal)
}

/// `way` as the plane chart that `frame` places sees it: its parts along the chart's own axes.
#[must_use]
pub fn in_chart(frame: &Rigid3, way: Vec3) -> Vec2 {
    Vec2::new(way.dot(frame.x), way.dot(frame.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    #[test]
    fn a_run_stops_the_clearance_past_the_farthest_point() {
        let plate = [Vec3::ZERO, Vec3::new(2.0, 5.0, 0.0)];
        // The way's length is no matter.
        let past = Past::farthest(plate, X * 3.0, 1.0).unwrap();
        assert_eq!(past.way(), X);
        assert_eq!(past.depth(Vec3::new(4.0, -7.0, 0.0)), 1.0);
        assert_eq!(past.run_from(Vec3::ZERO, X), Some(3.0));
        // Past already, and at 45 degrees: 3 across is 3 root 2 along.
        assert_eq!(past.run_from(Vec3::new(4.0, 0.0, 0.0), X), Some(0.0));
        let slant = (X + Y).normalized().unwrap();
        let run = past.run_from(Vec3::ZERO, slant).unwrap();
        assert!(
            (run - 3.0 * std::f64::consts::SQRT_2).abs() < 1e-12,
            "{run}"
        );
    }

    #[test]
    fn a_run_beside_the_plate_or_back_toward_it_leads_nowhere() {
        let past = Past::farthest([Vec3::ZERO], X, 1.0).unwrap();
        assert_eq!(past.run_from(Vec3::ZERO, Y), None);
        assert_eq!(past.run_from(Vec3::ZERO, X * -1.0), None);
        assert!(Past::farthest([], X, 1.0).is_none());
        assert!(Past::farthest([Vec3::ZERO], Vec3::ZERO, 1.0).is_none());
    }

    #[test]
    fn a_way_runs_in_a_plane_and_in_a_chart() {
        assert_eq!(in_plane(X + Z * 2.0, Z), X);
        let chart = Rigid3 {
            x: Y,
            y: Z,
            z: X,
            shift: Vec3::new(4.0, 5.0, 6.0),
        };
        assert_eq!(
            in_chart(&chart, Vec3::new(1.0, 2.0, 3.0)),
            Vec2::new(2.0, 3.0)
        );
    }
}
