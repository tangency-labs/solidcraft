#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::sync::mpsc;

use super::*;

/// Long enough for a loaded machine, never reached when the code is right.
const LONG: Duration = Duration::from_secs(60);

fn entries(value: &str) -> Entries {
    HashMap::from([("key".to_string(), value.to_string())])
}

/// A disk that writes a save only when told to: a writer on it, the saves it begins, and the
/// sender that lets each one go.
fn held_disk() -> (Writer, mpsc::Receiver<String>, mpsc::Sender<()>) {
    let (began, begins) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let write = move |_: &Path, entries: &Entries| {
        began.send(entries["key"].clone()).unwrap();
        let _ = gate.recv();
        true
    };
    (Writer::with(PathBuf::from("no-such-folder/app.ron"), Box::new(write)), begins, go)
}

/// What the window saves, on a thread of its own: the writer back once each save has returned.
fn save_all(mut writer: Writer, values: &'static [&'static str]) -> Writer {
    let (over, saved) = mpsc::channel();
    std::thread::spawn(move || {
        for value in values {
            writer.save(&entries(value));
        }
        let _ = over.send(writer);
    });
    saved.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("the disk holds the window"))
}

/// A disk that does not answer holds no save: they return while the first one is still being
/// written, one write runs at a time, and the last save asked for is the one written after it.
#[test]
fn a_disk_that_does_not_answer_does_not_hold_the_window() {
    let (writer, begins, go) = held_disk();
    let writer = save_all(writer, &["first"]);
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "first");
    let mut writer = save_all(writer, &["second", "third", "last"]);
    assert!(begins.try_recv().is_err(), "one write at a time");
    go.send(()).unwrap();
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "last", "the last save wins, those before it are not written");
    go.send(()).unwrap();
    assert!(writer.finish(LONG));
    assert!(begins.try_recv().is_err(), "nothing else is written");
}

/// Closing waits for the last save, and gives up after its limit on a disk that never answers.
#[test]
fn closing_waits_for_the_last_save_up_to_a_limit() {
    let (mut writer, begins, go) = held_disk();
    writer.save(&entries("a"));
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "a");
    writer.save(&entries("b"));
    assert!(!writer.finish(Duration::from_millis(50)), "the disk never answered");
    assert!(writer.finish(LONG), "it does not wait twice");
    // The write that was under way and the last one still end, whole, if the disk comes back.
    go.send(()).unwrap();
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "b");
}

/// The file on disk is the last save, whole, once the writer has finished; the same settings again
/// are not written, unless the file is gone.
#[test]
fn the_same_settings_are_written_once() {
    let dir = std::env::temp_dir().join(format!("solidcraft-settings-writer-{}", std::process::id()));
    let path = dir.join("app.ron");
    let (done, writes) = mpsc::channel();
    let write = move |path: &Path, entries: &Entries| {
        let saved = crate::settings_file::save(path, entries);
        done.send(entries["key"].clone()).unwrap();
        saved
    };
    let mut writer = Writer::with(path.clone(), Box::new(write));
    let read = || ron::from_str::<Entries>(&crate::settings_file::read(&path).unwrap()).unwrap();
    writer.save(&entries("one"));
    assert_eq!(writes.recv_timeout(LONG).unwrap(), "one");
    assert_eq!(read(), entries("one"));
    writer.save(&entries("one"));
    // The next save is taken once the one before is dealt with.
    while writer.shared.state().next.is_some() {
        std::thread::yield_now();
    }
    writer.save(&entries("two"));
    assert_eq!(writes.recv_timeout(LONG).unwrap(), "two", "the same settings were not written again");
    while writer.shared.state().writing {
        std::thread::yield_now();
    }
    std::fs::remove_file(&path).unwrap();
    writer.save(&entries("two"));
    assert_eq!(writes.recv_timeout(LONG).unwrap(), "two", "the file was gone");
    assert!(writer.finish(LONG));
    assert_eq!(read(), entries("two"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A write that failed is not taken for done: the same settings are written again at the next save.
#[test]
fn a_save_that_failed_is_tried_again() {
    let dir = std::env::temp_dir().join(format!("solidcraft-settings-retry-{}", std::process::id()));
    let path = dir.join("app.ron");
    // A folder with something in it can't be replaced by a file: the save fails.
    std::fs::create_dir_all(path.join("inside")).unwrap();
    let (done, writes) = mpsc::channel();
    let write = move |path: &Path, entries: &Entries| {
        let saved = crate::settings_file::save(path, entries);
        done.send(saved).unwrap();
        saved
    };
    let mut writer = Writer::with(path.clone(), Box::new(write));
    writer.save(&entries("same"));
    assert!(!writes.recv_timeout(LONG).unwrap(), "the first save is refused");
    std::fs::remove_dir_all(&path).unwrap();
    // Something at the path, so it is not the missing file that has the settings written.
    std::fs::write(&path, "another file").unwrap();
    writer.save(&entries("same"));
    assert!(writes.recv_timeout(Duration::from_secs(20)).expect("the same settings are tried again"));
    assert!(writer.finish(LONG));
    assert_eq!(ron::from_str::<Entries>(&crate::settings_file::read(&path).unwrap()).unwrap(), entries("same"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A panic while writing ends neither the writer nor the close: the next save is written, and
/// closing does not wait for the one that panicked.
#[test]
fn a_panic_while_writing_does_not_hold_the_close() {
    let panicking = || {
        let (began, begins) = mpsc::channel();
        let write = move |_: &Path, entries: &Entries| {
            began.send(entries["key"].clone()).unwrap();
            assert!(entries["key"] != "bad", "a write that panics");
            true
        };
        (Writer::with(PathBuf::from("no-such-folder/app.ron"), Box::new(write)), begins)
    };
    let (mut writer, begins) = panicking();
    writer.save(&entries("bad"));
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "bad");
    assert!(writer.finish(Duration::from_secs(10)), "closing waits for a write that panicked");

    let (mut writer, begins) = panicking();
    writer.save(&entries("bad"));
    assert_eq!(begins.recv_timeout(LONG).unwrap(), "bad");
    writer.save(&entries("good"));
    assert_eq!(begins.recv_timeout(Duration::from_secs(20)).expect("the save after a panic is written"), "good");
    assert!(writer.finish(LONG));
}
