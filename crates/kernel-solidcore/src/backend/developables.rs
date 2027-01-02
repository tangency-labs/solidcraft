//! solidcore's developable surfaces ([`Developables`]): each the solidcore-ops call
//! (`solidcore_ops::develop`), its refusal named by the kernel's reason.

use cad_geom::flat_place::{FlatPlace, StraightLine};
use solidcore_ops::develop as ops;
use solidcore_ops::develop::DevelopFailure;
use solidcore_record::brep::{Curve, Curve2, Surface};
use solidcore_record::{Seg2, Vec2, Vec3};
use solidcraft_kernel_api::developables::{FlatChain, WrapRefused, Wrapped};
use solidcraft_kernel_api::{DevelopRefused, Developables, FlatEdge};

use super::Solidcore;

/// The interface's refusal for an ops error.
fn refused(e: solidcore_ops::Error) -> DevelopRefused {
    match e {
        solidcore_ops::Error::Develop(r) => failure(r.why),
        solidcore_ops::Error::Argument => DevelopRefused::NotFinite,
        solidcore_ops::Error::Cancelled => DevelopRefused::Stopped,
        // A record the conversion refuses, or a failure the session reports.
        _ => DevelopRefused::Unreadable,
    }
}

fn wrapped(made: Result<Vec<ops::Wrapped>, ops::WrapRefusal>) -> Result<Vec<Wrapped>, WrapRefused> {
    let made = made.map_err(|e| WrapRefused { curve: e.curve, why: refused(*e.why) })?;
    Ok(made.into_iter().map(|ops::Wrapped { curves, bound, u }| Wrapped { curves, bound, u }).collect())
}

/// Every kernel reason named, so a new one fails to compile here rather than drift to a class.
fn failure(why: DevelopFailure) -> DevelopRefused {
    match why {
        DevelopFailure::Radius { .. } | DevelopFailure::NeutralRadius { .. } => DevelopRefused::Radius,
        DevelopFailure::HalfAngle { .. } => DevelopRefused::HalfAngle,
        DevelopFailure::BehindApex { .. } | DevelopFailure::PastApex { .. } | DevelopFailure::AtApex => DevelopRefused::Apex,
        DevelopFailure::BehindApexCut => DevelopRefused::BehindApex,
        DevelopFailure::NotCertified { .. } => DevelopRefused::NotCertified,
        DevelopFailure::NotFinite => DevelopRefused::NotFinite,
        DevelopFailure::NoUnitDirection => DevelopRefused::NoDirection,
        DevelopFailure::Stretches { share } => DevelopRefused::Stretches { share },
        DevelopFailure::Crease { .. } => DevelopRefused::Crease,
        DevelopFailure::NoRulings => DevelopRefused::NoRulings,
        DevelopFailure::OffSurface { .. } => DevelopRefused::PastEnd,
        // The chart of a plane, a cylinder or a cone, curves of its parameters and a wrap meet none
        // of these: they belong to faces, loops and folds.
        DevelopFailure::NotDevelopable { .. }
        | DevelopFailure::NotExactClass
        | DevelopFailure::NoExactImage
        | DevelopFailure::DegenerateAxes
        | DevelopFailure::FrameNotOrthonormal
        | DevelopFailure::EdgeNoLength
        | DevelopFailure::EdgesDiffer { .. }
        | DevelopFailure::ImagesApart { .. }
        | DevelopFailure::NotRuling { .. }
        | DevelopFailure::NoLoops
        | DevelopFailure::LoopOpen { .. }
        | DevelopFailure::VertexGap { .. }
        | DevelopFailure::NoCertifiedInverse { .. }
        | DevelopFailure::NotSpline
        | DevelopFailure::CurvatureNotZero { .. }
        | DevelopFailure::Singular { .. }
        | DevelopFailure::SegmentCrossesLoop { .. }
        | DevelopFailure::PastFocal { .. }
        | DevelopFailure::KnotLine { .. }
        | DevelopFailure::NoCertifiedReach { .. }
        | DevelopFailure::OffFlat { .. } => DevelopRefused::Unreadable,
    }
}

/// The interface's flat edge of ops': the curve laid flat, its bounds left with the kernel.
fn flat_edge(e: ops::FlatEdge) -> FlatEdge {
    match e {
        ops::FlatEdge::Seg { seg, .. } => FlatEdge::Seg(seg),
        ops::FlatEdge::Curve { curve, .. } => FlatEdge::Curve(curve),
        ops::FlatEdge::Spans { spans, .. } => FlatEdge::Spans(spans.into_iter().map(|s| s.seg).collect()),
    }
}

impl Developables for Solidcore {
    type Smooth = ops::Smooth;
    type Wall = ops::Wall;

    const HERMITE_ROUNDING: f64 = ops::ROUNDING;

    fn chart_point(&self, surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[f64; 2], DevelopRefused> {
        ops::chart_point(surface, depth, uv).map_err(refused)
    }

    fn chart_param(&self, surface: &Surface, depth: f64, p: [f64; 2], near_u: f64) -> Result<[f64; 2], DevelopRefused> {
        ops::chart_param(surface, depth, p, near_u).map_err(refused)
    }

    fn chart_jacobian(&self, surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[[f64; 2]; 2], DevelopRefused> {
        ops::chart_jacobian(surface, depth, uv).map_err(refused)
    }

    fn flatten_curves(&self, surface: &Surface, depth: f64, curves: &[Curve2], target: f64) -> Result<Vec<FlatEdge>, DevelopRefused> {
        Ok(ops::flatten_curves(surface, depth, curves, target).map_err(refused)?.into_iter().map(flat_edge).collect())
    }

    fn wrap_curves(&self, surface: &Surface, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused> {
        wrapped(ops::wrap_curves(surface, place, chains, target))
    }

    fn unroll(&self, surface: &Surface) -> Result<ops::Wall, DevelopRefused> {
        ops::unroll(surface).map_err(refused)
    }

    fn wall_line(&self, wall: &ops::Wall, near: [f64; 3]) -> Result<StraightLine, DevelopRefused> {
        wall.ruling_at(near).map_err(refused)
    }

    fn wall_lean(&self, wall: &ops::Wall) -> [f64; 3] {
        wall.lean()
    }

    fn wrap_on_wall(&self, wall: &ops::Wall, place: &FlatPlace, chains: &[FlatChain], target: f64) -> Result<Vec<Wrapped>, WrapRefused> {
        wrapped(ops::wrap_on_wall(wall, place, chains, target))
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
