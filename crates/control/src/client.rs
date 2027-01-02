//! The control channel's client (docs/control-protocol.md): a connection to an app's loopback
//! control port, with the app's token ([`App::client_token`]) on every request, one bounded
//! round trip per request, a fresh connection after one is lost, and the wait for a request the
//! app says is still running (#1618), through `control.pending`. Its errors tell an app that is
//! not running from one that went away during a call ([`CallError`]). What a request means, and
//! anything an app adds to its parameters, is the caller's.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Effect;
use crate::auth::App;

/// Longest reply line accepted from the app.
pub const MAX_REPLY: u64 = 64 << 20;

/// How long a reply may take: kernel operations (booleans, fillets) on big parts can take a while.
pub const READ_TIMEOUT: Duration = Duration::from_secs(300);

/// How much longer than the app's own wait a client waits, so the app's "still running" reply
/// arrives first.
pub const PATIENT_MARGIN: Duration = Duration::from_secs(120);

/// How long the app may take to answer a request sent [`Request::once`]: its control server's
/// wait for a long request ([`crate::server::LONG_WAIT`]) and [`PATIENT_MARGIN`].
pub const ONCE_TIMEOUT: Duration = Duration::from_secs(crate::server::LONG_WAIT.as_secs() + PATIENT_MARGIN.as_secs());

/// How long the app may take to answer `control.capabilities`, which its server answers at once.
const CAPABILITIES_TIMEOUT: Duration = Duration::from_secs(2);

/// How long connecting to the app may take.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(800);

/// Why `addr` (`host:port`) is not an address on this machine, or `None` when it is: a loopback
/// IP (`127.0.0.1`, `[::1]`) or `localhost`. An app's control channel listens on loopback only,
/// and a client sends the app's token with its first request, so a client never connects anywhere
/// else.
pub fn not_loopback(addr: &str) -> Option<String> {
    let loopback = match addr.parse::<SocketAddr>() {
        Ok(sa) => sa.ip().is_loopback(),
        Err(_) => addr.rsplit_once(':').is_some_and(|(host, _)| host.eq_ignore_ascii_case("localhost")),
    };
    (!loopback).then(|| {
        format!("`{addr}` is not on this machine: the app listens on 127.0.0.1 only, so connect to 127.0.0.1:PORT (or [::1]:PORT, localhost:PORT)")
    })
}

/// How often a long wait is reported ([`Connection::with_progress`]).
const PROGRESS_EVERY: Duration = Duration::from_secs(30);

/// How often a long wait notifies an attached structured progress sink.
const SINK_PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// Progress update emitted during a long `control.pending` wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitProgress {
    /// Monotonically increasing update count for this wait (starting at 1).
    pub progress: u64,
    /// Optional total when known.
    pub total: Option<u64>,
    /// Concise status message for the caller.
    pub message: String,
}

/// How an error starts when a request is still running in the app after the wait: the request
/// was not cancelled and its reply waits on the connection; [`Connection::pending`] gets it.
pub use crate::STILL_RUNNING;

/// How long to wait for a request the app says is still running.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// How long a call goes on waiting, asking `control.pending`, after the app said its request
    /// is still running (the app says so after 60 s), before it says so itself.
    pub pending: Duration,
    /// How long a later call, or [`Connection::pending`], waits for a request still running from
    /// an earlier call.
    pub settle: Duration,
    /// How often `control.pending` is asked while waiting.
    pub poll: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Waits { pending: Duration::from_secs(240), settle: Duration::from_secs(60), poll: Duration::from_millis(500) }
    }
}

/// Why a call has no result. Each holds the message for the caller (an agent reads it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// Nothing listens at the address: the app is not running, or it quit before the call was
    /// sent. The message says how to start it.
    NotRunning(String),
    /// The app went away or did not answer during the call, after running it or not.
    Lost(String),
    /// The request is still running in the app after the wait (it starts with [`STILL_RUNNING`]),
    /// or an earlier one is and this one was not sent.
    StillRunning(String),
    /// The app answered with an error (a refused token says which token file it came from).
    Refused(String),
    /// The reply was not a control reply.
    BadReply(String),
}

impl CallError {
    /// The message.
    pub fn message(&self) -> &str {
        match self {
            CallError::NotRunning(m) | CallError::Lost(m) | CallError::StillRunning(m) | CallError::Refused(m) | CallError::BadReply(m) => m,
        }
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for CallError {}

impl From<CallError> for String {
    fn from(e: CallError) -> String {
        e.message().to_string()
    }
}

/// A request: its method and parameters, how messages name it and what it does if it is still
/// running when its call returns.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub params: Value,
    /// The request in messages ("`engine.execute` (solid.fillet)").
    pub what: String,
    /// What it still does when it finishes after its wait.
    pub effect: Effect,
    /// Never sent twice: on a fresh connection, waiting up to [`ONCE_TIMEOUT`], and once it is
    /// being written any error is final, as the app may have run it. Otherwise a request that
    /// finds its connection lost is sent once more on a fresh one (the app may have restarted).
    pub once: bool,
    /// Pure read-only inspection query that may execute even while an earlier request on this
    /// connection is still pending in the app.
    pub read_only: bool,
}

impl Request {
    /// `method` with `params`, named "`method`" in messages, taken to change the document, sent
    /// again once on a fresh connection when its connection was lost.
    pub fn new(method: &str, params: Value) -> Self {
        Request { method: method.to_string(), params, what: format!("`{method}`"), effect: Effect::Changes, once: false, read_only: false }
    }
}

/// A control reply as a call's result: its `result`, or its `error`.
pub fn outcome(v: &Value) -> Result<Value, String> {
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(v.get("error").and_then(Value::as_str).unwrap_or("error").to_string())
    }
}

/// A request the app said is still running. Its reply will come on this connection, through
/// `control.pending`, so the connection is kept for it.
struct Outstanding {
    what: String,
    /// What it does when it finishes; `None`: not known (a request this client did not send).
    effect: Option<Effect>,
    since: Instant,
}

impl Outstanding {
    fn secs(&self) -> u64 {
        self.since.elapsed().as_secs()
    }
}

/// What became of a request still running when its call returned, once a later call waited it
/// out: kept for [`Connection::pending`].
enum Settled {
    Finished { what: String, reply: Value },
    Lost { what: String },
}

/// The end of a wait for an outstanding request.
enum Waited {
    /// It finished: its own reply.
    Done(Value),
    /// The app holds nothing (any more) for this connection; carries the `control.pending` reply
    /// (`{pending: null, others?, note?, background?}`).
    Nothing(Value),
    /// Still running when the wait ran out.
    Running,
    /// Cancelled via the connection's out-of-band cancellation flag.
    Cancelled,
}

/// Per-connection owner identifier counter for authorizing out-of-band side-channel cancellation.
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// A connection to the app listening at an address. It connects when a call needs it, so a
/// client started before the app reaches it once it runs.
pub struct Connection {
    app: App,
    /// What the app calls its document in messages ("design").
    document: &'static str,
    addr: String,
    port: u16,
    /// Looks `addr` up, once for each socket opened ([`Connection::open_stream`]).
    resolve: fn(&str) -> std::io::Result<Vec<SocketAddr>>,
    conn: Option<(BufReader<TcpStream>, TcpStream)>,
    /// Counts the connections made, so a caller can tell a fresh one from the one it asked.
    serial: u64,
    next_id: u64,
    /// Stable per-client owner key sent with requests so a side-channel can cancel its own request.
    owner: String,
    /// Optional client label reported with requests so connection-limit refusals can name it (#32652).
    client_name: Option<String>,
    /// The token given, when one was. Otherwise each request looks the token up again, since
    /// every launch of the app makes a new one.
    explicit_token: Option<String>,
    /// A request still running in the app; its reply waits on `conn`.
    outstanding: Option<Outstanding>,
    /// An outstanding request's end, once a later call waited for it (for `pending`).
    settled: Option<Settled>,
    waits: Waits,
    /// Where a long wait is reported.
    progress: fn(&str),
    /// Optional structured progress sink notified during long `control.pending` waits.
    progress_sink: Option<Arc<dyn Fn(&WaitProgress) + Send + Sync>>,
    /// Minimum interval between repeated `progress_sink` updates during `control.pending` polling.
    progress_interval: Duration,
    /// Optional out-of-band cancellation flag checked during `control.pending` waits.
    cancel_flag: Option<Arc<AtomicBool>>,
    /// The app's patient wait on the connection with this serial, once a read timed out there
    /// (`None`: the app answers "still running" within the client's own timeout).
    patient: Option<(u64, Option<Duration>)>,
    /// The last request was sent a second time, on a new connection.
    resent: bool,
}

impl Connection {
    /// A connection to `app` at `addr` (`host:port`), with `token` when given, else the app's
    /// token found the usual way ([`App::client_token`]); not connected yet.
    pub fn new(app: App, addr: &str, token: Option<&str>) -> Self {
        let port = addr.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(0);
        let owner = format!("{}-{}", std::process::id(), NEXT_OWNER.fetch_add(1, Ordering::Relaxed));
        Self {
            app,
            document: "design",
            addr: addr.to_string(),
            port,
            resolve: |addr| Ok(addr.to_socket_addrs()?.collect()),
            conn: None,
            serial: 0,
            next_id: 1,
            owner,
            client_name: None,
            explicit_token: token.map(str::to_string),
            outstanding: None,
            resent: false,
            settled: None,
            waits: Waits::default(),
            progress: |_| {},
            progress_sink: None,
            progress_interval: SINK_PROGRESS_EVERY,
            cancel_flag: None,
            patient: None,
        }
    }

    /// Stable owner identifier for this [`Connection`].
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Name this client in requests so connection-limit refusals identify which process holds the
    /// slot (#32652).
    #[must_use]
    pub fn with_client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = Some(name.into());
        self
    }

    /// What the app calls its document in messages ("design", the default).
    #[must_use]
    pub fn with_document(mut self, document: &'static str) -> Self {
        self.document = document;
        self
    }

    /// Report a long wait for a request still running to `progress`, every 30 s.
    #[must_use]
    pub fn with_progress(mut self, progress: fn(&str)) -> Self {
        self.progress = progress;
        self
    }

    /// Attach or clear a structured progress sink notified during long `control.pending` waits.
    pub fn set_progress_sink(&mut self, sink: Option<Arc<dyn Fn(&WaitProgress) + Send + Sync>>) {
        self.progress_sink = sink;
    }

    /// Set the minimum interval between repeated `progress_sink` updates while polling
    /// `control.pending`.
    pub fn set_progress_interval(&mut self, interval: Duration) {
        self.progress_interval = interval;
    }

    /// Attach or clear an out-of-band cancellation flag polled during long `control.pending` waits.
    pub fn set_cancel_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        self.cancel_flag = flag;
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_flag.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    fn emit_progress(&self, progress: u64, total: Option<u64>, message: String) {
        if let Some(sink) = &self.progress_sink {
            sink(&WaitProgress { progress, total, message });
        }
    }

    /// How long to wait for a request still running.
    pub fn set_waits(&mut self, waits: Waits) {
        self.waits = waits;
    }

    /// The address it connects to.
    pub fn addr(&self) -> &str {
        &self.addr
    }

    /// The port of the address (0 when it names none).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The token given, if one was.
    pub fn explicit_token(&self) -> Option<&str> {
        self.explicit_token.as_deref()
    }

    /// Whether a connection is open now.
    pub fn is_connected(&self) -> bool {
        self.conn.is_some()
    }

    /// The number of connections made so far: the same number while the same connection stays
    /// open.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether the last request was sent a second time after its connection was lost: the app may
    /// have run it twice.
    pub fn resent(&self) -> bool {
        self.resent
    }

    /// Whether a request of this connection is still running in the app.
    pub fn has_outstanding(&self) -> bool {
        self.outstanding.is_some()
    }

    /// Close the connection. A request still running loses its reply with it.
    pub fn disconnect(&mut self) {
        self.conn = None;
        if let Some(o) = self.outstanding.take() {
            self.settled = Some(Settled::Lost { what: o.what });
        }
    }

    /// Look the address up with `resolve` instead of the system (tests: a `localhost` that a hosts
    /// file points at another machine).
    #[doc(hidden)]
    pub fn set_resolver(&mut self, resolve: fn(&str) -> std::io::Result<Vec<SocketAddr>>) {
        self.resolve = resolve;
    }

    /// Open a new socket to the app. Every socket that carries the app's token is opened here: the
    /// address is resolved once, and only a resolved address that is loopback is connected to, so a
    /// `localhost` mapped to another machine never gets the token.
    ///
    /// # Errors
    /// `NotConnected` when the address is not on this machine, does not resolve, or nothing listens
    /// there.
    pub fn open_stream(&self) -> std::io::Result<TcpStream> {
        let not_connected = |e: std::io::Error| std::io::Error::new(std::io::ErrorKind::NotConnected, e);
        if let Some(why) = not_loopback(&self.addr) {
            return Err(not_connected(std::io::Error::new(std::io::ErrorKind::InvalidInput, why)));
        }
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, format!("cannot resolve {}", self.addr));
        for sa in (self.resolve)(&self.addr).map_err(not_connected)? {
            if !sa.ip().is_loopback() {
                last = std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} resolves to {sa}, not this machine", self.addr));
                continue;
            }
            match TcpStream::connect_timeout(&sa, CONNECT_TIMEOUT) {
                Ok(s) => {
                    s.set_nodelay(true).ok();
                    return Ok(s);
                }
                Err(e) => last = e,
            }
        }
        Err(not_connected(last))
    }

    /// Connect afresh. Failing to reach the app at all is `NotConnected`, so [`Connection::explain`]
    /// can tell it from a connection lost during a call.
    ///
    /// # Errors
    /// As [`Connection::open_stream`].
    pub fn connect(&mut self) -> std::io::Result<()> {
        self.disconnect();
        let s = self.open_stream()?;
        s.set_read_timeout(Some(READ_TIMEOUT)).ok();
        let read = s.try_clone()?;
        self.conn = Some((BufReader::new(read), s));
        self.serial += 1;
        Ok(())
    }

    /// See whether the app is there now; the error says why not. The connection doesn't stay
    /// open: the app closes one that shows no token within a few seconds, and the first call may
    /// be long away. That call connects again.
    ///
    /// # Errors
    /// As [`Connection::connect`].
    pub fn try_connect(&mut self) -> std::io::Result<()> {
        self.connect()?;
        self.disconnect();
        Ok(())
    }

    /// The error for a failed exchange: whether the app is not running (and how to start it) or
    /// went away during the call.
    pub fn explain(&self, e: &std::io::Error) -> CallError {
        let (addr, port, name, document) = (&self.addr, self.port, self.app.name, self.document);
        let start = format!("{} --control {port}", name.to_lowercase());
        if e.kind() == std::io::ErrorKind::NotConnected {
            CallError::NotRunning(format!(
                "no {name} app is listening at {addr} ({e}): it is not running, or it quit. Start it with `{start}` (or ask the user to); the \
                 next call connects to it"
            ))
        } else {
            CallError::Lost(format!(
                "the {name} app at {addr} did not answer ({e}): it may have quit or crashed during this call, after running it or not. Inspect \
                 the {document} before sending a change again; if the app quit, start it with `{start}`"
            ))
        }
    }

    /// The request line for `method`: a fresh id and the app's token (looked up again for every
    /// request: an app restarted mid-session has a new one).
    pub fn request_line(&mut self, method: &str, params: Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let mut client = json!({"pid": std::process::id()});
        if let Some(name) = &self.client_name {
            client["name"] = json!(name);
        }
        let mut msg = json!({"id": id, "method": method, "params": params, "owner": self.owner, "client": client});
        if let Some(t) = self.app.client_token(self.port, self.explicit_token.as_deref()) {
            msg["token"] = json!(t.token);
        }
        msg.to_string()
    }

    /// One request line out and one reply line back, at most [`MAX_REPLY`] long, connecting
    /// first when not connected. Any failure closes the connection (a timed-out read leaves a
    /// late reply on the stream).
    fn roundtrip(&mut self, line: &str) -> std::io::Result<String> {
        self.roundtrip_inner(line, WaitMode::Single)
    }

    /// [`Connection::roundtrip`] with configurable read-timeout handling: a single bounded read
    /// ([`WaitMode::Single`]), a patient connection that extends past [`READ_TIMEOUT`]
    /// ([`WaitMode::Patient`]), or a [`Request::once`] call that wakes periodically up to
    /// [`ONCE_TIMEOUT`] to emit progress while waiting for the app's reply ([`WaitMode::Once`]).
    fn roundtrip_inner(&mut self, line: &str, mut mode: WaitMode<'_>) -> std::io::Result<String> {
        if self.conn.is_none() {
            self.connect()?;
        }
        let Some((_, writer)) = self.conn.as_mut() else { return Err(std::io::Error::other("not connected")) };
        let started = Instant::now();
        // One write: a request that loses its newline still reaches the app as a request.
        let sent = writer.write_all(format!("{line}\n").as_bytes()).and_then(|()| writer.flush());
        if let Err(e) = sent {
            self.disconnect();
            return Err(e);
        }
        let sink_interval = self.progress_sink.is_some().then_some(self.progress_interval);
        let mut tracker = match &mode {
            WaitMode::Once { total, .. } => Some(ReadProgressTracker::new(*total, sink_interval)),
            WaitMode::Single | WaitMode::Patient { .. } => None,
        };
        let mut reply = Vec::new();
        let mut extended = false;
        let read = loop {
            if let Some(t) = tracker.as_ref() {
                let Some(slice) = t.next_timeout(started.elapsed()) else {
                    break Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out waiting for reply"));
                };
                self.set_read_timeout(slice);
                extended = true;
            }
            let Some((reader, _)) = self.conn.as_mut() else { break Err(std::io::Error::other("not connected")) };
            let left = MAX_REPLY.saturating_sub(u64::try_from(reply.len()).unwrap_or(MAX_REPLY));
            match reader.by_ref().take(left).read_until(b'\n', &mut reply) {
                Ok(n) if n == 0 || !reply.ends_with(b"\n") => {
                    break Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed"));
                }
                Ok(_) => break String::from_utf8(reply).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {
                    let elapsed = started.elapsed();
                    match &mut mode {
                        WaitMode::Single => break Err(e),
                        WaitMode::Patient { what, progress_step } => {
                            if tracker.is_none() {
                                let Some(left) = self.patient_left(started) else { break Err(e) };
                                tracker = Some(ReadProgressTracker::new(elapsed.saturating_add(left), sink_interval));
                            }
                            let Some(t) = tracker.as_mut() else { break Err(e) };
                            let action = t.on_timeout(elapsed);
                            if action.expired {
                                break Err(e);
                            }
                            self.emit_wait_progress(what, elapsed.as_secs(), action, progress_step);
                        }
                        WaitMode::Once { what, progress_step, .. } => {
                            let Some(t) = tracker.as_mut() else { break Err(e) };
                            let action = t.on_timeout(elapsed);
                            if action.expired {
                                break Err(e);
                            }
                            self.emit_wait_progress(what, elapsed.as_secs(), action, progress_step);
                        }
                    }
                }
                Err(e) => break Err(e),
            }
        };
        if read.is_err() {
            self.disconnect();
        } else if extended {
            self.set_read_timeout(READ_TIMEOUT);
        }
        read
    }

    fn emit_wait_progress(&self, what: &str, secs: u64, action: WakeAction, progress_step: &mut u64) {
        if action.emit_text {
            (self.progress)(&format!("{what} is running in the app ({secs} s)"));
        }
        if action.emit_sink {
            *progress_step += 1;
            self.emit_progress(*progress_step, None, format!("{what} is running in the app ({secs} s)"));
        }
    }

    /// How much longer a request sent at `started` may wait for its reply when this connection's
    /// app holds every request up to its patient wait before saying it is still running (the
    /// Assistant's endpoint: a person may have to allow the request): that wait and
    /// [`PATIENT_MARGIN`], as [`ONCE_TIMEOUT`] is for a batch. `None` on any other connection, or
    /// once that time is up.
    fn patient_left(&mut self, started: Instant) -> Option<Duration> {
        let wait = match self.patient {
            Some((serial, wait)) if serial == self.serial => wait,
            _ => {
                let wait = self.ask_patient_wait();
                self.patient = Some((self.serial, wait));
                wait
            }
        }?;
        wait.saturating_add(PATIENT_MARGIN).checked_sub(started.elapsed()).filter(|left| !left.is_zero())
    }

    /// The app's patient wait (`patient_wait_ms` in `control.capabilities`), asked on a
    /// connection of its own, since this one waits for its reply. A connection to the same
    /// listener is as patient as this one.
    fn ask_patient_wait(&self) -> Option<Duration> {
        let mut side = Connection::new(self.app, &self.addr, self.explicit_token.as_deref());
        let capabilities = side.quick("control.capabilities", json!({}), CAPABILITIES_TIMEOUT).ok()?;
        capabilities.get("patient_wait_ms").and_then(Value::as_u64).map(Duration::from_millis)
    }

    fn roundtrip_with_timeout(&mut self, line: &str, timeout: Option<Duration>, what: &str, progress_step: &mut u64) -> std::io::Result<String> {
        if self.conn.is_none() {
            self.connect()?;
        }
        if let Some(t) = timeout {
            self.set_read_timeout(t);
        }
        let reply = self.roundtrip_inner(line, WaitMode::Patient { what, progress_step });
        if timeout.is_some() {
            self.set_read_timeout(READ_TIMEOUT);
        }
        reply
    }

    /// Set on the socket the replies are read from. On Windows a cloned socket keeps its own
    /// receive timeout, so setting it on the writer left every read at the [`READ_TIMEOUT`] taken
    /// at connect time: a batch gave up after 300 s while the app went on running it.
    fn set_read_timeout(&self, t: Duration) {
        if let Some((reader, _)) = &self.conn {
            reader.get_ref().set_read_timeout(Some(t)).ok();
        }
    }

    /// A reply line as JSON.
    fn parse(reply: &str) -> Result<Value, CallError> {
        serde_json::from_str(reply).map_err(|e| CallError::BadReply(format!("bad reply from the app: {e}")))
    }

    /// A control reply as a call's result; a refused token says which token file it came from
    /// (and whether it is stale).
    ///
    /// # Errors
    /// [`CallError::Refused`] with the app's error.
    pub fn outcome(&self, v: &Value) -> Result<Value, CallError> {
        outcome(v).map_err(|error| {
            CallError::Refused(
                self.app.client_token(self.port, self.explicit_token.as_deref()).map_or_else(|| error.clone(), |t| t.explain_error(&error)),
            )
        })
    }

    /// `method` with `params`, at once and once: not behind a request still running on this
    /// connection, no second try. The app's whole reply (`ok`, `result` or `error`, and anything
    /// it adds), for a request the app answers at once on any connection
    /// (`control.capabilities`, `control.running`).
    ///
    /// # Errors
    /// As [`Connection::explain`]; [`CallError::BadReply`].
    pub fn ask(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
        let line = self.request_line(method, params);
        let reply = self.roundtrip(&line).map_err(|e| self.explain(&e))?;
        Self::parse(&reply)
    }

    /// `method` with `params`, waiting at most `timeout` for the reply and never behind a request
    /// still running: for a request the app answers within a frame, asked again later when the
    /// app is busy. One try.
    ///
    /// # Errors
    /// [`CallError::StillRunning`] when a request of this connection is still running; as
    /// [`Connection::ask`] and [`Connection::outcome`].
    pub fn quick(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, CallError> {
        if self.outstanding.is_some() {
            return Err(CallError::StillRunning("a request is still running in the app".into()));
        }
        if self.conn.is_none() {
            self.connect().map_err(|e| self.explain(&e))?;
        }
        let line = self.request_line(method, params);
        self.set_read_timeout(timeout);
        let reply = self.roundtrip(&line);
        self.set_read_timeout(READ_TIMEOUT);
        let reply = reply.map_err(|e| self.explain(&e))?;
        let v = Self::parse(&reply)?;
        if v.get("error").and_then(Value::as_str) == Some(crate::auth::TOO_MANY_CONNECTIONS)
            || v.get("running").and_then(Value::as_bool) == Some(true)
        {
            self.disconnect();
        }
        self.outcome(&v)
    }

    /// Ask the app, on this connection only, about the request it still runs for it.
    fn ask_pending(&mut self) -> Result<Value, CallError> {
        if self.conn.is_none() {
            self.disconnect();
            return Err(CallError::Lost("the connection to the app was lost".into()));
        }
        let v = self.ask("control.pending", json!({}))?;
        outcome(&v).map_err(CallError::Refused).inspect_err(|_| self.disconnect())
    }

    /// `control.cancel` for the request still running on this connection. Sent at once, without
    /// waiting for that request first, and never on a fresh connection, which has nothing to
    /// cancel. Once the app no longer holds it (removed, stopped or finished), later calls don't
    /// wait for it.
    ///
    /// # Errors
    /// As [`Connection::ask`]; [`CallError::Refused`].
    pub fn cancel(&mut self, params: Value) -> Result<Value, CallError> {
        // `{connection, id?}` names another connection's request (`control.running`): asked even
        // before this client has sent one, and it leaves this client's own request alone.
        let others = params.get("connection").is_some_and(|c| !c.is_null());
        if self.conn.is_none() && !others {
            return Ok(json!({"cancelled": null, "note": "nothing to cancel: no request of this client is running in the app"}));
        }
        let v = self.ask("control.cancel", params)?;
        let r = outcome(&v).map_err(CallError::Refused);
        if r.is_ok() && !others {
            self.outstanding = None;
        }
        r
    }

    /// Wait up to `limit` for the outstanding request, asking `control.pending` now and then and
    /// reporting how long it takes. An error: the connection, and so the reply, was lost.
    fn wait_outstanding(&mut self, limit: Duration, progress_step: &mut u64, mut sink_reported: bool) -> Result<Waited, CallError> {
        let start = Instant::now();
        let mut told = start;
        let mut sink_told = start;
        loop {
            let Some(o) = &self.outstanding else { return Ok(Waited::Nothing(json!({"pending": null}))) };
            let what = o.what.clone();
            if self.is_cancelled() {
                return match self.cancel(json!({})) {
                    Ok(reply) if reply["done"] == true => Ok(Waited::Done(reply.get("reply").cloned().unwrap_or(Value::Null))),
                    Ok(reply) if reply["cancelled"].is_null() => Ok(Waited::Nothing(json!({"pending": null}))),
                    Ok(_) => Ok(Waited::Cancelled),
                    // A request already running on the window thread may refuse cancellation.
                    // Its result is still pending; stop waiting without claiming it was stopped.
                    Err(CallError::Refused(_)) => Ok(Waited::Running),
                    Err(error) => Err(error),
                };
            }
            let r = self.ask_pending()?;
            if r.get("pending").is_none_or(Value::is_null) {
                self.outstanding = None;
                return Ok(Waited::Nothing(r));
            }
            if r.get("done").and_then(Value::as_bool) == Some(true) {
                self.outstanding = None;
                if sink_reported {
                    *progress_step += 1;
                    self.emit_progress(*progress_step, None, format!("{what} finished in the app"));
                }
                return Ok(Waited::Done(r.get("reply").cloned().unwrap_or(Value::Null)));
            }
            let waited = start.elapsed();
            if waited >= limit {
                return Ok(Waited::Running);
            }
            if told.elapsed() >= PROGRESS_EVERY {
                let secs = self.outstanding.as_ref().map_or(0, Outstanding::secs);
                (self.progress)(&format!("{what} is still running in the app ({secs} s); waiting for it"));
                told = Instant::now();
            }
            if self.progress_sink.is_some() && (!sink_reported || sink_told.elapsed() >= self.progress_interval) {
                *progress_step += 1;
                sink_reported = true;
                let secs = self.outstanding.as_ref().map_or(0, Outstanding::secs);
                self.emit_progress(*progress_step, None, format!("{what} is still running in the app ({secs} s); waiting for it"));
                sink_told = Instant::now();
            }
            let mut sleep_left = self.waits.poll.min(limit.saturating_sub(waited));
            if self.cancel_flag.is_some() {
                let slice = Duration::from_millis(50);
                while !sleep_left.is_zero() {
                    if self.is_cancelled() {
                        break;
                    }
                    let chunk = sleep_left.min(slice);
                    std::thread::sleep(chunk);
                    sleep_left = sleep_left.saturating_sub(chunk);
                }
            } else {
                std::thread::sleep(sleep_left);
            }
        }
    }

    /// The error for the outstanding request still running after its wait.
    fn still_running(&self, earlier: bool) -> CallError {
        let Some(o) = &self.outstanding else { return CallError::StillRunning(format!("{STILL_RUNNING} a request is still running in the app")) };
        let document = self.document;
        let effect =
            o.effect.map_or_else(|| format!("it was not cancelled and may still change the {document} when it finishes"), |e| e.when_done(document));
        let settle = self.waits.settle.as_secs();
        CallError::StillRunning(if earlier {
            format!(
                "{STILL_RUNNING} an earlier request, {}, is still running in the app ({} s; {effect}), so this call was not sent. Call the \
                 `pending` tool to wait for its result, then send this call again",
                o.what,
                o.secs()
            )
        } else {
            format!(
                "{STILL_RUNNING} {} is still running in the app after {} s ({effect}); don't send it again. Call the `pending` tool to \
                 wait for its result (up to {settle} s per call); other calls wait for it first",
                o.what,
                o.secs()
            )
        })
    }

    /// Before a new request: wait for one still running from an earlier call, keeping its end for
    /// `pending`. Still running after the wait: the new request is not sent.
    fn settle_earlier(&mut self, progress_step: &mut u64) -> Result<(), CallError> {
        let Some(what) = self.outstanding.as_ref().map(|o| o.what.clone()) else { return Ok(()) };
        match self.wait_outstanding(self.waits.settle, progress_step, false) {
            Ok(Waited::Done(reply)) => self.settled = Some(Settled::Finished { what, reply }),
            Ok(Waited::Nothing(_)) => {}
            Ok(Waited::Running) => return Err(self.still_running(true)),
            Ok(Waited::Cancelled) => return Err(CallError::Refused(format!("cancelled: wait for {what} was cancelled by client"))),
            // The connection was lost, and the earlier reply with it (`pending` says so): the new
            // request goes on a fresh connection.
            Err(_) => {}
        }
        Ok(())
    }

    /// Ask the app `control.pending` when this connection has no outstanding request of its own,
    /// so a reconnected client sees requests left running by other connections (`others`, #26508)
    /// and background jobs instead of answering `{"pending": null}` without checking. Retries once
    /// on a fresh connection if an idle socket was closed.
    fn query_pending(&mut self) -> Result<Value, CallError> {
        let had_conn = self.conn.is_some();
        let reply = match self.quick("control.pending", json!({}), CAPABILITIES_TIMEOUT) {
            Err(CallError::Lost(_)) if had_conn && self.conn.is_none() => self.quick("control.pending", json!({}), CAPABILITIES_TIMEOUT),
            other => other,
        };
        match reply {
            // An older app that does not know `control.pending` has nothing to report.
            Err(CallError::Refused(e)) if e.starts_with("unknown method") || e.contains("is not available in the agent chat") => {
                Ok(json!({"pending": null}))
            }
            Ok(r) if r.get("pending").is_none_or(Value::is_null) => Ok(r),
            // This connection tracks nothing outstanding locally; ignore a non-null `pending` from
            // a stateless stub.
            Ok(_) => Ok(json!({"pending": null})),
            Err(e) => Err(e),
        }
    }

    /// `control.pending` for the client: the end of the request still running from an earlier
    /// call, waiting for it up to the settle wait: `{pending: what | null, done?, reply?, lost?,
    /// running_s?, others?, note?, background?}`. When this connection has nothing pending, asks
    /// the app so requests left running by other connections (`others`, #26508) and background
    /// jobs still reach a reconnected client.
    ///
    /// # Errors
    /// When this connection has nothing pending and the app cannot be reached or refuses
    /// `control.pending` (except an older app answering `unknown method`).
    pub fn pending(&mut self) -> Result<Value, CallError> {
        if let Some(s) = self.settled.take() {
            return Ok(match s {
                Settled::Finished { what, reply } => json!({"pending": what, "done": true, "reply": reply}),
                Settled::Lost { what } => json!({"pending": what, "lost": true}),
            });
        }
        let Some(what) = self.outstanding.as_ref().map(|o| o.what.clone()) else {
            return self.query_pending();
        };
        let mut progress_step = 0u64;
        Ok(match self.wait_outstanding(self.waits.settle, &mut progress_step, false) {
            Ok(Waited::Done(reply)) => json!({"pending": what, "done": true, "reply": reply}),
            Ok(Waited::Nothing(r)) => r,
            Ok(Waited::Running) => json!({"pending": what, "done": false, "running_s": self.outstanding.as_ref().map_or(0, Outstanding::secs)}),
            Ok(Waited::Cancelled) => json!({"pending": what, "done": false, "cancelled": true}),
            Err(_) => {
                self.settled = None;
                json!({"pending": what, "lost": true})
            }
        })
    }

    /// Send `request` and wait for its reply: the app's whole reply (`ok`, `result` or `error`,
    /// and anything it adds). First a request still running from an earlier call is waited for
    /// (except for `control.running`, which the app answers at once); a request the app says is
    /// still running is waited for through `control.pending`; a request refused unrun as busy
    /// behind one this client did not know of is sent once more after that one, when
    /// `retry_busy`.
    ///
    /// # Errors
    /// As [`Connection::explain`]: a request whose connection is lost is sent once more on a fresh
    /// one (unless [`Request::once`]), and when nothing listens any more the app went away, maybe
    /// while running it ([`CallError::Lost`]); [`CallError::StillRunning`]; [`CallError::BadReply`].
    pub fn exchange(&mut self, request: Request, retry_busy: bool) -> Result<Value, CallError> {
        self.exchange_with_timeout(request, retry_busy, None)
    }

    /// [`Connection::exchange`] with a custom socket read timeout for this request (restored to
    /// [`READ_TIMEOUT`] afterwards).
    ///
    /// # Errors
    /// As [`Connection::exchange`].
    pub fn exchange_with_timeout(&mut self, request: Request, retry_busy: bool, read_timeout: Option<Duration>) -> Result<Value, CallError> {
        let mut progress_step = 0u64;
        self.exchange_inner(request, retry_busy, read_timeout, None, &mut progress_step)
    }

    /// [`Connection::exchange`] on the current socket. Use after checking a capability that a
    /// replacement app might lack. A lost socket fails the request without reconnecting.
    ///
    /// # Errors
    /// As [`Connection::exchange`], with [`CallError::Lost`] if the checked connection is gone.
    pub fn exchange_on_current(&mut self, request: Request, retry_busy: bool) -> Result<Value, CallError> {
        let mut progress_step = 0u64;
        self.exchange_inner(request, retry_busy, None, Some(self.serial()), &mut progress_step)
    }

    fn exchange_inner(
        &mut self,
        request: Request,
        retry_busy: bool,
        read_timeout: Option<Duration>,
        connection: Option<u64>,
        progress_step: &mut u64,
    ) -> Result<Value, CallError> {
        let Request { method, params, what, effect, once, read_only } = request;
        if method != "control.running" && !read_only {
            self.settle_earlier(progress_step)?;
        }
        let again = retry_busy.then(|| params.clone());
        // The questions about a request still running are not a request of their own.
        if !method.starts_with("control.") {
            self.resent = false;
        }
        let sent = Instant::now();
        let line = self.request_line(&method, params);
        let step_before_read = *progress_step;
        let reply = if let Some(serial) = connection {
            if self.conn.is_none() || self.serial() != serial {
                return Err(CallError::Lost(format!("the app connection changed before {what} was sent")));
            }
            self.roundtrip_with_timeout(&line, read_timeout, &what, progress_step)
        } else if once {
            // A fresh connection (an idle one may have been closed by an app restart; connecting
            // again sends nothing).
            self.connect().or_else(|_| self.connect()).and_then(|()| {
                let total = read_timeout.map_or(ONCE_TIMEOUT, |t| ONCE_TIMEOUT.max(t));
                self.roundtrip_inner(&line, WaitMode::Once { total, what: &what, progress_step })
            })
        } else {
            self.roundtrip_with_timeout(&line, read_timeout, &what, progress_step).or_else(|lost| {
                if matches!(lost.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
                    return Err(lost);
                }
                self.resent = true;
                self.roundtrip_with_timeout(&line, read_timeout, &what, progress_step)
                    .map_err(|e| if e.kind() == std::io::ErrorKind::NotConnected && lost.kind() != e.kind() { lost } else { e })
            })
        }
        .map_err(|e| self.explain(&e))?;
        let v = Self::parse(&reply)?;
        // Timed out in the app, still running: wait for its result on this connection.
        if v.get("running").and_then(Value::as_bool) == Some(true) {
            if read_only && self.outstanding.is_some() {
                return Err(CallError::StillRunning(format!(
                    "{STILL_RUNNING} {what} is still running in the app; the earlier request remains pending"
                )));
            }
            self.outstanding = Some(Outstanding { what: what.clone(), effect: Some(effect), since: sent });
            let msg = format!(
                "{what} is still running in the app after {} s; waiting up to {} s more for it",
                sent.elapsed().as_secs(),
                self.waits.pending.as_secs()
            );
            (self.progress)(&msg);
            let sink_reported = if self.progress_sink.is_some() {
                *progress_step += 1;
                self.emit_progress(*progress_step, None, msg);
                true
            } else {
                false
            };
            let document = self.document;
            return match self.wait_outstanding(self.waits.pending, progress_step, sink_reported)? {
                Waited::Done(reply) => Ok(reply),
                Waited::Nothing(_) => Err(CallError::Lost(format!(
                    "{what} timed out in the app, which kept no result for it: inspect the {document} before sending it again"
                ))),
                Waited::Running => Err(self.still_running(false)),
                Waited::Cancelled => Err(CallError::Refused(format!("cancelled: {what} was cancelled by client"))),
            };
        }
        // Refused unrun behind a request this client did not know of: wait for that one, then
        // send this one once more.
        if v.get("busy").and_then(Value::as_bool) == Some(true)
            && let Some(params) = again
        {
            self.outstanding = Some(Outstanding { what: "an earlier request".into(), effect: None, since: Instant::now() });
            // The earlier one may be this one's own first copy.
            let resent = self.resent;
            self.settle_earlier(progress_step)?;
            let reply =
                self.exchange_inner(Request { method, params, what, effect, once, read_only }, false, read_timeout, connection, progress_step);
            self.resent |= resent;
            return reply;
        }
        if *progress_step > step_before_read {
            *progress_step += 1;
            self.emit_progress(*progress_step, None, format!("{what} finished in the app"));
        }
        Ok(v)
    }

    /// [`Connection::exchange`] (retrying a busy refusal once) and the reply's result.
    ///
    /// # Errors
    /// As [`Connection::exchange`] and [`Connection::outcome`].
    pub fn call(&mut self, request: Request) -> Result<Value, CallError> {
        let v = self.exchange(request, true)?;
        self.outcome(&v)
    }
}

/// How [`Connection::roundtrip_inner`] handles socket read timeouts.
enum WaitMode<'a> {
    /// Single bounded read using the socket's current timeout.
    Single,
    /// Ordinary request: after a timeout, check whether this is a patient connection and extend
    /// the wait up to the app's patient wait, emitting progress while waiting.
    Patient { what: &'a str, progress_step: &'a mut u64 },
    /// [`Request::once`] request: loop in short timeout slices up to `total`, emitting progress at
    /// each wake so an MCP client's idle timeout does not abort a long batch.
    Once { total: Duration, what: &'a str, progress_step: &'a mut u64 },
}

/// Tracks periodic progress reporting and read-timeout slicing during a long socket read
/// ([`Request::once`] or an extended patient wait).
struct ReadProgressTracker {
    total: Duration,
    progress_every: Duration,
    sink_interval: Option<Duration>,
    last_progress: Duration,
    last_sink: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WakeAction {
    expired: bool,
    emit_text: bool,
    emit_sink: bool,
}

impl ReadProgressTracker {
    fn new(total: Duration, sink_interval: Option<Duration>) -> Self {
        Self { total, progress_every: PROGRESS_EVERY, sink_interval, last_progress: Duration::ZERO, last_sink: Duration::ZERO }
    }

    fn next_timeout(&self, elapsed: Duration) -> Option<Duration> {
        let remaining = self.total.checked_sub(elapsed).filter(|d| !d.is_zero())?;
        let mut wait = self.progress_every.saturating_sub(elapsed.saturating_sub(self.last_progress));
        if let Some(interval) = self.sink_interval {
            wait = wait.min(interval.saturating_sub(elapsed.saturating_sub(self.last_sink)));
        }
        Some(wait.min(remaining).max(Duration::from_millis(1)))
    }

    fn on_timeout(&mut self, elapsed: Duration) -> WakeAction {
        if elapsed >= self.total {
            return WakeAction { expired: true, emit_text: false, emit_sink: false };
        }
        let emit_text = elapsed.saturating_sub(self.last_progress) >= self.progress_every;
        if emit_text {
            self.last_progress = elapsed;
        }
        let emit_sink = self.sink_interval.is_some_and(|interval| elapsed.saturating_sub(self.last_sink) >= interval);
        if emit_sink {
            self.last_sink = elapsed;
        }
        WakeAction { expired: false, emit_text, emit_sink }
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;

#[cfg(test)]
mod read_progress_tracker_tests {
    use super::*;

    /// With default `ONCE_TIMEOUT` (3720 s) and `SINK_PROGRESS_EVERY` (2 s), the read-wait
    /// schedule keeps emitting sink and text progress updates past 30 minutes (1800 s) all the way
    /// through the 1-hour server wait (`LONG_WAIT`), stopping only at `ONCE_TIMEOUT`.
    #[test]
    fn once_read_schedule_emits_progress_past_thirty_minutes_without_idle_gap() {
        let idle_limit = Duration::from_secs(1800);
        assert!(ONCE_TIMEOUT > idle_limit);
        let mut tracker = ReadProgressTracker::new(ONCE_TIMEOUT, Some(SINK_PROGRESS_EVERY));
        let mut elapsed = Duration::ZERO;
        let mut last_sink_at = Duration::ZERO;
        let mut max_sink_gap = Duration::ZERO;
        let mut sink_before_30m = 0u64;
        let mut sink_after_30m = 0u64;
        let mut text_after_30m = 0u64;

        while let Some(slice) = tracker.next_timeout(elapsed) {
            elapsed += slice;
            let action = tracker.on_timeout(elapsed);
            if action.expired {
                break;
            }
            if action.emit_sink {
                max_sink_gap = max_sink_gap.max(elapsed - last_sink_at);
                last_sink_at = elapsed;
                if elapsed <= idle_limit {
                    sink_before_30m += 1;
                } else {
                    sink_after_30m += 1;
                }
            }
            if action.emit_text && elapsed > idle_limit {
                text_after_30m += 1;
            }
        }

        assert_eq!(elapsed, ONCE_TIMEOUT);
        assert!(max_sink_gap <= SINK_PROGRESS_EVERY, "gap {max_sink_gap:?} exceeded {SINK_PROGRESS_EVERY:?}");
        assert!(sink_before_30m >= 900, "expected >=900 sink updates in first 30 min, got {sink_before_30m}");
        assert!(sink_after_30m >= 900, "expected >=900 sink updates past 30 min, got {sink_after_30m}");
        assert!(text_after_30m >= 60, "expected >=60 text updates past 30 min, got {text_after_30m}");
    }

    /// Without a structured progress sink, no sink updates are emitted and text progress wakes
    /// every `PROGRESS_EVERY` (30 s) past 30 minutes until `ONCE_TIMEOUT`.
    #[test]
    fn once_read_schedule_without_sink_emits_no_sink_updates() {
        let mut tracker = ReadProgressTracker::new(ONCE_TIMEOUT, None);
        let mut elapsed = Duration::ZERO;
        let mut text_count = 0u64;
        while let Some(slice) = tracker.next_timeout(elapsed) {
            elapsed += slice;
            let action = tracker.on_timeout(elapsed);
            assert!(!action.emit_sink);
            if action.expired {
                break;
            }
            if action.emit_text {
                text_count += 1;
            }
        }
        assert_eq!(elapsed, ONCE_TIMEOUT);
        assert!(text_count >= 120, "expected >=120 text updates over ONCE_TIMEOUT, got {text_count}");
    }
}
