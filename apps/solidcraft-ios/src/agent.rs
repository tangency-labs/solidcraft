//! Native API transport and Keychain storage. No agent executable is launched on iPadOS.
use solidcraft_ui_egui::agent_chat::backend::{HttpRequest, Secrets};

pub fn http(request: &HttpRequest) -> Result<(u16, Vec<u8>), String> {
    use std::{sync::Arc, time::Duration};
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(request.timeout_s.clamp(1, 3600))))
        .timeout_connect(Some(Duration::from_secs(10)))
        // Never forward the user's authorization header to a redirect target.
        .max_redirects(0)
        .user_agent("SolidCraft iPad")
        .build()
        .into();
    let response = match request.method {
        "POST" => {
            let mut r = agent.post(&request.url);
            for (key, value) in &request.headers {
                r = r.header(key, value);
            }
            r.send(request.body.as_deref().unwrap_or_default())
        }
        "GET" => {
            let mut r = agent.get(&request.url);
            for (key, value) in &request.headers {
                r = r.header(key, value);
            }
            r.call()
        }
        _ => return Err("unsupported API request method".into()),
    };
    let mut response = response.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(|e| e.to_string())?;
    Ok((status, body))
}

pub struct Keychain;
impl Keychain {
    fn entry(id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("SolidCraft agent chat", id).map_err(|e| e.to_string())
    }
}
impl Secrets for Keychain {
    fn get(&self, id: &str) -> Result<Option<String>, String> {
        match Self::entry(id)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        Self::entry(id)?.set_password(secret).map_err(|e| e.to_string())
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    const WAIT: Duration = Duration::from_secs(10);

    fn request(url: String) -> HttpRequest {
        HttpRequest { method: "GET", url, headers: vec![], body: None, timeout_s: 5 }
    }

    fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (listener, url)
    }

    // Read one bounded, non-streaming request. Neither credentials nor request bodies are logged.
    fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        let mut bytes = vec![];
        while !bytes.ends_with(b"\r\n\r\n") {
            assert!(bytes.len() < 32 * 1024, "bounded test request headers");
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            bytes.push(byte[0]);
        }
        let headers = String::from_utf8(bytes).unwrap();
        let len = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find_map(|(name, value)| name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().unwrap()));
        let len = len.unwrap_or_default();
        assert!(len <= 1024 * 1024, "bounded test request body");
        let mut body = vec![0; len];
        stream.read_exact(&mut body).unwrap();
        (headers, body)
    }

    fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) {
        write!(stream, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
            .unwrap();
        stream.write_all(body).unwrap();
    }

    struct TestSecret(String);
    impl TestSecret {
        fn new() -> Self {
            Self(format!("ipad-native-test-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()))
        }
    }
    impl Drop for TestSecret {
        fn drop(&mut self) {
            let _ = Keychain.delete(&self.0);
        }
    }

    #[test]
    fn native_keychain_creates_updates_isolates_and_deletes_ephemeral_credentials() {
        let first = TestSecret::new();
        let second = TestSecret::new();
        assert!(Keychain.get(&first.0).unwrap().is_none());
        assert!(Keychain.get(&second.0).unwrap().is_none());
        Keychain.set(&first.0, "ephemeral-first").unwrap();
        Keychain.set(&second.0, "ephemeral-second").unwrap();
        assert!(Keychain.get(&first.0).unwrap().as_deref() == Some("ephemeral-first"));
        Keychain.set(&first.0, "ephemeral-replaced").unwrap();
        assert!(Keychain.get(&first.0).unwrap().as_deref() == Some("ephemeral-replaced"));
        assert!(Keychain.get(&second.0).unwrap().as_deref() == Some("ephemeral-second"));
        Keychain.delete(&first.0).unwrap();
        assert!(Keychain.get(&first.0).unwrap().is_none());
        assert!(Keychain.get(&second.0).unwrap().as_deref() == Some("ephemeral-second"));
        Keychain.delete(&first.0).unwrap();
        Keychain.delete(&second.0).unwrap();
        assert!(Keychain.get(&second.0).unwrap().is_none());
    }

    #[test]
    fn native_http_preserves_authentication_json_and_error_statuses() {
        for (method, status) in [("GET", 200), ("POST", 401)] {
            let (listener, url) = listener();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let seen = read_request(&mut stream);
                respond(&mut stream, status, b"{\"result\":\"local\"}");
                seen
            });
            let mut req = request(format!("{url}/v1/models"));
            req.method = method;
            req.headers = vec![("Authorization".into(), "Bearer ephemeral-test-only".into()), ("Content-Type".into(), "application/json".into())];
            req.body = (method == "POST").then(|| b"{\"model\":\"local-test\"}".to_vec());
            let (code, body) = http(&req).unwrap();
            assert_eq!(code, status);
            assert_eq!(body, b"{\"result\":\"local\"}");
            let (headers, body) = server.join().unwrap();
            assert!(headers.starts_with(&format!("{method} /v1/models HTTP/1.1\r\n")));
            assert!(headers.to_ascii_lowercase().contains("authorization: bearer ephemeral-test-only\r\n"));
            assert_eq!(body, req.body.unwrap_or_default());
        }
    }

    #[test]
    fn native_http_never_follows_redirects_or_forwards_credentials() {
        for status in [301, 302, 303, 307, 308] {
            let (sink, destination) = listener();
            sink.set_nonblocking(true).unwrap();
            let (origin, url) = listener();
            let server = thread::spawn(move || {
                let (mut stream, _) = origin.accept().unwrap();
                let (headers, _) = read_request(&mut stream);
                assert!(headers.to_ascii_lowercase().contains("authorization: bearer ephemeral-test-only\r\n"));
                write!(stream, "HTTP/1.1 {status} Redirect\r\nLocation: {destination}/stolen\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            });
            let mut req = request(url);
            req.headers.push(("Authorization".into(), "Bearer ephemeral-test-only".into()));
            let (actual, body) = http(&req).unwrap();
            assert_eq!(actual, status);
            assert!(body.is_empty());
            server.join().unwrap();
            assert_eq!(sink.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock, "no connection to the redirect destination");
        }
    }

    #[test]
    fn native_http_caps_announced_and_chunked_response_bodies() {
        for chunked in [false, true] {
            let (listener, url) = listener();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_request(&mut stream);
                let count = (16 << 20) + 1;
                let header = if chunked { "Transfer-Encoding: chunked".into() } else { format!("Content-Length: {count}") };
                write!(stream, "HTTP/1.1 200 Test\r\n{header}\r\nConnection: close\r\n\r\n").unwrap();
                if chunked {
                    write!(stream, "{count:x}\r\n").unwrap();
                }
                // The client may close as soon as Content-Length or its running limit rejects this.
                let _ = stream.write_all(&vec![b'x'; count]);
                if chunked {
                    let _ = stream.write_all(b"\r\n0\r\n\r\n");
                }
            });
            let error = http(&request(url)).unwrap_err();
            assert!(error.to_ascii_lowercase().contains("limit"), "response is rejected at the body limit: {error}");
            server.join().unwrap();
        }
    }

    #[test]
    fn native_http_timeout_ends_a_stalled_response() {
        let (listener, url) = listener();
        let (release, wait) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_request(&mut stream);
            // Synchronize cleanup; do not time the scheduler or compare elapsed wall-clock time.
            let _ = wait.recv_timeout(WAIT);
        });
        let mut req = request(url);
        req.timeout_s = 1;
        let result = http(&req);
        release.send(()).unwrap();
        server.join().unwrap();
        let error = result.unwrap_err();
        assert!(error.to_ascii_lowercase().contains("timeout"), "stalled request fails with the transport's timeout: {error}");
    }

    #[test]
    fn native_chat_cancel_discards_a_real_http_response_that_finishes_after_stop() {
        use serde_json::json;
        use solidcraft_ui_egui::{SolveApp, agent_chat, scenario::Harness};

        let (listener, url) = listener();
        let (entered, entered_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let mut completion = loop {
                let (mut connection, _) = listener.accept().unwrap();
                let (headers, _) = read_request(&mut connection);
                if headers.starts_with("GET /api/version ") || headers.starts_with("POST /api/show ") {
                    // The shared optional Ollama capability probe must also stay local.
                    respond(&mut connection, 404, b"{}");
                    continue;
                }
                assert!(headers.to_ascii_lowercase().contains("authorization: bearer ephemeral-cancel-test\r\n"));
                if headers.starts_with("POST /v1/chat/completions ") {
                    break connection;
                }
                assert!(headers.starts_with("GET /v1/models "));
                respond(&mut connection, 200, br#"{"data":[{"id":"local-test"}]}"#);
            };
            entered.send(()).unwrap();
            release_rx.recv_timeout(WAIT).unwrap();
            respond(&mut completion, 200, br#"{"choices":[{"message":{"role":"assistant","content":"LATE_RESPONSE_MUST_NOT_APPEAR"}}]}"#);
        });
        let (completed, completed_rx) = mpsc::channel();
        let secret = TestSecret::new();
        Keychain.set(&secret.0, "ephemeral-cancel-test").unwrap();
        let mut harness = Harness::new();
        harness.app.home.open = false;
        harness.call("ui.resize", json!({"width":1024,"height":1366}));
        harness.app.services.secrets = Some(Arc::new(Keychain));
        harness.app.services.agent_http = Some(Arc::new(move |r| {
            let result = http(r);
            if r.method == "POST" {
                completed.send(result.is_ok()).unwrap();
            }
            result
        }));
        harness.app.preferences.ai_features = true;
        agent_chat::control(&mut harness.app, &harness.ctx, &json!({"add_agent":{"id":secret.0,"name":"Local test","kind":"api","base_url":format!("{url}/v1"),"model":"local-test"},"agent":secret.0})).unwrap();
        harness.app.preferences.agents[0].key = true;
        assert!(agent_chat::settings::open_edit(&mut harness.app, &secret.0));
        harness.frames(3);
        harness.step(&json!({"click":{"handle":"ai_add:data_sharing"}})).unwrap();
        harness.step(&json!({"click":{"handle":"ai_add:add"}})).unwrap();
        assert!(harness.app.preferences.agents[0].ios_data_sharing.is_some(), "only the visible checkbox grants permission");
        let ctx = harness.ctx.clone();
        let app = &mut harness.app;
        agent_chat::connect(app, &ctx);
        let until = |app: &mut SolveApp, state: &str| {
            let deadline = Instant::now() + WAIT;
            loop {
                agent_chat::poll(app, &ctx);
                if agent_chat::status(app)["state"] == state {
                    break;
                }
                assert!(Instant::now() < deadline, "backend did not reach {state}");
                thread::yield_now();
            }
        };
        until(app, "ready");
        agent_chat::send(app, &ctx, "Local cancellation test".into());
        entered_rx.recv_timeout(WAIT).unwrap();
        agent_chat::cancel(app);
        until(app, "ready");
        // The socket is still held by the local server: Stop must finish without waiting for it.
        assert!(completed_rx.try_recv().is_err());
        release.send(()).unwrap();
        assert!(completed_rx.recv_timeout(WAIT).unwrap());
        server.join().unwrap();
        agent_chat::poll(app, &ctx);
        let status = agent_chat::status(app);
        assert_eq!(status["state"], "ready");
        assert!(!status["items"].to_string().contains("LATE_RESPONSE_MUST_NOT_APPEAR"));
        agent_chat::disconnect(app);
    }

    #[test]
    fn native_api_privacy_requires_visible_endpoint_consent_and_revocation_stops_the_chat() {
        use serde_json::json;
        use solidcraft_ui_egui::{agent_chat, scenario::Harness};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1024,"height":1366}));
        h.app.preferences.ai_features = true;
        h.app.services.agent_http = Some(Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Ok((200, br#"{"data":[{"id":"test"}]}"#.to_vec()))
        }));
        let config = json!({"id":"consent-test","kind":"api","base_url":"https://api.example.invalid/v1","model":"test"});
        agent_chat::control(&mut h.app, &h.ctx, &json!({"add_agent":config,"agent":"consent-test","connect":true})).unwrap();
        agent_chat::send(&mut h.app, &h.ctx, "private message".into());
        h.frames(3);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "old preferences, Connect, Send and capability probes cannot contact an unapproved endpoint");
        assert!(agent_chat::settings::open_edit(&mut h.app, "consent-test"));
        h.frames(3);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "opening Edit must not automatically list models before consent");
        let mut forged = config.clone();
        forged["ios_data_sharing"] = json!("v1:api:https://api.example.invalid/v1");
        assert!(agent_chat::control(&mut h.app, &h.ctx, &json!({"add_agent":forged})).is_err());
        assert!(solidcraft_ui_egui::prefs::set(&mut h.app, &json!({"agents":[forged]})).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0, "neither control path may grant permission");
        h.step(&json!({"click":{"handle":"ai_add:data_sharing"}})).unwrap();
        h.step(&json!({"click":{"handle":"ai_add:add"}})).unwrap();
        let granted = h.app.preferences.agents[0].ios_data_sharing.clone();
        assert!(granted.is_some());
        // A persisted grant survives reloading.
        let saved = serde_json::to_string(&h.app.preferences.agents[0]).unwrap();
        let restored: agent_chat::agents::AgentConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.ios_data_sharing, granted);
        agent_chat::connect(&mut h.app, &h.ctx);
        let deadline = Instant::now() + WAIT;
        while agent_chat::status(&h.app)["state"] != "ready" {
            agent_chat::poll(&mut h.app, &h.ctx);
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(calls.load(Ordering::SeqCst) > 0);
        assert!(agent_chat::settings::open_edit(&mut h.app, "consent-test"));
        h.frames(3);
        h.step(&json!({"click":{"handle":"ai_add:data_sharing"}})).unwrap();
        h.step(&json!({"click":{"handle":"ai_add:add"}})).unwrap();
        assert!(h.app.preferences.agents[0].ios_data_sharing.is_none());
        assert_ne!(agent_chat::status(&h.app)["state"], "ready", "saving a revocation disconnects the active chat");
        let count = calls.load(Ordering::SeqCst);
        agent_chat::connect(&mut h.app, &h.ctx);
        agent_chat::send(&mut h.app, &h.ctx, "private after revoke".into());
        h.frames(3);
        assert_eq!(calls.load(Ordering::SeqCst), count);
        // Re-enable through the same visible UI, then change a running chat's endpoint.
        assert!(agent_chat::settings::open_edit(&mut h.app, "consent-test"));
        h.frames(3);
        h.step(&json!({"click":{"handle":"ai_add:data_sharing"}})).unwrap();
        h.step(&json!({"click":{"handle":"ai_add:add"}})).unwrap();
        agent_chat::connect(&mut h.app, &h.ctx);
        let deadline = Instant::now() + WAIT;
        while agent_chat::status(&h.app)["state"] != "ready" {
            agent_chat::poll(&mut h.app, &h.ctx);
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let count = calls.load(Ordering::SeqCst);
        let mut changed = config;
        changed["base_url"] = json!("https://other.example.invalid/v1");
        agent_chat::control(&mut h.app, &h.ctx, &json!({"add_agent":changed,"connect":true})).unwrap();
        assert!(h.app.preferences.agents[0].ios_data_sharing.is_none());
        assert_ne!(agent_chat::status(&h.app)["state"], "ready", "an endpoint edit disconnects the already running backend");
        h.frames(3);
        assert_eq!(calls.load(Ordering::SeqCst), count, "cached models and a prior grant do not authorize a new endpoint");
    }

    /// The runner creates a new Simulator, trusts its temporary CA there only, serves three
    /// local HTTPS endpoints, and removes that Simulator afterwards. Never weaken the verifier.
    #[test]
    #[ignore = "requires scripts/test-ipad-api.py and its isolated Simulator trust store"]
    fn native_https_uses_ios_trust_and_rejects_untrusted_or_wrong_host_certificates() {
        let endpoints: serde_json::Value = serde_json::from_str(&std::env::var("SOLIDCRAFT_API_TEST_TLS").unwrap()).unwrap();
        for (kind, trusted) in [("trusted", true), ("wrong_host", false), ("untrusted", false)] {
            let url = endpoints[kind].as_str().unwrap();
            assert!(url.starts_with("https://127.0.0.1:"), "TLS tests only contact their local fixture");
            let mut req = request(url.into());
            req.headers.push(("Authorization".into(), "Bearer ephemeral-tls-test-only".into()));
            match http(&req) {
                Ok((status, body)) => {
                    assert!(trusted, "a non-trusted certificate must not establish HTTP");
                    assert_eq!(status, 200);
                    assert_eq!(body, b"{\"tls\":true}");
                }
                Err(error) => {
                    assert!(!trusted, "the isolated Simulator must trust its test CA: {error}");
                    assert!(
                        error.to_ascii_lowercase().contains("tls") || error.to_ascii_lowercase().contains("certificate"),
                        "the certificate verifier refuses the connection: {error}"
                    );
                }
            }
        }
    }
}
