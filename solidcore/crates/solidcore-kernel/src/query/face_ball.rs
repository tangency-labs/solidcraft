//! What a face is like in a ball: how far its borders are, and how much its normal turns there.
//!
//! Not upstream. A caller that follows a face from point to point (a sweep that stands on one)
//! asks this to know the face between its points: a slot narrower than the points are apart, or a
//! wave of the normal that is level at each of them, shows at none.
//!
//! **Borders** ([`FaceBall::room`]). Each border edge is kept as rational Bezier pieces, halved
//! until their control points lie within [`FLAT`] of the piece's chord. The weights are positive,
//! so a piece lies in the hull of its control points, and all of that hull is as near the chord as
//! the furthest of them: a point is nearer the edge than the chord by no more than that. An edge
//! between two uses by the same face (a seam) is no border, the face runs on over it.
//!
//! **A border beside a line** ([`FaceBall::beside`]). The distance to a chord is a convex function
//! of the place on a straight line, so between two places it is at most the larger of the two
//! there. The line is cut where the chords' ends are nearest it, and each part of it is as near the
//! borders as the chord that is best for both its ends.
//!
//! **The normal** ([`FaceBall::turn`]). A plane, a cylinder, a cone, a ball, a ring and a surface
//! of revolution have a cone of normals over a ball in closed form
//! (`Surface::normal_cone_in_ball`). Any other surface with an exact net has it from the net, in
//! interval arithmetic: [`super::seam_bound`]'s facts 1 and 2.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::blend_corner::on_face::{bezier_spans, Hom};
use crate::curve::curve::CurveKind;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::query::curve_surface_gap::NetSurface;
use crate::query::edge::edge_faces;
use crate::surface::surface::Surface;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{face, vertex, Brep, EdgeId, FaceId};
use crate::{Result, SolidError};

const OP: &str = "query::face_ball";

/// How far (mm) a border's chords may be from it.
pub const FLAT: f64 = 1e-3;
/// Most pieces a face's borders are cut into; past them a piece keeps the distance it has.
const MAX_CHORDS: usize = 1 << 16;
/// Most pairs of a part of a line and a chord near it that [`FaceBall::beside`] looks at. Both
/// grow with the chords, so a border of tens of thousands of them beside one line would take
/// billions of pairs. A shorter line has fewer parts, and fewer chords near it.
const MOST_LOOKS: usize = 1 << 24;
/// How many chords are looked at between two polls of the caller's stop.
const POLL: usize = 1 << 20;

/// A piece of a border: its chord, and how far the piece may be from it.
struct Chord {
    a: Point3,
    b: Point3,
    off: f64,
}

/// Bounds for a consecutive run of chords. Keep the start and the possible
/// offsets from it separate so subtraction rounds exactly as in `distance_to_segment`.
struct ChordBounds {
    start_low: Vec3,
    start_high: Vec3,
    delta_low: Vec3,
    delta_high: Vec3,
    off: f64,
}

impl ChordBounds {
    fn of(chords: &[Chord]) -> Self {
        let low = |a: Vec3, b: Vec3| Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
        let high = |a: Vec3, b: Vec3| Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
        let start = chords.first().map_or(Point3::ZERO, |c| c.a);
        let mut bounds = Self {
            start_low: start,
            start_high: start,
            delta_low: Vec3::ZERO,
            delta_high: Vec3::ZERO,
            off: 0.0,
        };
        for c in chords {
            bounds.start_low = low(bounds.start_low, c.a);
            bounds.start_high = high(bounds.start_high, c.a);
            bounds.delta_low = low(bounds.delta_low, c.b - c.a);
            bounds.delta_high = high(bounds.delta_high, c.b - c.a);
            bounds.off = bounds.off.max(c.off);
        }
        bounds
    }

    /// The residual (p - a) - (b - a) * t is between lo and hi componentwise:
    /// t is clamped to [0,1] and both subtractions are monotone, including
    /// rounding. The norm of the closest point of this box is a lower bound.
    fn beyond(&self, p: Point3, reach: f64) -> bool {
        let lo = (p - self.start_high) - self.delta_high;
        let hi = (p - self.start_low) - self.delta_low;
        let gap = |a: f64, b: f64| a.max(-b).max(0.0);
        let d = Vec3::new(gap(lo.x, hi.x), gap(lo.y, hi.y), gap(lo.z, hi.z)).length();
        d.is_finite() && d - self.off > reach
    }
}

/// A face prepared for many balls.
pub struct FaceBall {
    surface: Surface,
    net: Option<NetSurface<'static>>,
    borders: Vec<Chord>,
    bounds: Vec<ChordBounds>,
    /// A border has no pieces with a bound: how far the borders are is not known anywhere.
    open: bool,
}

impl FaceBall {
    /// Face `f` of `brep`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a face without a surface; those of reading its edges, their
    /// curves and its surface's net.
    pub fn of(k: &Kernel, brep: &Brep, f: FaceId) -> Result<Self> {
        let surface = face::surface(brep, f)?
            .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
            .clone_for_evaluation()?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let probe: Vec<Point2> = [(0.31, 0.43), (0.5, 0.5), (0.83, 0.17)]
            .iter()
            .map(|&(a, b)| domain.evaluate(a, b))
            .collect();
        let net = NetSurface::of_exact(k, &surface, &probe)?;
        let mut borders = Vec::new();
        let mut open = false;
        for e in face_edges(brep, f)? {
            if edge_faces(brep, e)?.len() < 2 && vertex::is_seam_edge(brep, e)? {
                continue;
            }
            open |= !push_chords(k, brep, e, &mut borders)?;
        }
        Ok(Self {
            surface,
            net,
            bounds: borders.chunks(16).map(ChordBounds::of).collect(),
            borders,
            open,
        })
    }

    /// A distance no border of the face is nearer `p` than; infinite for a face without one, and 0
    /// where nothing is known.
    ///
    /// # Errors
    ///
    /// The kernel's cancelled status.
    pub fn room(&self, k: &Kernel, p: Point3) -> Result<f64> {
        if self.open {
            return Ok(0.0);
        }
        let mut near = f64::INFINITY;
        // POLL is a multiple of the group size. Keep the same cancellation
        // checks, even when whole groups have been ruled out.
        let mut bounds = self.bounds.iter();
        for some in self.borders.chunks(POLL) {
            k.check_cancelled(OP)?;
            for group in some.chunks(16) {
                if bounds.next().is_some_and(|b| b.beyond(p, near)) {
                    continue;
                }
                near = group
                    .iter()
                    .map(|c| distance_to_segment(p, c.a, c.b) - c.off)
                    .fold(near, f64::min);
            }
        }
        Ok(near.max(0.0))
    }

    /// How far at most the points of the line from `centre - way` to `centre + way` are from the
    /// face's borders; infinite where it is over `reach`, for a `way` of no length, and where it
    /// would take more than [`MOST_LOOKS`], which a shorter `way` may not.
    ///
    /// # Errors
    ///
    /// The kernel's cancelled status.
    pub fn beside(&self, k: &Kernel, centre: Point3, way: Vec3, reach: f64) -> Result<f64> {
        let half = way.length();
        if !(half.is_finite() && half > 0.0) {
            return Ok(f64::INFINITY);
        }
        let along = way / half;
        let near: Vec<&Chord> = self
            .borders
            .chunks(16)
            .zip(&self.bounds)
            .filter(|(_, b)| !b.beyond(centre, half + reach))
            .flat_map(|(group, _)| group)
            .filter(|c| distance_to_segment(centre, c.a, c.b) <= half + reach)
            .collect();
        let mut cuts = vec![-half, half];
        for end in near.iter().flat_map(|c| [c.a, c.b]) {
            let t = (end - centre).dot(along);
            if t > -half && t < half {
                cuts.push(t);
            }
        }
        if cuts.len().saturating_mul(near.len()) > MOST_LOOKS {
            return Ok(f64::INFINITY);
        }
        cuts.sort_by(f64::total_cmp);
        let ends: Vec<Point3> = cuts.iter().map(|t| centre + along * *t).collect();
        let mut far: f64 = 0.0;
        let mut looks = POLL;
        for w in ends.windows(2) {
            let [p, q] = w else { continue };
            looks += near.len();
            if looks >= POLL {
                k.check_cancelled(OP)?;
                looks = 0;
            }
            let best = near
                .iter()
                .map(|c| {
                    let ends = [p, q].map(|e| distance_to_segment(*e, c.a, c.b));
                    ends.iter().fold(0.0, |a: f64, b| a.max(*b)) + c.off
                })
                .fold(f64::INFINITY, f64::min);
            far = far.max(best);
            if far > reach {
                return Ok(f64::INFINITY);
            }
        }
        Ok(far)
    }

    /// The most the normal's line turns between any two points of the surface that lie within
    /// `radius` of `p` and are joined to `foot` (the parameters of one of them) by points that do;
    /// `None` where no bound is proved.
    ///
    /// # Errors
    ///
    /// The kernel's cancelled status.
    pub fn turn(&self, p: Point3, foot: Point2, radius: f64) -> Result<Option<f64>> {
        if let Some(cone) = self.surface.normal_cone_in_ball(p, radius) {
            return Ok(Some(2.0 * cone.half_angle));
        }
        match &self.net {
            Some(net) => super::seam_bound::normal_turn(net, foot, radius),
            None => Ok(None),
        }
    }
}

/// Cuts edge `e` into chords; `false` where its curve has no pieces with a bound.
fn push_chords(k: &Kernel, b: &Brep, e: EdgeId, out: &mut Vec<Chord>) -> Result<bool> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        // A pole: a point of the surface, which the face runs on round.
        return Ok(true);
    };
    let (lo, hi) = (edge.interval.min(), edge.interval.max());
    if matches!(curve.kind(), CurveKind::Line(_)) {
        out.push(Chord {
            a: curve.evaluate_point(k, lo)?,
            b: curve.evaluate_point(k, hi)?,
            off: edge.tolerance,
        });
        return Ok(true);
    }
    let Some(spans) = bezier_spans(k, curve)? else {
        return Ok(false);
    };
    let ends = |f: fn(f64, f64) -> f64, i: usize, from: f64| {
        spans
            .iter()
            .filter_map(|(s, _)| s.get(i).copied())
            .fold(from, f)
    };
    let (first, last) = (
        ends(f64::min, 0, f64::INFINITY),
        ends(f64::max, 1, f64::NEG_INFINITY),
    );
    let room = 1e-9 * (last - first);
    if !(lo >= first - room && hi <= last + room) {
        return Ok(false);
    }
    // Of a span the edge runs over a part of only, that part: the rest is no border.
    let mut left: Vec<Vec<Hom>> = Vec::with_capacity(spans.len());
    for ([a, b], piece) in spans {
        let (from, to) = (a.max(lo), b.min(hi));
        if from >= to {
            continue;
        }
        let (kept, _) = split(piece, (to - a) / (b - a));
        left.push(split(kept, (from - a) / (to - a)).1);
    }
    while let Some(piece) = left.pop() {
        let points: Vec<Point3> = piece
            .iter()
            .map(|h| Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))
            .collect();
        let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
            return Ok(false);
        };
        let off = points
            .iter()
            .map(|q| distance_to_segment(*q, a, b))
            .fold(0.0, f64::max);
        if !off.is_finite() || piece.iter().any(|h| h[3] <= 0.0) {
            return Ok(false);
        }
        if off <= FLAT || out.len() + left.len() >= MAX_CHORDS {
            let off = off + edge.tolerance;
            out.push(Chord { a, b, off });
            continue;
        }
        let (low, high) = split(piece, 0.5);
        left.push(high);
        left.push(low);
    }
    Ok(true)
}

/// A Bezier piece from its start to the parameter `x` (0…1), and on from there (de Casteljau).
fn split(mut points: Vec<Hom>, x: f64) -> (Vec<Hom>, Vec<Hom>) {
    let (mut low, mut high) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (points.first(), points.last()) {
        low.push(first);
        high.push(last);
        points = points
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(std::array::from_fn(|i| {
                    let [p, q] = [a, b].map(|h| h.get(i).copied().unwrap_or(0.0));
                    p * (1.0 - x) + q * x
                })),
                _ => None,
            })
            .collect();
    }
    high.reverse();
    (low, high)
}

/// How far `p` is from the segment `a` to `b`.
fn distance_to_segment(p: Point3, a: Point3, b: Point3) -> f64 {
    let (ab, ap) = (b - a, p - a);
    let long = ab.length_squared();
    let t = if long > 0.0 {
        (ap.dot(ab) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ap - ab * t).length()
}

#[cfg(test)]
#[path = "face_ball_tests.rs"]
mod tests;
