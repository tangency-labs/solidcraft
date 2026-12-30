//! Per-session modeling context (`SmContext`): traversal marks and their locks, the
//! "doing a Boolean" flag, notify callbacks and the context's own model size estimate
//! and zone tolerance; plus the mark-locking helper `SmNewMarkAndLock`, the
//! `SmMassPropertyBehavior` options and the `SM_API` context accessors.
//!
//! Upstream: `source/SMLib/inc/SmContext.h`, `source/SMLib/src/SmContext.cpp`,
//! `source/SMLib/inc/SmTopoTypes.h` (`SmMassPropertyBehavior`),
//! `source/SM_API/src/SmApiGeneral.cpp` (`SmApiCreateContext`, `SmApiGetOrCreateContext`).
//!
//! | Rust                                      | Upstream                                        |
//! |-------------------------------------------|-------------------------------------------------|
//! | [`Context`]                               | `SmContext`                                     |
//! | [`Context::new`], [`Context::default`]    | `SmContext::SmContext(double, double)` (no `SM_USE_GLOBAL_CACHE`) |
//! | [`Context::doing_boolean`]                | `SmContext::GetDoingBoolean`                    |
//! | [`IdentitySlot`], [`NotifyLease`], [`Context::take_notify_lease`], [`Context::restore_notify_lease`], [`KERNEL_KEY_BASE`], [`TOPOLOGY_KEY_BASE`], [`GEOMETRY_KEY_BASE`], [`MAX_BREP_SERIAL`], [`is_reserved_key`] | (none: kernel-issued notification identities; CO-PORTED by `topology.brep_p3`) |
//! | `Context::share_geometry_sequence` (crate) | store-owned allocation of geometry notification keys |
//! | [`Context::doing_boolean_mut`]            | `SmContext::GetDoingBooleanRef`                 |
//! | [`Context::set_doing_boolean`]            | `SmContext::SetDoingBoolean`                    |
//! | [`Context::user_notify_callback`]         | `SmContext::GetUserNotifyCallback`              |
//! | [`Context::set_user_notify_callback`]     | `SmContext::SetUserNotifyCallback` (unused upstream) |
//! | [`Context::sys_notify_callback`]          | `SmContext::GetSysNotifyCallback`               |
//! | [`Context::user_notify_callback_mut`], [`Context::sys_notify_callback_mut`] | the same getters, for `Execute` |
//! | [`NotifyCallback`], [`NotifyCallback::execute`] | `SmNotifyCallback`, `SmNotifyCallback::Execute` |
//! | [`NotifyCallback::owner_link`]            | (none: the `GetOwner()` / `GetEdge()` a callback reads) |
//! | [`Context::set_sys_notify_callback`]      | `SmContext::SetSysNotifyCallback`               |
//! | [`Context::this_model_size_estimate`]     | `SmContext::GetThisModelSizeEstimate`           |
//! | [`Context::set_this_model_size_estimate`] | `SmContext::SetThisModelSizeEstimate` (inline, `SM_USE_OLDTOL` build) |
//! | [`Context::set_this_large_small_size_ratio`] | `SmContext::SetThisLargeSmallSizeRatio`      |
//! | [`Context::this_zone_tol_3d`]             | `SmContext::m_sThisZoneTol3d` (`GetThisZoneTol3d`, unused upstream) |
//! | [`Context::stored_model_size_estimate`], [`Context::stored_large_small_size_ratio`] | the raw members `m_dThisModelSizeEstimate`, `m_dThisLargeSmallSizeRatio` |
//! | [`Context::current_mark`]                 | `SmContext::GetCurrentMark`                     |
//! | [`Context::is_mark_locked`]               | `SmContext::IsMarkLocked`                       |
//! | `Context::new_mark` (private)             | `SmContext::NewMark` (private, friend `SmNewMarkAndLock`) |
//! | [`MarkType`]                              | `SmMarkType`                                    |
//! | [`MarkLock`]                              | `SmNewMarkAndLock`                              |
//! | [`MarkLock::new`]                         | `SmNewMarkAndLock(const SmContext*, SmBitArray)` |
//! | [`MarkLock::new_pair`] | `SmNewMarkAndLock(SmContext*, SmContext*)` |
//! | [`MarkLock::unbound`], [`MarkLock::default`] | `SmNewMarkAndLock()`                         |
//! | [`MarkLock::release`]                     | `SmNewMarkAndLock::~SmNewMarkAndLock`           |
//! | [`MarkLock::mark_type`], [`MarkLock::mark_type1`], [`MarkLock::mark_type2`] | `GetMarkType`, `GetMarkType1`, `GetMarkType2` |
//! | [`MarkLock::context`]                     | `SmNewMarkAndLock::GetContext`                  |
//! | [`MarkLock::context2`]                    | `SmNewMarkAndLock::GetContext2`                 |
//! | [`MarkLock::new_mark`]                    | `SmNewMarkAndLock::NewMark`                     |
//! | [`MarkLock::set_context`]                 | `SmNewMarkAndLock::SetContext(SmContext*, SmMarkType)` |
//! | [`MarkLock::set_context_pair`]            | `SmNewMarkAndLock::SetContext(SmContext*, SmContext*)` |
//! | `lock_mark`, `unlock_mark` (private)      | `SmNewMarkAndLock::LockMark`, `UnlockMark`      |
//! | `unlocked_mark` (private)                 | `SmNewMarkAndLock::GetUnlockedMark`             |
//! | [`with_mark_lock`]                        | the scoped `{ SmNewMarkAndLock sMarkLock(pContext, mask); ... }` idiom |
//! | [`Context::claim_mark`], [`SharedMarkLock`] | the same idiom in a `const` query (`SmNewMarkAndLock(const SmContext*, mask)`) |
//! | [`MassPropertyBehavior`]                  | `SmMassPropertyBehavior` (and its constructor)  |
//! | [`create_context`]                        | `SmApiCreateContext`                            |
//! | [`get_or_create_context`]                 | `SmApiGetOrCreateContext`                       |
//!
//! Deviations:
//! - `SmNewMarkAndLock` holds `SmContext*` pointers and unlocks in its destructor.
//!   [`MarkLock`] instead stores the *indices* of its contexts in a caller-owned slice
//!   `&mut [Context]` (index equality plays pointer equality) and every method that
//!   touches a context takes that slice; the destructor is the explicit
//!   [`MarkLock::release`]. [`with_mark_lock`] gives the scoped form for a
//!   [`Kernel`]'s own context. A method that upstream would run through a null
//!   context pointer (a crash) returns [`SolidError::InvalidInput`], as does an index
//!   outside the slice.
//! - The marks and their locks are atomics, so that a `const` query that only holds the
//!   context shared (the port's `&Kernel`) can still claim a mark as upstream's do
//!   ([`Context::claim_mark`], whose guard unlocks on drop). The kernel is
//!   single-threaded: the accesses happen in program order.
//! - In `SmNewMarkAndLock(SmContext*, SmContext*)`, when `ctx1 != ctx2`, pinned v1.0.1
//!   picks `mark_type2` from the second context but increments the first context's mark
//!   twice and locks `mark_type1` in the second context, while the destructor unlocks
//!   `mark_type2` there (`WR-1`, finding `geom.context--notes`).
//!   [`MarkLock::new_pair`] advances and locks `(ctx2, mark_type2)`, so releasing every
//!   lock leaves no mark locked.
//! - `SM_ASSERT*`, `SM_ASSERT_MSG_BREAK` and `SM_DBG_WARN` only print messages in the
//!   release build and are not ported. `SmBoolean` flags are `bool`; `ULONG` marks are
//!   `u64` incremented with wrapping arithmetic, as in C.
//! - Notify callbacks are boxed [`NotifyCallback`] trait objects owned by the context
//!   (upstream stores borrowed raw pointers); `Execute` takes `&mut self` and is
//!   reached through [`Context::user_notify_callback_mut`] /
//!   [`Context::sys_notify_callback_mut`] by [`object::notify`].
//! - `SmApiGeneral.cpp` keeps one process-global `SmContext*`; the port takes the slot
//!   (`&mut Option<Context>`) from the caller.
//! - Store-owned contexts can share a geometry-key sequence without sharing their
//!   identity domains. The counter is owned, bounded and has no process-global state.
//! - The attribute-callback list, global user data (`void*`), `operator new/delete`,
//!   `Dump`, `GetTypeString` and `IsLockedMark` are unused upstream and not ported.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex, OnceLock, Weak,
};

use crate::error::{Result, SolidError};
use crate::geom::attribute::ObjectKey;
use crate::geom::object;
use crate::geom::tol;
use crate::kernel::Kernel;

/// One operation-owned optional metadata allowance. All query copies share it.
/// Canonical units are architecture-independent; exhaustion is permanently unknown.
#[derive(Clone, Debug)]
pub(crate) struct ProofWork {
    state: Arc<ProofWorkState>,
}

#[derive(Debug)]
struct ProofWorkState {
    remaining: AtomicUsize,
    disabled: AtomicBool,
    limit: usize,
}

impl ProofWork {
    /// Creates the existing observer allowance, including its fixed owner storage.
    pub(crate) fn new(limit: usize) -> Self {
        const OWNER_WORK: usize = 64;
        Self {
            state: Arc::new(ProofWorkState {
                remaining: AtomicUsize::new(limit.saturating_sub(OWNER_WORK)),
                disabled: AtomicBool::new(limit < OWNER_WORK),
                limit,
            }),
        }
    }

    /// Debits checked canonical work before optional computation or allocation.
    pub(crate) fn charge(&self, amount: Option<u64>) -> bool {
        let Some(amount) = amount.and_then(|n| usize::try_from(n).ok()) else {
            self.disable();
            return false;
        };
        if self.is_disabled() {
            return false;
        }
        // As in geometry_key: preserve MSRV 1.85 while 1.99 renames this API.
        #[allow(deprecated, reason = "try_update is newer than 1.85 (#14360)")]
        let charged =
            self.state
                .remaining
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                    left.checked_sub(amount)
                });
        if charged.is_ok() {
            return !self.is_disabled();
        }
        self.disable();
        false
    }

    /// Stops only the optional proof; it never changes a geometry operation.
    pub(crate) fn disable(&self) {
        self.state.disabled.store(true, Ordering::Relaxed);
        self.state.remaining.store(0, Ordering::Relaxed);
    }

    /// Whether a prior decline permanently discarded this operation's evidence.
    pub(crate) fn is_disabled(&self) -> bool {
        self.state.disabled.load(Ordering::Relaxed)
    }

    /// Retains the existing opaque certificate-owner equality.
    pub(crate) fn same_operation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    /// The real optional allowance is spent; caught only at its query boundary.
    pub(crate) fn stopped(&self, operation: &'static str) -> SolidError {
        let remaining = self.state.remaining.load(Ordering::Relaxed);
        SolidError::OutOfFuel {
            operation,
            spent: self.state.limit.saturating_sub(remaining) as u64,
            limit: self.state.limit as u64,
        }
    }
}

/// Which traversal mark of a context to use (`SmMarkType`). The discriminants are the
/// upstream bit values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum MarkType {
    /// `SM_MT_NOMARK`: no mark (also the unset value of a [`MarkLock`]).
    NoMark = 0,
    /// `SM_MT_MARK`: the general mark.
    Mark = 1,
    /// `SM_MT_MARK2`: the second general mark.
    Mark2 = 2,
    /// `SM_MT_MARK3`: the third general mark.
    Mark3 = 4,
    /// `SM_MT_MARKIO`: the mark used by draw / IO methods.
    MarkIo = 8,
    /// `SM_MT_MARKASSERT`: the mark used by validity checks.
    MarkAssert = 16,
    /// `SM_MT_ALLMARKS`: all marks; as a single mark it behaves like an unknown
    /// value (the `default:` branches upstream).
    AllMarks = 31,
}

impl MarkType {
    /// The upstream enum value (also the bit of the mark in a mark mask).
    #[must_use]
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// The mark type with upstream value `code`, if any.
    #[must_use]
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::NoMark),
            1 => Some(Self::Mark),
            2 => Some(Self::Mark2),
            4 => Some(Self::Mark3),
            8 => Some(Self::MarkIo),
            16 => Some(Self::MarkAssert),
            31 => Some(Self::AllMarks),
            _ => None,
        }
    }

    /// Index of the mark's counter and lock in a [`Context`]; `None` for
    /// [`MarkType::NoMark`] and [`MarkType::AllMarks`].
    const fn slot(self) -> Option<usize> {
        match self {
            Self::Mark => Some(0),
            Self::Mark2 => Some(1),
            Self::Mark3 => Some(2),
            Self::MarkIo => Some(3),
            Self::MarkAssert => Some(4),
            Self::NoMark | Self::AllMarks => None,
        }
    }
}

/// Mark mask selecting every mark (`SM_MT_ALLMARKS`).
pub const ALL_MARKS: i32 = MarkType::AllMarks as i32;

/// Index of `SM_MT_MARKIO` in the mark arrays (the `default:` mark upstream).
const MARK_IO: usize = 3;

/// An installed notify callback, or none (what a [`NotifyLease`] carries).
pub type BoxedCallback = Option<Box<dyn NotifyCallback>>;

/// One call to each installed observer. Owner links and notifications share their order.
#[derive(Debug, Clone)]
pub(super) enum CallbackEvent {
    Notify(
        object::NotifyOperation,
        object::ObjectRef,
        [Option<object::ObjectRef>; 3],
    ),
    OwnerLink(ObjectKey, Option<object::ObjectRef>),
    BoundaryEdit(Box<object::BoundaryEdit>, [bool; 2]),
}

impl CallbackEvent {
    /// Tells the user and the system observer, those that are there.
    fn tell(
        &self,
        user: Option<&mut (dyn NotifyCallback + 'static)>,
        sys: Option<&mut (dyn NotifyCallback + 'static)>,
    ) {
        if let Some(user) = user {
            self.send(user, 0);
        }
        if let Some(sys) = sys {
            self.send(sys, 1);
        }
    }

    fn send(&self, callback: &mut dyn NotifyCallback, observer: usize) {
        match self {
            Self::Notify(operation, caller, [a, b, c]) => {
                let _status = callback.execute(*operation, *caller, *a, *b, *c);
            }
            Self::OwnerLink(object, owner) => callback.owner_link(*object, *owner),
            Self::BoundaryEdit(event, admitted) => {
                if admitted.get(observer).copied().unwrap_or(false) {
                    callback.boundary_edit(**event);
                }
            }
        }
    }
}

/// Operation-local metadata events, separate from original callback ownership.
/// Both operands share this stream; no object identity is allocated by the relay.
#[derive(Clone, Debug)]
pub(crate) struct MetadataRelay {
    work: ProofWork,
    state: Arc<Mutex<MetadataRelayState>>,
}

#[derive(Debug, Default)]
struct MetadataRelayState {
    events: Vec<CallbackEvent>,
    capacity: usize,
    rejected: bool,
}

impl MetadataRelay {
    /// Reserves fixed relay ownership before allocating its shared state.
    pub(crate) fn new(work: ProofWork) -> Option<Self> {
        work.charge(Some(128)).then(|| Self {
            work,
            state: Arc::new(Mutex::new(MetadataRelayState::default())),
        })
    }

    fn same_stream(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    fn reject(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.rejected = true;
            state.events.clear();
        } else {
            self.work.disable();
        }
    }

    fn disable(&self) {
        self.work.disable();
        if let Ok(mut state) = self.state.lock() {
            // Every retained slot prepaid its later move/drop work.
            state.events.clear();
        }
    }

    fn record(&self, event: &CallbackEvent) {
        if self.work.is_disabled() {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            self.work.disable();
            return;
        };
        if state.rejected {
            return;
        }
        // A fixed event copy includes the boxed typed payload, when present.
        if !self.work.charge(Some(object::BOUNDARY_EVENT_WORK as u64)) {
            state.events.clear();
            return;
        }
        if state.events.len() == state.capacity {
            let capacity = state.capacity.max(4).checked_mul(2);
            let cost = capacity
                .and_then(|n| n.checked_mul(object::BOUNDARY_EVENT_WORK))
                .and_then(|n| n.checked_add(state.events.len()));
            if !self.work.charge(cost.and_then(|n| u64::try_from(n).ok())) {
                state.events.clear();
                return;
            }
            let Some(capacity) = capacity else {
                state.events.clear();
                return;
            };
            let additional = capacity - state.events.len();
            if state.events.try_reserve_exact(additional).is_err() {
                self.work.disable();
                state.events.clear();
                return;
            }
            state.capacity = capacity;
        }
        let copied = match event {
            CallbackEvent::Notify(operation, caller, data) => {
                CallbackEvent::Notify(*operation, *caller, *data)
            }
            CallbackEvent::OwnerLink(object, owner) => CallbackEvent::OwnerLink(*object, *owner),
            CallbackEvent::BoundaryEdit(edit, _) => {
                // Original callback admission never leases destination admission.
                CallbackEvent::BoundaryEdit(Box::new(**edit), [false; 2])
            }
        };
        state.events.push(copied);
    }

    /// Delivery uses Context's existing pending/callback pipeline, outside locks.
    pub(crate) fn drain_into(&self, context: &mut Context) {
        if !context
            .proof_work()
            .is_some_and(|work| work.same_operation(&self.work))
        {
            self.disable();
            return;
        }
        let events = {
            let Ok(mut state) = self.state.lock() else {
                self.work.disable();
                return;
            };
            if state.rejected {
                return;
            }
            if !self.work.charge(
                u64::try_from(state.events.len())
                    .ok()
                    .and_then(|n| n.checked_mul(2)),
            ) {
                state.events.clear();
                return;
            }
            if let Some(pending) = &mut context.pending_notifications {
                // The moved events must not cause uncharged growth in the destination.
                let cost = pending
                    .len()
                    .checked_add(state.events.len())
                    .and_then(|n| n.checked_mul(object::BOUNDARY_EVENT_WORK))
                    .and_then(|n| n.checked_add(pending.len()));
                if !self.work.charge(cost.and_then(|n| u64::try_from(n).ok()))
                    || pending.try_reserve_exact(state.events.len()).is_err()
                {
                    self.work.disable();
                    state.events.clear();
                    return;
                }
            }
            state.capacity = 0;
            core::mem::take(&mut state.events)
        };
        // No relay/Work lock is held across callbacks. These were already recorded
        // on emission; forwarding/replay must never record them a second time.
        for event in events {
            let event = match event {
                CallbackEvent::BoundaryEdit(edit, _) => {
                    let storage = object::BOUNDARY_EVENT_WORK;
                    let user = context
                        .user_notify_callback_mut()
                        .is_some_and(|c| c.reserve_boundary_edit(storage));
                    let system = context
                        .sys_notify_callback_mut()
                        .is_some_and(|c| c.reserve_boundary_edit(storage));
                    if !user && !system {
                        continue;
                    }
                    CallbackEvent::BoundaryEdit(edit, [user, system])
                }
                event => event,
            };
            context.deliver_observers(event);
        }
    }
}

/// A failed/unwound atomic edit invalidates optional evidence, without refunds.
struct MetadataCheckpoint {
    relay: MetadataRelay,
    committed: bool,
}

impl MetadataCheckpoint {
    fn new(relay: MetadataRelay) -> Self {
        Self {
            relay,
            committed: false,
        }
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for MetadataCheckpoint {
    fn drop(&mut self) {
        if !self.committed {
            self.relay.disable();
        }
    }
}

/// One edit whose observer calls are held back ([`Context::open_candidate`]). A [`NotifyLease`]
/// taken inside the edit holds it too, and so learns how the edit ended.
#[derive(Debug, Default)]
struct HeldEdit {
    /// Whether the edit was kept, unset while it runs.
    kept: OnceLock<bool>,
    /// The edits around it, the refusal of any of which undoes this one as well: more than one
    /// where a lease brought observers here out of an edit that runs elsewhere.
    around: HeldEdits,
}

/// The edits that held calls wait for: the calls are told once all of them are kept, and all around
/// them, and dropped once one is refused.
type HeldEdits = Vec<Arc<HeldEdit>>;

/// What becomes of the observer calls of some edits ([`HeldEdit::standing`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The edits and all around them were kept.
    Kept,
    /// One of the edits, or one around them, was refused.
    Refused,
    /// None was refused, and one still runs.
    Open,
}

impl HeldEdit {
    /// Shows `at` each of `edits` and of those around them once, but none around one that still runs:
    /// how that ends comes first.
    fn walk(edits: &[Arc<Self>], mut at: impl FnMut(&Arc<Self>)) {
        let mut seen: Vec<*const Self> = Vec::new();
        let mut next: Vec<&Arc<Self>> = edits.iter().rev().collect();
        while let Some(edit) = next.pop() {
            if seen.contains(&Arc::as_ptr(edit)) {
                continue;
            }
            seen.push(Arc::as_ptr(edit));
            at(edit);
            if edit.kept.get().is_some() {
                next.extend(edit.around.iter().rev());
            }
        }
    }

    /// How `edits` stand. Being kept settles nothing alone: an edit around one may still be refused,
    /// and undoes it then (#34749 review).
    fn standing(edits: &[Arc<Self>]) -> Standing {
        let mut standing = Standing::Kept;
        Self::walk(edits, |edit| match edit.kept.get() {
            Some(false) => standing = Standing::Refused,
            None if standing == Standing::Kept => standing = Standing::Open,
            _ => {}
        });
        standing
    }

    /// The nearest edits that still run, of `edits` and those around them.
    fn running(edits: &[Arc<Self>]) -> HeldEdits {
        let mut running = Vec::new();
        Self::walk(edits, |edit| {
            if edit.kept.get().is_none() {
                running.push(Arc::clone(edit));
            }
        });
        running
    }

    /// The edits that calls held for `edits` go on waiting for: those not kept yet. One refused since
    /// [`Self::standing`] was asked, by an edit that runs elsewhere, stays among them, and so drops the
    /// calls the next time; left out, nothing would tell that it was refused (#39522 review). Pinned by
    /// `an_edit_refused_as_its_calls_are_settled_still_drops_them`.
    fn waits(edits: &[Arc<Self>]) -> HeldEdits {
        let mut waits = Vec::new();
        Self::walk(edits, |edit| {
            if edit.kept.get() != Some(&true) {
                waits.push(Arc::clone(edit));
            }
        });
        waits
    }

    /// Whether calls that wait for `one` and calls that wait for `other` wait for the same.
    fn same(one: &[Arc<Self>], other: &[Arc<Self>]) -> bool {
        let holds = |all: &[Arc<Self>], edit| all.iter().any(|at| Arc::ptr_eq(at, edit));
        one.len() == other.len() && one.iter().all(|edit| holds(other, edit))
    }
}

/// The edits that the calls held in a context wait for.
#[derive(Debug)]
struct WaitsFor {
    edits: HeldEdits,
    /// [`HeldCalls::since`] of those calls.
    since: u64,
}

/// Calls held back for some edits. Only the observers of the identity domain they were made in know
/// the objects they name, so they are told to those, wherever a lease has them by then (#34749 review).
#[derive(Debug)]
struct HeldCalls {
    edits: HeldEdits,
    /// Which of its observers' queues this was, counted as they began: calls are told in the order
    /// they were made, whatever the order in which their queues were set aside (#34749 review).
    since: u64,
    observers: Weak<()>,
    events: Vec<CallbackEvent>,
    /// How many of the events the user's and the system's observer were each told.
    told: [usize; 2],
}

/// Puts `held` in the order in which its calls were made, and says of each how its edits stand
/// (`standing`), the newest asked first. An edit inside another is kept only with it, and the
/// other can be kept in another thread meanwhile: asked for first, the older call was passed over as
/// open, and the newer one, kept by then, told before it (#39522 review). Pinned by
/// `calls_of_an_edit_kept_as_they_are_read_are_never_passed_by_newer_ones`.
fn standings(
    held: &mut [HeldCalls],
    mut standing: impl FnMut(&[Arc<HeldEdit>]) -> Standing,
) -> Vec<Standing> {
    held.sort_by_key(|calls| calls.since);
    let newest_first = held.iter().rev();
    let mut all: Vec<Standing> = newest_first.map(|calls| standing(&calls.edits)).collect();
    all.reverse();
    all
}

impl HeldCalls {
    /// Tells the events to both observers, one event after another, and leaves none. Each observer's
    /// place is kept: where one panics at an event, the rest stays for both, that event for the other
    /// one too, and they are told it at the next call (#39522 review). The one that panicked is not
    /// told that event again. Pinned by `an_observer_that_panics_loses_no_call_of_its_pair`.
    fn tell<'a>(&mut self, mut user: BoxedRef<'a>, mut sys: BoxedRef<'a>) {
        let [by_user, by_sys] = &mut self.told;
        while let Some(event) = self.events.get((*by_user).min(*by_sys)) {
            let at = (*by_user).min(*by_sys);
            for (observer, (told, by)) in [(&mut *by_user, &mut user), (&mut *by_sys, &mut sys)]
                .into_iter()
                .enumerate()
            {
                if *told == at {
                    *told += 1;
                    if let Some(by) = by {
                        event.send(*by, observer);
                    }
                }
            }
        }
        self.events.clear();
        self.told = [0; 2];
    }
}

/// An observer to tell calls to, where there is one.
type BoxedRef<'a> = Option<&'a mut (dyn NotifyCallback + 'static)>;

/// Observers that a lease given back, or a setter, replaced while calls made for them were still held.
#[derive(Debug)]
struct ReplacedObservers {
    tag: Arc<()>,
    user: BoxedCallback,
    sys: BoxedCallback,
}

/// The observer calls held back for one candidate edit ([`Context::open_candidate`]); a scope
/// dropped without [`Context::close_candidate`] leaves its calls held in the context.
#[must_use]
pub(crate) struct CandidateScope {
    edit: Arc<HeldEdit>,
    /// The edit of the same context around it.
    outer: Option<Arc<HeldEdit>>,
    checkpoint: Option<MetadataCheckpoint>,
}

/// Restores only the optional relay after all inner notification leases restore.
struct MetadataRelayScope<'a> {
    kernel: &'a mut Kernel,
    previous: Option<MetadataRelay>,
    relay: MetadataRelay,
    committed: bool,
}

impl Drop for MetadataRelayScope<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.relay.disable();
        }
        self.kernel.context.metadata_relay = self.previous.take();
    }
}

/// Receiver of topology-change notifications (`SmNotifyCallback`).
pub trait NotifyCallback: std::fmt::Debug + Send {
    /// `SmNotifyCallback::Execute`: called once for every [`object::notify`] of an
    /// object whose context holds this callback, with the notifying object
    /// (`caller`) and the operation's data objects (see
    /// [`object::NotifyOperation`] for their meaning per operation). The status is
    /// ignored by [`object::notify`].
    ///
    /// # Errors
    ///
    /// Whatever the callback reports.
    fn execute(
        &mut self,
        operation: object::NotifyOperation,
        caller: object::ObjectRef,
        data1: Option<object::ObjectRef>,
        data2: Option<object::ObjectRef>,
        data3: Option<object::ObjectRef>,
    ) -> Result<()>;

    /// This callback as [`core::any::Any`], so that whoever installed it can
    /// recognise it in a context (upstream compares callback addresses, e.g.
    /// `SmTrackTopologyChanges::IsTracking`). The default, `None`, suits callbacks
    /// nobody needs to recognise.
    fn as_any(&self) -> Option<&dyn core::any::Any> {
        None
    }

    /// Mutable downcast for an owning observer. The default imposes no Any or
    /// static bound on existing callback implementations.
    fn as_any_mut(&mut self) -> Option<&mut dyn core::any::Any> {
        None
    }

    /// Reserves canonical architecture-independent producer-event work/storage
    /// before a deferred allocation. Old observers opt out without state changes.
    fn reserve_boundary_edit(&mut self, _logical_work: usize) -> bool {
        false
    }

    /// Observes only a successful producer's typed coverage construction.
    fn boundary_edit(&mut self, _event: object::BoundaryEdit) {}

    /// Records the object `object` is owned by (`SmCurve::GetOwner`,
    /// `SmSurface::GetOwner`, `SmEdgeuse::GetEdge`; `None` for a null owner) for the
    /// notifications that follow. An upstream callback reads these links from the
    /// notified objects themselves; an [`object::ObjectRef`] carries none, so the
    /// notifying code reports a link no notification announces (a UV trim curve's edge
    /// use, that edge use's edge) before the notification a callback needs it for
    /// ([`object::report_owner_link`]). The default ignores it.
    fn owner_link(&mut self, object: ObjectKey, owner: Option<object::ObjectRef>) {
        let _ = (object, owner);
    }
}

/// Shared modeling state (`SmContext`): traversal marks, the Boolean flag, notify
/// callbacks and the context's model size estimate and zone tolerance.
#[derive(Debug)]
pub struct Context {
    /// `m_lCurrentMark`, `m_lCurrentMark2`, `m_lCurrentMark3`, `m_lCurrentMarkIO`,
    /// `m_lCurrentMarkAssert`. Atomic so that a query holding the context shared can
    /// claim a mark ([`Context::claim_mark`]), as upstream's `const` queries do
    /// through `SmNewMarkAndLock(const SmContext*, ..)`; single-threaded use orders the
    /// accesses.
    current_marks: [AtomicU64; 5],
    /// `m_bMarkLock`, `m_bMark2Lock`, `m_bMark3Lock`, `m_bMarkIOLock`,
    /// `m_bMarkAssertLock`.
    mark_locks: [AtomicBool; 5],
    /// `m_bDoingBoolean`.
    doing_boolean: bool,
    /// `m_dThisModelSizeEstimate`.
    model_size_estimate: f64,
    /// `m_dThisLargeSmallSizeRatio`.
    large_small_size_ratio: f64,
    /// `m_sThisZoneTol3d`.
    zone_tol_3d: f64,
    /// `m_pUserNotifyCallback`.
    user_notify_callback: Option<Box<dyn NotifyCallback>>,
    /// `m_pSysNotifyCallBack`.
    sys_notify_callback: Option<Box<dyn NotifyCallback>>,
    /// Calls awaiting the outcome of an atomic edit, lent alongside the callbacks.
    pending_notifications: Option<Vec<CallbackEvent>>,
    /// The edits `pending_notifications` wait for, lent with them.
    pending_edit: Option<WaitsFor>,
    /// The innermost edit that runs in this context ([`Context::open_candidate`]). It stays here
    /// while a lease is out.
    candidate: Option<Arc<HeldEdit>>,
    /// Calls that wait for other edits than `pending_edit`, those of the edits around it among them,
    /// or for observers that are not here. A lease takes those of its observers along.
    late_notifications: Vec<HeldCalls>,
    /// The observers other than this context's own that some of those calls are for.
    replaced_observers: Vec<ReplacedObservers>,
    /// Optional observed operation fuel, without borrowing its callback.
    proof_work: Option<ProofWork>,
    /// Optional operation observer, lent with callbacks but never query metadata.
    metadata_relay: Option<MetadataRelay>,
    /// This context's notification identity domain (`Context::geometry_key`,
    /// `Context::brep_serial`), lent with the callbacks ([`NotifyLease`]).
    identities: IdentityDomain,
}

/// The reserved range of notification keys: the top bit set. Only the kernel issues
/// keys in it: topology keys ([`TOPOLOGY_KEY_BASE`], a B-rep serial, the object's
/// kind and its arena index) and geometry keys ([`GEOMETRY_KEY_BASE`]). A caller's own
/// labels stay below it ([`is_reserved_key`]).
pub const KERNEL_KEY_BASE: u64 = 0b10 << 62;

/// The kernel's topology keys: `0b10 << 62 | serial << 36 | kind << 32 | index`
/// (`topology::brep::p3::topology_ref`).
pub const TOPOLOGY_KEY_BASE: u64 = 0b10 << 62;

/// The kernel's geometry keys: both top bits set, then a counter of the issuing
/// domain.
pub const GEOMETRY_KEY_BASE: u64 = 0b11 << 62;

/// The largest B-rep serial a domain issues (26 bits, bits 36..62 of a topology key).
pub const MAX_BREP_SERIAL: u64 = (1 << 26) - 1;

/// Whether `key` is in the kernel's reserved range ([`KERNEL_KEY_BASE`]).
#[must_use]
pub const fn is_reserved_key(key: ObjectKey) -> bool {
    key.0 >= KERNEL_KEY_BASE
}

/// The token of one identity domain. Each [`Context`] makes its own and tokens are
/// told apart only by `Arc::ptr_eq` (never ordered or hashed), so no two domains are
/// confused.
#[derive(Debug)]
struct DomainToken(());

/// A context's notification identity domain: its token and how many geometry keys and
/// B-rep serials it has issued.
#[derive(Debug)]
struct IdentityDomain {
    token: Arc<DomainToken>,
    /// Tells the domain's observers from others, and lives as long as they do: unlike `token`, no
    /// object keeps it.
    observers: Arc<()>,
    /// How many queues of held calls began for those observers ([`HeldCalls::since`]).
    queues_begun: u64,
    /// Whether a typed event was ever held for those observers. A callback set in place of another
    /// is asked for its admission only then ([`Context::ask_admission`]).
    typed_held: bool,
    geometry_issued: Arc<AtomicU64>,
    breps_issued: u64,
    /// The stand-in a crate edit left while it lends the context's callbacks
    /// ([`Context::lend_notify`]): the context issues nothing and lends nothing until
    /// they are given back.
    lent: bool,
}

impl IdentityDomain {
    fn new() -> Self {
        Self {
            token: Arc::new(DomainToken(())),
            observers: Arc::new(()),
            queues_begun: 0,
            typed_held: false,
            geometry_issued: Arc::new(AtomicU64::new(0)),
            breps_issued: 0,
            lent: false,
        }
    }
}

/// A kernel-issued identity: the issuing domain and the value it issued (a geometry
/// key or a B-rep serial).
#[derive(Debug)]
struct Issued {
    domain: Arc<DomainToken>,
    value: u64,
}

/// Where an object keeps the notification identity the kernel issued it (upstream
/// passes the object itself, known by address): empty until a context issues one.
/// Only the crate fills a slot, from the context the object is notified through; an
/// identity is valid only in the domain that issued it, and any other domain issues a
/// fresh one. A clone is empty (a copy is another object), so no two live objects
/// hold one identity.
#[derive(Debug, Default)]
pub struct IdentitySlot(Identity);

/// What an [`IdentitySlot`] holds.
#[derive(Debug, Default)]
enum Identity {
    /// Nothing: no context has issued the object an identity.
    #[default]
    None,
    /// None of its own: a B-rep copied from the one of this serial, whose names its geometry's
    /// owners still are ([`IdentitySlot::names_kept`]).
    CopyOf(u64),
    /// The identity a context issued.
    Issued(Issued),
}

impl Clone for IdentitySlot {
    /// An empty slot: the copy is a new object.
    fn clone(&self) -> Self {
        Self::new()
    }
}

impl IdentitySlot {
    /// An empty slot.
    #[must_use]
    pub const fn new() -> Self {
        Self(Identity::None)
    }

    /// The issued identity, if there is one.
    const fn issued(&self) -> Option<&Issued> {
        match &self.0 {
            Identity::Issued(i) => Some(i),
            Identity::None | Identity::CopyOf(_) => None,
        }
    }

    /// The slot of a copy of this slot's B-rep that keeps its geometry's owners: no identity,
    /// and the serial those owners' kernel names are of.
    pub(crate) fn of_a_copy(&self) -> Self {
        Self(self.names_kept().map_or(Identity::None, Identity::CopyOf))
    }

    /// The serial of the kernel names a B-rep's geometry may be owned under: the one it was
    /// issued last, in whatever domain, or for a copy never issued one its source's.
    pub(crate) const fn names_kept(&self) -> Option<u64> {
        match &self.0 {
            Identity::None => None,
            Identity::CopyOf(serial) => Some(*serial),
            Identity::Issued(i) => Some(i.value),
        }
    }

    /// The issued value (a geometry key or a B-rep serial), once there is one.
    #[must_use]
    pub fn value(&self) -> Option<u64> {
        self.issued().map(|i| i.value)
    }

    /// The same identity in a second slot, for a [`crate::topology::Snapshot`] that stands
    /// in for this object while it is not live: the snapshot is only ever put back in
    /// place of the object ([`crate::topology::Brep::restore`]) or dropped, so no two live
    /// objects hold one identity.
    pub(crate) fn duplicate_for_snapshot(&self) -> Self {
        Self(match &self.0 {
            Identity::None => Identity::None,
            Identity::CopyOf(serial) => Identity::CopyOf(*serial),
            Identity::Issued(i) => Identity::Issued(Issued {
                domain: Arc::clone(&i.domain),
                value: i.value,
            }),
        })
    }
}

/// A context's notify callbacks and identity domain, lent to another context for a
/// while ([`Context::take_notify_lease`]), so that every identity the callbacks see
/// still comes from the domain they live with.
#[derive(Debug)]
pub struct NotifyLease {
    user: BoxedCallback,
    sys: BoxedCallback,
    pending: Option<Vec<CallbackEvent>>,
    pending_edit: Option<WaitsFor>,
    late: Vec<HeldCalls>,
    /// Observers replaced in a stand-in that ends here, with calls of theirs among `late`
    /// ([`Context::take_everything`]).
    replaced: Vec<ReplacedObservers>,
    relay: Option<MetadataRelay>,
    identities: IdentityDomain,
}

/// Return the callbacks and identity domain even when the caller unwinds.
struct NotificationScope<'a> {
    kernel: &'a mut Kernel,
    notifications: Context,
}
impl Drop for NotificationScope<'_> {
    fn drop(&mut self) {
        self.kernel
            .context
            .install_lease(self.notifications.take_everything());
    }
}

/// Lend the callbacks back to the stand-in even when the caller unwinds
/// ([`Context::with_lease_returned`]).
struct ReturnedLease<'a> {
    kernel: &'a mut Kernel,
    lent: &'a mut Context,
}
impl Drop for ReturnedLease<'_> {
    fn drop(&mut self) {
        // (with the calls held here for observers replaced here, so that the order of all held calls
        // stays one, #35649 review)
        let lease = self.kernel.context.take_everything();
        self.kernel.context.identities.lent = true;
        self.lent.install_lease(lease);
    }
}

/// The refusal of a context whose callbacks a crate edit has lent out
/// ([`Context::lend_notify`]): a nested edit through it would notify no callback, in
/// another domain.
const NOTIFY_LENT: SolidError = SolidError::InvalidInput {
    operation: "geom::context::lend_notify",
    reason: "the context's notify callbacks are lent to an edit in progress (nested edit)",
};

/// The refusal of an exhausted identity domain.
const IDENTITIES_EXHAUSTED: SolidError = SolidError::InvalidInput {
    operation: "geom::context::identities",
    reason: "the context has issued every notification identity of the kind",
};

impl Default for Context {
    /// `SmContext()`: both sizes [`tol::USE_DEFAULT`].
    fn default() -> Self {
        Self::new(tol::USE_DEFAULT, tol::USE_DEFAULT)
    }
}

impl Context {
    /// The geometry key the object owning `slot` is notified under in this context:
    /// the slot's key when this context's domain issued it, else a fresh key of the
    /// domain, stored in the slot (the object enters the domain). Keys are in
    /// [`GEOMETRY_KEY_BASE`]'s range and unique among those the domain has issued.
    ///
    /// # Errors
    ///
    /// `InvalidInput` once the domain has issued every geometry key, or while a crate
    /// edit has lent the context's callbacks ([`Context::lend_notify`]).
    pub fn geometry_key(&mut self, slot: &mut IdentitySlot) -> Result<ObjectKey> {
        self.check_not_lent()?;
        if let Some(i) = slot.issued() {
            if Arc::ptr_eq(&i.domain, &self.identities.token) {
                return Ok(ObjectKey(i.value));
            }
        }
        // Only key uniqueness is shared, not model data.
        // Rust 1.99 deprecates `fetch_update` as a rename of `try_update`, which rust-version
        // 1.85 doesn't have yet, so it stays (#14360).
        #[allow(deprecated, reason = "try_update is newer than 1.85 (#14360)")]
        let n = self
            .identities
            .geometry_issued
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |issued| {
                issued
                    .checked_add(1)
                    .filter(|next| *next <= !GEOMETRY_KEY_BASE)
            })
            .map_err(|_| IDENTITIES_EXHAUSTED)?
            + 1;
        let key = GEOMETRY_KEY_BASE | n;
        slot.0 = Identity::Issued(Issued {
            domain: Arc::clone(&self.identities.token),
            value: key,
        });
        Ok(ObjectKey(key))
    }

    /// Join a store-owned geometry sequence without changing this context's domain
    /// or previously issued identities. New keys are unique across the store's
    /// kernels; callbacks and identity leases retain their original domains.
    pub(crate) fn share_geometry_sequence(&mut self, sequence: Arc<AtomicU64>) -> Result<()> {
        self.check_not_lent()?;
        sequence.fetch_max(
            self.identities.geometry_issued.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.identities.geometry_issued = sequence;
        Ok(())
    }

    /// The serial the B-rep owning `slot` is notified under in this context (its
    /// objects' topology keys hold it): the slot's when this context's domain issued
    /// it, else a fresh serial of the domain, stored in the slot. Serials run from 1 to
    /// [`MAX_BREP_SERIAL`].
    ///
    /// # Errors
    ///
    /// `InvalidInput` once the domain has issued every serial, or while a crate edit
    /// has lent the context's callbacks ([`Context::lend_notify`]).
    pub fn brep_serial(&mut self, slot: &mut IdentitySlot) -> Result<u64> {
        self.check_not_lent()?;
        if let Some(serial) = self.issued_brep_serial(slot) {
            return Ok(serial);
        }
        let serial = self.fresh_serial()?;
        slot.0 = Identity::Issued(Issued {
            domain: Arc::clone(&self.identities.token),
            value: serial,
        });
        Ok(serial)
    }

    /// The serial this context's domain issued the B-rep owning `slot`, if it did.
    pub fn issued_brep_serial(&self, slot: &IdentitySlot) -> Option<u64> {
        slot.issued()
            .filter(|i| Arc::ptr_eq(&i.domain, &self.identities.token))
            .map(|i| i.value)
    }

    fn fresh_serial(&mut self) -> Result<u64> {
        let n = self.identities.breps_issued + 1;
        if n > MAX_BREP_SERIAL {
            return Err(IDENTITIES_EXHAUSTED);
        }
        self.identities.breps_issued = n;
        Ok(n)
    }

    /// Borrow notification callbacks alongside the live kernel without moving
    /// the kernel's traversal marks or tolerances. Notification APIs use mutable
    /// Context while geometry APIs borrow Kernel; both refer to one upstream
    /// context. The callbacks travel with their identity domain
    /// ([`Context::lend_notify`]), and are restored on returned errors and unwinding callbacks as well.
    /// The snapshot `Context` is read-only apart from its callbacks: mark, mark-lock
    /// and doing-Boolean changes the action makes to it are dropped on return.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, before anything moves, when they are already lent (a nested
    /// lend would notify nobody, in another domain).
    pub fn with_notification_context<T>(
        k: &mut Kernel,
        action: impl FnOnce(&mut Kernel, &mut Context) -> T,
    ) -> Result<T> {
        Self::with_lent_notifications(k, k.context.metadata_copy(), action)
    }

    /// Whether a crate edit has the callbacks and identity domain on loan
    /// ([`Context::lend_notify`]): another lend is refused until it ends.
    pub(crate) const fn notify_is_lent(&self) -> bool {
        self.identities.lent
    }

    /// Lend the callbacks to the given stand-in, returning them on unwind as well.
    pub(crate) fn with_lent_notifications<T>(
        k: &mut Kernel,
        notifications: Self,
        action: impl FnOnce(&mut Kernel, &mut Self) -> T,
    ) -> Result<T> {
        let lease = k.context.lend_notify()?;
        let mut scope = NotificationScope {
            kernel: k,
            notifications,
        };
        // (the scope stands first: a held call told here may panic, and the lease comes back then
        // too, #39522 review)
        scope.notifications.install_lease(lease);
        Ok(action(scope.kernel, &mut scope.notifications))
    }

    /// Gives the callbacks and identity domain `lent` holds (the stand-in of
    /// [`Context::with_notification_context`]) back to the kernel context for
    /// `action`, and lends them to `lent` again afterwards, also when `action`
    /// unwinds: upstream has one context, so an edit nested in the lend notifies
    /// and names through it like any other. With no stand-in, or a kernel context
    /// that is not lent, `action` runs as is.
    pub fn with_lease_returned<T>(
        k: &mut Kernel,
        lent: Option<&mut Self>,
        action: impl FnOnce(&mut Kernel) -> T,
    ) -> T {
        let Some(lent) = lent.filter(|_| k.context.identities.lent) else {
            return action(k);
        };
        lent.settle_ended();
        let scope = ReturnedLease { kernel: k, lent };
        scope.kernel.context.install_lease(scope.lent.take_lease());
        action(scope.kernel)
    }

    /// An immutable metadata snapshot, without copying callback ownership.
    pub(crate) fn metadata_copy(&self) -> Self {
        Self {
            current_marks: self
                .current_marks
                .each_ref()
                .map(|m| AtomicU64::new(m.load(Ordering::Relaxed))),
            mark_locks: self
                .mark_locks
                .each_ref()
                .map(|l| AtomicBool::new(l.load(Ordering::Relaxed))),
            doing_boolean: self.doing_boolean,
            model_size_estimate: self.model_size_estimate,
            large_small_size_ratio: self.large_small_size_ratio,
            zone_tol_3d: self.zone_tol_3d,
            user_notify_callback: None,
            sys_notify_callback: None,
            pending_notifications: None,
            pending_edit: None,
            candidate: None,
            late_notifications: Vec::new(),
            replaced_observers: Vec::new(),
            proof_work: None,
            metadata_relay: None,
            identities: IdentityDomain::new(),
        }
    }

    /// Creates a context (`SmContext::SmContext(double, double)`): every mark at 1 and
    /// unlocked, not in a Boolean, no callbacks; the zone tolerance follows from the
    /// model size estimate as in [`Context::set_this_model_size_estimate`]. Pass
    /// [`tol::USE_DEFAULT`] for the system values.
    #[must_use]
    pub fn new(model_size_estimate: f64, large_small_size_ratio: f64) -> Self {
        Self {
            current_marks: [1; 5].map(AtomicU64::new),
            mark_locks: [false; 5].map(AtomicBool::new),
            doing_boolean: false,
            model_size_estimate,
            large_small_size_ratio,
            zone_tol_3d: tol::size_estimate_to_zone_tol_3d(model_size_estimate),
            user_notify_callback: None,
            sys_notify_callback: None,
            pending_notifications: None,
            pending_edit: None,
            candidate: None,
            late_notifications: Vec::new(),
            replaced_observers: Vec::new(),
            proof_work: None,
            metadata_relay: None,
            identities: IdentityDomain::new(),
        }
    }

    /// Whether a Boolean operation is running (`GetDoingBoolean`).
    #[must_use]
    pub const fn doing_boolean(&self) -> bool {
        self.doing_boolean
    }

    /// Mutable access to the Boolean flag (`GetDoingBooleanRef`).
    pub fn doing_boolean_mut(&mut self) -> &mut bool {
        &mut self.doing_boolean
    }

    /// Sets the Boolean flag (`SetDoingBoolean`).
    pub fn set_doing_boolean(&mut self, doing_boolean: bool) {
        self.doing_boolean = doing_boolean;
    }

    /// Attaches the same optional owner without moving a notification callback.
    pub(crate) fn set_proof_work(&mut self, work: Option<ProofWork>) {
        self.proof_work = work;
    }

    /// The observed operation's allowance; metadata copies deliberately omit it.
    pub(crate) fn proof_work(&self) -> Option<&ProofWork> {
        self.proof_work.as_ref()
    }

    /// Producer opt-in while original Kernel callbacks remain installed.
    pub(crate) fn reserve_relay_boundary_edit(&self, work: usize) -> bool {
        self.metadata_relay
            .as_ref()
            .is_some_and(|relay| relay.work.charge(u64::try_from(work).ok()))
    }

    /// A relay-only producer must not notify original callbacks that opted out.
    pub(super) fn notify_relay_boundary_edit(&mut self, event: object::BoundaryEdit) {
        if let Some(relay) = &self.metadata_relay {
            if !relay.work.is_disabled() {
                // Producer storage was reserved before this temporary payload.
                relay.record(&CallbackEvent::BoundaryEdit(Box::new(event), [false; 2]));
            }
        }
    }

    /// The actual planar operation borrows this metadata stream, not callbacks.
    pub(crate) fn with_metadata_relay<T>(
        k: &mut Kernel,
        relay: Option<MetadataRelay>,
        edit: impl FnOnce(&mut Kernel) -> Result<T>,
    ) -> Result<T> {
        let Some(relay) = relay else {
            return edit(k);
        };
        if k.context
            .metadata_relay
            .as_ref()
            .is_some_and(|old| !old.same_stream(&relay))
        {
            // A different nested observer cannot replace the outer operation.
            if k.context
                .metadata_relay
                .as_ref()
                .is_some_and(|old| old.work.same_operation(&relay.work))
            {
                // Reject only this stream: the outer stream owns the same fuel.
                relay.reject();
            } else {
                relay.disable();
            }
            return edit(k);
        }
        let previous = k.context.metadata_relay.replace(relay.clone());
        let mut scope = MetadataRelayScope {
            kernel: k,
            previous,
            relay,
            committed: false,
        };
        let result = edit(scope.kernel);
        scope.committed = result.is_ok();
        result
    }

    /// The application's notify callback (`GetUserNotifyCallback`).
    #[must_use]
    pub fn user_notify_callback(&self) -> Option<&dyn NotifyCallback> {
        self.user_notify_callback.as_deref()
    }

    /// The application's notify callback, for calling it (`GetUserNotifyCallback`
    /// as used by `SmObject::Notify`).
    pub fn user_notify_callback_mut(&mut self) -> Option<&mut (dyn NotifyCallback + 'static)> {
        self.user_notify_callback.as_deref_mut()
    }

    /// Sets the application's notify callback (`SetUserNotifyCallback`). Calls still held here for
    /// an edit that has ended elsewhere are told to the one it replaces first (#39522 review). Where
    /// a panic unwinds they are told to it later, at the next call here, and never to the new one.
    /// Pinned by `an_observer_replaced_while_a_panic_unwinds_is_told_its_calls`.
    pub fn set_user_notify_callback(&mut self, callback: Option<Box<dyn NotifyCallback>>) {
        self.settle_ended();
        let before = core::mem::replace(&mut self.user_notify_callback, callback);
        self.keep_told(before, false);
        self.ask_admission(0);
    }

    /// The calls left here that only a panic keeps from being told stay those of the observer they were
    /// made for: the user's or the system's (`of_sys`), `before`, which a setter has just replaced. The
    /// other one is left its own calls. Where there was none before, nobody is told them in its place,
    /// the new one neither.
    ///
    /// The two are told each event as they are where none was replaced: the user's observer before the
    /// system's, one event after another, so each event stands on its own here (#40645 review). Pinned
    /// by `a_replaced_observer_keeps_its_place_in_the_order_of_the_calls`.
    fn keep_told(&mut self, before: BoxedCallback, of_sys: bool) {
        let here = Arc::downgrade(&self.identities.observers);
        let tag = Arc::new(());
        let mut left = false;
        let mut late = Vec::new();
        let now = standings(&mut self.late_notifications, HeldEdit::standing);
        for (held, now) in core::mem::take(&mut self.late_notifications)
            .into_iter()
            .zip(now)
        {
            if !(now == Standing::Kept && held.observers.ptr_eq(&here)) {
                late.push(held);
                continue;
            }
            let [by_user, by_sys] = held.told;
            for (at, event) in held.events.into_iter().enumerate() {
                let [user, sys] = [by_user, by_sys].map(|told| usize::from(told > at));
                let (its, others) = if of_sys {
                    ([1, sys], [user, 1])
                } else {
                    ([user, 1], [1, sys])
                };
                let calls = |observers, event, told| HeldCalls {
                    edits: held.edits.clone(),
                    since: held.since,
                    observers,
                    events: vec![event],
                    told,
                };
                let its = (before.is_some() && its != [1; 2])
                    .then(|| calls(Arc::downgrade(&tag), event.clone(), its));
                left |= its.is_some();
                let others = (others != [1; 2]).then(|| calls(here.clone(), event, others));
                let [first, second] = if of_sys { [others, its] } else { [its, others] };
                late.extend(first.into_iter().chain(second));
            }
        }
        self.late_notifications = late;
        if left {
            let (user, sys) = if of_sys {
                (None, before)
            } else {
                (before, None)
            };
            self.replaced_observers
                .push(ReplacedObservers { tag, user, sys });
        }
    }

    /// The system notify callback (`GetSysNotifyCallback`).
    #[must_use]
    pub fn sys_notify_callback(&self) -> Option<&dyn NotifyCallback> {
        self.sys_notify_callback.as_deref()
    }

    /// The system notify callback, for calling it (`GetSysNotifyCallback` as used
    /// by `SmObject::Notify`).
    pub fn sys_notify_callback_mut(&mut self) -> Option<&mut (dyn NotifyCallback + 'static)> {
        self.sys_notify_callback.as_deref_mut()
    }

    /// Sets the system notify callback (`SetSysNotifyCallback`; upstream only warns
    /// in debug builds when one is already set). As [`Context::set_user_notify_callback`] for
    /// calls still held here.
    pub fn set_sys_notify_callback(&mut self, callback: Option<Box<dyn NotifyCallback>>) {
        self.settle_ended();
        let before = core::mem::replace(&mut self.sys_notify_callback, callback);
        self.keep_told(before, true);
        self.ask_admission(1);
    }

    /// Asks the callback just set at `slot` whether it takes each typed event still held for the
    /// observers here. The answer held with an event is the one the callback before gave, whose storage
    /// says nothing of this one's (#40645 review). Without a callback nothing is admitted.
    ///
    /// None is admitted until the callback has said so for it: one that panics as it is asked leaves
    /// the rest without (#40645 review).
    ///
    /// Pinned by `a_callback_set_inside_an_edit_is_asked_for_the_typed_events_held`.
    fn ask_admission(&mut self, slot: usize) {
        if !self.identities.typed_held {
            return;
        }
        let here = Arc::downgrade(&self.identities.observers);
        let Self {
            pending_notifications,
            late_notifications,
            user_notify_callback,
            sys_notify_callback,
            ..
        } = &mut *self;
        let callback = if slot == 0 {
            user_notify_callback
        } else {
            sys_notify_callback
        };
        let late = late_notifications
            .iter_mut()
            .filter(|held| held.observers.ptr_eq(&here))
            // (not for those that stay the callback's that was replaced: `keep_told`)
            .filter(|held| held.told.get(slot).is_some_and(|&told| told < held.events.len()))
            .flat_map(|held| held.events.iter_mut());
        let mut asked: Vec<&mut bool> = late
            .chain(pending_notifications.iter_mut().flatten())
            .filter_map(|event| match event {
                CallbackEvent::BoundaryEdit(_, admitted) => admitted.get_mut(slot),
                _ => None,
            })
            .collect();
        for admitted in &mut asked {
            **admitted = false;
        }
        if let Some(callback) = callback.as_deref_mut() {
            for admitted in asked {
                *admitted = callback.reserve_boundary_edit(object::BOUNDARY_EVENT_WORK);
            }
        }
    }

    /// Whether any notify observer (`user_notify_callback`, `sys_notify_callback`,
    /// `metadata_relay`, or a pending candidate notification buffer) would observe a call
    /// to [`Context::notify_observers`].
    #[must_use]
    pub(crate) const fn has_notify_observers(&self) -> bool {
        self.user_notify_callback.is_some()
            || self.sys_notify_callback.is_some()
            || self.metadata_relay.is_some()
            || self.pending_notifications.is_some()
    }

    pub(super) fn notify_observers(&mut self, event: CallbackEvent) {
        if let Some(relay) = &self.metadata_relay {
            relay.record(&event);
        }
        self.deliver_observers(event);
    }

    /// Existing callback delivery, also used for replay of already-recorded events.
    fn deliver_observers(&mut self, event: CallbackEvent) {
        let settles = self.set_ended_aside();
        if matches!(&event, CallbackEvent::BoundaryEdit(..)) {
            self.identities.typed_held |= settles || self.pending_notifications.is_some();
        }
        if let Some(pending) = &mut self.pending_notifications {
            pending.push(event);
        } else if settles {
            // held as well while the calls before it are told: an observer that a lease replaced can
            // panic at one of those, and this call is told at the next one then (#39522 review). Pinned
            // by `a_call_is_not_lost_where_an_observer_replaced_before_it_panics`
            let since = self.next_queue();
            self.late_notifications.push(HeldCalls {
                edits: Vec::new(),
                since,
                observers: Arc::downgrade(&self.identities.observers),
                events: vec![event],
                told: [0; 2],
            });
        } else {
            self.send(&event);
        }
        if settles {
            self.settle_late();
        }
    }

    /// Settles the queue held here where the edit it waits for has ended in another context: a lease
    /// taken in that edit brought it, and nothing here learns of the end. Asked before the next call
    /// is held, so that one of later work does not wait for, or go with, an edit that is over
    /// (#39522 review). Pinned by `a_queue_whose_trial_ended_elsewhere_is_settled_at_the_next_call`.
    ///
    /// So are the calls set aside here for observers that a lease replaced, whatever queue is held
    /// now. Pinned by `an_observer_replaced_in_a_trial_is_told_its_calls_at_the_next_call`.
    fn settle_ended(&mut self) {
        if self.set_ended_aside() {
            self.settle_late();
        }
    }

    /// The first half of [`Self::settle_ended`], which tells nothing yet: a queue here whose edit is
    /// over is set aside. Returns whether [`Self::settle_late`] has calls to hand on.
    fn set_ended_aside(&mut self) -> bool {
        let is_over = |edits: &[Arc<HeldEdit>]| HeldEdit::standing(edits) != Standing::Open;
        if matches!(&self.pending_edit, Some(at) if is_over(&at.edits)) {
            let ended = self.put_aside(Arc::downgrade(&self.identities.observers));
            // (where one was refused, later calls wait for the others alone)
            self.hold_for(HeldEdit::running(&ended));
            return true;
        }
        self.late_notifications
            .iter()
            .any(|held| is_over(&held.edits))
    }

    /// Calls the observers now, whatever edit runs.
    fn send(&mut self, event: &CallbackEvent) {
        event.tell(
            self.user_notify_callback.as_deref_mut(),
            self.sys_notify_callback.as_deref_mut(),
        );
    }

    /// Starts holding back this context's observer calls for one candidate edit that may still
    /// be refused after it ran (a heal's trial edit, rolled back by a snapshot): the calls wait
    /// until [`Context::close_candidate`] delivers them for a kept candidate or drops them for
    /// a refused one ([`Context::with_committed_notifications`] for a caller that holds this
    /// context only through the edit's notification environment).
    pub(crate) fn open_candidate(&mut self) -> CandidateScope {
        self.settle_ended();
        // (the calls of the edit around this one are set aside, not kept in the scope: a lease taken
        // in this one takes them along, #40645 review)
        let mut around = self.put_aside(Arc::downgrade(&self.identities.observers));
        // (it runs inside that edit also where a lease has taken all that waits for it away)
        around.extend(self.candidate.clone());
        let edit = Arc::new(HeldEdit {
            kept: OnceLock::new(),
            around,
        });
        self.hold_for(vec![Arc::clone(&edit)]);
        CandidateScope {
            outer: self.candidate.replace(Arc::clone(&edit)),
            edit,
            checkpoint: self.metadata_relay.clone().map(MetadataCheckpoint::new),
        }
    }

    /// Holds back the calls for the observers here from now on, until `edits` have ended; with none,
    /// nothing is held back.
    fn hold_for(&mut self, edits: HeldEdits) {
        if edits.is_empty() {
            return;
        }
        let since = self.next_queue();
        self.pending_edit = Some(WaitsFor { edits, since });
        self.pending_notifications = Some(Vec::new());
    }

    /// The [`HeldCalls::since`] of a queue that begins now.
    fn next_queue(&mut self) -> u64 {
        let since = self.identities.queues_begun.saturating_add(1);
        self.identities.queues_begun = since;
        since
    }

    /// Sets the calls held here aside for `observers`, which they were made for, and holds back none
    /// until [`Self::hold_for`]. Returns the edits they wait for.
    fn put_aside(&mut self, observers: Weak<()>) -> HeldEdits {
        let Some(WaitsFor { edits, since }) = self.pending_edit.take() else {
            return Vec::new();
        };
        let events = self.pending_notifications.take().unwrap_or_default();
        if !events.is_empty() {
            self.late_notifications.push(HeldCalls {
                edits: edits.clone(),
                since,
                observers,
                events,
                told: [0; 2],
            });
        }
        edits
    }

    /// Ends `scope` ([`Context::open_candidate`]): with `keep`, its observer calls are
    /// delivered in order (or passed to the enclosing scope); without, they are dropped.
    pub(crate) fn close_candidate(&mut self, scope: CandidateScope, keep: bool) {
        let CandidateScope {
            edit,
            outer,
            checkpoint,
        } = scope;
        self.candidate = outer;
        // a lease that left with this edit's calls reads it when it is given back
        edit.kept.get_or_init(|| keep);
        // what the last calls wait for, beside this edit: one that a lease came out of, whose
        // refusal undoes this one too (#39522 review)
        let mut waited = self.put_aside(Arc::downgrade(&self.identities.observers));
        waited.push(edit);
        self.hold_for(HeldEdit::running(&waited));
        self.settle_late();
        if let Some(checkpoint) = checkpoint {
            if keep && HeldEdit::standing(&waited) != Standing::Refused {
                checkpoint.commit();
            }
        }
    }

    /// Hands on the held calls that need not wait any longer: told to their own observers where every
    /// edit around them was kept, dropped where one was refused. The others go on waiting: with the
    /// calls of the edit that runs here, or on their own for another edit or for observers that a
    /// lease still has. An edit that only began later has no say in it (#34749 review). Each observer
    /// is told its calls in the order they were made. Pinned by
    /// `an_observer_replaced_inside_an_inner_edit_is_told_its_calls_in_order`.
    ///
    /// While a panic unwinds nothing is told: a lease comes back in a destructor then, and an observer
    /// that panics as well would end the process. Such calls wait for the next call here (#39522
    /// review). Pinned by `a_held_call_is_not_told_while_a_panic_unwinds`. The calls not told yet stay
    /// here while others are told, so an observer that panics loses no other observer's calls. Pinned
    /// by `an_observer_that_panics_loses_no_other_observers_calls`.
    fn settle_late(&mut self) {
        if self.late_notifications.is_empty() && self.replaced_observers.is_empty() {
            return;
        }
        let here = Arc::downgrade(&self.identities.observers);
        let now = standings(&mut self.late_notifications, HeldEdit::standing);
        let Self {
            late_notifications,
            replaced_observers,
            user_notify_callback,
            sys_notify_callback,
            ..
        } = &mut *self;
        for (held, now) in late_notifications.iter_mut().zip(now) {
            if now != Standing::Kept || std::thread::panicking() {
                continue;
            }
            let its_own =
                |by: &&mut ReplacedObservers| held.observers.ptr_eq(&Arc::downgrade(&by.tag));
            let (user, sys) = if held.observers.ptr_eq(&here) {
                (&mut *user_notify_callback, &mut *sys_notify_callback)
            } else if let Some(by) = replaced_observers.iter_mut().find(its_own) {
                (&mut by.user, &mut by.sys)
            } else {
                continue;
            };
            held.tell(user.as_deref_mut(), sys.as_deref_mut());
        }
        // those that wait for what the calls held here wait for, and were made right before them,
        // the newest first
        let mut before: Vec<Vec<CallbackEvent>> = Vec::new();
        let ours = self.pending_edit.as_ref();
        let ours = ours.map(|at| HeldEdit::waits(&at.edits));
        // (the newest asked first here as well: an older call taken for an open one goes with the calls
        // held here, which a newer one, kept by then, would be told before, #40645 review)
        let mut late = std::mem::take(&mut self.late_notifications);
        let now = standings(&mut late, HeldEdit::standing);
        // Once calls for the observers here stay on their own, the older ones do too. The calls held
        // here are told as of when their queue began, so an older call put in with them was told after
        // a newer one that stayed out (#40645 review). Pinned by
        // `an_older_call_does_not_pass_a_newer_one_that_waits_on_its_own`.
        let mut next_to_ours = true;
        for (mut held, now) in late.into_iter().zip(now).rev() {
            let is_here = held.observers.ptr_eq(&here);
            match now {
                Standing::Refused => {}
                Standing::Open => {
                    let waits = HeldEdit::waits(&held.edits);
                    if is_here
                        && next_to_ours
                        && matches!(&ours, Some(ours) if HeldEdit::same(ours, &waits))
                    {
                        before.push(held.events);
                    } else {
                        next_to_ours &= !is_here;
                        held.edits = waits;
                        self.late_notifications.push(held);
                    }
                }
                // (told above, unless its observers are elsewhere or a panic unwinds)
                Standing::Kept => {
                    if !held.events.is_empty() && held.observers.strong_count() > 0 {
                        next_to_ours &= !is_here;
                        self.late_notifications.push(held);
                    }
                }
            }
        }
        // (as they were made; the oldest queue's own storage takes the others in)
        self.late_notifications.reverse();
        if let Some(mut all) = before.pop() {
            let newer = before.into_iter().rev().flatten();
            all.extend(newer.chain(self.pending_notifications.take().into_iter().flatten()));
            self.pending_notifications = Some(all);
        }
        // held calls keep a weak hold on their observers
        self.replaced_observers
            .retain(|by| Arc::weak_count(&by.tag) > 0);
    }

    /// Run an atomic edit with its usual identity domain, topology records and attributes.
    /// Publish its observer calls in order only after it commits. A refused or unwound
    /// edit discards its calls and returns the enclosing notification scope, if any.
    pub fn with_committed_notifications<T>(
        k: &mut Kernel,
        edit: impl FnOnce(&mut Kernel) -> Result<T>,
    ) -> Result<T> {
        Self::with_notifications_kept_if(k, edit, Result::is_ok)
    }

    /// Run a trial edit that its caller may still undo after it ran (a repair rolled back by
    /// its own snapshot when `keep` refuses its result, as an offset's seam mating, #34749
    /// review): its observer calls and metadata are published in order only when `keep`
    /// accepts the result, and dropped otherwise, the enclosing notification scope returned
    /// either way. An unwound edit discards them too.
    pub fn with_notifications_kept_if<T>(
        k: &mut Kernel,
        edit: impl FnOnce(&mut Kernel) -> T,
        keep: impl FnOnce(&T) -> bool,
    ) -> T {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        if k.context.user_notify_callback.is_none() && k.context.sys_notify_callback.is_none() {
            let checkpoint = k
                .context
                .metadata_relay
                .clone()
                .map(MetadataCheckpoint::new);
            let value = edit(k);
            if keep(&value) {
                if let Some(checkpoint) = checkpoint {
                    checkpoint.commit();
                }
            }
            return value;
        }
        let scope = k.context.open_candidate();
        let run = catch_unwind(AssertUnwindSafe(|| {
            let value = edit(k);
            let kept = keep(&value);
            (value, kept)
        }));
        match run {
            Ok((value, kept)) => {
                k.context.close_candidate(scope, kept);
                value
            }
            Err(panic) => {
                k.context.close_candidate(scope, false);
                resume_unwind(panic)
            }
        }
    }

    /// Takes the user and the system notify callbacks out with this context's identity
    /// domain, leaving no callbacks and a fresh domain, so that a caller can lend them to
    /// another context for a while ([`Context::restore_notify_lease`]; no upstream
    /// counterpart: a context reached through `GetContext` cannot be borrowed twice).
    /// The identities the callbacks see keep coming from their own domain.
    ///
    /// Until the lease is given back this context is a new identity domain, whose
    /// identities may coincide with the lent domain's: every caller store keyed by
    /// identities (notification records and attributes, a tracker, a callback's state)
    /// must be scoped to one domain. A lease that is never given back leaves the context
    /// a new domain for good.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, before anything moves, while a crate edit has lent this context's
    /// callbacks (`Context::lend_notify`): swapping the lent context's placeholder would
    /// let a nested edit through, notifying nobody.
    pub fn take_notify_lease(&mut self) -> Result<NotifyLease> {
        self.check_not_lent()?;
        self.settle_ended();
        Ok(self.take_lease())
    }

    /// Installs a lease's callbacks and identity domain, dropping this context's own
    /// callbacks and domain (returning a lease to the context it came from, or lending
    /// it to a stand-in); take them out first to keep them.
    ///
    /// Observer calls held back for an edit that still runs come back with the lease. Where that
    /// edit has ended since ([`Context::with_notifications_kept_if`] may answer with a lease),
    /// its calls are delivered if it and every edit around it were kept, dropped if one was
    /// refused, and held back while one still runs. How a later edit ends changes nothing for them.
    /// Calls held back here for this context's own callbacks are still told to those, and to no
    /// other, when their edit is kept: the lease's callbacks don't know the objects they name.
    ///
    /// An edit that began with no callback here holds nothing back, nor does an edit for a callback
    /// set in it while its lease is out: give a lease back before such an edit begins or after it ends.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, before anything moves, while a crate edit has lent this context's
    /// callbacks: the edit's own return of them would drop what this installs. (Callbacks
    /// set on a lent context with the `set_*` setters are dropped the same way when the
    /// edit gives the lent ones back.)
    pub fn restore_notify_lease(&mut self, lease: NotifyLease) -> Result<()> {
        self.check_not_lent()?;
        self.install_lease(lease);
        Ok(())
    }

    /// [`Context::take_notify_lease`] without the lent check: a crate lending helper
    /// taking its stand-in's callbacks back.
    ///
    /// A lease leaves the calls of observers replaced here behind, so whoever takes one while no panic
    /// unwinds settles the edits that are over first ([`Self::settle_ended`]): else the observers here
    /// were told those edits' calls with the lease, and a replaced one its own only after them (#35649
    /// review). Pinned by `calls_of_an_ended_edit_are_told_in_order_before_the_callbacks_leave`.
    pub(crate) fn take_lease(&mut self) -> NotifyLease {
        let here = Arc::downgrade(&self.identities.observers);
        let (late, others) = std::mem::take(&mut self.late_notifications)
            .into_iter()
            .partition(|held| held.observers.ptr_eq(&here));
        self.late_notifications = others;
        NotifyLease {
            user: self.user_notify_callback.take(),
            sys: self.sys_notify_callback.take(),
            pending: self.pending_notifications.take(),
            pending_edit: self.pending_edit.take(),
            late,
            replaced: Vec::new(),
            relay: self.metadata_relay.take(),
            identities: core::mem::replace(&mut self.identities, IdentityDomain::new()),
        }
    }

    /// [`Context::take_lease`] of a stand-in that ends: the calls still held in it for observers that
    /// were replaced there, and those observers, come along, as nobody could tell them later (#40645
    /// review). Pinned by `an_observer_replaced_in_a_stand_in_that_unwinds_is_told_its_calls`.
    fn take_everything(&mut self) -> NotifyLease {
        // (all of them at once, not first those of the observers here: the queues stay as they stand,
        // so the user's and the system's observer are told each event as they are where none was
        // replaced)
        let late = core::mem::take(&mut self.late_notifications);
        let mut lease = self.take_lease();
        lease.replaced = core::mem::take(&mut self.replaced_observers);
        lease.late = late;
        lease
    }

    /// [`Context::restore_notify_lease`] without the lent check: a crate lending helper
    /// installing a lease on its stand-in, or giving a lease back to the context that
    /// lent it (which ends the lend).
    pub fn install_lease(&mut self, lease: NotifyLease) {
        let replaced = ReplacedObservers {
            tag: core::mem::replace(&mut self.identities, lease.identities).observers,
            user: core::mem::replace(&mut self.user_notify_callback, lease.user),
            sys: core::mem::replace(&mut self.sys_notify_callback, lease.sys),
        };
        // the calls made here for the observers before wait for what they waited for, and not for the
        // edit the lease comes from; what is made from now on waits for that one and for the edit that
        // runs in this context itself (#40645 review), not for one that a lease before brought here:
        // its refusal undoes nothing of the new observers' (#39522 review). Pinned by
        // `a_second_lease_does_not_wait_for_the_trial_of_the_first`.
        self.put_aside(Arc::downgrade(&replaced.tag));
        let mut waits: HeldEdits = self.candidate.iter().cloned().collect();
        if replaced.user.is_some() || replaced.sys.is_some() {
            self.replaced_observers.push(replaced);
        }
        self.metadata_relay = lease.relay;
        self.replaced_observers.extend(lease.replaced);
        self.late_notifications.extend(lease.late);
        if let Some(WaitsFor { edits, since }) = lease.pending_edit {
            // (where a stand-in gives them back after its own trial was refused, the edit they left
            // still runs, and is one of these: #39522 review)
            waits.extend(edits.iter().cloned());
            self.late_notifications.push(HeldCalls {
                edits,
                since,
                observers: Arc::downgrade(&self.identities.observers),
                events: lease.pending.unwrap_or_default(),
                told: [0; 2],
            });
        }
        self.hold_for(HeldEdit::running(&waits));
        self.settle_late();
    }

    /// Lends the callbacks and the identity domain for a crate edit, as
    /// [`Context::take_notify_lease`], and marks this context as lent until
    /// [`Context::install_lease`] gives them back.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when they are already lent (a nested edit), before anything
    /// moves.
    pub fn lend_notify(&mut self) -> Result<NotifyLease> {
        self.check_not_lent()?;
        self.settle_ended();
        let lease = self.take_lease();
        self.identities.lent = true;
        Ok(lease)
    }

    /// Whether a crate edit has lent this context's callbacks ([`Context::lend_notify`]):
    /// a nested edit through it is refused.
    pub(crate) const fn notify_lent(&self) -> bool {
        self.identities.lent
    }

    /// `InvalidInput` when a crate edit has lent this context's callbacks
    /// ([`Context::lend_notify`]).
    pub(crate) const fn check_not_lent(&self) -> Result<()> {
        if self.notify_lent() {
            Err(NOTIFY_LENT)
        } else {
            Ok(())
        }
    }

    /// The context's model size estimate, or the system one when it is
    /// [`tol::USE_DEFAULT`] (`GetThisModelSizeEstimate`).
    #[must_use]
    pub fn this_model_size_estimate(&self, k: &Kernel) -> f64 {
        if self.model_size_estimate == tol::USE_DEFAULT {
            tol::model_size_estimate(k)
        } else {
            self.model_size_estimate
        }
    }

    /// Stores a model size estimate and the zone tolerance it implies
    /// ([`tol::size_estimate_to_zone_tol_3d`]); returns that zone tolerance
    /// (`SetThisModelSizeEstimate`).
    pub fn set_this_model_size_estimate(&mut self, model_size_estimate: f64) -> f64 {
        self.model_size_estimate = model_size_estimate;
        self.zone_tol_3d = tol::size_estimate_to_zone_tol_3d(self.model_size_estimate);
        self.zone_tol_3d
    }

    /// Stores the large/small size ratio (`SetThisLargeSmallSizeRatio`).
    pub fn set_this_large_small_size_ratio(&mut self, large_small_size_ratio: f64) {
        self.large_small_size_ratio = large_small_size_ratio;
    }

    /// The stored model size estimate, possibly [`tol::USE_DEFAULT`]
    /// (`m_dThisModelSizeEstimate`).
    #[must_use]
    pub const fn stored_model_size_estimate(&self) -> f64 {
        self.model_size_estimate
    }

    /// The stored large/small size ratio, possibly [`tol::USE_DEFAULT`]
    /// (`m_dThisLargeSmallSizeRatio`).
    #[must_use]
    pub const fn stored_large_small_size_ratio(&self) -> f64 {
        self.large_small_size_ratio
    }

    /// The context's zone tolerance (`m_sThisZoneTol3d`).
    #[must_use]
    pub const fn this_zone_tol_3d(&self) -> f64 {
        self.zone_tol_3d
    }

    /// The current value of a mark (`GetCurrentMark`): an object is marked when its
    /// mark equals this. [`MarkType::NoMark`] gives one more than the largest mark, so
    /// nothing is marked; [`MarkType::AllMarks`] gives the IO mark.
    #[must_use]
    pub fn current_mark(&self, mark_type: MarkType) -> u64 {
        match mark_type {
            MarkType::NoMark => {
                let [m1, m2, m3, mio, massert] = self
                    .current_marks
                    .each_ref()
                    .map(|m| m.load(Ordering::Relaxed));
                1 + max5(m1, m2, m3, mio, massert)
            }
            _ => self
                .current_marks
                .get(mark_type.slot().unwrap_or(MARK_IO))
                .map_or(0, |m| m.load(Ordering::Relaxed)),
        }
    }

    /// Advances a mark by two and returns the new value (`SmContext::NewMark`; the
    /// lock check is a debug-only assertion upstream). [`MarkType::NoMark`] changes
    /// nothing and returns [`Context::current_mark`] of it.
    fn new_mark(&self, mark_type: MarkType) -> u64 {
        if mark_type == MarkType::NoMark {
            return self.current_mark(MarkType::NoMark);
        }
        self.current_marks
            .get(mark_type.slot().unwrap_or(MARK_IO))
            .map_or(0, |m| m.fetch_add(2, Ordering::Relaxed).wrapping_add(2))
    }

    /// Whether a mark is locked (`IsMarkLocked`); never for [`MarkType::NoMark`] or
    /// [`MarkType::AllMarks`].
    #[must_use]
    pub fn is_mark_locked(&self, mark_type: MarkType) -> bool {
        mark_type
            .slot()
            .and_then(|s| self.mark_locks.get(s))
            .is_some_and(|l| l.load(Ordering::Relaxed))
    }

    /// Sets a mark's lock flag (no-op for marks without a slot).
    fn set_lock(&self, mark_type: MarkType, locked: bool) {
        if let Some(l) = mark_type.slot().and_then(|s| self.mark_locks.get(s)) {
            l.store(locked, Ordering::Relaxed);
        }
    }

    /// `SmNewMarkAndLock(const SmContext*, mask)` for a holder of the context that
    /// cannot change it otherwise (upstream's `const` queries): picks the first
    /// unlocked mark allowed by `mask` as [`MarkLock::new`] does, advances and locks
    /// it until the returned guard is dropped (`~SmNewMarkAndLock`).
    #[must_use]
    pub fn claim_mark(&self, mask: i32) -> SharedMarkLock<'_> {
        let mark_type = unlocked_mark(self, mask);
        self.new_mark(mark_type);
        self.set_lock(mark_type, true);
        SharedMarkLock {
            context: self,
            mark_type,
        }
    }
}

/// A mark claimed through a shared context ([`Context::claim_mark`]); dropping it
/// unlocks the mark if it is still locked (`~SmNewMarkAndLock`).
#[derive(Debug)]
pub struct SharedMarkLock<'a> {
    context: &'a Context,
    mark_type: MarkType,
}

impl SharedMarkLock<'_> {
    /// The claimed mark (`GetMarkType`).
    #[must_use]
    pub const fn mark_type(&self) -> MarkType {
        self.mark_type
    }
}

impl Drop for SharedMarkLock<'_> {
    fn drop(&mut self) {
        if self.context.is_mark_locked(self.mark_type) {
            self.context.set_lock(self.mark_type, false);
        }
    }
}

/// `smos_5Max` = `smos_Max(smos_3Max(a, b, c), smos_Max(d, e))`.
fn max5(a: u64, b: u64, c: u64, d: u64, e: u64) -> u64 {
    a.max(b).max(c).max(d.max(e))
}

/// `SmNewMarkAndLock::LockMark`.
fn lock_mark(ctx: &mut Context, mark_type: MarkType) {
    ctx.set_lock(mark_type, true);
}

/// `SmNewMarkAndLock::UnlockMark`.
fn unlock_mark(ctx: &mut Context, mark_type: MarkType) {
    ctx.set_lock(mark_type, false);
}

/// The first unlocked mark selected by `mask` in the order mark, mark2, mark3, IO,
/// assert; if all are locked, the mask itself when it names a single mark, else the IO
/// mark (`SmNewMarkAndLock::GetUnlockedMark`).
fn unlocked_mark(ctx: &Context, mask: i32) -> MarkType {
    const ORDER: [MarkType; 5] = [
        MarkType::Mark,
        MarkType::Mark2,
        MarkType::Mark3,
        MarkType::MarkIo,
        MarkType::MarkAssert,
    ];
    if let Some(m) = ORDER
        .iter()
        .find(|m| (mask & m.code()) != 0 && !ctx.is_mark_locked(**m))
    {
        return *m;
    }
    ORDER
        .iter()
        .find(|m| mask == m.code())
        .copied()
        .unwrap_or(MarkType::MarkIo)
}

/// `InvalidInput` for a context index outside the caller's slice.
fn index_error(operation: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation,
        reason: "context index out of range",
    }
}

/// The context at `index` in `contexts`.
fn ctx_at<'a>(
    contexts: &'a mut [Context],
    index: usize,
    operation: &'static str,
) -> Result<&'a mut Context> {
    contexts
        .get_mut(index)
        .ok_or_else(|| index_error(operation))
}

/// Fails when a bound context index is outside `contexts`.
fn check_index(contexts: &[Context], index: usize, operation: &'static str) -> Result<()> {
    if index < contexts.len() {
        Ok(())
    } else {
        Err(index_error(operation))
    }
}

/// A claimed traversal mark (`SmNewMarkAndLock`): advances an unlocked mark of one or
/// two contexts and locks it until [`MarkLock::release`].
///
/// Contexts are given as indices into a caller-owned `&mut [Context]` (see the module
/// deviations); pass the same slice to every method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkLock {
    context1: Option<usize>,
    context2: Option<usize>,
    mark_type1: MarkType,
    mark_type2: MarkType,
}

impl Default for MarkLock {
    fn default() -> Self {
        Self::unbound()
    }
}

impl MarkLock {
    /// A lock bound to no context (`SmNewMarkAndLock()`).
    #[must_use]
    pub const fn unbound() -> Self {
        Self {
            context1: None,
            context2: None,
            mark_type1: MarkType::NoMark,
            mark_type2: MarkType::NoMark,
        }
    }

    /// Picks the first unlocked mark of `contexts[ctx]` allowed by `mask` (usually
    /// [`ALL_MARKS`]), advances and locks it (`SmNewMarkAndLock(const SmContext*,
    /// SmBitArray)`).
    pub fn new(contexts: &mut [Context], ctx: usize, mask: i32) -> Result<Self> {
        const OP: &str = "geom::context::MarkLock::new";
        let c = ctx_at(contexts, ctx, OP)?;
        let mark_type1 = unlocked_mark(c, mask);
        c.new_mark(mark_type1);
        lock_mark(c, mark_type1);
        Ok(Self {
            context1: Some(ctx),
            context2: None,
            mark_type1,
            mark_type2: MarkType::NoMark,
        })
    }

    /// Claims a mark in each of two contexts, e.g. the two operands of a Boolean
    /// (`SmNewMarkAndLock(SmContext*, SmContext*)`).
    ///
    /// When `ctx1 == ctx2` both marks are `mark_type1`, advanced once in `contexts[ctx1]`.
    /// Otherwise `mark_type2` is picked from `contexts[ctx2]` and advanced and locked
    /// there, so each context is advanced once on its own claimed mark and
    /// [`MarkLock::release`] leaves no stray lock (`WR-1`).
    pub fn new_pair(contexts: &mut [Context], ctx1: usize, ctx2: usize) -> Result<Self> {
        const OP: &str = "geom::context::MarkLock::new_pair";
        check_index(contexts, ctx2, OP)?;
        let c1 = ctx_at(contexts, ctx1, OP)?;
        let mark_type1 = unlocked_mark(c1, ALL_MARKS);
        c1.new_mark(mark_type1);
        lock_mark(c1, mark_type1);
        let mark_type2 = if ctx1 == ctx2 {
            mark_type1
        } else {
            let c2 = ctx_at(contexts, ctx2, OP)?;
            let m2 = unlocked_mark(c2, ALL_MARKS);
            c2.new_mark(m2);
            lock_mark(c2, m2);
            m2
        };
        Ok(Self {
            context1: Some(ctx1),
            context2: Some(ctx2),
            mark_type1,
            mark_type2,
        })
    }

    /// Unlocks the claimed marks that are still locked and unbinds the lock
    /// (`~SmNewMarkAndLock`).
    pub fn release(&mut self, contexts: &mut [Context]) -> Result<()> {
        const OP: &str = "geom::context::MarkLock::release";
        if let Some(i) = self.context1 {
            let c = ctx_at(contexts, i, OP)?;
            if c.is_mark_locked(self.mark_type1) {
                unlock_mark(c, self.mark_type1);
            }
        }
        if let Some(i) = self.context2 {
            let c = ctx_at(contexts, i, OP)?;
            if c.is_mark_locked(self.mark_type2) {
                unlock_mark(c, self.mark_type2);
            }
        }
        *self = Self::unbound();
        Ok(())
    }

    /// The (first) claimed mark (`GetMarkType`).
    #[must_use]
    pub const fn mark_type(&self) -> MarkType {
        self.mark_type1
    }

    /// The mark claimed in the first context (`GetMarkType1`).
    #[must_use]
    pub const fn mark_type1(&self) -> MarkType {
        self.mark_type1
    }

    /// The mark claimed in the second context (`GetMarkType2`).
    #[must_use]
    pub const fn mark_type2(&self) -> MarkType {
        self.mark_type2
    }

    /// Index of the (first) bound context (`GetContext`).
    #[must_use]
    pub const fn context(&self) -> Option<usize> {
        self.context1
    }

    /// Index of the second bound context, if any (`GetContext2`).
    #[must_use]
    pub const fn context2(&self) -> Option<usize> {
        self.context2
    }

    /// Advances the claimed mark(s) while keeping them locked, invalidating every
    /// mark set so far (`SmNewMarkAndLock::NewMark`).
    pub fn new_mark(&self, contexts: &mut [Context]) -> Result<()> {
        const OP: &str = "geom::context::MarkLock::new_mark";
        let i1 = self.context1.ok_or(SolidError::InvalidInput {
            operation: OP,
            reason: "no context bound",
        })?;
        ctx_at(contexts, i1, OP)?.new_mark(self.mark_type1);
        if let Some(i2) = self.context2 {
            if i1 != i2 {
                ctx_at(contexts, i2, OP)?.new_mark(self.mark_type2);
            }
        }
        Ok(())
    }

    /// Rebinds the first context: unlocks the old first mark, then claims and locks
    /// (without advancing) the first unlocked mark of `contexts[ctx]` allowed by
    /// `mask`; returns it (`SmNewMarkAndLock::SetContext(SmContext*, SmMarkType)`).
    /// The second context binding is kept.
    pub fn set_context(
        &mut self,
        contexts: &mut [Context],
        ctx: usize,
        mask: i32,
    ) -> Result<MarkType> {
        const OP: &str = "geom::context::MarkLock::set_context";
        check_index(contexts, ctx, OP)?;
        if let Some(i) = self.context1 {
            if self.mark_type1 != MarkType::NoMark {
                unlock_mark(ctx_at(contexts, i, OP)?, self.mark_type1);
            }
        }
        self.context1 = Some(ctx);
        let c = ctx_at(contexts, ctx, OP)?;
        self.mark_type1 = unlocked_mark(c, mask);
        lock_mark(c, self.mark_type1);
        Ok(self.mark_type1)
    }

    /// Rebinds both contexts: unlocks the old marks, then claims and locks (without
    /// advancing) the first unlocked mark of each new context; returns the first
    /// (`SmNewMarkAndLock::SetContext(SmContext*, SmContext*)`).
    pub fn set_context_pair(
        &mut self,
        contexts: &mut [Context],
        ctx1: usize,
        ctx2: usize,
    ) -> Result<MarkType> {
        const OP: &str = "geom::context::MarkLock::set_context_pair";
        check_index(contexts, ctx1, OP)?;
        check_index(contexts, ctx2, OP)?;
        if let Some(i) = self.context1 {
            if self.mark_type1 != MarkType::NoMark {
                unlock_mark(ctx_at(contexts, i, OP)?, self.mark_type1);
            }
        }
        if let Some(i2) = self.context2 {
            if self.context1 != Some(i2) && self.mark_type2 != MarkType::NoMark {
                unlock_mark(ctx_at(contexts, i2, OP)?, self.mark_type2);
            }
        }
        self.context1 = Some(ctx1);
        self.context2 = Some(ctx2);
        let c1 = ctx_at(contexts, ctx1, OP)?;
        self.mark_type1 = unlocked_mark(c1, ALL_MARKS);
        lock_mark(c1, self.mark_type1);
        if ctx1 == ctx2 {
            self.mark_type2 = self.mark_type1;
        } else {
            let c2 = ctx_at(contexts, ctx2, OP)?;
            self.mark_type2 = unlocked_mark(c2, ALL_MARKS);
            lock_mark(c2, self.mark_type2);
        }
        Ok(self.mark_type1)
    }
}

/// Runs `f` with a mark of the kernel's context claimed and locked, then releases it:
/// the scoped `{ SmNewMarkAndLock sMarkLock(pContext, mask); ... }` idiom.
pub fn with_mark_lock<R>(
    k: &mut Kernel,
    mask: i32,
    f: impl FnOnce(&mut Kernel, MarkType) -> R,
) -> Result<R> {
    let mut lock = MarkLock::new(std::slice::from_mut(&mut k.context), 0, mask)?;
    let r = f(k, lock.mark_type());
    lock.release(std::slice::from_mut(&mut k.context))?;
    Ok(r)
}

/// How mass-property computations treat faces, edges and vertices
/// (`SmMassPropertyBehavior`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassPropertyBehavior {
    /// Density of the material (`m_dDensity`, default 1).
    pub density: f64,
    /// Thickness given to faces (`m_dFaceThickness`, default 0).
    pub face_thickness: f64,
    /// Radius of the tube swept around edges (`m_dEdgeCrossSectionRadius`, default 0).
    pub edge_cross_section_radius: f64,
    /// Radius of the sphere around vertices (`m_dVertexSphereRadius`, default 0).
    pub vertex_sphere_radius: f64,
    /// Face area mode (`m_lFaceAreaBehavior`): 0 solid/void faces only, 1 every face
    /// once, 2 every face twice.
    pub face_area_behavior: u64,
    /// Face volume mode (`m_lFaceVolumeBehavior`): 0 region volumes, 1 thin shells.
    pub face_volume_behavior: u64,
}

impl Default for MassPropertyBehavior {
    fn default() -> Self {
        Self::new(1.0, 0.0, 0.0, 0.0, 0, 0)
    }
}

impl MassPropertyBehavior {
    /// Builds the options (`SmMassPropertyBehavior::SmMassPropertyBehavior`).
    #[must_use]
    pub const fn new(
        density: f64,
        face_thickness: f64,
        edge_cross_section_radius: f64,
        vertex_sphere_radius: f64,
        face_area_behavior: u64,
        face_volume_behavior: u64,
    ) -> Self {
        Self {
            density,
            face_thickness,
            edge_cross_section_radius,
            vertex_sphere_radius,
            face_area_behavior,
            face_volume_behavior,
        }
    }
}

/// Creates the default context in `slot` unless one exists (`SmApiCreateContext`).
pub fn create_context(slot: &mut Option<Context>) {
    if slot.is_none() {
        *slot = Some(Context::default());
    }
}

/// The context in `slot`, created with defaults first if empty
/// (`SmApiGetOrCreateContext`).
pub fn get_or_create_context(slot: &mut Option<Context>) -> &mut Context {
    slot.get_or_insert_with(Context::default)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_shared_context_claims_and_unlocks_a_mark() {
        let mut k = Kernel::default();
        let before = k.context.current_mark(MarkType::Mark2);
        let m = with_mark_lock(&mut k, ALL_MARKS, |k, outer| {
            assert_eq!(outer, MarkType::Mark);
            let lock = k.context.claim_mark(ALL_MARKS);
            // the first mark is locked by the enclosing lock: the second is claimed
            assert_eq!(lock.mark_type(), MarkType::Mark2);
            assert!(k.context.is_mark_locked(MarkType::Mark2));
            lock.mark_type()
        })
        .unwrap();
        assert_eq!(m, MarkType::Mark2);
        assert!(!k.context.is_mark_locked(MarkType::Mark2));
        assert_eq!(k.context.current_mark(MarkType::Mark2), before + 2);
    }

    use super::*;

    const ALL: [MarkType; 7] = [
        MarkType::NoMark,
        MarkType::Mark,
        MarkType::Mark2,
        MarkType::Mark3,
        MarkType::MarkIo,
        MarkType::MarkAssert,
        MarkType::AllMarks,
    ];

    #[test]
    fn mark_type_codes_round_trip() {
        for m in ALL {
            assert_eq!(MarkType::from_code(m.code()), Some(m));
        }
        assert_eq!(MarkType::from_code(3), None);
    }

    #[test]
    fn new_context_defaults() {
        let k = Kernel::default();
        let c = Context::default();
        for m in ALL {
            assert!(!c.is_mark_locked(m));
        }
        assert_eq!(c.current_mark(MarkType::Mark), 1);
        assert_eq!(c.current_mark(MarkType::NoMark), 2);
        assert_eq!(c.current_mark(MarkType::AllMarks), 1);
        assert!(!c.doing_boolean());
        assert_eq!(c.this_zone_tol_3d(), 1.0e-5);
        assert_eq!(c.this_model_size_estimate(&k), 50.0);
        assert!(c.user_notify_callback().is_none());
        assert!(c.sys_notify_callback().is_none());
    }

    #[test]
    fn model_size_sets_zone_tol() {
        let k = Kernel::default();
        let mut c = Context::new(1000.0, tol::USE_DEFAULT);
        assert_eq!(c.this_zone_tol_3d(), 1.0e-4);
        assert_eq!(c.this_model_size_estimate(&k), 1000.0);
        assert_eq!(c.set_this_model_size_estimate(0.01), 1.0e-6);
        assert_eq!(c.set_this_model_size_estimate(tol::USE_DEFAULT), 1.0e-5);
        assert_eq!(c.this_model_size_estimate(&k), 50.0);
        c.set_this_large_small_size_ratio(10.0);
        *c.doing_boolean_mut() = true;
        assert!(c.doing_boolean());
    }

    #[test]
    fn single_lock_cycle() {
        let mut cs = [Context::default()];
        let mut a = MarkLock::new(&mut cs, 0, ALL_MARKS).unwrap();
        assert_eq!(a.mark_type(), MarkType::Mark);
        assert_eq!(cs[0].current_mark(MarkType::Mark), 3);
        assert!(cs[0].is_mark_locked(MarkType::Mark));
        let mut b = MarkLock::new(&mut cs, 0, ALL_MARKS).unwrap();
        assert_eq!(b.mark_type(), MarkType::Mark2);
        b.new_mark(&mut cs).unwrap();
        assert_eq!(cs[0].current_mark(MarkType::Mark2), 5);
        b.release(&mut cs).unwrap();
        a.release(&mut cs).unwrap();
        assert!(!cs[0].is_mark_locked(MarkType::Mark));
        assert!(!cs[0].is_mark_locked(MarkType::Mark2));
        assert_eq!(cs[0].current_mark(MarkType::NoMark), 6);
        assert!(MarkLock::unbound().new_mark(&mut cs).is_err());
    }

    #[test]
    fn exhausted_marks_fall_back() {
        let mut cs = [Context::default()];
        let locks: Vec<MarkLock> = (0..5)
            .map(|_| MarkLock::new(&mut cs, 0, ALL_MARKS).unwrap())
            .collect();
        assert_eq!(locks[4].mark_type(), MarkType::MarkAssert);
        let x = MarkLock::new(&mut cs, 0, ALL_MARKS).unwrap();
        assert_eq!(x.mark_type(), MarkType::MarkIo);
        let y = MarkLock::new(&mut cs, 0, MarkType::Mark3.code()).unwrap();
        assert_eq!(y.mark_type(), MarkType::Mark3);
    }

    #[test]
    fn pair_lock_claims_each_context_once() {
        let mut cs = [Context::default(), Context::default()];
        let _first = MarkLock::new(&mut cs, 1, ALL_MARKS).unwrap();
        let mut p = MarkLock::new_pair(&mut cs, 0, 1).unwrap();
        assert_eq!(p.mark_type1(), MarkType::Mark);
        assert_eq!(p.mark_type2(), MarkType::Mark2);
        // each context advanced once and locked on its own mark (WR-1)
        assert_eq!(cs[0].current_mark(MarkType::Mark), 3);
        assert_eq!(cs[1].current_mark(MarkType::Mark2), 3);
        assert!(cs[1].is_mark_locked(MarkType::Mark));
        assert!(cs[1].is_mark_locked(MarkType::Mark2));
        p.release(&mut cs).unwrap();
        assert!(!cs[0].is_mark_locked(MarkType::Mark));
        assert!(!cs[1].is_mark_locked(MarkType::Mark2));
        assert!(cs[1].is_mark_locked(MarkType::Mark));
        let same = MarkLock::new_pair(&mut cs, 0, 0).unwrap();
        assert_eq!(same.mark_type2(), same.mark_type1());
        assert!(MarkLock::new_pair(&mut cs, 0, 2).is_err());
    }

    #[test]
    fn set_context_rebinds() {
        let mut cs = [Context::default(), Context::default()];
        let mut l = MarkLock::unbound();
        assert_eq!(
            l.set_context(&mut cs, 1, ALL_MARKS).unwrap(),
            MarkType::Mark
        );
        assert_eq!(cs[1].current_mark(MarkType::Mark), 1);
        assert_eq!(l.set_context_pair(&mut cs, 0, 1).unwrap(), MarkType::Mark);
        assert!(cs[0].is_mark_locked(MarkType::Mark));
        assert!(cs[1].is_mark_locked(MarkType::Mark));
        l.release(&mut cs).unwrap();
        assert!(!cs[0].is_mark_locked(MarkType::Mark));
        assert!(!cs[1].is_mark_locked(MarkType::Mark));
    }

    #[test]
    fn scoped_kernel_lock() {
        let mut k = Kernel::default();
        let m = with_mark_lock(&mut k, ALL_MARKS, |k, m| {
            assert!(k.context.is_mark_locked(m));
            m
        })
        .unwrap();
        assert_eq!(m, MarkType::Mark);
        assert!(!k.context.is_mark_locked(m));
    }

    #[test]
    fn api_context_slot() {
        let mut slot = None;
        create_context(&mut slot);
        get_or_create_context(&mut slot).set_doing_boolean(true);
        create_context(&mut slot);
        assert!(get_or_create_context(&mut slot).doing_boolean());
        let mp = MassPropertyBehavior::default();
        assert_eq!(mp.density, 1.0);
        assert_eq!(mp.face_area_behavior, 0);
    }

    #[test]
    fn wr1_two_contexts_each_advance_and_lock_their_own_mark() {
        // Case A: context 0 already holds `Mark`, so context 0 picks `Mark2` while
        // context 1 picks `Mark`. Pinned v1.0.1 advanced context 0's `Mark2` twice,
        // left context 1's `Mark` unadvanced and unlocked, and locked context 1's
        // `Mark2`, which `release` then left locked.
        {
            let mut cs = [Context::default(), Context::default()];
            let mut outer0 = MarkLock::new(&mut cs, 0, ALL_MARKS).unwrap();
            let mut pair = MarkLock::new_pair(&mut cs, 0, 1).unwrap();
            assert_eq!(pair.mark_type1(), MarkType::Mark2);
            assert_eq!(pair.mark_type2(), MarkType::Mark);
            // Each context is advanced once on its own claimed mark and locks
            // `(ctx2, mark_type2)`.
            assert_eq!(cs[0].current_mark(MarkType::Mark2), 3);
            assert!(cs[0].is_mark_locked(MarkType::Mark2));
            assert_eq!(cs[1].current_mark(MarkType::Mark), 3);
            assert!(cs[1].is_mark_locked(MarkType::Mark));
            assert_eq!(cs[1].current_mark(MarkType::Mark2), 1);
            assert!(!cs[1].is_mark_locked(MarkType::Mark2));
            pair.new_mark(&mut cs).unwrap();
            assert_eq!(cs[0].current_mark(MarkType::Mark2), 5);
            assert_eq!(cs[1].current_mark(MarkType::Mark), 5);
            pair.release(&mut cs).unwrap();
            outer0.release(&mut cs).unwrap();
            for m in ALL {
                assert!(!cs[0].is_mark_locked(m));
                assert!(!cs[1].is_mark_locked(m));
            }
        }

        // Case B (vice versa): context 1 already holds `Mark`, so context 0 picks `Mark`
        // while context 1 picks `Mark2`. Pinned v1.0.1 left `(1, Mark2)` unlocked, so a
        // nested claim on context 1 collided with `pair.mark_type2()`.
        {
            let mut cs = [Context::default(), Context::default()];
            let mut outer1 = MarkLock::new(&mut cs, 1, ALL_MARKS).unwrap();
            let mut pair = MarkLock::new_pair(&mut cs, 0, 1).unwrap();
            assert_eq!(pair.mark_type1(), MarkType::Mark);
            assert_eq!(pair.mark_type2(), MarkType::Mark2);
            assert_eq!(cs[0].current_mark(MarkType::Mark), 3);
            assert_eq!(cs[1].current_mark(MarkType::Mark2), 3);
            assert!(cs[0].is_mark_locked(MarkType::Mark));
            assert!(cs[1].is_mark_locked(MarkType::Mark));
            assert!(cs[1].is_mark_locked(MarkType::Mark2));
            let mut nested = MarkLock::new(&mut cs, 1, ALL_MARKS).unwrap();
            assert_eq!(nested.mark_type(), MarkType::Mark3);
            nested.release(&mut cs).unwrap();
            pair.release(&mut cs).unwrap();
            assert!(!cs[0].is_mark_locked(MarkType::Mark));
            assert!(!cs[1].is_mark_locked(MarkType::Mark2));
            assert!(cs[1].is_mark_locked(MarkType::Mark));
            outer1.release(&mut cs).unwrap();
            for m in ALL {
                assert!(!cs[0].is_mark_locked(m));
                assert!(!cs[1].is_mark_locked(m));
            }
        }
    }

    #[test]
    fn wr1_same_context_and_out_of_bounds() {
        {
            let mut cs = [Context::default(), Context::default()];
            let mut held = MarkLock::new(&mut cs, 1, ALL_MARKS).unwrap();
            assert_eq!(held.mark_type(), MarkType::Mark);

            let mut same0 = MarkLock::new_pair(&mut cs, 0, 0).unwrap();
            assert_eq!(same0.mark_type1(), MarkType::Mark);
            assert_eq!(same0.mark_type2(), MarkType::Mark);
            assert_eq!(same0.context(), Some(0));
            assert_eq!(same0.context2(), Some(0));
            assert_eq!(cs[0].current_mark(MarkType::Mark), 3);
            assert!(cs[0].is_mark_locked(MarkType::Mark));
            same0.release(&mut cs).unwrap();
            assert!(!cs[0].is_mark_locked(MarkType::Mark));

            let mut same1 = MarkLock::new_pair(&mut cs, 1, 1).unwrap();
            assert_eq!(same1.mark_type1(), MarkType::Mark2);
            assert_eq!(same1.mark_type2(), MarkType::Mark2);
            assert_eq!(cs[1].current_mark(MarkType::Mark2), 3);
            assert!(cs[1].is_mark_locked(MarkType::Mark2));
            same1.release(&mut cs).unwrap();
            held.release(&mut cs).unwrap();
            for m in ALL {
                assert!(!cs[0].is_mark_locked(m));
                assert!(!cs[1].is_mark_locked(m));
            }

            // Out-of-bounds indices fail without mutating any context.
            let mut fresh = [Context::default(), Context::default()];
            for (c1, c2) in [(0, 2), (2, 0), (2, 2)] {
                assert!(matches!(
                    MarkLock::new_pair(&mut fresh, c1, c2),
                    Err(SolidError::InvalidInput {
                        operation: "geom::context::MarkLock::new_pair",
                        ..
                    })
                ));
                for c in &fresh {
                    assert_eq!(c.current_mark(MarkType::Mark), 1);
                    for m in ALL {
                        assert!(!c.is_mark_locked(m));
                    }
                }
            }
            let mut empty: [Context; 0] = [];
            assert!(MarkLock::new_pair(&mut empty, 0, 0).is_err());
        }
    }
    #[test]
    fn old_observers_keep_generic_notifications_without_boundary_event_storage() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        #[derive(Debug)]
        struct OldObserver(Arc<AtomicUsize>);
        impl NotifyCallback for OldObserver {
            fn execute(
                &mut self,
                _operation: object::NotifyOperation,
                _caller: object::ObjectRef,
                _first: Option<object::ObjectRef>,
                _second: Option<object::ObjectRef>,
                _third: Option<object::ObjectRef>,
            ) -> Result<()> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut context = Context::default();
        context.set_user_notify_callback(Some(Box::new(OldObserver(calls.clone()))));
        context.pending_notifications = Some(Vec::new());
        let source = object::ObjectRef {
            type_code: crate::topology::edge::TYPE,
            key: ObjectKey(101),
        };
        let target = object::ObjectRef {
            key: ObjectKey(102),
            ..source
        };
        object::report_boundary_edit(
            Some(&mut context),
            object::BoundaryEdit::Copied { source, target },
        );
        assert!(
            context.pending_notifications.as_ref().unwrap().is_empty(),
            "default observers opt out before the optional boxed event can be queued"
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        context.notify_observers(CallbackEvent::Notify(
            object::NotifyOperation::Copy,
            source,
            [Some(target), None, None],
        ));
        let pending = context.pending_notifications.take().unwrap();
        assert_eq!(
            pending.len(),
            1,
            "the old generic notification is retained unchanged"
        );
        for event in pending {
            event.send(context.user_notify_callback_mut().unwrap(), 0);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn producer_event_storage_fits_the_canonical_architecture_independent_charge() {
        let payload = size_of::<object::BoundaryEdit>();
        let queued = size_of::<CallbackEvent>();
        assert!(payload + queued + 8 <= object::BOUNDARY_EVENT_WORK);
        assert_eq!(object::BOUNDARY_EVENT_WORK, 24 * 8);
    }
    #[test]
    fn optional_proof_work_clones_spend_one_operation_allowance() {
        let work = ProofWork::new(80);
        let second_direction = work.clone();
        assert!(work.charge(Some(8)));
        assert!(second_direction.charge(Some(8)));
        assert!(!work.charge(Some(1)));
        assert!(second_direction.is_disabled());
        assert!(!second_direction.charge(Some(0)));
    }

    #[test]
    fn optional_proof_work_overflow_cannot_reset_or_rebind_its_owner() {
        let work = ProofWork::new(2_000_000);
        let same_round = work.clone();
        let other_operation = ProofWork::new(2_000_000);
        assert!(work.same_operation(&same_round));
        assert!(!work.same_operation(&other_operation));
        assert!(!work.charge(None));
        assert!(!same_round.charge(Some(1)));
        assert!(other_operation.charge(Some(1)));
        assert!(matches!(
            work.stopped("optional proof"),
            SolidError::OutOfFuel { .. }
        ));
    }

    #[derive(Debug)]
    struct RelayLog(Arc<Mutex<Vec<ObjectKey>>>);

    impl NotifyCallback for RelayLog {
        fn execute(
            &mut self,
            _operation: object::NotifyOperation,
            caller: object::ObjectRef,
            _first: Option<object::ObjectRef>,
            _second: Option<object::ObjectRef>,
            _third: Option<object::ObjectRef>,
        ) -> Result<()> {
            self.0.lock().unwrap().push(caller.key);
            Ok(())
        }

        fn boundary_edit(&mut self, _event: object::BoundaryEdit) {
            self.0.lock().unwrap().push(ObjectKey(u64::MAX));
        }
    }

    fn relay_event(context: &mut Context, key: u64) {
        context.notify_observers(CallbackEvent::Notify(
            object::NotifyOperation::PreEdit,
            object::ObjectRef {
                type_code: crate::topology::edge::TYPE,
                key: ObjectKey(key),
            },
            [None; 3],
        ));
    }

    fn relay_destination(work: &ProofWork, log: &Arc<Mutex<Vec<ObjectKey>>>) -> Context {
        let mut context = Context::default();
        context.set_proof_work(Some(work.clone()));
        context.set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
        context
    }

    #[test]
    fn metadata_relay_records_nested_commit_emissions_once_with_or_without_callbacks() {
        for old_callback in [false, true] {
            let mut k = Kernel::default();
            let old = Arc::new(Mutex::new(Vec::new()));
            if old_callback {
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
            }
            let callback = k
                .context
                .user_notify_callback()
                .map(|c| std::ptr::from_ref(c).cast::<()>());
            let work = ProofWork::new(32_000);
            let relay = MetadataRelay::new(work.clone()).unwrap();
            Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
                Context::with_committed_notifications(k, |k| {
                    relay_event(&mut k.context, 1);
                    Context::with_committed_notifications(k, |k| {
                        relay_event(&mut k.context, 2);
                        Ok(())
                    })?;
                    relay_event(&mut k.context, 3);
                    Ok(())
                })
            })
            .unwrap();
            assert_eq!(
                callback,
                k.context
                    .user_notify_callback()
                    .map(|c| std::ptr::from_ref(c).cast::<()>())
            );
            assert!(k.context.metadata_relay.is_none());
            let expected = vec![ObjectKey(1), ObjectKey(2), ObjectKey(3)];
            assert_eq!(
                *old.lock().unwrap(),
                if old_callback {
                    expected.clone()
                } else {
                    vec![]
                }
            );
            let log = Arc::new(Mutex::new(Vec::new()));
            relay.drain_into(&mut relay_destination(&work, &log));
            assert_eq!(*log.lock().unwrap(), expected);
            assert!(!work.is_disabled());
        }
    }

    #[test]
    fn metadata_relay_survives_leases_and_drains_before_outer_callback_commit() {
        let mut k = Kernel::default();
        let old = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
        let work = ProofWork::new(32_000);
        let relay = MetadataRelay::new(work.clone()).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut destination = relay_destination(&work, &log);
        Context::with_committed_notifications(&mut k, |k| {
            Context::with_metadata_relay(k, Some(relay.clone()), |k| {
                Context::with_committed_notifications(k, |k| {
                    relay_event(&mut k.context, 11);
                    Context::with_notification_context(k, |k, notifications| {
                        assert!(k.context.metadata_relay.is_none());
                        assert!(notifications.metadata_relay.is_some());
                        assert!(notifications.metadata_copy().metadata_relay.is_none());
                        relay_event(notifications, 12);
                    })?;
                    Ok(())
                })
            })?;
            assert!(
                old.lock().unwrap().is_empty(),
                "original outer transaction remains pending"
            );
            relay.drain_into(&mut destination);
            assert_eq!(*log.lock().unwrap(), vec![ObjectKey(11), ObjectKey(12)]);
            relay_event(&mut k.context, 13);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            *old.lock().unwrap(),
            vec![ObjectKey(11), ObjectKey(12), ObjectKey(13)]
        );
        assert_eq!(*log.lock().unwrap(), vec![ObjectKey(11), ObjectKey(12)]);
        assert!(k.context.metadata_relay.is_none());
    }

    /// (solidcraft#34749 review) A trial edit may answer with the lease it took, its held back
    /// calls inside. Given back during a later trial, or with none open, that lease brings its
    /// observer back; the calls come with it at once where the first trial was kept, however the
    /// later one ends, and not at all where it was refused. The later trial's own calls come at
    /// its end, or not at all, each to the observer it was made for, and nothing waits for ever.
    #[test]
    fn a_lease_of_an_ended_trial_brings_back_no_refused_call() {
        // the later trial: none, refused, kept
        for (kept, later) in [false, true]
            .into_iter()
            .flat_map(|kept| [None, Some(false), Some(true)].map(|later| (kept, later)))
        {
            let mut k = Kernel::default();
            let log = Arc::new(Mutex::new(Vec::new()));
            k.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let trial = |k: &mut Kernel| {
                relay_event(&mut k.context, 1);
                k.context.take_notify_lease()
            };
            let lease = Context::with_notifications_kept_if(&mut k, trial, |_| kept).unwrap();
            assert!(log.lock().unwrap().is_empty());
            let own = Arc::new(Mutex::new(Vec::new()));
            let give_back = |k: &mut Kernel| {
                relay_event(&mut k.context, 2);
                k.context.restore_notify_lease(lease).unwrap();
                relay_event(&mut k.context, 3);
            };
            if let Some(later_kept) = later {
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(own.clone()))));
                Context::with_notifications_kept_if(&mut k, give_back, |()| later_kept);
            } else {
                give_back(&mut k);
            }
            relay_event(&mut k.context, 4);
            // call 2 is for the later trial's own observer; with no trial open there is none yet
            let want: &[u64] = match (later, kept) {
                (Some(false), true) => &[1, 4],
                (Some(false), false) => &[4],
                (_, true) => &[1, 3, 4],
                (_, false) => &[3, 4],
            };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(
                *log.lock().unwrap(),
                want,
                "kept {kept}, given back in a later trial {later:?}"
            );
            let want = if later == Some(true) {
                vec![ObjectKey(2)]
            } else {
                Vec::new()
            };
            assert_eq!(
                *own.lock().unwrap(),
                want,
                "its own observer, later {later:?}"
            );
        }
    }

    /// (solidcraft#34749 review) The calls that leave a trial with its lease wait for the trials
    /// around it too. The lease of an inner trial that was kept is given back inside the outer one,
    /// inside a third that runs in the outer, or after the outer has ended: the inner calls come
    /// where the outer was kept, once and in their place, and never where it was refused, also when
    /// the third is refused. The outer's own call waits for its observer, too, while the lease has it.
    #[test]
    fn a_lease_of_an_inner_trial_waits_for_the_trials_around_it() {
        for place in ["outer", "third kept", "third refused", "after"] {
            for outer_kept in [true, false] {
                let mut k = Kernel::default();
                let log = Arc::new(Mutex::new(Vec::new()));
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
                let outer = |k: &mut Kernel| {
                    relay_event(&mut k.context, 1);
                    let inner = |k: &mut Kernel| {
                        relay_event(&mut k.context, 2);
                        k.context.take_notify_lease().unwrap()
                    };
                    let lease = Context::with_notifications_kept_if(k, inner, |_| true);
                    if place == "after" {
                        return Some(lease);
                    }
                    let give_back = |k: &mut Kernel| k.context.restore_notify_lease(lease).unwrap();
                    if place == "outer" {
                        give_back(k);
                    } else {
                        // the third trial has an observer of its own, or it would hold nothing back
                        let own = Arc::new(Mutex::new(Vec::new()));
                        k.context
                            .set_user_notify_callback(Some(Box::new(RelayLog(own))));
                        let third = |k: &mut Kernel| {
                            give_back(k);
                            relay_event(&mut k.context, 3);
                        };
                        let third_kept = place == "third kept";
                        Context::with_notifications_kept_if(k, third, |()| third_kept);
                    }
                    assert!(
                        log.lock().unwrap().is_empty(),
                        "{place}: the outer still runs"
                    );
                    None
                };
                let left = Context::with_notifications_kept_if(&mut k, outer, |_| outer_kept);
                if let Some(lease) = left {
                    k.context.restore_notify_lease(lease).unwrap();
                }
                relay_event(&mut k.context, 4);
                let want: &[u64] = match (outer_kept, place) {
                    (false, _) => &[4],
                    (true, "third kept") => &[1, 2, 3, 4],
                    (true, _) => &[1, 2, 4],
                };
                let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
                assert_eq!(
                    *log.lock().unwrap(),
                    want,
                    "{place}, outer kept {outer_kept}"
                );
            }
        }
    }

    /// (solidcraft#34749 review) A lease taken before a trial of its context's own, or inside an edit
    /// that still runs, is given back during that trial: the trial's calls stay with it, wait for the
    /// running edit as well, and go to the observer each was made for, the replaced one included.
    #[test]
    fn a_lease_given_back_during_a_trial_leaves_its_calls() {
        for (running, trial_kept, edit_kept) in [
            (false, true, true),
            (false, false, true),
            (true, true, true),
            (true, true, false),
            (true, false, true),
        ] {
            let mut k = Kernel::default();
            let log = Arc::new(Mutex::new(Vec::new()));
            k.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let own = Arc::new(Mutex::new(Vec::new()));
            let edit = |k: &mut Kernel| {
                relay_event(&mut k.context, 1);
                let lease = k.context.take_notify_lease().unwrap();
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(own.clone()))));
                let trial = |k: &mut Kernel| {
                    relay_event(&mut k.context, 2);
                    k.context.restore_notify_lease(lease).unwrap();
                    relay_event(&mut k.context, 3);
                };
                Context::with_notifications_kept_if(k, trial, |()| trial_kept);
                relay_event(&mut k.context, 4);
                assert_eq!(
                    log.lock().unwrap().is_empty(),
                    running,
                    "held while it runs"
                );
            };
            if running {
                Context::with_notifications_kept_if(&mut k, edit, |()| edit_kept);
            } else {
                edit(&mut k);
            }
            relay_event(&mut k.context, 5);
            let want: &[u64] = match (trial_kept, edit_kept) {
                (_, false) => &[5],
                (true, true) => &[1, 3, 4, 5],
                (false, true) => &[1, 4, 5],
            };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(
                *log.lock().unwrap(),
                want,
                "running {running}, trial kept {trial_kept}, edit kept {edit_kept}"
            );
            let want = if trial_kept && edit_kept {
                vec![ObjectKey(2)]
            } else {
                Vec::new()
            };
            assert_eq!(
                *own.lock().unwrap(),
                want,
                "the replaced observer, running {running}"
            );
            let left = &k.context;
            assert!(left.late_notifications.is_empty() && left.replaced_observers.is_empty());
        }
    }

    /// (solidcraft#34749 review) Another lease given to a context inside an inner edit replaces the
    /// observer that both the outer edit and the inner one hold a call for. The inner call is set
    /// aside then, the outer one only as the inner edit ends; the observer is told the outer one
    /// first all the same, as it was made first, and the new observer only what came after.
    #[test]
    fn an_observer_replaced_inside_an_inner_edit_is_told_its_calls_in_order() {
        for inner_kept in [true, false] {
            let [log, new] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let mut lender = Kernel::default();
            lender
                .context
                .set_user_notify_callback(Some(Box::new(RelayLog(new.clone()))));
            let lease = lender.context.take_notify_lease().unwrap();
            let mut k = Kernel::default();
            k.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let inner = |k: &mut Kernel| {
                relay_event(&mut k.context, 2);
                k.context.restore_notify_lease(lease).unwrap();
                relay_event(&mut k.context, 3);
            };
            let outer = |k: &mut Kernel| {
                relay_event(&mut k.context, 1);
                Context::with_notifications_kept_if(k, inner, |()| inner_kept);
                relay_event(&mut k.context, 4);
            };
            Context::with_notifications_kept_if(&mut k, outer, |()| true);
            let want: [&[u64]; 2] = if inner_kept {
                [&[1, 2], &[3, 4]]
            } else {
                [&[1], &[4]]
            };
            for (told, want) in [log, new].iter().zip(want) {
                let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
                assert_eq!(*told.lock().unwrap(), want, "inner kept {inner_kept}");
            }
        }
    }

    /// (solidcraft#39522 review) An outer edit gets its calls back as each edit inside it ends. They
    /// stay in the buffer they are in: moved into a new one each time, a thousand inner edits copied
    /// half a million calls. The room set aside in that buffer is still there at the end.
    #[test]
    fn an_edit_keeps_its_calls_in_one_buffer_through_the_edits_inside_it() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut k = Kernel::default();
        k.context
            .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
        let outer = |k: &mut Kernel| {
            relay_event(&mut k.context, 0);
            let held = k.context.pending_notifications.as_mut().unwrap();
            held.reserve(1000);
            for key in 1..=20 {
                Context::with_notifications_kept_if(
                    k,
                    |k| relay_event(&mut k.context, key),
                    |()| true,
                );
            }
            let held = k.context.pending_notifications.as_ref().unwrap();
            assert_eq!(held.len(), 21);
            assert!(held.capacity() > 1000, "{}", held.capacity());
        };
        Context::with_notifications_kept_if(&mut k, outer, |()| true);
        let want: Vec<ObjectKey> = (0..=20).map(ObjectKey).collect();
        assert_eq!(*log.lock().unwrap(), want);
    }

    /// (solidcraft#39522 review) A lease taken in a trial is given to another context inside an edit
    /// there, and the trial ends before that edit does. The edit is kept, but it ran inside the trial:
    /// its call is told where the trial was kept, after the trial's own, and dropped where it was
    /// refused. It was told either way.
    #[test]
    fn an_edit_kept_inside_a_trial_refused_elsewhere_tells_nothing() {
        for kept in [true, false] {
            let [log, own] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            to.context
                .set_user_notify_callback(Some(Box::new(RelayLog(own.clone()))));
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            let inner = to.context.open_candidate();
            to.context.restore_notify_lease(lease).unwrap();
            relay_event(&mut to.context, 2);
            from.context.close_candidate(trial, kept);
            to.context.close_candidate(inner, true);
            relay_event(&mut to.context, 3);
            let want: &[u64] = if kept { &[1, 2, 3] } else { &[3] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(*log.lock().unwrap(), want, "trial kept {kept}");
            assert!(own.lock().unwrap().is_empty(), "its own had no call");
        }
    }

    /// (solidcraft#39522 review) A context keeps the lease of a trial that ends in the context it came
    /// from. The next call here settles the trial's: they are told first, in their order, where it was
    /// kept, and dropped where it was refused. A later edit here does not wait for the trial. All of
    /// them stayed in the trial's queue, and the observer was told nothing.
    #[test]
    fn a_queue_whose_trial_ended_elsewhere_is_settled_at_the_next_call() {
        for (kept, in_an_edit) in [(true, false), (false, false), (true, true), (false, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            relay_event(&mut to.context, 2);
            assert!(log.lock().unwrap().is_empty(), "the trial still runs");
            from.context.close_candidate(trial, kept);
            if in_an_edit {
                let edit = to.context.open_candidate();
                relay_event(&mut to.context, 3);
                to.context.close_candidate(edit, true);
            } else {
                relay_event(&mut to.context, 3);
            }
            let want: &[u64] = if kept { &[1, 2, 3] } else { &[3] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(
                *log.lock().unwrap(),
                want,
                "trial kept {kept}, the next call in an edit {in_an_edit}"
            );
        }
    }

    /// (solidcraft#35649 review) The lease of an inner trial that was refused goes to another context
    /// while the outer trial still runs. The refused trial's call is dropped, and a call made there
    /// before the outer trial ends waits for it: told after the outer's own where that was kept, never
    /// where it was refused.
    #[test]
    fn calls_after_a_refused_inner_trials_lease_wait_for_the_outer_trial() {
        for outer_kept in [true, false] {
            let mut k = Kernel::default();
            let mut other = Kernel::default();
            let log = Arc::new(Mutex::new(Vec::new()));
            k.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let outer = |k: &mut Kernel| {
                relay_event(&mut k.context, 1);
                let inner = |k: &mut Kernel| {
                    relay_event(&mut k.context, 2);
                    k.context.take_notify_lease().unwrap()
                };
                let lease = Context::with_notifications_kept_if(k, inner, |_| false);
                other.context.restore_notify_lease(lease).unwrap();
                relay_event(&mut other.context, 3);
                assert!(log.lock().unwrap().is_empty(), "the outer trial still runs");
            };
            Context::with_notifications_kept_if(&mut k, outer, |()| outer_kept);
            relay_event(&mut other.context, 4);
            let want: &[u64] = if outer_kept { &[1, 3, 4] } else { &[4] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(*log.lock().unwrap(), want, "outer kept {outer_kept}");
        }
    }

    /// (solidcraft#35649 review) An observer lent to a context is taken back inside an inner edit there,
    /// and both edits are kept. The outer edit's call stayed in that context, which the observer had
    /// left: it is told with the rest, in the order they were made, whether the lease is given back
    /// before the edits end or after. Where the outer edit is refused neither call is told.
    #[test]
    fn calls_of_an_enclosing_edit_follow_a_lease_taken_inside_another() {
        for (kept, back_first) in [(true, false), (true, true), (false, false), (false, true)] {
            let [log, own] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            to.context
                .set_user_notify_callback(Some(Box::new(RelayLog(own.clone()))));
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            let outer = to.context.open_candidate();
            to.context.restore_notify_lease(lease).unwrap();
            relay_event(&mut to.context, 2);
            let inner = to.context.open_candidate();
            relay_event(&mut to.context, 3);
            let mut lease = Some(to.context.take_notify_lease().unwrap());
            if back_first {
                let lease = lease.take().unwrap();
                from.context.restore_notify_lease(lease).unwrap();
            }
            to.context.close_candidate(inner, true);
            to.context.close_candidate(outer, kept);
            if let Some(lease) = lease {
                from.context.restore_notify_lease(lease).unwrap();
            }
            relay_event(&mut from.context, 4);
            let want: &[u64] = if kept { &[1, 2, 3, 4] } else { &[1, 4] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(
                *log.lock().unwrap(),
                want,
                "outer kept {kept}, given back first {back_first}"
            );
            assert!(own.lock().unwrap().is_empty(), "its own had no call");
        }
    }

    /// (#35649 review) The lease of an edit inside another moves on while both run, and the inner one is
    /// refused after that: its calls are dropped, and later ones wait for the outer edit.
    #[test]
    fn calls_after_an_inner_trial_refused_elsewhere_wait_for_the_outer_trial() {
        for outer_kept in [true, false] {
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            let log = Arc::new(Mutex::new(Vec::new()));
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let outer = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let inner = from.context.open_candidate();
            relay_event(&mut from.context, 2);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            from.context.close_candidate(inner, false);
            relay_event(&mut to.context, 3);
            assert!(log.lock().unwrap().is_empty(), "the outer trial still runs");
            from.context.close_candidate(outer, outer_kept);
            relay_event(&mut to.context, 4);
            let want: &[u64] = if outer_kept { &[1, 3, 4] } else { &[4] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(*log.lock().unwrap(), want, "outer kept {outer_kept}");
        }
    }

    /// (solidcraft#40645 review) A lease taken in an inner edit is left with a stand-in, and both edits
    /// are kept. The outer edit's call was made first: the stand-in tells it, before the inner one and
    /// before what is made there next. It stayed behind in the inner edit's scope, and its observer
    /// never heard of it. Where the outer edit is refused, only the next call is told.
    #[test]
    fn a_lease_left_with_a_stand_in_takes_the_outer_edits_calls_along() {
        for (outer_kept, inner_kept) in [(true, true), (true, false), (false, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let outer = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let inner = from.context.open_candidate();
            relay_event(&mut from.context, 2);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            from.context.close_candidate(inner, inner_kept);
            assert!(log.lock().unwrap().is_empty(), "the outer edit still runs");
            from.context.close_candidate(outer, outer_kept);
            relay_event(&mut to.context, 3);
            let want: &[u64] = match (outer_kept, inner_kept) {
                (true, true) => &[1, 2, 3],
                (true, false) => &[1, 3],
                (false, _) => &[3],
            };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            assert_eq!(
                *log.lock().unwrap(),
                want,
                "outer {outer_kept}, inner {inner_kept}"
            );
        }
    }

    /// (solidcraft#40645 review) A context has a call held in an edit of its own when it is given a
    /// lease out of a trial elsewhere. Its own edit is kept: that call is told to the observer it was
    /// made for, whatever becomes of the trial, which began no part of it. The call made under the
    /// lease waits for both. A refused trial took the earlier call with it.
    #[test]
    fn a_lease_out_of_a_refused_trial_drops_no_earlier_call_of_the_edit_it_comes_to() {
        for (trial_kept, trial_first) in
            [(true, true), (true, false), (false, true), (false, false)]
        {
            let [log, own] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            to.context
                .set_user_notify_callback(Some(Box::new(RelayLog(own.clone()))));
            let edit = to.context.open_candidate();
            relay_event(&mut to.context, 1);
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 2);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            relay_event(&mut to.context, 3);
            if trial_first {
                from.context.close_candidate(trial, trial_kept);
                to.context.close_candidate(edit, true);
            } else {
                to.context.close_candidate(edit, true);
                from.context.close_candidate(trial, trial_kept);
            }
            relay_event(&mut to.context, 4);
            let told = |log: &Mutex<Vec<ObjectKey>>| -> Vec<u64> {
                log.lock().unwrap().iter().map(|key| key.0).collect()
            };
            let case = format!("trial kept {trial_kept}, first {trial_first}");
            assert_eq!(told(&own), [1], "{case}");
            let want: &[u64] = if trial_kept { &[2, 3, 4] } else { &[4] };
            assert_eq!(told(&log), want, "{case}");
        }
    }

    /// (solidcraft#39522 review) A stand-in gets the lease of an edit that runs on, in a trial of its
    /// own, lends it back and refuses the trial. The observer's next call waits for the edit with the
    /// one made before: both are told in their order where the edit is kept, neither where it is not.
    /// It was told at once, before the edit's end.
    #[test]
    fn a_lease_back_from_a_refused_trial_waits_for_the_edit_it_left() {
        for (kept, in_the_trial) in [(true, false), (false, false), (true, true), (false, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            let edit = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            let trial = to.context.open_candidate();
            to.context.restore_notify_lease(lease).unwrap();
            if in_the_trial {
                relay_event(&mut to.context, 9);
            }
            let lease = to.context.take_notify_lease().unwrap();
            to.context.close_candidate(trial, false);
            from.context.restore_notify_lease(lease).unwrap();
            relay_event(&mut from.context, 2);
            assert!(log.lock().unwrap().is_empty(), "the edit still runs");
            from.context.close_candidate(edit, kept);
            let want: &[u64] = if kept { &[1, 2] } else { &[] };
            let want: Vec<ObjectKey> = want.iter().copied().map(ObjectKey).collect();
            let told = log.lock().unwrap();
            assert_eq!(
                *told, want,
                "kept {kept}, a call in the trial {in_the_trial}"
            );
        }
    }

    /// (solidcraft#39522 review) A callback set in a context that keeps the lease of a trial which has
    /// ended is told nothing of that trial: its calls name objects only the callback before it knows,
    /// and go to that one, or nowhere where the trial was refused.
    #[test]
    fn a_callback_set_after_a_trial_ended_elsewhere_is_not_told_its_calls() {
        for kept in [true, false] {
            let [old, new] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let (mut from, mut to) = (Kernel::default(), Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            from.context.close_candidate(trial, kept);
            to.context
                .set_user_notify_callback(Some(Box::new(RelayLog(new.clone()))));
            relay_event(&mut to.context, 2);
            let want = if kept { vec![ObjectKey(1)] } else { Vec::new() };
            assert_eq!(*old.lock().unwrap(), want, "trial kept {kept}");
            assert_eq!(*new.lock().unwrap(), [ObjectKey(2)], "trial kept {kept}");
        }
    }

    /// (solidcraft#39522 review) A stand-in gets the lease of an open trial, then another lease in its
    /// place, and lends that one out before the trial is kept. The first observer's call is told at the
    /// stand-in's next call: with no edit of its own there, nothing asked for it before.
    #[test]
    fn an_observer_replaced_in_a_trial_is_told_its_calls_at_the_next_call() {
        for kept in [true, false] {
            let [first, second] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let [mut from, mut other, mut to] = [(); 3].map(|()| Kernel::default());
            from.context
                .set_user_notify_callback(Some(Box::new(RelayLog(first.clone()))));
            other
                .context
                .set_user_notify_callback(Some(Box::new(RelayLog(second.clone()))));
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            let lease = from.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            let lease = other.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
            let lent = to.context.take_notify_lease().unwrap();
            from.context.close_candidate(trial, kept);
            assert!(first.lock().unwrap().is_empty(), "nothing has asked yet");
            relay_event(&mut to.context, 2);
            let want = if kept { vec![ObjectKey(1)] } else { Vec::new() };
            assert_eq!(*first.lock().unwrap(), want, "trial kept {kept}");
            assert!(second.lock().unwrap().is_empty(), "it had no call");
            drop(lent);
        }
    }

    /// (solidcraft#39522 review) The callbacks lent for an edit come back while the edit's panic
    /// unwinds, after the trial around it was kept. Its held call is not told then, where an observer
    /// that panics as well would end the process, but before the next call, and once.
    #[test]
    fn a_held_call_is_not_told_while_a_panic_unwinds() {
        /// The calls told, each with whether a panic was unwinding.
        #[derive(Debug)]
        struct Told(Arc<Mutex<Vec<(ObjectKey, bool)>>>);
        impl NotifyCallback for Told {
            fn execute(
                &mut self,
                _operation: object::NotifyOperation,
                caller: object::ObjectRef,
                _first: Option<object::ObjectRef>,
                _second: Option<object::ObjectRef>,
                _third: Option<object::ObjectRef>,
            ) -> Result<()> {
                let told = (caller.key, std::thread::panicking());
                self.0.lock().unwrap().push(told);
                Ok(())
            }
        }
        let told = Arc::new(Mutex::new(Vec::new()));
        let mut k = Kernel::default();
        k.context
            .set_user_notify_callback(Some(Box::new(Told(told.clone()))));
        let trial = k.context.open_candidate();
        relay_event(&mut k.context, 1);
        let stand_in = k.context.metadata_copy();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Context::with_lent_notifications(&mut k, stand_in, |k, _| {
                k.context.close_candidate(trial, true);
                panic!("an edit panics");
            })
            .unwrap();
        }));
        assert!(run.is_err());
        assert!(told.lock().unwrap().is_empty(), "told in the unwinding");
        relay_event(&mut k.context, 2);
        let want = [(ObjectKey(1), false), (ObjectKey(2), false)];
        assert_eq!(*told.lock().unwrap(), want);
    }

    /// (solidcraft#39522 review) A kept trial's call waits while a panic unwinds. An observer set in its
    /// maker's place meanwhile (in a destructor) does not get that call: the replaced one is told it
    /// at the next call, and so is the other of the pair, which stayed. An observer set where there
    /// was none is told what comes after it alone.
    #[test]
    fn an_observer_replaced_while_a_panic_unwinds_is_told_its_calls() {
        struct Replaces<'a>(&'a mut Context, Option<CandidateScope>, bool, RelayLog);
        impl Drop for Replaces<'_> {
            fn drop(&mut self) {
                self.0.close_candidate(self.1.take().unwrap(), true);
                let new: BoxedCallback = Some(Box::new(RelayLog(self.3 .0.clone())));
                if self.2 {
                    self.0.set_user_notify_callback(new);
                } else {
                    self.0.set_sys_notify_callback(new);
                }
            }
        }
        for (of_user, alone) in [(true, false), (false, false), (true, true), (false, true)] {
            let [before, stays, after] = [(); 3].map(|()| Arc::new(Mutex::new(Vec::new())));
            let mut context = Context::default();
            let log = |log: &Arc<Mutex<Vec<ObjectKey>>>| -> BoxedCallback {
                Some(Box::new(RelayLog(log.clone())))
            };
            let replaced = if alone { None } else { log(&before) };
            let (user, sys) = if of_user {
                (replaced, log(&stays))
            } else {
                (log(&stays), replaced)
            };
            context.set_user_notify_callback(user);
            context.set_sys_notify_callback(sys);
            let trial = context.open_candidate();
            relay_event(&mut context, 1);
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let after = RelayLog(after.clone());
                let _replaces = Replaces(&mut context, Some(trial), of_user, after);
                panic!("an edit panics");
            }));
            assert!(run.is_err());
            assert!(stays.lock().unwrap().is_empty(), "told in the unwinding");
            relay_event(&mut context, 2);
            relay_event(&mut context, 3);
            let old = if alone { vec![] } else { vec![ObjectKey(1)] };
            assert_eq!(*before.lock().unwrap(), old, "{of_user} {alone}");
            assert_eq!(*stays.lock().unwrap(), [1, 2, 3].map(ObjectKey));
            assert_eq!(
                *after.lock().unwrap(),
                [2, 3].map(ObjectKey),
                "{of_user} {alone}"
            );
            assert!(context.late_notifications.is_empty() && context.replaced_observers.is_empty());
        }
    }

    /// (solidcraft#40645 review) Two events are held as a panic unwinds, and one of the two observers is
    /// replaced then. Each event is told to the user's observer first and to the system's next, as with
    /// neither replaced: the replaced one keeps its place.
    #[test]
    fn a_replaced_observer_keeps_its_place_in_the_order_of_the_calls() {
        #[derive(Debug)]
        struct Told(&'static str, Arc<Mutex<Vec<(&'static str, u64)>>>);
        impl NotifyCallback for Told {
            fn execute(
                &mut self,
                _operation: object::NotifyOperation,
                caller: object::ObjectRef,
                _first: Option<object::ObjectRef>,
                _second: Option<object::ObjectRef>,
                _third: Option<object::ObjectRef>,
            ) -> Result<()> {
                self.1.lock().unwrap().push((self.0, caller.key.0));
                Ok(())
            }
        }
        struct Replaces<'a>(&'a mut Context, Option<CandidateScope>, bool, BoxedCallback);
        impl Drop for Replaces<'_> {
            fn drop(&mut self) {
                self.0.close_candidate(self.1.take().unwrap(), true);
                if self.2 {
                    self.0.set_user_notify_callback(self.3.take());
                } else {
                    self.0.set_sys_notify_callback(self.3.take());
                }
            }
        }
        for of_user in [true, false] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let told = |name| -> BoxedCallback { Some(Box::new(Told(name, log.clone()))) };
            let mut context = Context::default();
            context.set_user_notify_callback(told("user"));
            context.set_sys_notify_callback(told("system"));
            let trial = context.open_candidate();
            relay_event(&mut context, 1);
            relay_event(&mut context, 2);
            let new = told("new");
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _replaces = Replaces(&mut context, Some(trial), of_user, new);
                panic!("an edit panics");
            }));
            assert!(run.is_err());
            assert!(log.lock().unwrap().is_empty(), "told in the unwinding");
            relay_event(&mut context, 3);
            let last = if of_user {
                ["new", "system"]
            } else {
                ["user", "new"]
            };
            let want = [
                ("user", 1),
                ("system", 1),
                ("user", 2),
                ("system", 2),
                (last[0], 3),
                (last[1], 3),
            ];
            assert_eq!(*log.lock().unwrap(), want, "{of_user}");
            assert!(context.late_notifications.is_empty() && context.replaced_observers.is_empty());
        }
    }

    /// #35649 review: an edit is kept while a panic unwinds, one of its two observers is replaced, and
    /// the callbacks leave next: lent to an edit, or taken with a lease. Each event is told to the user's
    /// observer before the system's, and before anything newer. The lease took the calls of the observer
    /// that stayed along, so it was told both events first, and the replaced one after it.
    #[test]
    fn calls_of_an_ended_edit_are_told_in_order_before_the_callbacks_leave() {
        type Log = Arc<Mutex<Vec<(&'static str, u64)>>>;
        #[derive(Debug)]
        struct Told(&'static str, Log);
        impl NotifyCallback for Told {
            fn execute(
                &mut self,
                _operation: object::NotifyOperation,
                caller: object::ObjectRef,
                _first: Option<object::ObjectRef>,
                _second: Option<object::ObjectRef>,
                _third: Option<object::ObjectRef>,
            ) -> Result<()> {
                self.1.lock().unwrap().push((self.0, caller.key.0));
                Ok(())
            }
        }
        struct Replaces<'a>(&'a mut Context, Option<CandidateScope>, bool, BoxedCallback);
        impl Drop for Replaces<'_> {
            fn drop(&mut self) {
                self.0.close_candidate(self.1.take().unwrap(), true);
                if self.2 {
                    self.0.set_user_notify_callback(self.3.take());
                } else {
                    self.0.set_sys_notify_callback(self.3.take());
                }
            }
        }
        // the observers in `context` with an edit kept in an unwinding, and one of them replaced after it
        let kept_unwinding = |context: &mut Context, log: &Log, of_user: bool| {
            let told = |name| -> BoxedCallback { Some(Box::new(Told(name, log.clone()))) };
            context.set_user_notify_callback(told("user"));
            context.set_sys_notify_callback(told("system"));
            let trial = context.open_candidate();
            relay_event(context, 1);
            relay_event(context, 2);
            let new = told("new");
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _replaces = Replaces(context, Some(trial), of_user, new);
                panic!("an edit panics");
            }));
            assert!(run.is_err());
            assert!(log.lock().unwrap().is_empty(), "told in the unwinding");
        };
        for of_user in [true, false] {
            for way in ["lent", "taken", "returned"] {
                let log: Log = Arc::default();
                let mut k = Kernel::default();
                match way {
                    "lent" => {
                        kept_unwinding(&mut k.context, &log, of_user);
                        Context::with_notification_context(&mut k, |_, c| relay_event(c, 3))
                            .unwrap();
                    }
                    "taken" => {
                        kept_unwinding(&mut k.context, &log, of_user);
                        let lease = k.context.take_notify_lease().unwrap();
                        k.context.restore_notify_lease(lease).unwrap();
                        relay_event(&mut k.context, 3);
                    }
                    _ => Context::with_notification_context(&mut k, |k, lent| {
                        kept_unwinding(lent, &log, of_user);
                        Context::with_lease_returned(k, Some(lent), |k| {
                            relay_event(&mut k.context, 3);
                        });
                    })
                    .unwrap(),
                }
                let last = if of_user {
                    ["new", "system"]
                } else {
                    ["user", "new"]
                };
                let want = [
                    ("user", 1),
                    ("system", 1),
                    ("user", 2),
                    ("system", 2),
                    (last[0], 3),
                    (last[1], 3),
                ];
                assert_eq!(*log.lock().unwrap(), want, "{way}, the user's: {of_user}");
            }
        }
    }

    /// #40645 review: as `an_observer_replaced_while_a_panic_unwinds_is_told_its_calls`, in a stand-in
    /// that the panic ends as well. The observer replaced there and its calls come back with the lease;
    /// they went with the stand-in, and either observer lost both calls.
    #[test]
    fn an_observer_replaced_in_a_stand_in_that_unwinds_is_told_its_calls() {
        type Log = Arc<Mutex<Vec<(&'static str, u64)>>>;
        #[derive(Debug)]
        struct Told(&'static str, Log);
        impl NotifyCallback for Told {
            fn execute(
                &mut self,
                _operation: object::NotifyOperation,
                caller: object::ObjectRef,
                _first: Option<object::ObjectRef>,
                _second: Option<object::ObjectRef>,
                _third: Option<object::ObjectRef>,
            ) -> Result<()> {
                self.1.lock().unwrap().push((self.0, caller.key.0));
                Ok(())
            }
        }
        struct Replaces<'a>(&'a mut Context, Option<CandidateScope>, bool, BoxedCallback);
        impl Drop for Replaces<'_> {
            fn drop(&mut self) {
                self.0.close_candidate(self.1.take().unwrap(), true);
                if self.2 {
                    self.0.set_user_notify_callback(self.3.take());
                } else {
                    self.0.set_sys_notify_callback(self.3.take());
                }
            }
        }
        let edit = |context: &mut Context, of_user, new| {
            let trial = context.open_candidate();
            relay_event(context, 1);
            relay_event(context, 2);
            let _replaces = Replaces(context, Some(trial), of_user, new);
            panic!("an edit panics");
        };
        // in the stand-in itself, and in the kernel's context while the stand-in's callbacks are given
        // back to it for a nested edit (#35649 review)
        for (of_user, nested) in [(true, false), (false, false), (true, true), (false, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let told = |name| -> BoxedCallback { Some(Box::new(Told(name, log.clone()))) };
            let mut k = Kernel::default();
            k.context.set_user_notify_callback(told("user"));
            k.context.set_sys_notify_callback(told("system"));
            let new = told("new");
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Context::with_notification_context(&mut k, |k, stand_in| {
                    if nested {
                        Context::with_lease_returned(k, Some(stand_in), |k| {
                            edit(&mut k.context, of_user, new);
                        });
                    } else {
                        edit(stand_in, of_user, new);
                    }
                })
            }));
            assert!(run.is_err());
            assert!(log.lock().unwrap().is_empty(), "told in the unwinding");
            relay_event(&mut k.context, 3);
            let told = log.lock().unwrap().clone();
            // each event of the edit goes to the user's observer and then to the system's
            let both = [("user", 1), ("system", 1), ("user", 2), ("system", 2)];
            assert_eq!(told.get(..4), Some(&both[..]), "{told:?}");
            let of = |name| -> Vec<u64> {
                let its = told.iter().filter(|(by, _)| *by == name);
                its.map(|(_, event)| *event).collect()
            };
            let (gone, stays) = if of_user {
                ("user", "system")
            } else {
                ("system", "user")
            };
            assert_eq!(
                (of(gone), of(stays), of("new")),
                (vec![1, 2], vec![1, 2, 3], vec![3])
            );
            let left = &k.context;
            assert!(left.late_notifications.is_empty() && left.replaced_observers.is_empty());
        }
    }

    /// (solidcraft#40645 review) An edit is kept in another thread between two readings of the calls
    /// held here: those of the edit itself, the older, and those of one inside it. Whichever of them
    /// are found kept, the older ones are among them, so neither the calls told nor those left to a
    /// replaced observer pass an older one by.
    #[test]
    fn calls_of_an_edit_kept_as_they_are_read_are_never_passed_by_newer_ones() {
        let outer = Arc::new(HeldEdit::default());
        let inner = Arc::new(HeldEdit {
            kept: OnceLock::from(true),
            around: vec![Arc::clone(&outer)],
        });
        let calls = |edit: &Arc<HeldEdit>, since| HeldCalls {
            edits: vec![Arc::clone(edit)],
            since,
            observers: Weak::new(),
            events: Vec::new(),
            told: [0; 2],
        };
        // (set aside in the other order)
        let mut held = [calls(&inner, 2), calls(&outer, 1)];
        let mut read = 0;
        let now = standings(&mut held, |edits| {
            let standing = HeldEdit::standing(edits);
            read += 1;
            if read == 1 {
                outer.kept.set(true).unwrap();
            }
            standing
        });
        assert_eq!(held.each_ref().map(|calls| calls.since), [1, 2]);
        assert!(now == [Standing::Kept, Standing::Open], "the older first");
        let after = standings(&mut held, HeldEdit::standing);
        assert!(after == [Standing::Kept; 2]);
    }

    /// (solidcraft#39522 review) A stand-in without an edit of its own gets the lease of an open trial,
    /// then another lease in its place. The second observer's call is told at once: the trial it has
    /// nothing to do with neither holds it back nor takes it along when it is refused.
    #[test]
    fn a_second_lease_does_not_wait_for_the_trial_of_the_first() {
        for kept in [true, false] {
            let [first, second] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
            let [mut from, mut other, mut to] = [(); 3].map(|()| Kernel::default());
            for (k, log) in [(&mut from, &first), (&mut other, &second)] {
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
            }
            let trial = from.context.open_candidate();
            relay_event(&mut from.context, 1);
            for k in [&mut from, &mut other] {
                let lease = k.context.take_notify_lease().unwrap();
                to.context.restore_notify_lease(lease).unwrap();
            }
            relay_event(&mut to.context, 2);
            assert_eq!(*second.lock().unwrap(), [ObjectKey(2)], "told at once");
            from.context.close_candidate(trial, kept);
            relay_event(&mut to.context, 3);
            assert_eq!(*second.lock().unwrap(), [ObjectKey(2), ObjectKey(3)]);
            let want = if kept { vec![ObjectKey(1)] } else { Vec::new() };
            assert_eq!(*first.lock().unwrap(), want, "trial kept {kept}");
        }
    }

    /// An observer that panics at the call numbered 1 and logs every other.
    #[derive(Debug)]
    struct PanicsAtOne(RelayLog);

    impl NotifyCallback for PanicsAtOne {
        fn execute(
            &mut self,
            operation: object::NotifyOperation,
            caller: object::ObjectRef,
            first: Option<object::ObjectRef>,
            second: Option<object::ObjectRef>,
            third: Option<object::ObjectRef>,
        ) -> Result<()> {
            assert!(caller.key != ObjectKey(1), "the observer panics");
            self.0.execute(operation, caller, first, second, third)
        }
    }

    /// (solidcraft#39522 review) A held call is told as the callbacks are lent for an edit, and its
    /// observer panics. The callbacks are back in their context then, which can lend them again.
    #[test]
    fn a_panic_as_the_callbacks_are_lent_gives_them_back() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let (mut from, mut k) = (Kernel::default(), Kernel::default());
        from.context
            .set_user_notify_callback(Some(Box::new(PanicsAtOne(RelayLog(log.clone())))));
        let trial = from.context.open_candidate();
        relay_event(&mut from.context, 1);
        let lease = from.context.take_notify_lease().unwrap();
        k.context.restore_notify_lease(lease).unwrap();
        from.context.close_candidate(trial, true);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Context::with_notification_context(&mut k, |_, _| ()).unwrap();
        }));
        assert!(run.is_err(), "the held call is told as the lease arrives");
        assert!(!k.context.notify_lent());
        Context::with_notification_context(&mut k, |_, context| relay_event(context, 2)).unwrap();
        assert_eq!(*log.lock().unwrap(), [ObjectKey(2)]);
    }

    /// (solidcraft#39522 review) Two observers' held calls can be told at one time, and the first
    /// observer panics. The calls of the second are told at the next call, before it.
    #[test]
    fn an_observer_that_panics_loses_no_other_observers_calls() {
        let [first, second] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
        let [mut from, mut other, mut to] = [(); 3].map(|()| Kernel::default());
        from.context
            .set_user_notify_callback(Some(Box::new(PanicsAtOne(RelayLog(first.clone())))));
        other
            .context
            .set_user_notify_callback(Some(Box::new(RelayLog(second.clone()))));
        let trial = from.context.open_candidate();
        relay_event(&mut from.context, 1);
        let lease = from.context.take_notify_lease().unwrap();
        to.context.restore_notify_lease(lease).unwrap();
        // the stand-in's own edit, in which the second lease comes
        let edit = to.context.open_candidate();
        let lease = other.context.take_notify_lease().unwrap();
        to.context.restore_notify_lease(lease).unwrap();
        relay_event(&mut to.context, 2);
        from.context.close_candidate(trial, true);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            to.context.close_candidate(edit, true);
        }));
        assert!(run.is_err(), "the first observer panics");
        relay_event(&mut to.context, 3);
        assert!(first.lock().unwrap().is_empty());
        assert_eq!(*second.lock().unwrap(), [ObjectKey(2), ObjectKey(3)]);
    }

    /// (solidcraft#39522 review) One queue of held calls is told to two observers, and the user's
    /// panics at the first call. The system's is told that call at the next one, and both the rest.
    #[test]
    fn an_observer_that_panics_loses_no_call_of_its_pair() {
        let [user, sys] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
        let mut k = Kernel::default();
        k.context
            .set_user_notify_callback(Some(Box::new(PanicsAtOne(RelayLog(user.clone())))));
        k.context
            .set_sys_notify_callback(Some(Box::new(RelayLog(sys.clone()))));
        let trial = k.context.open_candidate();
        relay_event(&mut k.context, 1);
        relay_event(&mut k.context, 2);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            k.context.close_candidate(trial, true);
        }));
        assert!(run.is_err(), "the user's observer panics");
        relay_event(&mut k.context, 3);
        assert_eq!(*user.lock().unwrap(), [2, 3].map(ObjectKey));
        assert_eq!(*sys.lock().unwrap(), [1, 2, 3].map(ObjectKey));
    }

    /// (solidcraft#39522 review) Settling asks first how the edits stand and then which of them to go
    /// on waiting for, and an edit in another thread can be refused between the two. It stays among
    /// those waited for, so the next time its calls are dropped, not taken for kept ones.
    #[test]
    fn an_edit_refused_as_its_calls_are_settled_still_drops_them() {
        let [kept, refused, open] = [Some(true), Some(false), None].map(|kept| {
            let edit = Arc::new(HeldEdit::default());
            if let Some(kept) = kept {
                edit.kept.set(kept).unwrap();
            }
            edit
        });
        let around = |edit: &Arc<HeldEdit>| {
            let inner = HeldEdit {
                kept: OnceLock::from(true),
                around: vec![Arc::clone(edit)],
            };
            vec![Arc::new(inner)]
        };
        let after = |edits: &[Arc<HeldEdit>]| HeldEdit::standing(&HeldEdit::waits(edits));
        for edits in [vec![refused.clone(), open.clone()], around(&refused)] {
            assert!(after(&edits) == Standing::Refused, "{edits:?}");
        }
        assert!(after(&around(&open)) == Standing::Open);
        assert!(HeldEdit::waits(&around(&kept)).is_empty());
    }

    /// #40645 review: calls 1 and 2 are held on their own, 1 for the edit that call 3 is held for
    /// here, 2 for one more as well. Put in with call 3, call 1 was told after call 2: the queue of
    /// call 3 began after both. Held on its own, it is told first, and all three once.
    #[test]
    fn an_older_call_does_not_pass_a_newer_one_that_waits_on_its_own() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut k = Kernel::default();
        k.context
            .set_user_notify_callback(Some(Box::new(RelayLog(log.clone()))));
        let trial = k.context.open_candidate();
        let outer = Arc::clone(&trial.edit);
        let other = Arc::new(HeldEdit::default());
        relay_event(&mut k.context, 1);
        let here = Arc::downgrade(&k.context.identities.observers);
        k.context.put_aside(here.clone());
        k.context
            .hold_for(vec![Arc::clone(&outer), Arc::clone(&other)]);
        relay_event(&mut k.context, 2);
        k.context.put_aside(here);
        k.context.hold_for(vec![outer]);
        relay_event(&mut k.context, 3);
        k.context.settle_late();
        assert!(log.lock().unwrap().is_empty(), "both edits run");
        other.kept.set(true).unwrap();
        k.context.close_candidate(trial, true);
        assert_eq!(*log.lock().unwrap(), [1, 2, 3].map(ObjectKey));
    }

    /// (solidcraft#39522 review) A stand-in's next call first tells the call of an observer that a
    /// lease replaced, and that one panics. The new call is not lost with it: the observer here now is
    /// told it before the call after it.
    #[test]
    fn a_call_is_not_lost_where_an_observer_replaced_before_it_panics() {
        let [first, second] = [(); 2].map(|()| Arc::new(Mutex::new(Vec::new())));
        let [mut from, mut other, mut to] = [(); 3].map(|()| Kernel::default());
        from.context
            .set_user_notify_callback(Some(Box::new(PanicsAtOne(RelayLog(first.clone())))));
        other
            .context
            .set_user_notify_callback(Some(Box::new(RelayLog(second.clone()))));
        let trial = from.context.open_candidate();
        relay_event(&mut from.context, 1);
        for lent in [&mut from, &mut other] {
            let lease = lent.context.take_notify_lease().unwrap();
            to.context.restore_notify_lease(lease).unwrap();
        }
        from.context.close_candidate(trial, true);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            relay_event(&mut to.context, 2);
        }));
        assert!(run.is_err(), "the replaced observer panics");
        relay_event(&mut to.context, 3);
        assert_eq!(*second.lock().unwrap(), [ObjectKey(2), ObjectKey(3)]);
        assert!(first.lock().unwrap().is_empty());
    }

    #[test]
    fn metadata_relay_failed_or_unwound_edits_restore_scope_and_disable_evidence() {
        for unwind in [false, true] {
            let mut k = Kernel::default();
            let old = Arc::new(Mutex::new(Vec::new()));
            if unwind {
                k.context
                    .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
            }
            let work = ProofWork::new(32_000);
            let relay = MetadataRelay::new(work.clone()).unwrap();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
                    Context::with_committed_notifications(k, |k| {
                        relay_event(&mut k.context, 21);
                        assert!(!unwind, "test atomic edit unwind");
                        Err::<(), _>(SolidError::invalid_input("relay test", "refused edit"))
                    })
                })
            }));
            if unwind {
                assert!(result.is_err());
            } else {
                assert!(matches!(
                    result.unwrap(),
                    Err(SolidError::InvalidInput {
                        operation: "relay test",
                        ..
                    })
                ));
            }
            assert!(k.context.metadata_relay.is_none());
            assert!(old.lock().unwrap().is_empty());
            assert!(work.is_disabled());
            let log = Arc::new(Mutex::new(Vec::new()));
            relay.drain_into(&mut relay_destination(&work, &log));
            assert!(log.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn metadata_relay_exhaustion_keeps_original_callback_and_result() {
        let mut k = Kernel::default();
        let old = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
        let work = ProofWork::new(1_000);
        let relay = MetadataRelay::new(work.clone()).unwrap();
        let value = Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
            relay_event(&mut k.context, 31);
            Ok(7)
        })
        .unwrap();
        assert_eq!(value, 7);
        assert_eq!(*old.lock().unwrap(), vec![ObjectKey(31)]);
        assert!(work.is_disabled());
        assert!(k.context.metadata_relay.is_none());
        let log = Arc::new(Mutex::new(Vec::new()));
        relay.drain_into(&mut relay_destination(&work, &log));
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn metadata_relay_conflict_preserves_outer_stream_and_pending_destination() {
        let mut k = Kernel::default();
        let work = ProofWork::new(32_000);
        let relay = MetadataRelay::new(work.clone()).unwrap();
        let other_work = ProofWork::new(32_000);
        let other = MetadataRelay::new(other_work.clone()).unwrap();
        Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
            Context::with_metadata_relay(k, Some(other.clone()), |k| {
                relay_event(&mut k.context, 41);
                Ok(())
            })
        })
        .unwrap();
        assert!(other_work.is_disabled());
        assert!(!work.is_disabled());
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut destination = relay_destination(&work, &log);
        destination.pending_notifications = Some(Vec::new());
        relay.drain_into(&mut destination);
        assert!(log.lock().unwrap().is_empty());
        let events = destination.pending_notifications.take().unwrap();
        assert_eq!(events.len(), 1);
        for event in events {
            destination.deliver_observers(event);
        }
        assert_eq!(*log.lock().unwrap(), vec![ObjectKey(41)]);
    }

    #[test]
    fn metadata_relay_typed_producers_opt_in_without_replacing_old_observer() {
        let mut k = Kernel::default();
        let old = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(RelayLog(old.clone()))));
        let work = ProofWork::new(32_000);
        let relay = MetadataRelay::new(work.clone()).unwrap();
        Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
            assert!(object::reserve_boundary_source_work(
                Some(&mut k.context),
                2
            ));
            let source = object::ObjectRef {
                type_code: crate::topology::edge::TYPE,
                key: ObjectKey(51),
            };
            object::report_boundary_edit(
                Some(&mut k.context),
                object::BoundaryEdit::Copied {
                    source,
                    target: object::ObjectRef {
                        key: ObjectKey(52),
                        ..source
                    },
                },
            );
            Ok(())
        })
        .unwrap();
        let events = relay.state.lock().unwrap();
        assert_eq!(events.events.len(), 1);
        assert!(
            matches!(&events.events[0], CallbackEvent::BoundaryEdit(edit, _)
            if matches!(**edit, object::BoundaryEdit::Copied { source, target }
                if source.key == ObjectKey(51) && target.key == ObjectKey(52)))
        );
        assert!(
            old.lock().unwrap().is_empty(),
            "the original observer opted out and must receive no boundary callback"
        );
    }

    #[derive(Debug)]
    struct AdmittedBoundaryObserver {
        admitted: bool,
        log: Arc<Mutex<Vec<ObjectKey>>>,
    }

    impl NotifyCallback for AdmittedBoundaryObserver {
        fn execute(
            &mut self,
            _operation: object::NotifyOperation,
            caller: object::ObjectRef,
            _first: Option<object::ObjectRef>,
            _second: Option<object::ObjectRef>,
            _third: Option<object::ObjectRef>,
        ) -> Result<()> {
            self.log.lock().unwrap().push(caller.key);
            Ok(())
        }

        fn reserve_boundary_edit(&mut self, _work: usize) -> bool {
            self.admitted
        }

        fn boundary_edit(&mut self, _event: object::BoundaryEdit) {
            self.log.lock().unwrap().push(ObjectKey(u64::MAX));
        }
    }

    fn install_admitted_observers(
        context: &mut Context,
        admitted: [bool; 2],
    ) -> [Arc<Mutex<Vec<ObjectKey>>>; 2] {
        let logs = [
            Arc::new(Mutex::new(Vec::new())),
            Arc::new(Mutex::new(Vec::new())),
        ];
        context.set_user_notify_callback(Some(Box::new(AdmittedBoundaryObserver {
            admitted: admitted[0],
            log: logs[0].clone(),
        })));
        context.set_sys_notify_callback(Some(Box::new(AdmittedBoundaryObserver {
            admitted: admitted[1],
            log: logs[1].clone(),
        })));
        logs
    }

    #[test]
    fn typed_admission_is_per_callback_and_retained_through_nested_commit() {
        for admitted in [[true, false], [false, true]] {
            let mut k = Kernel::default();
            let logs = install_admitted_observers(&mut k.context, admitted);
            Context::with_committed_notifications(&mut k, |k| {
                Context::with_committed_notifications(k, |k| {
                    relay_event(&mut k.context, 71);
                    let target = object::ObjectRef {
                        type_code: crate::topology::edge::TYPE,
                        key: ObjectKey(72),
                    };
                    object::report_boundary_edit(
                        Some(&mut k.context),
                        object::BoundaryEdit::FreshAllocated { target },
                    );
                    Ok(())
                })
            })
            .unwrap();
            for (index, log) in logs.iter().enumerate() {
                assert_eq!(
                    *log.lock().unwrap(),
                    if admitted[index] {
                        vec![ObjectKey(71), ObjectKey(u64::MAX)]
                    } else {
                        vec![ObjectKey(71)]
                    }
                );
            }
        }
    }

    /// (#40645 review) A callback set in place of another inside an edit is told the calls held there,
    /// and a typed event among them only where it admits it itself: neither the refusal nor the
    /// admission of the one before says so. With none in between it is the same.
    #[test]
    fn a_callback_set_inside_an_edit_is_asked_for_the_typed_events_held() {
        let typed = |context: &mut Context, key: u64| {
            relay_event(context, key);
            let target = object::ObjectRef {
                type_code: crate::topology::edge::TYPE,
                key: ObjectKey(key + 1),
            };
            let event = object::BoundaryEdit::FreshAllocated { target };
            object::report_boundary_edit(Some(context), event);
        };
        for (before, by_way_of_none) in [([true, false], false), ([false, true], true)] {
            let mut k = Kernel::default();
            // (one of the two always admits, so the event is held)
            let first = install_admitted_observers(&mut k.context, before);
            let after = before.map(|admits| !admits);
            let second = Context::with_committed_notifications(&mut k, |k| {
                typed(&mut k.context, 71);
                Context::with_committed_notifications(k, |k| {
                    typed(&mut k.context, 73);
                    if by_way_of_none {
                        k.context.set_user_notify_callback(None);
                        k.context.set_sys_notify_callback(None);
                    }
                    Ok(install_admitted_observers(&mut k.context, after))
                })
            })
            .unwrap();
            let told = |log: &Arc<Mutex<Vec<ObjectKey>>>| log.lock().unwrap().clone();
            assert!(first.iter().all(|log| told(log).is_empty()));
            for (log, admits) in second.iter().zip(after) {
                let typed = ObjectKey(u64::MAX);
                let want = if admits {
                    vec![ObjectKey(71), typed, ObjectKey(73), typed]
                } else {
                    vec![ObjectKey(71), ObjectKey(73)]
                };
                assert_eq!(told(log), want);
            }
        }
    }

    #[test]
    fn relayed_typed_admission_is_reserved_for_each_destination_callback() {
        for source_admitted in [[true, false], [false, true]] {
            let mut k = Kernel::default();
            let original = install_admitted_observers(&mut k.context, source_admitted);
            let work = ProofWork::new(32_000);
            let relay = MetadataRelay::new(work.clone()).unwrap();
            Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
                let target = object::ObjectRef {
                    type_code: crate::topology::edge::TYPE,
                    key: ObjectKey(81),
                };
                object::report_boundary_edit(
                    Some(&mut k.context),
                    object::BoundaryEdit::FreshAllocated { target },
                );
                Ok(())
            })
            .unwrap();
            let mut destination = Context::default();
            destination.set_proof_work(Some(work.clone()));
            let admitted = [!source_admitted[0], !source_admitted[1]];
            let delivered = install_admitted_observers(&mut destination, admitted);
            destination.pending_notifications = Some(Vec::new());
            relay.drain_into(&mut destination);
            for event in destination.pending_notifications.take().unwrap() {
                destination.deliver_observers(event);
            }
            for index in 0..2 {
                assert_eq!(
                    original[index].lock().unwrap().len(),
                    usize::from(source_admitted[index])
                );
                assert_eq!(
                    delivered[index].lock().unwrap().len(),
                    usize::from(admitted[index])
                );
            }
            assert!(!work.is_disabled());
        }
    }

    #[test]
    fn a_conflicting_relay_with_the_same_owner_does_not_disable_the_outer_stream() {
        let mut k = Kernel::default();
        let work = ProofWork::new(32_000);
        let outer = MetadataRelay::new(work.clone()).unwrap();
        let inner = MetadataRelay::new(work.clone()).unwrap();
        Context::with_metadata_relay(&mut k, Some(outer.clone()), |k| {
            relay_event(&mut k.context, 91);
            Context::with_metadata_relay(k, Some(inner.clone()), |k| {
                relay_event(&mut k.context, 92);
                Ok(())
            })?;
            relay_event(&mut k.context, 93);
            Ok(())
        })
        .unwrap();
        assert!(!work.is_disabled());
        let log = Arc::new(Mutex::new(Vec::new()));
        outer.drain_into(&mut relay_destination(&work, &log));
        assert_eq!(
            *log.lock().unwrap(),
            vec![ObjectKey(91), ObjectKey(92), ObjectKey(93)]
        );
        let rejected = Arc::new(Mutex::new(Vec::new()));
        inner.drain_into(&mut relay_destination(&work, &rejected));
        assert!(rejected.lock().unwrap().is_empty());
        assert!(!work.is_disabled());
    }
}
