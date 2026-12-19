//! Headless integration tests of the real desktop and embedded source path.
//! Supply a fixture in a writable scratch folder. Set SOLIDCRAFT_TEST_V2 to run
//! the numeric and read-only assembly regressions against the same desktop binary.
//! Unset SOLIDCRAFT_TSX_PANEL with refs-contract.tsx to test native saves without the panel.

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
        let mut output = self.ctx.run_ui(raw, |ui| self.app.ui(ui));
        output.textures_delta.clear();
        self.labels.clear();
        for clipped in output.shapes {
            visit(&clipped.shape, &mut self.labels)
        }
    }
    fn click(&mut self, label: &str) -> Check {
        for _ in 0..3 {
            self.frame(vec![])
        }
        let pos = self.labels.iter().find_map(|(s, p)| (s == label).then_some(*p)).ok_or_else(|| {
            format!(
                "Missing {label}, controls {:?}",
                self.labels.iter().filter(|(s, _)| s.contains('·') || s.contains("Solid Code") || s.contains("frame")).collect::<Vec<_>>()
            )
        })?;
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
        self.frame(vec![]);
        println!("Activated {label}");
        Ok(())
    }
    fn change(&mut self, label: &str, expected: &str) -> Check {
        let before = text(&self.app)?;
        let steps = self.app.session.undo.len();
        self.click(label)?;
        assert_eq!(text(&self.app)?, before);
        assert!(self.labels.iter().any(|(s, _)| s.contains("Draft differs")));
        self.click("Apply to design")?;
        if text(&self.app)? != expected {
            return Err(format!(
                "Unexpected state after Apply: {:?}",
                self.labels.iter().filter(|(s, _)| s.len() > 24 && s.len() < 220).collect::<Vec<_>>()
            ));
        }
        assert_eq!(self.app.session.undo.len(), steps + 1);
        self.click("Undo design")?;
        assert_eq!(text(&self.app)?, before);
        self.click("Redo design")?;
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
    assert!(error.contains("Solid Code") && !loose.exists(), "{error}");
    // Simulate a stale native document from an earlier build. The last good
    // container must survive even an explicit overwrite.
    reopened.doc_mut().container_generator = original;
    let error = reopened.execute("file.save_as", &json!({"path":saved,"overwrite":true})).unwrap_err().to_string();
    assert!(error.contains("Solid Code"), "{error}");
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    let mut plain = Session::default();
    plain.execute("file.save_as", &json_save).map_err(|e| e.to_string())?;
    assert!(serde_json::from_slice::<Value>(&fs::read(loose).unwrap()).is_ok());
    println!("Panel off: native edit, undo/redo, reopen, JSON refusal, stale overwrite refusal and ordinary JSON save passed.");
    Ok(())
}

fn run() -> Check {
    solidcraft_engine_app::install();
    solidcraft_engine::io::set_source_commit(solidcraft_cli::COMMIT);
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_cli::install_kernel();
    solidcraft_look::install_tables();
    let source = std::env::args_os().nth(1).map(PathBuf::from).ok_or("supply a fixture")?;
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
    for _ in 0..3 {
        host.frame(vec![])
    }
    assert!(host.labels.iter().any(|(s, _)| s == "{}"), "Solid Code toolbar button");
    assert!(host.labels.iter().any(|(s, _)| s.contains("Parent · ")));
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
        host.change(&format!("Joint frame · {target}"), &changed)?;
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
        host.change(&format!("Joint frame · {target}"), &next)?;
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
