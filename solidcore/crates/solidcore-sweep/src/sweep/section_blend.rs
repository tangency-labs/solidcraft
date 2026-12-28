//! The kernel's multi-section blend with the frames of a section held by position, which reads a
//! body's chain and so sits above the kernel's geometry, and the reading of closed sections:
//! each loop sampled round its length, the loops paired, and a body's rim left outward.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`section_positions`] | (none; a section held by position alone, at the chain's stations) |
//! | [`ClosedSection`], [`pair_closed_sections`] | (none; closed sections read and paired) |
//! | [`chain_frames_outward`] | (none; a chain left outward at the caller's stations) |
//! | [`check_way_through`] | (none; the two ends of a blend that folds are refused) |

pub use solidcore_kernel::sweep::section_blend::*;

use cad_geom::loop_match::{
    common_seam, folds_back, match_loops, Corner, Placement, RowEnd, CORNER_TURN, LOOP_SAMPLES,
};

use crate::curve::curve::{Curve, CurveKind};
use crate::geom::extent1d::Extent1d;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::{self, p1 as eu};
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId};
use crate::{Kernel, Result, SolidError};

const OP_POSITIONS: &str = "sweep::section_blend::section_positions";

/// The frames of a cross-section held by position alone (an interior section, or an end at G0):
/// the chain `chain` of `b` at the stations [`section_frames`] puts on it (the same walk, the
/// same arc lengths), one frame at each, leaving along `leave` made a unit vector, with no bend.
/// No face is read, so `leave` may lie in none.
///
/// # Errors
/// `InvalidInput` for a station count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`], a `leave`
/// that is not finite or has no length, or a chain that is empty or does not join; those of the
/// chain's lengths and evaluations.
pub fn section_positions(
    k: &Kernel,
    b: &Brep,
    chain: &[EdgeId],
    leave: Vec3,
    stations: usize,
) -> Result<Vec<SectionFrame>> {
    section_positions_in_parts(k, b, chain, leave, stations, &[WHOLE])?
        .into_iter()
        .next()
        .ok_or_else(|| SolidError::invalid_input(OP_POSITIONS, "a chain of no length"))
}

/// [`section_positions`] on each of the `parts` of the chain, a part running between two shares
/// of its length (0 its start, 1 its end), at the stations [`section_frames_in_parts`] puts there.
///
/// # Errors
/// Those of [`section_positions`]; `InvalidInput` for a part that is not in the chain or has no
/// length.
pub fn section_positions_in_parts(
    k: &Kernel,
    b: &Brep,
    chain: &[EdgeId],
    leave: Vec3,
    stations: usize,
    parts: &[[f64; 2]],
) -> Result<Vec<Vec<SectionFrame>>> {
    let invalid = |reason| SolidError::invalid_input(OP_POSITIONS, reason);
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
        return Err(invalid("a section's frames take 2 to 257 stations"));
    }
    if !(leave.x.is_finite() && leave.y.is_finite() && leave.z.is_finite()) {
        return Err(invalid("a leave direction that is not finite"));
    }
    let leave = leave
        .unitize()
        .map_err(|_| invalid("a leave direction of no length"))?;
    let held = |p| SectionFrame {
        p,
        leave,
        bend: Vec3::ZERO,
        bend_change: Vec3::ZERO,
    };
    let points = walk_chain(k, b, chain)?.station_points(k, stations, parts)?;
    Ok(points
        .into_iter()
        .map(|part| part.into_iter().map(held).collect())
        .collect())
}

const OP_CLOSED: &str = "sweep::section_blend::closed_sections";

fn closed_invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP_CLOSED, reason)
}

/// How far apart two ends of a closed section `total` long may be and still meet.
fn join_tol(k: &Kernel, total: f64) -> f64 {
    let zone = crate::geom::tol::zone_tol_3d(k, crate::geom::tol::SmallTopoType::NormalSize);
    zone.max(1e-6 * total)
}

/// How near an end of a curve a station is that end, as a share of the section's length. Arc
/// lengths are read to about a hundred-millionth of it, so a seam matched to a rim's own vertex
/// lands this near it. Left there, it gives the sheet a second vertex beside the rim's once the
/// two are stitched (#3458).
const ON_VERTEX: f64 = 1e-7;

/// A closed cross-section read for its pairing: its curves in order, their lengths, its corners
/// and [`LOOP_SAMPLES`] points at even arc length.
#[derive(Clone, Debug)]
pub struct ClosedSection {
    legs: Vec<Leg>,
    /// For each leg, whether it is the chord after the one before on one curve held by points.
    chords: Vec<bool>,
    lengths: Vec<f64>,
    total: f64,
    /// Each corner's share of the length, and its turn.
    corners: Vec<(f64, f64)>,
    points: Vec<[f64; 3]>,
    /// The mean of the points.
    middle: Point3,
}

impl ClosedSection {
    /// The closed chain `chain` of `b`, started at its first edge's start.
    ///
    /// # Errors
    /// Those of [`walk_chain`]; `InvalidInput` for a chain that does not close; those of the
    /// lengths and evaluations; a cancelled call.
    pub fn of_edges(k: &Kernel, b: &Brep, chain: &[EdgeId]) -> Result<Self> {
        let legs = walk_chain(k, b, chain)?.legs().to_vec();
        // A chain that comes back to the vertex it set off from is closed, however far within
        // the vertex's tolerance its edges' curves end from each other.
        let vertex = |e: Option<&EdgeId>, leg: Option<&Leg>, end: bool| match (e, leg) {
            (Some(&e), Some(leg)) if leg.backwards == end => edge::start_vertex(b, e),
            (Some(&e), Some(_)) => edge::end_vertex(b, e),
            _ => Ok(None),
        };
        let from = vertex(chain.first(), legs.first(), false)?;
        let to = vertex(chain.last(), legs.last(), true)?;
        Self::read(k, legs, Vec::new(), from.is_some() && from == to)
    }

    /// The closed run of `curves`, in order, each turned to run on from the one before.
    ///
    /// `chords` says of each curve (none given: of none) whether it is the chord after the one
    /// before on one curve that is held by points only. The joint between the two is then no
    /// corner, however far the chords turn there.
    ///
    /// # Errors
    /// `InvalidInput` for no curves, curves that do not meet or a run that does not close; those
    /// of the lengths and evaluations; a cancelled call.
    pub fn of_curves(k: &Kernel, curves: Vec<Curve>, chords: &[bool]) -> Result<Self> {
        let mut ends = Vec::new();
        for c in &curves {
            let ivl = c.natural_interval();
            ends.push([
                c.evaluate_point(k, ivl.min())?,
                c.evaluate_point(k, ivl.max())?,
            ]);
        }
        let apart = |p: Point3, [a, b]: [Point3; 2]| p.distance(a).min(p.distance(b));
        let mut at: Option<Point3> = None;
        let mut legs = Vec::new();
        for (i, (curve, &[a, b])) in curves.into_iter().zip(&ends).enumerate() {
            let backwards = match (at, ends.get(i + 1)) {
                (Some(p), _) => p.distance(b) < p.distance(a),
                // the first runs into the second
                (None, Some(&next)) => apart(a, next) < apart(b, next),
                (None, None) => false,
            };
            at = Some(if backwards { a } else { b });
            legs.push(Leg {
                ivl: curve.natural_interval(),
                curve,
                backwards,
            });
        }
        let section = Self::read(k, legs, chords.to_vec(), false)?;
        let most = join_tol(k, section.total);
        for (before, after) in section.legs.iter().zip(section.legs.iter().skip(1)) {
            let from = before.curve.evaluate_point(k, end_of(before, true))?;
            let to = after.curve.evaluate_point(k, end_of(after, false))?;
            if from.distance(to) > most {
                return Err(closed_invalid("a section whose curves do not meet"));
            }
        }
        Ok(section)
    }

    /// `closes`: the run is known to close, so its two ends are not measured.
    fn read(k: &Kernel, legs: Vec<Leg>, chords: Vec<bool>, closes: bool) -> Result<Self> {
        let (lengths, total) = leg_lengths(k, &legs)?;
        let mut section = Self {
            legs,
            chords,
            lengths,
            total,
            corners: Vec::new(),
            points: Vec::new(),
            middle: Point3::ZERO,
        };
        let (Some(first), Some(last)) = (section.legs.first(), section.legs.last()) else {
            return Err(closed_invalid("a closed section without curves"));
        };
        let start = first.curve.evaluate_point(k, end_of(first, false))?;
        let end = last.curve.evaluate_point(k, end_of(last, true))?;
        if !closes && start.distance(end) > join_tol(k, total) {
            return Err(closed_invalid("a section that does not close"));
        }
        section.corners = section.find_corners(k)?;
        let mut sum = Point3::ZERO;
        for j in 0..LOOP_SAMPLES {
            k.check_cancelled(OP_CLOSED)?;
            #[allow(clippy::cast_precision_loss)] // below LOOP_SAMPLES
            let share = j as f64 / LOOP_SAMPLES as f64;
            let p = section.stop(k, share)?.p;
            sum += p;
            section.points.push(p.to_array());
        }
        #[allow(clippy::cast_precision_loss)] // LOOP_SAMPLES
        let each = 1.0 / LOOP_SAMPLES as f64;
        section.middle = sum * each;
        Ok(section)
    }

    /// The place at the share `share` of the section's own length.
    fn stop(&self, k: &Kernel, share: f64) -> Result<Stop> {
        let snap = ON_VERTEX * self.total;
        let s = share * self.total;
        // once round is the start again
        let s = if self.total - s < snap { 0.0 } else { s };
        stop_at(k, &self.legs, &self.lengths, s, snap)
    }

    /// The corners: the joints between the curves, and the kinks inside one, that turn by more
    /// than [`CORNER_TURN`]. A leg too short for a station of its own has no direction worth
    /// reading, so the legs on its two sides are compared. The joints inside a curve held by
    /// points are none.
    fn find_corners(&self, k: &Kernel) -> Result<Vec<(f64, f64)>> {
        let mut out = Vec::new();
        let mut before = 0.0;
        // the legs with a length, by their place in the run, and where each ends
        let mut long: Vec<(usize, f64)> = Vec::new();
        for (i, (leg, &len)) in self.legs.iter().zip(&self.lengths).enumerate() {
            k.check_cancelled(OP_CLOSED)?;
            for (along, turn) in kinks(k, leg)? {
                out.push(((before + along) / self.total, turn));
            }
            before += len;
            if len > ON_VERTEX * self.total {
                long.push((i, before));
            }
        }
        let nexts = long.iter().cycle().skip(1);
        for (&(i, end), &(next, _)) in long.iter().zip(nexts) {
            k.check_cancelled(OP_CLOSED)?;
            if self.same_curve(i, next) {
                continue;
            }
            let share = if end >= self.total {
                0.0
            } else {
                end / self.total
            };
            let arriving = self.heading(k, i, true)?;
            let leaving = self.heading(k, next, false)?;
            if let (Some(a), Some(b)) = (arriving, leaving) {
                out.push((share, turn_between(a, b)));
            }
        }
        out.retain(|&(_, turn)| turn > CORNER_TURN);
        Ok(out)
    }

    /// Whether the run from leg `i` on to leg `next`, round the end, stays on one curve held by
    /// points.
    fn same_curve(&self, i: usize, next: usize) -> bool {
        let count = self.legs.len();
        let mut at = i;
        for _ in 0..count {
            at = if at + 1 < count { at + 1 } else { 0 };
            if self.chords.get(at) != Some(&true) {
                return false;
            }
            if at == next {
                return true;
            }
        }
        false
    }

    /// The unit direction of the run where it enters (`end` false) or leaves (`end` true) leg
    /// `i`. A chord of a curve held by points turns off that curve at its ends, so there it is
    /// the direction of the circle through the chord and the one beside it.
    fn heading(&self, k: &Kernel, i: usize, end: bool) -> Result<Option<Vec3>> {
        let read = |i: usize| -> Result<Option<Vec3>> {
            match self.legs.get(i) {
                Some(leg) => direction(k, leg, end_of(leg, end)),
                None => Ok(None),
            }
        };
        let own = read(i)?;
        let beside = if end {
            (self.chords.get(i) == Some(&true))
                .then(|| i.checked_sub(1).unwrap_or(self.legs.len() - 1))
        } else {
            let next = if i + 1 < self.legs.len() { i + 1 } else { 0 };
            (self.chords.get(next) == Some(&true)).then_some(next)
        };
        let (Some(j), Some(b)) = (beside, own) else {
            return Ok(own);
        };
        let (Some(a), Some(&far), Some(&near)) =
            (read(j)?, self.lengths.get(j), self.lengths.get(i))
        else {
            return Ok(own);
        };
        if far <= ON_VERTEX * self.total {
            return Ok(own);
        }
        // The circle turns by the whole angle over both chords, and by `past` over half of this
        // one, away from the chord beside it.
        let (sin, cos) = (a.cross(b).length(), a.dot(b));
        let Ok(side) = (b * cos - a).unitize() else {
            return Ok(own);
        };
        let past = det::atan2(near * sin, far + near * cos);
        let (s, c) = det::sin_cos(past);
        Ok(Some(b * c + side * s))
    }

    /// The section's `stations` places at even arc length from the start `place` gives, once
    /// round: the last is the first again.
    ///
    /// # Errors
    /// `InvalidInput` for a count outside [`MIN_STATIONS`] ..= [`MAX_STATIONS`]; those of the arc
    /// lengths and evaluations.
    pub fn stops(&self, k: &Kernel, place: Placement, stations: usize) -> Result<Vec<Stop>> {
        if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations) {
            return Err(closed_invalid("a section's frames take 2 to 257 stations"));
        }
        let round = stations - 1;
        let mut out = Vec::new();
        for i in 0..round {
            #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
            let t = i as f64 / round as f64;
            out.push(self.stop(k, place.share(t))?);
        }
        out.extend(out.first().copied());
        Ok(out)
    }

    /// Whether the section has a corner, which no curve through its stations follows.
    #[must_use]
    pub fn has_corners(&self) -> bool {
        !self.corners.is_empty()
    }

    /// The furthest the end `u` of a blend through the section, started at `place` with
    /// `stations` stations, lies from the section: read at the quarters between two stations, from
    /// the blend's point to the section's at the same share of its length. The nearest point of
    /// the section can only be nearer.
    ///
    /// # Errors
    /// Those of the arc lengths and evaluations; a cancelled call.
    pub fn strays(
        &self,
        k: &Kernel,
        place: Placement,
        stations: usize,
        blend: &Surface,
        u: f64,
    ) -> Result<f64> {
        let parts = 4 * stations.saturating_sub(1);
        let mut most = 0.0f64;
        for i in (0..parts).filter(|i| i % 4 != 0) {
            k.check_cancelled(OP_CLOSED)?;
            #[allow(clippy::cast_precision_loss)] // at most four times MAX_STATIONS
            let share = i as f64 / parts as f64;
            let there = blend.evaluate_point(k, Point2::new(u, share))?;
            most = most.max(self.stop(k, place.share(share))?.p.distance(there));
        }
        Ok(most)
    }
}

/// The parameter a run enters (`end` false) or leaves (`end` true) `leg` at.
fn end_of(leg: &Leg, end: bool) -> f64 {
    if leg.backwards == end {
        leg.ivl.min()
    } else {
        leg.ivl.max()
    }
}

/// The unit direction of the run at the end `t` of `leg`'s interval, read inside it. `None` where
/// the curve stands still.
fn direction(k: &Kernel, leg: &Leg, t: f64) -> Result<Option<Vec3>> {
    let d = leg.curve.evaluate(k, t, 1, t <= leg.ivl.min(), true)?;
    let along = d.get(1).and_then(|v| v.unitize().ok());
    Ok(along.map(|v| if leg.backwards { -v } else { v }))
}

/// The angle between two directions, radians.
fn turn_between(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The kinks inside a spline: how far along `leg` each lies, and its turn. Only a knot repeated
/// as often as the degree lets the direction jump.
fn kinks(k: &Kernel, leg: &Leg) -> Result<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    let CurveKind::BSpline(spline) = leg.curve.kind() else {
        return Ok(out);
    };
    let degree = spline.degree()?;
    let (lo, hi) = (leg.ivl.min(), leg.ivl.max());
    let (knots, mults) = leg.curve.knots(k, None)?;
    for (&t, &m) in knots.iter().zip(&mults) {
        if m < degree || t <= lo || t >= hi {
            continue;
        }
        k.check_cancelled(OP_CLOSED)?;
        let side = |after: bool| -> Result<Option<Vec3>> {
            let d = leg.curve.evaluate(k, t, 1, after, true)?;
            Ok(d.get(1).and_then(|v| v.unitize().ok()))
        };
        let (Some(a), Some(b)) = (side(false)?, side(true)?) else {
            continue;
        };
        let turn = turn_between(a, b);
        if turn > CORNER_TURN {
            let part = if leg.backwards {
                Extent1d::from_min_max(t, hi)
            } else {
                Extent1d::from_min_max(lo, t)
            };
            out.push((leg.curve.length(k, &part, 1e-9)?, turn));
        }
    }
    Ok(out)
}

/// How a row of closed sections pairs ([`pair_closed_sections`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Pairing {
    /// Each section's start and way round.
    pub places: Vec<Placement>,
    /// Whether a section has a corner. The common start is then at one.
    pub corners: bool,
}

/// How a row of closed sections pairs, each with the one before
/// ([`cad_geom::loop_match::match_loops`]), so that a blend through them does not twist. All start
/// together: at the start of section `hold`, or at a sharpest corner of the row where there is one
/// ([`common_seam`]).
///
/// # Errors
/// `InvalidInput` for a section whose points do not match (not finite, or of no length).
pub fn pair_closed_sections(sections: &[ClosedSection], hold: usize) -> Result<Pairing> {
    let mut places = Vec::new();
    let mut at = Placement::AS_GIVEN;
    let mut before: Option<&ClosedSection> = None;
    for section in sections {
        if let Some(before) = before {
            let next = match_loops(&before.points, &section.points)
                .ok_or_else(|| closed_invalid("two closed sections do not match"))?;
            at = at.then(next);
        }
        places.push(at);
        before = Some(section);
    }
    let corners: Vec<Corner> = sections
        .iter()
        .enumerate()
        .flat_map(|(of, s)| {
            s.corners
                .iter()
                .map(move |&(share, turn)| Corner { of, share, turn })
        })
        .collect();
    let (of, share) = common_seam(&places, (hold, 0.0), &corners);
    let shared = places.get(of).map_or(0.0, |p| p.pairing_share(share));
    for (i, place) in places.iter_mut().enumerate() {
        *place = place.started_at(shared);
        if i == of {
            // the seam's own section starts there exactly
            place.start = share;
        }
    }
    Ok(Pairing {
        places,
        corners: !corners.is_empty(),
    })
}

/// Refuses a blend whose two ends, the edges of bodies, open the same way side by side: it would
/// be pinched flat on its way ([`folds_back`]). `first` and `last` are the frames of its first and
/// last section as they pair, each closed: the last frame is the first again.
///
/// # Errors
/// `InvalidInput` for such ends.
pub fn check_way_through(first: &[SectionFrame], last: &[SectionFrame]) -> Result<()> {
    let end = |frames: &[SectionFrame]| -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
        frames
            .iter()
            .take(frames.len().saturating_sub(1))
            .map(|f| (f.p.to_array(), f.leave.to_array()))
            .unzip()
    };
    let ((p, leave_p), (q, leave_q)) = (end(first), end(last));
    let a = RowEnd {
        points: &p,
        leaves: &leave_p,
    };
    let b = RowEnd {
        points: &q,
        leaves: &leave_q,
    };
    if folds_back(a, b) {
        return Err(closed_invalid(
            "the two end edges lie side by side and open the same way, so the loft would be pinched flat where it bends back. Add a section across the bend, between the two edges",
        ));
    }
    Ok(())
}

/// The frames of stations held by position alone: no direction is read, so none is needed.
#[must_use]
pub fn frames_by_position(stops: &[Stop]) -> Vec<SectionFrame> {
    frames_along(stops, Vec3::ZERO)
}

/// The frames of a closed curve with no face behind it, the first or the last section of a
/// blend: each station leaves straight along the step from the section's middle to the middle of
/// its neighbour `next`.
///
/// # Errors
/// `InvalidInput` where the two middles are nearer than a millionth of the two sections' lengths:
/// the step then has no direction.
pub fn frames_towards(
    section: &ClosedSection,
    next: &ClosedSection,
    stops: &[Stop],
) -> Result<Vec<SectionFrame>> {
    let step = next.middle - section.middle;
    let clear = 1e-6 * (section.total + next.total);
    if step.length().is_nan() || step.length() <= clear {
        return Err(closed_invalid(
            "the loft has no direction to leave a closed curve in: its middle lies on the middle of the next section. Set that end to Position (G0), or move the curve away from the next section",
        ));
    }
    Ok(frames_along(stops, step))
}

fn frames_along(stops: &[Stop], leave: Vec3) -> Vec<SectionFrame> {
    stops
        .iter()
        .map(|s| SectionFrame {
            p: s.p,
            leave,
            bend: Vec3::ZERO,
            bend_change: Vec3::ZERO,
        })
        .collect()
}

/// The frames of a cross-section that is the edge chain `chain` of `b`, leaving the body outward
/// at the caller's `stops` (places on [`walk_chain`]'s legs of the same chain), as a blend that
/// pairs each with the point of `paired` in the same place needs them.
///
/// - A chain edge between two faces can be left over either. Each choice is a side of the chain,
///   followed from edge to edge round the faces at the vertices between them, so a rim over many
///   walls is one side. The side whose outward directions run furthest towards the paired points,
///   summed over all stations, is taken for the whole chain: a station never changes face because
///   its own partner lies the other way.
/// - Outward is square to the edge in the face's tangent plane, away from the face, read at each
///   station ([`crate::topology::edgeuse::evaluate_binormal`]).
/// - At a vertex between two edges the direction is the middle of the two edges' own, laid into
///   the tangent plane.
/// - `closed`: the chain closes and its last stop is its first again, with one frame for both.
///
/// # Errors
/// `InvalidInput` for other than one paired point a stop, a stop off the chain, a chain edge
/// where more than two faces meet, and a chain with no face along it all; those of
/// [`walk_chain`], the binormals and the frames; a cancelled call.
pub fn chain_frames_outward(
    k: &Kernel,
    b: &mut Brep,
    chain: &[EdgeId],
    stops: &[Stop],
    paired: &[Point3],
    closed: bool,
) -> Result<Vec<SectionFrame>> {
    if stops.is_empty() || stops.len() != paired.len() {
        return Err(closed_invalid("each station pairs with one point"));
    }
    let walk = walk_chain(k, b, chain)?;
    let legs = walk.legs();
    let apart = if closed { stops.len() - 1 } else { stops.len() };
    let mut best: Option<(f64, Vec<EdgeuseId>, Vec<Vec3>)> = None;
    for side in sides(k, b, chain, legs, closed)? {
        let mut leaves = Vec::new();
        let mut along = 0.0;
        for (stop, &to) in stops.iter().zip(paired).take(apart) {
            k.check_cancelled(OP_CLOSED)?;
            let w = leaving(k, b, legs, &side, stop, closed)?;
            along += w.dot(to - stop.p);
            leaves.push(w);
        }
        if best.as_ref().is_none_or(|(most, ..)| along > *most) {
            best = Some((along, side, leaves));
        }
    }
    let (_, side, leaves) = best.ok_or_else(|| {
        closed_invalid(
            "no face runs along all of the picked edges, so the loft cannot continue one. Set that end to Position (G0), or pick the edges of one opening",
        )
    })?;
    let mut out = Vec::new();
    for (stop, w) in stops.iter().zip(leaves) {
        let face = side
            .get(stop.leg)
            .map(|&u| face_of(b, u))
            .transpose()?
            .ok_or_else(|| closed_invalid("a station off its chain"))?;
        let surf = crate::topology::face::p2::surface(b, face)?
            .ok_or_else(|| closed_invalid("the support face has no surface"))?;
        out.push(stop_frame(k, surf, stop, w)?);
    }
    if closed {
        out.extend(out.first().copied());
    }
    Ok(out)
}

fn face_of(b: &Brep, u: EdgeuseId) -> Result<FaceId> {
    eu::face(b, u)?.ok_or_else(|| closed_invalid("an edge use that bounds no face"))
}

/// The sides a chain can be left over: for each, the use of every edge that runs the chain's way
/// on it. Every edge between two faces has one such use on each.
fn sides(
    k: &Kernel,
    b: &Brep,
    chain: &[EdgeId],
    legs: &[Leg],
    closed: bool,
) -> Result<Vec<Vec<EdgeuseId>>> {
    let mut uses: Vec<Vec<EdgeuseId>> = Vec::new();
    for (&e, leg) in chain.iter().zip(legs) {
        let ours = uses_along(b, e, leg.backwards)?;
        if ours.len() > 2 {
            return Err(closed_invalid(
                "more than two faces meet at a picked edge, so the loft cannot tell which one to continue. Set that end to Position (G0), or pick an edge of one or two faces",
            ));
        }
        uses.push(ours);
    }
    let mut out = Vec::new();
    for &start in uses.first().into_iter().flatten() {
        if let Some(side) = side_from(k, b, start, chain, legs, closed)? {
            out.push(side);
        } else if let Some(side) = side_on_one_face(b, face_of(b, start)?, &uses)? {
            out.push(side);
        }
    }
    Ok(out)
}

/// The uses of `e` in faces' loops that run along it (`backwards` false) or against it.
fn uses_along(b: &Brep, e: EdgeId, backwards: bool) -> Result<Vec<EdgeuseId>> {
    let way = if backwards {
        OrientType::Opposite
    } else {
        OrientType::Same
    };
    let mut out = Vec::new();
    for u in edge::edgeuses(b, e, None, None)? {
        if eu::is_loop_edgeuse(b, u)? && eu::orientation(b, u)? == way {
            out.push(u);
        }
    }
    Ok(out)
}

/// The side of the chain that its first edge's use `start` lies on. `None` where it ends before
/// the chain does, or where a closed chain comes back to the other side.
fn side_from(
    k: &Kernel,
    b: &Brep,
    start: EdgeuseId,
    chain: &[EdgeId],
    legs: &[Leg],
    closed: bool,
) -> Result<Option<Vec<EdgeuseId>>> {
    let mut side = vec![start];
    let mut at = start;
    for (&e, leg) in chain.iter().zip(legs).skip(1) {
        // (a vertex of an imported body may have very many edges round it)
        k.check_cancelled(OP_CLOSED)?;
        let Some(next) = next_on_side(b, at, e, leg.backwards)? else {
            return Ok(None);
        };
        side.push(next);
        at = next;
    }
    if closed {
        if let (Some(&e), Some(leg)) = (chain.first(), legs.first()) {
            if next_on_side(b, at, e, leg.backwards)? != Some(start) {
                return Ok(None);
            }
        }
    }
    Ok(Some(side))
}

/// The use of `next` that follows `u` on the same side: round the faces at the vertex `u` runs
/// into, from `u`'s own face, over one edge after another. `None` where a free edge ends the
/// faces first.
fn next_on_side(
    b: &Brep,
    u: EdgeuseId,
    next: EdgeId,
    backwards: bool,
) -> Result<Option<EdgeuseId>> {
    let way = if backwards {
        OrientType::Opposite
    } else {
        OrientType::Same
    };
    let mut at = eu::ccw_edgeuse(b, u)?;
    // each edge is crossed at most once each way
    for _ in 0..=2 * b.edge_list().len() {
        let Some(here) = at else { return Ok(None) };
        let Some(e) = eu::edge(b, here)? else {
            return Ok(None);
        };
        if e == next && eu::orientation(b, here)? == way {
            return Ok(Some(here));
        }
        if eu::edge_is_lamina(b, e)? {
            return Ok(None);
        }
        let Some(over) = eu::radial(b, here)? else {
            return Ok(None);
        };
        at = eu::ccw_edgeuse(b, over)?;
    }
    Ok(None)
}

/// The uses of every edge on the one face `face`, where it bounds them all.
fn side_on_one_face(
    b: &Brep,
    face: FaceId,
    uses: &[Vec<EdgeuseId>],
) -> Result<Option<Vec<EdgeuseId>>> {
    let mut side = Vec::new();
    for ours in uses {
        let mut found = None;
        for &u in ours {
            if found.is_none() && eu::face(b, u)? == Some(face) {
                found = Some(u);
            }
        }
        let Some(u) = found else { return Ok(None) };
        side.push(u);
    }
    Ok(Some(side))
}

/// The unit direction out of the body's face on `side` at `stop`: at a vertex between two edges
/// of the chain, the middle of the two edges' directions.
fn leaving(
    k: &Kernel,
    b: &mut Brep,
    legs: &[Leg],
    side: &[EdgeuseId],
    stop: &Stop,
    closed: bool,
) -> Result<Vec3> {
    let off = || closed_invalid("a station off its chain");
    let mut outward = |i: usize, t: f64| -> Result<Vec3> {
        let &u = side.get(i).ok_or_else(off)?;
        let options = edgeuse::BinormalOptions::default();
        Ok(-edgeuse::evaluate_binormal(k, b, u, t, true, &options)?.binormal)
    };
    let own = outward(stop.leg, stop.t)?;
    let leg = legs.get(stop.leg).ok_or_else(off)?;
    let last = legs.len().saturating_sub(1);
    // the leg on the other side of the vertex the stop is on, and whether it leaves that vertex
    let beside = if stop.t == end_of(leg, true) {
        if stop.leg < last {
            Some((stop.leg + 1, false))
        } else {
            closed.then_some((0, false))
        }
    } else if stop.t == end_of(leg, false) {
        if stop.leg > 0 {
            Some((stop.leg - 1, true))
        } else {
            closed.then_some((last, true))
        }
    } else {
        None
    };
    let Some((i, end)) = beside else {
        return Ok(own);
    };
    let t = end_of(legs.get(i).ok_or_else(off)?, end);
    let other = outward(i, t)?;
    // (two directions straight against each other have no middle: the station's own stays)
    Ok((own + other).unitize().unwrap_or(own))
}
