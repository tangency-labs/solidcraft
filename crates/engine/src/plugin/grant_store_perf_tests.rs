//! #28120: the app calls [`Synced::persist`] every frame. When nothing changed it now returns
//! before copying every plugin id; these tests compare it with `persist` as it was before.

use super::{Synced, delete, folder, write};
use crate::plugin::{FileGrant, Grants};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

thread_local! {
    /// Plugin ids `persist` copied to list the ids it compares, on this thread.
    static IDS_COPIED: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn count(ids: usize) {
    IDS_COPIED.with(|c| c.set(c.get() + ids));
}

/// The ids copied since the last call.
fn take() -> usize {
    IDS_COPIED.with(|c| c.replace(0))
}

/// `Synced::persist` before #28120, word for word but for the count of the ids it copies.
fn old_persist(synced: &mut Synced, plugins: &Path, working: &BTreeMap<String, Grants>) -> Result<(), String> {
    count(working.len() + synced.grants.len());
    let ids: Vec<String> = working.keys().chain(synced.grants.keys()).cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let mut failed = None;
    for id in ids {
        let (now, seen) = (working.get(&id), synced.grants.get(&id));
        if now == seen {
            continue;
        }
        let done = match now {
            Some(grants) => write(plugins, &id, grants),
            None => delete(plugins, &id),
        };
        match done {
            Ok(()) => {
                match now {
                    Some(grants) => synced.grants.insert(id, grants.clone()),
                    None => synced.grants.remove(&id),
                };
                synced.stamp = None;
            }
            Err(e) => {
                failed.get_or_insert(format!("{id}: {e}"));
            }
        }
    }
    failed.map_or(Ok(()), Err)
}

/// One frame's persist, on the old path or the new one.
fn persist(old: bool, synced: &mut Synced, plugins: &Path, working: &BTreeMap<String, Grants>) -> Result<(), String> {
    if old { old_persist(synced, plugins, working) } else { synced.persist(plugins, working) }
}

fn root(name: &str) -> PathBuf {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-grant-store-perf-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// Every file in the store of `plugins`, with its bytes; `None` when there is no store.
fn contents(plugins: &Path) -> Option<BTreeMap<String, Vec<u8>>> {
    let entries = std::fs::read_dir(folder(plugins)).ok()?;
    Some(entries.map(|e| e.unwrap()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect())
}

/// A small fixed-seed generator (xorshift64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> usize {
        (self.next() % n) as usize
    }
}

/// Random grants under `base`; one in eight holds no fuel at all (`Some(0)`), which no
/// installation could approve, so writing it fails.
fn random_grants(rng: &mut Rng, base: &Path) -> Grants {
    let mut grants = Grants {
        package_hash: Some(format!("{:064x}", rng.next())),
        programs: Vec::new(),
        command_groups: ["app", "doc", "file", "plugin"].iter().filter(|_| rng.below(2) == 0).map(|g| g.to_string()).collect(),
        ..Default::default()
    };
    for i in 0..rng.below(3) {
        grants.folders.push(FileGrant {
            name: format!("f{i}"),
            folder: base.join(format!("d{}", rng.below(3))),
            read: true,
            write: rng.below(2) == 0,
        });
    }
    match rng.below(8) {
        0 => grants.fuel = Some(0),
        1 => grants.fuel = Some(1000),
        _ => {}
    }
    grants
}

fn approved(groups: &[&str]) -> Grants {
    Grants { package_hash: Some("a".repeat(64)), command_groups: groups.iter().map(|g| g.to_string()).collect(), ..Default::default() }
}

/// Random approvals, changes and revocations, with frames where nothing changed in between: the
/// old and the new `persist` return the same, remember the same and leave the same files.
#[test]
fn persist_matches_the_old_one_on_random_frames() {
    let (old_root, new_root) = (root("random-old"), root("random-new"));
    let base = solidcraft_io::vfs::temp_dir().join("sc-grant-store-perf-folders");
    let ids = ["gears", "bolts", "nuts", "cams", "Bad_Id"];
    for seed in [0x2812_0000_0000_0001_u64, 0x2812_0bad_5eed_0002, 0x2812_ffff_0000_0003] {
        let mut rng = Rng(seed);
        let (mut old, mut new) = (Synced::default(), Synced::default());
        let mut working = BTreeMap::new();
        for step in 0..300 {
            let id = ids[rng.below(ids.len() as u64)];
            match rng.below(8) {
                0 => {
                    working.insert(id.to_string(), random_grants(&mut rng, &base));
                }
                1 => {
                    working.remove(id);
                }
                // Another program deleted the record behind this host's back.
                2 => {
                    assert_eq!(delete(&old_root, id), delete(&new_root, id));
                }
                // The same grants again, as a new copy.
                3 => {
                    if let Some(grants) = working.get(id).cloned() {
                        working.insert(id.to_string(), grants);
                    }
                }
                // Most frames change nothing.
                _ => {}
            }
            let (was, now) = (persist(true, &mut old, &old_root, &working), persist(false, &mut new, &new_root, &working));
            assert_eq!(was, now, "seed {seed:#x} step {step}");
            assert_eq!(old, new, "seed {seed:#x} step {step}");
            assert_eq!(contents(&old_root), contents(&new_root), "seed {seed:#x} step {step}");
        }
    }
    let _ = std::fs::remove_dir_all(old_root);
    let _ = std::fs::remove_dir_all(new_root);
}

/// Equal maps by every `Grants` comparison, whatever else they hold: the old loop skipped each id
/// of them, and the new one returns before it. Neither writes, nor touches what it remembers.
#[test]
fn equal_maps_write_nothing_on_either_path() {
    let base = solidcraft_io::vfs::temp_dir().join("sc-grant-store-perf-edge");
    let mut slash = base.clone().into_os_string();
    slash.push(std::path::MAIN_SEPARATOR_STR);
    let folder_grant =
        |folder: PathBuf| Grants { folders: vec![FileGrant { name: "work".into(), folder, read: true, write: false }], ..approved(&["file"]) };
    let (plain, trailing) = (folder_grant(base.clone()), folder_grant(PathBuf::from(slash)));
    assert_eq!(plain, trailing, "`Path` compares components");
    assert_ne!(plain.folders[0].folder.as_os_str(), trailing.folders[0].folder.as_os_str());
    let invalid = Grants { fuel: Some(0), ..approved(&["everything"]) };
    let stamp = Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000));
    let cases = [
        ("empty", BTreeMap::new(), BTreeMap::new()),
        // The store lost the record (or never had one): neither writes it back.
        ("lost", BTreeMap::from([("gears".to_string(), approved(&["file"]))]), BTreeMap::from([("gears".to_string(), approved(&["file"]))])),
        // A record that could never be written is not tried again.
        ("invalid", BTreeMap::from([("Bad_Id".to_string(), invalid.clone())]), BTreeMap::from([("Bad_Id".to_string(), invalid)])),
        // A folder spelt another way is the same grant to both.
        ("spelling", BTreeMap::from([("gears".to_string(), plain)]), BTreeMap::from([("gears".to_string(), trailing)])),
    ];
    for (name, seen, working) in cases {
        for old in [true, false] {
            let plugins = root(&format!("equal-{name}-{old}"));
            let mut synced = Synced { grants: seen.clone(), stamp };
            assert_eq!(persist(old, &mut synced, &plugins, &working), Ok(()), "{name}");
            assert_eq!(synced, Synced { grants: seen.clone(), stamp }, "{name}: the stamp and the grants are kept");
            assert_eq!(contents(&plugins), None, "{name}: no store is made");
            let _ = std::fs::remove_dir_all(plugins);
        }
    }
}

/// A change is still written, with the same bytes, the same error and the same stamp reset.
#[test]
fn changes_are_written_the_same_on_both_paths() {
    let run = |old: bool| {
        let plugins = root(&format!("changes-{old}"));
        let stamp = Some(std::time::SystemTime::UNIX_EPOCH);
        let mut synced = Synced { grants: BTreeMap::from([("gears".to_string(), approved(&["file"]))]), stamp };
        let working = BTreeMap::from([
            ("bolts".to_string(), approved(&["doc"])),
            ("gears".to_string(), approved(&["file", "doc"])),
            ("Bad_Id".to_string(), approved(&[])),
        ]);
        let result = persist(old, &mut synced, &plugins, &working);
        let out = (result, synced, contents(&plugins));
        let _ = std::fs::remove_dir_all(plugins);
        out
    };
    let (old, new) = (run(true), run(false));
    assert_eq!(old, new);
    let (result, synced, files) = new;
    assert_eq!(result, Err("Bad_Id: `Bad_Id`: not a plugin approval that can be stored".into()));
    assert_eq!(synced.stamp, None, "a write makes the next refresh read the store");
    assert_eq!(files.map(|f| f.into_keys().collect::<Vec<_>>()), Some(vec!["bolts.json".to_string(), "gears.json".to_string()]));
}

/// The command line revokes a plugin (`plugin.revoke` deletes its record): the desktop, whose
/// frames change nothing, takes the revocation in and writes nothing back, on both paths.
#[test]
fn a_revocation_by_the_command_line_is_taken_in_the_same() {
    let run = |old: bool| {
        let plugins = root(&format!("revoke-{old}"));
        let mut desktop = Synced::default();
        let mut desktop_grants = BTreeMap::from([("gears".to_string(), approved(&["file"])), ("bolts".to_string(), approved(&["doc"]))]);
        // `adopt` with no store yet.
        persist(old, &mut desktop, &plugins, &desktop_grants).unwrap();
        let (mut cli, mut cli_grants) = (Synced::default(), BTreeMap::new());
        cli.refresh(&plugins, &mut cli_grants);
        assert_eq!(cli_grants, desktop_grants);
        cli.forget(&plugins, "gears").unwrap();
        cli_grants.remove("gears");
        let mut results = Vec::new();
        for _ in 0..3 {
            results.push(persist(old, &mut desktop, &plugins, &desktop_grants));
            desktop.refresh(&plugins, &mut desktop_grants);
        }
        let out = (results, desktop.grants.clone(), desktop_grants, contents(&plugins));
        let _ = std::fs::remove_dir_all(plugins);
        out
    };
    let (old, new) = (run(true), run(false));
    assert_eq!(old, new);
    let (results, _, working, files) = new;
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(working.keys().collect::<Vec<_>>(), ["bolts"], "the revocation is taken in");
    assert_eq!(files.map(|f| f.into_keys().collect::<Vec<_>>()), Some(vec!["bolts.json".to_string()]), "and not written back");
}

/// `K` approved plugins and frames that change nothing: the old `persist` copies every id twice
/// a frame, the new one none.
#[test]
fn a_frame_that_changes_nothing_copies_no_ids() {
    const FRAMES: usize = 100;
    let working: BTreeMap<String, Grants> = (0..50).map(|i| (format!("p{i}"), approved(&["file"]))).collect();
    let mut copied = [0; 2];
    for (slot, old) in [(0, true), (1, false)] {
        let plugins = root(&format!("steady-{old}"));
        let mut synced = Synced::default();
        persist(old, &mut synced, &plugins, &working).unwrap();
        take();
        for _ in 0..FRAMES {
            persist(old, &mut synced, &plugins, &working).unwrap();
        }
        copied[slot] = take();
        let _ = std::fs::remove_dir_all(plugins);
    }
    assert_eq!(copied, [FRAMES * 100, 0]);
}

/// Bench, in the dev profile the tests use:
/// `cargo test -p solidcraft-engine --lib plugin::grant_store::perf_tests::bench -- --ignored --nocapture`
/// Ids copied by `persist` over `FRAMES` frames with `K` approved plugins, when nothing changes
/// and when one grant changes every tenth frame.
#[test]
#[ignore = "bench, run on its own with --ignored --nocapture"]
fn bench_persist_ids_copied() {
    const FRAMES: usize = 1000;
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (k, every) in [(10, None), (100, None), (256, None), (100, Some(10))] {
        let mut copied = [0; 2];
        for (slot, old) in [(0, true), (1, false)] {
            let plugins = root(&format!("bench-{k}-{}-{old}", every.unwrap_or(0)));
            let mut working: BTreeMap<String, Grants> = (0..k).map(|i| (format!("p{i}"), approved(&["file"]))).collect();
            let mut synced = Synced::default();
            persist(old, &mut synced, &plugins, &working).unwrap();
            take();
            for frame in 0..FRAMES {
                if every.is_some_and(|n| frame.is_multiple_of(n))
                    && let Some(grants) = working.get_mut("p0")
                    && !grants.command_groups.remove("doc")
                {
                    grants.command_groups.insert("doc".into());
                }
                persist(old, &mut synced, &plugins, &working).unwrap();
            }
            copied[slot] = take();
            let _ = std::fs::remove_dir_all(plugins);
        }
        let speedup = copied[0].checked_div(copied[1]).map_or_else(|| "no copy left".to_string(), |x| format!("{x}x"));
        let scenario = match every {
            Some(n) => format!("K={k}, one change every {n} frames, {FRAMES} frames"),
            None => format!("K={k}, no change, {FRAMES} frames"),
        };
        println!("| {scenario} | {} ids copied | {} ids copied | {speedup} |", copied[0], copied[1]);
    }
}
