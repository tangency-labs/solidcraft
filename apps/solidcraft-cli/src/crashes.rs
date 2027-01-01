//! `solidcraft-cli crashes`: the crash reports the desktop app wrote on this computer
//! (docs/crash-reports.md): list them, show one, replay one, delete them.

use std::sync::Mutex;

use serde_json::{Value, json};
use solidcraft_engine::crash;

/// The command's usage, from the same lines the top-level usage lists.
fn usage() -> String {
    crate::command_usage("crashes", &[])
}

pub fn run(args: &[String]) -> Result<(), String> {
    let dir = crash::default_dir().ok_or("no crash folder on this system")?;
    let id = || args.get(1).map(String::as_str).ok_or_else(usage);
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let reports = crash::list(&dir);
            if args.iter().any(|a| a == "--json") {
                crate::print_line(&super::pretty(&json!({ "dir": dir.to_string_lossy(), "reports": reports })))?;
                return Ok(());
            }
            crate::print_line(&format!("crash reports in {}", dir.display()))?;
            if reports.is_empty() {
                crate::print_line("  (none)")?;
            }
            for r in reports {
                let times = if r.count > 1 { format!(" ×{}", r.count) } else { String::new() };
                let cmd = r.command.map(|c| format!(" in {c}")).unwrap_or_default();
                let replay = if r.replayable { "  [replayable]" } else { "" };
                crate::print_line(&format!("  {}  {}{times}{cmd}  v{}{replay}\n      {}", r.id, r.kind, r.version, r.message))?;
            }
            Ok(())
        }
        Some("show") => {
            crate::print_line(&super::pretty(&crash::read(&dir, id()?)?))?;
            Ok(())
        }
        Some("replay") => replay(&crash::read(&dir, id()?)?),
        Some("dir") => {
            crate::print_line(&dir.display().to_string())?;
            Ok(())
        }
        Some("clear") => {
            crate::print_line(&format!("deleted {} report(s)", crash::clear(&dir, args.get(1).map(String::as_str))))?;
            Ok(())
        }
        _ => Err(usage()),
    }
}

/// Panics seen while replaying: (location, message).
static PANICS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Run a report's commands on its design and say whether the crash happens again.
fn replay(report: &Value) -> Result<(), String> {
    let id = report["id"].as_str().unwrap_or_default();
    let replay_path = report["replay_path"].as_str().ok_or_else(|| format!("report {id} cannot be replayed (see its notes)"))?;
    let script = super::read_json(replay_path)?;
    let commands = script["commands"].as_array().cloned().unwrap_or_default();
    let mut s = match report["design_path"].as_str() {
        Some(d) => super::load(d)?,
        None => solidcraft_engine::Session::default(),
    };
    crash::replay_on_its_kernel(&mut s, report)?;
    // The ids the session drew from there, so the commands give the same objects the same ids.
    if let Some(seed) = script["ids"].as_u64() {
        s.seed_ids(seed);
    }
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map_or_else(|| "(unknown)".to_string(), |l| format!("{}:{}", l.file(), l.line()));
        let msg = info.payload_as_str().unwrap_or("(not a text message)").to_string();
        if let Ok(mut p) = PANICS.lock() {
            p.push((loc, msg));
        }
    }));
    if report["kind"] == "unclean_exit" {
        crate::print_line("this crash ended the app without a report: if this process ends abruptly, it reproduced")?;
    }
    crate::print_line(&format!(
        "replaying {} command(s) on {}",
        commands.len(),
        report["design_path"].as_str().map_or_else(|| "a new design".to_string(), |d| d.to_string())
    ))?;
    for (i, c) in commands.iter().enumerate() {
        let cmd = c["command"].as_str().unwrap_or_default();
        let r = solidcraft_engine::step_params(c).and_then(|p| s.execute(cmd, &p));
        match r {
            Ok(_) => crate::print_line(&format!("  {:>3}. {cmd}: ok", i + 1))?,
            Err(e) => crate::print_line(&format!("  {:>3}. {cmd}: {e}", i + 1))?,
        }
    }
    let _ = std::panic::take_hook();
    let seen = PANICS.lock().map(|p| p.clone()).unwrap_or_default();
    let want = report["signature"].as_str().unwrap_or_default();
    let same = seen.iter().any(|(l, m)| format!("{:016x}", crash::signature(l, m)) == want);
    if same {
        crate::print_line(&format!(
            "reproduced: the same internal error ({}) at {}",
            report["message"].as_str().unwrap_or_default(),
            report["location"].as_str().unwrap_or_default()
        ))?;
    } else if let Some((l, m)) = seen.first() {
        crate::print_line(&format!("an internal error happened, but not the reported one: {m} at {l}"))?;
        crate::print_line(&format!(
            "(the report says: {} at {})",
            report["message"].as_str().unwrap_or_default(),
            report["location"].as_str().unwrap_or_default()
        ))?;
    } else {
        crate::print_line("did not reproduce: no internal error (fixed, or it depends on something the replay does not have)")?;
    }
    Ok(())
}
