//! `mcp --connect` to a port where no app listens yet (#270): the server still starts, its tools
//! say how to start the app, and once the app runs they reach it with that launch's token.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn mcp_connect_serves_before_the_app_runs_and_reaches_it_once_it_does() {
    // This test needs the port closed until its second phase. A port obtained
    // with bind(:0) and released can immediately be reused by another parallel
    // test's mock server. Stay below the usual ephemeral ranges,
    // with a process-specific starting point, and skip any occupied ports.
    let port = (0..512u32)
        .find_map(|offset| {
            let port = 16000 + (std::process::id() + offset) % 16000;
            TcpListener::bind(("127.0.0.1", port as u16)).ok().map(|listener| listener.local_addr().unwrap().port())
        })
        .expect("an unused non-ephemeral test port");
    let addr = format!("127.0.0.1:{port}");
    let control_dir = std::env::temp_dir().join(format!("solidcraft-mcp-connect-{}-{port}", std::process::id()));
    std::fs::create_dir_all(&control_dir).unwrap();
    let mut child = crate::cli_support::command()
        .args(["mcp", "--connect", &addr, "--allow-any-path"])
        .env("SOLIDCRAFT_CONTROL_DIR", &control_dir)
        .env_remove("SOLIDCRAFT_CONTROL_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    };
    let measure = json!({"name": "measure", "arguments": {}});
    let text = |r: &Value| r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();

    // The server answers without the app, and its instructions say the app isn't running.
    let init = ask(1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default();
    assert!(instructions.contains("not running") && instructions.contains(&format!("--control {port}")), "{instructions}");
    let tools = ask(2, "tools/list", json!({}));
    assert!(tools["result"]["tools"].as_array().is_some_and(|t| !t.is_empty()), "{tools}");

    // A tool call says the app is not running and how to start it.
    let r = ask(3, "tools/call", measure.clone());
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(text(&r).contains("not running") && text(&r).contains(&format!("solidcraft --control {port}")), "{r}");

    // The app starts: a token file for this launch, and its control port.
    let token = "0123456789abcdef".repeat(4);
    std::fs::write(control_dir.join(format!("{port}.token")), &token).unwrap();
    let listener = TcpListener::bind(&addr).unwrap();
    let app = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap());
        loop {
            let mut line = String::new();
            lines.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            // The server first asks for the agents' output options (the compact preference: off).
            let options = req["method"] == "mcp.options";
            let reply = if req["token"] != json!(token) {
                json!({"id": req["id"], "ok": false, "error": format!("unauthorized: token {}", req["token"])})
            } else if options {
                json!({"id": req["id"], "ok": true, "result": {"compact": false}})
            } else {
                json!({"id": req["id"], "ok": true, "result": {"bodies": [], "method": req["method"]}})
            };
            writeln!(&stream, "{reply}").unwrap();
            if !options {
                break;
            }
        }
    });
    let r = ask(4, "tools/call", measure);
    assert_ne!(r["result"]["isError"], true, "{r}");
    assert!(text(&r).contains("engine.execute"), "{r}");
    app.join().unwrap();

    drop(stdin);
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(&control_dir).ok();
}

#[test]
fn mcp_connect_without_a_port_is_refused_at_start() {
    for addr in ["localhost", "127.0.0.1:0"] {
        let output = crate::cli_support::command().args(["mcp", "--connect", addr]).stdin(Stdio::null()).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{addr}: {stderr}");
        assert!(stderr.contains("HOST:PORT"), "{addr}: {stderr}");
    }
}

/// `mcp` with no arguments finds the running app through the discovery file and uses that
/// launch's token; with no app behind the file it stays a headless session.
#[test]
fn mcp_without_arguments_finds_the_running_app() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let control_dir = std::env::temp_dir().join(format!("solidcraft-mcp-discover-{}-{port}", std::process::id()));
    std::fs::create_dir_all(&control_dir).unwrap();
    let token = "fedcba9876543210".repeat(4);
    std::fs::write(control_dir.join(format!("{port}.token")), &token).unwrap();
    std::fs::write(control_dir.join("current.port"), format!("{port}\n")).unwrap();
    let app = std::thread::spawn(move || {
        // The discovery probe connects and leaves without a request; the tool call follows.
        let (stream, line) = loop {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            if !line.is_empty() {
                break (stream, line);
            }
        };
        let mut lines = BufReader::new(stream.try_clone().unwrap());
        let mut line = line;
        // The server first asks for the agents' output options (the compact preference: off).
        loop {
            let req: Value = serde_json::from_str(&line).unwrap();
            let ok = req["token"] == json!(token);
            let options = req["method"] == "mcp.options";
            let result = if options { json!({"compact": false}) } else { json!({"bodies": [], "method": req["method"]}) };
            writeln!(&stream, "{}", json!({"id": req["id"], "ok": ok, "result": result, "error": "unauthorized"})).unwrap();
            if !options {
                break;
            }
            line.clear();
            lines.read_line(&mut line).unwrap();
        }
    });
    let mut child = crate::cli_support::command()
        .args(["mcp", "--allow-any-path"])
        .env("SOLIDCRAFT_CONTROL_DIR", &control_dir)
        .env_remove("SOLIDCRAFT_CONTROL_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "measure", "arguments": {}}})).unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let r: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"));
    assert_ne!(r["result"]["isError"], true, "{r}");
    assert!(r["result"]["content"][0]["text"].as_str().unwrap_or_default().contains("engine.execute"), "{r}");
    app.join().unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());

    // The file names a port nothing listens on (the app crashed): a headless session instead.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = closed.local_addr().unwrap().port();
    drop(closed);
    std::fs::write(control_dir.join("current.port"), format!("{dead}\n")).unwrap();
    let out = crate::cli_support::command()
        .args(["mcp", "--allow-any-path"])
        .env("SOLIDCRAFT_CONTROL_DIR", &control_dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("bridged to the running app"), "{}", String::from_utf8_lossy(&out.stderr));
    std::fs::remove_dir_all(&control_dir).ok();
}

/// `mcp setup` against a temporary home: the client folders it finds are the only ones it writes.
mod setup {
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};

    fn home(name: &str) -> PathBuf {
        let h = std::env::temp_dir().join(format!("solidcraft-mcp-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        std::fs::create_dir_all(&h).unwrap();
        h
    }

    fn run(home: &Path, args: &[&str]) -> std::process::Output {
        crate::cli_support::command()
            .args(["mcp", "setup"])
            .args(args)
            .env_clear()
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("APPDATA", home.join("AppData/Roaming"))
            .env("LOCALAPPDATA", home.join("AppData/Local"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("PATH", "")
            .output()
            .unwrap()
    }

    fn json_of(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn exe() -> String {
        let p = Path::new(env!("CARGO_BIN_EXE_solidcraft-cli")).canonicalize().unwrap();
        p.to_string_lossy().trim_start_matches(r"\\?\").to_owned()
    }

    #[test]
    fn merges_into_opencode_and_cursor_keeping_other_servers() {
        let h = home("merge");
        let oc = h.join(".config/opencode");
        std::fs::create_dir_all(&oc).unwrap();
        let old = json!({"$schema": "https://opencode.ai/config.json", "theme": "x", "mcp": {"other": {"type": "local", "command": ["o"]}}});
        std::fs::write(oc.join("opencode.json"), old.to_string()).unwrap();
        std::fs::create_dir_all(h.join(".cursor")).unwrap();
        std::fs::write(h.join(".cursor/mcp.json"), r#"{"mcpServers": {"other": {"command": "o"}}}"#).unwrap();

        let out = run(&h, &["--live"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let v = json_of(&oc.join("opencode.json"));
        assert_eq!(v["theme"], "x");
        assert_eq!(v["mcp"]["other"], old["mcp"]["other"]);
        assert_eq!(v["mcp"]["solidcraft"], json!({"type": "local", "command": [exe(), "mcp"], "enabled": true}));
        assert_eq!(v["mcp"]["solidcraft-live"]["command"], json!([exe(), "mcp", "--connect", "127.0.0.1:7878"]));
        assert_eq!(json_of(&oc.join("opencode.json.bak")), old);
        let c = json_of(&h.join(".cursor/mcp.json"));
        assert_eq!(c["mcpServers"]["other"], json!({"command": "o"}));
        assert_eq!(c["mcpServers"]["solidcraft"], json!({"command": exe(), "args": ["mcp"]}));

        // Codex (TOML) and Claude Code (a big file the CLI owns) are edited in place too.
        std::fs::create_dir_all(h.join(".codex")).unwrap();
        std::fs::write(h.join(".codex/config.toml"), "# mine\nmodel = \"x\"\n").unwrap();
        let cc = "{\n  \"numStartups\": 3,\n  \"projects\": {}\n}\n";
        std::fs::write(h.join(".claude.json"), cc).unwrap();
        assert!(run(&h, &[]).status.success());
        let toml = std::fs::read_to_string(h.join(".codex/config.toml")).unwrap();
        assert!(toml.starts_with("# mine\nmodel = \"x\"\n") && toml.contains("[mcp_servers.solidcraft]"), "{toml}");
        let c = json_of(&h.join(".claude.json"));
        assert_eq!(c["numStartups"], 3);
        assert_eq!(c["mcpServers"]["solidcraft"], json!({"type": "stdio", "command": exe(), "args": ["mcp"]}));
        assert_eq!(std::fs::read_to_string(h.join(".claude.json.bak")).unwrap(), cc);

        // Running again updates the same entries and leaves one of each.
        assert!(run(&h, &[]).status.success());
        assert_eq!(json_of(&h.join(".cursor/mcp.json"))["mcpServers"].as_object().unwrap().len(), 3);
    }

    #[test]
    fn dry_run_writes_nothing_and_missing_clients_are_skipped() {
        let h = home("dry");
        std::fs::create_dir_all(h.join(".cursor")).unwrap();
        let out = run(&h, &["--dry-run"]);
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("would write") && text.contains("solidcraft"), "{text}");
        assert!(!h.join(".cursor/mcp.json").exists());
        assert!(!h.join(".config/opencode").exists(), "OpenCode was not installed, so nothing is created for it");
        let out = run(&h, &["--client", "claude-desktop"]);
        assert!(String::from_utf8_lossy(&out.stdout).contains("not found"));
    }

    #[test]
    fn a_file_that_is_not_json_is_left_alone() {
        let h = home("bad");
        std::fs::create_dir_all(h.join(".cursor")).unwrap();
        std::fs::write(h.join(".cursor/mcp.json"), "{ // comment").unwrap();
        let out = run(&h, &[]);
        assert!(!out.status.success());
        assert_eq!(std::fs::read_to_string(h.join(".cursor/mcp.json")).unwrap(), "{ // comment");
    }

    #[test]
    fn claude_desktop_msix_folder_is_found() {
        let h = home("msix");
        let pkg = h.join("AppData/Local/Packages/Claude_abc/LocalCache/Roaming/Claude");
        std::fs::create_dir_all(&pkg).unwrap();
        // The MSIX folder is only read through LOCALAPPDATA, set for every platform here.
        assert!(run(&h, &["--client", "claude-desktop"]).status.success());
        assert!(json_of(&pkg.join("claude_desktop_config.json"))["mcpServers"]["solidcraft"].is_object());
    }

    /// #20877: a current Microsoft Store Claude Desktop reads its config from
    /// `%LOCALAPPDATA%\Claude-Data\claude_<package-id>`, not the package's redirected folder. Both
    /// get the entries, the other servers in the one it reads stay, and a folder that isn't one of
    /// Claude's is left alone.
    #[test]
    fn claude_desktop_msix_data_folder_is_found_beside_the_package_folder() {
        let h = home("msix-data");
        let pkg = h.join("AppData/Local/Packages/Claude_pzs8sxrjxfjjc/LocalCache/Roaming/Claude");
        let data = h.join("AppData/Local/Claude-Data/claude_pzs8sxrjxfjjc");
        let other = h.join("AppData/Local/Claude-Data/extensions");
        for dir in [&pkg, &data, &other] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(data.join("claude_desktop_config.json"), r#"{"mcpServers": {"mine": {"command": "mine"}}}"#).unwrap();
        let out = run(&h, &["--client", "claude-desktop", "--live"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let read = json_of(&data.join("claude_desktop_config.json"));
        assert!(read["mcpServers"]["solidcraft"].is_object() && read["mcpServers"]["solidcraft-live"].is_object(), "{read}");
        assert_eq!(read["mcpServers"]["mine"], serde_json::json!({"command": "mine"}));
        assert!(json_of(&pkg.join("claude_desktop_config.json"))["mcpServers"]["solidcraft"].is_object());
        assert!(!other.join("claude_desktop_config.json").exists());
        // The output names each file written, the one Claude reads among them.
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("Claude-Data"), "{said}");
    }
}

/// Scratch files belong to the CLI process; exercise real startup, requests and shutdown.
mod scratch_cleanup {
    use super::*;
    use std::path::{Path, PathBuf};

    fn command(case: &str) -> (PathBuf, Command) {
        let dir = std::env::temp_dir().join(format!("solidcraft-mcp-lifecycle-{case}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        // A server with `--allow-path` refuses short (8.3) names, as the temporary folder can have.
        let dir = solidcraft_engine::io::vfs::long_names(&dir);
        let command = plain_again(&dir);
        (dir, command)
    }

    /// Another server in the folder of a [`command`].
    fn plain_again(dir: &Path) -> Command {
        let mut command = crate::cli_support::command();
        command
            .args(["mcp", "--headless"])
            .env("TMPDIR", dir)
            .env("TMP", dir)
            .env("TEMP", dir)
            .env("SOLIDCRAFT_RECOVERY_DIR", dir.join("recovery"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn scratch_folders(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("solidcraft-mcp-"))
            .collect()
    }

    fn initialize() -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})
    }

    fn run(mut command: Command, request: Value) -> std::process::Output {
        let mut child = command.spawn().unwrap();
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        child.wait_with_output().unwrap()
    }

    #[test]
    fn eof_removes_only_the_process_scratch_folder() {
        let (dir, mut command) = command("eof");
        command.arg("--allow-path").arg(&dir);
        let unrelated = dir.join("solidcraft-mcp-unrelated");
        std::fs::create_dir(&unrelated).unwrap();
        let out = run(command, initialize());
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(reply.get("result").is_some(), "{reply}");
        assert_eq!(scratch_folders(&dir), vec![unrelated]);
        assert!(dir.join("recovery").is_dir(), "cleanup must leave the recovery folder alone");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A tool call's reply from `child`.
    fn asking(child: &mut std::process::Child) -> impl FnMut(&str, Value) -> Value {
        let mut input = child.stdin.take().unwrap();
        let mut replies = BufReader::new(child.stdout.take().unwrap());
        move |name, arguments| {
            let params = json!({"name": name, "arguments": arguments});
            writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})).unwrap();
            let mut line = String::new();
            replies.read_line(&mut line).unwrap();
            let mut reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"));
            assert!(reply["result"].is_object(), "{name}: {reply}");
            reply["result"].take()
        }
    }

    /// An agent may use every folder its user can: a new design is saved into a folder nobody
    /// named, and opened from there. `--allow-path` limits it to the folders named.
    #[test]
    fn a_headless_agent_saves_in_any_folder_unless_the_server_names_folders() {
        let (dir, mut plain) = command("any-folder");
        let (named, other) = (dir.join("named"), dir.join("Documents"));
        std::fs::create_dir(&named).unwrap();
        std::fs::create_dir(&other).unwrap();
        let file = other.join("part.sc");
        let save = json!({"command": "file.save", "params": {"path": file}});

        let mut limited = plain_again(&dir);
        let mut child = limited.arg("--allow-path").arg(&named).spawn().unwrap();
        let mut ask = asking(&mut child);
        let refused = ask("execute", save.clone());
        let text = refused.to_string();
        assert!(refused["isError"] == true && text.contains("outside the folders this agent may use"), "{refused}");
        assert!(text.contains("--allow-path DIR") && !file.exists(), "{refused}");
        let kept = ask("execute", json!({"command": "file.save", "params": {"path": named.join("part.sc")}}));
        assert!(kept["isError"] != true && named.join("part.sc").is_file(), "{kept}");
        drop(ask);
        let err = child.wait_with_output().unwrap().stderr;
        assert!(String::from_utf8_lossy(&err).contains("files limited to"), "{}", String::from_utf8_lossy(&err));

        let mut child = plain.spawn().unwrap();
        let mut ask = asking(&mut child);
        let saved = ask("execute", save);
        assert!(saved["isError"] != true && file.is_file(), "{saved}");
        let opened = ask("open", json!({"path": file}));
        assert_ne!(opened["isError"], true, "{opened}");
        // Neither needs a folder made at the start.
        let recovery = ask("execute", json!({"command": "doc.recovery_list", "params": {}}));
        assert_ne!(recovery["isError"], true, "{recovery}");
        drop(ask);
        let err = child.wait_with_output().unwrap().stderr;
        assert!(String::from_utf8_lossy(&err).contains("every folder you can"), "{}", String::from_utf8_lossy(&err));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Bridged, the app limits a request to the folders it carries: a plain server sends none.
    #[test]
    fn a_bridged_server_sends_folders_only_when_it_was_given_some() {
        for limited in [false, true] {
            let (dir, _) = command(if limited { "bridge-named" } else { "bridge-plain" });
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::fs::write(dir.join(format!("{port}.token")), "0123456789abcdef".repeat(4)).unwrap();
            let app = std::thread::spawn(move || {
                loop {
                    let (stream, _) = listener.accept().unwrap();
                    for line in BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok) {
                        let req: Value = serde_json::from_str(&line).unwrap();
                        writeln!(&stream, "{}", json!({"id": req["id"], "ok": true, "result": {}})).unwrap();
                        if req["method"] == "engine.execute" {
                            return req["params"].clone();
                        }
                    }
                }
            });
            let mut server = crate::cli_support::command();
            server.args(["mcp", "--connect", &format!("127.0.0.1:{port}")]).env("SOLIDCRAFT_CONTROL_DIR", &dir);
            server.env_remove("SOLIDCRAFT_CONTROL_TOKEN").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            if limited {
                server.arg("--allow-path").arg(&dir);
            }
            let mut child = server.spawn().unwrap();
            let mut ask = asking(&mut child);
            ask("execute", json!({"command": "file.save", "params": {"path": dir.join("part.sc")}}));
            let sent = app.join().unwrap();
            assert_eq!(sent["command"], "file.save", "{sent}");
            for key in ["allow_paths", "design_folders", "allow_open_design"] {
                assert!(limited && key == "allow_paths" || sent.get(key).is_none(), "{limited} {key}: {sent}");
            }
            assert_eq!(sent["allow_paths"].is_array(), limited, "{sent}");
            drop(ask);
            assert!(child.wait().unwrap().success());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Asking for a limit without naming a folder never starts a server without one.
    #[test]
    fn require_allow_path_without_a_folder_refuses_to_start() {
        let (dir, mut command) = command("require");
        let out = command.arg("--require-allow-path").stdin(Stdio::null()).output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("--require-allow-path needs at least one --allow-path DIR"), "{stderr}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn startup_error_removes_the_process_scratch_folder() {
        let (dir, mut command) = command("startup-error");
        let out = command.args(["--param-check", "invalid"]).stdin(Stdio::null()).output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(stderr.contains("--param-check wants off, warn or strict"), "{stderr}");
        assert!(scratch_folders(&dir).is_empty(), "startup error left a scratch folder in {dir:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shutdown_preserves_nonempty_scratch_folder() {
        let (dir, mut command) = command("nonempty");
        command.arg("--allow-path").arg(&dir);
        let mut child = command.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{}", initialize()).unwrap();
        let mut reply = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut reply).unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert!(reply.get("result").is_some(), "{reply}");
        let scratch = scratch_folders(&dir);
        assert_eq!(scratch.len(), 1);
        let saved = scratch[0].join("keep.txt");
        std::fs::write(&saved, "saved output").unwrap();
        drop(input);
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(std::fs::read_to_string(saved).unwrap(), "saved output");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A client on Windows stops its server by terminating it, so the server's own shutdown never
    /// runs: Windows removes the empty scratch folder as the process ends, where each such run
    /// used to leave one in the temporary folder. A file left in the folder keeps it.
    #[cfg(windows)]
    #[test]
    fn a_terminated_server_leaves_no_empty_scratch_folder() {
        for keep in [false, true] {
            let (dir, mut command) = command(if keep { "terminated-nonempty" } else { "terminated" });
            command.arg("--allow-path").arg(&dir);
            let mut child = command.spawn().unwrap();
            let mut input = child.stdin.take().unwrap();
            writeln!(input, "{}", initialize()).unwrap();
            let mut reply = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut reply).unwrap();
            let scratch = scratch_folders(&dir);
            assert_eq!(scratch.len(), 1, "the server made its scratch folder: {reply}");
            let saved = scratch[0].join("keep.txt");
            if keep {
                std::fs::write(&saved, "saved output").unwrap();
            }
            child.kill().unwrap();
            child.wait().unwrap();
            drop(input);
            if keep {
                assert_eq!(std::fs::read_to_string(&saved).unwrap(), "saved output");
            } else {
                // Another program looking at the folder (a virus scanner) as the server ends
                // keeps it listed until it lets go: a short while, not for good.
                for _ in 0..100 {
                    if scratch_folders(&dir).is_empty() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                assert!(scratch_folders(&dir).is_empty(), "a terminated server left {:?}", scratch_folders(&dir));
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// #42749: Windows 10 refuses to save a file straight in the scratch folder while the server
    /// holds it open to remove it. A call that names the folder, in its arguments or in the script
    /// file it runs, has it let go first. Asked by opening the folder without sharing deletion,
    /// which every Windows refuses while it is held; a newer Windows would save the file regardless.
    #[cfg(windows)]
    #[test]
    fn a_file_named_in_the_scratch_folder_is_saved_with_the_folder_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let held = |folder: &Path| {
            let opened =
                std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(folder);
            match opened {
                Ok(_) => false,
                Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => true,
                Err(e) => panic!("{}: {e}", folder.display()),
            }
        };
        for from_file in [false, true] {
            let (dir, mut command) = command(if from_file { "named-in-script" } else { "named" });
            let mut child = command.arg("--allow-path").arg(&dir).spawn().unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut replies = BufReader::new(child.stdout.take().unwrap());
            let mut ask = |request: Value| {
                writeln!(input, "{request}").unwrap();
                let mut reply = String::new();
                replies.read_line(&mut reply).unwrap();
                serde_json::from_str::<Value>(&reply).unwrap()
            };
            let call = |name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
            ask(initialize());
            let scratch = scratch_folders(&dir).pop().expect("the server made its scratch folder");
            let reply = ask(call("inspect_design", json!({})));
            assert_ne!(reply["result"]["isError"], true, "{reply}");
            assert!(held(&scratch), "a call that does not name the folder leaves it held");

            let saved = scratch.join("part.sc");
            let step = json!({"command": "file.save_as", "params": {"path": saved}});
            let reply = if from_file {
                let script = dir.join("steps.json");
                std::fs::write(&script, json!([step]).to_string()).unwrap();
                ask(call("batch", json!({"path": script})))
            } else {
                ask(call("execute", step))
            };
            assert_ne!(reply["result"]["isError"], true, "{reply}");
            assert!(!held(&scratch), "the folder is still held: {reply}");
            let left: Vec<_> = std::fs::read_dir(&scratch).unwrap().map(|e| e.unwrap().path()).collect();
            assert_eq!(left, [saved], "only the file asked for is there");
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(left[0].exists(), "the saved file outlives the server");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn failed_screenshot_scratch_folder_is_removed_without_a_path_scope() {
        let (dir, command) = command("screenshot");
        // A headless server cannot capture a window. The request still allocates a scratch
        // path before the backend refuses it, without relying on a GPU or installed renderer.
        let out = run(
            command,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "screenshot", "arguments": {"source": "window"}},
            }),
        );
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("the window gave no picture"), "{reply}");
        assert!(scratch_folders(&dir).is_empty(), "failed screenshot left a scratch folder in {dir:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
