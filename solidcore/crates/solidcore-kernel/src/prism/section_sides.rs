//! Which curves of a planar section bound material on one side only.
//!
//! Where the plane crosses a face at an angle, the body's material lies on one side of the
//! section curve. Where the plane only meets the boundary (it holds a face, holds an edge, or
//! touches a curved face along a line), it need not: both sides can be material (the foot of a
//! boss on the face the plane holds) or neither (a cylinder's side touched along a line). Such a
//! curve bounds no part of the section and is left out.
//!
//! Not upstream, as [`super::section`]. Deviations: none (no upstream counterpart). No recursion.

use super::profile::{halves, height, on_seg, point_of, to_world, Region2, Seg2, H2};
use super::read::{planar_pieces, Run};
use super::sheet::READ_WORK;
use crate::error::{EntityRef, Result, SolidError};
use crate::eval::Frame;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec2};
use crate::query::brep::BrepClassifier;
use crate::topology::brep::p1 as brep1;
use crate::topology::{edge, Brep};

const OP: &str = "prism::section::plane_section_regions";

/// Most halvings of a span, and most pieces of one segment, [`Piece::comes_near`] looks at.
const MAX_DEPTH: u32 = 48;
const MAX_PIECES: usize = 4096;

/// A probe stays this many times off the curve it is of how near its place that curve is, or
/// decides nothing: [`CURVE_TOL`] (or `tol`, where that is finer) for a section curve, and
/// [`PROBE_TOL`] for a face's edge, which is read exactly.
const LEAST_STEP: f64 = 4.0;

/// How near its place a section curve is taken to be.
const CURVE_TOL: f64 = 1.0e-6;

/// How near `b`'s boundary a probe is on it, so that it tells nothing of the side it is on. Not
/// `tol`: that is how far apart two curves' ends may be to be joined, and just outside a ball the
/// plane cuts near its top a probe is nearer to the ball than that.
const PROBE_TOL: f64 = 1.0e-9;

/// One curve of the section, and whether the plane may only meet the boundary there, so that
/// its sides need looking at.
#[derive(Clone, Debug)]
pub(super) struct Candidate {
    /// The curve.
    pub seg: Seg2,
    /// Whether its sides are in doubt.
    pub in_doubt: bool,
}

/// `b`'s edges lying in `frame`'s plane (their ends within `tol` of it and their quarter points
/// within the edge's own tolerance too), read in the frame. One not read exactly is left out.
///
/// # Errors
///
/// Those of the topology walk and of evaluating an edge's curve.
pub(super) fn edges_in_plane(k: &Kernel, b: &Brep, frame: &Frame, tol: f64) -> Result<Vec<Seg2>> {
    let mut out = Vec::new();
    let mut work = READ_WORK;
    'edges: for e in brep1::edges(b, None)? {
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            let level = height(frame, b.vertex(v)?.point);
            if level.is_nan() || level.abs() > tol {
                continue 'edges;
            }
        }
        let ed = b.edge(e)?;
        let Some(curve) = ed.curve.as_ref() else {
            continue;
        };
        let wide = tol.max(edge::tolerance(b, e)?);
        let (from, to) = (ed.interval.min(), ed.interval.max());
        for part in [0.25, 0.5, 0.75] {
            let level = height(frame, curve.evaluate_point(k, from + (to - from) * part)?);
            if level.is_nan() || level.abs() > wide {
                continue 'edges;
            }
        }
        let run = Run {
            curve,
            interval: ed.interval,
            forward: true,
            ends: [curve.evaluate_point(k, from)?, curve.evaluate_point(k, to)?],
        };
        out.extend(planar_pieces(k, &run, frame, wide, &mut work, true).unwrap_or_default());
    }
    Ok(out)
}

/// A segment with its Bézier spans.
#[derive(Clone, Debug)]
struct Piece {
    seg: Seg2,
    spans: Vec<Vec<H2>>,
}

impl Piece {
    fn new(seg: Seg2) -> Result<Self> {
        let spans = seg.spans().ok_or(SolidError::Unsupported {
            operation: OP,
            reason: "a malformed section curve",
        })?;
        Ok(Self { seg, spans })
    }

    /// Whether every quarter point of `self` lies on `other` within `tol`.
    fn lies_on(&self, other: &Self, tol: f64) -> bool {
        [0.25, 0.5, 0.75].iter().all(|&t| {
            let p = self.seg.point_at(t);
            match other.seg {
                Seg2::Line { .. } | Seg2::Arc { .. } => on_seg(&other.seg, p, tol),
                _ => spans_come_near(&other.spans, p, tol),
            }
        })
    }

    /// Where `self` is probed: its middle, the unit normal to its right there, how far from it a
    /// probe may go as far as `self` near the middle is concerned, and the rest of `self`, which
    /// a probe must keep clear of like any other curve. `None` where it has no direction.
    fn probe(&self) -> Option<Probe> {
        let right = |t: Vec2| {
            let len = t.length();
            (len.is_finite() && len > 0.0).then(|| Vec2::new(t.y / len, -t.x / len))
        };
        match self.seg {
            Seg2::Line { a, b } => Some(Probe {
                at: self.seg.point_at(0.5),
                right: right(b - a)?,
                reach: a.distance(b) * 0.25,
                rest: Vec::new(),
            }),
            // the normal at an arc's middle meets its circle again a diameter away only
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            } => {
                let at = self.seg.point_at(0.5);
                let out = at - center;
                Some(Probe {
                    at,
                    right: right(Vec2::new(-out.y, out.x) * sweep.signum())?,
                    reach: radius * sweep.abs().min(1.0) * 0.25,
                    rest: Vec::new(),
                })
            }
            _ => self.free_form_probe(),
        }
    }

    /// [`Piece::probe`] of a free-form segment: the stretch about its middle whose control legs
    /// all run forward along the tangent there meets the normal once, at the middle.
    fn free_form_probe(&self) -> Option<Probe> {
        let [span] = self.spans.as_slice() else {
            return None;
        };
        let (mut before, mut after) = halves(span);
        let at = point_of(*after.first()?);
        let ahead = after
            .iter()
            .map(|&q| point_of(q) - at)
            .find(|d| d.length() > 0.0)?;
        let along = ahead * (1.0 / ahead.length());
        let forward = |c: &[H2]| {
            c.iter()
                .zip(c.iter().skip(1))
                .all(|(&p, &q)| (point_of(q) - point_of(p)).dot(along) >= 0.0)
        };
        let mut rest = Vec::new();
        for _ in 0..MAX_DEPTH {
            if forward(&before) && forward(&after) {
                let ends = [point_of(*before.first()?), point_of(*after.last()?)];
                let reach = ends
                    .iter()
                    .map(|p| p.distance(at))
                    .fold(f64::INFINITY, f64::min);
                return Some(Probe {
                    at,
                    right: Vec2::new(along.y, -along.x),
                    reach: reach * 0.5,
                    rest,
                });
            }
            let (far, near) = halves(&before);
            rest.push(far);
            before = near;
            let (near, far) = halves(&after);
            rest.push(far);
            after = near;
        }
        None
    }
}

/// Where a curve is probed ([`Piece::probe`]).
struct Probe {
    at: Point2,
    right: Vec2,
    reach: f64,
    rest: Vec<Vec<H2>>,
}

/// Whether the curves of `spans` may come within `reach` of `p`: `false` only where each is
/// proved farther, by the box of its control points (its weights are positive, so it holds the
/// curve), halved until it is.
fn spans_come_near(spans: &[Vec<H2>], p: Point2, reach: f64) -> bool {
    let mut todo: Vec<(Vec<H2>, u32)> = Vec::new();
    let mut looked = 0_usize;
    for span in spans {
        todo.push((span.clone(), 0));
        while let Some((c, depth)) = todo.pop() {
            looked += 1;
            let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
            let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            for &q in &c {
                let w = q.last().copied().unwrap_or(f64::NAN);
                let at = point_of(q);
                if !(w > 0.0 && at.x.is_finite() && at.y.is_finite()) {
                    return true;
                }
                lo = Vec2::new(lo.x.min(at.x), lo.y.min(at.y));
                hi = Vec2::new(hi.x.max(at.x), hi.y.max(at.y));
            }
            let nearest = Vec2::new(p.x.max(lo.x).min(hi.x), p.y.max(lo.y).min(hi.y));
            if nearest.distance(p) > reach {
                continue;
            }
            let ends = [c.first(), c.last()];
            let on_end = ends
                .into_iter()
                .flatten()
                .any(|&q| point_of(q).distance(p) <= reach);
            if on_end || depth >= MAX_DEPTH || looked >= MAX_PIECES {
                return true;
            }
            let (l, r) = halves(&c);
            todo.push((l, depth + 1));
            todo.push((r, depth + 1));
        }
    }
    false
}

/// `seg` cut at those of `at` that lie on it away from its ends, in its own direction. A
/// free-form segment is not cut.
fn split(seg: &Seg2, at: &[Point2], tol: f64) -> Vec<Seg2> {
    let (from, to) = (seg.start(), seg.end());
    let mut cuts: Vec<f64> = at
        .iter()
        .filter(|p| p.distance(from) > tol && p.distance(to) > tol && on_seg(seg, **p, tol))
        .map(|&p| match *seg {
            Seg2::Line { a, b } => (p - a).dot(b - a) / (b - a).length_squared(),
            Seg2::Arc {
                center,
                start,
                sweep,
                ..
            } => {
                let d = p - center;
                let turn = crate::math::det::atan2(d.y, d.x) - start;
                (turn * sweep.signum()).rem_euclid(std::f64::consts::TAU) / sweep.abs()
            }
            _ => 0.0,
        })
        .filter(|t| *t > 0.0 && *t < 1.0)
        .collect();
    if cuts.is_empty() {
        return vec![*seg];
    }
    cuts.sort_by(f64::total_cmp);
    cuts.push(1.0);
    let mut out = Vec::new();
    let mut done = 0.0;
    for cut in cuts {
        let (a, b) = (seg.point_at(done), seg.point_at(cut));
        // a point given by several curves cuts once
        if cut < 1.0 && a.distance(b) <= tol {
            continue;
        }
        out.push(match *seg {
            Seg2::Line { .. } => Seg2::Line { a, b },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center,
                radius,
                start: start + sweep * done,
                sweep: sweep * (cut - done),
            },
            whole => whole,
        });
        done = cut;
    }
    out
}

/// Looks at the two sides of a curve in the plane.
struct Sides<'b, 'f> {
    body: BrepClassifier<'static, 'b>,
    frame: &'f Frame,
    /// The regions of the body's faces lying in the plane.
    faces: &'f [Region2],
    tol: f64,
}

impl Sides<'_, '_> {
    /// Whether `b` has material at `p` of the plane, a point clear of every section curve. A
    /// face lying in the plane is material; `None` at any other point on `b`'s boundary.
    ///
    /// # Errors
    ///
    /// Those of the classification.
    fn material(&mut self, k: &Kernel, p: Point2) -> Result<Option<bool>> {
        for face in self.faces {
            let mut held = face.outer.holds(p);
            for hole in &face.holes {
                held = match (held, hole.holds(p)) {
                    (Some(held), Some(in_hole)) => Some(held && !in_hole),
                    _ => None,
                };
            }
            match held {
                Some(true) => return Ok(Some(true)),
                Some(false) => {}
                None => return Ok(None),
            }
        }
        let point = to_world(self.frame, p, 0.0);
        let near = self.tol.min(PROBE_TOL);
        let place = self.body.point_3d_classify(k, point, near, true)?;
        Ok(match (place.point_class(), place.object()) {
            (PointClassType::Region, Some(EntityRef::Region(r))) => {
                Some(self.body.brep().region(r)?.is_void() == 0)
            }
            _ => None,
        })
    }

    /// Whether there is material to the left and to the right of `piece`'s middle, nearer than
    /// any of `others` comes to it. `known_left`: `piece` is a face's edge, read exactly, whose
    /// left side is material and is not looked at.
    /// `None` where another curve runs too close to it, or the body's boundary does.
    ///
    /// # Errors
    ///
    /// The last of the classification's, where no probe decided and one failed.
    fn of(
        &mut self,
        k: &Kernel,
        piece: &Piece,
        others: &[&Piece],
        known_left: bool,
    ) -> Result<Option<[bool; 2]>> {
        let Some(probe) = piece.probe() else {
            return Ok(None);
        };
        let mut step = probe.reach;
        let mut close: Vec<&[Vec<H2>]> = others.iter().map(|o| o.spans.as_slice()).collect();
        close.push(&probe.rest);
        let mut failed = None;
        let place = if known_left { PROBE_TOL } else { CURVE_TOL };
        while step.is_finite() && step > LEAST_STEP * self.tol.min(place) {
            // twice the step, so the probe is as far from the others as from the curve
            close.retain(|c| spans_come_near(c, probe.at, 2.0 * step));
            if close.is_empty() {
                let left = if known_left {
                    Ok(Some(true))
                } else {
                    self.material(k, probe.at - probe.right * step)
                };
                let right = self.material(k, probe.at + probe.right * step);
                match (left, right) {
                    (Ok(Some(left)), Ok(Some(right))) => return Ok(Some([left, right])),
                    // a probe nearer the curve may still tell
                    (left, right) => {
                        for e in [left.err(), right.err()].into_iter().flatten() {
                            if e.is_unported_or_cancelled() {
                                return Err(e);
                            }
                            failed = Some(e);
                        }
                    }
                }
            }
            step *= 0.5;
        }
        failed.map_or(Ok(None), Err)
    }
}

/// The curves that bound the section of `b` by the plane of `frame`, to be joined into loops, and
/// the regions of `faces` that are a part of the section on their own.
///
/// `curves` are the section's curves and `faces` the regions of `b`'s faces lying in the plane.
/// A face's edge with material beyond it (a boss stands on the face, a pocket's floor meets the
/// body around it, or another face goes on in the plane) bounds nothing. A face with no such
/// edge is given back whole; what is left of the edges of the others is given with the curves.
/// A curve that lies on such an edge is that edge again and is left out, and one in doubt, or on
/// one of `edges` (`b`'s edges in the plane), is left out where its two sides are proved alike:
/// both material, or neither.
///
/// # Errors
///
/// `Unsupported` for a face's edge whose far side is not decided; those of the classification.
pub(super) fn bounding_curves(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
    curves: &[Candidate],
    faces: Vec<Region2>,
    edges: &[Seg2],
) -> Result<(Vec<Seg2>, Vec<Region2>)> {
    let ends: Vec<Point2> = faces
        .iter()
        .flat_map(Region2::loops)
        .flat_map(|l| &l.segs)
        .chain(curves.iter().map(|c| &c.seg))
        .chain(edges)
        .flat_map(|s| [s.start(), s.end()])
        .collect();
    let mut face_edges: Vec<(usize, Piece)> = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        for s in face.loops().flat_map(|l| &l.segs) {
            for part in split(s, &ends, tol) {
                face_edges.push((i, Piece::new(part)?));
            }
        }
    }
    let edges: Vec<Piece> = edges
        .iter()
        .map(|s| Piece::new(*s))
        .collect::<Result<_>>()?;
    let mut crossing: Vec<(bool, Piece)> = Vec::new();
    for c in curves {
        for part in split(&c.seg, &ends, tol) {
            let part = Piece::new(part)?;
            if face_edges.iter().any(|(_, e)| part.lies_on(e, tol))
                || crossing.iter().any(|(_, have)| part.lies_on(have, tol))
            {
                continue;
            }
            let in_doubt = c.in_doubt || edges.iter().any(|e| part.lies_on(e, tol));
            crossing.push((in_doubt, part));
        }
    }
    let mut sides = Sides {
        body: BrepClassifier::of_brep(b),
        frame,
        faces: &faces,
        tol,
    };
    // whether each face's edge has material on the face's side only
    let mut bounds: Vec<bool> = Vec::new();
    for (i, (_, piece)) in face_edges.iter().enumerate() {
        let twin = face_edges
            .iter()
            .enumerate()
            .any(|(j, (_, other))| i != j && piece.lies_on(other, tol));
        // two faces that meet there: each is the other's far side
        if twin {
            bounds.push(false);
            continue;
        }
        let others: Vec<&Piece> = face_edges
            .iter()
            .enumerate()
            .filter(|(j, _)| i != *j)
            .map(|(_, (_, p))| p)
            .chain(crossing.iter().map(|(_, p)| p))
            .collect();
        // a region's loops run with its material on their left
        let Some([_, far]) = sides.of(k, piece, &others, true)? else {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an edge of a face in the plane whose far side is not decided",
            });
        };
        bounds.push(!far);
    }
    let mut out: Vec<Seg2> = Vec::new();
    for (i, (in_doubt, piece)) in crossing.iter().enumerate() {
        if *in_doubt {
            let others: Vec<&Piece> = crossing
                .iter()
                .enumerate()
                .filter(|(j, _)| i != *j)
                .map(|(_, (_, p))| p)
                .chain(face_edges.iter().map(|(_, p)| p))
                .collect();
            if let Some([left, right]) = sides.of(k, piece, &others, false)? {
                if left == right {
                    continue;
                }
            }
        }
        out.push(piece.seg);
    }
    let whole: Vec<bool> = (0..faces.len())
        .map(|i| {
            face_edges
                .iter()
                .zip(&bounds)
                .all(|((face, _), bound)| *face != i || *bound)
        })
        .collect();
    for ((face, piece), bound) in face_edges.iter().zip(&bounds) {
        if *bound && whole.get(*face) == Some(&false) {
            out.push(piece.seg);
        }
    }
    let kept = faces
        .into_iter()
        .zip(whole)
        .filter_map(|(face, whole)| whole.then_some(face))
        .collect();
    Ok((out, kept))
}
