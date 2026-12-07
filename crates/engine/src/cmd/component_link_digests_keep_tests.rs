//! #28206: a save forgets only the cached linked-file digests it could have made wrong (the files
//! it wrote, under any name they have), where it used to forget them all. The old forget is kept
//! here as the reference: after either one, every lookup gives the digests of the bytes on disk.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;
use solidcraft_derive::json;

use super::{
    DIGESTS_SIZE, DigestCache, DigestEntry, FILE_DIGEST_TEST_LOCK, FILE_HASH_COMPUTED, FileDigests, LruCache, absolute, clear_file_digests,
    digests_cache, file_digests, forget_written_digests,
};
use crate::Session;

/// The forget a save did before #28206, as it was: a new generation, and every entry goes.
fn old_forget(cache: &mut DigestCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.entries.clear();
}

fn new_cache() -> DigestCache {
    DigestCache { generation: 0, entries: LruCache::new(DIGESTS_SIZE) }
}

fn hashed() -> usize {
    FILE_HASH_COMPUTED.with(std::cell::Cell::get)
}

fn reset_hashed() {
    FILE_HASH_COMPUTED.with(|n| n.set(0));
}

/// A small xorshift: the same inputs on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A file on the model's disk: what it holds, when it was last written (in ticks of the file
/// system's clock, so two writes can share one) and its length.
#[derive(Clone, Copy)]
struct Disk {
    content: u64,
    tick: u64,
    len: u64,
}

/// Names of files on the model's disk. A name is a file of its own, a hard link (another name of
/// the same file: the same index in `names`) or a symbolic link to another name (`follows`).
struct World {
    files: Vec<Disk>,
    names: Vec<usize>,
    follows: Vec<Option<usize>>,
}

impl World {
    /// The name a symbolic link at `name` leads to, else `name`.
    fn target(&self, name: usize) -> usize {
        self.follows[name].unwrap_or(name)
    }

    fn file(&self, name: usize) -> Disk {
        self.files[self.names[self.target(name)]]
    }

    fn add(&mut self, disk: Disk) -> usize {
        self.files.push(disk);
        self.files.len() - 1
    }
}

fn path_of(name: usize) -> PathBuf {
    absolute(Path::new(&format!("model-28206/name-{name}.sc")))
}

fn stamp(disk: Disk) -> (std::time::SystemTime, u64) {
    (UNIX_EPOCH + Duration::from_millis(disk.tick), disk.len)
}

fn digests(content: u64, any: bool) -> FileDigests {
    if any {
        FileDigests { content: None, whole: Some(format!("{content:016x}")) }
    } else {
        FileDigests { content: Some(format!("content-v1:{content:016x}")), whole: None }
    }
}

fn entry(disk: Disk, any: bool) -> DigestEntry {
    DigestEntry { stamp: stamp(disk), bytes_hash: disk.content, digests: digests(disk.content, any), link_paths: None }
}

/// What a lookup of `name` gives, as [`super::lookup_cached_sha256`] decides: the entry while the
/// file has the time and length it was stored with, else the file read again (`reads`).
fn look(cache: &mut DigestCache, world: &World, name: usize, any: bool, reads: &mut usize) -> FileDigests {
    let now = world.file(name);
    if let Some(entry) = cache.entries.get(&(path_of(name), any))
        && entry.stamp == stamp(now)
    {
        return entry.digests.clone();
    }
    *reads += 1;
    digests(now.content, any)
}

fn fresh(next: &mut u64) -> u64 {
    *next += 1;
    *next
}

/// `count` names over few files, with hard and symbolic links, few lengths and few ticks, so a
/// rewrite often keeps the time and length the file had.
fn world(rng: &mut Rng, count: usize, next: &mut u64) -> World {
    let mut w = World { files: Vec::new(), names: Vec::new(), follows: Vec::new() };
    for name in 0..count {
        let pick = rng.below(4);
        let other = if name > 0 { w.target(rng.below(name as u64) as usize) } else { 0 };
        if name > 0 && pick == 0 {
            let file = w.names[other];
            w.names.push(file);
            w.follows.push(None);
        } else if name > 0 && pick == 1 {
            let file = w.names[other];
            w.names.push(file);
            w.follows.push(Some(other));
        } else {
            let file = w.add(Disk { content: fresh(next), tick: rng.below(3), len: 1 + rng.below(4) });
            w.names.push(file);
            w.follows.push(None);
        }
    }
    w
}

/// Write new bytes through `name`: in place (every name of the file sees them, as on the document
/// portal), or as a new file that the name, or where its link leads, then names (an atomic save).
/// The time and the length stay as they were half of the time. Returns the file replaced.
fn write(w: &mut World, rng: &mut Rng, name: usize, in_place: bool, next: &mut u64) -> usize {
    let target = w.target(name);
    let old = w.names[target];
    let was = w.files[old];
    let disk = Disk { content: fresh(next), tick: was.tick + rng.below(2), len: if rng.below(2) == 0 { was.len } else { 1 + rng.below(4) } };
    if in_place {
        w.files[old] = disk;
    } else {
        let file = w.add(disk);
        w.names[target] = file;
    }
    old
}

/// One save as `write_bytes` makes it: the drawings kept in files of their own, then the design,
/// atomically with its `.bak` (the old file under that name, or a copy of it), or everything in
/// place on the document portal. The files written are told apart, as a real save's are; the
/// `.bak` may be the name of a symbolic link a drawing is written through. Returns what
/// [`crate::cmd::file::files_to_write`] lists (each name and, before the save, where it leads) and
/// [`crate::cmd::file::measure_written`] measures afterwards.
fn save(w: &mut World, rng: &mut Rng, next: &mut u64) -> Vec<(PathBuf, u64)> {
    let count = w.names.len();
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..count).rev() {
        order.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let want = 1 + rng.below(3) as usize;
    let mut targets: Vec<usize> = Vec::new();
    let mut chosen: Vec<usize> = Vec::new();
    for &name in &order {
        if chosen.len() == want {
            break;
        }
        if !targets.contains(&w.target(name)) {
            targets.push(w.target(name));
            chosen.push(name);
        }
    }
    let Some((&design, drawings)) = chosen.split_last() else { return Vec::new() };
    let Some(&backup) = order.iter().find(|&&name| !targets.contains(&name) && name != design) else { return Vec::new() };
    let mut written: Vec<usize> = Vec::new();
    for &name in &chosen {
        written.extend([name, w.target(name)]);
    }
    written.push(backup);
    let portal = rng.below(4) == 0;
    for &drawing in drawings {
        write(w, rng, drawing, portal, next);
    }
    let old = write(w, rng, design, portal, next);
    if !portal {
        // The `.bak` replaces whatever had that name, a symbolic link included.
        let file = if rng.below(2) == 0 {
            old
        } else {
            let was = w.files[old];
            w.add(Disk { tick: was.tick + rng.below(2), ..was })
        };
        w.follows[backup] = None;
        w.names[backup] = file;
    }
    written.into_iter().map(|name| (path_of(name), w.file(name).len)).collect()
}

/// Random designs, links and saves (fixed seed): after the new forget every lookup gives what it
/// gives after the old one, which reads every file again.
#[test]
fn every_lookup_after_a_save_gives_what_forgetting_everything_gives() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut next = 0;
    let (mut old_reads, mut new_reads, mut paths_only_wrong) = (0, 0, 0);
    for _ in 0..3000 {
        let count = 2 + rng.below(15) as usize;
        let mut w = world(&mut rng, count, &mut next);
        let mut stored: Vec<((PathBuf, bool), DigestEntry)> = Vec::new();
        for name in 0..count {
            for any in [false, true] {
                if rng.below(3) != 0 {
                    stored.push(((path_of(name), any), entry(w.file(name), any)));
                }
            }
        }
        let filled = |generation: u64| {
            let mut cache = new_cache();
            cache.generation = generation;
            for (key, entry) in &stored {
                cache.entries.insert(key.clone(), entry.clone());
            }
            cache
        };
        let generation = rng.below(4).wrapping_sub(2);
        let (mut old, mut new, mut paths_only) = (filled(generation), filled(generation), filled(generation));
        let written = save(&mut w, &mut rng, &mut next);
        old_forget(&mut old);
        new.forget_written(&written);
        // A forget by path alone misses the other names of a file written.
        let paths: Vec<PathBuf> = written.iter().map(|(path, _)| path.clone()).collect();
        paths_only.entries.retain(|(file, _), _| !paths.contains(file));
        assert_eq!(new.generation, old.generation, "an overlapping read still publishes nothing");
        for name in 0..count {
            for any in [false, true] {
                let before = look(&mut old, &w, name, any, &mut old_reads);
                assert_eq!(look(&mut new, &w, name, any, &mut new_reads), before, "name {name} any {any} written {written:?}");
                if look(&mut paths_only, &w, name, any, &mut 0) != before {
                    paths_only_wrong += 1;
                }
            }
        }
    }
    assert!(paths_only_wrong > 0, "the inputs reach a written file under another name with the same time and length");
    assert!(new_reads < old_reads, "files no save wrote are not read again: {new_reads} of {old_reads}");
}

/// The cases the forget is for, one at a time, and the files it leaves alone.
#[test]
fn a_written_file_goes_under_every_name_and_other_files_stay() {
    let at = |tick: u64, len: u64| (UNIX_EPOCH + Duration::from_millis(tick), len);
    let written = absolute(Path::new("edge-28206/design.sc"));
    let names =
        ["design.sc", "hard-link.sc", "same-length.sc", "other-length.sc", "other-time.sc"].map(|n| absolute(&Path::new("edge-28206").join(n)));
    let stamps = [at(5, 40), at(5, 40), at(1, 40), at(5, 41), at(9, 7)];
    let mut cache = new_cache();
    for (name, stamp) in names.iter().zip(stamps) {
        for any in [false, true] {
            let digests = FileDigests { content: None, whole: Some(name.to_string_lossy().into_owned()) };
            cache.entries.insert((name.clone(), any), DigestEntry { stamp, bytes_hash: 0, digests, link_paths: None });
        }
    }
    // The design written again with the time and length it had: its entry, the one of its hard
    // link, and (to be safe) the one of another file of that length go.
    cache.forget_written(&[(written.clone(), 40)]);
    let kept: Vec<&PathBuf> = names.iter().filter(|name| cache.entries.peek(&(name.to_path_buf(), false)).is_some()).collect();
    assert_eq!(kept, [&names[3], &names[4]]);
    assert_eq!(cache.entries.len(), 4, "both kinds of entry (`any`) alike");
    assert_eq!(cache.generation, 1);
    // An entry under the written path goes whatever its length.
    cache.forget_written(&[(names[3].clone(), 1)]);
    assert!(cache.entries.peek(&(names[3].clone(), true)).is_none());
    assert!(cache.entries.peek(&(names[4].clone(), true)).is_some());
    // Nothing written: every entry stays, and the generation still moves on, past the last one.
    cache.generation = u64::MAX;
    cache.forget_written(&[]);
    assert_eq!((cache.generation, cache.entries.len()), (0, 2));
    let mut old = new_cache();
    old.generation = u64::MAX;
    old_forget(&mut old);
    assert_eq!(old.generation, 0);
}

fn order<V>(cache: &LruCache<u32, V>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = cache.head;
    while let Some(idx) = at {
        let node = cache.nodes[idx].as_ref().unwrap();
        out.push(node.key);
        at = node.next;
    }
    out
}

/// What `retain` keeps stays in its use order, and the slots it frees are used again.
#[test]
fn retain_keeps_the_use_order_and_frees_the_slots() {
    let mut cache = LruCache::new(5);
    for key in 1..=5u32 {
        cache.insert(key, key * 10);
    }
    cache.get(&2);
    assert_eq!(order(&cache), [2, 5, 4, 3, 1]);
    cache.retain(|key, value| key.is_multiple_of(2) && *value == key * 10);
    assert_eq!(order(&cache), [2, 4]);
    assert_eq!((cache.len(), cache.tail), (2, cache.map.get(&4).copied()));
    for key in 6..=9u32 {
        cache.insert(key, key * 10);
    }
    // Room for three more, then the oldest kept one goes first.
    assert_eq!(order(&cache), [9, 8, 7, 6, 2]);
    assert_eq!(cache.nodes.len(), 5, "freed slots are used again");
    cache.retain(|_, _| false);
    assert_eq!((cache.len(), cache.head, cache.tail), (0, None, None));
    cache.insert(1, 1);
    assert_eq!(order(&cache), [1]);
    let mut empty: LruCache<u32, u32> = LruCache::new(0);
    empty.retain(|_, _| true);
    assert_eq!(empty.len(), 0);
}

/// On disk: a file written in place with the time and length it had (the document portal, or a
/// quick save) is read again under its own name and its hard link's, while a file of another
/// length is not read at all. The old forget read all four again, to the same digests.
#[test]
fn a_rewrite_keeping_time_and_length_is_read_again_and_other_files_are_not() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| dir.path().join(name);
    let (x, link, other, same) = (file("x.step"), file("link.step"), file("other.step"), file("same.step"));
    std::fs::write(&x, b"first-x!").unwrap();
    std::fs::hard_link(&x, &link).unwrap();
    std::fs::write(&other, b"another length").unwrap();
    std::fs::write(&same, b"8 bytes!").unwrap();
    let all = [&x, &link, &other, &same];
    let stamp_of = |path: &Path| solidcraft_io::vfs::stamp(&path.to_string_lossy()).unwrap();

    let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_file_digests();
    reset_hashed();
    for path in all {
        assert!(file_digests(path, None, true, false).is_some());
    }
    assert_eq!(hashed(), 4);

    let before = stamp_of(&x);
    std::fs::write(&x, b"second-x").unwrap();
    std::fs::File::options().write(true).open(&x).unwrap().set_modified(before.0).unwrap();
    assert_eq!((stamp_of(&x), stamp_of(&link)), (before, before), "the rewrite keeps the time and the length");
    let now = FileDigests::of(b"second-x", true);
    // The time-and-length check alone still takes the old digest: what forgetting is for.
    assert_ne!(file_digests(&x, None, true, false), Some(now.clone()));

    forget_written_digests(Some(&[(x.clone(), 8)][..]));
    reset_hashed();
    let new: Vec<Option<FileDigests>> = all.iter().map(|path| file_digests(path, None, true, false)).collect();
    assert_eq!(hashed(), 3, "the file, its hard link and the file of its length are read again; the other is not");
    assert_eq!(new[0], Some(now.clone()));
    assert_eq!(new[1], Some(now));

    old_forget(&mut digests_cache().lock().unwrap());
    reset_hashed();
    let old: Vec<Option<FileDigests>> = all.iter().map(|path| file_digests(path, None, true, false)).collect();
    assert_eq!(hashed(), 4);
    assert_eq!(new, old);
    drop(_digest_guard);
}

/// An unmeasured save (a written file that couldn't be measured) forgets every entry, as before.
#[test]
fn a_save_that_could_not_be_measured_forgets_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept.step");
    std::fs::write(&path, b"kept").unwrap();
    let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(file_digests(&path, None, true, false).is_some());
    let generation = digests_cache().lock().unwrap().generation;
    forget_written_digests(None);
    let cache = digests_cache().lock().unwrap();
    assert_eq!(cache.generation, generation.wrapping_add(1));
    // Other tests may store entries of their own meanwhile; this one is gone.
    assert!(cache.entries.peek(&(absolute(&path), true)).is_none());
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// An assembly of `parts` linked parts, saved twice (so its `.bak` is there), and the files the
/// last save wrote.
fn assembly(dir: &Path, parts: usize) -> (Session, Vec<(PathBuf, u64)>) {
    let asm = dir.join("asm.sc");
    let mut s = Session::default();
    for i in 0..parts {
        let part = dir.join(format!("part-{i}.sc"));
        save_box(&part, 5.0 + i as f64);
        run(&mut s, "component.insert_design", json!({"path": part, "name": format!("P{i}"), "translate": [30 * i, 0, 0]}));
    }
    let written = |s: &Session| super::super::file::measure_written(super::super::file::files_to_write(s, &asm.to_string_lossy()));
    run(&mut s, "file.save", json!({"path": asm}));
    assert!(written(&s).is_none(), "the first save has no `.bak` yet");
    run(&mut s, "file.save", json!({}));
    let written = written(&s).unwrap();
    let asm_len = std::fs::metadata(&asm).unwrap().len();
    assert!(written.contains(&(asm.clone(), asm_len)), "{written:?}");
    (s, written)
}

/// The links listed once the cache is cold, then after a save with the new forget and with the
/// old one: the re-hashes of each (cold, old forget, new forget). The three listings agree.
fn links_after_a_save(s: &mut Session, written: &[(PathBuf, u64)]) -> (usize, usize, usize) {
    let _digest_guard = FILE_DIGEST_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_file_digests();
    reset_hashed();
    let listed = run(s, "component.links", json!({}));
    let cold = hashed();
    forget_written_digests(Some(written));
    reset_hashed();
    let kept = run(s, "component.links", json!({}));
    let after = hashed();
    old_forget(&mut digests_cache().lock().unwrap());
    reset_hashed();
    let all = run(s, "component.links", json!({}));
    let before = hashed();
    assert_eq!(kept, listed);
    assert_eq!(all, listed);
    (cold, before, after)
}

/// Saving an assembly reads none of its linked parts again; the old forget read every one.
#[test]
fn saving_an_assembly_keeps_the_digests_of_its_parts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, written) = assembly(dir.path(), 3);
    let (cold, before, after) = links_after_a_save(&mut s, &written);
    assert!(cold >= 3, "each part is hashed once the cache is cold: {cold}");
    assert_eq!((before, after), (cold, 0), "re-hashes after the save, old forget then new");
}

/// Through the real save: a part saved again with a change shows as changed, the other part not.
#[test]
fn a_part_saved_again_shows_as_changed_and_the_other_part_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.sc"), dir.path().join("b.sc"));
    save_box(&a, 5.0);
    save_box(&b, 6.0);
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": a, "name": "A"}));
    run(&mut s, "component.insert_design", json!({"path": b, "name": "B", "translate": [40, 0, 0]}));
    let changed = |s: &mut Session| -> Vec<(String, Value)> {
        let listed = run(s, "component.links", json!({}));
        listed["links"].as_array().unwrap().iter().map(|row| (row["name"].as_str().unwrap().to_string(), row["changed"].clone())).collect()
    };
    assert_eq!(changed(&mut s), [("A".to_string(), json!(false)), ("B".to_string(), json!(false))]);
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": b}));
    run(&mut part, "solid.sphere", json!({"diameter": 4}));
    run(&mut part, "file.save", json!({}));
    assert_eq!(changed(&mut s), [("A".to_string(), json!(false)), ("B".to_string(), json!(true))]);
}

/// The model's lookups after a save writing a design (with its `.bak`) and a drawing, out of a
/// full cache of 2048 linked files of their own lengths: (old forget, new forget).
fn full_cache_reads() -> (usize, usize) {
    let mut rng = Rng(0x2820_6282_0628_2062);
    let mut next = 0;
    let mut w = World { files: Vec::new(), names: Vec::new(), follows: Vec::new() };
    for _ in 0..DIGESTS_SIZE {
        let file = w.add(Disk { content: fresh(&mut next), tick: rng.below(1 << 20), len: 1 + rng.below(1 << 20) });
        w.names.push(file);
        w.follows.push(None);
    }
    let (mut old, mut new) = (new_cache(), new_cache());
    for name in 0..DIGESTS_SIZE {
        old.entries.insert((path_of(name), false), entry(w.file(name), false));
        new.entries.insert((path_of(name), false), entry(w.file(name), false));
    }
    write(&mut w, &mut rng, 2, false, &mut next);
    let replaced = write(&mut w, &mut rng, 0, false, &mut next);
    w.names[1] = replaced;
    let written: Vec<(PathBuf, u64)> = [0, 0, 1, 2].into_iter().map(|name| (path_of(name), w.file(name).len)).collect();
    old_forget(&mut old);
    new.forget_written(&written);
    let (mut before, mut after) = (0, 0);
    for name in 0..DIGESTS_SIZE {
        let was = look(&mut old, &w, name, false, &mut before);
        assert_eq!(look(&mut new, &w, name, false, &mut after), was);
    }
    (before, after)
}

#[test]
fn a_save_reads_again_only_the_files_it_wrote_out_of_a_full_cache() {
    let (before, after) = full_cache_reads();
    assert_eq!(before, DIGESTS_SIZE);
    assert!(after >= 3 && before >= 100 * after, "{before} -> {after}");
}

/// `cargo test -p solidcraft-engine --lib cmd::component_link::digests_keep_tests::bench -- --ignored --nocapture`
#[test]
#[ignore = "prints the counts; run by hand"]
fn bench() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, written) = assembly(dir.path(), 12);
    let (_, links_before, links_after) = links_after_a_save(&mut s, &written);
    let (cache_before, cache_after) = full_cache_reads();
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (scenario, before, after) in [
        ("component.links after saving an assembly of 12 linked parts (file re-hashes)", links_before, links_after),
        ("lookups after a save, 2048 cached files (files read again)", cache_before, cache_after),
    ] {
        println!("| {scenario} | {before} | {after} | {}x |", before / after.max(1));
    }
}
