//! (not in the fork, #38221) Rounds in two halves, split along the seam of their cylinder where a
//! hole cuts that seam: joined into one face before the move, so that they follow the moved plane.
//!
//! A round made by joining (or cutting) a whole cylinder has the cylinder's own seam wherever its
//! frame puts it, and is two faces where the seam crosses it. Neither half is a blend between two
//! planes, so the move left both behind, beside a step, without a word. Where the seam lies is the
//! cylinder's parameterisation, not a feature of the body: the halves are turned off it and joined
//! ([`join_across_seam_pieces`]). A hole through the round cuts the seam into pieces, all taken out
//! together, and the hole is an inner outline of the one round. The round's surface is then trimmed
//! to it, as the search for its contact lines reads them at the surface's ends.
//!
//! The move is then the ordinary one. Where that refuses with a hole through the round (its rim
//! reaches the sharp corner the planes meet at once the round is off), the holes whose rims are
//! inner outlines are filled, each face run on across its own outline, the plane moves with its
//! round, and the holes are drilled again along their own walls. The filled body drilled where it
//! stands must be the body as it was, or the first refusal stands.
//!
//! Only a round between two planes that turns less than half a circle: a slot's end, a link's end,
//! and any half that a picked face is stay as they were.

use super::holes::{cylinder_of, same_cylinder, Cylinder};
use super::{
    edge, face_across, face_edges, keep, level, marked_moved, neighbours, put, FollowedBlendMark,
    Level, OffsetFacesExecutive, OffsetFacesRefusal, MARK_MOVED, TANGENCY_TOL_DEG,
};
use crate::blend::feature_executive::{defeature_and_rebuild, remove_patch_rims, RebuildBrepType};
use crate::blend::identify_fillet::{identify_fillet, IdentifyFilletOptions};
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::Attribute;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::object::NotifyOperation;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{det, PI};
use crate::offset::offset_executive::consumed;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::faces as all_faces;
use crate::topology::brep::p2::{brep_ref, is_manifold_solid, notify, NotifyArg};
use crate::topology::brep::p3::with_kernel_callbacks;
use crate::topology::brep::seam_turn::{join_across_seam_pieces, seam_split, SeamSplit};
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

/// The most the filled body drilled again may differ in volume from the body as it was, as a share
/// of the drill's.
const SAME_VOLUME: f64 = 1e-6;

/// The accuracy those volumes are measured with.
const VOLUME_ACCURACY: f64 = 1e-10;

/// The two halves of a cylinder's face split along its seam, and every edge between them.
struct Halves {
    split: SeamSplit,
    pieces: Vec<EdgeId>,
    ends: Vec<VertexId>,
}

/// A hole right through the body, each rim a whole inner outline of the face it opens on.
struct Bore {
    /// Its wall's pieces.
    wall: Vec<FaceId>,
    cylinder: Cylinder,
    /// The wall's extent along the axis, from the cylinder's origin.
    reach: [f64; 2],
    /// What the wall's pieces carry, merged, for the one face the drill leaves
    /// ([`merged_attributes`]).
    attributes: Vec<Attribute>,
}

/// `f` and the face across its seam, where more than one edge parts them and all of them lie on the
/// seam; `None` for any other face.
fn halves_of(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Halves>> {
    let mut found: Option<Halves> = None;
    for e in face_edges(b, f)? {
        let Some(split) = seam_split(k, b, e, &[])? else {
            continue;
        };
        let halves = found.get_or_insert_with(|| Halves {
            split: split.clone(),
            pieces: Vec::new(),
            ends: Vec::new(),
        });
        if split.faces.iter().any(|g| !halves.split.faces.contains(g)) {
            return Ok(None);
        }
        halves.pieces.push(e);
        for v in split.ends {
            if !halves.ends.contains(&v) {
                halves.ends.push(v);
            }
        }
    }
    let Some(halves) = found.filter(|h| h.pieces.len() > 1) else {
        return Ok(None);
    };
    let [one, other] = halves.split.faces;
    for e in face_edges(b, one)? {
        if face_across(b, e, one)? == Some(other) && !halves.pieces.contains(&e) {
            return Ok(None);
        }
    }
    Ok(Some(halves))
}

/// Trims the surface of face `f` to the face.
fn trim_to_face(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    let naming = b.naming();
    let recorded = b.geometry_owner_keys().clone();
    let keys =
        |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
    crate::topology::face::p1::shrink_geometry(k, b, f, &keys)
}

/// Whether face `f`, its surface trimmed to it, is a round between two planes that meet at an angle:
/// it turns less than half a circle, and no larger cylinder of the body that faces the same way
/// touches both planes too (the small end of a link, which its sides do not carry along).
fn rounds_two_planes(k: &Kernel, b: &mut Brep, f: FaceId, tol: f64) -> Result<bool> {
    let Some(SurfaceKind::Cone(c)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
        return Ok(false);
    };
    let turn = c.rev().anal_uv_domain.u_interval().length();
    if turn.is_nan() || turn >= 180.0 - TANGENCY_TOL_DEG {
        return Ok(false);
    }
    let options = IdentifyFilletOptions {
        tol_3d: tol,
        tangency_tol_deg: TANGENCY_TOL_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: false,
    };
    let id = identify_fillet(k, b, f, &options)?;
    if !id.is_fillet {
        return Ok(false);
    }
    let mut sides: Vec<(FaceId, consumed::Plane)> = Vec::new();
    for &e in id.rail_edges_min.iter().chain(&id.rail_edges_max) {
        let Some(side) = face_across(b, e, f)? else {
            return Ok(false);
        };
        if sides.iter().any(|&(had, _)| had == side) {
            continue;
        }
        let Some(plane) = consumed::plane(b, side)? else {
            return Ok(false);
        };
        sides.push((side, plane));
    }
    let Some(Level::Cylinder {
        origin,
        axis,
        radius,
        sign,
    }) = level(k, b, f)?
    else {
        return Ok(false);
    };
    if sides.len() != 2 {
        return Ok(false);
    }
    // two edges within the tangency angle leave this share of the radius between plane and cylinder
    let slack = 1.0 - det::cos(TANGENCY_TOL_DEG * (PI / 180.0));
    for g in all_faces(b, None)? {
        let Some(Level::Cylinder {
            origin: at,
            axis: along,
            radius: larger,
            sign: way,
        }) = level(k, b, g)?
        else {
            continue;
        };
        let apart = at - origin;
        if way * sign > 0.0
            && larger > radius + tol
            && axis.cross(along).length() <= slack
            && (apart - axis * axis.dot(apart)).length() > tol
            && sides.iter().all(|(_, p)| {
                (p.normal.dot(at - p.origin) + sign * larger).abs() <= tol + larger * slack
            })
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The faces across the tangent edges of `f`.
fn tangent_beside(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for e in face_edges(b, f)? {
        if !edge::is_manifold(b, e)? || !edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            continue;
        }
        if let Some(g) = face_across(b, e, f)? {
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    Ok(out)
}

/// What the faces `pieces` of one wall carry, merged as when faces are joined into one: the first
/// is told of each other one, so each attribute's own rule joins the two.
fn merged_attributes(k: &mut Kernel, b: &mut Brep, pieces: &[FaceId]) -> Result<Vec<Attribute>> {
    let Some((&first, others)) = pieces.split_first() else {
        return Ok(Vec::new());
    };
    if !others.is_empty() {
        with_kernel_callbacks(k, b, |_, b, env| {
            for &other in others {
                let data = [
                    Some(NotifyArg::Entity(EntityRef::Face(first))),
                    Some(NotifyArg::Entity(EntityRef::Face(other))),
                    Some(NotifyArg::Object(brep_ref(b))),
                ];
                notify(b, env, None, NotifyOperation::MergeInBrep, data)?;
            }
            Ok(())
        })?;
    }
    Ok(keep(b, EntityRef::Face(first)))
}

/// Whether the axis of `other` runs within `tol` of the axis of `bore` at both ends of `reach`. Two
/// drillings that meet at a small angle are one cylinder to [`same_cylinder`] where they cross, and
/// one drill does not make both.
fn on_one_axis(bore: &Cylinder, other: &Cylinder, reach: [f64; 2], tol: f64) -> bool {
    reach.iter().all(|&r| {
        let off = bore.origin + bore.axis * r - other.origin;
        (off - other.axis * off.dot(other.axis)).length() <= tol
    })
}

/// The hole whose wall holds `start`, or `None` where the wall is not one cylinder facing its axis,
/// or an edge of it is not a rim that is an inner outline of the face across it.
fn bore_from(k: &mut Kernel, b: &mut Brep, start: FaceId, tol: f64) -> Result<Option<Bore>> {
    let Some(cylinder) = cylinder_of(k, b, start, tol)? else {
        return Ok(None);
    };
    let mut wall = vec![start];
    let mut others: Vec<Cylinder> = Vec::new();
    let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
    let mut ii = 0usize;
    while let Some(&f) = wall.get(ii) {
        ii += 1;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                // the wall's own seam, or an edge that is not manifold
                if edge::faces(b, e, None)?.iter().all(|&x| x == f) {
                    continue;
                }
                return Ok(None);
            };
            if wall.contains(&g) {
                continue;
            }
            if let Some(other) = cylinder_of(k, b, g, tol)? {
                if same_cylinder(&cylinder, &other, tol) {
                    wall.push(g);
                    others.push(other);
                    continue;
                }
            }
            // (its outer outline alone: a rim there is the end of the face, not a hole in it)
            if crate::topology::face::p4::edges(b, g, None, true, None)?.contains(&e) {
                return Ok(None);
            }
            // the rim lies within its control points
            let Some(curve) = edge::create_trimmed_nurbs_curve(k, b, e)? else {
                return Ok(None);
            };
            let CurveKind::BSpline(c) = curve.kind() else {
                return Ok(None);
            };
            for p in c.control_polygon()?.0 {
                let at = (p - cylinder.origin).dot(cylinder.axis);
                reach = [reach[0].min(at), reach[1].max(at)];
            }
        }
    }
    let through = reach.iter().all(|r| r.is_finite()) && reach[1] - reach[0] > tol;
    if !through || !others.iter().all(|o| on_one_axis(&cylinder, o, reach, tol)) {
        return Ok(None);
    }
    Ok(Some(Bore {
        attributes: merged_attributes(k, b, &wall)?,
        wall,
        cylinder,
        reach,
    }))
}

/// The first hole ([`bore_from`]) through a round beside one of the planes `moved`.
fn first_bore(k: &mut Kernel, b: &mut Brep, moved: &[FaceId], tol: f64) -> Result<Option<Bore>> {
    for &m in moved {
        for round in tangent_beside(k, b, m)? {
            for g in neighbours(b, round)? {
                if g == m || moved.contains(&g) {
                    continue;
                }
                if let Some(bore) = bore_from(k, b, g, tol)? {
                    return Ok(Some(bore));
                }
            }
        }
    }
    Ok(None)
}

impl Bore {
    /// Cuts the hole out of `b`, the drill `past` both ends of the wall as it was. Returns how many
    /// faces that added.
    fn drill(&self, k: &mut Kernel, b: &mut Brep, past: f64) -> Result<usize> {
        let had = all_faces(b, None)?.len();
        let Cylinder {
            origin,
            axis,
            radius,
            x_axis,
        } = self.cylinder;
        let x = match x_axis {
            Some(x) => x,
            None if axis.x.abs() < 0.9 => axis.normal_in_plane(Vec3::new(1.0, 0.0, 0.0)),
            None => axis.normal_in_plane(Vec3::new(0.0, 1.0, 0.0)),
        };
        let from = self.reach[0] - past;
        let mut frame = Axis2Placement::default();
        frame.set_canonical(origin + axis * from, x, axis.cross(x))?;
        let mut tool = create_cylinder_on(k, &frame, radius, self.reach[1] + past - from)?;
        for f in all_faces(&tool, None)? {
            if consumed::plane(&tool, f)?.is_none() {
                put(&mut tool, &self.attributes, Some(EntityRef::Face(f)))?;
            }
        }
        let body = std::mem::take(b);
        *b = boolean_difference(k, body, tool)?;
        b.refresh_cached_topology();
        Ok(all_faces(b, None)?.len().saturating_sub(had))
    }
}

impl OffsetFacesExecutive {
    /// (not in the fork, #38221) Joins the rounds beside the planes among `faces` that a holed seam
    /// splits into two halves; whether there was one. A round that does not join, or is none
    /// ([`rounds_two_planes`]), stays as it is.
    ///
    /// # Errors
    ///
    /// Those of the topology queries; a cancellation or an unported call of the join.
    pub(super) fn join_split_rounds(
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        tol: f64,
    ) -> Result<bool> {
        let mut any = false;
        for &moved in faces {
            if consumed::plane(b, moved)?.is_none() {
                continue;
            }
            for f in tangent_beside(k, b, moved)? {
                // (the other half of a round just joined is gone)
                if b.face(f).is_err() {
                    continue;
                }
                let Some(halves) = halves_of(k, b, f)? else {
                    continue;
                };
                if halves.split.faces.iter().any(|g| faces.contains(g)) {
                    continue;
                }
                let joined = b.with_rollback(
                    |b| {
                        let round = join_across_seam_pieces(
                            k,
                            b,
                            &halves.pieces,
                            halves.split.faces,
                            &halves.ends,
                            &halves.split.turned,
                        )?;
                        trim_to_face(k, b, round)?;
                        b.refresh_cached_topology();
                        Ok(is_manifold_solid(b)? && rounds_two_planes(k, b, round, tol)?)
                    },
                    |r| matches!(r, Ok(true)),
                );
                match joined {
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(true) => any = true,
                    Ok(false) | Err(_) => {}
                }
            }
        }
        Ok(any)
    }

    /// (not in the fork, #38221) The move of `faces`, a round beside them just joined
    /// ([`Self::join_split_rounds`]): the ordinary move, and where that refuses the move with the
    /// holes through the round filled and drilled again. That failing too, the first refusal
    /// stands.
    ///
    /// # Errors
    ///
    /// Those of the ordinary move; a cancellation.
    pub(super) fn move_joined_rounds(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<()> {
        let first = match b.with_rollback(
            |b| self.offset_whole_rounds(k, b, faces, distance, tol),
            Result::is_ok,
        ) {
            Err(e) if !e.is_unported_or_cancelled() => e,
            r => return r,
        };
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        match b.with_rollback(
            |b| self.move_without_bores(k, b, faces, distance, tol),
            |r| matches!(r, Ok(true)),
        ) {
            Ok(true) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Ok(false) | Err(_) => self.stand_by(first, refusal, reason, followed),
        }
    }

    /// The move of `faces` with the holes through the rounds beside them filled, and drilled again
    /// after it. `false` where there is no such hole, one does not fill, no round follows, or a hole
    /// drilled again is not the one there was.
    fn move_without_bores(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        faces: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<bool> {
        for &f in faces {
            FollowedBlendMark::add(b, Some(EntityRef::Face(f)), MARK_MOVED)?;
        }
        let mut bores: Vec<(Bore, usize)> = Vec::new();
        // each filling takes a hole's wall off, so there are at most as many as faces
        while let Some(bore) = first_bore(k, b, &marked_moved(b)?, tol)? {
            let radius = bore.cylinder.radius;
            let past = 2.0 * distance.abs() + radius;
            let mut before = b.clone_standing_for_self()?;
            Self::fill_bore(k, b, &bore)?;
            let had = all_faces(&before, None)?.len();
            if all_faces(b, None)?.len() + bore.wall.len() != had || !is_manifold_solid(b)? {
                return Ok(false);
            }
            let mut again = b.clone_standing_for_self()?;
            let added = bore.drill(k, &mut again, past)?;
            if !is_manifold_solid(&again)? {
                return Ok(false);
            }
            let was = brep_volume_default(k, &mut before, VOLUME_ACCURACY)?;
            let is = brep_volume_default(k, &mut again, VOLUME_ACCURACY)?;
            let apart = (was - is).abs();
            let share = SAME_VOLUME * PI * radius * radius * (bore.reach[1] - bore.reach[0]);
            if apart.is_nan() || apart > share {
                return Ok(false);
            }
            bores.push((bore, added));
        }
        if bores.is_empty() {
            return Ok(false);
        }
        let moved = marked_moved(b)?;
        FollowedBlendMark::remove_from_topology(b)?;
        self.offset_whole_rounds(k, b, &moved, distance, tol)?;
        if self.followed == 0 {
            return Ok(false);
        }
        for (bore, added) in bores.iter().rev() {
            // (a drill that stops inside leaves its end as a face more, and one that reaches
            // another part of the body a second wall)
            let past = 2.0 * distance.abs() + bore.cylinder.radius;
            if bore.drill(k, b, past)? != *added || !is_manifold_solid(b)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Takes the wall of `bore` off `b` and runs each face it opened on across its rim, on the
    /// face's own surface; the rounds beside the moved planes trimmed to themselves again.
    fn fill_bore(k: &mut Kernel, b: &mut Brep, bore: &Bore) -> Result<()> {
        let before = all_faces(b, None)?;
        defeature_and_rebuild(
            k,
            b,
            &bore.wall,
            RebuildBrepType::ExtendSurface,
            RebuildBrepType::None,
        )?;
        b.refresh_cached_topology();
        let (laid, supports): (Vec<FaceId>, Vec<FaceId>) = all_faces(b, None)?
            .into_iter()
            .partition(|f| !before.contains(f) || bore.wall.contains(f));
        remove_patch_rims(k, b, &supports, &laid)?;
        b.refresh_cached_topology();
        for m in marked_moved(b)? {
            for f in tangent_beside(k, b, m)? {
                if matches!(level(k, b, f)?, Some(Level::Cylinder { .. })) {
                    trim_to_face(k, b, f)?;
                }
            }
        }
        b.refresh_cached_topology();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::geom::attribute::{
        ids, ApplicationValue, AttributeHandlers, AttributeValue, AttributeView, Behavior,
        ObjectKey, Placement,
    };
    use crate::primitive::api_primitives::create_box;

    const NAMES: u64 = ids::USER_1 + 41;

    /// An application's names, which a merge unites.
    #[derive(Debug, Clone, PartialEq)]
    struct Names(Vec<i64>);

    impl AttributeHandlers for Names {
        fn merge(
            &self,
            view: &AttributeView<'_>,
            orig1: ObjectKey,
            orig2: ObjectKey,
            merged: ObjectKey,
        ) -> Result<Vec<Placement>> {
            let mut all = Vec::new();
            for x in [orig1, orig2] {
                if let Some(n) = view
                    .find_attribute(x, NAMES)
                    .and_then(|(_, a)| a.application_value::<Self>())
                {
                    all.extend(n.0.iter().copied());
                }
            }
            let names = Self(all);
            Ok(vec![match view.find_attribute(merged, NAMES) {
                Some((handle, _)) => Placement::Edit {
                    handle,
                    value: AttributeValue::Application(ApplicationValue::new(names)),
                },
                None => Placement::Add {
                    on: merged,
                    attribute: Attribute::application(NAMES, Behavior::Copy, names),
                },
            }])
        }
    }

    /// The names of a wall in three pieces, 1, 2, and 3, all go to the one face drilled for it, and
    /// so does a number that only the last piece has. (A block's faces stand for the pieces: what
    /// they lie on is not read.)
    #[test]
    fn every_piece_of_a_wall_hands_on_what_it_carries() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let pieces: Vec<FaceId> = b.face_list().iter().copied().take(3).collect();
        for (i, &f) in (1..).zip(&pieces) {
            let names = Attribute::application(NAMES, Behavior::Copy, Names(vec![i]));
            b.add_attribute(EntityRef::Face(f), names).unwrap();
        }
        let last = EntityRef::Face(*pieces.last().unwrap());
        b.add_attribute(last, Attribute::long(NAMES + 1, 7, Behavior::Copy))
            .unwrap();
        let kept = merged_attributes(&mut k, &mut b, &pieces).unwrap();
        let names: Vec<_> = kept
            .iter()
            .filter_map(|a| a.application_value::<Names>())
            .collect();
        assert_eq!(names, [&Names(vec![1, 2, 3])]);
        let numbers: Vec<_> = kept
            .iter()
            .filter(|a| a.attribute_id() == NAMES + 1)
            .map(Attribute::long_value)
            .collect();
        assert_eq!(numbers, [Some(7)]);
    }

    /// Two drillings of one radius that cross at the origin, the second leaning 0.05 degrees: one
    /// cylinder where they cross, and 20 sin 0.05 degrees = 0.017 apart at the ends 20 away. The
    /// same axis run the other way from another of its points is one axis.
    #[test]
    fn drillings_that_meet_at_an_angle_are_not_one_bore() {
        let along = |origin: Vec3, axis: Vec3| Cylinder {
            origin,
            axis,
            radius: 1.0,
            x_axis: None,
        };
        let lean = 0.05 * (PI / 180.0);
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let bore = along(zero, Vec3::new(1.0, 0.0, 0.0));
        let leaning = along(zero, Vec3::new(det::cos(lean), det::sin(lean), 0.0));
        let same = along(Vec3::new(5.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0));
        for other in [&leaning, &same] {
            assert!(same_cylinder(&bore, other, 1e-6));
        }
        assert!(!on_one_axis(&bore, &leaning, [-20.0, 20.0], 1e-6));
        assert!(!on_one_axis(&bore, &leaning, [0.0, 20.0], 1e-6));
        assert!(on_one_axis(&bore, &same, [-20.0, 20.0], 1e-6));
    }
}
