use super::*;
use crate::scenario::Harness;
use crate::toolbar::run_file_row;

fn harness() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
    h.app.session.doc_mut().name = "Bracket".into();
    h.app.services.pick_save = None;
    h
}

fn wait(h: &mut Harness) {
    h.frames(3);
    h.settle();
}

/// The FBX version in a binary file's header.
fn version(path: &std::path::Path) -> u32 {
    let bytes = std::fs::read(path).unwrap();
    u32::from_le_bytes(bytes[23..27].try_into().unwrap())
}

#[test]
fn file_export_asks_the_preset_and_custom_fbx_then_where_to_save() {
    let mut h = harness();
    let path = h.dir.join("Bracket.fbx");
    let chosen = path.to_string_lossy().into_owned();
    h.app.services.pick_save = Some(Box::new(move |name, extensions| {
        assert_eq!((name, extensions), ("Bracket.fbx", &["fbx"][..]));
        Box::pin(std::future::ready(Some(chosen.clone())))
    }));
    run_file_row(&mut h.app, "export_fbx");
    let Some(Kind::FbxExport(form)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no FBX dialog") };
    assert_eq!((form.preset, form.custom), (0, false));
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    wait(&mut h);
    assert!(h.app.dialog.is_none() && !path.exists(), "cancelled, nothing is written");

    h.app.dialog = None;
    run(&mut h.app, &FbxExport { preset: 1, custom: true, ..form }).unwrap();
    wait(&mut h);
    assert_eq!(version(&path), 7700);
    assert_eq!((h.app.preferences.fbx_export_preset.as_str(), h.app.preferences.fbx_export_custom), ("unity", true));
}

/// A body's own Export… names the type in the Save dialog: an FBX file asks its two after it.
#[test]
fn a_body_exported_as_fbx_asks_once_the_type_is_known() {
    let mut h = harness();
    let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
    for name in ["part.step", "part.fbx"] {
        let path = h.dir.join(name);
        export_to(&mut h.app, &path.to_string_lossy(), json!({"bodies": [body], "path": path}), false);
        wait(&mut h);
        assert_eq!(path.exists(), name == "part.step");
    }
    let Some(Kind::FbxExport(form)) = h.app.dialog.take().map(|d| d.kind) else { panic!("no FBX dialog") };
    run(&mut h.app, &form).unwrap();
    wait(&mut h);
    assert_eq!(version(&h.dir.join("part.fbx")), 7400);
}

/// What the file can't hold is listed in a window once it is written.
#[test]
fn what_an_fbx_leaves_out_is_listed_after_the_export() {
    let mut h = harness();
    h.app.run("solid.cylinder", json!({"diameter": 5, "height": 9, "x": 40})).unwrap();
    let lines = vec!["joints left out (1): FBX holds where the parts are, not how they move".to_string()];
    let result = json!({"path": "Bracket.fbx", "format": "Fbx", "warnings": lines});
    crate::toolbar::exported(&mut h.app, "Bracket.fbx", &result, false);
    assert_eq!(h.app.export_report.as_ref().map(|r| r.lines.len()), Some(1));
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(2);
    assert!(h.app.export_report.is_none(), "closed");
    // Other formats say it on the status line and in Messages, as before.
    crate::toolbar::exported(&mut h.app, "Bracket.step", &json!({"path": "Bracket.step", "format": "Step", "warnings": lines}), false);
    assert!(h.app.export_report.is_none());
}

/// Every note the exporters give is translated, with its names and numbers kept.
#[test]
fn what_is_left_out_is_said_in_the_chosen_language() {
    crate::i18n::install();
    let japanese = solidcraft_ui_text::Locale::for_language("ja");
    let say = |text: &str| crate::export_report::translated(japanese, text);
    let tubes = say("the curves of Path, Rim are written as tubes 0.05 mm across").unwrap();
    assert!(tubes.contains("Path, Rim") && tubes.contains("0.05 mm") && !tubes.contains("curves"), "{tubes}");
    // A name with the note's own words in it stays whole.
    let tubes = say("the curves of A are written as tubes B, Rim are written as tubes 0.05 mm across").unwrap();
    assert!(tubes.contains("A are written as tubes B, Rim") && tubes.contains("0.05 mm"), "{tubes}");
    let glass = say("Lens: Unity shows glass as a see-through surface, which doesn't bend light").unwrap();
    assert!(glass.starts_with("Lens") && !glass.contains("see-through"), "{glass}");
    assert!(say("joints left out (3): FBX holds where the parts are, not how they move").unwrap().contains('3'));
    assert_eq!(say("the file is empty"), None);
}
