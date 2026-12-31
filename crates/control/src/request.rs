//! A control request as the window gets it, and the design watch subscribed connections wait on.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

pub type ControlResponse = Value;

/// Design state and editing context a person saw when approving an edit.
#[derive(Clone)]
pub struct DesignGuard {
    pub document_id: String,
    pub design_revision: u64,
    pub session_revision: u64,
}

/// The design an agent's call began in, for its request to go back while it works in another tab.
#[derive(Clone, Debug)]
pub struct HomeGuard {
    pub document_id: String,
    /// The design's revision and the Form's being edited, as they must still be: going back takes
    /// back everything since. What the window shows or has selected is no part of it. `None` for a
    /// request that only forgets a checkpoint.
    pub unchanged: Option<(u64, Option<(u64, u64)>)>,
}

pub struct ControlRequest {
    pub method: String,
    pub params: Value,
    pub reply: Sender<ControlResponse>,
    /// Set once the window starts on it; until then it waits its turn (`control.running`, #3654).
    pub started: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Chat requests already admitted by the gate may outlive a tab switch. This turn's
    /// validity follows them through queues, computation and cursor animation.
    pub chat_turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// A reviewed edit may only land on the design and revision it was previewed on.
    /// This is set by the host after approval, never taken from wire parameters.
    pub design_guard: Option<DesignGuard>,
    /// A request to go back that was sent on to the design its call began in runs only there. Set
    /// by the host too.
    pub home_guard: Option<HomeGuard>,
    /// The `document_id` of the design it named in `document`, set as the app takes that out of
    /// `params` to run it, or of the one it was computed for when it named none. One that has to
    /// wait again still goes to that design.
    pub design: Option<String>,
    /// Sent for a model that reaches files only through the app (an endpoint's model in the agent
    /// chat, not an agent program or an MCP client, which have the machine already): a design it
    /// opens keeps its folder limits for the linked designs it reads again later by itself.
    pub app_only: bool,
    /// Identity of the authenticated TCP connection, if any. The server holds the only strong
    /// reference. Compare with `ptr_eq` and check `strong_count` without upgrading it.
    pub connection: Option<std::sync::Weak<()>>,
    /// Where the request is, shared with the connection that sent it so it can cancel it
    /// (`control.cancel`, #1989).
    pub ticket: std::sync::Arc<crate::Ticket>,
    /// Told apart from every other request of this run: names its row while it waits.
    pub serial: u64,
}

impl ControlRequest {
    pub fn new(method: impl Into<String>, params: Value) -> (Self, std::sync::mpsc::Receiver<ControlResponse>) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let (tx, rx) = std::sync::mpsc::channel();
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        (
            Self {
                method: method.into(),
                params,
                reply: tx,
                started: Default::default(),
                chat_turn: None,
                design_guard: None,
                home_guard: None,
                design: None,
                app_only: false,
                connection: None,
                ticket: Default::default(),
                serial,
            },
            rx,
        )
    }

    /// Answer a request whose agent chat turn has ended, and say so: such a request is not run.
    pub fn refuse_cancelled_chat(&self) -> bool {
        if chat_turn_cancelled(self.chat_turn.as_deref()) {
            let _ = self.reply.send(cancelled_chat_response());
            true
        } else {
            false
        }
    }
}

/// Whether the agent chat turn a request belongs to has ended (`None`: it belongs to none).
pub fn chat_turn_cancelled(turn: Option<&std::sync::atomic::AtomicBool>) -> bool {
    turn.is_some_and(|active| !active.load(std::sync::atomic::Ordering::Relaxed))
}

/// The reply to a request whose agent chat turn has ended.
pub fn cancelled_chat_response() -> Value {
    json!({"ok": false, "error": format!("{} the agent chat turn ended or its document tab was left", crate::NOT_RUN)})
}

/// The active design's id and revision for control connections that sent `control.subscribe`
/// (#6985): the window publishes them each frame while one is subscribed, and each such
/// connection waits for them to move, then sends the app's change event (`Protocol::change_event`).
/// It also keeps the one-off events the window posts (`post`), which such connections are sent
/// in order, ahead of the change line of the same moment. While a connection asked for the
/// features that changed (`control.subscribe {"changes": true}`, #25222), it also keeps each
/// published revision's features with their components and own fingerprints (`publish_features`),
/// so each such connection can be told what changed since the revision it last heard of.
#[derive(Default)]
pub struct DocumentWatch {
    subscribers: AtomicUsize,
    /// The subscribed connections that asked for the features that changed.
    change_subscribers: AtomicUsize,
    state: Mutex<WatchState>,
    moved: Condvar,
}

/// The most one-off events a watch keeps. A connection further behind is told how many it missed
/// (`events.dropped`), so that it reads the document again.
pub const EVENT_LIMIT: usize = 256;

/// The most published revisions whose features a watch keeps. A connection whose last revision
/// fell out is told the changes are not known (`changes: null`), so that it reads the design
/// again.
pub const FEATURES_LIMIT: usize = 64;

/// A feature of a published revision: its id, the component it is in (0 for the root) and its
/// own fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptFeature {
    pub id: u64,
    pub component: u64,
    pub fingerprint: u64,
}

/// A published revision's features, in timeline order.
type Features = Arc<Vec<KeptFeature>>;

/// A feature that [`FeatureChanges`] names: its id and the component it is in, 0 for the root. A
/// deleted feature names the component it was in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureRef {
    pub id: u64,
    pub component: u64,
}

impl FeatureRef {
    fn of(feature: &KeptFeature) -> FeatureRef {
        FeatureRef { id: feature.id, component: feature.component }
    }
}

/// The features created, changed and deleted between two revisions of one design: created and
/// changed in timeline order, deleted in the order the older revision had them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureChanges {
    pub created: Vec<FeatureRef>,
    pub changed: Vec<FeatureRef>,
    pub deleted: Vec<FeatureRef>,
}

impl FeatureChanges {
    /// The changes from `before` to `after`: by id, a feature only `after` has is created, one
    /// only `before` has is deleted, and one whose fingerprint or component differs is changed.
    pub fn between(before: &[KeptFeature], after: &[KeptFeature]) -> FeatureChanges {
        let old: std::collections::HashMap<u64, &KeptFeature> = before.iter().map(|f| (f.id, f)).collect();
        let new: std::collections::HashSet<u64> = after.iter().map(|f| f.id).collect();
        let mut changes = FeatureChanges::default();
        for feature in after {
            match old.get(&feature.id) {
                None => changes.created.push(FeatureRef::of(feature)),
                Some(was) if was.fingerprint != feature.fingerprint || was.component != feature.component => {
                    changes.changed.push(FeatureRef::of(feature))
                }
                Some(_) => {}
            }
        }
        changes.deleted = before.iter().filter(|f| !new.contains(&f.id)).map(FeatureRef::of).collect();
        changes
    }

    /// `{"created": [...], "changed": [...], "deleted": [...]}`, each feature as `{"id", "component"}`.
    pub fn to_json(&self) -> Value {
        let list = |features: &[FeatureRef]| features.iter().map(|f| json!({"id": f.id, "component": f.component})).collect::<Vec<_>>();
        json!({"created": list(&self.created), "changed": list(&self.changed), "deleted": list(&self.deleted)})
    }
}

/// What a [`DocumentWatch`] holds, under its lock.
#[derive(Default)]
struct WatchState {
    /// The design as last published.
    design: Option<(String, u64)>,
    /// Whether a live edit of the design (a sketch drag) was open when it was published (#25965).
    in_progress: bool,
    /// The kept events with their sequence numbers, oldest first.
    events: VecDeque<(u64, Value)>,
    /// The sequence number the next posted event gets.
    next: u64,
    /// The latest published revisions' features, oldest first, up to [`FEATURES_LIMIT`]: kept
    /// only while a connection asked for them.
    features: VecDeque<((String, u64), Features)>,
}

/// What a subscribed connection has not been sent yet: see [`DocumentWatch::next`].
pub struct Next {
    /// The design now (`None` before anything was published).
    pub design: Option<(String, u64)>,
    /// Whether a live edit of the design (a sketch drag) is open now (#25965).
    pub in_progress: bool,
    /// The kept events at or after the cursor, oldest first.
    pub events: Vec<Value>,
    /// How many events after the cursor were dropped before the connection could be sent them.
    pub dropped: u64,
    /// Where the connection's cursor is now: after these events.
    pub cursor: u64,
}

/// The app's [`DocumentWatch`].
pub static DOCUMENT_WATCH: DocumentWatch = DocumentWatch::new();

impl DocumentWatch {
    pub const fn new() -> Self {
        DocumentWatch {
            subscribers: AtomicUsize::new(0),
            change_subscribers: AtomicUsize::new(0),
            state: Mutex::new(WatchState { design: None, in_progress: false, events: VecDeque::new(), next: 0, features: VecDeque::new() }),
            moved: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, WatchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The design as last published (`None` before anything was).
    pub fn current(&self) -> Option<(String, u64)> {
        self.state().design.clone()
    }

    /// The design as it is now; waiters wake only when it moved. Only the latest is kept, so
    /// changes made faster than a connection sends them go out as one.
    pub fn publish(&self, document_id: &str, revision: u64) {
        self.publish_live(document_id, revision, false);
    }

    /// [`DocumentWatch::publish`], saying whether a live edit of the design (a sketch drag) is open
    /// (`in_progress`). Waiters also wake when only that changes, so the end of a drag is a change
    /// of its own (#25965).
    pub fn publish_live(&self, document_id: &str, revision: u64, in_progress: bool) {
        let mut state = self.state();
        self.publish_locked(&mut state, document_id, revision, in_progress);
    }

    fn publish_locked(&self, state: &mut WatchState, document_id: &str, revision: u64, in_progress: bool) {
        if state.in_progress == in_progress && state.design.as_ref().is_some_and(|(id, r)| id == document_id && *r == revision) {
            return;
        }
        state.design = Some((document_id.to_string(), revision));
        state.in_progress = in_progress;
        self.moved.notify_all();
    }

    /// Whether the window should give the features of this revision ([`publish_features`]): a
    /// connection asked for the features that changed, and the watch doesn't hold them yet.
    ///
    /// [`publish_features`]: DocumentWatch::publish_features
    pub fn wants_features(&self, document_id: &str, revision: u64) -> bool {
        self.change_subscribers.load(Ordering::Relaxed) > 0 && !self.state().features.iter().any(|((id, r), _)| id == document_id && *r == revision)
    }

    /// Publish the design as [`publish`] does, keeping `features`, each feature with its component
    /// and its own fingerprint in timeline order, as this revision's. Nothing is kept while no
    /// connection asked for the features that changed.
    ///
    /// [`publish`]: DocumentWatch::publish
    pub fn publish_features(&self, document_id: &str, revision: u64, features: Vec<KeptFeature>) {
        self.publish_features_live(document_id, revision, features, false);
    }

    /// [`DocumentWatch::publish_features`], saying whether a live edit of the design (a sketch
    /// drag) is open, as [`DocumentWatch::publish_live`] does (#25965).
    pub fn publish_features_live(&self, document_id: &str, revision: u64, features: Vec<KeptFeature>, in_progress: bool) {
        let mut state = self.state();
        if self.change_subscribers.load(Ordering::Relaxed) > 0 && !state.features.iter().any(|((id, r), _)| id == document_id && *r == revision) {
            state.features.push_back(((document_id.to_string(), revision), Arc::new(features)));
            while state.features.len() > FEATURES_LIMIT {
                state.features.pop_front();
            }
        }
        self.publish_locked(&mut state, document_id, revision, in_progress);
    }

    /// The features created, changed and deleted from revision `from` to revision `to` of one
    /// design. `None` when they are two designs, or when the watch does not hold the features of
    /// both revisions (never published with them, or fallen out of the kept ones).
    pub fn changes(&self, from: &(String, u64), to: &(String, u64)) -> Option<FeatureChanges> {
        if from.0 != to.0 {
            return None;
        }
        let state = self.state();
        let of = |revision: &(String, u64)| state.features.iter().find(|(r, _)| r == revision).map(|(_, f)| Arc::clone(f));
        let (before, after) = (of(from)?, of(to)?);
        Some(FeatureChanges::between(&before, &after))
    }

    /// Post a one-off event, `{"event": event, "params": params}`, to the subscribed connections.
    /// Nothing is kept while no connection is subscribed. Events are never combined: each is sent
    /// whole, in the order posted, up to [`EVENT_LIMIT`] kept at a time.
    pub fn post(&self, event: &str, params: Value) {
        if !self.subscribed() {
            return;
        }
        let mut state = self.state();
        let sequence = state.next;
        state.events.push_back((sequence, json!({"event": event, "params": params})));
        state.next += 1;
        while state.events.len() > EVENT_LIMIT {
            state.events.pop_front();
        }
        self.moved.notify_all();
    }

    /// Whether a connection is subscribed: the window publishes only then.
    pub fn subscribed(&self) -> bool {
        self.subscribers.load(Ordering::Relaxed) > 0
    }

    /// Count a subscribed connection until the returned guard is dropped. Its events start at
    /// the first one posted after this call.
    pub fn join(&'static self) -> Subscriber {
        self.join_with(false)
    }

    /// [`join`], for a connection that asked for the features that changed (`changes`) or not.
    ///
    /// [`join`]: DocumentWatch::join
    pub fn join_with(&'static self, changes: bool) -> Subscriber {
        if changes {
            self.change_subscribers.fetch_add(1, Ordering::Relaxed);
        }
        self.subscribers.fetch_add(1, Ordering::Relaxed);
        let from = self.state().next;
        Subscriber { watch: self, from, changes }
    }

    /// Wait up to `wait` for the design to differ from `seen`, or for `stop`; the design then
    /// (`None` before anything was published).
    pub fn wait(&self, seen: &(String, u64), stop: &AtomicBool, wait: Duration) -> Option<(String, u64)> {
        let unmoved = |state: &mut WatchState| state.design.as_ref() == Some(seen) && !stop.load(Ordering::Relaxed);
        let (state, _) = self.moved.wait_timeout_while(self.state(), wait, unmoved).unwrap_or_else(PoisonError::into_inner);
        state.design.clone()
    }

    /// Wait up to `wait` until the design differs from `seen`, an event at or after `cursor` is
    /// posted, or `stop` is set; then what the connection has not been sent yet. Events that fell
    /// out of the kept ones are counted in `dropped`.
    pub fn next(&self, seen: &(String, u64), cursor: u64, stop: &AtomicBool, wait: Duration) -> Next {
        self.next_live(seen, false, cursor, stop, wait)
    }

    /// [`DocumentWatch::next`] for a connection last told that a live edit was open or not
    /// (`in_progress`): it also wakes when the live edit opens or ends (#25965).
    pub fn next_live(&self, seen: &(String, u64), in_progress: bool, cursor: u64, stop: &AtomicBool, wait: Duration) -> Next {
        let quiet = |state: &mut WatchState| {
            state.design.as_ref() == Some(seen) && state.in_progress == in_progress && state.next <= cursor && !stop.load(Ordering::Relaxed)
        };
        let (state, _) = self.moved.wait_timeout_while(self.state(), wait, quiet).unwrap_or_else(PoisonError::into_inner);
        let kept = u64::try_from(state.events.len()).unwrap_or(u64::MAX);
        let oldest = state.next.saturating_sub(kept);
        let dropped = oldest.saturating_sub(cursor);
        let events: Vec<Value> = state.events.iter().filter(|(sequence, _)| *sequence >= cursor).map(|(_, event)| event.clone()).collect();
        Next { design: state.design.clone(), in_progress: state.in_progress, events, dropped, cursor: state.next }
    }
}

/// A subscribed connection, counted by its [`DocumentWatch`] while this lives.
pub struct Subscriber {
    watch: &'static DocumentWatch,
    from: u64,
    /// Whether the connection asked for the features that changed.
    changes: bool,
}

impl Subscriber {
    /// The sequence number of the first event this subscriber is sent: the first posted after it
    /// joined.
    pub fn from(&self) -> u64 {
        self.from
    }

    /// Whether the connection asked for the features that changed (`control.subscribe
    /// {"changes": true}`).
    pub fn changes(&self) -> bool {
        self.changes
    }
}

impl Drop for Subscriber {
    fn drop(&mut self) {
        self.watch.subscribers.fetch_sub(1, Ordering::Relaxed);
        let last_for_changes = self.changes && self.watch.change_subscribers.fetch_sub(1, Ordering::Relaxed) == 1;
        // Under the lock, so a connection about to wait sees its `stop` set before it does.
        let mut state = self.watch.state();
        // Nobody reads the kept features any more.
        if last_for_changes {
            state.features.clear();
        }
        self.watch.moved.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The event `{"event": "step", "params": n}`, as `post("step", n)` queues it.
    fn step(n: usize) -> Value {
        json!({"event": "step", "params": n})
    }

    #[test]
    fn post_while_nobody_is_subscribed_keeps_nothing() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        WATCH.post("step", json!(0));
        let subscriber = WATCH.join();
        assert_eq!(subscriber.from(), 0, "nothing was kept before the join");
    }

    #[test]
    fn posted_events_come_back_in_order_from_the_join() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        WATCH.publish("d-1", 1);
        let subscriber = WATCH.join();
        let from = subscriber.from();
        let stop = AtomicBool::new(false);
        let seen = ("d-1".to_string(), 1);
        WATCH.post("step", json!(1));
        WATCH.post("step", json!(2));
        let first = WATCH.next(&seen, from, &stop, Duration::from_secs(5));
        assert_eq!(first.events, vec![step(1), step(2)]);
        assert_eq!((first.dropped, first.cursor, first.design.as_ref()), (0, from + 2, Some(&seen)));

        WATCH.post("step", json!(3));
        let second = WATCH.next(&seen, first.cursor, &stop, Duration::from_secs(5));
        assert_eq!((second.events, second.dropped, second.cursor), (vec![step(3)], 0, from + 3));
    }

    #[test]
    fn overflow_reports_what_was_dropped_and_keeps_the_newest() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        WATCH.publish("d-1", 1);
        let subscriber = WATCH.join();
        let from = subscriber.from();
        let stop = AtomicBool::new(false);
        let seen = ("d-1".to_string(), 1);
        for n in 0..EVENT_LIMIT + 10 {
            WATCH.post("step", json!(n));
        }
        let got = WATCH.next(&seen, from, &stop, Duration::from_secs(5));
        assert_eq!(got.dropped, 10);
        assert_eq!(got.events.len(), EVENT_LIMIT);
        assert_eq!(got.events.first(), Some(&step(10)));
        assert_eq!(got.events.last(), Some(&step(EVENT_LIMIT + 9)));
        assert_eq!(got.cursor, from + EVENT_LIMIT as u64 + 10);
    }

    #[test]
    fn next_wakes_on_a_post() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        WATCH.publish("d-1", 1);
        let subscriber = WATCH.join();
        let from = subscriber.from();
        let stop = AtomicBool::new(false);
        let seen = ("d-1".to_string(), 1);
        let started = std::time::Instant::now();
        let got = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                WATCH.post("step", json!(7));
            });
            WATCH.next(&seen, from, &stop, Duration::from_secs(10))
        });
        assert_eq!(got.events, vec![step(7)]);
        assert!(started.elapsed() < Duration::from_secs(5), "woke at the post, not at the timeout");
    }

    /// #25222: the features created, changed and deleted between any two kept revisions of one
    /// design, however many revisions lie between them, and `None` where they are not known.
    #[test]
    fn changes_compare_the_kept_features_of_two_revisions() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let d = |r: u64| ("d-1".to_string(), r);
        // Features as (id, component, fingerprint), and as (id, component) where a change names them.
        let kept =
            |features: &[(u64, u64, u64)]| features.iter().map(|&(id, component, fingerprint)| KeptFeature { id, component, fingerprint }).collect();
        let named = |features: &[(u64, u64)]| features.iter().map(|&(id, component)| FeatureRef { id, component }).collect();
        let changes =
            |c: &[(u64, u64)], m: &[(u64, u64)], x: &[(u64, u64)]| FeatureChanges { created: named(c), changed: named(m), deleted: named(x) };
        WATCH.publish_features("d-1", 1, kept(&[(1, 0, 10), (2, 5, 20)]));
        assert!(!WATCH.wants_features("d-1", 1) && WATCH.changes(&d(1), &d(1)).is_none(), "nothing is kept without a subscriber");

        let subscriber = WATCH.join_with(true);
        assert!(subscriber.changes() && WATCH.wants_features("d-1", 1));
        WATCH.publish_features("d-1", 1, kept(&[(1, 0, 10), (2, 5, 20)]));
        assert!(!WATCH.wants_features("d-1", 1), "kept once");
        // Feature 2 changed and 3 was made, both in component 5; then 1, in the root, was deleted.
        WATCH.publish_features("d-1", 2, kept(&[(1, 0, 10), (2, 5, 21), (3, 5, 30)]));
        WATCH.publish_features("d-1", 3, kept(&[(2, 5, 21), (3, 5, 30)]));
        assert_eq!(WATCH.changes(&d(1), &d(2)), Some(changes(&[(3, 5)], &[(2, 5)], &[])));
        assert_eq!(WATCH.changes(&d(2), &d(3)), Some(changes(&[], &[], &[(1, 0)])));
        assert_eq!(WATCH.changes(&d(1), &d(3)), Some(changes(&[(3, 5)], &[(2, 5)], &[(1, 0)])), "two revisions in one line");
        // Undone back to the first revision's features: the line says nothing changed.
        WATCH.publish_features("d-1", 4, kept(&[(1, 0, 10), (2, 5, 20)]));
        assert_eq!(WATCH.changes(&d(1), &d(4)), Some(FeatureChanges::default()));
        assert_eq!(WATCH.changes(&d(1), &("d-2".to_string(), 4)), None, "another design");
        assert_eq!(WATCH.changes(&d(1), &d(9)), None, "a revision published without its features");
        let json = json!({"created": [{"id": 1, "component": 0}], "changed": [{"id": 2, "component": 5}], "deleted": [{"id": 3, "component": 5}]});
        assert_eq!(WATCH.changes(&d(3), &d(4)).map(|c| c.to_json()), Some(json));
        // Feature 2 moved to component 6, and nothing else about it changed: changed, in component 6.
        WATCH.publish_features("d-1", 5, kept(&[(1, 0, 10), (2, 6, 20)]));
        assert_eq!(WATCH.changes(&d(4), &d(5)), Some(changes(&[], &[(2, 6)], &[])));

        for r in 6..6 + FEATURES_LIMIT as u64 {
            WATCH.publish_features("d-1", r, kept(&[(2, 0, r)]));
        }
        assert_eq!(WATCH.changes(&d(1), &d(5 + FEATURES_LIMIT as u64)), None, "fallen out of the kept ones");
        drop(subscriber);
        assert!(!WATCH.wants_features("d-1", 99) && WATCH.changes(&d(6), &d(7)).is_none(), "cleared with the last subscriber");
    }
}
