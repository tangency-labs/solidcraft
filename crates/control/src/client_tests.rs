//! The client against the shared server ([`crate::server::Hub`]) on an ephemeral loopback port.

use super::*;
use crate::ControlRequest;
use crate::server::{Hub, Protocol, Stop, Summary, Waits as ServerWaits};
use std::ffi::OsString;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn no_dir() -> Option<PathBuf> {
    None
}

fn no_env(_: &str) -> Option<OsString> {
    None
}

fn utc(secs: u64) -> String {
    secs.to_string()
}

/// An app with no token files and no environment: a client sends only the token it is given.
const APP: App = App { name: "Probe", data_dir: no_dir, env: no_env, utc, default_port: 0 };

/// An app whose requests all may change its document.
struct Probe;

impl Protocol for Probe {
    fn summary(&self, method: &str, _: &Value) -> Summary {
        Summary { what: format!("`{method}`"), effect: Effect::Changes, command: None, steps: None, long: false }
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

/// The app on `port` (0: an ephemeral one) behind [`TOKEN`]: its window answers each request after
/// `delay` with the request's method and parameters, and the server says a request is still
/// running after `wait`.
fn serve(port: u16, delay: Duration, wait: Duration) -> Stop {
    // A port just closed may take a moment to be free again on a loaded machine.
    let started = Instant::now();
    let mut bound = TcpListener::bind(("127.0.0.1", port));
    while bound.is_err() && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
        bound = TcpListener::bind(("127.0.0.1", port));
    }
    let listener = bound.unwrap();
    let (tx, rx) = channel::<ControlRequest>();
    std::thread::spawn(move || {
        for req in rx {
            std::thread::sleep(delay);
            let _ = req.reply.send(json!({"ok": true, "result": {"method": req.method, "params": req.params}}));
        }
    });
    let waits = ServerWaits { short: wait, long: wait, token: Duration::from_secs(5) };
    let hub = Arc::new(Hub::new(Probe, || {}, 1 << 20).with_waits(waits));
    hub.listen_stoppable(listener, TOKEN.into(), tx, false).unwrap()
}

fn addr(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

/// The port of an address nothing can ever listen on. Binding port 0 asks the system for any free
/// port, so no listener is ever at port 0 and a connect to it cannot succeed. The client reports
/// every failed connect as "not running", whichever error the system gives (refused at once, an
/// unusable address, or a timeout).
const NEVER_LISTENING_PORT: u16 = 0;

#[test]
fn a_call_is_one_round_trip_with_the_token() {
    let app = serve(0, Duration::ZERO, Duration::from_secs(10));
    let mut c = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    assert!(!c.is_connected());
    let r = c.call(Request::new("document.inspect", json!({"a": 1}))).unwrap();
    assert_eq!(r, json!({"method": "document.inspect", "params": {"a": 1}}));
    assert!(c.is_connected());
    let serial = c.serial();
    // the next call goes on the same connection
    c.call(Request::new("document.inspect", json!({}))).unwrap();
    assert_eq!(c.serial(), serial);
    // `try_connect` sees the app there and leaves no connection open
    let mut fresh = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    fresh.try_connect().unwrap();
    assert!(!fresh.is_connected());
}

#[test]
fn a_capability_checked_exchange_does_not_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let answer = |method| {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&mut stream).read_line(&mut request).unwrap();
            let v: Value = serde_json::from_str(&request).unwrap();
            assert_eq!(v["method"], method, "{v}");
            writeln!(stream, "{}", json!({"id":v["id"], "ok":true, "result":method})).unwrap();
        };
        answer("control.capabilities");
        // The first socket closed. Only the following ordinary request may connect again.
        answer("ui.view");
    });
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.ask("control.capabilities", json!({})).unwrap();
    let render = Request::new("ui.render", json!({"labels":"bodies"}));
    assert!(matches!(c.exchange_on_current(render, true), Err(CallError::Lost(_))));
    let view = c.call(Request::new("ui.view", json!({}))).unwrap();
    assert_eq!(view, "ui.view");
    server.join().unwrap();
}

#[test]
fn a_wrong_token_or_none_is_refused() {
    let app = serve(0, Duration::ZERO, Duration::from_secs(10));
    for token in [Some("fedcba9876543210fedcba9876543210"), None] {
        let mut c = Connection::new(APP, &addr(app.port()), token);
        match c.call(Request::new("document.inspect", json!({}))) {
            Err(CallError::Refused(e)) => assert!(e.starts_with("unauthorized"), "{token:?}: {e}"),
            other => panic!("{token:?}: {other:?}"),
        }
    }
}

#[test]
fn an_app_not_running_says_how_to_start_it() {
    let port = NEVER_LISTENING_PORT;
    // If a system let this connect through, say so here, not as a confusing `Lost` below.
    assert!(
        std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), CONNECT_TIMEOUT).is_err(),
        "a connect to port 0 succeeded on this system"
    );
    // `Connection::new` reads an address it cannot parse as port 0, so check it reads a real port.
    let real = Connection::new(APP, &addr(4242), None);
    assert_eq!(real.port(), 4242);
    // The message names the address and the port it was given, not a fixed one. Nothing connects to 4242.
    let CallError::NotRunning(m) = real.explain(&std::io::Error::from(std::io::ErrorKind::NotConnected)) else { panic!("not `NotRunning`") };
    assert!(m.contains("127.0.0.1:4242") && m.contains("--control 4242"), "{m}");
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    let e = c.call(Request::new("document.inspect", json!({}))).unwrap_err();
    let CallError::NotRunning(m) = &e else { panic!("{e:?}") };
    assert!(m.starts_with(&format!("no Probe app is listening at 127.0.0.1:{port}")), "{m}");
    assert!(m.contains(&format!("`probe --control {port}`")), "{m}");
    assert_eq!(c.try_connect().unwrap_err().kind(), std::io::ErrorKind::NotConnected);
}

/// An app that goes away during a call is lost, not "not running"; the next call says it is not
/// running, and once it runs again the next call reaches it.
#[test]
fn an_app_gone_during_a_call_is_lost_and_reached_again_once_back() {
    let app = serve(0, Duration::ZERO, Duration::from_secs(10));
    let port = app.port();
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.call(Request::new("document.inspect", json!({}))).unwrap();
    // The port is closed from here until `serve` binds it again below, and a test that binds port 0
    // in that gap can be given it. The test needs it closed (to see "not running"), and std cannot
    // hold a bound socket that does not listen, so this window stays.
    app.stop();
    let e = c.call(Request::new("document.inspect", json!({}))).unwrap_err();
    let CallError::Lost(m) = &e else { panic!("{e:?}") };
    assert!(m.contains("may have quit") && m.contains("Inspect the design") && m.contains(&format!("`probe --control {port}`")), "{m}");
    assert!(matches!(c.call(Request::new("document.inspect", json!({}))), Err(CallError::NotRunning(_))));
    let _back = serve(port, Duration::ZERO, Duration::from_secs(10));
    assert_eq!(c.call(Request::new("ui.view", json!({}))).unwrap()["method"], json!("ui.view"));
}

/// A server that reads a request and closes the connection without a reply: the call is lost
/// (after one more try on a fresh connection), and the reply is never taken for "not running".
#[test]
fn a_connection_closed_without_a_reply_is_lost() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(stream).read_line(&mut line);
        }
    });
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    let e = c.call(Request::new("document.inspect", json!({}))).unwrap_err();
    assert!(matches!(e, CallError::Lost(_)), "{e:?}");
    assert!(!c.is_connected());
}

/// The wait a request asks for is set on the socket its reply is read from. On Windows a cloned
/// socket keeps its own receive timeout, so the reader and the writer are two sockets here, as
/// they behave there: set on the writer alone, every reply was read with the connect-time
/// `READ_TIMEOUT`, and a batch (`ONCE_TIMEOUT`) was reported lost after 300 s while the app ran it.
#[test]
fn a_read_timeout_is_set_on_the_socket_the_reply_is_read_from() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reader = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let writer = TcpStream::connect(("127.0.0.1", port)).unwrap();
    reader.set_read_timeout(Some(READ_TIMEOUT)).unwrap();
    writer.set_read_timeout(Some(READ_TIMEOUT)).unwrap();
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.conn = Some((BufReader::new(reader), writer));
    for t in [ONCE_TIMEOUT, Duration::from_secs(2), READ_TIMEOUT] {
        c.set_read_timeout(t);
        let Some((reader, _)) = &c.conn else { panic!("the connection is kept") };
        assert_eq!(reader.get_ref().read_timeout().unwrap(), Some(t));
    }
}

/// A short wait asked for one request ends its read on time (on Windows it waited the
/// connect-time 300 s instead): the app answering later is reported as not answering.
#[test]
fn a_short_read_timeout_ends_the_read_on_time() {
    let app = serve(0, Duration::from_millis(1500), Duration::from_secs(10));
    let mut c = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    let started = Instant::now();
    let e = c.quick("document.inspect", json!({}), Duration::from_millis(200)).unwrap_err();
    let CallError::Lost(m) = &e else { panic!("{e:?}") };
    assert!(m.contains("did not answer"), "{m}");
    assert!(started.elapsed() < Duration::from_millis(1200), "the read waited {:?}", started.elapsed());
}

/// On a patient connection (the Assistant's endpoint: the app holds every request up to its long
/// wait, as a person may have to allow it) a request that outlasts the client's read timeout is
/// still waited for, and its reply arrives: it is never "did not answer" while the app holds it.
/// On any other connection the read timeout stays as it was.
#[test]
fn a_patient_connection_waits_for_the_app_past_the_read_timeout() {
    for patient in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                std::thread::sleep(Duration::from_millis(600));
                let _ = req.reply.send(json!({"ok": true, "result": {"method": req.method}}));
            }
        });
        let waits = ServerWaits { short: Duration::from_secs(5), long: Duration::from_secs(5), token: Duration::from_secs(5) };
        let hub = Arc::new(Hub::new(Probe, || {}, 1 << 20).with_waits(waits));
        let _stop = hub.listen_stoppable(listener, TOKEN.into(), tx, patient).unwrap();
        let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
        let reply = c.exchange_with_timeout(Request::new("solid.slow", json!({})), true, Some(Duration::from_millis(150)));
        if patient {
            let reply = reply.unwrap_or_else(|e| panic!("patient: {e:?}"));
            assert_eq!(reply["result"]["method"], json!("solid.slow"), "{reply}");
        } else {
            let e = reply.unwrap_err();
            let CallError::Lost(m) = &e else { panic!("{e:?}") };
            assert!(m.contains("did not answer"), "{m}");
        }
    }
}

/// A request the app says is still running is waited for through `control.pending`, on the same
/// connection, and its own reply is the call's result.
#[test]
fn a_request_still_running_is_waited_for_through_pending() {
    let app = serve(0, Duration::from_millis(400), Duration::from_millis(50));
    let mut c = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    c.set_waits(Waits { pending: Duration::from_secs(10), settle: Duration::from_secs(10), poll: Duration::from_millis(5) });
    let r = c.call(Request::new("solid.slow", json!({"n": 2}))).unwrap();
    assert_eq!(r, json!({"method": "solid.slow", "params": {"n": 2}}));
    assert!(!c.has_outstanding());
    assert_eq!(c.pending().unwrap(), json!({"pending": null}));
}

/// Past the wait, the call says the request is still running, and `pending` later has its end.
#[test]
fn a_request_still_running_past_the_wait_is_reported_and_its_end_kept() {
    let app = serve(0, Duration::from_millis(400), Duration::from_millis(20));
    let mut c = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    c.set_waits(Waits { pending: Duration::from_millis(30), settle: Duration::from_secs(10), poll: Duration::from_millis(5) });
    let mut slow = Request::new("solid.slow", json!({}));
    slow.what = "`solid.slow` (now)".into();
    let e = c.call(slow).unwrap_err();
    let CallError::StillRunning(m) = &e else { panic!("{e:?}") };
    assert!(m.starts_with(STILL_RUNNING) && m.contains("`solid.slow` (now)") && m.contains("will still apply"), "{m}");
    assert!(c.has_outstanding());
    let end = c.pending().unwrap();
    assert_eq!(end["done"], json!(true), "{end}");
    assert_eq!(end["reply"]["result"]["method"], json!("solid.slow"), "{end}");
}

/// #46698: after a reconnect (a fresh connection with nothing outstanding of its own),
/// `Connection::pending` still queries the app so requests left running by other or closed
/// connections appear in `others` with their note and can be cancelled by `{connection, id}`.
#[test]
fn pending_on_a_fresh_connection_reports_other_connections_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel::<ControlRequest>();
    let (started_tx, started_rx) = channel::<()>();
    let (release_tx, release_rx) = channel::<()>();
    let worker = std::thread::spawn(move || {
        let mut started = Some(started_tx);
        let mut release = Some(release_rx);
        for req in rx {
            if !req.ticket.take() {
                let _ = req.reply.send(json!({"ok": false, "cancelled": true, "error": "cancelled"}));
                continue;
            }
            if req.method == "blocker"
                && let Some(s) = started.take()
                && let Some(r) = release.take()
            {
                let _ = s.send(());
                let _ = r.recv();
            }
            let _ = req.reply.send(json!({"ok": true, "result": {"method": req.method}}));
        }
    });
    let waits = ServerWaits { short: Duration::from_millis(40), long: Duration::from_millis(40), token: Duration::from_secs(5) };
    let hub = Arc::new(Hub::new(Probe, || {}, 1 << 20).with_waits(waits));
    let stop = hub.listen_stoppable(listener, TOKEN.into(), tx, false).unwrap();

    // Connection A holds the worker with `blocker`.
    let mut a = Connection::new(APP, &addr(port), Some(TOKEN));
    a.set_waits(Waits { pending: Duration::from_millis(20), settle: Duration::from_secs(5), poll: Duration::from_millis(5) });
    let err = a.call(Request::new("blocker", json!({}))).unwrap_err();
    assert!(matches!(err, CallError::StillRunning(_)), "{err:?}");
    started_rx.recv_timeout(Duration::from_secs(5)).expect("blocker started");

    // Connection B queues a second request and then disconnects (simulating a timed-out client).
    let mut b = Connection::new(APP, &addr(port), Some(TOKEN));
    b.set_waits(Waits { pending: Duration::from_millis(20), settle: Duration::from_secs(5), poll: Duration::from_millis(5) });
    let err = b.call(Request::new("queued.sweep", json!({}))).unwrap_err();
    assert!(matches!(err, CallError::StillRunning(_)), "{err:?}");
    drop(b);

    // Fresh Connection C (never connected yet) asks `pending`: must see `others` and its note.
    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    let p = c.pending().unwrap();
    assert!(p["pending"].is_null(), "{p}");
    let others = p["others"].as_array().cloned().unwrap_or_default();
    let queued = others.iter().find(|r| r["method"] == "queued.sweep").unwrap_or_else(|| panic!("expected queued.sweep in others: {p}"));
    assert!(p["note"].as_str().is_some_and(|n| n.contains("other connections")), "{p}");

    // Cancel the orphaned queued request from Connection C using its connection & id.
    let cancelled = c.cancel(json!({"connection": queued["connection"], "id": queued["id"]})).unwrap();
    assert_eq!(cancelled["outcome"], "removed", "{cancelled}");

    // Release the blocker, wait for a follow-up round-trip so the worker drains, then check idle.
    release_tx.send(()).unwrap();
    let _ = a.pending();
    assert_eq!(c.call(Request::new("ping", json!({}))).unwrap()["method"], "ping");
    let idle = c.pending().unwrap();
    assert_eq!(idle, json!({"pending": null}), "{idle}");

    // When no app listens, `pending` reports `NotRunning` rather than claiming nothing is running.
    let mut offline = Connection::new(APP, &addr(NEVER_LISTENING_PORT), Some(TOKEN));
    assert!(matches!(offline.pending(), Err(CallError::NotRunning(_))));

    drop(a);
    drop(c);
    stop.stop();
    worker.join().unwrap();
}

/// An attached progress sink receives monotonically increasing `WaitProgress` updates while
/// polling `control.pending`, and an out-of-band cancel flag stops the wait early.
#[test]
fn progress_sink_and_cancel_flag_govern_pending_wait() {
    use std::sync::Mutex;

    let app = serve(0, Duration::from_millis(250), Duration::from_millis(30));
    let mut c = Connection::new(APP, &addr(app.port()), Some(TOKEN));
    c.set_waits(Waits { pending: Duration::from_secs(5), settle: Duration::from_secs(5), poll: Duration::from_millis(10) });
    c.set_progress_interval(Duration::from_millis(20));

    let updates: Arc<Mutex<Vec<WaitProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&updates);
    c.set_progress_sink(Some(Arc::new(move |u| {
        log.lock().unwrap().push(u.clone());
    })));
    let r = c.call(Request::new("solid.slow", json!({"n": 1}))).unwrap();
    assert_eq!(r["method"], "solid.slow");
    let updates = updates.lock().unwrap();
    assert!(updates.len() >= 2, "expected multiple progress updates: {updates:?}");
    for pair in updates.windows(2) {
        assert!(pair[1].progress > pair[0].progress, "progress must increase: {updates:?}");
    }
    assert!(updates.last().unwrap().message.contains("finished"), "{updates:?}");

    let flag = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&flag);
    c.set_cancel_flag(Some(flag));
    c.set_progress_sink(Some(Arc::new(move |_| {
        trigger.store(true, Ordering::SeqCst);
    })));
    let err = c.call(Request::new("solid.slow", json!({"n": 2}))).unwrap_err();
    assert!(matches!(err, CallError::Refused(ref m) if m.starts_with("cancelled:")), "{err:?}");
}

/// Exercise the client's cancellation path with the control protocol's actual reply shapes.
fn cancellation_replies(cancel_reply: Value, follow_up: Option<Value>) -> (Connection, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut answer = |method: &str, response: Value| {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], method);
            writeln!(stream, "{response}").unwrap();
        };
        answer("solid.slow", json!({"ok": false, "running": true}));
        answer("control.cancel", cancel_reply);
        if let Some(reply) = follow_up {
            answer("control.pending", reply);
        }
    });
    let mut connection = Connection::new(APP, &addr(port), Some(TOKEN));
    let flag = Arc::new(AtomicBool::new(false));
    connection.set_cancel_flag(Some(Arc::clone(&flag)));
    connection.set_progress_sink(Some(Arc::new(move |_| {
        flag.store(true, Ordering::SeqCst);
    })));
    (connection, worker)
}

#[test]
fn a_refused_cancellation_leaves_the_request_pending() {
    let (mut connection, worker) = cancellation_replies(
        json!({"ok": false, "cancellable": false, "error": "cannot be cancelled: request already runs in the app"}),
        Some(json!({"ok": true, "result": {"pending": 1, "done": true, "reply": {"ok": true, "result": "finished"}}})),
    );
    let error = connection.call(Request::new("solid.slow", json!({}))).unwrap_err();
    assert!(matches!(error, CallError::StillRunning(_)), "{error:?}");
    assert!(connection.has_outstanding());
    connection.set_cancel_flag(None);
    connection.set_progress_sink(None);
    assert_eq!(connection.pending().unwrap()["reply"]["result"], "finished");
    assert!(!connection.has_outstanding());
    worker.join().unwrap();
}

#[test]
fn a_request_that_finishes_during_cancellation_returns_its_result() {
    let (mut connection, worker) = cancellation_replies(
        json!({"ok": true, "result": {"cancelled": null, "pending": 1, "done": true, "reply": {"ok": true, "result": "finished"}}}),
        None,
    );
    assert_eq!(connection.call(Request::new("solid.slow", json!({}))).unwrap(), "finished");
    assert!(!connection.has_outstanding());
    worker.join().unwrap();
}

#[test]
fn read_only_request_skips_settle_earlier_when_outstanding() {
    struct ReadProbe;
    impl Protocol for ReadProbe {
        fn summary(&self, method: &str, p: &Value) -> Summary {
            Probe.summary(method, p)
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

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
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
                    let _ = req.reply.send(json!({"ok": true, "result": {"method": req.method}}));
                });
            } else {
                let _ = req.reply.send(json!({"ok": true, "result": {"method": req.method}}));
            }
        }
    });
    let waits = ServerWaits { short: Duration::from_millis(60), long: Duration::from_millis(60), token: Duration::from_secs(5) };
    let hub = Arc::new(Hub::new(ReadProbe, || {}, 1 << 20).with_waits(waits));
    let _stop = hub.listen_stoppable(listener, TOKEN.into(), tx, false).unwrap();

    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.set_waits(Waits { pending: Duration::from_millis(80), settle: Duration::from_secs(5), poll: Duration::from_millis(20) });

    let err = c.call(Request::new("slow", json!({}))).unwrap_err();
    assert!(matches!(err, CallError::StillRunning(_)), "{err:?}");
    assert!(c.has_outstanding());

    // A read_only request executes immediately without blocking for `settle` (5s) or failing StillRunning.
    let started = Instant::now();
    let mut read_req = Request::new("engine.execute", json!({"command": "document.list"}));
    read_req.read_only = true;
    let listed = c.call(read_req).unwrap();
    assert_eq!(listed["method"], "engine.execute", "{listed}");
    assert!(started.elapsed() < Duration::from_secs(2), "read_only bypassed settle_earlier: {:?}", started.elapsed());
    assert!(c.has_outstanding(), "outstanding request stays tracked");

    gate_tx.send(()).unwrap();
    let settled = c.pending().unwrap();
    assert_eq!((&settled["done"], &settled["reply"]["result"]["method"]), (&json!(true), &json!("slow")), "{settled}");
    assert!(!c.has_outstanding());
}

/// A `Request::once` call (such as `engine.batch`) emits periodic `WaitProgress` updates while
/// waiting for the app's reply, preserves a reply split across read-timeout wakes, and emits no
/// sink updates when no sink is attached (#32750).
#[test]
fn once_request_emits_progress_updates_before_reply_and_preserves_split_reply() {
    use std::sync::Mutex;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (progress_tx, progress_rx) = channel::<()>();
    let server = std::thread::spawn(move || {
        // First connection: slow reply split across read-timeout progress wakes.
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["method"], "engine.batch");
        for _ in 0..2 {
            progress_rx.recv_timeout(Duration::from_secs(5)).expect("timed out waiting for initial progress");
        }
        write!(stream, "{{\"id\":{},\"ok\":true,", req["id"]).unwrap();
        stream.flush().unwrap();
        progress_rx.recv_timeout(Duration::from_secs(5)).expect("timed out waiting for split-reply progress");
        writeln!(stream, "\"result\":{{\"steps\":3}}}}").unwrap();
        stream.flush().unwrap();

        // Second connection: no progress sink attached.
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
        let req: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["method"], "engine.batch");
        writeln!(stream, "{}", json!({"id": req["id"], "ok": true, "result": {"steps": 1}})).unwrap();
    });

    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.set_progress_interval(Duration::from_millis(25));
    let updates: Arc<Mutex<Vec<WaitProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&updates);
    c.set_progress_sink(Some(Arc::new(move |u| {
        log.lock().unwrap().push(u.clone());
        let _ = progress_tx.send(());
    })));

    let mut batch = Request::new("engine.batch", json!({"commands": []}));
    batch.once = true;
    batch.what = "`engine.batch` (3 steps)".into();
    let reply = c.call(batch).unwrap();
    assert_eq!(reply, json!({"steps": 3}));

    let first_count = {
        let recorded = updates.lock().unwrap();
        let running: Vec<&WaitProgress> = recorded.iter().filter(|u| u.message.contains("running in the app")).collect();
        assert!(running.len() >= 3, "expected at least 3 progress updates before reply: {recorded:?}");
        for u in &running {
            assert!(u.message.contains("`engine.batch` (3 steps)"), "{u:?}");
        }
        for pair in recorded.windows(2) {
            assert!(pair[1].progress > pair[0].progress, "progress must increase: {recorded:?}");
        }
        assert!(recorded.last().unwrap().message.contains("finished"), "{recorded:?}");
        recorded.len()
    };

    c.set_progress_sink(None);
    let mut batch2 = Request::new("engine.batch", json!({"commands": []}));
    batch2.once = true;
    let reply2 = c.call(batch2).unwrap();
    assert_eq!(reply2, json!({"steps": 1}));
    assert_eq!(updates.lock().unwrap().len(), first_count, "cleared sink must receive no updates");
    server.join().unwrap();
}

/// When a `Request::once` call emits progress during its initial wait and the app later hands it
/// off as `"running": true`, progress counters stay strictly monotonic through `control.pending`
/// until completion (#32750).
#[test]
fn once_request_progress_continues_monotonically_into_pending_wait() {
    use std::sync::Mutex;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (progress_tx, progress_rx) = channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut read_req = || -> Value {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            serde_json::from_str(&line).unwrap()
        };

        let first = read_req();
        assert_eq!(first["method"], "engine.batch");
        for _ in 0..2 {
            progress_rx.recv_timeout(Duration::from_secs(5)).expect("timed out waiting for pre-handoff progress");
        }
        writeln!(stream, "{}", json!({"id": first["id"], "ok": false, "running": true})).unwrap();

        let p1 = read_req();
        assert_eq!(p1["method"], "control.pending");
        writeln!(stream, "{}", json!({"id": p1["id"], "ok": true, "result": {"pending": 1, "done": false}})).unwrap();

        let p2 = read_req();
        assert_eq!(p2["method"], "control.pending");
        writeln!(
            stream,
            "{}",
            json!({"id": p2["id"], "ok": true, "result": {"pending": 1, "done": true, "reply": {"ok": true, "result": {"done_steps": 3}}}})
        )
        .unwrap();
    });

    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.set_waits(Waits { pending: Duration::from_secs(5), settle: Duration::from_secs(5), poll: Duration::from_millis(15) });
    c.set_progress_interval(Duration::from_millis(25));
    let updates: Arc<Mutex<Vec<WaitProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&updates);
    c.set_progress_sink(Some(Arc::new(move |u| {
        log.lock().unwrap().push(u.clone());
        let _ = progress_tx.send(());
    })));

    let mut batch = Request::new("engine.batch", json!({"commands": []}));
    batch.once = true;
    let reply = c.call(batch).unwrap();
    assert_eq!(reply, json!({"done_steps": 3}));

    let recorded = updates.lock().unwrap();
    let still_idx = recorded.iter().position(|u| u.message.contains("still running")).expect("expected still-running handoff update");
    assert!(still_idx >= 2, "expected progress updates before the still-running reply: {recorded:?}");
    for pair in recorded.windows(2) {
        assert!(pair[1].progress > pair[0].progress, "progress must not reset on pending handoff: {recorded:?}");
    }
    assert!(recorded.last().unwrap().message.contains("finished"), "{recorded:?}");
    server.join().unwrap();
}

/// Settling an earlier in-flight request via `settle_earlier` carries the same progress counter
/// into the subsequent request (and across a `"busy"` retry) so progress numbers remain strictly
/// increasing on one token, while a silent fast request emits no `"finished in the app"` update
/// (#32750).
#[test]
fn progress_counter_stays_strictly_increasing_from_settle_earlier_into_new_request() {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (progress_tx, progress_rx) = channel::<WaitProgress>();
    let progress_rx = Arc::new(Mutex::new(progress_rx));
    let pending_calls = Arc::new(AtomicUsize::new(0));
    let busy_calls = Arc::new(AtomicUsize::new(0));

    let server = std::thread::spawn(move || {
        let mut handlers = Vec::new();
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let progress_rx = Arc::clone(&progress_rx);
            let pending_calls = Arc::clone(&pending_calls);
            let busy_calls = Arc::clone(&busy_calls);
            handlers.push(std::thread::spawn(move || {
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let wait_for_progress = |needle: &str, count: usize| {
                    let rx = progress_rx.lock().unwrap();
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let mut seen = 0usize;
                    while seen < count {
                        let left = deadline.saturating_duration_since(Instant::now());
                        assert!(!left.is_zero(), "timed out waiting for {count} `{needle}` progress events");
                        let ev = rx.recv_timeout(left).unwrap_or_else(|_| panic!("timed out waiting for `{needle}` progress event"));
                        if ev.message.contains(needle) {
                            seen += 1;
                        }
                    }
                };
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let reply = match req["method"].as_str() {
                        Some("slow_old" | "slow_old_2") => {
                            json!({"id": req["id"], "ok": false, "running": true})
                        }
                        Some("control.pending") => match pending_calls.fetch_add(1, Ordering::SeqCst) {
                            0 | 1 | 3 | 4 | 6 => json!({"id": req["id"], "ok": true, "result": {"pending": 1, "done": false}}),
                            2 => {
                                wait_for_progress("slow_old", 1);
                                json!({"id": req["id"], "ok": true, "result": {"pending": 1, "done": true, "reply": {"ok": true, "result": {"settled": 1}}}})
                            }
                            5 => {
                                wait_for_progress("slow_old_2", 1);
                                json!({"id": req["id"], "ok": true, "result": {"pending": 1, "done": true, "reply": {"ok": true, "result": {"settled": 2}}}})
                            }
                            7 => {
                                wait_for_progress("an earlier request", 1);
                                json!({"id": req["id"], "ok": true, "result": {"pending": 1, "done": true, "reply": {"ok": true, "result": {"settled": 3}}}})
                            }
                            other => panic!("unexpected control.pending call #{other}"),
                        },
                        Some("engine.batch") => {
                            wait_for_progress("engine.batch", 2);
                            json!({"id": req["id"], "ok": true, "result": {"batch": "ok"}})
                        }
                        Some("fast.noop") => {
                            json!({"id": req["id"], "ok": true, "result": {"noop": true}})
                        }
                        Some("slow_after_busy") => {
                            if busy_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                                json!({"id": req["id"], "ok": false, "busy": true})
                            } else {
                                wait_for_progress("slow_after_busy", 2);
                                json!({"id": req["id"], "ok": true, "result": {"retried": true}})
                            }
                        }
                        Some("control.capabilities") => {
                            json!({"id": req["id"], "ok": true, "result": {"patient_wait_ms": 5000}})
                        }
                        other => panic!("unexpected method {other:?}"),
                    };
                    writeln!(stream, "{reply}").unwrap();
                    stream.flush().unwrap();
                }
            }));
        }
        for h in handlers {
            h.join().unwrap();
        }
    });

    let mut c = Connection::new(APP, &addr(port), Some(TOKEN));
    c.set_progress_interval(Duration::from_millis(15));
    let updates: Arc<Mutex<Vec<WaitProgress>>> = Arc::new(Mutex::new(Vec::new()));

    // Part 1: settle an earlier running request (`slow_old`), then wait on a slow `Request::once`.
    c.set_waits(Waits { pending: Duration::ZERO, settle: Duration::from_secs(5), poll: Duration::from_millis(10) });
    let err = c.call(Request::new("slow_old", json!({}))).unwrap_err();
    assert!(matches!(err, CallError::StillRunning(_)), "{err:?}");
    assert!(c.has_outstanding());

    c.set_waits(Waits { pending: Duration::from_secs(5), settle: Duration::from_secs(5), poll: Duration::from_millis(10) });
    let log = Arc::clone(&updates);
    let tx = progress_tx.clone();
    c.set_progress_sink(Some(Arc::new(move |u| {
        log.lock().unwrap().push(u.clone());
        let _ = tx.send(u.clone());
    })));

    let mut batch = Request::new("engine.batch", json!({"commands": []}));
    batch.once = true;
    let reply = c.call(batch).unwrap();
    assert_eq!(reply, json!({"batch": "ok"}));

    {
        let mut recorded = updates.lock().unwrap();
        let old_count = recorded.iter().filter(|u| u.message.contains("slow_old")).count();
        let batch_count = recorded.iter().filter(|u| u.message.contains("engine.batch")).count();
        assert!(old_count >= 2, "expected settle_earlier progress for slow_old: {recorded:?}");
        assert!(batch_count >= 3, "expected progress + completion for engine.batch: {recorded:?}");
        for pair in recorded.windows(2) {
            assert!(
                pair[1].progress > pair[0].progress,
                "BUG-33957: progress counter regressed from {} to {} across settle_earlier into new request: {recorded:?}",
                pair[0].progress,
                pair[1].progress
            );
        }
        assert!(recorded.last().unwrap().message.contains("finished"), "{recorded:?}");
        recorded.clear();
    }

    // Part 2: settle an earlier running request (`slow_old_2`), then run a fast silent request (`fast.noop`).
    c.set_progress_sink(None);
    c.set_waits(Waits { pending: Duration::ZERO, settle: Duration::from_secs(5), poll: Duration::from_millis(10) });
    let err2 = c.call(Request::new("slow_old_2", json!({}))).unwrap_err();
    assert!(matches!(err2, CallError::StillRunning(_)), "{err2:?}");

    c.set_waits(Waits { pending: Duration::from_secs(5), settle: Duration::from_secs(5), poll: Duration::from_millis(10) });
    let log = Arc::clone(&updates);
    let tx = progress_tx.clone();
    c.set_progress_sink(Some(Arc::new(move |u| {
        log.lock().unwrap().push(u.clone());
        let _ = tx.send(u.clone());
    })));
    let fast_reply = c.call(Request::new("fast.noop", json!({}))).unwrap();
    assert_eq!(fast_reply, json!({"noop": true}));

    {
        let mut recorded = updates.lock().unwrap();
        assert_eq!(recorded.len(), 2, "expected only settle_earlier updates for slow_old_2: {recorded:?}");
        assert!(
            recorded.iter().all(|u| !u.message.contains("fast.noop")),
            "BUG-33957-SILENT: silent request after settle_earlier must not emit finished progress: {recorded:?}"
        );
        for pair in recorded.windows(2) {
            assert!(pair[1].progress > pair[0].progress, "progress must increase: {recorded:?}");
        }
        recorded.clear();
    }

    // Part 3: `"busy"` refusal settles the unknown earlier request and keeps the counter across the retry.
    let retry_reply = c.exchange_with_timeout(Request::new("slow_after_busy", json!({})), true, Some(Duration::from_millis(20))).unwrap();
    assert_eq!((&retry_reply["ok"], &retry_reply["result"]), (&json!(true), &json!({"retried": true})));

    {
        let recorded = updates.lock().unwrap();
        let earlier_count = recorded.iter().filter(|u| u.message.contains("an earlier request")).count();
        let retry_count = recorded.iter().filter(|u| u.message.contains("slow_after_busy")).count();
        assert!(earlier_count >= 2, "expected settle_earlier progress after busy refusal: {recorded:?}");
        assert!(retry_count >= 3, "expected retry progress + completion: {recorded:?}");
        for pair in recorded.windows(2) {
            assert!(
                pair[1].progress > pair[0].progress,
                "BUG-33957-BUSY: progress counter regressed from {} to {} across busy retry: {recorded:?}",
                pair[0].progress,
                pair[1].progress
            );
        }
        assert!(recorded.last().unwrap().message.contains("finished"), "{recorded:?}");
    }

    drop(c);
    server.join().unwrap();
}

#[test]
fn only_an_address_on_this_machine_is_a_control_address() {
    for addr in ["127.0.0.1:7878", "127.0.0.2:7878", "[::1]:7878", "localhost:7878", "LocalHost:7878"] {
        assert_eq!(not_loopback(addr), None, "{addr}");
    }
    for addr in ["example.com:7878", "192.168.1.10:7878", "[2001:db8::1]:7878", "0.0.0.0:7878", "localhost.example.com:7878", "7878"] {
        let why = not_loopback(addr).unwrap_or_else(|| panic!("{addr} accepted"));
        assert!(why.contains(addr) && why.contains("not on this machine"), "{addr}: {why}");
    }
}

#[test]
fn a_remote_address_is_never_connected_to() {
    // Refused before any socket opens, so no request (and no token) is ever written.
    let mut c = Connection::new(APP, "192.0.2.1:7878", Some(TOKEN));
    let err = c.connect().unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotConnected, "{err}");
    assert!(err.to_string().contains("not on this machine"), "{err}");
    assert!(!c.is_connected());
    assert_eq!(c.serial(), 0);
}

#[test]
fn a_localhost_that_resolves_to_another_machine_is_never_connected_to() {
    let mut c = Connection::new(APP, "localhost:7878", Some(TOKEN));
    c.set_resolver(|_| Ok(vec![([192, 0, 2, 1], 7878).into()]));
    for err in [c.connect().unwrap_err(), c.open_stream().unwrap_err()] {
        assert_eq!(err.kind(), std::io::ErrorKind::NotConnected, "{err}");
        assert!(err.to_string().contains("resolves to 192.0.2.1:7878, not this machine"), "{err}");
    }
    assert!(!c.is_connected());
    assert_eq!(c.serial(), 0);
}

#[test]
fn only_the_loopback_address_of_a_name_is_connected_to() {
    static PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let app = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = app.local_addr().unwrap();
    PORT.store(addr.port(), Ordering::SeqCst);
    let mut c = Connection::new(APP, &format!("localhost:{}", addr.port()), Some(TOKEN));
    c.set_resolver(|_| {
        let port = PORT.load(Ordering::SeqCst);
        Ok(vec![([192, 0, 2, 1], port).into(), ([127, 0, 0, 1], port).into()])
    });
    assert_eq!(c.open_stream().unwrap().peer_addr().unwrap(), addr);
}
