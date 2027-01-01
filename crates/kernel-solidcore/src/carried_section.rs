//! A section swept along a long smooth path of many lines and arcs as a solid of few faces
//! ([`sweep_smooth`]): one B-spline face for each side of the section along the whole path, and a
//! plane at each end, where the sweep piece by piece ([`crate::sweep`]) makes a face for each side
//! of each piece, hundreds along a spline's arcs, sews them and proves them.
//!
//! The sides are the section's rails ([`cad_geom::carried`]): cubic along the path, within a given
//! tolerance of where the section goes, and the section's own line or arc exactly across it. The
//! record is put together here from them, with every edge's exact pcurve; nothing is swept, sewn or
//! intersected, so it costs what its few faces do to write down and check. The body is that record,
//! checked as every record is (structure, and that its geometry agrees with its topology); the
//! kernel's own form of it is made when an operation first needs it.

pub use cad_geom::carried::PathEnd;
use cad_geom::carried::{Station, rail, rail_knots, stations};
use cad_geom::det::DetMath;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface, VERSION, Vertex};
use solidcore_record::{Plane, Region2, Seg2, Vec2};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::{KernelError, PathSeg, Result};

/// The record's tolerances, mm: its points, curves and faces agree to rounding.
const TOLERANCE: f64 = 1e-6;

/// One side of the section as a NURBS curve in its plane: its control points with their weights, on
/// its knots, from 0 to `end`.
struct Side {
    controls: Vec<(Vec2, f64)>,
    knots: Vec<f64>,
    end: f64,
    round: bool,
}

impl Side {
    /// One Bézier piece through `controls` (with their weights, where `round`).
    fn bezier(controls: Vec<(Vec2, f64)>, round: bool) -> Side {
        let n = controls.len();
        Side { controls, knots: [vec![0.0; n], vec![1.0; n]].concat(), end: 1.0, round }
    }

    /// A segment as it is: an arc as rational quadratics of a quarter turn at most, a line, a conic or
    /// a Bézier piece, weighted or not, on its own points.
    fn of(seg: &Seg2) -> Option<Side> {
        match *seg {
            Seg2::Line { a, b } => Some(Side { controls: vec![(a, 1.0), (b, 1.0)], knots: vec![0.0, 0.0, 1.0, 1.0], end: 1.0, round: false }),
            Seg2::Arc { center, radius, start, sweep } => {
                let n = (sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0);
                let half = sweep / n / 2.0;
                let w = half.det_cos();
                let on = |angle: f64, r: f64| center + Vec2::from_angle(angle) * r;
                let mut controls = vec![(seg.start(), 1.0)];
                let mut knots = vec![0.0; 3];
                for i in 1..=n as usize {
                    let end = start + 2.0 * half * i as f64;
                    controls.push((on(end - half, radius / w), w));
                    controls.push((if i == n as usize { seg.end() } else { on(end, radius) }, 1.0));
                    knots.extend([i as f64; 2]);
                }
                knots.push(n);
                Some(Side { controls, knots, end: n, round: true })
            }
            Seg2::Conic { a, apex, b, w } => Some(Side::bezier(vec![(a, 1.0), (apex, w), (b, 1.0)], true)),
            Seg2::Cubic { p0, p1, p2, p3 } => Some(Side::bezier([p0, p1, p2, p3].map(|p| (p, 1.0)).to_vec(), false)),
            Seg2::Bezier { n, p } => Some(Side::bezier(p.get(..=usize::from(n))?.iter().map(|q| (*q, 1.0)).collect(), false)),
            Seg2::Rational { n, p, w } => {
                let (p, w) = (p.get(..=usize::from(n))?, w.get(..=usize::from(n))?);
                Some(Side::bezier(p.iter().copied().zip(w.iter().copied()).collect(), true))
            }
        }
    }

    /// The side in space at station `at`.
    fn edge(&self, at: &Station) -> Curve {
        let points = self.controls.iter().map(|(q, w)| (at.point(*q), *w));
        if self.round {
            Curve::RationalSpline { knots: self.knots.clone(), homogeneous: points.map(|(p, w)| [p.x * w, p.y * w, p.z * w, w]).collect() }
        } else {
            Curve::Spline { knots: self.knots.clone(), points: points.map(|(p, _)| p.into()).collect() }
        }
    }

    /// The side on a plane with the section's axes, at `size` of its whole size.
    fn flat(&self, size: f64) -> Curve2 {
        if self.round {
            let homogeneous = self.controls.iter().map(|(q, w)| [q.x * size * w, q.y * size * w, *w]).collect();
            Curve2::RationalSpline { knots: self.knots.clone(), homogeneous }
        } else {
            Curve2::Spline { knots: self.knots.clone(), points: self.controls.iter().map(|(q, _)| [q.x * size, q.y * size]).collect() }
        }
    }

    /// The face the side sweeps through the stations `along`.
    fn wall(&self, along: &[Station]) -> Surface {
        let rails = self.controls.iter().map(|(q, w)| (rail(along, *q), *w));
        let (u_knots, v_knots) = (self.knots.clone(), rail_knots(along));
        if self.round {
            let homogeneous = rails.map(|(r, w)| r.iter().map(|p| [p.x * w, p.y * w, p.z * w, w]).collect()).collect();
            Surface::RationalSpline { u_knots, v_knots, homogeneous }
        } else {
            Surface::Spline { u_knots, v_knots, points: rails.map(|(r, _)| r.into_iter().map(Into::into).collect()).collect() }
        }
    }
}

/// The straight pcurve from `a` to `b` over the interval `[from, to]`.
fn straight([from, to]: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Curve2 {
    Curve2::Spline { knots: vec![from, from, to, to], points: vec![a, b] }
}

/// `region`, on `plane` at the start of `path` and square to it, swept along `path` (lines and arcs
/// each running on smoothly from the one before), turning with it: one face for each side of the
/// region, within `tolerance` (mm) of the exact sweep, and a plane at each end. Each of `ends` may
/// shrink toward the path over a length of it ([`PathEnd`]), to a tip a few hundredths of the region's
/// size; where one shrinks straight, the crease there parts each side's face in two. Round a path that
/// closes smoothly there are no ends: each side is two faces, and where the path leaves its plane
/// the turn the section would come back with is taken back evenly along it.
///
/// `None` where the section or the path is not one this sweeps: a region with holes; a closed path with a shaped end, one shorter than its ends, with a corner, another curve, an arc tighter than the region
/// reaches toward its axis, or a bend the tolerance cannot be held round.
///
/// # Errors
/// [`KernelError::Failed`] for a record that does not check.
pub fn sweep_smooth(plane: &Plane, region: &Region2, path: &[PathSeg], tolerance: f64, ends: [PathEnd; 2]) -> Result<Option<Body>> {
    let _span = solidcraft_profile::span("kernel", "sweep_smooth");
    let outer = region.outer.ccw();
    let Some(sides) = outer.segs.iter().map(Side::of).collect::<Option<Vec<Side>>>() else { return Ok(None) };
    if !region.holes.is_empty() || sides.len() < 2 {
        return Ok(None);
    }
    // each side's start and middle: an arc reaches further than its ends, and a cubic may on either side of its middle
    let read = |s: &Seg2| -> Vec<Vec2> {
        let steps = match *s {
            // its control points, whose hull holds it: weights can crowd the curve between any steps
            Seg2::Rational { n, p, .. } => return p.iter().take(usize::from(n)).copied().collect(),
            Seg2::Cubic { .. } | Seg2::Bezier { .. } => 16,
            Seg2::Line { .. } | Seg2::Arc { .. } | Seg2::Conic { .. } => 2,
        };
        (0..steps).map(|k| s.point_at(f64::from(k) / f64::from(steps))).collect()
    };
    let points: Vec<Vec2> = outer.segs.iter().flat_map(read).collect();
    let Some(along) = stations(path, plane.x, plane.y, &points, tolerance, ends) else { return Ok(None) };
    let record = record(&sides, &along.stretches, along.closed)?;
    Body::from_record(record).map(Some)
}

/// The record of `sides` along `stretches`, each through its stations.
fn record(sides: &[Side], stretches: &[Vec<Station>], closed: bool) -> Result<Brep> {
    let bad = |e: &dyn std::fmt::Display| KernelError::Failed(format!("smooth sweep: {e}"));
    let index = |i: usize| u32::try_from(i).map_err(|_| bad(&"too many items"));
    let n = sides.len();
    // The rings of edges: where each stretch starts, and at the path's end (which a closed path's
    // start is). A stretch of walls runs from each ring to the next.
    let mut rings: Vec<&Station> = stretches.iter().filter_map(|at| at.first()).collect();
    if !closed {
        rings.extend(stretches.last().and_then(|at| at.last()));
    }
    let mut vertices = Vec::with_capacity(rings.len() * n);
    let mut edges = Vec::new();
    let edge = |curve: Curve, interval: [f64; 2], a: usize, b: usize| -> Result<Edge> {
        Ok(Edge { curve, nurbs: None, interval, vertices: [index(a)?, index(b)?], tolerance: TOLERANCE, uses: Vec::new() })
    };
    for (r, station) in rings.iter().enumerate() {
        for (i, side) in sides.iter().enumerate() {
            let (corner, _) = side.controls.first().ok_or_else(|| bad(&"a side with no points"))?;
            vertices.push(Vertex { point: station.point(*corner).into(), tolerance: TOLERANCE });
            edges.push(edge(side.edge(station), [0.0, side.end], r * n + i, r * n + (i + 1) % n)?);
        }
    }
    let mut faces = Vec::new();
    let mut outward = Vec::new();
    for (k, along) in stretches.iter().enumerate() {
        let (from, to) = (k, (k + 1) % rings.len().max(1));
        let knots = rail_knots(along);
        let (Some(&low), Some(&high)) = (knots.first(), knots.last()) else { return Err(bad(&"no stations")) };
        // the edges along the path: where side i starts
        let rail_at = |i: usize| rings.len() * n + k * n + i % n;
        for (i, side) in sides.iter().enumerate() {
            let (corner, _) = side.controls.first().ok_or_else(|| bad(&"a side with no points"))?;
            let points = rail(along, *corner).into_iter().map(Into::into).collect();
            edges.push(edge(Curve::Spline { knots: knots.clone(), points }, [low, high], from * n + i, to * n + i)?);
            // seen from outside, u runs round the section and v along the path: along the first
            // ring, up the next side's rail, back along the second ring, down this side's
            let across = |v: f64| straight([0.0, side.end], [0.0, v], [side.end, v]);
            let up = |u: f64| straight([low, high], [u, low], [u, high]);
            let uses = [
                (from * n + i, true, across(low)),
                (rail_at(i + 1), true, up(side.end)),
                (to * n + i, false, across(high)),
                (rail_at(i), false, up(0.0)),
            ];
            let uses = uses.into_iter().map(|(e, forward, pcurve)| Ok(OrientedEdge { edge: index(e)?, forward, pcurve: pcurve.into() }));
            faces.push(Face {
                surface: side.wall(along),
                nurbs: None,
                domain: [[0.0, side.end], [low, high]],
                loops: vec![Loop::Edges { edges: uses.collect::<Result<_>>()? }],
            });
            outward.push(true);
        }
    }
    if !closed {
        let controls = || sides.iter().flat_map(|s| s.controls.iter().map(|(q, _)| *q));
        let reach = |of: fn(Vec2) -> f64| {
            let (low, high) = controls().map(of).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
            [low - TOLERANCE, high + TOLERANCE]
        };
        let domain = [reach(|q| q.x), reach(|q| q.y)];
        // the section's plane looks along the path: out of the body at its end, into it at its start
        let end = rings.len().saturating_sub(1);
        for (r, station) in rings.iter().enumerate().filter(|(r, _)| [0, end].contains(r)) {
            let uses = sides
                .iter()
                .enumerate()
                .map(|(i, side)| Ok(OrientedEdge { edge: index(r * n + i)?, forward: true, pcurve: side.flat(station.size).into() }));
            faces.push(Face {
                surface: Surface::Plane { origin: station.origin.into(), u_axis: station.x.into(), v_axis: station.y.into() },
                nurbs: None,
                domain,
                loops: vec![Loop::Edges { edges: uses.collect::<Result<_>>()? }],
            });
            outward.push(r == end);
        }
    }
    let used = outward.iter().enumerate().map(|(f, forward)| Ok(OrientedFace { face: index(f)?, forward: *forward }));
    let loose = Brep {
        version: VERSION,
        tolerance: TOLERANCE,
        regions: vec![Region { shells: vec![0], void: false }; 2],
        shells: vec![Shell::Faces { faces: used.collect::<Result<_>>()?, wires: Vec::new() }],
        faces,
        edges,
        vertices,
    };
    let record = loose.canonical().map_err(|e| bad(&e))?.brep;
    solidcore_ops::record_check::agreement(&record).map_err(|e| bad(&e))?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SmlibCheck, validity};
    use solidcore_record::{Loop2, Vec3};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    const SQUARE: [PathEnd; 2] = [PathEnd::Square; 2];

    /// Legs 6 and 6 from the path, its long side bulged out by an arc (`round`) or straight.
    fn section(round: bool) -> Region2 {
        let [a, b, c] = [Vec2::new(0.0, 0.0), Vec2::new(6.0, 0.0), Vec2::new(0.0, 6.0)];
        let face = if round {
            // a quarter circle of radius 6 about the corner
            Seg2::Arc { center: a, radius: 6.0, start: 0.0, sweep: FRAC_PI_2 }
        } else {
            Seg2::Line { a: b, b: c }
        };
        Region2 { outer: Loop2 { segs: vec![Seg2::Line { a, b }, face, Seg2::Line { a: c, b: a }] }, holes: Vec::new() }
    }

    fn checked(body: &Body, faces: usize, what: &str) -> f64 {
        let v = validity(body);
        assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
        assert_eq!(body.record().faces.len(), faces, "{what}");
        body.volume_at(1e-9).unwrap()
    }

    /// A line, a quarter arc and a line: five faces, the volume Pappus gives to a thousandth, for a
    /// straight face and a round one; round a whole circle, two faces a side and no ends. The
    /// region drawn clockwise is the same body.
    #[test]
    fn a_smooth_path_s_solid_has_a_face_a_side() {
        let v = Vec3::new;
        let path = [
            PathSeg::Line { a: v(0.0, 0.0, 0.0), b: v(50.0, 0.0, 0.0) },
            PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: v(50.0, 50.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 },
            PathSeg::Line { a: v(100.0, 50.0, 0.0), b: v(100.0, 100.0, 0.0) },
        ];
        let start = Plane { origin: v(0.0, 0.0, 0.0), x: v(0.0, 1.0, 0.0), y: v(0.0, 0.0, 1.0) };
        let circle = [PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: Vec3::ZERO, axis: v(0.0, 0.0, 1.0), angle: TAU }];
        let at_circle = Plane { origin: v(50.0, 0.0, 0.0), x: v(-1.0, 0.0, 0.0), y: v(0.0, 0.0, 1.0) };
        for round in [false, true] {
            let region = section(round);
            // the area, and how far its centroid stands toward the bends' centre
            let (area, in_by) = if round { (9.0 * PI, 8.0 / PI) } else { (18.0, 2.0) };
            let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-3 * want, "{what}: {got} for {want}");
            let body = sweep_smooth(&start, &region, &path, 5e-3, SQUARE).unwrap().expect("a smooth path");
            near(checked(&body, 5, "open"), area * (100.0 + (50.0 - in_by) * FRAC_PI_2), "open");
            let backwards = Region2 { outer: Loop2 { segs: region.outer.segs.iter().rev().map(|s| s.reversed()).collect() }, holes: Vec::new() };
            let again = sweep_smooth(&start, &backwards, &path, 5e-3, SQUARE).unwrap().expect("a smooth path");
            near(checked(&again, 5, "clockwise"), area * (100.0 + (50.0 - in_by) * FRAC_PI_2), "clockwise");
            let ring = sweep_smooth(&at_circle, &region, &circle, 5e-3, SQUARE).unwrap().expect("a smooth ring");
            near(checked(&ring, 6, "ring"), area * (50.0 - in_by) * TAU, "ring");
        }
        // both ends shrinking, straight and rounded, down a line: the section's area by the square of
        // its size along each end (a third, and two thirds, of the end's length but for the tip)
        let line = [PathSeg::Line { a: v(0.0, 0.0, 0.0), b: v(50.0, 0.0, 0.0) }];
        let ends = [PathEnd::Taper(6.0), PathEnd::Round(6.0)];
        let shaped = sweep_smooth(&start, &section(false), &line, 1e-3, ends).unwrap().expect("shaped ends");
        let got = checked(&shaped, 8, "shaped ends");
        let want = 18.0 * (50.0 - 12.0 + 6.0 / 3.0 + 6.0 * 2.0 / 3.0);
        assert!((got - want).abs() < 0.01 * want, "shaped ends: {got} for {want}");
        assert!(sweep_smooth(&at_circle, &section(false), &circle, 5e-3, ends).unwrap().is_none(), "a ring has no ends");
        // a quarter of an ellipse 6 by 4 (a conic side), rounded at both ends over 6 mm, each stopped
        // just short of nothing: 6 pi of area, two thirds of each end's length kept
        let [o, a, b] = [Vec2::new(0.0, 0.0), Vec2::new(6.0, 0.0), Vec2::new(0.0, 4.0)];
        let face = Seg2::Conic { a, apex: Vec2::new(6.0, 4.0), b, w: std::f64::consts::FRAC_1_SQRT_2 };
        let oval = Region2 { outer: Loop2 { segs: vec![Seg2::Line { a: o, b: a }, face, Seg2::Line { a: b, b: o }] }, holes: Vec::new() };
        let (off, end) = PathEnd::Round(6.0).stopped();
        let within = [PathSeg::Line { a: v(off, 0.0, 0.0), b: v(50.0 - off, 0.0, 0.0) }];
        let shaped = sweep_smooth(&start, &oval, &within, 1e-3, [end; 2]).unwrap().expect("a conic side");
        let (got, want) = (checked(&shaped, 5, "a conic side"), 6.0 * PI * (50.0 - 2.0 * 6.0 / 3.0));
        assert!((got - want).abs() < 1e-3 * want, "a conic side: {got} for {want}");
        // the same quarter raised to degree 3, as a weighted spline's piece has it: the same solid
        let k = std::f64::consts::SQRT_2; // twice the conic's weight
        let mut p = [Vec2::new(0.0, 0.0); solidcore_record::MAX_BEZIER_CTRL];
        let mut w = [1.0; solidcore_record::MAX_BEZIER_CTRL];
        p[..4].copy_from_slice(&[a, Vec2::new(6.0, 4.0 * k / (1.0 + k)), Vec2::new(6.0 * k / (1.0 + k), 4.0), b]);
        w[..4].copy_from_slice(&[1.0, (1.0 + k) / 3.0, (1.0 + k) / 3.0, 1.0]);
        let raised = Seg2::Rational { n: 3, p, w };
        let oval = Region2 { outer: Loop2 { segs: vec![Seg2::Line { a: o, b: a }, raised, Seg2::Line { a: b, b: o }] }, holes: Vec::new() };
        let shaped = sweep_smooth(&start, &oval, &within, 1e-3, [end; 2]).unwrap().expect("a weighted side");
        let raised = checked(&shaped, 5, "a weighted side");
        assert!((raised - got).abs() < 1e-6 * want, "a weighted side: {raised} for {got}");
        // a corner, an arc tighter than the section, and a hole are for the exact sweep
        let aside = PathSeg::Line { a: v(50.0, 0.0, 0.0), b: v(50.0, 50.0, 0.0) };
        assert!(sweep_smooth(&start, &section(false), &[path[0], aside], 5e-3, SQUARE).unwrap().is_none());
        let tight = PathSeg::Arc { a: v(50.0, 0.0, 0.0), center: v(50.0, 5.0, 0.0), axis: v(0.0, 0.0, 1.0), angle: FRAC_PI_2 };
        assert!(sweep_smooth(&start, &section(false), &[path[0], tight], 5e-3, SQUARE).unwrap().is_none());
        let holed = Region2 { holes: vec![section(false).outer], ..section(false) };
        assert!(sweep_smooth(&start, &holed, &path, 5e-3, SQUARE).unwrap().is_none());
    }
}
