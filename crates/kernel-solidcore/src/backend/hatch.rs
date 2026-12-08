//! solidcore's hatching ([`Hatching`]): the solidcore-ops calls this crate's callers made before
//! the interface existed.

use solidcore_ops::profile;
use solidcore_record::profile::line_family::{Invalid, LineFamily, Mark};
use solidcore_record::{Region2, Vec2};
use solidcraft_kernel_api::hatch::Hatching;

use super::Solidcore;

impl Hatching for Solidcore {
    const MAX_FAMILIES: usize = profile::MAX_FAMILIES;

    fn clip_line_family(&self, families: &[LineFamily], region: &Region2) -> Result<Vec<Mark>, Invalid> {
        profile::clip_line_family(families, region)
    }

    fn dot_region(&self, at: Vec2, width: f64) -> Option<Region2> {
        profile::dot_region(at, width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Loop2;

    #[test]
    fn the_adapters_hatching_is_solidcore_ops() {
        assert_eq!(<Solidcore as Hatching>::MAX_FAMILIES, profile::MAX_FAMILIES);
        let p = Vec2::new;
        let square = Region2 { outer: Loop2::polygon(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]), holes: Vec::new() };
        let family = LineFamily { angle: 0.5, origin: Vec2::ZERO, delta_x: 0.0, delta_y: 1.5, dashes: Vec::new() };
        let families = [family];
        assert_eq!(Solidcore.clip_line_family(&families, &square), profile::clip_line_family(&families, &square));
        assert_eq!(Solidcore.dot_region(p(1.0, 2.0), 0.5), profile::dot_region(p(1.0, 2.0), 0.5));
    }
}
