//! Headless integration tests of the real desktop and embedded source path.
//! Supply a fixture in a writable scratch folder. Set SOLIDCRAFT_TEST_V2 to run
//! the numeric and read-only assembly regressions against the same desktop binary.
//! Unset SOLIDCRAFT_TSX_PANEL with refs-contract.tsx to test native saves without the panel.
//! Use --starter with a new scratch directory to exercise Home without the external reader.

mod numeric;
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    solid_code::{self, hinge},
};
use solidcraft_ui_egui::{SolveApp, build_solid_code};
use std::{
    fs,
    path::{Path, PathBuf},
};

use solidcraft_engine::panels::{InstanceId, LogicalRect, Zone};
use solidcraft_ui_egui::panel_runtime::{HostControlTarget, HostDropTargetId, HostPointerTarget, host_drop_targets};

fn center(rect: LogicalRect) -> egui::Pos2 {
    egui::pos2(rect.origin.x + rect.size.width * 0.5, rect.origin.y + rect.size.height * 0.5)
}

fn code_id() -> InstanceId {
    InstanceId::new("code").unwrap()
}

fn code_header(app: &SolveApp) -> egui::Pos2 {
    let frame = app.universal_panel_frame().unwrap();
    let target = HostPointerTarget::Header { instance: code_id() };
    center(frame.controls.iter().find(|c| c.target == HostControlTarget::Pointer(target.clone())).expect("shared Code drag handle").bounds)
}

fn zone(app: &SolveApp) -> Zone {
    app.panel_runtime().unwrap().layout().layout().containing(&code_id()).unwrap().location.zone()
}

fn dock_target(app: &SolveApp, zone: Zone) -> egui::Pos2 {
    let frame = app.universal_panel_frame().unwrap();
    let targets = host_drop_targets(app.panel_runtime().unwrap().layout(), &frame.layout, &code_id()).unwrap();
    center(targets.iter().rev().find(|target| target.id == HostDropTargetId::Dock { zone, before: None }).expect("host dock band").bounds)
}

type Check<T = ()> = Result<T, String>;

fn checked(path: &Path, expected: &str) -> Check<Session> {
    let mut session = Session::default();
    session.execute("doc.open", &json!({"path":path})).map_err(|e| e.to_string())?;
    if let Some(error) = session.model.results.iter().find_map(|r| r.error.as_ref()) {
        return Err(error.clone());
    }
    assert_eq!(solid_code::verified(&session.doc)?, expected);
    assert_eq!(session.model.recomputed, 0);
    Ok(session)
}
fn model(s: &Session) -> Value {
    serde_json::to_value(&*s.doc).unwrap()
}
fn text(app: &SolveApp) -> Check<String> {
    Ok(solid_code::verified(&app.session.doc)?.to_owned())
}
fn save(app: &mut SolveApp, folder: &Path, name: &str, source: &str) -> Check<Session> {
    let path = folder.join(format!("{name}.sc"));
    app.session.execute("file.save_as", &json!({"path":path})).map_err(|e| e.to_string())?;
    let reopened = checked(&path, source)?;
    println!("Saved and reopened {name}.sc with zero recomputed features.");
    Ok(reopened)
}

struct Host {
    ctx: egui::Context,
    app: SolveApp,
    labels: Vec<(String, egui::Pos2)>,
}
impl Host {
    fn frame(&mut self, events: Vec<egui::Event>) {
        fn visit(shape: &egui::Shape, labels: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| visit(s, labels)),
                egui::Shape::Text(t) => labels.push((t.galley.text().to_owned(), t.pos + t.galley.rect.size() * 0.5)),
                _ => (),
            }
        }
        let raw = egui::RawInput {
            events,
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1700., 1200.))),
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(raw, |ui| {
            self.app.logic(ui.ctx());
            self.app.ui(ui)
        });
        output.textures_delta.clear();
        self.labels.clear();
        for clipped in output.shapes {
            visit(&clipped.shape, &mut self.labels)
        }
    }
    fn settle(&mut self) {
        for _ in 0..12 {
            self.frame(vec![])
        }
    }
    fn drag(&mut self, from: egui::Pos2, to: egui::Pos2) {
        let down = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(vec![egui::Event::PointerMoved(from)]);
        self.frame(vec![down(from, true)]);
        self.frame(vec![egui::Event::PointerMoved(from + (to - from) * 0.5)]);
        self.frame(vec![egui::Event::PointerMoved(to)]);
        self.frame(vec![down(to, false)]);
        self.frame(vec![egui::Event::PointerGone]);
        self.settle();
    }
    fn click(&mut self, label: &str) -> Check {
        for _ in 0..3 {
            self.frame(vec![])
        }
        let pos = self.labels.iter().find_map(|(s, p)| (s == label).then_some(*p)).ok_or_else(|| {
            format!(
                "Missing {label}, controls {:?}",
                self.labels.iter().filter(|(s, _)| s.contains('·') || s.contains("Code") || s.contains("frame")).collect::<Vec<_>>()
            )
        })?;
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
        if label == "{}" || label == "New code-based design" {
            self.settle();
        } else {
            self.frame(vec![]);
        }
        println!("Activated {label}");
        Ok(())
    }
    fn command(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
        }
        self.frame(vec![]);
    }
    fn menu(&mut self, label: &str) -> Check {
        for _ in 0..4 {
            self.frame(vec![]);
        }
        let p = self.labels.iter().find(|(s, _)| s.contains("default model")).ok_or("no source")?.1;
        let pos = egui::pos2(p.x, p.y.min(370.).max(100.));
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() },
            ]);
        }
        for _ in 0..4 {
            self.frame(vec![]);
        }
        self.click(label)
    }
    fn change(&mut self, label: &str, expected: &str) -> Check {
        let before = text(&self.app)?;
        let steps = self.app.session.undo.len();
        self.menu(label)?;
        assert_eq!(text(&self.app)?, before);
        assert!(self.labels.iter().any(|(s, _)| s == expected));
        self.menu("Apply to design")?;
        if text(&self.app)? != expected {
            return Err(format!(
                "Unexpected state after Apply: {:?}",
                self.labels.iter().filter(|(s, _)| s.len() > 24 && s.len() < 220).collect::<Vec<_>>()
            ));
        }
        assert_eq!(self.app.session.undo.len(), steps + 1);
        self.menu("Undo design")?;
        assert_eq!(text(&self.app)?, before);
        self.menu("Redo design")?;
        assert_eq!(text(&self.app)?, expected);
        Ok(())
    }
}
fn panel_off(mut session: Session, folder: &Path, initial: &str, index: &hinge::Index) -> Check {
    let original = session.doc.container_generator.clone();
    let edited = index.angle_edit(initial, 60.).ok_or("fixture needs an editable joint angle")?;
    let (command, args) = solid_code::command(&session.doc, &edited)?;
    session.execute(command, &args).map_err(|e| e.to_string())?;
    assert_eq!(solid_code::verified(&session.doc)?, edited);
    for (command, wanted) in [("edit.undo", initial), ("edit.redo", edited.as_str())] {
        session.execute(command, &json!({})).map_err(|e| e.to_string())?;
        assert_eq!(solid_code::verified(&session.doc)?, wanted);
    }
    let saved = folder.join("native.sc");
    session.execute("file.save_as", &json!({"path":saved})).map_err(|e| e.to_string())?;
    let mut reopened = checked(&saved, &edited)?;
    let bytes = fs::read(&saved).map_err(|e| e.to_string())?;
    let loose = folder.join("native.json");
    let json_save = json!({"path":loose, "format":"json"});
    let error = reopened.execute("file.save_as", &json_save).unwrap_err().to_string();
    assert!(error.contains("code-based") && !loose.exists(), "{error}");
    // Simulate a stale native document from an earlier build. The last good
    // container must survive even an explicit overwrite.
    reopened.doc_mut().container_generator = original;
    let error = reopened.execute("file.save_as", &json!({"path":saved,"overwrite":true})).unwrap_err().to_string();
    assert!(error.contains("Code"), "{error}");
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    let mut plain = Session::default();
    plain.execute("file.save_as", &json_save).map_err(|e| e.to_string())?;
    assert!(serde_json::from_slice::<Value>(&fs::read(loose).unwrap()).is_ok());
    println!("Panel off: native edit, undo/redo, reopen, JSON refusal, stale overwrite refusal and ordinary JSON save passed.");
    Ok(())
}

fn starter(folder: &Path) -> Check {
    fs::create_dir(folder).map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    solidcraft_look::install(&ctx);
    let mut host = Host { ctx, app: SolveApp::new(Session::default(), Default::default()), labels: Vec::new() };
    host.frame(vec![]);
    assert!(!host.labels.iter().any(|(s, _)| s == "{}"));
    host.app.home.open = true;
    host.click("Experiments")?;
    host.click("New code-based design")?;
    let initial = text(&host.app)?;
    assert_eq!(host.app.session.doc.features.len(), 3);
    assert_eq!(host.app.session.doc.params.len(), 3);
    assert!(host.app.session.undo.is_empty());
    assert!(host.app.session.is_dirty());
    host.frame(vec![]);
    assert!(host.labels.iter().any(|(s, _)| s == "{}"));
    assert!(host.labels.iter().any(|(s, _)| s == &initial));
    assert!(!host.labels.iter().any(|(s, _)| s.contains("JSON") || s == "pitch mm"));
    assert!(!host.labels.iter().any(|(s, _)| matches!(s.as_str(), "Apply to design" | "Find" | "Replace" | "Close" | "TSX 1:1")));
    assert_eq!(zone(&host.app), Zone::Right);
    let buttons = host.labels.iter().filter(|(s, _)| s == "{}").collect::<Vec<_>>();
    assert_eq!(buttons.len(), 1);
    assert!(buttons[0].1.y < 34., "editor toggle belongs in the app bar");
    host.click("{}")?;
    assert!(!host.labels.iter().any(|(s, _)| s == &initial));
    host.click("{}")?;
    assert!(host.labels.iter().any(|(s, _)| s == &initial));
    host.app.run("parameters.change", json!({"name":"pitch","expression":"18 mm"}))?;
    let pitch = initial.replace("default: 24", "default: 18");
    assert_eq!(text(&host.app)?, pitch);
    host.app.run("timeline.edit", json!({"feature":2,"set":{"diameter":"9"}}))?;
    let changed = pitch.replace("d={5.5}", "d={9}");
    assert_eq!(text(&host.app)?, changed);
    let draft = changed.replace("default: 8", "default: 12");
    host.frame(vec![]);
    let id = egui::Id::unique(("solid-code-buffer", host.app.session.uid, 2u64));
    for key in [egui::Key::F, egui::Key::H] {
        host.ctx.memory_mut(|m| m.request_focus(id));
        host.command(key);
        assert!(host.labels.iter().any(|(s, _)| s == "Close"), "transient search menu");
        for pressed in [true, false] {
            host.frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(!host.labels.iter().any(|(s, _)| s == "Close"));
    }
    let mut state = egui::TextEdit::load_state(&host.ctx, id).ok_or("missing starter editor")?;
    let offset = changed.find("default: 8").unwrap() + "default: ".len();
    let start = changed[..offset].chars().count();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(start), egui::text::CCursor::new(start + 1))));
    egui::TextEdit::store_state(&host.ctx, id, state);
    host.ctx.memory_mut(|m| m.request_focus(id));
    host.frame(vec![egui::Event::Paste("12".into())]);
    assert_eq!(text(&host.app)?, changed);
    host.click("{}")?;
    assert!(!host.labels.iter().any(|(s, _)| s == &draft));
    solidcraft_ui_egui::documents::request_quit(&mut host.app);
    host.frame(vec![]);
    assert!(!host.app.ready_to_quit());
    assert!(host.labels.iter().any(|(s, _)| s == &draft));
    host.ctx.memory_mut(|m| m.request_focus(id));
    host.command(egui::Key::Enter);
    assert_eq!(text(&host.app)?, draft);
    host.app.run("edit.undo", json!({}))?;
    assert_eq!(text(&host.app)?, changed);
    host.app.run("edit.redo", json!({}))?;
    assert_eq!(text(&host.app)?, draft);
    let reopened = save(&mut host.app, folder, "plate", &draft)?;
    host.settle();
    // The editor follows the active document without changing the ordinary tab.
    solidcraft_ui_egui::documents::switch(&mut host.app, 0);
    host.settle();
    assert!(!host.labels.iter().any(|(s, _)| s == "{}" || s == &draft));
    solidcraft_ui_egui::documents::switch(&mut host.app, 1);
    host.settle();
    assert!(host.labels.iter().any(|(s, _)| s == &draft));
    for collapsed in [true, false] {
        let frame = host.app.universal_panel_frame().unwrap();
        let toggle = frame
            .controls
            .iter()
            .find(|control| control.target == HostControlTarget::Pointer(HostPointerTarget::Collapse { instance: code_id() }))
            .unwrap();
        let pos = center(toggle.bounds);
        host.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            host.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        host.settle();
        assert_eq!(host.app.panel_runtime().unwrap().layout().layout().containing(&code_id()).unwrap().collapsed, collapsed);
    }
    let grab = code_header(&host.app);
    host.drag(grab, egui::pos2(700., 460.));
    assert_eq!(zone(&host.app), Zone::Floating);
    let float_rect = |app: &SolveApp| app.universal_panel_frame().unwrap().layout.sections.iter().find(|s| s.instance == code_id()).unwrap().outer;
    let floating = float_rect(&host.app);
    let corner = egui::pos2(floating.origin.x + floating.size.width - 2., floating.origin.y + floating.size.height - 2.);
    host.drag(corner, corner + egui::vec2(35., 20.));
    assert_ne!(floating.size, float_rect(&host.app).size);
    let before = host.app.panel_runtime().unwrap().layout().layout().containing(&code_id()).unwrap().clone();
    let settings = host.app.prefs();
    let ctx = egui::Context::default();
    solidcraft_look::install(&ctx);
    let mut second = Host { ctx, app: SolveApp::new(reopened, Default::default()), labels: Vec::new() };
    second.app.load_prefs(&settings);
    second.settle();
    if !second.labels.iter().any(|(s, _)| s == &draft) {
        second.click("{}")?;
    }
    let restored = second.app.panel_runtime().unwrap().layout().layout().containing(&code_id()).unwrap();
    assert_eq!((&restored.location, restored.size), (&before.location, before.size));
    let grab = code_header(&second.app);
    let target = dock_target(&second.app, Zone::Left);
    second.drag(grab, target);
    assert_eq!(zone(&second.app), Zone::Left);
    assert!(second.labels.iter().any(|(s, _)| s == &draft));
    assert_eq!(text(&second.app)?, draft);
    println!("Code collapsed, floated by dragging, resized, restored its placement from preferences and docked left.");
    println!("Home, native parameters, timeline, code edit, undo, redo and reopen passed.");
    Ok(())
}

fn run() -> Check {
    let plugins = std::env::temp_dir().join(format!("tsx-check-plugins-{}", std::process::id()));
    solidcraft_engine::plugin::configure_process_plugins(Some(plugins), false).map_err(|e| e.to_string())?;
    solidcraft_engine_app::install();
    solidcraft_engine::io::set_source_commit(solidcraft_cli::COMMIT);
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_cli::install_kernel();
    solidcraft_look::install_tables();
    let source = std::env::args_os().nth(1).map(PathBuf::from).ok_or("supply a fixture")?;
    if source == Path::new("--starter") {
        return starter(&PathBuf::from(std::env::args_os().nth(2).ok_or("supply a fresh scratch path")?));
    }
    let reader = std::env::var_os("SOLIDCRAFT_TSX_RUNTIME").map(PathBuf::from).ok_or("missing reader")?;
    let initial = fs::read_to_string(&source).map_err(|e| e.to_string())?;
    let index = hinge::Index::parse(&initial).ok_or("fixture was not indexed")?;
    let file = build_solid_code(source.clone(), &reader).map_err(|e| e.to_string())?;
    println!("Built {}", file.display());
    let folder = file.parent().unwrap();
    let session = checked(&file, &initial)?;
    if std::env::var_os("SOLIDCRAFT_TSX_PANEL").is_none() {
        return panel_off(session, folder, &initial, &index);
    }
    let original = model(&session);
    let ctx = egui::Context::default();
    solidcraft_look::install(&ctx);
    let mut host = Host { ctx, app: SolveApp::new(session, Default::default()), labels: Vec::new() };
    host.settle();
    assert!(host.labels.iter().any(|(s, _)| s == "{}"), "Code toolbar button");
    assert!(host.labels.iter().any(|(s, _)| s == &initial));
    println!(
        "Indexed {} with {}.{} and {}.{}",
        index.joint, index.ends[0].occurrence, index.ends[0].port, index.ends[1].occurrence, index.ends[1].port
    );
    let mut current = initial.clone();
    let mut label = "moved";
    if index.ends[0].descriptor.frames.len() > 1 {
        let target = index.ends[0].descriptor.frames.keys().find(|k| **k != index.ends[0].port).unwrap();
        let changed = index.edit(&initial, 0, target, false).ok_or("edit failed")?;
        assert_eq!(changed, initial.replacen(&format!(".{}", index.ends[0].port), &format!(".{target}"), 1));
        host.change(&format!("Joint frame · Parent · {target}"), &changed)?;
        let moved = model(&host.app.session);
        assert_ne!(original["occurrences"][1]["transform"], moved["occurrences"][1]["transform"]);
        assert_eq!(original["assembly"]["joints"][0]["b"], moved["assembly"]["joints"][0]["b"]);
        let reopened = save(&mut host.app, folder, "moved", &changed)?;
        let (cmd, args) = solid_code::command(&reopened.doc, &initial)?;
        assert_eq!(cmd, "joint.edit");
        host.app.run(cmd, args)?;
        assert_eq!(text(&host.app)?, initial);
        host.app.run("edit.undo", json!({}))?;
        assert_eq!(text(&host.app)?, changed);
        println!("Native joint.edit restored the original token. Undo restored the edited form.");
        current = changed;
    }
    if index.ends[1].descriptor.frames.len() > 1 {
        let idx = hinge::Index::parse(&current).unwrap();
        let target = idx.ends[1].descriptor.frames.keys().find(|k| **k != idx.ends[1].port).unwrap();
        let next = idx.edit(&current, 1, target, false).unwrap();
        host.change(&format!("Joint frame · Child · {target}"), &next)?;
        current = next;
        label = "child";
    } else if !index.ends[0].typed {
        let idx = hinge::Index::parse(&current).unwrap();
        let next = idx.edit(&current, 0, &idx.ends[0].port, true).unwrap();
        let baseline = model(&host.app.session);
        host.change("Create typed ref · Parent", &next)?;
        assert_eq!(baseline, model(&host.app.session));
        current = next;
        label = "promoted";
    } else if index.ends[0].descriptor.frames.len() == 1 {
        let alt = index.angle_edit(&initial, 60.).unwrap();
        let (cmd, args) = solid_code::command(&host.app.session.doc, &alt)?;
        host.app.run(cmd, args)?;
        assert_eq!(text(&host.app)?, alt);
        host.app.run("edit.undo", json!({}))?;
        assert_eq!(text(&host.app)?, initial);
        host.app.run("edit.redo", json!({}))?;
        current = alt;
        label = "angled";
    }
    if label != "moved" {
        save(&mut host.app, folder, label, &current)?;
    }
    let draft = folder.join("written.tsx");
    solidcraft_engine::io::safe_write::create_atomic(&draft, current.as_bytes()).map_err(|e| e.to_string())?;
    let rebuilt = build_solid_code(draft, &reader).map_err(|e| e.to_string())?;
    let recompiled = checked(&rebuilt, &current)?;
    let replay = model(&recompiled);
    let active = model(&host.app.session);
    for k in ["components", "features", "params"] {
        assert_eq!(replay[k], active[k], "{k}")
    }
    for k in ["a", "b"] {
        let a = &active["assembly"]["joints"][0][k];
        let b = &replay["assembly"]["joints"][0][k];
        assert_eq!(a["occurrence"], b["occurrence"]);
        for v in ["point", "x", "z"] {
            for i in 0..3 {
                assert!((a["snap"][v][i].as_f64().unwrap() - b["snap"][v][i].as_f64().unwrap()).abs() < 1e-7)
            }
        }
    }
    for c in 0..4 {
        for r in 0..4 {
            let m = |v: &Value| v["occurrences"][1]["transform"][c][r].as_f64().unwrap();
            assert!((m(&replay) - m(&active)).abs() < 1e-7);
        }
    }
    println!("Reader rebuild matched native occurrence identities, parameters, geometry, frames and placement.");
    let undo = host.app.session.undo.len();
    let bad = host.app.run(
        "joint.edit",
        json!({"joint":index.joint,"a":{"occurrence":format!("{}:1",index.ends[0].occurrence),"point":[999,0,0],"x":[1,0,0],"z":[0,0,1]}}),
    );
    assert!(bad.is_err());
    assert_eq!(host.app.session.undo.len(), undo);
    assert_eq!(text(&host.app)?, current);
    assert_eq!(model(&host.app.session), active);
    assert!(solid_code::command(&host.app.session.doc, &format!("// extra\n{current}")).is_err());
    let mut stale = (*host.app.session.doc).clone();
    stale.params[0].expr = "9 deg".into();
    assert!(solid_code::command(&stale, &initial).is_err());
    assert_eq!(fs::read_to_string(source).unwrap(), initial);
    println!("Unapproved point, stale metadata and unrelated source edits refused. Original file intact.");
    Ok(())
}
fn main() -> Check {
    if std::env::var_os("SOLIDCRAFT_TEST_V2").is_some() {
        return numeric::main();
    }
    std::thread::Builder::new().stack_size(32 << 20).spawn(run).map_err(|e| e.to_string())?.join().map_err(|_| "headless check failed".to_owned())?
}
