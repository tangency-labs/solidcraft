//! How wide a face is: twice the largest distance a point of the face has from the face's own
//! boundary, so the largest circle that fits on it, measured straight through space
//! ([`Query::face_narrower_than`]). A face 0.01 mm by 100 mm is 0.01 mm wide, however large its
//! area; so is a band 0.01 mm high all the way round a cylinder, flat, round or twisted.
//!
//! Method: the shrinking ball along the boundary (Ma, Bae and Choi, "3D medial axis point
//! approximation using nearest neighbors and the normal field", The Visual Computer 28, 2012), on
//! a surface with its edges in place of a cloud of points. The largest circle touches the
//! boundary, and its centre lies straight inside from each place it touches. So from a place on
//! the boundary the centre walks into the face, on the face's exact surface and square to the
//! boundary, to where the ball round it that touches that place first touches the boundary again.
//! At a corner that points into the face the centre walks out in every direction between the
//! two edges' own.
//!
//! What is proved and what is searched: a ball's centre lies on the face's surface to rounding, and
//! its distance to the boundary is to the face's own trims ([`Curve2`]) lifted onto that surface.
//! The boundary is cut into pieces, each with a bound on how far the edge is from the straight line
//! between the piece's ends ([`Part::bow`]): from the trim's control points and the surface's
//! derivatives ([`SurfaceEval::bend`]), not from points of the edge, so no bulge between two points
//! is missed. A circle that reaches the limit counts only once every piece is proved to stay out of
//! it ([`Region::certain`]). So that is a proof that the face is not narrow, and one narrower than
//! the limit is never called wide. Most faces are done after the first circle, tried from the
//! middle of the longest edge.
//!
//! That a face is narrow is searched: the boundary is halved until each stretch runs along one and
//! the same edge opposite, with both edges and the surface between them near enough to straight that
//! no circle between them can be larger than those at its ends by more than the margin, or is
//! itself shorter than that ([`Region::settled`]). The width given is the largest circle found,
//! sharpened round its place; one more than [`MARGIN`] larger would have been met, on all but a
//! boundary so long that the search for it stops first ([`MAX_PLACES`]). So a face up to that much
//! wider than the limit can still be called narrow, by a narrower place on it.
//!
//! The boundary is every edge the face is trimmed by but the seam where its surface meets itself
//! and an edge that is a pole of its surface: a face goes on past both. An edge is a pole's where
//! the surface is proved to collapse all along it ([`SurfaceEval::pole_if_certified`]), never
//! because it is short. A face without a boundary (a sphere, a torus) is not narrow.
//!
//! What is measured is the face's parameter surface. A face given by a definition (a round, a
//! sweep) lies only within its certified deviation `d` of that at the same parameters
//! ([`super::Face::deviation`]), so each distance between two of its points is within `2 d` of the
//! one measured, and so is the radius of the largest circle. That is counted in, once each way: a
//! face is wide where a circle `4 d` wider than the limit fits on the surface measured, and the
//! width given is `4 d` less than the circle met there, so that wide a circle fits on the face
//! itself. The face can be up to another `8 d` wider than that than the search alone leaves open.
//! Where `4 d` is more than [`MARGIN`] of the limit and the circle met is no further than that from
//! it, the face may be either, and is refused; so is one whose deviation is not known.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion: the stretches wait in
//! a queue, at most [`MAX_PLACES`] looked at for one face.

// A comparison that is not true takes the refusing branch, so a NaN is refused too.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::{BTreeMap, VecDeque};

use super::super::pcurve;
use super::super::vec::VecExt;
use super::super::{Curve2, EvalSurface, SurfaceEval};
use super::{bezier_spans, dist_to_segment, foot_on_segment, halves, split_at, Loop, Query};
use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::math::{det, Vec3};
use crate::nurbs::math::gamma;

const OP: &str = "eval::query::face_narrower_than";

/// How much larger than the width given a circle may be that the search did not meet, as a
/// fraction of it.
pub const MARGIN: f64 = 0.05;
/// Most places of one face's boundary a circle is tried from.
const MAX_PLACES: usize = 50_000;
/// Most times an edge is halved, and most pieces it is cut into, to follow it closely enough.
const MAX_PIECES: (u32, usize) = (20, 1 << 18);
/// Steps of one walk to where its ball touches the boundary again.
const MAX_WALK: usize = 96;
/// Newton steps for one centre on the surface.
const MAX_NEWTON: usize = 24;
/// Steps to the nearest point of one edge.
const MAX_NEAREST: usize = 60;
/// Steps that sharpen the largest circle round its place.
const MAX_SHARPEN: usize = 48;
/// How far, as a fraction of its radius, a ball may overlap the boundary and still count as only
/// touching it. A ball that reaches the limit is proved not to by more than twice that.
const TOUCH: f64 = 1e-7;
/// What rounding leaves of a distance (mm), and of each mm the face is from the origin: an edge is
/// followed no closer.
const ROUNDING: (f64, f64) = (1e-12, 1e-13);
/// The turn (radians) of an edge's direction from which one piece of it is too much.
const PIECE_TURN: f64 = std::f64::consts::TAU / 20.0;
/// An edge whose derivative is no longer than this (mm) has no direction to follow its turns by: it
/// is followed by how far it bows alone.
const POINT: f64 = 1e-6;
/// How far apart the points of a pole may lie, for what rounding leaves of one: as a fraction of
/// the size of the face, and of its distance from the origin.
const POLE: (f64, f64) = (1e-10, 1e-12);
/// How much larger, as a fraction, a circle is that counts as larger than another.
const SAME: f64 = 1e-9;
/// Neighbouring pieces of an edge that share a box in the search for the nearest, and boxes that
/// share a larger one.
const BLOCK: usize = 16;
/// The turn (radians) from which a corner that points into the face has directions of its own.
const CORNER: f64 = 0.02;

/// The largest circle that fits on a face ([`Query::face_narrower_than`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceWidth {
    /// Its diameter (mm): twice how far its centre is from the face's boundary, less what the
    /// face's deviation may take from that.
    pub width: f64,
    /// Its centre, on the face.
    pub at: Vec3,
}

/// How long a strip `width` mm wide is with `area` mm² (mm): exact for a rectangle and for a band
/// round a cylinder. `None` where that is no length.
#[must_use]
pub fn strip_length(area: f64, width: f64) -> Option<f64> {
    let length = area / width;
    (length.is_finite() && length >= 0.0).then_some(length)
}

impl Query {
    /// How wide face `f` is where it is narrower than `limit` mm (its [`FaceWidth`]), `None` where
    /// a circle that wide fits on it. See the module docs for what is proved and what is
    /// searched. `cancel` is polled at every circle tried and every edge sampled.
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for a face the record does not have or a `limit` that is not
    /// finite and above 0; [`SolidError::Unsupported`] for a face whose surface or trims cannot be
    /// evaluated, whose boundary has more turns than the search follows, or whose deviation from
    /// its parameter surface is not known or leaves open whether it is narrower than `limit`;
    /// [`SolidError::Cancelled`] when `cancel` fires.
    pub fn face_narrower_than(
        &self,
        f: usize,
        limit: f64,
        cancel: Option<&CancelToken>,
    ) -> Result<Option<FaceWidth>> {
        if !(limit.is_finite() && limit > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the limit is not a finite number above 0",
            ));
        }
        let face = self
            .record
            .faces
            .get(f)
            .ok_or_else(|| SolidError::invalid_input(OP, "no such face"))?;
        let surface = self
            .surfaces
            .get(f)
            .and_then(Option::as_ref)
            .ok_or_else(|| unsupported("the face's surface cannot be evaluated"))?;
        // How far the largest circle's radius may be from the one measured.
        let off = 2.0
            * face
                .deviation
                .filter(|d| d.is_finite() && *d >= 0.0)
                .ok_or_else(|| unsupported("how far the face lies from its net is not known"))?;
        let reach = 0.5 * limit + off;
        let Some(mut region) = Region::new(surface, &face.loops, reach, cancel)? else {
            return Ok(None);
        };
        // Most faces are wide where the first circle is tried, and that needs no closer sampling
        // than the face's size asks for.
        if region
            .place(0, 0.5, reach)
            .is_some_and(|p| p.radius >= reach)
        {
            return Ok(None);
        }
        region.sample(reach.min(region.size) / 16.0)?;
        let mut best: Option<Found> = None;
        let met = region.search(reach, true, reach, &mut best)?;
        let Some(found) = best.filter(|_| met != Met::Reach) else {
            return Ok(None);
        };
        let place = region.sharpened(&found, reach);
        if place.radius >= reach {
            return Ok(None);
        }
        best = Some(Found { place, ..found });
        // What was met is a circle: now for one more than the margin larger, on a boundary followed
        // closely enough to tell the two apart.
        let goal = place.radius * (1.0 + MARGIN);
        let closer = region.sample(goal * (MARGIN / 16.0));
        match closer.and_then(|()| region.search(goal, false, reach, &mut best)) {
            Ok(Met::Reach) => return Ok(None),
            Ok(_) => {}
            // That the face is narrow is settled where the first search came to its end: a boundary
            // too long to follow this closely leaves the circle it has.
            Err(SolidError::Unsupported { .. }) if met == Met::Nothing => {}
            Err(e) => return Err(e),
        }
        let place = best.map(|b| region.sharpened(&b, reach));
        let Some(place) = place.filter(|p| p.radius < reach) else {
            return Ok(None);
        };
        if 2.0 * off > MARGIN * limit && place.radius + off >= 0.5 * limit {
            return Err(unsupported(
                "the face is as wide as the limit to within how far it may lie from its net",
            ));
        }
        Ok(Some(FaceWidth {
            width: 2.0 * (place.radius - off).max(0.0),
            at: place.centre,
        }))
    }
}

/// A face the search does not take, with the reason.
fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// Stops the search where `cancel` fires.
fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    match cancel {
        Some(token) => token.check(OP),
        None => Ok(()),
    }
}

/// The refusal of a boundary with more turns than the search follows.
fn too_many_turns() -> SolidError {
    unsupported("the face's boundary has too many turns")
}

/// What a search of the boundary came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Met {
    /// No circle as large as the goal.
    Nothing,
    /// A circle within the margin of the goal.
    Near,
    /// A circle as large as the reach: the face is not narrow.
    Reach,
}

/// Where the centre of a circle starts out from.
enum Start<'q> {
    /// Along an edge of the face, `s` from 0 to 1 the way its loop runs.
    Edge {
        /// Its trim.
        pcurve: &'q Curve2,
        /// The trim's parameter at 0 and at 1.
        ends: [f64; 2],
    },
    /// Round a corner that points into the face, `s` from 0 to 1 through the directions between
    /// its two edges' own.
    Corner {
        /// The corner's parameters on the surface.
        uv: [f64; 2],
        /// The corner.
        point: Vec3,
        /// The surface's unit normal there.
        normal: Vec3,
        /// The direction into the face at 0.
        first: Vec3,
        /// The angle from the direction at 0 to that at 1 about the normal (radians).
        turn: f64,
    },
}

/// A part of an edge along which its trim is one Bézier curve.
#[derive(Clone)]
struct Part {
    /// From where to where along the edge.
    s: [f64; 2],
    /// The trim's control points there, `[u w, v w, 0, w]` with each `w` above 0.
    trim: Vec<[f64; 4]>,
}

/// The parameters a stretch of a side runs through: from, to, and the box round all of it.
#[derive(Clone, Copy)]
struct Run {
    from: [f64; 2],
    to: [f64; 2],
    low: [f64; 2],
    high: [f64; 2],
}

/// One part of the face's boundary circles are tried from.
struct Side<'q> {
    start: Start<'q>,
    /// An edge from knot to knot of its trim; none for a corner.
    parts: Vec<Part>,
    /// Points along it with their `s`, for an edge; none for a corner.
    points: Vec<(f64, Vec3)>,
    /// How long it is (mm); 0 for a corner.
    length: f64,
}

/// Neighbouring pieces of a side, [`BLOCK`] of them from `first` on.
struct Block {
    side: usize,
    first: usize,
}

/// A box, from its lowest corner to its highest.
type Corners = (Vec3, Vec3);

/// A place on the boundary, the way into the face there, and the plane the centre stays in.
struct Walk {
    uv: [f64; 2],
    point: Vec3,
    inward: Vec3,
    along: Vec3,
}

/// A centre on the walk: how far from the place it started, its parameters and its point.
#[derive(Clone, Copy)]
struct Centre {
    radius: f64,
    uv: [f64; 2],
    point: Vec3,
}

/// The nearest point of the boundary to a centre: how far, on which side and where on it.
#[derive(Clone, Copy)]
struct Nearest {
    distance: f64,
    side: usize,
    s: f64,
    point: Vec3,
}

/// The largest circle that touches the boundary at one place.
#[derive(Clone, Copy)]
struct Place {
    side: usize,
    s: f64,
    radius: f64,
    centre: Vec3,
    /// The centre's parameters.
    uv: [f64; 2],
    /// The side it touches again and where on it; none for a corner's end, not looked at, and a
    /// circle that reaches the reach.
    opposite: Option<(usize, f64)>,
}

/// The largest circle a search met.
#[derive(Clone, Copy)]
struct Found {
    place: Place,
    /// The stretch of its side it was tried in the middle of, from and to.
    within: [f64; 2],
}

/// A face's surface and boundary, ready for the search.
struct Region<'q> {
    surface: &'q SurfaceEval,
    cancel: Option<&'q CancelToken>,
    /// The edges, longest first, then the corners.
    sides: Vec<Side<'q>>,
    blocks: Vec<Block>,
    /// The boxes: first the one round each block, then the one round each [`BLOCK`] of those, and
    /// so on up to a single one.
    boxes: Vec<Vec<Corners>>,
    /// How far at most the edges are from the straight lines between their points (mm).
    sag: f64,
    /// The diagonal of the boundary's box (mm).
    size: f64,
    /// What rounding leaves of a distance on the face (mm).
    rounding: f64,
}

impl<'q> Region<'q> {
    /// A face's boundary, sampled for a search that reaches `reach`; `None` for a face
    /// without one.
    fn new(
        surface: &'q SurfaceEval,
        loops: &'q [Loop],
        reach: f64,
        cancel: Option<&'q CancelToken>,
    ) -> Result<Option<Region<'q>>> {
        poll(cancel)?;
        let mut read = Vec::new();
        let (mut lo, mut hi) = empty_box();
        let uses = uses_of(loops);
        for l in loops {
            let Loop::Edges(edges) = l else { continue };
            poll(cancel)?;
            let edges: Vec<_> = edges
                .iter()
                .filter(|u| uses.get(&u.edge) == Some(&1))
                .map(|u| Side::of_edge(surface, &u.pcurve, u.forward))
                .collect::<Result<_>>()?;
            for (_, p) in edges.iter().flat_map(|side| &side.points) {
                (lo, hi) = grown(lo, hi, *p);
            }
            read.push(edges);
        }
        let size = hi.dist(lo);
        let far = lo.len().max(hi.len());
        let pole = POLE.0 * size + POLE.1 * far;
        let mut sides = Vec::new();
        let mut corners = Vec::new();
        for edges in read {
            // A pole's edge is a single point of the surface: the face goes on past it.
            let bounding: Vec<_> = edges
                .into_iter()
                .filter(|side| !side.start.is_pole(surface, &side.points, pole))
                .collect();
            for (i, side) in bounding.iter().enumerate() {
                let next = bounding.get(i + 1).or_else(|| bounding.first());
                if let Some(next) = next {
                    corners.extend(corner(surface, &side.start, &next.start));
                }
            }
            sides.extend(bounding);
        }
        if sides.is_empty() {
            return Ok(None);
        }
        sides.sort_by(|a, b| b.length.total_cmp(&a.length));
        sides.extend(corners.into_iter().map(|start| Side {
            start,
            parts: Vec::new(),
            points: Vec::new(),
            length: 0.0,
        }));
        let mut region = Region {
            surface,
            cancel,
            sides,
            blocks: Vec::new(),
            boxes: Vec::new(),
            sag: 0.0,
            size,
            rounding: ROUNDING.0 + ROUNDING.1 * far,
        };
        region.sample((reach.min(size) / 16.0).max(size / 16384.0))?;
        Ok(Some(region))
    }

    /// Sample the sides again, within `sag` of the edges.
    fn sample(&mut self, sag: f64) -> Result<()> {
        self.sag = sag.max(self.rounding);
        self.blocks.clear();
        let mut round = Vec::new();
        for (i, side) in self.sides.iter_mut().enumerate() {
            if matches!(side.start, Start::Corner { .. }) {
                continue;
            }
            poll(self.cancel)?;
            side.follow(self.surface, self.sag)?;
            // A block's last point is the next one's first: a piece between two blocks is in one.
            let mut first = 0;
            while first + 1 < side.points.len() {
                let (mut lo, mut hi) = empty_box();
                for (_, p) in side.points.iter().skip(first).take(BLOCK + 1) {
                    (lo, hi) = grown(lo, hi, *p);
                }
                self.blocks.push(Block { side: i, first });
                round.push((lo, hi));
                first += BLOCK;
            }
        }
        self.boxes.clear();
        while round.len() > 1 {
            let mut larger = Vec::new();
            let mut each = round.iter().peekable();
            while each.peek().is_some() {
                let some = each.by_ref().take(BLOCK);
                larger.push(some.fold(empty_box(), |(lo, hi), b| {
                    let (lo, hi) = grown(lo, hi, b.0);
                    grown(lo, hi, b.1)
                }));
            }
            self.boxes.push(std::mem::replace(&mut round, larger));
        }
        self.boxes.push(round);
        Ok(())
    }

    /// Look for a circle of radius `goal` from every part of the boundary, keeping the largest
    /// met in `best`. The goal stays the margin above that; with `stop` the search ends there
    /// instead, at a circle that would raise it. `reach` is the radius a circle need not grow past.
    fn search(
        &self,
        mut goal: f64,
        stop: bool,
        reach: f64,
        best: &mut Option<Found>,
    ) -> Result<Met> {
        // At a side's ends, not looked at, the circle is the boundary's own point.
        let end = |(i, side): (usize, &Side), s: f64| {
            let (uv, point) = side.start.from(self.surface, s)?;
            Some(Place {
                side: i,
                s,
                radius: 0.0,
                centre: point,
                uv,
                opposite: None,
            })
        };
        let mut waiting: VecDeque<[Place; 2]> = self
            .sides
            .iter()
            .enumerate()
            .map(|side| Some([end(side, 0.0)?, end(side, 1.0)?]))
            .collect::<Option<_>>()
            .ok_or_else(unread)?;
        let mut looked_at = 0usize;
        while let Some([a, b]) = waiting.pop_front() {
            let whole = a.s <= 0.0 && b.s >= 1.0;
            if !whole && self.settled(&a, &b, goal) {
                continue;
            }
            poll(self.cancel)?;
            looked_at += 1;
            if looked_at > MAX_PLACES {
                return Err(too_many_turns());
            }
            // The middle, or a little beside it where the edge has no direction just there.
            let place = [0.5, 0.47, 0.54]
                .into_iter()
                .find_map(|at| self.place(a.side, a.s + (b.s - a.s) * at, reach))
                .ok_or_else(unread)?;
            // A circle as large as the last one changes nothing: along an even strip the one from
            // the middle, tried first, stays.
            if best.is_none_or(|b| place.radius > b.place.radius * (1.0 + SAME)) {
                *best = Some(Found {
                    place,
                    within: [a.s, b.s],
                });
            }
            if place.radius >= reach {
                return Ok(Met::Reach);
            }
            if place.radius * (1.0 + MARGIN) > goal {
                if stop {
                    return Ok(Met::Near);
                }
                goal = place.radius * (1.0 + MARGIN);
            }
            waiting.push_back([a, place]);
            waiting.push_back([place, b]);
        }
        Ok(Met::Nothing)
    }

    /// Whether no circle of radius `goal` touches the stretch between `a` and `b`, going by the
    /// two at its ends.
    ///
    /// Part of the way from one to the other, take the points as far along the stretch, along the
    /// edge opposite and between the two centres. If all three ran straight, the distance from the
    /// third to either of the others would be no more than the larger of the two radii: the length
    /// of a sum is at most the sum of the lengths. The edges are off those lines by how far they
    /// bow, and the surface between them by how far it bends ([`Self::bend`]): a circle is larger
    /// by no more than the nearer of the two edges and the surface together. Where the two ends
    /// touch different edges again, the stretch itself is the only edge that counts, and it bows by
    /// less than it is long.
    fn settled(&self, a: &Place, b: &Place, goal: f64) -> bool {
        let room = goal - a.radius.max(b.radius);
        let Some(side) = self.sides.get(a.side) else {
            return true;
        };
        let (long, bow) = match side.start {
            Start::Corner { turn, .. } => (goal * turn.abs() * (b.s - a.s), 0.0),
            Start::Edge { .. } => stretch(&side.points, a.s, b.s),
        };
        if long < room && long + self.bend(a, b, None) < room {
            return true;
        }
        let (Some((i, s)), Some((j, t))) = (a.opposite, b.opposite) else {
            return false;
        };
        let Some(across) = self.sides.get(i).filter(|_| i == j) else {
            return false;
        };
        let (_, bow_across) = stretch(&across.points, s.min(t), s.max(t));
        let bow = bow.max(bow_across) + 2.0 * self.sag;
        bow < room && bow + self.bend(a, b, across.run(s, t)) < room
    }

    /// How far (mm) the face's surface is at most from straight along the way from `a` to `b`: over
    /// the box of parameters that holds the stretch between them, their two centres and the stretch
    /// `opposite`, for a step as long as the longest of the three. Infinite where that is not known.
    fn bend(&self, a: &Place, b: &Place, opposite: Option<Run>) -> f64 {
        if matches!(
            self.surface,
            SurfaceEval::Eval(EvalSurface::Plane { .. }, _)
        ) {
            return 0.0;
        }
        let Some(along) = self.sides.get(a.side).and_then(|side| side.run(a.s, b.s)) else {
            return f64::INFINITY;
        };
        let period = self.surface.domain().period;
        // A centre is as near its own place as it can be round the surface, and what it touches
        // again as near to the centre.
        let (from, to) = (
            nearby(a.uv, along.from, period),
            nearby(b.uv, along.to, period),
        );
        let mut runs = vec![along, Run::between(from, to)];
        runs.extend(opposite.map(|run| {
            let first = nearby(run.from, from, period);
            run.moved([first[0] - run.from[0], first[1] - run.from[1]])
        }));
        let mut all = along;
        let mut step = [0.0_f64; 2];
        for run in runs {
            all = all.with(run);
            step = [0, 1].map(|d| {
                let of = |x: &[f64; 2]| x.get(d).copied().unwrap_or(f64::NAN);
                of(&step).max((of(&run.to) - of(&run.from)).abs())
            });
        }
        let ([u0, v0], [u1, v1]) = (all.low, all.high);
        self.surface
            .bend([[u0, u1], [v0, v1]])
            .map_or(f64::INFINITY, |bend| bend.bow(step))
    }

    /// `best`'s circle moved along its side to where it is largest in the stretch it was tried in
    /// (golden section).
    fn sharpened(&self, best: &Found, reach: f64) -> Place {
        const GOLDEN: f64 = 0.618_033_988_749_894_9;
        let ([mut a, mut b], mut found) = (best.within, best.place);
        let side = found.side;
        let mut radius = |s: f64| {
            let Some(place) = self.place(side, s, reach) else {
                return 0.0;
            };
            if place.radius > found.radius * (1.0 + SAME) {
                found = place;
            }
            place.radius
        };
        let (mut c, mut d) = (b - GOLDEN * (b - a), a + GOLDEN * (b - a));
        let (mut rc, mut rd) = (radius(c), radius(d));
        for _ in 0..MAX_SHARPEN {
            if rc >= rd {
                (b, d, rd) = (d, c, rc);
                c = b - GOLDEN * (b - a);
                rc = radius(c);
            } else {
                (a, c, rc) = (c, d, rd);
                d = a + GOLDEN * (b - a);
                rd = radius(d);
            }
        }
        found
    }

    /// The largest circle that touches the boundary at `s` of `side`, at most of radius `reach`.
    fn place(&self, side: usize, s: f64, reach: f64) -> Option<Place> {
        let walk = self.sides.get(side)?.start.walk(self.surface, s)?;
        let done = |c: Centre, opposite: Option<Nearest>| Place {
            side,
            s,
            radius: c.radius,
            centre: c.point,
            uv: c.uv,
            opposite: opposite.map(|n| (n.side, n.s)),
        };
        // The largest centre whose ball holds no boundary, and the smallest radius known not to
        // do.
        let mut free = Centre {
            radius: 0.0,
            uv: walk.uv,
            point: walk.point,
        };
        let mut over: Option<f64> = None;
        // What the last ball that held boundary held.
        let mut touched: Option<Nearest> = None;
        let mut radius = reach.min(self.size);
        for _ in 0..MAX_WALK {
            let Some(centre) = self.centre(&walk, &free, radius) else {
                // Past where the surface goes on: half way back.
                over = Some(radius);
                touched = None;
                radius = 0.5 * (free.radius + radius);
                if radius - free.radius <= TOUCH * radius {
                    break;
                }
                continue;
            };
            let mut near = self.nearest(centre.point)?;
            if radius >= reach && near.distance >= radius * (1.0 - TOUCH) {
                // That the face is not narrow rests on this ball alone: it is proved.
                near = self.certain(centre.point, radius, near)?;
            }
            if near.distance >= radius * (1.0 - TOUCH) {
                if radius >= reach {
                    return Some(done(centre, None));
                }
                if let Some(t) = touched {
                    // The ball that just touches what the larger one held.
                    return Some(done(centre, Some(t)));
                }
                free = centre;
                radius = match over {
                    None => (2.0 * radius).min(reach),
                    Some(o) => 0.5 * (radius + o),
                };
            } else {
                over = Some(radius);
                touched = Some(near);
                radius = self.touching(&walk, &free, &centre, near.point);
            }
            if over.is_some_and(|o| o - free.radius <= TOUCH * o) {
                break;
            }
        }
        Some(done(free, touched))
    }

    /// The radius between `free`'s and `held`'s at which the ball of the walk just touches `q`,
    /// a point the ball of `held` holds.
    fn touching(&self, walk: &Walk, free: &Centre, held: &Centre, q: Vec3) -> f64 {
        let (mut lo, mut hi) = (free.radius, held.radius);
        // On a plane the walk is straight and this is the radius: |c − q| = r for c = p + r e.
        let straight = |c: &Centre| {
            let to = q - walk.point;
            let e = (c.point - walk.point) / c.radius;
            to.len2() / (2.0 * e.dot(to))
        };
        let mut last = *held;
        for _ in 0..MAX_WALK {
            let mut r = straight(&last);
            if !(r > lo && r < hi) {
                r = 0.5 * (lo + hi);
            }
            let Some(c) = self.centre(walk, free, r) else {
                hi = r;
                last = *held;
                if hi - lo <= 0.1 * TOUCH * hi {
                    break;
                }
                continue;
            };
            let gap = c.point.dist(q) - r;
            if gap.abs() <= 0.01 * TOUCH * r || hi - lo <= 0.01 * TOUCH * hi {
                return r;
            }
            if gap > 0.0 {
                lo = r;
            } else {
                hi = r;
            }
            last = c;
        }
        lo
    }

    /// The centre at `radius` on the walk, sought from `from`: the point of the surface in the
    /// walk's plane that far from its place (Newton's method). `None` where there is none near.
    fn centre(&self, walk: &Walk, from: &Centre, radius: f64) -> Option<Centre> {
        let domain = self.surface.domain();
        let mut uv = from.uv;
        // What rounding leaves of a distance this far from the origin counts as none.
        let near = 1e-10 * radius + 1e-14 * walk.point.len();
        for _ in 0..MAX_NEWTON {
            let (p, su, sv) = self.surface.derivs(uv[0], uv[1])?;
            let to = p - walk.point;
            let away = to.len();
            let out = if away > 1e-3 * radius {
                to / away
            } else {
                walk.inward
            };
            let (off, short) = (to.dot(walk.along), radius - away);
            if off.abs() <= near && short.abs() <= near {
                // On the walk's own side of its place, and no further on than a walk can go.
                let went = p.dist(from.point);
                return (to.dot(walk.inward) > 0.0
                    && went <= 4.0 * (radius - from.radius).abs() + near)
                    .then_some(Centre {
                        radius,
                        uv,
                        point: p,
                    });
            }
            let (a, b, c, d) = (
                su.dot(walk.along),
                sv.dot(walk.along),
                su.dot(out),
                sv.dot(out),
            );
            let det = a * d - b * c;
            let step = [(-off * d - short * b) / det, (short * a + off * c) / det];
            for ((x, by), (range, period)) in uv
                .iter_mut()
                .zip(step)
                .zip(domain.range.iter().zip(domain.period))
            {
                *x += by;
                let Some((lo, hi)) = *range else { continue };
                if let Some(period) = period {
                    *x -= ((*x - lo) / period).floor() * period;
                }
                *x = x.max(lo).min(hi);
            }
            if !(uv[0].is_finite() && uv[1].is_finite()) {
                return None;
            }
        }
        None
    }

    /// The nearest point of the boundary to `p`.
    fn nearest(&self, p: Vec3) -> Option<Nearest> {
        let mut best: Option<Nearest> = None;
        // The boxes still to open, each with how far it is, its level and its place there; the
        // nearest of a level is opened first.
        let mut waiting = vec![(0.0, self.boxes.len().checked_sub(1)?, 0)];
        while let Some((apart, level, i)) = waiting.pop() {
            // The edge is within `sag` of its pieces: what is further off cannot be nearer.
            let within = best.map_or(f64::INFINITY, |b| b.distance) + self.sag;
            if apart > within {
                continue;
            }
            if level > 0 {
                let below = self.boxes.get(level - 1)?;
                let from = waiting.len();
                for (j, b) in below.iter().enumerate().skip(i * BLOCK).take(BLOCK) {
                    let apart = to_box(p, b.0, b.1);
                    if apart <= within {
                        waiting.push((apart, level - 1, j));
                    }
                }
                if let Some(some) = waiting.get_mut(from..) {
                    some.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
            } else {
                best = self.nearest_in(self.blocks.get(i)?, p, best);
            }
        }
        best
    }

    /// `best`, or the nearest point to `p` on the pieces of `block` where that is nearer.
    fn nearest_in(&self, block: &Block, p: Vec3, mut best: Option<Nearest>) -> Option<Nearest> {
        let Some(side) = self.sides.get(block.side) else {
            return best;
        };
        let mut pieces: Vec<_> = self
            .pieces_of(block)
            .map(|(a, b)| (dist_to_segment(p, a.1, b.1), a, b))
            .collect();
        pieces.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (apart, a, b) in pieces {
            if best.is_some_and(|b| apart > b.distance + self.sag) {
                break;
            }
            let n = self.nearest_on(side, block.side, [a, b], p);
            if best.is_none_or(|b| n.distance < b.distance) {
                best = Some(n);
            }
        }
        best
    }

    /// The pieces of `block`, each its two points.
    fn pieces_of(&self, block: &Block) -> impl Iterator<Item = ((f64, Vec3), (f64, Vec3))> + '_ {
        let points = self.sides.get(block.side).map(|side| &side.points);
        let points = points.into_iter().flatten().skip(block.first);
        points
            .clone()
            .copied()
            .zip(points.skip(1).copied())
            .take(BLOCK)
    }

    /// The point nearest to `p` on the edge along the piece from `a` to `b` of side `i`.
    fn nearest_on(
        &self,
        side: &Side,
        i: usize,
        [(s0, p0), (s1, p1)]: [(f64, Vec3); 2],
        p: Vec3,
    ) -> Nearest {
        let at = foot_on_segment(p, p0, p1);
        // The nearest point lies on the piece or a little past it.
        let past = 0.5 * (s1 - s0);
        let (mut lo, mut hi) = ((s0 - past).max(0.0), (s1 + past).min(1.0));
        let mut s = (s0 + (s1 - s0) * at).max(lo).min(hi);
        let mut best: Option<Nearest> = None;
        let mut last = hi - lo;
        for _ in 0..MAX_NEAREST {
            let Some((q, d)) = side.start.at(self.surface, s) else {
                break;
            };
            let distance = q.dist(p);
            if best.is_none_or(|b| distance < b.distance) {
                best = Some(Nearest {
                    distance,
                    side: i,
                    s,
                    point: q,
                });
            }
            // The distance falls along the edge while it still runs toward `p`.
            let toward = (p - q).dot(d);
            if toward > 0.0 {
                lo = s;
            } else if toward < 0.0 {
                hi = s;
            } else {
                break;
            }
            let step = toward / d.len2();
            let mut next = s + step;
            if !(next > lo && next < hi) || step.abs() > 0.5 * last {
                next = 0.5 * (lo + hi);
            }
            last = (next - s).abs();
            if last <= 1e-13 || hi - lo <= 1e-13 {
                break;
            }
            s = next;
        }
        best.unwrap_or_else(|| {
            // Where the edge itself cannot be read just there, the piece stands for it.
            let point = p0 + (p1 - p0) * at;
            Nearest {
                distance: point.dist(p),
                side: i,
                s,
                point,
            }
        })
    }

    /// `near`, the nearest point of the boundary to `p` met, where no other is proved to lie in the
    /// ball of `radius` round `p` by more than twice [`TOUCH`]; otherwise a point that does. Each
    /// piece of the boundary is halved until its bow leaves it outside or a point of it is inside.
    /// `None` where neither comes out.
    fn certain(&self, p: Vec3, radius: f64, near: Nearest) -> Option<Nearest> {
        let held = radius * (1.0 - TOUCH);
        let clear = radius * (1.0 - 2.0 * TOUCH) - self.rounding;
        let mut boxes = vec![(self.boxes.len().checked_sub(1)?, 0)];
        let mut looked_at = 0usize;
        while let Some((level, i)) = boxes.pop() {
            let (lo, hi) = *self.boxes.get(level)?.get(i)?;
            if to_box(p, lo, hi) > radius + self.sag {
                continue;
            }
            if let Some(below) = level.checked_sub(1) {
                let count = self.boxes.get(below)?.len();
                boxes.extend((i * BLOCK..count.min((i + 1) * BLOCK)).map(|j| (below, j)));
                continue;
            }
            let block = self.blocks.get(i)?;
            let side = self.sides.get(block.side)?;
            for (a, b) in self.pieces_of(block) {
                if dist_to_segment(p, a.1, b.1) > radius + self.sag {
                    continue;
                }
                let mut open = vec![(side.part([a.0, b.0])?, [a.1, b.1])];
                while let Some((part, [a, b])) = open.pop() {
                    let apart = dist_to_segment(p, a, b);
                    if apart >= clear && apart - part.bow(self.surface)? >= clear {
                        continue;
                    }
                    looked_at += 1;
                    if looked_at > MAX_PIECES.1 {
                        return None;
                    }
                    let [first, second] = part.halved();
                    let s = second.s[0];
                    let (point, _) = side.start.at(self.surface, s)?;
                    let distance = point.dist(p);
                    if distance < held {
                        return Some(Nearest {
                            distance,
                            side: block.side,
                            s,
                            point,
                        });
                    }
                    open.push((first, [a, point]));
                    open.push((second, [point, b]));
                }
            }
        }
        Some(near)
    }
}

impl Part {
    /// How far (mm) the edge along this part is at most from the straight line between its ends on
    /// `surface`.
    ///
    /// The trim lies in the hull of its control points, so each of its points is off the straight
    /// line between its own ends, in the parameters, by no more than the control points are, and the
    /// surface moves by no more than its first derivatives allow over that. Along the straight
    /// line the surface bends by no more than its second derivatives allow.
    fn bow(&self, surface: &SurfaceEval) -> Option<f64> {
        let run = self.run()?;
        let bend = surface.bend([[run.low[0], run.high[0]], [run.low[1], run.high[1]]])?;
        let [a, b] = [0, 1].map(|d| {
            let of = |x: &[f64; 2]| x.get(d).copied().unwrap_or(f64::NAN);
            of(&run.to) - of(&run.from)
        });
        let [mu, mv] = bend.first;
        let long = (mu * a) * (mu * a) + (mv * b) * (mv * b);
        let mut off = 0.0_f64;
        for [u, v] in self.uv() {
            let (du, dv) = (u - run.from[0], v - run.from[1]);
            let at = if long > 0.0 {
                (((mu * a) * (mu * du) + (mv * b) * (mv * dv)) / long).clamp(0.0, 1.0)
            } else {
                0.0
            };
            off = off.max(bend.shift([du - a * at, dv - b * at]));
        }
        let most = |d: usize| {
            let of = |x: &[f64; 2]| x.get(d).map_or(f64::NAN, |x| x.abs());
            of(&run.low).max(of(&run.high))
        };
        let rounding = gamma(32) * bend.shift([most(0), most(1)]);
        let bow = bend.bow([a, b]) + off + rounding;
        bow.is_finite().then_some(bow)
    }

    /// The trim's control points in the parameters.
    fn uv(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.trim.iter().map(|[u, v, _, w]| [u / w, v / w])
    }

    /// The parameters it runs through.
    fn run(&self) -> Option<Run> {
        self.uv().map(|uv| Run::between(uv, uv)).reduce(Run::with)
    }

    /// Its two halves.
    fn halved(&self) -> [Part; 2] {
        let [a, b] = self.s;
        let m = 0.5 * (a + b);
        let (first, second) = halves(&self.trim);
        [([a, m], first), ([m, b], second)].map(|(s, trim)| Part { s, trim })
    }

    /// The part of it from `a` to `b`, both on it.
    fn cut(&self, [a, b]: [f64; 2]) -> Part {
        let [from, to] = self.s;
        let mut trim = self.trim.clone();
        if b < to {
            trim = split_at(&trim, (b - from) / (to - from)).0;
        }
        if a > from {
            trim = split_at(&trim, (a - from) / (b.min(to) - from)).1;
        }
        Part { s: [a, b], trim }
    }
}

impl Run {
    /// Straight from `from` to `to`.
    fn between(from: [f64; 2], to: [f64; 2]) -> Run {
        Run {
            from,
            to,
            low: [from[0].min(to[0]), from[1].min(to[1])],
            high: [from[0].max(to[0]), from[1].max(to[1])],
        }
    }

    /// From where this one starts to where `next` ends, round both.
    fn with(self, next: Run) -> Run {
        let ([u0, v0], [u1, v1]) = (self.low, self.high);
        Run {
            from: self.from,
            to: next.to,
            low: [u0.min(next.low[0]), v0.min(next.low[1])],
            high: [u1.max(next.high[0]), v1.max(next.high[1])],
        }
    }

    /// The same run the other way.
    fn reversed(self) -> Run {
        Run {
            from: self.to,
            to: self.from,
            ..self
        }
    }

    /// The same run `by` further on.
    fn moved(self, by: [f64; 2]) -> Run {
        let on = |x: [f64; 2]| [x[0] + by[0], x[1] + by[1]];
        Run {
            from: on(self.from),
            to: on(self.to),
            low: on(self.low),
            high: on(self.high),
        }
    }
}

impl<'q> Side<'q> {
    /// The edge with the trim `pcurve`, run the way its loop does, sampled where it turns.
    fn of_edge(surface: &SurfaceEval, pcurve: &'q Curve2, forward: bool) -> Result<Side<'q>> {
        let [a, b] = pcurve.interval().ok_or_else(unread)?;
        let ends = if forward { [a, b] } else { [b, a] };
        let mut side = Side {
            start: Start::Edge { pcurve, ends },
            parts: parts(pcurve, ends).ok_or_else(unread)?,
            points: Vec::new(),
            length: 0.0,
        };
        side.follow(surface, f64::INFINITY)?;
        Ok(side)
    }

    /// Sample an edge: points along it, the straight lines between them proved to be within `sag`
    /// of it, and its direction turning by less than [`PIECE_TURN`] from one to the next. An infinite
    /// `sag` still follows its turns.
    fn follow(&mut self, surface: &SurfaceEval, sag: f64) -> Result<()> {
        let turn = det::cos(PIECE_TURN);
        let at = |s: f64| self.start.at(surface, s).ok_or_else(unread);
        let direction = |s: f64| {
            let (_, d) = self.start.at(surface, s)?;
            (d.len() > POINT).then_some(d)
        };
        let mut points = Vec::new();
        // The parts still to look at, each with its ends; the last is looked at first, so putting
        // the second half before the first keeps the points in order.
        let mut open = Vec::new();
        for part in self.parts.iter().rev() {
            let [a, b] = part.s;
            open.push((part.clone(), [at(a)?.0, at(b)?.0], 0u32));
        }
        points.extend(open.last().map(|(part, [a, _], _)| (part.s[0], *a)));
        while let Some((part, [pa, pb], depth)) = open.pop() {
            let [a, b] = part.s;
            let bent = match (direction(a), direction(b)) {
                (Some(da), Some(db)) => da
                    .normalized()
                    .zip(db.normalized())
                    .is_none_or(|(x, y)| x.dot(y) < turn),
                _ => false,
            };
            // A part that ends where it starts is looked at in the middle too.
            let turns = bent || (depth == 0 && pa.dist(pb) <= sag);
            let near = sag.is_infinite() || part.bow(surface).ok_or_else(unread)? <= sag;
            if near && !turns {
                points.push((b, pb));
            } else if depth < MAX_PIECES.0 && points.len() + open.len() < MAX_PIECES.1 {
                let [first, second] = part.halved();
                let (pm, _) = at(second.s[0])?;
                open.push((second, [pm, pb], depth + 1));
                open.push((first, [pa, pm], depth + 1));
            } else if near && points.len() < MAX_PIECES.1 {
                // It turns back at a point, which no halving straightens.
                points.push((b, pb));
            } else {
                return Err(too_many_turns());
            }
        }
        self.length = length(&points);
        self.points = points;
        Ok(())
    }

    /// The part of the edge from `a` to `b`, between two neighbouring knots of its trim.
    fn part(&self, [a, b]: [f64; 2]) -> Option<Part> {
        let m = 0.5 * (a + b);
        let after = self.parts.partition_point(|part| part.s[1] < m);
        Some(self.parts.get(after)?.cut([a, b]))
    }

    /// The parameters from `s` to `t` of the side, either way.
    fn run(&self, s: f64, t: f64) -> Option<Run> {
        if let Start::Corner { uv, .. } = self.start {
            return Some(Run::between(uv, uv));
        }
        let (a, b) = (s.min(t), s.max(t));
        let after = self.parts.partition_point(|part| part.s[1] <= a);
        // At the very end of the edge, its last part.
        let first = after.min(self.parts.len().checked_sub(1)?);
        let run = self
            .parts
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(i, part)| *i == first || part.s[0] < b)
            .filter_map(|(_, part)| part.cut([a.max(part.s[0]), b.min(part.s[1])]).run())
            .reduce(Run::with)?;
        Some(if s <= t { run } else { run.reversed() })
    }
}

/// The trim of an edge that runs from the parameter `ends[0]` to `ends[1]`, from knot to knot, in
/// the order the edge runs. `None` for one that is not a B-spline with weights above 0.
fn parts(pcurve: &Curve2, [a, b]: [f64; 2]) -> Option<Vec<Part>> {
    let (knots, trim): (_, Vec<_>) = match pcurve {
        Curve2::Spline { knots, points } => (
            knots,
            points.iter().map(|[u, v]| [*u, *v, 0.0, 1.0]).collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|[u, v, w]| [*u, *v, 0.0, *w])
                .collect(),
        ),
    };
    let s = |t: f64| (t - a) / (b - a);
    let mut parts: Vec<_> = bezier_spans(knots, &trim, [a.min(b), a.max(b)])?
        .into_iter()
        .map(|([t0, t1], trim)| Part {
            s: [s(t0), s(t1)],
            trim,
        })
        .collect();
    if a > b {
        parts.reverse();
        for part in &mut parts {
            part.s.reverse();
            part.trim.reverse();
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// `uv` moved by whole periods to where it is nearest to `to`.
fn nearby(uv: [f64; 2], to: [f64; 2], [pu, pv]: [Option<f64>; 2]) -> [f64; 2] {
    let near = |x: f64, to: f64, period: Option<f64>| {
        period.map_or(x, |period| x + ((to - x) / period).round() * period)
    };
    [near(uv[0], to[0], pu), near(uv[1], to[1], pv)]
}

impl Start<'_> {
    /// The point `s` along the edge, on the face's surface, and its derivative by `s`; a corner is
    /// itself.
    fn at(&self, surface: &SurfaceEval, s: f64) -> Option<(Vec3, Vec3)> {
        match self {
            Start::Edge { .. } => self.frame(surface, s).map(|(_, p, d, _)| (p, d)),
            Start::Corner { point, .. } => Some((*point, Vec3::ZERO)),
        }
    }

    /// An edge's parameters on the surface at `s`, its point, its derivative by `s` and the
    /// surface's normal there, not of unit length.
    fn frame(&self, surface: &SurfaceEval, s: f64) -> Option<([f64; 2], Vec3, Vec3, Vec3)> {
        let Start::Edge {
            pcurve,
            ends: [a, b],
        } = self
        else {
            return None;
        };
        // The ends themselves: a sum rounded past them has no point.
        let t = if s <= 0.0 {
            *a
        } else if s >= 1.0 {
            *b
        } else {
            a + (b - a) * s
        };
        let (uv, along) = pcurve::eval_d1(pcurve, t)?;
        let (p, su, sv) = surface.derivs(uv[0], uv[1])?;
        let d = (su * along[0] + sv * along[1]) * (b - a);
        (p.is_finite() && d.is_finite()).then_some((uv, p, d, su.cross(sv)))
    }

    /// Whether the edge is a pole of the surface: its `points` lie within `reach` of one another,
    /// and at each of them the surface is proved to collapse to within that along one of its
    /// parameters. A short edge anywhere else is none.
    fn is_pole(&self, surface: &SurfaceEval, points: &[(f64, Vec3)], reach: f64) -> bool {
        let Some((_, first)) = points.first() else {
            return false;
        };
        points.iter().all(|(s, p)| {
            p.dist(*first) <= reach
                && self.frame(surface, *s).is_some_and(|(uv, ..)| {
                    let flat = surface.pole_if_certified(uv, reach);
                    flat.is_ok_and(|[u, v]| u || v)
                })
        })
    }

    /// The parameters at `s` and the point there.
    fn from(&self, surface: &SurfaceEval, s: f64) -> Option<([f64; 2], Vec3)> {
        match self {
            Start::Edge { .. } => self.frame(surface, s).map(|(uv, p, ..)| (uv, p)),
            Start::Corner { uv, point, .. } => Some((*uv, *point)),
        }
    }

    /// The way into the face at `s`: square to the edge, on the side its loop keeps the face
    /// (its left, seen against the surface's normal).
    fn walk(&self, surface: &SurfaceEval, s: f64) -> Option<Walk> {
        match self {
            Start::Edge { .. } => {
                let (uv, point, d, n) = self.frame(surface, s)?;
                let along = unit(d)?;
                Some(Walk {
                    uv,
                    point,
                    inward: unit(n.cross(along))?,
                    along,
                })
            }
            Start::Corner {
                uv,
                point,
                normal,
                first,
                turn,
            } => {
                let (sin, cos) = det::sin_cos(turn * s);
                let inward = *first * cos + normal.cross(*first) * sin;
                Some(Walk {
                    uv: *uv,
                    point: *point,
                    inward,
                    along: inward.cross(*normal),
                })
            }
        }
    }
}

/// The corner between `edge` and `next`, the one after it round the loop, where it points into the
/// face: `None` where the boundary runs straight on, turns the other way, or the two do not meet
/// (a pole between them).
fn corner<'q>(surface: &SurfaceEval, edge: &Start<'q>, next: &Start<'q>) -> Option<Start<'q>> {
    let (_, p, arrives, _) = edge.frame(surface, 1.0)?;
    let (uv, q, leaves, n) = next.frame(surface, 0.0)?;
    let (arrives, leaves, normal) = (unit(arrives)?, unit(leaves)?, unit(n)?);
    let turn = det::atan2(arrives.cross(leaves).dot(normal), arrives.dot(leaves));
    let near = 1e-3 * edge.at(surface, 0.5)?.0.dist(p).max(1e-6);
    (turn < -CORNER && p.dist(q) <= near).then(|| Start::Corner {
        uv,
        point: q,
        normal,
        first: normal.cross(arrives),
        turn,
    })
}

/// The refusal of a face with a boundary the evaluator does not read.
fn unread() -> SolidError {
    unsupported("the face's boundary cannot be evaluated")
}

/// How often the loops use each edge: twice for the seam where the face's surface meets itself.
fn uses_of(loops: &[Loop]) -> BTreeMap<usize, usize> {
    let mut count = BTreeMap::new();
    for l in loops {
        if let Loop::Edges(uses) = l {
            for u in uses {
                *count.entry(u.edge).or_insert(0) += 1;
            }
        }
    }
    count
}

/// The unit vector along `v`, however short.
fn unit(v: Vec3) -> Option<Vec3> {
    let long = v.len();
    (long.is_finite() && long > 0.0).then(|| v / long)
}

/// The length of the line through `points`.
fn length(points: &[(f64, Vec3)]) -> f64 {
    let ends = points.iter().zip(points.iter().skip(1));
    ends.map(|(a, b)| a.1.dist(b.1)).sum()
}

/// How long the line through `points` is between `s0` and `s1`, and how far it bows from the
/// straight line between its points there.
fn stretch(points: &[(f64, Vec3)], s0: f64, s1: f64) -> (f64, f64) {
    let (Some(a), Some(b)) = (on_line(points, s0), on_line(points, s1)) else {
        return (f64::INFINITY, f64::INFINITY);
    };
    let from = points.partition_point(|(s, _)| *s <= s0);
    let between = points.iter().skip(from).take_while(|(s, _)| *s < s1);
    let (mut last, mut long, mut bow) = (a, 0.0, 0.0_f64);
    for (_, p) in between {
        long += last.dist(*p);
        bow = bow.max(p.dist(a + (b - a) * foot_on_segment(*p, a, b)));
        last = *p;
    }
    (long + last.dist(b), bow)
}

/// The point at `s` of the line through `points`.
fn on_line(points: &[(f64, Vec3)], s: f64) -> Option<Vec3> {
    let after = points.partition_point(|(t, _)| *t < s);
    let b = points.get(after).or_else(|| points.last())?;
    let a = points.get(after.saturating_sub(1))?;
    let span = b.0 - a.0;
    let t = if span > 0.0 { (s - a.0) / span } else { 0.0 };
    Some(a.1 + (b.1 - a.1) * t.clamp(0.0, 1.0))
}

/// A box that holds nothing.
fn empty_box() -> (Vec3, Vec3) {
    let far = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    (far, -far)
}

/// The box from `lo` to `hi` grown to hold `p`.
fn grown(lo: Vec3, hi: Vec3, p: Vec3) -> (Vec3, Vec3) {
    (
        Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
        Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
    )
}

/// How far `p` is from the box from `lo` to `hi`, 0 inside it.
fn to_box(p: Vec3, lo: Vec3, hi: Vec3) -> f64 {
    let off = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
    Vec3::new(
        off(p.x, lo.x, hi.x),
        off(p.y, lo.y, hi.y),
        off(p.z, lo.z, hi.z),
    )
    .len()
}

#[cfg(test)]
mod tests;
