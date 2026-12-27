//! The end ribs of tangent ends cut at their knees on the live session (not upstream).
//!
//! A round ends at a tangent end where its rail crosses the seam between the rail's face and
//! the end face, and its end rib is built from that point outward
//! ([`crate::blend::fillet_geom::tangent_end_rib`]). Where the end face crosses the rail's
//! face at a small angle `theta` (a seam taken as tangent within the angle tolerance, not
//! exactly tangent), the rib is the branch of a hyperbola through the tangent end: it leaves
//! along the section and turns onto its asymptote within the knee, on a radius of the order
//! of `r theta`. Against the whole rib that turn reads as a kink (the check's tests 13 and
//! 14 take a radius against a ten-thousandth of the curve's size), though it is the exact
//! curve of the two faces. An edge that turns so at an end is cut there, exactly, so that
//! each piece is read at its own size (as a swept profile's is,
//! [`crate::nurbs::b_spline_curve::BSplineCurve::split_sharp_ends`]): here at the knee's end,
//! which the rib's construction gives in closed form
//! ([`crate::blend::fillet_geom::tangent_end_rib::TangentEndRib::knee`]).
//!
//! The merge gives the target copies of the fillet's edges and drops the fillet B-rep, so
//! the knees are noted where the ribs are built, as points
//! ([`crate::blend::fillet_geom::p1::EndRibKnee`]), and each rib's edge is found again in
//! the target by them: the edge with an end at the tangent end that passes through the
//! knee's point. The cut is the kernel's certified exact split
//! ([`crate::heal::curve_cusps::split_sharp_edge_at`]): made only where the edge or one of
//! its trims fails the test, and kept only where every piece then passes, is no shorter
//! than its tolerance and the new vertex lies on its faces; the edge's geometry and every
//! tolerance stay as they are. A rib that passes as one edge stays one edge.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `FilletSession::cut_end_ribs_at_knees` (crate) | none |
//!
//! A chamfer's rails are cut in the same step where they kink past the end of a curved wall
//! ([`crate::heal::curve_cusps::cut_kinked_tails`]).

use super::trim_at_creases::{drop_on, with_target_env_of};
use super::{FilletSession, SolverObject};
use crate::blend::fillet_geom::p1::EndRibKnee;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::heal::curve_cusps::{cut_kinked_tails, has_kinked_tails, split_sharp_edge_at};
use crate::kernel::Kernel;
use crate::topology::brep::{p1, p3};
use crate::topology::{edge, vertex, Brep, EdgeId};

/// The edge of `b` along the rib of `knee`, with the parameter of the knee's end on it:
/// among the edges on a B-spline curve with an end vertex at the rib's tangent end (within
/// that vertex's tolerance), the one whose curve passes nearest the knee's point, within the
/// edge's tolerance of it. `None` where the target has no such edge (the rib's edge was
/// merged away or trimmed short of the knee).
fn rib_edge(k: &Kernel, b: &Brep, knee: &EndRibKnee) -> Result<Option<(EdgeId, f64)>> {
    let mut best: Option<(f64, EdgeId, f64)> = None;
    for e in p1::edges(b, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        if !matches!(curve.kind(), CurveKind::BSpline(_)) {
            continue;
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        let mut at_tangent_end = false;
        for v in [start, end].into_iter().flatten() {
            let reach = vertex::tolerance(b, v)?;
            if vertex::point(b, v)?.distance(knee.tangent_end) <= reach {
                at_tangent_end = true;
            }
        }
        if !at_tangent_end {
            continue;
        }
        let interval = edge::interval(b, e)?;
        let Some((t, dist)) = drop_on(k, curve, &interval, knee.at)? else {
            continue;
        };
        if dist <= edge::tolerance(b, e)? && best.is_none_or(|(d, _, _)| dist < d) {
            best = Some((dist, e, t));
        }
    }
    Ok(best.map(|(_, e, t)| (e, t)))
}

impl FilletSession<'_> {
    /// Cuts each end rib noted with a knee ([`EndRibKnee`]) at the knee's end, where its
    /// edge in the target turns too sharply there to pass the check as one edge. Empties
    /// the noted list.
    ///
    /// The cut only improves a round that is already built: where finding a rib's edge, the
    /// split or the owners' renaming fails for any reason but cancellation, the target, its
    /// notification records and attributes are put back as they came in, and the round
    /// finishes uncut, as it was built before the cut.
    ///
    /// # Errors
    ///
    /// Cancellation (and a spent work budget); the target's snapshot.
    pub(super) fn cut_end_ribs_at_knees(&mut self, k: &mut Kernel) -> Result<()> {
        let knees = self.objects.pseudo.take_end_rib_knees();
        // (a body with such a tail is refused by its check whatever made it: only a chamfer's,
        // whose setback is held so, is cut)
        let solvers = self.objects.solvers.iter().flatten();
        let tails = solvers.map(SolverObject::base).any(|s| s.chamfer.is_some())
            && has_kinked_tails(self.objects.target).unwrap_or(false);
        if knees.is_empty() && !tails {
            return Ok(());
        }
        crate::profile::profile_scope!(k, "blend::session::cut_end_ribs_at_knees");
        let saved = self.objects.target.snapshot()?;
        let records = self.objects.notification_records.clone();
        let attributes = self.objects.attributes.clone();
        match self.cut_knees_and_rename(k, &knees, tails) {
            Err(e) if !e.is_cancelled() => {
                self.objects.target.restore(saved);
                self.objects.notification_records = records;
                self.objects.attributes = attributes;
                Ok(())
            }
            result => result,
        }
    }

    /// [`Self::cut_end_ribs_at_knees`] with any error passed up.
    fn cut_knees_and_rename(
        &mut self,
        k: &mut Kernel,
        knees: &[EndRibKnee],
        tails: bool,
    ) -> Result<()> {
        // the split's new edge curves are named by the session's identity, as the merge's
        // are, and rebound to the target's naming after it, also after an error (as
        // `split_fillet_faces_at_radius_corners` does)
        let recorded = self.objects.target.geometry_owner_keys().clone();
        // (the target is edited with its editing on, put back as it was, as the session's
        // other edits of it do)
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let result = self.cut_noted_ribs(k, knees).and_then(|()| {
            if !tails {
                return Ok(());
            }
            with_target_env_of(&mut self.objects, k, |k, b, env, _| {
                cut_kinked_tails(k, b, env)
            })
            .map(drop)
        });
        self.objects.target.set_editing_enabled(editing);
        let naming = self.objects.target.naming();
        let serial = self.objects.target_serial;
        let session_owner = |e| p3::topology_ref(serial, e);
        let restored =
            super::piecewise::normalize_session_owners(self.objects.target, session_owner, |e| {
                super::piecewise::naming_owner(naming, recorded.get(&e).copied(), e)
                    .unwrap_or_else(|| session_owner(e))
            });
        result.and(restored)
    }

    /// The body of [`Self::cut_end_ribs_at_knees`] on the noted knees.
    fn cut_noted_ribs(&mut self, k: &mut Kernel, knees: &[EndRibKnee]) -> Result<()> {
        for knee in knees {
            let Some((e, t)) = rib_edge(k, self.objects.target, knee)? else {
                continue;
            };
            // (an edge that passes, or whose cut is not certified, is left as it is: the
            // result's check reads it as it stands)
            with_target_env_of(&mut self.objects, k, |k, b, env, _| {
                split_sharp_edge_at(k, b, e, t, env)
            })?;
        }
        Ok(())
    }
}
