//! solidcore's planar region operations ([`Regions`]): the region boolean of
//! [`crate::planar_regions_boolean`] and the loop offset of [`crate::offset_loop`].

use solidcore_record::{Loop2, Region2, Seg2};
use solidcraft_kernel_api::{BoolOp, Regions};

use super::Solidcore;
use crate::Result;

impl Regions for Solidcore {
    fn region_boolean(&self, a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<Region2>> {
        crate::planar_regions_boolean(a, b, op, tolerance)
    }

    fn offset_loop(&self, lp: &Loop2, distance: f64) -> Result<Vec<Option<Seg2>>> {
        crate::offset_loop(lp, distance)
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::{Loop2, Region2, Seg2, Vec2};
    use solidcraft_kernel_api::{BoolOp, Regions};

    use crate::backend::Solidcore;

    fn square(x: f64, y: f64, side: f64) -> Region2 {
        Region2 {
            outer: Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + side, y), Vec2::new(x + side, y + side), Vec2::new(x, y + side)]),
            holes: Vec::new(),
        }
    }

    fn area(r: &Region2) -> f64 {
        let shoelace = |l: &Loop2| {
            l.segs
                .iter()
                .map(|s| match *s {
                    Seg2::Line { a, b } => a.x * b.y - b.x * a.y,
                    _ => f64::NAN,
                })
                .sum::<f64>()
                / 2.0
        };
        shoelace(&r.outer).abs() - r.holes.iter().map(|h| shoelace(h).abs()).sum::<f64>()
    }

    /// Two overlapping squares: their union, cut and common part have the areas the overlap
    /// gives, and squares apart cut nothing from each other.
    #[test]
    fn square_booleans_have_the_areas_of_their_overlap() {
        let k = Solidcore;
        let (a, b) = ([square(0.0, 0.0, 4.0)], [square(2.0, 2.0, 4.0)]);
        let total = |rs: &[Region2]| rs.iter().map(area).sum::<f64>();
        let union = k.region_boolean(&a, &b, BoolOp::Union, 1e-6).unwrap();
        let cut = k.region_boolean(&a, &b, BoolOp::Cut, 1e-6).unwrap();
        let common = k.region_boolean(&a, &b, BoolOp::Intersect, 1e-6).unwrap();
        assert!((total(&union) - 28.0).abs() < 1e-9, "{union:?}");
        assert!((total(&cut) - 12.0).abs() < 1e-9, "{cut:?}");
        assert!((total(&common) - 4.0).abs() < 1e-9, "{common:?}");
        let apart = k.region_boolean(&a, &[square(10.0, 0.0, 1.0)], BoolOp::Cut, 1e-6).unwrap();
        assert!((total(&apart) - 16.0).abs() < 1e-9);
        assert!(k.region_boolean(&a, &b, BoolOp::Union, f64::NAN).is_err(), "a tolerance that is not a number is refused");
    }

    /// A square's loop offset outward by 1 is the square one bigger each way, side by side.
    #[test]
    fn a_square_loop_offsets_outward_by_its_distance() {
        let k = Solidcore;
        let moved = k.offset_loop(&square(0.0, 0.0, 4.0).outer, 1.0).unwrap();
        assert_eq!(moved.len(), 4);
        let lines: Vec<(Vec2, Vec2)> = moved
            .iter()
            .filter_map(|s| match s {
                Some(Seg2::Line { a, b }) => Some((*a, *b)),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 4, "each side offsets to a line: {moved:?}");
        for (a, b) in &lines {
            let on_edge = |v: f64| (v + 1.0).abs() < 1e-9 || (v - 5.0).abs() < 1e-9;
            assert!((on_edge(a.x) && on_edge(b.x) && a.x == b.x) || (on_edge(a.y) && on_edge(b.y) && a.y == b.y), "{lines:?}");
        }
        assert_eq!(k.offset_loop(&square(0.0, 0.0, 4.0).outer, 0.0).unwrap().len(), 4);
    }
}
