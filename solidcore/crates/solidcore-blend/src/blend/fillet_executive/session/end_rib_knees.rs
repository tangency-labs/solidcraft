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
//! | `FilletSession::cut_sharp_blend_edge_ends` (crate) | none |

use super::trim_at_creases::{drop_on, with_target_env_of};
use super::FilletSession;
use crate::blend::fillet_geom::p1::EndRibKnee;
use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::ids;
use crate::heal::curve_cusps::{edge_reads_sharp, split_sharp_edge_at, split_sharp_edge_ends};
use crate::kernel::Kernel;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::{p1, p3};
use crate::topology::{edge, face, vertex, Brep, EdgeId};
use std::collections::BTreeSet;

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
        if knees.is_empty() {
            return Ok(());
        }
        crate::profile::profile_scope!(k, "blend::session::cut_end_ribs_at_knees");
        let saved = self.objects.target.snapshot()?;
        let records = self.objects.notification_records.clone();
        let attributes = self.objects.attributes.clone();
        match self.cut_knees_and_rename(k, &knees) {
            Err(e) if !e.is_cancelled() => {
                self.objects.target.restore(saved);
                self.objects.notification_records = records;
                self.objects.attributes = attributes;
                Ok(())
            }
            result => result,
        }
    }

    /// Splits each B-spline edge of a newly built `ProceduralBlend` face whose smooth end turns
    /// too tightly for the check's tests 13 and 14 as one edge ([`split_sharp_edge_ends`]); its
    /// geometry and every tolerance stay as they are. Faces the target came in with, and their
    /// pieces, carry `ids::FILLET_TARGET_FACE` and are left alone.
    ///
    /// As [`Self::cut_end_ribs_at_knees`], the cut only improves a blend that is already built:
    /// where it fails for any reason but cancellation the target is put back as it came in, and
    /// the result's check reads the edges as they stand.
    ///
    /// # Errors
    ///
    /// Cancellation (and a spent work budget); the target's snapshot.
    pub(super) fn cut_sharp_blend_edge_ends(&mut self, k: &mut Kernel) -> Result<()> {
        let sharp = match self.sharp_blend_edges(k) {
            Err(e) if !e.is_cancelled() => return Ok(()),
            sharp => sharp?,
        };
        if sharp.is_empty() {
            return Ok(());
        }
        crate::profile::profile_scope!(k, "blend::session::cut_sharp_blend_edge_ends");
        let saved = self.objects.target.snapshot()?;
        let records = self.objects.notification_records.clone();
        let attributes = self.objects.attributes.clone();
        // certified against the definitions, as the result's check reads them
        let cut = NetScope::within_mut(k, 0.0, |k| {
            self.cut_and_rename(k, |session, k| {
                for &e in &sharp {
                    k.check_cancelled("blend::session::cut_sharp_blend_edge_ends")?;
                    with_target_env_of(&mut session.objects, k, |k, b, env, _| {
                        split_sharp_edge_ends(k, b, e, env)
                    })?;
                }
                Ok(())
            })
        });
        match cut {
            Err(e) if !e.is_cancelled() => {
                self.objects.target.restore(saved);
                self.objects.notification_records = records;
                self.objects.attributes = attributes;
                Ok(())
            }
            cut => cut,
        }
    }

    /// The edges [`Self::cut_sharp_blend_edge_ends`] cuts, read in the session's own `NetScope`
    /// (the certified nets), so that an edge that passes costs no solve of a definition.
    fn sharp_blend_edges(&mut self, k: &Kernel) -> Result<Vec<EdgeId>> {
        const OP: &str = "blend::session::sharp_blend_edges";
        let mut candidates: BTreeSet<EdgeId> = BTreeSet::new();
        for f in p1::faces(self.objects.target, None)? {
            k.check_cancelled(OP)?;
            let key = self.target_identity(EntityRef::Face(f)).key;
            let attributes = &self.objects.attributes;
            if attributes
                .find_attribute(key, ids::FILLET_TARGET_FACE)
                .is_some()
            {
                continue;
            }
            let blend = face::p2::surface(self.objects.target, f)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::ProceduralBlend(_)));
            if !blend {
                continue;
            }
            for e in face::p4::edges(self.objects.target, f, None, false, None)? {
                if edge::curve(self.objects.target, e)?
                    .is_some_and(|c| matches!(c.kind(), CurveKind::BSpline(_)))
                {
                    candidates.insert(e);
                }
            }
        }
        let mut sharp = Vec::new();
        for e in candidates {
            k.check_cancelled(OP)?;
            if edge_reads_sharp(k, self.objects.target, e)? {
                sharp.push(e);
            }
        }
        Ok(sharp)
    }

    /// [`Self::cut_end_ribs_at_knees`] with any error passed up.
    fn cut_knees_and_rename(&mut self, k: &mut Kernel, knees: &[EndRibKnee]) -> Result<()> {
        self.cut_and_rename(k, |session, k| session.cut_noted_ribs(k, knees))
    }

    /// `cut`, which splits edges of the target, with the target's editing on and the new
    /// edges' owners named as the target's.
    fn cut_and_rename(
        &mut self,
        k: &mut Kernel,
        cut: impl FnOnce(&mut Self, &mut Kernel) -> Result<()>,
    ) -> Result<()> {
        // the split's new edge curves are named by the session's identity, as the merge's
        // are, and rebound to the target's naming after it, also after an error (as
        // `split_fillet_faces_at_radius_corners` does)
        let recorded = self.objects.target.geometry_owner_keys().clone();
        // (the target is edited with its editing on, put back as it was, as the session's
        // other edits of it do)
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let result = cut(self, k);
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
