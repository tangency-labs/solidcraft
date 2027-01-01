//! An explicit help request prints usage to stdout and succeeds; an unknown command still fails.

use std::process::Stdio;
use std::time::{Duration, Instant};

/// Every command the CLI takes, with the name its own usage names: `inspect` is `eval`, and
/// `licenses` is `licences`.
const COMMANDS: &[(&str, &str)] = &[
    ("skill", "skill"),
    ("run", "run"),
    ("eval", "eval"),
    ("inspect", "eval"),
    ("check", "check"),
    ("script", "script"),
    ("textconv", "textconv"),
    ("compare", "compare"),
    ("export-snapshot", "export-snapshot"),
    ("bench-open", "bench-open"),
    ("bench-agent", "bench-agent"),
    ("snapshot", "snapshot"),
    ("thumbnail", "thumbnail"),
    ("render", "render"),
    ("exec", "exec"),
    ("commands", "commands"),
    ("recipe", "recipe"),
    ("oracle", "oracle"),
    ("fuzz", "fuzz"),
    ("fuzz-one", "fuzz-one"),
    ("mcp", "mcp"),
    ("plugin", "plugin"),
    ("crashes", "crashes"),
    ("licences", "licences"),
    ("licenses", "licences"),
    ("gpu", "gpu"),
    ("icon", "icon"),
    ("bench-edit", "bench-edit"),
    ("save-stress", "save-stress"),
];

/// The commands the usage lists: the aliases answer to another command's name.
const LISTED: &[&str] = &[
    "skill",
    "run",
    "eval",
    "check",
    "script",
    "textconv",
    "compare",
    "export-snapshot",
    "bench-open",
    "bench-agent",
    "snapshot",
    "thumbnail",
    "render",
    "exec",
    "commands",
    "recipe",
    "oracle",
    "fuzz",
    "mcp",
    "plugin",
    "crashes",
    "licences",
    "gpu",
    "icon",
];

/// The command names a text mentions after `solidcraft-cli `, each one only once.
fn mentioned(text: &str) -> Vec<&str> {
    let mut names: Vec<&str> = text.split("solidcraft-cli ").skip(1).filter_map(|rest| rest.split_whitespace().next()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// How long `fuzz` may run before it counts as a fuzz run, which goes on for minutes. Usage or
/// a refusal takes well under a second alone, but the whole test suite on all cores can hold a
/// freshly built binary's start for tens of seconds.
const FUZZ_RUN: Duration = Duration::from_secs(120);

/// Runs the binary and waits at most `limit` for it to finish. `None` means it was still
/// running and was killed: the fuzz run `fuzz --help` used to start goes on for minutes.
fn run_within(limit: Duration, args: &[&str]) -> Option<(Option<i32>, String, String)> {
    let mut child = crate::cli_support::command().args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let started = Instant::now();
    loop {
        match child.try_wait().unwrap() {
            Some(status) => {
                let out = child.wait_with_output().unwrap();
                return Some((status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()));
            }
            None if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }
}

#[test]
fn help_prints_usage_and_succeeds() {
    let args = ["--help", "-h", "help"];
    crate::cli_support::run_parallel(args.len(), |i| {
        let arg = args[i];
        let output = crate::cli_support::command().arg(arg).output().unwrap();
        assert!(output.status.success(), "{arg}: {}", String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.starts_with("usage:"), "{arg}: {stdout}");
        assert!(stdout.contains("solidcraft-cli run"), "{arg}: {stdout}");
        assert!(output.stderr.is_empty(), "{arg}: {}", String::from_utf8_lossy(&output.stderr));
    });
}

#[test]
fn unknown_command_still_fails_with_usage() {
    let output = crate::cli_support::command().arg("--not-a-command").output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("error: usage:"));
}

#[test]
fn every_command_prints_its_own_usage() {
    let flags = ["--help", "-h"];
    crate::cli_support::run_parallel(COMMANDS.len() * flags.len(), |idx| {
        let (cmd, named) = COMMANDS[idx / flags.len()];
        let flag = flags[idx % flags.len()];
        let output = crate::cli_support::command().args([cmd, flag]).output().unwrap();
        assert!(output.status.success(), "{cmd} {flag}: {}", String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.starts_with("usage:"), "{cmd} {flag}: {stdout}");
        assert_eq!(mentioned(&stdout), vec![named], "{cmd} {flag} printed another command's usage: {stdout}");
        assert!(output.stderr.is_empty(), "{cmd} {flag}: {}", String::from_utf8_lossy(&output.stderr));
    });
}

#[test]
fn the_top_level_usage_still_lists_every_command() {
    let output = crate::cli_support::command().arg("--help").output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    for cmd in LISTED {
        assert!(stdout.contains(&format!("solidcraft-cli {cmd}")), "{cmd}: {stdout}");
    }
}

/// `skill` (#26027): an agent that reads the usage from the top meets the guides first, and can
/// print each one without an MCP session.
#[test]
fn skill_prints_the_built_in_guides_and_the_usage_names_it_first() {
    let run = |args: &[&str]| {
        let output = crate::cli_support::command().args(args).output().unwrap();
        (output.status.success(), String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let calls: [&[&str]; 8] = [
        &["--help"],
        &["skill"],
        &["skill", "solidcraft-modeling"],
        &["skill", "solidcraft-modeling", "reference.md"],
        &["skill", "no-such-guide"],
        &["skill", "solidcraft-modeling", "../SKILL.md"],
        &["skill", "solidcraft-modeling", "reference.md", "more"],
        &["skill", "--all"],
    ];
    let results = crate::cli_support::run_parallel(calls.len(), |i| run(calls[i]));
    let (ok, usage, _) = &results[0];
    assert!(*ok);
    assert!(usage.starts_with("usage:\n  solidcraft-cli skill "), "{usage}");

    let (ok, list, stderr) = &results[1];
    assert!(*ok, "{stderr}");
    for (name, files) in solidcraft_mcp::skills() {
        assert!(list.contains(&format!("\n{name}\n")), "{name}: {list}");
        assert!(list.contains(&format!("  files: {}\n", files.join(", "))), "{name}: {list}");
    }
    assert!(list.contains("\nsolidcraft-modeling\n  Use when building a new part"), "{list}");

    let (ok, guide, stderr) = &results[2];
    assert!(*ok, "{stderr}");
    assert_eq!(guide.as_str(), solidcraft_mcp::skill_file("solidcraft-modeling", "SKILL.md").unwrap());
    let (ok, reference, stderr) = &results[3];
    assert!(*ok, "{stderr}");
    assert_eq!(reference.as_str(), solidcraft_mcp::skill_file("solidcraft-modeling", "reference.md").unwrap());

    for (idx, said) in [
        (4, "Available skills: solidcraft-checking"),
        (5, "Available files: SKILL.md, reference.md"),
        (6, "at most"),
        (7, "skill doesn't take --all"),
    ] {
        let (ok, stdout, stderr) = &results[idx];
        assert!(!*ok, "{:?} succeeded", calls[idx]);
        assert!(stdout.is_empty(), "{:?}: {stdout}", calls[idx]);
        assert!(stderr.contains(said), "{:?}: {stderr}", calls[idx]);
    }
}

#[test]
fn fuzz_help_does_not_start_a_fuzz_run() {
    let Some((code, stdout, stderr)) = run_within(FUZZ_RUN, &["fuzz", "--help"]) else {
        panic!("`fuzz --help` kept running: it started a fuzz run instead of printing the usage");
    };
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.starts_with("usage:"), "{stdout}");
    assert_eq!(mentioned(&stdout), vec!["fuzz"], "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn fuzz_refuses_an_argument_it_does_not_take() {
    let args = ["--not-a-flag", "stray"];
    crate::cli_support::run_parallel(args.len(), |i| {
        let arg = args[i];
        let Some((code, _stdout, stderr)) = run_within(FUZZ_RUN, &["fuzz", arg]) else {
            panic!("`fuzz {arg}` kept running: it started a fuzz run instead of refusing the argument");
        };
        assert_ne!(code, Some(0), "`fuzz {arg}` succeeded");
        assert!(stderr.contains(arg), "`fuzz {arg}`: {stderr}");
    });
}

#[test]
fn render_help_keeps_the_registered_gpu_request_controls() {
    let cases: [&[&str]; 2] = [&["--help"], &["render", "--help"]];
    crate::cli_support::run_parallel(cases.len(), |i| {
        let args = cases[i];
        let output = crate::cli_support::command().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(output.stderr.is_empty());
        let stdout = String::from_utf8_lossy(&output.stdout);
        for flag in [
            "--progressive",
            "--samples",
            "--max-depth",
            "--seed",
            "--exposure",
            "--lighting",
            "--environment",
            "--tone-map",
            "--legacy-memory-admission",
        ] {
            assert!(stdout.contains(flag), "{args:?} lost {flag}: {stdout}");
        }
    });
}

/// `--max-file-size` (#4086), with any command: the usage names it, a bad size stops the run
/// with the reason, and a design over the default limit opens once the flag raises it.
#[test]
fn max_file_size_raises_the_limit_and_refuses_bad_sizes() {
    // A sparse design file just over the default 256 MB: refused unread, then read with the flag
    // (and refused for what it holds, which is no design).
    let dir = std::env::temp_dir().join(format!("solidcraft-cli-4086-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.solidcraft");
    std::fs::File::create(&path).unwrap().set_len((256 << 20) + 1).unwrap();
    let path = path.to_string_lossy().to_string();

    crate::cli_support::run_parallel(7, |i| match i {
        0 => {
            let output = crate::cli_support::command().arg("--help").output().unwrap();
            assert!(String::from_utf8_lossy(&output.stdout).contains("--max-file-size"));
        }
        1..=3 => {
            let size = ["17GB", "2", "lots"][i - 1];
            let output = crate::cli_support::command().args(["--max-file-size", size, "exec", "file.new"]).output().unwrap();
            assert!(!output.status.success(), "{size} was accepted");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.starts_with("error: --max-file-size"), "{size}: {stderr}");
        }
        4 => {
            let output = crate::cli_support::command().args(["exec", "file.new", "--max-file-size=2GB"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        }
        5 => {
            let output = crate::cli_support::command().args(["eval", &path]).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success() && stderr.contains("too large") && stderr.contains("--max-file-size"), "{stderr}");
        }
        _ => {
            let output = crate::cli_support::command().args(["--max-file-size", "1GB", "eval", &path]).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success() && !stderr.contains("too large"), "{stderr}");
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// #10111: a line for a stderr whose reader has gone (the pipe closed before it, as an agent may
/// leave the MCP server's, and the app that one starts) is dropped, and the command ends as it
/// would with stderr open: here a script that isn't there fails with 1, where `eprintln!`
/// panicked with "failed printing to stderr" (101).
#[test]
fn a_closed_stderr_does_not_stop_the_cli() {
    crate::cli_support::run_parallel(5, |_| {
        let mut child =
            crate::cli_support::command().args(["run", "no-such-script.json"]).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        drop(child.stderr.take());
        assert_eq!(child.wait().unwrap().code(), Some(1));
    });
}
