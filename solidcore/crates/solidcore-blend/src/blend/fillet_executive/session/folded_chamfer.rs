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
/// ever tighter where it would fold, and takes ever longer to fit or is not fitted at all.
const NAMED: f64 = 0.99;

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

impl FilletSession<'_> {
    /// Refuse the chamfers held at every station of `held`'s edges (by one distance or two; an
    /// angle's is `two_offsets::held_strip_folds`' to refuse) where one folds at the size
    /// asked, before the trace, which may follow a fold back over itself; `edges` are all the
    /// edges blended. One that folds a little above it (it is over [`NAMED`] of that size) is
    /// remembered, to be refused so should it not build; in a search of sizes it is refused at
    /// once ([`super::with_sizes_searched`]).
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
        for &(id, solver) in held {
            if let Some(factor) = self.folds_at(k, edges, id, solver)? {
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
        if factor < 1.0 || searched {
            return self.refuse_fold(fold);
        }
        self.objects.near_fold = fold.fits.is_some().then_some(fold);
        Ok(())
    }

    /// The refusal of `id`'s chamfer, held at every station, that `room` refuses for the room on
    /// its faces: where it folds too, the refusal naming the smaller of the two sizes, and either
    /// way no answer for one offset to stand in for.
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
        let fold = match self.folds_at(k, edges, id, solver) {
            Ok(Some(factor)) if factor < 1.0 => self.fold(k, edges, id, solver, factor),
            Err(e) if e.is_unported_or_cancelled() => return e,
            Ok(_) | Err(_) => return room,
        };
        let fold = match fold {
            Ok(fold) => fold,
            Err(e) if e.is_unported_or_cancelled() => return e,
            Err(_) => return room,
        };
        let Some((size, kind)) = fold.fits else {
            return room;
        };
        let smaller = match &room {
            SolidError::FilletRefused { fit, .. } if fit.kind == kind => fit.size < size,
            // one is a factor on the setback, the other the setback
            SolidError::FilletRefused { fit, .. } => match (fit.kind, fold.setback) {
                (FitKind::Scale, Some(d)) => fit.size * d < size,
                _ => false,
            },
            _ => false,
        };
        if smaller {
            super::note_folded_chamfer(true);
            return room;
        }
        match self.refuse_fold(fold) {
            Ok(()) => room,
            Err(folded) => folded,
        }
    }

    /// The factor on the size asked that `id`'s chamfer folds at ([`held_fold`]).
    fn folds_at(
        &mut self,
        k: &Kernel,
        edges: &[EdgeId],
        id: EdgeId,
        solver: FilletSolverId,
    ) -> Result<Option<f64>> {
        let target = &mut *self.objects.target;
        let ends = edge::start_end_vertices(target, id)?;
        let mut run_on = [false; 2];
        for (slot, end) in run_on.iter_mut().zip([ends.0, ends.1]) {
            *slot = match end {
                Some(end) => joins_another(target, &[id], end, edges)?,
                None => false,
            };
        }
        let solver = self.objects.solvers.get_mut(solver.0 as usize);
        match solver.and_then(Option::as_mut) {
            Some(solver) => held_fold(k, target, solver, 1.0 / NAMED, run_on),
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
        Ok(Fold {
            edge: id,
            at_size: factor < 1.0,
            setback,
            fits: alone.then_some(match setback {
                Some(d) => (factor * NAMED * d, FitKind::Radius),
                None => (factor * NAMED, FitKind::Scale),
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
