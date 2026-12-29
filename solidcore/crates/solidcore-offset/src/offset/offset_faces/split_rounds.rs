//! (not in the fork, tangency-labs/solidcraft#41440) A round of a moved face that a hole cuts right
//! through: a hole drilled at a plate's rounded corner opens through the round and leaves a piece of
//! it on either side, or on one side only where it also takes the line the round ends at.
//!
//! Neither piece is a blend between two faces any more, so none follows the move: the side would
//! move and its corner stay behind. A round hole is filled for the move and drilled again
//! (`cut_rounds`, tangency-labs/solidcraft#41611), before this is asked; what is left for it are a slot
//! or a notch, and a hole that cannot be filled.
//!
//! The two moves that take the rounds beside a face along, the stretch and the one with the rounds off
//! (tangency-labs/solidcraft#33985), ask [`leaves_a_round`] instead, before any hole is filled.

use std::collections::BTreeSet;

use super::{
    consumed, face_across, face_edges, level, neighbours, outward_normal, Level, TANGENCY_TOL_DEG,
};
use crate::error::Result;
use crate::geom::content::ContentId;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p8::balls_agree;
use crate::topology::brep::seam_turn;
use crate::topology::{edge, Brep, FaceId};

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
/// into another at an angle to it: a round from side to side, though a cut may end it above or below.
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
/// through, none of its pieces in `faces`. With `spare_whole`, what lies past the walls beside a
/// whole piece ([`is_whole`]) does not count: from such a piece the walk goes on over the body, to
/// faces that only lie level with those the piece touches.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
fn split_round(
    k: &Kernel,
    b: &Brep,
    moved: FaceId,
    faces: &[FaceId],
    spare_whole: bool,
    tol: f64,
) -> Result<bool> {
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
        let mut cut = Vec::new();
        for (piece, past) in &pieces {
            let at = neighbours(b, *piece)?;
            if !(spare_whole && is_whole(b, &at, &round, own, tol)?) {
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
        if split_round(k, b, f, moved, false, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How far face `f` reaches along `round`'s axis at most, by the control points of its edges, which
/// enclose them; `None` where they cannot tell.
fn along(k: &Kernel, b: &Brep, f: FaceId, round: &Round) -> Result<Option<(f64, f64)>> {
    let mut reach: Option<(f64, f64)> = None;
    for e in face_edges(b, f)? {
        let Some(points) = seam_turn::control_points(k, b, e)? else {
            return Ok(None);
        };
        for p in points {
            let h = (p - round.origin).dot(round.axis);
            reach = Some(reach.map_or((h, h), |(low, high)| (low.min(h), high.max(h))));
        }
    }
    Ok(reach)
}

/// What a curved face lies on, to tell the pieces of one round from another.
enum Shape {
    /// The cylinder of a round.
    Round(Round),
    /// The ball of a corner patch: its centre and radius.
    Ball(Vec3, f64),
    /// The torus of a corner patch or of a round about a boss: its centre, its axis, and the
    /// radii of its ring and its tube.
    Ring(Vec3, Vec3, f64, f64),
    /// Any other surface (a round of a varying radius), told by its content: a cut leaves the
    /// pieces on one surface.
    Other(ContentId),
}

impl Shape {
    /// The shape of face `f`, read off its surface also where that is stored as a spline or as a
    /// surface of revolution; `None` for a flat face, and where it cannot be told.
    fn of(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Self>> {
        if consumed::plane(b, f)?.is_some() {
            return Ok(None);
        }
        if let Some(round) = Round::of(k, b, f)? {
            return Ok(Some(Self::Round(round)));
        }
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(None);
        };
        let other = surface.content_id().map(Self::Other);
        Ok(match analytic_of(k, surface, tol)?.map(|s| s.implicit) {
            Some(Implicit::Plane { .. }) => None,
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle: 0.0,
            }) => {
                let Some((at, normal)) = outward_normal(k, b, f)? else {
                    return Ok(other);
                };
                let off = at - origin;
                Some(Self::Round(Round {
                    origin,
                    axis,
                    radius,
                    sign: normal.dot(off - axis * axis.dot(off)).signum(),
                }))
            }
            Some(Implicit::Sphere { centre, radius }) => Some(Self::Ball(centre, radius)),
            Some(Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            }) => Some(Self::Ring(centre, axis, major, minor)),
            Some(Implicit::Cone { .. }) | None => other,
        })
    }

    fn is(&self, other: &Self, tol: f64) -> bool {
        match (self, other) {
            (Self::Round(a), Self::Round(c)) => a.is(c, tol),
            (&Self::Ball(a, r), &Self::Ball(c, s)) => balls_agree((a, r), (c, s), tol),
            (&Self::Ring(a, n, r, s), &Self::Ring(c, m, t, u)) => {
                (a - c).length() <= tol
                    && n.cross(m).length() <= angle()
                    && (r - t).abs() <= tol
                    && (s - u).abs() <= tol
            }
            (Self::Other(a), Self::Other(c)) => a == c,
            _ => false,
        }
    }
}

/// The faces that meet `f` smoothly.
fn smooth_neighbours(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut found = BTreeSet::new();
    for e in face_edges(b, f)? {
        if let Some(g) = face_across(b, e, f)? {
            if !found.contains(&g) && edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                found.insert(g);
            }
        }
    }
    Ok(found)
}

/// Whether a round beside the flat face `moved`, or a corner patch at its end, would stay behind in
/// part where the face takes its rounds along: a slot, a slit or a notch has cut it right through
/// ([`split_round`]), or another face lies on the same surface and is none of those that follow.
/// A face on a round's cylinder further along its axis stays rightly: the round of a side set back
/// behind a groove, or of another boss in line.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
pub(super) fn leaves_a_round(k: &Kernel, b: &mut Brep, moved: FaceId, tol: f64) -> Result<bool> {
    let Some(own) = consumed::plane(b, moved)? else {
        return Ok(false);
    };
    let own_neighbours = neighbours(b, moved)?;
    // what follows: the rounds beside the face, each with how far it reaches along its axis, and
    // the patches beside the face itself or at the end of one of those rounds
    let mut rounds = Vec::new();
    let mut ends = smooth_neighbours(k, b, moved)?;
    for &f in &own_neighbours {
        if let Some(Shape::Round(round)) = Shape::of(k, b, f, tol)? {
            if round.touches(own, tol) {
                ends.extend(smooth_neighbours(k, b, f)?);
                rounds.push((along(k, b, f, &round)?, round));
            }
        }
    }
    let mut patches = Vec::new();
    for &g in &ends {
        // (a cylinder that is none of the face's rounds is a round of its neighbour's)
        match Shape::of(k, b, g, tol)? {
            None | Some(Shape::Round(_)) => {}
            Some(patch) => patches.push(patch),
        }
    }
    if !(rounds.is_empty() && patches.is_empty()) {
        for g in crate::topology::brep::p1::faces(b, None)? {
            let Some(shape) = Shape::of(k, b, g, tol)? else {
                continue;
            };
            let Shape::Round(other) = shape else {
                if !ends.contains(&g) && patches.iter().any(|p| p.is(&shape, tol)) {
                    return Ok(true);
                }
                continue;
            };
            if own_neighbours.contains(&g) {
                continue;
            }
            for (reach, round) in rounds.iter().filter(|(_, r)| r.is(&other, tol)) {
                // (where the reach of one of the two is not known, they count as side by side)
                let apart = match (*reach, along(k, b, g, round)?) {
                    (Some(a), Some(c)) => a.1.min(c.1) - a.0.max(c.0) <= tol,
                    _ => false,
                };
                if !apart {
                    return Ok(true);
                }
            }
        }
    }
    split_round(k, b, moved, &[moved], true, tol)
}
