//! Surfaces through curve networks, each one face: the Gordon surface of u-curves crossed by
//! v-curves ([`gordon`]), as the kernel builds and certifies it (`solidcore::nurbs::gordon`),
//! and the boundary surface through curves in one or two directions ([`boundary_surface`]), the
//! kernel's curve-network surface (`solidcore::nurbs::network`). The curves are the record's
//! ([`Curve`]); a boundary curve may also be a curve through 3D points, a chain of a body's edges
//! with the faces beside them, or a point. Ops checks the counts, converts, hands the kernel its
//! tolerances and passes on its refusals.

pub use cad_geom::guide;

pub use solidcore::nurbs::network::mirror::MirrorRefusal;
pub use solidcore::nurbs::network::sources::SourceRefusal;
pub use solidcore::nurbs::network::{
    Continuity, CurveId, Family, Fitted, NetworkSides, NetworkSurfaceRefusal, SideNote,
    MAX_STRENGTH, MIN_STRENGTH,
};

use solidcore::geom::tol::{context_zone_tol_3d, SmallTopoType};
use solidcore::kernel::Kernel;
use solidcore::math::Vec3;
use solidcore::nurbs::gordon::{gordon as kernel_gordon, NetworkRefusal, MAX_CURVES, MIN_CURVES};
use solidcore::nurbs::network::{self as net, mirror, sources};
use solidcore::surface::face_surface::spline_record;
use solidcore::surface::surface::assert_valid::NET_FOLD_TESTS;
use solidcore_convert::record_surface;
use solidcore_record::brep::{Brep as Record, Curve, Surface};

use crate::curve_plane::CurvePlane;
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
        /// The tangent strength with G1 or G2: a factor on the length of the surface's tangent
        /// across the chain, 1 for the kernel's own, from [`MIN_STRENGTH`] to [`MAX_STRENGTH`]
        /// (`solidcore::nurbs::network::Condition::strength`).
        strength: f64,
    },
    /// A side collapsed to a point (a three-sided patch).
    Point([f64; 3]),
    /// A curve in a mirror plane, which the surface leaves square to it, so that its mirror image
    /// carries on from it smoothly (`solidcore::nurbs::network::mirror`).
    Mirrored {
        /// The curve: of any other kind but a point, edges with [`Continuity::G0`].
        curve: Box<BoundaryCurve>,
        /// The mirror plane, `None` for the plane the curve lies in itself.
        plane: Option<CurvePlane>,
        /// The tangent strength, as [`BoundaryCurve::Edges`] has it.
        strength: f64,
    },
}

/// The refusal of the source of the curve `at`.
fn source_refused(at: CurveId, problem: SourceRefusal) -> Error {
    Error::BoundarySource { curve: at, problem }
}

/// A record curve over a record interval, run the way `interval` runs, as the kernel's piece of
/// the curve `at` (`solidcore::nurbs::network::sources::Piece::of_record`).
fn piece(
    k: &Kernel,
    curve: &Curve,
    interval: [f64; 2],
    at: CurveId,
) -> solidcore::Result<Out<sources::Piece>> {
    let record = match solidcore_convert::curve(curve) {
        Ok(record) => record,
        Err(e) => return Ok(Err(source_refused(at, SourceRefusal::Refused(e.0)))),
    };
    Ok(sources::Piece::of_record(k, &record, interval)?.map_err(|p| source_refused(at, p)))
}

/// A refusal of the curve `at`'s source, or its value.
macro_rules! sourced {
    ($e:expr, $at:expr) => {
        match $e {
            Ok(x) => x,
            Err(problem) => return Ok(Err(source_refused($at, problem))),
        }
    };
}

/// The kernel's curve of a network for `c`.
fn net_curve<'k>(
    k: &'k Kernel,
    c: &BoundaryCurve,
    at: CurveId,
) -> solidcore::Result<Out<net::NetworkCurve<'k>>> {
    let mut condition = None;
    let curve: Box<dyn net::NetCurve + 'k> = match c {
        BoundaryCurve::Sketch(list) => {
            let mut pieces = Vec::new();
            for (curve, interval) in list {
                pieces.push(refused!(piece(k, curve, *interval, at)?));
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
        BoundaryCurve::Edges {
            pieces,
            continuity,
            strength,
        } => {
            let mut chain = Vec::new();
            let mut sides = Vec::new();
            for e in pieces {
                let p = refused!(piece(k, &e.curve, e.interval, at)?);
                if *continuity != Continuity::G0 {
                    let Some(b) = &e.beside else {
                        return Ok(Err(Error::Argument));
                    };
                    let record = match solidcore_convert::surface(&b.surface) {
                        Ok(record) => record,
                        Err(e) => {
                            let problem = SourceRefusal::FaceRefused(e.0);
                            return Ok(Err(source_refused(at, problem)));
                        }
                    };
                    let edge = refused!(piece(k, &e.curve, e.interval, at)?);
                    let side = sources::EdgeSide::of_record(k, edge, &record, b.domain, b.along)?;
                    sides.push(refused!(side.map_err(|p| source_refused(at, p))));
                }
                chain.push(p);
            }
            if *continuity != Continuity::G0 {
                let faces = sourced!(sources::EdgeFaces::new(k, sides)?, at);
                condition = Some(net::Condition {
                    continuity: *continuity,
                    face: Box::new(faces) as Box<dyn net::CrossFace + 'k>,
                    strength: *strength,
                });
            }
            Box::new(sourced!(
                sources::CurveChain::new(k, chain, sources::Measure::Sampled, false)?,
                at
            ))
        }
        BoundaryCurve::Point(p) => Box::new(net::PointCurve(Vec3::new(p[0], p[1], p[2]))),
        // its condition is set once every curve is made ([`mirrors`])
        BoundaryCurve::Mirrored { curve, .. } => {
            return match &**curve {
                BoundaryCurve::Mirrored { .. } => Ok(Err(Error::Argument)),
                BoundaryCurve::Edges { continuity, .. } if *continuity != Continuity::G0 => {
                    Ok(Err(Error::Argument))
                }
                bare => net_curve(k, bare, at),
            }
        }
    };
    Ok(Ok(net::NetworkCurve { curve, condition }))
}

/// A curve beside a mirror plane as [`mirror_direction`] reads it: points along it, and the record
/// curves it runs on, each over its interval in the order they are run; none where only the points
/// are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MirrorEdge {
    /// Points along it.
    pub points: Vec<[f64; 3]>,
    /// Its curves.
    pub pieces: Vec<(Curve, [f64; 2])>,
}

/// An edge with no such direction is an answer, not a refusal of the kernel's.
impl crate::session::Answer for std::result::Result<[f64; 3], MirrorRefusal> {}

/// The unit direction square to a mirror plane in which a surface leaves it from the edge `own`
/// (`solidcore::nurbs::network::mirror::toward`): to the side the rest of its boundary, `others`,
/// is on. With no `plane`, it is the one the edge lies in. An edge lies in a plane within `tol`
/// (mm), which its curves say over their whole length, not only at its points.
///
/// # Errors
///
/// The kernel's; within, why the edge has no such direction.
pub fn mirror_direction(
    own: &MirrorEdge,
    others: &[MirrorEdge],
    plane: Option<CurvePlane>,
    tol: f64,
) -> Result<std::result::Result<[f64; 3], MirrorRefusal>> {
    let at = CurveId {
        family: Family::U,
        index: 0,
    };
    run("network::mirror_direction", |k| {
        let k: &Kernel = k;
        let mut chains = Vec::new();
        for b in std::iter::once(own).chain(others) {
            let mut pieces = Vec::new();
            for (curve, interval) in &b.pieces {
                // a curve the kernel can't make is known by its points
                match piece(k, curve, *interval, at)? {
                    Ok(p) => pieces.push(p),
                    Err(_) => break,
                }
            }
            chains.push(if pieces.is_empty() || pieces.len() < b.pieces.len() {
                None
            } else {
                sources::CurveChain::new(k, pieces, sources::Measure::Sampled, false)?.ok()
            });
        }
        let read: Vec<mirror::Read> = std::iter::once(own)
            .chain(others)
            .zip(&chains)
            .map(|(b, chain)| mirror::Read {
                points: b
                    .points
                    .iter()
                    .map(|p| Vec3::new(p[0], p[1], p[2]))
                    .collect(),
                curve: chain.as_ref().map(|c| c as &dyn net::NetCurve),
            })
            .collect();
        let Some((own, beside)) = read.split_first() else {
            return Ok(Err(MirrorRefusal::Point));
        };
        let beside = [beside.iter().collect::<Vec<_>>()];
        Ok(mirror::toward(own, &beside, plane.map(mirror_plane), tol).map(|m| [m.x, m.y, m.z]))
    })
}

/// A plane of the record as the kernel's mirror plane.
fn mirror_plane(p: CurvePlane) -> mirror::MirrorPlane {
    let vec = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    mirror::MirrorPlane {
        origin: vec(p.origin),
        normal: vec(p.normal),
    }
}

/// The curves of `list` that lie in a mirror plane, as the kernel takes them.
fn mirrors(family: Family, list: &[BoundaryCurve]) -> impl Iterator<Item = mirror::Mirrored> + '_ {
    list.iter().enumerate().filter_map(move |(index, c)| {
        let BoundaryCurve::Mirrored {
            plane, strength, ..
        } = c
        else {
            return None;
        };
        Some(mirror::Mirrored {
            curve: CurveId { family, index },
            plane: plane.map(mirror_plane),
            strength: *strength,
        })
    })
}

/// The surface Boundary Surface builds through the curves `u` and the cross curves `v` (possibly
/// none): the kernel's curve-network surface (`solidcore::nurbs::network`), curves crossing
/// within `cross` and fitted within `fit` (mm). Ops converts the curves and faces and passes on
/// the kernel's refusals.
///
/// # Errors
/// [`Error::Boundary`] for a network the kernel refuses ([`NetworkSurfaceRefusal`]);
/// [`Error::BoundarySource`] for a curve, an interval or a face it cannot make, naming the curve
/// ([`SourceRefusal`]); [`Error::Argument`] for a G1 or G2 edge with no face beside it, or a
/// curve in a mirror plane that has another condition too; the kernel's status.
pub fn boundary_surface(
    u: &[BoundaryCurve],
    v: &[BoundaryCurve],
    cross: f64,
    fit: f64,
) -> Result<Surface> {
    boundary_surface_with_sides(u, v, cross, fit).map(|(s, _)| s)
}

/// [`boundary_surface`] with the curves the kernel placed at the surface's sides, and whether it
/// is closed round, one way or both ([`NetworkSides`]): the curves a caller proves the sides on, as the kernel
/// ordered them, so that caller and kernel agree on which curves are rings.
///
/// # Errors
/// As [`boundary_surface`].
pub fn boundary_surface_with_sides(
    u: &[BoundaryCurve],
    v: &[BoundaryCurve],
    cross: f64,
    fit: f64,
) -> Result<(Surface, NetworkSides)> {
    boundary_surface_noted(u, v, cross, fit).map(|(s, sides, _)| (s, sides))
}

/// [`boundary_surface_with_sides`] with what the kernel says of the conditioned sides
/// ([`SideNote`]): a tangent shortened because the full one turned the surface back over itself,
/// or a surface that turns back whatever its length.
///
/// # Errors
/// As [`boundary_surface`].
pub fn boundary_surface_noted(
    u: &[BoundaryCurve],
    v: &[BoundaryCurve],
    cross: f64,
    fit: f64,
) -> Result<(Surface, NetworkSides, Vec<SideNote>)> {
    run("network::boundary_surface", |k| {
        let k: &Kernel = k;
        let mut nets = [Vec::new(), Vec::new()];
        for (slot, (family, list)) in nets.iter_mut().zip([(Family::U, u), (Family::V, v)]) {
            for (index, c) in list.iter().enumerate() {
                slot.push(refused!(net_curve(k, c, CurveId { family, index })?));
            }
        }
        let [mut nu, mut nv] = nets;
        let mirrored: Vec<_> = mirrors(Family::U, u).chain(mirrors(Family::V, v)).collect();
        if let Err(r) = mirror::set_conditions(&mut nu, &mut nv, &mirrored, fit) {
            return Ok(Err(Error::Boundary(r)));
        }
        match net::network_surface_noted(
            k,
            nu,
            nv,
            net::Tolerances { cross, fit },
            &NET_FOLD_TESTS,
        )? {
            Ok((s, sides, notes)) => Ok(record_surface(spline_record(&s)?)
                .map(|record| (record, sides, notes))
                .map_err(|e| Error::Record(e.0.to_owned()))),
            Err(r) => Ok(Err(Error::Boundary(r))),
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

    /// The points of a record surface on an `n` × `n` grid of its domain.
    fn grid(s: &Surface, n: usize) -> Vec<Vec3> {
        let Surface::Spline {
            u_knots, v_knots, ..
        } = s
        else {
            panic!("not a spline: {s:?}");
        };
        let eval = SurfaceEval::new(&solidcore_convert::surface(s).unwrap()).unwrap();
        let (u0, u1) = (u_knots[0], *u_knots.last().unwrap());
        let (v0, v1) = (v_knots[0], *v_knots.last().unwrap());
        let mut out = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                let (a, b) = (i as f64 / n as f64, j as f64 / n as f64);
                out.push(
                    eval.point([u0 + a * (u1 - u0), v0 + b * (v1 - v0)])
                        .unwrap(),
                );
            }
        }
        out
    }

    fn points(a: [f64; 3], b: [f64; 3]) -> BoundaryCurve {
        BoundaryCurve::Points(vec![a, b])
    }

    fn edges(pieces: Vec<EdgePiece>, continuity: Continuity) -> BoundaryCurve {
        BoundaryCurve::Edges {
            pieces,
            continuity,
            strength: 1.0,
        }
    }

    fn edge(curve: Curve, interval: [f64; 2], beside: Option<Beside>) -> EdgePiece {
        EdgePiece {
            curve,
            interval,
            beside,
        }
    }

    const U0: CurveId = CurveId {
        family: Family::U,
        index: 0,
    };

    /// A loft between two parallel lines is the plane strip between them, z = y / 2.
    #[test]
    fn a_boundary_surface_lofts_two_lines() {
        let s = boundary_surface(
            &[
                points([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
                points([0.0, 10.0, 5.0], [10.0, 10.0, 5.0]),
            ],
            &[],
            0.01,
            1e-4,
        )
        .unwrap();
        for p in grid(&s, 8) {
            assert!((p.z - p.y / 2.0).abs() < 1e-9, "{p:?}");
            assert!((-1e-9..=10.0 + 1e-9).contains(&p.x), "{p:?}");
        }
    }

    /// The kernel's sides pass through: a loft of two lines is open, its sides the two lines and
    /// no curve across; a loft of rings of points round the z-axis at z = 0, 10 and 20 (each 64
    /// points of the circle of radius 10, its last point its first again) closes round, the
    /// tube's ends the first and last ring.
    #[test]
    fn the_sides_the_kernel_placed_pass_through() {
        let (_, open) = boundary_surface_with_sides(
            &[
                points([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
                points([0.0, 10.0, 5.0], [10.0, 10.0, 5.0]),
            ],
            &[],
            0.01,
            1e-4,
        )
        .unwrap();
        let u = |index: usize| CurveId {
            family: Family::U,
            index,
        };
        assert_eq!(
            open,
            NetworkSides {
                closed: [false; 2],
                widest: None,
                u_ends: [u(0), u(1)],
                v_ends: None
            }
        );
        let ring = |z: f64| {
            BoundaryCurve::Points(
                (0..=64)
                    .map(|k| {
                        let a = std::f64::consts::TAU * f64::from(k) / 64.0;
                        [10.0 * a.cos(), 10.0 * a.sin(), z]
                    })
                    .collect(),
            )
        };
        let (_, tube) =
            boundary_surface_with_sides(&[ring(0.0), ring(10.0), ring(20.0)], &[], 0.01, 1e-4)
                .unwrap();
        assert_eq!(
            tube,
            NetworkSides {
                closed: [true, false],
                widest: None,
                u_ends: [u(0), u(2)],
                v_ends: None
            }
        );
    }

    /// A network whose last cross curve passes 2 mm above the last curve is refused as the
    /// kernel names it; a G1 chain of edges with no face beside it is an argument error.
    #[test]
    fn boundary_surfaces_are_refused() {
        let miss = boundary_surface(
            &[
                points([0.0; 3], [10.0, 0.0, 0.0]),
                points([0.0, 10.0, 0.0], [10.0, 10.0, 0.0]),
            ],
            &[
                points([0.0; 3], [0.0, 10.0, 0.0]),
                points([10.0, 0.0, 2.0], [10.0, 10.0, 2.0]),
            ],
            0.01,
            1e-4,
        );
        assert!(
            matches!(
                miss,
                Err(Error::Boundary(NetworkSurfaceRefusal::Miss { .. }))
            ),
            "{miss:?}"
        );
        let bare = edges(
            vec![edge(line([0.0; 3], [10.0, 0.0, 0.0]), [0.0, 1.0], None)],
            Continuity::G1,
        );
        let far = points([0.0, 10.0, 5.0], [10.0, 10.0, 5.0]);
        assert_eq!(
            boundary_surface(&[bare, far], &[], 0.01, 1e-4),
            Err(Error::Argument)
        );
    }

    /// A G1 edge's tangent strength reaches the kernel (#24168): the edge along x on the plane
    /// z = 0 (the face on y < 0, its loop running the edge against the chain), the far line at
    /// (y, z) = (10, 5). Across two curves the section is the quadratic with the edge's value
    /// and tangent and the far line's value; the tangent is `σ` times the step's length along
    /// +y, `σ √125`, so at mid-section `y = σ √125 / 4 + 10 / 4` (and `z = 5 / 4`). Lines and a
    /// constant tangent lie in the fitting space: exact to rounding. A strength out of range is
    /// the kernel's refusal, passed on.
    #[test]
    fn a_tangent_strength_reaches_the_kernel() {
        let plane = Beside {
            surface: Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[0.0, 10.0], [-10.0, 0.0]],
            along: false,
        };
        let edge = |strength: f64| BoundaryCurve::Edges {
            pieces: vec![edge(
                line([0.0; 3], [10.0, 0.0, 0.0]),
                [0.0, 1.0],
                Some(plane.clone()),
            )],
            continuity: Continuity::G1,
            strength,
        };
        let far = || points([0.0, 10.0, 5.0], [10.0, 10.0, 5.0]);
        for sigma in [0.5, 1.0, 2.0] {
            let s = boundary_surface(&[edge(sigma), far()], &[], 0.01, 1e-4).unwrap();
            let mid = grid(&s, 2)[4];
            let want = sigma * 125.0_f64.sqrt() / 4.0 + 2.5;
            assert!(
                (mid.y - want).abs() < 1e-9 && (mid.z - 1.25).abs() < 1e-9,
                "σ = {sigma}: {mid:?}, want y = {want}"
            );
        }
        let r = boundary_surface(&[edge(5.0), far()], &[], 0.01, 1e-4);
        assert_eq!(
            r,
            Err(Error::Boundary(NetworkSurfaceRefusal::StrengthOutOfRange {
                curve: U0,
                strength: 5.0
            }))
        );
    }

    /// An edge whose curve is a traced intersection (the line where z = 0 and x = y meet,
    /// traced from a leader 0.001 off it) builds as a curve inside a loft: the surface is the
    /// plane x = y through it and the lines either side.
    #[test]
    fn an_edge_on_a_traced_intersection_builds() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let traced = Curve::SurfaceIntersection {
            surfaces: [
                Box::new(Surface::Plane {
                    origin: [0.0; 3],
                    u_axis: [1.0, 0.0, 0.0],
                    v_axis: [0.0, 1.0, 0.0],
                }),
                Box::new(Surface::Plane {
                    origin: [0.0; 3],
                    u_axis: [h, h, 0.0],
                    v_axis: [0.0, 0.0, 1.0],
                }),
            ],
            leader: Box::new(Curve::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[0.0, 0.001, 0.0], [10.0, 10.001, 0.0]],
            }),
            tolerance: 1e-6,
        };
        let s = boundary_surface(
            &[
                points([0.0, 0.0, -5.0], [10.0, 10.0, -5.0]),
                edges(vec![edge(traced, [0.0, 1.0], None)], Continuity::G0),
                points([0.0, 0.0, 5.0], [10.0, 10.0, 5.0]),
            ],
            &[],
            0.01,
            1e-4,
        )
        .unwrap();
        for p in grid(&s, 8) {
            assert!((p.x - p.y).abs() < 1e-6, "{p:?}");
        }
    }

    /// An edge's interval that is not finite is refused as an edge that cannot be evaluated,
    /// a curve or a face beside an edge the kernel cannot make is refused naming the curve, and
    /// a chain of more edges than a sketch chain may have (1001) builds.
    #[test]
    fn edge_chains_name_what_the_kernel_refuses() {
        let far = || points([0.0, 10.0, 5.0], [10.0, 10.0, 5.0]);
        let source = |problem| Err(Error::BoundarySource { curve: U0, problem });
        for interval in [[f64::NAN, 1.0], [0.0, f64::NAN]] {
            let nan = edges(
                vec![edge(line([0.0; 3], [10.0, 0.0, 0.0]), interval, None)],
                Continuity::G0,
            );
            assert_eq!(
                boundary_surface(&[nan, far()], &[], 0.01, 1e-4),
                source(SourceRefusal::NotEvaluated)
            );
        }
        // a spline with two knots too few for its points
        let bad = Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0; 3], [5.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        };
        let r = boundary_surface(
            &[
                edges(vec![edge(bad, [0.0, 1.0], None)], Continuity::G0),
                far(),
            ],
            &[],
            0.01,
            1e-4,
        );
        assert!(
            matches!(
                r,
                Err(Error::BoundarySource {
                    curve: U0,
                    problem: SourceRefusal::Refused(_)
                })
            ),
            "{r:?}"
        );
        // a plane whose axes are not square: read as its bilinear spline (the same plane), the
        // edge's face no longer refused, so the surface builds
        let skew = Beside {
            surface: Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [1.0, 1.0, 0.0],
            },
            domain: [[0.0, 10.0], [-10.0, 0.0]],
            along: false,
        };
        let r = boundary_surface(
            &[
                edges(
                    vec![edge(
                        line([0.0; 3], [10.0, 0.0, 0.0]),
                        [0.0, 1.0],
                        Some(skew),
                    )],
                    Continuity::G1,
                ),
                far(),
            ],
            &[],
            0.01,
            1e-4,
        );
        assert!(r.is_ok(), "{r:?}");
        let n = sources::MAX_CHAIN_CURVES + 1;
        let step = 10.0 / n as f64;
        let many = (0..n)
            .map(|i| {
                let x = i as f64 * step;
                edge(line([x, 0.0, 0.0], [x + step, 0.0, 0.0]), [0.0, 1.0], None)
            })
            .collect();
        let s = boundary_surface(&[edges(many, Continuity::G0), far()], &[], 0.01, 1e-4).unwrap();
        for p in grid(&s, 8) {
            assert!((p.z - p.y / 2.0).abs() < 1e-6, "{p:?}");
        }
    }

    /// A spline in the plane x = 0 but for a bump of 4e-6 of its length, which no reading at a few
    /// hundred points along it meets (#40202): its control point 4 is 0.1 off the plane, and with
    /// five even knots under it the cubic peaks at 2/3 of that. It lies in no plane, given or found.
    #[test]
    fn a_narrow_bump_off_the_mirror_plane_is_seen() {
        let inner = (0..5).map(|i| 0.501_733 + 1e-6 * f64::from(i));
        let knots: Vec<f64> = [0.0; 4].into_iter().chain(inner).chain([1.0; 4]).collect();
        let spline = |bump: f64| {
            let points = (0..9).map(|i| {
                let t = knots.iter().skip(i + 1).take(3).sum::<f64>() / 3.0;
                let x = if i == 4 { bump } else { 0.0 };
                [x, 30.0 * t, 8.0 * t * (1.0 - t)]
            });
            Curve::Spline {
                points: points.collect(),
                knots: knots.clone(),
            }
        };
        // The points a caller reads miss the bump: they are those of the spline without it.
        let points: Vec<[f64; 3]> = (0..=256)
            .map(|i| {
                let t = f64::from(i) / 256.0;
                [0.0, 30.0 * t, 8.0 * t * (1.0 - t)]
            })
            .collect();
        let others = [MirrorEdge {
            points: vec![[15.0, 0.0, 0.0], [15.0, 30.0, 0.0]],
            pieces: Vec::new(),
        }];
        let plane = CurvePlane {
            origin: [0.0; 3],
            normal: [1.0, 0.0, 0.0],
        };
        for given in [Some(plane), None] {
            let of = |bump: f64| {
                let own = MirrorEdge {
                    points: points.clone(),
                    pieces: vec![(spline(bump), [0.0, 1.0])],
                };
                mirror_direction(&own, &others, given, 1e-4).unwrap()
            };
            let flat = of(0.0).unwrap();
            assert!((flat[0] - 1.0).abs() < 1e-9, "{flat:?}");
            let off = match of(0.1) {
                Err(MirrorRefusal::OffPlane { off } | MirrorRefusal::NotPlanar { off }) => off,
                other => panic!("{other:?}"),
            };
            assert!((off - 0.2 / 3.0).abs() < 1e-6, "{off}");
        }
    }
}
