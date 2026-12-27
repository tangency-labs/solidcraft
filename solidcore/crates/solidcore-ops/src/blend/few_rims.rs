//! Not upstream: a blend of the many equal rims of a turned part refused by a few of them.
//!
//! A blend is refused whole for its worst edge. On a shaft with 250 equal grooves that took the
//! checks of 502 rims, each the same as the one a groove further on. The few that stand for all
//! ([`few_for_all`]) are asked first, on a copy. They are asked in the blend of all as well, so
//! where one of them is refused for its own faces the blend of all is refused, whether they were
//! picked well or not; that they stand for the others makes the size named the least of all. Of
//! rims equal but for rounding the first is named, not the one whose rounding is least. Where the
//! few pass, the session stops before it builds anything and the blend of all runs as it always did.

use std::cell::Cell;

use solidcore::blend::alike_rims::{few_for_all, RimAsk};
use solidcore::topology::edge;
use solidcore::{Brep, EdgeId, FaceId, Kernel, SolidError};

use super::{ConcaveTrim, BALLS_REFUSED, SESSIONS_RUN};
use crate::{Body, Error, Result, RoomReason};

/// What this thread's fillet sessions are run for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Judging {
    /// To build.
    No,
    /// To say whether the few are refused: the next session does, and builds nothing.
    Asked,
    /// It has begun.
    Begun,
    /// It refused nothing, or was refused and a second session was to try another way: the few
    /// say nothing of all.
    Passed,
}

thread_local! {
    static JUDGING: Cell<Judging> = const { Cell::new(Judging::No) };
}

/// How a session of the few ends that says nothing of all. Never the blend's answer.
pub(super) fn says_nothing() -> SolidError {
    let _ = JUDGING.try_with(|j| j.set(Judging::Passed));
    SolidError::invalid_input("blend", "a few of the rims are not refused")
}

/// Whether the session about to run is to stop once nothing refuses its blends.
///
/// # Errors
/// [`says_nothing`], where the one such session has run.
pub(super) fn judges_only() -> solidcore::Result<bool> {
    match JUDGING.try_with(Cell::get).unwrap_or(Judging::No) {
        Judging::No => Ok(false),
        Judging::Asked => {
            let _ = JUDGING.try_with(|j| j.set(Judging::Begun));
            Ok(true)
        }
        Judging::Begun | Judging::Passed => Err(says_nothing()),
    }
}

/// Whether the blend running is that of a few rims asked for all: nothing it builds is kept.
pub(super) fn judging() -> bool {
    JUDGING.try_with(Cell::get) != Ok(Judging::No)
}

/// The state put back when the few are done, also by a panic.
struct Done;

impl Drop for Done {
    fn drop(&mut self) {
        let _ = JUDGING.try_with(|j| j.set(Judging::No));
    }
}

impl ConcaveTrim {
    /// This trim's settings, with nothing noted yet but the body's check.
    fn afresh(&self) -> Self {
        Self {
            pieces: self.pieces,
            split_ends: self.split_ends,
            ride_edges: self.ride_edges,
            at_joints: self.at_joints,
            keep_edges: Cell::new(self.keep_edges.get()),
            input_valid: Cell::new(self.input_valid.get()),
            ..Self::with(self.on)
        }
    }

    /// Notes what the sessions of `few` noted.
    fn note_of(&self, few: &Self) {
        let [taken, auto_turn_asked, met_a_turn] = self.noted();
        let of = few.noted();
        self.note_back([
            taken || of[0],
            auto_turn_asked || of[1],
            met_a_turn || of[2],
        ]);
        self.unmapped_edge.set(few.unmapped_edge.get());
        let (mut limit, noted) = (self.limit.get(), few.limit.get());
        limit.at |= noted.at;
        limit.near |= noted.near;
        self.limit.set(limit);
        self.kept_at_a_joint
            .set(self.kept_at_a_joint.get() || few.kept_at_a_joint.get());
    }
}

/// Whether the refusal is of one rim by the faces its own section reaches, whatever other edges
/// are blended.
fn of_one_rim(refused: &Error) -> bool {
    matches!(
        refused,
        Error::TooLarge {
            why: Some(
                RoomReason::BallDoesNotFit
                    | RoomReason::BallsFold
                    | RoomReason::OffsetCollapses
                    | RoomReason::OffsetFolds
                    | RoomReason::BreaksThrough
                    | RoomReason::RailLeavesFace
            ),
            ..
        }
    )
}

/// The refusal of the blend of `picked` of `b`, asked as `asked` and along the faces `along`
/// ([`few_for_all`]), by the few that stand for all of them: `run` blends those at the places it
/// is given, on the copy it is given. `None` where they are not refused by one session for one
/// rim's own faces, or none stand for all: `b`, `trim` and what was noted so far are then as they
/// were.
///
/// # Errors
/// A cancellation.
pub(super) fn refused_by_few<T>(
    k: &mut Kernel,
    b: &mut Brep,
    (picked, asked, along): (&[EdgeId], &[RimAsk], &[FaceId]),
    trim: &ConcaveTrim,
    run: impl FnOnce(&mut Kernel, &mut Brep, &[usize], &ConcaveTrim) -> solidcore::Result<Result<T>>,
) -> solidcore::Result<Option<Error>> {
    if judging() {
        return Ok(None);
    }
    let places = match few_for_all(k, b, picked, asked, along) {
        Ok(Some(places)) => places,
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Ok(mut copy) = b.clone_for_trial_keeping_definitions() else {
        return Ok(None);
    };
    let few = trim.afresh();
    let log = k.blend_face_log.clone();
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let (sessions, balls) = (SESSIONS_RUN.with(Cell::get), BALLS_REFUSED.with(Cell::get));
    JUDGING.with(|j| j.set(Judging::Asked));
    let done = Done;
    let ran = run(k, &mut copy, &places, &few);
    let judged = JUDGING.with(Cell::get);
    drop(done);
    k.blend_face_log = log;
    // (the copy came in as the body does)
    if trim.input_valid.get().is_none() {
        trim.input_valid.set(few.input_valid.get());
    }
    match ran {
        Ok(Err(refused)) if judged == Judging::Begun && of_one_rim(&refused) => {
            trim.note_of(&few);
            return Ok(Some(refused));
        }
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(_) | Err(_) => {}
    }
    crate::session::note_back(note);
    crate::session::failure_back(failed);
    SESSIONS_RUN.with(|n| n.set(sessions));
    BALLS_REFUSED.with(|n| n.set(balls));
    Ok(None)
}

/// Whether every one of `edges` of `body` (through `order`, or the body's own edge order) closes
/// on itself, asked of `body` itself, not of a copy: no straight edge is among them, nor two that
/// meet. `false` where it cannot be told.
pub(super) fn all_close(body: &Body, order: Option<&crate::Order>, edges: &[usize]) -> bool {
    crate::session::read_locked(body, |b| {
        let list = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        edges.iter().all(|&i| {
            list.get(i)
                .is_some_and(|&e| edge::is_closed(b, e).unwrap_or(false))
        })
    })
}
