//! The fingerprint of an Import is written out once, and again exactly when its input changes
//! (#27260). The fingerprints are checked against [`feature_json_as_it_was`], the function that
//! wrote every import out again for every fingerprint, kept here as it was.

use std::cell::Cell;

use super::*;

thread_local! {
    static WRITTEN: Cell<usize> = const { Cell::new(0) };
}

/// An import's fingerprint text written out on this thread.
pub(super) fn count_written() {
    WRITTEN.with(|c| c.set(c.get() + 1));
}

/// The import fingerprint texts `f` writes out on this thread.
fn written(f: impl FnOnce()) -> usize {
    WRITTEN.with(|c| c.set(0));
    f();
    WRITTEN.with(Cell::get)
}

/// [`feature_json`] as it was before the texts of imports were kept: every import written out
/// again for every fingerprint.
fn feature_json_as_it_was(f: &Feature, steps: &ImportDigests) -> String {
    // Requests record the user's naming intent; only the evaluated pins affect evaluation.
    // Strip provenance for every kind, including imports and sketches, without changing
    // document serialization or the full Feature equality used by history and script replay.
    let definition;
    let f = if f.requested_body_names.is_empty() {
        f
    } else {
        definition = {
            let mut feature = f.clone();
            feature.requested_body_names.clear();
            feature
        };
        &definition
    };
    if matches!(&f.kind, FeatureKind::MeshImport { .. }) {
        let mut g = f.clone();
        let mut digests = Vec::new();
        if let FeatureKind::MeshImport { meshes, .. } = &mut g.kind {
            for (index, mesh) in meshes.iter_mut().enumerate() {
                digests.push(steps.mesh(f.id, index, mesh).unwrap_or_else(|| mesh_content_digest(mesh)));
                mesh.positions = Arc::from([]);
                mesh.triangles = Arc::from([]);
                mesh.corner_normals = Arc::from([]);
            }
        }
        // Keep the complete definition (including mesh order, names and colors) without
        // writing the large numeric arrays out again. Equal content in fresh Arcs hashes alike.
        return serde_json::to_string(&(g, digests)).unwrap_or_default();
    }
    if let FeatureKind::Import { step, records, .. } = &f.kind {
        let mut g = f.clone();
        if let FeatureKind::Import { step: text, records: kept, .. } = &mut g.kind {
            let digest = steps.get(f.id, step).unwrap_or_else(|| step_text_digest(step));
            // Records stand in by their digest, as the STEP text does.
            let of_records = records.as_ref().map(|r| steps.records_digest(f.id, r).unwrap_or_else(|| records_digest(r)));
            *kept = None;
            *text = match of_records {
                Some(r) => Arc::from(format!("{digest:016x}:{}:records:{r:016x}", step.len())),
                None => Arc::from(format!("{digest:016x}:{}", step.len())),
            };
        }
        return serde_json::to_string(&g).unwrap_or_default();
    }
    if let FeatureKind::Sketch { .. } = &f.kind {
        let mut g = f.clone();
        if let FeatureKind::Sketch { sketch, .. } = &mut g.kind {
            fingerprint_sketch(sketch);
        }
        return serde_json::to_string(&g).unwrap_or_default();
    }
    serde_json::to_string(f).unwrap_or_default()
}

/// An imported part in its own component (copied from the cost tests).
fn add_imported_part(doc: &mut Document, part_name: &str, body_name: &str, origin_x: f64, size: f64) -> (u64, u64) {
    let solid = kernel::box_solid(Vec3::new(origin_x, 0.0, 0.0), Vec3::new(origin_x + size, size, size)).unwrap();
    let step: Arc<str> = kernel::step_export(&[&solid], part_name).unwrap().into();
    let comp = doc.add_component(Some(part_name), 0).unwrap();
    let kind = FeatureKind::Import {
        file: format!("{part_name}.step"),
        step,
        components: Arc::default(),
        skip: Vec::new(),
        records: None,
        body_index: None,
    };
    let id = doc.add_feature(kind, Some(part_name)).unwrap();
    let f = doc.feature_mut(id).unwrap();
    f.component = comp;
    f.body_names = vec![body_name.into()];
    (comp, id)
}

/// A box kept as B-rep records (copied from the parallel evaluation tests).
fn records_box(origin: Vec3, size: Vec3, name: &str) -> kernel::SharedRecords {
    let brep = kernel::box_solid(origin, origin + size).unwrap().try_record().unwrap().clone();
    let face_origin = (0..brep.faces.len() as u64).collect();
    kernel::SharedRecords::new(kernel::ImportRecords::new(
        vec![kernel::RecordBody {
            name: name.into(),
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            brep: Some(brep),
            face_origin,
            sheet: false,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        }],
        vec![step_node(name)],
        Vec::new(),
        "test".into(),
    ))
}

fn step_node(name: &str) -> kernel::StepNode {
    kernel::StepNode {
        name: name.into(),
        occurrence: None,
        transform: crate::IDENTITY,
        metadata: Default::default(),
        bodies: vec![0],
        items: Vec::new(),
        left_out: Vec::new(),
        children: Vec::new(),
    }
}

/// An imported, linked source with one component, whose ids no other test shares (the
/// fingerprint texts are kept by feature id for every thread).
fn linked_import(faces: usize) -> Feature {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(9_000_000_000);
    let mut doc = Document::new("one link");
    let (_, id) = add_imported_part(&mut doc, "Link", "Link body", 0.0, 10.0);
    let mut f = doc.feature(id).unwrap().clone();
    f.id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    f.link_faces = vec![(0..faces).map(|k| format!("F{}:link:face{k}", f.id)).collect()].into();
    if let FeatureKind::Import { components, .. } = &mut f.kind {
        let mut nodes = components.to_vec();
        nodes.push(step_node("Link"));
        *components = Arc::from(nodes);
    }
    f
}

fn text_of(f: &Feature) -> Arc<str> {
    match &f.kind {
        FeatureKind::Import { step, .. } => step.clone(),
        _ => panic!("an import"),
    }
}

fn set_records(f: &mut Feature, to: Option<&kernel::SharedRecords>) {
    if let FeatureKind::Import { records, .. } = &mut f.kind {
        *records = to.cloned();
    }
}

fn set_components(f: &mut Feature, edit: impl FnOnce(&mut Vec<kernel::StepNode>)) {
    if let FeatureKind::Import { components, .. } = &mut f.kind {
        let mut nodes = components.to_vec();
        edit(&mut nodes);
        *components = Arc::from(nodes);
    }
}

/// The fingerprint of an import written out again, as it was for every fingerprint: one text
/// written each time.
fn written_every_time(f: &Feature, steps: &ImportDigests) -> u64 {
    count_written();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    feature_json_as_it_was(f, steps).hash(&mut h);
    h.finish()
}

fn cached(f: &Feature, steps: &ImportDigests) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    assert!(hash_feature_json(f, steps, &mut h).is_none());
    h.finish()
}

/// The kept fingerprint of `f` is the one written out again would give, and so is its text.
fn assert_same_as_it_was(f: &Feature, steps: &ImportDigests, what: &str) -> u64 {
    assert_eq!(feature_json(f, steps), feature_json_as_it_was(f, steps), "{what}: another text");
    let kept = cached(f, steps);
    assert_eq!(kept, written_every_time(f, steps), "{what}: a stale text");
    kept
}

/// Each change to an import is another fingerprint, the very one written out again would give;
/// what the text never holds (the requested body names, the STEP text held by another copy) is not.
#[test]
fn an_imports_fingerprint_follows_every_field_of_it() {
    let steps = ImportDigests::default();
    let records = records_box(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0), "Records");
    type Edit = (&'static str, bool, Box<dyn Fn(&mut Feature)>);
    let edits: Vec<Edit> = vec![
        ("linked face names", true, Box::new(|f: &mut Feature| Arc::make_mut(&mut f.link_faces)[0][1] = "F1:link:renamed".into())),
        ("a linked face more", true, Box::new(|f: &mut Feature| Arc::make_mut(&mut f.link_faces)[0].push("F1:link:extra".into()))),
        (
            "linked face numbers",
            true,
            Box::new(|f: &mut Feature| f.link_face_numbers.bodies = vec![crate::linked_face_numbers::FaceNumbers { faces: vec![1, 0], next: 2 }]),
        ),
        ("body names", true, Box::new(|f: &mut Feature| f.body_names = vec!["Renamed".into()])),
        ("name", true, Box::new(|f: &mut Feature| f.name = "Other".into())),
        ("suppressed", true, Box::new(|f: &mut Feature| f.suppressed = true)),
        ("component", true, Box::new(|f: &mut Feature| f.component = 3)),
        ("made component", true, Box::new(|f: &mut Feature| f.made_component = Some(3))),
        ("link threads", true, Box::new(|f: &mut Feature| f.link_threads = vec![Vec::new()])),
        (
            "file name",
            true,
            Box::new(|f: &mut Feature| {
                if let FeatureKind::Import { file, .. } = &mut f.kind {
                    *file = "other.step".into()
                }
            }),
        ),
        ("a component more", true, Box::new(|f: &mut Feature| set_components(f, |c| c.push(step_node("Other"))))),
        ("no components", true, Box::new(|f: &mut Feature| set_components(f, Vec::clear))),
        ("a component renamed", true, Box::new(|f: &mut Feature| set_components(f, |c| c[0].name = "Renamed".into()))),
        ("a component placed elsewhere", true, Box::new(|f: &mut Feature| set_components(f, |c| c[0].transform[3][0] = 5.0))),
        ("a component's bodies", true, Box::new(|f: &mut Feature| set_components(f, |c| c[0].bodies.push(1)))),
        (
            "skipped bodies",
            true,
            Box::new(|f: &mut Feature| {
                if let FeatureKind::Import { skip, .. } = &mut f.kind {
                    skip.push(1)
                }
            }),
        ),
        (
            "body index",
            true,
            Box::new(|f: &mut Feature| {
                if let FeatureKind::Import { body_index, .. } = &mut f.kind {
                    *body_index = Some(2)
                }
            }),
        ),
        ("records", true, Box::new(move |f: &mut Feature| set_records(f, Some(&records)))),
        (
            "STEP text",
            true,
            Box::new(|f: &mut Feature| {
                let other = kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 4.0, 4.0)).unwrap();
                if let FeatureKind::Import { step, .. } = &mut f.kind {
                    *step = kernel::step_export(&[&other], "test").unwrap().into();
                }
            }),
        ),
        (
            "the same STEP text held by another copy",
            false,
            Box::new(|f: &mut Feature| {
                let text = text_of(f).to_string();
                if let FeatureKind::Import { step, .. } = &mut f.kind {
                    *step = Arc::from(text);
                }
            }),
        ),
        ("requested body names", false, Box::new(|f: &mut Feature| f.requested_body_names = vec!["Asked".into()])),
    ];
    for (what, changes, edit) in edits {
        let base = linked_import(4);
        let before = assert_same_as_it_was(&base, &steps, what);
        let mut edited = base.clone();
        edit(&mut edited);
        let after = assert_same_as_it_was(&edited, &steps, what);
        assert_eq!(before != after, changes, "{what}");
        // Back to what it was: the text it had, not the one written last.
        assert_eq!(assert_same_as_it_was(&base, &steps, what), before, "{what}: back");
    }
}

/// Records come and go and change: each is another fingerprint, the one written out again would
/// give. They are compared by their content, so the same records in another copy are written
/// out no more.
#[test]
fn an_imports_fingerprint_follows_its_records() {
    let steps = ImportDigests::default();
    let a = records_box(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0), "Part");
    let b = records_box(Vec3::ZERO, Vec3::new(10.0, 12.0, 10.0), "Part");
    let a_again = kernel::SharedRecords::new(kernel::ImportRecords::clone(a.as_arc()));
    let mut base = linked_import(4);
    // A file read as records keeps no STEP text.
    if let FeatureKind::Import { step, .. } = &mut base.kind {
        *step = Arc::from("");
    }
    let sequence = [("none", None), ("a", Some(&a)), ("none again", None), ("b", Some(&b)), ("a in another copy", Some(&a_again)), ("a", Some(&a))];
    let mut fingerprints = Vec::new();
    let count = written(|| {
        for (what, records) in sequence {
            let mut f = base.clone();
            set_records(&mut f, records);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            assert!(hash_feature_json(&f, &steps, &mut h).is_none());
            fingerprints.push((what, h.finish()));
        }
    });
    // Written for the first, then once for every change; not for `a` after the same records in
    // another copy.
    assert_eq!(count, 5, "{fingerprints:?}");
    for (what, records) in sequence {
        let mut f = base.clone();
        set_records(&mut f, records);
        let expected = fingerprints.iter().find(|(w, _)| *w == what).unwrap().1;
        assert_eq!(assert_same_as_it_was(&f, &steps, what), expected, "{what}");
    }
    let fp = |i: usize| fingerprints[i].1;
    assert_eq!(fp(0), fp(2), "no records, as before");
    assert_eq!(fp(1), fp(4), "the same records in another copy");
    assert_eq!(fp(1), fp(5));
    assert_ne!(fp(0), fp(1), "records present against none");
    assert_ne!(fp(1), fp(3), "other records");
    assert_ne!(fp(0), fp(3));
}

/// Random edits (fixed seed) to a few imports, each fingerprinted after every edit: always the
/// fingerprint and the text written out again would give, edits that undo an earlier one
/// included.
#[test]
fn random_edits_to_imports_keep_the_fingerprints_written_out_again() {
    let steps = ImportDigests::default();
    let records = [records_box(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0), "R"), records_box(Vec3::ZERO, Vec3::new(8.0, 10.0, 10.0), "R")];
    let other = kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 4.0, 4.0)).unwrap();
    let texts: [Arc<str>; 2] = [text_of(&linked_import(1)), kernel::step_export(&[&other], "test").unwrap().into()];
    let mut features: Vec<Feature> = (0..4).map(|_| linked_import(6)).collect();
    let mut seed = 0x2726_0003_u64;
    let mut next = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    for step in 0..300 {
        let at = (next() % features.len() as u64) as usize;
        let edit = next() % 9;
        let v = next() % 3;
        let f = &mut features[at];
        match edit {
            0 => {
                let len = f.link_faces[0].len();
                Arc::make_mut(&mut f.link_faces)[0][(v as usize) % len] = format!("F{}:link:r{v}", f.id);
            }
            1 => f.suppressed = !f.suppressed,
            2 => f.body_names = vec![format!("Body {v}")],
            3 => set_records(f, [None, Some(&records[0]), Some(&records[1])][v as usize]),
            4 => set_components(f, |c| c[0].transform[3][0] = v as f64),
            5 => {
                if let FeatureKind::Import { skip, .. } = &mut f.kind {
                    *skip = (0..v).collect();
                }
            }
            6 => f.requested_body_names = vec![format!("Asked {v}")],
            7 => {
                if let FeatureKind::Import { step, .. } = &mut f.kind {
                    // A shared text, or the first in another copy.
                    *step = if v == 2 { Arc::from(texts[0].to_string()) } else { texts[v as usize].clone() };
                }
            }
            _ => set_components(f, |c| c[0].name = format!("Node {v}")),
        }
        for (i, f) in features.iter().enumerate() {
            assert_same_as_it_was(f, &steps, &format!("step {step}, import {i}"));
        }
    }
}

/// Fingerprinting the imports of a design again and again writes each out once: the count of
/// texts written, against one for every import and every fingerprint.
#[test]
fn an_import_is_written_out_once_however_often_it_is_fingerprinted() {
    let steps = ImportDigests::default();
    let (links, rounds) = (6usize, 5usize);
    let features: Vec<Feature> = (0..links).map(|_| linked_import(8)).collect();
    let old = written(|| {
        for _ in 0..rounds {
            for f in &features {
                written_every_time(f, &steps);
            }
        }
    });
    let new = written(|| {
        for _ in 0..rounds {
            for f in &features {
                cached(f, &steps);
            }
        }
    });
    assert_eq!((old, new), (links * rounds, links));
    // One of them relinked (new face names): written again once, and no other.
    let mut relinked = features.clone();
    Arc::make_mut(&mut relinked[2].link_faces)[0].reverse();
    let again = written(|| {
        for _ in 0..rounds {
            for f in &relinked {
                cached(f, &steps);
            }
        }
    });
    assert_eq!(again, 1);
    assert_ne!(cached(&relinked[2], &steps), cached(&features[2], &steps));
}

/// A link updated and the design evaluated again: the import is evaluated again, as it was when its
/// fingerprint was written out each time, and the imports beside it are not.
#[test]
fn a_relinked_import_is_evaluated_again_and_its_neighbours_are_not() {
    let mut doc = Document::new("relinked");
    let ids: Vec<u64> =
        (0..4).map(|i| add_imported_part(&mut doc, &format!("Part {i}"), &format!("Body {i}"), 30.0 * f64::from(i), 10.0).1).collect();
    for &id in &ids {
        doc.feature_mut(id).unwrap().link_faces = vec![vec![format!("F{id}:link:a"), format!("F{id}:link:b")]].into();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let fingerprints = |m: &Model| m.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    let first = fingerprints(&model);
    model.evaluate(&doc);
    assert_eq!(fingerprints(&model), first);
    assert_eq!(model.last_recomputed, 0, "nothing changed: nothing is evaluated again");

    // What Update Links writes for a link whose design renamed a face and a body.
    let f = doc.feature_mut(ids[2]).unwrap();
    Arc::make_mut(&mut f.link_faces)[0][1] = format!("F{}:link:renamed", ids[2]);
    f.body_names = vec!["Renamed body".into()];
    model.evaluate(&doc);
    let second = fingerprints(&model);
    assert_eq!(&second[..2], &first[..2], "the imports before it keep their fingerprints");
    assert_ne!(second[2], first[2], "the relinked import has another fingerprint");
    assert_ne!(second[3], first[3], "and what follows it, which is built on it");
    assert!(model.last_recomputed >= 1, "the relinked import is evaluated again");
    assert!(model.state().body("Renamed body").is_some(), "{:?}", model.state().bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    // Put back, it is the first fingerprint again.
    let f = doc.feature_mut(ids[2]).unwrap();
    Arc::make_mut(&mut f.link_faces)[0][1] = format!("F{}:link:b", ids[2]);
    f.body_names = vec!["Body 2".into()];
    model.evaluate(&doc);
    assert_eq!(fingerprints(&model), first);
}

/// Bench A (of #27260), in the dev profile (the counts are the same in every profile; the times
/// are only indicative):
/// `cargo test -p solidcraft-doc --lib bench_import_fingerprints -- --ignored --nocapture`
/// The fingerprints of `L` linked imports (300 face names each), written out each time as they
/// were and kept as they are, over 20 evaluations.
#[test]
#[ignore = "bench"]
fn bench_import_fingerprints() {
    use std::time::Instant;
    let steps = ImportDigests::default();
    for links in [10usize, 50, 200] {
        let features: Vec<Feature> = (0..links).map(|_| linked_import(300)).collect();
        let rounds = 20;
        let mut old_ms = f64::MAX;
        let mut new_ms = f64::MAX;
        let (mut old_written, mut new_written) = (0, 0);
        for _ in 0..3 {
            let start = Instant::now();
            old_written = written(|| {
                for _ in 0..rounds {
                    for f in &features {
                        written_every_time(f, &steps);
                    }
                }
            });
            old_ms = old_ms.min(start.elapsed().as_secs_f64() * 1e3);
            let fresh: Vec<Feature> = (0..links).map(|_| linked_import(300)).collect();
            let start = Instant::now();
            new_written = written(|| {
                for _ in 0..rounds {
                    for f in &fresh {
                        cached(f, &steps);
                    }
                }
            });
            new_ms = new_ms.min(start.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "A fingerprints L={links:<3} {rounds} evaluations  texts written {old_written}->{new_written}  time {old_ms:.2} ms -> {new_ms:.2} ms"
        );
    }
}

/// Setting a step's material changes no fingerprint, so nothing is evaluated for it: a frame's, and
/// one a damaged design holds on an import or a mesh.
#[test]
fn the_material_of_a_step_is_not_in_its_fingerprint() {
    let steps = ImportDigests::default();
    let mut doc = Document::new("fingerprint");
    let frame =
        crate::end_plate::tests::add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], crate::end_plate::tests::tube(), "T", serde_json::json!({}));
    for f in [doc.feature(frame).unwrap().clone(), linked_import(4)] {
        let print = |f: &Feature| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let written = hash_feature_json(f, &steps, &mut h);
            (written.is_some(), feature_json(f, &steps), h.finish())
        };
        let before = print(&f);
        for material in [crate::FeatureMaterial::Named("S355J2".into()), crate::FeatureMaterial::Member] {
            assert_eq!(print(&Feature { material: Some(material), ..f.clone() }), before, "{}", f.name);
        }
    }
}
