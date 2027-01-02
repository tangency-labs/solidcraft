//! A KiCad board opens through `doc.open`: the substrate as a solid, the copper and silkscreen
//! chosen by the options, the board's own thickness unless overridden, and every option checked
//! before the board is read.

use solidcraft_derive::json;

use super::{run, volume};
use crate::*;

fn board_file(tag: &str, thickness: f64) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("board.kicad_pcb");
    std::fs::write(
        &path,
        format!(
            r#"(kicad_pcb (general (thickness {thickness}))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1)))"#
        ),
    )
    .unwrap();
    path
}

#[test]
fn a_board_opens_as_a_solid_substrate() {
    let path = board_file("solid", 2.0);
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["board_solid"], json!(true), "{r}");
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert!(names.iter().any(|name| name == "board"), "{names:?}");
    // The copper overlay is on by default: the 9 mm × 0.3 mm track is a flat face over the board,
    // so it adds no volume, and the measure says so by counting it among the open bodies.
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["total"]["open_bodies_skipped"], json!(1), "{measured}");
    let got = volume(&mut s);
    assert!((got - 400.0).abs() < 1e-6, "{got}");
    let open = measured["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] == json!("Copper F.Cu")).all(|b| b["closed"] == json!(false));
    assert!(open, "{measured}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The test board's copper: a 9 mm × 0.3 mm track 0.035 mm thick, with a half circle of its width
/// at each end (#26652).
const TRACK: f64 = (9.0 * 0.3 + std::f64::consts::PI * 0.15 * 0.15) * 0.035;

#[test]
fn the_options_choose_the_parts_and_override_the_thickness() {
    let path = board_file("options", 2.0);
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "copper": "mesh", "silkscreen": false, "thickness": 1.0}));
    assert_eq!(r["board_solid"], json!(true), "{r}");
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert!(names.iter().any(|name| name == "Copper F.Cu"), "{names:?}");
    // The solid substrate is 200 mm³ with the overriding 1 mm thickness, plus the 9 mm × 0.3 mm
    // × 0.035 mm copper track and its round ends, a 0.3 mm circle between them (#26652).
    let got = volume(&mut s);
    assert!((got - (200.0 + TRACK)).abs() < 1e-3, "{got}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn the_board_stands_with_its_lower_left_corner_at_the_origin() {
    // Drawn far from KiCad's origin, as a board on a project sheet usually is.
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-origin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("board.kicad_pcb");
    std::fs::write(
        &path,
        r#"(kicad_pcb (general (thickness 2))
  (gr_rect (start 100 50) (end 120 60) (layer "Edge.Cuts")))"#,
    )
    .unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["board_solid"], json!(true), "{r}");
    let world = s.world_state().unwrap();
    let bbox = world
        .bodies
        .iter()
        .find(|b| b.name == "board")
        .map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.bbox))
        .expect("no board body")
        .expect("the board would not measure");
    // KiCad's Y is negated, so the board covers Y -60..-50 and is moved up to -10..0.
    assert!(bbox.min.x.abs() < 1e-6 && bbox.min.y.abs() < 1e-6, "{bbox:?}");
    assert!((bbox.max.x - 20.0).abs() < 1e-6 && (bbox.max.y - 10.0).abs() < 1e-6, "{bbox:?}");
    // The shift is flat: the board keeps its thickness and stands at the same height.
    assert!((bbox.max.z - bbox.min.z - 2.0).abs() < 1e-6, "{bbox:?}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A folder holding `board.kicad_pcb`, whose one footprint (U1) names `model`, and the model
/// files given beside it.
fn board_with_model_files(tag: &str, model: &str, files: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let path = dir.join("board.kicad_pcb");
    std::fs::write(
        &path,
        format!(
            r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
    (model "${{KIPRJMOD}}/{model}")))"#
        ),
    )
    .unwrap();
    path
}

/// KiCad 10's `….stpZ`: a zip archive holding one STEP file.
fn stpz() -> Vec<u8> {
    use std::io::Write;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    zip.start_file("part.step", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    zip.write_all(include_bytes!("../../../../tests/step-conformance/cylinder.step")).unwrap();
    zip.finish().unwrap();
    out.into_inner()
}

/// Open the board and check that U1's model came in with no warning about it.
fn assert_the_model_comes_in(path: &std::path::Path) {
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["subcomponents"], json!(1), "{r}");
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    assert!(warnings.iter().all(|w| !w.as_str().unwrap_or("").contains("part.")), "{r}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// KiCad 10's 3D library has each model only as a zipped `….stpZ`, while a board drawn with older
/// footprints names `….wrl` or `….step`: the reference is answered by the `….stpZ` beside it.
#[test]
fn a_model_named_in_another_format_is_read_from_the_stpz_beside_it() {
    assert_the_model_comes_in(&board_with_model_files("stpz", "part.wrl", &[("part.stpZ", stpz())]));
}

/// A file system that tells `….stpZ` from `….stpz` still finds a lower-case `….stpz`.
#[test]
fn a_lower_case_stpz_answers_a_missing_model() {
    assert_the_model_comes_in(&board_with_model_files("stpz-lower", "part.wrl", &[("part.stpz", stpz())]));
}

/// A missing `….step` is answered by the `….wrl` beside it before a `….stpZ`: a damaged `….stpZ`
/// does not take a model away from a board that found its VRML model before.
#[test]
fn a_damaged_stpz_does_not_hide_the_wrl_beside_it() {
    let wrl = b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }".to_vec();
    assert_the_model_comes_in(&board_with_model_files("stpz-damaged", "part.step", &[("part.wrl", wrl), ("part.stpZ", b"not a zip".to_vec())]));
}

/// The warnings of opening `board`, and how many models came in with it.
fn opened_models(board: &std::path::Path) -> (Vec<String>, u64) {
    let r = run(&mut Session::default(), "doc.open", json!({"path": board.to_string_lossy()}));
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    (warnings.iter().filter_map(|w| w.as_str().map(str::to_owned)).collect(), r["subcomponents"].as_u64().unwrap_or(0))
}

/// A board whose one footprint (U1) names `model`.
fn board_naming(model: &str) -> String {
    format!(
        r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1") (model "{model}")))"#
    )
}

/// A VRML model for a board to name.
const WRL_BOX: &[u8] = b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }";

/// A script may name a board by a relative path: the models in its project folder come in as they
/// do by the full path, from the current folder too, and a missing one is told the same way (#46571).
#[test]
fn a_board_opened_by_a_relative_path_finds_the_models_in_its_folder() {
    let cwd = std::env::current_dir().unwrap();
    let temp = tempfile::Builder::new().prefix("kicad-relative-").tempdir_in(&cwd).unwrap();
    let folder = temp.path().strip_prefix(&cwd).unwrap();
    let board = folder.join("board.kicad_pcb");
    assert!(board.is_relative());
    std::fs::create_dir(temp.path().join("lib")).unwrap();
    std::fs::write(temp.path().join("lib/part.wrl"), WRL_BOX).unwrap();
    std::fs::write(temp.path().join("board.kicad_pro"), r#"{"text_variables": {"SC_TEST_RELATIVE_LIB": "${KIPRJMOD}/lib"}}"#).unwrap();
    for model in ["${KIPRJMOD}/lib/part.wrl", "${SC_TEST_RELATIVE_LIB}/part.wrl", "lib/part.wrl", "./lib/part.wrl"] {
        std::fs::write(temp.path().join("board.kicad_pcb"), board_naming(model)).unwrap();
        for path in [&board, &temp.path().join("board.kicad_pcb")] {
            let (warnings, models) = opened_models(path);
            assert_eq!(models, 1, "{model} of {}: {warnings:?}", path.display());
            assert!(warnings.iter().all(|w| !w.contains("part.wrl")), "{model} of {}: {warnings:?}", path.display());
        }
    }

    // The same through Insert Board.
    std::fs::write(temp.path().join("board.kicad_pcb"), board_naming("${KIPRJMOD}/lib/part.wrl")).unwrap();
    let r = run(&mut Session::default(), "file.insert_gerber", json!({"set": board.to_string_lossy()}));
    assert_eq!(r["subcomponents"], json!(1), "{r}");

    // A model that is not there is told from the board's folder, by either path.
    std::fs::write(temp.path().join("board.kicad_pcb"), board_naming("${KIPRJMOD}/lib/gone.wrl")).unwrap();
    for path in [&board, &temp.path().join("board.kicad_pcb")] {
        let (warnings, models) = opened_models(path);
        assert_eq!(models, 0, "{warnings:?}");
        assert!(warnings.iter().any(|w| w == "gone.wrl: not found in the board's folder, lib"), "{}: {warnings:?}", path.display());
    }

    // A board in the current folder, named by its file name alone.
    let model = tempfile::Builder::new().prefix("kicad-relative-").suffix(".wrl").tempfile_in(&cwd).unwrap();
    std::fs::write(model.path(), WRL_BOX).unwrap();
    let here = tempfile::Builder::new().prefix("kicad-relative-").suffix(".kicad_pcb").tempfile_in(&cwd).unwrap();
    std::fs::write(here.path(), board_naming(&format!("${{KIPRJMOD}}/{}", model.path().file_name().unwrap().to_string_lossy()))).unwrap();
    let (warnings, models) = opened_models(std::path::Path::new(here.path().file_name().unwrap()));
    assert_eq!(models, 1, "{warnings:?}");
}

/// A board an agent opens by a relative path reads the models in the agent's folder and no others:
/// `..` and links that lead out of it stay refused, as they are by the full path.
#[test]
fn a_board_opened_by_a_relative_path_reads_no_model_outside_the_agents_folder() {
    use solidcraft_io::vfs::{PathScope, scoped};
    let cwd = std::env::current_dir().unwrap();
    let temp = tempfile::Builder::new().prefix("kicad-relative-").tempdir_in(&cwd).unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("part.wrl"), WRL_BOX).unwrap();
    std::fs::write(temp.path().join("outside.wrl"), WRL_BOX).unwrap();
    let board = project.join("board.kicad_pcb");
    let relative = board.strip_prefix(&cwd).unwrap();
    let open = |model: &str, path: &std::path::Path| {
        std::fs::write(&board, board_naming(model)).unwrap();
        scoped(Some(PathScope::new([project.clone()])), || opened_models(path))
    };
    let mut outside = vec!["${KIPRJMOD}/../outside.wrl", "../outside.wrl"];
    if cfg!(unix) {
        outside.push("${KIPRJMOD}/link.wrl");
        #[cfg(unix)]
        std::os::unix::fs::symlink(temp.path().join("outside.wrl"), project.join("link.wrl")).unwrap();
    }
    for path in [relative, board.as_path()] {
        let (warnings, models) = open("${KIPRJMOD}/part.wrl", path);
        assert_eq!(models, 1, "{}: {warnings:?}", path.display());
        for model in &outside {
            let (warnings, models) = open(model, path);
            assert_eq!(models, 0, "{model} of {}: {warnings:?}", path.display());
            assert!(warnings.iter().any(|w| w.contains("outside the folders this agent may use")), "{model} of {}: {warnings:?}", path.display());
        }
    }
    // With no agent's folders to keep to, the one beside the project is read, as KiCad does.
    std::fs::write(&board, board_naming("${KIPRJMOD}/../outside.wrl")).unwrap();
    assert_eq!(opened_models(relative).1, 1);
}

/// Three footprints share one model: one component named after the model, and each placement
/// is named after its own footprint's reference. Two footprints that both say `R1` keep apart.
#[test]
fn each_part_is_named_after_its_own_reference() {
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-references-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("R_0603.wrl"), b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }").unwrap();
    let footprint = |x: u32, reference: &str| {
        format!(r#"(footprint "R" (at {x} 5) (layer "F.Cu") (property "Reference" "{reference}") (model "${{KIPRJMOD}}/R_0603.wrl"))"#)
    };
    let path = dir.join("board.kicad_pcb");
    std::fs::write(
        &path,
        format!(
            "(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 30 10) (layer \"Edge.Cuts\")) {} {} {})",
            footprint(5, "R1"),
            footprint(12, "R33"),
            footprint(19, "R1")
        ),
    )
    .unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["subcomponents"], json!(1), "one model, one component: {r}");
    let part = s.doc.components.iter().find(|c| c.name == "R_0603").map(|c| c.id).expect("the model's component");
    let mut names: Vec<&str> = s.doc.occurrences.iter().filter(|o| o.component == part).map(|o| o.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["R1", "R1 (2)", "R33"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file can give thousands of footprints one reference: each still gets its own name, and
/// naming them does not search every name again for each suffix.
#[test]
fn thousands_of_footprints_sharing_a_reference_are_numbered() {
    const COUNT: u32 = 3000;
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-same-reference-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("R_0603.wrl"), b"#VRML V2.0 utf8\nShape { geometry Box { size 0.5 0.5 0.5 } }").unwrap();
    let footprints: String = (0..COUNT)
        .map(|i| {
            format!(
                r#"(footprint "R" (at {} {} ) (layer "F.Cu") (property "Reference" "R1") (model "${{KIPRJMOD}}/R_0603.wrl"))"#,
                1 + i % 60,
                1 + i / 60
            )
        })
        .collect();
    let path = dir.join("board.kicad_pcb");
    std::fs::write(&path, format!("(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 62 52) (layer \"Edge.Cuts\")) {footprints})"))
        .unwrap();
    let mut s = Session::default();
    let started = std::time::Instant::now();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "copper": "none", "silkscreen": false}));
    eprintln!("{COUNT} footprints sharing a reference opened in {:?}", started.elapsed());
    let part = s.doc.components.iter().find(|c| c.name == "R_0603").map(|c| c.id).expect("the model's component");
    let names: std::collections::BTreeSet<&str> = s.doc.occurrences.iter().filter(|o| o.component == part).map(|o| o.name.as_str()).collect();
    assert_eq!(names.len(), COUNT as usize, "every placement has a name of its own");
    assert!(names.contains("R1") && names.contains("R1 (2)") && names.contains(format!("R1 ({COUNT})").as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_option_is_refused_before_the_board_is_read() {
    let path = board_file("bad", 2.0);
    let mut s = Session::default();
    let error = s.execute("doc.open", &json!({"path": path.to_string_lossy(), "copper": "brep"})).unwrap_err();
    assert!(format!("{error}").contains("copper"), "{error}");
    assert!(s.doc.features.is_empty(), "a refused option left a feature behind");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn rewrite_board(path: &std::path::Path, width: f64) {
    std::fs::write(
        path,
        format!(
            r#"(kicad_pcb (general (thickness 2))
  (gr_rect (start 0 0) (end {width} 10) (layer "Edge.Cuts"))
  (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1)))"#
        ),
    )
    .unwrap();
}

#[test]
fn an_opened_board_stays_linked_and_update_links_reads_it_again_with_its_options() {
    let path = board_file("live-link", 2.0);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "copper": "mesh", "silkscreen": false, "thickness": 1.0}));
    let component = *s.doc.links.keys().next().expect("the board is linked");
    let listed = run(&mut s, "component.links", json!({}));
    let link = &listed["links"][0];
    assert_eq!(link["component"], json!(component), "{listed}");
    assert_eq!(link["importer"]["format"], json!("kicad"), "{listed}");
    assert_eq!(link["changed"], json!(false), "{listed}");
    let kept = s.doc.links[&component].importer.as_ref().expect("the options are kept").options.clone();
    assert_eq!(kept["copper"], json!("mesh"), "{kept}");
    assert_eq!(kept["thickness"], json!(1.0), "{kept}");
    let unchanged = run(&mut s, "component.update_links", json!({}));
    assert_eq!(unchanged["unchanged"].as_array().map(Vec::len), Some(1), "{unchanged}");

    // The board file changes: the link says so, and Update Links brings the new board in.
    rewrite_board(&path, 30.5);
    let listed = run(&mut s, "component.links", json!({}));
    assert_eq!(listed["links"][0]["changed"], json!(true), "{listed}");
    let done = run(&mut s, "component.update_links", json!({}));
    assert_eq!(done["updated"].as_array().map(Vec::len), Some(1), "{done}");
    // The same options: the overriding 1 mm thickness and the modelled copper, not the file's 2 mm.
    let got = volume(&mut s);
    assert!((got - (30.5 * 10.0 * 1.0 + TRACK)).abs() < 1e-3, "{got}");
    assert_eq!(s.doc.links.keys().copied().collect::<Vec<_>>(), [component], "the component keeps its link");
    assert_eq!(s.doc.features.iter().filter(|f| f.component == component).count(), 2, "one board feature and its solid, not two of each");
    let listed = run(&mut s, "component.links", json!({}));
    assert_eq!(listed["links"][0]["changed"], json!(false), "{listed}");
    let again = run(&mut s, "component.update_links", json!({}));
    assert_eq!(again["unchanged"].as_array().map(Vec::len), Some(1), "{again}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_board_that_cannot_be_read_again_keeps_its_bodies() {
    let path = board_file("live-link-broken", 2.0);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let before = volume(&mut s);
    let features = s.doc.features.len();
    std::fs::write(&path, "(kicad_pcb (general").unwrap();
    let error = s.execute("component.update_links", &json!({})).unwrap_err();
    assert!(format!("{error}").contains("board.kicad_pcb"), "{error}");
    assert_eq!(s.doc.features.len(), features);
    assert!((volume(&mut s) - before).abs() < 1e-9);
    assert_eq!(s.doc.links.len(), 1, "the link stays");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The board a caller named to `doc.open` stays one Update Links may read again when the window
/// takes the opened design over, or accepts the worker's result: its link is looked at, not "not
/// allowed". (Called directly, not through the window's loop.)
#[test]
fn the_board_a_caller_named_stays_allowed_when_the_window_takes_the_design() {
    let state = |window: &mut Session| {
        let listed = run(window, "component.links", json!({}));
        (listed["links"][0]["found"].clone(), listed["links"][0]["state"].clone())
    };
    let path = board_file("live-link-window", 2.0);

    // The window takes over a design opened in a scratch session.
    let mut scratch = Session::default();
    run(&mut scratch, "doc.open", json!({"path": path.to_string_lossy()}));
    let mut window = Session::default();
    window.replace_design(scratch);
    assert_eq!(state(&mut window), (json!(true), json!(null)));

    // The window accepts the result of a worker that opened it.
    let mut window = Session::default();
    let mut worker = window.scratch();
    run(&mut worker, "doc.open", json!({"path": path.to_string_lossy()}));
    window.accept_computed(worker).unwrap();
    assert_eq!(window.doc.links.len(), 1);
    assert_eq!(state(&mut window), (json!(true), json!(null)));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// `representation: "brep"` names the default: it opens the board as a solid, as leaving it out
/// does, instead of being refused as unsupported.
#[test]
fn a_board_asked_for_as_a_solid_opens_as_one() {
    let path = board_file("named-brep", 2.0);
    for representation in ["brep", "B-rep"] {
        let mut s = Session::default();
        let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "representation": representation}));
        assert_eq!(opened["board_solid"], json!(true), "{representation}: {opened}");
        let component = *s.doc.links.keys().next().expect("the board is linked");
        let options = &s.doc.links[&component].importer.as_ref().expect("the link keeps its options").options;
        assert!(options.get("representation").is_none(), "the default is left out of the link: {options}");
    }
    let mut s = Session::default();
    let error = s.execute("doc.open", &json!({"path": path.to_string_lossy(), "representation": "nurbs"})).unwrap_err();
    assert!(format!("{error}").contains(r#""brep" or "mesh""#), "the refusal names both values: {error}");
    assert!(s.doc.features.is_empty(), "a refused option left a feature behind");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_board_opened_as_meshes_is_read_again_as_meshes() {
    let path = board_file("live-link-mesh", 2.0);
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "representation": "mesh"}));
    assert_ne!(opened["board_solid"], json!(true), "{opened}");
    rewrite_board(&path, 30.5);
    let done = run(&mut s, "component.update_links", json!({}));
    assert_eq!(done["updated"].as_array().map(Vec::len), Some(1), "{done}");
    let component = *s.doc.links.keys().next().unwrap();
    assert_eq!(s.doc.features.iter().filter(|f| f.component == component).count(), 1, "still no solid board beside the meshes");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// Update Links reads a board again with the holes it was opened with.
#[test]
fn update_links_keeps_the_holes_a_board_was_opened_with() {
    let path = board_file("live-link-holes", 2.0);
    let board = |width: f64| {
        format!(
            r#"(kicad_pcb (general (thickness 2))
  (gr_rect (start 0 0) (end {width} 10) (layer "Edge.Cuts"))
  (via (at 5 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1)))"#
        )
    };
    let via = std::f64::consts::PI * 0.3 * 0.3 * 2.0;
    std::fs::write(&path, board(30.0)).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "holes": "all", "copper": "none", "silkscreen": false}));
    let component = *s.doc.links.keys().next().expect("the board is linked");
    assert_eq!(s.doc.links[&component].importer.as_ref().unwrap().options["holes"], json!("all"));
    std::fs::write(&path, board(30.5)).unwrap();
    run(&mut s, "component.update_links", json!({}));
    let got = volume(&mut s);
    assert!((got - (30.5 * 10.0 * 2.0 - via)).abs() < 0.01, "the via is still drilled: {got}");

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A design received from someone else, saved at `design` in `dir`, whose one KiCad link names
/// the project `x.kicad_pro` beside it: the session never opened the board, so only the trust
/// checks decide whether Update Links reads it.
fn received_project_link(dir: &std::path::Path, board: &std::path::Path) -> Session {
    let mut opener = Session::default();
    run(&mut opener, "doc.open", json!({"path": board.to_string_lossy()}));
    let mut s = Session { doc: opener.doc.clone(), path: Some(dir.join("design.sc").to_string_lossy().into_owned()), ..Default::default() };
    std::fs::write(dir.join("x.kicad_pro"), "{}").unwrap();
    let component = *s.doc.links.keys().next().expect("the board is linked");
    let link = s.doc_mut().links.get_mut(&component).unwrap();
    link.path = "x.kicad_pro".into();
    link.file_sha256 = Some("an older board".into());
    s
}

#[cfg(unix)]
#[test]
fn a_linked_project_whose_board_points_outside_the_design_folder_is_refused() {
    let outside = board_file("live-link-outside", 2.0);
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-live-link-received-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("x.kicad_pcb")).unwrap();
    let mut s = received_project_link(&dir, &outside);
    let features = s.doc.features.len();
    let before = volume(&mut s);
    let said = match s.execute("component.update_links", &json!({})) {
        Ok(out) => out.to_string(),
        Err(e) => e.to_string(),
    };
    assert!(said.contains("not allowed"), "{said}");
    assert_eq!(s.doc.features.len(), features, "{said}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "{said}");
    assert_eq!(s.doc.links.values().next().unwrap().file_sha256.as_deref(), Some("an older board"), "nothing was read");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(outside.parent().unwrap());
}

#[test]
fn a_linked_project_reads_the_board_beside_it_again() {
    let board = board_file("live-link-project", 2.0);
    let dir = board.parent().unwrap().to_path_buf();
    let mut s = received_project_link(&dir, &board);
    std::fs::rename(&board, dir.join("x.kicad_pcb")).unwrap();
    rewrite_board(&dir.join("x.kicad_pcb"), 30.5);
    let done = run(&mut s, "component.update_links", json!({}));
    assert_eq!(done["updated"].as_array().map(Vec::len), Some(1), "{done}");
    let got = volume(&mut s);
    // The wider board, 30.5 x 10 x 2 mm, whatever thin copper it carries.
    assert!((got - 30.5 * 10.0 * 2.0).abs() < 0.5, "{got}");
    let digest = solidcraft_doc::DesignLink::file_digest(&std::fs::read(dir.join("x.kicad_pcb")).unwrap());
    assert_eq!(s.doc.links.values().next().unwrap().file_sha256.as_deref(), Some(digest.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_holes_option_chooses_which_holes_are_drilled() {
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-holes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("board.kicad_pcb");
    std::fs::write(
        &path,
        r#"(kicad_pcb (general (thickness 1))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (via (at 5 5) (size 2.4) (drill 2) (layers "F.Cu" "B.Cu") (net 1))
  (footprint "MountingHole:MountingHole_2mm" (layer "F.Cu") (at 15 5)
    (pad "" np_thru_hole circle (at 0 0) (size 2 2) (drill 2) (layers "*.Cu" "*.Mask"))))"#,
    )
    .unwrap();
    // A 200 mm³ board, less a 2 mm hole (π mm³) for each hole that comes in.
    let hole = std::f64::consts::PI;
    for (holes, expected) in [(None, 200.0 - hole), (Some("none"), 200.0), (Some("all"), 200.0 - 2.0 * hole)] {
        let mut s = Session::default();
        let mut params = json!({"path": path.to_string_lossy(), "copper": "none", "silkscreen": false});
        if let Some(holes) = holes {
            params["holes"] = json!(holes);
        }
        run(&mut s, "doc.open", params);
        let got = volume(&mut s);
        assert!((got - expected).abs() < 0.05, "{holes:?}: {got} vs {expected}");
    }
    let mut s = Session::default();
    let error = s.execute("doc.open", &json!({"path": path.to_string_lossy(), "holes": "vias"})).unwrap_err();
    assert!(format!("{error}").contains("holes"), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn edge_circles_arcs_mounting_holes_and_vias_have_exact_walls() {
    let path = board_file("exact-circular-walls", 1.6);
    std::fs::write(
        &path,
        r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts"))
      (gr_circle (center 6 10) (end 8 10) (layer "Edge.Cuts"))
      (footprint "mount" (layer "F.Cu") (at 15 10)
        (pad "" np_thru_hole circle (at 0 0) (size 4 4) (drill 4) (layers "*.Cu" "*.Mask")))
      (gr_arc (start 22 10) (mid 24 8) (end 26 10) (layer "Edge.Cuts"))
      (gr_arc (start 26 10) (mid 24 12) (end 22 10) (layer "Edge.Cuts"))
      (via (at 33 10) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net 1)))"#,
    )
    .unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "holes": "all", "copper": "none", "silkscreen": false}));
    assert_eq!(r["board_solid"], json!(true), "{r}");
    let world = s.world_state().unwrap();
    let board = &world.bodies.iter().find(|b| b.name == "board").unwrap().body;
    let mut cylinders = Vec::new();
    for i in 0..board.face_count() {
        if let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius }) = solidcraft_kernel::face_surface(board, i) {
            let axis = axis.vec();
            assert!(axis.x.abs() < 1e-6 && axis.y.abs() < 1e-6 && (axis.z.abs() - 1.0).abs() < 1e-6);
            cylinders.push((origin.x, radius));
        }
    }
    for (x, radius) in [(6.0, 2.0), (15.0, 2.0), (24.0, 2.0), (33.0, 0.2)] {
        let walls: Vec<_> = cylinders.iter().filter(|(cx, _)| (cx - x).abs() < 1e-6).collect();
        assert_eq!(walls.len(), 1, "hole at {x}: {cylinders:?}");
        assert!((walls[0].1 - radius).abs() < 1e-6);
    }
    assert_eq!(board.face_count(), 10, "six planar faces and four cylindrical walls");
    let expected = (40.0 * 30.0 - std::f64::consts::PI * (3.0 * 4.0 + 0.04)) * 1.6;
    assert!((volume(&mut s) - expected).abs() < expected * 1e-6);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn an_edge_cut_rounded_corner_has_a_cylindrical_wall() {
    let path = board_file("exact-rounded-corner", 1.6);
    std::fs::write(
        &path,
        r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 38 0) (layer "Edge.Cuts"))
      (gr_arc (start 38 0) (mid 39.414213562373095 0.585786437626905) (end 40 2) (layer "Edge.Cuts"))
      (gr_line (start 40 2) (end 40 30) (layer "Edge.Cuts"))
      (gr_line (start 40 30) (end 0 30) (layer "Edge.Cuts"))
      (gr_line (start 0 30) (end 0 0) (layer "Edge.Cuts")))"#,
    )
    .unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "copper": "none", "silkscreen": false}));
    let world = s.world_state().unwrap();
    let body = &world.bodies.iter().find(|b| b.name == "board").unwrap().body;
    let cylinders: Vec<_> = (0..body.face_count())
        .filter_map(|i| match solidcraft_kernel::face_surface(body, i) {
            Some(solidcraft_kernel::FaceSurface::Cylinder { radius, axis, .. }) => Some((radius, axis)),
            _ => None,
        })
        .collect();
    assert_eq!(cylinders.len(), 1);
    assert!((cylinders[0].0 - 2.0).abs() < 1e-6);
    assert!((cylinders[0].1.vec().z.abs() - 1.0).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn back_and_rotated_footprint_edge_arcs_keep_exact_wall_positions() {
    let path = board_file("footprint-edge-arcs", 1.6);
    // KiCad stores back-side children already mirrored. Rotation by 90 degrees
    // sends local (3, 0) to board (0, -3), before the Y-up conversion.
    std::fs::write(
        &path,
        r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts"))
      (footprint "back" (layer "B.Cu") (at 10 10)
        (fp_circle (center -3 0) (end -1 0) (layer "Edge.Cuts")))
      (footprint "back-arcs" (layer "B.Cu") (at 20 10)
        (fp_arc (start -5 0) (mid -3 -2) (end -1 0) (layer "Edge.Cuts"))
        (fp_arc (start -1 0) (mid -3 2) (end -5 0) (layer "Edge.Cuts")))
      (footprint "rotated" (layer "F.Cu") (at 30 10 90)
        (fp_arc (start 1 0) (mid 3 -2) (end 5 0) (layer "Edge.Cuts"))
        (fp_arc (start 5 0) (mid 3 2) (end 1 0) (layer "Edge.Cuts"))))"#,
    )
    .unwrap();
    let mut s = Session::default();
    let result = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "copper": "none", "silkscreen": false}));
    assert_eq!(result["board_solid"], json!(true), "{result}");
    let world = s.world_state().unwrap();
    let body = &world.bodies.iter().find(|b| b.name == "board").unwrap().body;
    let cylinders: Vec<_> = (0..body.face_count())
        .filter_map(|i| match solidcraft_kernel::face_surface(body, i) {
            Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) => Some((origin, radius)),
            _ => None,
        })
        .collect();
    // KiCad's Y points down; the importer flips it and moves the 30 mm board to start at y = 0, so y = 30 - y_kicad.
    for (x, y) in [(7.0, 20.0), (17.0, 20.0), (30.0, 23.0)] {
        assert!(cylinders.iter().any(|(p, r)| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6 && (r - 2.0).abs() < 1e-6), "{cylinders:?}");
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn exact_stackup_option_survives_link_updates_and_old_records_default_off() {
    let path = board_file("stackup-link", 2.0);
    let board = |d: f64| {
        format!(
            r#"(kicad_pcb (general (thickness 2))
        (setup (stackup (layer F.Cu (thickness 0.035))
          (layer "dielectric 1" (thickness {d})) (layer B.Cu (thickness 0.035))))
        (gr_rect (start 0 0) (end 10 10) (layer "Edge.Cuts")))"#
        )
    };
    std::fs::write(&path, board(1.11)).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "stackup": "exact", "components": false, "copper": "none", "silkscreen": false}));
    assert!((volume(&mut s) - 111.0).abs() < 0.01);
    let component = *s.doc.links.keys().next().unwrap();
    assert_eq!(s.doc.links[&component].importer.as_ref().unwrap().options["stackup"], "exact");
    std::fs::write(&path, board(1.5)).unwrap();
    run(&mut s, "component.update_links", json!({}));
    assert!((volume(&mut s) - 150.0).abs() < 0.01);
    s.doc_mut().links.get_mut(&component).unwrap().importer.as_mut().unwrap().options.as_object_mut().unwrap().remove("stackup");
    std::fs::write(&path, board(1.6)).unwrap();
    run(&mut s, "component.update_links", json!({}));
    assert!((volume(&mut s) - 200.0).abs() < 0.01);
    let error = s.execute("doc.open", &json!({"path": path.to_string_lossy(), "stackup": true})).unwrap_err();
    assert!(error.to_string().contains("stackup"));
}

#[test]
fn update_links_keeps_the_solder_mask_option_and_old_records_mean_none() {
    let path = board_file("live-link-solder-mask", 2.0);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "solder_mask": "mesh", "copper": "none", "silkscreen": false}));
    let component = *s.doc.links.keys().next().unwrap();
    assert_eq!(s.doc.links[&component].importer.as_ref().unwrap().options["solder_mask"], json!("mesh"));
    let masks = |session: &Session| session.model.state().bodies.iter().filter(|b| b.name.starts_with("Solder mask ")).count();
    assert_eq!(masks(&s), 2);
    rewrite_board(&path, 30.5);
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert_eq!(masks(&s), 2);
    // A 30.5×10 mm board, 2 mm substrate, plus two unbroken 0.01 mm coats.
    let expected = 305.0 * (2.0 + 2.0 * 0.01);
    let got = volume(&mut s);
    assert!((got - expected).abs() < 1e-6, "{got} vs {expected}");

    // Links saved before the new option have no key and keep the previous, mask-free result.
    let removed = s.doc_mut().links.get_mut(&component).unwrap().importer.as_mut().unwrap().options.as_object_mut().unwrap().remove("solder_mask");
    assert_eq!(removed, Some(json!("mesh")));
    rewrite_board(&path, 31.0);
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
    assert_eq!(masks(&s), 0);
    assert!((volume(&mut s) - 620.0).abs() < 1e-6);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn invalid_solder_mask_options_leave_the_design_unchanged() {
    let path = board_file("bad-solder-mask", 2.0);
    for value in [json!("overlay"), json!(true), json!(42)] {
        let mut s = Session::default();
        let error = s.execute("doc.open", &json!({"path": path.to_string_lossy(), "solder_mask": value})).unwrap_err();
        assert!(format!("{error}").contains("solder_mask"), "{error}");
        assert!(s.doc.features.is_empty());
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn exact_step_components_and_update_links_keep_two_occurrences_and_colours() {
    use solidcraft_kernel::api::record::Vec3;
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 2.0, 1.0)).unwrap().with_paint(Some(solidcraft_kernel::Paint {
        opacity: 1.0,
        faces: vec![solidcraft_kernel::FacePaint { face: 0, color: [0.0, 0.0, 1.0], opacity: 1.0, name: None }],
        name: None,
        layer: None,
    }));
    let step = solidcraft_kernel::step_export_bodies(
        &[solidcraft_kernel::ExportBody { name: "box".into(), body: &body, color: Some([1.0, 0.0, 0.0]) }],
        &Default::default(),
    )
    .unwrap();
    let path = board_with_model_files("exact-components", "part.step", &[("part.step", step.into_bytes())]);
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts"))
      (footprint "part" (layer "F.Cu") (at 5 5 90) (property "Reference" "U1")
        (model "part.step" (offset (xyz 1 2 3)) (rotate (xyz 0 0 90))))
      (footprint "part" (layer "B.Cu") (at 15 10 90) (property "Reference" "U2")
        (model "part.step" (offset (xyz 1 2 3)) (rotate (xyz 0 0 90)))))"#;
    std::fs::write(&path, source).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "component_bodies": "solid", "copper": "none", "silkscreen": false}));
    let check = |s: &Session| {
        let component = s.doc.components.iter().find(|c| c.name == "part").unwrap().id;
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == component).count(), 2);
        let state = s.model.state();
        let bodies: Vec<_> = state.bodies.iter().filter(|b| s.doc.body_component(&b.name, b.feature) == component).collect();
        assert_eq!(bodies.len(), 1);
        let body = &bodies[0].body;
        assert!(!body.is_mesh());
        // Whole 4 × 2 × 1 mm box: 8 mm³, with blue face paint on the same body.
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 8.0).abs() < 1e-6);
        assert!(body.paint().unwrap().faces.iter().any(|f| f.color == [0.0, 0.0, 1.0]));
        let options = &s.doc.links.values().next().unwrap().importer.as_ref().unwrap().options;
        assert_eq!(options["component_bodies"], json!("solid"));
    };
    check(&s);
    let before: Vec<_> = s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect();
    std::fs::write(&path, source.replace("(at 15 10 90)", "(at 16 10 90)")).unwrap();
    let reply = run(&mut s, "component.update_links", json!({}));
    assert_eq!(reply["updated"].as_array().unwrap().len(), 1);
    check(&s);
    run(&mut s, "edit.undo", json!({}));
    check(&s);
    assert_eq!(s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect::<Vec<_>>(), before);
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    // A legacy link has no representation choice: Update Links must use meshes.
    let component = *s.doc.links.keys().next().unwrap();
    s.doc_mut().links.get_mut(&component).unwrap().importer.as_mut().unwrap().options.as_object_mut().unwrap().remove("component_bodies");
    std::fs::write(&path, source.replace("(at 15 10 90)", "(at 17 10 90)")).unwrap();
    run(&mut s, "component.update_links", json!({}));
    let model_components: Vec<_> = s.doc.components.iter().filter(|c| c.id != component && c.parent == component).map(|c| c.id).collect();
    assert!(!model_components.is_empty());
    let state = s.model.state();
    let meshes: Vec<_> = state.bodies.iter().filter(|b| model_components.contains(&s.doc.body_component(&b.name, b.feature))).collect();
    assert!(!meshes.is_empty());
    assert!(meshes.iter().all(|b| b.body.is_mesh()));
}
