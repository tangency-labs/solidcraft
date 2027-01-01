//! A design opened from the model its file keeps is the design evaluated again: the same
//! results, the same bodies (to the bit), the same face names and volumes after every feature,
//! and the same after an edit made to both.

use cad_geom::det::DetMath;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::{ModelBody, ModelState, SavedModel};

fn corpus() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "solidcraft")).collect();
    v.sort();
    v
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("solidcraft-model-cache-{}-{name}.solidcraft", std::process::id()))
}

fn open(path: &Path) -> Session {
    let mut s = crate::cli_support::session();
    s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    s
}

fn body(name: &str, b: &ModelBody) -> Value {
    let measured = solidcraft_engine::kernel::measure(&b.body).ok();
    json!({
        "name": b.name, "feature": b.feature, "component": b.component, "source": b.source_name, "transferred": b.transferred,
        "brep": solidcraft_engine::kernel::encode_native_body(&b.body).map(|bytes| format!("{:x}", sha(&bytes))).unwrap_or_else(|e| format!("{name}: {e}")),
        "faces": *solidcraft_engine::doc::naming::face_names(b),
        "volume": measured.as_ref().map(|m| m.volume.to_bits()), "area": measured.as_ref().map(|m| m.area.to_bits()),
        "look": b.imported.as_ref().map(|l| format!("{l:?}")),
    })
}

fn sha(bytes: &[u8]) -> u128 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let a = h.finish();
    bytes.len().hash(&mut h);
    (u128::from(a) << 64) | u128::from(h.finish())
}

fn state(name: &str, st: &Arc<ModelState>) -> Value {
    json!({
        "bodies": st.bodies.iter().map(|b| body(name, b)).collect::<Vec<_>>(),
        "sketches": st.sketches.iter().map(|s| json!([s.feature, s.name, s.plane, s.sketch, s.report, s.profiles.len()])).collect::<Vec<_>>(),
        "counter": st.body_counter, "sheets": st.surface_sheets, "threads": st.threads, "construct": format!("{:?}", st.construct),
    })
}

/// Everything a model holds that the rest of the app reads.
fn model(name: &str, s: &Session) -> Value {
    let results: Vec<Value> = s
        .model
        .results
        .iter()
        .map(|r| json!({"id": r.id, "name": r.name, "error": r.error, "warning": r.warning, "skipped": r.skipped, "state": state(name, &r.state)}))
        .collect();
    json!({"results": results, "world": state(name, &s.world_state().unwrap())})
}

/// The same edit on both: a parameter's value when the design has one, else a new body.
fn edit(s: &mut Session) {
    let param = s.doc.params.first().map(|p| (p.name.clone(), p.expr.clone()));
    match param {
        Some((name, expr)) => {
            s.execute("parameters.change", &json!({"name": name, "expression": format!("({expr}) * 1.05")})).unwrap();
        }
        None => {
            s.execute("solid.box", &json!({"length": 7, "width": 8, "height": 9, "operation": "new"})).unwrap();
        }
    }
}

/// When another kernel holds the bodies (`SOLIDCRAFT_KERNEL=loopback`, say), where saving,
/// opening and then editing `name` still read a held body's record: the lines read since
/// `before`, most first.
/// Printed (run with `--nocapture --test-threads 1`, the counts are the process's), never failed.
#[allow(clippy::print_stderr)] // the report is for the person running the test
fn report_reads(name: &str, phase: &str, before: &solidcraft_kernel::RecordReads) -> solidcraft_kernel::RecordReads {
    let now = solidcraft_kernel::record_reads();
    if now.reads > before.reads {
        let earlier =
            |file: &str, line: u32| before.sites.iter().find(|s| s.file == file && s.line == line).map_or((0, 0), |s| (s.reads, s.conversions));
        let mut sites: Vec<(u64, u64, String)> = now
            .sites
            .iter()
            .map(|s| {
                let (reads, made) = earlier(s.file, s.line);
                (s.conversions - made, s.reads - reads, format!("{}:{}", s.file, s.line))
            })
            .filter(|s| s.1 > 0)
            .collect();
        sites.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        eprintln!("{name}: {phase} read held records {} times", now.reads - before.reads);
        for (made, reads, at) in sites.iter().take(20) {
            eprintln!("  {made:>6} made {reads:>8} reads  {at}");
        }
    }
    now
}

fn check(name: &str, mut built: Session) {
    let path = temp(name);
    let reads = solidcraft_kernel::record_reads();
    built.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
    let reads = report_reads(name, "saving", &reads);
    let bytes = std::fs::read(&path).unwrap();
    assert!(solidcraft_engine::io::read_design_geometry(&bytes).is_some(), "{name}: the save keeps the model");
    let mut cached = open(&path);
    report_reads(name, "opening", &reads);
    assert_eq!(cached.model.last_recomputed, 0, "{name}: opened without evaluating");
    let mut rebuilt = crate::cli_support::session_new(solidcraft_engine::io::read_design(&bytes).unwrap());
    assert!(rebuilt.model.last_recomputed > 0);
    assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: opened from the file's model");
    let reads = solidcraft_kernel::record_reads();
    edit(&mut cached);
    report_reads(name, "editing after opening", &reads);
    edit(&mut rebuilt);
    assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: after the same edit");
    cached.execute("edit.undo", &json!({})).unwrap();
    rebuilt.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: after undoing it");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.bak", path.display()));
}

#[test]
fn corpus_designs_open_from_their_model_as_evaluated() {
    let paths = corpus();
    crate::cli_support::run_parallel(paths.len(), |idx| {
        let p = &paths[idx];
        let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let s = open(p);
        // Names saved before format 14 are found again through names worked out from geometry on
        // demand, which a saved model does not keep.
        let legacy = s.doc.to_json().contains(&format!("\"{}", solidcraft_engine::doc::naming::LEGACY_MARK));
        if s.model.results.iter().any(|r| r.error.is_some()) || legacy {
            // Not kept: a model with errors, or names saved before format 14.
            let path = temp(&format!("corpus-{idx}-{name}"));
            let mut s = s;
            s.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
            assert!(solidcraft_engine::io::read_design_geometry(&std::fs::read(&path).unwrap()).is_none(), "{name}");
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(format!("{}.bak", path.display()));
            return;
        }
        check(&name, s);
    });
}

#[test]
fn sample_designs_open_from_their_model_as_evaluated() {
    let samples = solidcraft_engine::sample::samples();
    crate::cli_support::run_parallel(samples.len(), |idx| {
        let sample = &samples[idx];
        let mut s = crate::cli_support::session();
        for c in (sample.script)()["commands"].as_array().unwrap() {
            s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap_or_else(|e| panic!("{}: {e}", sample.name));
        }
        check(sample.name, s);
    });
}

/// A cut up to its boss's top face splits that face. Copies need the face point found before
/// the cut, including after opening from the saved model (#17426).
#[test]
fn reopened_patterns_and_mirrors_keep_the_faces_the_source_cut_split() {
    let pattern = json!({"features":["Boss","Slot"],"dir1":[-1,0,0],"count1":2,"spacing1":40,"name":"Pat"});
    let spacing = json!({"feature":"Pat","command":"solid.pattern.rectangular","params":{
        "features":["Boss","Slot"],"dir1":[-1,0,0],"count1":2,"spacing1":45
    }});
    let cases = [
        ("spacing", "timeline.redefine", spacing),
        ("pattern", "solid.pattern.rectangular", pattern.clone()),
        ("mirror", "solid.mirror", json!({"features":["Boss","Slot"],"plane":"YZ"})),
    ];
    crate::cli_support::run_parallel(6, |idx| {
        let thinned = idx >= 3;
        let (name, command, ref params) = cases[idx % 3];
        let mut built = crate::cli_support::session();
        for (command, params) in [
            ("solid.box", json!({"length":80,"width":10,"height":10,"corner":[-40,0,-10],"body_name":"Bar"})),
            ("sketch.create", json!({"plane":"XY","name":"B"})),
            ("sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[35,10]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch":"B","profiles":[0],"name":"Boss","distance":5,"operation":"join"})),
            ("sketch.create", json!({"plane":"XY","name":"C"})),
            ("sketch.rectangle.two_point", json!({"p0":[15,0],"p1":[25,10]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch":"C","profiles":[0],"name":"Slot","to":[20,5,5],"operation":"cut"})),
        ] {
            built.execute(command, &params).unwrap();
        }
        if name == "spacing" {
            built.execute("solid.pattern.rectangular", &pattern).unwrap();
        }
        let path = temp(&format!("split-face-{name}-{thinned}"));
        if thinned {
            let saved = built.model.saved(&built.doc).unwrap();
            let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
            let (saved, _, _) = saved.thinned(&pieces, 0).unwrap();
            assert_eq!(saved.records["states"].as_array().unwrap().len(), 1);
            let bytes = solidcraft_engine::io::write_design_container_with_cache(
                &built.design(),
                solidcraft_engine::io::DesignCompression::Fast,
                None,
                Some(&saved),
            )
            .unwrap();
            std::fs::write(&path, bytes).unwrap();
        } else {
            built.execute("file.save_as", &json!({"path":path})).unwrap();
        }
        let mut cached = open(&path);
        if thinned {
            assert!(cached.model.recomputed > 0, "{name}: states omitted from the cache were rebuilt");
            assert!(cached.model.recomputed < built.doc.features.len(), "{name}: the saved final state was adopted");
        } else {
            assert_eq!(cached.model.last_recomputed, 0, "{name}: the saved model was adopted");
        }
        built.execute(command, params).unwrap();
        cached.execute(command, params).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(model(name, &cached), model(name, &built), "{name}: the same edit before and after reopening");
        let state = cached.model.state();
        assert_eq!(state.bodies.len(), 1);
        let volume = solidcraft_engine::kernel::measure(&state.bodies[0].body).unwrap().volume;
        // Bar + two bosses, each minus its slot: 80*10*10 + 2*(30*10*5 - 10*10*5).
        assert!((volume - 10_000.0).abs() < 1e-6, "{name}: volume {volume}");
        std::fs::remove_file(path).unwrap();
    });
}

#[test]
fn imported_assemblies_open_from_their_model_as_evaluated() {
    // A STEP assembly of the hinge sample: parts placed several times.
    let mut source = crate::cli_support::session();
    let hinge = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Hinge Assembly").unwrap();
    for c in (hinge.script)()["commands"].as_array().unwrap() {
        source.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let step = std::env::temp_dir().join(format!("solidcraft-model-cache-{}-hinge.step", std::process::id()));
    source.execute("file.export", &json!({"path": step.to_string_lossy()})).unwrap();
    let mut s = crate::cli_support::session();
    s.execute("file.insert_step", &json!({"path": step.to_string_lossy()})).unwrap();
    s.execute("file.insert_step", &json!({"path": step.to_string_lossy(), "matrix": [1, 0, 0, 200, 0, 1, 0, 0, 0, 0, 1, 0]})).unwrap();
    let _ = std::fs::remove_file(&step);
    // A save while an import's parts are still checked keeps no model, without waiting (#20133):
    // the model is kept, with what the checks found, by a save once they have ended.
    for r in &s.model.results {
        if let Some(report) = &r.import_report {
            let _ = report.checks.wait();
        }
    }
    assert!(!s.model.checking_imports());
    check("imported hinge", s);
}

/// `built` saved with `saved`, a model of it that keeps only some states (as a file without room
/// for all of them does, #3220), opens as the design evaluated again: evaluating just the
/// features whose state the file left out, then after suppressing a feature at, before or after
/// each state it kept, after undoing that, and with the marker moved there and back.
fn check_thinned(name: &str, built: &Session, saved: &SavedModel) {
    let design = built.design();
    let bytes =
        solidcraft_engine::io::write_design_container_with_cache(&design, solidcraft_engine::io::DesignCompression::Fast, None, Some(saved)).unwrap();
    assert!(solidcraft_engine::io::read_design_geometry(&bytes).is_some(), "{name}: the file keeps the final state");
    let path = temp(&name.replace(' ', "-"));
    std::fs::write(&path, &bytes).unwrap();
    let mut cached = open(&path);
    let mut rebuilt = crate::cli_support::session_new(solidcraft_engine::io::read_design(&bytes).unwrap());
    let features = saved.records["features"].as_array().unwrap();
    let unkept = features.iter().filter(|f| f["skipped"] == false && f.get("state").is_none()).count();
    assert!(unkept > 0, "{name}: some states left out");
    assert_eq!(cached.model.recomputed, unkept, "{name}: evaluated just the features whose state the file left out");
    assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: opened from the file's model");
    let n = cached.doc.features.len();
    let mut at: Vec<usize> = features
        .iter()
        .enumerate()
        .filter(|(_, f)| f["skipped"] == false && f.get("state").is_some())
        .flat_map(|(k, _)| [k.saturating_sub(1), k, k + 1])
        .filter(|i| *i < n)
        .collect();
    at.dedup();
    for i in at {
        let edit = json!({"feature": cached.doc.features[i].id, "suppressed": true});
        let (a, b) = (cached.execute("timeline.suppress", &edit), rebuilt.execute("timeline.suppress", &edit));
        assert_eq!(a.is_ok(), b.is_ok(), "{name}: suppressing feature {i}");
        assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: feature {i} suppressed");
        if a.is_ok() {
            cached.execute("edit.undo", &json!({})).unwrap();
            rebuilt.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: suppressing feature {i} undone");
        }
        for marker in [json!({"position": i}), json!({})] {
            cached.execute("timeline.rollback", &marker).unwrap();
            rebuilt.execute("timeline.rollback", &marker).unwrap();
            assert_eq!(model(name, &cached), model(name, &rebuilt), "{name}: the marker at {marker}, from feature {i}");
        }
    }
    let _ = std::fs::remove_file(&path);
}

/// A model too big for its file keeps the final state, then the slowest features' states as fit
/// (#3220). Both the smallest such model (the final state, and states that add no body to it)
/// and one that keeps more open as the design evaluated again. The placed components' design has
/// a cut whose fingerprint reads where the bodies before it lie, which a state left out does not
/// say until it is evaluated.
#[test]
fn thinned_models_open_as_evaluated() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/components-arm.solidcraft");
    let samples = ["Sample Plate", "Plastic Enclosure", "components-arm"];
    crate::cli_support::run_parallel(samples.len(), |idx| {
        let sample = samples[idx];
        let built = match solidcraft_engine::sample::samples().into_iter().find(|s| s.name == sample) {
            Some(s) => {
                let mut built = crate::cli_support::session();
                for c in (s.script)()["commands"].as_array().unwrap() {
                    built.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
                }
                built
            }
            None => open(&corpus),
        };
        let saved = built.model.saved(&built.design()).unwrap();
        // Every body a megabyte (the records fit in the room left over): each budget keeps one more
        // body's worth of states.
        let body = 1 << 20;
        let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, body)]).collect();
        let thinned: Vec<SavedModel> =
            (0..=saved.bodies.len()).filter_map(|n| saved.thinned(&pieces, n * body + body - 1).map(|(m, _, _)| m)).collect();
        let kept = |m: &SavedModel| m.records["features"].as_array().unwrap().iter().filter(|f| f.get("state").is_some()).count();
        let smallest = thinned.first().unwrap();
        assert!(smallest.records["states"].as_array().unwrap().len() < saved.records["states"].as_array().unwrap().len(), "{sample}");
        let more = thinned.iter().find(|m| kept(m) > kept(smallest) && kept(m) < built.doc.features.len()).unwrap();
        std::thread::scope(|s| {
            let a = s.spawn(|| check_thinned(&format!("{sample} smallest"), &built, smallest));
            let b = s.spawn(|| check_thinned(&format!("{sample} thinned"), &built, more));
            a.join().unwrap();
            b.join().unwrap();
        });
    });
}

/// Opened from its model, a design evaluates only from the first feature an edit changes: the
/// saved states before it are kept as they were read (the same states, not evaluated again).
#[test]
fn an_edit_after_opening_evaluates_from_the_feature_it_changes() {
    let plate = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Sample Plate").unwrap();
    let mut built = crate::cli_support::session();
    for c in (plate.script)()["commands"].as_array().unwrap() {
        built.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let path = temp("incremental");
    built.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
    let n = built.doc.features.len();
    assert!(n >= 4);
    let mut s = open(&path);
    assert_eq!(s.model.last_recomputed, 0);
    let read: Vec<Arc<ModelState>> = s.model.results.iter().map(|r| r.state.clone()).collect();
    // How many of the first features still have the states read from the file.
    let kept = |s: &Session| s.model.results.iter().zip(&read).take_while(|(r, st)| Arc::ptr_eq(&r.state, st)).count();
    // The marker moved back and forth: the features before it are as read.
    s.execute("timeline.rollback", &json!({"position": n - 2})).unwrap();
    assert_eq!(kept(&s), n - 2, "rolled back");
    s.execute("timeline.rollback", &json!({})).unwrap();
    assert_eq!(kept(&s), n, "rolled forward: the features after the marker take their saved results again");
    // Suppressing the second-to-last feature keeps every state before it.
    let k = s.doc.features[n - 2].id;
    s.execute("timeline.suppress", &json!({"feature": k, "suppressed": true})).unwrap();
    assert_eq!(kept(&s), n - 2, "evaluated from the suppressed feature on");
    s.execute("edit.undo", &json!({})).unwrap();
    // A new feature at the end starts from the final state read from the file.
    let mut s = open(&path);
    let read: Vec<Arc<ModelState>> = s.model.results.iter().map(|r| r.state.clone()).collect();
    s.execute("solid.box", &json!({"length": 3, "width": 3, "height": 3, "operation": "new"})).unwrap();
    assert_eq!(s.model.results.len(), n + 1);
    assert!(s.model.results.iter().zip(&read).all(|(r, st)| Arc::ptr_eq(&r.state, st)), "only the new feature evaluated");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.bak", path.display()));
}

/// An edit made after opening and undone finds the saved results again: undo evaluates nothing.
#[test]
fn undoing_an_edit_after_opening_reuses_the_saved_results() {
    let plate = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Sample Plate").unwrap();
    let mut built = crate::cli_support::session();
    for c in (plate.script)()["commands"].as_array().unwrap() {
        built.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let path = temp("undo");
    built.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut s = open(&path);
    let read: Vec<Arc<ModelState>> = s.model.results.iter().map(|r| r.state.clone()).collect();
    let first = s.doc.features[1].id;
    s.execute("timeline.suppress", &json!({"feature": first, "suppressed": true})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.model.last_recomputed, 0, "taken from the saved results");
    assert!(s.model.results.iter().zip(&read).all(|(r, st)| Arc::ptr_eq(&r.state, st)), "the very states read from the file");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.bak", path.display()));
}

/// A saved model holds the results of the body check mode it was evaluated under: opened under
/// the same mode it is taken as it is, under another the design is evaluated again.
#[test]
fn a_model_saved_under_another_check_mode_is_evaluated_again() {
    let plate = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Sample Plate").unwrap();
    let mut built = crate::cli_support::session();
    for c in (plate.script)()["commands"].as_array().unwrap() {
        built.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let path = temp("mode");
    built.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
    let same = open(&path);
    assert_eq!(same.model.validation(), built.model.validation());
    assert_eq!(same.model.recomputed, 0, "taken from the file");
    let mut other = crate::cli_support::session();
    other.set_validation(solidcraft_engine::kernel::Validation::EachStep);
    assert_ne!(other.validation(), built.model.validation());
    other.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(other.validation(), solidcraft_engine::kernel::Validation::EachStep);
    assert!(other.model.recomputed > 0, "evaluated again under its own mode");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.bak", path.display()));
}

/// A body made by rounds keeps, in the saved model, the rounds and the body they were made on: a
/// later round at the corner where they meet blends them again with it whether the design was
/// opened from its model or evaluated anew. Two edges of a 20 mm box rounded r2 (a mitre at the
/// corner (20, 0, 20)), saved; opened, the upright edge there rounded r3: the corner all three
/// rounded at once make (two-pass exact ring torus, kernel `three_rounds_at_a_corner`), 10 faces
/// and exact Pappus volume 7928.743041406826 mm³, the same body as the design evaluated anew.
#[test]
fn a_later_round_after_opening_blends_the_saved_rounds_again() {
    let mut built = crate::cli_support::session();
    built.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    built.execute("solid.fillet", &json!({"edges": [[20, 10, 20], [10, 0, 20]], "radius": 2})).unwrap();
    let path = temp("later-round");
    built.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let mut cached = open(&path);
    assert_eq!(cached.model.last_recomputed, 0, "opened without evaluating");
    let mut rebuilt = crate::cli_support::session_new(solidcraft_engine::io::read_design(&bytes).unwrap());
    let (small_r, big_r) = (2.0_f64, 3.0_f64);
    let pi = std::f64::consts::PI;
    let spandrel = 1.0 - 0.25 * pi;
    let want = 8000.0
        - 20.0 * big_r * big_r * spandrel
        - 2.0 * (20.0 - big_r) * small_r * small_r * spandrel
        - 0.5 * pi * (big_r * small_r * small_r * spandrel - small_r.det_powi(3) * (5.0 / 6.0 - 0.25 * pi));
    for s in [&mut cached, &mut rebuilt] {
        s.execute("solid.fillet", &json!({"edges": [[20, 0, 10]], "radius": 3})).unwrap();
        let st = s.model.state();
        let b = &st.body("Box").unwrap().body;
        let v = solidcraft_engine::kernel::measure(b).unwrap().volume;
        assert_eq!(b.face_count(), 10);
        assert!((v - want).abs() < 1e-6, "{v} vs {want}");
    }
    assert_eq!(model("later round", &cached), model("later round", &rebuilt));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.bak", path.display()));
}

/// A design saved before body names were pinned (#6403) pins them as it opens, as its first
/// command would, and opening it is no change. That command pinned them as part of itself, so
/// undoing it went back to the unpinned design, which no evaluated result matched: the first
/// undo after opening from the command line evaluated every feature again (82-93 s in a
/// 5,484-feature design); `doc.open` pinned them after opening, which marked the design changed.
#[test]
fn a_design_saved_before_names_were_pinned_opens_pinned_and_unchanged() {
    let plate = solidcraft_engine::sample::samples().into_iter().find(|s| s.name == "Sample Plate").unwrap();
    let mut built = crate::cli_support::session();
    for c in (plate.script)()["commands"].as_array().unwrap() {
        built.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let mut doc = built.design().into_owned();
    for f in &mut doc.features {
        f.body_names.clear();
    }
    doc.reserved_body_names.clear();
    let unpinned = crate::cli_support::session_new(doc);
    let design = unpinned.design();
    let saved = unpinned.model.saved(&design).unwrap();
    let bytes = solidcraft_engine::io::write_design_container_with_cache(&design, solidcraft_engine::io::DesignCompression::Fast, None, Some(&saved))
        .unwrap();
    let path = temp("unpinned");
    std::fs::write(&path, &bytes).unwrap();
    let file = path.to_string_lossy().to_string();
    // As the command line opens a design (`load`), and as the app does (`doc.open`).
    let (doc, saved) = solidcraft_engine::io::read_design_file(&file, None::<fn(solidcraft_engine::io::DesignPreview)>).unwrap();
    for (how, mut s) in [("opened_at", crate::cli_support::session_opened_at(doc, saved.as_ref(), Some(&file))), ("doc.open", open(&path))] {
        assert_eq!(s.model.last_recomputed, 0, "{how}: taken from the file");
        assert!(s.doc.features.iter().any(|f| !f.body_names.is_empty()), "{how}: the names are pinned");
        assert!(!s.is_dirty(), "{how}: opening is no change");
        let read: Vec<Arc<ModelState>> = s.model.results.iter().map(|r| r.state.clone()).collect();
        s.execute("solid.box", &json!({"length": 3, "width": 3, "height": 3, "operation": "new"})).unwrap();
        // As in a large design, whose evaluation cache keeps only a few results: undo finds the
        // results in the model itself or evaluates them again.
        *s.model.cache.lock().unwrap() = Default::default();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.model.last_recomputed, 0, "{how}: the first undo evaluates nothing");
        assert!(s.model.results.iter().zip(&read).all(|(r, st)| Arc::ptr_eq(&r.state, st)), "{how}: the states read from the file");
        assert!(!s.is_dirty(), "{how}: undone to the design as opened");
    }
    let _ = std::fs::remove_file(&path);
}
