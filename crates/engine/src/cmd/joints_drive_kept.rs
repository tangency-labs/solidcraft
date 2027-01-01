//! A joint drive computed ahead on a copy of the session, kept for the window's run of the same
//! request (#32462).
//!
//! An agent's `joint.drive` is computed ahead on a copy of the session with the rest of its batch
//! ([`crate::Session::ahead`]), and the window then runs the batch for real, finding there what
//! the copy kept. The copy kept the evaluation of the features, not the drive: the window solved
//! the whole assembly again, and with contact sets on it sampled the motion and built the contact
//! geometry again. Each drive was computed twice, once beside the window and once on it.
//!
//! The copy now keeps each drive's outcome beside the evaluation it keeps
//! (`KeptResults::with_attached`), keyed by everything the drive reads: its parameters, the
//! design, the model's evaluation and the moves not captured yet. The window's run of a drive
//! that starts where the copy's started takes that outcome instead of solving: the same reply,
//! design, moves and revision. Any other start (a person's edit came first) finds nothing and
//! solves as before.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use serde_json::Value;
use solidcraft_doc::{Document, Mat, ModelState};

use crate::{PendingMoveRecord, Result, Session};

/// Most drives one request keeps: past them the window solves the rest, as it did before. Each
/// holds two designs (shared with the history, mostly) and the moves, and the window's run
/// compares its design with each one's in turn until one matches.
const MAX_KEPT: usize = 32;

/// What a drive reads and writes of the session besides the design: the moves not captured yet,
/// the exploded view's share of them, and what the joints had before the drive that Capture
/// Position keeps.
#[derive(Clone)]
struct Moves {
    pending: BTreeMap<u64, Mat>,
    exploded: BTreeMap<u64, Mat>,
    records: Vec<PendingMoveRecord>,
    joint_bases: crate::joint_places::JointBases,
}

impl Moves {
    fn of(s: &Session) -> Self {
        Self {
            pending: s.pending_moves.clone(),
            exploded: s.exploded.clone(),
            records: s.pending_move_records.clone(),
            joint_bases: s.pending_joint_bases.clone(),
        }
    }

    fn are(&self, s: &Session) -> bool {
        self.pending == s.pending_moves
            && self.exploded == s.exploded
            && self.records == s.pending_move_records
            && self.joint_bases == s.pending_joint_bases
    }

    fn put(self, s: &mut Session) {
        s.pending_moves = self.pending;
        s.exploded = self.exploded;
        s.pending_move_records = self.records;
        s.pending_joint_bases = self.joint_bases;
    }
}

/// Where a drive started. The model's evaluation is held weakly: its address can't be reused
/// while this is kept, so the same address is the same evaluation.
struct Start {
    params: Value,
    doc: Arc<Document>,
    state: Weak<ModelState>,
    moves: Moves,
    /// In Assemble mode a drive is captured, as a step of the active component (#43507).
    assembling: bool,
    component: u64,
}

impl Start {
    fn of(s: &Session, p: &Value) -> Self {
        Self {
            params: p.clone(),
            doc: s.doc.clone(),
            state: Arc::downgrade(&s.model.state()),
            moves: Moves::of(s),
            assembling: s.assembling(),
            component: s.active_component,
        }
    }

    /// Whether drive `p` on `s` starts here: the cheap checks first, the design last.
    fn is(&self, s: &Session, p: &Value) -> bool {
        self.params == *p
            && self.assembling == s.assembling()
            && self.component == s.active_component
            && std::ptr::eq(self.state.as_ptr(), Arc::as_ptr(&s.model.state()))
            && self.moves.are(s)
            && (Arc::ptr_eq(&self.doc, &s.doc) || *self.doc == *s.doc)
    }
}

/// What a drive left: its reply, the design (`None`: the one it started from, untouched),
/// whether it changed the design's caches (`Session::doc_revision`), the moves, how far it took
/// the session's revision, and whether it said the joints were placed for the design it left
/// (`Session::joints_placed`).
#[derive(Clone)]
struct Outcome {
    reply: Value,
    doc: Option<Arc<Document>>,
    forgot: bool,
    moves: Moves,
    revisions: u64,
    placed: bool,
}

impl Outcome {
    /// Leave `s` as the drive left the copy, and give its reply.
    fn put(self, s: &mut Session) -> Value {
        if self.forgot {
            s.forget_document_caches();
        }
        if let Some(doc) = self.doc {
            s.doc = doc;
        }
        self.moves.put(s);
        s.revision = s.revision.wrapping_add(self.revisions);
        if self.placed {
            s.joints_placed();
        }
        self.reply
    }
}

/// The drives a copy computed ahead for one request, in order.
#[derive(Default)]
struct KeptDrives(Vec<(Start, Outcome)>);

/// `joint.drive` `p` on `s`, as `solve` computes it. A copy computing ahead keeps what it does;
/// the window's run that follows takes it when it starts from the same place.
pub(super) fn drive(s: &mut Session, p: &Value, solve: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let Some(kept) = s.model.kept() else { return solve(s, p) };
    if !s.is_copy {
        let here: &Session = s;
        let found = kept.with_attached::<KeptDrives, _>(|drives| drives.0.iter().find(|(start, _)| start.is(here, p)).map(|(_, done)| done.clone()));
        return match found.flatten() {
            Some(done) => Ok(done.put(s)),
            None => solve(s, p),
        };
    }
    let start = Start::of(s, p);
    let (revision, generation) = (s.revision, s.doc_revision());
    // Taken while it solves, so the drive saying the joints are placed shows even when they were
    // said placed for this design already.
    let settled = s.joints_settled.take();
    let solved = solve(s, p);
    let placed = s.joints_settled.is_some();
    if !placed {
        s.joints_settled = settled;
    }
    let reply = solved?;
    let done = Outcome {
        reply: reply.clone(),
        doc: (!Arc::ptr_eq(&start.doc, &s.doc)).then(|| s.doc.clone()),
        forgot: s.doc_revision() != generation,
        moves: Moves::of(s),
        revisions: s.revision.wrapping_sub(revision),
        placed,
    };
    let _ = kept.with_attached::<KeptDrives, _>(|drives| {
        if drives.0.len() < MAX_KEPT {
            drives.0.push((start, done));
        }
    });
    Ok(reply)
}

#[cfg(test)]
#[path = "joints_drive_kept_tests.rs"]
mod tests;
