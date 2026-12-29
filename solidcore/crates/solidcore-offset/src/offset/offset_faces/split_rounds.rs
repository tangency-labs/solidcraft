//! (not in the fork, tangency-labs/solidcraft#41440) A round of a moved face that a hole cuts right
//! through: a hole drilled at a plate's rounded corner opens through the round and leaves a piece of
//! it on either side, or on one side only where it also takes the line the round ends at.
//!
//! Neither piece is a blend between two faces any more, so none follows the move: the side would
//! move and its corner stay behind. A round hole is filled for the move and drilled again
//! (`cut_rounds`, tangency-labs/solidcraft#41611), before this is asked; what is left for it are a slot
//! or a notch, and a hole that cannot be filled.

use std::collections::BTreeSet;

use super::{consumed, level, neighbours, Level, TANGENCY_TOL_DEG};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::topology::{Brep, FaceId};

/// A round's cylinder: a point of its axis, its unit axis, its radius, and 1 where it bulges out of
/// the body or -1 where it is hollow.
#[derive(Clone, Copy)]
struct Round {
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    sign: f64,
}

impl Round {
    fn of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Self>> {
        Ok(match level(k, b, f)? {
            Some(Level::Cylinder {
                origin,
                axis,
                radius,
                sign,
            }) => Some(Self {
                origin,
                axis,
                radius,
                sign,
            }),
            _ => None,
        })
    }

    fn is(&self, other: &Self, tol: f64) -> bool {
        let off = other.origin - self.origin;
        self.sign == other.sign
            && (self.radius - other.radius).abs() <= tol
            && self.axis.cross(other.axis).length() <= angle()
            && (off - self.axis * off.dot(self.axis)).length() <= tol
    }

    /// Whether it runs into the plane `p` smoothly.
    fn touches(&self, p: consumed::Plane, tol: f64) -> bool {
        self.axis.dot(p.normal).abs() <= angle()
            && ((self.origin - p.origin).dot(p.normal) + self.sign * self.radius).abs() <= tol
    }
}

fn angle() -> f64 {
    det::sin(TANGENCY_TOL_DEG * (crate::math::PI / 180.0))
}

/// The cosine of the least angle between two faces that a round lies between.
fn least_turn() -> f64 {
    det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0))
}

/// What a hole's wall beside the face `f` runs to: the wall is walked from face to face, up to the
/// flat faces the round `round` ends on or runs into, and its pieces. The last two are returned.
fn past_walls(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    round: &Round,
    tol: f64,
) -> Result<BTreeSet<FaceId>> {
    let mut found = BTreeSet::new();
    let mut seen = BTreeSet::from([f]);
    let mut walls = Vec::new();
    let mut at = f;
    loop {
        for g in neighbours(b, at)? {
            if !seen.insert(g) {
                continue;
            }
            let flat = consumed::plane(b, g)?;
            if flat.is_some_and(|p| p.normal.cross(round.axis).length() <= angle()) {
                continue;
            }
            let stops = flat.is_some_and(|p| round.touches(p, tol))
                || Round::of(k, b, g)?.is_some_and(|r| r.is(round, tol));
            if !stops {
                walls.push(g);
            } else if at != f {
                found.insert(g);
            }
        }
        let Some(next) = walls.pop() else {
            return Ok(found);
        };
        at = next;
    }
}

/// Whether a piece of `round` with the faces `beside` it runs into a flat face level with `own`, and
/// into another at an angle to it: a round no hole has cut through there.
fn is_whole(
    b: &Brep,
    beside: &[FaceId],
    round: &Round,
    own: consumed::Plane,
    tol: f64,
) -> Result<bool> {
    let (mut level, mut across) = (false, false);
    for &g in beside {
        if let Some(p) = consumed::plane(b, g)? {
            if round.touches(p, tol) {
                let cos = p.normal.dot(own.normal);
                level |= cos >= least_turn();
                across |= cos.abs() < least_turn();
            }
        }
    }
    Ok(level && across)
}

/// Whether a hole has cut a round between the flat face `moved` and another flat face right
/// through, none of its pieces in `faces`.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn split_round(k: &Kernel, b: &Brep, moved: FaceId, faces: &[FaceId], tol: f64) -> Result<bool> {
    let Some(own) = consumed::plane(b, moved)? else {
        return Ok(false);
    };
    for f in crate::topology::brep::p1::faces(b, None)? {
        let Some(round) = Round::of(k, b, f)? else {
            continue;
        };
        if faces.contains(&f) || !round.touches(own, tol) {
            continue;
        }
        // its pieces across the walls beside it, each with what lies past those walls
        let mut pieces = vec![(f, past_walls(k, b, f, &round, tol)?)];
        let mut next = 0;
        while let Some((_, past)) = pieces.get(next) {
            next += 1;
            for g in past.clone() {
                if !pieces.iter().any(|(piece, _)| *piece == g)
                    && Round::of(k, b, g)?.is_some_and(|r| r.is(&round, tol))
                {
                    pieces.push((g, past_walls(k, b, g, &round, tol)?));
                }
            }
        }
        if pieces.iter().any(|(piece, _)| faces.contains(piece)) {
            continue;
        }
        let mut beside = Vec::new();
        // the pieces a hole may have left. A whole round, this one or another boss's in line with
        // it, is none: the walk from it goes on over the body, to faces that only lie level with
        // those it touches. It may still end at a cut that parts the rest of its corner from the
        // moved face, and that rest is a piece of its own
        let mut cut = Vec::new();
        for (piece, past) in &pieces {
            let at = neighbours(b, *piece)?;
            if !is_whole(b, &at, &round, own, tol)? {
                cut.push((at.clone(), past));
            }
            beside.push(at);
        }
        let supports: BTreeSet<FaceId> = (pieces.iter().flat_map(|(_, past)| past))
            .chain(beside.iter().flatten())
            .copied()
            .filter(|&g| g != moved)
            .collect();
        for support in supports {
            let Some(other) = consumed::plane(b, support)? else {
                continue;
            };
            let cos = other.normal.dot(own.normal);
            if !round.touches(other, tol) || cos.abs() >= least_turn() {
                continue;
            }
            // a piece that runs into both is a whole round; the hole's pieces reach the two at
            // least past its wall
            let whole = (beside.iter()).any(|at| at.contains(&moved) && at.contains(&support));
            // (with no piece beside the moved face, the hole's wall ends that face, as a notch
            // ends it that parts a side: it moves up to there, and leaves no round behind)
            let left = beside.iter().any(|at| at.contains(&moved));
            let met =
                (cut.iter()).any(|(at, past)| at.contains(&support) || past.contains(&support));
            if !whole && left && met {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a hole has cut a round of one of the `moved` faces right through ([`split_round`]).
///
/// # Errors
///
/// Those of [`split_round`].
pub(super) fn any_split_round(k: &Kernel, b: &Brep, moved: &[FaceId], tol: f64) -> Result<bool> {
    for &f in moved {
        if split_round(k, b, f, moved, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}
