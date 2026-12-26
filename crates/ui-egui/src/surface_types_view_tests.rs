use super::*;

/// A cylinder body with a red look of its own.
fn rod_app() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.cylinder", &json!({"radius": 5, "height": 12, "body_name": "Rod"})).unwrap();
    let mut app = SolveApp::new(s, crate::Services::default());
    app.run("appearance.assign", json!({"bodies": ["Rod"], "color": "#dc3c28"})).unwrap();
    app
}

fn rod(app: &SolveApp) -> solidcraft_engine::doc::ModelBody {
    app.session.world_state().unwrap().body("Rod").cloned().unwrap()
}

/// The window draws the wall in the cylinder colour and the caps in the theme's body grey, over
/// the body's own look, and gives the look back when the view is turned off.
#[test]
fn the_window_colours_each_face_by_its_kernel_kind_over_its_look() {
    let mut app = rod_app();
    let t = Tokens::get();
    let red = [0xdc, 0x3c, 0x28, 255];
    let (base, faces) = crate::viewport::body_face_rgba(&app, &rod(&app));
    assert_eq!(base, red);
    assert!(faces.iter().all(|f| *f == red));
    app.run("inspect.surface_types", json!({"enabled": true})).unwrap();
    let kinds = solidcraft_kernel::face_kinds(&rod(&app).body);
    let (base, faces) = crate::viewport::body_face_rgba(&app, &rod(&app));
    let rgba = |c: Color32| [c.r(), c.g(), c.b(), 255];
    assert_eq!(base, rgba(t.body), "the body's look is not shown");
    for (kind, face) in kinds.iter().zip(&faces) {
        assert_eq!(*face, rgba(kind_colour(&t, *kind)), "{kind:?}");
    }
    assert!(kinds.contains(&FaceKind::Cylinder) && kinds.contains(&FaceKind::Plane), "{kinds:?}");
    assert_ne!(kind_colour(&t, FaceKind::Cylinder), t.body);
    assert_eq!(kind_colour(&t, FaceKind::Plane), t.body);
    app.run("inspect.surface_types", json!({"enabled": false})).unwrap();
    let (base, _) = crate::viewport::body_face_rgba(&app, &rod(&app));
    assert_eq!(base, red);
}

/// The legend names the kinds the model has, each once in its colour, only while the view is on,
/// and follows the model when a kind is added.
#[test]
fn the_legend_names_the_model_s_kinds_while_the_view_is_on() {
    let mut app = rod_app();
    assert!(legend(&app).is_none());
    app.run("inspect.surface_types", json!({"enabled": true})).unwrap();
    let t = Tokens::get();
    let rows = |app: &SolveApp| legend(app).unwrap().key.iter().map(|k| (k.label.clone(), k.colour)).collect::<Vec<_>>();
    let row = |kind: FaceKind| (kind_label(kind).to_owned(), kind_colour(&t, kind));
    assert_eq!(rows(&app), [row(FaceKind::Plane), row(FaceKind::Cylinder)]);
    assert_eq!(legend(&app).unwrap().caption.as_deref(), Some("Surface types"));
    app.run("solid.sphere", json!({"radius": 3, "center": [20, 0, 0], "operation": "new", "body_name": "Ball"})).unwrap();
    assert_eq!(rows(&app), [row(FaceKind::Plane), row(FaceKind::Cylinder), row(FaceKind::Sphere)]);
    assert_eq!(Tokens::get().kernel_kinds.0.len(), FaceKind::ALL.len(), "a colour for every kind");
    app.run("inspect.surface_types", json!({"enabled": false})).unwrap();
    assert!(legend(&app).is_none());
}

/// The kinds take their colours from the component colours' palette, and a plane the theme's body
/// colour, in the light theme and the dark.
#[test]
fn kinds_use_the_component_palette_and_the_theme_s_body_colour() {
    for dark in [false, true] {
        let t = if dark { Tokens::dark() } else { Tokens::light() };
        assert_eq!(kind_colour(&t, FaceKind::Plane), t.body);
        for kind in FaceKind::ALL.iter().filter(|k| !matches!(k, FaceKind::Plane | FaceKind::PlaneThrough)) {
            let c = kind_colour(&t, *kind);
            assert!(solidcraft_engine::doc::component_color::PALETTE.contains(&[c.r(), c.g(), c.b()]), "{kind:?}");
        }
    }
}

/// The tooltip's rows for a cylinder's wall: the face, its radius, its edges' curves, its area
/// and the feature that made it, with the note that the time is the feature's.
#[test]
fn the_tooltip_describes_a_cylinder_wall() {
    let mut app = rod_app();
    let kinds = solidcraft_kernel::face_kinds(&rod(&app).body);
    let wall = kinds.iter().position(|k| *k == FaceKind::Cylinder).unwrap();
    let v = app.session.execute("inspect.face_kernel_info", &json!({"body": "Rod", "face": wall})).unwrap();
    assert_eq!(heading(FaceKind::Cylinder, &v), "Cylinder");
    let lines = describe(&v);
    let has = |text: &str| lines.rows.iter().any(|r| r.contains(text));
    // `wall` is the 0-based index the command took; the tooltip counts from 1, as Select Other
    // does, so the same face is never "Face 2" in one and "Face 3" in the other (#34670).
    assert!(has(&format!("Face {} of Rod", wall + 1)), "{lines:?}");
    assert!(has("Radius 5 mm"), "{lines:?}");
    assert!(has("Edges on: ") && has("circle"), "{lines:?}");
    assert!(has("Area 376.9911 mm²"), "{lines:?}");
    assert!(has("Made by ") && has(" ms"), "{lines:?}");
    assert!(lines.note.is_some());
}

/// A blend's heading names its definition; numbers lose their trailing zeros.
#[test]
fn a_heading_names_the_definition_and_numbers_are_short() {
    crate::i18n::install();
    assert_eq!(heading(FaceKind::Blend, &json!({"blend": "exact_round"})), "Blend by definition (exact round)");
    assert_eq!(heading(FaceKind::Revolution, &json!({"profile": "spline"})), "Revolved profile (B-spline)");
    assert_eq!(short(5.0), "5");
    assert_eq!(short(0.12345), "0.1235");
    assert_eq!(short(-0.00001), "0");
    assert_eq!(short(-2.5), "−2.5");
    // `face` 2 is the command's 0-based index: the tooltip counts from 1, so it reads Face 3 (#34670).
    let lines = describe(&json!({"body": "B", "face": 2, "loops": 0}));
    assert_eq!(lines, Lines { rows: vec!["Face 3 of B".to_owned()], note: None });
    // The exponent's sign is a minus sign too (#40332).
    let lines = describe(&json!({"body": "B", "face": 2, "loops": 0, "tolerance": 1.5e-6}));
    assert!(lines.rows.iter().any(|r| r.contains("1.5e−6 mm")), "{lines:?}");
}
