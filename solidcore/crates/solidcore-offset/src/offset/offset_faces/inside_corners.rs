//! Not upstream (solidcraft#30027, solidcraft#37994): which inside corners a shell left sharp under
//! outer rounds a hair larger than the wall, for its note
//! ([`SimpleShell::sharp_inside`](crate::offset::offset_executive::p2::SimpleShell::sharp_inside)).
//! Nothing here changes the body or refuses it.

use super::{
    face_across, face_edges, found, inside_round_supports, round_inset, sharp_corners, Inset,
    InsideRound, SharpInside, OP,
};
use crate::blend::past_opening::same_implicit;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::api_queries::edge_bounding_box;
use crate::query::edge::closest_point;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::topology::face::p2::surface;
use crate::topology::{edge, Brep, EdgeId, FaceId};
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
    /// A copy of that source, which holds the rounds of `left`.
    source: Option<Brep>,
}

/// An inside corner under a round that stayed on the cavity's source.
#[derive(Debug)]
struct LeftCorner {
    corner: SharpInside,
    /// The surfaces beside the round, moved in by the wall: a sharp corner is an edge between them.
    walls: [Implicit; 2],
    /// The source's edge between the round and the first of them, before it moved.
    rail: EdgeId,
    /// The wall and the rail's box: the surfaces are compared over this length.
    size: f64,
    wall: f64,
}

impl LeftCorner {
    /// The `corner` under `round` of `b`; `None` where no point of the round is found, or a face
    /// beside it is neither plane nor cone.
    fn under(
        k: &Kernel,
        b: &Brep,
        round: &InsideRound,
        corner: SharpInside,
        wall: f64,
    ) -> Result<Option<Self>> {
        let Some(at) = corner.at else {
            return Ok(None);
        };
        let [one, other] = round.supports;
        let [Some(one), Some(other)] = [
            plane_or_cone(b, one)?.and_then(|s| moved_towards(&s, at, wall)),
            plane_or_cone(b, other)?.and_then(|s| moved_towards(&s, at, wall)),
        ] else {
            return Ok(None);
        };
        let rail = round.rails[0];
        let size = wall + edge_bounding_box(k, b, rail, false)?.size().length();
        Ok(Some(Self {
            corner,
            walls: [one, other],
            rail,
            size,
            wall,
        }))
    }

    /// Whether `shell` has an edge between the two walls here, under the round of `source`.
    /// `surfaces` are its planes and cones.
    fn is_sharp_in(
        &self,
        k: &Kernel,
        source: &Brep,
        shell: &Brep,
        surfaces: &BTreeMap<FaceId, Implicit>,
    ) -> Result<bool> {
        let (tol, size) = (shell.tolerance(), self.size);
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
                if across.is_some_and(|g| on(g, other)) && self.is_along(k, source, shell, e)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether the edge `e` of `shell` between the two walls lies under this round, and not where
    /// the same walls meet elsewhere (a plane and a cylinder do in two lines, and a notch parts one).
    ///
    /// `e` is on the first wall, so no point of it is nearer the rail than the wall is thick. Under
    /// the round it is that near, but for the little the wall leaves of the round. Where the two run
    /// beside each other, an end of one of them lies along the other.
    fn is_along(&self, k: &Kernel, source: &Brep, shell: &Brep, e: EdgeId) -> Result<bool> {
        let reach = self.wall + self.corner.least;
        let near = |b: &Brep, of: EdgeId, other: &Brep, to: EdgeId| -> Result<bool> {
            let Some(curve) = edge::curve(b, of)? else {
                return Ok(false);
            };
            let over = edge::interval(b, of)?;
            for end in [over.min(), over.max()] {
                let p = curve.evaluate_point(k, end)?;
                if closest_point(k, other, to, p)?.is_some_and(|c| c.distance <= reach) {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        Ok(near(shell, e, source, self.rail)? || near(source, self.rail, shell, e)?)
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
        let (rounds, source) = k.with_diagnostic_query(|k| {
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
                return Ok((rounds, None));
            }
            let Some(mut probe) = found(b.clone_standing_for_self_keeping_definitions())? else {
                return Ok((rounds, None));
            };
            for f in hairs {
                k.check_cancelled(OP)?;
                let round = inside_round_supports(k, &mut probe, f, open, wall, Inset::Hair);
                if let Some(round) = found(round)?.flatten() {
                    rounds.insert(f, round);
                }
            }
            Ok((rounds, Some(probe)))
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
                let under = LeftCorner::under(k, b, round, corner, wall);
                left.extend(found(under)?.flatten());
            }
            Ok(Self {
                taken: Vec::new(),
                left,
                source,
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
        let Self {
            mut taken,
            left,
            source,
        } = self;
        let Some(source) = source.filter(|_| !left.is_empty()) else {
            return Ok(taken);
        };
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
                if found(corner.is_sharp_in(k, &source, shell, &surfaces))? == Some(true) {
                    taken.push(corner.corner);
                }
            }
            Ok(taken)
        })
    }
}
