//! The sizes lately tried in the search for the largest round that fits, kept for the next search on
//! the same body and picks ([`crate::fillet_max_each`]).
//!
//! While a radius is dragged past what fits, every step of the mouse searches again. The sizes
//! tried are whole steps of a grid (three significant digits of the size asked), so searches from
//! nearby sizes try some of the same ones, bit for bit, and each is a whole fillet. A
//! fillet is a pure function of what [`Key`] holds, so an outcome found is the one building
//! again would give. What else a fillet reads on its thread is either set here, the same for every
//! size tried ([`fillet`]), or set and put back inside one fillet.
//!
//! What a fillet leaves on its thread beside its result is left again with an outcome found: the
//! code of its refusal, that it worded one by its rigor, and what it added to the counts a caller
//! reads ([`solidcore_ops::edges_kept`], [`solidcore_ops::edge_rides_left`]). One that was stopped is
//! not kept, nor one that ends the search (bad input, a kernel fault).
//!
//! Entries hold the body weakly, as [`crate::mesh_cache`] holds its records: a dead one is never
//! matched, and its address cannot be reused while the entry stays. They are few: at most
//! [`MOST`], of them [`MOST_BUILT`] bodies of [`MOST_FACES`] faces in all, the longest unused
//! going first. The lock is not held while a fillet is built.
//!
//! A radius asked for itself is new at each step of the mouse too, and its refusal names a size it
//! built for that: [`naming`] keeps which of those sizes build. What the faces beside the edges say of
//! the largest round ([`limit`]) is asked twice a step, and kept from the first to the second.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcore_ops::blend::{RoundLimit, SizesTried};
use solidcore_record::Vec3;

use crate::blend_corner::Rounds;
use crate::body::Body;
use crate::failure::ErrorCode;
use crate::native::EncodedIdentity;
use crate::{FilletTurn, KernelError, Result};

/// Outcomes kept at most: a refusal is a few words.
const MOST: usize = 128;
/// Of them, bodies at most.
const MOST_BUILT: usize = 16;
/// The faces of those bodies in all. A body with more than a quarter of them is not kept.
const MOST_FACES: usize = 20_000;

/// What a fillet is made with beside its body, picks and radius.
#[derive(PartialEq)]
struct How {
    turn: FilletTurn,
    overflow: solidcraft_smlib::Overflow,
    rigor: crate::rigor::Rigor,
    /// The kernel's own "Certify geometry", whether a certified run follows, a second try, only
    /// trying sizes, and only a paired riser.
    switches: [bool; 5],
    fixes: Vec<&'static str>,
}

impl How {
    /// As this thread makes one now.
    fn now(turn: FilletTurn) -> How {
        use solidcore_ops::session;
        How {
            turn,
            overflow: solidcraft_smlib::overflow(),
            // (only compared: the work itself notes where it asks, and so does an answer kept)
            rigor: crate::rigor::rigor_to_hand_on(),
            switches: [
                session::certifies(),
                crate::rigor::retry_follows(),
                session::second_try(),
                session::tries_sizes(),
                solidcraft_smlib::paired_riser(),
            ],
            fixes: session::fixes(),
        }
    }
}

/// What a body is to a fillet: its form and what it was made by, with the rounds on record that a
/// later round at their corner blends again and the faces the kernel takes unproved.
struct Of {
    body: EncodedIdentity,
    rounds: Option<Weak<Rounds>>,
    unchecked: Vec<usize>,
}

impl Of {
    fn body(body: &Body) -> Of {
        Of { body: crate::native::encoded_identity(body), rounds: body.rounds.as_ref().map(Arc::downgrade), unchecked: body.unchecked_faces() }
    }

    fn is(&self, body: &Body) -> bool {
        self.body.matches(body)
            && match (&self.rounds, &body.rounds) {
                (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), Arc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            }
            && self.unchecked == body.unchecked_faces()
    }
}

/// Everything that decides a fillet's outcome, its radius 0 where it is not one size's.
struct Key {
    of: Of,
    edges: Vec<[u64; 3]>,
    radius: u64,
    how: How,
}

impl Key {
    fn new(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Key {
        Key { of: Of::body(body), edges: bits(edges), radius: radius.to_bits(), how: How::now(turn) }
    }

    /// Whether `other`, made of `body`, is the same.
    fn is(&self, other: &Key, body: &Body) -> bool {
        self.radius == other.radius && self.edges == other.edges && self.how == other.how && self.of.is(body)
    }
}

/// Whether nothing is kept of work on `body`: another kernel's body, work that is traced (a report
/// wants its calls) and work on a budget of its own.
fn unkept(body: &Body) -> bool {
    body.held_body().is_some() || solidcraft_smlib::trace::current().is_some() || solidcore_ops::fuel::current() != solidcore_ops::fuel::Fuel::Default
}

/// The points' numbers, bit for bit.
fn bits(edges: &[Vec3]) -> Vec<[u64; 3]> {
    edges.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect()
}

#[derive(Clone)]
enum Outcome {
    /// The body made, without its record of rounds: that holds the body the fillet was given,
    /// which an entry must not keep alive. `rounds` is the rest of the record.
    Built { body: Box<Body>, rounds: Option<(Vec<(usize, f64)>, FilletTurn)> },
    /// A refusal another size may not have, with its code.
    Refused { error: KernelError, code: Option<ErrorCode> },
}

struct Entry {
    key: Key,
    outcome: Outcome,
    /// Whether the fillet worded a refusal by its rigor ([`crate::rigor::worded_by_rigor`]).
    worded: bool,
    /// What it added to the counts of edges kept and rides left.
    counted: [u64; 2],
}

impl Entry {
    fn faces(&self) -> Option<usize> {
        match &self.outcome {
            Outcome::Built { body, .. } => Some(body.face_count()),
            Outcome::Refused { .. } => None,
        }
    }
}

static RECENT: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

/// The fillet of `edges` at one size of a search, checked as it is built and its refusal naming
/// the kernel's estimate, a void of the body kept closed: as the search of a radius reduced to fit
/// makes each. The outcome kept for the same fillet where there is one.
pub(crate) fn fillet(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
    // these three are set here because nothing says from outside how a thread has them
    let build = || {
        #[cfg(test)]
        BUILT.with(|n| n.set(n.get() + 1));
        solidcore_ops::with_voids_kept(|| {
            solidcore_ops::with_estimated_sizes(|| {
                crate::validation::validating(crate::Validation::EachStep, || crate::blend::fillet_turning(body, edges, radius, turn)).0
            })
        })
    };
    if unkept(body) {
        return build();
    }
    let key = Key::new(body, edges, radius, turn);
    if let Some((outcome, worded, [kept, left])) = found(&key, body) {
        // (the fillet not built again may have asked for the rigor)
        solidcore_ops::session::note_proofs_asked();
        solidcore_ops::blend::count_again(kept, left);
        crate::rigor::carries(&key.of.unchecked);
        if worded {
            crate::rigor::worded_by_rigor();
        }
        return match outcome {
            Outcome::Built { body: made, rounds: Some((edges, turn)) } => Ok(made.with_rounds(body, edges, turn)),
            Outcome::Built { body: made, rounds: None } => Ok(*made),
            Outcome::Refused { error, code } => Err(crate::failure::remember(error, code)),
        };
    }
    let counts = || [solidcore_ops::edges_kept(), solidcore_ops::edge_rides_left()];
    let [kept, left] = counts();
    let (made, worded) = crate::rigor::within_retry(crate::rigor::retry_follows(), build);
    if worded {
        crate::rigor::worded_by_rigor();
    }
    if !crate::blend::cancelled()
        && let Some(outcome) = outcome(&key, &made)
    {
        let [kept_now, left_now] = counts();
        keep(Entry { key, outcome, worded, counted: [kept_now.wrapping_sub(kept), left_now.wrapping_sub(left)] });
    }
    made
}

/// `made` as it is kept; `None` for what is not.
fn outcome(key: &Key, made: &Result<Body>) -> Option<Outcome> {
    match made {
        Ok(made) => {
            if made.face_count() > MOST_FACES / 4 {
                return None;
            }
            let mut body = Box::new(made.clone());
            let rounds = match body.rounds.take() {
                Some(r) if key.of.is(&r.before) => Some((r.edges.clone(), r.turn)),
                Some(_) => return None,
                None => None,
            };
            Some(Outcome::Built { body, rounds })
        }
        Err(error @ (KernelError::TooLarge(_) | KernelError::Failed(_) | KernelError::Wrapper { .. })) => {
            Some(Outcome::Refused { error: error.clone(), code: crate::failure::code_for(error) })
        }
        Err(_) => None,
    }
}

/// The outcome kept for `key`, whose body is `body`, now the last used.
fn found(key: &Key, body: &Body) -> Option<(Outcome, bool, [u64; 2])> {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    let at = recent.iter().position(|e| e.key.is(key, body))?;
    let entry = recent.remove(at)?;
    let kept = (entry.outcome.clone(), entry.worded, entry.counted);
    recent.push_back(entry);
    Some(kept)
}

/// Keeps `entry`, and lets go what is dead or too much. Two threads may keep the same outcome:
/// either is found.
fn keep(entry: Entry) {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    recent.retain(|e| e.key.of.body.is_alive());
    recent.push_back(entry);
    while recent.len() > MOST {
        recent.pop_front();
    }
    loop {
        let built: Vec<usize> = recent.iter().filter_map(Entry::faces).collect();
        if built.len() <= MOST_BUILT && built.iter().sum::<usize>() <= MOST_FACES {
            break;
        }
        let Some(oldest) = recent.iter().position(|e| e.faces().is_some()) else { break };
        recent.remove(oldest);
    }
}

/// The sizes refusals of one fillet's radii built to name one, with what became of each.
struct Named {
    key: Key,
    /// A void of the body is kept closed.
    voids: bool,
    sizes: SizesTried,
}

/// Fillets kept so at most.
const MOST_NAMED: usize = 8;

static NAMED: Mutex<VecDeque<Named>> = Mutex::new(VecDeque::new());

/// `make`, the fillet of `edges` at a radius asked for itself, one kernel blend first: where that is
/// refused as too large, the size it names is not built again if an earlier radius's refusal built it
/// ([`solidcore_ops::blend::with_sizes_tried`]).
pub(crate) fn naming<T>(body: &Body, edges: &[Vec3], turn: FilletTurn, make: impl FnOnce() -> T) -> T {
    if unkept(body) {
        return make();
    }
    let (key, voids) = (Key::new(body, edges, 0.0, turn), solidcore_ops::blend::voids_are_kept());
    let known = {
        let named = NAMED.lock().unwrap_or_else(PoisonError::into_inner);
        named.iter().find(|n| n.voids == voids && n.key.is(&key, body)).map(|n| n.sizes.clone()).unwrap_or_default()
    };
    let before = known.len();
    if before > 0 {
        // (as may the sizes not built again)
        solidcore_ops::session::note_proofs_asked();
    }
    let ((made, sizes), worded) = crate::rigor::within_retry(crate::rigor::retry_follows(), || solidcore_ops::blend::with_sizes_tried(known, make));
    #[cfg(test)]
    BUILT.with(|n| n.set(n.get() + 1 + sizes.len() - before));
    if worded {
        crate::rigor::worded_by_rigor();
    } else if sizes.len() > before && !crate::blend::cancelled() {
        let mut named = NAMED.lock().unwrap_or_else(PoisonError::into_inner);
        named.retain(|n| n.key.of.body.is_alive() && !(n.voids == voids && n.key.is(&key, body)));
        named.push_back(Named { key, voids, sizes });
        while named.len() > MOST_NAMED {
            named.pop_front();
        }
    }
    made
}

/// The limit asked last, of a body and picks at a size.
static LIMITED: Mutex<Option<(Key, Option<RoundLimit>)>> = Mutex::new(None);

/// `ask`, what the faces beside `edges` say of a round of `radius`: asked again only once another was.
pub(crate) fn limit(body: &Body, edges: &[Vec3], radius: f64, ask: impl FnOnce() -> Option<RoundLimit>) -> Option<RoundLimit> {
    // on a budget of its own the faces can fail to answer
    if unkept(body) {
        return ask();
    }
    // the same for every turn
    let key = Key::new(body, edges, radius, FilletTurn::Mitre);
    let kept = LIMITED.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|(k, _)| k.is(&key, body)).map(|(_, limit)| *limit);
    if let Some(limit) = kept {
        solidcore_ops::session::note_proofs_asked();
        return limit;
    }
    let limit = ask();
    if !crate::blend::cancelled() {
        *LIMITED.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, limit));
    }
    limit
}

#[cfg(test)]
thread_local! {
    /// How many fillets [`fillet`] has built on this thread, and [`naming`], sizes to name included.
    static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `built` fillets more in [`built_in`]: those of a size taken from another thread.
#[cfg(test)]
pub(crate) fn count_built(built: usize) {
    BUILT.with(|n| n.set(n.get() + built));
}

/// How many fillets [`fillet`] and [`naming`] build on this thread while `f` runs, and what `f` gives.
#[cfg(test)]
pub(crate) fn built_in<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = BUILT.with(std::cell::Cell::get);
    let r = f();
    (r, BUILT.with(std::cell::Cell::get) - before)
}
