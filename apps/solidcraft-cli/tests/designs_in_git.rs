//! Designs kept in Git (#626). `solidcraft-cli textconv` prints a design file as text for
//! `git diff`, and it never stops the diff for a file it can read.

use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use solidcraft_engine::doc::Document;

/// A folder of its own for one test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("solidcraft-designs-in-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn textconv(args: &[&str]) -> Output {
    crate::cli_support::command().arg("textconv").args(args).output().unwrap()
}

fn says(output: &Output) -> String {
    format!("status {}, stdout {}, stderr {}", output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

/// A `.json` design prints as it was saved, with a final line feed. A `.sc` container of the same
/// design prints its `container.json` and its design as text. Neither writes to stderr, because git
/// would show that in the middle of the diff.
#[test]
fn textconv_prints_a_json_design_as_saved_and_a_container_as_text() {
    let dir = Scratch::new("text");
    let doc = Document::new("Plate");
    let saved = solidcraft_engine::io::write_design(&doc).unwrap();
    let container = solidcraft_engine::io::write_design_container(&doc).unwrap();
    let paths = [dir.file("plate.json", &saved), dir.file("plate.sc", &container)];
    let outputs = crate::cli_support::run_parallel(2, |i| textconv(&[&paths[i]]));

    assert!(outputs[0].status.success() && outputs[0].stderr.is_empty(), "{}", says(&outputs[0]));
    assert_eq!(outputs[0].stdout, [saved, b"\n".to_vec()].concat());

    assert!(outputs[1].status.success() && outputs[1].stderr.is_empty(), "{}", says(&outputs[1]));
    let text = String::from_utf8(outputs[1].stdout.clone()).unwrap();
    assert!(text.starts_with("# SolidCraft container {") && text.contains("\n# document.json\n{\n"), "{text}");
}

/// A file textconv can read but not show prints one line with its size and SHA-256 and exits 0, so
/// `git diff` goes on. That covers a file that is no design, a damaged container and a file over
/// the design file limit. Two files over the limit with one size but different bytes give different
/// lines, so that change still shows. A file that is not there fails with 1.
#[test]
fn textconv_never_stops_git_diff_for_a_file_it_can_read() {
    let dir = Scratch::new("unreadable");
    let notes = dir.file("notes.txt", b"not a design");
    let broken = dir.file("broken.sc", b"PK\x03\x04broken");

    // Two sparse files just over the default 256 MB limit, the second with one byte set.
    let size = (256u64 << 20) + 1;
    let big = dir.0.join("big.sc");
    std::fs::File::create(&big).unwrap().set_len(size).unwrap();
    let big_changed = dir.0.join("big-changed.sc");
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = std::fs::File::create(&big_changed).unwrap();
        file.set_len(size).unwrap();
        file.seek(SeekFrom::Start(size / 2)).unwrap();
        file.write_all(b"x").unwrap();
    }
    let missing = dir.0.join("missing.sc").to_string_lossy().into_owned();
    let targets = [notes, broken, big.to_string_lossy().into_owned(), big_changed.to_string_lossy().into_owned(), missing];
    let outputs = crate::cli_support::run_parallel(targets.len(), |i| textconv(&[&targets[i]]));

    for (idx, name) in [(0, "notes.txt"), (1, "broken.sc")] {
        let output = &outputs[idx];
        assert!(output.status.success() && output.stderr.is_empty(), "{name}: {}", says(output));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.lines().count() == 1 && stdout.contains("SHA-256 "), "{name}: {}", says(output));
    }

    let mut lines = Vec::new();
    for idx in [2, 3] {
        let output = &outputs[idx];
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success() && output.stderr.is_empty() && stdout.lines().count() == 1, "{}", says(output));
        assert!(stdout.contains("too large") && stdout.contains(&format!("({size} bytes, SHA-256 ")), "{stdout}");
        lines.push(stdout);
    }
    assert_ne!(lines[0], lines[1], "the changed byte shows");

    let output = &outputs[4];
    assert_eq!(output.status.code(), Some(1), "{}", says(output));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("error: "), "{}", says(output));
}

/// textconv takes exactly one file. That one word is always a path, never an option, because git
/// passes a working tree file by its own name, which may start with `--`.
#[test]
fn textconv_takes_one_file_whatever_its_name() {
    let dir = Scratch::new("dashes");
    let saved = solidcraft_engine::io::write_design(&Document::new("Draft")).unwrap();
    dir.file("--draft.json", &saved);
    let bad: [&[&str]; 3] = [&[][..], &["a.sc", "b.sc"][..], &["--json", "a.sc"][..]];
    let outputs = crate::cli_support::run_parallel(4, |i| {
        if i < 3 { textconv(bad[i]) } else { crate::cli_support::command().arg("textconv").arg("--draft.json").current_dir(&dir.0).output().unwrap() }
    });
    for (args, output) in bad.iter().zip(&outputs[..3]) {
        assert_eq!(output.status.code(), Some(1), "{args:?}: {}", says(output));
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("error: "), "{args:?}: {}", says(output));
    }
    let output = &outputs[3];
    assert!(output.status.success() && output.stderr.is_empty(), "{}", says(output));
    assert_eq!(output.stdout, [saved, b"\n".to_vec()].concat());
}

/// A reader that stops early (`| head`, or git's pager quitting) does not make textconv fail. The
/// design here prints more than a pipe holds, so the write meets the closed pipe.
#[test]
fn a_closed_pipe_does_not_stop_textconv() {
    let design = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/action_matrix/designs/pi-case-0.8.sc");
    let mut child = crate::cli_support::command().arg("textconv").arg(&design).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stderr.is_empty(), "{}", says(&output));
}
