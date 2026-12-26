//! FreeCAD and Rhino files (read through cadmpeg) go the same way as STEP files: a new rigid
//! component named after the file (#1426), with the `up` and `names` options (#1312). A FreeCAD
//! file's feature history is rebuilt as features in that component unless `history: solids`.

use serde_json::Value;
use solidcraft_derive::json;

use super::run;
use crate::*;

const BLOCK_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/block.FCStd");
const BLOCK_3DM: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/block.3dm");
const BRACKET_FCSTD: &[u8] = solidcraft_io::BRACKET_FCSTD;
const SHELLED_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/shelled.FCStd");
const SKETCH_ONLY_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/sketch_only.FCStd");
const EMPTY_BODY_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/empty_body.FCStd");
const FAR_LINE_FCSTD: &[u8] = include_bytes!("../../../io/src/native_cad/fixtures/far_line_block.FCStd");

#[cfg(feature = "solidcore")]
/// A placed FreeCAD box whose lines are held 705 m from their edges used to import and measure
/// correctly but write a record its reader refused. Exercise the real import → linked design →
/// save → fresh uncached reopen path, not just the still-live bodies from the saving session.
#[test]
fn a_freecad_box_on_far_held_lines_survives_a_linked_design_round_trip() {
    let (dir, path) = file("far-held-lines", "far_line_block.FCStd", FAR_LINE_FCSTD);
    let source = dir.join("source.sc");
    let host = dir.join("host.sc");
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": path, "reader": "cadmpeg"}));
    assert!((volume(&mut part) - 6000.0).abs() < 1e-6);
    run(&mut part, "file.save_as", json!({"path": source, "cache": false}));
    drop(part);
    solidcraft_kernel::forget_recent_step_imports();
    let mut assembly = Session::default();
    run(&mut assembly, "component.insert_design", json!({"path": source, "structure": true}));
    let names = body_names(&assembly);
    assert_eq!(names.len(), 1);
    // Keep the records but no evaluated-body cache: a reopen must actually read the record
    // that Insert Design made from the placed body, rather than reuse its live geometry.
    run(&mut assembly, "file.save_as", json!({"path": host, "linked_bodies": true, "cache": false}));
    drop(assembly);
    solidcraft_kernel::forget_recent_step_imports();
    let mut reopened = Session::default();
    let reply = run(&mut reopened, "doc.open", json!({"path": host}));
    assert_eq!(body_names(&reopened), names, "the placed box must not disappear: {reply}");
    assert!((volume(&mut reopened) - 6000.0).abs() < 1e-6);
    assert!(
        reopened.model.results.iter().all(|r| r
            .import_report
            .as_ref()
            .is_none_or(|report| { report.issues.iter().all(|i| !solidcraft_doc::import_defects::lost_kind(i.kind)) })),
        "{reply}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `bytes` saved as `name` in a fresh temp directory.
fn file(tag: &str, name: &str, bytes: &[u8]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-native-cad-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path.to_string_lossy().to_string())
}

fn extent(s: &Session) -> ([f64; 3], [f64; 3]) {
    let b = crate::view::bounds(s).unwrap();
    ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

#[test]
fn freecad_and_rhino_files_come_in_as_a_component_named_after_the_file() {
    for (tag, name, bytes) in [("fc", "block.FCStd", BLOCK_FCSTD), ("rh", "block.3dm", BLOCK_3DM)] {
        let (dir, path) = file(tag, name, bytes);
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
        let r = run(&mut s, "file.insert_step", json!({"path": path, "history": "solids"}));
        assert_eq!(r["component_name"], "block", "{name}: {r}");
        let feature = r["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(feature).unwrap().kind.type_name(), "BaseFeature", "{name}");
        assert_eq!(s.doc.feature(feature).unwrap().component, r["component"].as_u64().unwrap(), "{name}");
        assert!((volume(&mut s) - (6000.0 + 125.0)).abs() < 1e-6, "{name}");
        // Rhino keeps the object's name; cadmpeg leaves FreeCAD's label out, so it is the file's.
        assert!(body_names(&s).iter().any(|n| n == "Block" || n == "block"), "{name}: {:?}", body_names(&s));
        assert_eq!(s.active_component, 0, "{name}: the active component is unchanged");

        // As written the block spans 10 × 20 × 30; up: y stands it up, (x, y, z) → (x, -z, y).
        let mut d = Session::default();
        let r = run(&mut d, "doc.open", json!({"path": path}));
        assert_eq!((r["features"].clone(), r["component_name"].clone()), (json!(1), json!("block")), "{name}: {r}");
        assert!(near(extent(&d).1, [10.0, 20.0, 30.0]), "{name}: {:?}", extent(&d));
        let mut d = Session::default();
        let r = run(&mut d, "file.insert_step", json!({"path": path, "up": "y"}));
        assert_eq!(r["stand_up"], r["occurrence"], "{name}: {r}");
        let (lo, hi) = extent(&d);
        assert!(near(lo, [0.0, -30.0, 0.0]) && near(hi, [10.0, 0.0, 20.0]), "{name}: stood up: {lo:?} {hi:?}");

        // Every names choice is taken, and the body is named something.
        for names in ["solid", "product", "instance"] {
            let mut d = Session::default();
            run(&mut d, "file.insert_step", json!({"path": path, "names": names}));
            let got = body_names(&d);
            assert!(got.len() == 1 && !got[0].is_empty(), "{name} names={names}: {got:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A FreeCAD file whose history is rebuilt replies with the name of the feature its `feature`
/// gives, as every insert does; the component's name is `component_name`.
#[test]
fn a_rebuilt_freecad_history_replies_with_its_first_features_name() {
    let (dir, path) = file("fcname", "block.FCStd", BLOCK_FCSTD);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(r["history"], "features", "{r}");
    let feature = r["feature"].as_u64().unwrap();
    assert_eq!(r["name"].as_str(), s.doc.feature(feature).map(|f| f.name.as_str()), "{r}");
    assert_eq!(r["component_name"], "block", "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A broken file is refused with a message naming it, and the design is left as it was.
#[test]
fn a_broken_freecad_or_rhino_file_is_refused_cleanly() {
    let mut cut = BLOCK_FCSTD[..BLOCK_FCSTD.len() / 2].to_vec();
    cut.extend_from_slice(b"garbage");
    for (tag, name, bytes) in
        [("bad-fc", "broken.FCStd", cut.as_slice()), ("bad-rh", "broken.3dm", &BLOCK_3DM[..200]), ("acis", "cube.sat", b"700 0 1 0\n")]
    {
        let (dir, path) = file(tag, name, bytes);
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        let before = s.doc.clone();
        let e: Result<Value> = s.execute("file.insert_step", &json!({"path": path}));
        let e = e.expect_err(name).to_string();
        assert!(!e.contains("internal"), "{name}: a clean error, not a caught panic: {e}");
        assert_eq!(s.doc, before, "{name}: the design is unchanged");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A FreeCAD file's history comes in as features in a component named after the file, and stays
/// parametric: a sketch dimension drives the part. A second copy's body is numbered and its
/// features act on it. With `history: solids` the file's solids come in as one Import feature,
/// without the shapes FreeCAD keeps hidden.
#[test]
fn a_freecad_history_comes_in_as_editable_features() {
    let (dir, path) = file("hist", "bracket.FCStd", BRACKET_FCSTD);
    let expected = 7840.0 - 50.0 * std::f64::consts::PI;
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!((r["history"].as_str(), r["features"].as_u64(), r["component_name"].as_str()), (Some("features"), Some(5), Some("bracket")), "{r}");
    let component = r["component"].as_u64().unwrap();
    assert!(s.doc.features.iter().all(|f| f.component == component), "every feature is in the file's component");
    assert_eq!(body_names(&s), ["Bracket"]);
    let v = volume(&mut s);
    assert!((v - expected).abs() < 0.05, "volume {v}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()));

    // The rectangle's 40 mm dimension is a parameter: 50 mm adds 10 × 20 × 10 mm³.
    let param = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } if f.name == "Profile" => {
                sketch.constraints.iter().find(|c| c.kind.value().is_some_and(|v| (v - 40.0).abs() < 1e-9)).and_then(|c| c.param.clone())
            }
            _ => None,
        })
        .expect("the 40 mm dimension");
    s.doc_mut().set_param(&param, "50 mm", None, None).unwrap();
    s.refresh();
    let wider = volume(&mut s);
    assert!((wider - (v + 2000.0)).abs() < 0.05, "volume {wider}");

    let mut d = Session::default();
    run(&mut d, "file.insert_step", json!({"path": path}));
    run(&mut d, "file.insert_step", json!({"path": path}));
    assert_eq!(body_names(&d), ["Bracket", "Bracket (2)"]);
    // Both files have sketches called Profile and HoleSketch: the second file's are numbered, not refused.
    let sketches: Vec<&str> =
        d.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).map(|f| f.name.as_str()).collect();
    assert_eq!(sketches, ["Profile", "HoleSketch", "Profile (2)", "HoleSketch (2)"]);
    assert!((volume(&mut d) - 2.0 * expected).abs() < 0.1, "each copy's pocket and fillet act on its own body");

    let mut d = Session::default();
    let r = run(&mut d, "file.insert_step", json!({"path": path, "history": "solids"}));
    assert_eq!(d.doc.feature(r["feature"].as_u64().unwrap()).unwrap().kind.type_name(), "BaseFeature");
    assert_eq!(body_names(&d).len(), 1, "the pad's, pocket's and tools' hidden shapes are not imported");
    assert!((volume(&mut d) - expected).abs() < 0.05);
    let e = d.execute("file.insert_step", &json!({"path": path, "history": "sketches"})).expect_err("an unknown history choice");
    assert!(e.to_string().contains("history"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #37556: a FreeCAD file that also holds drawings opens with its history, and says once that the
/// drawings did not come in, as it does when only its solids are asked for.
#[test]
fn opening_a_freecad_file_says_its_drawings_did_not_come_in() {
    let (dir, path) = file("drawn", "bracket.FCStd", &solidcraft_io::bracket_with_drawing_views());
    let (plain_dir, plain) = file("undrawn", "bracket.FCStd", BRACKET_FCSTD);
    let notes = |r: &Value| {
        let said = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
        said.filter(|w| w.contains("the file's drawings are not imported")).count()
    };
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!((r["history"].as_str(), notes(&r)), (Some("features"), 1), "{r}");
    let r = run(&mut Session::default(), "doc.open", json!({"path": plain}));
    assert_eq!((r["history"].as_str(), notes(&r)), (Some("features"), 0), "{r}");
    let r = run(&mut Session::default(), "file.insert_step", json!({"path": path, "history": "solids"}));
    assert_eq!((r["history"].as_str(), notes(&r)), (None, 1), "{r}");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&plain_dir).unwrap();
}

/// A FreeCAD history that is not rebuilt (here it ends in a shell) still brings the file's
/// sketches: the solids come in as the Import feature, as before, and every sketch comes in
/// beside them in the same component, editable, on its plane (one on a datum plane 10 mm up),
/// with its dimensions as parameters. `history: solids` still brings the solids alone.
#[test]
fn an_unrebuilt_freecad_history_brings_its_sketches_beside_the_solids() {
    use solidcraft_geom::prelude::*;
    let (dir, path) = file("shelled", "shelled.FCStd", SHELLED_FCSTD);
    // The file's shelled body, as FreeCAD measures it.
    let expected = 2306.8722474294136;
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(r["history"], "sketches", "{r}");
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("Shell")), "the warning still says why: {r}");
    let component = r["component"].as_u64().unwrap();
    assert_eq!(r["features"], 4, "the Import feature and three sketches: {r}");
    assert_eq!(s.doc.features[0].kind.type_name(), "BaseFeature");
    let v = volume(&mut s);
    assert!((v - expected).abs() < 0.05, "the solids are the file's: {v}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // file.insert_step names the sketches it added.
    let mut d = Session::default();
    let inserted = run(&mut d, "file.insert_step", json!({"path": path}));
    assert_eq!((inserted["history"].as_str(), inserted["features_added"].as_array().map(Vec::len)), (Some("sketches"), Some(3)), "{inserted}");
    let sketches: Vec<(&str, &solidcraft_doc::PlaneRef, &solidcraft_doc::sketch::Sketch)> = s
        .doc
        .features
        .iter()
        .skip(1)
        .map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { plane, sketch } if f.component == component => (f.name.as_str(), plane, sketch),
            other => panic!("{} is a {} outside the import's component", f.name, other.type_name()),
        })
        .collect();
    assert_eq!(sketches.iter().map(|(n, ..)| *n).collect::<Vec<_>>(), ["BaseSketch", "HoleSketch", "Reference"]);

    // The hole's sketch sits on the datum plane, 10 mm up, its circle centred at (20, 10).
    let (_, plane, hole) = sketches[1];
    let solidcraft_doc::PlaneRef::Custom { plane } = plane else { panic!("{plane:?}") };
    assert!((plane.origin.z - 10.0).abs() < 1e-9 && plane.normal().z > 1.0 - 1e-9, "{plane:?}");
    let circle = hole.curves.iter().find_map(|c| match c.kind {
        solidcraft_doc::sketch::CurveKind::Circle { c, .. } => Some(hole.points[c].pos),
        _ => None,
    });
    let centre = plane.to_world(circle.expect("a circle"));
    assert!((centre.x - 20.0).abs() < 1e-9 && (centre.y - 10.0).abs() < 1e-9 && (centre.z - 10.0).abs() < 1e-9, "{centre:?}");
    // Its 6 mm diameter is a parameter of the design.
    let diameter = hole.constraints.iter().find(|c| c.kind.value().is_some_and(|v| (v - 6.0).abs() < 1e-9 || (v - 3.0).abs() < 1e-9));
    assert!(diameter.and_then(|c| c.param.as_deref()).is_some_and(|p| s.doc.param(p).is_some()), "{:?}", hole.constraints);
    // The rectangle keeps its constraints: its 40 mm side is a dimension.
    assert!(sketches[0].2.constraints.iter().any(|c| c.kind.value().is_some_and(|v| (v - 40.0).abs() < 1e-9)));

    let mut d = Session::default();
    let r = run(&mut d, "file.insert_step", json!({"path": path, "history": "solids"}));
    assert!(r.get("history").is_none() && r.get("features_added").is_none(), "{r}");
    assert_eq!(d.doc.features.len(), 1, "history: solids brings the solids alone");
    assert!((volume(&mut d) - expected).abs() < 0.05);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A FreeCAD file with a sketch and no solid (#26882) comes in as its sketch alone, through
/// `file.insert_step` and `doc.open` and with either reader: a component named after the file
/// holds the editable sketch (its 30 x 20 mm rectangle and 4 mm circle), with no bodies and a
/// warning that the file has no solids. `history: solids` refuses it, saying it holds only
/// sketches, and a file with no sketch either is refused, saying so; neither leaves anything behind.
#[test]
fn a_freecad_file_with_only_a_sketch_brings_the_sketch_alone() {
    let (dir, path) = file("sketchonly", "sketch_only.FCStd", SKETCH_ONLY_FCSTD);
    for reader in ["solidcraft", "cadmpeg"] {
        for cmd in ["file.insert_step", "doc.open"] {
            let mut s = Session::default();
            let r = run(&mut s, cmd, json!({"path": path, "reader": reader}));
            let at = format!("{cmd} reader={reader}: {r}");
            assert_eq!((r["history"].as_str(), r["component_name"].as_str()), (Some("sketches"), Some("sketch_only")), "{at}");
            assert!(r["bodies"].as_array().is_some_and(Vec::is_empty), "{at}");
            assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("no solids")), "{at}");
            let component = r["component"].as_u64().unwrap();
            let [f] = s.doc.features.as_slice() else { panic!("one feature, no Import feature: {at}") };
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind else { panic!("{}: {at}", f.kind.type_name()) };
            assert_eq!((f.name.as_str(), f.component), ("Outline", component), "{at}");
            let circles = sketch.curves.iter().filter(|c| matches!(c.kind, solidcraft_doc::sketch::CurveKind::Circle { .. })).count();
            assert_eq!((sketch.curves.len(), circles), (5, 1), "{at}");
            assert!(sketch.constraints.iter().any(|c| c.kind.value().is_some_and(|v| (v - 30.0).abs() < 1e-9)), "{at}");
            assert!(s.model.state().bodies.is_empty(), "{at}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{at}");
            assert_eq!(r["features_added"], json!([f.id]), "{at}");
        }
    }
    let mut s = Session::default();
    let e = s.execute("file.insert_step", &json!({"path": path, "history": "solids"})).expect_err("history: solids");
    assert!(e.to_string().contains("FreeCAD file has no solids, only sketches"), "{e}");
    assert!(s.doc.features.is_empty() && s.doc.components.len() == Session::default().doc.components.len(), "nothing is left behind");
    let (empty_dir, empty) = file("emptybody", "empty_body.FCStd", EMPTY_BODY_FCSTD);
    for cmd in ["file.insert_step", "doc.open"] {
        let mut s = Session::default();
        let e = s.execute(cmd, &json!({"path": empty})).expect_err(cmd);
        assert!(e.to_string().contains("FreeCAD file has no solid and no sketch that can be read"), "{cmd}: {e}");
        assert!(s.doc.features.is_empty(), "{cmd}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty_dir);
}

/// A rebuilt history that cannot be inserted (here the design is at its feature limit) falls
/// back to the file's solids with a warning, and leaves the design as it was: no features,
/// parameters or component of the attempt stay behind.
#[test]
fn a_rebuilt_history_that_cannot_be_inserted_falls_back_to_solids() {
    let (dir, path) = file("fallback", "bracket.FCStd", BRACKET_FCSTD);
    let mut s = Session::default();
    let dummy = |id: u64| solidcraft_doc::Feature {
        id,
        name: format!("Dummy{id}"),
        suppressed: true,
        body_names: Vec::new(),
        requested_body_names: Vec::new(),
        param_names: Vec::new(),
        component: 0,
        started_component: 0,
        edge_refs: Vec::new(),
        edge_names: Vec::new(),
        face_names: Vec::new(),
        plain_face_names: false,
        piece_face_names: false,
        old_cap_names: Vec::new(),
        require_sheet_faces: false,
        participants: Vec::new(),
        participant_features: Vec::new(),
        shell_piece_order: false,
        kernel_piece_order: false,
        least_face_piece_order: false,
        name_kept_by: None,
        section_face_order: false,
        sheet_walls: Vec::new(),
        plate_face_history: false,
        closed_surface_models: false,
        pattern_names_in_order: false,
        pattern_names_by_place: false,
        made_component: None,
        link_faces: Default::default(),
        link_threads: Vec::new(),
        touching: solidcraft_doc::Touching::Separate,
        keep_removed: false,
        kept_names: Vec::new(),
        requested_kept_names: Vec::new(),
        split_names: Vec::new(),
        profile_frame: None,
        kind: solidcraft_doc::FeatureKind::Sketch {
            plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
            sketch: solidcraft_doc::sketch::Sketch::new(),
        },
    };
    // Room for the file's one Import feature, but not for the five features of its history, nor
    // for its two sketches, which come in beside the solids when there is room.
    let made = solidcraft_doc::MAX_FEATURES - 1;
    {
        let doc = s.doc_mut();
        doc.features.extend((1..=made).map(|i| dummy(i as u64)));
        doc.next_id = made as u64 + 1;
    }
    let before = s.doc.features.len();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert!(r["history"].is_null(), "the solids came in: {r}");
    let warnings: Vec<&str> = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.contains("feature history was not rebuilt")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("sketches were not imported")), "{warnings:?}");
    assert_eq!(s.doc.features.len(), before + 1, "only the file's Import feature was added");
    assert_eq!(s.doc.features.iter().filter(|f| !f.name.starts_with("Dummy")).count(), 1);
    assert_eq!(s.doc.feature(r["feature"].as_u64().unwrap()).unwrap().kind.type_name(), "BaseFeature");
    assert!(s.doc.params.iter().all(|p| !p.model), "the failed attempt's parameters are gone");
    assert_eq!(s.doc.components.len(), 1, "only the solids import made a component");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An object of [`saved`]: its name, whether it is shown, its type and the property that says what
/// it is made from, links to or holds.
type Saved = (&'static str, bool, &'static str, &'static str);

/// A FreeCAD file of `objects`, saved with a `window` (each one's view says whether it is shown) or
/// without, in which each object of the Part workbench keeps the shape of `block.FCStd`, which no
/// feature rebuilds.
fn saved(objects: &[Saved], window: bool) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut source = zip::ZipArchive::new(Cursor::new(BLOCK_FCSTD)).unwrap();
    let mut shape = Vec::new();
    source.by_name("Block.Shape.brp").unwrap().read_to_end(&mut shape).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let (mut listed, mut data, mut views) = (String::new(), String::new(), String::new());
    for (id, (name, shown, kind, links)) in objects.iter().enumerate() {
        let mut own = links.to_string();
        if kind.starts_with("Part::") {
            out.start_file(format!("{name}.Shape.brp"), zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&shape).unwrap();
            own += &format!(r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="{name}.Shape.brp"/></Property>"#);
        }
        own += &format!(r#"<Property name="Label" type="App::PropertyString"><String value="{name}"/></Property>"#);
        let visibility = format!(r#"<Property name="Visibility" type="App::PropertyBool"><Bool value="{shown}"/></Property>"#);
        own += &visibility;
        views += &format!(r#"<ViewProvider name="{name}"><Properties Count="1">{visibility}</Properties></ViewProvider>"#);
        listed += &format!(r#"<Object type="{kind}" name="{name}" id="{}"/>"#, id + 1);
        let count = own.matches("<Property ").count();
        data += &format!(r#"<Object name="{name}"><Properties Count="{count}">{own}</Properties></Object>"#);
    }
    out.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    let n = objects.len();
    let xml = format!(
        r#"<?xml version='1.0' encoding='utf-8'?><Document SchemaVersion="4" ProgramVersion="1.1R20260928 (Git shallow)" FileVersion="1"><Properties Count="0"/><Objects Count="{n}">{listed}</Objects><ObjectData Count="{n}">{data}</ObjectData></Document>"#
    );
    out.write_all(xml.as_bytes()).unwrap();
    if window {
        out.start_file("GuiDocument.xml", zip::write::SimpleFileOptions::default()).unwrap();
        let head = r#"<?xml version='1.0' encoding='utf-8'?><Document SchemaVersion="1">"#;
        out.write_all(format!(r#"{head}<ViewProviderData Count="{n}">{views}</ViewProviderData></Document>"#).as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The block as a chain of operations would leave it: twice more before it, hidden.
fn chained_block() -> Vec<u8> {
    const CUT: &str = r#"<Property name="Base" type="App::PropertyLink"><Link value="Cut"/></Property>"#;
    const FUSE: &str = r#"<Property name="Base" type="App::PropertyLink"><Link value="Fuse"/></Property>"#;
    saved(&[("Cut", false, "Part::Feature", ""), ("Fuse", false, "Part::Fuse", CUT), ("Block", true, "Part::Fillet", FUSE)], false)
}

/// #26600: a FreeCAD file whose history is not rebuilt brings in only the solids it shows, with a
/// warning that counts the others and names the option that brings them in, hidden.
#[test]
fn a_freecad_files_hidden_shapes_come_in_only_with_include_hidden() {
    let (dir, path) = file("hidden", "chain.FCStd", &chained_block());
    for cmd in ["file.insert_step", "doc.open"] {
        for reader in ["solidcraft", "cadmpeg"] {
            let of = |include: Value| {
                let mut s = Session::default();
                let r = run(&mut s, cmd, json!({"path": path, "reader": reader, "include_hidden": include}));
                let shown = s.model.state().bodies.iter().filter(|b| s.body_visible(&b.name)).count();
                let said: Vec<String> = r["warnings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|w| w.contains("left out"))
                    .map(str::to_string)
                    .collect();
                (body_names(&s).len(), shown, said)
            };
            for left_out in [Value::Null, json!(false)] {
                let (bodies, shown, said) = of(left_out);
                assert_eq!((bodies, shown), (1, 1), "{cmd} {reader}");
                assert!(
                    said.len() == 1 && said[0].contains("2 hidden shapes") && said[0].contains("Include hidden shapes"),
                    "{cmd} {reader}: {said:?}"
                );
            }
            assert_eq!(of(json!(true)), (3, 1, vec![]), "{cmd} {reader}");
        }
        let e = Session::default().execute(cmd, &json!({"path": path, "include_hidden": "yes"})).expect_err("neither true nor false");
        assert!(e.to_string().contains("include_hidden"), "{e}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// What leads 100 mm along X from the object it names.
macro_rules! leads_to {
    ($object:literal) => {
        concat!(
            r#"<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" stamp="" name=""#,
            $object,
            r#""/></Property><Property name="LinkPlacement" type="App::PropertyPlacement"><PropertyPlacement Px="100" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#
        )
    };
}

/// What holds the object it names.
macro_rules! holds {
    ($object:literal) => {
        concat!(r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value=""#, $object, r#""/></LinkList></Property>"#)
    };
}

/// Where an import of `bytes`, a file of `test`, puts each body along X (mm) and whether it is in
/// sight there, and the warnings about hidden shapes.
fn placed(test: &str, bytes: &[u8], reader: &str, flatten: bool, include: bool) -> (Vec<(i64, bool)>, Vec<String>) {
    let (dir, path) = file(test, "placed.FCStd", bytes);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "reader": reader, "flatten": flatten, "include_hidden": include}));
    let world = s.world_state().unwrap();
    let at = |b: &solidcraft_doc::ModelBody| solidcraft_kernel::measure(&b.body).unwrap().bbox.min.x.round() as i64;
    let mut placed: Vec<_> = world.bodies.iter().map(|b| (at(b), s.body_visible(&b.name))).collect();
    placed.sort_unstable();
    let said = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|w| w.contains("hid")).map(str::to_string);
    let said = said.collect();
    let _ = std::fs::remove_dir_all(dir);
    (placed, said)
}

/// A hidden link to a shown object shares the object's component, whichever the file lists first:
/// the link's place starts hidden and the object stays in sight, in its own component, in a part or
/// with every body brought in flat. A file saved without a window does so only with
/// `include_hidden`: else both are shown.
#[test]
fn a_freecad_files_hidden_link_starts_hidden_and_leaves_the_object_it_shows_in_sight() {
    let block: Saved = ("Block", true, "Part::Feature", "");
    let copy: Saved = ("Copy", false, "App::Link", leads_to!("Block"));
    let part: Saved = ("Holder", true, "App::Part", holds!("Block"));
    let part_copy: Saved = ("Copy", false, "App::Link", leads_to!("Holder"));
    for (what, objects) in [
        ("the object first", vec![block, copy]),
        ("the link first", vec![copy, block]),
        ("an object in a part", vec![block, part, copy]),
        ("the link first, an object in a part", vec![copy, block, part]),
        ("a part", vec![block, part, part_copy]),
        ("the link first, a part", vec![part_copy, block, part]),
    ] {
        for window in [false, true] {
            let bytes = saved(&objects, window);
            for (reader, flatten, include) in
                ["solidcraft", "cadmpeg"].into_iter().flat_map(|r| [(r, false, false), (r, false, true), (r, true, false), (r, true, true)])
            {
                let (placed, said) = placed("hidden-link", &bytes, reader, flatten, include);
                let of = format!("{what}, window {window}, {reader}, flatten {flatten}, include {include}: {said:?}");
                assert_eq!(placed, [(0, true), (100, !include && !window)], "{of}");
                assert!(said.is_empty(), "{of}");
            }
        }
    }
}

/// A shown link to an object a window hides shows it where the link puts it, whichever the file lists
/// first. Its own place comes in with the STEP text alone, which cannot hide one place, and asked for
/// it starts hidden with both readers.
#[test]
fn a_freecad_files_shown_link_brings_in_the_hidden_object_it_places() {
    let block: Saved = ("Block", false, "Part::Feature", "");
    let copy: Saved = ("Copy", true, "App::Link", leads_to!("Block"));
    for objects in [[block, copy], [copy, block]] {
        let bytes = saved(&objects, true);
        for flatten in [false, true] {
            let of = |reader, include| placed("shown-link", &bytes, reader, flatten, include);
            assert_eq!(of("solidcraft", false), (vec![(0, true), (100, true)], vec![]), "flatten {flatten}");
            assert_eq!(of("cadmpeg", false), (vec![(100, true)], vec![]), "flatten {flatten}");
            for reader in ["solidcraft", "cadmpeg"] {
                assert_eq!(of(reader, true), (vec![(0, false), (100, true)], vec![]), "{reader}, flatten {flatten}");
            }
        }
    }
}

/// Of a file saved with a window each solid comes in and is in sight as the window has it: a shown
/// one in a hidden part starts hidden, and so do all of them where the file shows none.
#[test]
fn a_freecad_files_solids_start_hidden_where_its_window_hides_them() {
    let (block, last): (Saved, Saved) = (("Block", true, "Part::Feature", ""), ("Last", true, "Part::Feature", ""));
    let off: Saved = ("Block", false, "Part::Feature", "");
    let part: Saved = ("Holder", false, "App::Part", holds!("Block"));
    let every = Some("all 2 it hides were imported, hidden");
    for (what, objects, bodies, warns) in [
        ("a shown solid in a hidden part", vec![block, part, last], [(0, false), (0, true)], None),
        ("every solid hidden", vec![off, ("Last", false, "Part::Feature", "")], [(0, false), (0, false)], every),
        ("one in a hidden part and one hidden", vec![block, part, ("Last", false, "Part::Feature", "")], [(0, false), (0, false)], every),
    ] {
        for (reader, flatten) in [("solidcraft", false), ("solidcraft", true), ("cadmpeg", false), ("cadmpeg", true)] {
            let (placed, said) = placed("window-hides", &saved(&objects, true), reader, flatten, false);
            assert_eq!(placed, bodies, "{what}, {reader}, flatten {flatten}: {said:?}");
            assert_eq!(said.len(), usize::from(warns.is_some()), "{what}, {reader}: {said:?}");
            assert!(warns.is_none_or(|w| said[0].contains(w)), "{what}, {reader}: {said:?}");
        }
    }
}

/// `reader` chooses how a FreeCAD or Rhino file's solids are read: by default (`solidcraft`)
/// cadmpeg's STEP writer restates them and the Import feature keeps that STEP text, as before the
/// records route; `cadmpeg` reads cadmpeg's model straight into records, with no STEP text. Both
/// bring the same block, through `file.insert_step` and `doc.open`; another word is refused.
#[test]
fn the_reader_option_chooses_the_step_route_or_the_records() {
    for (tag, name, bytes) in [("rdfc", "block.FCStd", BLOCK_FCSTD), ("rdrh", "block.3dm", BLOCK_3DM)] {
        let (dir, path) = file(tag, name, bytes);
        for (reader, records) in [(None, false), (Some("solidcraft"), false), (Some(" CADMPEG "), true)] {
            for cmd in ["file.insert_step", "doc.open"] {
                let mut s = Session::default();
                let mut p = json!({"path": path, "history": "solids"});
                if let Some(reader) = reader {
                    p["reader"] = json!(reader);
                }
                run(&mut s, cmd, p);
                let import = s.doc.features.iter().find_map(|f| match &f.kind {
                    crate::doc::FeatureKind::Import { step, records, .. } => Some((step.is_empty(), records.is_some())),
                    _ => None,
                });
                assert_eq!(import, Some((records, records)), "{name} {cmd} reader={reader:?}");
                assert!((volume(&mut s) - 6000.0).abs() < 1e-6, "{name} {cmd} reader={reader:?}");
            }
        }
        let mut s = Session::default();
        let e = s.execute("file.insert_step", &json!({"path": path, "reader": "other"})).expect_err("an unknown reader");
        assert!(e.to_string().contains("reader"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Two separate 10 × 20 × 30 mm boxes, the second 100 mm along x, as manifold solid B-reps
/// (186) in an IGES file, as SolidCraft's IGES export writes them: two solids, 12000 mm³
/// together, spanning 0..110 × 0..20 × 0..30.
fn two_boxes_iges() -> Vec<u8> {
    use cad_values::Vec3;
    let a = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let b = crate::kernel::box_solid(Vec3::new(100.0, 0.0, 0.0), Vec3::new(110.0, 20.0, 30.0)).unwrap();
    let bodies = [
        crate::kernel::ExportBody { name: "A".into(), body: &a, color: None },
        crate::kernel::ExportBody { name: "B".into(), body: &b, color: None },
    ];
    crate::kernel::iges_export_bodies(&bodies, &Default::default()).unwrap().into_bytes()
}

/// `reader` chooses how an IGES file is read, as for a STEP file: by default (`solidcraft`)
/// SolidCraft's IGES reader restates it as STEP and the Import feature keeps that STEP text;
/// `cadmpeg` decodes it with cadmpeg's IGES decoder straight into records, with no STEP text.
/// Both bring the two boxes, through `file.insert_step` and `doc.open`.
#[test]
fn the_reader_option_chooses_the_iges_reader() {
    let (dir, path) = file("rdig", "boxes.igs", &two_boxes_iges());
    for (reader, records) in [(None, false), (Some("solidcraft"), false), (Some("cadmpeg"), true)] {
        for cmd in ["file.insert_step", "doc.open"] {
            let mut s = Session::default();
            let mut p = json!({"path": path});
            if let Some(reader) = reader {
                p["reader"] = json!(reader);
            }
            run(&mut s, cmd, p);
            let import = s.doc.features.iter().find_map(|f| match &f.kind {
                crate::doc::FeatureKind::Import { step, records, .. } => Some((step.is_empty(), records.is_some())),
                _ => None,
            });
            assert_eq!(import, Some((records, records)), "{cmd} reader={reader:?}");
            assert_eq!(s.model.state().bodies.len(), 2, "{cmd} reader={reader:?}");
            assert!((volume(&mut s) - 12000.0).abs() < 1e-3, "{cmd} reader={reader:?}");
            let (lo, hi) = extent(&s);
            assert!(near(lo, [0.0, 0.0, 0.0]) && near(hi, [110.0, 20.0, 30.0]), "{cmd} reader={reader:?}: {lo:?} {hi:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The program a STEP or IGES file names is read the same with either reader, so the window makes
/// the same stand-up offer: the reply's `system`, and `exporter` and `exporter_up`, which say a
/// SolidWorks file has Y up and SolidCraft's own Z up (another program says nothing). STEP: the
/// FILE_NAME preprocessor version and originating system, or FILE_DESCRIPTION, written here; IGES:
/// the global section's native system ID (field 5), written over SolidCraft's at the same width.
#[test]
fn either_reader_names_the_program_and_its_up_axis() {
    let dir = std::env::temp_dir().join(format!("solidcraft-native-cad-producer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("box.step");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 40, "height": 5}));
    run(&mut source, "file.export", json!({"path": step.to_string_lossy()}));
    let text = std::fs::read_to_string(&step).unwrap();
    let (named, described) = ("'SolidCraft','SolidCraft'", "FILE_DESCRIPTION((");
    assert!(text.contains(named) && text.contains(described), "{text}");
    let iges = String::from_utf8(two_boxes_iges()).unwrap();
    let native = "10HSolidCraft,19H";
    assert!(iges.contains(native), "{iges}");
    let mut files = Vec::new();
    for (preprocessor, system, description, want) in [
        ("SolidCraft", "SolidCraft", "", ("SolidCraft", Some(("z", "SolidCraft")))),
        ("SwSTEP 2.0", "SolidWorks 2021", "", ("SolidWorks 2021", Some(("y", "SolidWorks")))),
        ("Example CAD", "Example CAD", "SolidWorks export", ("Example CAD", Some(("y", "SolidWorks")))),
        ("Example CAD", "Example CAD", "", ("Example CAD", None)),
    ] {
        let header = text.replacen(named, &format!("'{preprocessor}','{system}'"), 1);
        let header = if description.is_empty() { header } else { header.replacen(described, &format!("{described}'{description}',"), 1) };
        files.push(("step", header, want));
    }
    for (system, want) in [
        ("SolidCraft", ("SolidCraft", Some(("z", "SolidCraft")))),
        ("SolidWorks", ("SolidWorks", Some(("y", "SolidWorks")))),
        ("ExampleCAD", ("ExampleCAD", None)),
    ] {
        files.push(("igs", iges.replacen(native, &format!("10H{system},19H"), 1), want));
    }
    for (k, (ext, contents, (system, up))) in files.into_iter().enumerate() {
        let path = dir.join(format!("part{k}.{ext}"));
        std::fs::write(&path, contents).unwrap();
        for reader in ["solidcraft", "cadmpeg"] {
            for cmd in ["file.insert_step", "doc.open"] {
                let r = run(&mut Session::default(), cmd, json!({"path": path.to_string_lossy(), "reader": reader}));
                let got = r["exporter_up"].as_str().zip(r["exporter"].as_str());
                assert_eq!((r["system"].as_str(), got), (Some(system), up), "part{k}.{ext} {cmd} reader={reader}: {r}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// Rhino export through cadmpeg (`file.export` to `.3dm`), read back through the Rhino import
// above. Expected volumes and boxes come from the designs' dimensions.

/// The world box of every shown body, rounded to a micrometre, sorted.
fn shown_boxes(s: &Session) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
            [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(|v| (v * 1e3).round() as i64)
        })
        .collect();
    out.sort();
    out
}

fn um(b: [f64; 6]) -> [i64; 6] {
    b.map(|v| (v * 1e3).round() as i64)
}

/// The cylinder's exact volume, π · 6² · 15 = 540π mm³.
const CYLINDER_VOLUME_MM3: f64 = 1_696.460_032_938_488;

/// A loose 10 mm cube, a coloured cylinder (radius 6 mm, 15 mm high, at x = 80 mm), and a
/// `Bracket` component (a 20 × 20 × 10 mm base and a 10 × 10 × 10 mm block on it) placed twice,
/// the second copy 40 mm along Y.
fn parts() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Loose"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 15, "base": [80, 0, 0], "body_name": "Pin"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Pin"], "color": "#0040ff"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Loose"], "color": "#ff8000"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 5, 10], "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Bracket", "translate": [0, 40, 0]}));
    s
}

/// The design's solids that Rhino holds exactly: the cube and the bracket's boxes, twice.
fn exact_boxes() -> Vec<[i64; 6]> {
    let mut want = vec![
        um([-30.0, 0.0, 0.0, -20.0, 10.0, 10.0]),
        um([0.0, 0.0, 0.0, 20.0, 20.0, 10.0]),
        um([0.0, 40.0, 0.0, 20.0, 60.0, 10.0]),
        um([5.0, 5.0, 10.0, 15.0, 15.0, 20.0]),
        um([5.0, 45.0, 10.0, 15.0, 55.0, 20.0]),
    ];
    want.sort();
    want
}

/// `file.export` writes a `.3dm` file (any case) from the design: every box and the cylinder where
/// the design shows it, as exact solids that both Rhino readers bring back with their volumes
/// (cadmpeg 0.7.1 writes a cylinder's faces to Rhino). The components are not kept, and a warning
/// says so.
#[test]
fn file_export_writes_rhino_and_it_reads_back() {
    let (dir, _) = file("rhino-out", "unused", b"");
    let mut s = parts();
    for name in ["parts.3dm", "PARTS.3DM"] {
        let path = dir.join(name).to_string_lossy().to_string();
        let out = run(&mut s, "file.export", json!({"path": path}));
        assert_eq!(out["format"], "Rhino", "{out}");
        let warnings = out["warnings"].to_string();
        assert!(!warnings.contains("written as its mesh only"), "{out}");
        assert!(warnings.contains("components and placements are not written"), "{out}");
        for reader in ["solidcraft", "cadmpeg"] {
            let mut back = Session::default();
            run(&mut back, "file.insert_step", json!({"path": path, "reader": reader}));
            let mut want = exact_boxes();
            want.push(um([74.0, -6.0, 0.0, 86.0, 6.0, 15.0]));
            want.sort();
            assert_eq!(shown_boxes(&back), want, "{name} {reader}");
            let v = volume(&mut back);
            assert!((v - (1000.0 + 2.0 * (4000.0 + 1000.0) + CYLINDER_VOLUME_MM3)).abs() < 1e-6, "{name} {reader}: {v}");
        }
    }
    // Chosen bodies only.
    let path = dir.join("loose.3dm").to_string_lossy().to_string();
    let out = run(&mut s, "file.export", json!({"path": path, "bodies": ["Loose"]}));
    assert!(out.get("warnings").is_none_or(|w| w.as_array().is_some_and(Vec::is_empty)), "{out}");
    let mut back = Session::default();
    run(&mut back, "file.insert_step", json!({"path": path}));
    assert_eq!(shown_boxes(&back), vec![um([-30.0, 0.0, 0.0, -20.0, 10.0, 10.0])]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `format: 3dm` names Rhino; `format: 3dm` under another format's extension is refused, while
/// another format named under a Rhino extension is written as asked; FreeCAD is refused with
/// why, leaving no file behind.
#[test]
fn rhino_and_freecad_export_check_their_format() {
    let (dir, _) = file("rhino-format", "unused", b"");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    let path = dir.join("block.3dm").to_string_lossy().to_string();
    assert_eq!(run(&mut s, "file.export", json!({"path": path, "format": "3dm"}))["format"], "Rhino");
    let step = dir.join("block.step").to_string_lossy().to_string();
    let e = s.execute("file.export", &json!({"path": step, "format": "3dm"})).unwrap_err().to_string();
    assert!(e.contains("disagrees with the path's extension"), "{e}");
    assert!(!std::path::Path::new(&step).exists());
    // The other way round, a format SolidCraft writes itself, named, is written whatever the
    // extension, as an explicit format always was: STEP under a Rhino name.
    let rhino = dir.join("part.3dm").to_string_lossy().to_string();
    assert_eq!(run(&mut s, "file.export", json!({"path": rhino, "format": "step"}))["format"], "Step");
    assert!(std::fs::read(&rhino).unwrap().starts_with(b"ISO-10303-21;"));
    let fcstd = dir.join("block.FCStd").to_string_lossy().to_string();
    let e = s.execute("file.export", &json!({"path": fcstd})).unwrap_err().to_string();
    assert!(e.contains("FreeCAD files cannot be exported yet"), "{e}");
    assert!(!std::path::Path::new(&fcstd).exists());
    // A file already there is left as it was by a refused export.
    std::fs::write(&fcstd, b"kept").unwrap();
    assert!(s.execute("file.export", &json!({"path": fcstd})).is_err());
    assert_eq!(std::fs::read(&fcstd).unwrap(), b"kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body's colour: its own, else the one colour every face of it has.
fn colour_of(b: &solidcraft_kernel::Body) -> Option<[f32; 3]> {
    b.color().or_else(|| {
        let faces = &b.paint()?.faces;
        let first = faces.first()?.color;
        (faces.len() == b.face_count() && faces.iter().all(|f| f.color == first)).then_some(first)
    })
}

/// [`exact_boxes`] and the cylinder: radius 6 mm, 15 mm high at x = 80 mm.
fn all_boxes() -> Vec<[i64; 6]> {
    let mut want = exact_boxes();
    want.push(um([74.0, -6.0, 0.0, 86.0, 6.0, 15.0]));
    want.sort();
    want
}

/// `file.export` writes STEP and IGES with SolidCraft's own writers unless `writer: cadmpeg`
/// asks for cadmpeg's. Each file, by either writer, reads back through SolidCraft's reader (and a
/// STEP file through cadmpeg's too) with every body where the design shows it, the volume the
/// design's dimensions give and the cylinder in its colour. The default writes the same file as
/// `writer: solidcraft`, which is not cadmpeg's.
#[test]
fn file_export_writes_step_and_iges_with_either_writer() {
    let (dir, _) = file("step-writer", "unused", b"");
    let mut s = parts();
    let volume_want = 1000.0 + 2.0 * (4000.0 + 1000.0) + CYLINDER_VOLUME_MM3;
    let blue = [0.0, 64.0 / 255.0, 1.0];
    for ext in ["step", "igs"] {
        let mut texts = Vec::new();
        for writer in [None, Some("solidcraft"), Some(" CadMpeg ")] {
            let path = dir.join(format!("parts-{}.{ext}", writer.map_or("default", str::trim))).to_string_lossy().to_string();
            let mut p = json!({"path": path});
            if let Some(w) = writer {
                p["writer"] = json!(w);
            }
            let out = run(&mut s, "file.export", p);
            assert_eq!(out["format"], if ext == "step" { "Step" } else { "Iges" }, "{out}");
            let text = std::fs::read_to_string(&path).unwrap();
            // cadmpeg's writers name themselves in the file's header; SolidCraft's do not.
            assert_eq!(text.contains("cadmpeg"), writer.is_some_and(|w| w.trim().eq_ignore_ascii_case("cadmpeg")), "{ext} {writer:?}");
            texts.push(text);
            let readers: &[&str] = if ext == "step" { &["solidcraft", "cadmpeg"] } else { &["solidcraft"] };
            for reader in readers {
                let mut back = Session::default();
                run(&mut back, "file.insert_step", json!({"path": path, "reader": reader}));
                assert_eq!(shown_boxes(&back), all_boxes(), "{ext} {writer:?} {reader}");
                assert!((volume(&mut back) - volume_want).abs() < 1e-3, "{ext} {writer:?} {reader}");
                let world = back.world_state().unwrap();
                // Names need not survive every writer: the cylinder is the body with its box.
                let cylinder = world
                    .bodies
                    .iter()
                    .find(|b| {
                        let bb = solidcraft_kernel::measure(&b.body).unwrap().bbox;
                        [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z].map(|v| (v * 1e3).round() as i64)
                            == um([74.0, -6.0, 0.0, 86.0, 6.0, 15.0])
                    })
                    .unwrap_or_else(|| panic!("{ext} {writer:?} {reader}: no cylinder body"));
                let colour = colour_of(&cylinder.body).unwrap_or_else(|| panic!("{ext} {writer:?} {reader}: the cylinder is not coloured"));
                for (got, want) in colour.iter().zip(blue) {
                    assert!((f64::from(*got) - want).abs() < 1e-3, "{ext} {writer:?} {reader}: the cylinder's colour: {colour:?}");
                }
                assert_eq!(
                    world
                        .bodies
                        .iter()
                        .filter(|b| colour_of(&b.body).is_some_and(|c| c.iter().zip(blue).all(|(g, w)| (f64::from(*g) - w).abs() < 1e-3)))
                        .count(),
                    1,
                    "{ext} {writer:?} {reader}: only the cylinder is blue"
                );
            }
        }
        // The default and `solidcraft` write the same file but for the header's time stamp.
        let body = |t: &str| t.split_once("DATA;").or_else(|| t.split_once("S      1")).map(|(_, b)| b.to_string()).unwrap_or_default();
        assert_eq!(body(&texts[0]).lines().count(), body(&texts[1]).lines().count(), "{ext}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `writer` is for STEP and IGES only, and takes solidcraft or cadmpeg; anything else is refused
/// before a file is written.
#[test]
fn the_writer_option_is_refused_where_it_does_not_apply() {
    let (dir, _) = file("step-writer-refused", "unused", b"");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    for (name, writer) in
        [("a.stl", "cadmpeg"), ("a.3mf", "solidcraft"), ("a.usda", "cadmpeg"), ("a.3dm", "cadmpeg"), ("a.step", "other"), ("a.igs", "")]
    {
        let path = dir.join(name).to_string_lossy().to_string();
        let e = s.execute("file.export", &json!({"path": path, "writer": writer})).expect_err(name).to_string();
        assert!(e.contains("`writer`"), "{name}: {e}");
        assert!(!std::path::Path::new(&path).exists(), "{name}");
    }
    let path = dir.join("a.step").to_string_lossy().to_string();
    let e = s.execute("file.export", &json!({"path": path, "writer": 1})).expect_err("a number").to_string();
    assert!(e.contains("`writer`"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2664: a translated cylinder with its axis along Y survives an IGES round trip.
/// The dimensions, bounds and mass properties below follow from the original cylinder,
/// not from a second measurement of the exported geometry.
#[test]
fn iges_round_trip_preserves_a_translated_y_axis_cylinder() {
    let mut source = Session::default();
    run(&mut source, "solid.cylinder", json!({"radius": 4, "height": 20, "base": [10, -20, 30], "axis": [0, 1, 0], "body_name": "Pin"}));
    let (dir, path) = file("iges-y-axis", "pin.iges", &[]);
    run(&mut source, "file.export", json!({"path": path}));
    let pi = std::f64::consts::PI;
    for reader in ["solidcraft", "cadmpeg"] {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path, "reader": reader}));
        let reply = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(reply["body_count"], 1, "{reader}: {reply}");
        let b = &reply["bodies"][0];
        assert_eq!(b["closed"], true, "{reader}: {reply}");
        assert!((b["volume_mm3"].as_f64().unwrap() - pi * 16.0 * 20.0).abs() < 1e-6, "{reader}: {reply}");
        assert!((b["area_mm2"].as_f64().unwrap() - 2.0 * pi * 4.0 * 24.0).abs() < 1e-6, "{reader}: {reply}");
        for (i, (lo, hi, center)) in [(6.0, 14.0, 10.0), (-20.0, 0.0, -10.0), (26.0, 34.0, 30.0)].into_iter().enumerate() {
            assert!((b["bbox"]["min"][i].as_f64().unwrap() - lo).abs() < 1e-6, "{reader}: {reply}");
            assert!((b["bbox"]["max"][i].as_f64().unwrap() - hi).abs() < 1e-6, "{reader}: {reply}");
            assert!((b["center_of_mass"][i].as_f64().unwrap() - center).abs() < 1e-6, "{reader}: {reply}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Creo file with a version number names its component and the design it opens as without the
/// version or the extension, opened or inserted.
#[test]
fn a_versioned_creo_file_is_named_without_its_version() {
    let part = include_bytes!("../../../cadmpeg/src/fixtures/creo/closed_plane_intersection_brep.prt");
    let (dir, path) = file("creo-version", "plate.prt.3", part);
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(opened.doc.name, "plate");
    assert!(opened.doc.find_component("plate").is_some());
    let mut inserted = Session::default();
    let reply = run(&mut inserted, "file.insert_step", json!({"path": path}));
    assert_eq!(reply["component_name"], "plate", "{reply}");
    let _ = std::fs::remove_dir_all(dir);
}
