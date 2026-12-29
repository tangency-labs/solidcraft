//! Whether boxes that are carried along are past others that stand still, in one direction: a part
//! that is, is out of what it was in. A box holds more than its body where the body is turned, so
//! what is past by its box is past, and not the other way round.

use cad_values::Vec3;

use crate::affine::{Matrix, apply_point};
use crate::values::Aabb3;
use crate::vec_geom::Vec3Geom;

/// The room past the boxes that stand still, in one direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayOut {
    out: Vec3,
    line: f64,
}

/// How far `b`, moved by `placed`, reaches along `out`: the least and the greatest.
fn reach(b: &Aabb3, placed: Option<&Matrix>, out: Vec3) -> [f64; 2] {
    let along = b.image_bounds(|p| {
        let [x, y, z] = placed.map_or([p.x, p.y, p.z], |m| apply_point(m, [p.x, p.y, p.z]));
        Vec3::new(Vec3::new(x, y, z).dot(out), 0.0, 0.0)
    });
    [along.min.x, along.max.x]
}

impl WayOut {
    /// The room that starts `by` past the last of `standing` in the direction `out`, all of space
    /// where nothing stands. `None` where `out` has no direction.
    #[must_use]
    pub fn past(standing: &[Aabb3], out: Vec3, by: f64) -> Option<Self> {
        let out = out.normalized()?;
        let far = standing.iter().map(|b| reach(b, None, out)[1]);
        let line = far.fold(f64::NEG_INFINITY, f64::max) + by;
        Some(Self { out, line })
    }

    /// Whether all of `carried` are in that room once they are moved by `placed`.
    #[must_use]
    pub fn holds(&self, carried: &[Aabb3], placed: &Matrix) -> bool {
        let near = |b: &Aabb3| reach(b, Some(placed), self.out)[0];
        carried.iter().all(|b| near(b) >= self.line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::{rotation, translation_of};

    fn boxed(min: [f64; 3], max: [f64; 3]) -> Aabb3 {
        let [min, max] = [min, max].map(|[x, y, z]| Vec3::new(x, y, z));
        Aabb3 { min, max }
    }

    /// A bar from z 8 to 10 over a gate from z 0 to 4 is past it downwards once its top is at 0,
    /// 10 down, or 0.5 more with that much room, and upwards from the start.
    #[test]
    fn a_bar_is_out_once_all_of_it_is_past_the_gate() {
        let gate = [
            boxed([-30.0, -30.0, 0.0], [-6.0, 30.0, 4.0]),
            boxed([6.0, -30.0, 1.0], [30.0, 30.0, 4.0]),
        ];
        let bar = [boxed([-15.0, -4.0, 8.0], [15.0, 4.0, 10.0])];
        let down = |by: f64| translation_of([0.0, 0.0, -by]);
        let below = |by| WayOut::past(&gate, Vec3::new(0.0, 0.0, -3.0), by).unwrap();
        assert!(!below(0.0).holds(&bar, &down(9.99)));
        assert!(below(0.0).holds(&bar, &down(10.0)));
        assert!(!below(0.5).holds(&bar, &down(10.49)));
        assert!(below(0.5).holds(&bar, &down(10.5)));
        let above = WayOut::past(&gate, Vec3::Z, 0.0).unwrap();
        assert!(above.holds(&bar, &down(4.0)) && !above.holds(&bar, &down(4.01)));
        // Of two, both have to be.
        let two = [bar[0], boxed([0.0, 0.0, 12.0], [1.0, 1.0, 13.0])];
        assert!(!below(0.0).holds(&two, &down(10.0)) && below(0.0).holds(&two, &down(13.0)));
    }

    /// Turned a quarter about the Y axis, the bar's far end (x = 15) points down, at z = -15.
    #[test]
    fn a_turned_bar_is_told_where_it_is() {
        let floor = [boxed([-50.0, -50.0, -20.0], [50.0, 50.0, -15.0])];
        let bar = [boxed([-15.0, -4.0, 8.0], [15.0, 4.0, 10.0])];
        let turned = rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
        let above = |by| WayOut::past(&floor, Vec3::Z, by).unwrap();
        assert!(above(-1e-9).holds(&bar, &turned) && !above(0.01).holds(&bar, &turned));
    }

    #[test]
    fn nothing_in_the_way_is_out_and_no_direction_is_none() {
        let bar = [boxed([0.0; 3], [1.0; 3])];
        let still = translation_of([0.0; 3]);
        assert!(WayOut::past(&[], Vec3::Z, 1.0).unwrap().holds(&bar, &still));
        assert_eq!(WayOut::past(&bar, Vec3::ZERO, 0.0), None);
    }
}
