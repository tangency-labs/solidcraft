//! A design that runs on a kernel of its own (`Document::runs_on`), here the probe, which makes boxes
//! and little else: no body of solidcore's enters it without a word.

use serde_json::{Value, json};
use solidcraft_doc::kernel_stamp::RunsOn;
use solidcraft_kernel::held_kernel::WorkKernel;

use crate::Session;

/// An empty design on the probe.
fn on_the_probe() -> Session {
    let mut s = Session::default();
    let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(probe);
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The design's exact bodies that the probe does not hold.
fn not_the_probes(s: &Session) -> Vec<String> {
    let state = s.model.state();
    let held = |b: &solidcraft_kernel::Body| b.held_body().is_some_and(|h| h.backend().0 == solidcraft_kernel_probe::NAME);
    state.bodies.iter().filter(|b| !b.body.is_mesh() && !held(&b.body)).map(|b| b.name.clone()).collect()
}

/// `id` is refused on the design's own kernel, in words that hold `why`, and leaves no body of
/// another kernel behind.
fn refused(s: &mut Session, id: &str, params: Value, why: &str) {
    let error = s.execute(id, &params).err().map(|e| e.to_string()).unwrap_or_default();
    assert_eq!(not_the_probes(s), Vec::<String>::new(), "{id}: {error}");
    assert!(error.contains("probe") && error.contains(why), "{id}: {error}");
}

fn a_block() -> Value {
    json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})
}

/// The probe does not mirror: the image is refused, not made from the record by solidcore.
#[test]
fn a_mirror_image_stays_with_the_designs_kernel() {
    let mut s = on_the_probe();
    run(&mut s, "solid.box", a_block());
    refused(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}), "transform");
}

/// A STEP file is read by solidcore, whichever kernel is asked: its body does not enter.
#[test]
fn a_step_files_body_does_not_enter_as_solidcores() {
    let path = std::env::temp_dir().join(format!("solidcraft-own-kernel-{}.step", std::process::id()));
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    let state = from.model.state();
    std::fs::write(&path, solidcraft_kernel::step_export(&[&state.bodies[0].body], "box").unwrap()).unwrap();
    refused(&mut on_the_probe(), "file.insert_step", json!({"path": path.to_string_lossy()}), "solidcore's");
    let _ = std::fs::remove_file(&path);
}

/// The design a file holds is not the open one: opened from a design on the probe, it runs on the
/// program's kernels, and its saved model, which is solidcore's, is taken as it is.
#[test]
fn a_design_opened_from_one_on_another_kernel_is_not_held_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block.sc");
    let mut from = Session::default();
    run(&mut from, "solid.cylinder", json!({"radius": 5, "height": 10}));
    run(&mut from, "file.save", json!({"path": path.to_string_lossy()}));
    let mut s = on_the_probe();
    run(&mut s, "solid.box", a_block());
    let reply = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!((&reply["errors"], s.doc.runs_on.name()), (&json!(0), None), "{reply}");
    assert_eq!(s.model.last_recomputed, 0, "the saved model is taken");
    let state = s.model.state();
    assert!(state.bodies.len() == 1 && state.bodies[0].body.held_body().is_none(), "solidcore's");
}

/// Where designs are to run on the probe, a design opens on it if it builds there whole, else whole on
/// solidcore, and then says which steps the probe can't build. The probe makes boxes and no cylinder.
/// The ways to open a design agree: a command, step by step, and a script's file.
#[test]
fn a_design_opens_on_the_designs_kernel_or_whole_on_solidcore() {
    use solidcraft_kernel::held_kernel::with_for_designs;
    let dir = tempfile::tempdir().unwrap();
    let saved = |name: &str, commands: &[(&str, Value)]| {
        let mut s = Session::default();
        for (id, params) in commands {
            run(&mut s, id, params.clone());
        }
        let path = dir.path().join(name).to_string_lossy().into_owned();
        run(&mut s, "file.save", json!({"path": path}));
        path
    };
    let post = ("solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10, "body_name": "Post"}));
    let block = saved("block.sc", &[("solid.box", a_block())]);
    let both = saved("both.sc", &[("solid.box", a_block()), post.clone()]);
    let ways: [(&str, fn(&str) -> Session); 3] = [
        ("doc.open", |path| {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            s
        }),
        ("in steps", |path| {
            let mut s = Session::default();
            let steps = crate::OpenSteps::start(&json!({"path": path}), s.validation()).unwrap().unwrap();
            steps.finish(&mut s).unwrap();
            s
        }),
        ("a script's", |path| Session::opened_container_at(&std::fs::read(path).unwrap(), path, Default::default(), true).unwrap().0),
    ];
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    for (way, open) in ways {
        let s = open(&block);
        assert_eq!((s.doc.runs_on.name(), not_the_probes(&s).len()), (None, 1), "{way}: no kernel is named for designs");
        let s = with_for_designs(probe(), || open(&block));
        assert_eq!((s.doc.runs_on.name(), s.doc.runs_on.instead_of()), (Some("probe"), None), "{way}");
        assert_eq!((not_the_probes(&s), s.is_dirty()), (vec![], false), "{way}");
        let mut s = with_for_designs(probe(), || open(&both));
        let instead = s.doc.runs_on.instead_of().unwrap_or_else(|| panic!("{way}: {:?}", s.doc.runs_on));
        let steps: Vec<(u64, bool)> = instead.steps.iter().map(|step| (step.feature, step.why.contains("probe"))).collect();
        assert_eq!((s.doc.runs_on.name(), instead.kernel, steps), (Some("solidcore"), "probe", vec![(s.doc.features[1].id, true)]), "{way}");
        assert_eq!((not_the_probes(&s), s.is_dirty()), (vec!["Block".to_owned(), "Post".to_owned()], false), "{way}: whole on solidcore");
        assert_eq!(instead.bodies, []);
        run(&mut s, "solid.cylinder", json!({"base": [90, 0, 0], "radius": 5, "height": 10, "body_name": "Pin"}));
        assert_eq!(not_the_probes(&s).len(), 3, "{way}: and stays there");
    }
}

/// A body that comes out on the designs' kernel in another shape than solidcore saved it with opens the
/// whole design on solidcore, which then says how it differs. The file here holds a block 30 high and
/// the model of one 31 high: 6000 and 6200 mm³.
#[test]
fn a_body_of_another_shape_opens_the_design_on_solidcore() {
    let block = |height: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Block"}));
        s
    };
    let (as_drawn, taller) = (block(30.0), block(31.0));
    let dir = tempfile::tempdir().unwrap();
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    for (saved, other) in [(&as_drawn, false), (&taller, true)] {
        let model = saved.model.saved(&saved.doc).unwrap();
        let bytes = solidcraft_io::write_design_container_with_cache(&as_drawn.doc, solidcraft_io::DesignCompression::Fast, None, Some(&model));
        let path = dir.path().join(format!("block-{other}.sc")).to_string_lossy().into_owned();
        std::fs::write(&path, bytes.unwrap()).unwrap();
        let opened = |way: &str| {
            solidcraft_kernel::held_kernel::with_for_designs(probe(), || {
                let mut s = Session::default();
                match way {
                    "doc.open" => drop(run(&mut s, "doc.open", json!({"path": path}))),
                    "in steps" => {
                        let steps = crate::OpenSteps::start(&json!({"path": path}), s.validation()).unwrap().unwrap();
                        steps.finish(&mut s).unwrap();
                    }
                    _ => s = Session::opened_container_at(&std::fs::read(&path).unwrap(), &path, Default::default(), true).unwrap().0,
                }
                s
            })
        };
        for way in ["doc.open", "in steps", "a script's"] {
            let s = opened(way);
            let on = if other { "solidcore" } else { "probe" };
            assert_eq!(s.doc.runs_on.name(), Some(on), "{way}: {:?}", s.doc.runs_on);
            let bodies = s.doc.runs_on.instead_of().map(|instead| instead.bodies.clone()).unwrap_or_default();
            assert_eq!(bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), if other { vec!["Block"] } else { vec![] }, "{way}");
            assert!(bodies.iter().all(|b| !b.why.is_empty() && b.feature == s.doc.features[0].id), "{way}: {bodies:?}");
        }
    }
}

/// A design kept on solidcore says so when it is saved, and the same versions open it on solidcore at
/// once, each way of opening. Another version of the kernel or of the program tries again, and so does
/// this one once the step the kernel can't build is gone: only the block is left then, which it builds.
#[test]
fn a_design_kept_on_solidcore_is_tried_again_by_another_version_or_without_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10}));
    run(&mut from, "file.save_as", json!({"path": path("first.sc")}));
    assert!(from.design_saved(None).kept_on_solidcore.is_none(), "no kernel was tried");
    let open = |path: &str| opened_each_way(path, std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    let says = |s: &Session| (s.doc.runs_on.name(), s.doc.runs_on.instead_of().map(|of| (of.known, of.steps.len())));
    let [mut s, ..] = open(&path("first.sc"));
    assert_eq!(says(&s), (Some("solidcore"), Some((false, 1))));
    run(&mut s, "file.save_as", json!({"path": path("kept.sc")}));
    let kept = solidcraft_io::read_kept_on_solidcore(&path("kept.sc")).unwrap();
    assert_eq!((kept.kernel.as_str(), kept.steps.as_slice()), ("probe", &[from.doc.features[1].id][..]));
    for s in open(&path("kept.sc")) {
        assert_eq!(says(&s), (Some("solidcore"), Some((true, 1))));
        assert_eq!(s.design_saved(None).kept_on_solidcore.as_ref(), Some(&kept), "saved again, it says the same");
        let step = &s.doc.runs_on.instead_of().unwrap().steps[0];
        assert_eq!((step.name.as_str(), step.why.as_str()), (s.doc.features[1].name.as_str(), ""), "named as the design has it");
    }
    for (name, other) in [
        ("kernel.sc", solidcraft_doc::kernel_stamp::KeptOnSolidcore { kernel_version: "another".into(), ..kept.clone() }),
        ("app.sc", solidcraft_doc::kernel_stamp::KeptOnSolidcore { app_version: "another".into(), ..kept.clone() }),
    ] {
        let doc = solidcraft_doc::Document { kept_on_solidcore: Some(other), ..(*s.doc).clone() };
        std::fs::write(path(name), solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
        for s in open(&path(name)) {
            assert_eq!(says(&s), (Some("solidcore"), Some((false, 1))), "{name}: tried again");
        }
    }
    // A step added since says nothing new. Once the step it can't build is changed, or one before it, the
    // design saved says nothing, and the next opening tries again.
    for (name, change, says_so) in [
        ("added.sc", None, true),
        ("post.sc", Some((1, json!({"radius": "6"}))), false),
        ("block-changed.sc", Some((0, json!({"length": "12"}))), false),
    ] {
        let [mut s, ..] = open(&path("kept.sc"));
        match change {
            Some((step, set)) => run(&mut s, "timeline.edit", json!({"feature": from.doc.features[step].id, "set": set})),
            None => run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})),
        };
        run(&mut s, "file.save_as", json!({"path": path(name)}));
        assert_eq!(solidcraft_io::read_kept_on_solidcore(&path(name)), says_so.then(|| kept.clone()), "{name}");
        for s in open(&path(name)) {
            assert_eq!(says(&s), (Some("solidcore"), Some((says_so, 1))), "{name}");
        }
    }
    // A build that names no kernel for designs keeps the field, but not a step that is gone there.
    let program = solidcraft_doc::Document { runs_on: RunsOn::default(), kept_on_solidcore: Some(kept.clone()), ..(*s.doc).clone() };
    let mut program = Session::opened_at(program, None, None);
    assert_eq!(program.design_saved(None).kept_on_solidcore, Some(kept.clone()));
    run(&mut program, "timeline.delete", json!({"feature": from.doc.features[1].id}));
    assert_eq!(program.design_saved(None).kept_on_solidcore, None);
    // One of another shape is left out, and the design opens and is tried.
    let mut text = serde_json::to_value(&*s.design_saved(None)).unwrap();
    text["kept_on_solidcore"] = json!({"kernel": ["probe"], "steps": "all"});
    std::fs::write(path("shape.sc"), text.to_string()).unwrap();
    assert_eq!(solidcraft_io::read_kept_on_solidcore(&path("shape.sc")), None);
    let shape = solidcraft_kernel::held_kernel::with_for_designs(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel), || {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path("shape.sc")}));
        s
    });
    assert_eq!(says(&shape), (Some("solidcore"), Some((false, 1))), "tried again");
    run(&mut s, "timeline.delete", json!({"feature": from.doc.features[1].id}));
    run(&mut s, "file.save_as", json!({"path": path("block.sc")}));
    assert_eq!(solidcraft_io::read_kept_on_solidcore(&path("block.sc")), None);
    for s in open(&path("block.sc")) {
        assert_eq!(says(&s), (Some("probe"), None));
    }
}

/// `bytes`, a design file, as a signed save writes it as far as opening goes: with a provenance entry.
fn with_a_provenance_entry(bytes: &[u8]) -> Vec<u8> {
    use std::io::{Read as _, Write as _};
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let plain = zip::write::SimpleFileOptions::default;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        zip.start_file(entry.name().unwrap().to_string(), plain()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.start_file("provenance/log.cbor", plain()).unwrap();
    zip.write_all(b"unverified").unwrap();
    zip.finish().unwrap();
    out.into_inner()
}

/// The design in the file at `path`, opened in each of three ways where designs run on `kernel`.
fn opened_each_way(path: &str, kernel: std::sync::Arc<dyn solidcraft_kernel::api::HeldKernel>) -> [Session; 3] {
    solidcraft_kernel::held_kernel::with_for_designs(kernel, || {
        let mut by_command = Session::default();
        run(&mut by_command, "doc.open", json!({"path": path}));
        let mut in_steps = Session::default();
        let steps = crate::OpenSteps::start(&json!({"path": path}), in_steps.validation()).unwrap().unwrap();
        steps.finish(&mut in_steps).unwrap();
        let bytes = std::fs::read(path).unwrap();
        [by_command, in_steps, Session::opened_container_at(&bytes, path, Default::default(), true).unwrap().0]
    })
}

/// Where the file has no model to compare with, solidcore builds the design too, and the two are
/// compared: a kernel that makes the block 1 mm too high (31 for 30: 6200 for 6000 mm³) is found out, one
/// that makes it right keeps the design. A signed file's saved model is outside its signature and is
/// no measure: here it has the wrong height, 31, and nothing of that shows. Recovery has no saved model.
#[test]
fn a_design_with_no_model_to_compare_with_is_compared_with_solidcores_build() {
    use solidcraft_kernel_probe::{ProbeKernel, TallKernel};
    let block = |height: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Block"}));
        s
    };
    let (right, tall) = (block(30.0), block(31.0));
    let model = tall.model.saved(&tall.doc).unwrap();
    let with_the_wrong_model =
        solidcraft_io::write_design_container_with_cache(&right.doc, solidcraft_io::DesignCompression::Fast, None, Some(&model)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let check = |s: &Session, wrong: bool, what: &str| {
        let bodies = s.doc.runs_on.instead_of().map(|of| of.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
        let expected = if wrong { (Some("solidcore"), Some(vec!["Block".to_owned()])) } else { (Some("probe"), None) };
        assert_eq!((s.doc.runs_on.name(), bodies), expected, "{what}, wrong: {wrong}");
        let bounds = s.model.state().bodies[0].body.exact_bounds().unwrap();
        assert!((bounds.max.z - bounds.min.z - 30.0).abs() < 1e-6, "{what}, wrong: {wrong}: {bounds:?}");
    };
    for (what, bytes) in
        [("no saved model", solidcraft_io::write_design_container(&right.doc).unwrap()), ("signed", with_a_provenance_entry(&with_the_wrong_model))]
    {
        let path = dir.path().join(format!("{what}.sc")).to_string_lossy().into_owned();
        std::fs::write(&path, bytes).unwrap();
        for s in opened_each_way(&path, std::sync::Arc::new(TallKernel(1.0))) {
            check(&s, true, what);
        }
        for s in opened_each_way(&path, std::sync::Arc::new(ProbeKernel)) {
            check(&s, false, what);
        }
    }
    let recovered = |kernel| {
        solidcraft_kernel::held_kernel::with_for_designs(kernel, || {
            crate::recovery::restore_validating((*right.doc).clone(), None, None, Default::default()).unwrap()
        })
    };
    check(&recovered(std::sync::Arc::new(TallKernel(1.0))), true, "recovered");
    check(&recovered(std::sync::Arc::new(ProbeKernel)), false, "recovered");
}

/// An open in steps whose file is gone when solidcore is to read it fails, as `doc.open` does: the design
/// does not stay on the kernel that can't build its cylinder.
#[test]
fn an_open_in_steps_fails_where_the_file_cant_be_read_for_solidcore() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gone.sc").to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10}));
    std::fs::write(&path, solidcraft_io::write_design_container(&from.doc).unwrap()).unwrap();
    solidcraft_kernel::held_kernel::with_for_designs(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel), || {
        let mut s = Session::default();
        let steps = crate::OpenSteps::start(&json!({"path": path}), s.validation()).unwrap().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(steps.finish(&mut s).is_err());
        assert!(s.doc.features.is_empty(), "the session keeps the design it had");
    });
}

/// A cancelled open shows what was built so far and stays open, so it says nothing of the designs'
/// kernel: the design runs on solidcore, with nothing noted against that kernel.
#[test]
fn a_cancelled_open_leaves_the_design_on_solidcore() {
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let s = solidcraft_kernel::held_kernel::with_for_designs(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel), || {
        solidcraft_doc::progress::watch(progress, || Session::opened_at((*from.doc).clone(), None, None))
    });
    assert_eq!((s.doc.runs_on.name(), s.doc.runs_on.instead_of()), (Some("solidcore"), None));
}

/// A new design runs on the designs' kernel, however it starts, and so do the parts of a file opened as
/// one: an STL's triangles come in, while a STEP file's body, which only solidcore reads here, is refused
/// and never enters as solidcore's. Saved and opened again it is not tried on solidcore. The program's own
/// work, such as a conversion, stays on the program's kernel.
#[test]
fn a_new_design_and_an_import_run_on_the_designs_kernel() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    for name in ["block.stl", "block.step"] {
        run(&mut from, "file.export", json!({"path": path(name)}));
    }
    solidcraft_kernel::held_kernel::with_for_designs(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel), || {
        assert_eq!(Session::default().doc.runs_on.name(), None, "the program's own work");
        let mut s = Session::default();
        run(&mut s, "file.new", json!({"name": "New"}));
        assert_eq!((s.doc.name.as_str(), s.doc.runs_on.name()), ("New", Some("probe")));
        run(&mut s, "solid.box", a_block());
        assert_eq!(not_the_probes(&s), Vec::<String>::new());
        run(&mut s, "file.save_as", json!({"path": path("new.sc")}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": path("new.sc")}));
        assert_eq!((again.doc.runs_on.name(), again.doc.runs_on.instead_of()), (Some("probe"), None));
        let id = again.document_id.clone();
        run(&mut again, "document.close", json!({"document_id": id}));
        assert_eq!(again.doc.runs_on.name(), Some("probe"), "the empty design after a close");
        let mut mesh = Session::default();
        run(&mut mesh, "doc.open", json!({"path": path("block.stl")}));
        assert_eq!((mesh.doc.runs_on.name(), mesh.model.state().bodies.len()), (Some("probe"), 1));
        let mut step = Session::default();
        match step.execute("doc.open", &json!({"path": path("block.step")})) {
            Ok(_) => assert_eq!((step.doc.runs_on.name(), step.model.state().bodies.len()), (Some("probe"), 0), "{:?}", step.model.results),
            Err(e) => assert!(e.to_string().contains("probe"), "{e}"),
        }
    });
}

/// The records of the design's only import.
fn records(s: &Session) -> solidcraft_kernel::ImportRecords {
    let kept = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Import { records: Some(records), .. } => Some((**records).clone()),
        _ => None,
    });
    kept.expect("an import kept as records")
}

/// What the design's steps say, errors and warnings.
fn said(s: &Session) -> String {
    s.model.results.iter().flat_map(|r| r.error.iter().chain(&r.warning)).cloned().collect::<Vec<_>>().join("; ")
}

/// How far the design's exact bodies reach along X.
fn lengths(s: &Session) -> Vec<f64> {
    let state = s.model.state();
    state.bodies.iter().filter_map(|b| b.body.held_body()?.bounds()).map(|[min, max]| max[0] - min[0]).collect()
}

/// A linked design's body is the design's own kernel's, and is kept in that kernel's form: it comes
/// back from the file without the linked design. A design on solidcore can't take it, names it, and
/// saves it as it was.
#[test]
fn a_linked_designs_body_is_kept_in_the_designs_kernels_form() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut part = Session::default();
    run(&mut part, "solid.box", a_block());
    run(&mut part, "file.save", json!({"path": path("part.sc")}));
    let mut s = on_the_probe();
    run(&mut s, "component.insert_design", json!({"path": path("part.sc")}));
    assert_eq!((not_the_probes(&s), lengths(&s)), (vec![], vec![10.0]), "{}", said(&s));
    let kept = records(&s).bodies.remove(0);
    assert_eq!((kept.brep, kept.own_form.map(|form| form.kernel)), (None, Some("probe".to_owned())));

    run(&mut part, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}));
    run(&mut part, "file.save", json!({"path": path("part.sc")}));
    run(&mut s, "component.update_links", json!({}));
    assert_eq!((not_the_probes(&s), lengths(&s)), (vec![], vec![10.0, 5.0]), "{}", said(&s));
    run(&mut s, "file.save_as", json!({"path": path("assembly.sc"), "cache": false}));
    std::fs::remove_file(path("part.sc")).unwrap();

    let open = || {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path("assembly.sc")}));
        s
    };
    let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let again = solidcraft_kernel::held_kernel::with_for_designs(probe, open);
    assert_eq!((again.doc.runs_on.name(), again.doc.runs_on.instead_of()), (Some("probe"), None));
    assert_eq!((not_the_probes(&again), lengths(&again)), (vec![], vec![10.0, 5.0]), "{}", said(&again));

    let mut other = open();
    assert_eq!((other.doc.runs_on.name(), other.model.state().bodies.len()), (None, 0));
    let words = said(&other);
    assert!(words.contains("Block") && words.contains("the kernel probe (probe 1), which this design does not run on"), "{words}");
    run(&mut other, "file.save_as", json!({"path": path("copy.sc")}));
    let mut copy = Session::default();
    run(&mut copy, "doc.open", json!({"path": path("copy.sc")}));
    assert_eq!(records(&copy), records(&s));
}

/// A kept body its kernel can't read, or whose faces are not as many as the file names, is left out
/// by name, and the others come in.
#[test]
fn a_kept_body_its_kernel_cant_read_is_left_out_by_name() {
    let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    probe.run(|| {
        let mut s = on_the_probe();
        for (name, x) in [("Good", 0), ("Bad", 100), ("Odd", 200)] {
            run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": name}));
        }
        let state = s.model.state();
        let entry = |b: &solidcraft_doc::ModelBody| (b.name.clone(), b.body.clone());
        let bodies: Vec<_> = state.bodies.iter().map(entry).collect();
        let entries: Vec<_> =
            bodies.iter().map(|(name, body)| solidcraft_kernel::NativeRecordBody { name: name.clone(), body, issues: Vec::new() }).collect();
        let mut kept = (*solidcraft_kernel::records_from_bodies("Kept", &entries).unwrap().0).clone();
        kept.bodies[1].own_form.as_mut().unwrap().text = "0 0 0 5 5 nan".into();
        kept.bodies[2].face_origin.pop();
        let read = solidcraft_kernel::records_import(&kept).unwrap();
        let names: Vec<&str> = read.bodies.iter().map(|b| b.name.as_str()).collect();
        assert_eq!((names, read.warnings.len()), (vec!["Good"], 2), "{:?}", read.warnings);
        assert!(read.warnings[0].contains("Bad") && read.warnings[0].contains("not a probe box"), "{:?}", read.warnings);
        assert!(read.warnings[1].contains("Odd") && read.warnings[1].contains("6 faces that names 5"), "{:?}", read.warnings);
    });
}

/// A design on solidcore that links one with a body kept in another kernel's form can't take that body:
/// it takes the others and names the one it lacks, when it is linked and when the link is updated.
#[test]
fn a_link_names_a_body_kept_in_another_kernels_form() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut part = Session::default();
    run(&mut part, "solid.box", a_block());
    run(&mut part, "file.save", json!({"path": path("part.sc")}));
    let save_middle = |mut s: Session| {
        run(&mut s, "component.insert_design", json!({"path": path("part.sc")}));
        run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Loose"}));
        run(&mut s, "file.save_as", json!({"path": path("middle.sc"), "cache": false}));
    };
    let exact = |s: &Session| s.model.state().bodies.iter().filter(|b| !b.body.is_mesh()).count();
    let names_it = |s: &Session, reply: &Value| {
        let words = format!("{reply} {}", said(s));
        assert!(words.contains("Block") && words.contains("which this design does not run on"), "{words}");
    };

    save_middle(Session::default());
    let mut updated = Session::default();
    run(&mut updated, "component.insert_design", json!({"path": path("middle.sc")}));
    assert_eq!(exact(&updated), 2);

    save_middle(on_the_probe());
    let mut linked = Session::default();
    let reply = run(&mut linked, "component.insert_design", json!({"path": path("middle.sc")}));
    assert_eq!(exact(&linked), 1);
    names_it(&linked, &reply);
    let reply = run(&mut updated, "component.update_links", json!({}));
    assert_eq!(exact(&updated), 1);
    names_it(&updated, &reply);
}

/// A body whose steps are removed is kept in the design's kernel's form as well.
#[test]
fn a_body_without_its_history_stays_with_the_designs_kernel() {
    let mut s = on_the_probe();
    run(&mut s, "solid.box", a_block());
    run(&mut s, "body.remove_history", json!({"body": "Block"}));
    assert_eq!((not_the_probes(&s), lengths(&s)), (vec![], vec![10.0]), "{}", said(&s));
    assert!(records(&s).bodies[0].own_form.is_some());
}

/// A design solidcore saved with a linked design in it holds solidcore's body, which the designs'
/// kernel does not take: the design opens whole on solidcore and names the link.
#[test]
fn a_design_with_a_link_solidcore_saved_opens_on_solidcore() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut part = Session::default();
    run(&mut part, "solid.box", a_block());
    run(&mut part, "file.save", json!({"path": path("part.sc")}));
    let mut assembly = Session::default();
    let link = run(&mut assembly, "component.insert_design", json!({"path": path("part.sc")}));
    run(&mut assembly, "file.save", json!({"path": path("assembly.sc")}));
    let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let mut s = Session::default();
    solidcraft_kernel::held_kernel::with_for_designs(probe, || run(&mut s, "doc.open", json!({"path": path("assembly.sc")})));
    let steps: Vec<u64> = s.doc.runs_on.instead_of().map(|of| of.steps.iter().map(|step| step.feature).collect()).unwrap_or_default();
    assert_eq!((s.doc.runs_on.name(), Some(steps)), (Some("solidcore"), link["feature"].as_u64().map(|id| vec![id])));
    assert_eq!(not_the_probes(&s).len(), 1, "{}", said(&s));
}

/// `path` opened as a window opens it, where designs are to run on the probe.
fn opened_in_a_window(path: &str, kernel: std::sync::Arc<dyn solidcraft_kernel::api::HeldKernel>) -> Session {
    let mut s = Session { open_stale: Some(Box::new(|_| {})), ..Session::default() };
    solidcraft_kernel::held_kernel::with_for_designs(kernel, || run(&mut s, "doc.open", json!({"path": path})));
    s
}

/// A frame of the idle window.
fn idle_frame(s: &mut Session) -> bool {
    s.tick_kernel_trial(Default::default(), std::time::Duration::ZERO, std::sync::Arc::new(|| {}))
}

/// The idle window's frames until the build on the designs' kernel is taken up.
fn idle(s: &mut Session) {
    idle_frame(s);
    s.settle_kernel_trial(true);
}

#[cfg(feature = "solidcore")]
/// A window shows a saved design at once, from the model in its file. The designs' kernel builds it once
/// a change alters its shape, and no save waits for it. The design moves there unless it is changed
/// meanwhile, the build is cancelled, or it doesn't come out there.
#[test]
fn a_window_shows_a_design_before_it_is_built_on_the_designs_kernel() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.save", json!({"path": path("block.sc")}));
    let open = || opened_in_a_window(&path("block.sc"), std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    let on = |s: &Session| (s.doc.runs_on.name(), s.kernel_trial_pending(), s.is_dirty());
    let stamp = |name: &str| solidcraft_io::read_design_kernel(&path(name)).is_some_and(|kernel| kernel.is_first("probe"));
    let add = |s: &mut Session, x: f64| run(s, "solid.box", json!({"corner": [x, 0, 0], "length": 5, "width": 5, "height": 5}));

    let mut s = open();
    assert_eq!((on(&s), s.model.recomputed), ((Some("solidcore"), true, false), 0), "shown as saved, nothing built");
    idle(&mut s);
    let feature = s.doc.features[0].id;
    run(&mut s, "timeline.rename", json!({"feature": feature, "name": "First"}));
    idle(&mut s);
    assert_eq!((on(&s), s.kernel_trial_progress().is_some()), ((Some("solidcore"), true, true), false), "no shape was altered");
    add(&mut s, 100.0);
    run(&mut s, "file.save_as", json!({"path": path("early.sc")}));
    assert_eq!((on(&s), stamp("early.sc")), ((Some("solidcore"), true, false), false), "a save waits for nothing");
    idle(&mut s);
    assert_eq!((on(&s), not_the_probes(&s), s.doc.runs_on.instead_of()), ((Some("probe"), false, false), vec![], None), "{}", said(&s));
    run(&mut s, "file.save_as", json!({"path": path("moved.sc")}));
    assert!(stamp("moved.sc"));
    let again = opened_in_a_window(&path("moved.sc"), std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    assert_eq!((on(&again), not_the_probes(&again)), ((Some("probe"), false, false), vec![]), "saved there, it opens there");

    // It waits until nothing was changed for a while. Changed while it is built, it is built again as
    // it is now, after such a pause. Undo goes back to what solidcore built, which is built there in its turn.
    let mut s = open();
    add(&mut s, 100.0);
    let waits = s.tick_kernel_trial(Default::default(), std::time::Duration::from_secs(3600), std::sync::Arc::new(|| {}));
    assert_eq!((waits, s.kernel_trial_progress().is_some()), (true, false), "the first build waits too");
    idle_frame(&mut s);
    add(&mut s, 200.0);
    s.settle_kernel_trial(true);
    assert_eq!((on(&s), s.model.state().bodies.len()), ((Some("solidcore"), true, true), 3));
    let waits = s.tick_kernel_trial(Default::default(), std::time::Duration::from_secs(3600), std::sync::Arc::new(|| {}));
    assert_eq!((waits, s.kernel_trial_progress().is_some()), (true, false), "it waits for the pause");
    idle(&mut s);
    assert_eq!((on(&s), not_the_probes(&s), lengths(&s)), ((Some("probe"), false, true), vec![], vec![10.0, 5.0, 5.0]));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let count = |s: &Session| s.model.state().bodies.len();
    assert_eq!((on(&s), count(&s)), ((Some("solidcore"), true, false), 1), "as it was saved");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!((on(&s), count(&s)), ((Some("solidcore"), true, true), 2));
    idle(&mut s);
    assert_eq!((on(&s), not_the_probes(&s), lengths(&s)), ((Some("probe"), false, true), vec![], vec![10.0, 5.0]));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!((on(&s), not_the_probes(&s), lengths(&s)), ((Some("probe"), false, true), vec![], vec![10.0, 5.0, 5.0]));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((on(&s), not_the_probes(&s), lengths(&s)), ((Some("probe"), false, true), vec![], vec![10.0, 5.0]));
    // Redo before that build ends: it has nothing left to build.
    run(&mut s, "edit.undo", json!({}));
    idle_frame(&mut s);
    assert_eq!((on(&s), count(&s)), ((Some("solidcore"), true, false), 1));
    run(&mut s, "edit.redo", json!({}));
    idle(&mut s);
    assert_eq!((on(&s), not_the_probes(&s), lengths(&s)), ((Some("probe"), false, true), vec![], vec![10.0, 5.0]));

    // It gives way to what the person has built while it runs, and begins again after.
    let (go, waiting) = solidcraft_kernel_probe::WaitingKernel::new();
    let mut s = opened_in_a_window(&path("block.sc"), waiting);
    add(&mut s, 100.0);
    idle_frame(&mut s);
    s.rest_kernel_trial(false);
    assert!(s.kernel_trial_progress().is_some());
    s.rest_kernel_trial(true);
    assert_eq!((s.kernel_trial_progress().is_some(), on(&s)), (false, (Some("solidcore"), true, true)));
    drop(go);
    idle(&mut s);
    assert_eq!((on(&s), s.doc.runs_on.instead_of().is_some()), ((Some("solidcore"), false, true), true));

    // Where too little memory is free it isn't built, and asked again only once it is changed.
    let mut s = open();
    add(&mut s, 100.0);
    solidcraft_kernel::with_available_memory_for_test(Some(64 << 20), || idle_frame(&mut s));
    s.settle_kernel_trial(true);
    assert_eq!((s.kernel_trial_progress().is_some(), on(&s)), (false, (Some("solidcore"), true, true)));
    idle_frame(&mut s);
    assert!(s.kernel_trial_progress().is_none(), "the same design");
    add(&mut s, 200.0);
    idle(&mut s);
    assert_eq!((on(&s), lengths(&s)), ((Some("probe"), false, true), vec![10.0, 5.0, 5.0]));

    let mut s = open();
    add(&mut s, 100.0);
    idle_frame(&mut s);
    s.cancel_kernel_trial();
    idle(&mut s);
    assert_eq!((on(&s), s.doc.runs_on.instead_of()), ((Some("solidcore"), false, true), None));
}

/// A design that leaves a step out stays on solidcore: compared without that step, it would move, and the
/// step, built again, fail there or come out otherwise with nothing said. Here that is a cylinder, which the
/// probe doesn't make: after the marker, suppressed, or left out by a configuration.
#[test]
fn a_design_that_leaves_steps_out_stays_on_solidcore() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    let post = run(&mut from, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10}))["feature"].as_u64().unwrap();
    run(&mut from, "file.save", json!({"path": path("post.sc")}));
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let suppressed = |s: &mut Session, it: bool| run(s, "timeline.suppress", json!({"feature": post, "suppressed": it}));
    type Change<'a> = Box<dyn Fn(&mut Session) + 'a>;
    let ways: [(&str, Change<'_>, Change<'_>); 2] = [
        (
            "rolled back",
            Box::new(|s| {
                run(s, "timeline.roll_to", json!({"position": 1}));
            }),
            Box::new(|s| {
                run(s, "timeline.roll_to", json!({"position": 2}));
            }),
        ),
        (
            "suppressed",
            Box::new(|s| {
                suppressed(s, true);
            }),
            Box::new(|s| {
                suppressed(s, false);
            }),
        ),
    ];
    let bodies = |s: &Session| (s.model.state().bodies.len(), s.model.results.iter().filter(|r| r.error.is_some()).count());
    for (how, leave_out, build_again) in &ways {
        let mut s = opened_in_a_window(&path("post.sc"), probe());
        leave_out(&mut s);
        assert_eq!(bodies(&s), (1, 0), "{how}");
        assert!(!idle_frame(&mut s), "{how}: the window needn't look again by itself");
        s.settle_kernel_trial(true);
        assert_eq!((s.doc.runs_on.name(), s.kernel_trial_progress().is_some(), s.kernel_trial_pending()), (Some("solidcore"), false, true), "{how}");
        let file = path(&format!("{how}.sc"));
        run(&mut s, "file.save_as", json!({"path": file}));
        build_again(&mut s);
        assert_eq!((s.doc.runs_on.name(), bodies(&s)), (Some("solidcore"), (2, 0)), "{how}: built again by solidcore");
        // Whole again it is tried, and says what the probe can't build.
        idle(&mut s);
        assert_eq!(s.doc.runs_on.instead_of().map(|of| of.steps.iter().map(|step| step.feature).collect()), Some(vec![post]), "{how}");

        // Opened by a command, with no window to show it first, it stays there too, and nothing is said of the probe.
        let mut s = Session::default();
        solidcraft_kernel::held_kernel::with_for_designs(probe(), || run(&mut s, "doc.open", json!({"path": file})));
        assert_eq!((s.doc.runs_on.name(), s.doc.runs_on.instead_of(), bodies(&s)), (Some("solidcore"), None, (1, 0)), "{how}: opened so");
    }

    // Every step is built in the configuration shown; another one may leave some out, or give them other sizes.
    let mut s = opened_in_a_window(&path("post.sc"), probe());
    run(&mut s, "config.configure", json!({"features": [post]}));
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}));
    assert!(!idle_frame(&mut s));
    assert_eq!((s.doc.runs_on.name(), s.kernel_trial_progress().is_some()), (Some("solidcore"), false), "with configurations");
}

/// A design opened or changed within some folders only stays on the kernel it was opened on. One only asked
/// about within them, and one the person opens and changes, moves.
#[test]
fn a_design_changed_within_some_folders_is_not_built_beside_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block.sc").to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.save", json!({"path": path}));
    let within = |inside: bool, f: &mut dyn FnMut()| {
        let folders = inside.then(|| solidcraft_io::vfs::PathScope::new([dir.path().to_path_buf()]));
        solidcraft_io::vfs::scoped(folders, f);
    };
    let ended_on = |[opens, asks, changes]: [bool; 3]| {
        let mut s = Session::default();
        within(opens, &mut || s = opened_in_a_window(&path, std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel)));
        within(asks, &mut || drop(run(&mut s, "model.faces", json!({"body": "Block"}))));
        within(changes, &mut || drop(run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}))));
        idle(&mut s);
        (s.doc.runs_on.name(), s.model.state().bodies.len())
    };
    // As a change that a worker works out on a copy is taken in, outside the folders.
    let on_a_copy = |inside: bool| {
        let mut s = opened_in_a_window(&path, std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let commands = [("solid.box".to_string(), json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}))];
        let (copy, mut computed) = (std::cell::Cell::new(Some(s.scratch())), None);
        within(inside, &mut || computed = copy.take().map(|copy| copy.compute_commands(&commands, None).unwrap()));
        s.accept_commands(computed.unwrap()).unwrap();
        idle(&mut s);
        (s.doc.runs_on.name(), s.model.state().bodies.len())
    };
    assert_eq!(on_a_copy(true), (Some("solidcore"), 2), "changed on a copy within them");
    assert_eq!(on_a_copy(false), (Some("probe"), 2), "changed on a copy");
    assert_eq!(ended_on([true, false, false]), (Some("solidcore"), 2), "opened within them");
    assert_eq!(ended_on([false, false, true]), (Some("solidcore"), 2), "changed within them");
    assert_eq!(ended_on([false, true, false]), (Some("probe"), 2), "asked about within them");
}

/// Where a release leaves old designs on solidcore, none of the ways to open one tries the designs' kernel,
/// also after a change, and nothing is said of it. New designs run there, and open there again.
#[test]
fn old_designs_stay_on_solidcore_where_they_are_not_tried() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.save", json!({"path": path("old.sc")}));
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let on = |s: &Session| (s.doc.runs_on.name(), s.kernel_trial_pending(), s.doc.runs_on.instead_of().is_some());
    crate::cmd::open_on_kernel::with_old_designs_staying(|| {
        for s in opened_each_way(&path("old.sc"), probe()) {
            assert_eq!(on(&s), (Some("solidcore"), false, false));
        }
        let mut s = opened_in_a_window(&path("old.sc"), probe());
        run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}));
        idle(&mut s);
        assert_eq!((on(&s), not_the_probes(&s).len()), ((Some("solidcore"), false, false), 2), "changed");
        let mut new = on_the_probe();
        run(&mut new, "solid.box", a_block());
        run(&mut new, "file.save", json!({"path": path("new.sc")}));
        for s in opened_each_way(&path("new.sc"), probe()).into_iter().chain([opened_in_a_window(&path("new.sc"), probe())]) {
            assert_eq!((on(&s), not_the_probes(&s)), ((Some("probe"), false, false), vec![]), "saved there, it opens there");
        }
    });
}

/// A step the designs' kernel can't build is found once: the design says so where it was saved since,
/// and the program keeps it where it was not, until that step is changed.
#[test]
fn what_the_designs_kernel_cant_build_is_found_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut from = Session::default();
    run(&mut from, "solid.box", json!({"length": 11, "width": 12, "height": 13}));
    let post = run(&mut from, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10}))["feature"].as_u64().unwrap();
    run(&mut from, "file.save_as", json!({"path": path("post.sc")}));
    let open = || opened_in_a_window(&path("post.sc"), std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    let add = |s: &mut Session| run(s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5}));
    let found = |s: &Session| {
        assert_eq!((s.doc.runs_on.name(), s.kernel_trial_pending()), (Some("solidcore"), false));
        let of = s.doc.runs_on.instead_of().unwrap();
        (of.known, of.steps.iter().map(|step| (step.feature, step.why.is_empty())).collect::<Vec<_>>())
    };

    let mut s = open();
    add(&mut s);
    idle(&mut s);
    assert_eq!(found(&s), (false, vec![(post, false)]), "the probe makes no cylinder");
    let mut again = open();
    assert!(again.kernel_trial_pending(), "the design wasn't saved");
    add(&mut again);
    idle(&mut again);
    assert_eq!(found(&again), (true, vec![(post, false)]), "known, with the reason");
    let mut without = open();
    run(&mut without, "timeline.delete", json!({"feature": post}));
    idle(&mut without);
    assert_eq!((without.doc.runs_on.name(), without.kernel_trial_pending()), (Some("probe"), false), "{}", said(&without));
    // Undo gives the cylinder back, as solidcore built it.
    let bodies = |s: &Session| (s.model.state().bodies.len(), s.model.results.iter().filter(|r| r.error.is_some()).count());
    assert_eq!(bodies(&without), (1, 0));
    run(&mut without, "edit.undo", json!({}));
    assert_eq!((without.doc.runs_on.name(), bodies(&without)), (Some("solidcore"), (2, 0)), "{}", said(&without));
    idle(&mut without);
    assert_eq!((found(&without).1, bodies(&without)), (vec![(post, false)], (2, 0)), "it stays on solidcore");
    run(&mut without, "edit.redo", json!({}));
    assert_eq!((without.doc.runs_on.name(), bodies(&without), not_the_probes(&without)), (Some("probe"), (1, 0), vec![]));

    run(&mut s, "file.save", json!({}));
    assert_eq!(found(&open()), (true, vec![(post, true)]), "saved, the design says so");
}

/// The recovery copy of a new design opens on the kernel the design ran on, also with a step that
/// fails there; the copy of one kept on solidcore says so again.
#[test]
fn a_recovered_design_opens_on_the_kernel_it_ran_on() {
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    let post = json!({"base": [50, 0, 0], "radius": 5, "height": 10});
    solidcraft_kernel::held_kernel::with_for_designs(probe(), || {
        let mut s = Session::new_design("New");
        run(&mut s, "solid.box", a_block());
        s.keep_failed_features = true;
        let _ = s.execute("solid.cylinder", &post);
        let failing = |s: &Session| s.model.results.iter().filter(|r| r.error.is_some()).count();
        assert_eq!((s.doc.features.len(), failing(&s)), (2, 1), "the probe makes no cylinder");
        let back = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        assert_eq!((back.doc.runs_on.name(), back.doc.runs_on.instead_of().is_some(), failing(&back)), (Some("probe"), false, 1));

        let mut old = Session::default();
        run(&mut old, "solid.box", a_block());
        run(&mut old, "solid.cylinder", post.clone());
        let kept = Session::opened_at((*old.doc).clone(), None, None);
        assert_eq!((kept.doc.runs_on.name(), kept.doc.runs_on.instead_of().map(|of| of.known)), (Some("solidcore"), Some(false)));
        let back = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&kept).unwrap(), None).unwrap();
        assert_eq!((back.doc.runs_on.name(), back.doc.runs_on.instead_of().map(|of| of.known)), (Some("solidcore"), Some(true)));
    });
}

/// A design given as text runs on the kernel that can build it, and no file it links is read, on
/// either kernel, though the linked design is there to read.
#[test]
fn a_design_given_as_text_reads_no_linked_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let mut part = Session::default();
    run(&mut part, "solid.box", a_block());
    run(&mut part, "file.save", json!({"path": path("part.sc")}));
    let mut assembly = Session::default();
    let link = run(&mut assembly, "component.insert_design", json!({"path": path("part.sc")}));
    run(&mut assembly, "file.save", json!({"path": path("assembly.json"), "linked_bodies": false}));
    let read = || solidcraft_io::read_design(&std::fs::read(path("assembly.json")).unwrap()).unwrap();
    let absolute = |mut doc: solidcraft_doc::Document| {
        for link in doc.links.values_mut() {
            link.path = path("part.sc");
        }
        doc
    };
    let bodies = |s: &Session| s.model.state().bodies.len();
    assert_eq!(bodies(&Session::opened_at(absolute(read()), None, None)), 1, "a file's design reads it");
    let text = || Session::opened_from_text(absolute(read()), Default::default());
    assert_eq!((bodies(&text()), link["feature"].is_u64()), (0, true));
    let probe = || std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
    assert_eq!(bodies(&solidcraft_kernel::held_kernel::with_for_designs(probe(), text)), 0);
    let block = || Session::opened_from_text((*part.doc).clone(), Default::default());
    assert_eq!(solidcraft_kernel::held_kernel::with_for_designs(probe(), block).doc.runs_on.name(), Some("probe"));
}

/// A design stays on the designs' kernel with a step that fails there if it was saved on it, or if the
/// step fails on solidcore as well: the cylinder without a height does.
#[test]
fn a_step_that_fails_anyway_does_not_send_a_design_to_solidcore() {
    use solidcraft_doc::kernel_stamp::DesignKernel;
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "solid.cylinder", json!({"base": [50, 0, 0], "radius": 5, "height": 10}));
    let open = |doc: solidcraft_doc::Document| {
        let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
        let s = solidcraft_kernel::held_kernel::with_for_designs(probe, || Session::opened_at(doc, None, None));
        (s.doc.runs_on.name(), s.doc.runs_on.instead_of().is_some(), s.model.results.iter().filter(|r| r.error.is_some()).count())
    };
    assert_eq!(open((*from.doc).clone()), (Some("solidcore"), true, 0));
    let mut there = (*from.doc).clone();
    there.kernel = Some(DesignKernel { route: [("*".to_owned(), "probe".to_owned())].into(), ..Default::default() });
    assert_eq!(open(there), (Some("probe"), false, 1), "saved on the probe");
    let mut flat = (*from.doc).clone();
    let solidcraft_doc::FeatureKind::Cylinder { height, .. } = &mut flat.features[1].kind else { panic!("a cylinder") };
    *height = "0".into();
    assert_eq!(open(flat), (Some("probe"), false, 1), "it fails on both");
}

/// Triangles are no kernel's, so a mesh comes in; the exact body Convert Mesh makes of it is
/// solidcore's, and does not.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_does_not_enter_as_solidcores() {
    let path = std::env::temp_dir().join(format!("solidcraft-own-kernel-{}.stl", std::process::id()));
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = on_the_probe();
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    let mesh = s.model.state().bodies[0].name.clone();
    refused(&mut s, "mesh.convert", json!({"body": mesh}), "solidcore's");
}

/// A design opened over one that ran on the probe runs on the program's kernel, and so does what
/// the open says of it: built where it was saved, it is not called rebuilt on another route.
#[test]
fn a_design_opened_over_one_on_its_own_kernel_is_not_called_rebuilt() {
    let path = std::env::temp_dir().join(format!("solidcraft-own-kernel-open-{}.sc", std::process::id()));
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.save_as", json!({"path": path.to_string_lossy(), "cache": false}));
    let mut s = on_the_probe();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    assert_eq!(s.doc.runs_on.name(), None);
    let warnings = opened.get("warnings").map(Value::to_string).unwrap_or_default();
    assert!(!warnings.contains("kernel route"), "{warnings}");
}

/// The sheet of a picked cut face is made on the design's own kernel, also when the window asks for
/// it past a command, as here: solidcore's sheet does not stand in for it. The block is 10 x 20 x
/// 30, cut at half its height.
#[test]
fn a_cut_faces_sheet_is_made_on_the_designs_kernel() {
    let sheet = |runs_on: RunsOn| {
        let mut s = Session::default();
        run(&mut s, "solid.box", a_block());
        run(&mut s, "inspect.section", json!({"plane": "XY", "at": 15}));
        let bounds = s.model.state().bodies[0].body.exact_bounds().unwrap();
        let middle = (bounds.min + bounds.max) * 0.5;
        std::sync::Arc::make_mut(&mut s.doc).runs_on = runs_on;
        let face = s.cut_face_work(&crate::Sel::CutFace { body: "Block".into(), plane: 1, point: middle }).unwrap().run();
        face.map(|face| face.sheet_ready().unwrap().body.face_count())
    };
    assert_eq!(sheet(RunsOn::default()), Ok(1));
    let refused = sheet(on_the_probe().doc.runs_on.clone()).unwrap_err();
    assert!(refused.contains("probe"), "{refused}");
}

/// Shell to the outside on a kernel without the shell that ends in a step where a wall runs smoothly
/// into the opened face: it refuses where the wall would run out thin or stand over the opening, and
/// the design stays as it was. A smaller round, whose wall is whole without that shell, builds. The
/// parts are those of `shell_opening_regressions.rs`; the loopback stands in for the other kernel, so
/// this runs only in a build with it.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_shell_that_would_leave_a_wall_thin_is_refused_on_another_kernel() {
    let shelled = |commands: &[(&str, Value)], shell: Value| {
        let mut s = Session::default();
        let loopback = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel::loopback::LoopbackKernel));
        std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(loopback);
        for (id, params) in commands {
            run(&mut s, id, params.clone());
        }
        let before = s.doc.to_json();
        let refused = s.execute("solid.shell", &shell).err().map(|e| e.to_string());
        assert_eq!(s.doc.to_json() == before, refused.is_some(), "only a shell that builds changes the design");
        refused.unwrap_or_default()
    };
    let rounded = |[l, w, h]: [f64; 3], radius: f64| {
        [("solid.box", json!({"length": l, "width": w, "height": h})), ("solid.fillet", json!({"edges": [[l / 2.0, 0, h]], "radius": radius}))]
    };
    let shell = |face: [f64; 3], thickness: f64| json!({"faces": [face], "thickness": thickness, "direction": "outside"});
    let block = [100.0, 75.0, 40.0];
    let thin = shelled(&rounded(block, 12.0), shell([50.0, 40.0, 40.0], 2.0));
    assert!(thin.contains("run out thin toward the opening") && thin.contains("can't build it whole yet"), "{thin}");
    assert_eq!(shelled(&rounded(block, 4.0), shell([50.0, 40.0, 40.0], 2.0)), "");
    let near = 2.4 * (1.0 - 0.5_f64.sqrt());
    let over = shelled(&rounded([30.0, 22.5, 12.0], 2.4), shell([15.0, near, 12.0 - near], 0.6));
    assert!(over.contains("stand over the opening") && over.contains("can't build it whole yet"), "{over}");
    let boss = [
        ("solid.box", json!({"length": 30, "width": 22.5, "height": 6})),
        ("solid.cylinder", json!({"base": [15, 11.25, 6], "radius": 5.25, "height": 9, "axis": [0, 0, 1], "operation": "join"})),
        ("solid.fillet", json!({"edges": [[20.25, 11.25, 6]], "radius": 2.25})),
    ];
    let over = shelled(&boss, shell([2.0, 2.0, 6.0], 1.5));
    assert!(over.contains("can't build it whole yet"), "{over}");
}

/// A round that does not fit with the fit Reduce is reduced on the design's own kernel as in a design
/// on solidcore. One is refused as too large: 10 along both upright edges of an end 15 wide, where 7.5
/// is the full round. The other fails, as it would swallow a boss 2.5 from the step's foot it runs
/// along (`fillet_reduce_failed.rs`). The loopback, which builds solidcore's rounds, stands in for the
/// other kernel, so both designs come to one radius; this runs only in a build with it.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_fillet_is_reduced_on_the_designs_own_kernel() {
    let rounded = |runs_on: RunsOn, commands: &[(&str, Value)], round: &Value| {
        let mut s = Session::default();
        std::sync::Arc::make_mut(&mut s.doc).runs_on = runs_on;
        for (id, params) in commands {
            run(&mut s, id, params.clone());
        }
        let out = run(&mut s, "solid.fillet", round.clone());
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        let kernel = bodies[0].body.held_body().map(|held| held.backend().0);
        (out["radius_applied"].as_f64(), kernel)
    };
    let end = [("solid.box", json!({"length": 80, "width": 15, "height": 20}))];
    let boss = [
        ("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "A"})),
        ("solid.box", json!({"corner": [0, 0, 20], "length": 40, "width": 10, "height": 10, "operation": "join", "targets": ["A"]})),
        ("solid.cylinder", json!({"base": [20, 12, 20], "axis": [0, 0, 1], "radius": 0.5, "height": 2, "operation": "join", "targets": ["A"]})),
    ];
    let cases = [
        (&end[..], json!({"edges": [[80, 0, 10], [80, 15, 10]], "radius": 10, "fit": "reduce"}), 7.49..7.51),
        (&boss[..], json!({"edges": [[5, 10, 20]], "radius": 3, "fit": "reduce"}), 2.49..2.5),
    ];
    for (commands, round, fits) in cases {
        let (own, _) = rounded(RunsOn::default(), commands, &round);
        assert!(own.is_some_and(|r| fits.contains(&r)), "{own:?}");
        let loopback = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel::loopback::LoopbackKernel));
        let name = loopback.name();
        assert_eq!(rounded(RunsOn::only(loopback), commands, &round), (own, Some(name)));
    }
}

/// Old designs that keep a rule or a pick of the version that saved them come out as they were saved
/// where designs run on another kernel: opened by a command, and in a window once they are changed and the
/// second build is taken up. The loopback stands in for that kernel. It reads no body solidcore saved, so
/// what those bodies tell of the old rule has to come from the design, or the design stays on solidcore.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_design_with_an_old_rule_comes_out_as_saved_where_designs_run_on_another_kernel() {
    const SAVED: [&str; 22] = [
        "boss-from-a-leaning-hole-0.70.0.sc",
        "fillet-tube-rim-pieces-0.69.0.sc",
        "frame-coped-auto-0.69.0.sc",
        "sheet-notch-later-sketch-0.69.0.sc",
        "variable-fillet-half-bores-0.69.0.sc",
        "variable-round-on-an-arc-0.67.1.sc",
        "boss-foot-round-reduce-0.69.0.sc",
        "boss-foot-round-reduce-radius-parameter-0.69.0.sc",
        "reduced-tunnel-round-0.7-offset-top-0.69.0.sc",
        "reduced-tunnel-round-offset-bottom-0.69.0.sc",
        "reduced-tunnel-round-offset-side-0.69.0.sc",
        "reduced-tunnel-round-offset-top-0.69.0.sc",
        "dome-in-a-copy-0.69.0.sc",
        "offset-dome-twice-0.73.0.sc",
        "offset-face-in-a-copy-0.69.0.sc",
        "surface-offset-in-a-copy-0.73.0.sc",
        "thickened-large-disc-shelled-0.69.0.sc",
        "section-offset-0.68.0-resaved-0.73.0.sc",
        "section-offset-0.68.0.sc",
        "section-ring-0.68.0.sc",
        "spoked-wheel-19-0.69.0.sc",
        "stitched-floors-one-over-0.71.0.sc",
    ];
    let loopback = || -> std::sync::Arc<dyn solidcraft_kernel::api::HeldKernel> { std::sync::Arc::new(solidcraft_kernel::loopback::LoopbackKernel) };
    // Name, volume (of a sheet: area) and bounds of each body but the box added here.
    let sizes = |s: &mut Session| -> Vec<(String, [f64; 7])> {
        let state = s.model.state();
        let of = |b: &solidcraft_doc::ModelBody| {
            let m = run(s, "inspect.measure", json!({"bodies": [b.name]}));
            let size = m["bodies"][0]["volume_mm3"].as_f64().or_else(|| m["bodies"][0]["area_mm2"].as_f64()).unwrap();
            let at = b.body.exact_bounds().unwrap();
            (b.name.clone(), [size, at.min.x, at.min.y, at.min.z, at.max.x, at.max.y, at.max.z])
        };
        state.bodies.iter().filter(|b| b.name != "Added").map(of).collect()
    };
    let mut wrong = Vec::new();
    for file in SAVED {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file).to_string_lossy().into_owned();
        let mut plain = Session::default();
        run(&mut plain, "doc.open", json!({"path": path}));
        let saved = sizes(&mut plain);
        let mut check = |s: &mut Session, how: &str| {
            let now = sizes(s);
            let same = |a: &[f64; 7], b: &[f64; 7]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-6 * a.abs().max(1.0));
            let same = now.len() == saved.len() && now.iter().zip(&saved).all(|(now, was)| now.0 == was.0 && same(&now.1, &was.1));
            println!("{file}, {how}: on {:?}, as saved: {same}, instead of: {:?}", s.doc.runs_on.name(), s.doc.runs_on.instead_of());
            if !same {
                wrong.push(format!("{file}, {how}: {now:?}, saved {saved:?}"));
            }
        };
        let mut s = Session::default();
        solidcraft_kernel::held_kernel::with_for_designs(loopback(), || run(&mut s, "doc.open", json!({"path": path})));
        check(&mut s, "by command");
        let mut s = opened_in_a_window(&path, loopback());
        while s.rechecking() {
            s.begin_recheck();
            s.settle_recheck(true);
        }
        check(&mut s, "in a window");
        run(&mut s, "solid.box", json!({"corner": [9000, 9000, 9000], "length": 5, "width": 5, "height": 5, "body_name": "Added"}));
        idle(&mut s);
        check(&mut s, "in a window, changed");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
