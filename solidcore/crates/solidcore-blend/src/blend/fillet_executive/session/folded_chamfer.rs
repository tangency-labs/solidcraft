//! Not the fork's (solidcraft #40576): the refusal of a chamfer held at every station that folds
//! ([`super::ball_regular::held_fold`]), with the size that fits.

use super::ball_regular::held_fold;
use super::{FilletBody, FilletObject, FilletSession};
use crate::blend::fillet_executive::p3::FitKind;
use crate::blend::fillet_executive::{FitSize, NoRoomReason};
use crate::blend::fillet_geom::p1::{FilStatus, FilletErrorType, FilletSolverId};
use crate::error::blend::BlendFailure;
use crate::topology::{edge, EdgeId, VertexId};
use crate::{EntityRef, Kernel, Result, SolidError};

const OP: &str = "blend::fillet_executive::session::folded_chamfer";

/// The part of the size a chamfer folds at that a refusal names. Closer under it the band turns
/// ever tighter where it would fold, and takes ever longer to fit or is not fitted at all: on a
/// 5 mm shaft's end cut at 80 degrees 0.98 of it still builds, at 82 degrees 0.97, at 85 degrees
/// 0.95, and one offset then stood in for it, 0.02 mm of 0.21 mm held where it is widest.
const NAMED: f64 = 0.95;

/// How far over the size asked a fold is looked for: a little past the size [`NAMED`] of it, so
/// that no one offset stands in for a size named either.
const READ: f64 = 1.001 / NAMED;

/// The size that fits a chamfer that folds at the size asked, or a little above it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fold {
    edge: EdgeId,
    /// Whether it folds at the size asked, else a little above it.
    at_size: bool,
    /// An equal chamfer's setback asked.
    setback: Option<f64>,
    /// The size that fits: an equal chamfer's setback, else the factor on both. `None` where the
    /// edge's chain runs on into another edge blended, whose size this one does not know.
    fits: Option<(f64, FitKind)>,
}

impl Fold {
    /// Whether the size that fits is over `size`, another refusal's of the same chamfer.
    pub(super) fn is_over(&self, size: f64, kind: FitKind) -> bool {
        match (self.fits, self.setback) {
            (Some((own, own_kind)), _) if own_kind == kind => size < own,
            // one is a factor on the setback, the other the setback
            (Some((own, _)), Some(d)) if kind == FitKind::Scale => size * d < own,
            _ => false,
        }
    }
}

impl FilletSession<'_> {
    /// Refuse the chamfers held at every station of `held`'s edges (by one distance or two; an
    /// angle's is `two_offsets::held_strip_folds`' to refuse) where one folds at the size
    /// asked, before the trace, which may follow a fold back over itself; `edges` are all the
    /// edges blended. One that folds a little above it (it is over [`NAMED`] of that size), or only
    /// in the last half station at an open edge's end, where its band may be cut off, is counted and
    /// remembered, to be refused so should it not build; in a search of sizes it is refused at once
    /// ([`super::with_sizes_searched`]).
    ///
    /// # Errors
    ///
    /// The refusal; those of [`held_fold`] and the topology's reads.
    pub(super) fn refuse_folded_chamfers(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        held: &[(EdgeId, FilletSolverId)],
    ) -> Result<()> {
        self.objects.near_fold = None;
        let mut first: Option<(f64, EdgeId, FilletSolverId)> = None;
        let mut folds = false;
        for &(id, solver) in held {
            if let Some(factor) = self.folds_at(k, edges, (id, solver), true)? {
                folds = folds
                    || factor < 1.0
                        && self
                            .folds_at(k, edges, (id, solver), false)?
                            .is_some_and(|inside| inside < 1.0);
                if first.is_none_or(|(least, ..)| factor < least) {
                    first = Some((factor, id, solver));
                }
            }
        }
        let Some((factor, id, solver)) = first else {
            return Ok(());
        };
        let fold = self.fold(k, edges, id, solver, factor)?;
        // the size a refusal names is itself tried, and builds: not that one
        let searched =
            super::sizes_searched() && fold.fits.is_some() && factor * NAMED < 1.0 - 1.0e-6;
        if folds || searched {
            return self.refuse_fold(fold);
        }
        if fold.fits.is_some() {
            // counted now: whichever step refuses it, one offset does not stand in for it
            super::note_folded_chamfer(false);
            self.objects.near_fold = Some(fold);
        }
        Ok(())
    }

    /// The refusal of `id`'s chamfer, held at every station, that `room` refuses for the room on
    /// its faces: where it folds too, at its very ends included, or a little above that size, the
    /// refusal naming the smaller of the two sizes, and either way no answer for one offset to stand
    /// in for.
    pub(super) fn folded_or_no_room(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        (id, solver): (EdgeId, FilletSolverId),
        room: SolidError,
    ) -> SolidError {
        if room.is_unported_or_cancelled() {
            return room;
        }
        let fold = match self.folds_at(k, edges, (id, solver), true) {
            Ok(Some(factor)) => self.fold(k, edges, id, solver, factor),
            Err(e) if e.is_unported_or_cancelled() => return e,
            Ok(_) | Err(_) => return room,
        };
        let fold = match fold {
            Ok(fold) => fold,
            Err(e) if e.is_unported_or_cancelled() => return e,
            Err(_) => return room,
        };
        if fold.fits.is_none() {
            return room;
        }
        if matches!(&room, SolidError::FilletRefused { fit, .. } if fold.is_over(fit.size, fit.kind))
        {
            super::note_folded_chamfer(fold.at_size);
            return room;
        }
        match self.refuse_fold(fold) {
            Ok(()) => room,
            Err(folded) => folded,
        }
    }

    /// The factor on the size asked that `id`'s chamfer folds at ([`held_fold`]), read up to its
    /// very ends where `to_ends` or where it joins another edge blended.
    fn folds_at(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        (id, solver): (EdgeId, FilletSolverId),
        to_ends: bool,
    ) -> Result<Option<f64>> {
        let target = &mut *self.objects.target;
        let ends = edge::start_end_vertices(target, id)?;
        let mut run_on = [to_ends; 2];
        for (slot, end) in run_on.iter_mut().zip([ends.0, ends.1]) {
            if let Some(end) = end {
                *slot = *slot || joins_another(target, &[id], end, edges)?;
            }
        }
        let solver = self.objects.solvers.get_mut(solver.0 as usize);
        match solver.and_then(Option::as_mut) {
            Some(solver) => held_fold(k, target, solver, READ, run_on),
            None => Ok(None),
        }
    }

    /// The fold of `id`'s chamfer at `factor` times the size asked, with the size that fits.
    fn fold(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        id: EdgeId,
        solver: FilletSolverId,
        factor: f64,
    ) -> Result<Fold> {
        let setback = self.objects.solver_mut(solver)?.base().station_setback();
        let target = &mut *self.objects.target;
        let pieces = super::fit_size::whole_edge(k, target, id)?.0;
        let mut alone = true;
        for &piece in &pieces {
            let (start, end) = edge::start_end_vertices(target, piece)?;
            for end in [start, end].into_iter().flatten() {
                alone = alone && !joins_another(target, &pieces, end, edges)?;
            }
        }
        // the size asked may be the one a refusal names, and not build: then a smaller one
        let named = if factor * NAMED < 1.0 - 1.0e-6 {
            factor * NAMED
        } else {
            factor * NAMED * NAMED
        };
        Ok(Fold {
            edge: id,
            at_size: factor < 1.0,
            setback,
            fits: alone.then_some(match setback {
                Some(d) => (named * d, FitKind::Radius),
                None => (named, FitKind::Scale),
            }),
        })
    }

    /// Notes the refusal of `fold`'s chamfer and returns it.
    ///
    /// # Errors
    ///
    /// The refusal.
    pub(super) fn refuse_fold(&mut self, fold: Fold) -> Result<()> {
        let at = EntityRef::Edge(fold.edge);
        let object = FilletObject::Topology(FilletBody::Target, at);
        self.executive.error.note_edge_error(
            Some(object),
            FilStatus::Failure,
            FilletErrorType::NoRoom,
            Some("Fillet Error: a face curves tighter than the chamfer's offset along it, which folds there"),
        );
        let reason = Some(NoRoomReason::OffsetFolds);
        self.executive.error.no_room = reason;
        let Some((size, kind)) = fold.fits else {
            return Err(SolidError::blend_at(
                OP,
                BlendFailure::NoRoom(NoRoomReason::OffsetFolds),
                at,
            ));
        };
        super::note_folded_chamfer(fold.at_size);
        self.executive.note_fit_radius(size, Some(object), kind);
        Err(SolidError::FilletRefused {
            operation: OP,
            code: crate::error::SM_ERR,
            entity: Some(at),
            reason,
            fit: FitSize {
                size,
                edge: Some(fold.edge),
                kind,
            },
        })
    }
}

/// Whether an edge of `edges` other than `own` ends at vertex `at`.
fn joins_another(
    target: &crate::Brep,
    own: &[EdgeId],
    at: VertexId,
    edges: &[EdgeId],
) -> Result<bool> {
    for &other in edges {
        if own.contains(&other) {
            continue;
        }
        let (start, end) = edge::start_end_vertices(target, other)?;
        if start == Some(at) || end == Some(at) {
            return Ok(true);
        }
    }
    Ok(false)
}
