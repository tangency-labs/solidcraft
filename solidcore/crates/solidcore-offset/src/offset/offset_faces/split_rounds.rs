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
    consumed, face_across, face_edges, level, neighbours, outward_normal, stretch, Level,
    TANGENCY_TOL_DEG,
};
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p8::balls_agree;
use crate::topology::brep::seam_turn::{control_points, edge_arcs};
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

/// What a curved face lies on, to tell the pieces of one round from another.
enum Shape {
    /// The cylinder of a round.
    Round(Round),
    /// The ball of a corner patch: its centre and radius.
    Ball(Vec3, f64),
    /// The torus of a corner patch or of a round about a boss: its centre, its axis, and the
    /// radii of its ring and its tube.
    Ring(Vec3, Vec3, f64, f64),
    /// Any other surface (a round of a varying radius, a patch between rounds of three sizes),
    /// told by its control points: a cut leaves its pieces on one surface.
    Net(Vec<Vec3>),
    /// A curved surface that cannot be read (with no spline form): any other such one may be the
    /// same.
    Unknown,
}

impl Shape {
    /// The shape of face `f`, read off its surface also where that is stored as a spline or as a
    /// surface of revolution; `None` for a flat face.
    fn of(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Self>> {
        if consumed::plane(b, f)?.is_some() {
            return Ok(None);
        }
        if let Some(round) = Round::of(k, b, f)? {
            return Ok(Some(Self::Round(round)));
        }
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(Some(Self::Unknown));
        };
        let shape = match analytic_of(k, surface, tol)?.map(|s| s.implicit) {
            Some(Implicit::Plane { .. }) => return Ok(None),
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle: 0.0,
            }) => outward_normal(k, b, f)?.map(|(at, normal)| {
                let off = at - origin;
                Self::Round(Round {
                    origin,
                    axis,
                    radius,
                    sign: normal.dot(off - axis * axis.dot(off)).signum(),
                })
            }),
            Some(Implicit::Sphere { centre, radius }) => Some(Self::Ball(centre, radius)),
            Some(Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            }) => Some(Self::Ring(centre, axis, major, minor)),
            Some(Implicit::Cone { .. }) | None => match as_b_spline(k, surface)? {
                Some(form) => Some(Self::Net(form.control_point_net()?.points)),
                None => None,
            },
        };
        Ok(Some(shape.unwrap_or(Self::Unknown)))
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
            (Self::Net(a), Self::Net(c)) => {
                a.len() == c.len() && a.iter().zip(c).all(|(&p, &q)| (p - q).length() <= tol)
            }
            (Self::Unknown, Self::Unknown) => true,
            _ => false,
        }
    }

    /// Whether the face `g` on this shape lies further along the round it is than the piece
    /// `follows`, as the round of another part of the body does and a scrap a cut left beside what
    /// moves does not. Along a cylinder's axis it lies past the flat face `moved` too, and past each
    /// round among the `carried` faces along that axis (a corner may be of more arcs than one).
    /// Round the axis of a torus along `moved` (the rim of a boss or of a hole) it rounds a flat
    /// face of its own, level with `moved`. `false` where it is no such round, and where the reach
    /// of one of them is not known.
    fn is_past(
        &self,
        k: &Kernel,
        b: &Brep,
        g: FaceId,
        follows: FaceId,
        carried: &[(FaceId, Self)],
        moved: (FaceId, consumed::Plane),
        tol: f64,
    ) -> Result<bool> {
        match self {
            Self::Round(round) => {
                let Some(past) = along(k, b, g, round)? else {
                    return Ok(false);
                };
                let level = carried.iter().filter_map(|(f, shape)| match shape {
                    Self::Round(r) if r.axis.cross(round.axis).length() <= angle() => Some(*f),
                    _ => None,
                });
                for f in level.chain([moved.0]) {
                    match along(k, b, f, round)? {
                        Some(a) if a.1.min(past.1) - a.0.max(past.0) <= tol => {}
                        _ => return Ok(false),
                    }
                }
                Ok(true)
            }
            &Self::Ring(centre, axis, major, minor)
                if axis.cross(moved.1.normal).length() <= angle() =>
            {
                let mut rounds_its_own = false;
                for n in neighbours(b, g)? {
                    rounds_its_own |= n != moved.0
                        && consumed::plane(b, n)?.is_some_and(|p| {
                            p.normal.dot(moved.1.normal) >= least_turn()
                                && ((p.origin - centre).dot(p.normal).abs() - minor).abs() <= tol
                        });
                }
                if !rounds_its_own {
                    return Ok(false);
                }
                let [_, x, y] = axis.make_unit_ortho_vectors(None)?;
                let position = Axis2Placement::new(centre, x, y);
                let arcs = (
                    around(k, b, follows, &position)?,
                    around(k, b, g, &position)?,
                );
                let (Some(arcs), Some(past)) = arcs else {
                    return Ok(false);
                };
                let least = -tol / major.max(tol);
                let turn = 2.0 * crate::math::PI;
                let apart = |a: (f64, f64), c: (f64, f64)| {
                    (c.0 - a.0).rem_euclid(turn) - a.1 >= least
                        && (a.0 - c.0).rem_euclid(turn) - c.1 >= least
                };
                Ok(arcs.iter().all(|&a| past.iter().all(|&c| apart(a, c))))
            }
            _ => Ok(false),
        }
    }
}

/// The arcs round `position`'s axis that hold the edges of face `f`; `None` where they cannot tell.
fn around(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    position: &Axis2Placement,
) -> Result<Option<Vec<(f64, f64)>>> {
    let mut arcs = Vec::new();
    for e in face_edges(b, f)? {
        let Some(of_edge) = edge_arcs(k, b, position, e)? else {
            return Ok(None);
        };
        arcs.extend(of_edge);
    }
    Ok(Some(arcs))
}

/// How far face `f` reaches along `round`'s axis at most, by the control points of its edges, which
/// enclose them; `None` where they cannot tell.
fn along(k: &Kernel, b: &Brep, f: FaceId, round: &Round) -> Result<Option<(f64, f64)>> {
    let mut reach: Option<(f64, f64)> = None;
    for e in face_edges(b, f)? {
        let Some(points) = control_points(k, b, e)? else {
            return Ok(None);
        };
        for p in points {
            let h = (p - round.origin).dot(round.axis);
            reach = Some(reach.map_or((h, h), |(low, high)| (low.min(h), high.max(h))));
        }
    }
    Ok(reach)
}

/// Whether face `f` may lie on the cylinder of one of `rounds`, however its surface is stored: by its
/// first vertex, which then lies there too, within its tolerance. `true` where it has no vertex, and
/// where one of `rounds` is no cylinder.
fn may_be_on(b: &Brep, f: FaceId, rounds: &[(FaceId, Shape)], tol: f64) -> Result<bool> {
    let vertices = crate::topology::face::p4::vertices(b, f, None, false, None)?;
    let Some(&v) = vertices.first() else {
        return Ok(true);
    };
    let p = crate::topology::vertex::point(b, v)?;
    let slack = 10.0 * tol + crate::topology::vertex::tolerance(b, v)?;
    Ok(rounds.iter().any(|(_, shape)| match shape {
        Shape::Round(r) => {
            let off = p - r.origin;
            let out = (off - r.axis * off.dot(r.axis)).length();
            (out - r.radius).abs() <= slack
        }
        _ => true,
    }))
}

/// The curved faces that the translation `t` of the flat face `moved` carries along: those reached
/// from it across tangent edges, as [`stretch::plan`] reaches its cap, whose surfaces it changes.
fn carried(k: &Kernel, b: &mut Brep, moved: FaceId, t: Vec3, tol: f64) -> Result<BTreeSet<FaceId>> {
    let mut found = BTreeSet::new();
    let mut walk = vec![moved];
    while let Some(f) = walk.pop() {
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                continue;
            };
            if g != moved
                && !found.contains(&g)
                && consumed::plane(b, g)?.is_none()
                && edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?
                && stretch::changes(k, b, g, t, tol)? != Some(false)
            {
                found.insert(g);
                walk.push(g);
            }
        }
    }
    Ok(found)
}

/// Whether a round or a corner patch that the flat face `moved` takes along by `t` (along its
/// normal where that is `None`, for a move that turns it) would stay behind in part: a slot, a slit
/// or a notch has cut it right through ([`split_round`]), or a face that does not follow
/// ([`carried`]) lies on the same surface. A face further along the round than what follows stays
/// rightly ([`Shape::is_past`]): the round of a side set back behind a groove, of another boss in
/// line, or of the other half of a slotted boss.
///
/// # Errors
///
/// Those of the topology queries and of the evaluation.
pub(super) fn leaves_a_round(
    k: &Kernel,
    b: &mut Brep,
    moved: FaceId,
    t: Option<Vec3>,
    tol: f64,
) -> Result<bool> {
    let Some(own) = consumed::plane(b, moved)? else {
        return Ok(false);
    };
    let carried = carried(k, b, moved, t.unwrap_or(own.normal), tol)?;
    let mut shapes = Vec::new();
    for &f in &carried {
        if let Some(shape) = Shape::of(k, b, f, tol)? {
            shapes.push((f, shape));
        }
    }
    if !shapes.is_empty() {
        for g in crate::topology::brep::p1::faces(b, None)? {
            if carried.contains(&g) || !may_be_on(b, g, &shapes, tol)? {
                continue;
            }
            let Some(other) = Shape::of(k, b, g, tol)? else {
                continue;
            };
            for (f, shape) in &shapes {
                if shape.is(&other, tol)
                    && !shape.is_past(k, b, g, *f, &shapes, (moved, own), tol)?
                {
                    return Ok(true);
                }
            }
        }
    }
    split_round(k, b, moved, &[moved], true, tol)
}
