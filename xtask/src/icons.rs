//! Original UI icon standards and review-tool regression checks.
use std::path::Path;
use std::process::Command;

/// The oldest Python the icon tools support.
const MINIMUM: &str = "3.11";
/// Exits 0 only on a Python new enough for the icon tools.
const VERSION_CHECK: &str = "import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)";

/// The commands that may start Python, in the order they are tried. On Windows `python3` is often
/// only the Microsoft Store placeholder (it prints "Python was not found" and exits 9009), while a
/// normal install gives `python` and the `py` launcher (#6955).
fn candidates() -> &'static [&'static [&'static str]] {
    if cfg!(windows) { &[&["python3"], &["python"], &["py", "-3"]] } else { &[&["python3"]] }
}

/// The first candidate for which `works` is true.
fn choose<'a>(candidates: &[&'a [&'a str]], works: impl Fn(&[&str]) -> bool) -> Option<&'a [&'a str]> {
    candidates.iter().copied().find(|candidate| works(candidate))
}

/// True when `candidate` starts and is a Python new enough for the icon tools.
fn runs_new_enough(candidate: &[&str]) -> bool {
    let Some((program, prefix)) = candidate.split_first() else { return false };
    Command::new(program).args(prefix).args(["-c", VERSION_CHECK]).output().is_ok_and(|out| out.status.success())
}

/// The command that starts a Python new enough for the repository's tools (`cargo xtask fast`
/// uses it for `scripts/ci/affected.py` too).
pub(crate) fn python() -> Result<&'static [&'static str], String> {
    choose(candidates(), runs_new_enough).ok_or_else(|| {
        let tried: Vec<String> = candidates().iter().map(|c| c.join(" ")).collect();
        format!("the repository's tools need Python {MINIMUM}+, but none of these started one: {}", tried.join(", "))
    })
}

pub fn run(root: &Path) -> Result<(), String> {
    let python = python().map_err(|e| format!("UI icon standards: {e}"))?;
    let mut icon_tests: Vec<String> = std::fs::read_dir(root.join("tests/tools"))
        .map_err(|e| format!("tests/tools: {e}"))?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            (name.starts_with("test_icon") && name.ends_with(".py")).then(|| format!("tests/tools/{name}"))
        })
        .collect();
    icon_tests.sort();
    // Run the slowest icon test file(s) alongside the linters so one serial `unittest discover`
    // does not leave the other cores idle.
    let mut checks: Vec<Vec<String>> = vec![
        vec!["-B".into(), "crates/look/icons/design/tools/lint_icons.py".into()],
        vec!["-B".into(), "crates/look/icons/design/tools/icon_status.py".into(), "--check".into()],
    ];
    if icon_tests.is_empty() {
        checks.push(vec![
            "-B".into(),
            "-m".into(),
            "unittest".into(),
            "discover".into(),
            "-s".into(),
            "tests/tools".into(),
            "-p".into(),
            "test_icon*.py".into(),
        ]);
    } else {
        // Put the largest test file first so LPT scheduling starts it immediately.
        icon_tests.sort_by_key(|rel| std::cmp::Reverse(std::fs::metadata(root.join(rel)).map_or(0, |m| m.len())));
        for rel in icon_tests {
            checks.push(vec!["-B".into(), "-m".into(), "unittest".into(), rel]);
        }
    }
    let (program, prefix) = python.split_first().ok_or("no Python command")?;
    // Each check only reads the tree (tests write to temporary folders of their own), so they
    // run side by side; each one's output is printed, in this order, once all have ended.
    let outputs = crate::parallel::map(&checks, |args| {
        let mut command = Command::new(program);
        command.args(prefix).args(args).current_dir(root);
        command.output()
    })?;
    let mut failed = Vec::new();
    for (args, output) in checks.iter().zip(outputs) {
        let what = format!("{} {}", python.join(" "), args.join(" "));
        eprintln!("$ {what}");
        match output {
            Ok(out) => {
                print!("{}", String::from_utf8_lossy(&out.stdout));
                eprint!("{}", String::from_utf8_lossy(&out.stderr));
                if !out.status.success() {
                    failed.push(format!("{what}: exited with {}", out.status));
                }
            }
            Err(e) => failed.push(format!("{what}: failed to spawn: {e}")),
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(format!("UI icon standards (Python {MINIMUM}+): {}", failed.join("; "))) }
}

#[cfg(test)]
mod tests {
    use super::{candidates, choose};

    #[test]
    fn the_first_working_python_is_chosen() {
        let all: &[&[&str]] = &[&["python3"], &["python"], &["py", "-3"]];
        // Windows with only the Store placeholder as `python3` (#6955).
        assert_eq!(choose(all, |c| c[0] != "python3"), Some(&["python"][..]));
        // Only the launcher works.
        assert_eq!(choose(all, |c| c[0] == "py"), Some(&["py", "-3"][..]));
        // A working `python3` still wins.
        assert_eq!(choose(all, |_| true), Some(&["python3"][..]));
        assert_eq!(choose(all, |_| false), None);
    }

    #[test]
    fn python3_is_tried_first_everywhere() {
        assert_eq!(candidates().first(), Some(&&["python3"][..]));
        assert_eq!(candidates().len(), if cfg!(windows) { 3 } else { 1 });
    }
}
