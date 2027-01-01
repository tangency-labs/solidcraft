//! #28120: the app calls [`super::apply_policy`] every frame. It now copies the plugins turned off
//! and the approvals only when they differ; these tests compare it with `apply_policy` as it was
//! before.

use super::{apply_policy, host_limits};
use crate::prefs::Prefs;
use solidcraft_engine::Session;
use solidcraft_engine::plugin::{FileGrant, Grants, HostLimits};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

thread_local! {
    /// Entries (plugin ids turned off, approvals) `apply_policy` copied into the session, on this
    /// thread.
    static ENTRIES_COPIED: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn count(entries: usize) {
    ENTRIES_COPIED.with(|c| c.set(c.get() + entries));
}

/// The entries copied since the last call.
fn take() -> usize {
    ENTRIES_COPIED.with(|c| c.replace(0))
}

/// `apply_policy` before #28120, word for word but for the count of the entries it copies.
fn old_apply_policy(session: &mut Session, preferences: &Prefs) {
    count(preferences.disabled_plugins.len());
    session.disabled_plugins.clone_from(&preferences.disabled_plugins);
    session.plugin_limits = host_limits(preferences);
    count(preferences.plugin_grants.len());
    session.plugin_state.grants.clone_from(&preferences.plugin_grants);
}

/// One frame's policy, on the old path or the new one.
fn apply(old: bool, session: &mut Session, preferences: &Prefs) {
    if old { old_apply_policy(session, preferences) } else { apply_policy(session, preferences) }
}

/// The policy `session` holds, to the byte: the approvals as JSON, which spells each folder out.
fn policy(session: &Session) -> (Vec<String>, HostLimits, String) {
    let grants = serde_json::to_string(&session.plugin_state.grants).unwrap();
    (session.disabled_plugins.iter().cloned().collect(), session.plugin_limits, grants)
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

fn random_grants(rng: &mut Rng, base: &Path) -> Grants {
    let mut grants = Grants {
        package_hash: Some(format!("{:064x}", rng.next())),
        commands: (rng.below(2) == 0).then(|| [format!("drawing.command{}", rng.below(8))].into()),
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
    if rng.below(4) == 0 {
        grants.fuel = Some(1 + rng.next() % 1000);
    }
    grants
}

/// The first folder of `grants` spelt with a trailing separator, or without the one it has: the
/// same `Path`, other bytes.
fn respell(grants: &mut Grants) {
    if let Some(grant) = grants.folders.first_mut() {
        let spelt = grant.folder.to_string_lossy().into_owned();
        grant.folder = match spelt.strip_suffix(std::path::MAIN_SEPARATOR) {
            Some(trimmed) => PathBuf::from(trimmed),
            None => PathBuf::from(spelt + std::path::MAIN_SEPARATOR_STR),
        };
    }
}

fn approved(groups: &[&str], folder: &Path) -> Grants {
    Grants {
        package_hash: Some("a".repeat(64)),
        command_groups: groups.iter().map(|g| g.to_string()).collect(),
        folders: vec![FileGrant { name: "work".into(), folder: folder.to_path_buf(), read: true, write: false }],
        ..Default::default()
    }
}

/// Preferences and session policies changing at random, with frames where nothing changed in
/// between: the old and the new `apply_policy` leave the session the same, to the byte.
#[test]
fn apply_policy_matches_the_old_one_on_random_frames() {
    let base = std::env::temp_dir().join("sc-plugin-policy");
    let ids = ["gears", "bolts", "nuts", "cams"];
    for seed in [0x2812_0000_0000_0001_u64, 0x2812_0bad_5eed_0002, 0x2812_ffff_0000_0003] {
        let mut rng = Rng(seed);
        let (mut old, mut new) = (Session::default(), Session::default());
        let mut prefs = Prefs::default();
        for step in 0..400 {
            let id = ids[rng.below(ids.len() as u64)].to_string();
            match rng.below(10) {
                0 => {
                    prefs.plugin_grants.insert(id, random_grants(&mut rng, &base));
                }
                1 => {
                    prefs.plugin_grants.remove(&id);
                }
                2 => {
                    if !prefs.disabled_plugins.remove(&id) {
                        prefs.disabled_plugins.insert(id);
                    }
                }
                3 => prefs.plugin_max_fuel = 1 + rng.next() % 1000,
                4 => {
                    if let Some(grants) = prefs.plugin_grants.get_mut(&id) {
                        respell(grants);
                    }
                }
                // A command changed the session's policy, not the preferences.
                5 => {
                    let grants = random_grants(&mut rng, &base);
                    for session in [&mut old, &mut new] {
                        session.plugin_state.grants.insert(id.clone(), grants.clone());
                    }
                }
                6 => {
                    for session in [&mut old, &mut new] {
                        session.disabled_plugins.insert(id.clone());
                        if let Some(grants) = session.plugin_state.grants.get_mut(&id) {
                            respell(grants);
                        }
                    }
                }
                // Most frames change nothing.
                _ => {}
            }
            apply(true, &mut old, &prefs);
            apply(false, &mut new, &prefs);
            assert_eq!(policy(&old), policy(&new), "seed {seed:#x} step {step}");
            assert_eq!(old.plugin_state.grants, new.plugin_state.grants, "seed {seed:#x} step {step}");
        }
    }
}

/// A folder spelt another way is an equal `Grants`, so `!=` alone would keep the session's
/// spelling; the session takes the preferences' bytes, as the old copy did.
#[test]
fn a_folder_spelt_another_way_is_copied() {
    let base = std::env::temp_dir().join("sc-plugin-policy-spelling");
    let mut prefs = Prefs::default();
    prefs.plugin_grants.insert("gears".into(), approved(&["file"], &base));
    for old in [true, false] {
        let mut session = Session::default();
        session.plugin_state.grants.clone_from(&prefs.plugin_grants);
        let mut respelt = prefs.clone();
        respell(respelt.plugin_grants.get_mut("gears").unwrap());
        assert_eq!(respelt.plugin_grants, session.plugin_state.grants, "`Path` compares components");
        take();
        apply(old, &mut session, &respelt);
        assert_eq!(policy(&session).2, serde_json::to_string(&respelt.plugin_grants).unwrap(), "old path: {old}");
        assert_eq!(take(), 1, "old path: {old}");
    }
}

/// [`super::same_grants`] compares as bytes the one field `==` does not. A new field of `Grants`
/// or `FileGrant` stops this test from building, until it is checked there too.
#[test]
fn same_grants_knows_every_field() {
    let Grants { package_hash: _, commands: _, command_groups: _, folders: _, fuel: _, memory_mib: _, input_folder: _ } = Grants::default();
    let FileGrant { name: _, folder: _, read: _, write: _ } = FileGrant { name: String::new(), folder: PathBuf::new(), read: true, write: false };
    let grants = BTreeMap::from([("gears".to_string(), approved(&["file"], &std::env::temp_dir()))]);
    assert!(super::same_grants(&grants, &grants));
    let mut changed = grants.clone();
    changed.get_mut("gears").unwrap().commands = Some(["drawing.create".into()].into());
    assert!(!super::same_grants(&grants, &changed));
    changed.get_mut("gears").unwrap().commands = Some(Default::default());
    assert!(!super::same_grants(&grants, &changed));
}

/// Frames that change nothing: the old `apply_policy` copies every id turned off and every
/// approval each frame, the new one nothing.
#[test]
fn a_frame_that_changes_nothing_copies_nothing() {
    const FRAMES: usize = 100;
    let base = std::env::temp_dir().join("sc-plugin-policy-steady");
    let mut prefs = Prefs::default();
    for i in 0..50 {
        prefs.plugin_grants.insert(format!("p{i}"), approved(&["file"], &base.join(format!("d{i}"))));
    }
    for i in 0..20 {
        prefs.disabled_plugins.insert(format!("off{i}"));
    }
    let mut copied = [0; 2];
    for (slot, old) in [(0, true), (1, false)] {
        let mut session = Session::default();
        apply(old, &mut session, &prefs);
        take();
        for _ in 0..FRAMES {
            apply(old, &mut session, &prefs);
        }
        copied[slot] = take();
    }
    assert_eq!(copied, [FRAMES * 70, 0]);
}

/// Bench, in the dev profile the tests use:
/// `cargo test -p solidcraft-ui-egui --lib plugins::policy_tests::bench -- --ignored --nocapture`
/// Entries `apply_policy` copies over `FRAMES` frames with `K` approvals and 20 plugins turned off,
/// when nothing changes and when one approval changes every tenth frame.
#[test]
#[ignore = "bench, run on its own with --ignored --nocapture"]
fn bench_apply_policy_entries_copied() {
    const FRAMES: usize = 1000;
    let base = std::env::temp_dir().join("sc-plugin-policy-bench");
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (k, every) in [(10, None), (100, None), (256, None), (100, Some(10))] {
        let mut copied = [0; 2];
        for (slot, old) in [(0, true), (1, false)] {
            let mut prefs = Prefs::default();
            for i in 0..k {
                prefs.plugin_grants.insert(format!("p{i}"), approved(&["file"], &base.join(format!("d{i}"))));
            }
            for i in 0..20 {
                prefs.disabled_plugins.insert(format!("off{i}"));
            }
            let mut session = Session::default();
            apply(old, &mut session, &prefs);
            take();
            for frame in 0..FRAMES {
                if every.is_some_and(|n| frame.is_multiple_of(n))
                    && let Some(grants) = prefs.plugin_grants.get_mut("p0")
                    && !grants.command_groups.remove("doc")
                {
                    grants.command_groups.insert("doc".into());
                }
                apply(old, &mut session, &prefs);
            }
            copied[slot] = take();
        }
        let speedup = copied[0].checked_div(copied[1]).map_or_else(|| "no copy left".to_string(), |x| format!("{x}x"));
        let scenario = match every {
            Some(n) => format!("K={k}, 20 off, one change every {n} frames, {FRAMES} frames"),
            None => format!("K={k}, 20 off, no change, {FRAMES} frames"),
        };
        println!("| {scenario} | {} entries copied | {} entries copied | {speedup} |", copied[0], copied[1]);
    }
}
