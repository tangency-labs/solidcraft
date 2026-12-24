//! Not upstream (solidcraft#37881): the crossing of two offset surfaces beside the edge they
//! come from, solved from the edge itself.
//!
//! Two faces that meet at a small angle can have offsets that cross more than once near their
//! edge. Where the angle is a groove's, each offset is run on past its own side, and beside the
//! crossing at the edge there is one on each side of it, where one face's offset meets the
//! other's run-on (at `s = 2 θ / κ` from the edge for an angle `θ` and a curvature `κ` across
//! it). All of them meet where the angle passes through zero (a node). An intersection that
//! misses the crossing at the edge, or turns from it onto another at a node, leaves the mate
//! only curves of the wrong one, which end at the same neighbours: a wall too thick, with
//! nothing said.
//!
//! The crossing at the edge needs no search: in the plane across the edge at a point of it, it
//! is the common point of the two offsets nearest the images of that point
//! ([`SeamCrossing::solve`]). [`strays`] compares a chosen curve with it at points along the edge,
//! and [`seam_intersection`] draws it whole where the curve is another one.

use super::{distance, edgeuse_normalized_evaluate, ClassObject, OffsetBrep, OP_MATE};
use crate::blend::fillet_section::form::{hermite_knots, hermite_points_sided};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::Surface;

/// The least sine between the normals at which a crossing is solved: nearer a node, rounding
/// slides the solution along both surfaces.
const NODE_SINE: f64 = 1e-5;
/// The least sine at which a chosen curve is compared with it: nearer a node every crossing is
/// close to every other.
const TOLD_SINE: f64 = 1e-3;
/// Steps of the solution at most (it converges as Newton's).
const STEPS: usize = 30;
/// Where the solution stops moving.
const SETTLED: f64 = 1e-9;
/// Points along the edge at which a chosen curve is compared.
const COMPARED: usize = 16;
/// Spans of the edge the drawn crossing starts from.
const SPANS: usize = 32;
/// Points of the drawn crossing at most.
const STATIONS: usize = 2048;

/// How a curve chosen for an edge's offset differs from the crossing beside the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stray {
    /// It runs beside it: another crossing.
    Aside,
    /// It stops before it.
    Short,
}

/// A point of the crossing of two surfaces.
#[derive(Debug, Clone, Copy)]
struct SeamCrossing {
    point: Point3,
    uv: [Point2; 2],
    /// The crossing's unit direction, the way the edge runs.
    direction: Vec3,
    /// The UV points' rates along it.
    rates: [Vec3; 2],
    /// The sine between the normals.
    sine: f64,
    /// How far apart the two starting points were, and the farther of them from `point`.
    apart: f64,
    moved: f64,
}

/// The plane across an edge at a point of it, and the edge's point on each surface.
#[derive(Debug, Clone, Copy)]
struct Across {
    point: Point3,
    along: Vec3,
    uv: [Point2; 2],
}

/// The UV step `d` makes on the surface with the first derivatives `su` and `sv`.
fn uv_step(su: Vec3, sv: Vec3, d: Vec3) -> Option<Vec3> {
    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let m = e * g - f * f;
    let (a, b) = (d.dot(su), d.dot(sv));
    let step = Vec3::new((a * g - b * f) / m, (b * e - a * f) / m, 0.0);
    (step.x.is_finite() && step.y.is_finite()).then_some(step)
}

/// The point of `surface` at `uv` with its first derivatives.
fn frame(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Option<[Vec3; 3]>> {
    let d = surface.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    Ok(
        match (
            d.first().and_then(|r| r.first()),
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) {
            (Some(&p), Some(&su), Some(&sv)) => Some([p, su, sv]),
            _ => None,
        },
    )
}

impl SeamCrossing {
    /// The common point of `surfaces` in the plane `across`, from the UV points there: each step
    /// is the common point of that plane and the two tangent planes. `None` where it does not
    /// settle, leaves a domain, or the normals there are closer than [`NODE_SINE`].
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn solve(
        k: &Kernel,
        surfaces: [&Surface; 2],
        domains: [&Extent2d; 2],
        across: &Across,
    ) -> Result<Option<Self>> {
        let Across { point, along, uv } = *across;
        let [mut uv1, mut uv2] = uv;
        let mut start = None;
        for _ in 0..STEPS {
            let (Some([p1, su1, sv1]), Some([p2, su2, sv2])) =
                (frame(k, surfaces[0], uv1)?, frame(k, surfaces[1], uv2)?)
            else {
                return Ok(None);
            };
            let (from1, from2) = *start.get_or_insert((p1, p2));
            let (Ok(n1), Ok(n2)) = (su1.cross(sv1).unitize(), su2.cross(sv2).unitize()) else {
                return Ok(None);
            };
            let line = n1.cross(n2);
            let det = line.dot(along);
            let x = (n2.cross(along) * n1.dot(p1)
                + along.cross(n1) * n2.dot(p2)
                + line * along.dot(point))
                * (1.0 / det);
            let (Some(d1), Some(d2)) = (uv_step(su1, sv1, x - p1), uv_step(su2, sv2, x - p2))
            else {
                return Ok(None);
            };
            uv1 = Point2::new(uv1.x + d1.x, uv1.y + d1.y);
            uv2 = Point2::new(uv2.x + d2.x, uv2.y + d2.y);
            if !(domains[0].contains_point(uv1, 0.0) && domains[1].contains_point(uv2, 0.0)) {
                return Ok(None);
            }
            if distance(x, p1) > SETTLED || distance(x, p2) > SETTLED {
                continue;
            }
            let sine = line.length();
            let Ok(mut direction) = line.unitize() else {
                return Ok(None);
            };
            if sine < NODE_SINE {
                return Ok(None);
            }
            if direction.dot(along) < 0.0 {
                direction = -direction;
            }
            let (Some(r1), Some(r2)) = (uv_step(su1, sv1, direction), uv_step(su2, sv2, direction))
            else {
                return Ok(None);
            };
            return Ok(Some(Self {
                point: x,
                uv: [uv1, uv2],
                direction,
                rates: [r1, r2],
                sine,
                apart: distance(from1, from2),
                moved: distance(x, from1).max(distance(x, from2)),
            }));
        }
        Ok(None)
    }

    /// Whether it is the one beside the edge: no farther from the edge's two images than they are
    /// from each other. (Two planes at an angle `θ` meet at `1 / (2 cos(θ / 2))` of that.)
    fn beside_edge(&self, tol: f64) -> bool {
        self.moved <= self.apart + tol
    }
}

/// The plane across the edge of `uses` at the fraction `at` of the first use, with the edge's UV
/// point on each use's face, which is its image's on that face's offset.
///
/// # Errors
///
/// Those of the evaluations.
fn across_edge<O: ClassObject + Copy>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    uses: [O; 2],
    at: f64,
) -> Result<Option<Across>> {
    const BESIDE: f64 = 1.0 / 4096.0;
    let mut eval = |eu: O, t: f64, uv: bool| {
        edgeuse_normalized_evaluate(k, brep, eu, t.clamp(0.0, 1.0), uv, false, true)
    };
    let [first, second] = uses;
    let point = eval(first, at, false)?;
    let Ok(along) = (eval(first, at + BESIDE, false)? - eval(first, at - BESIDE, false)?).unitize()
    else {
        return Ok(None);
    };
    // (the other use may run the other way)
    let there = distance(eval(second, at, false)?, point);
    let back = distance(eval(second, 1.0 - at, false)?, point);
    let other = if back < there { 1.0 - at } else { at };
    let (uv1, uv2) = (eval(first, at, true)?, eval(second, other, true)?);
    Ok(Some(Across {
        point,
        along,
        uv: [Point2::new(uv1.x, uv1.y), Point2::new(uv2.x, uv2.y)],
    }))
}

/// Whether `curve` over `interval`, chosen for the offset of the edge of `uses`, is another
/// crossing of `surfaces` than the one beside the edge, or stops short of it. Only a crossing
/// solved no farther from the edge than its images are apart tells ([`SeamCrossing::beside_edge`]),
/// and a curve is off it by ten times what the tolerance `tol` moves a crossing at that angle.
///
/// # Errors
///
/// Those of the evaluations and the drops.
pub(super) fn strays<O: ClassObject + Copy>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    uses: [O; 2],
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
) -> Result<Option<Stray>> {
    let mut short = false;
    for i in 0..COMPARED {
        let at = (i as f64 + 0.5) / COMPARED as f64;
        let Some(across) = across_edge(k, brep, uses, at)? else {
            continue;
        };
        let Some(crossing) = SeamCrossing::solve(k, surfaces, domains, &across)? else {
            continue;
        };
        if crossing.sine < TOLD_SINE || !crossing.beside_edge(tol) {
            continue;
        }
        let dropped = curve.drop_point(
            k,
            interval,
            crossing.point,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success || dropped.distance <= 10.0 * (tol + tol / crossing.sine) {
            continue;
        }
        let within = 1e-6 * interval.length();
        if dropped.parameter > interval.min() + within
            && dropped.parameter < interval.max() - within
        {
            return Ok(Some(Stray::Aside));
        }
        short = true;
    }
    Ok(short.then_some(Stray::Short))
}

/// The three curves (3D, and UV on each surface) through `stations`: a cubic between each two
/// with their directions, all on the chord lengths, so that they share one parameter.
///
/// # Errors
///
/// Those of the curves' construction.
fn through(stations: &[SeamCrossing]) -> Result<[Curve; 3]> {
    let mut at = Vec::new();
    let mut length = 0.0;
    let mut last: Option<Point3> = None;
    for s in stations {
        length += last.map_or(0.0, |p| distance(p, s.point));
        last = Some(s.point);
        at.push(length);
    }
    let (knots, multiplicities) = hermite_knots(&at);
    let knots: Vec<f64> = knots
        .iter()
        .zip(&multiplicities)
        .flat_map(|(&t, &m)| core::iter::repeat_n(t, m))
        .collect();
    let curve = |dim: u64, points: Vec<Vec3>, rates: Vec<Vec3>| -> Result<Curve> {
        let points: Vec<CPoint> = hermite_points_sided(&at, &points, &rates, &rates)
            .iter()
            .map(|p| CPoint::new(p.x, p.y, if dim == 2 { NOZ } else { p.z }, NOW))
            .collect();
        Ok(Curve::from(BSplineCurve::from_data(
            dim,
            points.len().saturating_sub(1),
            knots.len().saturating_sub(1),
            3,
            &points,
            &knots,
        )?))
    };
    let flat = |p: Point2| Vec3::new(p.x, p.y, 0.0);
    Ok([
        curve(
            3,
            stations.iter().map(|s| s.point).collect(),
            stations.iter().map(|s| s.direction).collect(),
        )?,
        curve(
            2,
            stations.iter().map(|s| flat(s.uv[0])).collect(),
            stations.iter().map(|s| s.rates[0]).collect(),
        )?,
        curve(
            2,
            stations.iter().map(|s| flat(s.uv[1])).collect(),
            stations.iter().map(|s| s.rates[1]).collect(),
        )?,
    ])
}

/// How far the 3D curve through `a` and `b` ([`through`]) is from each surface at the same
/// parameter of its UV curve there, at three points between them.
///
/// # Errors
///
/// Those of the evaluations.
fn off_surfaces(
    k: &Kernel,
    surfaces: [&Surface; 2],
    a: &SeamCrossing,
    b: &SeamCrossing,
) -> Result<f64> {
    let h = distance(a.point, b.point);
    let cubic = |p0: Vec3, d0: Vec3, p1: Vec3, d1: Vec3, x: f64| {
        let y = 1.0 - x;
        p0 * (y * y * (1.0 + 2.0 * x)) + d0 * (h * x * y * y) + p1 * (x * x * (1.0 + 2.0 * y))
            - d1 * (h * x * x * y)
    };
    let flat = |p: Point2| Vec3::new(p.x, p.y, 0.0);
    let mut worst = 0.0_f64;
    for x in [0.25, 0.5, 0.75] {
        let p = cubic(a.point, a.direction, b.point, b.direction, x);
        for (((surface, uv0), uv1), (r0, r1)) in surfaces
            .iter()
            .zip(a.uv)
            .zip(b.uv)
            .zip(a.rates.iter().zip(b.rates))
        {
            let uv = cubic(flat(uv0), *r0, flat(uv1), r1, x);
            let on = surface.evaluate_point(k, Point2::new(uv.x, uv.y))?;
            worst = worst.max(distance(on, p));
        }
    }
    Ok(worst)
}

/// A stretch of the crossing drawn without a break.
#[derive(Debug)]
struct Run {
    stations: Vec<SeamCrossing>,
    length: f64,
    /// The most [`off_surfaces`] found between them.
    deviation: f64,
}

impl Run {
    fn from(first: SeamCrossing) -> Self {
        Self {
            stations: vec![first],
            length: 0.0,
            deviation: 0.0,
        }
    }

    fn reach(&mut self, next: SeamCrossing, off: f64) {
        self.length += self
            .stations
            .last()
            .map_or(0.0, |s| distance(s.point, next.point));
        self.deviation = self.deviation.max(off);
        self.stations.push(next);
    }
}

/// The longer of two stretches.
fn longer(a: Option<Run>, b: Run) -> Run {
    match a {
        Some(a) if a.length >= b.length => a,
        _ => b,
    }
}

/// The crossing of `surfaces` beside the edge of `uses`, whole and run on `beyond` past both ends
/// of the edge (or to a domain's side), as an intersection of one curve. Its three curves are
/// within `tol` of each other at the points of [`off_surfaces`], the most found given as the
/// curve's deviation: measured, not proved. Where it cannot be drawn across a node, the longest
/// stretch is given: a node past the edge's trimmed end is not reached, and a stretch that ends
/// short of one is refused by the trim. `None` where it cannot be solved along the edge.
///
/// # Errors
///
/// Those of the evaluations and of the curves' construction.
#[allow(clippy::too_many_arguments)] // the mate's own inputs
pub(super) fn seam_intersection<O: ClassObject + Copy>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    uses: [O; 2],
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    beyond: f64,
    tol: f64,
) -> Result<Option<SurfaceIntersection>> {
    let solve = |across: &Across| SeamCrossing::solve(k, surfaces, domains, across);
    // along the edge, each point with the fraction it is across
    let mut along: Vec<(f64, SeamCrossing)> = Vec::new();
    let mut ends: [Option<Across>; 2] = [None, None];
    for i in 0..=SPANS {
        let at = i as f64 / SPANS as f64;
        let Some(across) = across_edge(k, brep, uses, at)? else {
            continue;
        };
        if i == 0 {
            ends[0] = Some(across);
        } else if i == SPANS {
            ends[1] = Some(across);
        }
        if let Some(s) = solve(&across)?.filter(|s| s.beside_edge(tol)) {
            along.push((at, s));
        }
    }
    let ([Some(start), Some(end)], Some(&(_, first)), Some(&(_, last))) =
        (ends, along.first(), along.last())
    else {
        return Ok(None);
    };
    let length = distance(start.point, end.point);
    if along.len() * 2 < SPANS || length <= tol {
        return Ok(None);
    }
    // past the ends: across the edge's end tangent, each from the point before it
    let step = length / SPANS as f64;
    let past = |plane: &Across, from: SeamCrossing, way: f64| -> Result<Vec<(f64, SeamCrossing)>> {
        let mut found = Vec::new();
        let (mut h, mut out, mut uv) = (step, 0.0_f64, from.uv);
        while out < beyond && h > tol {
            let next = Across {
                point: plane.point + plane.along * (way * (out + h)),
                along: plane.along,
                uv,
            };
            match solve(&next)? {
                Some(s) if s.moved <= 4.0 * h => {
                    out += h;
                    uv = s.uv;
                    found.push((out / length, s));
                }
                _ => h *= 0.5,
            }
        }
        Ok(found)
    };
    let mut all: Vec<(f64, SeamCrossing)> = past(&start, first, -1.0)?
        .into_iter()
        .rev()
        .map(|(f, s)| (-f, s))
        .collect();
    all.append(&mut along);
    all.extend(
        past(&end, last, 1.0)?
            .into_iter()
            .map(|(f, s)| (1.0 + f, s)),
    );
    // between: halved until the curves through each two agree
    all.reverse();
    let mut ahead = all;
    let Some(mut from) = ahead.pop() else {
        return Ok(None);
    };
    let mut run = Run::from(from.1);
    let mut longest: Option<Run> = None;
    let mut made = 1_usize;
    while let Some(&to) = ahead.last() {
        k.check_cancelled(OP_MATE)?;
        let off = off_surfaces(k, surfaces, &from.1, &to.1)?;
        if off <= tol {
            run.reach(to.1, off);
            from = to;
            ahead.pop();
            continue;
        }
        made += 1;
        if made > STATIONS {
            return Ok(None);
        }
        let mut between = None;
        // (a node may lie at one of them)
        for share in [0.5, 0.375, 0.625] {
            let at = from.0 + (to.0 - from.0) * share;
            let mix = |a: Point2, b: Point2| {
                Point2::new(a.x + (b.x - a.x) * share, a.y + (b.y - a.y) * share)
            };
            let run_on = |plane: Across, past: f64| Across {
                point: plane.point + plane.along * (past * length),
                along: plane.along,
                uv: [mix(from.1.uv[0], to.1.uv[0]), mix(from.1.uv[1], to.1.uv[1])],
            };
            let solved = if at < 0.0 {
                solve(&run_on(start, at))?
            } else if at > 1.0 {
                solve(&run_on(end, at - 1.0))?
            } else {
                match across_edge(k, brep, uses, at)? {
                    Some(across) => solve(&across)?.filter(|s| s.beside_edge(tol)),
                    None => None,
                }
            };
            let chord = distance(from.1.point, to.1.point);
            if let Some(s) = solved.filter(|s| {
                distance(s.point, from.1.point) < chord && distance(s.point, to.1.point) < chord
            }) {
                between = Some((at, s));
                break;
            }
        }
        if let Some(s) = between {
            ahead.push(s);
            continue;
        }
        // a node the curves do not cross within the tolerance: the crossing ends there
        let ended = core::mem::replace(&mut run, Run::from(to.1));
        longest = Some(longer(longest, ended));
        from = to;
        ahead.pop();
    }
    let Run {
        stations,
        deviation,
        ..
    } = longer(longest, run);
    if stations.len() < 2 {
        return Ok(None);
    }
    let [c3, uv1, uv2] = through(&stations)?;
    Ok(Some(SurfaceIntersection {
        curves_3d: vec![c3],
        surface1_uv_curves: vec![Some(uv1)],
        surface2_uv_curves: vec![Some(uv2)],
        curve_types: vec![TsectCurveType::Crossing],
        deviations: vec![deviation],
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    /// Two planes through the `y` axis, each at `half` radians to the horizontal, and the plane
    /// across the edge `x = z = 0` at `y = 2`, with the edge's images `shift` off it.
    fn crossing(half: f64, shift: f64) -> Option<SeamCrossing> {
        let k = Kernel::default();
        let y = Vec3::new(0.0, 1.0, 0.0);
        let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let tilted = |s: f64| {
            let x = Vec3::new(
                crate::math::det::cos(half),
                0.0,
                s * crate::math::det::sin(half),
            );
            Surface::from(Plane::new(
                Point3::ZERO,
                x,
                y,
                crate::geom::vector2d::Vec2::new(1.0, 1.0),
                &domain,
            ))
        };
        let (a, b) = (tilted(1.0), tilted(-1.0));
        let across = Across {
            point: Point3::new(0.0, 2.0, 0.0),
            along: y,
            uv: [Point2::new(shift, 2.0), Point2::new(-shift, 2.0)],
        };
        SeamCrossing::solve(&k, [&a, &b], [&domain, &domain], &across).unwrap()
    }

    /// The crossing of two planes is found from points beside it, runs the way the edge does and
    /// is no farther from them than they are apart; planes parallel to rounding have none.
    #[test]
    fn two_planes_cross_at_their_edge() {
        let c = crossing(0.05, 0.01).unwrap();
        assert!(
            distance(c.point, Point3::new(0.0, 2.0, 0.0)) < 1e-12,
            "{c:?}"
        );
        assert!(
            distance(c.direction, Vec3::new(0.0, 1.0, 0.0)) < 1e-12,
            "{c:?}"
        );
        assert!((c.sine - crate::math::det::sin(0.1)).abs() < 1e-12, "{c:?}");
        assert!(c.beside_edge(0.0), "{c:?}");
        assert!(crossing(1e-6, 0.01).is_none());
    }

    /// Curves drawn through solved points of a straight crossing lie on both surfaces.
    #[test]
    fn a_drawn_crossing_keeps_its_length_as_parameter() {
        let c = crossing(0.05, 0.01).unwrap();
        let mut next = c;
        next.point = c.point + c.direction * 3.0;
        next.uv = c.uv.map(|p| Point2::new(p.x, p.y + 3.0));
        let [c3, uv1, _] = through(&[c, next]).unwrap();
        let k = Kernel::default();
        assert_eq!(c3.natural_interval(), uv1.natural_interval());
        let p = c3.evaluate_point(&k, 1.0).unwrap();
        assert!(distance(p, Point3::new(0.0, 3.0, 0.0)) < 1e-12, "{p:?}");
    }
}
