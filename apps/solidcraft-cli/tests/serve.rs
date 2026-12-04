//! End-to-end integration tests for `solidcraft-cli serve`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("solidcraft-serve-test-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        match self.0.as_mut() {
            Some(c) => c.try_wait(),
            None => Ok(None),
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {:?}", self.text()))
    }
}

fn send_raw(addr: SocketAddr, request: &[u8]) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.write_all(request).unwrap();
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    let status = status_line.split_whitespace().nth(1).unwrap().parse::<u16>().unwrap();
    let mut headers = Vec::new();
    let mut content_length = None::<usize>;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        let (k, v) = trimmed.split_once(':').unwrap();
        let v = v.trim().to_string();
        if k.eq_ignore_ascii_case("content-length") {
            content_length = Some(v.parse().unwrap());
        }
        headers.push((k.to_ascii_lowercase(), v));
    }
    let body = match content_length {
        Some(len) => {
            let mut buf = vec![0u8; len];
            if len > 0 {
                reader.read_exact(&mut buf).unwrap();
            }
            buf
        }
        None => Vec::new(),
    };
    HttpResponse { status, headers, body }
}

fn http_get(addr: SocketAddr, path: &str, token: Option<&str>, extra_headers: &[(&str, &str)]) -> HttpResponse {
    let mut req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    send_raw(addr, req.as_bytes())
}

fn http_post_json(addr: SocketAddr, path: &str, token: Option<&str>, body: &Value, extra_headers: &[(&str, &str)]) -> HttpResponse {
    let payload = body.to_string();
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
        payload.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&payload);
    send_raw(addr, req.as_bytes())
}

fn http_post_bytes(addr: SocketAddr, path: &str, token: Option<&str>, payload: &[u8], extra_headers: &[(&str, &str)]) -> HttpResponse {
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/octet-stream\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        payload.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    let mut raw = req.into_bytes();
    raw.extend_from_slice(payload);
    send_raw(addr, &raw)
}

fn wait_for_listening_addr(stderr_path: &Path, child: &mut ChildGuard) -> SocketAddr {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = std::fs::read_to_string(stderr_path)
            && let Some(rest) = text.split("listening on http://").nth(1)
            && let Some(host_port) = rest.split_whitespace().next()
            && let Ok(addr) = host_port.parse::<SocketAddr>()
        {
            return addr;
        }
        if let Some(status) = child.try_wait().unwrap() {
            let stderr = std::fs::read_to_string(stderr_path).unwrap_or_default();
            panic!("solidcraft-cli serve exited early with {status}: {stderr}");
        }
        assert!(Instant::now() < deadline, "timed out waiting for listening URL in {}", stderr_path.display());
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn spawn_serve(dir: &TempDir, args: &[&str], env: &[(&str, Option<&str>)]) -> (ChildGuard, SocketAddr, PathBuf) {
    spawn_serve_in_dir(dir, None, args, env)
}

fn spawn_serve_in_dir(dir: &TempDir, cwd: Option<&Path>, args: &[&str], env: &[(&str, Option<&str>)]) -> (ChildGuard, SocketAddr, PathBuf) {
    let stderr_path = dir.path().join("serve.stderr.log");
    let stderr_file = std::fs::File::create(&stderr_path).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"));
    cmd.arg("serve")
        .args(args)
        .env("SOLIDCRAFT_GPU", "cpu")
        .env_remove("SOLIDCRAFT_SERVE_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr_file));
    if let Some(work) = cwd {
        cmd.current_dir(work);
    }
    for (k, v) in env {
        match v {
            Some(val) => {
                cmd.env(k, val);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }
    let child = cmd.spawn().unwrap();
    let mut guard = ChildGuard::new(child);
    let addr = wait_for_listening_addr(&stderr_path, &mut guard);
    (guard, addr, stderr_path)
}

fn open_sse(addr: SocketAddr, token: Option<&str>) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    let mut req = format!("GET /api/v1/events HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\n");
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    assert!(status_line.contains("200"), "SSE status: {status_line}");
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.trim_end_matches(['\r', '\n']).is_empty() {
            break;
        }
    }
    reader
}

fn read_next_sse_event(reader: &mut BufReader<TcpStream>) -> (String, Value) {
    let mut event_name = None::<String>;
    let mut data_lines = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "SSE stream closed before event");
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if let Some(ev) = event_name.take() {
                let joined = data_lines.join("\n");
                let val = serde_json::from_str(&joined).unwrap_or_else(|e| panic!("bad SSE JSON ({e}): {joined}"));
                return (ev, val);
            }
            data_lines.clear();
            continue;
        }
        if trimmed.starts_with(':') {
            continue;
        }
        if let Some(ev) = trimmed.strip_prefix("event:") {
            event_name = Some(ev.trim().to_string());
        } else if let Some(d) = trimmed.strip_prefix("data:") {
            data_lines.push(d.trim_start().to_string());
        }
    }
}

fn wait_for_event(reader: &mut BufReader<TcpStream>, target_event: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for SSE `{target_event}`");
        let (ev, data) = read_next_sse_event(reader);
        if ev == target_event {
            return data;
        }
    }
}

#[test]
fn cli_error_cases_refuse_invalid_flags_and_insecure_tokens() {
    let dir = TempDir::new("cli-errors");

    // --token flag is strictly refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["serve", "--token", "0123456789abcdef0123456789abcdef"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--token is not allowed"));

    // --no-token on non-loopback address is refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["serve", "--listen", "0.0.0.0:8787", "--no-token"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("loopback"));

    // Missing token without --no-token is refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .args(["serve", "--listen", "127.0.0.1:0"])
        .env_remove("SOLIDCRAFT_SERVE_TOKEN")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("SOLIDCRAFT_SERVE_TOKEN"));

    // Short token (< 32 chars) in --token-file is refused.
    let short_file = dir.path().join("short.token");
    std::fs::write(&short_file, "too-short-token\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .args(["serve", "--listen", "127.0.0.1:0", "--token-file"])
        .arg(&short_file)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("32"));

    // Short token in SOLIDCRAFT_SERVE_TOKEN is refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .args(["serve", "--listen", "127.0.0.1:0"])
        .env("SOLIDCRAFT_SERVE_TOKEN", "short-env-token")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("32"));

    // --token-file and --no-token together refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["serve", "--no-token", "--token-file"]).arg(&short_file).output().unwrap();
    assert!(!out.status.success());

    // --api-url without --api-model refused.
    let out =
        Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["serve", "--no-token", "--api-url", "http://127.0.0.1:11434/v1"]).output().unwrap();
    assert!(!out.status.success());

    // --agent-cmd combined with --api-url refused.
    let out = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .args(["serve", "--no-token", "--agent-cmd", "echo", "--api-url", "http://127.0.0.1:11434/v1", "--api-model", "test"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn serve_auth_health_viewer_and_cors_origin_checks() {
    let dir = TempDir::new("auth");
    let token_path = dir.path().join("serve.token");
    let token = "serve-bearer-token-0123456789abcdef012345";
    std::fs::write(&token_path, format!("{token}\n")).unwrap();

    let (_guard, addr, stderr_path) = spawn_serve(
        &dir,
        &["--listen", "127.0.0.1:0", "--token-file", token_path.to_str().unwrap(), "--allow-origin", "https://viewer.example"],
        &[],
    );

    // GET / and GET /api/v1/health require no token.
    let root = http_get(addr, "/", None, &[]);
    assert_eq!(root.status, 200);
    assert!(root.header("content-type").unwrap().contains("text/html"));
    assert!(root.text().contains("SolidCraft"));

    let health = http_get(addr, "/api/v1/health", None, &[]);
    assert_eq!(health.status, 200);
    assert_eq!(health.json(), json!({"ok": true}));

    // Protected endpoints require Bearer token.
    for path in [
        "/api/v1/state",
        "/api/v1/scene",
        "/api/v1/snapshot",
        "/api/v1/agents",
        "/api/v1/chat/history",
        "/api/v1/events",
        "/api/v1/commands",
        "/api/v1/files",
        "/api/v1/export?format=stl",
    ] {
        assert_eq!(http_get(addr, path, None, &[]).status, 401, "{path} without token");
        assert_eq!(http_get(addr, path, Some("wrong-token-0123456789abcdef0123456789"), &[]).status, 401, "{path} with wrong token");
    }
    assert_eq!(http_post_json(addr, "/api/v1/agents/rescan", None, &json!({}), &[]).status, 401);
    assert_eq!(http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "direct"}), &[]).status, 401);
    assert_eq!(
        http_post_json(addr, "/api/v1/agents/select", Some("wrong-token-0123456789abcdef0123456789"), &json!({"id": "direct"}), &[]).status,
        401
    );
    assert_eq!(http_post_json(addr, "/api/v1/execute", None, &json!({"command": "file.new"}), &[]).status, 401);
    assert_eq!(http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "cancel"}), &[]).status, 401);
    assert_eq!(http_post_json(addr, "/api/v1/pick", None, &json!({"clear": true}), &[]).status, 401);
    assert_eq!(http_post_json(addr, "/api/v1/pick", Some("wrong-token-0123456789abcdef0123456789"), &json!({"clear": true}), &[]).status, 401);
    for path in ["/api/v1/files/new", "/api/v1/files/open", "/api/v1/files/save"] {
        assert_eq!(http_post_json(addr, path, None, &json!({}), &[]).status, 401, "{path} without token");
        assert_eq!(
            http_post_json(addr, path, Some("wrong-token-0123456789abcdef0123456789"), &json!({}), &[]).status,
            401,
            "{path} with wrong token"
        );
    }
    assert_eq!(http_post_bytes(addr, "/api/v1/files/upload?name=box.stl", None, b"solid box", &[]).status, 401);
    assert_eq!(
        http_post_bytes(addr, "/api/v1/files/upload?name=box.stl", Some("wrong-token-0123456789abcdef0123456789"), b"solid box", &[]).status,
        401
    );
    assert_eq!(http_post_json(addr, "/mcp", None, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"}), &[]).status, 401);

    // Valid token works.
    let state = http_get(addr, "/api/v1/state", Some(token), &[]);
    assert_eq!(state.status, 200);
    let state_json = state.json();
    assert_eq!(state_json["auth_required"], true);
    assert_eq!(state_json["agent"]["id"], "direct");
    assert_eq!(state_json["agent"]["name"], "Direct Commands");
    assert_eq!(state_json["agent"]["mode"], "direct");

    let agents = http_get(addr, "/api/v1/agents", Some(token), &[]);
    assert_eq!(agents.status, 200);
    assert_eq!(agents.json()["active_id"], "direct");

    // Non-allowed Origin rejected with 403; allowed Origin passes with CORS headers.
    assert_eq!(http_get(addr, "/api/v1/state", Some(token), &[("Origin", "https://evil.example")]).status, 403);
    let allowed = http_get(addr, "/api/v1/state", Some(token), &[("Origin", "https://viewer.example")]);
    assert_eq!(allowed.status, 200);
    assert_eq!(allowed.header("access-control-allow-origin"), Some("https://viewer.example"));

    // Token must never appear in stderr.
    let stderr = std::fs::read_to_string(&stderr_path).unwrap();
    assert!(!stderr.contains(token), "token leaked to stderr: {stderr}");
}

#[test]
fn serve_no_token_loopback_state_scene_etag_snapshot_and_execute() {
    let dir = TempDir::new("scene-snap");
    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token"], &[]);

    let mut sse = open_sse(addr, None);

    let initial_state = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(initial_state["auth_required"], false);
    assert_eq!(initial_state["revision"], 1);
    assert_eq!(initial_state["bodies"].as_array().unwrap().len(), 0);

    // Execute solid.box via POST /api/v1/execute.
    let exec_resp =
        http_post_json(addr, "/api/v1/execute", None, &json!({"command": "solid.box", "params": {"length": 30, "width": 20, "height": 10}}), &[]);
    assert_eq!(exec_resp.status, 200, "{}", exec_resp.text());
    let exec_json = exec_resp.json();
    assert_eq!(exec_json["revision"], 2);

    // SSE emits revision event.
    let rev_ev = wait_for_event(&mut sse, "revision");
    assert_eq!(rev_ev["revision"], 2);

    // State reflects the box, feature, and bounds.
    let state = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state["revision"], 2);
    assert_eq!(state["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(state["bodies"][0]["bounds"]["max"], json!([30.0, 20.0, 10.0]));
    assert_eq!(state["features"].as_array().unwrap().len(), 1);
    assert_eq!(state["features"][0]["kind"], "BoxFeature");

    // Scene returns mesh buffers and ETag "rev-2".
    let scene_resp = http_get(addr, "/api/v1/scene", None, &[]);
    assert_eq!(scene_resp.status, 200);
    assert_eq!(scene_resp.header("etag"), Some("\"rev-2\""));
    let scene = scene_resp.json();
    assert_eq!(scene["revision"], 2);
    assert_eq!(scene["bodies"].as_array().unwrap().len(), 1);
    assert!(!scene["bodies"][0]["positions"].as_array().unwrap().is_empty());
    assert!(!scene["bodies"][0]["normals"].as_array().unwrap().is_empty());
    assert!(!scene["bodies"][0]["indices"].as_array().unwrap().is_empty());
    assert!(!scene["bodies"][0]["edges"].as_array().unwrap().is_empty());

    // If-None-Match returns 304 Not Modified.
    let not_mod = http_get(addr, "/api/v1/scene", None, &[("If-None-Match", "\"rev-2\"")]);
    assert_eq!(not_mod.status, 304);
    assert_eq!(not_mod.header("etag"), Some("\"rev-2\""));
    assert!(not_mod.body.is_empty());

    // Snapshot returns valid PNG bytes.
    let snap = http_get(addr, "/api/v1/snapshot?width=320&height=240&view=iso", None, &[]);
    assert_eq!(snap.status, 200, "{}", snap.text());
    assert_eq!(snap.header("content-type"), Some("image/png"));
    assert!(snap.body.starts_with(b"\x89PNG\r\n\x1a\n"), "missing PNG magic header");

    // Snapshot with yaw/pitch/distance/target also succeeds.
    let snap_cam = http_get(addr, "/api/v1/snapshot?width=200&height=150&yaw=0.5&pitch=0.3&distance=120&tx=15&ty=10&tz=5", None, &[]);
    assert_eq!(snap_cam.status, 200);
    assert!(snap_cam.body.starts_with(b"\x89PNG\r\n\x1a\n"));

    // Invalid snapshot dimensions return 400; unknown route returns 404; wrong method returns 405.
    assert_eq!(http_get(addr, "/api/v1/snapshot?width=4", None, &[]).status, 400);
    assert_eq!(http_get(addr, "/api/v1/does-not-exist", None, &[]).status, 404);
    assert_eq!(http_post_json(addr, "/api/v1/state", None, &json!({}), &[]).status, 405);

    // Adding a parameter populates `parameters` in `/api/v1/state`.
    let add_param = http_post_json(
        addr,
        "/api/v1/execute",
        None,
        &json!({"command": "parameters.add", "params": {"name": "wall_t", "expression": "4.5 mm"}}),
        &[],
    );
    assert_eq!(add_param.status, 200);
    let state_param = http_get(addr, "/api/v1/state", None, &[]).json();
    let params = state_param["parameters"].as_array().unwrap();
    assert!(params.iter().any(|p| p["name"] == "wall_t" && p["expr"] == "4.5 mm" && p["value"] == 4.5), "{params:?}");

    // Verify browser_tree hierarchy matches desktop Model Browser.
    assert_eq!(state_param["active_component"], 0);
    assert_eq!(state_param["isolated"], false);
    let tree = &state_param["browser_tree"];
    assert_eq!(tree["kind"], "root");
    assert_eq!(tree["icon"], "component");
    assert_eq!(tree["visible"], Value::Null);
    assert_eq!(tree["component_id"], 0);
    assert_eq!(tree["active"], true);
    assert_eq!(tree["inactive_dimmed"], false);
    assert_eq!(tree["default_open"], true);
    let root_children = tree["children"].as_array().unwrap();
    let root_labels: Vec<&str> = root_children.iter().filter_map(|n| n["label"].as_str()).collect();
    assert_eq!(root_labels, vec!["Document Settings", "Named Views", "Origin", "Bodies", "Sketches", "Features"]);
    let find_child = |children: &[Value], label: &str| -> Value {
        children.iter().find(|n| n["label"] == label).cloned().unwrap_or_else(|| panic!("missing browser_tree child `{label}` in {children:?}"))
    };

    let doc_settings = find_child(root_children, "Document Settings");
    assert_eq!(doc_settings["kind"], "settings");
    assert_eq!(doc_settings["default_open"], false);
    let ds_children = doc_settings["children"].as_array().unwrap();
    assert!(ds_children.iter().any(|n| n["kind"] == "settings" && n["label"].as_str().unwrap().starts_with("Units:")));
    assert!(ds_children.iter().any(|n| n["kind"] == "param" && n["label"] == "wall_t"));

    let named_views = find_child(root_children, "Named Views");
    assert_eq!(named_views["kind"], "views");
    assert_eq!(named_views["default_open"], false);
    let view_labels: Vec<&str> = named_views["children"].as_array().unwrap().iter().filter_map(|n| n["label"].as_str()).collect();
    assert_eq!(view_labels, vec!["TOP", "FRONT", "RIGHT", "ISO"]);

    let origin = find_child(root_children, "Origin");
    assert_eq!(origin["kind"], "origin");
    assert_eq!(origin["default_open"], false);
    let origin_labels: Vec<&str> = origin["children"].as_array().unwrap().iter().filter_map(|n| n["label"].as_str()).collect();
    assert_eq!(origin_labels, vec!["O", "X", "Y", "Z", "XY", "XZ", "YZ"]);

    let bodies_folder = find_child(root_children, "Bodies");
    assert_eq!(bodies_folder["kind"], "folder");
    assert_eq!(bodies_folder["default_open"], true);
    let root_bodies = bodies_folder["children"].as_array().unwrap();
    assert_eq!(root_bodies.len(), 1);
    assert_eq!(root_bodies[0]["kind"], "body");
    assert_eq!(root_bodies[0]["visible"], true);
    assert_eq!(root_bodies[0]["color"].as_array().unwrap().len(), 3);
    let root_body_name = root_bodies[0]["vis_key"].as_str().unwrap().to_string();

    let sketches_folder = find_child(root_children, "Sketches");
    assert_eq!(sketches_folder["kind"], "folder");

    let features_folder = find_child(root_children, "Features");
    assert_eq!(features_folder["kind"], "folder");
    assert_eq!(features_folder["default_open"], false);
    assert!(!features_folder["children"].as_array().unwrap().is_empty());

    // Create nested component occurrences with 1 body each -> occurrences start closed and fold away "Bodies" folder.
    let mk_sub = http_post_json(addr, "/api/v1/execute", None, &json!({"command": "component.create", "params": {"name": "SubPart"}}), &[]);
    assert_eq!(mk_sub.status, 200, "{}", mk_sub.text());
    let mk_sub_box = http_post_json(
        addr,
        "/api/v1/execute",
        None,
        &json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 5, "body_name": "SubBlock"}}),
        &[],
    );
    assert_eq!(mk_sub_box.status, 200, "{}", mk_sub_box.text());

    let mk_inner = http_post_json(addr, "/api/v1/execute", None, &json!({"command": "component.create", "params": {"name": "InnerPart"}}), &[]);
    assert_eq!(mk_inner.status, 200, "{}", mk_inner.text());
    let mk_inner_box = http_post_json(
        addr,
        "/api/v1/execute",
        None,
        &json!({"command": "solid.box", "params": {"length": 4, "width": 4, "height": 4, "body_name": "InnerPin"}}),
        &[],
    );
    assert_eq!(mk_inner_box.status, 200, "{}", mk_inner_box.text());

    // Drain SSE events up to current state revision.
    let state_assy = http_get(addr, "/api/v1/state", None, &[]).json();
    let assy_rev = state_assy["revision"].as_u64().unwrap();
    loop {
        let ev = wait_for_event(&mut sse, "revision");
        if ev["revision"].as_u64().unwrap() >= assy_rev {
            break;
        }
    }

    let assy_children = state_assy["browser_tree"]["children"].as_array().unwrap();
    let sub_node = assy_children
        .iter()
        .find(|n| n["kind"] == "component" && n["label"].as_str().is_some_and(|l| l.starts_with("SubPart")))
        .unwrap_or_else(|| panic!("missing SubPart occurrence in {assy_children:?}"));
    assert_eq!(sub_node["default_open"], false);
    let sub_comp_id = sub_node["component_id"].as_u64().unwrap();
    let sub_children = sub_node["children"].as_array().unwrap();
    let sub_origin = find_child(sub_children, "Origin");
    assert_eq!(sub_origin["kind"], "origin");
    assert_eq!(sub_origin["children"].as_array().unwrap().len(), 7);
    assert!(
        !sub_children.iter().any(|n| n["kind"] == "folder" && n["label"] == "Bodies"),
        "single-body sub-component should fold away Bodies folder: {sub_children:?}"
    );
    let sub_body = find_child(sub_children, "SubBlock");
    assert_eq!(sub_body["kind"], "body");
    let sub_world_name = sub_body["vis_key"].as_str().unwrap().to_string();
    assert!(
        state_assy["bodies"].as_array().unwrap().iter().any(|b| b["name"] == sub_world_name),
        "placed vis_key `{sub_world_name}` missing from top-level bodies"
    );

    let inner_node = sub_children
        .iter()
        .find(|n| n["kind"] == "component" && n["label"].as_str().is_some_and(|l| l.starts_with("InnerPart")))
        .unwrap_or_else(|| panic!("missing nested InnerPart occurrence in {sub_children:?}"));
    assert_eq!(inner_node["default_open"], false);
    let inner_children = inner_node["children"].as_array().unwrap();
    assert_eq!(find_child(inner_children, "Origin")["children"].as_array().unwrap().len(), 7);
    assert!(
        !inner_children.iter().any(|n| n["kind"] == "folder" && n["label"] == "Bodies"),
        "single-body nested sub-component should fold away Bodies folder: {inner_children:?}"
    );
    assert_eq!(find_child(inner_children, "InnerPin")["kind"], "body");

    // component.activate switches active_component, bumps revision + broadcasts SSE, and fades other bodies in /api/v1/scene.
    let act_sub = http_post_json(addr, "/api/v1/execute", None, &json!({"command": "component.activate", "params": {"component": sub_comp_id}}), &[]);
    assert_eq!(act_sub.status, 200, "{}", act_sub.text());
    let act_sub_rev = act_sub.json()["revision"].as_u64().unwrap();
    assert!(act_sub_rev > assy_rev);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], act_sub_rev);

    let state_act_sub = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state_act_sub["active_component"], sub_comp_id);
    assert_eq!(state_act_sub["browser_tree"]["active"], false);
    assert_eq!(state_act_sub["browser_tree"]["inactive_dimmed"], true);
    let sub_node_active = state_act_sub["browser_tree"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "component" && n["component_id"] == sub_comp_id)
        .unwrap();
    assert_eq!(sub_node_active["active"], true);
    assert_eq!(sub_node_active["inactive_dimmed"], false);

    let scene_act_sub = http_get(addr, "/api/v1/scene", None, &[]).json();
    let scene_bodies = scene_act_sub["bodies"].as_array().unwrap();
    let root_scene_body = scene_bodies.iter().find(|b| b["name"] == root_body_name).unwrap();
    assert_eq!(root_scene_body["component_id"], 0);
    assert_eq!(root_scene_body["faded"], true);
    let sub_scene_body = scene_bodies.iter().find(|b| b["name"] == sub_world_name).unwrap();
    assert_eq!(sub_scene_body["component_id"], sub_comp_id);
    assert_eq!(sub_scene_body["faded"], false);

    // Adding a second body to SubPart makes it multi-body -> keeps "Bodies" folder wrapper.
    let mk_sub_second = http_post_json(
        addr,
        "/api/v1/execute",
        None,
        &json!({"command": "solid.box", "params": {"length": 6, "width": 6, "height": 3, "body_name": "SubSecond"}}),
        &[],
    );
    assert_eq!(mk_sub_second.status, 200, "{}", mk_sub_second.text());
    let state_multi = http_get(addr, "/api/v1/state", None, &[]).json();
    let sub_node_multi = state_multi["browser_tree"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "component" && n["component_id"] == sub_comp_id)
        .unwrap();
    let sub_bodies_multi = find_child(sub_node_multi["children"].as_array().unwrap(), "Bodies");
    assert_eq!(sub_bodies_multi["kind"], "folder");
    assert_eq!(sub_bodies_multi["children"].as_array().unwrap().len(), 2);

    // Hiding the placed body via browser.visibility updates browser_tree visible state and keeps it in scene metadata.
    let hide_sub = http_post_json(
        addr,
        "/api/v1/execute",
        None,
        &json!({"command": "browser.visibility", "params": {"items": [sub_world_name], "visible": false}}),
        &[],
    );
    assert_eq!(hide_sub.status, 200, "{}", hide_sub.text());
    let state_hidden = http_get(addr, "/api/v1/state", None, &[]).json();
    let sub_node_after = state_hidden["browser_tree"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "component" && n["component_id"] == sub_comp_id)
        .unwrap();
    let sub_bodies_after = find_child(sub_node_after["children"].as_array().unwrap(), "Bodies");
    let hidden_entry = sub_bodies_after["children"].as_array().unwrap().iter().find(|b| b["vis_key"] == sub_world_name).unwrap();
    assert_eq!(hidden_entry["visible"], false);

    // Reactivating root component (0) clears fading on root bodies.
    let act_root = http_post_json(addr, "/api/v1/execute", None, &json!({"command": "component.activate", "params": {"component": 0}}), &[]);
    assert_eq!(act_root.status, 200, "{}", act_root.text());
    let scene_root = http_get(addr, "/api/v1/scene", None, &[]).json();
    let root_scene_after = scene_root["bodies"].as_array().unwrap().iter().find(|b| b["name"] == root_body_name).unwrap();
    assert_eq!(root_scene_after["faded"], false);
}

#[test]
fn serve_direct_chat_history_approval_stop_and_mcp_sync() {
    let dir = TempDir::new("chat-mcp");
    let token = "direct-mode-env-token-0123456789abcdef01";
    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0"], &[("SOLIDCRAFT_SERVE_TOKEN", Some(token))]);

    let mut sse = open_sse(addr, Some(token));

    // 1. Direct mode natural command: `box 30 20 10`.
    let chat1 = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "box 30 20 10"}), &[]);
    assert_eq!(chat1.status, 202);
    assert!(chat1.json()["turn_id"].is_string());

    let rev_ev = wait_for_event(&mut sse, "revision");
    assert_eq!(rev_ev["revision"], 2);
    let done1 = wait_for_event(&mut sse, "agent_done");
    assert_eq!(done1["turn_id"], chat1.json()["turn_id"]);

    // 2. Direct mode `/help` and `/inspect`.
    let help_chat = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "/help"}), &[]);
    assert_eq!(help_chat.status, 202);
    let done_help = wait_for_event(&mut sse, "agent_done");
    assert!(done_help["text"].as_str().unwrap().contains("/cmd"));

    // 3. Approval flow (`approval: "ask"`): requires approve before executing.
    let ask_chat = http_post_json(
        addr,
        "/api/v1/chat",
        Some(token),
        &json!({"message": "/cmd solid.cylinder {\"diameter\": 10, \"height\": 25}", "approval": "ask"}),
        &[],
    );
    assert_eq!(ask_chat.status, 202);
    let appr_ev = wait_for_event(&mut sse, "agent_approval");
    let appr_id = appr_ev["id"].as_str().unwrap().to_string();

    let hist_pending = http_get(addr, "/api/v1/chat/history", Some(token), &[]).json();
    assert_eq!(hist_pending["pending_approvals"].as_array().unwrap().len(), 1);

    let approve_resp = http_post_json(addr, "/api/v1/chat/approve", Some(token), &json!({"id": appr_id, "allow": true}), &[]);
    assert_eq!(approve_resp.status, 200);
    assert_eq!(approve_resp.json(), json!({"ok": true}));

    let rev_after_appr = wait_for_event(&mut sse, "revision");
    assert_eq!(rev_after_appr["revision"], 3);
    let _ = wait_for_event(&mut sse, "agent_done");

    // 4. Denial flow (`allow: false`) leaves revision unchanged.
    let deny_chat = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "cube 10", "approval": "ask"}), &[]);
    assert_eq!(deny_chat.status, 202);
    let appr_deny = wait_for_event(&mut sse, "agent_approval");
    let deny_id = appr_deny["id"].as_str().unwrap().to_string();
    assert_eq!(http_post_json(addr, "/api/v1/chat/approve", Some(token), &json!({"id": deny_id, "allow": false}), &[]).status, 200);
    let _ = wait_for_event(&mut sse, "agent_done");
    assert_eq!(http_get(addr, "/api/v1/state", Some(token), &[]).json()["revision"], 3);

    // 5. Stop flow cancels pending approval turn.
    let stop_chat = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "cube 5", "approval": "ask"}), &[]);
    assert_eq!(stop_chat.status, 202);
    let _ = wait_for_event(&mut sse, "agent_approval");
    let stop_resp = http_post_json(addr, "/api/v1/chat/stop", Some(token), &json!({}), &[]);
    assert_eq!(stop_resp.status, 200);
    assert_eq!(stop_resp.json(), json!({"stopped": true}));
    let _ = wait_for_event(&mut sse, "agent_error");

    // 6. External /mcp client on the SAME live Session bumps revision and updates /api/v1/state!
    let init = http_post_json(
        addr,
        "/mcp",
        Some(token),
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        &[],
    );
    assert_eq!(init.status, 200);
    let sid = init.header("mcp-session-id").unwrap().to_string();

    let mcp_call = http_post_json(
        addr,
        "/mcp",
        Some(token),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "execute", "arguments": {"command": "solid.sphere", "params": {"diameter": 12}}}
        }),
        &[("Mcp-Session-Id", &sid)],
    );
    assert_eq!(mcp_call.status, 200);
    assert_ne!(mcp_call.json()["result"]["isError"], true);

    let rev_mcp = wait_for_event(&mut sse, "revision");
    assert_eq!(rev_mcp["revision"], 4);

    let final_state = http_get(addr, "/api/v1/state", Some(token), &[]).json();
    assert_eq!(final_state["revision"], 4);
    assert_eq!(final_state["bodies"].as_array().unwrap().len(), 3);

    // DELETE /mcp closes the MCP session cleanly while REST endpoints keep working.
    let del_req =
        format!("DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nConnection: close\r\n\r\n");
    assert_eq!(send_raw(addr, del_req.as_bytes()).status, 204);
    assert_eq!(
        http_post_json(
            addr,
            "/mcp",
            Some(token),
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "measure", "arguments": {}}}),
            &[("Mcp-Session-Id", &sid)],
        )
        .status,
        404
    );

    // Chat history captured messages.
    let history = http_get(addr, "/api/v1/chat/history", Some(token), &[]).json();
    assert!(history["messages"].as_array().unwrap().len() >= 6);
}

#[test]
fn serve_api_mode_tool_calling_and_cmd_mode_env_vars() {
    // 1. Mock OpenAI-compatible server for `--api-url` / `--api-model`.
    let mock_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let mock_thread = std::thread::spawn(move || {
        for step in 0..2 {
            let (mut stream, _) = mock_listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut content_length = 0usize;
            let mut auth_seen = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let t = line.trim_end_matches(['\r', '\n']);
                if t.is_empty() {
                    break;
                }
                if let Some((k, v)) = t.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap();
                    } else if k.eq_ignore_ascii_case("authorization") {
                        auth_seen = v.trim().to_string();
                    }
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(auth_seen, "Bearer test-api-key-123");

            let resp_json = if step == 0 {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [{
                                "id": "call_1",
                                "type": "function",
                                "function": {
                                    "name": "call_command",
                                    "arguments": "{\"id\":\"solid.box\",\"params\":{\"length\":15,\"width\":15,\"height\":15}}"
                                }
                            }]
                        }
                    }]
                })
            } else {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "Created a 15 mm cube."
                        }
                    }]
                })
            };
            let payload = resp_json.to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(http_resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = TempDir::new("api-mode");
    let api_url = format!("http://{mock_addr}/v1");
    let (_guard, addr, _) = spawn_serve(
        &dir,
        &["--listen", "127.0.0.1:0", "--no-token", "--api-url", &api_url, "--api-model", "mock-cad-model", "--api-key-env", "TEST_OPENAI_KEY"],
        &[("TEST_OPENAI_KEY", Some("test-api-key-123"))],
    );

    let mut sse = open_sse(addr, None);
    let state0 = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state0["agent"]["mode"], "api");
    assert_eq!(state0["agent"]["model"], "mock-cad-model");

    let chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "Make a 15 mm cube"}), &[]);
    assert_eq!(chat.status, 202);

    let rev = wait_for_event(&mut sse, "revision");
    assert_eq!(rev["revision"], 2);
    let done = wait_for_event(&mut sse, "agent_done");
    assert_eq!(done["text"], "Created a 15 mm cube.");
    mock_thread.join().unwrap();

    let state1 = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state1["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(state1["bodies"][0]["bounds"]["max"], json!([15.0, 15.0, 15.0]));

    // 1b. `--in` loads a script/design into the live session at startup.
    let dir_in = TempDir::new("in-script");
    let script_path = dir_in.path().join("init.json");
    std::fs::write(&script_path, json!({"commands": [{"command": "solid.box", "params": {"length": 40, "width": 10, "height": 5}}]}).to_string())
        .unwrap();
    let (_guard_in, addr_in, _) = spawn_serve(&dir_in, &["--listen", "127.0.0.1:0", "--no-token", "--in", script_path.to_str().unwrap()], &[]);
    let in_state = http_get(addr_in, "/api/v1/state", None, &[]).json();
    assert_eq!(in_state["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(in_state["bodies"][0]["bounds"]["max"], json!([40.0, 10.0, 5.0]));

    // 2. Test `--agent-cmd` mode passes SOLIDCRAFT_MCP_URL and SOLIDCRAFT_MCP_TOKEN.
    let dir_cmd = TempDir::new("cmd-mode");
    let cmd_token = "cmd-mode-serve-token-0123456789abcdef012";
    #[cfg(unix)]
    let cmd_args =
        ["--listen", "127.0.0.1:0", "--agent-cmd", "sh", "--agent-arg", "-c", "--agent-arg", "echo \"$SOLIDCRAFT_MCP_URL|$SOLIDCRAFT_MCP_TOKEN\""];
    #[cfg(windows)]
    let cmd_args =
        ["--listen", "127.0.0.1:0", "--agent-cmd", "cmd", "--agent-arg", "/C", "--agent-arg", "echo %SOLIDCRAFT_MCP_URL%^|%SOLIDCRAFT_MCP_TOKEN%"];
    let (_guard_cmd, addr_cmd, _) = spawn_serve(&dir_cmd, &cmd_args, &[("SOLIDCRAFT_SERVE_TOKEN", Some(cmd_token))]);
    let mut sse_cmd = open_sse(addr_cmd, Some(cmd_token));
    let cmd_state = http_get(addr_cmd, "/api/v1/state", Some(cmd_token), &[]).json();
    assert_eq!(cmd_state["agent"]["mode"], "cmd");
    let cmd_chat = http_post_json(addr_cmd, "/api/v1/chat", Some(cmd_token), &json!({"message": "hello"}), &[]);
    assert_eq!(cmd_chat.status, 202);
    let cmd_done = wait_for_event(&mut sse_cmd, "agent_done");
    let text = cmd_done["text"].as_str().unwrap();
    assert!(text.contains(&format!("http://{addr_cmd}/mcp")), "{text}");
    assert!(text.contains(cmd_token), "{text}");
}

#[test]
fn serve_agent_discovery_rescan_and_runtime_switching() {
    let dir = TempDir::new("agent-switch");
    let fake_bin = dir.path().join("bin");
    let fake_home = dir.path().join("home");
    std::fs::create_dir_all(&fake_bin).unwrap();
    std::fs::create_dir_all(&fake_home).unwrap();

    // Inherit system PATH (so `sh` stays runnable) after our isolated fake_bin.
    let base_path = std::env::var_os("PATH").unwrap_or_default();
    let mut path_entries = vec![fake_bin.clone()];
    path_entries.extend(std::env::split_paths(&base_path));
    let joined_path = std::env::join_paths(path_entries).unwrap();
    let joined_path_str = joined_path.to_string_lossy().into_owned();
    let home_str = fake_home.to_string_lossy().into_owned();

    let (_guard, addr, _) = spawn_serve(
        &dir,
        &["--listen", "127.0.0.1:0", "--no-token"],
        &[("PATH", Some(&joined_path_str)), ("HOME", Some(&home_str)), ("USERPROFILE", Some(&home_str)), ("NPM_CONFIG_PREFIX", None)],
    );

    let mut sse = open_sse(addr, None);

    // 1. Initial GET /api/v1/agents includes `direct` and known CLIs.
    let list_resp = http_get(addr, "/api/v1/agents", None, &[]);
    assert_eq!(list_resp.status, 200);
    let list_json = list_resp.json();
    assert_eq!(list_json["active_id"], "direct");
    let agents = list_json["agents"].as_array().unwrap();
    assert!(agents.iter().any(|a| a["id"] == "direct" && a["kind"] == "direct" && a["installed"] == true && a["login"] == "ready"));
    for known_id in ["claude", "codex", "antigravity", "opencode", "gemini", "grok", "copilot", "qwen", "goose", "vibe"] {
        assert!(agents.iter().any(|a| a["id"] == known_id && a["kind"] == "cli"), "missing known agent {known_id}");
    }

    // Wrong HTTP methods return 405.
    assert_eq!(http_post_json(addr, "/api/v1/agents", None, &json!({}), &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/agents/rescan", None, &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/agents/select", None, &[]).status, 405);

    // 2. Install a stub `claude` executable and credential file, then POST /api/v1/agents/rescan.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let claude_path = fake_bin.join("claude");
        std::fs::write(&claude_path, "#!/bin/sh\necho \"claude-stub:$2\"\n").unwrap();
        std::fs::set_permissions(&claude_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        let claude_path = fake_bin.join("claude.cmd");
        std::fs::write(&claude_path, "@echo off\r\necho claude-stub:%~2\r\n").unwrap();
    }
    std::fs::create_dir_all(fake_home.join(".claude")).unwrap();
    std::fs::write(fake_home.join(".claude/.credentials.json"), "{}").unwrap();

    let rescan_resp = http_post_json(addr, "/api/v1/agents/rescan", None, &json!({}), &[]);
    assert_eq!(rescan_resp.status, 200);
    let rescan_json = rescan_resp.json();
    let claude_entry = rescan_json["agents"].as_array().unwrap().iter().find(|a| a["id"] == "claude").unwrap();
    assert_eq!(claude_entry["installed"], true);
    assert_eq!(claude_entry["login"], "looks_logged_in");
    assert_eq!(claude_entry["args"], json!(["-p", "{prompt}"]));

    // 3. Select the discovered `claude` agent and run a turn.
    let sel_claude = http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "claude"}), &[]);
    assert_eq!(sel_claude.status, 200, "{}", sel_claude.text());
    assert_eq!(sel_claude.json()["id"], "claude");
    assert_eq!(sel_claude.json()["name"], "Claude Code");
    assert_eq!(sel_claude.json()["mode"], "cmd");
    let cfg_ev = wait_for_event(&mut sse, "agent_config");
    assert_eq!(cfg_ev["id"], "claude");
    assert_eq!(cfg_ev["mode"], "cmd");

    let claude_chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "hello-claude"}), &[]);
    assert_eq!(claude_chat.status, 202);
    let claude_done = wait_for_event(&mut sse, "agent_done");
    assert!(claude_done["text"].as_str().unwrap().contains("claude-stub:hello-claude"), "{claude_done}");

    // 4. Switch to a custom CLI agent via POST /api/v1/agents/select.
    #[cfg(unix)]
    let (custom_program, custom_args) = ("sh", json!(["-c", "echo custom-cli:$SOLIDCRAFT_PROMPT"]));
    #[cfg(windows)]
    let (custom_program, custom_args) = ("cmd", json!(["/C", "echo custom-cli:%SOLIDCRAFT_PROMPT%"]));
    let sel_cli = http_post_json(
        addr,
        "/api/v1/agents/select",
        None,
        &json!({
            "id": "custom_cli",
            "kind": "cli",
            "name": "Shell Echo",
            "program": custom_program,
            "args": custom_args
        }),
        &[],
    );
    assert_eq!(sel_cli.status, 200, "{}", sel_cli.text());
    assert_eq!(sel_cli.json()["id"], "custom_cli");
    assert_eq!(sel_cli.json()["name"], "Shell Echo");
    assert_eq!(sel_cli.json()["mode"], "cmd");
    let cfg_cli = wait_for_event(&mut sse, "agent_config");
    assert_eq!(cfg_cli["id"], "custom_cli");

    let cli_state = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(cli_state["agent"]["id"], "custom_cli");
    assert_eq!(cli_state["agent"]["name"], "Shell Echo");
    assert_eq!(cli_state["agent"]["mode"], "cmd");

    let cli_chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "hi-custom"}), &[]);
    assert_eq!(cli_chat.status, 202);
    let cli_done = wait_for_event(&mut sse, "agent_done");
    assert!(cli_done["text"].as_str().unwrap().contains("custom-cli:hi-custom"), "{cli_done}");

    // 5. Switch to a custom API agent backed by a local mock OpenAI server.
    let mock_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let mock_thread = std::thread::spawn(move || {
        let (mut stream, _) = mock_listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let t = line.trim_end_matches(['\r', '\n']);
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                content_length = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body).unwrap();
        let payload = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "Mock API runtime reply."
                }
            }]
        })
        .to_string();
        let http_resp =
            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len());
        stream.write_all(http_resp.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    let api_url = format!("http://{mock_addr}/v1");
    let sel_api = http_post_json(
        addr,
        "/api/v1/agents/select",
        None,
        &json!({
            "id": "custom_api",
            "kind": "api",
            "name": "Runtime Mock API",
            "api_url": api_url,
            "api_model": "runtime-mock-model",
            "approval": "ask"
        }),
        &[],
    );
    assert_eq!(sel_api.status, 200, "{}", sel_api.text());
    assert_eq!(sel_api.json()["id"], "custom_api");
    assert_eq!(sel_api.json()["name"], "Runtime Mock API");
    assert_eq!(sel_api.json()["mode"], "api");
    assert_eq!(sel_api.json()["model"], "runtime-mock-model");
    assert_eq!(sel_api.json()["approval"], "ask");
    let cfg_api = wait_for_event(&mut sse, "agent_config");
    assert_eq!(cfg_api["id"], "custom_api");
    assert_eq!(cfg_api["approval"], "ask");

    let api_chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "hello api"}), &[]);
    assert_eq!(api_chat.status, 202);
    let api_done = wait_for_event(&mut sse, "agent_done");
    assert_eq!(api_done["text"], "Mock API runtime reply.");
    mock_thread.join().unwrap();

    // 6. Switch back to `direct`, verify execution, and verify 409 conflict while busy.
    let sel_direct = http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "direct", "approval": "auto"}), &[]);
    assert_eq!(sel_direct.status, 200);
    assert_eq!(sel_direct.json()["id"], "direct");
    assert_eq!(sel_direct.json()["mode"], "direct");
    assert_eq!(sel_direct.json()["approval"], "auto");
    let cfg_direct = wait_for_event(&mut sse, "agent_config");
    assert_eq!(cfg_direct["id"], "direct");

    let direct_chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "cube 10"}), &[]);
    assert_eq!(direct_chat.status, 202);
    let rev_ev = wait_for_event(&mut sse, "revision");
    assert_eq!(rev_ev["revision"], 2);
    let _ = wait_for_event(&mut sse, "agent_done");

    // Busy refusal (409) while awaiting approval.
    let busy_chat = http_post_json(addr, "/api/v1/chat", None, &json!({"message": "cube 5", "approval": "ask"}), &[]);
    assert_eq!(busy_chat.status, 202);
    let _ = wait_for_event(&mut sse, "agent_approval");
    let busy_sel = http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "custom_cli"}), &[]);
    assert_eq!(busy_sel.status, 409, "{}", busy_sel.text());
    assert_eq!(http_post_json(addr, "/api/v1/chat/stop", None, &json!({}), &[]).status, 200);
    let _ = wait_for_event(&mut sse, "agent_error");

    // Switching back to previously configured `custom_cli` by id alone works once idle.
    let sel_prev = http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "custom_cli", "approval": "auto"}), &[]);
    assert_eq!(sel_prev.status, 200, "{}", sel_prev.text());
    assert_eq!(sel_prev.json()["id"], "custom_cli");

    // Invalid selection requests return 400.
    assert_eq!(http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "no-such-agent"}), &[]).status, 400);
    assert_eq!(
        http_post_json(addr, "/api/v1/agents/select", None, &json!({"id": "custom_api", "kind": "api", "api_url": "http://127.0.0.1:1/v1"}), &[])
            .status,
        400
    );
}

#[test]
fn serve_commands_files_new_open_save_traversal_and_export() {
    let dir = TempDir::new("files-export");
    let workspace = dir.path().join("workspace");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Seed workspace with hidden entries and a non-CAD file that must be skipped by /api/v1/files.
    std::fs::create_dir_all(workspace.join(".hidden_dir")).unwrap();
    std::fs::write(workspace.join(".hidden.sc"), b"ignored").unwrap();
    std::fs::write(workspace.join(".hidden_dir/inside.sc"), b"ignored").unwrap();
    std::fs::write(workspace.join("notes.txt"), b"ignored").unwrap();
    std::fs::write(outside.join("secret.sc"), b"outside").unwrap();

    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.sc"), workspace.join("escape_link.sc")).unwrap();

    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token", "--dir", workspace.to_str().unwrap()], &[]);
    let mut sse = open_sse(addr, None);

    // 1. GET /api/v1/commands includes solid.box with input_schema.
    let cmds_resp = http_get(addr, "/api/v1/commands", None, &[]);
    assert_eq!(cmds_resp.status, 200);
    let cmds_json = cmds_resp.json();
    let cmds = cmds_json["commands"].as_array().unwrap();
    let solid_box = cmds.iter().find(|c| c["id"] == "solid.box").expect("missing solid.box in /api/v1/commands");
    assert_eq!(solid_box["label"], "Box");
    assert!(!solid_box["category"].as_str().unwrap().is_empty());
    assert!(!solid_box["description"].as_str().unwrap().is_empty());
    assert!(solid_box["input_schema"]["properties"]["length"].is_object());
    assert!(solid_box["input_schema"]["properties"]["width"].is_object());
    assert!(solid_box["input_schema"]["properties"]["height"].is_object());

    // Wrong methods on new routes return 405.
    assert_eq!(http_post_json(addr, "/api/v1/commands", None, &json!({}), &[]).status, 405);
    assert_eq!(http_post_json(addr, "/api/v1/files", None, &json!({}), &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/files/new", None, &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/files/open", None, &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/files/upload", None, &[]).status, 405);
    assert_eq!(http_get(addr, "/api/v1/files/save", None, &[]).status, 405);
    assert_eq!(http_post_json(addr, "/api/v1/export", None, &json!({}), &[]).status, 405);

    // 2. Build a box, save to nested path in workspace, and verify GET /api/v1/files.
    let exec_resp =
        http_post_json(addr, "/api/v1/execute", None, &json!({"command": "solid.box", "params": {"length": 25, "width": 15, "height": 10}}), &[]);
    assert_eq!(exec_resp.status, 200, "{}", exec_resp.text());
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], 2);

    let save_resp = http_post_json(addr, "/api/v1/files/save", None, &json!({"path": "models/box_one.sc"}), &[]);
    assert_eq!(save_resp.status, 200, "{}", save_resp.text());
    let save_json = save_resp.json();
    assert_eq!(save_json["saved"], "models/box_one.sc");
    if save_json["revision"].as_u64().unwrap() > 2 {
        assert_eq!(wait_for_event(&mut sse, "revision")["revision"], save_json["revision"]);
    }

    // Saving without explicit path uses current design path inside --dir.
    let save_again = http_post_json(addr, "/api/v1/files/save", None, &json!({}), &[]);
    assert_eq!(save_again.status, 200, "{}", save_again.text());
    assert_eq!(save_again.json()["saved"], "models/box_one.sc");

    let files_resp = http_get(addr, "/api/v1/files", None, &[]);
    assert_eq!(files_resp.status, 200, "{}", files_resp.text());
    let files_json = files_resp.json();
    let files = files_json["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "unexpected files listed: {files:?}");
    assert_eq!(files[0]["path"], "models/box_one.sc");
    assert_eq!(files[0]["name"], "box_one.sc");
    assert!(files[0]["size"].as_u64().unwrap() > 0);
    assert!(files[0]["modified_ms"].is_u64());

    // 3. Export binary downloads (stl, step, 3mf, obj) and reject invalid format.
    let stl_resp = http_get(addr, "/api/v1/export?format=stl", None, &[]);
    assert_eq!(stl_resp.status, 200, "{}", stl_resp.text());
    assert_eq!(stl_resp.header("content-type"), Some("model/stl"));
    let disp = stl_resp.header("content-disposition").unwrap();
    assert!(disp.starts_with("attachment; filename=\"") && disp.ends_with(".stl\""), "{disp}");
    assert!(stl_resp.body.len() > 84, "STL too small: {}", stl_resp.body.len());

    let step_resp = http_get(addr, "/api/v1/export?format=step", None, &[]);
    assert_eq!(step_resp.status, 200, "{}", step_resp.text());
    assert!(String::from_utf8_lossy(&step_resp.body).contains("ISO-10303-21;"));

    let mf3_resp = http_get(addr, "/api/v1/export?format=3mf", None, &[]);
    assert_eq!(mf3_resp.status, 200, "{}", mf3_resp.text());
    assert!(mf3_resp.body.starts_with(b"PK"));

    let obj_resp = http_get(addr, "/api/v1/export?format=obj", None, &[]);
    assert_eq!(obj_resp.status, 200, "{}", obj_resp.text());
    assert!(String::from_utf8_lossy(&obj_resp.body).contains("v "));

    assert_eq!(http_get(addr, "/api/v1/export?format=bogus", None, &[]).status, 400);

    // Drop exported STL into workspace so we can verify STL import via /api/v1/files/open too.
    std::fs::write(workspace.join("exported.stl"), &stl_resp.body).unwrap();

    // 4. POST /api/v1/files/new resets the session and bumps revision.
    let new_resp = http_post_json(addr, "/api/v1/files/new", None, &json!({}), &[]);
    assert_eq!(new_resp.status, 200, "{}", new_resp.text());
    let new_json = new_resp.json();
    assert_eq!(new_json["design_name"], "Untitled");
    let rev_new = new_json["revision"].as_u64().unwrap();
    assert!(rev_new >= 3);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_new);

    let state_empty = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state_empty["bodies"].as_array().unwrap().len(), 0);

    // 5. POST /api/v1/files/open reopens saved .sc design and bumps revision.
    let open_sc = http_post_json(addr, "/api/v1/files/open", None, &json!({"path": "models/box_one.sc"}), &[]);
    assert_eq!(open_sc.status, 200, "{}", open_sc.text());
    let open_sc_json = open_sc.json();
    assert_eq!(open_sc_json["opened"], "models/box_one.sc");
    let rev_open = open_sc_json["revision"].as_u64().unwrap();
    assert!(rev_open > rev_new);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_open);

    let state_reopened = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state_reopened["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(state_reopened["bodies"][0]["bounds"]["max"], json!([25.0, 15.0, 10.0]));

    // Also open an STL file into the live session.
    let open_stl = http_post_json(addr, "/api/v1/files/open", None, &json!({"path": "exported.stl"}), &[]);
    assert_eq!(open_stl.status, 200, "{}", open_stl.text());
    assert_eq!(open_stl.json()["opened"], "exported.stl");
    let rev_stl = open_stl.json()["revision"].as_u64().unwrap();
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_stl);
    assert_eq!(http_get(addr, "/api/v1/state", None, &[]).json()["bodies"].as_array().unwrap().len(), 1);

    // 6. Path traversal, outside-root, and hidden dot-file/folder paths are rejected (400/403).
    let outside_abs = outside.join("secret.sc").to_string_lossy().into_owned();
    let outside_new_abs = outside.join("new.sc").to_string_lossy().into_owned();
    for bad in
        ["../outside/secret.sc", "models/../../outside/secret.sc", "..\\outside\\secret.sc", ".hidden.sc", ".hidden_dir/inside.sc", &outside_abs]
    {
        let r_open = http_post_json(addr, "/api/v1/files/open", None, &json!({"path": bad}), &[]);
        assert!(matches!(r_open.status, 400 | 403), "open `{bad}` got {} {}", r_open.status, r_open.text());
    }
    #[cfg(unix)]
    {
        let r_link = http_post_json(addr, "/api/v1/files/open", None, &json!({"path": "escape_link.sc"}), &[]);
        assert!(matches!(r_link.status, 400 | 403), "symlink open got {} {}", r_link.status, r_link.text());
    }
    for bad in ["../escape.sc", "models/../../escape.sc", ".hidden_save.sc", ".hidden_dir/save.sc", &outside_new_abs] {
        let r_save = http_post_json(addr, "/api/v1/files/save", None, &json!({"path": bad}), &[]);
        assert!(matches!(r_save.status, 400 | 403), "save `{bad}` got {} {}", r_save.status, r_save.text());
    }
}

#[test]
fn serve_default_dir_without_flag_and_files_upload() {
    // 1. Produce real .sc, .stl, and .step payloads using an isolated helper server.
    let gen_dir = TempDir::new("upload-gen");
    let gen_ws = gen_dir.path().join("gen");
    std::fs::create_dir_all(&gen_ws).unwrap();
    let (mut gen_guard, gen_addr, _) = spawn_serve(&gen_dir, &["--listen", "127.0.0.1:0", "--no-token", "--dir", gen_ws.to_str().unwrap()], &[]);

    assert_eq!(
        http_post_json(gen_addr, "/api/v1/execute", None, &json!({"command": "solid.box", "params": {"length": 30, "width": 20, "height": 10}}), &[])
            .status,
        200
    );
    assert_eq!(http_post_json(gen_addr, "/api/v1/files/save", None, &json!({"path": "box.sc"}), &[]).status, 200);
    let sc_bytes = std::fs::read(gen_ws.join("box.sc")).unwrap();
    let stl_bytes = http_get(gen_addr, "/api/v1/export?format=stl", None, &[]).body;
    let step_bytes = http_get(gen_addr, "/api/v1/export?format=step", None, &[]).body;
    assert!(!stl_bytes.is_empty());
    assert!(String::from_utf8_lossy(&step_bytes).contains("ISO-10303-21;"));
    drop(gen_guard.0.take());

    // 2. Omitting --dir without --in defaults data_dir to current_dir(), so GET /api/v1/files and POST /api/v1/files/open work.
    let cwd_dir = TempDir::new("default-cwd");
    let cwd_ws = cwd_dir.path().join("cwd_workspace");
    std::fs::create_dir_all(&cwd_ws).unwrap();
    std::fs::write(cwd_ws.join("cwd_box.sc"), &sc_bytes).unwrap();

    let (mut cwd_guard, cwd_addr, _) = spawn_serve_in_dir(&cwd_dir, Some(&cwd_ws), &["--listen", "127.0.0.1:0", "--no-token"], &[]);
    let cwd_files = http_get(cwd_addr, "/api/v1/files", None, &[]);
    assert_eq!(cwd_files.status, 200, "{}", cwd_files.text());
    let cwd_files_json = cwd_files.json();
    assert_eq!(PathBuf::from(cwd_files_json["root"].as_str().unwrap()), std::fs::canonicalize(&cwd_ws).unwrap());
    assert!(cwd_files_json["files"].as_array().unwrap().iter().any(|f| f["path"] == "cwd_box.sc"));

    let open_cwd = http_post_json(cwd_addr, "/api/v1/files/open", None, &json!({"path": "cwd_box.sc"}), &[]);
    assert_eq!(open_cwd.status, 200, "{}", open_cwd.text());
    assert_eq!(open_cwd.json()["opened"], "cwd_box.sc");
    let cwd_state = http_get(cwd_addr, "/api/v1/state", None, &[]).json();
    assert_eq!(cwd_state["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(cwd_state["bodies"][0]["bounds"]["max"], json!([30.0, 20.0, 10.0]));
    drop(cwd_guard.0.take());

    // 3. Omitting --dir with --in defaults data_dir to the parent directory of --in.
    let in_dir = TempDir::new("default-in");
    let models_dir = in_dir.path().join("models");
    let other_cwd = in_dir.path().join("other_cwd");
    std::fs::create_dir_all(&models_dir).unwrap();
    std::fs::create_dir_all(&other_cwd).unwrap();
    let starter_path = models_dir.join("starter.sc");
    std::fs::write(&starter_path, &sc_bytes).unwrap();
    std::fs::write(models_dir.join("sibling.stl"), &stl_bytes).unwrap();

    let (mut in_guard, in_addr, _) =
        spawn_serve_in_dir(&in_dir, Some(&other_cwd), &["--listen", "127.0.0.1:0", "--no-token", "--in", starter_path.to_str().unwrap()], &[]);
    let in_files = http_get(in_addr, "/api/v1/files", None, &[]);
    assert_eq!(in_files.status, 200, "{}", in_files.text());
    let in_files_json = in_files.json();
    assert_eq!(PathBuf::from(in_files_json["root"].as_str().unwrap()), std::fs::canonicalize(&models_dir).unwrap());
    let listed: Vec<&str> = in_files_json["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(listed.contains(&"starter.sc") && listed.contains(&"sibling.stl"), "{listed:?}");

    let open_sibling = http_post_json(in_addr, "/api/v1/files/open", None, &json!({"path": "sibling.stl"}), &[]);
    assert_eq!(open_sibling.status, 200, "{}", open_sibling.text());
    assert_eq!(open_sibling.json()["opened"], "sibling.stl");
    drop(in_guard.0.take());

    // 4. POST /api/v1/files/upload opens .stl, .step, and .sc directly in the live session without saving anything to --dir.
    let upload_dir = TempDir::new("upload-live");
    let upload_ws = upload_dir.path().join("empty_ws");
    std::fs::create_dir_all(&upload_ws).unwrap();
    let (_guard, addr, _) = spawn_serve(&upload_dir, &["--listen", "127.0.0.1:0", "--no-token", "--dir", upload_ws.to_str().unwrap()], &[]);
    let mut sse = open_sse(addr, None);

    // Upload STL
    let up_stl = http_post_bytes(addr, "/api/v1/files/upload?name=uploaded_mesh.stl", None, &stl_bytes, &[]);
    assert_eq!(up_stl.status, 200, "{}", up_stl.text());
    let up_stl_json = up_stl.json();
    assert_eq!(up_stl_json["opened"], "uploaded_mesh.stl");
    assert_eq!(up_stl_json["design_name"], "uploaded_mesh");
    let rev_stl = up_stl_json["revision"].as_u64().unwrap();
    assert_eq!(rev_stl, 2);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_stl);

    let state_stl = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state_stl["design_name"], "uploaded_mesh");
    assert_eq!(state_stl["bodies"].as_array().unwrap().len(), 1);
    let scene_stl = http_get(addr, "/api/v1/scene", None, &[]).json();
    assert_eq!(scene_stl["bodies"].as_array().unwrap().len(), 1);
    assert!(!scene_stl["bodies"][0]["positions"].as_array().unwrap().is_empty());

    // Upload STEP
    let up_step = http_post_bytes(addr, "/api/v1/files/upload?name=uploaded%20bracket.step", None, &step_bytes, &[]);
    assert_eq!(up_step.status, 200, "{}", up_step.text());
    let up_step_json = up_step.json();
    assert_eq!(up_step_json["opened"], "uploaded bracket.step");
    assert_eq!(up_step_json["design_name"], "uploaded bracket");
    let rev_step = up_step_json["revision"].as_u64().unwrap();
    assert!(rev_step > rev_stl);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_step);

    let state_step = http_get(addr, "/api/v1/state", None, &[]).json();
    assert_eq!(state_step["design_name"], "uploaded bracket");
    assert_eq!(state_step["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(state_step["bodies"][0]["bounds"]["max"], json!([30.0, 20.0, 10.0]));
    let scene_step = http_get(addr, "/api/v1/scene", None, &[]).json();
    assert_eq!(scene_step["bodies"].as_array().unwrap().len(), 1);
    assert!(!scene_step["bodies"][0]["positions"].as_array().unwrap().is_empty());
    assert!(!scene_step["bodies"][0]["edges"].as_array().unwrap().is_empty());

    // Upload .sc (remains unsaved in memory, does not retain temp path)
    let up_sc = http_post_bytes(addr, "/api/v1/files/upload?name=uploaded_part.sc", None, &sc_bytes, &[]);
    assert_eq!(up_sc.status, 200, "{}", up_sc.text());
    let up_sc_json = up_sc.json();
    assert_eq!(up_sc_json["opened"], "uploaded_part.sc");
    let rev_sc = up_sc_json["revision"].as_u64().unwrap();
    assert!(rev_sc > rev_step);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_sc);
    assert_eq!(http_get(addr, "/api/v1/state", None, &[]).json()["bodies"][0]["bounds"]["max"], json!([30.0, 20.0, 10.0]));
    assert_eq!(http_post_json(addr, "/api/v1/files/save", None, &json!({}), &[]).status, 400);

    // Nothing was saved into --dir.
    assert_eq!(http_get(addr, "/api/v1/files", None, &[]).json()["files"].as_array().unwrap().len(), 0);
    assert_eq!(std::fs::read_dir(&upload_ws).unwrap().count(), 0);

    // Invalid upload filenames, extensions, and empty/corrupt bodies return 400 and leave session revision unchanged.
    for bad_query in ["", "?name=", "?name=../evil.stl", "?name=sub/evil.stl", "?name=.hidden.stl", "?name=notes.txt"] {
        let r = http_post_bytes(addr, &format!("/api/v1/files/upload{bad_query}"), None, &stl_bytes, &[]);
        assert_eq!(r.status, 400, "upload `{bad_query}` got {} {}", r.status, r.text());
    }
    assert_eq!(http_post_bytes(addr, "/api/v1/files/upload?name=empty.stl", None, b"", &[]).status, 400);
    assert_eq!(http_post_bytes(addr, "/api/v1/files/upload?name=corrupt.step", None, b"not-a-step-file", &[]).status, 400);
    assert_eq!(http_get(addr, "/api/v1/state", None, &[]).json()["revision"], rev_sc);
}

#[test]
fn serve_assembly_drag_moves_free_chain_and_joint_reach() {
    let dir = TempDir::new("assembly-drag");
    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token"], &[]);
    let mut sse = open_sse(addr, None);

    // Wrong method on /api/v1/drag returns 405 with Allow: POST.
    let wrong_method = http_get(addr, "/api/v1/drag", None, &[]);
    assert_eq!(wrong_method.status, 405);
    assert_eq!(wrong_method.header("allow"), Some("POST"));

    let exec = |cmd: &str, params: Value| {
        let resp = http_post_json(addr, "/api/v1/execute", None, &json!({"command": cmd, "params": params}), &[]);
        assert_eq!(resp.status, 200, "{cmd}: {}", resp.text());
        resp.json()
    };

    // Build grounded Base + jointed Crank -> Coupler, plus a free 2-part rigid chain (FreeA <-> FreeB).
    for (comp_name, body_name, corner, size) in [
        ("Base", "BaseBody", [-5.0, -5.0, 0.0], [10.0, 10.0, 5.0]),
        ("Crank", "CrankBody", [-3.0, -3.0, 5.0], [63.0, 6.0, 5.0]),
        ("Coupler", "CouplerBody", [52.0, -3.0, 10.0], [40.0, 6.0, 5.0]),
        ("FreeA", "FreeABody", [100.0, 0.0, 0.0], [10.0, 10.0, 10.0]),
        ("FreeB", "FreeBBody", [120.0, 0.0, 0.0], [10.0, 10.0, 10.0]),
    ] {
        exec("component.activate", json!({"component": "root"}));
        exec("component.create", json!({"name": comp_name}));
        exec(
            "solid.box",
            json!({
                "length": size[0],
                "width": size[1],
                "height": size[2],
                "corner": corner,
                "body_name": body_name,
            }),
        );
    }
    exec("component.activate", json!({"component": "root"}));

    // Join Crank to grounded Base, Coupler to Crank, and FreeB rigidly to FreeA.
    exec(
        "joint.create",
        json!({
            "type": "revolute",
            "a": {"occurrence": "Base", "point": [0, 0, 5], "z": [0, 0, 1]},
            "b": {"occurrence": "Crank", "point": [0, 0, 5], "z": [0, 0, 1]},
            "flip": true,
            "name": "Hinge1"
        }),
    );
    exec(
        "joint.create",
        json!({
            "type": "revolute",
            "a": {"occurrence": "Crank", "point": [55, 0, 10], "z": [0, 0, 1]},
            "b": {"occurrence": "Coupler", "point": [55, 0, 10], "z": [0, 0, 1]},
            "flip": true,
            "name": "Hinge2"
        }),
    );
    exec(
        "joint.create",
        json!({
            "type": "rigid",
            "a": {"occurrence": "FreeA", "point": [110, 5, 5], "z": [0, 0, 1]},
            "b": {"occurrence": "FreeB", "point": [110, 5, 5], "z": [0, 0, 1]},
            "flip": true,
            "name": "FreeWeld"
        }),
    );

    let body_bounds = |body_name: &str| -> ([f64; 3], [f64; 3]) {
        let state = http_get(addr, "/api/v1/state", None, &[]).json();
        let b = state["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == body_name)
            .unwrap_or_else(|| panic!("missing body {body_name} in {state}"));
        let mn = b["bounds"]["min"].as_array().unwrap();
        let mx = b["bounds"]["max"].as_array().unwrap();
        (
            [mn[0].as_f64().unwrap(), mn[1].as_f64().unwrap(), mn[2].as_f64().unwrap()],
            [mx[0].as_f64().unwrap(), mx[1].as_f64().unwrap(), mx[2].as_f64().unwrap()],
        )
    };

    // Drain SSE events up to current state revision.
    let baseline_rev = http_get(addr, "/api/v1/state", None, &[]).json()["revision"].as_u64().unwrap();
    loop {
        if wait_for_event(&mut sse, "revision")["revision"].as_u64().unwrap() >= baseline_rev {
            break;
        }
    }

    // 1. Grounded part refuses drag with draggable: false and exact reason.
    let grounded_start = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "start", "body": "BaseBody", "at": [0, 0, 2]}), &[]);
    assert_eq!(grounded_start.status, 200, "{}", grounded_start.text());
    let gj = grounded_start.json();
    assert_eq!(gj["ok"], false, "{gj}");
    assert_eq!(gj["draggable"], false, "{gj}");
    assert!(gj["reason"].as_str().is_some_and(|r| r.contains("grounded")), "{gj}");

    // 2. Free joined chain moves BOTH FreeABody and FreeBBody, and cancel discards without mutating.
    let fc_start = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "start", "body": "FreeABody", "at": [105, 5, 5]}), &[]).json();
    assert_eq!(fc_start["ok"], true, "{fc_start}");
    assert_eq!(fc_start["draggable"], true, "{fc_start}");
    assert_eq!(fc_start["mode"], "free_chain", "{fc_start}");

    let fc_move = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "move", "point": [105, 25, 5]}), &[]).json();
    assert_eq!(fc_move["ok"], true, "{fc_move}");
    assert_eq!(fc_move["mode"], "free_chain", "{fc_move}");
    let fc_tf = fc_move["transforms"].as_object().unwrap();
    for bname in ["FreeABody", "FreeBBody"] {
        let mat = fc_tf.get(bname).unwrap_or_else(|| panic!("missing {bname} in {fc_move}")).as_array().unwrap();
        assert_eq!(mat.len(), 16);
        assert!((mat[13].as_f64().unwrap() - 20.0).abs() < 1e-4, "{bname}: {mat:?}");
    }

    let fc_cancel = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "cancel"}), &[]).json();
    assert_eq!(fc_cancel, json!({"ok": true, "cancelled": true}));
    assert!((body_bounds("FreeABody").0[1] - 0.0).abs() < 1e-6);
    assert!((body_bounds("FreeBBody").0[1] - 0.0).abs() < 1e-6);
    assert_eq!(http_get(addr, "/api/v1/state", None, &[]).json()["revision"], baseline_rev);

    // Commit free chain drag.
    assert_eq!(
        http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "start", "body": "FreeABody", "at": [105, 5, 5]}), &[]).json()["ok"],
        true
    );
    assert_eq!(http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "move", "point": [105, 25, 5]}), &[]).json()["ok"], true);
    let fc_end = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "end"}), &[]).json();
    assert_eq!(fc_end["ok"], true, "{fc_end}");
    assert_eq!(fc_end["committed"], true, "{fc_end}");
    let rev_after_fc = fc_end["revision"].as_u64().unwrap();
    assert!(rev_after_fc > baseline_rev);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_after_fc);
    assert!((body_bounds("FreeABody").0[1] - 20.0).abs() < 1e-4);
    assert!((body_bounds("FreeBBody").0[1] - 20.0).abs() < 1e-4);

    // 3. Joint-constrained part runs joint_reach, rotates/moves coupled bodies, and commits in 1 undo step.
    let crank_before = body_bounds("CrankBody");
    let coupler_before = body_bounds("CouplerBody");

    let jr_start = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "start", "body": "CrankBody", "at": [55, 0, 7.5]}), &[]).json();
    assert_eq!(jr_start["ok"], true, "{jr_start}");
    assert_eq!(jr_start["draggable"], true, "{jr_start}");
    assert_eq!(jr_start["mode"], "joint_reach", "{jr_start}");

    let jr_move = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "move", "point": [0, 55, 7.5]}), &[]).json();
    assert_eq!(jr_move["ok"], true, "{jr_move}");
    assert_eq!(jr_move["mode"], "joint_reach", "{jr_move}");
    let jr_tf = jr_move["transforms"].as_object().unwrap();
    for bname in ["CrankBody", "CouplerBody"] {
        let mat = jr_tf.get(bname).unwrap_or_else(|| panic!("missing coupled {bname} in {jr_move}")).as_array().unwrap();
        assert_eq!(mat.len(), 16);
        let ident = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let max_diff = mat.iter().zip(ident).map(|(a, b)| (a.as_f64().unwrap() - b).abs()).fold(0.0, f64::max);
        assert!(max_diff > 0.1, "{bname} transform should be non-identity: {mat:?}");
    }
    // Crank rotated ~90 deg about +Z -> col 0 is ~[0, 1, 0].
    let crank_mat = jr_tf["CrankBody"].as_array().unwrap();
    assert!(crank_mat[1].as_f64().unwrap() > 0.9, "expected Crank rotation toward +Y: {crank_mat:?}");

    // Cancel discards preview without changing revision or positions.
    let jr_cancel = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "cancel"}), &[]).json();
    assert_eq!(jr_cancel, json!({"ok": true, "cancelled": true}));
    assert_eq!(http_get(addr, "/api/v1/state", None, &[]).json()["revision"], rev_after_fc);
    assert!((body_bounds("CrankBody").1[1] - crank_before.1[1]).abs() < 1e-6);

    // Drag again and commit via end.
    assert_eq!(
        http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "start", "body": "CrankBody", "at": [55, 0, 7.5]}), &[]).json()["ok"],
        true
    );
    assert_eq!(http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "move", "point": [0, 55, 7.5]}), &[]).json()["ok"], true);
    let jr_end = http_post_json(addr, "/api/v1/drag", None, &json!({"phase": "end"}), &[]).json();
    assert_eq!(jr_end["ok"], true, "{jr_end}");
    assert_eq!(jr_end["committed"], true, "{jr_end}");
    let rev_after_jr = jr_end["revision"].as_u64().unwrap();
    assert!(rev_after_jr > rev_after_fc);
    assert_eq!(wait_for_event(&mut sse, "revision")["revision"], rev_after_jr);

    let crank_after = body_bounds("CrankBody");
    let coupler_after = body_bounds("CouplerBody");
    assert!(crank_after.1[1] > 50.0, "Crank should now extend along +Y: {crank_after:?}");
    assert!((coupler_after.0[1] - coupler_before.0[1]).abs() > 20.0, "Coupler should have moved with Crank: {coupler_after:?}");

    // Entire joint drag is ONE undo step.
    exec("edit.undo", json!({}));
    let crank_undone = body_bounds("CrankBody");
    let coupler_undone = body_bounds("CouplerBody");
    assert!((crank_undone.1[1] - crank_before.1[1]).abs() < 1e-4, "{crank_undone:?} vs {crank_before:?}");
    assert!((coupler_undone.0[1] - coupler_before.0[1]).abs() < 1e-4, "{coupler_undone:?} vs {coupler_before:?}");
}

#[test]
fn serve_pick_updates_selection_and_clears() {
    let dir = TempDir::new("pick");
    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token"], &[]);

    // Method not allowed on GET /api/v1/pick.
    let get_pick = http_get(addr, "/api/v1/pick", None, &[]);
    assert_eq!(get_pick.status, 405);
    assert_eq!(get_pick.header("allow"), Some("POST"));

    // Create a box at [0..30, 0..20, 0..10].
    let exec_resp =
        http_post_json(addr, "/api/v1/execute", None, &json!({"command": "solid.box", "params": {"length": 30, "width": 20, "height": 10}}), &[]);
    assert_eq!(exec_resp.status, 200, "{}", exec_resp.text());

    let state = http_get(addr, "/api/v1/state", None, &[]).json();
    let expected_feature_id = state["features"][0]["id"].as_str().unwrap().to_string();
    let expected_feature_name = state["features"][0]["name"].as_str().unwrap().to_string();
    let expected_body_name = state["bodies"][0]["name"].as_str().unwrap().to_string();
    assert_eq!(state["bodies"][0]["feature_id"].as_str(), Some(expected_feature_id.as_str()));

    let scene = http_get(addr, "/api/v1/scene", None, &[]).json();
    let scene_body = &scene["bodies"][0];
    let idx_count = scene_body["indices"].as_array().unwrap().len();
    let face_ids_count = scene_body["face_ids"].as_array().unwrap().len();
    assert_eq!(face_ids_count * 3, idx_count, "face_ids must align 1:1 with scene triangles");

    // Pick top face (z = 10) from above.
    let pick_top = http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [15.0, 10.0, 50.0], "dir": [0.0, 0.0, -1.0]}), &[]);
    assert_eq!(pick_top.status, 200, "{}", pick_top.text());
    let top_json = pick_top.json();
    let top_hit = &top_json["hit"];
    assert_eq!(top_hit["body"].as_str(), Some(expected_body_name.as_str()), "{top_json}");
    let top_face = top_hit["face"].as_u64().expect("hit should have face index");
    assert!((top_hit["point"][2].as_f64().unwrap() - 10.0).abs() < 1e-6, "{top_json}");
    assert!((top_hit["normal"][2].as_f64().unwrap() - 1.0).abs() < 1e-6, "{top_json}");
    assert_eq!(top_hit["feature_id"].as_str(), Some(expected_feature_id.as_str()), "{top_json}");
    assert_eq!(top_hit["feature_name"].as_str(), Some(expected_feature_name.as_str()), "{top_json}");

    let top_sel = top_json["selection"].as_array().unwrap();
    assert_eq!(top_sel.len(), 1, "{top_json}");
    assert_eq!(top_sel[0]["type"], "face");
    assert_eq!(top_sel[0]["body"], expected_body_name);
    assert_eq!(top_sel[0]["index"], top_face);

    // Verify session.selection directly via selection.get.
    let sel_get_1 = http_post_json(addr, "/api/v1/execute", None, &json!({"command": "selection.get", "params": {"detail": false}}), &[]).json();
    assert_eq!(sel_get_1["result"]["count"], 1, "{sel_get_1}");
    assert_eq!(sel_get_1["result"]["items"][0]["type"], "face", "{sel_get_1}");
    assert_eq!(sel_get_1["result"]["items"][0]["body"], expected_body_name, "{sel_get_1}");
    assert_eq!(sel_get_1["result"]["items"][0]["index"], top_face, "{sel_get_1}");

    // Additive pick on +X side face (x = 30).
    let pick_side = http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [80.0, 10.0, 5.0], "dir": [-1.0, 0.0, 0.0], "additive": true}), &[]);
    assert_eq!(pick_side.status, 200, "{}", pick_side.text());
    let side_json = pick_side.json();
    let side_face = side_json["hit"]["face"].as_u64().unwrap();
    assert_ne!(side_face, top_face);
    assert_eq!(side_json["selection"].as_array().unwrap().len(), 2, "{side_json}");

    // Clear selection via {"clear": true}.
    let cleared = http_post_json(addr, "/api/v1/pick", None, &json!({"clear": true}), &[]);
    assert_eq!(cleared.status, 200, "{}", cleared.text());
    assert_eq!(cleared.json(), json!({"hit": null, "selection": []}));

    let sel_get_cleared =
        http_post_json(addr, "/api/v1/execute", None, &json!({"command": "selection.get", "params": {"detail": false}}), &[]).json();
    assert_eq!(sel_get_cleared["result"]["count"], 0, "{sel_get_cleared}");

    // Pick again then miss empty space without additive -> clears selection.
    assert_eq!(http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [15.0, 10.0, 50.0], "dir": [0.0, 0.0, -1.0]}), &[]).status, 200);
    let miss = http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [500.0, 500.0, 50.0], "dir": [0.0, 0.0, -1.0]}), &[]);
    assert_eq!(miss.status, 200, "{}", miss.text());
    assert_eq!(miss.json(), json!({"hit": null, "selection": []}));

    // Invalid payloads return 400.
    assert_eq!(http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [0, 0, 10], "dir": [0, 0, 0]}), &[]).status, 400);
    assert_eq!(http_post_json(addr, "/api/v1/pick", None, &json!({"dir": [0, 0, -1]}), &[]).status, 400);
}

#[test]
fn serve_scene_and_pick_all_feature_types() {
    let dir = TempDir::new("pick-all");
    let (_guard, addr, _) = spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token"], &[]);

    let exec = |cmd: &str, params: Value| {
        let resp = http_post_json(addr, "/api/v1/execute", None, &json!({"command": cmd, "params": params}), &[]);
        assert_eq!(resp.status, 200, "{cmd}: {}", resp.text());
        resp.json()
    };

    // 1. Box offset from origin: [10..40, 10..30, 0..10].
    exec("solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [10, 10, 0], "body_name": "Block"}));

    // 2. Offset construction plane above the box at z = 25.
    exec("construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Above"}));

    // 3. Visible sketch with normal line, construction line, and point away from the box.
    exec("sketch.create", json!({"plane": "XY", "name": "Profile"}));
    exec("sketch.line", json!({"points": [[50, 10], [80, 10]]}));
    exec("sketch.line", json!({"points": [[50, 20], [80, 20]], "construction": true}));
    exec("sketch.finish", json!({}));

    // 4. Add a joint at (-20, 0, 5) between two small components.
    exec("component.activate", json!({"component": "root"}));
    exec("component.create", json!({"name": "CompA"}));
    exec("solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-25, -5, 0], "body_name": "BodyA"}));
    exec("component.activate", json!({"component": "root"}));
    exec("component.create", json!({"name": "CompB"}));
    exec("solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-25, 10, 0], "body_name": "BodyB"}));
    exec("component.activate", json!({"component": "root"}));
    exec(
        "joint.create",
        json!({
            "type": "revolute",
            "a": {"occurrence": "CompA", "face": [-20, 0, 5]},
            "b": {"occurrence": "CompB", "face": [-20, 15, 5]},
            "flip": true,
            "name": "Pivot1"
        }),
    );

    // Inspect /api/v1/scene for all expected structures.
    let scene = http_get(addr, "/api/v1/scene", None, &[]).json();
    let block = scene["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Block").expect("missing Block in scene");
    let edge_polylines = block["edge_polylines"].as_array().expect("edge_polylines missing");
    assert_eq!(edge_polylines.len(), 12, "box should have 12 exact edge polylines: {edge_polylines:?}");
    for ep in edge_polylines {
        assert!(ep["edge"].as_u64().is_some());
        assert!(ep["points"].as_array().unwrap().len() >= 6);
    }
    let vertices = block["vertices"].as_array().expect("vertices missing");
    assert_eq!(vertices.len(), 8, "box should have 8 vertices: {vertices:?}");
    for v in vertices {
        assert!(v["vertex"].as_u64().is_some());
        assert_eq!(v["point"].as_array().unwrap().len(), 3);
    }

    let sketches = scene["sketches"].as_array().expect("sketches missing");
    let profile = sketches.iter().find(|s| s["name"] == "Profile").expect("missing Profile sketch");
    assert_eq!(profile["visible"], true);
    let sk_curves = profile["curves"].as_array().unwrap();
    assert_eq!(sk_curves.len(), 2, "{sk_curves:?}");
    assert!(sk_curves.iter().any(|c| c["construction"] == false && !c["points"].as_array().unwrap().is_empty()));
    assert!(sk_curves.iter().any(|c| c["construction"] == true && !c["points"].as_array().unwrap().is_empty()));
    assert!(!profile["points"].as_array().unwrap().is_empty());

    let construction = scene["construction"].as_array().expect("construction missing");
    let above = construction.iter().find(|c| c["name"] == "Above").expect("missing Above construction plane");
    assert_eq!(above["kind"], "plane");
    assert_eq!(above["visible"], true);
    assert_eq!(above["quad"].as_array().unwrap().len(), 12);
    assert_eq!(above["normal"].as_array().unwrap().len(), 3);

    let origin_items = scene["origin_items"].as_array().expect("origin_items missing");
    for req_name in ["O", "X", "Y", "Z", "XY", "XZ", "YZ"] {
        assert!(origin_items.iter().any(|o| o["name"] == req_name), "missing origin item {req_name}");
    }

    let joints = scene["joints"].as_array().expect("joints missing");
    let pivot = joints.iter().find(|j| j["name"] == "Pivot1").expect("missing Pivot1 joint");
    assert_eq!(pivot["visible"], true);
    assert_eq!(pivot["origin"].as_array().unwrap().len(), 3);
    assert_eq!(pivot["axis"].as_array().unwrap().len(), 3);

    let sel_get = || -> Value { exec("selection.get", json!({"detail": false}))["result"]["items"].clone() };

    // A. Construction plane at z = 25 (from z = 50 above everything).
    let pick_plane =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [25.0, 20.0, 50.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_plane.status, 200, "{}", pick_plane.text());
    let jp = pick_plane.json();
    assert_eq!(jp["hit"]["kind"], "construction_plane", "{jp}");
    assert_eq!(jp["hit"]["construction_name"], "Above", "{jp}");
    assert_eq!(jp["hit"]["highlight_quad"].as_array().unwrap().len(), 12, "{jp}");
    assert_eq!(jp["selection"][0]["type"], "plane", "{jp}");
    assert_eq!(sel_get()[0]["type"], "plane");

    // B. Exact B-rep vertex near corner (40, 30, 10), firing from z = 20 (below Above plane at z = 25).
    let pick_vert =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [40.3, 30.3, 20.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_vert.status, 200, "{}", pick_vert.text());
    let jv = pick_vert.json();
    assert_eq!(jv["hit"]["kind"], "vertex", "{jv}");
    assert_eq!(jv["hit"]["body"], "Block", "{jv}");
    assert!(jv["hit"]["vertex"]["index"].as_u64().is_some(), "{jv}");
    assert!((jv["hit"]["point"][0].as_f64().unwrap() - 40.0).abs() < 1e-6, "{jv}");
    assert!((jv["hit"]["point"][1].as_f64().unwrap() - 30.0).abs() < 1e-6, "{jv}");
    assert!((jv["hit"]["point"][2].as_f64().unwrap() - 10.0).abs() < 1e-6, "{jv}");
    assert_eq!(jv["selection"][0]["type"], "vertex", "{jv}");
    assert_eq!(sel_get()[0]["type"], "vertex");

    // C. Exact B-rep edge near top edge (y = 10, z = 10, away from corners).
    let pick_edge =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [25.0, 10.25, 20.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_edge.status, 200, "{}", pick_edge.text());
    let je = pick_edge.json();
    assert_eq!(je["hit"]["kind"], "edge", "{je}");
    assert_eq!(je["hit"]["body"], "Block", "{je}");
    assert!(je["hit"]["edge"]["index"].as_u64().is_some(), "{je}");
    assert!(je["hit"]["highlight_points"].as_array().unwrap().len() >= 6, "{je}");
    assert_eq!(je["selection"][0]["type"], "edge", "{je}");
    assert_eq!(sel_get()[0]["type"], "edge");

    // D. Exact B-rep face at center of Block top face (25, 20, 10).
    let pick_face =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [25.0, 20.0, 20.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_face.status, 200, "{}", pick_face.text());
    let jf = pick_face.json();
    assert_eq!(jf["hit"]["kind"], "face", "{jf}");
    assert_eq!(jf["hit"]["body"], "Block", "{jf}");
    assert!(jf["hit"]["face"].as_u64().is_some(), "{jf}");
    assert_eq!(jf["selection"][0]["type"], "face", "{jf}");
    assert_eq!(sel_get()[0]["type"], "face");

    // E. Visible sketch curve along [50..80, 10, 0].
    let pick_sketch =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [65.0, 10.2, 20.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_sketch.status, 200, "{}", pick_sketch.text());
    let jsk = pick_sketch.json();
    assert_eq!(jsk["hit"]["kind"], "sketch_curve", "{jsk}");
    assert_eq!(jsk["hit"]["sketch_name"], "Profile", "{jsk}");
    assert!(jsk["hit"]["node_id"].as_str().is_some_and(|s| s.starts_with("s:")), "{jsk}");
    assert!(jsk["hit"]["highlight_points"].as_array().unwrap().len() >= 6, "{jsk}");
    assert_eq!(jsk["selection"][0]["type"], "external_sketch_curve", "{jsk}");
    assert_eq!(sel_get()[0]["type"], "external_sketch_curve");

    // F. Joint marker (fire from z = 20, below Above plane at z = 25).
    let jx = pivot["origin"][0].as_f64().unwrap();
    let jy = pivot["origin"][1].as_f64().unwrap();
    let jz = pivot["origin"][2].as_f64().unwrap();
    let pick_joint = http_post_json(
        addr,
        "/api/v1/pick",
        None,
        &json!({"origin": [jx + 0.2, jy + 0.2, jz + 15.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}),
        &[],
    );
    assert_eq!(pick_joint.status, 200, "{}", pick_joint.text());
    let jj = pick_joint.json();
    assert_eq!(jj["hit"]["kind"], "joint", "pivot={pivot} jj={jj}");
    assert_eq!(jj["hit"]["joint_name"], "Pivot1", "{jj}");
    assert!(jj["hit"]["node_id"].as_str().is_some_and(|s| s.starts_with("joint:")), "{jj}");

    // G. Origin point O at (0, 0, 0).
    let pick_origin =
        http_post_json(addr, "/api/v1/pick", None, &json!({"origin": [0.15, 0.15, 20.0], "dir": [0.0, 0.0, -1.0], "pixel_radius_mm": 0.8}), &[]);
    assert_eq!(pick_origin.status, 200, "{}", pick_origin.text());
    let jo = pick_origin.json();
    assert_eq!(jo["hit"]["kind"], "origin_item", "{jo}");
    assert_eq!(jo["hit"]["construction_name"], "O", "{jo}");
    assert_eq!(jo["hit"]["node_id"], "origin:O", "{jo}");
}

#[test]
fn serve_review_security_approval_and_sse_resync_regressions() {
    let dir = TempDir::new("review-fixes");
    let allowed_dir = dir.path().join("allowed");
    let other_dir = dir.path().join("other");
    std::fs::create_dir_all(&allowed_dir).unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();

    // Seed an `--in` script outside `--dir` and a sibling secret file in the same outside folder.
    let init_script = other_dir.join("init.json");
    std::fs::write(&init_script, json!({"commands": [{"command": "solid.box", "params": {"length": 12, "width": 8, "height": 4}}]}).to_string())
        .unwrap();
    let secret_outside = other_dir.join("secret.json");
    std::fs::write(&secret_outside, r#"{"secret":"do-not-read"}"#).unwrap();

    let token = "review-fixes-token-0123456789abcdef01234";
    let (_guard, addr, _) = spawn_serve(
        &dir,
        &["--listen", "127.0.0.1:0", "--dir", allowed_dir.to_str().unwrap(), "--in", init_script.to_str().unwrap(), "--approval", "ask"],
        &[("SOLIDCRAFT_SERVE_TOKEN", Some(token))],
    );

    // 1. `--in` loaded into live session while `--dir` stays strictly confined (Finding 11).
    let st = http_get(addr, "/api/v1/state", Some(token), &[]).json();
    assert_eq!(st["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(st["agent"]["approval"], "ask");

    // Attempting to open/read an unrelated file in `--in`'s parent folder via MCP must be refused.
    let init_mcp = http_post_json(
        addr,
        "/mcp",
        Some(token),
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        &[],
    );
    assert_eq!(init_mcp.status, 200);
    let sid = init_mcp.header("mcp-session-id").unwrap().to_string();
    let read_outside = http_post_json(
        addr,
        "/mcp",
        Some(token),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "execute", "arguments": {"command": "doc.open", "params": {"path": secret_outside.to_str().unwrap()}}}
        }),
        &[("Mcp-Session-Id", &sid)],
    );
    assert_eq!(read_outside.status, 200);
    assert_eq!(read_outside.json()["result"]["isError"], true, "{}", read_outside.text());

    // 2. CORS preflight for `/mcp` allows `MCP-Protocol-Version` (Finding 10).
    let preflight = send_raw(
        addr,
        format!(
            "OPTIONS /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://127.0.0.1:3000\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: Content-Type, MCP-Protocol-Version\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    );
    assert_eq!(preflight.status, 204);
    let allow_headers = preflight.header("access-control-allow-headers").unwrap_or("");
    assert!(allow_headers.to_ascii_lowercase().contains("mcp-protocol-version"), "{allow_headers}");

    // 3. Reject nonempty bodies on public/bodyless routes without buffering (Finding 14).
    for (method, path) in [("OPTIONS", "/mcp"), ("GET", "/"), ("GET", "/api/v1/health")] {
        let req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 1024\r\nConnection: keep-alive\r\n\r\n");
        let resp = send_raw(addr, req.as_bytes());
        assert_eq!(resp.status, 413, "{method} {path}: {}", resp.text());
        assert_eq!(resp.header("connection"), Some("close"));
    }

    // 4. Per-turn `approval: "auto"` override does not overwrite `--approval ask` default (Finding 1),
    // and immediate next turn after `agent_done` does not hit 409 (Finding 2).
    let mut sse = open_sse(addr, Some(token));
    let auto_turn = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "cube 5", "approval": "auto"}), &[]);
    assert_eq!(auto_turn.status, 202);
    let _ = wait_for_event(&mut sse, "agent_done");

    // Immediately submit next turn omitting `approval`: must succeed (no 409) AND prompt for approval!
    let next_turn = http_post_json(addr, "/api/v1/chat", Some(token), &json!({"message": "cube 7"}), &[]);
    assert_eq!(next_turn.status, 202, "immediate follow-up turn failed: {}", next_turn.text());
    let appr_ev = wait_for_event(&mut sse, "agent_approval");
    let appr_id = appr_ev["id"].as_str().unwrap().to_string();

    // 5. Reconnecting/opening a new SSE stream while approval is pending replays `agent_approval` (Finding 15).
    let mut late_sse = open_sse(addr, Some(token));
    let replayed = wait_for_event(&mut late_sse, "agent_approval");
    assert_eq!(replayed["id"], appr_id);

    assert_eq!(http_post_json(addr, "/api/v1/chat/stop", Some(token), &json!({}), &[]).status, 200);
    let _ = wait_for_event(&mut sse, "agent_error");
}

#[test]
fn serve_api_stop_keeps_complete_tool_groups() {
    // Multi-tool API turn stopped during 2nd tool approval keeps valid tool-call group (Finding 4).
    let mock_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let seen_histories = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<Value>>::new()));
    let seen_clone = std::sync::Arc::clone(&seen_histories);

    let mock_thread = std::thread::spawn(move || {
        for req_idx in 0..2 {
            let (mut stream, _) = mock_listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let t = line.trim_end_matches(['\r', '\n']);
                if t.is_empty() {
                    break;
                }
                if let Some((k, v)) = t.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let req_json: Value = serde_json::from_slice(&body).unwrap();
            let msgs = req_json["messages"].as_array().unwrap().clone();
            seen_clone.lock().unwrap().push(msgs);

            let resp = if req_idx == 0 {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [
                                {
                                    "id": "call_1",
                                    "type": "function",
                                    "function": {"name": "execute", "arguments": "{\"command\":\"solid.box\",\"params\":{\"length\":10,\"width\":10,\"height\":10}}"}
                                },
                                {
                                    "id": "call_2",
                                    "type": "function",
                                    "function": {"name": "execute", "arguments": "{\"command\":\"solid.sphere\",\"params\":{\"diameter\":8}}"}
                                }
                            ]
                        }
                    }]
                })
            } else {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "Follow-up succeeded."
                        }
                    }]
                })
            };
            let payload = resp.to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(http_resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = TempDir::new("api-tool-stop");
    let api_url = format!("http://{mock_addr}/v1");
    let (_guard, addr, _) =
        spawn_serve(&dir, &["--listen", "127.0.0.1:0", "--no-token", "--api-url", &api_url, "--api-model", "mock-model", "--approval", "ask"], &[]);
    let mut sse = open_sse(addr, None);

    assert_eq!(http_post_json(addr, "/api/v1/chat", None, &json!({"message": "two tools"}), &[]).status, 202);
    let appr1 = wait_for_event(&mut sse, "agent_approval");
    assert_eq!(http_post_json(addr, "/api/v1/chat/approve", None, &json!({"id": appr1["id"], "allow": true}), &[]).status, 200);
    let _appr2 = wait_for_event(&mut sse, "agent_approval");
    assert_eq!(http_post_json(addr, "/api/v1/chat/stop", None, &json!({}), &[]).status, 200);
    let _ = wait_for_event(&mut sse, "agent_error");

    // Next turn must send a complete tool-call group (both call_1 and call_2 have role=="tool" results).
    assert_eq!(http_post_json(addr, "/api/v1/chat", None, &json!({"message": "continue"}), &[]).status, 202);
    let done = wait_for_event(&mut sse, "agent_done");
    assert_eq!(done["text"], "Follow-up succeeded.");
    mock_thread.join().unwrap();

    let histories = seen_histories.lock().unwrap();
    assert_eq!(histories.len(), 2);
    let second_msgs = &histories[1];
    let tool_ids: Vec<&str> = second_msgs.iter().filter(|m| m["role"] == "tool").filter_map(|m| m["tool_call_id"].as_str()).collect();
    assert_eq!(tool_ids, vec!["call_1", "call_2"], "{second_msgs:?}");
}

#[cfg(unix)]
#[test]
fn serve_cmd_stop_does_not_hang_on_blocked_stdin_or_grandchild_pipes() {
    // Unix `--agent-cmd` that ignores stdin and leaves a grandchild holding stdout/stderr open
    // must still stop promptly when `POST /api/v1/chat/stop` is called (Findings 5 & 6).
    let dir_pipe = TempDir::new("cmd-grandchild-pipe");
    let (_guard_pipe, addr_pipe, _) = spawn_serve(
        &dir_pipe,
        &["--listen", "127.0.0.1:0", "--no-token", "--agent-cmd", "sh", "--agent-arg", "-c", "--agent-arg", "sleep 10 & echo started; wait"],
        &[],
    );
    let mut sse_pipe = open_sse(addr_pipe, None);
    let big_msg = "x".repeat(96 * 1024);
    assert_eq!(http_post_json(addr_pipe, "/api/v1/chat", None, &json!({"message": big_msg}), &[]).status, 202);
    let _ = wait_for_event(&mut sse_pipe, "agent_text");
    let t0 = Instant::now();
    assert_eq!(http_post_json(addr_pipe, "/api/v1/chat/stop", None, &json!({}), &[]).status, 200);
    let err_ev = wait_for_event(&mut sse_pipe, "agent_error");
    assert!(err_ev["error"].as_str().unwrap_or("").contains("stopped"));
    assert!(t0.elapsed() < Duration::from_secs(4), "stop hung on inherited grandchild pipe: {:?}", t0.elapsed());
}
