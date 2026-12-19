use super::*;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("tsx test {}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> Revision {
        let path = self.0.join("plate.tsx");
        create(&path, b"// pitch\r\nthrow new Error('never run');\r\n").unwrap();
        Revision::open(path).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Exercise the create-only contract without pulling the engine into standalone tests.
fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    File::create_new(path)?.write_all(bytes)
}

fn built(source: Revision) -> Revision {
    source.build(create, |_, out| create(out, b"native bytes").map(|_| out.to_owned())).unwrap()
}

#[test]
fn edits_preserve_bytes_and_never_replace_an_existing_file() {
    let dir = Folder::new();
    let first = dir.open();
    let path = dir.0.join("new.tsx");
    let draft = first.text.replace("pitch", "spacing");
    let saved = first.save_as(path.clone(), draft.clone(), create).unwrap();
    assert_eq!(saved.text, draft);
    assert_eq!(read(&path).unwrap().as_bytes(), b"// spacing\r\nthrow new Error('never run');\r\n");
    assert!(first.save_as(path.clone(), "clobber".into(), create).is_err());
    assert_eq!(read(&path).unwrap(), draft);
    first.check().unwrap();
}

#[test]
fn detects_external_source_changes_before_save_and_during_build() {
    let dir = Folder::new();
    let first = dir.open();
    let result = first.clone().build(create, |input, out| {
        assert_eq!(read(input)?, first.text);
        fs::write(&first.path, "other editor")?;
        create(out, b"stale model").map(|_| out.to_owned())
    });
    assert!(result.is_err());
    let path = dir.0.join("new.tsx");
    assert!(first.save_as(path.clone(), String::new(), create).is_err());
    assert!(!path.exists());
    assert_eq!(read(&first.path).unwrap(), "other editor");
}

#[test]
fn stale_or_missing_files_cannot_reopen_as_a_verified_pair() {
    let dir = Folder::new();
    let first = built(dir.open());
    let path = first.design().unwrap();
    first.verify().unwrap();
    fs::write(path, b"edited bytes").unwrap();
    assert!(first.verify().is_err());
    fs::write(path, b"native bytes").unwrap();
    fs::write(path.with_extension("tsx"), "changed").unwrap();
    assert!(first.verify().is_err());
    fs::remove_file(path).unwrap();
    assert!(first.verify().is_err());
}

#[test]
fn undo_redo_select_the_exact_pair_and_branching_drops_redo() {
    let dir = Folder::new();
    let first = built(dir.open());
    let second = built(first.save_as(dir.0.join("b.tsx"), "changed".into(), create).unwrap());
    assert_ne!(first.design(), second.design());
    let mut h = History::default();
    h.accept(Change::Open, first.clone());
    h.accept(Change::Save, second.clone());
    let undo = h.past.last().unwrap().clone();
    undo.verify().unwrap();
    h.accept(Change::Back, undo);
    assert_eq!(h.current.as_ref().unwrap().design(), first.design());
    let redo = h.future.last().unwrap().clone();
    redo.verify().unwrap();
    h.accept(Change::Forward, redo);
    assert_eq!(h.current.as_ref().unwrap().text, "changed");
    assert_eq!(h.current.as_ref().unwrap().design(), second.design());
    h.accept(Change::Back, first.clone());
    h.accept(Change::Save, first.save_as(dir.0.join("c.tsx"), "branch".into(), create).unwrap());
    assert!(h.future.is_empty());
    assert!(h.current.as_ref().unwrap().design().is_none());
    second.verify().unwrap();
}

#[test]
fn a_failed_build_cannot_replace_a_good_snapshot() {
    let dir = Folder::new();
    let previous = built(dir.open());
    assert!(previous.clone().build(create, |_, _| Err(io::Error::other("unsupported"))).is_err());
    assert!(previous.clone().build(create, |_, out| Ok(out.to_owned())).is_err());
    assert!(previous.clone().build(create, |_, out| create(out, &[]).map(|_| out.to_owned())).is_err());
    previous.verify().unwrap();
}

#[test]
fn decline_non_source_files_oversized_buffers_and_shells() {
    let dir = Folder::new();
    let first = dir.open();
    assert!(first.save_as(dir.0.join("model.sc"), "bad".into(), create).is_err());
    assert!(first.save_as(dir.0.join("huge.tsx"), "a".repeat(LIMIT + 1), create).is_err());
    assert!(first.save_as(dir.0.join("nul.tsx"), "\0".into(), create).is_err());
    assert!(Revision::open(PathBuf::from("relative.tsx")).is_err());
    assert!(run_reader(&dir.0.join("node.exe"), &first.path, &dir.0.join("bad.sc")).is_err());
    assert!(run_reader(Path::new("solidcraft-tsx"), &first.path, &dir.0.join("bad.sc")).is_err());
}
