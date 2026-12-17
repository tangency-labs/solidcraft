use super::*;

/// A pid no process has: far above what any system hands out.
const NO_SUCH_PID: u32 = u32::MAX - 7;

/// A lock of this computer and user, for a process other than this one, fresh at `now`.
fn theirs(now: u64) -> Lock {
    Lock {
        pid: std::process::id().wrapping_add(1),
        opened: now - 3500,
        refreshed: now - 60,
        process_started: Some(now - 3600),
        process_exe: Some("solidcraft.exe".into()),
        ..Lock::mine(now)
    }
}

fn running(started: Option<u64>, exe: Option<&str>) -> ProcessState {
    ProcessState::Running(ProcessIdentity { started, exe: exe.map(String::from) })
}

fn never(_: u32) -> ProcessState {
    panic!("the process was looked up")
}

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// The lock a payload without the process fields holds, as an older version wrote it.
fn old_payload(lock: &Lock) -> String {
    format!(
        r#"{{"host":{:?},"user":{:?},"app":{:?},"pid":{},"opened":{},"refreshed":{}}}"#,
        lock.host, lock.user, lock.app, lock.pid, lock.opened, lock.refreshed
    )
}

#[test]
fn the_payload_round_trips_with_the_process_identity() {
    let now = now_secs();
    let mine = Lock::mine(now);
    assert!(mine.process_exe.as_deref().is_some_and(|e| !e.is_empty()), "the program's name is always known: {mine:?}");
    let bytes = serde_json::to_vec_pretty(&mine).unwrap();
    assert_eq!(serde_json::from_slice::<Lock>(&bytes).unwrap(), mine);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\"process_exe\""), "{text}");

    let full = Lock { process_started: Some(1_700_000_000), process_exe: Some("solidcraft.exe".into()), ..mine.clone() };
    let again: Lock = serde_json::from_slice(&serde_json::to_vec(&full).unwrap()).unwrap();
    assert_eq!((again.process_started, again.process_exe.as_deref()), (Some(1_700_000_000), Some("solidcraft.exe")));

    // What is unknown is left out, so such a lock reads as the older versions wrote it.
    let bare = Lock { process_started: None, process_exe: None, ..mine };
    let text = String::from_utf8(serde_json::to_vec(&bare).unwrap()).unwrap();
    assert!(!text.contains("process_"), "{text}");
}

#[test]
fn a_lock_written_by_an_older_version_still_reads_and_is_judged_by_its_pid() {
    let now = now_secs();
    let base = Lock { process_started: None, process_exe: None, ..theirs(now) };
    let old: Lock = serde_json::from_str(&old_payload(&base)).unwrap();
    assert_eq!(old, base);
    // Alive: held, whatever the process now is (nothing to compare it with).
    assert_eq!(old.status_by(now, |_| running(Some(5_000_000), Some("other.exe"))), LockStatus::Live);
    assert_eq!(old.status_by(now, |_| ProcessState::Gone), LockStatus::Stale(StaleReason::DeadProcess));
    // A field it does not carry is not compared, whichever of the two it lacks.
    let exe_only = Lock { process_exe: Some("solidcraft.exe".into()), ..old.clone() };
    assert_eq!(exe_only.status_by(now, |_| running(Some(now - 10), Some("SolidCraft.EXE"))), LockStatus::Live);
    assert_eq!(exe_only.status_by(now, |_| running(None, Some("other.exe"))), LockStatus::Stale(StaleReason::RecycledPid));
    assert_eq!(exe_only.status_by(now, |_| running(Some(now - 10), Some("other.exe"))), LockStatus::Stale(StaleReason::RecycledPid));
    let start_only = Lock { process_started: Some(now - 3600), ..old };
    assert_eq!(start_only.status_by(now, |_| running(Some(now - 3602), None)), LockStatus::Live);
    // Both start times are known: they decide, and the program's name is not looked at.
    assert_eq!(start_only.status_by(now, |_| running(Some(now - 10), Some("anything"))), LockStatus::Stale(StaleReason::RecycledPid));
}

#[test]
fn a_lock_is_live_dead_recycled_expired_or_unknown() {
    let now = now_secs();
    let lock = theirs(now);

    // Live: the same process still runs (start times within a few seconds are one start).
    assert_eq!(lock.status_by(now, |_| running(Some(now - 3600), Some("solidcraft.exe"))), LockStatus::Live);
    assert_eq!(lock.status_by(now, |_| running(Some(now - 3597), Some("solidcraft.exe"))), LockStatus::Live);
    // A clock step moved the start time by more than the slack, but the process started before
    // the lock's last refresh, so it is the one that wrote it; its name is not looked at.
    assert_eq!(lock.status_by(now, |_| running(Some(now - 3000), Some("solidcraft.exe"))), LockStatus::Live);
    assert_eq!(lock.status_by(now, |_| running(Some(now - 3000), Some("notepad.exe"))), LockStatus::Live);
    // Dead: nothing runs under the pid.
    assert_eq!(lock.status_by(now, |_| ProcessState::Gone), LockStatus::Stale(StaleReason::DeadProcess));
    // Recycled: something runs under the pid that started after the lock's last refresh, or,
    // with no start time to compare, is another program.
    assert_eq!(lock.status_by(now, |_| running(Some(now - 10), Some("solidcraft.exe"))), LockStatus::Stale(StaleReason::RecycledPid));
    assert_eq!(lock.status_by(now, |_| running(None, Some("notepad.exe"))), LockStatus::Stale(StaleReason::RecycledPid));
    assert_eq!(lock.status_by(now, |_| running(None, Some("solidcraft.exe"))), LockStatus::Live);
    // Expired: not refreshed for too long, or dated far ahead.
    let expired = Lock { refreshed: now - STALE_SECS - 1, ..lock.clone() };
    assert_eq!(expired.status_by(now, |_| ProcessState::Gone), LockStatus::Stale(StaleReason::Expired));
    assert_eq!(expired.status_by(now, |_| ProcessState::Unknown), LockStatus::Stale(StaleReason::Expired));
    let ahead = Lock { refreshed: now + STALE_SECS + 1, ..lock.clone() };
    assert_eq!(ahead.status_by(now, |_| ProcessState::Gone), LockStatus::Stale(StaleReason::Expired));
    // Late, but the very process that wrote it still runs (a laptop that was asleep): live. It
    // must be positively identified; a lock with no identity, or another process, stays expired.
    let late = |lock: &Lock, state: ProcessState| lock.status_by(now, |_| state);
    assert_eq!(late(&expired, running(Some(now - 3600), Some("solidcraft.exe"))), LockStatus::Live);
    assert_eq!(late(&expired, running(None, Some("solidcraft.exe"))), LockStatus::Live);
    assert_eq!(late(&expired, running(Some(now - 10), Some("solidcraft.exe"))), LockStatus::Stale(StaleReason::RecycledPid));
    let unidentified = Lock { process_started: None, process_exe: None, ..expired.clone() };
    assert_eq!(late(&unidentified, running(Some(now - 3600), Some("solidcraft.exe"))), LockStatus::Stale(StaleReason::Expired));
    assert_eq!(late(&unidentified, running(None, None)), LockStatus::Stale(StaleReason::Expired));
    // Unknown: another computer or user (never looked up), or a lookup that can't tell.
    assert_eq!(Lock { host: "WORKSHOP-PC".into(), ..lock.clone() }.status_by(now, never), LockStatus::Unknown);
    assert_eq!(Lock { user: "someone-else".into(), ..lock.clone() }.status_by(now, never), LockStatus::Unknown);
    assert_eq!(lock.status_by(now, |_| ProcessState::Unknown), LockStatus::Unknown);
    // Expired wins on another computer too: the refresh rule is the same everywhere.
    assert_eq!(Lock { host: "WORKSHOP-PC".into(), ..expired }.status_by(now, never), LockStatus::Stale(StaleReason::Expired));
    // This process's own lock is live, and no process is asked.
    assert_eq!(Lock::mine(now).status_by(now, never), LockStatus::Live);
    assert_eq!(Lock { refreshed: 0, ..Lock::mine(now) }.status_by(now, never), LockStatus::Live);
}

#[test]
fn the_real_process_lookup_tells_a_running_process_from_a_missing_one() {
    assert_eq!(process_state(NO_SUCH_PID), ProcessState::Gone);
    assert_eq!(process_state(0), ProcessState::Unknown);
    let ProcessState::Running(own) = process_state(std::process::id()) else { panic!("this process is running") };
    assert!(own.exe.is_some(), "{own:?}");
    // The lock this process writes carries what the lookup finds, so another app judges it live.
    let mine = Lock::mine(now_secs());
    assert_eq!(mine.process_exe, own.exe);
    assert_eq!(mine.process_started.is_some(), own.started.is_some());
}

#[test]
fn program_names_compare_by_their_first_fifteen_characters_ignoring_case() {
    assert!(same_exe("SolidCraft.exe", "solidcraft.EXE"));
    assert!(same_exe("solidcraft-desktop", "solidcraft-desk"));
    assert!(!same_exe("solidcraft", "notepad"));
}

#[test]
fn an_open_design_ignores_a_lock_whose_process_is_gone_or_replaced() {
    let dir = folder();
    let design = dir.path().join("Bracket.sc");
    let now = now_secs();
    let held = Lock { pid: NO_SUCH_PID, ..theirs(now) };
    write(&design, &held).unwrap();
    assert!(held_elsewhere(&design, now).is_none(), "a dead process holds nothing");
    assert_eq!(stale_lock(&design, now).map(|(l, r)| (l.pid, r)), Some((NO_SUCH_PID, StaleReason::DeadProcess)));
    // Another computer's fresh lock holds the design, and is not stale.
    write(&design, &Lock { host: "WORKSHOP-PC".into(), ..held }).unwrap();
    assert!(held_elsewhere(&design, now).is_some());
    assert!(stale_lock(&design, now).is_none());
    // Its own lock is neither.
    write(&design, &Lock::mine(now)).unwrap();
    assert!(held_elsewhere(&design, now).is_none() && stale_lock(&design, now).is_none());
}

#[test]
fn reclaiming_removes_only_a_stale_lock() {
    let dir = folder();
    let design = dir.path().join("Bracket.sc");
    let file = lock_path(&design);
    let now = now_secs();

    // Nothing there.
    assert_eq!(reclaim_stale(&design, now).unwrap(), None);
    // Dead process: removed, and the old owner is reported.
    let dead = Lock { pid: NO_SUCH_PID, ..theirs(now) };
    write(&design, &dead).unwrap();
    assert_eq!(reclaim_stale(&design, now).unwrap(), Some((dead.clone(), StaleReason::DeadProcess)));
    assert!(!file.exists());
    // Expired: removed.
    let expired = Lock { pid: NO_SUCH_PID, refreshed: now - STALE_SECS - 10, ..theirs(now) };
    write(&design, &expired).unwrap();
    assert_eq!(reclaim_stale(&design, now).unwrap().map(|(_, r)| r), Some(StaleReason::Expired));
    assert!(!file.exists());
    // Unknown (another computer's fresh lock) and this process's own, fresh or not: all stay.
    for keep in [Lock { host: "WORKSHOP-PC".into(), ..theirs(now) }, Lock::mine(now), Lock { refreshed: 0, ..Lock::mine(now) }] {
        write(&design, &keep).unwrap();
        assert_eq!(reclaim_stale(&design, now).unwrap(), None, "{keep:?}");
        assert_eq!(read(&design), Some(keep));
    }
    // A file that is not a lock is never removed, and a stale lock written over it is replaced
    // by a fresh one atomically, as an open does.
    std::fs::write(&file, b"not a lock").unwrap();
    assert_eq!(reclaim_stale(&design, now).unwrap(), None);
    assert!(file.exists());
    write(&design, &dead).unwrap();
    write(&design, &Lock::mine(now)).unwrap();
    assert!(read(&design).is_some_and(|l| l.is_mine()));
}

#[test]
fn the_lock_files_of_a_folder_are_listed_by_name_without_its_subfolders() {
    let dir = folder();
    let now = now_secs();
    let a = dir.path().join("A.sc");
    let b = dir.path().join("B.solidcraft");
    write(&b, &Lock::mine(now)).unwrap();
    write(&a, &Lock { pid: NO_SUCH_PID, ..theirs(now) }).unwrap();
    std::fs::write(dir.path().join(".~Broken.sc.lock"), b"{ nope").unwrap();
    // Not locks: other files, a lock-named folder, a bare `.~.lock`, and a lock in a subfolder.
    std::fs::write(dir.path().join("A.sc"), b"design").unwrap();
    std::fs::write(dir.path().join("notes.lock"), b"x").unwrap();
    std::fs::write(dir.path().join(".~.lock"), b"x").unwrap();
    std::fs::create_dir(dir.path().join(".~Folder.sc.lock")).unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    write(&dir.path().join("sub").join("C.sc"), &Lock::mine(now)).unwrap();

    let (found, truncated) = lock_files_in(dir.path()).unwrap();
    assert!(!truncated);
    let names: Vec<&str> = found.iter().map(|f| f.design.as_str()).collect();
    assert_eq!(names, ["A.sc", "B.solidcraft", "Broken.sc"]);
    assert_eq!(found[0].lock.as_ref().map(|l| l.pid), Some(NO_SUCH_PID));
    assert!(found[1].lock.as_ref().is_some_and(Lock::is_mine));
    assert!(found[2].lock.is_none(), "a file that is not a lock reads as none");
    assert_eq!(found[0].file, lock_path(&a));
    assert!(lock_files_in(&dir.path().join("missing")).is_err());
    assert!(is_lock_name(".~a.lock") && !is_lock_name(".~.lock") && !is_lock_name("a.lock") && !is_lock_name(".~a.txt"));
}

#[test]
fn statuses_and_reasons_have_their_words() {
    assert_eq!(LockStatus::Live.key(), "live");
    assert_eq!(LockStatus::Unknown.key(), "unknown");
    assert_eq!(LockStatus::Stale(StaleReason::Expired).key(), "stale");
    assert_eq!(
        [StaleReason::Expired, StaleReason::DeadProcess, StaleReason::RecycledPid].map(StaleReason::key),
        ["expired", "dead_process", "recycled_pid"]
    );
}

/// A design whose name is as long as a file system allows still gets a lock, under a shorter name
/// of its own; a short name's lock keeps the name it always had.
#[test]
fn a_design_with_a_very_long_name_is_locked() {
    let folder = folder();
    let [a, b] = ["x", "y"].map(|end| folder.path().join(format!("{}{end}.sc", "l".repeat(251))));
    let lock = Lock::mine(now_secs());
    write(&a, &lock).unwrap();
    assert_eq!(read(&a), Some(lock));
    assert_eq!(read(&b), None);
    assert!(lock_path(&a).file_name().unwrap().len() <= 255);
    assert_eq!(lock_path(Path::new("plate.sc")), Path::new(".~plate.sc.lock"));
}

#[test]
fn cache_rewrites_keep_identical_content_files_distinct_by_path() {
    let dir = folder();
    let a = dir.path().join("a.sc");
    let b = dir.path().join("b.sc");
    let before = b"same initial container bytes";
    std::fs::write(&a, before).unwrap();
    std::fs::write(&b, before).unwrap();

    let known_a = stamp(&a.to_string_lossy()).unwrap().with_bytes(before);
    let known_b = stamp(&b.to_string_lossy()).unwrap().with_bytes(before);

    let after_a_bytes = b"warmed copy A with extra cache payload";
    let after_b_bytes = b"warmed copy B with different cache payload";
    std::fs::write(&a, after_a_bytes).unwrap();
    std::fs::write(&b, after_b_bytes).unwrap();

    let after_a = stamp(&a.to_string_lossy()).unwrap().with_bytes(after_a_bytes);
    let after_b = stamp(&b.to_string_lossy()).unwrap().with_bytes(after_b_bytes);

    note_cache_rewrite(&a, before, after_a);
    note_cache_rewrite(&b, before, after_b);

    assert!(!changed_since(&a.to_string_lossy(), &known_a), "warming b with same initial bytes must not evict a's cache rewrite");
    assert!(!changed_since(&b.to_string_lossy(), &known_b), "b's own cache rewrite must stay tracked");

    std::fs::write(&a, b"external edit after cache warm").unwrap();
    assert!(changed_since(&a.to_string_lossy(), &known_a), "external edit after cache warm must still be detected");
}
