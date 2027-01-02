//! `cargo xtask ui-text-ids [--base REF]`: new code reads interface text by a checked id,
//! `tr!("ui.x")` (or `tr_by_id(id)` for an id built at run time), never by a string key.
//!
//! #20255 made `tr!` the way to read a message and took the string-key `tr("ui.x")` and
//! `app.tr("ui.x")` away. Branches written before it still use them, and the key form still
//! compiles (`solidcraft_ui_text::Key`) so that those branches build once they take in `main`.
//! This check keeps the old form out of new code. It counts the string-key calls in each Rust
//! file (`tr("…")`, `tr(&…)`, `.tr("…")`, a path's `::tr("…")`) and fails when a file has more than
//! it had at the base, so it judges only what a change adds and never the calls already there.
//! The base is the one `app-geometry` uses: `git merge-base HEAD REF` with `--base REF`, else
//! `git merge-base HEAD origin/main`, else `HEAD~1` (a pull request's or merge group's merge).
//!
//! `--add-imports` helps such a branch build after it takes in `main`: #20255 also removed the
//! `use solidcraft_ui_text::tr;` (and `format as trf`) lines of the files it rewrote, so a file the
//! branch changed can call `tr("…")` with no `tr` in scope. It adds those `use` lines to each Rust
//! file the branch changed since the base that calls the function without one; `cargo fmt`
//! merges them. It changes no call.
//!
//! A branch started before #20255 merged is only warned, so it keeps landing: on a pull request,
//! one opened before then (`created_at` in the event GitHub gives the job); locally, a branch
//! whose first commit was written before then. Merge groups and pushes to `main` warn too: their
//! pull requests were judged already.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

/// When #20255 merged (UTC): a branch started before it was written with string keys.
const TYPED_SINCE: &str = "2026-11-29T13:03:19Z";

/// The trees whose Rust is read. The text crates themselves are left out: they define `tr`.
const ROOTS: &[&str] = &["apps", "crates"];
const SKIPPED: &[&str] = &["crates/ui-text/", "crates/ui-text-macros/"];

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let (add_imports, args): (bool, Vec<&str>) = (args.contains(&"--add-imports"), args.iter().copied().filter(|a| *a != "--add-imports").collect());
    let base_ref = match args[..] {
        [] => None,
        ["--base", r] => Some(r),
        _ => return Err(format!("ui-text-ids: unknown arguments {args:?}; usage: cargo xtask ui-text-ids [--add-imports] [--base REF]")),
    };
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").arg("-C").arg(root).args(args).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_owned()).filter(|s| !s.is_empty())
    };
    let base = match base_ref {
        Some(r) => git(&["merge-base", "HEAD", r]).ok_or_else(|| format!("ui-text-ids: `git merge-base HEAD {r}` found no merge base"))?,
        None => match git(&["merge-base", "HEAD", "origin/main"]).or_else(|| git(&["rev-parse", "--verify", "-q", "HEAD~1^{commit}"])) {
            Some(rev) => rev,
            None => {
                eprintln!("ui-text-ids: no base to compare with (no origin/main, no HEAD~1); skipped");
                return Ok(());
            }
        },
    };
    if add_imports {
        return add_missing_imports(root, &base);
    }
    let changed = changed_rust_files(root, &base)?;
    let scanned = crate::parallel::map(&changed, |path| {
        let Ok(now) = std::fs::read_to_string(root.join(path)) else {
            return None;
        };
        let now_lines = key_lines(&now);
        (!now_lines.is_empty()).then(|| (path.clone(), now_lines))
    })?;
    let candidates: Vec<(String, Vec<String>)> = scanned.into_iter().flatten().collect();
    let before_map = read_at_base_batch(root, &base, &candidates);
    let mut added: Vec<String> = Vec::new();
    for (path, now_lines) in candidates {
        let before = before_map.get(&path).map_or("", String::as_str);
        added.extend(new_lines(&key_lines(before), &now_lines).into_iter().map(|line| format!("{path}: {line}")));
    }
    if added.is_empty() {
        eprintln!("ui-text-ids: no string-key text reads added");
        return Ok(());
    }
    let report = format!(
        "{} line(s) read interface text by a string key; write `tr!(\"id\")` (`tr!(app, \"id\")` in the app's language, \
         `tr!(\"id\", name = value)` with placeholders), or `tr_by_id(id)` for an id built at run time:\n  {}",
        added.len(),
        added.join("\n  ")
    );
    match started_before_typed(root, &base) {
        Some(why) => {
            eprintln!("ui-text-ids: warning ({why}, so not failed): {report}");
            if std::env::var_os("GITHUB_ACTIONS").is_some() {
                println!("::warning title=UI text read by a string key::{} line(s) use tr(\"id\"); new code writes tr!(\"id\")", added.len());
            }
            Ok(())
        }
        None => Err(format!("ui-text-ids: {report}")),
    }
}

/// Why this change is only warned, or `None` when it is judged.
fn started_before_typed(root: &Path, base: &str) -> Option<String> {
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        let event = std::env::var("GITHUB_EVENT_NAME").unwrap_or_default();
        if event != "pull_request" && event != "pull_request_target" {
            return Some(format!("a `{event}` run: its pull requests were judged"));
        }
        let opened = std::env::var("GITHUB_EVENT_PATH")
            .ok()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            .and_then(|event| event["pull_request"]["created_at"].as_str().map(str::to_owned))?;
        return earlier(&opened).then(|| format!("the pull request was opened {opened}, before #20255 merged"));
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--reverse", "--format=%aI", &format!("{base}..HEAD")])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let first = String::from_utf8_lossy(&out.stdout).lines().next()?.to_owned();
    earlier(&first).then(|| format!("the branch's first commit was written {first}, before #20255 merged"))
}

/// Whether the ISO 8601 time `when` is before [`TYPED_SINCE`].
fn earlier(when: &str) -> bool {
    utc_seconds(when).zip(utc_seconds(TYPED_SINCE)).is_some_and(|(when, since)| when < since)
}

/// Seconds since 1970 of `YYYY-MM-DDTHH:MM:SS` followed by `Z` or `±HH:MM`.
fn utc_seconds(when: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| when.get(range)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    let offset = match when.get(19..)? {
        "Z" | "" => 0,
        zone => {
            let sign = match zone.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            sign * (zone.get(1..3)?.parse::<i64>().ok()? * 3600 + zone.get(4..6)?.parse::<i64>().ok()? * 60)
        }
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset)
}

/// The Rust files under [`ROOTS`] that differ from `base` (committed, unstaged, or untracked).
/// An unchanged file has identical `now` and `before` contents, so `new_lines` is always empty.
fn changed_rust_files(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let mut files: Vec<String> = Vec::new();
    let globs: Vec<String> = ROOTS.iter().map(|r| format!(":(glob){r}/**/*.rs")).collect();
    let diff = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--name-only", "-z", base, "--"])
        .args(&globs)
        .output()
        .map_err(|e| format!("ui-text-ids: git diff: {e}"))?;
    if !diff.status.success() {
        return Err(format!("ui-text-ids: git diff {base} failed: {}", String::from_utf8_lossy(&diff.stderr).trim()));
    }
    for p in diff.stdout.split(|&b| b == 0).filter(|b| !b.is_empty()) {
        let s = String::from_utf8_lossy(p).into_owned();
        if !SKIPPED.iter().any(|sk| s.starts_with(sk)) {
            files.push(s);
        }
    }
    let untracked = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--others", "--exclude-standard", "-z", "--"])
        .args(&globs)
        .output()
        .map_err(|e| format!("ui-text-ids: git ls-files: {e}"))?;
    if !untracked.status.success() {
        return Err(format!("ui-text-ids: git ls-files failed: {}", String::from_utf8_lossy(&untracked.stderr).trim()));
    }
    for p in untracked.stdout.split(|&b| b == 0).filter(|b| !b.is_empty()) {
        let s = String::from_utf8_lossy(p).into_owned();
        if !SKIPPED.iter().any(|sk| s.starts_with(sk)) {
            files.push(s);
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

/// Reads base-revision contents for `candidates` in one `git cat-file --batch` call.
fn read_at_base_batch(root: &Path, base: &str, candidates: &[(String, Vec<String>)]) -> std::collections::HashMap<String, String> {
    use std::io::Write;
    let mut out_map = std::collections::HashMap::new();
    if candidates.is_empty() {
        return out_map;
    }
    let Ok(mut child) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return out_map;
    };
    let stdin = child.stdin.take();
    let out = std::thread::scope(|s| {
        let writer = s.spawn(|| {
            if let Some(mut stdin) = stdin {
                for (p, _) in candidates {
                    let _ = writeln!(stdin, "{base}:{p}");
                }
            }
        });
        let out = child.wait_with_output().ok();
        let _ = writer.join();
        out
    });
    let Some(out) = out.filter(|o| o.status.success()) else {
        return out_map;
    };
    let buf = out.stdout;
    let mut pos = 0usize;
    for (p, _) in candidates {
        let Some(nl) = buf[pos..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let Ok(header) = std::str::from_utf8(&buf[pos..pos + nl]) else {
            break;
        };
        pos += nl + 1;
        if header.ends_with(" missing") {
            continue;
        }
        let Some(size) = header.split_whitespace().nth(2).and_then(|s| s.parse::<usize>().ok()) else {
            break;
        };
        if pos + size > buf.len() {
            break;
        }
        out_map.insert(p.clone(), String::from_utf8_lossy(&buf[pos..pos + size]).into_owned());
        pos += size;
        if buf.get(pos) == Some(&b'\n') {
            pos += 1;
        }
    }
    out_map
}

/// `--add-imports`: the `use` lines #20255 removed, back in each Rust file changed since `base`
/// that calls `tr(…)` or `trf(…)` as a free function with no such name in scope.
fn add_missing_imports(root: &Path, base: &str) -> Result<(), String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--name-only", base, "--"])
        .args(ROOTS.iter().map(|r| format!(":(glob){r}/**/*.rs")))
        .output()
        .map_err(|e| format!("ui-text-ids: git diff: {e}"))?;
    let changed: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect();
    let mut fixed = 0;
    for path in changed.iter().filter(|p| !SKIPPED.iter().any(|s| p.starts_with(s))) {
        let file = root.join(path);
        let Ok(source) = std::fs::read_to_string(&file) else { continue };
        let Some(with_imports) = with_imports(&source) else { continue };
        std::fs::write(&file, with_imports).map_err(|e| format!("{path}: {e}"))?;
        eprintln!("ui-text-ids: added the text imports to {path}");
        fixed += 1;
    }
    eprintln!("ui-text-ids: {fixed} file(s) given imports; run `cargo fmt`, then `cargo check` names anything left");
    Ok(())
}

/// `source` with `use solidcraft_ui_text::tr;` and `use solidcraft_ui_text::format as trf;` added
/// after its last top-level `use` (or its inner attributes and docs) where it calls that name
/// as a free function and neither imports nor defines it; `None` when it needs neither.
fn with_imports(source: &str) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    let code: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.starts_with("//")).collect();
    let in_scope = |name: &str| {
        code.iter().any(|l| {
            let words = || l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            ((l.starts_with("use ") || l.starts_with("pub use ") || l.starts_with("pub(crate) use ")) && words().any(|w| w == name))
                || l.contains(&format!("fn {name}("))
                || l.contains(&format!("fn {name}<"))
        })
    };
    let wanted: Vec<&str> = [("tr", "use solidcraft_ui_text::tr;"), ("trf", "use solidcraft_ui_text::format as trf;")]
        .into_iter()
        .filter(|(name, _)| !in_scope(name) && code.iter().any(|l| free_calls(l, name)))
        .map(|(_, line)| line)
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let at = match lines.iter().rposition(|l| l.starts_with("use ") || l.starts_with("pub use ") || l.starts_with("pub(crate) use ")) {
        // The end of that `use`, which may run over several lines.
        Some(last) => lines[last..].iter().position(|l| l.trim_end().ends_with(';')).map_or(last, |n| last + n) + 1,
        None => lines.iter().position(|l| !(l.starts_with("//!") || l.starts_with("#![") || l.trim().is_empty())).unwrap_or(0),
    };
    let mut out: Vec<&str> = lines[..at].to_vec();
    out.extend(wanted);
    out.extend(&lines[at..]);
    let mut text = out.join("\n");
    if source.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

/// Whether the line `code` calls `name(` as a free function: not a method (`.tr(`), a path
/// (`ui_text::tr(`) or part of a longer name.
fn free_calls(code: &str, name: &str) -> bool {
    let call = format!("{name}(");
    code.match_indices(&call).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == ':')
    })
}

/// The lines of `source` with a string-key `tr` call, trimmed, once per call they hold.
fn key_lines(source: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in source.lines() {
        let code = line.trim();
        if code.starts_with("//") {
            continue;
        }
        for _ in 0..key_calls(code) {
            lines.push(code.to_owned());
        }
    }
    lines
}

/// How many string-key calls the line `code` holds: `tr(` not part of a longer name, its argument
/// starting with a string literal or a reference.
fn key_calls(code: &str) -> usize {
    let bytes = code.as_bytes();
    let mut calls = 0;
    let mut from = 0;
    while let Some(at) = code[from..].find("tr(").map(|i| i + from) {
        from = at + 3;
        let part_of_name = at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        if part_of_name {
            continue;
        }
        let argument = code[from..].trim_start();
        if argument.starts_with('"') || argument.starts_with("r\"") || argument.starts_with("r#\"") || argument.starts_with('&') {
            calls += 1;
        }
    }
    calls
}

/// The lines of `now` beyond those of `before`: each line counts as often as it appears, so a
/// line moved within a file or kept as it was is not new.
fn new_lines(before: &[String], now: &[String]) -> Vec<String> {
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for line in before {
        *left.entry(line).or_default() += 1;
    }
    let mut new = Vec::new();
    for line in now {
        match left.get_mut(line.as_str()) {
            Some(n) if *n > 0 => *n -= 1,
            _ => new.push(line.clone()),
        }
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_key_calls_are_counted_and_checked_ones_are_not() {
        assert_eq!(key_calls(r#"ui.label(app.tr("ui.file"));"#), 1);
        assert_eq!(key_calls(r#"let a = tr("ui.a"); let b = solidcraft_ui_text::tr("ui.b");"#), 2);
        assert_eq!(key_calls(r#"h.app.tr(&format!("cmd.{id}"))"#), 1);
        assert_eq!(key_calls(r#"tr( "ui.spaced" )"#), 1);
        assert_eq!(key_calls(r#"tr!("ui.file"); tr!(app, "ui.file"); app.tr(msg!("ui.file"))"#), 0);
        assert_eq!(key_calls(r#"tr_by_id("ui.file"); app.tr_label("Plane"); attr("x"); str("y")"#), 0);
        assert_eq!(key_calls(r#"tr(id)"#), 0, "a run-time id is not told apart from a message");
    }

    #[test]
    fn only_lines_a_change_adds_are_new() {
        let lines = |s: &[&str]| s.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let before = lines(&[r#"tr("ui.a")"#, r#"tr("ui.b")"#]);
        assert!(new_lines(&before, &lines(&[r#"tr("ui.b")"#, r#"tr("ui.a")"#])).is_empty(), "moved, not added");
        assert_eq!(new_lines(&before, &lines(&[r#"tr("ui.a")"#, r#"tr("ui.a")"#])), lines(&[r#"tr("ui.a")"#]), "a second copy is added");
        assert!(key_lines("// tr(\"ui.a\") in a comment\nlet x = 1;").is_empty());
    }

    #[test]
    fn missing_text_imports_are_added_after_the_last_use() {
        let source = "//! Docs.\n\nuse egui::Ui;\nuse crate::{\n    a,\n    b,\n};\n\nfn f(ui: &mut Ui) {\n    ui.label(tr(\"ui.a\"));\n    ui.label(trf(\"ui.b\", &[]));\n}\n";
        let fixed = with_imports(source).unwrap();
        assert_eq!(
            fixed,
            "//! Docs.\n\nuse egui::Ui;\nuse crate::{\n    a,\n    b,\n};\nuse solidcraft_ui_text::tr;\nuse solidcraft_ui_text::format as trf;\n\nfn f(ui: &mut Ui) {\n    ui.label(tr(\"ui.a\"));\n    ui.label(trf(\"ui.b\", &[]));\n}\n"
        );
        assert_eq!(with_imports(&fixed), None, "already imported");
        assert_eq!(with_imports("use solidcraft_ui_text::{format as trf, tr};\nfn f() { tr(\"ui.a\"); trf(\"ui.b\", &[]); }\n"), None);
        assert_eq!(with_imports("fn tr(id: &str) -> &str { id }\nfn f() { tr(\"ui.a\"); }\n"), None, "a local helper");
        assert_eq!(with_imports("fn f(app: &App) { app.tr(\"ui.a\"); solidcraft_ui_text::tr(\"ui.b\"); tr!(\"ui.c\"); }\n"), None);
        assert_eq!(with_imports("fn f() {\n    tr(\"ui.a\");\n}\n").unwrap(), "use solidcraft_ui_text::tr;\nfn f() {\n    tr(\"ui.a\");\n}\n");
    }

    #[test]
    fn failed_git_diff_is_an_error_not_an_empty_check() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let err = changed_rust_files(root, "not-a-real-git-revision-0000000").unwrap_err();
        assert!(err.contains("git diff"), "{err}");
    }

    #[test]
    fn a_branch_before_typed_ids_is_told_apart_by_its_time() {
        assert!(earlier("2026-11-20T10:00:00Z"));
        assert!(earlier("2026-11-29T08:03:18-05:00"));
        assert!(!earlier("2026-11-29T08:03:19-05:00"));
        assert!(!earlier("2026-11-30T00:00:00Z"));
        assert!(!earlier("not a time"), "an unreadable time is judged, not let through");
    }
}
