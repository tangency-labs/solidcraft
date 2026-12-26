use std::io::{Cursor, Read as _, Write as _};
use std::path::Path;

use serde_json::{Value, json};
use solidcraft_io::{CacheStanding, DesignContainerReader};

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn read_zip_entry(bytes: &[u8], target: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut entry = archive.by_name(target).unwrap();
    let mut out = Vec::new();
    entry.read_to_end(&mut out).unwrap();
    out
}

fn strip_all_caches(path: &Path) {
    let raw = std::fs::read(path).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).unwrap();
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            if name.starts_with("cache/") {
                continue;
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            writer.start_file(name, options).unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.finish().unwrap();
    }
    std::fs::write(path, out.into_inner()).unwrap();
}

fn restamp_stale_model_cache(path: &Path) {
    let raw = std::fs::read(path).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).unwrap();
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if name == "cache/model.json" {
                let mut manifest: Value = serde_json::from_slice(&data).unwrap();
                manifest["evaluation"] = json!(format!("{}/other-platform", "0".repeat(64)));
                data = serde_json::to_vec(&manifest).unwrap();
            }
            writer.start_file(name, options).unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.finish().unwrap();
    }
    std::fs::write(path, out.into_inner()).unwrap();
}

fn cache_standing_of(path: &Path) -> Option<CacheStanding> {
    let bytes = std::fs::read(path).unwrap();
    DesignContainerReader::new(Cursor::new(bytes)).unwrap().cache_standing()
}

fn has_preview_of(path: &Path) -> bool {
    let bytes = std::fs::read(path).unwrap();
    let mut reader = DesignContainerReader::new(Cursor::new(bytes)).unwrap();
    reader.stored_preview().is_some()
}

fn save_box_part(path: &Path, height: u32, cached: bool) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": height, "corner": [0, 0, 0]}));
    run(&mut s, "file.save", json!({"path": path, "cache": cached}));
    if !cached {
        strip_all_caches(path);
    }
}

fn pos_of(list: &[Value], path: &Path) -> usize {
    let canonical = std::fs::canonicalize(path).unwrap();
    list.iter()
        .position(|v| std::fs::canonicalize(Path::new(v.as_str().unwrap())).ok().as_ref() == Some(&canonical))
        .unwrap_or_else(|| panic!("expected {} in {list:?}", path.display()))
}

#[test]
fn warms_linked_hierarchy_bottom_up_preserving_document_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    let leaf_a = dir.path().join("leaf_a.sc");
    let leaf_b = dir.path().join("leaf_b.sc");
    let sub = dir.path().join("sub_asm.sc");
    let top = dir.path().join("top_asm.sc");

    save_box_part(&leaf_a, 10, false);
    save_box_part(&leaf_b, 20, false);

    let mut sub_s = Session::default();
    run(&mut sub_s, "component.insert_design", json!({"path": &leaf_a, "name": "LeafA"}));
    run(&mut sub_s, "component.insert_design", json!({"path": &leaf_b, "name": "LeafB", "translate": [30, 0, 0]}));
    run(&mut sub_s, "file.save", json!({"path": &sub, "cache": false}));
    strip_all_caches(&sub);

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &sub, "name": "SubAsm", "structure": true}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut clean_top = Session::default();
    run(&mut clean_top, "doc.open", json!({"path": &top}));
    assert!(!clean_top.is_dirty());

    let doc_snapshots: Vec<(&Path, Vec<u8>)> =
        [&leaf_a, &leaf_b, &sub, &top].into_iter().map(|p| (p.as_path(), read_zip_entry(&std::fs::read(p).unwrap(), "document.json"))).collect();

    for (p, _) in &doc_snapshots {
        assert_eq!(cache_standing_of(p), None);
        assert!(!has_preview_of(p));
    }

    let first = run(&mut clean_top, "component.warm_caches", json!({}));
    assert_eq!(first["cached_count"], 4, "{first}");
    assert_eq!(first["already_current_count"], 0, "{first}");
    assert_eq!(first["skipped_count"], 0, "{first}");
    assert_eq!(first["error_count"], 0, "{first}");
    assert_eq!(first["total_count"], 4, "{first}");
    assert!(!clean_top.is_dirty(), "warming caches must keep active session clean");
    assert!(!clean_top.disk_changed(), "warming caches must update session disk stamp");

    let cached = first["cached"].as_array().unwrap();
    let idx_a = pos_of(cached, &leaf_a);
    let idx_b = pos_of(cached, &leaf_b);
    let idx_sub = pos_of(cached, &sub);
    let idx_top = pos_of(cached, &top);
    assert!(idx_a < idx_sub && idx_b < idx_sub, "leaves must warm before subassembly: {cached:?}");
    assert!(idx_sub < idx_top, "subassembly must warm before active assembly: {cached:?}");

    for (p, before_doc) in &doc_snapshots {
        assert_eq!(cache_standing_of(p), Some(CacheStanding::Current), "{}", p.display());
        assert!(has_preview_of(p), "{}", p.display());
        let after_doc = read_zip_entry(&std::fs::read(p).unwrap(), "document.json");
        assert_eq!(&after_doc, before_doc, "document.json changed for {}", p.display());

        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path": p}));
        assert_eq!(reopened.model.last_recomputed, 0, "reopening {} should adopt warmed cache", p.display());
    }

    let second = run(&mut clean_top, "component.warm_caches", json!({}));
    assert_eq!(second["cached_count"], 0, "{second}");
    assert_eq!(second["already_current_count"], 4, "{second}");
    assert_eq!(second["skipped_count"], 0, "{second}");
    assert_eq!(second["error_count"], 0, "{second}");
    assert_eq!(second["total_count"], 4, "{second}");
}

#[test]
fn restamps_stale_cache_without_touching_authoritative_content() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = dir.path().join("stale_leaf.sc");
    save_box_part(&leaf, 15, true);
    restamp_stale_model_cache(&leaf);
    assert_eq!(cache_standing_of(&leaf), Some(CacheStanding::Stale));
    let before_doc = read_zip_entry(&std::fs::read(&leaf).unwrap(), "document.json");

    let mut top = Session { path: Some(dir.path().join("top.sc").to_string_lossy().into_owned()), ..Default::default() };
    run(&mut top, "component.insert_design", json!({"path": &leaf, "name": "Leaf"}));
    let res = run(&mut top, "component.warm_caches", json!({"include_active": false, "preview": true}));
    assert_eq!(res["cached_count"], 1, "{res}");
    assert_eq!(res["already_current_count"], 0, "{res}");
    assert_eq!(cache_standing_of(&leaf), Some(CacheStanding::Current));
    assert_eq!(read_zip_entry(&std::fs::read(&leaf).unwrap(), "document.json"), before_doc);
}

#[test]
fn skips_signed_and_readonly_containers_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let signed_path = dir.path().join("signed_part.sc");
    let ro_path = dir.path().join("readonly_part.sc");
    let ok_path = dir.path().join("writable_part.sc");

    save_box_part(&signed_path, 15, false);
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&signed_path).unwrap())).unwrap();
    let mut signed_buf = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut signed_buf);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            writer.start_file(name, options).unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.start_file("provenance/log.cbor", options).unwrap();
        writer.write_all(b"signed").unwrap();
        writer.finish().unwrap();
    }
    let signed_bytes = signed_buf.into_inner();
    assert!(DesignContainerReader::new(Cursor::new(&signed_bytes[..])).unwrap().has_provenance());
    std::fs::write(&signed_path, &signed_bytes).unwrap();

    save_box_part(&ro_path, 25, false);
    let orig_perms = std::fs::metadata(&ro_path).unwrap().permissions();
    let mut perms = orig_perms.clone();
    perms.set_readonly(true);
    std::fs::set_permissions(&ro_path, perms).unwrap();

    save_box_part(&ok_path, 35, false);

    let mut top = Session { path: Some(dir.path().join("top.sc").to_string_lossy().into_owned()), ..Default::default() };
    run(&mut top, "component.insert_design", json!({"path": &signed_path, "name": "Signed"}));
    run(&mut top, "component.insert_design", json!({"path": &ro_path, "name": "ReadOnly", "translate": [20, 0, 0]}));
    run(&mut top, "component.insert_design", json!({"path": &ok_path, "name": "Writable", "translate": [40, 0, 0]}));

    let res = run(&mut top, "component.warm_caches", json!({"include_active": false}));

    // Restore original permission so tempdir cleans up cleanly on all platforms.
    std::fs::set_permissions(&ro_path, orig_perms).unwrap();

    assert_eq!(res["cached_count"], 1, "{res}");
    assert_eq!(res["skipped_count"], 2, "{res}");
    assert_eq!(res["error_count"], 0, "{res}");
    assert_eq!(cache_standing_of(&ok_path), Some(CacheStanding::Current));
    assert_eq!(std::fs::read(&signed_path).unwrap(), signed_bytes, "signed container must never be modified");
    assert_eq!(cache_standing_of(&ro_path), None, "read-only file must remain uncached");

    let skipped = res["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|s| s["reason"].as_str().unwrap().contains("signed")), "{skipped:?}");
    assert!(skipped.iter().any(|s| s["reason"].as_str().unwrap().contains("read-only")), "{skipped:?}");
}

#[test]
fn handles_dependency_cycles_without_infinite_loop() {
    let dir = tempfile::tempdir().unwrap();
    let placeholder = dir.path().join("placeholder.sc");
    let node_a = dir.path().join("node_a.sc");
    let node_b = dir.path().join("node_b.sc");

    save_box_part(&placeholder, 10, false);

    let mut b_s = Session::default();
    run(&mut b_s, "component.insert_design", json!({"path": &placeholder, "name": "ToA"}));
    run(&mut b_s, "file.save", json!({"path": &node_b, "cache": false}));
    strip_all_caches(&node_b);

    let mut a_s = Session::default();
    run(&mut a_s, "component.insert_design", json!({"path": &node_b, "name": "ToB"}));
    run(&mut a_s, "file.save", json!({"path": &node_a, "cache": false}));
    strip_all_caches(&node_a);

    // Overwrite placeholder with node_a so disk graph contains node_a -> node_b -> node_a cycle.
    std::fs::copy(&node_a, &placeholder).unwrap();

    let mut top = Session { path: Some(dir.path().join("top.sc").to_string_lossy().into_owned()), ..Default::default() };
    run(&mut top, "component.insert_design", json!({"path": &node_a, "name": "EntryA"}));
    let res = run(&mut top, "component.warm_caches", json!({"include_active": false}));
    assert_eq!(res["error_count"], 0, "{res}");
    let warnings = res["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("cycle")), "{warnings:?}");
    assert!(res["cached_count"].as_u64().unwrap() >= 2, "{res}");
}

#[test]
fn skips_dirty_active_session_and_honors_vfs_path_scope() {
    let dir = tempfile::tempdir().unwrap();
    let in_scope_dir = dir.path().join("allowed");
    let out_scope_dir = dir.path().join("restricted");
    std::fs::create_dir_all(&in_scope_dir).unwrap();
    std::fs::create_dir_all(&out_scope_dir).unwrap();

    let allowed_leaf = in_scope_dir.join("allowed_leaf.sc");
    let denied_leaf = out_scope_dir.join("denied_leaf.sc");
    let top_path = in_scope_dir.join("top.sc");

    save_box_part(&allowed_leaf, 10, false);
    save_box_part(&denied_leaf, 20, false);

    let mut top = Session::default();
    run(&mut top, "component.insert_design", json!({"path": &allowed_leaf, "name": "Allowed"}));
    run(&mut top, "component.insert_design", json!({"path": &denied_leaf, "name": "Denied", "translate": [20, 0, 0]}));
    run(&mut top, "file.save", json!({"path": &top_path, "cache": false}));
    strip_all_caches(&top_path);

    let mut dirty_top = Session::default();
    run(&mut dirty_top, "doc.open", json!({"path": &top_path}));
    run(&mut dirty_top, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
    assert!(dirty_top.is_dirty());

    let scope = solidcraft_io::vfs::PathScope::new([in_scope_dir]);
    let res = solidcraft_io::vfs::scoped(Some(scope), || run(&mut dirty_top, "component.warm_caches", json!({})));

    assert_eq!(cache_standing_of(&allowed_leaf), Some(CacheStanding::Current));
    assert_eq!(cache_standing_of(&denied_leaf), None, "out-of-scope file must not be touched");
    assert_eq!(cache_standing_of(&top_path), None, "dirty active file must not be warmed");

    let skipped = res["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|s| s["reason"].as_str().unwrap().contains("unsaved")), "{skipped:?}");
    assert!(res["error_count"].as_u64().unwrap() >= 1, "{res}");
}

#[test]
fn three_level_synthetic_assembly_inspect_partial_and_warm() {
    let dir = tempfile::tempdir().unwrap();
    let part_1 = dir.path().join("part_1.sc");
    let part_2 = dir.path().join("part_2.sc");
    let part_3 = dir.path().join("part_3.sc");
    let sub_a = dir.path().join("sub_a.sc");
    let sub_b = dir.path().join("sub_b.sc");
    let top = dir.path().join("top.sc");

    save_box_part(&part_1, 10, false);
    save_box_part(&part_2, 15, false);
    save_box_part(&part_3, 20, false);

    let mut sub_a_s = Session::default();
    run(&mut sub_a_s, "component.insert_design", json!({"path": &part_1, "name": "Part1"}));
    run(&mut sub_a_s, "component.insert_design", json!({"path": &part_2, "name": "Part2", "translate": [20, 0, 0]}));
    run(&mut sub_a_s, "file.save", json!({"path": &sub_a, "cache": false}));
    strip_all_caches(&sub_a);

    let mut sub_b_s = Session::default();
    run(&mut sub_b_s, "component.insert_design", json!({"path": &part_3, "name": "Part3"}));
    run(&mut sub_b_s, "file.save", json!({"path": &sub_b, "cache": false}));
    strip_all_caches(&sub_b);

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &sub_a, "name": "SubA", "structure": true}));
    run(&mut top_s, "component.insert_design", json!({"path": &sub_b, "name": "SubB", "structure": true, "translate": [50, 0, 0]}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut opened_top = Session::default();
    run(&mut opened_top, "doc.open", json!({"path": &top}));
    let initial = crate::inspect_linked_caches(&opened_top);
    assert_eq!(initial.total_linked, 5);
    assert_eq!(initial.needs_cache, 5);
    assert_eq!(initial.already_current, 0);

    // Warm 3 of 5 linked dependencies via sub_a (part_1, part_2, sub_a).
    let mut opened_sub_a = Session::default();
    run(&mut opened_sub_a, "doc.open", json!({"path": &sub_a}));
    let partial_res = run(&mut opened_sub_a, "component.warm_caches", json!({}));
    assert_eq!(partial_res["cached_count"], 3, "{partial_res}");

    let partial = crate::inspect_linked_caches(&opened_top);
    assert_eq!(partial.total_linked, 5);
    assert_eq!(partial.needs_cache, 2);
    assert_eq!(partial.already_current, 3);

    // Warm the rest via top (part_3, sub_b, and active top).
    let full_res = run(&mut opened_top, "component.warm_caches", json!({}));
    assert_eq!(full_res["cached_count"], 3, "{full_res}");
    assert_eq!(full_res["already_current_count"], 3, "{full_res}");
    assert_eq!(full_res["error_count"], 0, "{full_res}");

    let done = crate::inspect_linked_caches(&opened_top);
    assert_eq!(done.total_linked, 5);
    assert_eq!(done.needs_cache, 0);
    assert_eq!(done.already_current, 5);

    for p in [&part_1, &part_2, &part_3, &sub_a, &sub_b, &top] {
        assert_eq!(cache_standing_of(p), Some(CacheStanding::Current), "{}", p.display());
        assert!(has_preview_of(p), "{}", p.display());
    }

    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": &top}));
    assert_eq!(reopened.model.last_recomputed, 0);
}

#[test]
fn warms_multi_wave_diamond_hierarchy_in_parallel_waves() {
    let dir = tempfile::tempdir().unwrap();
    let leaf_paths: Vec<std::path::PathBuf> = (0..4).map(|i| dir.path().join(format!("leaf_{i}.sc"))).collect();
    for (i, p) in leaf_paths.iter().enumerate() {
        save_box_part(p, 10 + (i as u32) * 3, false);
        strip_all_caches(p);
    }

    let sub_a = dir.path().join("sub_a.sc");
    let sub_b = dir.path().join("sub_b.sc");
    let top = dir.path().join("top.sc");

    let mut sub_a_s = Session::default();
    run(&mut sub_a_s, "component.insert_design", json!({"path": &leaf_paths[0], "name": "Leaf0"}));
    run(&mut sub_a_s, "component.insert_design", json!({"path": &leaf_paths[1], "name": "Leaf1", "translate": [20, 0, 0]}));
    run(&mut sub_a_s, "component.insert_design", json!({"path": &leaf_paths[2], "name": "Leaf2", "translate": [40, 0, 0]}));
    run(&mut sub_a_s, "file.save", json!({"path": &sub_a, "cache": false}));
    strip_all_caches(&sub_a);

    // SubB shares Leaf2 in a diamond and adds Leaf3.
    let mut sub_b_s = Session::default();
    run(&mut sub_b_s, "component.insert_design", json!({"path": &leaf_paths[2], "name": "Leaf2Shared"}));
    run(&mut sub_b_s, "component.insert_design", json!({"path": &leaf_paths[3], "name": "Leaf3", "translate": [20, 0, 0]}));
    run(&mut sub_b_s, "file.save", json!({"path": &sub_b, "cache": false}));
    strip_all_caches(&sub_b);

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &sub_a, "name": "SubA", "structure": true}));
    run(&mut top_s, "component.insert_design", json!({"path": &sub_b, "name": "SubB", "structure": true, "translate": [0, 50, 0]}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    let res = run(&mut opened, "component.warm_caches", json!({}));
    assert_eq!(res["cached_count"], 7, "4 leaves + 2 subs + active top: {res}");
    assert_eq!(res["error_count"], 0, "{res}");
    assert_eq!(res["already_current_count"], 0, "{res}");

    for p in leaf_paths.iter().chain([&sub_a, &sub_b, &top]) {
        assert_eq!(cache_standing_of(p), Some(CacheStanding::Current), "{}", p.display());
    }

    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": &top}));
    assert_eq!(reopened.model.last_recomputed, 0);
}

#[cfg(feature = "solidcore")]
#[test]
fn warms_linked_design_with_embedded_step_import_after_settling_import_checks() {
    let dir = tempfile::tempdir().unwrap();
    let step_path = dir.path().join("washer.step");
    std::fs::write(&step_path, solidcraft_kernel::STEP_WASHER).unwrap();

    let child = dir.path().join("child_step.sc");
    let mut child_s = Session::default();
    run(&mut child_s, "file.insert_step", json!({"path": &step_path, "link": false}));
    run(&mut child_s, "file.save", json!({"path": &child, "cache": false}));
    strip_all_caches(&child);

    let top = dir.path().join("top_step.sc");
    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &child, "name": "StepChild"}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    let before = crate::inspect_linked_caches(&opened);
    assert_eq!(before.total_linked, 1);
    assert_eq!(before.needs_cache, 1);

    let res = run(&mut opened, "component.warm_caches", json!({}));
    assert_eq!(res["cached_count"], 2, "child_step + active top_step: {res}");
    assert_eq!(res["skipped_count"], 0, "{res}");
    assert_eq!(res["error_count"], 0, "{res}");

    let after = crate::inspect_linked_caches(&opened);
    assert_eq!(after.total_linked, 1);
    assert_eq!(after.needs_cache, 0);
    assert_eq!(after.already_current, 1);
    assert_eq!(cache_standing_of(&child), Some(CacheStanding::Current));
}

#[test]
fn skips_network_missing_and_honors_cancellation() {
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let ok_leaf = dir.path().join("ok_leaf.sc");
    let second_leaf = dir.path().join("second_leaf.sc");
    let gone_leaf = dir.path().join("gone_leaf.sc");
    let top = dir.path().join("top_mixed.sc");

    save_box_part(&ok_leaf, 12, false);
    save_box_part(&second_leaf, 18, false);
    save_box_part(&gone_leaf, 24, false);

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &ok_leaf, "name": "OkLeaf"}));
    run(&mut top_s, "component.insert_design", json!({"path": &second_leaf, "name": "SecondLeaf", "translate": [20, 0, 0]}));
    run(&mut top_s, "component.insert_design", json!({"path": &gone_leaf, "name": "GoneLeaf", "translate": [40, 0, 0]}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    // Inject a UNC network link path post-open so POSIX path normalization on save/open never strips `//`.
    let inject_network_link = |s: &mut Session| {
        let net_comp = s.doc.links.keys().copied().max().unwrap_or(0) + 100;
        let mut net_link = s.doc.links.values().next().unwrap().clone();
        net_link.path = r"\\fileserver\cad_share\remote_part.sc".to_string();
        s.doc_mut().links.insert(net_comp, net_link);
    };

    // Delete `gone_leaf` so discovery encounters a missing linked file alongside valid and network links.
    std::fs::remove_file(&gone_leaf).unwrap();

    // Pre-cancelled warm must exit immediately without writing any caches.
    let mut cancelled_s = Session::default();
    run(&mut cancelled_s, "doc.open", json!({"path": &top}));
    inject_network_link(&mut cancelled_s);
    let progress = Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let cancel_res = solidcraft_doc::progress::watch(progress, || run(&mut cancelled_s, "component.warm_caches", json!({})));
    assert_eq!(cancel_res["cached_count"], 0, "pre-cancelled warm must write nothing: {cancel_res}");
    assert!(cancel_res["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("cancelled")), "{cancel_res}");
    assert_eq!(cache_standing_of(&ok_leaf), None);
    assert_eq!(cache_standing_of(&second_leaf), None);
    assert_eq!(cache_standing_of(&top), None);

    // Explicit command warms valid leaves, reports the network link as skipped and the missing
    // link as an error, and leaves `top` untouched when `include_active: false`.
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    inject_network_link(&mut opened);
    let res = run(&mut opened, "component.warm_caches", json!({"include_active": false}));
    let skipped = res["skipped"].as_array().unwrap();
    assert!(skipped.iter().any(|s| s["reason"].as_str() == Some("network path")), "{skipped:?}");
    assert_eq!(res["cached_count"], 2, "{res}");
    assert_eq!(cache_standing_of(&ok_leaf), Some(CacheStanding::Current));
    assert_eq!(cache_standing_of(&second_leaf), Some(CacheStanding::Current));
    assert_eq!(cache_standing_of(&top), None, "active file must not be touched when include_active is false");

    // With a clean open session and `include_active = true`, the active assembly file is cached too.
    let mut opened_clean = Session::default();
    run(&mut opened_clean, "doc.open", json!({"path": &top}));
    run(&mut opened_clean, "component.warm_caches", json!({"include_active": true}));
    assert_eq!(cache_standing_of(&top), Some(CacheStanding::Current));
}

/// Synthetic 3-level nested assembly A+B benchmark measuring reopen and link-update times BEFORE
/// vs AFTER `component.warm_caches`, with SolidCraft's existing reused-imports cache (`ImportCache`)
/// and STEP import store already warm.
///
/// Run in release mode:
/// `cargo test -p solidcraft-engine --release --offline bench_warm_caches_three_level_assembly_reopen -- --ignored --nocapture`
#[cfg(feature = "solidcore")]
#[test]
#[ignore]
fn bench_warm_caches_three_level_assembly_reopen() {
    use std::time::Instant;

    crate::use_step_import_store();

    let dir = tempfile::tempdir().unwrap();
    let step_path = dir.path().join("synthetic_washer.step");
    std::fs::write(&step_path, solidcraft_kernel::STEP_WASHER).unwrap();

    // Level 0: 6 synthetic machined leaf parts (box + 4 drilled holes + pocket + 4 fillets + embedded STEP washer).
    let mut leaf_paths = Vec::new();
    for i in 0..6usize {
        let path = dir.path().join(format!("plate_{i}.sc"));
        let h = 12.0 + (i as f64) * 2.0;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60.0, "width": 40.0, "height": h, "corner": [0.0, 0.0, 0.0], "body_name": "Plate"}));
        for (hx, hy) in [(10.0, 8.0), (50.0, 8.0), (10.0, 32.0), (50.0, 32.0)] {
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 3.0, "height": h + 4.0, "base": [hx, hy, -2.0], "operation": "cut", "targets": ["Plate"]}),
            );
        }
        run(
            &mut s,
            "solid.box",
            json!({"length": 20.0, "width": 16.0, "height": h - 4.0, "corner": [20.0, 12.0, 4.0], "operation": "cut", "targets": ["Plate"]}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0.0, 20.0, h], [60.0, 20.0, h], [30.0, 0.0, h], [30.0, 40.0, h]], "radius": 1.5, "body": "Plate"}),
        );
        run(&mut s, "file.insert_step", json!({"path": &step_path, "link": false}));
        run(&mut s, "file.save", json!({"path": &path, "cache": false}));
        strip_all_caches(&path);
        leaf_paths.push(path);
    }

    // Level 1: 3 synthetic subassemblies, each linking 2 leaf parts + adding a machined housing bracket.
    let mut sub_paths = Vec::new();
    for i in 0..3usize {
        let path = dir.path().join(format!("sub_asm_{i}.sc"));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": &leaf_paths[i * 2], "name": format!("PlateA_{i}")}));
        run(&mut s, "component.insert_design", json!({"path": &leaf_paths[i * 2 + 1], "name": format!("PlateB_{i}"), "translate": [70.0, 0.0, 0.0]}));
        let h = 14.0 + (i as f64) * 2.0;
        run(&mut s, "solid.box", json!({"length": 130.0, "width": 50.0, "height": h, "corner": [0.0, 50.0, 0.0], "body_name": "Housing"}));
        for hx in [20.0, 65.0, 110.0] {
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 4.0, "height": h + 4.0, "base": [hx, 75.0, -2.0], "operation": "cut", "targets": ["Housing"]}),
            );
        }
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0.0, 75.0, h], [130.0, 75.0, h], [65.0, 50.0, h], [65.0, 100.0, h]], "radius": 2.0, "body": "Housing"}),
        );
        run(&mut s, "file.save", json!({"path": &path, "cache": false}));
        strip_all_caches(&path);
        sub_paths.push(path);
    }

    // Level 2: Two top assemblies referencing all 3 subassemblies:
    //  1) `top_standard.sc`: saved with default `linked_bodies: true` (typical .sc with missing/stale cache).
    //  2) `top_lightweight.sc`: saved with `linked_bodies: false` (reads linked subassemblies on every open).
    let top_standard = dir.path().join("top_standard.sc");
    let top_lightweight = dir.path().join("top_lightweight.sc");
    {
        let mut s = Session::default();
        for (i, sub) in sub_paths.iter().enumerate() {
            run(
                &mut s,
                "component.insert_design",
                json!({"path": sub, "name": format!("SubAsm_{i}"), "structure": true, "translate": [0.0, (i as f64) * 120.0, 0.0]}),
            );
        }
        run(&mut s, "solid.box", json!({"length": 140.0, "width": 360.0, "height": 10.0, "corner": [-5.0, -5.0, -10.0], "body_name": "BaseFrame"}));
        for (hx, hy) in [(15.0, 15.0), (115.0, 15.0), (15.0, 335.0), (115.0, 335.0)] {
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 5.0, "height": 14.0, "base": [hx, hy, -12.0], "operation": "cut", "targets": ["BaseFrame"]}),
            );
        }
        run(&mut s, "solid.fillet", json!({"edges": [[-5.0, 175.0, 0.0], [135.0, 175.0, 0.0]], "radius": 2.0, "body": "BaseFrame"}));
        run(&mut s, "file.save", json!({"path": &top_standard, "cache": false}));
        strip_all_caches(&top_standard);
    }
    {
        let mut s = Session::default();
        for (i, sub) in sub_paths.iter().enumerate() {
            run(
                &mut s,
                "component.insert_design",
                json!({"path": sub, "name": format!("SubAsm_{i}"), "structure": true, "translate": [0.0, (i as f64) * 120.0, 0.0]}),
            );
        }
        run(&mut s, "file.save", json!({"path": &top_lightweight, "cache": false, "linked_bodies": false}));
        strip_all_caches(&top_lightweight);
    }

    // Clear and then PRIME the existing reused-imports cache + STEP import store so BEFORE timings
    // reflect SolidCraft's baseline WITH reused-imports already populated.
    {
        let mut prime = Session::default();
        run(&mut prime, "file.import_cache_clear", json!({}));
        run(&mut prime, "doc.open", json!({"path": &top_lightweight}));
        let mut prime_std = Session::default();
        run(&mut prime_std, "doc.open", json!({"path": &top_standard}));
        let mut prime_sub = Session::default();
        run(&mut prime_sub, "doc.open", json!({"path": &sub_paths[0]}));
    }

    let time_open = |path: &Path, runs: usize| -> (f64, usize) {
        let mut samples = Vec::with_capacity(runs);
        let mut last_recomputed = 0;
        for _ in 0..runs {
            let t0 = Instant::now();
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
            last_recomputed = s.model.last_recomputed;
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        (samples[samples.len() / 2], last_recomputed)
    };

    let time_update_links = |path: &Path, runs: usize| -> f64 {
        let mut samples = Vec::with_capacity(runs);
        for _ in 0..runs {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            // Clear in-process READS to simulate a fresh SolidCraft process running Update Links.
            super::reads_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
            let t0 = Instant::now();
            run(&mut s, "component.update_links", json!({}));
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(|a, b| a.total_cmp(b));
        samples[samples.len() / 2]
    };

    const RUNS: usize = 3;
    let (std_before_ms, std_recomp_before) = time_open(&top_standard, RUNS);
    let (lite_before_ms, _) = time_open(&top_lightweight, RUNS);
    let (sub_before_ms, sub_recomp_before) = time_open(&sub_paths[0], RUNS);
    let update_before_ms = time_update_links(&top_standard, RUNS);

    // Run `component.warm_caches` once on `top_standard.sc` (populates all 6 leaves, 3 subs, and top).
    let warm_t0 = Instant::now();
    let mut opener = Session::default();
    run(&mut opener, "doc.open", json!({"path": &top_standard}));
    let warm_res = run(&mut opener, "component.warm_caches", json!({}));
    let warm_ms = warm_t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(warm_res["cached_count"], 10, "expected 6 leaves + 3 subs + top warmed: {warm_res}");

    let (std_after_ms, std_recomp_after) = time_open(&top_standard, RUNS);
    let (lite_after_ms, _) = time_open(&top_lightweight, RUNS);
    let (sub_after_ms, sub_recomp_after) = time_open(&sub_paths[0], RUNS);
    let update_after_ms = time_update_links(&top_standard, RUNS);

    println!("\n=== Warm Link Caches A+B Benchmark (3-level synthetic assembly: 6 leaves -> 3 subs -> top, reused-imports primed) ===");
    println!("component.warm_caches wall time (10 files, 3 waves): {warm_ms:.1} ms");
    println!(
        "1) Standard top assembly doc.open:     before={std_before_ms:.1} ms (recomputed={std_recomp_before}) -> after={std_after_ms:.1} ms (recomputed={std_recomp_after}) | speedup={:.2}x",
        std_before_ms / std_after_ms.max(0.001)
    );
    println!(
        "2) Lightweight top (linked_bodies=false) doc.open (with ImportCache warm): before={lite_before_ms:.1} ms -> after={lite_after_ms:.1} ms | speedup={:.2}x",
        lite_before_ms / lite_after_ms.max(0.001)
    );
    println!(
        "3) Direct subassembly doc.open:        before={sub_before_ms:.1} ms (recomputed={sub_recomp_before}) -> after={sub_after_ms:.1} ms (recomputed={sub_recomp_after}) | speedup={:.2}x",
        sub_before_ms / sub_after_ms.max(0.001)
    );
    println!(
        "4) Fresh-process component.update_links: before={update_before_ms:.1} ms -> after={update_after_ms:.1} ms | speedup={:.2}x",
        update_before_ms / update_after_ms.max(0.001)
    );

    assert_eq!(std_recomp_after, 0, "top_standard.sc should adopt warmed model cache on reopen");
    assert_eq!(sub_recomp_after, 0, "sub_asm_0.sc should adopt warmed model cache on reopen");
    assert!(std_after_ms < std_before_ms, "expected top_standard reopen speedup: before={std_before_ms:.1}ms after={std_after_ms:.1}ms");
    assert!(lite_after_ms < lite_before_ms, "expected top_lightweight reopen speedup: before={lite_before_ms:.1}ms after={lite_after_ms:.1}ms");
}

#[test]
fn standing_of_rejects_manifest_missing_slices_and_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("missing_slices.sc");
    let top = dir.path().join("top_missing_slices.sc");
    save_box_part(&child, 14, true);

    // Strip `"slices"` from `cache/model.json` while keeping `"evaluation"` current.
    let raw = std::fs::read(&child).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).unwrap();
    let mut out = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if name == "cache/model.json" {
                let mut manifest: Value = serde_json::from_slice(&data).unwrap();
                manifest.as_object_mut().unwrap().remove("slices");
                data = serde_json::to_vec(&manifest).unwrap();
            }
            writer.start_file(name, options).unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.finish().unwrap();
    }
    std::fs::write(&child, out.into_inner()).unwrap();

    assert_eq!(cache_standing_of(&child), None, "BUG-25481-SLICES: cache/model.json missing slices must not report CacheStanding::Current");

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &child, "name": "MissingSlices"}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    let res = run(&mut opened, "component.warm_caches", json!({"include_active": false}));
    assert_eq!(res["cached_count"], 1, "{res}");
    assert_eq!(res["already_current_count"], 0, "{res}");
    assert_eq!(cache_standing_of(&child), Some(CacheStanding::Current));

    let rebuilt = std::fs::read(&child).unwrap();
    let manifest: Value = serde_json::from_slice(&read_zip_entry(&rebuilt, "cache/model.json")).unwrap();
    assert!(manifest.get("slices").is_some(), "rebuilt manifest must restore slices: {manifest}");
}

#[test]
fn preview_true_builds_missing_preview_on_already_current_cache() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("no_preview.sc");
    let top = dir.path().join("top_no_preview.sc");
    save_box_part(&child, 16, false);

    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &child, "name": "NoPreview"}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    let no_prev = run(&mut opened, "component.warm_caches", json!({"include_active": false, "preview": false}));
    assert_eq!(no_prev["cached_count"], 1, "{no_prev}");
    assert_eq!(cache_standing_of(&child), Some(CacheStanding::Current));
    assert!(!has_preview_of(&child), "preview: false should omit preview cache");

    let with_prev = run(&mut opened, "component.warm_caches", json!({"include_active": false, "preview": true}));
    assert_eq!(
        with_prev["cached_count"], 1,
        "BUG-25481-PREVIEW: preview=true must warm missing preview even when model cache is Current: {with_prev}"
    );
    assert!(has_preview_of(&child), "BUG-25481-PREVIEW: preview=true must write preview entries onto already-Current design");
}

/// Without-fix repro: removing `folder_refusal` from `collect_discovered_designs` and
/// `discover_design` in `component_warm_caches.rs` lets `component.warm_caches` read and
/// rewrite `part_l1` and `part_l2` without folder authorization.
#[test]
fn warm_caches_refuses_unallowed_outside_links_at_all_levels_until_allowed() {
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("project");
    let outside_l1_dir = dir.path().join("outside_l1");
    let outside_l2_dir = dir.path().join("outside_l2");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::create_dir_all(&outside_l1_dir).unwrap();
    std::fs::create_dir_all(&outside_l2_dir).unwrap();

    let inside_leaf = project_dir.join("inside_leaf.sc");
    let part_l1 = outside_l1_dir.join("part_l1.sc");
    let part_l2 = outside_l2_dir.join("part_l2.sc");
    let sub = project_dir.join("sub_in_project.sc");
    let top = project_dir.join("top.sc");

    save_box_part(&inside_leaf, 10, false);
    save_box_part(&part_l1, 15, false);
    save_box_part(&part_l2, 20, false);

    // 2nd-level chain: project/top.sc -> project/sub_in_project.sc -> outside_l2/part_l2.sc
    let mut sub_s = Session::default();
    run(&mut sub_s, "component.insert_design", json!({"path": &inside_leaf, "name": "InsideLeaf"}));
    run(&mut sub_s, "component.insert_design", json!({"path": &part_l2, "name": "OutsideL2", "translate": [20, 0, 0]}));
    run(&mut sub_s, "file.save", json!({"path": &sub, "cache": false}));
    strip_all_caches(&sub);

    // 1st-level link outside project: project/top.sc -> outside_l1/part_l1.sc
    let mut top_s = Session::default();
    run(&mut top_s, "component.insert_design", json!({"path": &sub, "name": "SubInProject", "structure": true}));
    run(&mut top_s, "component.insert_design", json!({"path": &part_l1, "name": "OutsideL1", "translate": [50, 0, 0]}));
    run(&mut top_s, "file.save", json!({"path": &top, "cache": false}));
    strip_all_caches(&top);

    let backdate = |p: &Path| {
        let old = SystemTime::now() - Duration::from_secs(120);
        std::fs::File::options().write(true).open(p).unwrap().set_modified(old).unwrap();
        std::fs::metadata(p).unwrap().modified().unwrap()
    };
    let before_l1_bytes = std::fs::read(&part_l1).unwrap();
    let before_l2_bytes = std::fs::read(&part_l2).unwrap();
    let before_l1_mtime = backdate(&part_l1);
    let before_l2_mtime = backdate(&part_l2);

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": &top}));
    let _ = super::warm_caches::take_file_reads_under(dir.path());

    let inspected = crate::inspect_linked_caches(&opened);
    assert_eq!(inspected.total_linked, 2, "only inside_leaf + sub_in_project are authorized");
    let reads = super::warm_caches::take_file_reads_under(dir.path());
    assert!(!reads.iter().any(|p| p.ends_with("part_l1.sc") || p.ends_with("part_l2.sc")), "inspect read outside files: {reads:?}");

    let res = run(&mut opened, "component.warm_caches", json!({}));
    assert_eq!(res["cached_count"], 3, "inside_leaf + sub_in_project + top should warm: {res}");
    assert_eq!(res["error_count"], 2, "level-1 and level-2 outside links must both be reported: {res}");

    let errors = res["errors"].as_array().unwrap();
    assert!(
        errors.iter().any(|e| e["path"].as_str().is_some_and(|p| p.ends_with("part_l1.sc"))
            && e["error"].as_str().is_some_and(|m| m.contains("outside the design's folder"))),
        "level-1 unauthorized file must be named in errors: {errors:?}"
    );
    assert!(
        errors.iter().any(|e| e["path"].as_str().is_some_and(|p| p.ends_with("part_l2.sc"))
            && e["error"].as_str().is_some_and(|m| m.contains("outside the design's folder"))),
        "level-2 unauthorized file must be named in errors: {errors:?}"
    );

    let reads = super::warm_caches::take_file_reads_under(dir.path());
    assert!(
        !reads.iter().any(|p| p.ends_with("part_l1.sc") || p.ends_with("part_l2.sc")),
        "unauthorized files at level 1 and level 2 must never be read: {reads:?}"
    );
    assert_eq!(std::fs::read(&part_l1).unwrap(), before_l1_bytes);
    assert_eq!(std::fs::read(&part_l2).unwrap(), before_l2_bytes);
    assert_eq!(std::fs::metadata(&part_l1).unwrap().modified().unwrap(), before_l1_mtime);
    assert_eq!(std::fs::metadata(&part_l2).unwrap().modified().unwrap(), before_l2_mtime);
    assert_eq!(cache_standing_of(&part_l1), None);
    assert_eq!(cache_standing_of(&part_l2), None);

    // Allowing only level-2 folder warms part_l2 while keeping part_l1 unread and unchanged.
    opened.plugin_state.link_folders.push(outside_l2_dir);
    let _ = super::warm_caches::take_file_reads_under(dir.path());
    let l2_res = run(&mut opened, "component.warm_caches", json!({}));
    assert_eq!(l2_res["cached_count"], 1, "{l2_res}");
    assert_eq!(l2_res["error_count"], 1, "{l2_res}");
    assert_eq!(cache_standing_of(&part_l2), Some(CacheStanding::Current));
    assert_eq!(std::fs::read(&part_l1).unwrap(), before_l1_bytes);
    assert_eq!(std::fs::metadata(&part_l1).unwrap().modified().unwrap(), before_l1_mtime);

    // Allowing level-1 folder as well warms part_l1 cleanly with zero errors.
    opened.plugin_state.link_folders.push(outside_l1_dir);
    let l1_res = run(&mut opened, "component.warm_caches", json!({}));
    assert_eq!(l1_res["cached_count"], 1, "{l1_res}");
    assert_eq!(l1_res["error_count"], 0, "{l1_res}");
    assert_eq!(cache_standing_of(&part_l1), Some(CacheStanding::Current));
}
