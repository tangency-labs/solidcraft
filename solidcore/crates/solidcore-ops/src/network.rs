//! Surfaces through curve networks: the Gordon surface of u-curves crossed by v-curves
//! ([`gordon`]), as the kernel builds and certifies it (`solidcore::nurbs::gordon`). The curves
//! are the record's ([`Curve`]), each over its natural range; ops checks the counts, converts,
//! hands the kernel the model's zone tolerance and names its refusals.

use solidcore::curve::from_parameters::from_parameters;
use solidcore::error::SolidError;
use solidcore::geom::tol::{context_zone_tol_3d, SmallTopoType};
use solidcore::kernel::Kernel;
use solidcore::math::Vec3;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::gordon::{gordon as kernel_gordon, NetworkRefusal, MAX_CURVES, MIN_CURVES};
use solidcore::nurbs::network::{self as net, sources};
use solidcore::surface::from_parameters::from_parameters as surface_from_parameters;
use solidcore_record::brep::{Brep as Record, Curve, Surface};

use crate::session::run;
use crate::surface::{record, sheet, splines, Out};
use crate::{Error, Result};

/// The refusal as ops names it.
fn refused(r: NetworkRefusal) -> Error {
    match r {
        NetworkRefusal::Rational => Error::Unsupported("a rational curve in a curve network"),
        NetworkRefusal::Crossings { u, v, count } => Error::NoCrossing { u, v, count },
        NetworkRefusal::Order => Error::Argument,
        NetworkRefusal::Gap { u, v, gap } => Error::NetworkGap { u, v, gap },
        NetworkRefusal::PastTolerance { bound } => Error::PastTolerance { bound },
    }
}

/// The Gordon surface through the u-curves `us` and the v-curves `vs`, one face, and the
/// certified bound within which every input curve lies on it.
///
/// Each family is given in order, its curves running one way, and each u-curve crosses every
/// v-curve once, within the model's zone tolerance; the first and last curves of each family
/// cross the other family at its curves' ends. The crossings need not be at common parameters
/// (two curves through the same stations at different heights): a family whose crossings are
/// not is refitted so they are, and each input curve is then proved within the bound of the
/// surface between its crossings (`solidcore::nurbs::gordon`); a network that already crosses
/// at common parameters is built as it is. The
/// surface's u runs along the u-curves, its v along the v-curves; across each family it is of
/// degree `min(3, count - 1)`. Each curve is taken over its natural range (a line from its
/// start to its end, a spline over its knots' domain).
///
/// # Errors
/// [`Error::Argument`] for fewer than two or more than 64 curves a family, a curve refused (a
/// circle, an ellipse, a traced intersection curve, numbers the kernel refuses), or a family
/// out of order; [`Error::Unsupported`] for a rational curve; [`Error::NoCrossing`] for a pair
/// that does not cross once; [`Error::NetworkGap`] for a first or last curve of a family
/// crossing a curve of the other short of its end (not proved within the zone tolerance at the
/// common parameters); [`Error::PastTolerance`] for a surface not proved within it of every
/// curve; the kernel's status.
pub fn gordon(us: &[Curve], vs: &[Curve]) -> Result<(Record, f64)> {
    let family = MIN_CURVES..=MAX_CURVES;
    if !family.contains(&us.len()) || !family.contains(&vs.len()) {
        return Err(Error::Argument);
    }
    let mut bound = None;
    let made = run("network::gordon", |k| {
        let us = match splines(k, us)? {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let vs = match splines(k, vs)? {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
        match kernel_gordon(k, &us, &vs, tol)? {
            Ok(g) => {
                bound = Some(g.bound);
                sheet(k, g.surface)
            }
            Err(r) => Ok(Err(refused(r))),
        }
    });
    let sheet = record(made)?;
    Ok((sheet, bound.ok_or(Error::Exception)?))
}

/// A refusal inside a kernel call, or its value.
macro_rules! refused {
    ($e:expr) => {
        match $e {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        }
    };
}
/// Most curves in one direction of a boundary surface's network.
pub const MAX_BOUNDARY_CURVES: usize = net::MAX_NETWORK_CURVES;

/// How smoothly a boundary surface meets the face beside one of its curves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Continuity {
    /// Position only.
    #[default]
    G0,
    /// Tangent: the same tangent plane along the curve.
    G1,
    /// Curvature: the same tangent plane and normal curvature along the curve.
    G2,
}

/// The face beside an edge of a boundary curve: its surface over its domain, and whether its
/// loop runs the edge the way the chain does.
#[derive(Clone, Debug, PartialEq)]
pub struct Beside {
    /// The face's surface.
    pub surface: Surface,
    /// The face's domain, `[[u0, u1], [v0, v1]]`.
    pub domain: [[f64; 2]; 2],
    /// Whether the face's loop runs the edge the way the chain does.
    pub along: bool,
}

/// One edge of a boundary curve: its curve over its interval in the chain's direction (from
/// where the chain enters it to where it leaves), and the face beside it (for G1 and G2).
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePiece {
    /// The edge's curve.
    pub curve: Curve,
    /// Its interval, in the chain's direction.
    pub interval: [f64; 2],
    /// The face beside it, for a curve with a condition.
    pub beside: Option<Beside>,
}

/// One curve of a boundary surface's network ([`boundary_surface`]).
#[derive(Clone, Debug, PartialEq)]
pub enum BoundaryCurve {
    /// Sketch curves meeting end to end, each over its interval.
    Sketch(Vec<(Curve, [f64; 2])>),
    /// The points of a 3D sketch curve, followed smoothly.
    Points(Vec<[f64; 3]>),
    /// A chain of a body's edges, with its continuity with the faces beside them.
    Edges {
        /// The edges in the chain's order.
        pieces: Vec<EdgePiece>,
        /// The continuity with the faces beside them.
        continuity: Continuity,
    },
    /// A side collapsed to a point (a three-sided patch).
    Point([f64; 3]),
}

/// A curve of a boundary surface's network as the caller gave it: in `v` (else `u`), at
/// `index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurveRef {
    /// Whether it is one of the cross curves (`v`).
    pub v: bool,
    /// Its index in its list.
    pub index: usize,
}

/// Why a curve of a boundary surface cannot be measured or evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceProblem {
    /// No pieces, or too many.
    Count,
    /// Pieces that do not meet end to end.
    Apart,
    /// No length.
    NoLength,
    /// It cannot be evaluated.
    NotEvaluated,
    /// A point that is not a finite number.
    NotFinite,
}

/// What a fit that could not be made close enough was fitting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitTarget {
    /// The curve itself.
    Curve(CurveRef),
    /// The surface's cross-boundary tangent along the curve.
    CrossTangent(CurveRef),
}

/// Why a boundary surface is refused, naming its curves as the caller gave them (the kernel's
/// `solidcore::nurbs::network::NetworkRefusal`, and a curve that cannot be made).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)] // each field is the kernel's, documented there
pub enum BoundaryRefusal {
    Source {
        curve: CurveRef,
        problem: SourceProblem,
    },
    TooManyPieces {
        curve: CurveRef,
    },
    NotEvaluated {
        curve: CurveRef,
    },
    PointMoves {
        curve: CurveRef,
    },
    PointConditioned {
        curve: CurveRef,
    },
    NoLength {
        curve: CurveRef,
    },
    Miss {
        a: CurveRef,
        b: CurveRef,
        gap: f64,
        at: [f64; 3],
        tol: f64,
    },
    CrossTwice {
        a: CurveRef,
        b: CurveRef,
    },
    NotFitted {
        what: FitTarget,
        off: f64,
        joint: Option<([f64; 3], f64)>,
    },
    CrossedOutOfOrder {
        curve: CurveRef,
    },
    TooManyCurves,
    Closed {
        curve: CurveRef,
    },
    ConditionsBothWays,
    CurvatureBothWays,
    TooFewCurves,
    OneCurve,
    PointMisplaced,
    OutOfOrder {
        curve: CurveRef,
    },
    MeetAtEnd {
        a: CurveRef,
        b: CurveRef,
    },
    PointInside {
        curve: CurveRef,
    },
    ConditionInside {
        curve: CurveRef,
    },
    MustStartOn {
        v: CurveRef,
        u: CurveRef,
    },
    NoDirection {
        v: CurveRef,
        u: CurveRef,
    },
    LeavesFace {
        v: CurveRef,
        u: CurveRef,
        continuity: Continuity,
        degrees: f64,
    },
    TurnsBack {
        v: CurveRef,
        u: CurveRef,
    },
    CurvatureOff {
        v: CurveRef,
        u: CurveRef,
        got: f64,
        want: f64,
    },
    TangentTurnsBack {
        curve: CurveRef,
    },
    FaceNotEvaluated {
        curve: CurveRef,
        at: [f64; 3],
    },
    FaceNoNormal {
        curve: CurveRef,
    },
    AlongNormal {
        curve: CurveRef,
    },
    NoOutward {
        curve: CurveRef,
    },
    CrossEndAndPartway,
    CrossOutOfOrder,
    SamePlace,
    OnEachOther {
        a: CurveRef,
        b: CurveRef,
    },
}

fn curve_ref(c: net::CurveId) -> CurveRef {
    CurveRef {
        v: c.family == net::Family::V,
        index: c.index,
    }
}

fn continuity_of(c: net::Continuity) -> Continuity {
    match c {
        net::Continuity::G0 => Continuity::G0,
        net::Continuity::G1 => Continuity::G1,
        net::Continuity::G2 => Continuity::G2,
    }
}

/// The kernel's refusal as ops names it (field for field).
fn boundary_refusal(r: net::NetworkRefusal) -> BoundaryRefusal {
    use net::NetworkRefusal as K;
    use BoundaryRefusal as B;
    let c = curve_ref;
    match r {
        K::TooManyPieces { curve } => B::TooManyPieces { curve: c(curve) },
        K::NotEvaluated { curve } => B::NotEvaluated { curve: c(curve) },
        K::PointMoves { curve } => B::PointMoves { curve: c(curve) },
        K::PointConditioned { curve } => B::PointConditioned { curve: c(curve) },
        K::NoLength { curve } => B::NoLength { curve: c(curve) },
        K::Miss { a, b, gap, at, tol } => B::Miss {
            a: c(a),
            b: c(b),
            gap,
            at,
            tol,
        },
        K::CrossTwice { a, b } => B::CrossTwice { a: c(a), b: c(b) },
        K::NotFitted { what, off, joint } => B::NotFitted {
            what: match what {
                net::Fitted::Curve(x) => FitTarget::Curve(c(x)),
                net::Fitted::CrossTangent(x) => FitTarget::CrossTangent(c(x)),
            },
            off,
            joint,
        },
        K::CrossedOutOfOrder { curve } => B::CrossedOutOfOrder { curve: c(curve) },
        K::TooManyCurves => B::TooManyCurves,
        K::Closed { curve } => B::Closed { curve: c(curve) },
        K::ConditionsBothWays => B::ConditionsBothWays,
        K::CurvatureBothWays => B::CurvatureBothWays,
        K::TooFewCurves => B::TooFewCurves,
        K::OneCurve => B::OneCurve,
        K::PointMisplaced => B::PointMisplaced,
        K::OutOfOrder { curve } => B::OutOfOrder { curve: c(curve) },
        K::MeetAtEnd { a, b } => B::MeetAtEnd { a: c(a), b: c(b) },
        K::PointInside { curve } => B::PointInside { curve: c(curve) },
        K::ConditionInside { curve } => B::ConditionInside { curve: c(curve) },
        K::MustStartOn { v, u } => B::MustStartOn { v: c(v), u: c(u) },
        K::NoDirection { v, u } => B::NoDirection { v: c(v), u: c(u) },
        K::LeavesFace {
            v,
            u,
            continuity,
            degrees,
        } => B::LeavesFace {
            v: c(v),
            u: c(u),
            continuity: continuity_of(continuity),
            degrees,
        },
        K::TurnsBack { v, u } => B::TurnsBack { v: c(v), u: c(u) },
        K::CurvatureOff { v, u, got, want } => B::CurvatureOff {
            v: c(v),
            u: c(u),
            got,
            want,
        },
        K::TangentTurnsBack { curve } => B::TangentTurnsBack { curve: c(curve) },
        K::FaceNotEvaluated { curve, at } => B::FaceNotEvaluated {
            curve: c(curve),
            at,
        },
        K::FaceNoNormal { curve } => B::FaceNoNormal { curve: c(curve) },
        K::AlongNormal { curve } => B::AlongNormal { curve: c(curve) },
        K::NoOutward { curve } => B::NoOutward { curve: c(curve) },
        K::CrossEndAndPartway => B::CrossEndAndPartway,
        K::CrossOutOfOrder => B::CrossOutOfOrder,
        K::SamePlace => B::SamePlace,
        K::OnEachOther { a, b } => B::OnEachOther { a: c(a), b: c(b) },
    }
}

fn source_problem(p: sources::SourceRefusal) -> SourceProblem {
    match p {
        sources::SourceRefusal::Count => SourceProblem::Count,
        sources::SourceRefusal::Apart => SourceProblem::Apart,
        sources::SourceRefusal::NoLength => SourceProblem::NoLength,
        sources::SourceRefusal::NotEvaluated => SourceProblem::NotEvaluated,
        sources::SourceRefusal::NotFinite => SourceProblem::NotFinite,
    }
}

/// A record curve over a record interval as the kernel's piece, run the way `interval` runs.
fn piece(k: &Kernel, curve: &Curve, interval: [f64; 2]) -> solidcore::Result<Out<sources::Piece>> {
    let Ok(record) = solidcore_convert::curve(curve) else {
        return Ok(Err(Error::Argument));
    };
    let [a, z] = interval;
    let made = match from_parameters(k, &record, [a.min(z), a.max(z)]) {
        Ok(made) => made,
        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
        Err(e) => return Err(e),
    };
    let (lo, hi) = (made.interval.min(), made.interval.max());
    Ok(Ok(sources::Piece {
        curve: made.curve,
        interval: if z < a { [hi, lo] } else { [lo, hi] },
    }))
}

/// A refusal of the curve `at`'s source, or its value.
macro_rules! sourced {
    ($e:expr, $at:expr) => {
        match $e {
            Ok(x) => x,
            Err(problem) => {
                return Ok(Err(Error::Boundary(BoundaryRefusal::Source {
                    curve: $at,
                    problem: source_problem(problem),
                })))
            }
        }
    };
}

/// The kernel's curve of a network for `c`.
fn net_curve<'k>(
    k: &'k Kernel,
    c: &BoundaryCurve,
    at: CurveRef,
) -> solidcore::Result<Out<net::NetworkCurve<'k>>> {
    let mut condition = None;
    let curve: Box<dyn net::NetCurve + 'k> = match c {
        BoundaryCurve::Sketch(list) => {
            let mut pieces = Vec::new();
            for (curve, interval) in list {
                pieces.push(refused!(piece(k, curve, *interval)?));
            }
            Box::new(sourced!(
                sources::CurveChain::new(k, pieces, sources::Measure::Exact, true)?,
                at
            ))
        }
        BoundaryCurve::Points(pts) => {
            let pts: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
            Box::new(sourced!(sources::Polyline::new(&pts)?, at))
        }
        BoundaryCurve::Edges { pieces, continuity } => {
            let mut chain = Vec::new();
            let mut sides = Vec::new();
            for e in pieces {
                let p = refused!(piece(k, &e.curve, e.interval)?);
                if *continuity != Continuity::G0 {
                    let Some(b) = &e.beside else {
                        return Ok(Err(Error::Argument));
                    };
                    let Ok(record) = solidcore_convert::surface(&b.surface) else {
                        return Ok(Err(Error::Argument));
                    };
                    let (surface, _) = match surface_from_parameters(k, &record, b.domain) {
                        Ok(made) => made,
                        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                        Err(e) => return Err(e),
                    };
                    let edge = refused!(piece(k, &e.curve, e.interval)?);
                    sides.push(sources::EdgeSide {
                        edge,
                        surface,
                        along: b.along,
                    });
                }
                chain.push(p);
            }
            if *continuity != Continuity::G0 {
                let faces = sourced!(sources::EdgeFaces::new(k, sides)?, at);
                let order = match continuity {
                    Continuity::G2 => net::Continuity::G2,
                    _ => net::Continuity::G1,
                };
                condition = Some((order, Box::new(faces) as Box<dyn net::CrossFace + 'k>));
            }
            Box::new(sourced!(
                sources::CurveChain::new(k, chain, sources::Measure::Sampled, false)?,
                at
            ))
        }
        BoundaryCurve::Point(p) => Box::new(net::PointCurve(Vec3::new(p[0], p[1], p[2]))),
    };
    Ok(Ok(net::NetworkCurve { curve, condition }))
}

/// The record's spline of a non-rational kernel surface.
fn record_spline(s: &BSplineSurface) -> Out<Surface> {
    let Some(n) = s.gw_nurb() else {
        return Err(Error::Exception);
    };
    let points = n
        .rows()
        .map(|row| row.iter().map(|c| [c.x, c.y, c.z]).collect())
        .collect();
    Ok(Surface::Spline {
        u_knots: n.u_knots().to_vec(),
        v_knots: n.v_knots().to_vec(),
        points,
    })
}

/// The surface Boundary Surface builds through the curves `u` and the cross curves `v` (possibly
/// none): the kernel's curve-network surface (`solidcore::nurbs::network`), curves crossing
/// within `cross` and fitted within `fit` (mm). Ops converts the curves and faces and names the
/// kernel's refusals ([`BoundaryRefusal`]).
///
/// # Errors
/// [`Error::Boundary`] for a network the kernel refuses; [`Error::Argument`] for a curve, an
/// interval or a face the kernel refuses, or a G1 or G2 edge with no face beside it; the
/// kernel's status.
pub fn boundary_surface(
    u: &[BoundaryCurve],
    v: &[BoundaryCurve],
    cross: f64,
    fit: f64,
) -> Result<Surface> {
    run("network::boundary_surface", |k| {
        let k: &Kernel = k;
        let mut nets = [Vec::new(), Vec::new()];
        for (family, list) in [u, v].iter().enumerate() {
            for (index, c) in list.iter().enumerate() {
                let at = CurveRef {
                    v: family == 1,
                    index,
                };
                let made = refused!(net_curve(k, c, at)?);
                if let Some(slot) = nets.get_mut(family) {
                    slot.push(made);
                }
            }
        }
        let [nu, nv] = nets;
        match net::network_surface(nu, nv, net::Tolerances { cross, fit })? {
            Ok(s) => Ok(record_spline(&s)),
            Err(r) => Ok(Err(Error::Boundary(boundary_refusal(r)))),
        }
    })?
}

#[cfg(test)]
// The tests check against closed forms; ops itself computes none.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use solidcore::eval::SurfaceEval;

    fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
        Curve::Line { start, end }
    }

    const P: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 0.0],
        [10.0, 10.0, 5.0],
    ];

    #[test]
    fn a_network_of_four_lines_is_the_bilinear_patch() {
        let (sheet, bound) = gordon(
            &[line(P[0], P[1]), line(P[2], P[3])],
            &[line(P[0], P[2]), line(P[1], P[3])],
        )
        .unwrap();
        assert!(bound <= 1e-9, "{bound}");
        assert_eq!(sheet.faces.len(), 1);
        let face = &sheet.faces[0];
        let eval =
            SurfaceEval::new(&solidcore_convert::surface(face.parameters()).unwrap()).unwrap();
        let [[u0, u1], [v0, v1]] = face.domain;
        for (a, b) in [(0.0, 0.0), (0.3, 0.7), (1.0, 0.5), (0.5, 1.0)] {
            let p = eval
                .point([u0 + a * (u1 - u0), v0 + b * (v1 - v0)])
                .unwrap();
            let want = |i: usize| {
                (1.0 - b) * ((1.0 - a) * P[0][i] + a * P[1][i])
                    + b * ((1.0 - a) * P[2][i] + a * P[3][i])
            };
            assert!(
                (p.x - want(0)).abs() < 1e-9
                    && (p.y - want(1)).abs() < 1e-9
                    && (p.z - want(2)).abs() < 1e-9,
                "{p:?} at ({a}, {b})"
            );
        }
    }

    #[test]
    fn mismatched_networks_are_refused_naming_the_pair() {
        let flat = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
        ];
        let us = [line(flat[0], flat[1]), line(flat[2], flat[3])];
        // the second v-curve stops short of the second u-curve
        assert_eq!(
            gordon(
                &us,
                &[line(flat[0], flat[2]), line(flat[1], [10.0, 5.0, 0.0])]
            ),
            Err(Error::NoCrossing {
                u: 1,
                v: 1,
                count: 0
            })
        );
        // a family out of order
        assert_eq!(
            gordon(
                &[line(flat[2], flat[3]), line(flat[0], flat[1])],
                &[line(flat[0], flat[2]), line(flat[1], flat[3])]
            ),
            Err(Error::Argument)
        );
        // one curve a family
        assert_eq!(gordon(&us[..1], &us), Err(Error::Argument));
    }

    #[test]
    fn a_network_of_cubic_splines_builds() {
        // two clamped cubic u-curves (x linear in their parameter, z bent), crossed at t = 0,
        // 1/2 and 1 by straight v-curves: crossings at common parameters on both families
        let zs = [[0.0, 2.0, -1.0, 0.0], [1.0, -2.0, 3.0, 1.0]];
        let ys = [0.0, 10.0];
        let cubic = |y: f64, z: [f64; 4]| Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: (0..4)
                .map(|i| [10.0 * f64::from(i) / 3.0, y, z[i as usize]])
                .collect(),
        };
        // the cubic's point at t (Bernstein form)
        let at = |y: f64, z: [f64; 4], t: f64| {
            let s = 1.0 - t;
            let b = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            [10.0 * t, y, (0..4).map(|i| b[i] * z[i]).sum::<f64>()]
        };
        let us: Vec<Curve> = (0..2).map(|k| cubic(ys[k], zs[k])).collect();
        let vs: Vec<Curve> = [0.0, 0.5, 1.0]
            .map(|t| line(at(ys[0], zs[0], t), at(ys[1], zs[1], t)))
            .to_vec();
        let (sheet, bound) = gordon(&us, &vs).unwrap();
        assert_eq!(sheet.faces.len(), 1);
        assert!(bound <= 1e-6, "{bound}");
    }
}
