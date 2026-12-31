use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_engine::generator::Package;
use solidcraft_engine::generator::installed::Installed;

use super::*;
use crate::Services;
use crate::dialogs::{Dialog, apply_commands};
use crate::test_support::run_all;

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A small generator package in a folder of its own: a plate whose `length` the code gives.
fn example() -> (TestDir, Installed) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("solidcraft-generator-dialog-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut part = solidcraft_engine_app::session();
    part.execute("parameters.add", &json!({"name": "length", "expression": "40 mm"})).unwrap();
    part.execute("solid.box", &json!({"length": "length", "width": 7, "height": 3, "body_name": "Nut"})).unwrap();
    part.execute("file.save", &json!({"path": dir.join("tnut.sc")})).unwrap();
    std::fs::write(
        dir.join("generator.toml"),
        "format = \"solidcraft-generator/2\"\nid = \"metric-t-nut\"\nname = \"Metric T-nut\"\nmodel = \"tnut.sc\"\n\
         [parameters]\nlength = { type = \"int\", min = 20, max = 100, step = 10, unit = \"mm\" }\n\
         [[template]]\npattern = \"TN-{length}\"\n",
    )
    .unwrap();
    let package = Arc::new(Package::load(&dir).unwrap());
    (TestDir(dir.clone()), Installed { path: dir, package })
}

/// The dialog as the Insert tab opens it, with the example package installed.
fn opened() -> (TestDir, SolveApp, Dialog) {
    let (dir, installed) = example();
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.start("generator.insert");
    let mut d = app.dialog.clone().expect("the dialog opens");
    let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
    g.packages = Some(vec![installed]);
    (dir, app, d)
}

fn set_code(d: &mut Dialog, code: &str) {
    let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
    g.code = code.into();
}

#[test]
fn insert_opens_the_ordering_code_dialog_with_no_selection_needed() {
    let (_dir, _, d) = opened();
    assert!(d.inputs.is_empty());
    assert!(!d.previews(), "building a part is not a live preview");
}

#[test]
fn a_code_the_package_accepts_inserts_the_part_through_the_command() {
    let (_dir, mut app, mut d) = opened();
    set_code(&mut d, " TN-40 ");
    let commands = apply_commands(&app, &d).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "generator.insert");
    assert_eq!(commands[0].1["code"], "TN-40");
    run_all(&mut app, commands);
    let state = app.session.model.state();
    assert_eq!(state.bodies.len(), 1);
}

#[test]
fn a_refused_or_empty_code_gives_the_generators_reason_and_changes_nothing() {
    let (_dir, app, mut d) = opened();
    for (code, words) in [("TN-45", "ordering code"), ("XX-40", "ordering code"), ("", "")] {
        set_code(&mut d, code);
        let e = apply_commands(&app, &d).unwrap_err();
        assert!(e.contains(words), "{code}: {e}");
    }
    assert!(app.session.model.state().bodies.is_empty());
}

#[test]
fn hostile_codes_never_panic_the_dialog() {
    let (_dir, app, mut d) = opened();
    let big = "9".repeat(100_000);
    for code in ["\0", "TN-40\u{202e}", big.as_str(), "${1/0}", "TN-\u{1F600}", "   "] {
        set_code(&mut d, code);
        assert!(apply_commands(&app, &d).is_err(), "{code:?}");
    }
}

#[test]
fn with_no_package_installed_there_is_nothing_to_insert() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.start("generator.insert");
    let mut d = app.dialog.clone().unwrap();
    let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
    g.packages = Some(Vec::new());
    g.code = "TN-40".into();
    assert!(apply_commands(&app, &d).is_err());
}

/// #45612: with no generator installed, OK asked to choose one first and offered to report it. It
/// says that none is installed, as guidance with nothing to report.
#[test]
fn ok_with_no_generator_installed_says_so_and_offers_nothing_to_report() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("generator.insert");
    let Some(Kind::Generator(g)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("wrong dialog") };
    // Whatever this computer has installed.
    g.packages = Some(Vec::new());
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert_eq!(error.as_deref(), Some("No part generators are installed."));
    let shown: Vec<&str> = h.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text()) } else { None }).collect();
    assert!(shown.contains(&"No part generators are installed."), "{shown:?}");
    assert!(shown.iter().any(|t| t.contains("from the Parts Library")), "how to get one: {shown:?}");
    assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "nothing went wrong that could be reported");
}

/// #45612: a browser has no folder to keep generators in, so the hint names the desktop app there
/// and not a folder with an empty name.
#[test]
fn where_generators_come_from_is_the_desktop_app_in_a_browser() {
    let app = SolveApp::new(Session::default(), Services::default());
    assert_eq!(where_from(&app, true), "Part generators need the desktop app.");
    assert!(where_from(&app, false).contains("Parts Library"));
}

#[test]
fn changing_package_refreshes_the_resolution_in_the_selection_frame() {
    solidcraft_ui_registry::isolated(|| {
        let (_dir, app, mut d) = opened();
        let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
        let first = g.packages.as_ref().unwrap()[0].clone();
        let mut second = Package::load(&first.path).unwrap();
        second.name = "Second generator".into();
        second.description = "Distinct package".into();
        // A different literal makes a stale successful reading observable.
        second.templates[0].template = solidcraft_engine::generator::code_template::Template::parse("OTHER-{length}", &second.declared).unwrap();
        g.packages.as_mut().unwrap().push(Installed { path: first.path, package: Arc::new(second) });
        g.code = "TN-40".into();
        let ctx = egui::Context::default();
        let mut frame = |events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                rows(&app, ui, g);
            })
            .textures_delta
            .clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let label = tr!(app, "ui.generator.generator");
        let trigger = solidcraft_ui_registry::handle_at(&format!("dialog:{label}")).unwrap();
        let click = |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ]
        };
        frame(click(trigger));
        frame(Vec::new());
        let option = solidcraft_ui_registry::handle_at(&format!("dialog:{label}:Second generator")).unwrap();
        frame(click(option));
        assert_eq!(g.package, 1);
        assert!(g.reading.as_ref().unwrap().2.is_err());
    });
}

#[test]
fn installed_library_generators_are_available_without_restart() {
    use solidcraft_engine::generator::installed;
    use std::io::Write;
    // Environment changes belong to a child process, never to parallel tests.
    const CHILD: &str = "SOLIDCRAFT_LIBRARY_GENERATOR_TEST";
    if std::env::var_os(CHILD).is_none() {
        let sandbox = std::env::temp_dir().join(format!("solidcraft-library-generator-{}", std::process::id()));
        std::fs::create_dir_all(&sandbox).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["installed_library_generators_are_available_without_restart", "--nocapture"])
            .env(CHILD, "1")
            .env("XDG_DATA_HOME", &sandbox)
            .env("HOME", &sandbox)
            .env("LOCALAPPDATA", &sandbox)
            .env("SOLIDCRAFT_GENERATORS_DIR", sandbox.join("generators"))
            .status()
            .unwrap();
        let _ = std::fs::remove_dir_all(sandbox);
        assert!(status.success());
        return;
    }
    let (fixture, _) = example();
    let root = crate::workshop::library::root().unwrap();
    let zip_path = fixture.0.join("library.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    for name in ["generator.toml", "tnut.sc"] {
        zip.start_file(
            format!("Catalog parts/Generators/metric-t-nut/{}", if name == "tnut.sc" { "metric-t-nut.sc" } else { name }),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        let bytes = std::fs::read(fixture.0.join(name)).unwrap();
        let bytes =
            if name == "generator.toml" { String::from_utf8(bytes).unwrap().replace("tnut.sc", "metric-t-nut.sc").into_bytes() } else { bytes };
        zip.write_all(&bytes).unwrap();
    }
    for (name, contents) in [
        ("Catalog parts/library.toml", "folder = \"Catalog parts/\""),
        ("Catalog parts/Generators/metric-t-nut/generator.rhai", "// optional sandboxed script"),
        ("Catalog parts/Generators/metric-t-nut/tables/sizes.csv", "size\n40\n"),
        ("Catalog parts/Generators/metric-t-nut/PROVENANCE.md", "Synthetic test data"),
        ("Catalog parts/Generators/metric-t-nut/provenance/data/source.csv", "size\n40\n"),
        ("Catalog parts/Test vendor/static.sc", "synthetic static part"),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(contents.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let mut session = solidcraft_engine_app::session();
    assert_eq!(session.execute("generator.list", &json!({})).unwrap()["generators"], json!([]));
    let before = installed::fingerprint();
    crate::workshop::library::install(&zip_path, &root, "test.parts", "1.0.0").unwrap();
    assert_ne!(before, installed::fingerprint());
    let listing = session.execute("generator.list", &json!({})).unwrap();
    assert_eq!(listing["generators"][0]["id"], "metric-t-nut");
    assert_eq!(listing["generators"][0]["library"], "test.parts");
    // Prefix lookup must discover the library package without an explicit generator id.
    assert_eq!(installed::find_by_code(None, "TN-40").unwrap().id, "metric-t-nut");
    assert_eq!(installed::find_by_code(installed::dir().as_deref(), "TN-40").unwrap().id, "metric-t-nut");
    // A standalone package comes first, so selecting the library cannot pass by default.
    let unrelated = installed::dir().unwrap().join("unrelated");
    std::fs::create_dir_all(&unrelated).unwrap();
    std::fs::copy(fixture.0.join("tnut.sc"), unrelated.join("tnut.sc")).unwrap();
    let manifest = std::fs::read_to_string(fixture.0.join("generator.toml")).unwrap();
    std::fs::write(unrelated.join("generator.toml"), manifest.replace("metric-t-nut", "unrelated").replace("TN-", "OTHER-")).unwrap();
    // Draw the real dialog with discovery enabled, then type the library's ordering code.
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.start("generator.insert");
    let mut d = app.dialog.clone().unwrap();
    let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
    let ctx = egui::Context::default();
    let frame = |g: &mut Gen| {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            rows(&app, ui, g);
        })
        .textures_delta
        .clear();
    };
    frame(g);
    assert_eq!(g.package, 0);
    g.code = "TN-40".into();
    frame(g);
    assert_eq!(g.package, 1, "standalone packages precede libraries");
    let selected = &g.packages.as_ref().unwrap()[g.package];
    assert_eq!(selected.package.id, "metric-t-nut");
    assert!(selected.path.starts_with(&root));
    assert!(g.reading.as_ref().unwrap().2.is_ok());
    assert_eq!(commands(&app, g).unwrap()[0].1["code"], "TN-40");
    std::fs::remove_dir_all(unrelated).unwrap();
    session.execute("generator.insert", &json!({"generator": "metric-t-nut", "code": "TN-40"})).unwrap();
    assert_eq!(session.model.state().bodies.len(), 1);
    // The override still supplies standalone packages, which win a duplicate id.
    let standalone = installed::dir().unwrap().join("metric-t-nut");
    std::fs::create_dir_all(&standalone).unwrap();
    for name in ["generator.toml", "tnut.sc"] {
        std::fs::copy(fixture.0.join(name), standalone.join(name)).unwrap();
    }
    assert_eq!(installed::locate("metric-t-nut").unwrap(), standalone);
    assert_eq!(session.execute("generator.list", &json!({})).unwrap()["generators"].as_array().unwrap().len(), 1);
    std::fs::remove_dir_all(standalone).unwrap();
    let old = installed::locate("metric-t-nut").unwrap();
    crate::workshop::library::install(&zip_path, &root, "test.parts", "2.0.0").unwrap();
    assert_ne!(old, installed::locate("metric-t-nut").unwrap());
    std::fs::remove_dir_all(root.join("test.parts")).unwrap();
    assert_eq!(session.execute("generator.list", &json!({})).unwrap()["generators"], json!([]));
    assert!(session.execute("generator.insert", &json!({"generator": "metric-t-nut", "code": "TN-40"})).is_err());
    drop(fixture);
}

#[test]
fn typing_a_code_chooses_matching_generator_and_filters_multiple_matches() {
    solidcraft_ui_registry::isolated(|| {
        let (_dir, app, mut d) = opened();
        let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
        let first = g.packages.as_ref().unwrap()[0].clone();
        let mut mgn = Package::load(&first.path).unwrap();
        mgn.id = "hiwin-mgn".into();
        mgn.name = "HIWIN MGN".into();
        mgn.templates[0].template = solidcraft_engine::generator::code_template::Template::parse("MGN12R{length}", &mgn.declared).unwrap();
        g.packages.as_mut().unwrap().push(Installed { path: first.path.clone(), package: Arc::new(mgn) });

        let ctx = egui::Context::default();
        let frame = |g: &mut Gen, events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                rows(&app, ui, g);
            })
            .textures_delta
            .clear();
        };

        // Typing a code for the second generator auto-selects it and resolves cleanly.
        g.code = "MGN12R60".into();
        frame(g, Vec::new());
        assert_eq!(g.package, 1);
        assert!(g.reading.as_ref().unwrap().2.is_ok());

        // A code matching no installed generator is refused naming the code.
        g.code = "ZZ-999".into();
        frame(g, Vec::new());
        let no_match = commands(&app, g).unwrap_err();
        assert!(no_match.contains("ZZ-999"), "{no_match}");

        // When several installed packages share a prefix, the picker lists only those matches.
        let mut second_tn = Package::load(&first.path).unwrap();
        second_tn.id = "alt-t-nut".into();
        second_tn.name = "Alt T-nut".into();
        g.packages.as_mut().unwrap().push(Installed { path: first.path, package: Arc::new(second_tn) });
        g.code = "TN-40".into();
        frame(g, Vec::new());
        frame(g, Vec::new());
        let label = tr!(app, "ui.generator.generator");
        let trigger = solidcraft_ui_registry::handle_at(&format!("dialog:{label}")).unwrap();
        let click = |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ]
        };
        frame(g, click(trigger));
        frame(g, Vec::new());
        assert!(solidcraft_ui_registry::handle_at(&format!("dialog:{label}:Metric T-nut")).is_some());
        assert!(solidcraft_ui_registry::handle_at(&format!("dialog:{label}:Alt T-nut")).is_some());
        assert!(solidcraft_ui_registry::handle_at(&format!("dialog:{label}:HIWIN MGN")).is_none());
    });
}

/// The part-generators library holds generators whose codes begin with free text and whose script
/// says which codes they make. Typing another generator's code picks that generator, also while the
/// code is half typed, and a code the script makes picks the free-text one.
#[test]
fn a_generator_that_reads_any_text_does_not_take_another_ones_code() {
    use solidcraft_engine::generator::installed;
    let (free, _) = example();
    std::fs::write(
        free.0.join("generator.toml"),
        "format = \"solidcraft-generator/2\"\nid = \"any-text\"\nname = \"Any text\"\nmodel = \"tnut.sc\"\n\
         [parameters]\npart_type = { type = \"text\", min = 1, max = 20, escape = \"[A-Za-z0-9-]\" }\nlength = { type = \"int\", min = 20, max = 100, unit = \"mm\" }\n\
         [[template]]\npattern = \"{part_type}\"\n",
    )
    .unwrap();
    std::fs::write(
        free.0.join("generator.rhai"),
        "fn resolve(fields) {\n    if fields.part_type != \"NUT7\" { refuse(\"invalid\", \"not a NUT7 ordering code\"); }\n    #{ parameters: #{ length: 70 } }\n}\n",
    )
    .unwrap();
    let any = Installed { path: free.0.clone(), package: Arc::new(Package::load(&free.0).unwrap()) };
    let (_dir, app, mut d) = opened();
    let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
    // The free-text generator comes first, so picking the other cannot pass by default.
    g.packages.as_mut().unwrap().insert(0, any);
    let packages = g.packages.clone().unwrap();
    for (code, wanted) in [("TN-40", vec![1]), ("TN-4", vec![1]), ("NUT7", vec![0])] {
        assert_eq!(installed::matching_indices(&packages, code), wanted, "{code}");
    }
    let ctx = egui::Context::default();
    for (code, wanted) in [("TN-40", 1), ("NUT7", 0), ("TN-40", 1)] {
        g.code = code.into();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            rows(&app, ui, g);
        })
        .textures_delta
        .clear();
        assert_eq!(g.package, wanted, "{code}");
        assert!(g.reading.as_ref().unwrap().2.is_ok(), "{code}");
    }
}

/// An open dialog walks the installed folders for changes at most once a second, not every
/// frame: within the second it keeps what it read, and after it the walk runs again.
#[test]
fn the_installed_folders_are_walked_at_most_once_a_second() {
    solidcraft_ui_registry::isolated(|| {
        let (_dir, app, mut d) = opened();
        let Kind::Generator(g) = &mut d.kind else { panic!("wrong dialog") };
        let ctx = egui::Context::default();
        let frame = |g: &mut Gen| {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                rows(&app, ui, g);
            })
            .textures_delta
            .clear();
        };
        let unwalked = vec![(PathBuf::from("not walked"), None)];
        g.fingerprint = Some(unwalked.clone());
        g.checked = Some(web_time::Instant::now());
        frame(g);
        assert_eq!(g.fingerprint.as_ref(), Some(&unwalked), "walked again within the second");
        g.checked = web_time::Instant::now().checked_sub(FINGERPRINT_EVERY);
        frame(g);
        assert_ne!(g.fingerprint.as_ref(), Some(&unwalked), "not walked after the second");
    });
}
