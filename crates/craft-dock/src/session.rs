//! Layer 3, the session (docs/docking-protocol.md, Session): the handshake that agrees the
//! features, liveness, and the ways a session ends. The desktop has no token: the channel is
//! inherited by the guest process alone.
//!
//! [`Peer`] is one side of a session, host or guest: it numbers and tracks the requests each side
//! sends and answers each it receives once, answers `session.ping` and what cannot be served (an
//! unknown method, bad params, a feature not agreed), matches `core.cancel` and `core.progress` to
//! their requests, gates every message by the version of its feature that was agreed, and ends the
//! session on a protocol error, saying why with `session.error`. It knows no feature: each one's
//! methods and notes come typed through [`Message`], and the fields a feature adds to the
//! handshake stay JSON for that feature to read.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::envelope::{self, Cancel, Envelope, Expired, Failure, Incoming, Note, Outgoing, Progress, Request, Response};
use crate::transport::{MessageSender, Received};
use crate::{Error, Result};

/// The protocol this crate speaks. A host refuses a guest of another (`session.protocol`).
pub const PROTOCOL: u32 = 2;

/// The guest's first message, a request; the host's answer starts the session.
pub const HELLO: &str = "session.hello";
/// The host asks the guest to end; it answers, then exits.
pub const CLOSE: &str = "session.close";
/// Either side asks the other to answer at once.
pub const PING: &str = "session.ping";
/// The guest closes by itself.
pub const GOODBYE: &str = "session.goodbye";
/// What was wrong, for the log; the sender then closes the channel.
pub const ERROR: &str = "session.error";

/// The host refuses a guest of another protocol.
pub const REFUSED_PROTOCOL: &str = "session.protocol";
/// The host refuses a guest whose `core` is missing or of another version.
pub const REFUSED_CORE: &str = "session.core";
/// The host refuses a guest that cannot show itself where the host runs (no `frames` on the
/// desktop).
pub const REFUSED_PRESENTATION: &str = "session.presentation";
/// A request still open when the session ended.
pub const ENDED: &str = "session.ended";

/// Features by name, each at the highest version a side speaks (or, agreed, the lower of the two).
pub type Features = BTreeMap<String, u32>;

/// Feature `core`: the envelope and the session. Required on both sides, at the same version.
pub const CORE: (&str, u32) = ("core", 2);

/// Who an app is: `id` its lowercase identifier (which prefixes its tools), `name` what a person
/// reads, `version` its release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub version: String,
}

impl AppInfo {
    /// The app called `name` at release `version`; its id is the name's letters and digits in
    /// lower case (`"FieldCraft"`: `"fieldcraft"`).
    pub fn new(name: &str, version: &str) -> Self {
        let id = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
        Self { id, name: name.to_owned(), version: version.to_owned() }
    }
}

impl std::fmt::Display for AppInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.name, self.version)
    }
}

/// `session.hello`'s params. `fields` are what the guest's features add (`tool_sets`, `parts`),
/// each read by its own feature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub app: AppInfo,
    pub features: Features,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

/// `session.hello`'s answer: the host, the agreed features, and what the host's features add
/// (`display`, what the guest needs before its first frame).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub app: AppInfo,
    pub features: Features,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

/// Why a guest closed by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The user closed it from inside.
    Closed,
    /// It is about to stop on an error it caught.
    Crashed,
}

/// `session.goodbye`'s params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goodbye {
    pub reason: Reason,
}

/// `session.error`'s params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionError {
    pub message: String,
}

/// How long a guest has to end after `session.close` before the host ends it: a desktop guest
/// is killed, a web guest's `iframe` removed.
pub const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// How long a host waits for a request it cancelled before it settles it as cancelled itself
/// ([`Peer::cancel_within`]): a guest that does not stop cannot hold the host's caller.
pub const CANCEL_GRACE: Duration = Duration::from_secs(5);

/// The params or result `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

/// The features both sides list, each at the lower of the two versions.
pub fn agree(ours: &Features, theirs: &Features) -> Features {
    ours.iter().filter_map(|(name, version)| theirs.get(name).map(|their| (name.clone(), (*version).min(*their)))).collect()
}

/// The host's check of a guest's hello against the features it speaks itself and those it requires
/// (its presentation): the agreed features, or why it refuses the guest.
pub fn accept(hello: &Hello, ours: &Features, required: &[(&str, u32)]) -> std::result::Result<Features, Failure> {
    if hello.protocol != PROTOCOL {
        return Err(Failure::refused(REFUSED_PROTOCOL, format!("the guest speaks protocol {}, this host {PROTOCOL}", hello.protocol)));
    }
    let core = |features: &Features| features.get(CORE.0).copied();
    if core(&hello.features).is_none() || core(&hello.features) != core(ours) {
        return Err(Failure::refused(REFUSED_CORE, format!("the guest speaks core {:?}, this host {:?}", core(&hello.features), core(ours))));
    }
    let agreed = agree(ours, &hello.features);
    if let Some((name, version)) = required.iter().find(|feature| !speaks(&agreed, **feature)) {
        let message = format!("this host shows a guest through feature `{name}` {version}, which the guest does not speak");
        return Err(Failure::refused(REFUSED_PRESENTATION, message));
    }
    Ok(agreed)
}

/// Whether `features` holds `feature` at its version or a later one.
pub fn speaks(features: &Features, feature: (&str, u32)) -> bool {
    features.get(feature.0).is_some_and(|version| *version >= feature.1)
}

/// A sender of one feature's notes for another thread (a guest's GPU waiter, which sends each frame
/// once the GPU has drawn it), gated as [`Peer::note`] is: nothing goes once the session has ended,
/// nor a note of a feature not agreed.
pub struct NoteSender<S> {
    tx: S,
    agreed: Features,
    gate: Arc<Mutex<bool>>,
}

impl<S: MessageSender> NoteSender<S> {
    /// Send `note`, when the session runs and its feature was agreed. Returns whether it was sent.
    pub fn note<N: Message>(&mut self, note: &N) -> Result<bool> {
        if !speaks(&self.agreed, note.requires()) {
            return Ok(false);
        }
        let envelope = Envelope::Note(Note { note: note.name().to_owned(), params: note.params()? });
        // Held while sending: the session closes it only between notes.
        let gate = self.gate.lock().map_err(|_| Error("the session's gate was poisoned".into()))?;
        if !*gate {
            return Ok(false);
        }
        self.tx.send(&envelope, Vec::new())?;
        drop(gate);
        Ok(true)
    }
}

impl<S: MessageSender + Clone, K> Peer<S, K> {
    /// A [`NoteSender`] on this session's channel, once it runs.
    pub fn note_sender(&self) -> Option<NoteSender<S>> {
        let agreed = self.agreed.clone()?;
        Some(NoteSender { tx: self.tx.clone(), agreed, gate: self.gate.clone() })
    }
}

/// The failure of a request left open when the session ended for `reason`.
pub fn ended(reason: &str) -> Failure {
    Failure::new(envelope::Class::Unavailable, ENDED, format!("the session ended before the answer: {reason}"))
}

/// Why a received method or note could not be read.
#[derive(Debug, PartialEq)]
pub enum Decode {
    /// No method or note of that name.
    Unknown,
    /// Its params are not what the method or note takes.
    BadParams(String),
}

/// One side's methods or notes of the features, each by its name, the feature and version it
/// belongs to, and its params.
pub trait Message: Sized {
    /// Whether `name` is one of these messages.
    fn knows(name: &str) -> bool;
    /// Read `name` with its params.
    fn decode(name: &str, params: Value) -> std::result::Result<Self, Decode>;
    /// The name on the wire.
    fn name(&self) -> &'static str;
    /// The feature, at the version that has this message.
    fn requires(&self) -> (&'static str, u32);
    /// The params as they travel.
    fn params(&self) -> Result<Value>;
}

/// What a [`Peer`] hands its side after reading a message; what the session answers itself
/// (`session.ping`, a method it cannot serve) is not handed on.
#[derive(Debug)]
pub enum Inbound<R, N, K, H> {
    /// The guest's `session.hello` (a host before the session): answer it with [`Peer::agree`] or
    /// [`Peer::refuse`].
    Hello { req: u64, hello: Hello },
    /// A request of an agreed feature, to answer once with [`Peer::answer`].
    Request { req: u64, request: R },
    /// The answer to a request this side sent. `cancelled`: this side had cancelled it.
    Response { req: u64, kind: K, cancelled: bool, outcome: std::result::Result<Value, Failure> },
    /// A note of an agreed feature, and the handles that came beside it.
    Note(N, Vec<H>),
    /// The other side no longer wants the answer to open request `req`; it still gets one.
    Cancel(u64),
    /// Progress on an open request this side sent.
    Progress(Progress),
    /// The host asks the guest to end: answer `req` once the work is kept, then exit.
    Close { req: u64 },
    /// The session is over: `reason`, and the requests it left unanswered, each to fail with
    /// [`ended`].
    Ended { reason: String, unanswered: Vec<(u64, K)> },
}

/// One side of a session.
pub struct Peer<S, K> {
    tx: S,
    /// The features both sides speak, once agreed.
    agreed: Option<Features>,
    ended: bool,
    /// Open while the session runs: a [`NoteSender`] sends only while it holds it open, so none
    /// sends once it is closed.
    gate: Arc<Mutex<bool>>,
    outgoing: Outgoing<K>,
    incoming: Incoming,
    /// When `core.progress` was last sent about each request this side works on.
    progress_sent: HashMap<u64, Instant>,
}

/// The shortest time between two `core.progress` notes about one request.
const PROGRESS_EVERY: Duration = Duration::from_millis(1000 / envelope::PROGRESS_PER_SECOND as u64);

impl<S: MessageSender, K> Peer<S, K> {
    /// A host's side, waiting for the guest's `session.hello`.
    pub fn awaiting_hello(tx: S) -> Self {
        Self {
            tx,
            agreed: None,
            ended: false,
            gate: Arc::new(Mutex::new(false)),
            outgoing: Outgoing::default(),
            incoming: Incoming::default(),
            progress_sent: HashMap::new(),
        }
    }

    /// A guest's side: say `hello`, remembered as `kind`, and wait for the host's answer, which
    /// `next` delivers. Returns the side, agreed, and the host's welcome; or why the host refused it
    /// or the handshake broke.
    pub fn hello<H>(tx: S, kind: K, hello: &Hello, mut next: impl FnMut() -> Option<Received<Envelope, H>>) -> Result<(Self, Welcome)> {
        let mut peer = Self::awaiting_hello(tx);
        let params = serde_json::to_value(hello).map_err(|e| Error(format!("session.hello did not write: {e}")))?;
        let request = peer.outgoing.request(kind, HELLO, params, None);
        let req = request.req;
        peer.tx.send(&Envelope::Request(request), Vec::new())?;
        // The host sends nothing before its answer.
        let outcome = match next() {
            Some(Received::Message(Envelope::Response(Response { res, outcome }), _)) if res == req => outcome,
            Some(Received::Message(..)) => {
                let _ = peer.protocol_error::<(), (), H>("a message before the answer to session.hello");
                return Err(Error("the host sent something before it answered session.hello".into()));
            }
            Some(Received::Malformed(reason) | Received::Closed(reason)) => return Err(Error(format!("the host is gone: {reason}"))),
            None => return Err(Error("the channel's reader stopped".into())),
        };
        peer.outgoing.answered(req);
        let welcome = outcome.map_err(|failure| Error(format!("the host refused this guest: {failure}")))?;
        let welcome: Welcome = serde_json::from_value(welcome).map_err(|e| Error(format!("the host's answer to session.hello: {e}")))?;
        peer.agreed = Some(welcome.features.clone());
        peer.set_gate(true);
        Ok((peer, welcome))
    }

    /// Whether the session agreed `feature` at its version or a later one.
    pub fn speaks(&self, feature: (&str, u32)) -> bool {
        self.agreed.as_ref().is_some_and(|agreed| speaks(agreed, feature))
    }

    /// Whether the session runs: agreed and not ended.
    pub fn is_running(&self) -> bool {
        self.agreed.is_some() && !self.ended
    }

    /// Whether the other side's request `req` waits for this side's answer.
    pub fn awaits(&self, req: u64) -> bool {
        self.incoming.is_open(req)
    }

    /// Read what the transport delivered.
    pub fn receive<R: Message, N: Message, H>(&mut self, received: Received<Envelope, H>) -> Option<Inbound<R, N, K, H>> {
        if self.ended {
            return None;
        }
        let (envelope, handles) = match received {
            Received::Message(envelope, handles) => (envelope, handles),
            Received::Malformed(reason) => return Some(self.protocol_error(&reason)),
            Received::Closed(_) => return Some(self.end("the other side closed its end of the channel")),
        };
        if self.agreed.is_none() {
            return Some(self.before_hello(envelope));
        }
        match envelope {
            Envelope::Request(Request { req, method, params, .. }) => {
                if !self.incoming.arrived(req) {
                    return Some(self.protocol_error(&format!("request {req} arrived while one of that id is open")));
                }
                match method.as_str() {
                    HELLO => Some(self.protocol_error("session.hello came twice")),
                    PING => self.answer_or_end(req, Ok(serde_json::json!({}))),
                    CLOSE => Some(Inbound::Close { req }),
                    _ => match R::decode(&method, params) {
                        Ok(request) if !self.speaks(request.requires()) => {
                            let (feature, _) = request.requires();
                            self.answer_or_end(req, Err(Failure::not_agreed(&method, feature)))
                        }
                        Ok(request) => Some(Inbound::Request { req, request }),
                        Err(Decode::Unknown) => self.answer_or_end(req, Err(Failure::unknown_method(&method))),
                        Err(Decode::BadParams(e)) => self.answer_or_end(req, Err(Failure::bad_params(&method, e))),
                    },
                }
            }
            Envelope::Response(Response { res, outcome }) => match self.outgoing.answered(res) {
                // A request failed by its deadline: its late answer goes to nobody.
                Some(answered) if answered.settled => None,
                Some(answered) => Some(Inbound::Response { req: res, kind: answered.kind, cancelled: answered.cancelled, outcome }),
                None => Some(self.protocol_error(&format!("an answer to request {res}, which is not open"))),
            },
            Envelope::Note(Note { note, params }) => self.note_in(&note, params, handles),
        }
    }

    fn note_in<R, N: Message, H>(&mut self, note: &str, params: Value, handles: Vec<H>) -> Option<Inbound<R, N, K, H>> {
        let bad = |e: serde_json::Error| format!("{note}: {e}");
        match note {
            envelope::CANCEL => match serde_json::from_value::<Cancel>(params) {
                // A cancel that crossed the answer names a request no longer open.
                Ok(Cancel { req }) => self.incoming.is_open(req).then_some(Inbound::Cancel(req)),
                Err(e) => Some(self.protocol_error(&bad(e))),
            },
            envelope::PROGRESS => match serde_json::from_value::<Progress>(params) {
                Ok(progress) => self.outgoing.is_open(progress.req).then_some(Inbound::Progress(progress)),
                Err(e) => Some(self.protocol_error(&bad(e))),
            },
            GOODBYE => match serde_json::from_value::<Goodbye>(params) {
                Ok(Goodbye { reason: Reason::Closed }) => Some(self.end("it closed by itself")),
                Ok(Goodbye { reason: Reason::Crashed }) => Some(self.end("it stopped on an error")),
                Err(e) => Some(self.protocol_error(&bad(e))),
            },
            ERROR => match serde_json::from_value::<SessionError>(params) {
                Ok(SessionError { message }) => Some(self.end(&format!("the other side ended the session: {message}"))),
                Err(e) => Some(self.protocol_error(&bad(e))),
            },
            _ => match N::decode(note, params) {
                Ok(decoded) if !self.speaks(decoded.requires()) => {
                    let (feature, version) = decoded.requires();
                    Some(self.protocol_error(&format!("note {note} of feature `{feature}` {version}, which was not agreed")))
                }
                Ok(decoded) => Some(Inbound::Note(decoded, handles)),
                Err(Decode::Unknown) => Some(self.protocol_error(&format!("note `{note}`, which this side does not know"))),
                Err(Decode::BadParams(e)) => Some(self.protocol_error(&format!("{note}: {e}"))),
            },
        }
    }

    /// Before the session: only the guest's `session.hello` (a guest's side is agreed from the
    /// start).
    fn before_hello<R, N, H>(&mut self, envelope: Envelope) -> Inbound<R, N, K, H> {
        match envelope {
            Envelope::Request(Request { req, method, params, .. }) if method == HELLO => {
                self.incoming.arrived(req);
                match serde_json::from_value::<Hello>(params) {
                    Ok(hello) => Inbound::Hello { req, hello },
                    Err(e) => self.refuse(req, Failure::bad_params(HELLO, e)),
                }
            }
            _ => self.protocol_error("a message before session.hello"),
        }
    }

    /// Start the session: answer the guest's hello `req` with `welcome`, the features `agreed`.
    pub fn agree(&mut self, req: u64, agreed: Features, welcome: &Welcome) -> Result<()> {
        let welcome = serde_json::to_value(welcome).map_err(|e| Error(format!("the welcome did not write: {e}")))?;
        self.agreed = Some(agreed);
        self.set_gate(true);
        self.answer(req, Ok(welcome)).map(|_| ())
    }

    /// Refuse the guest's hello `req` with `failure`, which ends the session.
    pub fn refuse<R, N, H>(&mut self, req: u64, failure: Failure) -> Inbound<R, N, K, H> {
        let reason = format!("refused at session.hello: {failure}");
        if self.incoming.answer(req)
            && let Err(e) = self.tx.send(&Envelope::response(req, Err(failure)), Vec::new())
        {
            log::info!("the refusal was not sent: {e}");
        }
        self.end(&reason)
    }

    /// Answer the other side's open request `req`, once. Returns whether it was open, and so
    /// answered now.
    pub fn answer(&mut self, req: u64, outcome: std::result::Result<Value, Failure>) -> Result<bool> {
        if self.ended || !self.incoming.answer(req) {
            return Ok(false);
        }
        self.progress_sent.remove(&req);
        self.tx.send(&Envelope::response(req, outcome), Vec::new())?;
        Ok(true)
    }

    /// [`Peer::answer`] a request the session serves itself; a failed send ends the session.
    fn answer_or_end<R, N, H>(&mut self, req: u64, outcome: std::result::Result<Value, Failure>) -> Option<Inbound<R, N, K, H>> {
        match self.answer(req, outcome) {
            Ok(_) => None,
            Err(e) => Some(self.end(&format!("the other side stopped listening ({e})"))),
        }
    }

    /// Send `request` of an agreed feature, remembered as `kind` until its answer. `timeout`: how
    /// long this side waits; past it the request fails ([`Peer::expire`]).
    pub fn request<R: Message>(&mut self, kind: K, request: &R, timeout: Option<Duration>) -> Result<u64> {
        let (feature, version) = request.requires();
        if !self.speaks((feature, version)) {
            return Err(Error(format!("{}: feature `{feature}` {version} was not agreed", request.name())));
        }
        self.request_raw(kind, request.name(), request.params()?, timeout)
    }

    /// Send the session's own `session.close` or `session.ping`.
    pub fn session_request(&mut self, kind: K, method: &str, timeout: Option<Duration>) -> Result<u64> {
        self.request_raw(kind, method, serde_json::json!({}), timeout)
    }

    fn request_raw(&mut self, kind: K, method: &str, params: Value, timeout: Option<Duration>) -> Result<u64> {
        if !self.is_running() {
            return Err(Error("the session is not running".into()));
        }
        let request = self.outgoing.request(kind, method, params, timeout);
        let req = request.req;
        // A request that did not go is not open: nothing will answer it, so nothing fails it later.
        if let Err(e) = self.tx.send(&Envelope::Request(request), Vec::new()) {
            self.outgoing.answered(req);
            return Err(e.into());
        }
        Ok(req)
    }

    /// Send `note` with `handles` beside it, when its feature was agreed at its version. Returns
    /// whether it was sent.
    pub fn note<N: Message>(&mut self, note: &N, handles: Vec<S::Handle>) -> Result<bool> {
        if !self.is_running() || !self.speaks(note.requires()) {
            return Ok(false);
        }
        let envelope = Envelope::Note(Note { note: note.name().to_owned(), params: note.params()? });
        self.tx.send(&envelope, handles)?;
        Ok(true)
    }

    /// Ask the other side to stop working on open request `req` (`core.cancel`). Returns whether it
    /// was sent; its answer still comes, marked cancelled.
    pub fn cancel(&mut self, req: u64) -> Result<bool> {
        if self.ended || !self.outgoing.cancel(req) {
            return Ok(false);
        }
        self.send_core(envelope::CANCEL, &Cancel { req })?;
        Ok(true)
    }

    /// [`Peer::cancel`], giving the other side `grace` to stop: past it the request fails as
    /// cancelled ([`Peer::expire`]) and its late answer goes to nobody.
    pub fn cancel_within(&mut self, req: u64, grace: Duration) -> Result<bool> {
        if self.ended || !self.outgoing.cancel_within(req, grace) {
            return Ok(false);
        }
        self.send_core(envelope::CANCEL, &Cancel { req })?;
        Ok(true)
    }

    /// Say how far this side is with the other side's open request `progress.req`
    /// (`core.progress`), at most [`envelope::PROGRESS_PER_SECOND`] times a second for one request.
    /// Returns whether it was sent: one sooner than that is not, and the caller sends its newest
    /// again later.
    pub fn progress(&mut self, progress: &Progress) -> Result<bool> {
        if self.ended || !self.incoming.is_open(progress.req) {
            return Ok(false);
        }
        let now = Instant::now();
        if self.progress_sent.get(&progress.req).is_some_and(|at| now < *at + PROGRESS_EVERY) {
            return Ok(false);
        }
        self.send_core(envelope::PROGRESS, progress)?;
        self.progress_sent.insert(progress.req, now);
        Ok(true)
    }

    fn send_core<T: Serialize>(&mut self, name: &str, params: &T) -> Result<()> {
        let params = serde_json::to_value(params).map_err(|e| Error(format!("{name} did not write: {e}")))?;
        self.tx.send(&Envelope::note(name, params), Vec::new())?;
        Ok(())
    }

    /// Open or close the gate of this session's [`NoteSender`]s; closing waits for a note they are
    /// sending.
    fn set_gate(&self, open: bool) {
        match self.gate.lock() {
            Ok(mut gate) => *gate = open,
            Err(poisoned) => *poisoned.into_inner() = open,
        }
    }

    /// The requests past their deadline at `now`, each cancelled on the other side and handed back
    /// with its `Timeout` failure.
    pub fn expire(&mut self, now: Instant) -> Vec<Expired<K>>
    where
        K: Clone,
    {
        let expired = self.outgoing.expired(now);
        // One cancelled with a grace was told to stop already.
        for gone in expired.iter().filter(|gone| !gone.cancelled) {
            if let Err(e) = self.send_core(envelope::CANCEL, &Cancel { req: gone.req }) {
                log::info!("request {} timed out, and its cancel was not sent: {e}", gone.req);
            }
        }
        expired
    }

    /// The guest closes by itself (`session.goodbye`), which ends the session.
    pub fn goodbye(&mut self, reason: Reason) {
        let running = self.is_running();
        self.set_gate(false);
        if running && let Err(e) = self.send_core(GOODBYE, &Goodbye { reason }) {
            log::info!("session.goodbye was not sent: {e}");
        }
        self.ended = true;
    }

    /// The other side broke the protocol: say what was wrong (`session.error`) and end.
    pub fn protocol_error<R, N, H>(&mut self, reason: &str) -> Inbound<R, N, K, H> {
        // No note from another thread follows the error.
        self.set_gate(false);
        if !self.ended
            && let Err(e) = self.send_core(ERROR, &SessionError { message: reason.to_owned() })
        {
            log::info!("session.error was not sent: {e}");
        }
        self.end(&format!("the other side broke the protocol: {reason}"))
    }

    /// End the session for `reason`: every request still open is handed back unanswered.
    pub fn end<R, N, H>(&mut self, reason: &str) -> Inbound<R, N, K, H> {
        self.ended = true;
        self.set_gate(false);
        Inbound::Ended { reason: reason.to_owned(), unanswered: self.outgoing.drain() }
    }
}

/// `params` as they travel.
pub(crate) fn params_of<T: Serialize>(params: &T) -> Result<Value> {
    serde_json::to_value(params).map_err(|e| crate::Error(format!("a message did not write: {e}")))
}

/// The methods or notes one side sends of one feature or more: each variant's name, the feature and
/// version that has it, and its params; for a method, also its result's type (read in the
/// document's test). It implements [`Message`].
macro_rules! messages {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $wire:literal ($feature:expr) => $variant:ident($params:ty) $(-> $result:ty)?,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub enum $name {
            $($(#[$vmeta])* $variant($params),)*
        }

        impl $crate::session::Message for $name {
            fn knows(name: &str) -> bool {
                [$($wire),*].contains(&name)
            }

            fn decode(name: &str, params: serde_json::Value) -> std::result::Result<Self, $crate::session::Decode> {
                match name {
                    $($wire => serde_json::from_value(params).map(Self::$variant).map_err(|e| $crate::session::Decode::BadParams(e.to_string())),)*
                    // A list with no messages reads nothing of the params.
                    _ => {
                        drop(params);
                        Err($crate::session::Decode::Unknown)
                    }
                }
            }

            fn name(&self) -> &'static str {
                match *self { $(Self::$variant(_) => $wire,)* }
            }

            fn requires(&self) -> (&'static str, u32) {
                match *self { $(Self::$variant(_) => $feature,)* }
            }

            fn params(&self) -> $crate::Result<serde_json::Value> {
                match *self { $(Self::$variant(ref params) => $crate::session::params_of(params),)* }
            }
        }

        #[cfg(test)]
        impl $name {
            /// The result of `method` read as its type and written again: what a side that answers
            /// it sends. `None` for no such method.
            #[allow(dead_code, reason = "a list of notes has no results")]
            pub(crate) fn result_again(method: &str, result: serde_json::Value) -> Option<std::result::Result<serde_json::Value, String>> {
                match method {
                    $($($wire => Some(
                        serde_json::from_value::<$result>(result)
                            .map_err(|e| e.to_string())
                            .and_then(|typed| serde_json::to_value(typed).map_err(|e| e.to_string())),
                    ),)?)*
                    _ => {
                        drop(result);
                        None
                    }
                }
            }
        }
    };
}

/// One side's methods or notes of several features joined into one, each feature's list a
/// [`messages!`] of its own module: a name goes to the list that has it.
macro_rules! compose {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $variant:ident($list:ty),)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub enum $name {
            $($(#[$vmeta])* $variant($list),)*
        }

        impl $crate::session::Message for $name {
            fn knows(name: &str) -> bool {
                false $(|| <$list as $crate::session::Message>::knows(name))*
            }

            fn decode(name: &str, params: serde_json::Value) -> std::result::Result<Self, $crate::session::Decode> {
                // The one list that has the name reads the params.
                $(if <$list as $crate::session::Message>::knows(name) {
                    return <$list as $crate::session::Message>::decode(name, params).map(Self::$variant);
                })*
                drop(params);
                Err($crate::session::Decode::Unknown)
            }

            fn name(&self) -> &'static str {
                match self { $(Self::$variant(message) => $crate::session::Message::name(message),)* }
            }

            fn requires(&self) -> (&'static str, u32) {
                match self { $(Self::$variant(message) => $crate::session::Message::requires(message),)* }
            }

            fn params(&self) -> $crate::Result<serde_json::Value> {
                match self { $(Self::$variant(message) => $crate::session::Message::params(message),)* }
            }
        }

        #[cfg(test)]
        impl $name {
            /// The result of `method` read as its type and written again, by the list that has it.
            #[allow(dead_code, reason = "a list of notes has no results")]
            pub(crate) fn result_again(method: &str, result: serde_json::Value) -> Option<std::result::Result<serde_json::Value, String>> {
                None$(.or_else(|| <$list>::result_again(method, result.clone())))*
            }
        }
    };
}

pub(crate) use {compose, messages};

#[cfg(test)]
mod tests {
    use super::*;

    fn features(list: &[(&str, u32)]) -> Features {
        list.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect()
    }

    fn hello(protocol: u32, list: &[(&str, u32)]) -> Hello {
        let app = AppInfo { id: "fieldcraft".into(), name: "FieldCraft".into(), version: "0.10.1".into() };
        Hello { protocol, app, features: features(list), fields: Map::new() }
    }

    /// Each feature both list, at the lower version; one only one side lists is off.
    #[test]
    fn the_agreed_features_are_the_common_ones_at_the_lower_version() {
        let ours = features(&[("core", 2), ("document", 2), ("view", 1), ("look", 1)]);
        let agreed = accept(&hello(2, &[("core", 2), ("document", 1), ("view", 3), ("undock", 1)]), &ours, &[]).expect("accepted");
        assert_eq!(agreed, features(&[("core", 2), ("document", 1), ("view", 1)]));
    }

    /// Another protocol, a `core` missing or of another version, or a required feature missing is
    /// refused with its code.
    #[test]
    fn another_protocol_or_core_or_presentation_is_refused() {
        let ours = features(&[("core", 2), ("frames", 1)]);
        let code = |hello: Hello| accept(&hello, &ours, &[("frames", 1)]).map_err(|f| f.code);
        assert_eq!(code(hello(1, &[("core", 2)])), Err(REFUSED_PROTOCOL.to_owned()));
        assert_eq!(code(hello(2, &[])), Err(REFUSED_CORE.to_owned()));
        assert_eq!(code(hello(2, &[("core", 3)])), Err(REFUSED_CORE.to_owned()));
        assert_eq!(code(hello(2, &[("core", 2)])), Err(REFUSED_PRESENTATION.to_owned()));
    }

    /// A sender whose channel has failed.
    struct Broken;

    impl MessageSender for Broken {
        type Handle = std::convert::Infallible;

        fn send<M: Serialize>(&mut self, _: &M, _: Vec<Self::Handle>) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    /// A request whose send fails is refused to its caller once, and is not left open for the
    /// session's end to fail it again.
    #[test]
    fn a_request_that_did_not_go_is_answered_once() {
        let mut peer: Peer<Broken, char> = Peer::awaiting_hello(Broken);
        peer.agreed = Some(features(&[("core", 2)]));
        assert!(peer.session_request('p', PING, None).is_err());
        let Inbound::<(), (), char, ()>::Ended { unanswered, .. } = peer.end("gone") else { panic!("the session ends") };
        assert!(unanswered.is_empty(), "the request that did not go is not answered again: {unanswered:?}");
    }

    /// A feature's handshake fields travel beside the session's, untouched by it.
    #[test]
    fn a_features_hello_fields_pass_through() {
        let text = r#"{"protocol":2,"app":{"id":"a","name":"A","version":"1"},"features":{"core":2},"parts":[{"role":"Ribbon","name":"x"}]}"#;
        let hello: Hello = serde_json::from_str(text).expect("a hello");
        assert_eq!(hello.fields.get("parts"), Some(&serde_json::json!([{"role": "Ribbon", "name": "x"}])));
        assert_eq!(serde_json::to_value(&hello).expect("writes"), serde_json::from_str::<Value>(text).expect("json"));
    }
}
