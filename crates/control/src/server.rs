//! The loopback JSON-lines control server: one request per line, one reply per line, behind the
//! launch's token (docs/control-protocol.md). Agents and tests drive an app through it (adapted
//! from CADCraft, MIT OR Apache-2.0). What the app's requests mean is the app's [`Protocol`]; the
//! window answers them from the [`ControlRequest`]s it is sent.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Effect;
use crate::auth::{TOO_MANY_CONNECTIONS, tokens_match};
use crate::cancel::{Cancel, Ticket};
use crate::request::{ControlRequest, DOCUMENT_WATCH, DocumentWatch, Subscriber};

/// What the server needs to know of a request before it sends it to the window: how to name it
/// in messages, what it does if it outlasts its wait, and what `control.running` shows of it.
#[derive(Clone, Debug)]
pub struct Summary {
    /// The request in messages ("`engine.execute` (solid.fillet)").
    pub what: String,
    /// What it still does when it finishes after its wait.
    pub effect: Effect,
    /// The command it runs, for `control.running` (never its parameters).
    pub command: Option<&'static str>,
    /// The number of steps it runs, for `control.running`.
    pub steps: Option<usize>,
    /// It may take as long as a batch.
    pub long: bool,
}

/// What an app's requests mean to its control server.
pub trait Protocol: Send + Sync {
    fn summary(&self, method: &str, params: &Value) -> Summary;
    /// Whether a request belongs to this live connection and should stop on disconnect.
    fn stop_on_disconnect(&self, _method: &str) -> bool {
        false
    }
    /// What the app calls its document in messages ("design").
    fn document(&self) -> &'static str;
    /// The event a subscribed connection is sent when the document moves ("design.changed").
    fn change_event(&self) -> &'static str;
    /// The method that answers the document's id and revision now ("document.revision").
    fn revision_method(&self) -> &'static str;
    /// Where a client reads how to talk to the channel, named when its token is refused
    /// ("docs/control-protocol.md").
    fn docs(&self) -> &'static str;
    /// The `control.capabilities` result: what this app's channel does beyond the methods every
    /// version has, for a client to find out before it relies on it (an older app answers
    /// `control.capabilities` with "unknown method").
    fn capabilities(&self) -> Value;
    /// Whether `method` with `params` is a read-only inspection query that may run without
    /// waiting behind or replacing a timed-out `pending` request on the same connection.
    fn is_read_only(&self, _method: &str, _params: &Value) -> bool {
        false
    }
    /// Work the app runs for no connection's request in particular (a plugin package job, say) that
    /// still holds something the others need. `control.pending` and `control.running` list it, so a
    /// client that is refused can see what holds the app. Each entry is a JSON object.
    fn background(&self) -> Vec<Value> {
        Vec::new()
    }
}

/// `result` with the app's background work added as `background`, when there is any.
fn with_background(mut result: Value, protocol: &dyn Protocol) -> Value {
    let jobs = protocol.background();
    if !jobs.is_empty() {
        result["background"] = Value::Array(jobs);
    }
    result
}

/// One live connection served by a [`Hub`], named in [`TOO_MANY_CONNECTIONS`] refusals so a
/// caller can see which processes hold the channel's seats (#32652).
struct ActiveClient {
    connection: u64,
    connected_at: Instant,
    last_active: Instant,
    pid: Option<u32>,
    client: Option<String>,
    subscribed: bool,
    last_method: Option<String>,
}

/// Active connections across all listeners of a [`Hub`].
#[derive(Default)]
struct ActiveClients(Mutex<Vec<ActiveClient>>);

impl ActiveClients {
    fn lock(&self) -> MutexGuard<'_, Vec<ActiveClient>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register(self: &Arc<Self>, connection: u64) -> ClientSeat {
        let now = Instant::now();
        self.lock().push(ActiveClient {
            connection,
            connected_at: now,
            last_active: now,
            pid: None,
            client: None,
            subscribed: false,
            last_method: None,
        });
        ClientSeat { clients: Arc::clone(self), connection }
    }

    fn note_request(&self, connection: u64, pid: Option<u32>, client: Option<&str>, method: &str) {
        let now = Instant::now();
        if let Some(entry) = self.lock().iter_mut().find(|c| c.connection == connection) {
            entry.last_active = now;
            if let Some(pid) = pid {
                entry.pid = Some(pid);
            }
            if let Some(client) = client
                && !client.is_empty()
            {
                entry.client = Some(client.to_owned());
            }
            if !method.is_empty() {
                entry.last_method = Some(method.chars().take(64).collect());
            }
        }
    }

    fn note_subscribed(&self, connection: u64) {
        if let Some(entry) = self.lock().iter_mut().find(|c| c.connection == connection) {
            entry.subscribed = true;
        }
    }

    fn snapshot(&self) -> Vec<Value> {
        let now = Instant::now();
        let mut entries: Vec<_> = self
            .lock()
            .iter()
            .map(|c| {
                let idle_s = now.saturating_duration_since(c.last_active).as_secs();
                let age_s = now.saturating_duration_since(c.connected_at).as_secs();
                let mut row = json!({
                    "connection": c.connection,
                    "idle_s": idle_s,
                    "age_s": age_s,
                });
                if let Some(pid) = c.pid {
                    row["pid"] = json!(pid);
                }
                if let Some(client) = &c.client {
                    row["client"] = json!(client);
                }
                if c.subscribed {
                    row["subscribed"] = json!(true);
                }
                if let Some(method) = &c.last_method {
                    row["last_method"] = json!(method);
                }
                (idle_s, c.connection, row)
            })
            .collect();
        entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        entries.into_iter().map(|(_, _, row)| row).collect()
    }
}

/// Removes an [`ActiveClient`] entry as soon as its connection ends.
struct ClientSeat {
    clients: Arc<ActiveClients>,
    connection: u64,
}

impl Drop for ClientSeat {
    fn drop(&mut self) {
        let connection = self.connection;
        self.clients.lock().retain(|c| c.connection != connection);
    }
}

/// Process id and optional client label from a request message's `client` field, falling back to
/// the `<pid>-<seq>` prefix of `owner` when older clients omit `client`.
fn client_identity(msg: &Value, owner: Option<&str>) -> (Option<u32>, Option<String>) {
    let client = msg.get("client");
    let pid = client
        .and_then(|c| c.get("pid"))
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .or_else(|| owner.and_then(|o| o.split('-').next()).and_then(|p| p.parse::<u32>().ok()));
    let name =
        client.and_then(|c| c.get("name")).and_then(Value::as_str).map(|s| s.trim().chars().take(64).collect::<String>()).filter(|s| !s.is_empty());
    (pid, name)
}

/// An app's control server: its [`Protocol`], how it wakes the window for a request, and the
/// requests every connection of its listeners has the window running (`control.running`).
pub struct Hub {
    protocol: Box<dyn Protocol>,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Longest request line accepted.
    max_line: usize,
    waits: Waits,
    watch: &'static DocumentWatch,
    running: Arc<Running>,
    open: Arc<AtomicUsize>,
    clients: Arc<ActiveClients>,
    /// Requests whose client hung up before the window answered them (#24359).
    orphans: Orphans,
}

impl Hub {
    /// A server for `protocol`'s requests; `wake` makes the window look at its requests now.
    pub fn new(protocol: impl Protocol + 'static, wake: impl Fn() + Send + Sync + 'static, max_line: usize) -> Self {
        Hub {
            protocol: Box::new(protocol),
            wake: Box::new(wake),
            max_line,
            waits: Waits::default(),
            watch: &DOCUMENT_WATCH,
            running: Arc::new(Running::new()),
            open: Arc::new(AtomicUsize::new(0)),
            clients: Arc::new(ActiveClients::default()),
            orphans: Orphans::default(),
        }
    }

    /// Other waits (tests).
    pub fn with_waits(mut self, waits: Waits) -> Self {
        self.waits = waits;
        self
    }

    /// Another document watch than the app's [`DOCUMENT_WATCH`] (tests).
    pub fn with_watch(mut self, watch: &'static DocumentWatch) -> Self {
        self.watch = watch;
        self
    }

    /// Serve `listener` with `token` on threads of their own, at most [`MAX_CONNECTIONS`]
    /// connections at once. `patient`: every request may wait as long as a batch (a person decides
    /// on it). A listener that is not on a loopback address is refused: the channel never goes on
    /// the network.
    pub fn listen(self: &Arc<Self>, listener: TcpListener, token: String, requests: Sender<ControlRequest>, patient: bool) -> std::io::Result<()> {
        self.listen_stoppable(listener, token, requests, patient).map(drop)
    }

    /// [`Hub::listen`], and a [`Stop`] that closes the listener and the connections it accepted
    /// (a channel turned off in the app's settings). Dropping the [`Stop`] leaves it serving. An
    /// error when the listener is not on loopback or the thread that accepts cannot be started.
    pub fn listen_stoppable(
        self: &Arc<Self>,
        listener: TcpListener,
        token: String,
        requests: Sender<ControlRequest>,
        patient: bool,
    ) -> std::io::Result<Stop> {
        let addr = listener.local_addr()?;
        require_loopback(addr)?;
        let (hub, open, max_line) = (Arc::clone(self), Arc::clone(&self.open), self.max_line);
        let token = Arc::new(token);
        let shared = Arc::new(Accepted::default());
        let (closed_tx, closed) = channel::<()>();
        let stop = Stop { addr, shared: Arc::clone(&shared), closed };
        // A thread the operating system refuses (its thread limit is reached) is an error here, not
        // a panic: the app notes that the channel did not start and its settings show it off.
        std::thread::Builder::new()
            .spawn(move || {
                // Dropped when this thread ends, after `accept` has dropped the listener: `Stop::stop`
                // waits for that.
                let _closed = closed_tx;
                let connections = Arc::clone(&shared);
                let clients = Arc::clone(&hub.clients);
                let auth_token = Arc::clone(&token);
                accept(
                    listener,
                    open,
                    MAX_CONNECTIONS,
                    max_line,
                    REFUSAL_DRAIN,
                    &shared,
                    Some((&clients, auth_token.as_str())),
                    &spawn_thread,
                    move |stream| hub.serve_inner(stream, &token, requests.clone(), patient, Some(Arc::clone(&connections))),
                );
            })
            .map(drop)?;
        Ok(stop)
    }
}

/// The control channel listens on loopback only: refuse any address that is not loopback, so the
/// channel never goes on the network.
fn require_loopback(addr: std::net::SocketAddr) -> std::io::Result<()> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("the control channel listens on loopback only, not {addr}")))
    }
}

/// The connections a stoppable listener accepted, so stopping it can close them too.
#[derive(Default)]
struct Accepted {
    stopped: AtomicBool,
    next: AtomicU64,
    streams: Mutex<Vec<(u64, TcpStream)>>,
}

impl Accepted {
    fn lock(&self) -> MutexGuard<'_, Vec<(u64, TcpStream)>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close_all(&self) {
        for (_, stream) in self.lock().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Stops a listener started with [`Hub::listen_stoppable`].
pub struct Stop {
    addr: std::net::SocketAddr,
    shared: Arc<Accepted>,
    closed: Receiver<()>,
}

impl Stop {
    /// The port the listener is on.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Stop accepting, close the port and end every connection it accepted. Returns once the
    /// port is closed (at most a couple of seconds), so the same port can be bound again at once.
    pub fn stop(self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        // The listener waits in `accept`: a connection of our own wakes it to see the flag.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        let _ = self.closed.recv_timeout(Duration::from_secs(2));
        self.shared.close_all();
    }
}

/// Starts the thread that serves one connection: `Err` when the operating system gives us none,
/// its thread limit reached. A parameter of [`accept`] so a test can take the threads away.
type SpawnThread = dyn Fn(Box<dyn FnOnce() + Send + 'static>) -> Result<(), std::io::Error>;

/// Starts that thread for the app.
fn spawn_thread(thread: Box<dyn FnOnce() + Send + 'static>) -> Result<(), std::io::Error> {
    std::thread::Builder::new().spawn(thread).map(drop)
}

/// Serve each connection of `listener` on a thread of its own, at most `max` at once (`open`
/// counts them). One past that is refused here, on the accepting thread, as [`refuse`] does, so the
/// client reads why instead of a reset (#10967): it has usually sent its request already. A thread
/// for each refusal is what the limit is there to prevent; a refusal holds up the next connection
/// for at most `drain` ([`REFUSAL_DRAIN`] when serving). `spawn` starts the thread that serves one
/// connection, and a connection it cannot start is refused the same way: the operating system
/// refusing a thread is a reason to close one connection, not to end the app (#26214). A [`Stop`]
/// ends it through `shared`: the connections it accepted are listed there so stopping closes them
/// too, and the listener is dropped before it returns.
#[allow(clippy::too_many_arguments)]
fn accept(
    listener: TcpListener,
    open: Arc<AtomicUsize>,
    max: usize,
    max_line: usize,
    drain: Duration,
    shared: &Arc<Accepted>,
    clients: Option<(&Arc<ActiveClients>, &str)>,
    spawn: &SpawnThread,
    handle: impl Fn(TcpStream) + Clone + Send + 'static,
) {
    for mut stream in listener.incoming().flatten() {
        if shared.stopped.load(Ordering::SeqCst) {
            break;
        }
        if open.fetch_add(1, Ordering::Relaxed) >= max {
            open.fetch_sub(1, Ordering::Relaxed);
            // A second handle only buys the read of what it already sent; the refusal goes either
            // way (#10967). Client holder metadata is disclosed only after the caller proves it
            // holds the control token (#32652).
            let mut out = stream;
            let mut reader = out.try_clone().ok().map(|socket| BufReader::new(ClientInput { socket, deadline: None, stopped: None }));
            let mut refusal = json!({"ok": false, "error": TOO_MANY_CONNECTIONS});
            if let Some((active, expected_token)) = clients
                && let Some(r) = reader.as_mut()
                && overflow_authenticated(r, expected_token, max_line, drain.min(Duration::from_millis(50)))
            {
                let list = active.snapshot();
                if !list.is_empty() {
                    refusal["limit"] = json!(max);
                    refusal["clients"] = Value::Array(list);
                }
            }
            refuse(&mut out, reader.as_mut(), &refusal, max_line, drain);
            continue;
        }
        let id = shared.next.fetch_add(1, Ordering::Relaxed);
        // The socket moves into the thread that serves the connection, so a copy goes there and the
        // one it was accepted on stays here: a connection with no thread still has to answer the
        // client, and `Stop` still has a socket to close. A socket that gives no copy cannot be
        // served on a thread at all, so it is refused here, on the socket itself (#26214).
        let serving = match stream.try_clone() {
            Ok(copy) => copy,
            Err(_) => {
                open.fetch_sub(1, Ordering::Relaxed);
                refuse(&mut stream, None, &json!({"ok": false, "error": NO_THREAD}), max_line, drain);
                continue;
            }
        };
        if let Ok(copy) = serving.try_clone() {
            shared.lock().push((id, copy));
        }
        // Stopped while this one was being accepted: it is closed with the rest.
        if shared.stopped.load(Ordering::SeqCst) {
            shared.close_all();
        }
        let (handle, serving_open, serving_shared) = (handle.clone(), Arc::clone(&open), Arc::clone(shared));
        if spawn(Box::new(move || {
            handle(serving);
            serving_open.fetch_sub(1, Ordering::Relaxed);
            serving_shared.lock().retain(|(i, _)| *i != id);
        }))
        .is_ok()
        {
            continue;
        }
        // No thread for it: its seat among `max` goes back to someone else, and the client reads
        // why instead of a reset (#26214). The socket it was accepted on never left this thread, so
        // the refusal goes out on it; a second handle only buys the read of what it already sent.
        open.fetch_sub(1, Ordering::Relaxed);
        shared.lock().retain(|(i, _)| *i != id);
        let mut reader = stream.try_clone().ok().map(|socket| BufReader::new(ClientInput { socket, deadline: None, stopped: None }));
        refuse(&mut stream, reader.as_mut(), &json!({"ok": false, "error": NO_THREAD}), max_line, drain);
    }
    // Before the caller's `Stop` hears the thread end, so the port is free by then (#14752).
    drop(listener);
}

/// Connections served at once, so a flood must not be able to spawn threads without end.
pub const MAX_CONNECTIONS: usize = 16;
/// The error a connection is refused with when the operating system gives no thread to serve it,
/// unrun, so the client reads why and sends the call again later rather than a reset (#26214).
const NO_THREAD: &str = "no thread to serve this connection: try again";
/// How long a refused connection's request is read before it is closed (see [`refuse`]).
const REFUSAL_DRAIN: Duration = Duration::from_millis(500);
/// Lines that are not JSON before the connection is closed, so garbage cannot loop forever.
const MAX_BAD_LINES: usize = 8;
/// How long a subscribed connection waits after a `design.changed` line before the next: what
/// changes meanwhile (a parameter dragged) goes out as one line, the latest (#6985).
const EVENT_GAP: Duration = Duration::from_millis(100);
/// How long a new connection has to show the token. A client connects when it has a request to
/// send, so this is plenty; one that doesn't send it loses the connection, and its seat among
/// [`MAX_CONNECTIONS`] goes to someone else.
const TOKEN_WAIT: Duration = Duration::from_secs(5);

/// A new random token: 32 bytes from the operating system, as hex.
pub fn new_token() -> Option<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// One line without its newline, or `None` at the end of the stream. A client that sends
/// gigabytes with no newline would otherwise make this thread allocate until the process is
/// killed, so the line is refused as soon as it passes `max`.
fn read_line(r: &mut impl BufRead, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let (done, used) = {
            let available = r.fill_buf()?;
            if available.is_empty() {
                return Ok((!line.is_empty()).then_some(line));
            }
            let newline = available.iter().position(|b| *b == b'\n');
            let len = newline.unwrap_or(available.len());
            if len > max.saturating_sub(line.len()) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request too large"));
            }
            line.extend_from_slice(&available[..len]);
            (newline.is_some(), len + usize::from(newline.is_some()))
        };
        r.consume(used);
        if done {
            return Ok(Some(line));
        }
    }
}

/// A reply line, written to the socket at once. `writeln!` with a JSON value hands the socket each
/// of its pieces apart, a system call for every string, number and comma: half a second for a
/// design's component tree when it has thousands of components.
fn send(out: &mut impl Write, reply: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(reply).map_err(std::io::Error::other)?;
    line.push(b'\n');
    out.write_all(&line)
}

/// The `"token"` of a request line that is a JSON object, read without building the rest of it.
/// Until a connection shows the token, a line costs only its own bytes: parsed whole, a 16 MiB
/// line of `[0,0,…]` is hundreds of MB, and 16 such connections could exhaust memory before any
/// token was checked.
fn token_of(line: &str) -> Option<String> {
    struct Token;
    impl<'de> serde::de::Visitor<'de> for Token {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a request object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut token = None;
            while let Some(key) = map.next_key::<String>()? {
                if key == "token" {
                    token = Some(map.next_value::<String>()?);
                } else {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(token)
        }
    }
    let mut de = serde_json::Deserializer::from_str(line);
    let token = serde::Deserializer::deserialize_map(&mut de, Token).ok()?;
    de.end().ok()?;
    token
}

/// The reply to a connection that didn't show the token, naming the app's `docs`; the
/// connection is then closed.
fn unauthorized(docs: &str) -> Value {
    json!({"ok": false, "error": format!("unauthorized: send the control token as \"token\" (see {docs})")})
}

/// Authenticate an overflow connection within a short bounded wait before disclosing active
/// client metadata in a `TOO_MANY_CONNECTIONS` refusal (#32652).
fn overflow_authenticated(reader: &mut BufReader<ClientInput>, token: &str, max_line: usize, wait: Duration) -> bool {
    reader.get_mut().deadline = Some(Instant::now() + wait);
    loop {
        match read_line(reader, max_line) {
            Ok(Some(raw)) => {
                let line = String::from_utf8_lossy(&raw);
                if line.trim().is_empty() {
                    continue;
                }
                return token_of(&line).is_some_and(|t| tokens_match(&t, token));
            }
            Ok(None) | Err(_) => return false,
        }
    }
}

/// Refuse the connection: the reply, then the end of what we send, then what the client had
/// already sent read and dropped (for `drain` at most, and at most a request's length, `max_line`,
/// which a connection refused before reading anything may have on its way). Closing a socket with
/// unread input resets the connection, and a reset can reach the client before it has read the
/// refusal. Reading needs a second handle of the socket: `reader` is `None` when there is none,
/// and the refusal still goes out before the connection ends.
fn refuse(out: &mut TcpStream, reader: Option<&mut BufReader<ClientInput>>, reply: &Value, max_line: usize, drain: Duration) {
    use std::io::Read;
    let _ = send(out, reply);
    let _ = out.shutdown(std::net::Shutdown::Write);
    if let Some(reader) = reader {
        reader.get_mut().deadline = Some(Instant::now() + drain);
        let _ = std::io::copy(&mut reader.by_ref().take((max_line as u64).saturating_add(1)), &mut std::io::sink());
    }
}

/// What a client sends. Until it shows the token, all of its reads share one deadline, so neither
/// blank lines nor a line sent a byte at a time buy it more time. After that it may stay idle as
/// long as it likes.
struct ClientInput {
    socket: TcpStream,
    deadline: Option<Instant>,
    stopped: Option<Arc<Accepted>>,
}

impl ClientInput {
    fn stop_requested(&self) -> bool {
        cfg!(windows) && self.stopped.as_ref().is_some_and(|connections| connections.stopped.load(Ordering::SeqCst))
    }

    /// No deadline any more: the client showed the token.
    fn admit(&mut self) -> std::io::Result<()> {
        self.deadline = None;
        self.socket.set_read_timeout(None)
    }

    /// Wait for a request's reply: `Ok(None)` when `wait` runs out first, the window hands the
    /// request to another program (`job` delegated: the client then follows it with
    /// `control.pending`, which shows its progress from the first update), or the window drops the
    /// request; an error once the client hangs up. While the window works on it, look for EOF
    /// without consuming the next line. A client's unread pipelined input can mask EOF. A client
    /// that closes only its sending side counts as gone too: it is read for no more requests.
    fn wait_for_reply(&self, reply: &Receiver<Value>, job: &Ticket, wait: Duration) -> std::io::Result<Option<Value>> {
        const CHECK_INTERVAL: Duration = Duration::from_millis(100);
        const PEEK_WAIT: Duration = Duration::from_millis(1);
        let start = Instant::now();
        loop {
            let left = wait.saturating_sub(start.elapsed());
            match reply.recv_timeout(left.min(CHECK_INTERVAL)) {
                Ok(reply) => return Ok(Some(reply)),
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }

            if self.stop_requested() {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            self.socket.set_read_timeout(Some(PEEK_WAIT))?;
            let probe = self.socket.peek(&mut [0u8; 1]);
            self.socket.set_read_timeout(None)?;
            match probe {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
            if start.elapsed() >= wait || job.is_delegated() {
                return Ok(None);
            }
        }
    }
}

impl std::io::Read for ClientInput {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // On Windows, shutdown can leave an already-blocked receive waiting even
        // on the same socket handle. Only a stoppable listener needs these bounded
        // waits: their timeouts stay internal while it is live, including idle
        // authenticated clients. The token still has its one absolute deadline.
        #[cfg(windows)]
        if self.stopped.is_some() && !buf.is_empty() {
            const STOP_POLL: Duration = Duration::from_millis(100);
            loop {
                if self.stop_requested() {
                    return Ok(0);
                }
                let wait = match self.deadline {
                    Some(deadline) => {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return Err(std::io::ErrorKind::TimedOut.into());
                        }
                        left.min(STOP_POLL)
                    }
                    None => STOP_POLL,
                };
                self.socket.set_read_timeout(Some(wait))?;
                match self.socket.read(buf) {
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                    result => return result,
                }
            }
        }
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.socket.set_read_timeout(Some(left))?;
        }
        self.socket.read(buf)
    }
}

/// How long a request waits for the app's reply: most requests, and a batch (or every request,
/// on a patient connection); and how long a new connection has to show the token.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    pub short: Duration,
    pub long: Duration,
    pub token: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Waits { short: Duration::from_secs(60), long: crate::LONG_WAIT, token: TOKEN_WAIT }
    }
}

/// A request that timed out but is still running in the app (#1618): its id and method, and where
/// its reply will land.
struct Pending {
    id: Value,
    method: String,
    /// The request in messages ("`engine.execute` (solid.fillet)").
    what: String,
    reply: Receiver<Value>,
    /// Where it is in the app, to cancel it (`control.cancel`).
    job: Arc<Ticket>,
}

fn format_cancel_outcome(id: Value, method: String, what: &str, outcome: Cancel, document: &str) -> Value {
    let note = match outcome {
        Cancel::Removed => format!("cancelled: {what} was still waiting its turn and will not run; nothing was applied"),
        Cancel::Stopped { writes_file: false } => format!("stopped: {what} was computing off the window thread; nothing was applied"),
        Cancel::Stopped { writes_file: true } => {
            format!("stopped: {what} was computing on a copy of the {document}, which is unchanged; its worker may still write the file")
        }
        Cancel::Already => format!("{what} was already cancelled or stopped; nothing of it was applied"),
        Cancel::Asked => format!("asked to stop: {what} is done by another program; its reply says whether it stopped"),
        Cancel::Running => {
            return json!({"ok": false, "cancellable": false, "error": format!(
                "cannot be cancelled: {what} already runs in the app (on its window thread, or as a file it opens) and will \
                 still finish; ask `control.pending` for its result. Only a request still waiting its turn, or a change or \
                 export computing off the window thread, can be cancelled"
            )});
        }
    };
    let how = match outcome {
        Cancel::Removed => "removed",
        Cancel::Stopped { .. } => "stopped",
        Cancel::Asked => "asked",
        _ => "already",
    };
    json!({"ok": true, "result": {"cancelled": id, "method": Some(method), "outcome": how, "note": note}})
}

/// `control.cancel {id?}`: cancel the request this connection still waits for (the one
/// `control.pending` reports; `id`, when given, must name it). A connection can only cancel its
/// own requests. Waiting its turn, it is removed; computing off the window thread, it is stopped
/// as the app's Stop stops it. Either way nothing of it is applied and the connection is free.
/// One that runs on the window thread can't be cancelled; one that finished is answered.
fn cancel(pending: &mut Option<Pending>, late: Option<Value>, id: Option<&Value>, document: &str) -> Value {
    let id = id.filter(|v| !v.is_null());
    let mine = pending.as_ref().filter(|p| id.is_none_or(|id| *id == p.id));
    let Some(p) = mine else {
        return match id {
            None => json!({"ok": true, "result": {"cancelled": null, "note": "nothing to cancel: no request of this connection is running"}}),
            Some(id) => json!({"ok": false, "error": format!(
                "nothing to cancel: request {} is not running on this connection (a connection can only cancel its own requests)",
                id.to_string().chars().take(64).collect::<String>()
            )}),
        };
    };
    let (what, id, method) = (format!("request {} ({})", p.id, p.what), p.id.clone(), p.method.clone());
    let finished = |p: Pending, reply: Value| {
        json!({"ok": true, "result": {"cancelled": null, "pending": p.id, "method": p.method, "done": true, "reply": reply,
            "note": format!("nothing to cancel: {what} had already finished; its reply is here")}})
    };
    if let Some(reply) = late {
        return pending.take().map_or(Value::Null, |p| finished(p, reply));
    }
    // Answered already: it finished, whatever cancelling it now would say.
    if let Ok(reply) = p.reply.try_recv() {
        return pending.take().map_or(Value::Null, |p| finished(p, reply));
    }
    let outcome = p.job.cancel();
    // Asked, the other program still answers: its reply stays pending.
    if !matches!(outcome, Cancel::Running | Cancel::Asked) {
        let _ = pending.take();
    }
    format_cancel_outcome(id, method, &what, outcome, document)
}

/// Every request the app has been sent and not answered yet, from every connection, for
/// `control.running` (#3654). Each connection's own thread answers that, so it never waits behind
/// a running request.
struct Running {
    list: Mutex<Vec<InFlight>>,
    connections: AtomicU64,
    keys: AtomicU64,
}

/// What `control.running` says about a request: never its parameters beyond the command id.
struct InFlight {
    key: u64,
    connection: u64,
    id: Value,
    method: String,
    command: Option<&'static str>,
    steps: Option<usize>,
    since: Instant,
    started: Arc<AtomicBool>,
    owner: Option<String>,
    ticket: Arc<Ticket>,
}

impl Running {
    fn new() -> Self {
        Running { list: Mutex::new(Vec::new()), connections: AtomicU64::new(0), keys: AtomicU64::new(0) }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<InFlight>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// List `req`, sent on `connection`, until the returned ticket is dropped; `command` and
    /// `steps` as the app's [`Protocol`] summarised it.
    fn add(
        self: &Arc<Self>,
        connection: u64,
        id: &Value,
        req: &ControlRequest,
        command: Option<&'static str>,
        steps: Option<usize>,
        owner: Option<String>,
    ) -> Listing {
        let key = self.keys.fetch_add(1, Ordering::Relaxed);
        // Ids and methods come from the client: only short ones are repeated to the others.
        let id = match id {
            Value::Number(_) => id.clone(),
            Value::String(s) if s.len() <= 64 => id.clone(),
            _ => Value::Null,
        };
        let method = req.method.chars().take(64).collect();
        let started = req.started.clone();
        let ticket = Arc::clone(&req.ticket);
        self.lock().push(InFlight { key, connection, id, method, command, steps, since: Instant::now(), started, owner, ticket });
        Listing { running: Arc::clone(self), key }
    }

    /// The requests of connections other than `asker`'s, as `control.running` lists them.
    fn others(&self, asker: u64) -> Vec<Value> {
        let rows = self.result(asker);
        rows.get("running").and_then(Value::as_array).into_iter().flatten().filter(|r| r.get("self").is_none()).cloned().collect()
    }

    /// `control.cancel {connection, id?}` from `asker`'s connection: cancel the request another
    /// connection of this app (so with its token) has running, as that connection would. Waiting
    /// its turn it is removed, computing off the window thread it is stopped; on the window thread
    /// it cannot be. Its own connection's `control.pending` then reports how it ended.
    fn cancel_other(&self, asker: u64, connection: u64, id: Option<&Value>) -> Value {
        let id = id.filter(|v| !v.is_null());
        let found = self
            .lock()
            .iter()
            .find(|e| e.connection == connection && id.is_none_or(|id| *id == e.id))
            .map(|e| (e.id.clone(), e.method.clone(), Arc::clone(&e.ticket)));
        let Some((id, method, job)) = found else {
            return json!({"ok": false, "error": format!(
                "nothing to cancel: connection {connection} has no such request running (control.running lists them)"
            )});
        };
        let (outcome, note) = match job.cancel() {
            Cancel::Removed => ("removed", "cancelled: it was still waiting its turn and will not run; nothing was applied"),
            Cancel::Stopped { .. } => ("stopped", "stopped: it was computing off the window thread; nothing was applied"),
            Cancel::Already => ("already", "it was already cancelled or stopped; nothing of it was applied"),
            Cancel::Asked => ("asked", "asked to stop: it is done by another program; its connection gets the reply, which says whether it stopped"),
            Cancel::Running => {
                return json!({"ok": false, "cancellable": false, "error": format!(
                    "cannot be cancelled: request {id} of connection {connection} is running on the app's window thread; it finishes and its connection gets the reply"
                )});
            }
        };
        json!({"ok": true, "result": {"cancelled": id, "connection": connection, "by": asker, "method": method, "outcome": outcome, "note": note}})
    }

    /// Cancel an active request owned by `owner` (from an authorized out-of-band side channel of
    /// the same client [`Connection`]).
    fn cancel_by_owner(&self, owner: &str, document: &str) -> Option<Value> {
        let found = {
            let list = self.lock();
            list.iter().rev().find(|e| e.owner.as_deref() == Some(owner)).map(|e| (e.id.clone(), e.method.clone(), Arc::clone(&e.ticket)))
        };
        let (id, method, ticket) = found?;
        let what = format!("request {id} (`{method}`)");
        let outcome = ticket.cancel();
        Some(format_cancel_outcome(id, method, &what, outcome, document))
    }

    /// The `control.running` result, as `asker`'s connection sees it.
    fn result(&self, asker: u64) -> Value {
        let rows: Vec<Value> = self
            .lock()
            .iter()
            .map(|e| {
                let mut r = json!({
                    "connection": e.connection,
                    "id": e.id,
                    "method": e.method,
                    "running_s": (e.since.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                    "queued": !e.started.load(Ordering::Relaxed),
                });
                if let Some(c) = e.command {
                    r["command"] = json!(c);
                }
                if let Some(n) = e.steps {
                    r["steps"] = json!(n);
                }
                if e.connection == asker {
                    r["self"] = json!(true);
                }
                r
            })
            .collect();
        json!({"running": rows})
    }
}

/// Requests whose client hung up while the window still had them (#24359). The connection gives
/// its seat back at once, as a client that hangs up and connects again would otherwise lock every
/// client out once [`MAX_CONNECTIONS`] such requests wait (for up to an hour on a patient
/// listener). The request itself was not cancelled, so it still runs, as a timed-out one does
/// (#1618), and `control.running` lists it until the window answers. Each one is only its reply's
/// receiver and its listing: no thread waits for it, so hanging up costs no thread. Requests that
/// were answered leave when `control.running` is asked, and when another one joins.
#[derive(Default)]
struct Orphans(Mutex<Vec<(Receiver<Value>, Listing)>>);

impl Orphans {
    fn lock(&self) -> MutexGuard<'_, Vec<(Receiver<Value>, Listing)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep `ticket` listed until `reply` arrives.
    fn keep(&self, reply: Receiver<Value>, ticket: Listing) {
        let mut orphans = self.lock();
        orphans.retain(Self::unanswered);
        orphans.push((reply, ticket));
    }

    /// Drop the ones the window has answered (or dropped).
    fn prune(&self) {
        self.lock().retain(Self::unanswered);
    }

    fn unanswered((reply, _): &(Receiver<Value>, Listing)) -> bool {
        matches!(reply.try_recv(), Err(TryRecvError::Empty))
    }
}

/// A listed request; dropped when its reply arrives.
struct Listing {
    running: Arc<Running>,
    key: u64,
}

impl Drop for Listing {
    fn drop(&mut self) {
        let key = self.key;
        self.running.lock().retain(|e| e.key != key);
    }
}

/// The reply to a timed-out request, received on a thread of its own so the request stays listed
/// until the app answers, also once its connection has closed (#3654).
fn watch(reply: Receiver<Value>, ticket: Listing) -> Receiver<Value> {
    let (late_tx, late_rx) = channel();
    // A small thread per timed-out request (each connection has at most one). If none can be
    // made, the reply is lost and `control.pending` says the app ended the request without one.
    // The reply is passed on before the request leaves the list: once `control.running` no longer
    // shows it, its connection's `control.pending` has it.
    let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || {
        if let Ok(v) = reply.recv() {
            let _ = late_tx.send(v);
        }
        drop(late_tx);
        drop(ticket);
    });
    late_rx
}

/// The reply text for a request that outlasts its wait. A request that only reads changes
/// nothing when it finishes; an export or a save still writes its file, and any other request
/// still applies, as it was not cancelled.
pub fn timeout_message(what: &str, effect: Effect, document: &str) -> String {
    match effect {
        Effect::ReadsOnly => {
            format!("timeout: {what} is still running in the app ({}); ask `control.pending` for its answer", effect.when_done(document))
        }
        Effect::WritesFile => format!(
            "timeout: {what} is still running in the app and will still write the file when it finishes (it was not cancelled: \
             don't send it again; the {document} does not change); ask `control.pending` for its result, or `control.cancel` to \
             cancel it"
        ),
        Effect::Changes => format!(
            "timeout: {what} is still running in the app and will still apply when it finishes (it was not cancelled: don't send it \
             again); ask `control.pending` for its result, or `control.cancel` to cancel it"
        ),
    }
}

/// The reply text for a request refused because an earlier one on the connection still runs.
fn busy_message(p: &Pending, method: &str) -> String {
    let method: String = method.chars().take(128).collect();
    format!(
        "busy: request {} ({}) is still running, so `{method}` was not run; ask `control.pending` for that request's result, then \
         send this one again",
        p.id, p.what
    )
}

/// A subscribed connection's socket, for its replies and its events: each line is written whole
/// and alone, so an event never lands inside a reply (#6985).
struct Lines {
    socket: TcpStream,
    turn: Mutex<()>,
}

impl Lines {
    fn send(&self, line: &Value) -> std::io::Result<()> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        send(&mut &self.socket, line)
    }
}

/// A subscribed connection's seat on the watch: it leaves exactly once, whichever thread sees
/// the connection's end first — the connection's own thread at the end of the stream, or the
/// events thread at the first write a closed client refuses. The seat used to wait for the
/// events thread alone, and that thread only leaves its wait when the design moves, so the
/// count could outlive the connection by a second or more (#8315).
struct Seat(Mutex<Option<Subscriber>>);

impl Seat {
    fn new(counted: Subscriber) -> Self {
        Seat(Mutex::new(Some(counted)))
    }

    /// Leave the watch now: the seat goes once, whoever gets here first.
    fn release(&self) {
        let counted = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(counted);
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.release();
    }
}

/// A connection's `control.subscribe` (#6985): its events and `design.changed` lines, sent from a
/// thread of their own until the connection ends.
struct Subscription {
    lines: Arc<Lines>,
    stop: Arc<AtomicBool>,
    seat: Arc<Seat>,
}

impl Subscription {
    /// Write `reply`, the window's answer to `control.subscribe` naming the design `seen`, on
    /// `out`, then send `design`'s changes after it: the reply goes out before any event. `None`,
    /// with nothing written, when no thread or socket was left for the events.
    fn start(
        watch: &'static DocumentWatch,
        event: &'static str,
        counted: Subscriber,
        out: &TcpStream,
        seen: (String, u64),
        reply: &Value,
    ) -> Option<(Self, std::io::Result<()>)> {
        let lines = Arc::new(Lines { socket: out.try_clone().ok()?, turn: Mutex::new(()) });
        let stop = Arc::new(AtomicBool::new(false));
        let (from, changes) = (counted.from(), counted.changes());
        let seen = (seen, in_progress_of(reply));
        let seat = Arc::new(Seat::new(counted));
        let first = lines.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let (l, s, watch_seat) = (lines.clone(), stop.clone(), Arc::clone(&seat));
        // The connection's seat on the watch rides the events thread: it leaves when the thread
        // does, so the next failed write to a closed client retires it even while the connection's
        // own thread is slow to see the end of the stream (#7226). The connection's own thread
        // leaves it too, so a closed connection stops counting at once (#8315).
        std::thread::Builder::new().stack_size(64 * 1024).spawn(move || send_events(watch, event, &l, &s, seen, from, changes, watch_seat)).ok()?;
        let sent = send(&mut &lines.socket, reply);
        drop(first);
        Some((Subscription { lines, stop, seat }, sent))
    }
}

/// The design a `control.subscribe` reply names.
fn document_of(reply: &Value) -> Option<(String, u64)> {
    let result = reply.get("result")?;
    Some((result.get("document_id")?.as_str()?.to_string(), result.get("revision")?.as_u64()?))
}

/// Whether a `control.subscribe` reply says a live edit (a sketch drag) is open (#25965).
fn in_progress_of(reply: &Value) -> bool {
    reply.get("result").and_then(|result| result.get("in_progress")).and_then(Value::as_bool) == Some(true)
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The seat on the watch goes now: the connection is over, and nothing counts it any more
        // (#8315).
        self.seat.release();
        // The socket closes now, not when the thread next looks; a line blocked on a client that
        // stopped reading ends too.
        let _ = self.lines.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// The events of a subscribed connection, until `stop`. From `cursor` (the subscriber's first
/// posted event), each round sends `events.dropped` if the connection fell behind the watch's
/// bound, then the one-off events posted since, in order; then the `design.changed` line if the
/// design differs from the last one the connection was told of (`seen`, with whether a live edit
/// was open), after those events. With `changes` (`control.subscribe {"changes": true}`, #25222)
/// that line also carries `changes`: the revision they count from (`since`, the one in `seen`)
/// and the features created, changed and deleted since then, or null where the watch does not
/// know them. While a live edit (a sketch drag) is open, the line carries `"in_progress": true`;
/// its end is a line without it, even when the revision did not move (#25965).
/// Holds the connection's seat on the watch (`seat`), which it leaves when the thread ends: on
/// `stop`, or on the first write a closed client refuses (#7226).
#[allow(clippy::too_many_arguments)]
fn send_events(
    watch: &DocumentWatch,
    event: &str,
    lines: &Lines,
    stop: &AtomicBool,
    seen: ((String, u64), bool),
    mut cursor: u64,
    changes: bool,
    seat: Arc<Seat>,
) {
    let (mut seen, mut seen_in_progress) = seen;
    'events: while !stop.load(Ordering::Relaxed) {
        let n = watch.next_live(&seen, seen_in_progress, cursor, stop, Duration::from_secs(1));
        cursor = n.cursor;
        if n.dropped > 0 && lines.send(&json!({"event": "events.dropped", "params": {"count": n.dropped}})).is_err() {
            break;
        }
        for posted in &n.events {
            if lines.send(posted).is_err() {
                break 'events;
            }
        }
        let Some(now) = n.design.filter(|now| *now != seen || n.in_progress != seen_in_progress) else { continue };
        let mut params = json!({"document_id": now.0, "revision": now.1});
        if changes && let Some(fields) = params.as_object_mut() {
            let since = seen.1;
            fields.insert("changes".into(), watch.changes(&seen, &now).map_or(Value::Null, |c| json!({"since": since, "features": c.to_json()})));
        }
        if n.in_progress
            && let Some(fields) = params.as_object_mut()
        {
            fields.insert("in_progress".into(), Value::Bool(true));
        }
        if lines.send(&json!({"event": event, "params": params})).is_err() {
            break;
        }
        (seen, seen_in_progress) = (now, n.in_progress);
        std::thread::sleep(EVENT_GAP);
    }
    // The client is gone: it is not counted on the watch any more, whatever the connection's own
    // thread still has to notice (#8315).
    seat.release();
}

/// Write `reply` on the connection: through its subscription once it has one.
fn answer(out: &mut TcpStream, events: Option<&Subscription>, reply: &Value) -> std::io::Result<()> {
    match events {
        Some(e) => e.lines.send(reply),
        None => send(out, reply),
    }
}

impl Hub {
    /// Serve one connection until it closes: the token first, then one request per line, each
    /// sent to the window on `requests` and its reply written back.
    pub fn serve(&self, stream: TcpStream, token: &str, requests: Sender<ControlRequest>, patient: bool) {
        self.serve_inner(stream, token, requests, patient, None);
    }

    fn serve_inner(&self, stream: TcpStream, token: &str, requests: Sender<ControlRequest>, patient: bool, stopped: Option<Arc<Accepted>>) {
        let (waits, running, documents, tx) = (self.waits, &self.running, self.watch, requests);
        let connection = running.connections.fetch_add(1, Ordering::Relaxed) + 1;
        let _client_seat = self.clients.register(connection);
        let Ok(read) = stream.try_clone() else { return };
        let connection_owner = Arc::new(());
        let mut out = stream;
        let mut reader = BufReader::new(ClientInput { socket: read, deadline: Some(Instant::now() + waits.token), stopped });
        let mut bad = 0usize;
        let mut authenticated = false;
        let mut pending: Option<Pending> = None;
        let mut events: Option<Subscription> = None;
        loop {
            // A first `control.subscribe` on its way to the window (#6985).
            let mut joining = None;
            let input = read_line(&mut reader, self.max_line);
            // A stop-induced EOF must not turn a buffered partial line into a request.
            if reader.get_ref().stop_requested() {
                break;
            }
            let raw = match input {
                Ok(Some(l)) => l,
                Ok(None) => break,
                // Closed without a word: a client that connected early and only now sends its first
                // request would read a line here as the reply to it. It finds the connection closed
                // and opens another.
                Err(e) if !authenticated && matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => break,
                Err(e) => {
                    let _ = answer(&mut out, events.as_ref(), &json!({"ok": false, "error": e.to_string()}));
                    break;
                }
            };
            // Bytes that are not UTF-8 are replaced only to find a blank line and the token, so a
            // request in another encoding is told what is wrong with it, not that it is
            // unauthorized. The request itself is read from the bytes, below.
            let line = String::from_utf8_lossy(&raw);
            if line.trim().is_empty() {
                continue;
            }
            // The first request must carry the token; later ones on the same connection may.
            if !authenticated {
                match token_of(&line) {
                    Some(t) if tokens_match(&t, token) => {
                        if reader.get_mut().admit().is_err() {
                            break;
                        }
                        authenticated = true;
                    }
                    _ => {
                        refuse(&mut out, Some(&mut reader), &unauthorized(self.protocol.docs()), self.max_line, REFUSAL_DRAIN);
                        break;
                    }
                }
            }
            // A line that is not UTF-8 is not JSON. Read with its other bytes replaced it was run
            // with text the client never sent: `file.save_as` with a path in a legacy code page
            // saved under another name.
            let request = match std::str::from_utf8(&raw) {
                Ok(text) => serde_json::from_str::<Value>(text).map_err(|e| e.to_string()),
                Err(_) => Err("the request is not UTF-8".to_string()),
            };
            let reply = match request {
                Ok(msg) => {
                    let id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
                    let params = msg.get("params").cloned().unwrap_or(json!({}));
                    let owner = msg.get("owner").and_then(Value::as_str).map(|s| s.chars().take(64).collect::<String>());
                    let (pid, client_name) = client_identity(&msg, owner.as_deref());
                    self.clients.note_request(connection, pid, client_name.as_deref(), &method);
                    let read_only = self.protocol.is_read_only(&method, &params);
                    // A request that timed out may have finished since (#1618). `control.running`,
                    // `control.capabilities`, and read-only inspection queries leave that reply where it is.
                    let inspect_only = matches!(method.as_str(), "control.running" | "control.capabilities") || read_only;
                    let late = pending.as_ref().filter(|_| !inspect_only).and_then(|p| match p.reply.try_recv() {
                        Ok(reply) => Some(reply),
                        Err(TryRecvError::Disconnected) => Some(json!({"ok": false, "error": "the app ended the request without a reply"})),
                        Err(TryRecvError::Empty) => None,
                    });
                    let mut r = if method == "control.running" {
                        self.orphans.prune();
                        json!({"ok": true, "result": with_background(running.result(connection), &*self.protocol)})
                    } else if method == "control.capabilities" {
                        let mut capabilities = self.protocol.capabilities();
                        // Every request of a patient connection waits as long as a batch: a client
                        // reads that, so it does not give up on its reply first.
                        if patient && let Some(c) = capabilities.as_object_mut() {
                            c.insert("patient_wait_ms".into(), json!(u64::try_from(waits.long.as_millis()).unwrap_or(u64::MAX)));
                        }
                        json!({"ok": true, "result": capabilities})
                    } else if method == "control.cancel"
                        && late.is_none()
                        && let Some(other) = params.get("connection").and_then(Value::as_u64).filter(|c| *c != connection)
                    {
                        // Another connection's request: an agent that reconnected (a new MCP
                        // session on the same bridge token) can stop what its old one left running.
                        let r = running.cancel_other(connection, other, params.get("id"));
                        (self.wake)();
                        r
                    } else if method == "control.cancel" {
                        let r = if pending.is_none()
                            && params.get("id").is_none_or(Value::is_null)
                            && let Some(target_owner) = params.get("owner").and_then(Value::as_str)
                            && let Some(cancelled) = running.cancel_by_owner(target_owner, self.protocol.document())
                        {
                            cancelled
                        } else {
                            cancel(&mut pending, late, params.get("id"), self.protocol.document())
                        };
                        (self.wake)();
                        r
                    } else if method == "control.pending" {
                        match (pending.take(), late) {
                            (None, _) => {
                                // What other connections of this app have running (#3654): a client
                                // that reconnected sees its old connection's request, not "nothing".
                                let mut r = json!({"pending": null});
                                let others = running.others(connection);
                                if !others.is_empty() {
                                    r["note"] = json!(format!(
                                        "nothing of this connection is running; {} request(s) of other connections are (cancel one with control.cancel {{connection, id}})",
                                        others.len()
                                    ));
                                    r["others"] = Value::Array(others);
                                }
                                json!({"ok": true, "result": with_background(r, &*self.protocol)})
                            }
                            (Some(p), Some(reply)) => {
                                json!({"ok": true, "result": with_background(json!({"pending": p.id, "method": p.method, "done": true, "reply": reply}), &*self.protocol)})
                            }
                            (Some(p), None) => {
                                let mut state = json!({"pending": p.id, "method": p.method, "done": false});
                                if let Some(progress) = p.job.progress() {
                                    state["progress"] = json!({"done": progress.done, "total": progress.total, "message": progress.message});
                                }
                                let r = json!({"ok": true, "result": with_background(state, &*self.protocol)});
                                pending = Some(p);
                                r
                            }
                        }
                    } else if let Some(p) = pending.as_ref().filter(|_| !read_only && late.is_none()) {
                        // Nothing more is queued behind it, to run unseen when it ends.
                        json!({"ok": false, "busy": true, "error": busy_message(p, &method)})
                    } else if method == "control.subscribe" && events.is_some() {
                        if late.is_some() {
                            // As below: finished, and the client moved on without asking.
                            pending = None;
                        }
                        // Its events already say how the design moves; a second answer could only
                        // arrive behind a newer one.
                        {
                            let (event, revision, document) =
                                (self.protocol.change_event(), self.protocol.revision_method(), self.protocol.document());
                            json!({"ok": false, "error": format!("already subscribed: this connection is sent {event} lines; ask {revision} for the {document} now")})
                        }
                    } else {
                        if !read_only && late.is_some() {
                            // Finished, and the client moved on without asking: it is dropped.
                            pending = None;
                        }
                        // A batch replaces many short requests: the whole of it may take long (#743).
                        let Summary { what, effect, command, steps, long } = self.protocol.summary(&method, &params);
                        let wait = if patient || long { waits.long } else { waits.short };
                        // Counted before the window answers, so it publishes every change from its
                        // answer on; with the features that changed, if the connection asked (#25222).
                        let changes = params.get("changes").and_then(Value::as_bool).unwrap_or(false);
                        joining = (method == "control.subscribe").then(|| documents.join_with(changes));
                        let (mut req, rrx) = ControlRequest::new(method.clone(), params);
                        req.connection = Some(Arc::downgrade(&connection_owner));
                        let job = Arc::clone(&req.ticket);
                        let ticket = running.add(connection, &id, &req, command, steps, owner);
                        if reader.get_ref().stop_requested() {
                            break;
                        }
                        if tx.send(req).is_err() {
                            break;
                        }
                        (self.wake)();
                        match reader.get_ref().wait_for_reply(&rrx, &job, wait) {
                            Ok(Some(r)) => r,
                            Ok(None) => {
                                let r = json!({"ok": false, "running": true, "error": timeout_message(&what, effect, self.protocol.document())});
                                if pending.is_none() {
                                    pending = Some(Pending { id: id.clone(), method, what, reply: watch(rrx, ticket), job });
                                } else {
                                    self.orphans.keep(rrx, ticket);
                                }
                                r
                            }
                            // The client hung up: the seat goes now, not when the window answers
                            // (#24359). A request this connection owns stops with it; any other
                            // still runs, as it would have, and stays listed until it is answered.
                            Err(_) => {
                                if self.protocol.stop_on_disconnect(&method) {
                                    job.stop();
                                } else {
                                    self.orphans.keep(rrx, ticket);
                                }
                                break;
                            }
                        }
                    };
                    if let Some(o) = r.as_object_mut() {
                        o.insert("id".into(), id);
                    }
                    r
                }
                Err(e) => {
                    bad += 1;
                    json!({"ok": false, "error": format!("bad JSON: {e}")})
                }
            };
            // Subscribed once the window named the design (not when it refused or timed out).
            let sent = match joining.zip(document_of(&reply)) {
                Some((counted, seen)) => match Subscription::start(documents, self.protocol.change_event(), counted, &out, seen, &reply) {
                    Some((subscription, sent)) => {
                        self.clients.note_subscribed(connection);
                        events = Some(subscription);
                        sent
                    }
                    None => send(
                        &mut out,
                        &json!({"id": reply.get("id"), "ok": false, "error": "not subscribed: no thread or socket left for the events"}),
                    ),
                },
                None => answer(&mut out, events.as_ref(), &reply),
            };
            if sent.is_err() {
                break;
            }
            if bad >= MAX_BAD_LINES {
                break;
            }
        }
        // End what we send before the socket goes: closing one whose input the client has already
        // half-closed resets it, and on Windows that reset reaches the client as error 10054 in
        // place of the clean end of stream (`refuse` ends the same way, for the same reason). A
        // client that hung up while its request ran, and is waiting to see how its connection
        // ended, reads an end instead of a reset.
        let _ = out.shutdown(std::net::Shutdown::Write);
        // The window can discard work owned by this connection even with no requests left.
        drop(connection_owner);
        if let Some(pending) = pending.filter(|p| self.protocol.stop_on_disconnect(&p.method)) {
            pending.job.stop();
        }
        if authenticated {
            (self.wake)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest request line, as an app might accept.
    const MAX_LINE: usize = 16 << 20;

    /// An app whose requests all may change its document and take the short wait.
    struct Plain;

    impl Protocol for Plain {
        fn summary(&self, method: &str, _: &Value) -> Summary {
            Summary { what: format!("`{method}`"), effect: Effect::Changes, command: None, steps: None, long: false }
        }
        fn stop_on_disconnect(&self, method: &str) -> bool {
            method == "test.connection_owned"
        }
        fn document(&self) -> &'static str {
            "design"
        }
        fn change_event(&self) -> &'static str {
            "design.changed"
        }
        fn revision_method(&self) -> &'static str {
            "document.revision"
        }
        fn docs(&self) -> &'static str {
            "docs/control-protocol.md"
        }
        fn capabilities(&self) -> Value {
            json!({})
        }
    }

    /// An app with a job of its own running: `control.pending` and `control.running` name it.
    struct Busy;

    impl Protocol for Busy {
        fn summary(&self, method: &str, p: &Value) -> Summary {
            Plain.summary(method, p)
        }
        fn document(&self) -> &'static str {
            "design"
        }
        fn change_event(&self) -> &'static str {
            "design.changed"
        }
        fn revision_method(&self) -> &'static str {
            "document.revision"
        }
        fn docs(&self) -> &'static str {
            "docs/control-protocol.md"
        }
        fn capabilities(&self) -> Value {
            json!({})
        }
        fn background(&self) -> Vec<Value> {
            vec![json!({"job": "package", "command": "plugin.install"})]
        }
    }

    #[test]
    fn background_work_is_listed_only_when_there_is_some() {
        let plain = with_background(json!({"pending": null}), &Plain);
        assert_eq!(plain, json!({"pending": null}));
        let busy = with_background(json!({"pending": null}), &Busy);
        assert_eq!(busy["background"][0]["command"], "plugin.install", "{busy}");
        assert_eq!(busy["pending"], Value::Null);
    }

    /// A server for [`Plain`] with these waits and this document watch.
    fn hub(waits: Waits, watch: &'static DocumentWatch) -> Arc<Hub> {
        Arc::new(Hub::new(Plain, || {}, MAX_LINE).with_waits(waits).with_watch(watch))
    }

    /// The channel never goes on the network: an address that is not loopback is refused, and
    /// loopback is accepted. The test checks the rule by address and opens no socket. A real
    /// non-loopback listener triggers a firewall permission prompt for the test binary on every
    /// build.
    #[test]
    fn a_listener_off_loopback_is_refused() {
        let e = require_loopback("0.0.0.0:0".parse().unwrap()).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
        assert!(e.to_string().contains("loopback only"), "{e}");
        assert!(require_loopback("192.168.1.5:8765".parse().unwrap()).is_err());
        assert!(require_loopback("127.0.0.1:0".parse().unwrap()).is_ok());
        assert!(require_loopback("[::1]:0".parse().unwrap()).is_ok());
    }

    /// #10967: a connection past the limit reads why it was refused, and then the end of the
    /// connection, although its request was on its way. Closed with that request unread, it was
    /// reset, and on Windows the reset reached the client before the refusal (os error 10054).
    #[test]
    fn a_connection_past_the_limit_reads_why() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            // A drain far longer than a busy runner stalls, so the client's delays cannot decide the
            // outcome: the app reads until the client is done.
            accept(
                listener,
                Arc::new(AtomicUsize::new(0)),
                1,
                MAX_LINE,
                Duration::from_secs(30),
                &Arc::new(Accepted::default()),
                None,
                &spawn_thread,
                |mut s: TcpStream| {
                    let _ = std::io::copy(&mut s, &mut std::io::sink());
                },
            )
        });
        // Accepted first, so it holds the one seat while the next one connects.
        let _first = TcpStream::connect(addr).unwrap();
        let mut late = TcpStream::connect(addr).unwrap();
        late.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        // A long one, as a batch is: the app reads all of it before it closes. Sent in one write, as
        // the MCP server sends: written a token at a time it takes longer than the app waits.
        let steps = vec![json!({"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}); 4000];
        let request = json!({"id": 1, "method": "engine.batch", "params": {"commands": steps}, "token": "0123456789abcdef0123456789abcdef"});
        late.write_all(format!("{request}\n").as_bytes()).unwrap();
        // Read late, as a busy client reads: a reset (closing with the request unread, as before)
        // would arrive first and, on Windows, drop the reply.
        std::thread::sleep(Duration::from_millis(200));
        let mut line = String::new();
        BufReader::new(late.try_clone().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({"ok": false, "error": "too many connections"}));
        assert_eq!(late.read(&mut [0u8; 1]).unwrap(), 0, "closed, not reset");
    }

    /// #26214: a connection the operating system has no thread for is refused the way one past the
    /// limit is, and the seat it took goes back. Its panic ("failed to spawn thread: ... WouldBlock")
    /// took the whole app down.
    #[test]
    fn a_connection_without_a_thread_reads_why_and_its_seat_goes_back() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let open = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&open);
        std::thread::spawn(move || {
            accept(
                listener,
                counting,
                MAX_CONNECTIONS,
                MAX_LINE,
                REFUSAL_DRAIN,
                &Arc::new(Accepted::default()),
                None,
                // No thread for any connection, as once the operating system's thread limit is
                // reached. The listener keeps accepting meanwhile: a later call may get a thread.
                &|_| Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread")),
                |mut s: TcpStream| {
                    let _ = std::io::copy(&mut s, &mut std::io::sink());
                },
            )
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        // Its request is on its way, as in the report's case: closed with that request unread, the
        // client reads a reset instead of the refusal (os error 10054 on Windows).
        let request = json!({"id": 1, "method": "control.running", "token": "0123456789abcdef0123456789abcdef"});
        client.write_all(format!("{request}\n").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(client.try_clone().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["error"], NO_THREAD, "why, and unrun");
        assert_eq!(client.read(&mut [0u8; 1]).unwrap(), 0, "closed, not reset");
        assert_eq!(open.load(Ordering::Relaxed), 0, "the seat it took is given back to the next connection");
    }

    /// A connection that doesn't show the token in time is closed without a word, however it fills
    /// the time. One that does keeps working when it idles for longer than that.
    #[test]
    fn the_token_has_a_time_limit_and_an_authenticated_client_may_idle() {
        use std::io::Read;
        let token = "0123456789abcdef0123456789abcdef";
        let limit = Duration::from_millis(500);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        let waits = Waits { short: Duration::from_secs(10), long: Duration::from_secs(10), token: limit };
        let hub = hub(waits, &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let open = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s
        };
        // Sends `drip` every 50 ms until the server closes; what it read, and when it closed.
        let closed_after = |drip: &[u8]| {
            let mut s = open();
            let start = Instant::now();
            s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
            let mut got = Vec::new();
            loop {
                let mut buf = [0u8; 256];
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => got.extend_from_slice(buf.get(..n).unwrap()),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                        assert!(start.elapsed() < Duration::from_secs(20), "still open");
                        let _ = s.write_all(drip);
                    }
                    Err(_) => break,
                }
            }
            (got, start.elapsed())
        };
        for drip in [&b""[..], b"\n", b"\r\n \n", b" ", b"{"] {
            let (got, took) = closed_after(drip);
            assert!(got.is_empty(), "{drip:?} was answered: {}", String::from_utf8_lossy(&got));
            assert!(took >= limit.saturating_sub(Duration::from_millis(50)), "{drip:?} closed after {took:?}");
        }

        let mut s = open();
        let mut lines = BufReader::new(s.try_clone().unwrap());
        let mut ask = |line: Value| -> Value {
            writeln!(s, "{line}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        assert_eq!(ask(json!({"id": 1, "method": "ui.view", "token": token}))["ok"], true);
        std::thread::sleep(limit * 3);
        assert_eq!(ask(json!({"id": 2, "method": "ui.view"}))["ok"], true, "idle for longer than the limit");

        // A wrong token is still answered, at once.
        let mut wrong = open();
        writeln!(wrong, "{}", json!({"id": 1, "method": "ui.view", "token": "nope"})).unwrap();
        let mut l = String::new();
        BufReader::new(wrong).read_line(&mut l).unwrap();
        assert!(l.contains("unauthorized"), "{l}");
    }

    /// #1989: `control.cancel` cancels the connection's own outstanding request. One still
    /// waiting its turn is removed and never runs, and the connection is free at once; one that
    /// already runs in the app can't be, and says so; another connection's request is refused;
    /// with nothing outstanding there is nothing to cancel.
    #[test]
    fn control_cancel_cancels_only_this_connections_request() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (gate_tx, gate_rx) = channel::<()>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        // A stand-in for the window thread: `queued` waits behind the others (never taken until
        // `slow` is done), `slow` runs until the gate opens.
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for req in rx {
                if req.method == "queued" {
                    held.push(req);
                    continue;
                }
                if !req.ticket.take() {
                    continue;
                }
                seen.lock().unwrap().push(req.method.clone());
                if req.method == "slow" {
                    let _ = gate_rx.recv();
                }
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                if req.method == "slow" {
                    for req in held.drain(..) {
                        if req.ticket.take() {
                            seen.lock().unwrap().push(req.method.clone());
                        }
                    }
                }
            }
        });
        let waits = Waits { short: Duration::from_millis(100), long: Duration::from_millis(100), token: TOKEN_WAIT };
        let hub = hub(waits, &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let out = s.try_clone().unwrap();
            (out, BufReader::new(s))
        };
        let ask = |(out, lines): &mut (TcpStream, BufReader<TcpStream>), v: Value| -> Value {
            writeln!(out, "{v}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let mut a = connect();
        let mut b = connect();
        let r = ask(&mut b, json!({"id": 1, "method": "control.cancel", "token": token}));
        assert!(r["ok"] == true && r["result"]["cancelled"].is_null(), "nothing to cancel: {r}");

        // Waiting its turn: removed, never run, and the connection is free.
        let r = ask(&mut a, json!({"id": 1, "method": "queued", "token": token}));
        assert_eq!(r["running"], true, "{r}");
        let r = ask(&mut a, json!({"id": 2, "method": "control.cancel", "params": {"id": 1}}));
        assert_eq!((&r["ok"], &r["result"]["cancelled"], &r["result"]["outcome"]), (&json!(true), &json!(1), &json!("removed")), "{r}");
        assert!(r["result"]["note"].as_str().is_some_and(|n| n.contains("will not run")), "{r}");
        let r = ask(&mut a, json!({"id": 3, "method": "control.pending"}));
        assert_eq!(r["result"]["pending"], Value::Null, "{r}");

        // Already running in the app: it can't be, and it still answers.
        let r = ask(&mut a, json!({"id": 4, "method": "slow"}));
        assert_eq!(r["running"], true, "{r}");
        let r = ask(&mut b, json!({"id": 2, "method": "control.cancel", "params": {"id": 4}}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains("its own requests")), "another connection's: {r}");
        let r = ask(&mut a, json!({"id": 5, "method": "control.cancel", "params": {"id": 99}}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.starts_with("nothing to cancel")), "{r}");
        let r = ask(&mut a, json!({"id": 6, "method": "control.cancel"}));
        assert!(r["ok"] == false && r["cancellable"] == false, "{r}");
        assert!(r["error"].as_str().is_some_and(|e| e.starts_with("cannot be cancelled") && e.contains("control.pending")), "{r}");
        gate_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = loop {
            let r = ask(&mut a, json!({"id": 7, "method": "control.pending"}));
            if r["result"]["done"] == true || Instant::now() > deadline {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(r["result"]["reply"]["result"], "slow", "{r}");
        let r = ask(&mut a, json!({"id": 8, "method": "control.cancel"}));
        assert!(r["ok"] == true && r["result"]["cancelled"].is_null(), "{r}");
        assert_eq!(*ran.lock().unwrap(), ["slow"], "the cancelled request never ran");

        // Named by its connection (as `control.running` lists it), another connection's request
        // is cancelled as its own would be: a client that reconnected stops what it left running.
        let r = ask(&mut a, json!({"id": 9, "method": "queued"}));
        assert_eq!(r["running"], true, "{r}");
        let r = ask(&mut b, json!({"id": 3, "method": "control.pending"}));
        assert_eq!(r["result"]["pending"], Value::Null, "{r}");
        let others = r["result"]["others"].as_array().cloned().unwrap_or_default();
        assert_eq!(others.len(), 1, "the other connection's request is shown: {r}");
        assert_eq!(others[0]["id"], 9, "{r}");
        let conn = others[0]["connection"].clone();
        let r = ask(&mut b, json!({"id": 4, "method": "control.cancel", "params": {"connection": conn, "id": 99}}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.starts_with("nothing to cancel")), "{r}");
        let r = ask(&mut b, json!({"id": 5, "method": "control.cancel", "params": {"connection": conn, "id": 9}}));
        assert_eq!((&r["ok"], &r["result"]["cancelled"], &r["result"]["outcome"]), (&json!(true), &json!(9), &json!("removed")), "{r}");
        assert_eq!(*ran.lock().unwrap(), ["slow"], "the request cancelled from another connection never ran");
    }

    /// #1618: a request that outlasts its wait says it is still running; the connection keeps its
    /// reply for `control.pending`, and refuses other requests as `busy` until it lands, so none
    /// is queued to run unseen behind it.
    #[test]
    fn a_timed_out_request_can_be_asked_for_later() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The slow request is held until the test has seen it time out, so the test does not
        // race the clock on a loaded machine.
        let (gate_tx, gate_rx) = channel::<()>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        std::thread::spawn(move || {
            for req in rx {
                seen.lock().unwrap().push(req.method.clone());
                if req.method == "slow" {
                    let _ = gate_rx.recv();
                }
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        let waits = Waits { short: Duration::from_millis(100), long: Duration::from_millis(100), token: TOKEN_WAIT };
        let hub = hub(waits, &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            if let Some(stream) = listener.incoming().flatten().next() {
                hub.serve(stream, token, tx, false);
            }
        });
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut lines = BufReader::new(s);
        let mut ask = |v: Value| -> Value {
            writeln!(out, "{v}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let r = ask(json!({"id": 1, "method": "slow", "token": token}));
        assert!(r["ok"] == false && r["running"] == true && r["error"].as_str().is_some_and(|e| e.starts_with("timeout")), "{r}");
        let r = ask(json!({"id": 2, "method": "ui.view"}));
        assert!(r["busy"] == true && r["id"] == 2, "{r}");
        let r = ask(json!({"id": 3, "method": "control.pending"}));
        assert_eq!((&r["result"]["pending"], &r["result"]["done"]), (&json!(1), &json!(false)), "{r}");
        gate_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let r = loop {
            let r = ask(json!({"id": 4, "method": "control.pending"}));
            if r["result"]["done"] == true || std::time::Instant::now() > deadline {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            (&r["result"]["pending"], &r["result"]["done"], &r["result"]["reply"]["result"]),
            (&json!(1), &json!(true), &json!("slow")),
            "{r}"
        );
        let r = ask(json!({"id": 5, "method": "control.pending"}));
        assert_eq!(r["result"]["pending"], Value::Null, "{r}");
        let r = ask(json!({"id": 6, "method": "ui.view"}));
        assert_eq!((&r["ok"], &r["result"]), (&json!(true), &json!("ui.view")), "{r}");
        assert_eq!(*ran.lock().unwrap(), ["slow", "ui.view"], "the busy request never reached the app");
    }

    /// #6985: a connection that sends `control.subscribe` gets the design in the reply, then a
    /// `design.changed` line each time the window publishes another: never before the reply,
    /// none for the same design, the latest after a burst, each line whole between its replies.
    /// A second subscribe is refused without reaching the window. A connection that did not
    /// subscribe gets no events, and one that closed is no longer counted.
    #[test]
    fn subscribed_connections_are_told_of_design_changes() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The window: it answers `control.subscribe` as the app does, publishing the design first;
        // then the design changes at once, before the reply may have been written.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "control.subscribe" {
                    WATCH.publish("d-1", 3);
                    let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
                    WATCH.publish("d-1", 4);
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let open = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            (s.try_clone().unwrap(), BufReader::new(s))
        };
        let next = |lines: &mut BufReader<TcpStream>| -> Value {
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let changed = |id: &str, revision: u64| json!({"event": "design.changed", "params": {"document_id": id, "revision": revision}});

        let (mut quiet_out, mut quiet) = open();
        writeln!(quiet_out, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
        assert_eq!(next(&mut quiet)["id"], 1);

        let (mut out, mut lines) = open();
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        assert_eq!(next(&mut lines), json!({"id": 1, "ok": true, "result": {"document_id": "d-1", "revision": 3}}));
        assert_eq!(next(&mut lines), changed("d-1", 4), "the change after the window's answer comes after the reply");
        assert!(WATCH.subscribed());
        // The design it was told of is no news; another revision is.
        WATCH.publish("d-1", 4);
        WATCH.publish("d-1", 5);
        assert_eq!(next(&mut lines), changed("d-1", 5));
        // A burst ends with its latest.
        for revision in 6..=10 {
            WATCH.publish("d-1", revision);
        }
        let mut last = 5;
        while last < 10 {
            let e = next(&mut lines);
            let revision = e["params"]["revision"].as_u64().unwrap();
            assert!(e["event"] == "design.changed" && revision > last, "{e} after {last}");
            last = revision;
        }
        // Another tab: another id, whatever its revision.
        WATCH.publish("d-2", 2);
        assert_eq!(next(&mut lines), changed("d-2", 2));
        // Subscribed already: refused here (the window would have published d-1 again).
        writeln!(out, "{}", json!({"id": 2, "method": "control.subscribe"})).unwrap();
        let r = next(&mut lines);
        assert!(r["id"] == 2 && r["ok"] == false && r["error"].as_str().is_some_and(|e| e.starts_with("already subscribed")), "{r}");
        // Replies still come, whole, and nothing else was sent meanwhile.
        writeln!(out, "{}", json!({"id": 3, "method": "ui.view"})).unwrap();
        assert_eq!(next(&mut lines), json!({"id": 3, "ok": true, "result": "ui.view"}));
        writeln!(quiet_out, "{}", json!({"id": 2, "method": "ui.view"})).unwrap();
        assert_eq!(next(&mut quiet), json!({"id": 2, "ok": true, "result": "ui.view"}), "no events without subscribing");
        // Closed, it is no longer counted. Each publish asks the events thread for one more line,
        // and its write to the closed connection is what retires the seat; that keeps the wait off
        // the connection's own thread, which anything else this process is doing may hold up past
        // the deadline (#7226).
        drop((out, lines));
        let mut revision = 11;
        let deadline = Instant::now() + Duration::from_secs(10);
        while WATCH.subscribed() && Instant::now() < deadline {
            WATCH.publish("d-1", revision);
            revision += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!WATCH.subscribed());
    }

    /// #25965: while a live edit (a sketch drag) is open, each `design.changed` line carries
    /// `"in_progress": true`, the latest of a burst too. The end of the drag is one more line
    /// without it, at the same revision. Nothing else changes.
    #[test]
    fn a_drag_in_progress_is_marked_and_its_end_is_a_line_of_its_own() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                WATCH.publish("d-1", 3);
                let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (mut out, mut lines) = (stream.try_clone().unwrap(), BufReader::new(stream));
        let mut next = || -> Value {
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let changed = |revision: u64| json!({"event": "design.changed", "params": {"document_id": "d-1", "revision": revision}});
        let dragged = |revision: u64| json!({"event": "design.changed", "params": {"document_id": "d-1", "revision": revision, "in_progress": true}});
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        assert_eq!(next()["result"]["revision"], 3);

        WATCH.publish_live("d-1", 4, true);
        assert_eq!(next(), dragged(4));
        // A burst of frames: every line is marked, up to the latest.
        for revision in 5..=9 {
            WATCH.publish_live("d-1", revision, true);
        }
        let mut last = 4;
        while last < 9 {
            let e = next();
            assert_eq!(e["params"]["in_progress"], true, "{e}");
            last = e["params"]["revision"].as_u64().unwrap();
        }
        // The drag ends: the revision stays, and one line without the mark says so.
        WATCH.publish_live("d-1", 9, false);
        assert_eq!(next(), changed(9));
        // The same design again is no news; the next edit is a plain line, as before.
        WATCH.publish("d-1", 9);
        WATCH.publish("d-1", 10);
        assert_eq!(next(), changed(10));
    }

    /// #25222: a connection that subscribes with `changes: true` is told, on each `design.changed`
    /// line, which features were created, changed and deleted since the line before; `null` where
    /// the watch does not know (a revision published without its features, another design).
    #[test]
    fn a_connection_that_asks_for_changes_is_told_which_features_changed() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                WATCH.publish_features("d-1", 3, vec![crate::KeptFeature { id: 1, component: 0, fingerprint: 10 }]);
                let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (mut out, mut lines) = (stream.try_clone().unwrap(), BufReader::new(stream));
        let mut next = || -> Value {
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "params": {"changes": true}, "token": token})).unwrap();
        assert_eq!(next()["result"]["revision"], 3);
        let line = |id: &str, revision: u64, changes: Value| json!({"event": "design.changed", "params": {"document_id": id, "revision": revision, "changes": changes}});
        let kept = |id, component, fingerprint| crate::KeptFeature { id, component, fingerprint };
        WATCH.publish_features("d-1", 4, vec![kept(1, 0, 11), kept(2, 3, 20)]);
        let features = json!({"created": [{"id": 2, "component": 3}], "changed": [{"id": 1, "component": 0}], "deleted": []});
        assert_eq!(next(), line("d-1", 4, json!({"since": 3, "features": features})));
        WATCH.publish("d-1", 5);
        assert_eq!(next(), line("d-1", 5, Value::Null), "published without its features");
        WATCH.publish_features("d-2", 1, vec![kept(1, 0, 10)]);
        assert_eq!(next(), line("d-2", 1, Value::Null), "another design");
    }

    /// The one-off events a window posts (`DocumentWatch::post`): a subscribed connection gets them
    /// in order after the subscribe reply, ahead of the `design.changed` line of the same moment;
    /// a connection that subscribes later gets none of the events posted before it joined.
    #[test]
    fn subscribed_connections_are_sent_posted_events_in_order() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The window: a subscribe that asks for it posts an event before its reply, as the app
        // does when a design opens; the reply names the design as it is now.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "control.subscribe" {
                    if req.params.get("post").is_some() {
                        WATCH.post("design.opened", json!({"document_id": "d-1"}));
                    }
                    let (document_id, revision) = WATCH.current().unwrap_or_else(|| ("none".to_string(), 0));
                    let _ = req.reply.send(json!({"ok": true, "result": {"document_id": document_id, "revision": revision}}));
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        WATCH.publish("d-1", 3);
        let hub = hub(Waits::default(), &WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let open = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            (s.try_clone().unwrap(), BufReader::new(s))
        };
        let next = |lines: &mut BufReader<TcpStream>| -> Value {
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let event = |name: &str, params: Value| json!({"event": name, "params": params});

        // The reply comes first; the event the window posted while handling the subscribe after it.
        let (mut first_out, mut first) = open();
        writeln!(first_out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token, "params": {"post": true}})).unwrap();
        assert_eq!(next(&mut first), json!({"id": 1, "ok": true, "result": {"document_id": "d-1", "revision": 3}}));
        assert_eq!(next(&mut first), event("design.opened", json!({"document_id": "d-1"})), "posted while subscribing: after the reply");

        // Later posts come in order, and an event posted in the same moment as a publish comes
        // before its `design.changed` line.
        WATCH.post("step", json!({"n": 1}));
        WATCH.post("step", json!({"n": 2}));
        WATCH.publish("d-1", 4);
        assert_eq!(next(&mut first), event("step", json!({"n": 1})));
        assert_eq!(next(&mut first), event("step", json!({"n": 2})));
        assert_eq!(next(&mut first), json!({"event": "design.changed", "params": {"document_id": "d-1", "revision": 4}}));

        // A connection that subscribes now is sent nothing posted before it joined.
        WATCH.post("earlier", json!({"n": 3}));
        let (mut second_out, mut second) = open();
        writeln!(second_out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        assert_eq!(next(&mut second), json!({"id": 1, "ok": true, "result": {"document_id": "d-1", "revision": 4}}));
        WATCH.post("later", json!({"n": 4}));
        assert_eq!(next(&mut second), event("later", json!({"n": 4})), "only what was posted after it joined");
        assert_eq!(next(&mut first), event("earlier", json!({"n": 3})));
        assert_eq!(next(&mut first), event("later", json!({"n": 4})));
    }

    #[test]
    fn requests_keep_their_connection_identity_until_it_closes() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (wake, wakes) = channel();
        let hub = Arc::new(Hub::new(
            Plain,
            move || {
                let _ = wake.send(());
            },
            MAX_LINE,
        ));
        let stop = hub.listen_stoppable(listener, token.into(), tx, false).unwrap();
        let timeout = Duration::from_secs(10);
        let connect = || {
            let stream = TcpStream::connect(addr).unwrap();
            stream.set_read_timeout(Some(timeout)).unwrap();
            BufReader::new(stream)
        };
        let ask = |client: &mut BufReader<TcpStream>, request: Value| {
            writeln!(client.get_mut(), "{request}").unwrap();
            wakes.recv_timeout(timeout).unwrap();
            let req = rx.recv_timeout(timeout).unwrap();
            let owner = req.connection.unwrap();
            assert_eq!(owner.strong_count(), 1);
            req.reply.send(json!({"ok": true})).unwrap();
            let mut line = String::new();
            client.read_line(&mut line).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({"id": 1, "ok": true}));
            owner
        };
        let first_request = || json!({"id": 1, "method": "ui.view", "token": token});
        assert!(ControlRequest::new("ui.view", json!({})).0.connection.is_none());

        let mut first = connect();
        let first_owner = ask(&mut first, first_request());
        let same_owner = ask(&mut first, json!({"id": 1, "method": "ui.view"}));
        assert!(first_owner.ptr_eq(&same_owner));

        let mut other = connect();
        let other_owner = ask(&mut other, first_request());
        assert!(!first_owner.ptr_eq(&other_owner));
        drop(first);
        wakes.recv_timeout(timeout).unwrap();
        assert_eq!(first_owner.strong_count(), 0, "the idle client is gone before the window wakes");
        assert_eq!(other_owner.strong_count(), 1);

        let mut reconnected = connect();
        let reconnected_owner = ask(&mut reconnected, first_request());
        assert!(!first_owner.ptr_eq(&reconnected_owner));
        assert!(!other_owner.ptr_eq(&reconnected_owner));

        stop.stop();
        wakes.recv_timeout(timeout).unwrap();
        wakes.recv_timeout(timeout).unwrap();
        assert_eq!(other_owner.strong_count(), 0);
        assert_eq!(reconnected_owner.strong_count(), 0);
    }

    #[test]
    fn disconnect_stops_a_connection_owned_request_before_its_reply() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (wake, wakes) = channel();
        let hub = Arc::new(Hub::new(
            Plain,
            move || {
                let _ = wake.send(());
            },
            MAX_LINE,
        ));
        let stop = hub.listen_stoppable(listener, token.into(), tx, false).unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        send(&mut client, &json!({"id": 1, "method": "test.connection_owned", "token": token})).unwrap();

        let timeout = Duration::from_secs(10);
        wakes.recv_timeout(timeout).unwrap();
        let request = rx.recv_timeout(timeout).unwrap();
        let owner = request.connection.as_ref().unwrap();
        assert_eq!(owner.strong_count(), 1);
        let (stopped, stop_seen) = channel();
        request.ticket.on_stop(move || {
            let _ = stopped.send(());
        });
        request.ticket.computing(false);
        // Keep the request held so the server cannot reach EOF by first receiving its reply.
        drop(client);
        wakes.recv_timeout(timeout).unwrap();
        assert_eq!(owner.strong_count(), 0);
        assert!(request.ticket.is_cancelled());
        stop_seen.try_recv().unwrap();
        assert!(request.reply.send(Value::Null).is_err());
        stop.stop();
    }

    /// #24359: a client that hangs up while the window still has its request gives its seat back at
    /// once. The Assistant's MCP server hangs up and connects again when a call takes long, and the
    /// window may hold a request for a long time; its seat used to wait out the hour of the patient
    /// wait, and the seats are shared by every listener of the app, so after 16 such calls the
    /// user's own port refused every client. The request still runs (it was not cancelled) and
    /// `control.running` lists it until the window answers it.
    #[test]
    fn a_client_that_hangs_up_gives_its_seat_back_and_its_request_still_runs() {
        let token = "0123456789abcdef0123456789abcdef";
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        let (tx, rx) = channel::<ControlRequest>();
        let (kept_tx, kept) = channel::<ControlRequest>();
        // The window: answers `test.answer` and keeps every other request without answering it.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "test.answer" {
                    let _ = req.reply.send(json!({"ok": true, "result": "answered"}));
                } else {
                    let _ = kept_tx.send(req);
                }
            }
        });
        let agent = TcpListener::bind("127.0.0.1:0").unwrap();
        let user = TcpListener::bind("127.0.0.1:0").unwrap();
        let (agent_addr, user_addr) = (agent.local_addr().unwrap(), user.local_addr().unwrap());
        // As the app: the Assistant's endpoint is patient, the user's port is not; one hub.
        let agent_stop = hub.listen_stoppable(agent, token.into(), tx.clone(), true).unwrap();
        let user_stop = hub.listen_stoppable(user, token.into(), tx, false).unwrap();
        let ask = |method: &str| -> Value {
            let mut s = TcpStream::connect(user_addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            send(&mut s, &json!({"id": 1, "method": method, "token": token})).unwrap();
            let mut l = String::new();
            let _ = BufReader::new(s).read_line(&mut l);
            serde_json::from_str(&l).unwrap_or(json!({"no_reply": l}))
        };

        // Every seat taken by a call that hangs up once the window has its request, twice over:
        // each time the seats come back within moments, not after `Waits::long` (an hour).
        let timeout = Duration::from_secs(10);
        let mut requests = Vec::new();
        for _ in 0..2 {
            let mut clients = Vec::with_capacity(MAX_CONNECTIONS);
            for _ in 0..MAX_CONNECTIONS {
                let mut s = TcpStream::connect(agent_addr).unwrap();
                send(&mut s, &json!({"id": 1, "method": "engine.batch", "token": token})).unwrap();
                requests.push(kept.recv_timeout(timeout).unwrap());
                clients.push(s);
            }
            assert_eq!(hub.open.load(Ordering::Relaxed), MAX_CONNECTIONS);
            drop(clients);
            let deadline = Instant::now() + timeout;
            while hub.open.load(Ordering::Relaxed) != 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(hub.open.load(Ordering::Relaxed), 0, "the entire wave released its connection slots");
        }
        let r = ask("test.answer");
        assert_eq!(r["result"], "answered", "{r}");

        // Not cancelled: each still runs, and `control.running` lists it until it is answered.
        assert!(requests.iter().all(|req| !req.ticket.is_cancelled()));
        let r = ask("control.running");
        let rows = r["result"]["running"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), MAX_CONNECTIONS * 2, "{r}");
        assert!(rows.iter().all(|row| row["method"] == "engine.batch"), "{r}");
        for req in &requests {
            req.reply.send(json!({"ok": true, "result": "late"})).unwrap();
        }
        assert_eq!(ask("control.running")["result"]["running"], json!([]));
        agent_stop.stop();
        user_stop.stop();
    }

    #[test]
    fn closing_the_write_side_releases_the_connection_while_a_reply_is_pending() {
        let token = "0123456789abcdef0123456789abcdef";
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let stop = hub.listen_stoppable(listener, token.into(), tx, true).unwrap();
        let timeout = Duration::from_secs(10);
        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(timeout)).unwrap();
        send(&mut client, &json!({"id": 1, "method": "ui.inspect", "token": token})).unwrap();

        let request = rx.recv_timeout(timeout).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut reader = BufReader::new(client);
        assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0, "the connection closes before the app replies");
        assert!(!request.ticket.is_cancelled());
        request.reply.send(Value::Null).unwrap();
        stop.stop();
    }

    /// #8315: a closed connection leaves the watch at once. The seat of a subscribed connection
    /// goes when the connection's own thread sees the end of the stream, not only when the
    /// events thread notices: that thread waits for the design to move, so a connection that
    /// closed while the design stood still kept the watch counting it for a second or more.
    #[test]
    fn a_closed_connection_leaves_the_watch_at_once() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The window names the design once and then leaves it alone: nothing moves it, so the
        // events thread has nothing to write and only the end of the connection can retire it.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "control.subscribe" {
                    WATCH.publish("d-1", 3);
                    let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut lines = BufReader::new(s);
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        let mut l = String::new();
        lines.read_line(&mut l).unwrap();
        let reply: Value = serde_json::from_str(&l).unwrap();
        assert!(reply["ok"] == true, "{reply}");
        assert!(WATCH.subscribed(), "the connection is subscribed");
        // Let the events thread settle into its wait: the design stands still, so it has nothing
        // to write, and only the end of the connection can retire it.
        std::thread::sleep(Duration::from_millis(200));
        // The client goes away without asking anything else.
        drop((out, lines));
        let deadline = Instant::now() + Duration::from_millis(400);
        while WATCH.subscribed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!WATCH.subscribed(), "a closed connection is not counted on the watch");
    }

    /// The token is read from a request object without building the rest of it: other fields,
    /// however large or nested, are only skipped. Anything but an object with a string token is
    /// no token.
    #[test]
    fn token_is_read_without_parsing_the_request() {
        assert_eq!(token_of(r#"{"id":1,"token":"abc","params":{"a":[1,[2,{"b":null}]]}}"#).as_deref(), Some("abc"));
        let flood = format!(r#"{{"params":[{}0],"token":"t"}}"#, "0,".repeat(1 << 20));
        assert_eq!(token_of(&flood).as_deref(), Some("t"));
        for no in [r#"["abc"]"#, r#"{"token":5}"#, r#"{"token":"a"} x"#, r#"{"id":1}"#, "GET / HTTP/1.1", r#""token""#] {
            assert_eq!(token_of(no), None, "{no}");
        }
    }

    /// #205: a connection runs nothing until a request carries the launch's token; a wrong or
    /// missing token, or garbage, is refused and the connection closed. Once shown, the token
    /// need not be repeated on that connection.
    #[test]
    fn requests_run_only_after_the_token() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        std::thread::spawn(move || {
            for req in rx {
                seen.lock().unwrap().push(req.method.clone());
                let _ = req.reply.send(json!({"ok": true, "result": null}));
            }
        });
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let session = |lines: &[String]| {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            writeln!(s, "{}", lines.join("\n")).unwrap();
            BufReader::new(s)
        };
        let read_reply = |reader: &mut BufReader<TcpStream>| {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0, "expected a reply");
            serde_json::from_str::<Value>(&line).unwrap()
        };
        for first in [
            json!({"id": 1, "method": "app.quit", "params": {"force": true}}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": "0123456789abcdef0123456789abcdee"}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": "0123"}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": 7}).to_string(),
            "not json".to_string(),
        ] {
            let mut reader = session(&[first.clone(), json!({"id": 2, "method": "app.quit", "token": token}).to_string()]);
            let reply = read_reply(&mut reader);
            assert!(reply["error"].as_str().is_some_and(|e| e.starts_with("unauthorized")), "{first}: {reply}");
            assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0, "{first}: closed after refusing");
        }
        assert!(ran.lock().unwrap().is_empty(), "nothing ran without the token");
        let mut reader = session(&[
            json!({"id": 1, "method": "ui.inspect", "token": token}).to_string(),
            json!({"id": 2, "method": "engine.commands"}).to_string(),
        ]);
        let replies = [read_reply(&mut reader), read_reply(&mut reader)];
        assert!(replies.iter().all(|r| r["ok"] == true), "{replies:?}");
        assert_eq!(*ran.lock().unwrap(), ["ui.inspect", "engine.commands"]);
    }

    /// A request line that is not UTF-8 is not JSON: it is refused as any other bad line, and
    /// the connection goes on serving. Read with its other bytes replaced it was run instead, so
    /// `file.save_as` with a path in a legacy code page (`café` as Latin-1) saved under a name
    /// the client never sent.
    #[test]
    fn a_request_that_is_not_utf8_is_refused_not_run_with_its_text_changed() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        std::thread::spawn(move || {
            for req in rx {
                seen.lock().unwrap().push(req.method.clone());
                let _ = req.reply.send(json!({"ok": true, "result": null}));
            }
        });
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let save = json!({"id": 1, "method": "engine.execute", "token": token, "params": {"command": "file.save_as", "params": {"path": "caf?.sc"}}});
        // 0xE9 is `é` in Latin-1, and on its own it is not UTF-8.
        let mut bytes: Vec<u8> = save.to_string().bytes().map(|b| if b == b'?' { 0xE9 } else { b }).collect();
        bytes.push(b'\n');
        s.write_all(&bytes).unwrap();
        writeln!(s, "{}", json!({"id": 2, "method": "ui.inspect"})).unwrap();
        let mut reader = BufReader::new(s);
        let mut read_reply = || {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0, "expected a reply");
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let refused = read_reply();
        assert_eq!((&refused["ok"], &refused["error"]), (&json!(false), &json!("bad JSON: the request is not UTF-8")), "{refused}");
        let next = read_reply();
        assert_eq!((&next["id"], &next["ok"]), (&json!(2), &json!(true)), "the connection keeps serving: {next}");
        assert_eq!(*ran.lock().unwrap(), ["ui.inspect"], "the request that was not UTF-8 never reached the app");
    }

    /// A request longer than the cap is refused instead of allocated.
    #[test]
    fn lines_past_the_cap_are_refused() {
        let flood = vec![b'A'; MAX_LINE + 2];
        let mut r = BufReader::new(flood.as_slice());
        let e = read_line(&mut r, MAX_LINE).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        assert!(e.to_string().contains("request too large"), "{e}");
    }

    #[test]
    fn newline_terminated_lines_obey_the_cap() {
        for capacity in [4, 8, 32] {
            for (line, accepted) in [("12345678", true), ("123456789", false)] {
                let input = format!("{line}\n");
                let mut reader = BufReader::with_capacity(capacity, input.as_bytes());
                let result = read_line(&mut reader, 8);
                if accepted {
                    assert_eq!(result.unwrap().unwrap(), line.as_bytes());
                } else {
                    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
                }
            }
        }
    }

    /// Ordinary framing: lines split on newlines, blank lines kept, no trailing newline needed.
    #[test]
    fn lines_split_on_newlines() {
        let text = b"{\"a\":1}\n\n{\"b\":2}\nlast".to_vec();
        let mut r = BufReader::new(text.as_slice());
        let mut got = Vec::new();
        while let Some(line) = read_line(&mut r, MAX_LINE).unwrap() {
            got.push(String::from_utf8(line).unwrap());
        }
        assert_eq!(got, vec!["{\"a\":1}", "", "{\"b\":2}", "last"]);
        assert!(read_line(&mut r, MAX_LINE).unwrap().is_none());
    }

    /// A line that spans several reads of the underlying stream still arrives whole.
    #[test]
    fn lines_longer_than_one_buffer_arrive_whole() {
        let long = "x".repeat(200_000);
        let text = format!("{long}\n{long}\n").into_bytes();
        let mut r = BufReader::with_capacity(64, text.as_slice());
        assert_eq!(read_line(&mut r, MAX_LINE).unwrap().unwrap().len(), long.len());
        assert_eq!(read_line(&mut r, MAX_LINE).unwrap().unwrap().len(), long.len());
        assert!(read_line(&mut r, MAX_LINE).unwrap().is_none());
        // The same line against a smaller cap is refused.
        let mut r = BufReader::with_capacity(64, text.as_slice());
        assert!(read_line(&mut r, 1000).is_err());
    }

    /// A large reply reaches the socket in one write, not one per JSON piece (a component tree of
    /// thousands of components took half a second to send), and reads back as it was.
    #[test]
    fn a_large_reply_is_written_at_once() {
        struct Counted {
            writes: usize,
            bytes: Vec<u8>,
        }
        impl Write for Counted {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.writes += 1;
                self.bytes.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let components: Vec<Value> = (0..2000).map(|i| json!({"id": i, "name": format!("Part {i}"), "bodies": ["a", "b"], "parent": 0})).collect();
        let reply = json!({"ok": true, "id": 7, "result": {"components": components}});
        let mut out = Counted { writes: 0, bytes: Vec::new() };
        send(&mut out, &reply).unwrap();
        assert_eq!(out.writes, 1);
        assert_eq!(out.bytes.last(), Some(&b'\n'));
        assert_eq!(serde_json::from_slice::<Value>(&out.bytes).unwrap(), reply);
    }

    /// A stopped listener frees its port at once and ends the connections it had, so a channel
    /// turned off in the settings leaves nothing listening and can be turned on again on the
    /// same port.
    #[test]
    fn a_stopped_listener_closes_its_port_and_its_connections() {
        use std::io::Read;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, _rx) = channel();
        let stop = hub(Waits::default(), &DOCUMENT_WATCH).listen_stoppable(listener, "0123456789abcdef0123456789abcdef".into(), tx, false).unwrap();
        assert_eq!(stop.port(), port);
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        // Wait until the server holds the connection, so stopping has one to close.
        let held = Instant::now();
        while stop.shared.lock().is_empty() && held.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        stop.stop();
        let mut byte = [0u8; 1];
        match client.read(&mut byte) {
            Ok(n) => assert_eq!(n, 0, "the connection ends"),
            Err(e) => {
                assert!(!matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "the connection ends, not waits: {e}")
            }
        }
        assert!(started.elapsed() < Duration::from_secs(3), "before the token wait runs out");
        // The listener thread closes its socket when it notices the stop; on a loaded machine that can
        // take a moment after `stop()` returns. Wait for the port to be free, not for one instant.
        let freed = Instant::now();
        let mut bound = TcpListener::bind(("127.0.0.1", port));
        while bound.is_err() && freed.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
            bound = TcpListener::bind(("127.0.0.1", port));
        }
        assert!(bound.is_ok(), "the port is free again: {:?}", bound.err());
    }

    #[test]
    fn read_only_queries_do_not_wait_behind_pending_request() {
        struct ReadProtocol;
        impl Protocol for ReadProtocol {
            fn summary(&self, method: &str, p: &Value) -> Summary {
                Plain.summary(method, p)
            }
            fn document(&self) -> &'static str {
                "design"
            }
            fn change_event(&self) -> &'static str {
                "design.changed"
            }
            fn revision_method(&self) -> &'static str {
                "document.revision"
            }
            fn docs(&self) -> &'static str {
                "docs/control-protocol.md"
            }
            fn capabilities(&self) -> Value {
                json!({})
            }
            fn is_read_only(&self, method: &str, params: &Value) -> bool {
                method == "engine.execute" && params.get("command").and_then(Value::as_str) == Some("document.list")
            }
        }

        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (gate_tx, gate_rx) = channel::<()>();
        let mut gate = Some(gate_rx);
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "slow"
                    && let Some(gate_rx) = gate.take()
                {
                    std::thread::spawn(move || {
                        let _ = gate_rx.recv();
                        let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                    });
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        let waits = Waits { short: Duration::from_millis(80), long: Duration::from_millis(80), token: TOKEN_WAIT };
        let hub = Arc::new(Hub::new(ReadProtocol, || {}, MAX_LINE).with_waits(waits));
        std::thread::spawn(move || {
            if let Some(stream) = listener.incoming().flatten().next() {
                hub.serve(stream, token, tx, false);
            }
        });
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut lines = BufReader::new(s);
        let mut ask = |v: Value| -> Value {
            writeln!(out, "{v}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };

        let r = ask(json!({"id": 1, "method": "slow", "token": token}));
        assert_eq!(r["running"], true, "{r}");

        // Non-read-only still gets busy refusal.
        let r = ask(json!({"id": 2, "method": "ui.view"}));
        assert_eq!(r["busy"], true, "{r}");

        // Read-only query succeeds immediately on the same connection without dropping `pending`.
        let r = ask(json!({"id": 3, "method": "engine.execute", "params": {"command": "document.list"}}));
        assert_eq!((&r["ok"], &r["result"]), (&json!(true), &json!("engine.execute")), "{r}");

        gate_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = loop {
            let r = ask(json!({"id": 4, "method": "control.pending"}));
            if r["result"]["done"] == true || Instant::now() > deadline {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!((&r["result"]["pending"], &r["result"]["reply"]["result"]), (&json!(1), &json!("slow")), "{r}");
    }

    #[test]
    fn side_channel_cancel_by_owner_cancels_in_flight_request() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (gate_tx, gate_rx) = channel::<()>();
        let ticket_seen = Arc::new(Mutex::new(None));
        let ticket_store = Arc::clone(&ticket_seen);
        std::thread::spawn(move || {
            for req in rx {
                assert!(req.ticket.take());
                req.ticket.computing(false);
                *ticket_store.lock().unwrap() = Some(Arc::clone(&req.ticket));
                let _ = gate_rx.recv();
                let _ = req.reply.send(json!({"ok": false, "error": "cancelled"}));
            }
        });
        let waits = Waits { short: Duration::from_secs(10), long: Duration::from_secs(10), token: TOKEN_WAIT };
        let hub = hub(waits, &DOCUMENT_WATCH);
        let _stop = hub.listen_stoppable(listener, token.into(), tx, false).unwrap();

        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let out = s.try_clone().unwrap();
            (out, BufReader::new(s))
        };
        let (mut out_a, mut lines_a) = connect();
        let (mut out_b, mut lines_b) = connect();

        writeln!(out_a, "{}", json!({"id": 11, "method": "engine.execute", "owner": "owner-a", "token": token})).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while ticket_seen.lock().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        // Plain control.cancel without matching owner on another connection still cancels nothing.
        writeln!(out_b, "{}", json!({"id": 1, "method": "control.cancel", "token": token})).unwrap();
        let mut line = String::new();
        lines_b.read_line(&mut line).unwrap();
        let plain: Value = serde_json::from_str(&line).unwrap();
        assert!(plain["result"]["cancelled"].is_null(), "{plain}");

        // Side-channel control.cancel with matching owner cancels the active in-flight request.
        writeln!(out_b, "{}", json!({"id": 2, "method": "control.cancel", "params": {"owner": "owner-a"}})).unwrap();
        line.clear();
        lines_b.read_line(&mut line).unwrap();
        let cancelled: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((&cancelled["ok"], &cancelled["result"]["cancelled"]), (&json!(true), &json!(11)), "{cancelled}");
        assert!(ticket_seen.lock().unwrap().as_ref().unwrap().is_cancelled());

        gate_tx.send(()).unwrap();
        line.clear();
        lines_a.read_line(&mut line).unwrap();
        let reply_a: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply_a["id"], 11, "{reply_a}");
    }

    /// Cancelling a delegated request whose reply came already answers with that reply and asks
    /// nobody to stop.
    #[test]
    fn a_delegated_request_that_answered_is_finished_not_asked() {
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Arc::new(Ticket::default());
        let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = Arc::clone(&asked);
        job.delegated(move || stop.store(true, std::sync::atomic::Ordering::Release));
        let mut pending = Some(Pending { id: json!(7), method: "engine.execute".into(), what: "a run".into(), reply: rx, job });
        tx.send(json!({"ok": true, "result": 1})).unwrap();
        let reply = cancel(&mut pending, None, None, "design");
        assert_eq!((reply["result"]["done"].clone(), reply["result"]["reply"]["result"].clone()), (json!(true), json!(1)), "{reply}");
        assert!(pending.is_none());
        assert!(!asked.load(std::sync::atomic::Ordering::Acquire));
    }

    /// #32652: a refusal at [`MAX_CONNECTIONS`] names the connected clients (PID, client name,
    /// subscription state, idle seconds) so the caller can see which processes hold the slots.
    #[test]
    fn too_many_connections_refusal_lists_holding_clients() {
        let token = "0123456789abcdef0123456789abcdef";
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "doc-1", "revision": 1}}));
            }
        });
        let stop = hub.listen_stoppable(listener, token.into(), tx, false).unwrap();

        let mut held = Vec::with_capacity(MAX_CONNECTIONS);
        for i in 0..MAX_CONNECTIONS {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let method = if i % 2 == 0 { "control.subscribe" } else { "document.revision" };
            let pid = 40_000 + i as u32;
            send(&mut s, &json!({"id": 1, "method": method, "token": token, "client": {"pid": pid, "name": "solidcraft-mcp"}})).unwrap();
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
            let ok: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(ok["ok"], true, "{ok}");
            held.push(s);
        }

        // An unauthenticated caller receives the generic refusal without active client metadata.
        let mut unauth = TcpStream::connect(addr).unwrap();
        unauth.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        send(&mut unauth, &json!({"id": 1, "method": "document.revision", "token": "wrong-token"})).unwrap();
        let mut line = String::new();
        BufReader::new(unauth.try_clone().unwrap()).read_line(&mut line).unwrap();
        let unauth_refused: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(unauth_refused["ok"], false, "{unauth_refused}");
        assert_eq!(unauth_refused["error"], TOO_MANY_CONNECTIONS, "{unauth_refused}");
        assert!(unauth_refused.get("clients").is_none(), "{unauth_refused}");
        assert!(unauth_refused.get("limit").is_none(), "{unauth_refused}");

        let mut late = TcpStream::connect(addr).unwrap();
        late.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        send(&mut late, &json!({"id": 1, "method": "document.revision", "token": token})).unwrap();
        line.clear();
        BufReader::new(late.try_clone().unwrap()).read_line(&mut line).unwrap();
        let refused: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["error"], TOO_MANY_CONNECTIONS, "{refused}");
        assert_eq!(refused["limit"], MAX_CONNECTIONS, "{refused}");
        let clients = refused["clients"].as_array().expect("clients array");
        assert_eq!(clients.len(), MAX_CONNECTIONS, "{refused}");
        assert!(clients.iter().all(|c| c["client"] == "solidcraft-mcp"), "{refused}");
        assert!(clients.iter().any(|c| c["pid"] == 40_000 && c["subscribed"] == true), "{refused}");
        assert!(clients.iter().any(|c| c["pid"] == 40_001 && c.get("subscribed").is_none()), "{refused}");

        drop(held);
        stop.stop();
    }
}
