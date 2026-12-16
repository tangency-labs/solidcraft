//! Regression tests for linked designs when a record body fails to rebuild/import:
//! surviving bodies keep their original names, materials, carried face names and masses,
//! and `occurrence.properties` / `component.properties` warn about the missing body.

use serde_json::{Value, json};
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn temp_dir(case: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-linked-left-out-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn boxed(s: &mut Session, name: &str, size: f64, corner: [f64; 3]) -> String {
    let r = run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "body_name": name}));
    r["created_bodies"][0].as_str().or_else(|| r["bodies"][0].as_str()).unwrap_or(name).to_string()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

#[derive(Clone)]
struct ExpectedBody {
    name: &'static str,
    volume: f64,
    material: &'static str,
}

fn build_source(dir: &std::path::Path) -> (std::path::PathBuf, Vec<ExpectedBody>) {
    let mut s = crate::session();
    let part_a = boxed(&mut s, "PartA", 10.0, [0.0, 0.0, 0.0]);
    let part_mid = boxed(&mut s, "PartMid", 5.0, [40.0, 0.0, 0.0]);
    let part_b = boxed(&mut s, "PartB", 6.0, [80.0, 0.0, 0.0]);
    let part_c = boxed(&mut s, "PartC", 7.0, [120.0, 0.0, 0.0]);
    run(&mut s, "component.create", json!({"name": "Sub"}));
    let sub_part = boxed(&mut s, "SubPart", 8.0, [160.0, 0.0, 0.0]);

    for (body, material) in [(&part_a, "Steel"), (&part_mid, "Brass"), (&part_b, "PLA"), (&part_c, "Titanium"), (&sub_part, "Copper")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }

    let path = dir.join("source.sc");
    run(&mut s, "file.save", json!({"path": path}));

    let expected = vec![
        ExpectedBody { name: "PartA", volume: 1000.0, material: "Steel" },
        ExpectedBody { name: "PartMid", volume: 125.0, material: "Brass" },
        ExpectedBody { name: "PartB", volume: 216.0, material: "PLA" },
        ExpectedBody { name: "PartC", volume: 343.0, material: "Titanium" },
        ExpectedBody { name: "SubPart", volume: 512.0, material: "Copper" },
    ];
    (path, expected)
}

/// Empties the B-rep/mesh payload of `victim` inside the linked Import feature's records,
/// simulating a body that fails to rebuild on a later evaluation or reopen.
/// Returns the original `SharedRecords` so callers can verify recovery if desired.
fn break_record(s: &mut Session, comp: u64, victim: &str) -> solidcraft_kernel::SharedRecords {
    let fid = s.doc.links.get(&comp).expect("linked component").feature;
    let f = s.doc.feature(fid).expect("link import feature");
    let solidcraft_doc::FeatureKind::Import { records: Some(orig), .. } = &f.kind else {
        panic!("expected records-backed Import feature");
    };
    let saved = orig.clone();
    let mut value = serde_json::to_value(&*orig.0).expect("serialise records");
    let list = value["bodies"].as_array_mut().expect("records.bodies array");
    let idx = list.iter().position(|b| b["name"] == victim).unwrap_or_else(|| panic!("record `{victim}` not found"));
    let obj = list[idx].as_object_mut().expect("record object");
    obj.remove("brep");
    obj.remove("mesh");
    obj.remove("face_origin");
    let parsed: solidcraft_kernel::ImportRecords = serde_json::from_value(value).expect("parse mutated records");
    let shared = solidcraft_kernel::SharedRecords::new(parsed);
    let f_mut = s.doc_mut().feature_mut(fid).expect("link import feature mut");
    let solidcraft_doc::FeatureKind::Import { records, .. } = &mut f_mut.kind else {
        unreachable!();
    };
    *records = Some(shared);
    saved
}

fn face_names_of(s: &mut Session, body: &str) -> Vec<String> {
    let r = run(s, "model.faces", json!({"body": body}));
    r["faces"].as_array().expect("faces array").iter().map(|f| f["name"].as_str().unwrap_or("").to_string()).collect()
}

fn assert_properties_match(s: &mut Session, occ: u64, expected: &[ExpectedBody], missing: &[&str], tag: &str) {
    let r = run(s, "occurrence.properties", json!({"occurrence": occ}));
    let rows = r["bodies"].as_array().unwrap_or_else(|| panic!("{tag}: missing bodies array: {r}"));
    assert_eq!(rows.len(), expected.len(), "{tag}: row count mismatch in {r}");

    let mut expected_total_mass = 0.0;
    for exp in expected {
        let row =
            rows.iter().find(|row| row["name"].as_str() == Some(exp.name)).unwrap_or_else(|| panic!("{tag}: missing body `{}` in {r}", exp.name));
        let mat = row["material"].as_str().unwrap_or("?");
        let vol = row["volume_mm3"].as_f64().unwrap_or(f64::NAN);
        let density = row["density_g_cm3"].as_f64().unwrap_or(f64::NAN);
        let mass = row["mass_g"].as_f64().unwrap_or(f64::NAN);
        assert_eq!(mat, exp.material, "{tag}: body `{}` material shifted: {row}", exp.name);
        assert!(near(vol, exp.volume), "{tag}: body `{}` volume shifted (got {vol}, expected {}): {row}", exp.name, exp.volume);
        let expected_density = s.doc.density(exp.name);
        assert!(near(density, expected_density), "{tag}: body `{}` density mismatch: {row}", exp.name);
        let expected_mass = exp.volume * expected_density / 1000.0;
        assert!(near(mass, expected_mass), "{tag}: body `{}` mass mismatch (got {mass}, expected {expected_mass}): {row}", exp.name);
        expected_total_mass += expected_mass;
    }

    let total_mass = r["total"]["mass_g"].as_f64().unwrap_or(f64::NAN);
    assert!(near(total_mass, expected_total_mass), "{tag}: total mass mismatch (got {total_mass}, expected {expected_total_mass}): {r}");

    if missing.is_empty() {
        assert!(r.get("warnings").is_none(), "{tag}: expected no warnings, got {r}");
    } else {
        let warnings: Vec<&str> = r["warnings"]
            .as_array()
            .unwrap_or_else(|| panic!("{tag}: expected warnings for missing bodies {missing:?}, got {r}"))
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for name in missing {
            assert!(
                warnings.iter().any(|w| w.contains(name) && w.contains("not imported") && w.contains("adds no mass")),
                "{tag}: expected warning mentioning `{name}` in {warnings:?}"
            );
        }
    }
}

#[test]
fn left_out_linked_body_keeps_names_materials_and_warns_in_occurrence_properties() {
    let dir = temp_dir("flat");
    let (src_path, all_expected) = build_source(&dir);

    let mut s = crate::session();
    let other = run(&mut s, "component.create", json!({"name": "Unrelated"}));
    let other_occ = other["occurrence"].as_u64().unwrap();
    boxed(&mut s, "UnrelatedBox", 10.0, [-100.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": 0}));

    let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": false}));
    let occ = ins["occurrence"].as_u64().unwrap();
    let comp = ins["component"].as_u64().unwrap();

    assert_properties_match(&mut s, occ, &all_expected, &[], "before");
    let faces_b_before = face_names_of(&mut s, "PartB");
    let faces_c_before = face_names_of(&mut s, "PartC");
    let faces_sub_before = face_names_of(&mut s, "SubPart");
    assert!(!faces_b_before.is_empty() && !faces_c_before.is_empty() && !faces_sub_before.is_empty());

    let orig_records = break_record(&mut s, comp, "PartMid");
    run(&mut s, "timeline.compute_all", json!({}));

    let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "PartMid").cloned().collect();
    assert_properties_match(&mut s, occ, &surviving, &["PartMid"], "after-compute-all");

    // Carried face names stay bound to their own bodies, not shifted from the previous slot.
    assert_eq!(face_names_of(&mut s, "PartB"), faces_b_before, "PartB carried face names shifted");
    assert_eq!(face_names_of(&mut s, "PartC"), faces_c_before, "PartC carried face names shifted");
    assert_eq!(face_names_of(&mut s, "SubPart"), faces_sub_before, "SubPart carried face names shifted");

    // Root component.properties also warns; unrelated occurrence stays clean.
    let root_props = run(&mut s, "component.properties", json!({"component": 0}));
    let root_warnings: Vec<&str> = root_props["warnings"].as_array().expect("root warnings").iter().filter_map(Value::as_str).collect();
    assert!(
        root_warnings.iter().any(|w| w.contains("PartMid") && w.contains("not imported")),
        "root warnings should mention PartMid: {root_warnings:?}"
    );
    let other_props = run(&mut s, "occurrence.properties", json!({"occurrence": other_occ}));
    assert!(other_props.get("warnings").is_none(), "unrelated occurrence must not warn: {other_props}");

    // Stored body_names keeps PartMid in its original slot (slot 1) without shifting later slots.
    let fid = s.doc.links.get(&comp).unwrap().feature;
    assert_eq!(s.doc.feature(fid).unwrap().body_names, ["PartA", "PartMid", "PartB", "PartC", "SubPart"]);

    // Save and reopen with cached model: still no shift and warning persists.
    let asm_path = dir.join("assembly.sc");
    run(&mut s, "file.save", json!({"path": asm_path}));
    let mut reopened = crate::session();
    run(&mut reopened, "doc.open", json!({"path": asm_path}));
    assert_properties_match(&mut reopened, occ, &surviving, &["PartMid"], "reopened-cached");

    // Cold reopen without cached model: realign_imports must not shift records slots.
    let mut cold = crate::session_opened_at((*reopened.doc).clone(), None, None);
    assert_properties_match(&mut cold, occ, &surviving, &["PartMid"], "reopened-cold");

    // Restoring the record brings PartMid back in its original slot with Brass and clears warnings.
    if let solidcraft_doc::FeatureKind::Import { records, .. } = &mut s.doc_mut().feature_mut(fid).unwrap().kind {
        *records = Some(orig_records);
    }
    run(&mut s, "timeline.compute_all", json!({}));
    assert_properties_match(&mut s, occ, &all_expected, &[], "restored");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn left_out_linked_body_structured_preserves_slots_and_warns() {
    let dir = temp_dir("structured");
    let (src_path, all_expected) = build_source(&dir);

    let mut s = crate::session();
    let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": true}));
    let occ = ins["occurrence"].as_u64().unwrap();
    let comp = ins["component"].as_u64().unwrap();
    let sub_occ = s.doc.occurrences.iter().find(|o| o.parent == comp).expect("nested Sub occurrence").id;

    assert_properties_match(&mut s, occ, &all_expected, &[], "structured-before");

    // Break a middle body (PartMid) and the trailing body inside Sub (SubPart).
    let _orig = break_record(&mut s, comp, "PartMid");
    let _ = break_record(&mut s, comp, "SubPart");
    run(&mut s, "timeline.compute_all", json!({}));

    let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "PartMid" && e.name != "SubPart").cloned().collect();
    assert_properties_match(&mut s, occ, &surviving, &["PartMid", "SubPart"], "structured-after");

    // Measuring the nested Sub occurrence warns about SubPart (its missing body), not PartMid.
    let sub_props = run(&mut s, "occurrence.properties", json!({"occurrence": sub_occ, "path": [occ, sub_occ]}));
    let sub_warnings: Vec<&str> = sub_props["warnings"].as_array().expect("Sub warnings").iter().filter_map(Value::as_str).collect();
    assert!(
        sub_warnings.iter().any(|w| w.contains("SubPart") && w.contains("not imported")),
        "Sub occurrence should warn about SubPart: {sub_warnings:?}"
    );
    assert!(!sub_warnings.iter().any(|w| w.contains("PartMid")), "Sub occurrence should not warn about parent's PartMid: {sub_warnings:?}");

    let asm_path = dir.join("assembly-structured.sc");
    run(&mut s, "file.save", json!({"path": asm_path}));
    let mut reopened = crate::session();
    run(&mut reopened, "doc.open", json!({"path": asm_path}));
    assert_properties_match(&mut reopened, occ, &surviving, &["PartMid", "SubPart"], "structured-reopened-cached");

    let mut cold = crate::session_opened_at((*reopened.doc).clone(), None, None);
    assert_properties_match(&mut cold, occ, &surviving, &["PartMid", "SubPart"], "structured-reopened-cold");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn legacy_dense_records_import_realigns_to_record_slots_on_cold_open_and_recovery() {
    let dir = temp_dir("legacy-dense");
    let (src_path, all_expected) = build_source(&dir);

    // Case 1: Legacy dense file where middle record (slot 1: PartMid) was already unreadable at insert time.
    {
        let mut s = crate::session();
        let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": false}));
        let occ = ins["occurrence"].as_u64().unwrap();
        let comp = ins["component"].as_u64().unwrap();
        let fid = s.doc.links.get(&comp).unwrap().feature;
        let faces_b_before = face_names_of(&mut s, "PartB");
        let faces_c_before = face_names_of(&mut s, "PartC");
        let faces_sub_before = face_names_of(&mut s, "SubPart");

        let orig_records = break_record(&mut s, comp, "PartMid");
        let broken_records = match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::Import { records: Some(r), .. } => r.clone(),
            _ => panic!("expected records"),
        };
        let imp = solidcraft_kernel::records_import_shared(&broken_records).unwrap();
        assert_eq!(imp.bodies.len(), 4);

        // Rewrite feature into the exact legacy dense layout main produced when slot 1 failed at insert.
        let mut legacy_doc = (*s.doc).clone();
        let f = legacy_doc.feature_mut(fid).unwrap();
        f.body_names.remove(1);
        assert_eq!(f.body_names, ["PartA", "PartB", "PartC", "SubPart"]);
        if f.link_faces.len() == 5 {
            f.link_faces.remove(1);
        }
        if f.link_threads.len() == 5 {
            f.link_threads.remove(1);
        }
        if let solidcraft_doc::FeatureKind::Import { components, .. } = &mut f.kind {
            *components = imp.tree.clone();
            assert_eq!(components[0].bodies, [0, 1, 2, 3]);
            assert_eq!(components[0].left_out.len(), 1);
            assert_eq!(components[0].left_out[0].at, 1);
        }

        let mut cold = crate::session_opened_at(legacy_doc, None, None);
        let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "PartMid").cloned().collect();
        assert_properties_match(&mut cold, occ, &surviving, &["PartMid"], "legacy-dense-middle-cold");
        assert_eq!(face_names_of(&mut cold, "PartB"), faces_b_before, "legacy-dense PartB faces");
        assert_eq!(face_names_of(&mut cold, "PartC"), faces_c_before, "legacy-dense PartC faces");
        assert_eq!(face_names_of(&mut cold, "SubPart"), faces_sub_before, "legacy-dense SubPart faces");
        assert_eq!(cold.doc.feature(fid).unwrap().body_names, ["PartA", "", "PartB", "PartC", "SubPart"]);

        // Now PartMid becomes readable again: cold open restores all 5 bodies cleanly.
        let mut recovered_doc = (*cold.doc).clone();
        if let solidcraft_doc::FeatureKind::Import { records, .. } = &mut recovered_doc.feature_mut(fid).unwrap().kind {
            *records = Some(orig_records);
        }
        let mut recovered = crate::session_opened_at(recovered_doc, None, None);
        assert_properties_match(&mut recovered, occ, &all_expected, &[], "legacy-dense-middle-recovered");
    }

    // Case 2: Legacy dense file where trailing record (slot 4: SubPart) was unreadable at insert time.
    {
        let mut s = crate::session();
        let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": false}));
        let occ = ins["occurrence"].as_u64().unwrap();
        let comp = ins["component"].as_u64().unwrap();
        let fid = s.doc.links.get(&comp).unwrap().feature;

        let orig_records = break_record(&mut s, comp, "SubPart");
        let broken_records = match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::Import { records: Some(r), .. } => r.clone(),
            _ => panic!("expected records"),
        };
        let imp = solidcraft_kernel::records_import_shared(&broken_records).unwrap();
        assert_eq!(imp.bodies.len(), 4);

        let mut legacy_doc = (*s.doc).clone();
        let f = legacy_doc.feature_mut(fid).unwrap();
        f.body_names.pop();
        if f.link_faces.len() == 5 {
            f.link_faces.pop();
        }
        if let solidcraft_doc::FeatureKind::Import { components, .. } = &mut f.kind {
            *components = imp.tree.clone();
            assert_eq!(components[0].left_out.len(), 1);
            assert_eq!(components[0].left_out[0].at, 4);
        }

        let mut cold = crate::session_opened_at(legacy_doc, None, None);
        let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "SubPart").cloned().collect();
        assert_properties_match(&mut cold, occ, &surviving, &["SubPart"], "legacy-dense-trailing-cold");

        let mut recovered_doc = (*cold.doc).clone();
        if let solidcraft_doc::FeatureKind::Import { records, .. } = &mut recovered_doc.feature_mut(fid).unwrap().kind {
            *records = Some(orig_records);
        }
        let mut recovered = crate::session_opened_at(recovered_doc, None, None);
        assert_properties_match(&mut recovered, occ, &all_expected, &[], "legacy-dense-trailing-recovered");
    }

    // Case 3: Pre-rotated #16857 file where realign_import previously moved PartMid to trailing slot 4.
    {
        let mut s = crate::session();
        let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": false}));
        let occ = ins["occurrence"].as_u64().unwrap();
        let comp = ins["component"].as_u64().unwrap();
        let fid = s.doc.links.get(&comp).unwrap().feature;

        let orig_records = break_record(&mut s, comp, "PartMid");
        let broken_records = match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::Import { records: Some(r), .. } => r.clone(),
            _ => panic!("expected records"),
        };
        let imp = solidcraft_kernel::records_import_shared(&broken_records).unwrap();

        let mut rotated_doc = (*s.doc).clone();
        let f = rotated_doc.feature_mut(fid).unwrap();
        let mid_name = f.body_names.remove(1);
        f.body_names.push(mid_name);
        if f.link_faces.len() == 5 {
            let mid_faces = f.link_faces.remove(1);
            f.link_faces.push(mid_faces);
        }
        if let solidcraft_doc::FeatureKind::Import { components, .. } = &mut f.kind {
            let mut tree = imp.tree.clone();
            tree[0].bodies.push(4);
            tree[0].items.push(1);
            *components = tree;
        }

        let mut cold = crate::session_opened_at(rotated_doc, None, None);
        let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "PartMid").cloned().collect();
        assert_properties_match(&mut cold, occ, &surviving, &["PartMid"], "legacy-rotated-cold");
        assert_eq!(cold.doc.feature(fid).unwrap().body_names, ["PartA", "PartMid", "PartB", "PartC", "SubPart"]);

        let mut recovered_doc = (*cold.doc).clone();
        if let solidcraft_doc::FeatureKind::Import { records, .. } = &mut recovered_doc.feature_mut(fid).unwrap().kind {
            *records = Some(orig_records);
        }
        let mut recovered = crate::session_opened_at(recovered_doc, None, None);
        assert_properties_match(&mut recovered, occ, &all_expected, &[], "legacy-rotated-recovered");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn initial_insert_with_unreadable_record_keeps_record_slots_through_open_and_recovery() {
    let dir = temp_dir("initial-unreadable");
    let (src_path, all_expected) = build_source(&dir);

    // Prepare a fresh records-indexed feature whose middle record (PartMid) is already unreadable
    // from the start, with canonical record-indexed components and body_names.
    let mut s = crate::session();
    let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": false}));
    let occ = ins["occurrence"].as_u64().unwrap();
    let comp = ins["component"].as_u64().unwrap();
    let fid = s.doc.links.get(&comp).unwrap().feature;
    let faces_b_before = face_names_of(&mut s, "PartB");
    let orig_records = break_record(&mut s, comp, "PartMid");
    let initial_doc = (*s.doc).clone();

    // First evaluation on a brand-new session with no saved model (initial cold evaluation).
    let mut first = crate::session_opened_at(initial_doc, None, None);
    let surviving: Vec<ExpectedBody> = all_expected.iter().filter(|e| e.name != "PartMid").cloned().collect();
    assert_properties_match(&mut first, occ, &surviving, &["PartMid"], "initial-unreadable-first");
    assert_eq!(face_names_of(&mut first, "PartB"), faces_b_before, "initial-unreadable PartB faces");
    assert_eq!(first.doc.feature(fid).unwrap().body_names, ["PartA", "PartMid", "PartB", "PartC", "SubPart"]);

    // Save, reopen cached, and reopen cold without cache.
    let asm_path = dir.join("initial-unreadable.sc");
    run(&mut first, "file.save", json!({"path": asm_path}));
    let mut reopened = crate::session();
    run(&mut reopened, "doc.open", json!({"path": asm_path}));
    assert_properties_match(&mut reopened, occ, &surviving, &["PartMid"], "initial-unreadable-reopened");

    let mut cold = crate::session_opened_at((*reopened.doc).clone(), None, None);
    assert_properties_match(&mut cold, occ, &surviving, &["PartMid"], "initial-unreadable-cold");
    assert_eq!(cold.doc.feature(fid).unwrap().body_names, ["PartA", "PartMid", "PartB", "PartC", "SubPart"]);

    // Restore the record and verify cold open recovers PartMid in slot 1 with Brass and zero warnings.
    let mut recovered_doc = (*cold.doc).clone();
    if let solidcraft_doc::FeatureKind::Import { records, .. } = &mut recovered_doc.feature_mut(fid).unwrap().kind {
        *records = Some(orig_records);
    }
    let mut recovered = crate::session_opened_at(recovered_doc, None, None);
    assert_properties_match(&mut recovered, occ, &all_expected, &[], "initial-unreadable-recovered");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn structured_import_warns_subcomponent_when_missing_body_has_unrecorded_owner() {
    let dir = temp_dir("unknown-owner-sub");
    let (src_path, _) = build_source(&dir);

    let mut s = crate::session();
    let ins = run(&mut s, "component.insert_design", json!({"path": src_path, "structure": true}));
    let occ = ins["occurrence"].as_u64().unwrap();
    let comp = ins["component"].as_u64().unwrap();
    let sub_occ = s.doc.occurrences.iter().find(|o| o.parent == comp).expect("nested Sub occurrence").id;
    let fid = s.doc.links.get(&comp).unwrap().feature;

    let _orig = break_record(&mut s, comp, "SubPart");
    // Simulate a legacy import whose missing SubPart slot has no recorded name or owner mapping.
    let mut legacy_doc = (*s.doc).clone();
    legacy_doc.body_components.remove("SubPart");
    legacy_doc.feature_mut(fid).unwrap().body_names[4].clear();

    let mut cold = crate::session_opened_at(legacy_doc, None, None);
    let sub_props = run(&mut cold, "occurrence.properties", json!({"occurrence": sub_occ, "path": [occ, sub_occ]}));
    let sub_warnings: Vec<&str> =
        sub_props["warnings"].as_array().expect("Sub warnings when owner unknown").iter().filter_map(Value::as_str).collect();
    assert!(
        sub_warnings.iter().any(|w| w.contains("SubPart") && w.contains("not imported") && w.contains("adds no mass")),
        "expected warning on nested Sub when SubPart owner is unrecorded: {sub_warnings:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
