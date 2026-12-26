//! `inspect.where_used` and `assembly.propagate`: a folder of designs on disk, linked child to
//! subassembly to master, as `component_link.rs`'s tests build them.

use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use super::{Design, analyse};
use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-where-used-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::create_dir_all(dir.join("asm")).unwrap();
    dir
}

/// A 10 x 20 x `height` plate, saved at `path`.
fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

/// A design linking each of `children`, saved at `path`.
fn assembly(path: &Path, children: &[&Path]) {
    let mut s = Session::default();
    for (n, child) in children.iter().enumerate() {
        run(&mut s, "component.insert_design", json!({"path": child, "translate": [n as f64 * 50.0, 0, 0]}));
    }
    run(&mut s, "file.save", json!({"path": path}));
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn open(path: &Path) -> Session {
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The file name a path of a reply ends in.
fn leaf(path: &Value) -> String {
    Path::new(path.as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned()
}

fn leaves(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(leaf).collect()
}

/// `child.sc` linked by `sub.sc`, linked by `master.sc`.
struct Tree {
    root: PathBuf,
    child: PathBuf,
    sub: PathBuf,
    master: PathBuf,
}

/// The folder goes when the test ends, a failed one too.
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn tree(case: &str) -> Tree {
    let root = folder(case);
    let (child, sub, master) = (root.join("parts/child.sc"), root.join("parts/sub.sc"), root.join("asm/master.sc"));
    save_box(&child, 30.0);
    assembly(&sub, &[&child]);
    assembly(&master, &[&sub]);
    Tree { root, child, sub, master }
}

#[test]
fn where_used_lists_direct_and_transitive_parents_children_first() {
    let t = tree("chain");
    let mut s = Session::default();
    let r = run(&mut s, "inspect.where_used", json!({"path": t.child, "root": t.root}));
    assert_eq!(leaves(&r["order"]), ["sub.sc", "master.sc"], "{r}");
    let parents = r["parents"].as_array().unwrap();
    assert_eq!(parents.len(), 2, "{r}");
    assert_eq!((leaf(&parents[0]["path"]), &parents[0]["depth"]), ("sub.sc".to_string(), &json!(1)), "{r}");
    assert_eq!((leaf(&parents[1]["path"]), &parents[1]["depth"]), ("master.sc".to_string(), &json!(2)), "{r}");
    assert_eq!(leaves(&parents[1]["uses"]), ["sub.sc"], "{r}");
    assert_eq!((&r["scanned"], &r["truncated"], &r["unreadable_count"]), (&json!(3), &json!(false), &json!(0)), "{r}");
    // Seen from the subassembly, only the master is above it; nothing is above the master.
    let r = run(&mut s, "inspect.where_used", json!({"path": t.sub, "root": t.root}));
    assert_eq!(leaves(&r["order"]), ["master.sc"], "{r}");
    assert_eq!(r["parents"][0]["depth"], 1, "{r}");
    let r = run(&mut s, "inspect.where_used", json!({"path": t.master, "root": t.root}));
    assert_eq!((&r["parents"], &r["order"]), (&json!([]), &json!([])), "{r}");
    // One level only: the master is left out, and the reply says so.
    let r = run(&mut s, "inspect.where_used", json!({"path": t.child, "root": t.root, "max_depth": 1}));
    assert_eq!(leaves(&r["order"]), ["sub.sc"], "{r}");
    assert!(r["warnings"][0].as_str().unwrap().contains("max_depth"), "{r}");
    // A folder without the master does not see it.
    let r = run(&mut s, "inspect.where_used", json!({"path": t.child, "root": t.root.join("parts")}));
    assert_eq!(leaves(&r["order"]), ["sub.sc"], "{r}");
}

#[test]
fn a_diamond_lists_each_design_once_after_what_it_links() {
    let t = tree("diamond");
    let sub2 = t.root.join("parts/sub2.sc");
    let top = t.root.join("asm/top.sc");
    assembly(&sub2, &[&t.child]);
    // The master links both subassemblies; the top links the master and the first subassembly, so
    // it is two levels above the child by one chain and three by the other.
    assembly(&t.master, &[&t.sub, &sub2]);
    assembly(&top, &[&t.master, &t.sub]);
    let mut s = Session::default();
    let r = run(&mut s, "inspect.where_used", json!({"path": t.child, "root": t.root}));
    let order = leaves(&r["order"]);
    assert_eq!(order.len(), 4, "{r}");
    let at = |name: &str| order.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} missing: {r}"));
    assert!(at("sub.sc") < at("master.sc") && at("sub2.sc") < at("master.sc") && at("master.sc") < at("top.sc"), "{r}");
    let parents = r["parents"].as_array().unwrap();
    let depth = |name: &str| parents.iter().find(|p| leaf(&p["path"]) == name).map(|p| p["depth"].clone()).unwrap();
    assert_eq!((depth("sub.sc"), depth("sub2.sc"), depth("master.sc"), depth("top.sc")), (json!(1), json!(1), json!(2), json!(2)), "{r}");
    assert_eq!(parents.len(), 4, "no design twice: {r}");
}

fn design(name: &str, links: &[&str]) -> Design {
    Design { file: PathBuf::from(name), key: PathBuf::from(name), links: links.iter().map(PathBuf::from).collect() }
}

#[test]
fn a_cycle_is_visited_once_and_comes_last() {
    let designs = [design("a", &["child", "b"]), design("b", &["a"]), design("top", &["child"])];
    let found = analyse(&designs, Path::new("child"), 32);
    assert_eq!(found.parents, [(0, 1), (2, 1), (1, 2)]);
    assert_eq!(found.order, [2, 0, 1], "the top first, the two that wait on each other last");
    assert_eq!((found.in_cycle, found.cut), (2, false));
    // Bounded: the second level is not followed, and it is said to exist.
    let found = analyse(&designs, Path::new("child"), 1);
    assert_eq!(found.parents, [(0, 1), (2, 1)]);
    assert_eq!((found.order, found.in_cycle, found.cut), (vec![0, 2], 0, true));
    // A design that links back to the one asked about is not its own parent.
    let designs = [design("child", &["p"]), design("p", &["child"])];
    let found = analyse(&designs, Path::new("child"), 32);
    assert_eq!((found.parents, found.order, found.in_cycle), (vec![(1, 1)], vec![1], 0));
}

#[test]
fn a_design_that_cannot_be_read_is_named_and_the_scan_goes_on() {
    let t = tree("unreadable");
    std::fs::write(t.root.join("asm/broken.sc"), b"not a design").unwrap();
    std::fs::write(t.root.join("asm/notes.json"), b"{}").unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "inspect.where_used", json!({"path": t.child, "root": t.root}));
    assert_eq!(leaves(&r["order"]), ["sub.sc", "master.sc"], "{r}");
    assert_eq!(r["unreadable_count"], 1, "{r}");
    assert_eq!(leaf(&r["unreadable"][0]["path"]), "broken.sc", "{r}");
    assert_eq!(r["scanned"], 3, "a file that is not a design is not counted: {r}");
}

/// Date the file at `path` `secs` seconds back. A scan keeps nothing of a file written just now:
/// written again within one tick of its file system's clock, it could keep its time and size.
fn date_back(path: &Path, secs: u64) {
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(when).unwrap();
}

/// A second scan of a folder whose designs did not change reads none of them again; after one is
/// saved again, that one alone is read; and the answers stay those of a scan that reads them all.
#[test]
fn a_scan_reads_again_only_the_designs_that_changed() {
    let t = tree("unchanged");
    let other = t.root.join("parts/other.sc");
    save_box(&other, 12.0);
    for file in [&t.child, &t.sub, &t.master, &other] {
        date_back(file, 3600);
    }
    let mut s = Session::default();
    let ask = |s: &mut Session, path: &Path| {
        let before = super::design_link_reads();
        let r = run(s, "inspect.where_used", json!({"path": path, "root": t.root}));
        (super::design_link_reads() - before, r)
    };
    let (reads, first) = ask(&mut s, &t.child);
    assert_eq!(reads, 4, "{first}");
    assert_eq!(leaves(&first["order"]), ["sub.sc", "master.sc"], "{first}");
    assert_eq!(first["scanned"], 4, "{first}");
    let (reads, second) = ask(&mut s, &t.child);
    assert_eq!(reads, 0, "no design changed, none is read again: {second}");
    assert_eq!(second, first);
    // The master is saved again, now linking the other part too.
    assembly(&t.master, &[&t.sub, &other]);
    date_back(&t.master, 1800);
    let (reads, third) = ask(&mut s, &t.child);
    assert_eq!(reads, 1, "only the master changed: {third}");
    assert_eq!(third, first, "the master still links the child through the subassembly");
    let (reads, r) = ask(&mut s, &other);
    assert_eq!(reads, 0, "{r}");
    assert_eq!(leaves(&r["order"]), ["master.sc"], "the master's new link was read: {r}");
}

/// Bench, run by hand: `inspect.where_used` over a chain of 16 designs whose documents hold 4 MB
/// each, the first time and then again with nothing changed.
#[test]
#[ignore = "bench"]
fn where_used_scan_bench() {
    let root = folder("bench");
    let filler = "x".repeat(4 << 20);
    for i in 0..16 {
        let link = if i == 0 { "base.sc".to_string() } else { format!("d{}.sc", i - 1) };
        let file = root.join(format!("parts/d{i}.sc"));
        std::fs::write(&file, json!({"links": {"1": {"path": link}}, "notes": filler}).to_string()).unwrap();
        date_back(&file, 3600);
    }
    let mut s = Session::default();
    let ask = json!({"path": root.join("parts/base.sc"), "root": root});
    let mut times = Vec::new();
    let mut first = Value::Null;
    for _ in 0..5 {
        let started = std::time::Instant::now();
        let r = run(&mut s, "inspect.where_used", ask.clone());
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(r["order"].as_array().map(Vec::len), Some(16), "{r}");
        if first.is_null() {
            first = r;
        } else {
            assert_eq!(r, first);
        }
    }
    let again = times[1..].iter().copied().fold(f64::INFINITY, f64::min);
    println!("WHERE_USED_PERF first_ms={:.1} again_ms={again:.1}", times[0]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_root_that_is_not_a_folder_is_refused() {
    let t = tree("badroot");
    let mut s = Session::default();
    for root in [t.child.clone(), t.root.join("nowhere")] {
        let e = s.execute("inspect.where_used", &json!({"path": t.child, "root": root})).unwrap_err().to_string();
        assert!(e.contains("root"), "{e}");
    }
    for bad in [
        json!({"root": t.root}),
        json!({"path": t.child}),
        json!({"path": t.child, "root": t.root, "max_depth": 0}),
        json!({"path": t.child, "root": t.root, "max_depth": 257}),
    ] {
        assert!(s.execute("inspect.where_used", &bad).is_err(), "{bad}");
        assert!(s.execute("assembly.propagate", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("assembly.propagate", &json!({"path": t.child, "root": t.root, "dry_run": "yes"})).is_err());
}

#[test]
fn the_folder_scope_decides_what_is_read() {
    let t = tree("scope");
    let mut s = Session::default();
    let scope = || solidcraft_io::vfs::PathScope::new([t.root.join("parts")]);
    // The scan stays inside the folders the caller may use: the whole tree is not one of them.
    let outside = solidcraft_io::vfs::scoped(Some(scope()), || s.execute("inspect.where_used", &json!({"path": t.child, "root": t.root})));
    assert!(outside.is_err(), "{outside:?}");
    let outside =
        solidcraft_io::vfs::scoped(Some(scope()), || s.execute("assembly.propagate", &json!({"path": t.child, "root": t.root, "dry_run": false})));
    assert!(outside.is_err(), "{outside:?}");
    // Inside it, the designs there are found; the master, outside, is not looked at.
    let r = solidcraft_io::vfs::scoped(Some(scope()), || s.execute("inspect.where_used", &json!({"path": t.child, "root": t.root.join("parts")})))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(leaves(&r["order"]), ["sub.sc"], "{r}");
}

#[test]
fn a_dry_run_changes_nothing() {
    let t = tree("dry");
    save_box(&t.child, 45.0);
    let stamp = |p: &Path| (std::fs::read(p).unwrap(), std::fs::metadata(p).unwrap().modified().unwrap());
    let files = [&t.child, &t.sub, &t.master];
    let before: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    let features = s.doc.features.len();
    for params in [json!({"path": t.child, "root": t.root}), json!({"path": t.child, "root": t.root, "dry_run": true})] {
        let r = run(&mut s, "assembly.propagate", params);
        assert_eq!(r["dry_run"], true, "{r}");
        let steps = r["steps"].as_array().unwrap();
        assert_eq!(steps.iter().map(|step| step["status"].as_str().unwrap()).collect::<Vec<_>>(), ["planned", "planned"], "{r}");
        assert_eq!(leaves(&json!(steps.iter().map(|step| step["path"].clone()).collect::<Vec<_>>())), ["sub.sc", "master.sc"], "{r}");
        assert_eq!((&r["direct"], &r["transitive"], &r["saved"], &r["problems"]), (&json!(1), &json!(1), &json!(0), &json!(0)), "{r}");
    }
    let after: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    assert!(before == after, "a dry run wrote a file");
    assert_eq!(s.doc.features.len(), features);
}

#[test]
fn propagating_brings_the_subassembly_and_the_master_up_to_date() {
    let t = tree("real");
    assert!((volume(&mut open(&t.master)) - 6000.0).abs() < 1e-6);
    // The child gets taller; nothing above it knows yet.
    save_box(&t.child, 45.0);
    assert!((volume(&mut open(&t.master)) - 6000.0).abs() < 1e-6, "the master still holds the old bodies");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Mine"}));
    let r = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    let steps = r["steps"].as_array().unwrap();
    let status =
        |i: usize| (leaf(&steps[i]["path"]), steps[i]["status"].as_str().unwrap().to_string(), steps[i]["updated"].as_array().unwrap().len());
    assert_eq!(status(0), ("sub.sc".to_string(), "updated".to_string(), 1), "{r}");
    assert_eq!(status(1), ("master.sc".to_string(), "updated".to_string(), 1), "{r}");
    assert_eq!((&r["saved"], &r["problems"], &r["dry_run"]), (&json!(2), &json!(0), &json!(false)), "{r}");
    // The files hold the taller plate, all the way up.
    assert!((volume(&mut open(&t.sub)) - 9000.0).abs() < 1e-6);
    assert!((volume(&mut open(&t.master)) - 9000.0).abs() < 1e-6);
    // The design open in the session is the one it was.
    assert!(s.path.is_none() && (volume(&mut s) - 125.0).abs() < 1e-6);
    // Nothing is left to update.
    let again = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    let statuses: Vec<&str> = again["steps"].as_array().unwrap().iter().map(|step| step["status"].as_str().unwrap()).collect();
    assert_eq!(statuses, ["unchanged", "unchanged"], "{again}");
    assert_eq!(again["saved"], 0, "{again}");
}

#[test]
fn the_design_open_in_the_session_is_skipped_and_the_rest_go_on() {
    let t = tree("open");
    save_box(&t.child, 45.0);
    let master_before = std::fs::read(&t.master).unwrap();
    let mut s = open(&t.master);
    let r = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    let steps = r["steps"].as_array().unwrap();
    assert_eq!((steps[0]["status"].as_str(), steps[1]["status"].as_str()), (Some("updated"), Some("skipped")), "{r}");
    assert!(steps[1]["error"].as_str().unwrap().contains("open in the session"), "{r}");
    assert_eq!((&r["saved"], &r["problems"]), (&json!(1), &json!(1)), "{r}");
    assert_eq!(std::fs::read(&t.master).unwrap(), master_before, "the open design's file is not written");
    assert!(s.path.is_some());
    // Updated in the session, it reads the subassembly that was saved.
    run(&mut s, "component.update_links", json!({}));
    assert!((volume(&mut s) - 9000.0).abs() < 1e-6);
}

/// The app runs a propagation on a scratch copy of its session, off the window thread: the copy
/// has no file of its own, and still skips the design open in the session it copies.
#[test]
fn a_copy_of_the_session_skips_the_design_open_there_too() {
    let t = tree("copy");
    save_box(&t.child, 45.0);
    let master_before = std::fs::read(&t.master).unwrap();
    let s = open(&t.master);
    let mut copy = s.scratch();
    assert!(copy.path.is_none());
    let r = run(&mut copy, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    let steps = r["steps"].as_array().unwrap();
    assert_eq!((steps[0]["status"].as_str(), steps[1]["status"].as_str()), (Some("updated"), Some("skipped")), "{r}");
    assert!(steps[1]["error"].as_str().unwrap().contains("open in the session"), "{r}");
    assert_eq!(std::fs::read(&t.master).unwrap(), master_before, "the open design's file is not written");
}

use std::collections::BTreeSet;

use super::newly_failing;

/// The subassembly links a second part whose file cannot be read, and the child got taller: the
/// subassembly cannot be updated whole, and the master above it would read it as it is.
fn tree_with_a_subassembly_that_cannot_update(case: &str) -> Tree {
    let t = tree(case);
    let other = t.root.join("parts/other.sc");
    save_box(&other, 12.0);
    assembly(&t.sub, &[&t.child, &other]);
    std::fs::write(&other, b"not a design").unwrap();
    save_box(&t.child, 45.0);
    t
}

fn statuses(r: &Value) -> Vec<&str> {
    r["steps"].as_array().unwrap().iter().map(|step| step["status"].as_str().unwrap()).collect()
}

#[test]
fn a_feature_that_recovers_does_not_hide_another_that_newly_fails() {
    let ids = |list: &[u64]| list.iter().copied().collect::<BTreeSet<u64>>();
    // One recovers (3) while another newly fails (7): the counts are equal, the sets are not.
    assert_eq!(newly_failing(&ids(&[3]), &ids(&[7])), [7]);
    assert_eq!(newly_failing(&ids(&[3, 5]), &ids(&[5, 7, 9])), [7, 9]);
    // Nothing new: a feature that was already failing, or that recovers, is not the update's doing.
    assert!(newly_failing(&ids(&[3, 5]), &ids(&[5])).is_empty());
    assert!(newly_failing(&ids(&[3]), &ids(&[3])).is_empty());
    assert!(newly_failing(&ids(&[]), &ids(&[])).is_empty());
}

#[test]
fn the_designs_above_a_failed_one_are_not_updated() {
    let t = tree_with_a_subassembly_that_cannot_update("branch");
    let master_before = std::fs::read(&t.master).unwrap();
    let sub_before = std::fs::read(&t.sub).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    assert_eq!(statuses(&r), ["failed", "skipped"], "{r}");
    let master = &r["steps"][1];
    assert_eq!(leaf(&master["path"]), "master.sc", "{r}");
    assert!(master["error"].as_str().unwrap().contains("not updated"), "{r}");
    assert!(master["error"].as_str().unwrap().contains("sub.sc"), "{r}");
    assert_eq!((&r["saved"], &r["problems"]), (&json!(0), &json!(2)), "{r}");
    // The stopped ancestor is named in a warning, and nothing was written.
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(warnings.iter().any(|w| w.contains("above a design that failed") && w.contains("master.sc")), "{r}");
    assert_eq!(std::fs::read(&t.master).unwrap(), master_before);
    assert_eq!(std::fs::read(&t.sub).unwrap(), sub_before);
}

#[test]
fn a_dry_run_reports_what_a_real_run_finds_and_writes_nothing() {
    let t = tree_with_a_subassembly_that_cannot_update("preview-failed");
    let files = [&t.child, &t.sub, &t.master];
    let stamp = |p: &Path| (std::fs::read(p).unwrap(), std::fs::metadata(p).unwrap().modified().unwrap());
    let before: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    let mut s = Session::default();
    let dry = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root}));
    let after: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    assert!(before == after, "a dry run wrote a file");
    assert_eq!(dry["dry_run"], true, "{dry}");
    let real = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    assert_eq!(statuses(&dry), ["failed", "skipped"], "{dry}");
    for i in 0..2 {
        for key in ["error", "warnings", "updated", "unchanged", "saved"] {
            assert_eq!(dry["steps"][i][key], real["steps"][i][key], "step {i} {key}: {dry} / {real}");
        }
    }
    assert_eq!((&dry["saved"], &dry["problems"]), (&real["saved"], &real["problems"]), "{dry} / {real}");
    assert_eq!(dry["warnings"], real["warnings"], "{dry} / {real}");
}

#[test]
fn a_dry_run_previews_the_update_of_the_first_level() {
    let t = tree("preview");
    save_box(&t.child, 45.0);
    let files = [&t.child, &t.sub, &t.master];
    let stamp = |p: &Path| (std::fs::read(p).unwrap(), std::fs::metadata(p).unwrap().modified().unwrap());
    let before: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    let mut s = Session::default();
    let dry = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root}));
    assert_eq!(statuses(&dry), ["planned", "planned"], "{dry}");
    assert_eq!(dry["steps"][0]["updated"].as_array().map(Vec::len), Some(1), "the subassembly would take the taller plate: {dry}");
    assert_eq!((&dry["steps"][0]["saved"], &dry["saved"]), (&json!(false), &json!(0)), "{dry}");
    let after: Vec<_> = files.iter().map(|p| stamp(p.as_path())).collect();
    assert!(before == after, "a dry run wrote a file");
    let real = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": false}));
    assert_eq!(dry["steps"][0]["updated"], real["steps"][0]["updated"], "{dry} / {real}");
}

#[test]
fn designs_that_cannot_be_read_are_named_in_the_propagation() {
    let t = tree("propagate-unreadable");
    // None: the fields are left out.
    let mut s = Session::default();
    let r = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root}));
    assert!(r.get("unreadable").is_none() && r.get("unreadable_count").is_none(), "{r}");
    std::fs::write(t.root.join("asm/broken.sc"), b"not a design").unwrap();
    for dry_run in [true, false] {
        let r = run(&mut s, "assembly.propagate", json!({"path": t.child, "root": t.root, "dry_run": dry_run}));
        assert_eq!(r["unreadable_count"], 1, "{r}");
        assert_eq!(leaf(&r["unreadable"][0]["path"]), "broken.sc", "{r}");
        assert!(r["unreadable"][0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{r}");
        let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert!(warnings.iter().any(|w| w.contains("could not be read")), "{r}");
        // The designs that were readable are still propagated.
        assert_eq!(r["steps"].as_array().map(Vec::len), Some(2), "{r}");
    }
}

/// The links followed over a whole scan are capped: the scan stops, says `truncated` and warns.
/// The tree holds two links (`sub` links `child`, `master` links `sub`).
#[test]
fn the_links_followed_in_one_scan_are_capped() {
    let t = tree("link-budget");
    let mut known = std::collections::HashMap::new();
    let whole = super::scan(&t.root, "inspect.where_used", &mut known, 2).unwrap();
    assert!(!whole.truncated && whole.warnings.is_empty(), "{:?}", whole.warnings);
    assert_eq!(whole.designs.len(), 3);
    let capped = super::scan(&t.root, "inspect.where_used", &mut known, 1).unwrap();
    assert!(capped.truncated);
    assert!(capped.warnings.iter().any(|w| w.contains("more than 1 links")), "{:?}", capped.warnings);
    assert!(capped.designs.iter().map(|d| d.links.len()).sum::<usize>() <= 1);
    // The real cap is the documented one.
    assert_eq!(super::MAX_TOTAL_LINKS, 100_000);
}

#[test]
fn read_links_without_clock_or_version_skips_clock_and_cache() {
    let key = format!("browser-virtual-{}.sc", std::process::id());
    let before = super::design_link_reads();
    let first = super::read_links_with(
        &key,
        false,
        || panic!("SystemTime::now must not be called when the clock is disabled (wasm32)"),
        |_| None,
        |_| Ok(vec!["part.sc".to_string()]),
    )
    .unwrap();
    assert_eq!(first, vec!["part.sc".to_string()]);
    assert_eq!(super::design_link_reads(), before + 1);

    // Nothing was cached when version is None, so a second read calls read_disk again.
    let second = super::read_links_with(
        &key,
        false,
        || panic!("SystemTime::now must not be called when the clock is disabled (wasm32)"),
        |_| None,
        |_| Ok(vec!["other.sc".to_string()]),
    )
    .unwrap();
    assert_eq!(second, vec!["other.sc".to_string()]);
    assert_eq!(super::design_link_reads(), before + 2);
}
