//! A sketch's region as scx holds a profile, for every operation that sweeps one: its segments in
//! scx's types, each still known by the number it was drawn with, and which of them go on one wall.
//!
//! A sweep reads its profile here ([`Profile::read`]), gives scx [`Profile::drawn`], and names the
//! walls that come back by the segments they were swept from ([`Profile::name_walls`]).

#![cfg_attr(not(test), expect(dead_code, reason = "for the operations that sweep a profile"))]

use std::f64::consts::TAU;

use cad_geom::numbered::{NumberedLoop, NumberedRegion, number_regions};
use cad_geom::prelude::*;
use cad_geom::sketch::outline_turns;
use scx_brep::{Document, FaceId};
use scx_num::frame::Sense;
use scx_num::vector2d::Point2;
use scx_planar::{Drawn, LoopId, Region, Segment, SegmentRef};
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::{BackendError, OneCurve, Region2, Seg2, Vec2};

use crate::primitive::side;
use crate::refusal::{fault, sorted};

/// How near a full turn an angle is one.
pub(crate) const FULL: f64 = 1e-9;
/// A closed curve that turns back by more than this many degrees where it meets its own start, a sharp
/// trailing edge, is two walls, as solidcore has it.
const SEAM_TURN: f64 = 169.9;

pub(crate) fn invalid(why: impl Into<String>) -> BackendError {
    BackendError::Invalid(why.into())
}

/// `region`'s segments, numbered as drawn.
pub(crate) fn numbered(region: &Region2) -> Result<NumberedRegion, BackendError> {
    number_regions(std::slice::from_ref(region)).pop().ok_or_else(|| invalid("no profile selected"))
}

/// Which segments of a loop go on the wall of the one before them (the first after the last): the
/// free-form ones of one degree that `one_curve` calls pieces of one curve.
pub(crate) fn one_wall(segs: &[Seg2], one_curve: OneCurve<'_>) -> Vec<bool> {
    let degree = |s: &Seg2| match *s {
        Seg2::Conic { .. } => Some(2),
        Seg2::Cubic { .. } => Some(3),
        Seg2::Bezier { n, .. } => Some(n),
        Seg2::Line { .. } | Seg2::Arc { .. } => None,
    };
    let n = segs.len();
    let before = segs.iter().cycle().skip(n.saturating_sub(1));
    let mut joined: Vec<bool> = before.zip(segs).map(|(s, t)| n > 1 && degree(s).is_some_and(|d| degree(t) == Some(d)) && one_curve(s, t)).collect();
    // One curve all the way round, from the one place it may have a corner.
    let mut corners = joined.iter().enumerate().filter(|(_, joined)| !**joined).map(|(i, _)| i);
    if let (start, None) = (corners.next().unwrap_or(0), corners.next())
        && n > 1
        && let (Some(first), Some(last)) = (segs.get(start), segs.get((start + n - 1) % n))
        && outline_turns(&[*last, *first]).last().is_some_and(|(turn, _)| turn.abs().to_degrees() > SEAM_TURN)
    {
        for broken in [start, (start + n / 2) % n] {
            if let Some(joined) = joined.get_mut(broken) {
                *joined = false;
            }
        }
    }
    joined
}

/// A profile as scx reads it, with the numbers its segments were drawn with.
///
/// scx may hold a segment in two halves, and takes a circle drawn in the outline out as a loop of its
/// own, so its segments are traced back to the ones it was given.
pub(crate) struct Profile {
    pub(crate) drawn: Drawn,
    numbers: Vec<Vec<Vec<usize>>>,
}

fn loop_place(l: LoopId) -> usize {
    match l {
        LoopId::Outer => 0,
        LoopId::Hole(k) => k + 1,
    }
}

impl Profile {
    /// `region` as scx reads it.
    ///
    /// # Errors
    /// A segment is no good, or the region crosses itself.
    pub(crate) fn read(what: &str, region: &NumberedRegion) -> Result<Profile, BackendError> {
        let segments = |l: &NumberedLoop| l.lp.segs.iter().map(segment).collect::<Result<Vec<_>, _>>();
        let outer = segments(&region.outer)?;
        let holes = region.holes.iter().map(segments).collect::<Result<Vec<_>, _>>()?;
        let drawn = Region::drawn(outer, holes, Document::default().resolution()).map_err(|e| sorted(what, e.kind(), e))?;
        Ok(Profile { drawn, numbers: region.loops().map(|l| l.from.clone()).collect() })
    }

    /// The numbers of the segment scx was given at `at`.
    pub(crate) fn numbers(&self, at: SegmentRef) -> Result<&[usize], BackendError> {
        let numbers = self.numbers.get(loop_place(at.in_loop)).and_then(|l| l.get(at.segment));
        numbers.map(Vec::as_slice).ok_or_else(|| fault("profile", "a segment the profile does not have"))
    }

    /// The given segment that segment `i` of loop `l` was made from.
    fn given(&self, l: usize, i: usize) -> Option<SegmentRef> {
        let in_loop = l.checked_sub(1).map_or(LoopId::Outer, LoopId::Hole);
        self.drawn.given(SegmentRef { in_loop, segment: i })
    }

    /// The numbers of what segment `i` of loop `l` was made from.
    pub(crate) fn built_from(&self, l: usize, i: usize) -> Result<&[usize], BackendError> {
        self.numbers(self.given(l, i).ok_or_else(|| fault("profile", "a wall of no segment"))?)
    }

    /// Adds to `roles` what each of `walls`, by loop and segment as scx holds them, was swept from.
    pub(crate) fn name_walls(&self, walls: &[Vec<FaceId>], roles: &mut Vec<(FaceId, FaceOrigin)>) -> Result<(), BackendError> {
        for (l, walls) in walls.iter().enumerate() {
            for (i, &wall) in walls.iter().enumerate() {
                roles.extend(self.built_from(l, i)?.iter().map(|&segment| side(wall, segment)));
            }
        }
        Ok(())
    }

    /// `joined`, which says of each given segment whether it goes on the wall of the one before it,
    /// said of the segments as scx holds them: the second half of one always goes on its first.
    pub(crate) fn joins(&self, joined: &[Vec<bool>]) -> Vec<Vec<bool>> {
        let mut joins = self.drawn.joins();
        for (l, joins) in joins.iter_mut().enumerate() {
            let n = joins.len();
            for (i, join) in joins.iter_mut().enumerate() {
                if let (false, Some(at), Some(before)) = (*join, self.given(l, i), self.given(l, (i + n - 1) % n)) {
                    let given = joined.get(loop_place(at.in_loop));
                    let follows = given.is_some_and(|g| before.segment == (at.segment + g.len() - 1) % g.len());
                    *join = follows && before.in_loop == at.in_loop && given.and_then(|g| g.get(at.segment)).copied().unwrap_or(false);
                }
            }
        }
        joins
    }
}

/// `s` as scx's segment. A whole circle keeps its start, where the wall's seam comes to be.
pub(crate) fn segment(s: &Seg2) -> Result<Segment, BackendError> {
    let at = |p: Vec2| Point2::new(p.x, p.y);
    match *s {
        Seg2::Line { a, b } => Ok(Segment::line(at(a), at(b))),
        Seg2::Arc { center, radius, start, sweep } => {
            let bad = || invalid(format!("an arc of radius {radius} over {sweep}"));
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.abs() <= TAU + FULL) {
                return Err(bad());
            }
            let sense = if sweep > 0.0 { Sense::Forward } else { Sense::Reversed };
            if sweep.abs() < TAU - FULL {
                return Ok(Segment::arc(at(center), at(s.start()), at(s.end()), sense));
            }
            Segment::circle_seamed_at(at(center), radius, at(s.start()), sense).ok_or_else(bad)
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Ok(Segment::cubic(at(p0), at(p1), at(p2), at(p3))),
        Seg2::Conic { a, apex, b, w } => Segment::conic(at(a), at(apex), at(b), w).ok_or_else(|| invalid(format!("a conic of weight {w}"))),
        Seg2::Bezier { n, ref p } => {
            let points: Vec<Point2> = p.iter().take(usize::from(n) + 1).map(|&q| at(q)).collect();
            match points[..] {
                [a, b] => Some(Segment::line(a, b)),
                [a, c, b] => Segment::conic(a, c, b, 1.0),
                [a, c, d, b] => Some(Segment::cubic(a, c, d, b)),
                _ => Segment::bezier(&points),
            }
            .ok_or_else(|| invalid(format!("a curve of degree {n}")))
        }
    }
}
