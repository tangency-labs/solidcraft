//! Exercise the production engine, desktop command path, model cache and undo in memory.
use serde_json::json;
use solidcraft_engine::{Session, solid_code};
use solidcraft_ui_egui::SolveApp;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn checked(mut session: Session, path: &Path) -> Result<Session, String> {
    session.execute("doc.open", &json!({"path":path})).map_err(|e| e.to_string())?;
    solid_code::verified(&session.doc)?;
    if let Some(error) = session.model.results.iter().find_map(|row| row.error.as_ref()) {
        return Err(error.clone());
    }
    Ok(session)
}

fn check() -> Result<(), String> {
    solidcraft_engine_app::install();
    solidcraft_engine::io::set_source_commit(solidcraft_cli::COMMIT);
    solidcraft_engine::kernel::start();
    solidcraft_engine::kernel::rigor::follow_designs();
    solidcraft_cli::install_kernel();
    solidcraft_look::install_tables();
    let source = std::env::args_os().nth(1).map(PathBuf::from).ok_or("supply the grid .tsx file")?;
    let reader = std::env::var_os("SOLIDCRAFT_TSX_RUNTIME").map(PathBuf::from).ok_or("set SOLIDCRAFT_TSX_RUNTIME")?;
    let model = solidcraft_ui_egui::build_solid_code(source.clone(), &reader).map_err(|e| e.to_string())?;
    println!("Built {}", model.display());
    if source.file_stem().is_some_and(|s| s == "parity-assembly") {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path":model,"read_only":true})).map_err(|e| e.to_string())?;
        assert!(s.read_only && solid_code::source(&s.doc).is_none());
        assert!(s.model.results.iter().all(|row| row.error.is_none()));
        println!("Opened assembly read-only, {} features and {} recomputed", s.doc.features.len(), s.model.recomputed);
        return Ok(());
    }
    let s = checked(Session::default(), &model)?;
    let input = fs::read_to_string(&source).map_err(|e| e.to_string())?;
    assert_eq!(solid_code::verified(&s.doc)?, input);
    println!("Verified initial source and {} features, recomputed {}", s.doc.features.len(), s.model.recomputed);
    let mut app = SolveApp::new(s, Default::default());
    let ctx = egui::Context::default();
    solidcraft_look::install(&ctx);
    fn visible(shape: &egui::Shape, text: &mut Vec<String>, apply: &mut Option<egui::Pos2>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| visible(s, text, apply)),
            egui::Shape::Text(t) => {
                if t.galley.text() == "Apply to design" {
                    *apply = Some(t.pos + t.galley.rect.size() * 0.5);
                }
                text.push(t.galley.text().to_owned());
            }
            _ => (),
        }
    }
    let position = std::cell::Cell::new(None);
    let frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            events,
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1700., 1100.))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| app.ui(ui));
        let mut text = Vec::new();
        let mut apply = None;
        for clipped in &output.shapes {
            visible(&clipped.shape, &mut text, &mut apply)
        }
        position.set(apply);
        output.textures_delta.clear();
        assert!(!output.shapes.is_empty());
        text
    };
    let draw = |app: &mut SolveApp| frame(app, vec![]);
    app.session.selection = vec![solidcraft_engine::Sel::Feature { id: 2 }];
    draw(&mut app);
    draw(&mut app);
    let labels = draw(&mut app);
    let selected = labels.iter().find(|s| s.contains("Select source"));
    println!("Rendered Solid Code panel: {}. Feature link: {selected:?}", labels.iter().any(|t| t.contains("Solid Code")));
    assert!(selected.is_some() && position.get().is_some());
    app.session.selection.clear();
    if input.contains("solid.loft") || input.contains("solid.pattern.circular") {
        let updated =
            if input.contains("solid.loft") { input.replace("default: 36", "default: 45") } else { input.replace("default: 6", "default: 8") };
        let (op, args) = solid_code::command(&app.session.doc, &updated)?;
        app.run(op, args)?;
        assert_eq!(solid_code::verified(&app.session.doc)?, updated);
        if let Some(error) = app.session.model.results.iter().find_map(|row| row.error.as_ref()) {
            return Err(error.clone());
        }
        app.run("edit.undo", json!({}))?;
        assert_eq!(solid_code::verified(&app.session.doc)?, input);
        app.run("edit.redo", json!({}))?;
        assert_eq!(solid_code::verified(&app.session.doc)?, updated);
        draw(&mut app);
        let saved = model.with_file_name("edited.sc");
        app.session.execute("file.save_as", &json!({"path":saved})).map_err(|e| e.to_string())?;
        let reopened = checked(Session::default(), &saved)?;
        assert_eq!(solid_code::verified(&reopened.doc)?, updated);
        println!("Verified parameter, undo, redo and reopened {} with {} recomputed features", saved.display(), reopened.model.recomputed);
        return Ok(());
    }
    let pitched = input.replace("default: 24", "default: 25");
    let (op, args) = solid_code::command(&app.session.doc, &pitched)?;
    if std::env::var_os("SOLIDCRAFT_TEST_EDIT").is_some() {
        draw(&mut app);
        let id = egui::Id::unique(("solid-code-buffer", app.session.uid, 1u64));
        let mut edit = egui::TextEdit::load_state(&ctx, id).ok_or("Missing source editor state")?;
        let pos = input.find("default: 24").unwrap() + "default: ".len();
        let start = input[..pos].chars().count();
        edit.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(start), egui::text::CCursor::new(start + 2))));
        egui::TextEdit::store_state(&ctx, id, edit);
        ctx.memory_mut(|memory| memory.request_focus(id));
        frame(&mut app, vec![egui::Event::Paste("25".into())]);
        let labels = draw(&mut app);
        assert!(labels.iter().any(|s| s.contains("Draft differs")));
        let pos = position.get().ok_or("Cannot find Apply to design")?;
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::default() },
                ],
            );
        }
        draw(&mut app);
        println!("Actual headless TextEdit and Apply to design button exercised");
    } else {
        app.run(op, args)?;
    }
    assert_eq!(solid_code::verified(&app.session.doc)?, pitched);
    println!("Applied pitch through {op}");
    app.run("timeline.edit", json!({"feature":2,"set":{"diameter":"6"}}))?;
    let edited = pitched.replace("d={5.5}", "d={6}");
    assert_eq!(solid_code::verified(&app.session.doc)?, edited);
    draw(&mut app);
    println!("Native hole edit updated TSX");
    for (cmd, want) in [("edit.undo", &pitched), ("edit.undo", &input), ("edit.redo", &pitched), ("edit.redo", &edited)] {
        app.run(cmd, json!({}))?;
        assert_eq!(solid_code::verified(&app.session.doc)?, want);
        println!("Verified {cmd}");
    }
    let n = app.session.undo.len();
    let unsupported = app.run("parameters.change", json!({"name":"pitch","expression":"thickness * 2"}));
    if unsupported.is_ok() {
        return Err("unsupported expression was accepted".into());
    }
    println!("Refusal {unsupported:?}");
    assert_eq!(app.session.undo.len(), n);
    assert_eq!(solid_code::verified(&app.session.doc)?, edited);
    let saved = model.with_file_name("edited.sc");
    app.session.execute("file.save_as", &json!({"path":saved})).map_err(|e| e.to_string())?;
    println!("Saved {}", saved.display());
    drop(app);
    let mut reopened = checked(Session::default(), &saved)?;
    assert_eq!(solid_code::verified(&reopened.doc)?, edited);
    println!("Reopened with {} recomputed features", reopened.model.recomputed);
    reopened.execute("parameters.change", &json!({"name":"pitch","expression":"18 mm"})).map_err(|e| e.to_string())?;
    assert_eq!(solid_code::verified(&reopened.doc)?, edited.replace("default: 25", "default: 18"));
    println!("Subsequent edit OK");
    let other = saved.with_file_name("test.json");
    assert!(reopened.execute("file.save_as", &json!({"path": other, "format":"json"})).is_err());
    assert!(!other.exists());
    let mut stale = (*reopened.doc).clone();
    stale.params[0].expr = "1 mm".to_string();
    assert!(solid_code::verified(&stale).is_err());
    assert!(solid_code::command(&stale, &input).is_err());
    println!("Stale native document and lossy JSON save refused");
    Ok(())
}

pub(crate) fn main() -> Result<(), String> {
    std::thread::Builder::new().stack_size(32 << 20).spawn(check).map_err(|e| e.to_string())?.join().map_err(|_| "smoke check failed".to_string())?
}
