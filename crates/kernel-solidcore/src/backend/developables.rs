//! solidcore's developable surfaces ([`Developables`]): each the solidcore-ops call
//! (`solidcore_ops::develop`), its refusal named by the kernel's reason.

use solidcore_ops::develop as ops;
use solidcore_ops::develop::DevelopFailure;
use solidcore_record::brep::{Brep, Curve, Curve2, Surface};
use solidcore_record::projection::{PlanarSpline, Projection};
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcore_tess::{FlatCurve, FlatPlace, FlatRefused};
use solidcraft_kernel_api::{DevelopRefused, Developables, FlatEdge, FlatFace, FlattenOnto, FlattenRefused, StretchPiece, StretchedFace};

use super::Solidcore;

/// The interface's refusal for an ops error.
fn refused(e: solidcore_ops::Error) -> DevelopRefused {
    match e {
        solidcore_ops::Error::Develop(r) => failure(r.why),
        solidcore_ops::Error::Argument => DevelopRefused::NotFinite,
        // A record the conversion refuses, or a failure the session reports.
        _ => DevelopRefused::Unreadable,
    }
}

/// Every kernel reason named, so a new one fails to compile here rather than drift to a class.
fn failure(why: DevelopFailure) -> DevelopRefused {
    match why {
        DevelopFailure::Radius { .. } | DevelopFailure::NeutralRadius { .. } => DevelopRefused::Radius,
        DevelopFailure::HalfAngle { .. } => DevelopRefused::HalfAngle,
        DevelopFailure::BehindApex { .. } | DevelopFailure::PastApex { .. } | DevelopFailure::AtApex => DevelopRefused::Apex,
        DevelopFailure::NotCertified { .. } => DevelopRefused::NotCertified,
        DevelopFailure::NotFinite => DevelopRefused::NotFinite,
        // The chart of a plane, a cylinder or a cone and curves of its parameters meet none of
        // these: they belong to faces, loops, spline surfaces and folds.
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
        | DevelopFailure::NoUnitDirection
        | DevelopFailure::NotSpline
        | DevelopFailure::CurvatureNotZero { .. }
        | DevelopFailure::Crease { .. }
        | DevelopFailure::OffSurface { .. }
        | DevelopFailure::Singular { .. }
        | DevelopFailure::SegmentCrossesLoop { .. }
        | DevelopFailure::PastFocal { .. }
        | DevelopFailure::KnotLine { .. }
        | DevelopFailure::NoCertifiedReach { .. } => DevelopRefused::Unreadable,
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

/// The interface's refusal of a face for an ops error.
fn face_refused(e: solidcore_ops::Error) -> FlattenRefused {
    match e {
        solidcore_ops::Error::Develop(r) => match r.why {
            DevelopFailure::NotDevelopable { .. } | DevelopFailure::CurvatureNotZero { .. } => FlattenRefused::Stretches,
            DevelopFailure::NoUnitDirection => FlattenRefused::Direction,
            DevelopFailure::AtApex => FlattenRefused::Tip,
            DevelopFailure::LoopOpen { .. } => FlattenRefused::NoSeam,
            why => FlattenRefused::Other(why.to_string()),
        },
        e => FlattenRefused::Other(e.to_string()),
    }
}

/// A drawn edge as sketch geometry; `None` for a spline whose knots fit no degree.
fn drawn_edge(e: ops::DrawnEdge) -> Option<Projection> {
    let (knots, points, weights) = match e {
        ops::DrawnEdge::Seg(seg) => return Some(Projection::Segment(seg)),
        ops::DrawnEdge::Curve(Curve2::Spline { knots, points }) => (knots, points, Vec::new()),
        ops::DrawnEdge::Curve(Curve2::RationalSpline { knots, homogeneous }) => {
            let (points, weights) = homogeneous.into_iter().map(|[x, y, w]| ([x / w, y / w], w)).unzip();
            (knots, points, weights)
        }
    };
    let degree = knots.len().checked_sub(points.len() + 1).filter(|d| *d > 0)?;
    let points = points.into_iter().map(|[x, y]| Vec2::new(x, y)).collect();
    Some(Projection::Spline { spline: PlanarSpline { degree, knots, points, weights }, degree, implicit: false })
}

impl Developables for Solidcore {
    type Smooth = ops::Smooth;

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

    fn flatten_face(&self, record: &Brep, face: usize, onto: &FlattenOnto, target: f64) -> Result<FlatFace, FlattenRefused> {
        let triple = |v: Vec3| [v.x, v.y, v.z];
        let onto = ops::Onto {
            origin: triple(onto.plane.origin),
            x: triple(onto.plane.x),
            y: triple(onto.plane.y),
            at: triple(onto.at),
            along: onto.along.map(triple),
            inside: onto.inside,
        };
        Ok(match ops::flatten_drawn(record, face, &onto, target).map_err(face_refused)? {
            ops::Drawn::Plane([o, x, y]) => {
                let vec = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
                FlatFace::Plane(Plane { origin: vec(o), x: vec(x), y: vec(y) })
            }
            ops::Drawn::Loops(loops) => {
                let read = loops.into_iter().map(|l| l.into_iter().map(drawn_edge).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>();
                FlatFace::Loops(read.ok_or_else(|| FlattenRefused::Other("an edge laid flat has no degree".into()))?)
            }
        })
    }

    fn stretch_face(&self, record: &Brep, face: usize, onto: &FlattenOnto, target: f64) -> Result<StretchedFace, FlattenRefused> {
        let sheet = crate::surfaces::face_alone(record, face).map_err(|e| FlattenRefused::Other(e.to_string()))?;
        let place = FlatPlace { plane: onto.plane, at: onto.at, along: onto.along, behind: onto.inside };
        let laid = solidcore_tess::stretched_flat(sheet.record(), sheet.size(), &place, target).map_err(|why| match why {
            FlatRefused::Direction => FlattenRefused::Direction,
            FlatRefused::NoOutline => FlattenRefused::NoSeam,
            why => FlattenRefused::Other(why.to_string()),
        })?;
        let curve = |c: FlatCurve| {
            drawn_edge(match c {
                FlatCurve::Seg(seg) => ops::DrawnEdge::Seg(seg),
                FlatCurve::Curve(curve) => ops::DrawnEdge::Curve(curve),
            })
        };
        let loops = laid.loops.into_iter().map(|l| l.into_iter().map(curve).collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>();
        let loops = loops.ok_or_else(|| FlattenRefused::Other("an edge laid flat has no degree".into()))?;
        let pieces = laid.pieces.into_iter().map(|p| StretchPiece { corners: p.corners, normals: p.normals, area: p.area }).collect();
        Ok(StretchedFace { loops, stretch: laid.stretch, area: laid.area, pieces })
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
