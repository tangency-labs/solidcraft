//! Layer 2, the envelope (docs/docking-protocol.md, Envelope): every message is a request, its
//! response, or a note. Requests carry an id their sender chose, rising from 1 on each side, and
//! get exactly one response: a result or a [`Failure`]. Either side may cancel a request it sent
//! (`core.cancel`) or report progress on one it works on (`core.progress`).
//!
//! The envelope knows nothing of the methods and notes above it: their params travel as JSON and
//! each feature reads its own.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

// `std`'s `Instant` has no clock in the browser's wasm; this one reads `performance.now()` there.
use web_time::Instant;

use serde::de::{self, Deserializer};
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A request: `method` with `params`, answered by one [`Response`] with the same id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub req: u64,
    pub method: String,
    pub params: Value,
    /// How long the sender waits for the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
}

/// The answer to request `res`.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub res: u64,
    pub outcome: Result<Value, Failure>,
}

/// A message that asks for nothing back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub note: String,
    pub params: Value,
}

/// One message on the channel.
#[derive(Clone, Debug, PartialEq)]
pub enum Envelope {
    Request(Request),
    Response(Response),
    Note(Note),
}

impl Envelope {
    pub fn note(name: &str, params: Value) -> Self {
        Envelope::Note(Note { note: name.to_owned(), params })
    }

    pub fn response(res: u64, outcome: Result<Value, Failure>) -> Self {
        Envelope::Response(Response { res, outcome })
    }
}

impl Serialize for Envelope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Envelope::Request(request) => request.serialize(serializer),
            Envelope::Note(note) => note.serialize(serializer),
            Envelope::Response(Response { res, outcome }) => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("res", res)?;
                match outcome {
                    Ok(result) => map.serialize_entry("result", result)?,
                    Err(failure) => map.serialize_entry("error", failure)?,
                }
                map.end()
            }
        }
    }
}

/// Every field any kind may have; which kind it is follows from which id or name is present.
#[derive(Deserialize)]
struct Fields {
    req: Option<u64>,
    method: Option<String>,
    /// Absent and `null` differ for `result` (a command may answer `null`), so each is read as
    /// present-with-a-value.
    #[serde(default, deserialize_with = "present")]
    params: Option<Value>,
    timeout_ms: Option<u32>,
    res: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    result: Option<Value>,
    error: Option<Failure>,
    note: Option<String>,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl<'de> Deserialize<'de> for Envelope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let f = Fields::deserialize(deserializer)?;
        let params = || f.params.clone().unwrap_or(Value::Null);
        match (f.req, f.res, &f.note) {
            (Some(req), None, None) => {
                let method = f.method.clone().ok_or_else(|| de::Error::missing_field("method"))?;
                Ok(Envelope::Request(Request { req, method, params: params(), timeout_ms: f.timeout_ms }))
            }
            (None, Some(res), None) => match (f.result, f.error) {
                (Some(result), None) => Ok(Envelope::response(res, Ok(result))),
                (None, Some(failure)) => Ok(Envelope::response(res, Err(failure))),
                _ => Err(de::Error::custom("a response has exactly one of `result` and `error`")),
            },
            (None, None, Some(note)) => Ok(Envelope::note(note, params())),
            _ => Err(de::Error::custom("a message has exactly one of `req`, `res` and `note`")),
        }
    }
}

/// What kind of failure a [`Failure`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Class {
    /// Understood and declined: bad parameters, a state that does not allow it.
    Refused,
    /// The side cannot do it now or at all: a feature not agreed, a command it does not have.
    Unavailable,
    /// Stopped by `core.cancel`.
    Cancelled,
    /// Not answered within `timeout_ms`.
    Timeout,
    /// A bug on the side that answers.
    Defect,
}

/// Why a request was not done: `code` for programs, `message` for a person, `remedy` what the user
/// can do about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub class: Class,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

impl Failure {
    pub fn new(class: Class, code: &str, message: impl Into<String>) -> Self {
        Self { class, code: code.to_owned(), message: message.into(), remedy: None }
    }

    pub fn refused(code: &str, message: impl Into<String>) -> Self {
        Self::new(Class::Refused, code, message)
    }

    /// An answer that did not write: a bug of the side that answers.
    pub fn unwritable(e: serde_json::Error) -> Self {
        Self::new(Class::Defect, UNWRITABLE, format!("the answer did not write: {e}"))
    }

    pub fn unknown_method(method: &str) -> Self {
        Self::new(Class::Unavailable, UNKNOWN_METHOD, format!("no method `{method}`"))
    }

    pub fn bad_params(method: &str, error: impl fmt::Display) -> Self {
        Self::new(Class::Refused, BAD_PARAMS, format!("{method}: {error}"))
    }

    pub fn not_agreed(method: &str, feature: &str) -> Self {
        Self::new(Class::Unavailable, NOT_AGREED, format!("{method}: feature `{feature}` was not agreed"))
    }

    pub fn cancelled() -> Self {
        Self::new(Class::Cancelled, CANCELLED, "cancelled")
    }

    pub fn timeout(method: &str, after: Duration) -> Self {
        Self::new(Class::Timeout, TIMEOUT, format!("{method}: no answer within {} ms", after.as_millis()))
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(remedy) = &self.remedy {
            write!(f, " ({remedy})")?;
        }
        Ok(())
    }
}

/// The protocol's own failure codes.
pub const UNKNOWN_METHOD: &str = "core.unknown_method";
pub const BAD_PARAMS: &str = "core.bad_params";
pub const TIMEOUT: &str = "core.timeout";
pub const CANCELLED: &str = "core.cancelled";
pub const NOT_AGREED: &str = "core.not_agreed";
/// An answer that did not write (a `Defect` of the side that answers).
pub const UNWRITABLE: &str = "core.unwritable";

/// `core.cancel`: stop working on request `req`. Sent by the side that sent the request; the
/// receiver still answers it once, with its result or a `Cancelled` failure.
pub const CANCEL: &str = "core.cancel";
/// `core.progress`: how far the work on request `req` is. Sent by the side working on it, at
/// most [`PROGRESS_PER_SECOND`] times a second.
pub const PROGRESS: &str = "core.progress";

/// The most `core.progress` notes a side sends a second about one request.
pub const PROGRESS_PER_SECOND: u32 = 10;

/// `core.cancel`'s params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancel {
    pub req: u64,
}

/// `core.progress`'s params: how far the work on request `req` is, in the request's own unit;
/// without `total` its size is unknown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub req: u64,
    pub done: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A request this side sent and has no answer to yet.
#[derive(Clone, Debug)]
struct Open<K> {
    kind: K,
    method: String,
    /// Past it the request has failed, and the other side is told to stop.
    deadline: Option<(Instant, Duration)>,
    /// This side sent `core.cancel` for it: its answer is still awaited, and expected.
    cancelled: bool,
    /// Cancelled with a grace: past it the request is settled as cancelled, stopped or not.
    grace: Option<(Instant, Duration)>,
    /// It failed by its deadline already: its answer, which still comes, goes to nobody.
    settled: bool,
}

/// The requests this side sent: their ids, rising from 1, and what each was, by a `kind` its
/// caller chooses, so an answer can be handed to whatever asked.
#[derive(Debug)]
pub struct Outgoing<K> {
    last: u64,
    open: HashMap<u64, Open<K>>,
}

impl<K> Default for Outgoing<K> {
    fn default() -> Self {
        Self { last: 0, open: HashMap::new() }
    }
}

/// A request that ended without an answer, by its deadline or its cancel's grace: the caller
/// treats it as failed with `failure`, and sends `core.cancel` for it unless it did already.
#[derive(Debug)]
pub struct Expired<K> {
    pub req: u64,
    pub kind: K,
    pub failure: Failure,
    /// This side had sent `core.cancel` for it already.
    pub cancelled: bool,
}

/// The answer to an open request: what it was, whether this side had cancelled it, and whether it
/// had failed already by its deadline (its answer is then for nobody).
#[derive(Debug, PartialEq, Eq)]
pub struct Answered<K> {
    pub kind: K,
    pub cancelled: bool,
    pub settled: bool,
}

impl<K> Outgoing<K> {
    /// A new request of `method`, recorded as open until its answer. `timeout`: how long this side
    /// waits ([`Outgoing::expired`]).
    pub fn request(&mut self, kind: K, method: &str, params: Value, timeout: Option<Duration>) -> Request {
        self.last += 1;
        let req = self.last;
        let timeout_ms = timeout.map(|after| u32::try_from(after.as_millis()).unwrap_or(u32::MAX));
        let deadline = timeout.map(|after| (Instant::now() + after, after));
        self.open.insert(req, Open { kind, method: method.to_owned(), deadline, cancelled: false, grace: None, settled: false });
        Request { req, method: method.to_owned(), params, timeout_ms }
    }

    /// The next id, for a request the session sends and tracks itself (`session.ping`,
    /// `session.renew`): ids stay unique among all of this side's open requests.
    pub fn reserve(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// The answer to `res` came: what that request was. `None`: no such request is open, a
    /// protocol error.
    pub fn answered(&mut self, res: u64) -> Option<Answered<K>> {
        self.open.remove(&res).map(|open| Answered { kind: open.kind, cancelled: open.cancelled, settled: open.settled })
    }

    /// Whether request `req` is still waiting for its answer.
    pub fn is_open(&self, req: u64) -> bool {
        self.open.contains_key(&req)
    }

    /// Mark open request `req` cancelled by this side. Returns whether it was open and not
    /// cancelled already: only then is `core.cancel` sent.
    pub fn cancel(&mut self, req: u64) -> bool {
        self.open.get_mut(&req).is_some_and(|open| !std::mem::replace(&mut open.cancelled, true))
    }

    /// [`Outgoing::cancel`], giving the other side `grace` to stop: past it the request is settled
    /// as cancelled ([`Outgoing::expired`]), and its answer goes to nobody.
    pub fn cancel_within(&mut self, req: u64, grace: Duration) -> bool {
        let Some(open) = self.open.get_mut(&req) else { return false };
        if open.grace.is_none() && !open.settled {
            open.grace = Some((Instant::now() + grace, grace));
        }
        !std::mem::replace(&mut open.cancelled, true)
    }

    /// The earliest moment [`Outgoing::expired`] has something to settle: a request's deadline or
    /// a cancelled request's grace.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.open.values().filter(|open| !open.settled).flat_map(|open| [open.deadline, open.grace]).flatten().map(|(at, _)| at).min()
    }

    /// The requests whose deadline has passed at `now`, each with its `Timeout` failure, and those
    /// cancelled whose grace has passed, each as cancelled. Each stays open, cancelled and settled:
    /// the other side still answers it once, and that answer goes to nobody.
    pub fn expired(&mut self, now: Instant) -> Vec<Expired<K>>
    where
        K: Clone,
    {
        let mut expired: Vec<Expired<K>> = self
            .open
            .iter_mut()
            .filter_map(|(req, open)| {
                if open.settled {
                    return None;
                }
                let failure = match (open.grace, open.deadline) {
                    (Some((at, grace)), _) if now >= at => Failure::new(
                        Class::Cancelled,
                        CANCELLED,
                        format!("{}: not stopped within {} ms of its cancel", open.method, grace.as_millis()),
                    ),
                    (_, Some((at, after))) if now >= at => Failure::timeout(&open.method, after),
                    _ => return None,
                };
                let cancelled = std::mem::replace(&mut open.cancelled, true);
                open.settled = true;
                Some(Expired { req: *req, kind: open.kind.clone(), failure, cancelled })
            })
            .collect();
        expired.sort_by_key(|expired| expired.req);
        expired
    }

    /// Forget every open request (the session ended), returning those not settled yet, oldest
    /// first.
    pub fn drain(&mut self) -> Vec<(u64, K)> {
        let mut open: Vec<(u64, K)> = self.open.drain().filter(|(_, open)| !open.settled).map(|(req, open)| (req, open.kind)).collect();
        open.sort_by_key(|(req, _)| *req);
        open
    }
}

/// The requests the other side sent this side and has no answer to yet: each is answered exactly
/// once, and a `core.cancel` names one of them or is late.
#[derive(Debug, Default)]
pub struct Incoming {
    open: std::collections::HashSet<u64>,
}

impl Incoming {
    /// Request `req` arrived. Returns false when a request of that id is already open: a protocol
    /// error.
    pub fn arrived(&mut self, req: u64) -> bool {
        self.open.insert(req)
    }

    /// Whether request `req` waits for this side's answer.
    pub fn is_open(&self, req: u64) -> bool {
        self.open.contains(&req)
    }

    /// Answer request `req`: true when it was open, and so is answered now; false when it was
    /// answered already (or never asked), and nothing may be sent.
    pub fn answer(&mut self, req: u64) -> bool {
        self.open.remove(&req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round_trip(text: &str) -> Envelope {
        let envelope: Envelope = serde_json::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        let again = serde_json::to_value(&envelope).expect("an envelope writes");
        assert_eq!(again, serde_json::from_str::<Value>(text).expect("json"), "{text}");
        envelope
    }

    /// Each kind reads and writes as the document shows it; a `null` result is a result.
    #[test]
    fn the_three_kinds_read_and_write() {
        let request = round_trip(r#"{"req":3,"method":"design.open","params":{"path":"/d.solidcraft"},"timeout_ms":500}"#);
        assert!(matches!(request, Envelope::Request(Request { req: 3, timeout_ms: Some(500), .. })));
        assert_eq!(round_trip(r#"{"res":3,"result":null}"#), Envelope::response(3, Ok(Value::Null)));
        let refused =
            round_trip(r#"{"res":4,"error":{"class":"Refused","code":"design.unreadable","message":"not a design","remedy":"save it again"}}"#);
        assert!(matches!(refused, Envelope::Response(Response { res: 4, outcome: Err(Failure { class: Class::Refused, .. }) })));
        assert_eq!(round_trip(r#"{"note":"frame.request","params":{}}"#), Envelope::note("frame.request", json!({})));
    }

    /// A message that is none of the three, or two at once, does not read.
    #[test]
    fn a_message_of_no_kind_or_two_kinds_is_refused() {
        for text in [r#"{"params":{}}"#, r#"{"req":1,"res":1,"method":"x","result":{}}"#, r#"{"res":1}"#, r#"{"note":"x","req":2,"params":{}}"#] {
            assert!(serde_json::from_str::<Envelope>(text).is_err(), "{text}");
        }
    }

    /// Ids rise from 1; an answer closes its request once; a request past its deadline expires with
    /// a `Timeout` failure, once, and its late answer is still taken.
    #[test]
    fn requests_are_numbered_answered_once_and_expire() {
        let mut outgoing = Outgoing::default();
        let first = outgoing.request('a', "document.save", json!({}), None);
        let second = outgoing.request('b', "design.open", json!({}), Some(Duration::ZERO));
        assert_eq!((first.req, second.req, second.timeout_ms), (1, 2, Some(0)));
        assert_eq!(outgoing.answered(1), Some(Answered { kind: 'a', cancelled: false, settled: false }));
        assert_eq!(outgoing.answered(1), None);
        let expired = outgoing.expired(Instant::now());
        assert_eq!(expired.len(), 1);
        assert_eq!((expired[0].req, expired[0].kind, expired[0].failure.class), (2, 'b', Class::Timeout));
        assert!(!expired[0].cancelled, "its cancel is still to send");
        assert!(outgoing.expired(Instant::now()).is_empty(), "a request expires once");
        // Its late answer still comes, and is taken as for nobody.
        assert_eq!(outgoing.answered(2), Some(Answered { kind: 'b', cancelled: true, settled: true }));
    }

    /// A request cancelled with a grace that passes is settled as cancelled, once, and its late
    /// answer goes to nobody.
    #[test]
    fn a_cancel_with_a_grace_settles_the_request() {
        let mut outgoing = Outgoing::default();
        let req = outgoing.request((), "mcp.call", json!({}), None).req;
        assert!(outgoing.cancel_within(req, Duration::ZERO));
        let expired = outgoing.expired(Instant::now());
        assert_eq!(expired.len(), 1);
        assert_eq!((expired[0].req, expired[0].failure.class, expired[0].failure.code.as_str()), (req, Class::Cancelled, CANCELLED));
        assert!(expired[0].cancelled, "its cancel went already");
        assert!(outgoing.expired(Instant::now()).is_empty(), "settled once");
        assert_eq!(outgoing.answered(req), Some(Answered { kind: (), cancelled: true, settled: true }));
    }

    /// A cancel is sent once per open request, and its answer says it was cancelled; an incoming
    /// request is answered once.
    #[test]
    fn a_request_is_cancelled_once_and_answered_once() {
        let mut outgoing = Outgoing::default();
        let req = outgoing.request((), "design.change", json!({}), None).req;
        assert!(outgoing.cancel(req));
        assert!(!outgoing.cancel(req), "a second cancel is not sent");
        assert!(outgoing.answered(req).is_some_and(|answered| answered.cancelled));
        assert!(!outgoing.cancel(req), "an answered request is not cancelled");
        let mut incoming = Incoming::default();
        assert!(incoming.arrived(7));
        assert!(!incoming.arrived(7), "the same id twice is a protocol error");
        assert!(incoming.answer(7));
        assert!(!incoming.answer(7), "answered once");
    }
}
