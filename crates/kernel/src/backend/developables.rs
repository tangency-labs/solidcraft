//! solidcore's developable surfaces ([`Developables`]): each the solidcore-ops call
//! (`solidcore_ops::developable`).

use solidcore_ops::developable as ops;
use solidcore_record::brep::Curve;
use solidcore_record::{Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{Developables, FlatMap, FlatRefusal};

use super::Solidcore;

fn map_of(map: &FlatMap) -> ops::FlatMap {
    match *map {
        FlatMap::Same => ops::FlatMap::Same,
        FlatMap::Roll { radius } => ops::FlatMap::Roll { radius },
        FlatMap::Cone { shift, scale } => ops::FlatMap::Cone { shift, scale },
    }
}

impl Developables for Solidcore {
    type Smooth = ops::Smooth;

    const HERMITE_ROUNDING: f64 = ops::ROUNDING;

    fn flat_point(&self, map: &FlatMap, p: Vec2) -> Vec2 {
        ops::flat_point(&map_of(map), p)
    }

    fn flat_param(&self, map: &FlatMap, p: Vec2, near: f64) -> Vec2 {
        ops::flat_param(&map_of(map), p, near)
    }

    fn flat_dir(&self, map: &FlatMap, p: Vec2, v: Vec2) -> Option<Vec2> {
        ops::flat_dir(&map_of(map), p, v)
    }

    fn flat_region(&self, map: &FlatMap, region: &Region2) -> Result<(Region2, Vec<Vec<usize>>), FlatRefusal> {
        ops::flat_region(&map_of(map), region).map_err(|e| match e {
            ops::FlatRefusal::ConeApex => FlatRefusal::ConeApex,
            ops::FlatRefusal::ConeSpiral => FlatRefusal::ConeSpiral,
        })
    }

    fn arc_as_conics(&self, center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<Seg2> {
        ops::arc_as_conics(center, radius, start, sweep)
    }

    fn smooth_pieces(&self, curve: &Curve, span: [f64; 2]) -> Option<Vec<ops::Smooth>> {
        ops::smooth_pieces(curve, span)
    }

    fn smooth_span(&self, piece: &ops::Smooth) -> [f64; 2] {
        piece.span()
    }

    fn smooth_rates(&self, piece: &ops::Smooth) -> [f64; 4] {
        piece.rates()
    }

    fn smooth_slack(&self, piece: &ops::Smooth) -> f64 {
        piece.slack()
    }

    fn smooth_at(&self, piece: &ops::Smooth, t: f64) -> Option<(Vec3, Vec3)> {
        piece.at(t)
    }

    fn hermite_fourth(&self, c: [f64; 4], g: [f64; 4]) -> f64 {
        ops::fourth(c, g)
    }

    fn hermite_remainder(&self, h: f64, fourth: f64) -> f64 {
        ops::remainder(h, fourth)
    }

    fn hermite_nodes(&self, off: &dyn Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>> {
        ops::nodes(off, span, tol)
    }

    fn hermite_cubic(&self, p0: Vec2, d0: Vec2, p3: Vec2, d3: Vec2, h: f64) -> Seg2 {
        ops::cubic(p0, d0, p3, d3, h)
    }
}
