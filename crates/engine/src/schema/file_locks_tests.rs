use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::design_lock::{self, Lock, ProcessState, STALE_SECS};
use solidcraft_io::vfs::{PathScope, scoped};

use super::{FileLocksParams, FileLocksResult};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, issues, output_schema_for};

/// A pid no process has: far above what any system hands out.
const NO_SUCH_PID: u32 = u32::MAX - 7;

/// A process that keeps running until the test ends, to stand for a lock's owner.
struct Sleeper(std::process::Child);

impl Sleeper {
    fn start() -> Sleeper {
        let mut command = if cfg!(windows) {
            let mut c = std::process::Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = std::process::Command::new("sleep");
            c.arg("30");
            c
        };
        command.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        Sleeper(command.spawn().unwrap())
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// What the system says about this process, as an app that wrote a lock for it would have.
    fn identity(&self) -> design_lock::ProcessIdentity {
        match design_lock::process_state(self.pid()) {
            ProcessState::Running(identity) => identity,
            other => panic!("the sleeper is not running: {other:?}"),
        }
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A fresh folder for one test's files.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-locks-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// A saved design file in `dir`, as small as one can be, by its path.
fn saved(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    let bytes = solidcraft_io::write_design(&solidcraft_doc::Document::new(name)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
    path.to_string_lossy().into_owned()
}

/// A lock of this computer and user, for a process no one has: stale because it is gone.
fn dead(now: u64) -> Lock {
    Lock { pid: NO_SUCH_PID, ..Lock::mine(now) }
}

fn put(dir: &Path, design: &str, lock: &Lock) {
    design_lock::write(&dir.join(design), lock).unwrap_or_else(|e| panic!("{e}"));
}

fn lock_file(dir: &Path, design: &str) -> PathBuf {
    design_lock::lock_path(&dir.join(design))
}

fn run(params: Value) -> Value {
    Session::default().execute("file.locks", &params).unwrap_or_else(|e| panic!("{params}: {e}"))
}

fn matches_schema(reply: &Value) {
    let schema = output_schema_for::<FileLocksResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), reply), "{reply} doesn't match {schema:?}");
}

/// The listing's entry for `design`.
fn entry<'a>(reply: &'a Value, design: &str) -> &'a Value {
    reply["locks"].as_array().and_then(|l| l.iter().find(|e| e["design"] == design)).unwrap_or_else(|| panic!("no lock for {design} in {reply}"))
}

fn designs(reply: &Value) -> Vec<&str> {
    reply["locks"].as_array().unwrap().iter().filter_map(|e| e["design"].as_str()).collect()
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<FileLocksParams>(), &["folder", "prune_stale"]);
    assert_eq!(input_schema_for::<FileLocksParams>().as_value()["required"], json!(["folder"]));
    assert!(issues("file.locks", &json!({"folder": "x", "prune_stale": true})).is_empty());
    assert_eq!(issues("file.locks", &json!({"folder": "x", "prune": true})).len(), 1);
}

/// The handler's own refusals, with the parameter check off and in strict.
#[test]
fn parameters_are_refused_in_the_handlers_words() {
    let dir = folder("params");
    let at = dir.to_string_lossy().into_owned();
    let mut s = Session { param_check: ParamCheck::Off, ..Session::default() };
    for p in [json!({}), json!({"folder": null}), json!({"folder": 5}), json!({"folder": ""}), json!({"folder": "  "}), json!({"folder": "a\0b"})] {
        let e = s.execute("file.locks", &p).unwrap_err().to_string();
        assert!(e.contains("A valid folder is required"), "{p}: {e}");
    }
    for value in [json!("true"), json!(1), json!([]), json!({})] {
        let e = s.execute("file.locks", &json!({"folder": at, "prune_stale": value})).unwrap_err().to_string();
        assert!(e.contains("`prune_stale` must be true or false"), "{value}: {e}");
    }
    // A folder that is not there, or is a file, is an error and not an empty listing.
    let missing = dir.join("missing").to_string_lossy().into_owned();
    assert!(s.execute("file.locks", &json!({"folder": missing})).is_err());
    let file = saved(&dir, "Part.sc");
    assert!(s.execute("file.locks", &json!({"folder": file})).is_err());
    // null is "not given", as for any optional key.
    assert!(s.execute("file.locks", &json!({"folder": at, "prune_stale": null})).is_ok());
    // Strict refuses what the handler refuses, in the same words, and a key it does not take.
    assert_strict_keeps_todays_errors(&[
        ("file.locks", json!({})),
        ("file.locks", json!({"folder": null})),
        ("file.locks", json!({"folder": 5})),
        ("file.locks", json!({"folder": []})),
        ("file.locks", json!({"folder": ""})),
        ("file.locks", json!({"folder": "  "})),
        ("file.locks", json!({"folder": "a\0b"})),
        ("file.locks", json!({"folder": "x".repeat(4096)})),
        ("file.locks", json!({"folder": at, "prune_stale": "true"})),
        ("file.locks", json!({"folder": at, "prune_stale": 1})),
        ("file.locks", json!({"folder": at, "prune_stale": []})),
        ("file.locks", json!({"folder": missing})),
        ("file.locks", json!({"folder": file})),
    ]);
    let mut strict = Session { param_check: ParamCheck::Strict, ..Session::default() };
    assert!(strict.execute("file.locks", &json!({"folder": at, "prune": true})).is_err());
    assert!(strict.execute("file.locks", &json!({"folder": at, "prune_stale": null})).is_ok());
    assert!(strict.execute("file.locks", &json!({"folder": at})).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_folder_lists_nothing_and_a_misspelt_key_is_warned_about() {
    let dir = folder("empty");
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let reply = s.execute("file.locks", &json!({"folder": dir.to_string_lossy(), "prune_stales": true})).unwrap();
    matches_schema(&reply);
    assert_eq!(reply["locks"], json!([]));
    assert!(reply.get("pruned").is_none() && reply.get("truncated").is_none(), "{reply}");
    assert!(reply["param_warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("prune_stales")))), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each lock is told live, stale (with why) or unknown, with its owner; nothing is deleted
/// unless asked to.
#[test]
fn the_listing_tells_live_stale_and_unknown_locks_apart() {
    let dir = folder("list");
    let now = design_lock::now_secs();
    let sleeper = Sleeper::start();
    let running = sleeper.identity();

    put(&dir, "Mine.sc", &Lock::mine(now));
    put(&dir, "Dead.sc", &dead(now));
    put(&dir, "Expired.sc", &Lock { refreshed: now - STALE_SECS - 10, ..dead(now - 1000) });
    put(&dir, "Elsewhere.sc", &Lock { host: "WORKSHOP-PC".into(), ..dead(now) });
    // The owner's pid runs again, as another program.
    put(
        &dir,
        "Recycled.sc",
        &Lock { pid: sleeper.pid(), process_started: None, process_exe: Some("not-this-program.exe".into()), ..Lock::mine(now) },
    );
    // The same process still runs: with its identity, and as an older version wrote it.
    put(&dir, "Running.sc", &Lock { pid: sleeper.pid(), process_started: running.started, process_exe: running.exe.clone(), ..Lock::mine(now) });
    put(&dir, "Older.sc", &Lock { pid: sleeper.pid(), process_started: None, process_exe: None, ..Lock::mine(now) });
    std::fs::write(lock_file(&dir, "Broken.sc"), b"{ not a lock").unwrap();
    // Not locks: a design, another file, and a lock one folder down.
    saved(&dir, "Mine.sc");
    std::fs::write(dir.join("notes.lock"), b"x").unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    put(&dir.join("sub"), "Deep.sc", &dead(now));

    let reply = run(json!({"folder": dir.to_string_lossy()}));
    matches_schema(&reply);
    assert_eq!(designs(&reply), ["Broken.sc", "Dead.sc", "Elsewhere.sc", "Expired.sc", "Mine.sc", "Older.sc", "Recycled.sc", "Running.sc"]);
    assert!(reply.get("pruned").is_none() && reply.get("truncated").is_none(), "{reply}");

    let status = |design: &str| {
        let e = entry(&reply, design);
        (e["status"].as_str().unwrap().to_string(), e.get("reason").and_then(Value::as_str).map(String::from))
    };
    assert_eq!(status("Mine.sc"), ("live".into(), None));
    assert_eq!(status("Running.sc"), ("live".into(), None));
    assert_eq!(status("Older.sc"), ("live".into(), None));
    assert_eq!(status("Dead.sc"), ("stale".into(), Some("dead_process".into())));
    assert_eq!(status("Expired.sc"), ("stale".into(), Some("expired".into())));
    assert_eq!(status("Recycled.sc"), ("stale".into(), Some("recycled_pid".into())));
    assert_eq!(status("Elsewhere.sc"), ("unknown".into(), None));
    assert_eq!(status("Broken.sc"), ("unknown".into(), None));
    assert!(entry(&reply, "Elsewhere.sc")["note"].as_str().is_some_and(|n| n.contains("another computer")), "{reply}");
    assert!(entry(&reply, "Broken.sc")["note"].as_str().is_some_and(|n| n.contains("not a readable lock")), "{reply}");
    assert!(entry(&reply, "Broken.sc").get("owner").is_none());

    let owner = &entry(&reply, "Dead.sc")["owner"];
    assert_eq!(owner["pid"], json!(NO_SUCH_PID));
    assert_eq!(
        (owner["host"].as_str(), owner["refreshed"].as_u64(), owner["opened"].as_u64()),
        (Some(design_lock::host_name().as_str()), Some(now), Some(now))
    );
    assert!(owner["exe"].is_string() && owner["app"].is_string(), "{owner}");
    assert_eq!(entry(&reply, "Running.sc")["owner"]["exe"], json!(running.exe));
    assert!(entry(&reply, "Older.sc")["owner"].get("exe").is_none(), "an older lock has no program name");
    assert_eq!(entry(&reply, "Mine.sc")["path"], json!(lock_file(&dir, "Mine.sc").to_string_lossy()));
    // Asking only looks: every lock file is still there, and no entry says it was deleted.
    assert!(designs(&reply).iter().all(|d| lock_file(&dir, d).exists()));
    assert!(reply["locks"].as_array().unwrap().iter().all(|e| e.get("pruned").is_none()), "{reply}");
    // The same with the switch said out loud as false.
    assert_eq!(run(json!({"folder": dir.to_string_lossy(), "prune_stale": false})), reply);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `prune_stale: true` deletes stale locks and nothing else: not a live lock, not one that can't
/// be judged, not a file that is no lock, not a lock in a subfolder.
#[test]
fn pruning_deletes_stale_locks_only() {
    let dir = folder("prune");
    let now = design_lock::now_secs();
    let sleeper = Sleeper::start();
    let running = sleeper.identity();

    put(&dir, "Mine.sc", &Lock::mine(now));
    put(&dir, "Running.sc", &Lock { pid: sleeper.pid(), process_started: running.started, process_exe: running.exe.clone(), ..Lock::mine(now) });
    put(&dir, "Older.sc", &Lock { pid: sleeper.pid(), process_started: None, process_exe: None, ..Lock::mine(now) });
    // Not refreshed in time, but its process is positively the one still running: live.
    put(
        &dir,
        "Late.sc",
        &Lock {
            pid: sleeper.pid(),
            refreshed: now - STALE_SECS - 10,
            process_started: running.started,
            process_exe: running.exe.clone(),
            ..Lock::mine(now - 1000)
        },
    );
    put(&dir, "Elsewhere.sc", &Lock { host: "WORKSHOP-PC".into(), ..dead(now) });
    put(&dir, "OtherUser.sc", &Lock { user: "someone-else-entirely".into(), ..dead(now) });
    std::fs::write(lock_file(&dir, "Broken.sc"), b"{ not a lock").unwrap();
    put(&dir, "Dead.sc", &dead(now));
    put(&dir, "Expired.sc", &Lock { refreshed: now - STALE_SECS - 10, ..dead(now) });
    put(&dir, "Ahead.sc", &Lock { refreshed: now + STALE_SECS + 600, ..dead(now) });
    put(
        &dir,
        "Recycled.sc",
        &Lock { pid: sleeper.pid(), process_started: None, process_exe: Some("not-this-program.exe".into()), ..Lock::mine(now) },
    );
    let design = saved(&dir, "Dead.sc");
    std::fs::write(dir.join("notes.lock"), b"x").unwrap();
    std::fs::create_dir(dir.join("sub")).unwrap();
    put(&dir.join("sub"), "Deep.sc", &dead(now));

    let reply = run(json!({"folder": dir.to_string_lossy(), "prune_stale": true}));
    matches_schema(&reply);
    assert_eq!(reply["pruned"], json!(4), "{reply}");
    for gone in ["Dead.sc", "Expired.sc", "Ahead.sc", "Recycled.sc"] {
        let e = entry(&reply, gone);
        assert_eq!((e["status"].as_str(), e["pruned"].as_bool()), (Some("stale"), Some(true)), "{e}");
        assert!(!lock_file(&dir, gone).exists(), "{gone} was deleted");
    }
    for kept in ["Mine.sc", "Running.sc", "Older.sc", "Late.sc", "Elsewhere.sc", "OtherUser.sc", "Broken.sc"] {
        let e = entry(&reply, kept);
        assert!(e.get("pruned").is_none() && e.get("prune_error").is_none(), "{e}");
        assert!(lock_file(&dir, kept).exists(), "{kept} stays");
    }
    assert_eq!(entry(&reply, "Mine.sc")["status"], json!("live"));
    assert_eq!(entry(&reply, "Running.sc")["status"], json!("live"));
    assert_eq!(entry(&reply, "Older.sc")["status"], json!("live"));
    assert_eq!(entry(&reply, "Late.sc")["status"], json!("live"));
    assert_eq!(entry(&reply, "Elsewhere.sc")["status"], json!("unknown"));
    assert_eq!(entry(&reply, "OtherUser.sc")["status"], json!("unknown"));
    // Other files are untouched: the design, a file named like no lock, a lock in a subfolder.
    assert!(Path::new(&design).exists() && dir.join("notes.lock").exists() && lock_file(&dir.join("sub"), "Deep.sc").exists());
    // This process's own lock is still its own after the sweep.
    assert!(design_lock::read(&dir.join("Mine.sc")).is_some_and(|l| l.is_mine()));

    // A second sweep finds nothing left to delete.
    let again = run(json!({"folder": dir.to_string_lossy(), "prune_stale": true}));
    assert_eq!(again["pruned"], json!(0), "{again}");
    assert!(again["locks"].as_array().unwrap().iter().all(|e| e["status"] != "stale"), "{again}");
    assert_eq!(designs(&again).len(), 7);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The caller's folder scope applies to the folder, and hidden files (as every lock file is)
/// are out of reach of a scope that keeps them out: listed, not deleted.
#[test]
fn the_folder_scope_is_respected() {
    let dir = folder("scope");
    let now = design_lock::now_secs();
    put(&dir, "Dead.sc", &dead(now));
    let params = json!({"folder": dir.to_string_lossy(), "prune_stale": true});
    let call = |scope: Option<PathScope>| scoped(scope, || Session::default().execute("file.locks", &params));

    // Outside the folders the caller may use: refused, and nothing is read or deleted.
    let e = call(Some(PathScope::default())).unwrap_err().to_string();
    assert!(e.contains("outside the folders"), "{e}");
    assert!(lock_file(&dir, "Dead.sc").exists());

    // Hidden entries out of reach: the lock is listed, and not deleted.
    let reply = call(Some(PathScope::new([dir.clone()]).without_hidden())).unwrap();
    matches_schema(&reply);
    let e = entry(&reply, "Dead.sc");
    assert_eq!(e["status"], json!("stale"));
    assert!(e.get("pruned").is_none() && e["prune_error"].as_str().is_some_and(|m| m.contains("outside the folders")), "{e}");
    assert_eq!(reply["pruned"], json!(0));
    assert!(lock_file(&dir, "Dead.sc").exists());

    // The folder in reach, hidden entries too: deleted.
    let reply = call(Some(PathScope::new([dir.clone()]))).unwrap();
    assert_eq!(reply["pruned"], json!(1), "{reply}");
    assert!(!lock_file(&dir, "Dead.sc").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

fn warnings(reply: &Value) -> Vec<&str> {
    reply["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

/// Opening a design with a stale lock beside it says so, and clears the lock; a live one is
/// never touched, and is reported as before.
#[test]
fn opening_a_design_clears_a_stale_lock_and_says_so() {
    let dir = folder("open");
    let now = design_lock::now_secs();
    let sleeper = Sleeper::start();
    let open = |design: &str, extra: Value| {
        let mut params = json!({"path": dir.join(design).to_string_lossy()});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        Session::default().execute("doc.open", &params).unwrap_or_else(|e| panic!("{params}: {e}"))
    };
    for name in ["Dead.sc", "Expired.sc", "Recycled.sc", "Mine.sc", "Away.sc", "Quiet.sc"] {
        saved(&dir, name);
    }

    // A dead process.
    put(&dir, "Dead.sc", &dead(now));
    let reply = open("Dead.sc", json!({}));
    let said = warnings(&reply);
    assert!(
        said.len() == 1 && said[0].contains("stale lock") && said[0].contains("no longer running") && said[0].ends_with("it was removed"),
        "{said:?}"
    );
    assert!(said[0].contains(&format!("pid {NO_SUCH_PID}")), "{said:?}");
    assert!(!lock_file(&dir, "Dead.sc").exists());
    assert!(reply.get("open_elsewhere").is_none(), "{reply}");

    // Not refreshed for too long, even when it says another computer wrote it.
    put(&dir, "Expired.sc", &Lock { host: "WORKSHOP-PC".into(), refreshed: now - STALE_SECS - 10, ..dead(now) });
    let reply = open("Expired.sc", json!({}));
    assert!(warnings(&reply).iter().any(|w| w.contains("not refreshed for too long") && w.contains("WORKSHOP-PC")), "{reply}");
    assert!(!lock_file(&dir, "Expired.sc").exists());

    // The pid runs again as another program.
    put(
        &dir,
        "Recycled.sc",
        &Lock { pid: sleeper.pid(), process_started: None, process_exe: Some("not-this-program.exe".into()), ..Lock::mine(now) },
    );
    let reply = open("Recycled.sc", json!({}));
    assert!(warnings(&reply).iter().any(|w| w.contains("now belongs to another program") && w.ends_with("it was removed")), "{reply}");
    assert!(!lock_file(&dir, "Recycled.sc").exists());

    // Read-only: said, and left in place.
    put(&dir, "Dead.sc", &dead(now));
    let reply = open("Dead.sc", json!({"read_only": true}));
    assert!(warnings(&reply).iter().any(|w| w.contains("stale lock") && w.contains("left in place")), "{reply}");
    assert!(lock_file(&dir, "Dead.sc").exists());

    // A scope that keeps hidden files out of reach: said, and not removed.
    let reply = scoped(Some(PathScope::new([dir.clone()]).without_hidden()), || {
        Session::default().execute("doc.open", &json!({"path": dir.join("Dead.sc").to_string_lossy()})).unwrap()
    });
    assert!(warnings(&reply).iter().any(|w| w.contains("stale lock") && w.contains("it was not removed")), "{reply}");
    assert!(lock_file(&dir, "Dead.sc").exists());

    // Live locks are never removed: this app's own, and another computer's fresh one (the design
    // is reported as open elsewhere, as before).
    put(&dir, "Mine.sc", &Lock::mine(now));
    let reply = open("Mine.sc", json!({}));
    assert!(reply.get("warnings").is_none() && reply.get("open_elsewhere").is_none(), "{reply}");
    assert!(lock_file(&dir, "Mine.sc").exists());
    put(&dir, "Away.sc", &Lock { host: "WORKSHOP-PC".into(), ..dead(now) });
    let reply = open("Away.sc", json!({}));
    assert!(reply.get("warnings").is_none(), "{reply}");
    assert_eq!(reply["open_elsewhere"]["host"], json!("WORKSHOP-PC"));
    assert!(lock_file(&dir, "Away.sc").exists());

    // No lock: nothing to say.
    let reply = open("Quiet.sc", json!({}));
    assert!(reply.get("warnings").is_none(), "{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}
