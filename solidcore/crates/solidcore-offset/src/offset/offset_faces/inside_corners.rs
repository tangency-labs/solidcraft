//! Not upstream (solidcraft#30027, solidcraft#37994): which inside corners a shell left sharp under
//! outer rounds a hair larger than the wall, for its note
//! ([`SimpleShell::sharp_inside`](crate::offset::offset_executive::p2::SimpleShell::sharp_inside)).
//! Nothing here changes the body or refuses it.

use super::{
    face_across, face_edges, found, inside_round_supports, round_inset, sharp_corners, Inset,
    SharpInside, OP,
};
use crate::blend::past_opening::same_implicit;
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::api_queries::edge_bounding_box;
use crate::query::face::p1::proved_face_box;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::topology::face::p2::surface;
use crate::topology::{Brep, FaceId};
use std::collections::BTreeMap;

/// The inside corners of a shell under outer rounds that the wall leaves some radius of, but too
/// little for a fillet. Not those the wall takes whole: their inside corner is sharp in any shell.
#[derive(Debug, Default)]
pub(in crate::offset) struct InsideCorners {
    /// Under the rounds taken off the cavity's source.
    pub(super) taken: Vec<SharpInside>,
    /// Under the rounds that stayed on it. The offset drops the inside round where its ends merge,
    /// and keeps it where they do not.
    left: Vec<LeftCorner>,
}

/// An inside corner under a round that stayed on the cavity's source.
#[derive(Debug)]
struct LeftCorner {
    corner: SharpInside,
    /// The surfaces beside the round, moved in by the wall: a sharp corner is an edge between them.
    walls: [Implicit; 2],
    /// A box that holds the round and its centre line, and with it that edge.
    near: Extent3d,
}

impl LeftCorner {
    /// The corner under the round `f` of `b`, between its faces `supports`; `None` where no point of
    /// the round or no box round it is found, or a face beside it is neither plane nor cone.
    fn under(
        k: &Kernel,
        b: &Brep,
        f: FaceId,
        supports: [FaceId; 2],
        corner: SharpInside,
        wall: f64,
    ) -> Result<Option<Self>> {
        let Some(at) = corner.at else {
            return Ok(None);
        };
        let [Some(one), Some(other)] = [
            plane_or_cone(b, supports[0])?.and_then(|s| moved_towards(&s, at, wall)),
            plane_or_cone(b, supports[1])?.and_then(|s| moved_towards(&s, at, wall)),
        ] else {
            return Ok(None);
        };
        let Some(mut near) = proved_face_box(k, b, f, &mut None)? else {
            return Ok(None);
        };
        near.expand_absolute(wall + corner.radius);
        Ok(Some(Self {
            corner,
            walls: [one, other],
            near,
        }))
    }

    /// Whether `shell` has an edge between the two walls here. `surfaces` are its planes and cones.
    fn is_sharp_in(
        &self,
        k: &Kernel,
        shell: &Brep,
        surfaces: &BTreeMap<FaceId, Implicit>,
    ) -> Result<bool> {
        let (tol, size) = (shell.tolerance(), self.near.size().length());
        let on = |f: FaceId, wall: &Implicit| {
            surfaces
                .get(&f)
                .is_some_and(|s| same_implicit(s, wall, tol, size))
        };
        let [one, other] = &self.walls;
        for &f in surfaces.keys().filter(|&&f| on(f, one)) {
            for e in face_edges(shell, f)? {
                k.check_cancelled(OP)?;
                let across = face_across(shell, e, f)?;
                if across.is_some_and(|g| on(g, other)) {
                    let at = edge_bounding_box(k, shell, e, false)?;
                    if !at.are_disjoint(&self.near, tol) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}

/// The plane or cone (a cylinder is one) face `f` of `b` lies on; `None` for any other surface.
fn plane_or_cone(b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    let implicit = surface(b, f)?
        .and_then(AnalyticSupport::of)
        .map(|a| a.implicit());
    Ok(implicit.filter(|s| matches!(s, Implicit::Plane { .. } | Implicit::Cone { .. })))
}

/// The plane or cone `surface` moved by `wall` to the side `towards` lies on; `None` for another
/// surface, or where `towards` lies on it.
fn moved_towards(surface: &Implicit, towards: Point3, wall: f64) -> Option<Implicit> {
    let side = |off: f64| (off.is_finite() && off != 0.0).then(|| wall.copysign(off));
    match *surface {
        Implicit::Plane { origin, normal } => {
            let by = side((towards - origin).dot(normal))?;
            Some(Implicit::Plane {
                origin: origin + normal * by,
                normal,
            })
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let along = (towards - origin).dot(axis);
            let out = (towards - origin - axis * along).length();
            let by = side(out - (radius + tan_angle * along))?;
            // across the axis a wall is thicker than along the normal of a cone
            let radius = radius + by * (1.0 + tan_angle * tan_angle).sqrt();
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            })
        }
        _ => None,
    }
}

impl InsideCorners {
    /// The corners under the rounds of `b`, the body a cavity is made from, `wall` in and open at
    /// `open`: those not among `taken`, whatever their turn. They are only said, so they are read as
    /// [`sharp_corners`] reads its points: off a copy, out of the shell's work budget, and a round
    /// that cannot be read is left out.
    ///
    /// # Errors
    /// A cancellation.
    pub(in crate::offset) fn left_on(
        k: &Kernel,
        b: &Brep,
        open: &[FaceId],
        wall: f64,
        taken: &[FaceId],
    ) -> Result<Self> {
        let rounds = k.with_diagnostic_query(|k| {
            let mut hairs = Vec::new();
            for &f in b.face_list() {
                k.check_cancelled(OP)?;
                if open.contains(&f) || taken.contains(&f) {
                    continue;
                }
                if found(surface(b, f))?
                    .flatten()
                    .is_some_and(|s| round_inset(s, wall, b.tolerance(), Inset::Hair).is_some())
                {
                    hairs.push(f);
                }
            }
            let mut rounds = BTreeMap::new();
            if hairs.is_empty() {
                return Ok(rounds);
            }
            let Some(mut probe) = found(b.clone_standing_for_self_keeping_definitions())? else {
                return Ok(rounds);
            };
            for f in hairs {
                k.check_cancelled(OP)?;
                let round = inside_round_supports(k, &mut probe, f, open, wall, Inset::Hair);
                if let Some(round) = found(round)?.flatten() {
                    rounds.insert(f, round);
                }
            }
            Ok(rounds)
        })?;
        let radii: Vec<_> = rounds.iter().map(|(&f, round)| (f, round.radius)).collect();
        let corners = sharp_corners(k, b, &radii, wall)?;
        k.with_diagnostic_query(|k| {
            let mut left = Vec::new();
            for (f, corner) in corners {
                k.check_cancelled(OP)?;
                let Some(round) = rounds.get(&f) else {
                    continue;
                };
                let under = LeftCorner::under(k, b, f, round.supports, corner, wall);
                left.extend(found(under)?.flatten());
            }
            Ok(Self {
                taken: Vec::new(),
                left,
            })
        })
    }

    /// The corners that `shell`, the finished body, has sharp: those under the rounds taken off, and
    /// of those under a round left to the offset the ones where its two walls meet in an edge. An
    /// inside round that was built lies between them, and where the wall fills the corner neither is
    /// there.
    ///
    /// They are only said: reading them spends none of the shell's work budget, and a corner whose
    /// faces cannot be read is not named.
    ///
    /// # Errors
    /// A cancellation.
    pub(in crate::offset) fn sharp_in(self, k: &Kernel, shell: &Brep) -> Result<Vec<SharpInside>> {
        let Self { mut taken, left } = self;
        if left.is_empty() {
            return Ok(taken);
        }
        k.with_diagnostic_query(|k| {
            let mut surfaces = BTreeMap::new();
            for &f in shell.face_list() {
                k.check_cancelled(OP)?;
                if let Some(surface) = found(plane_or_cone(shell, f))?.flatten() {
                    surfaces.insert(f, surface);
                }
            }
            for corner in left {
                k.check_cancelled(OP)?;
                if found(corner.is_sharp_in(k, shell, &surfaces))? == Some(true) {
                    taken.push(corner.corner);
                }
            }
            Ok(taken)
        })
    }
}
