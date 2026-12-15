//! The Export Face as DXF window, driven as a person does: its rows end up in the file.
use super::*;
use crate::context_menu::{self, Target};
use crate::scenario::Harness;
use solidcraft_engine::io::Geom2;

/// A 40 x 30 plate with a hole of radius 3 at (10, 8), its top right-clicked and the window open.
fn opened() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":3,"height":10,"base":[10,8,0],"operation":"cut"})).unwrap();
    let dir = h.dir.clone();
    h.app.services.pick_save = Some(Box::new(move |name, extensions| {
        assert_eq!((name, extensions), ("Plate.dxf", ["dxf"].as_slice()));
        Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
    }));
    reopen(&mut h);
    h
}

fn reopen(h: &mut Harness) {
    h.app.run("select.set", json!({"items": [{"type": "face", "body": "Plate", "point": [30, 20, 10]}]})).unwrap();
    let items = context_menu::items(&h.app, &Target::Viewport);
    let item = items.iter().find(|i| i.label == "Export Face as DXF…").expect("the menu offers it");
    context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
    h.frames(3);
}

fn form(h: &Harness) -> &FaceDxf {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::FaceDxf(f)) => f,
        _ => panic!("the window is open"),
    }
}

fn form_mut(h: &mut Harness) -> &mut FaceDxf {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::FaceDxf(f)) => f,
        _ => panic!("the window is open"),
    }
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(2);
}

fn type_angle(h: &mut Harness, text: &str) {
    h.step(&json!({"click": {"handle": "dialog:face_dxf:angle"}, "double": true})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Delete"})).unwrap();
    if !text.is_empty() {
        h.step(&json!({"text": text})).unwrap();
    }
}

fn export(h: &mut Harness) -> String {
    click(h, "dialog:Export DXF…");
    h.frames(3);
    assert!(h.app.dialog.is_none(), "the window closes");
    std::fs::read_to_string(h.dir.join("Plate.dxf")).unwrap()
}

fn hole(text: &str) -> [f64; 3] {
    let shapes = solidcraft_engine::io::read_dxf(text).unwrap();
    let found = shapes.iter().find_map(|g| if let Geom2::Circle(c, r) = g { Some([c.x, c.y, *r]) } else { None });
    found.unwrap_or_else(|| panic!("{shapes:?}"))
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn nothing_changed_writes_the_file_the_command_writes() {
    let mut h = opened();
    assert!(h.widget("40.00 × 30.00 mm").is_some(), "the size is shown");
    let plain = h.app.run(COMMAND, json!({"body": "Plate", "point": [30, 20, 10]})).unwrap();
    assert_eq!(export(&mut h), plain["dxf"].as_str().unwrap());
}

#[test]
fn a_typed_angle_and_mirror_are_in_the_file_and_not_kept() {
    let mut h = opened();
    type_angle(&mut h, "45 + 45");
    h.step(&json!({"key": "Tab"})).unwrap();
    click(&mut h, "dialog:face_dxf:mirror");
    assert!(form(&h).mirror);
    let text = export(&mut h);
    assert!(near(hole(&text), [-8.0, -10.0, 3.0]), "{:?}", hole(&text));
    reopen(&mut h);
    assert_eq!((form(&h).angle.as_str(), form(&h).mirror), ("0", false));
}

#[test]
fn the_four_buttons_fill_the_angle() {
    let mut h = opened();
    for (degrees, at) in [("90", [-8.0, 10.0]), ("180", [-10.0, -8.0]), ("270", [8.0, -10.0]), ("0", [10.0, 8.0])] {
        click(&mut h, &format!("dialog:face_dxf:{degrees}"));
        assert_eq!(form(&h).angle, degrees);
        let params = form(&h).params(&h.app.session).unwrap();
        let text = h.app.run(COMMAND, params).unwrap()["dxf"].as_str().unwrap().to_string();
        assert!(near(hole(&text), [at[0], at[1], 3.0]), "{degrees}: {:?}", hole(&text));
    }
}

/// Emptied, the field stays empty while it is typed in, and is 0 once it is left.
#[test]
fn an_emptied_angle_is_zero_once_the_field_is_left() {
    let mut h = opened();
    type_angle(&mut h, "");
    h.frames(2);
    assert_eq!(form(&h).angle, "");
    assert!(form_mut(&mut h).drawing.as_ref().is_some_and(|d| d.2.is_ok()), "drawn as at 0");
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames(2);
    assert_eq!(form(&h).angle, "0");
}

#[test]
fn the_unit_the_zero_point_and_the_layers_are_kept_for_the_next_face() {
    let mut h = opened();
    let f = form_mut(&mut h);
    (f.inches, f.corner, f.layers) = (true, true, true);
    h.frames(2);
    assert!(h.widget("1.5748 × 1.1811 in").is_some(), "the size is in inches");
    let text = export(&mut h);
    assert!(["CUT", "OUTLINE"].iter().all(|layer| text.lines().any(|l| l.trim() == *layer)), "{text}");
    let saved = h.app.prefs();
    let mut restored = SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&saved);
    let p = &restored.preferences;
    assert!(p.face_dxf_inches && p.face_dxf_corner && p.face_dxf_layers);
    reopen(&mut h);
    assert!(form(&h).inches && form(&h).corner && form(&h).layers);
}

#[test]
fn cancel_writes_nothing_and_a_lost_face_or_a_bad_angle_is_said() {
    let mut h = opened();
    click(&mut h, "dialog:Cancel");
    assert!(h.app.dialog.is_none() && !h.dir.join("Plate.dxf").exists());
    reopen(&mut h);
    form_mut(&mut h).angle = "400".into();
    h.frames(2);
    assert!(h.widget(tr!("face_dxf.angle_range")).is_some());
    let f = form(&h).clone();
    assert!(run(&mut h.app, &f).is_err());
    form_mut(&mut h).angle = "0".into();
    h.app.run("solid.box", json!({"length":60,"width":60,"height":5,"corner":[-5,-5,8],"operation":"cut"})).unwrap();
    h.frames(2);
    let f = form(&h).clone();
    assert!(run(&mut h.app, &f).unwrap_err().contains("no face"));
    assert!(!h.dir.join("Plate.dxf").exists());
}

/// Export refused for an angle beyond 360°: the message goes once the angle is put right.
#[test]
fn a_refused_export_gives_way_once_the_angle_is_put_right() {
    let mut h = opened();
    form_mut(&mut h).angle = "400".into();
    h.frames(2);
    click(&mut h, "dialog:Export DXF…");
    let error = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert_eq!(error(&h), Some(tr!("face_dxf.angle_range").to_string()));
    form_mut(&mut h).angle = "0".into();
    h.frames(2);
    assert_eq!(error(&h), None);
    assert!(h.app.dialog.is_some() && !h.dir.join("Plate.dxf").exists());
}

/// The picture: the part in the middle, and the zero mark on 0,0 or at the edge towards it.
#[test]
fn the_zero_mark_stays_in_the_picture() {
    use crate::tool_form::face_figure::{placed, zero_mark};
    let mut h = opened();
    let near = form_mut(&mut h).drawing.clone().unwrap().2.unwrap();
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(280.0, 210.0));
    let (mark, on_it) = zero_mark(rect, placed(rect, &near)(cad_values::Vec2::ZERO));
    assert!(on_it && mark.x < rect.center().x && mark.y > rect.center().y, "{mark:?}");
    let far = cad_values::Vec2::new(500.0, 0.0);
    let bounds = cad_geom::Aabb2 { min: near.bounds.min + far, max: near.bounds.max + far };
    let moved = FaceDrawing { curves: Vec::new(), bounds };
    let (mark, on_it) = zero_mark(rect, placed(rect, &moved)(cad_values::Vec2::ZERO));
    assert!(!on_it && rect.contains(mark) && mark.x < 20.0, "{mark:?}");
}
