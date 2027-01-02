//! (not in the fork, tangency-labs/solidcraft#41611) A round that a hole parts from the faces it
//! rolls on.
//!
//! A hole near a rounded corner can open the round from side to side. What is left of the round
//! rolls on one face only, or no longer reaches the moved face, so no piece is a blend, and the
//! move left the round where it was with nothing said: a wrong part. Such a round is found here,
//! and the move that would leave it behind refused, so that it is made with the hole filled first
//! and drilled again after it (`through_holes`).

use super::holes::{cylinder_of, same_cylinder, Cylinder};
use super::{
    edge, face_across, face_edges, neighbours, outward_normal, Followed, Move,
    OffsetFacesExecutive, OffsetFacesRefusal, TrimmedRounds, TANGENCY_TOL_DEG,
};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::offset::offset_executive::consumed;
use crate::topology::brep::p1::faces as all_faces;
use crate::topology::{Brep, FaceId};

/// Why the move is refused where such a hole cannot be filled and drilled again.
const CUT_BY_A_HOLE: &str = "a hole cuts through the round beside a moved face, so the round \
     cannot follow it: move the face before making the hole";

/// A round on a cylinder that a hole parts from the faces it rolls on.
struct CutRound {
    /// Whether it is on a convex edge.
    convex: bool,
    /// Whether it turns a right angle or less ([`super::Followed::at_corner`]).
    at_corner: bool,
    /// Whether one face of it still lies beside both planes: the hole took only a part of a
    /// contact line.
    one_piece: bool,
}

/// A face on a cylinder that touches the moved plane.
struct Round {
    face: FaceId,
    cylinder: Cylinder,
    /// Which way it looks ([`facing`]).
    way: f64,
}

/// The cylinder that face `f` lies on, and which way the face looks: 1 away from the axis, -1
/// towards it.
pub(super) fn facing(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<(Cylinder, f64)>> {
    let Some(cylinder) = cylinder_of(k, b, f, tol)? else {
        return Ok(None);
    };
    let Some(radial) = radial_at(k, b, f, &cylinder)? else {
        return Ok(None);
    };
    Ok(outward_normal(k, b, f)?.map(|(_, n)| (cylinder, n.dot(radial).signum())))
}

/// The direction from the axis of `cylinder` to the middle of face `f`.
fn radial_at(k: &Kernel, b: &Brep, f: FaceId, cylinder: &Cylinder) -> Result<Option<Vec3>> {
    let Some((at, _)) = outward_normal(k, b, f)? else {
        return Ok(None);
    };
    let from = at - cylinder.origin;
    Ok((from - cylinder.axis * cylinder.axis.dot(from))
        .unitize()
        .ok())
}

/// How far a plane that a cylinder of radius `r` meets within [`TANGENCY_TOL_DEG`] of tangent may
/// be from touching it.
fn slack(r: f64, tol: f64) -> f64 {
    tol + r * (1.0 - det::cos(TANGENCY_TOL_DEG * (crate::math::PI / 180.0)))
}

/// The direction from the axis of a round's cylinder, which looks `way`, to where it touches the
/// plane; `None` where it touches it nowhere, or from behind.
pub(super) fn touches(
    plane: &consumed::Plane,
    cylinder: &Cylinder,
    way: f64,
    tol: f64,
) -> Option<Vec3> {
    let along = plane.normal.dot(cylinder.axis).abs();
    let apart = plane.normal.dot(plane.origin - cylinder.origin) - way * cylinder.radius;
    let tangent = along <= det::sin(TANGENCY_TOL_DEG * (crate::math::PI / 180.0))
        && apart.abs() <= slack(cylinder.radius, tol);
    tangent.then_some(plane.normal * way)
}

/// The rounds on `plane` around the hole whose wall holds `start`, and every face around it; the
/// wall is one cylinder facing its axis that meets none of them smoothly. No round for any other
/// face. The wall's pieces are added to `seen`.
fn rounds_around_hole(
    k: &Kernel,
    b: &mut Brep,
    start: FaceId,
    plane: &consumed::Plane,
    seen: &mut Vec<FaceId>,
    tol: f64,
) -> Result<(Vec<Round>, Vec<FaceId>)> {
    let none = (Vec::new(), Vec::new());
    let Some((cylinder, way)) = facing(k, b, start, tol)? else {
        return Ok(none);
    };
    if way > 0.0 {
        return Ok(none);
    }
    let mut wall = vec![start];
    let mut around = Vec::new();
    let mut mouth = Vec::new();
    let mut i = 0;
    while let Some(&f) = wall.get(i) {
        i += 1;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                continue;
            };
            if wall.contains(&g) || around.contains(&g) {
                continue;
            }
            if let Some(other) = cylinder_of(k, b, g, tol)? {
                if same_cylinder(&cylinder, &other, tol) {
                    wall.push(g);
                    continue;
                }
            }
            around.push(g);
            mouth.push(e);
        }
    }
    seen.extend(wall);
    let mut rounds = Vec::new();
    for &face in &around {
        if let Some((cylinder, way)) = facing(k, b, face, tol)? {
            if touches(plane, &cylinder, way, tol).is_some() {
                rounds.push(Round {
                    face,
                    cylinder,
                    way,
                });
            }
        }
    }
    if rounds.is_empty() {
        return Ok(none);
    }
    for e in mouth {
        if edge::is_manifold(b, e)? && edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            return Ok(none);
        }
    }
    Ok((rounds, around))
}

/// The round beside the plane face `moved` that a hole parts from it or from the other plane it
/// rolls on, or `None`; those that `follow` it are none, nor are those that are `faces` moved too.
fn cut_round_beside(
    k: &Kernel,
    b: &mut Brep,
    moved: FaceId,
    faces: &[FaceId],
    follow: &[Followed],
    tol: f64,
) -> Result<Option<CutRound>> {
    let Some(plane) = consumed::plane(b, moved)? else {
        return Ok(None);
    };
    // the faces that may be the wall of such a hole: beside the moved face, where the hole took the
    // whole contact line, or beside a round on it
    let mut starts = neighbours(b, moved)?;
    for f in starts.clone() {
        if let Some((cylinder, way)) = facing(k, b, f, tol)? {
            if touches(&plane, &cylinder, way, tol).is_some() {
                starts.extend(neighbours(b, f)?);
            }
        }
    }
    let mut seen = vec![moved];
    for start in starts {
        if seen.contains(&start) {
            continue;
        }
        let (rounds, around) = rounds_around_hole(k, b, start, &plane, &mut seen, tol)?;
        for round in rounds {
            if faces.contains(&round.face) || follow.iter().any(|x| x.blend == Some(round.face)) {
                continue;
            }
            if let Some(cut) = parted(k, b, &plane, &round, &around, tol)? {
                return Ok(Some(cut));
            }
        }
    }
    Ok(None)
}

/// The face of `round` as what a hole left of a round between the moved `plane` and another: the
/// round turns less than half a circle between the two, the face lies on that side of the cylinder,
/// and it is no small end of a link, which its sides do not carry along
/// ([`super::small_end_of_cut_link`]).
fn parted(
    k: &Kernel,
    b: &Brep,
    plane: &consumed::Plane,
    round: &Round,
    around: &[FaceId],
    tol: f64,
) -> Result<Option<CutRound>> {
    let (cylinder, way) = (&round.cylinder, round.way);
    let Some(to_moved) = touches(plane, cylinder, way, tol) else {
        return Ok(None);
    };
    let Some(middle) = radial_at(k, b, round.face, cylinder)? else {
        return Ok(None);
    };
    // the round's pieces beside the hole, and the planes beside the hole or beside a piece
    let mut near = around.to_vec();
    let mut whole = Vec::new();
    for &g in around {
        let Some((other, facing)) = facing(k, b, g, tol)? else {
            continue;
        };
        if facing * way > 0.0 && same_cylinder(cylinder, &other, tol) {
            let beside = neighbours(b, g)?;
            near.extend(beside.iter().copied());
            whole.push(beside);
        }
    }
    let level = det::sin(TANGENCY_TOL_DEG * (crate::math::PI / 180.0));
    for (i, &g) in near.iter().enumerate() {
        if near.iter().take(i).any(|&had| had == g) {
            continue;
        }
        let Some(other) = consumed::plane(b, g)? else {
            continue;
        };
        let Some(to_other) = touches(&other, cylinder, way, tol) else {
            continue;
        };
        if to_moved.cross(to_other).length() <= level {
            continue;
        }
        let between = to_moved + to_other;
        if middle.dot(between) < to_moved.dot(between) {
            continue;
        }
        let mut one_piece = false;
        for beside in &whole {
            let mut touched = [false; 2];
            for &x in beside {
                if let Some(p) = consumed::plane(b, x)? {
                    if let Some(to) = touches(&p, cylinder, way, tol) {
                        touched[0] |= (to - to_moved).length() <= level;
                        touched[1] |= (to - to_other).length() <= level;
                    }
                }
            }
            one_piece |= touched == [true; 2];
        }
        if larger_end(k, b, [plane, &other], cylinder, way, tol)? {
            continue;
        }
        return Ok(Some(CutRound {
            convex: way > 0.0,
            at_corner: to_moved.dot(to_other) >= -level,
            one_piece,
        }));
    }
    Ok(None)
}

/// Whether a larger cylinder of the body that looks the same way touches both `planes` too: the
/// large end of a link whose small end is on `cylinder`.
fn larger_end(
    k: &Kernel,
    b: &Brep,
    planes: [&consumed::Plane; 2],
    cylinder: &Cylinder,
    way: f64,
    tol: f64,
) -> Result<bool> {
    for f in all_faces(b, None)? {
        let Some((other, facing)) = facing(k, b, f, tol)? else {
            continue;
        };
        if facing * way > 0.0
            && other.radius > cylinder.radius + tol
            && planes
                .iter()
                .all(|p| touches(p, &other, way, tol).is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a hole parts a round from one of the plane `faces` that the round touches, or several
/// holes that run into each other do ([`cut_round_beside`] asks for one hole, and for the other
/// plane beside it too).
///
/// # Errors
///
/// Those of the topology queries.
pub(crate) fn holes_cut_a_round_beside(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    tol: f64,
) -> Result<bool> {
    for &moved in faces {
        let Some(plane) = consumed::plane(b, moved)? else {
            continue;
        };
        let mut seen = vec![moved];
        let mut walls = neighbours(b, moved)?;
        let mut i = 0;
        while let Some(&wall) = walls.get(i) {
            i += 1;
            if seen.contains(&wall) || !facing(k, b, wall, tol)?.is_some_and(|(_, way)| way < 0.0) {
                continue;
            }
            let (rounds, _) = rounds_around_hole(k, b, wall, &plane, &mut Vec::new(), tol)?;
            if rounds.iter().any(|round| !faces.contains(&round.face)) {
                return Ok(true);
            }
            seen.push(wall);
            walls.extend(neighbours(b, wall)?);
        }
    }
    Ok(false)
}

impl OffsetFacesExecutive {
    /// (not in the fork, tangency-labs/solidcraft#41611) Refuses the move `how` of `faces` where a
    /// round beside one of them, none of those that `follow` it, would stay behind because a hole
    /// cuts through it ([`cut_round_beside`]). A lug's tip may stay where the face moves into the body
    /// ([`TrimmedRounds`]), so there the move is made again with it left.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`]; those of the topology queries.
    pub(super) fn refuse_cut_rounds(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        follow: &[Followed],
        how: Move<'_>,
        tol: f64,
    ) -> Result<()> {
        if self.inside_only || !matches!(how, Move::By { .. }) {
            return Ok(());
        }
        for &moved in faces {
            let Some(cut) = cut_round_beside(k, b, moved, faces, follow, tol)? else {
                continue;
            };
            let stays = self.trimmed == TrimmedRounds::Stay;
            if stays && cut.one_piece {
                continue;
            }
            if cut.convex && !cut.at_corner && self.inward {
                if stays {
                    continue;
                }
                self.trimmed = TrimmedRounds::Met;
            }
            return Err(self.refuse(OffsetFacesRefusal::Unsupported, CUT_BY_A_HOLE, None));
        }
        Ok(())
    }
}
