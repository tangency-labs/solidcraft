use crate::test_support::run_all;
use serde_json::json;
use solidcraft_engine::Session;

use super::*;
use crate::Services;
use crate::dialogs::{apply_commands, edge_sel, for_feature as edit_dialog};

/// The corner window's two buttons make the three corner kinds: Rip, the one a new corner starts
/// on, and Overlap, which is the whole thickness until a length is typed.
#[test]
fn corner_join_ui_starts_on_a_rip_and_overlaps_the_whole_thickness_until_a_length_is_typed() {
    assert_eq!(corner_kind(0, ""), CornerJoinKind::Butt);
    assert_eq!(corner_kind(1, ""), CornerJoinKind::FullOverlap);
    assert_eq!(corner_kind(1, "1 mm"), CornerJoinKind::PartialOverlap);
    assert_eq!(corner_kind(usize::MAX, ""), CornerJoinKind::Butt);
    assert_eq!(CORNER_KINDS[0], CornerJoinKind::default());
}

#[test]
fn editing_a_two_edge_flange_discovers_its_corner() {
    let mut session = solidcraft_engine_app::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
    ] {
        session.execute(command, &params).unwrap();
    }
    let feature =
        session.execute("sheet.flange", &json!({"edges": [[50, 0, 2.5], [100, 30, 2.5]], "height": 20, "name": "Walls"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    let app = SolveApp::new(session, Services::default());
    let mut dialog = edit_dialog(&app, feature, None).unwrap();
    super::discover_flange_corners(&app, &mut dialog);
    let Kind::Sheet(Sm::Flange { corner_pairs, .. }) = &dialog.kind else { panic!("expected flange") };
    assert_eq!(corner_pairs.len(), 1, "an edited two-edge flange offers its shared corner");
    let commands = apply_commands(&app, &dialog).unwrap();
    assert_eq!(commands[0].1["params"]["corners"], json!(null));
}

#[test]
fn a_failed_flange_corner_preview_is_cached_until_its_inputs_change() {
    let mut session = solidcraft_engine_app::session();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
    ] {
        session.execute(command, &params).unwrap();
    }
    let feature =
        session.execute("sheet.flange", &json!({"edges": [[50, 0, 2.5], [100, 30, 2.5]], "height": 20, "name": "Walls"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
    let app = SolveApp::new(session, Services::default());
    let mut dialog = edit_dialog(&app, feature, None).unwrap();
    let Kind::Sheet(Sm::Flange { height, .. }) = &mut dialog.kind else { panic!("expected flange") };
    *height = "0 mm".into();

    super::discover_flange_corners(&app, &mut dialog);
    let Kind::Sheet(Sm::Flange { corner_query, .. }) = &dialog.kind else { panic!("expected flange") };
    let failed = corner_query.clone().expect("a failed preview query is cached");
    super::discover_flange_corners(&app, &mut dialog);
    let Kind::Sheet(Sm::Flange { corner_query, .. }) = &dialog.kind else { panic!("expected flange") };
    assert_eq!(corner_query.as_deref(), Some(&*failed), "an unchanged failed preview is not retried");
    let Kind::Sheet(Sm::Flange { height, .. }) = &mut dialog.kind else { panic!("expected flange") };
    *height = "21 mm".into();
    super::discover_flange_corners(&app, &mut dialog);
    let Kind::Sheet(Sm::Flange { corner_query, .. }) = &dialog.kind else { panic!("expected flange") };
    assert_ne!(corner_query.as_deref(), Some(&*failed), "changed inputs get a new preview query");
}

#[test]
fn edit_flange_ui_shows_the_saved_two_edge_corner() {
    let mut h = crate::scenario::Harness::new();
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
    ] {
        h.step(&json!({"call": "engine.execute", "params": {"command": command, "params": params}})).unwrap();
    }
    let feature = h
        .app
        .session
        .execute("sheet.flange", &json!({"edges": [[50, 0, 2.5], [50, 60, 2.5], [100, 30, 2.5]], "height": 20, "name": "Walls"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let state = h.app.session.model.state();
    let sheet = &state.surface_sheets[0];
    let body = state.body(&sheet.body).unwrap();
    let mut corners = sheet
        .corner_join_sources(body)
        .into_iter()
        .map(|sources| json!({"covering": sources[0], "covered": sources[1], "kind": "butt"}))
        .collect::<Vec<_>>();
    assert_eq!(corners.len(), 2);
    corners.truncate(1);
    h.app
        .session
        .execute(
            "timeline.redefine",
            &json!({
                "feature": feature,
                "command": "sheet.flange",
                "params": {"edges": [[50, 0, 2.5], [50, 60, 2.5], [100, 30, 2.5]], "height": 20, "name": "Walls", "corners": corners}
            }),
        )
        .unwrap();
    h.app.session.execute("sheet.flange", &json!({"edges": [[0, 30, 2.5]], "height": 10, "name": "Later wall"})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Walls"}})).unwrap();
    h.frames(4);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["corners"].as_array().map(Vec::len), Some(1), "edit commands retain saved corners: {}", commands[0].1);
    assert!(crate::scenario::rect_of("dialog:card_header:Corner 1").is_some(), "edit redraw shows the first saved corner");
}

/// A 100 x 60 base flange on XY (2.5 mm steel).
fn plate(mode: crate::ui_kit::LayoutMode) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.ui.layout = mode;
    app
}

/// The picks decide the flange: a profile makes the base, edges then edge flanges with the
/// dialog's height, angle and bend position; Edit Feature brings the edges back.
#[test]
fn flange_follows_the_picks() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        let sk = app.session.doc.features[0].id;
        app.session.selection = vec![Sel::Profile { sketch: sk, index: 0 }];
        app.start("sheet.flange");
        let d = app.dialog.clone().unwrap();
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].1["type"], "base");
        assert_eq!(c[0].1["profiles"], json!([0]));
        run_all(&mut app, c);
        assert_eq!(app.session.model.state().surface_sheets.len(), 1);
        // Four edge flanges at once, 20 high, outside.
        let edges: Vec<Sel> = [[50.0, 0.0, 2.5], [50.0, 60.0, 2.5], [0.0, 30.0, 2.5], [100.0, 30.0, 2.5]]
            .iter()
            .filter_map(|p| edge_sel(&app.session, Vec3::new(p[0], p[1], p[2])))
            .collect();
        assert_eq!(edges.len(), 4);
        app.session.selection = edges;
        app.start("sheet.flange");
        let mut d = app.dialog.clone().unwrap();
        if let Kind::Sheet(Sm::Flange { height, position, .. }) = &mut d.kind {
            *height = "20 mm".into();
            *position = 1;
        }
        assert_eq!(d.primary().map(|p| p.0), Some("Height"), "the arrow drives the height");
        assert!(arrow(&app, &d).is_some_and(|n| n.dist(Vec3::Z) < 1e-9), "edge flanges rise out of the sheet");
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].1["type"], "edge");
        assert_eq!(c[0].1["edges"].as_array().map(Vec::len), Some(4));
        assert_eq!(c[0].1["position"], "outside");
        run_all(&mut app, c);
        let f = app.session.doc.features.last().unwrap().clone();
        let e = edit_dialog(&app, f.id, None).unwrap();
        assert_eq!(e.inputs[0].items.len(), 4);
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { ty: 1, position: 1, .. })));
        // Rebuilt in place.
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        assert_eq!(c[0].1["params"]["height"], "20 mm");
        // Flat pattern: four bends; Unfold previews.
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        assert_eq!(flat["bends"].as_array().map(Vec::len), Some(4), "{flat}");
        app.dialog = None;
        app.start("sheet.unfold");
        assert_eq!(apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap()[0].0, "sheet.unfold");
    }
}

/// A click on the plate's bottom edge picks the edge, not the base flange's sketch line lying on
/// it: the flange is an edge flange with a bend, not a flat contour wall (#6804).
#[test]
fn a_click_on_the_bottom_edge_makes_an_edge_flange() {
    let mut h = crate::scenario::Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "front"}})).unwrap();
    h.settle();
    h.app.start("sheet.flange");
    h.frames(3);
    // The bottom edge lies on the sketch plane, under the sketch's line from (0, 0) to (100, 0).
    let at = h.at(&json!({"world": [50, 0, 0]})).unwrap();
    h.step(&json!({"click": at})).unwrap();
    let items = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert!(matches!(items.as_slice(), [Sel::Edge { point, .. }] if point.z.abs() < 1e-9 && point.y.abs() < 1e-9), "{items:?}");
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["type"], "edge", "{:?}", c[0].1);
}

/// The Flange window has no thickness, bend radius or K-factor of its own: a line under its Rule
/// box says they are changed in Sheet Metal Rules (#17421).
#[test]
fn flange_window_says_where_the_rule_values_are_changed() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sk = h.app.session.doc.features[0].id;
    h.app.session.selection = vec![Sel::Profile { sketch: sk, index: 0 }];
    h.app.start("sheet.flange");
    h.frames(3);
    let note = crate::scenario::rect_of("dialog:note:sheet_flange_rule_values");
    assert!(note.is_some_and(|r| r.width() > 0.0), "the note under the Rule box is shown");
    // The whole sentence is shown: it wraps over lines rather than being cut to one.
    let line = solidcraft_theme::Tokens::get().font_small * 1.5;
    assert!(note.is_some_and(|r| r.height() > line + solidcraft_theme::Tokens::get().space_4 * 2.0), "{note:?}");
    let text = tr!("ui.sheet_flange_rule_values");
    assert!(text.contains(tr!("cmd.sheet_manage_rules")), "{text}");
}

/// egui wraps a right-to-left note as one string, so the lines of a wrapped Arabic or Hebrew
/// sentence would come out in reverse order: those notes are split with `\n` at a clause, and
/// each line fits the control column unwrapped, so every line is reordered on its own.
#[test]
fn flange_rule_note_in_arabic_and_hebrew_keeps_its_lines_unwrapped() {
    for language in ["ar", "he"] {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = language.into();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sk = h.app.session.doc.features[0].id;
        h.app.session.selection = vec![Sel::Profile { sketch: sk, index: 0 }];
        h.app.start("sheet.flange");
        h.frames(4);
        let lines = {
            let _language = solidcraft_ui_text::scope(language);
            tr!("ui.sheet_flange_rule_values").lines().count()
        };
        assert!(lines > 1, "{language}: the note is split at a clause");
        let rows = h
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if solidcraft_ui_text::bidi::has_rtl(&text.galley.job.text) && text.galley.job.text.contains('K') => {
                    Some(text.galley.rows.len())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{language}: the note is drawn"));
        assert_eq!(rows, lines, "{language}: each line of the note fits without wrapping");
    }
}

#[test]
fn contour_flange_options_round_trip_through_feature_editing() {
    let mut app = plate(crate::ui_kit::LayoutMode::Docked);
    app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Contour"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [40, -30]], "ids": ["l1", "l2"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run(
        "sheet.flange",
        json!({
            "type": "contour",
            "sketch": "Contour",
            "curves": ["l1", "l2"],
            "distance": "20 mm",
            "radius": "1.5 mm",
            "orientation": "side2",
            "symmetric": true
        }),
    )
    .unwrap();

    let feature = app.session.doc.features.last().unwrap().clone();
    let edit = edit_dialog(&app, feature.id, None).unwrap();
    assert!(matches!(
        &edit.kind,
        Kind::Sheet(Sm::Flange { ty: 2, radius, orientation: 2, symmetric: true, .. }) if radius == "1.5 mm"
    ));
    let commands = apply_commands(&app, &edit).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    assert_eq!(commands[0].1["params"]["orientation"], "side2");
    assert_eq!(commands[0].1["params"]["symmetric"], true);
    assert_eq!(commands[0].1["params"]["radius"], "1.5 mm");
}

/// A contour flange saved before it had an orientation, with Other side ticked: Edit Feature
/// shows Other side ticked and Flip as saved, and applying the dialog unchanged leaves the
/// flange where it was, its width still on the other side of the sketch plane.
#[test]
fn an_older_other_side_contour_flange_stays_put_through_editing() {
    let mut app = plate(crate::ui_kit::LayoutMode::Docked);
    app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Contour"})).unwrap();
    app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [40, -30]], "ids": ["l1", "l2"]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"type": "contour", "sketch": "Contour", "curves": ["l1", "l2"], "distance": "20 mm", "reverse": true})).unwrap();
    let feature = app.session.doc.features.last().unwrap().clone();
    assert!(matches!(&feature.kind, solidcraft_engine::doc::FeatureKind::SheetContour { orientation: None, reverse: true, flip: false, .. }));
    let bounds = |app: &SolveApp| {
        let body = app.session.model.state().bodies.last().map(|b| b.body.clone()).unwrap();
        solidcraft_engine::kernel::measure(&body).unwrap().bbox
    };
    let before = bounds(&app);

    let edit = edit_dialog(&app, feature.id, None).unwrap();
    assert!(matches!(&edit.kind, Kind::Sheet(Sm::Flange { ty: 2, reverse: true, flip: false, orientation: 1, symmetric: false, .. })));
    let commands = apply_commands(&app, &edit).unwrap();
    assert_eq!(commands[0].1["params"]["reverse"], true);
    assert_eq!(commands[0].1["params"]["flip"], false);
    run_all(&mut app, commands);
    let after = bounds(&app);
    assert!(before.min.dist(after.min) < 1e-9 && before.max.dist(after.max) < 1e-9, "{before:?} became {after:?}");
}

/// Hem takes edges and an optional gap; rules make and pick a rule with its expressions.
#[test]
fn hem_and_rules() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.session.selection = edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
        app.start("sheet.hem");
        let d = app.dialog.clone().unwrap();
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].1["length"], "5 mm");
        assert!(c[0].1.get("gap").is_none(), "the rule's gap");
        run_all(&mut app, c);
        app.dialog = None;
        app.start("sheet.manage_rules");
        let mut d = app.dialog.clone().unwrap();
        if let Kind::Sheet(Sm::Rules { pick, name, values, loaded, .. }) = &mut d.kind {
            *pick = 1;
            *loaded = Some(1);
            *name = "Alu".into();
            *values = vec![
                "1.5 mm".into(),
                "0.4".into(),
                "Thickness".into(),
                "Thickness".into(),
                "Thickness".into(),
                "Thickness".into(),
                "Thickness".into(),
                "Thickness".into(),
            ];
        }
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].1["name"], "Alu");
        assert_eq!(c[0].1["thickness"], "1.5 mm");
        run_all(&mut app, c);
        assert!(app.session.doc.sheet.rules.iter().any(|r| r.name == "Alu"));
    }
}

#[test]
fn flat_exports_use_the_save_picker() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        use std::sync::{Arc, Mutex};
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let picks = Arc::new(Mutex::new(Vec::new()));
        let captured = picks.clone();
        app.services.pick_save = Some(Box::new(move |name, extensions| {
            captured.lock().unwrap().push((name.to_string(), extensions.iter().map(|x| x.to_string()).collect::<Vec<_>>()));
            Box::pin(std::future::ready(None))
        }));
        assert_eq!(export_flat(&mut app, "Base", None), "Choose an export file…");
        crate::file_picker::tick(&mut app, &crate::fonts::test_context());
        assert_eq!(export_flat(&mut app, "Base", Some(DxfExportOptions::default())), "Choose an export file…");
        crate::file_picker::tick(&mut app, &crate::fonts::test_context());
        let picks = picks.lock().unwrap();
        assert!(picks[0].0.ends_with("-Base.csv"));
        assert_eq!(picks[0].1, vec!["csv"]);
        assert!(picks[1].0.ends_with("-Base.dxf"));
        assert_eq!(picks[1].1, vec!["dxf"]);
    }
}

/// A flat pattern saved to a file named like an English engine sentence says where it went, and
/// German keeps that name.
#[cfg(unix)]
#[test]
fn german_flat_export_status_keeps_a_stitch_diagnostic_file_name() {
    crate::i18n::install();
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.preferences.language = "de".into();
    let _language = solidcraft_ui_text::scope("de");
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let dir = std::env::temp_dir().join(format!("solidcraft-flat-status-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Stitch result `A` remains open (boundary edges: 2).csv").to_string_lossy().into_owned();
    let chosen = path.clone();
    app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
    export_flat(&mut app, "Body1", None);
    crate::file_picker::tick(&mut app, &crate::fonts::test_context());
    let line = app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(line, format!("Exported {path}"));
}

#[test]
fn shallow_pocket_overlay_labels_depth_without_drawing_a_through_void() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sketch.create", json!({"plane": "XY", "name": "Pocket"})).unwrap();
        app.run("sketch.rectangle.two_point", json!({"p0": [20, 20], "p1": [30, 30]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        app.run("solid.extrude", json!({"sketch": "Pocket", "distance": 1, "operation": "cut"})).unwrap();
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        assert_eq!(flat["cutouts"], json!([]));
        assert_eq!(flat["pockets"][0]["depth_mm"], 1.0);
        app.start("sheet.flat_pattern");
        let mut dialog = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::FlatPattern { data, .. }) = &mut dialog.kind else { panic!("flat dialog") };
        *data = Some(Ok(flat));
        let ctx = crate::fonts::test_context();
        let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("flat-pocket-test")));
            assert!(overlay(&mut app, &painter, Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)), &dialog));
        });
        let texts: Vec<_> = crate::test_support::text_shapes(&output).map(|text| text.galley.text()).collect();
        assert!(texts.contains(&"Bottom pocket: 1.00 mm deep"));
        assert!(texts.contains(&"Pocket boundary (material remains)"));
        let paths: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Path(path) => Some(path),
                _ => None,
            })
            .collect();
        assert!(!paths.is_empty(), "the retained sheet outline is drawn");
        assert!(paths.iter().all(|p| p.fill == Color32::TRANSPARENT), "pockets must not be rendered as filled voids");
        let lines = output.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::LineSegment { .. })).count();
        assert!(lines > 6, "pocket contours and legend use dashed lines, not through-cut strokes");
    }
}

/// The Flat Pattern panel shows each side of the flat size, and the thickness, whole: on one row
/// ("1250.00 mm × 1000.00 mm × 2.50 mm") the panel cut it off after the first side.
#[test]
fn flat_pattern_shows_each_side_of_the_flat_size_whole() {
    for layout in ["docked", "floating"] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 1200}));
        h.call("ui.set", json!({"layout": layout}));
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1250, 1000]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        h.app.start("sheet.flat_pattern");
        h.frames(4);
        let output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() }, |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        });
        let texts: Vec<_> = crate::test_support::text_shapes(&output).collect();
        for (label, value) in [("Flat size X", "1250.00 mm"), ("Flat size Y", "1000.00 mm"), ("Thickness", "2.50 mm")] {
            assert!(texts.iter().any(|t| t.galley.text() == label), "{layout}: no {label} row");
            let shown = texts.iter().find(|t| t.galley.job.text == value).unwrap_or_else(|| panic!("{layout}: {label} {value} not painted"));
            assert!(!shown.galley.elided, "{layout}: {label} is cut off");
        }
        assert!(!texts.iter().any(|t| t.galley.text().contains('×')), "{layout}: the sides are no longer run together");
    }
}

/// A plate with one flange up, its Flat Pattern panel open, and `profile` written beside the
/// exports as the file the next Open picker returns.
fn flat_panel_with_profile_file(profile: &str) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    for (id, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Base"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
        ("sketch.finish", json!({})),
        ("sheet.flange", json!({"sketch": "Base"})),
        ("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": "20 mm", "position": "outside"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    std::fs::write(h.dir.join("example-laser.json"), profile).unwrap();
    h.app.start("sheet.flat_pattern");
    h.frames(4);
    h.step(&json!({"choose_file": "example-laser.json"})).unwrap();
    h
}

/// Everything the Flat Pattern panel paints in one more frame.
fn painted_texts(h: &mut crate::scenario::Harness) -> Vec<String> {
    let output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() }, |ui| {
        h.app.logic(ui.ctx());
        h.app.ui(ui);
    });
    crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_string()).collect()
}

/// The one DXF the panel's Export DXF… wrote into the scenario's folder.
fn exported_dxf(h: &crate::scenario::Harness) -> Option<String> {
    let mut files = std::fs::read_dir(&h.dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "dxf"));
    let file = files.next()?;
    assert!(files.next().is_none(), "one DXF");
    Some(std::fs::read_to_string(file).unwrap())
}

/// The Flat Pattern panel takes a DXF profile (#6803): Choose profile… reads a shop's file, the
/// panel lists the roles it writes otherwise than the standard layers, and Export DXF… writes
/// the file with it. Without a profile the export is the command's plain one.
#[test]
fn flat_pattern_exports_the_dxf_with_the_chosen_profile() {
    let profile = json!({
        "format": "solidcraft-dxf-profile",
        "name": "Example laser",
        "roles": {
            "outline": {"layer": "LASER_CUT", "color": 7},
            "bend_up": {"layer": "FOLD", "color": 30, "linetype": "hidden"},
            "bend_down": {"layer": "FOLD", "color": 30, "linetype": "hidden"},
            "bend_notes": {"on": false},
        }
    });
    let mut h = flat_panel_with_profile_file(&profile.to_string());
    let texts = painted_texts(&mut h);
    assert!(texts.iter().any(|t| t == "DXF profile") && texts.iter().any(|t| t == "Standard layers"), "{texts:?}");
    // The first click opens the export's options, the second exports.
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(3);
    let plain = exported_dxf(&h).unwrap();
    assert_eq!(plain, h.app.session.execute("sheet.export_dxf", &json!({})).unwrap()["dxf"].as_str().unwrap());
    assert!(plain.contains("BEND_UP") && !plain.contains("FOLD") && !plain.contains("LASER_CUT"));

    h.step(&json!({"widget": "Choose profile…"})).unwrap();
    h.frames(3);
    let texts = painted_texts(&mut h);
    for shown in ["Example laser", "LASER_CUT, color 7, continuous", "FOLD, color 30, hidden", "Not exported", "Bends up", "Bend notes"] {
        assert!(texts.iter().any(|t| t.trim() == shown), "{shown} is not shown: {texts:?}");
    }
    // Roles the profile leaves as they are have no row.
    assert!(!texts.iter().any(|t| t.trim() == "Roll lines" || t.trim() == "Etched text"), "{texts:?}");
    assert_eq!(texts.iter().filter(|t| t.as_str() == "FOLD, color 30, hidden").count(), 2, "both bend directions");
    // The first click opens the export's options, the second exports.
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(3);
    let written = exported_dxf(&h).unwrap();
    let path = h.dir.join("example-laser.json").to_string_lossy().into_owned();
    assert_eq!(written, h.app.session.execute("sheet.export_dxf", &json!({"profile": path})).unwrap()["dxf"].as_str().unwrap());
    assert!(written.contains("LASER_CUT") && written.contains("FOLD"));
    assert!(!written.contains("BEND_UP"));

    // Back to the standard layers: the plain file again.
    h.step(&json!({"widget": "Use standard layers"})).unwrap();
    h.frames(2);
    // The first click opens the export's options, the second exports.
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(3);
    assert_eq!(exported_dxf(&h).unwrap(), plain);
}

/// A profile file that cannot be used says why in the panel, and Export DXF… writes nothing
/// with it: a cutter that expects its own layers must not get the standard ones by mistake.
#[test]
fn flat_pattern_refuses_to_export_with_a_dxf_profile_it_cannot_use() {
    let mut h = flat_panel_with_profile_file(r#"{"format": "solidcraft-dxf-profile", "roles": {"engrave": {"layer": "MARK"}}}"#);
    h.step(&json!({"widget": "Choose profile…"})).unwrap();
    h.frames(3);
    let texts = painted_texts(&mut h);
    let error = texts.iter().find(|t| t.starts_with("This DXF profile cannot be used.")).unwrap_or_else(|| panic!("no error shown: {texts:?}"));
    assert!(error.contains("role `engrave` is not known"), "{error}");
    // The file's name stands for the profile that has none.
    assert!(texts.iter().any(|t| t == "example-laser.json"), "{texts:?}");
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(3);
    assert!(exported_dxf(&h).is_none() && !h.app.file_picker_busy(), "nothing is exported and no picker opens");
    let Some(Kind::Sheet(Sm::FlatPattern { status, profile, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("flat dialog") };
    assert!(status.as_deref().is_some_and(|s| s.starts_with("Nothing was exported")), "{status:?}");
    assert!(profile.as_ref().is_some_and(|p| p.read.is_err()));

    // The file is read again at each export: once it is mended, the same choice exports.
    std::fs::write(
        h.dir.join("example-laser.json"),
        r#"{"format": "solidcraft-dxf-profile", "roles": {"etch": {"layer": "MARK"}, "outline": {"layer": "LASER_CUT"}}}"#,
    )
    .unwrap();
    // The first click opens the export's options, the second exports.
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "Export DXF…"})).unwrap();
    h.frames(3);
    assert!(exported_dxf(&h).is_some_and(|dxf| dxf.contains("LASER_CUT")));
    // Dropping the profile takes the last export's message with it.
    h.step(&json!({"widget": "Use standard layers"})).unwrap();
    h.frames(2);
    let Some(Kind::Sheet(Sm::FlatPattern { status, profile, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("flat dialog") };
    assert!(status.is_none() && profile.is_none(), "{status:?}");
    // A file that is not there is refused the same way.
    std::fs::remove_file(h.dir.join("example-laser.json")).unwrap();
    let choice = DxfProfileChoice::open(h.dir.join("example-laser.json").to_string_lossy().into_owned());
    assert!(choice.read.is_err());
    // A profile that changes nothing lists no role.
    assert!(dxf_profile_changes(&solidcraft_engine::io::DxfExportProfile::neutral()).is_empty());
}

#[test]
fn flat_pattern_islands_fit_before_the_actual_command_panel() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sketch.create", json!({"plane": "XY", "name": "Retain"})).unwrap();
        for x in [20, 60] {
            app.run("sketch.rectangle.two_point", json!({"p0": [x, 20], "p1": [x + 10, 30]})).unwrap();
        }
        app.run("sketch.finish", json!({})).unwrap();
        app.run(
            "solid.extrude",
            json!({"sketch": "Retain", "profiles": "all", "through_all": true, "direction": "symmetric", "operation": "intersect"}),
        )
        .unwrap();
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        assert_eq!(flat["outline"].as_array().unwrap().len(), 2);
        app.start("sheet.flat_pattern");
        let mut dialog = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::FlatPattern { data, .. }) = &mut dialog.kind else { panic!("flat dialog") };
        *data = Some(Ok(flat));
        let viewport = Rect::from_min_max(pos2(250.0, crate::toolbar::APP_BAR_HEIGHT + crate::toolbar::RIBBON_HEIGHT), pos2(1400.0, 832.0));
        let browser = Rect::from_min_max(viewport.min, viewport.min + vec2(250.0, 450.0));
        let history = Rect::from_min_max(pos2(viewport.left(), viewport.bottom() - 40.0), viewport.max);
        if mode == crate::ui_kit::LayoutMode::Floating {
            app.shell.content = Some(Rect::from_min_max(pos2(browser.right(), viewport.top()), pos2(viewport.right(), history.top())));
        }
        let ctx = crate::fonts::test_context();
        let id = egui::Id::unique(("sc_dialog", "FLAT PATTERN"));
        let mut output = egui::FullOutput::default();
        for _ in 0..3 {
            output =
                ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), ..Default::default() }, |ui| {
                    crate::ui_kit::Panel::new("FLAT PATTERN", id, pos2(1400.0, 294.0), viewport, crate::frame::Side::Right, egui::Frame::NONE)
                        .width(360.0)
                        .window(&ctx)
                        .show(ui.ctx(), |ui| {
                            ui.label("Flat size: 50 × 10 × 2.5 mm");
                        });
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("island-fit")));
                    assert!(overlay(
                        &mut app,
                        &painter,
                        Rect::from_min_max(pos2(250.0, crate::toolbar::APP_BAR_HEIGHT + crate::toolbar::RIBBON_HEIGHT), pos2(1400.0, 832.0)),
                        &dialog
                    ));
                });
            output.textures_delta.clear();
        }
        let panel = ctx.memory(|m| m.area_rect(id)).unwrap();
        let outlines: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Path(p) if p.closed && p.fill == Color32::TRANSPARENT => Some(p),
                _ => None,
            })
            .collect();
        assert_eq!(outlines.len(), 2, "both retained islands are drawn");
        assert!(
            outlines.iter().flat_map(|p| &p.points).all(|p| p.x <= panel.left() - 19.0),
            "both complete islands must remain exposed before the command panel: {panel:?}"
        );
        if mode == crate::ui_kit::LayoutMode::Floating {
            assert!(
                outlines.iter().flat_map(|p| &p.points).all(|p| !browser.contains(*p) && !history.contains(*p)),
                "flat pattern fits clear of the shell cards"
            );
        }
    }
}

#[test]
fn coincident_top_and_bottom_pocket_depths_share_a_readable_annotation() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch":"Base"})).unwrap();
        app.run("sketch.create", json!({"plane":"XY","name":"Retain"})).unwrap();
        app.run("sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,30]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        app.run("solid.extrude", json!({"sketch":"Retain","distance":1,"start_offset":0.5,"operation":"intersect"})).unwrap();
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        assert_eq!(flat["cutouts"], json!([]));
        assert_eq!(flat["pockets"].as_array().unwrap().len(), 2);
        let doc = app.session.doc.to_json();
        app.start("sheet.flat_pattern");
        let mut dialog = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::FlatPattern { data, .. }) = &mut dialog.kind else { panic!("flat dialog") };
        *data = Some(Ok(flat));
        let ctx = crate::fonts::test_context();
        let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("coincident-pocket-test")));
            assert!(overlay(&mut app, &painter, Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)), &dialog));
        });
        let labels: Vec<_> =
            crate::test_support::text_shapes(&output).map(|text| text.galley.text()).filter(|text| text.contains("pocket:")).collect();
        assert_eq!(labels.len(), 1, "coincident depths must not overwrite one another");
        assert!(labels[0].contains("Top pocket: 1.00 mm deep"));
        assert!(labels[0].contains("Bottom pocket: 0.50 mm deep"));
        assert!(labels[0].contains('\n'));
        assert_eq!(app.session.doc.to_json(), doc);
    }
}

#[test]
fn pocket_export_button_uses_the_picker_and_preserves_depth_layers() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY","name":"Base"})),
            ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]})),
            ("sketch.finish", json!({})),
            ("sheet.flange", json!({"sketch":"Base"})),
            ("sketch.create", json!({"plane":"XY","name":"Pocket"})),
            ("sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,30]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch":"Pocket","distance":1,"operation":"cut"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        let path = h.dir.join("picked-pocket.dxf");
        let chosen = path.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert!(name.ends_with("-Body1.dxf"));
            assert_eq!(extensions, &["dxf"]);
            Box::pin(std::future::ready(Some(chosen.clone())))
        }));
        h.app.start("sheet.flat_pattern");
        h.settle();
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"dialog:sheet_dxf:options"}})).unwrap();
        assert!(!path.exists(), "opening the options does not export");
        h.step(&json!({"click":{"handle":"dialog:sheet_dxf:save"}})).unwrap();
        let exported = std::fs::read_to_string(&path).expect("actual Export DXF button writes the picker destination");
        assert!(exported.contains("POCKET_BOTTOM_Z0.000000_TO_1.000000_MM"));
        assert!(exported.contains("OUTLINE"));
        assert_eq!(h.app.session.undo.len(), undo, "export does not alter the part");
        assert!(h.app.dialog.is_some(), "export keeps the flat viewer open");
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn bend_table_picker_writes_the_current_body() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20})).unwrap();
        let body = app.session.model.state().surface_sheets[0].body.clone();
        let path = std::env::temp_dir().join(format!("solidcraft-bend-table-{}.csv", std::process::id()));
        let output = path.to_string_lossy().into_owned();
        let chosen = output.clone();
        app.services.pick_save = Some(Box::new(move |_, extensions| {
            assert_eq!(extensions, &["csv"]);
            Box::pin(std::future::ready(Some(chosen.clone())))
        }));
        let undo = app.session.undo.len();
        assert_eq!(export_flat(&mut app, &body, None), "Choose an export file…");
        crate::file_picker::tick(&mut app, &crate::fonts::test_context());
        assert_eq!(app.status.as_ref().map(|s| &s.0), Some(&format!("Exported {output}")));
        let contents = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(contents.lines().count(), 2);
        assert!(contents.contains(",90.000000000,up,2.500000000,"), "{contents}");
        assert_eq!(app.session.undo.len(), undo);
    }
}

/// The rule manager's shape selector: picked in the dialog, the shape reaches the rule and the part
/// made with it, and the dialog shows it the next time.
#[test]
fn rules_dialog_picks_the_corner_relief_shape() {
    use solidcraft_engine::doc::develop::{CornerRelief, JointKind, Relief};
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app
            .run(
                "sheet.manage_rules",
                json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
            )
            .unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 90]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        h.app.run("sheet.flange", json!({"edges": [[60, 0, 2], [120, 45, 2], [60, 90, 2], [0, 45, 2]], "height": 20, "angle": "72 deg"})).unwrap();
        // The tray's corners relieved with a round (a corner's relief belongs to the two bends that
        // meet there, and is cut from the flat wherever it reaches; the flat-first sheet drew it
        // in the base's outline), and the shape the open dialog shows.
        let rounds = |app: &SolveApp| {
            let state = app.session.model.state();
            state.surface_sheets.last().map(|s| s.sheet.corners.iter().filter(|c| c.relief == CornerRelief::Round).count())
        };
        let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Sheet(Sm::Rules { relief, .. })) => Some(*relief),
            _ => None,
        };
        assert_eq!(rounds(&h.app), Some(0));
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some(0), "a rule starts with the notch");
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape:Round"}})).unwrap();
        assert_eq!(shown(&h.app), Some(1));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        assert_eq!(h.app.session.doc.sheet_rule(None).corner_relief_shape, "round");
        assert_eq!(rounds(&h.app), Some(4), "one round at each corner of the tray");
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some(1), "the dialog shows the rule's shape");
        // The tear: no relief in the base, both ends of all four bends torn.
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape:Tear"}})).unwrap();
        assert_eq!(shown(&h.app), Some(3));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        assert_eq!(h.app.session.doc.sheet_rule(None).corner_relief_shape, "tear");
        // Both ends of a bend are its joint's: each of the four bends is torn at both its corners.
        let torn = h.app.session.model.state().surface_sheets.last().map(|s| {
            s.sheet
                .joints
                .iter()
                .filter(|j| matches!(&j.kind, JointKind::Bend(b) if matches!(b.relief, (Relief::Tear { .. }, Relief::Tear { .. }))))
                .count()
        });
        assert_eq!((rounds(&h.app), torn), (Some(0), Some(4)));
    }
}

/// The rule manager's angle display: picked in the dialog, it reaches the rule and the bend notes
/// of the part made with it, and the dialog shows it the next time.
#[test]
fn rules_dialog_sets_how_bend_angles_read() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "bend_radius": "1 mm", "active": true})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "58 deg"})).unwrap();
        let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Sheet(Sm::Rules { angles, .. })) => Some(*angles),
            _ => None,
        };
        let note = |app: &mut SolveApp| {
            let dxf = app.session.execute("sheet.export_dxf", &json!({"bend_notes": true})).unwrap();
            dxf["dxf"].as_str().unwrap_or_default().lines().map(str::trim).find(|l| l.starts_with("B1 ")).map(str::to_string)
        };
        assert_eq!(note(&mut h.app).as_deref(), Some("B1 UP 58%%d R1"));
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some(0), "a rule starts with bend angles");
        h.step(&json!({"click": {"handle": "dialog:Angle Display"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Angle Display:Included"}})).unwrap();
        assert_eq!(shown(&h.app), Some(1));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        assert_eq!(h.app.session.doc.sheet_rule(None).angle_display, "included");
        assert_eq!(note(&mut h.app).as_deref(), Some("B1 UP 122%%d R1"));
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some(1), "the dialog shows the rule's display");
        // Back to bend angles; the rule's other values are as they were.
        h.step(&json!({"click": {"handle": "dialog:Angle Display"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Angle Display:Bend"}})).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        let rule = h.app.session.doc.sheet_rule(None);
        assert_eq!((rule.angle_display.as_str(), rule.thickness.as_str()), ("bend", "2 mm"));
        assert_eq!(note(&mut h.app).as_deref(), Some("B1 UP 58%%d R1"));
    }
}

/// The rule manager's unfold choice: Bend Deduction with a chart's 90° value reaches the rule and
/// the flat pattern, the dialog shows both the next time, and K Factor takes the rule back.
#[test]
fn rules_dialog_unfolds_from_a_press_brake_charts_90_degree_value() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "90 deg"})).unwrap();
        let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Sheet(Sm::Rules { unfold, values, .. })) => Some((*unfold, values.last().cloned().unwrap_or_default())),
            _ => None,
        };
        let allowance = |app: &mut SolveApp| app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"][0]["allowance"].as_f64();
        // K 0.5, R 1, T 2 at 90°: π/2 · (1 + 1) = π.
        assert!((allowance(&mut h.app).unwrap_or(f64::NAN) - std::f64::consts::PI).abs() < 1e-9);
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some((0, String::new())), "a rule starts unfolding from its K-factor");
        h.step(&json!({"click": {"handle": "dialog:Unfold"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Unfold:Bend Deduction"}})).unwrap();
        // The 90° field starts at the deduction K 0.5 gives, BD90 = 2·(1 + 2) − π, so switching alone
        // changes nothing and shows no error: OK stays on.
        // In full: the field is saved as it stands when the user types nothing over it.
        let prefilled = shown(&h.app).map(|(unfold, value)| (unfold, crate::length_input::eval(&h.app.session.doc, &value, ValueKind::Length)));
        assert!(
            matches!(&prefilled, Some((1, Ok(value))) if (value - (6.0 - std::f64::consts::PI)).abs() < 1e-11),
            "prefilled from the rule's K-factor: {prefilled:?}"
        );
        h.frames(2);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(1.0), "no error before the user types");
        // The chart's BD90 3.2 mm: BA90 = 2·(1 + 2) − 3.2 = 2.8 mm.
        if let Some(Kind::Sheet(Sm::Rules { values, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && let Some(last) = values.last_mut()
        {
            *last = "3.2 mm".into();
        }
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        let rule = h.app.session.doc.sheet_rule(None);
        assert_eq!((rule.unfold_method.as_str(), rule.unfold_value.as_str(), rule.k_factor.as_str()), ("deduction", "3.2 mm", "0.5"));
        assert!((allowance(&mut h.app).unwrap_or(f64::NAN) - 2.8).abs() < 1e-9);
        h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
        h.frames(3);
        assert_eq!(shown(&h.app), Some((1, "3.2 mm".into())), "the dialog shows the rule's unfold choice and value");
        // Deduction to allowance converts the value: BA90 = 6 − 3.2 = 2.8 mm, the same part.
        h.step(&json!({"click": {"handle": "dialog:Unfold"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Unfold:Bend Allowance"}})).unwrap();
        assert_eq!(shown(&h.app), Some((2, "2.8 mm".into())), "converted to the equivalent allowance");
        // Back to the K-factor: the K Factor field takes the K the chart's value works out to,
        // (2.8/(π/2) − 1)/2, not the 0.5 the rule had stored, so the part stays as it is.
        h.step(&json!({"click": {"handle": "dialog:Unfold"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Unfold:K Factor"}})).unwrap();
        h.step(&json!({"widget": "OK"})).unwrap();
        let back = h.app.session.doc.sheet_rule(None);
        assert_eq!((back.unfold_method.as_str(), back.unfold_value.as_str()), ("k_factor", ""), "a K Factor rule keeps no 90° value");
        let k = back.k_factor.parse::<f64>().unwrap_or(f64::NAN);
        assert!((k - (2.8 / std::f64::consts::FRAC_PI_2 - 1.0) / 2.0).abs() < 1e-11, "{}", back.k_factor);
        assert!((allowance(&mut h.app).unwrap_or(f64::NAN) - 2.8).abs() < 1e-9);
    }
}

/// OK on the prefilled 90° value, with nothing typed over it, saves the part as it was: the field
/// holds the value in full, not rounded for show (K 0.5, R 1, T 2: the allowance stays π).
#[test]
fn rules_dialog_saves_an_unedited_prefilled_90_degree_value_in_full() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sheet.manage_rules", json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "active": true})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20, "angle": "90 deg"})).unwrap();
    h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Unfold"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Unfold:Bend Deduction"}})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(h.app.session.doc.sheet_rule(None).unfold_method, "deduction");
    let allowance = h.app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"][0]["allowance"].as_f64();
    assert!((allowance.unwrap_or(f64::NAN) - std::f64::consts::PI).abs() < 1e-9, "{allowance:?}");
}

/// Switching the Unfold choice keeps the part whichever way it goes (#6794): a value left by an
/// earlier choice is not read as the new one's, a chart's value becomes the K Factor field, and
/// `Thickness` in the bend radius is the rule's thickness.
#[test]
fn switching_the_unfold_choice_keeps_the_part_whichever_way_it_goes() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let doc = solidcraft_engine::doc::Document::default();
    let (k_factor, deduction, allowance) = (unfold_index("k_factor"), unfold_index("deduction"), unfold_index("allowance"));
    let mm = |text: &str| crate::length_input::eval(&doc, text, ValueKind::Length).unwrap_or(f64::NAN);
    let rule = |k: &str, radius: &str| vec!["2 mm".to_string(), k.to_string(), radius.to_string()];

    // K 0.5, R 1, T 2: BD90 = 6 − π, BA90 = π. Deduction, back to K Factor, then Allowance: the
    // deduction left in the hidden field is not handed on as an allowance.
    let (mut main, mut extra) = (rule("0.5", "1 mm"), vec![String::new()]);
    switch_unfold(&doc, &mut main, &mut extra, k_factor, deduction);
    assert!((mm(&extra[0]) - (6.0 - PI)).abs() < 1e-11, "{}", extra[0]);
    switch_unfold(&doc, &mut main, &mut extra, deduction, k_factor);
    assert_eq!(main[1], "0.5", "the K Factor field already says this K: left as typed");
    switch_unfold(&doc, &mut main, &mut extra, k_factor, allowance);
    assert!((mm(&extra[0]) - PI).abs() < 1e-11, "{}", extra[0]);

    // A chart's BD90 3.2 mm is K (2.8/(π/2) − 1)/2, about 0.3913, not the 0.5 in the K Factor
    // field: K Factor takes it, and Bend Deduction again shows the 3.2 mm as it was typed.
    let (mut main, mut extra) = (rule("0.5", "1 mm"), vec!["3.2 mm".to_string()]);
    switch_unfold(&doc, &mut main, &mut extra, deduction, k_factor);
    let k = main[1].parse::<f64>().unwrap_or(f64::NAN);
    assert!((k - (2.8 / FRAC_PI_2 - 1.0) / 2.0).abs() < 1e-11, "{}", main[1]);
    switch_unfold(&doc, &mut main, &mut extra, k_factor, deduction);
    assert_eq!(extra[0], "3.2 mm");
    // A K typed over it since then counts: the 3.2 mm no longer says the rule's K-factor.
    main[1] = "0.5".into();
    switch_unfold(&doc, &mut main, &mut extra, deduction, k_factor);
    main[1] = "0.4".into();
    switch_unfold(&doc, &mut main, &mut extra, k_factor, deduction);
    assert!((mm(&extra[0]) - (6.0 - FRAC_PI_2 * (1.0 + 0.4 * 2.0))).abs() < 1e-11, "{}", extra[0]);

    // The default rule's bend radius, `Thickness`, is the rule's 2 mm: BD90 = 2·(2 + 2) − π/2·(2 + 1).
    let (mut main, mut extra) = (rule("0.5", "Thickness"), vec![String::new()]);
    switch_unfold(&doc, &mut main, &mut extra, k_factor, deduction);
    assert!((mm(&extra[0]) - (8.0 - 1.5 * PI)).abs() < 1e-11, "{}", extra[0]);

    // A value no K-factor from 0 to 1 gives is the rule's error to report: nothing is rewritten.
    let (mut main, mut extra) = (rule("0.5", "1 mm"), vec!["9 mm".to_string()]);
    switch_unfold(&doc, &mut main, &mut extra, deduction, k_factor);
    assert_eq!((main[1].as_str(), extra[0].as_str()), ("0.5", "9 mm"));
}

/// The rule manager's card widens to fit its longest label, as feature cards do (#10620): at
/// 1280×720 "Bend Deduction at 90°" and "Bend Allowance at 90°" drew as "Bend Deduction a…", and
/// the card widens no further than its labels need. It widens only while a 90° row shows: a rule
/// that unfolds from its K-factor, as every rule did before, keeps the card's fixed width.
#[test]
fn the_rule_managers_card_fits_its_90_degree_labels() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
    h.frames(3);
    let card = |h: &crate::scenario::Harness| h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dialog", "SHEET METAL RULES")))).map(|r| r.width());
    let plain = card(&h).expect("the rules card");
    for (choice, label) in [(1, "Bend Deduction at 90°"), (2, "Bend Allowance at 90°")] {
        if let Some(Kind::Sheet(Sm::Rules { unfold, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *unfold = choice;
        }
        h.frames(4);
        let drawn: Vec<String> = h
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text.starts_with(&label[..12]) => {
                    Some(text.galley.rows.iter().map(|row| row.text()).collect::<String>())
                }
                _ => None,
            })
            .collect();
        assert!(drawn.iter().any(|t| t == label), "{label} drawn whole: {drawn:?}");
        let wide = card(&h).unwrap_or(plain);
        assert!(wide > plain && wide <= plain * 1.5, "{label}: card {wide} from {plain}");
        // Wider, it is still a manager card: its header keeps the collapse arrow.
        assert!(crate::scenario::handle_at("dialog:collapse").is_some(), "{label}: the header's collapse arrow");
        // Back on K Factor the card is the width it was.
        if let Some(Kind::Sheet(Sm::Rules { unfold, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *unfold = 0;
        }
        h.frames(4);
        assert_eq!(card(&h), Some(plain), "the K Factor card keeps its fixed width after {label}");
    }
}

/// The rule manager's rectangular relief, on a base whose corners are not square: the shape and
/// the size the dialog shows reach the part, the bends and the flat pattern.
#[test]
fn the_rule_manager_relieves_a_corner_that_is_not_square() {
    use solidcraft_engine::doc::develop::CornerRelief;
    let mut h = crate::scenario::Harness::new();
    h.app
        .run(
            "sheet.manage_rules",
            json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "corner_relief": "8 mm", "active": true}),
        )
        .unwrap();
    // A rhombus whose corners are 60° and 120°, with a flange on each of its four edges.
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [120, 0], [165, 77.9422863406], [45, 77.9422863406]], "closed": true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app
        .run(
            "sheet.flange",
            json!({"edges": [[60, 0, 2], [142.5, 38.9711431703, 2], [105, 77.9422863406, 2], [22.5, 38.9711431703, 2]], "height": 38.6, "angle": "90 deg"}),
        )
        .unwrap();
    // The corners a relief cuts (a round or a square: a corner's relief belongs to the two bends
    // that meet there and is cut from the flat wherever it reaches; the flat-first sheet drew a
    // kite in its base's outline), and the bends' lengths in the flat pattern's bend table.
    let base = |app: &mut SolveApp| {
        let cut = app
            .session
            .model
            .state()
            .surface_sheets
            .last()
            .map(|s| s.sheet.corners.iter().filter(|c| matches!(c.relief, CornerRelief::Round | CornerRelief::Square)).count())?;
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).ok()?;
        let bends: Vec<f64> = flat["bends"].as_array()?.iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
        Some((cut, bends))
    };
    let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Sheet(Sm::Rules { relief, .. })) => Some(*relief),
        _ => None,
    };
    let (cut, notch_bends) = base(&mut h.app).expect("the sheet");
    assert_eq!(cut, 0, "the notch cuts nothing out of the flat");
    h.step(&json!({"start": "sheet.manage_rules"})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h.app), Some(0), "a rule starts with the notch");
    // The rectangular relief: the shape the dialog offers, and the size the rule carries.
    h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape:Rectangular"}})).unwrap();
    assert_eq!(shown(&h.app), Some(2));
    h.frames(3);
    assert!(h.app.preview.error.is_none(), "the preview: {:?}", h.app.preview.error);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(h.app.session.doc.sheet_rule(None).corner_relief_shape, "rectangular");
    assert_eq!(h.app.session.doc.sheet_rule(None).corner_relief, "8 mm");
    // A relief at each of the four corners: a parallelogram centered where the two zones' center
    // lines cross, c = 3 − π/2 in from both edges (the tangent lines R + T = 3 in, the zones
    // BA = π wide outside them), its sides along the two bends 4 from there. The notch ends each
    // zone square across from where the tangent lines cross, (π/2)/tan(α/2) along the bend past
    // the zones' crossing (α the corner's angle), and the relief's side along the other bend
    // crosses the bend's center line 4/sin α past it: each end is 4/sin α − (π/2)/tan(α/2)
    // shorter. Each bend has a 60° end and a 120° end, so it is
    // (4/sin 60° − (π/2)/tan 30°) + (4/sin 120° − (π/2)/tan 60°) = (16 − 2π)/√3 shorter (the
    // flat-first kite, set on the base's corner, took 4 off each end).
    let (cut, relieved) = base(&mut h.app).expect("the sheet");
    assert_eq!(cut, 4, "a relief at each corner of the base");
    let shorter = (16.0 - 2.0 * std::f64::consts::PI) / 3f64.sqrt();
    assert!(notch_bends.len() == 4 && relieved.len() == 4, "{notch_bends:?} and {relieved:?}");
    for (was, now) in notch_bends.iter().zip(&relieved) {
        assert!((was - now - shorter).abs() < 1e-6, "{notch_bends:?} and {relieved:?}: the bends are {shorter} mm shorter");
    }
    // The flat pattern is one loop, and the part folds.
    let flat = h.app.session.execute("sheet.flat_pattern", &json!({})).expect("the flat pattern");
    assert_eq!(flat["outline"].as_array().map(Vec::len), Some(1), "{flat}");
    assert_eq!(flat["cutouts"], json!([]), "{flat}");
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
}

/// The Flange dialog's relief rows: Rule (the default) and an empty size leave the relief to the rule,
/// a shape and a size reach the feature, Edit Feature shows them again, and Rule takes them back.
#[test]
fn flange_dialog_picks_a_corner_relief_of_its_own() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app
            .run(
                "sheet.manage_rules",
                json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "gap": "0.5 mm", "active": true}),
            )
            .unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 90]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let edges: Vec<Sel> =
            [[60.0, 0.0, 2.0], [0.0, 45.0, 2.0]].iter().filter_map(|p| edge_sel(&h.app.session, Vec3::new(p[0], p[1], p[2]))).collect();
        assert_eq!(edges.len(), 2);
        h.app.session.selection = edges;
        h.app.start("sheet.flange");
        h.frames(3);
        let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Sheet(Sm::Flange { relief, relief_size, .. })) => Some((*relief, relief_size.clone())),
            _ => None,
        };
        let relief = |app: &SolveApp| match &app.session.doc.features.last().map(|f| &f.kind) {
            Some(FeatureKind::SheetFlange { corner_relief_shape, corner_relief, .. }) => Some((corner_relief_shape.clone(), corner_relief.clone())),
            _ => None,
        };
        // Untouched, the dialog asks for nothing: the rule's relief.
        assert_eq!(shown(&h.app), Some((0, String::new())));
        let d = h.app.dialog.clone().unwrap();
        let c = apply_commands(&h.app, &d).unwrap();
        assert!(c[0].1.get("corner_relief_shape").is_none() && c[0].1.get("corner_relief").is_none(), "{}", c[0].1);
        // The optional overrides live in the collapsed Advanced group.
        h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
        // Round from the selector, 6 mm in the size row.
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Corner Relief Shape:Round"}})).unwrap();
        assert_eq!(shown(&h.app), Some((2, String::new())));
        if let Some(Kind::Sheet(Sm::Flange { relief_size, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *relief_size = "6 mm".into();
        }
        let d = h.app.dialog.clone().unwrap();
        let c = apply_commands(&h.app, &d).unwrap();
        assert_eq!((&c[0].1["corner_relief_shape"], &c[0].1["corner_relief"]), (&json!("round"), &json!("6 mm")));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        assert_eq!(relief(&h.app), Some((Some("round".into()), Some("6 mm".into()))));
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", h.app.session.model.results);
        // The corners relieved with a round: a corner's relief belongs to the two bends that meet
        // there and is cut from the flat wherever it reaches (the flat-first sheet drew it as an
        // arc of its base's outline). The two flanges make one corner, at the origin.
        let arcs = |app: &SolveApp| {
            app.session
                .model
                .state()
                .surface_sheets
                .last()
                .map(|s| s.sheet.corners.iter().filter(|c| c.relief == solidcraft_engine::doc::develop::CornerRelief::Round).count())
        };
        assert_eq!(arcs(&h.app), Some(1), "the round is cut at the one corner the two flanges make");
        // Edit Feature shows both again; Rule and an empty size take the feature back to the rule's relief.
        let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        let mut e = edit_dialog(&h.app, id, None).unwrap();
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { relief: 2, relief_size, .. }) if relief_size == "6 mm"));
        let c = apply_commands(&h.app, &e).unwrap();
        assert_eq!((&c[0].1["params"]["corner_relief_shape"], &c[0].1["params"]["corner_relief"]), (&json!("round"), &json!("6 mm")));
        if let Kind::Sheet(Sm::Flange { relief, relief_size, .. }) = &mut e.kind {
            *relief = 0;
            relief_size.clear();
        }
        let commands = apply_commands(&h.app, &e).unwrap();
        run_all(&mut h.app, commands);
        assert_eq!(relief(&h.app), Some((None, None)));
        assert_eq!(arcs(&h.app), Some(0));
    }
}

/// The Flange dialog's Bend Relief Shape row: Rule (the default) leaves the shape to the rule, a
/// shape reaches the feature, Edit Feature shows it again, and Rule takes it back.
#[test]
fn flange_dialog_picks_a_bend_relief_shape_of_its_own() {
    let mut h = crate::scenario::Harness::new();
    h.app
        .run(
            "sheet.manage_rules",
            json!({"name": "AL2", "thickness": "2 mm", "k_factor": 0.5, "bend_radius": "1 mm", "relief_width": "2 mm", "relief_depth": "1 mm", "active": true}),
        )
        .unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [160, 0], [160, 30], [20, 30], [20, 60], [0, 60]], "closed": true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.session.selection = edge_sel(&h.app.session, Vec3::new(90.0, 30.0, 2.0)).into_iter().collect();
    assert_eq!(h.app.session.selection.len(), 1);
    h.app.start("sheet.flange");
    h.frames(3);
    if let Some(Kind::Sheet(Sm::Flange { height, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *height = "15 mm".into();
    }
    let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Sheet(Sm::Flange { bend_relief, .. })) => Some(*bend_relief),
        _ => None,
    };
    let saved = |app: &SolveApp| match &app.session.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::SheetFlange { bend_relief_shape, .. }) => Some(bend_relief_shape.clone()),
        _ => None,
    };
    // Untouched, the dialog asks for nothing: the rule's shape.
    assert_eq!(shown(&h.app), Some(0));
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    assert!(c[0].1.get("bend_relief_shape").is_none(), "{}", c[0].1);
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Bend Relief Shape"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Bend Relief Shape:Obround"}})).unwrap();
    assert_eq!(shown(&h.app), Some(2));
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(saved(&h.app), Some(Some("obround".into())));
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", h.app.session.model.results);
    // The flat's outline, as points: the obround's half round beside the bend's end takes many
    // more than the rectangular slot's square end.
    let points = |app: &mut SolveApp| {
        app.session.execute("sheet.flat_pattern", &json!({})).ok().and_then(|f| f["outline"][0].as_array().map(Vec::len)).unwrap_or(0)
    };
    let round = points(&mut h.app);
    // Edit Feature shows it again; Rule takes the feature back to the rule's rectangular slot.
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let mut e = edit_dialog(&h.app, id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { bend_relief: 2, .. })));
    if let Kind::Sheet(Sm::Flange { bend_relief, .. }) = &mut e.kind {
        *bend_relief = 0;
    }
    let commands = apply_commands(&h.app, &e).unwrap();
    run_all(&mut h.app, commands);
    assert_eq!(saved(&h.app), Some(None));
    let square = points(&mut h.app);
    assert!(square > 0 && round > square + 4, "{round} vs {square}");
}

#[test]
fn pocket_depth_labels_follow_inches_without_changing_flat_data() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("document.units", json!({"units":"in"})).unwrap();
        assert_eq!(super::pocket_label(&app, &json!({"side":"top","depth_mm":25.4*0.1234})).as_deref(), Some("Top pocket: 0.1234 in deep"));
        assert!(super::pocket_label(&app, &json!({"side":"top","depth_mm":-1})).is_none());
    }
}

/// Edges with an angle and/or a height of their own: the texts of the dialog's rows per edge
/// become `{point, angle?, height?}` edges while the others stay plain points; Edit Feature
/// brings them back and rebuilds the same flanges.
#[test]
fn edge_flanges_can_have_an_angle_and_a_height_of_their_own() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let edges: Vec<Sel> = [[50.0, 0.0, 2.5], [50.0, 60.0, 2.5], [0.0, 30.0, 2.5], [100.0, 30.0, 2.5]]
            .iter()
            .filter_map(|p| edge_sel(&app.session, Vec3::new(p[0], p[1], p[2])))
            .collect();
        assert_eq!(edges.len(), 4);
        let point = |i: usize| if let Sel::Edge { point, .. } = &edges[i] { *point } else { Vec3::ZERO };
        app.session.selection = edges.clone();
        app.start("sheet.flange");
        let mut d = app.dialog.clone().unwrap();
        if let Kind::Sheet(Sm::Flange { height, angle, own, .. }) = &mut d.kind {
            *height = "20 mm".into();
            *angle = "75 deg".into();
            // The second edge: its own angle; the fourth: both; the third: texts left blank.
            own.push((point(1), "100 deg".into(), String::new()));
            own.push((point(3), "90 deg".into(), "15 mm".into()));
            own.push((point(2), "  ".into(), String::new()));
        }
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(
            c[0].1["edges"],
            json!([pt(point(0)), {"point": pt(point(1)), "angle": "100 deg"}, pt(point(2)), {"point": pt(point(3)), "angle": "90 deg", "height": "15 mm"}]),
            "no text or a blank one: a plain point"
        );
        run_all(&mut app, c);
        let bends = app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].clone();
        let angles: Vec<f64> = bends.as_array().unwrap().iter().map(|b| b["angle_deg"].as_f64().unwrap().round()).collect();
        assert_eq!(angles, [75.0, 100.0, 75.0, 90.0], "{bends}");
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
        // Edit Feature: the edges and their own values come back, and OK rebuilds the same part.
        let f = app.session.doc.features.last().unwrap().clone();
        let mut e = edit_dialog(&app, f.id, None).unwrap();
        assert_eq!(e.inputs[0].items.len(), 4);
        let Kind::Sheet(Sm::Flange { own, .. }) = &e.kind else { panic!("not a flange dialog") };
        assert_eq!(own.len(), 2, "{own:?}");
        assert!(own.iter().any(|o| o.0.dist(point(1)) < 1e-9 && o.1 == "100 deg" && o.2.is_empty()), "{own:?}");
        assert!(own.iter().any(|o| o.0.dist(point(3)) < 1e-9 && o.1 == "90 deg" && o.2 == "15 mm"), "{own:?}");
        let volume = |app: &mut SolveApp| app.session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let before = volume(&mut app);
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        assert_eq!(c[0].1["params"]["edges"][1], json!({"point": pt(point(1)), "angle": "100 deg"}));
        assert_eq!(c[0].1["params"]["edges"][3]["height"], "15 mm");
        run_all(&mut app, c);
        let after = volume(&mut app);
        assert!((after - before).abs() < 1e-6 * before, "{after} vs {before}");
        // Taking edges out of the selection leaves each value with its edge.
        e.inputs[0].items.remove(2);
        e.inputs[0].items.remove(0);
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(
            c[0].1["params"]["edges"],
            json!([{"point": pt(point(1)), "angle": "100 deg"}, {"point": pt(point(3)), "angle": "90 deg", "height": "15 mm"}])
        );
    }
}

#[test]
fn unnamed_flange_edge_keeps_its_draft_across_another_hit_on_its_topology() {
    // A reference without a sheet source name still has a topology edge in the evaluated body.
    let app = SolveApp::new(Default::default(), Default::default());
    let mut references = FlangeReferences::default();
    let first = Vec3::new(1.0, 0.0, 0.0);
    let next = Vec3::new(8.0, 0.0, 0.0);
    let pick = |body: &str, index, point| Sel::Edge { body: body.into(), index, point };
    let mut own = vec![(first, "65 deg".into(), "18 mm".into())];
    let mut segments = vec![(first, Vec::new())];
    add_segment(&mut segments[0].1);
    references.refresh(&app, &[pick("Sheet", 7, first)], &mut own, &mut segments);
    let original = references.keys[0].clone();
    references.refresh(&app, &[pick("Other", 7, Vec3::ZERO), pick("Sheet", 7, next)], &mut own, &mut segments);
    assert_eq!(references.keys[1], original);
    assert_ne!(references.keys[0], original);
    assert_eq!(own[0], (next, "65 deg".into(), "18 mm".into()));
    assert_eq!(segments[0].0, next);
    assert_eq!(segments[0].1.len(), 1);
}

/// A three-sided tray with a height override and two individually authored corners.
fn open_tray_with_corner_drafts(app: &mut SolveApp) {
    app.run("sketch.create", json!({"plane":"XY","name":"Flange blank"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,60]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"sketch":"Flange blank","name":"Sheet blank"})).unwrap();
    let result = app
        .run(
            "sheet.flange",
            json!({
                "edges":[{"point":[50,0,0],"height":"22 mm"},[100,30,0],[50,60,0]],"height":"20 mm","name":"Tray flanges"
            }),
        )
        .unwrap();
    let feature = result["feature"].as_u64().unwrap();
    let state = app.session.model.state();
    let sheet = state.surface_sheets.iter().find(|s| (0..s.sheet.joints.len()).any(|j| s.bend_feature(j) == Some(feature))).unwrap();
    let (a, b) = {
        let pairs = sheet.corner_join_sources(state.body(&sheet.body).unwrap());
        (pairs[0].clone(), pairs[1].clone())
    };
    app.edit_feature(feature);
    let dialog = app.dialog.as_mut().unwrap();
    let Kind::Sheet(Sm::Flange { corners, .. }) = &mut dialog.kind else { panic!("expected edge flange") };
    *corners = vec![
        FlangeCorner { sources: a, kind: 0, overlap: String::new(), gap: "0.35 mm".into() },
        FlangeCorner { sources: b, kind: 1, overlap: "0.8 mm".into(), gap: "0.5 mm".into() },
    ];
}

/// Each edge owns both its override fields and split action. Reordering the picks or
/// selecting a different point on the same rim preserves the edge's authored height.
#[test]
fn edge_reference_cards_keep_overrides_with_their_rims_and_corner_actions_in_one_row() {
    let mut h = crate::scenario::Harness::new();
    open_tray_with_corner_drafts(&mut h.app);
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":2200}));
    h.frames(5);
    let split = crate::scenario::rect_of("dialog:action:split").expect("the edge with its own height is open");
    let header = crate::scenario::rects("dialog:card_header:").into_iter().map(|(_, r)| r).collect::<Vec<_>>();
    assert_eq!(header.len(), 5, "three selected edges and their two corner references");
    assert!(header[0].bottom() < split.center().y && split.center().y < header[1].top(), "split belongs to the first edge");
    let swap = crate::scenario::rect_of("dialog:corner_swap").unwrap();
    let chooser = crate::scenario::rect_of("dialog:segments:ui.surface_corner_type").unwrap();
    assert!(
        swap.right() <= chooser.left() && (swap.center().y - chooser.center().y).abs() <= 1.0,
        "direction precedes the corner type in the same row: {swap:?} {chooser:?}"
    );
    if let Some(path) = std::env::var_os("SOLIDCRAFT_FLANGE_PANEL_EVIDENCE") {
        crate::test_support::capture_tool_panel(&mut h.app, path);
    }
    let other_pick = edge_sel(&h.app.session, Vec3::new(25., 0., 0.)).unwrap();
    let next = h.app.dialog.as_mut().unwrap();
    next.inputs[0].items.remove(0);
    next.inputs[0].items.push(other_pick);
    h.frames(5);
    let d = h.app.dialog.as_ref().unwrap();
    let cmd = crate::dialogs::apply_commands(&h.app, d).unwrap();
    let edges = cmd[0].1["params"]["edges"].as_array().unwrap();
    assert_eq!(edges[2]["height"], "22 mm", "a different pick point on the same rim retains its override");
    assert_eq!(edges[2]["point"], json!([25., 0., 0.]));
    assert!(edges[0].is_array() && edges[1].is_array(), "the other two references retain the common height");
    let source = edge_point_list(&d.inputs)[2];
    let d = h.app.dialog.as_mut().unwrap();
    // Split the same edge with the override, giving each half its own bend.
    let Kind::Sheet(Sm::Flange { segments, .. }) = &mut d.kind else { panic!("expected edge flange") };
    let slot = segments_slot(segments, source);
    let list = &mut segments[slot].1;
    add_segment(list);
    add_segment(list);
    list[0].angle = "55 deg".into();
    list[0].height = "16 mm".into();
    list[1].angle = "80 deg".into();
    list[1].height = "22 mm".into();
    h.frames(5);
    if let Some(path) = std::env::var_os("SOLIDCRAFT_FLANGE_SEGMENTS_EVIDENCE") {
        crate::test_support::capture_tool_panel(&mut h.app, path);
    }
    h.frames(2);
    for segment in ["Segment 1", "Segment 2"] {
        let rect = |name: String| crate::scenario::rect_of(&name).unwrap_or_else(|| panic!("missing {name}"));
        let heading = rect(format!("dialog:heading:{segment}"));
        let delete = rect(format!("dialog:button:{segment}:Delete"));
        let from = rect(format!("dialog:widget:{segment} from"));
        let to = rect(format!("dialog:widget:{segment} to"));
        let angle = rect(format!("dialog:widget:{segment} angle"));
        assert_eq!(heading.center().y, delete.center().y);
        assert!(heading.right() <= delete.left() && heading.bottom() <= from.top());
        assert_eq!(from.center().y, to.center().y);
        assert!(from.right() < to.left() && to.bottom() <= angle.top());
    }
}

/// Resizing the actual Flange editor preserves the rim and its overrides while its
/// range endpoints reflow. Keyboard edits still reach the same segment.
#[test]
fn split_flange_keeps_its_bindings_when_the_panel_narrows() {
    fn evidence(h: &mut crate::scenario::Harness, name: &str) {
        let Some(dir) = std::env::var_os("SOLIDCRAFT_FLANGE_RESPONSIVE_EVIDENCE") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let screen = h.ctx.content_rect();
        crate::icons::clear_texture_cache(&h.ctx);
        let mut frame = h.ctx.run_ui(egui::RawInput { screen_rect: Some(screen), focused: true, ..Default::default() }, |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        });
        let mut textures = std::collections::HashMap::from([(egui::TextureId::default(), h.ctx.fonts(|fonts| fonts.image()))]);
        crate::ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
        frame.textures_delta.clear();
        crate::ui_kit::test_raster(&h.ctx, frame.shapes, frame.pixels_per_point, screen, &textures)
            .save(dir.join(format!("flange-split-{name}.png")))
            .unwrap();
    }

    let mut h = crate::scenario::Harness::new();
    let feature = two_stretch_flange(&mut h);
    h.app.edit_feature(feature);
    let dialog = h.app.dialog.as_mut().unwrap();
    let source = edge_point_list(&dialog.inputs)[0];
    let Kind::Sheet(Sm::Flange { own, .. }) = &mut dialog.kind else { panic!("expected edge flange") };
    let slot = own_slot(own, source);
    own[slot].2 = "24 mm".into();
    let commands = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let expected = commands(&h);
    assert_eq!(expected[0].1["params"]["edges"][0]["height"], "24 mm");
    let rect = |name| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("missing {name}"));
    let mut previous_focus = None;
    // Narrow, the card lies along the view's bottom, from the view's middle down to History: 900
    // points give its body room for the rim's edge down to the segment's end (267 for 247 points).
    let [(from, to), (narrow_from, narrow_to)] = [(1280, 720, "regular"), (240, 900, "compact")].map(|(width, height, name)| {
        h.call("ui.resize", json!({"width":width,"height":height}));
        h.frames(5);
        if previous_focus.is_some() {
            assert_eq!(h.ctx.memory(|m| m.focused()), previous_focus, "resizing keeps the active endpoint");
        }
        h.step(&json!({"widget":"Segment 1 from"})).unwrap();
        let body = rect("dialog:body:viewport");
        let edge_to_end = rect("dialog:flange:edge:1").union(rect("dialog:widget:Segment 1 to"));
        h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":body.center().y - edge_to_end.center().y,"unit":"point"}));
        for _ in 0..120 {
            if !h.ctx.input(|input| input.is_scrolling()) {
                break;
            }
            h.frame();
        }
        let from = rect("dialog:widget:Segment 1 from");
        let to = rect("dialog:widget:Segment 1 to");
        assert!(body.contains_rect(from.union(to)), "{name}: both endpoints must be visible after scrolling: {from:?}, {to:?}, {body:?}");
        assert!(rect("dialog:flange:edge:1").top() < rect("dialog:Edge 1 height").top());
        assert!(rect("dialog:Edge 1 height").bottom() <= rect("dialog:heading:Segment 1").top());
        assert!(rect("dialog:heading:Segment 1").bottom() <= from.top());
        assert!(to.bottom() <= rect("dialog:widget:Segment 1 angle").top());
        let focused = h.ctx.memory(|m| m.focused()).expect("the selected range editor");
        assert_eq!(*previous_focus.get_or_insert(focused), focused, "the same endpoint keeps its editor ID");
        assert_eq!(commands(&h), expected);
        evidence(&mut h, name);
        (from, to)
    });
    h.run(&json!([{"key":"A","cmd":true},{"text":"0.00"}])).unwrap();
    assert_eq!(restored_stretches(&h)[0][0], ("0.00".to_owned(), "0.3".to_owned()));
    assert_eq!(commands(&h), expected);
    assert_eq!(from.center().y, to.center().y, "regular: {from:?}, {to:?}");
    assert!(from.right() < to.left());
    assert!(narrow_from.bottom() <= narrow_to.top(), "compact: {narrow_from:?}, {narrow_to:?}");
    assert_eq!(narrow_from.left(), narrow_to.left());
}

/// A second host can discover collapsed children, edit a nested action, and reorder picks
/// without an egui context. Reference keys continue to identify the same authored geometry.
#[test]
fn flange_body_exposes_reference_edits_to_a_headless_host() {
    use crate::dialogs::tool_body::{Picks, ToolBody, describe};
    use solidcraft_ui_intent::form::{Control, Element, Field};

    #[derive(Default)]
    struct Host {
        paths: Vec<String>,
        reference_cards: Vec<(String, String)>,
        reorder: bool,
        activate: String,
        activations: usize,
        pick_count: usize,
    }

    impl Host {
        fn walk(&mut self, parent: &str, fields: Vec<Field<'_>>) {
            for field in fields {
                let path = format!("{parent}/{}", field.id);
                let activate = field.enabled && path == self.activate;
                self.paths.push(path.clone());
                match field.element {
                    Element::Section { children, .. } => self.walk(&path, children),
                    Element::Reference { children, .. } => {
                        self.reference_cards.push((parent.into(), path.clone()));
                        self.walk(&path, children);
                    }
                    Element::Group { children, delete, .. } => {
                        if activate {
                            *delete.clicked = true;
                            self.activations += 1;
                        }
                        self.walk(&path, children);
                    }
                    Element::Control(Control::Icons { leading: Some(action), .. }) if activate && action.visible => {
                        *action.clicked = true;
                        self.activations += 1;
                    }
                    _ => {}
                }
            }
        }

        fn inspect(&mut self, app: &mut SolveApp, dialog: &mut Dialog) {
            self.paths.clear();
            self.reference_cards.clear();
            self.pick_count = 0;
            self.activations = 0;
            describe(app, dialog, self);
            assert_eq!(self.pick_count, 1);
            for key in ["/flange_edges", "/flange_corners", "/name"] {
                assert_eq!(self.paths.iter().filter(|path| *path == key).count(), 1, "{key}");
            }
            assert_eq!(self.activations, usize::from(!self.activate.is_empty()), "{}", self.activate);
        }

        fn cards(&self, section: &str) -> Vec<String> {
            let parent = format!("/{section}");
            self.reference_cards.iter().filter(|(p, _)| p == &parent).map(|(_, key)| key.clone()).collect()
        }
    }

    impl ToolBody for Host {
        fn picks(&mut self, mut picks: Picks<'_>) {
            self.pick_count += 1;
            let [source] = picks.inputs() else { panic!("expected a single source input") };
            assert!(source.multi);
            assert_eq!(source.accept, PROFILES | EDGES | CURVES);
            assert_eq!(source.items.len(), 3);
            if self.reorder {
                assert!(!picks.reorder(0, 3, 0));
                assert!(picks.reorder(0, 0, 2));
                self.reorder = false;
            }
        }

        fn fields(&mut self, fields: Vec<Field<'_>>) {
            solidcraft_ui_intent::form::validate(&fields).unwrap();
            self.walk("", fields);
        }
    }

    let mut app = SolveApp::new(Session::default(), Services::default());
    open_tray_with_corner_drafts(&mut app);
    let mut dialog = app.dialog.take().unwrap();
    let mut host = Host::default();
    host.inspect(&mut app, &mut dialog);
    let edges = host.cards("flange_edges");
    let corners = host.cards("flange_corners");
    assert_eq!((edges.len(), corners.len()), (3, 2));
    assert!(host.paths.contains(&"/flange_advanced/sm_flange_radius".into()));
    for edge in &edges {
        assert!(host.paths.contains(&format!("{edge}/override_height")));
        assert!(host.paths.contains(&format!("{edge}/split")));
    }

    let params = |app: &SolveApp, dialog: &Dialog| apply_commands(app, dialog).unwrap()[0].1["params"].clone();
    let before = params(&app, &dialog);
    host.reorder = true;
    host.inspect(&mut app, &mut dialog);
    let mut reordered = edges.clone();
    reordered.rotate_left(1);
    assert_eq!(host.cards("flange_edges"), reordered);
    let after_reorder = params(&app, &dialog);
    let mut expected_edges = before["edges"].as_array().unwrap().clone();
    expected_edges.rotate_left(1);
    assert_eq!(after_reorder["edges"], json!(expected_edges));
    assert_eq!(before["corners"], after_reorder["corners"]);

    let Kind::Sheet(Sm::Flange { corners: drafts, .. }) = &dialog.kind else { panic!("expected flange") };
    let mut expected = drafts.clone();
    let overlap = expected.iter_mut().find(|c| c.kind == 1).unwrap();
    let mut key = overlap.sources.each_ref().map(ToString::to_string);
    key.sort();
    let corner = format!("/flange_corners/corner:{}:{}", key[0], key[1]);
    assert!(corners.contains(&corner));
    overlap.sources.swap(0, 1);
    host.activate = format!("{corner}/sm_corner_type");
    host.inspect(&mut app, &mut dialog);
    let Kind::Sheet(Sm::Flange { corners: drafts, segments, .. }) = &mut dialog.kind else { panic!("expected flange") };
    assert_eq!(drafts, &expected, "only the overlap direction changes");

    let last = *edge_point_list(&dialog.inputs).last().unwrap();
    let slot = segments_slot(segments, last);
    let rows = &mut segments[slot].1;
    for height in ["11 mm", "12 mm", "13 mm"] {
        add_segment(rows);
        rows.last_mut().unwrap().height = height.into();
    }
    let ids = [rows[0].id, rows[1].id, rows[2].id];
    let [first, middle, last] = ids.map(|id| format!("{}/stretch_{id}_heading", edges[0]));
    let before = params(&app, &dialog);
    host.activate.clear();
    host.inspect(&mut app, &mut dialog);
    for (group, id) in [&first, &middle, &last].into_iter().zip(ids) {
        for role in ["range", "angle", "height", "way"] {
            let child = format!("{group}/stretch_{id}_{role}");
            assert!(host.paths.contains(&child), "{child}");
        }
    }
    host.activate = middle.clone();
    host.inspect(&mut app, &mut dialog);
    host.activate.clear();
    host.inspect(&mut app, &mut dialog);
    assert!(host.paths.contains(&first) && host.paths.contains(&last) && !host.paths.contains(&middle));
    let after = params(&app, &dialog);
    let mut expected = before["edges"].as_array().unwrap().clone();
    let rows = expected[2]["segments"].as_array_mut().unwrap();
    rows.remove(1);
    rows[0]["to"] = rows[1]["from"].clone();
    assert_eq!(after["edges"], json!(expected), "the previous stretch covers the removed one; the other edges keep every value");
}

/// The Flange dialog's Further Bends make the command's `then` (#4094): a flap with two bends is
/// one flange command, one body and one undo step, and a bend with no height is refused.
#[test]
fn further_bends_in_the_flange_dialog_make_one_chained_flap() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sheet.flange", json!({"edges": [[0, 30, 2.5]], "height": 30})).unwrap();
        let features = app.session.doc.features.len();
        let end = edge_sel(&app.session, Vec3::new(1.25, 0.0, 15.0)).expect("the wall's end edge");
        app.session.selection = vec![end];
        app.start("sheet.flange");
        let mut d = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::Flange { height, angle, then, .. }) = &mut d.kind else { panic!("not a flange dialog") };
        *height = "30 mm".into();
        *angle = "45 deg".into();
        // A bend added with the button starts at 45° and 20 mm; give the first a height of its own.
        then.push(("45 deg".into(), String::new(), false));
        assert!(apply_commands(&app, &d).is_err(), "a bend needs a height");
        let Kind::Sheet(Sm::Flange { then, .. }) = &mut d.kind else { panic!("not a flange dialog") };
        then[0].1 = "50 mm".into();
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].1["then"], json!([{"height": "50 mm", "angle": "45 deg"}]));
        // A bend that turns the other way says so, against the flange's own side.
        let Kind::Sheet(Sm::Flange { then, .. }) = &mut d.kind else { panic!("not a flange dialog") };
        then.push(("45 deg".into(), "30 mm".into(), true));
        assert_eq!(
            apply_commands(&app, &d).unwrap()[0].1["then"],
            json!([{"height": "50 mm", "angle": "45 deg"}, {"height": "30 mm", "angle": "45 deg", "flip": true}])
        );
        let Kind::Sheet(Sm::Flange { then, .. }) = &mut d.kind else { panic!("not a flange dialog") };
        then.pop();
        run_all(&mut app, c);
        assert_eq!(app.session.model.state().bodies.len(), 1, "the flap is part of the sheet");
        assert_eq!(app.session.doc.features.len(), features + 2, "one flange per bend");
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
        // A dialog with no further bends sends no `then`.
        app.session.selection = vec![edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).expect("an edge")];
        app.dialog = None;
        app.start("sheet.flange");
        let d = app.dialog.clone().unwrap();
        assert!(apply_commands(&app, &d).unwrap()[0].1.get("then").is_none());
    }
}

/// The Add bend button and a further bend's bin work in the real dialog.
#[test]
fn add_bend_and_remove_bend_buttons_work() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[0, 30, 2.5]], "height": 30})).unwrap();
    h.app.session.selection = vec![edge_sel(&h.app.session, Vec3::new(1.25, 0.0, 15.0)).expect("the wall's end edge")];
    h.step(&json!({"start": "sheet.flange"})).unwrap();
    h.frames(6);
    let bends = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Sheet(Sm::Flange { then, .. }) => then.clone(),
        _ => panic!("not a flange dialog"),
    };
    assert!(bends(&h).is_empty(), "no further bends to start with");
    for want in 1..=2 {
        h.step(&json!({"widget": "Add bend"})).unwrap();
        h.frames(3);
        assert_eq!(bends(&h).len(), want);
    }
    assert_eq!(bends(&h)[0], ("45 deg".to_string(), "20 mm".to_string(), false));
    h.step(&json!({"click": {"handle": "dialog:button:Bend 2:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(bends(&h).len(), 1, "the bin takes one bend out");
}

/// The Flange dialog's Height From row: Outer Sharp (the default) asks for nothing, Inner Sharp
/// reaches the feature, and Edit Feature shows it again.
#[test]
fn flange_dialog_measures_the_height_from_the_chosen_datum() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"layout":mode}));
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let edges: Vec<Sel> = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
        assert_eq!(edges.len(), 1);
        h.app.session.selection = edges;
        h.app.start("sheet.flange");
        h.frames(3);
        let shown = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Sheet(Sm::Flange { height_from, .. })) => Some(*height_from),
            _ => None,
        };
        assert_eq!(shown(&h.app), Some(0));
        let d = h.app.dialog.clone().unwrap();
        let c = apply_commands(&h.app, &d).unwrap();
        assert!(c[0].1.get("height_from").is_none(), "{}", c[0].1);
        h.step(&json!({"click": {"handle": "dialog:Height From"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Height From:Inner Sharp"}})).unwrap();
        assert_eq!(shown(&h.app), Some(1));
        let d = h.app.dialog.clone().unwrap();
        let c = apply_commands(&h.app, &d).unwrap();
        assert_eq!(c[0].1["height_from"], json!("inner"), "{}", c[0].1);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        let saved = |app: &SolveApp| match app.session.doc.features.last().map(|f| &f.kind) {
            Some(FeatureKind::SheetFlange { height_from, .. }) => height_from.clone(),
            _ => None,
        };
        assert_eq!(saved(&h.app).as_deref(), Some("inner"));
        // Edit Feature shows Inner Sharp; Tangent then reaches the feature.
        let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        let mut e = edit_dialog(&h.app, id, None).unwrap();
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { height_from: 1, .. })));
        let c = apply_commands(&h.app, &e).unwrap();
        assert_eq!(c[0].1["params"]["height_from"], json!("inner"));
        if let Kind::Sheet(Sm::Flange { height_from, .. }) = &mut e.kind {
            *height_from = 2;
        }
        let commands = apply_commands(&h.app, &e).unwrap();
        run_all(&mut h.app, commands);
        assert_eq!(saved(&h.app).as_deref(), Some("tangent"));
    }
}

/// The Flange dialog's Bend Offset: empty (the default) asks for nothing, a length reaches the
/// feature, Edit Feature shows it again, and emptying it takes the offset away.
#[test]
fn flange_dialog_moves_the_bend_out_by_the_bend_offset() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let edges: Vec<Sel> = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
    assert_eq!(edges.len(), 1);
    h.app.session.selection = edges;
    h.app.start("sheet.flange");
    h.frames(3);
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    assert!(c[0].1.get("offset").is_none(), "{}", c[0].1);
    if let Some(Kind::Sheet(Sm::Flange { offset, position, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = "3 mm".into();
        *position = POSITIONS.iter().position(|p| *p == "outside").unwrap();
    }
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].1["offset"], json!("3 mm"), "{}", c[0].1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let saved = |app: &SolveApp| match app.session.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::SheetFlange { offset, .. }) => offset.clone(),
        _ => None,
    };
    assert_eq!(saved(&h.app).as_deref(), Some("3 mm"));
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let mut e = edit_dialog(&h.app, id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { offset, .. }) if offset == "3 mm"));
    if let Kind::Sheet(Sm::Flange { offset, .. }) = &mut e.kind {
        offset.clear();
    }
    let commands = apply_commands(&h.app, &e).unwrap();
    run_all(&mut h.app, commands);
    assert_eq!(saved(&h.app), None);
}

#[test]
fn inch_flange_bend_offset_is_a_length_in_the_design_units() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.session.selection = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
    h.app.start("sheet.flange");
    h.frames(3);
    if let Some(Kind::Sheet(Sm::Flange { offset, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = "0.125".into();
    }
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].1["offset"], json!("0.125 in"), "{}", c[0].1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let e = edit_dialog(&h.app, id, None).unwrap();
    let c = apply_commands(&h.app, &e).unwrap();
    assert_eq!(c[0].1["params"]["offset"], json!("0.125 in"), "{}", c[0].1);
}

/// The Flange dialog's set-back and extension rows: empty (the default) asks for nothing, a length
/// reaches the feature, Edit Feature shows it again, and in an inch design a bare number is inches.
#[test]
fn flange_dialog_set_backs_and_extensions_reach_the_feature_and_come_back() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.session.selection = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
    h.app.start("sheet.flange");
    h.frames(3);
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    for (key, _) in FLANGE_ENDS {
        assert!(c[0].1.get(key).is_none(), "{key}: {}", c[0].1);
    }
    if let Some(Kind::Sheet(Sm::Flange { ends, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        ends[0] = "2 mm".into();
        ends[3] = "4 mm".into();
    }
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let saved = serde_json::to_value(h.app.session.doc.features.last().map(|f| f.kind.clone())).unwrap_or_default();
    assert_eq!((saved["start_setback"].as_str(), saved["end_extension"].as_str()), (Some("2 mm"), Some("4 mm")), "{saved}");
    assert!(saved.get("end_setback").is_none() && saved.get("start_extension").is_none(), "{saved}");
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let e = edit_dialog(&h.app, id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { ends, .. }) if ends[0] == "2 mm" && ends[1].is_empty() && ends[3] == "4 mm"));
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let mut e = edit_dialog(&h.app, id, None).unwrap();
    if let Kind::Sheet(Sm::Flange { ends, .. }) = &mut e.kind {
        ends[1] = "0.125".into();
    }
    let c = apply_commands(&h.app, &e).unwrap();
    assert_eq!(c[0].1["params"]["end_setback"], json!("0.125 in"), "{}", c[0].1);
    assert_eq!(c[0].1["params"]["start_setback"], json!("2 mm"), "{}", c[0].1);
}

/// The Flange dialog's Bend Position offers material outside and tangent, and Edit Feature shows them again.
#[test]
fn flange_dialog_offers_material_outside_and_tangent_bend_positions() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.session.selection = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
    h.app.start("sheet.flange");
    h.frames(3);
    h.step(&json!({"click": {"handle": "dialog:Bend Position"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Bend Position:Material Outside"}})).unwrap();
    let d = h.app.dialog.clone().unwrap();
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].1["position"], json!("material_outside"), "{}", c[0].1);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
    let mut e = edit_dialog(&h.app, id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { position: 3, .. })));
    if let Kind::Sheet(Sm::Flange { position, .. }) = &mut e.kind {
        *position = 4;
    }
    let commands = apply_commands(&h.app, &e).unwrap();
    assert_eq!(commands[0].1["params"]["position"], json!("tangent"));
    run_all(&mut h.app, commands);
    let saved = match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(FeatureKind::SheetFlange { position, .. }) => position.clone(),
        _ => String::new(),
    };
    assert_eq!(saved, "tangent");
}

/// Thicken takes the faces that make the sheet and the edges that bend more faces onto them, on
/// the faces' body: it has no box for a body or for faces to skip. Edit Feature opens on Thicken,
/// with the faces and the edges back.
#[test]
fn thicken_takes_the_faces_picked_and_the_bend_edges() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"})).unwrap();
    s.execute("solid.shell", &json!({"faces": [[50, 30, 30]], "thickness": 2})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.start("sheet.convert");
    let mut d = app.dialog.clone().unwrap();
    let (form, inputs) = from_body_form(1);
    (d.kind, d.inputs) = (Kind::Sheet(form), inputs);
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Faces", "Bend Edges", "Engrave Faces"]);
    assert_eq!(apply_commands(&app, &d).unwrap_err(), "select the faces to thicken first");
    // The floor alone: one face, its body, and no `bends`.
    d.inputs[0].items = face_sel(&app.session, Vec3::new(50.0, 30.0, 0.0)).into_iter().collect();
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("bends").is_none() && c[0].1.get("faces").is_none() && c[0].1["body"] == json!("Tray"), "{}", c[0].1);
    assert_eq!(c[0].1["face"], json!([50.0, 30.0, 0.0]));
    let edges: Vec<Sel> = [[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]]
        .iter()
        .filter_map(|p| edge_sel(&app.session, Vec3::new(p[0], p[1], p[2])))
        .collect();
    d.inputs[1].items = edges;
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((c[0].0.as_str(), c[0].1.get("skip")), ("sheet.convert", None));
    assert_eq!(c[0].1["bends"], json!([[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]]));
    run_all(&mut app, c);
    let bends = |app: &mut SolveApp| app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].as_array().map(Vec::len);
    assert_eq!(bends(&mut app), Some(4));
    // Edit Feature: the body, the four edges and the face are back in their rows, and OK
    // rebuilds the sheet.
    let f = app.session.doc.features.last().unwrap().clone();
    let e = edit_dialog(&app, f.id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Convert { thicken: true, side: 0, .. })));
    assert_eq!(e.inputs.iter().map(|i| (i.label, i.items.len())).collect::<Vec<_>>(), [("Faces", 1), ("Bend Edges", 4), ("Engrave Faces", 0)]);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"]["bends"].as_array().map(Vec::len), Some(4));
    run_all(&mut app, c);
    assert_eq!(bends(&mut app), Some(4));
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
}

/// Convert (#6748) fixes no face: it takes the body, the edges that bend and the faces it skips,
/// the material's side and whether the body is kept; a solid tray converts with its top skipped,
/// beside the block it was made from. Edit Feature brings all of it back.
#[test]
fn convert_takes_the_body_its_bends_and_the_faces_it_skips() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.start("sheet.convert");
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Body", "Bend Edges", "Skip Faces", "Engrave Faces"]);
    assert!(apply_commands(&app, &d).is_err(), "nothing to convert without a body");
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    if let Kind::Sheet(Sm::Convert { side, .. }) = &mut d.kind {
        *side = 1;
    }
    d.inputs[1].items = [[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]]
        .iter()
        .filter_map(|p| edge_sel(&app.session, Vec3::new(p[0], p[1], p[2])))
        .collect();
    d.inputs[2].items = face_sel(&app.session, Vec3::new(50.0, 30.0, 30.0)).into_iter().collect();
    let c = apply_commands(&app, &d).unwrap();
    let p = &c[0].1;
    assert!(p.get("face").is_none() && p.get("engrave").is_none() && p["direction"] == json!("outside"), "{p}");
    assert_eq!((p["bends"].as_array().map(Vec::len), p["skip"].as_array().map(Vec::len)), (Some(4), Some(1)));
    // Faces picked to engrave go to the command as `engrave`, which reads them; none here.
    d.inputs[3].items = face_sel(&app.session, Vec3::new(50.0, 0.0, 15.0)).into_iter().collect();
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["engrave"], json!([[50.0, 0.0, 15.0]]), "{}", c[0].1);
    d.inputs[3].items.clear();
    // Inside is the default, and goes unsaid.
    if let Kind::Sheet(Sm::Convert { side, .. }) = &mut d.kind {
        *side = 0;
    }
    let c = apply_commands(&app, &d).unwrap();
    assert!(c[0].1.get("direction").is_none());
    // Replacing the body is the default, and goes unsaid; Keep Original Body sends it.
    assert!(c[0].1.get("keep_body").is_none(), "{}", c[0].1);
    if let Kind::Sheet(Sm::Convert { keep_body, .. }) = &mut d.kind {
        *keep_body = true;
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["keep_body"], json!(true), "{}", c[0].1);
    run_all(&mut app, c);
    let names: Vec<String> = app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Block (2)", "Block"], "the block stays beside its sheet");
    let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
    assert_eq!(flat["bends"].as_array().map(Vec::len), Some(4), "{flat}");
    // Edit Feature as the app opens it: rolled back to before the conversion, where the skipped
    // face still is.
    let f = app.session.doc.features.last().unwrap().clone();
    app.edit_feature(f.id);
    let e = app.dialog.clone().unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Convert { thicken: false, side: 0, keep_body: true, .. })));
    assert_eq!(e.inputs.iter().map(|i| i.items.len()).collect::<Vec<_>>(), [1, 4, 1, 0]);
}

/// A 100 x 60 x 30 `Block` and an `Other` beside it, under a rule 2 mm thick bent to 2 mm.
fn two_blocks() -> Session {
    let mut s = solidcraft_engine_app::session();
    s.execute("sheet.manage_rules", &json!({"name": "Two", "thickness": 2, "bend_radius": 2, "k_factor": 0.44, "active": true})).unwrap();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"})).unwrap();
    s.execute("solid.box", &json!({"corner": [200, 0, 0], "length": 100, "width": 60, "height": 30, "body_name": "Other"})).unwrap();
    s
}

/// `First`, 100 x 60 x 30, and `Second`, 80 x 60 x 30, touching it along x = 100: the shared face
/// and its edges lie on both. Edit Feature on a sheet made from `Second` finds each saved pick on
/// `Second`, and OK with nothing changed leaves both bodies as they were: `First` 180000, and the
/// shared face 2 mm thick, 60 x 30 x 2 = 3600. It took them on `First`, whose body it then made
/// into the sheet.
#[test]
fn editing_a_sheet_made_from_one_of_two_touching_bodies_stays_on_that_body() {
    let volumes = |app: &mut SolveApp| {
        let m = app.session.execute("inspect.measure", &json!({})).unwrap();
        let of = |name: &str| m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!(name)).and_then(|b| b["volume_mm3"].as_f64());
        assert_eq!(m["bodies"].as_array().unwrap().len(), 2, "{m}");
        (of("First").unwrap(), of("Second").unwrap())
    };
    for params in [
        json!({"body": "Second", "face": [100, 30, 15]}),
        json!({"body": "Second", "face": [100, 30, 15], "bends": [[100, 30, 0]]}),
        json!({"body": "Second", "skip": [[100, 30, 15]], "bends": [[140, 0, 0], [180, 30, 0], [140, 60, 0]]}),
        json!({"body": "Second", "skip": [[140, 30, 30]], "bends": [[100, 30, 0], [140, 0, 0], [180, 30, 0], [140, 60, 0]]}),
    ] {
        let mut h = crate::scenario::Harness::new();
        let s = &mut h.app.session;
        s.execute("sheet.manage_rules", &json!({"name": "Two", "thickness": 2, "bend_radius": 2, "k_factor": 0.44, "active": true})).unwrap();
        s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "First"})).unwrap();
        s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 80, "width": 60, "height": 30, "operation": "new", "body_name": "Second"}))
            .unwrap();
        s.execute("sheet.convert", &params).unwrap();
        let before = volumes(&mut h.app);
        assert!((before.0 - 180_000.0).abs() < 1e-6, "{params}: {before:?}");
        if params.get("bends").is_none() {
            assert!((before.1 - 3_600.0).abs() < 1e-6, "{params}: {before:?}");
        }
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(id);
        h.settle();
        let e = h.app.dialog.clone().unwrap();
        let picks: usize =
            ["face", "skip", "bends"].iter().map(|k| params[*k].as_array().map_or(0, |a| if *k == "face" { 1 } else { a.len() })).sum();
        let on: Vec<&str> = e
            .inputs
            .iter()
            .flat_map(|i| &i.items)
            .filter_map(|x| match x {
                Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(on, vec!["Second"; picks], "{params}");
        h.step(&json!({"widget": "OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{params}: {:?}", h.app.dialog);
        let after = volumes(&mut h.app);
        assert!((after.0 - before.0).abs() < 1e-6 && (after.1 - before.1).abs() < 1e-6, "{params}: {before:?} became {after:?}");
    }
}

/// The three mode buttons stay where they are while the form under them scrolls: a tray picked
/// under Convert says to use Recognize above, with the refusal under it, in a window too low for
/// the whole form.
#[test]
fn the_modes_of_a_sheet_from_a_body_stay_in_view_over_a_form_that_scrolls() {
    use crate::scenario::{count_of, rect_of};
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"})).unwrap();
    h.app.run("solid.shell", json!({"faces": [[50, 30, 30]], "thickness": 2, "direction": "inside"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.resize", json!({"width": 1280, "height": 520}));
    h.app.start("sheet.convert");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Tray".into() }];
    h.settle();
    h.frames(30);
    let modes = || FROM_BODY.map(|(.., target)| rect_of(target).unwrap_or_else(|| panic!("no {target}")));
    let body = || rect_of("dialog:body:viewport").unwrap();
    let before = modes();
    assert!(count_of("dialog:body:content_height").unwrap() > f64::from(body().height()) + 1.0, "the form scrolls");
    let over = |h: &crate::scenario::Harness| {
        let card = h.app.viewport.dialog_rect.unwrap();
        modes().iter().all(|m| card.contains_rect(*m) && m.bottom() <= body().top())
    };
    assert!(over(&h), "{:?} over {:?}", modes(), body());
    for turn in [-2000.0, 2000.0] {
        let at = body().center();
        h.call("ui.scroll", json!({"x": at.x, "y": at.y, "delta": turn}));
        h.frames(30);
        assert!(over(&h) && modes() == before, "{:?} over {:?}, before {before:?}", modes(), body());
    }
    h.step(&json!({"click": {"handle": "dialog:sheet_from:recognize"}})).unwrap();
    h.settle();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Sheet(Sm::Recognize { .. })));
}

/// Two faces selected before the command are the two faces to thicken. They went to Skip Faces,
/// so the sheet was every face of the block but those two. With a body selected it is Convert, of
/// that body.
#[test]
fn faces_selected_first_are_the_ones_thickened() {
    let mut app = SolveApp::new(two_blocks(), Services::default());
    let (top, front) = (Vec3::new(50.0, 30.0, 30.0), Vec3::new(50.0, 0.0, 15.0));
    app.session.selection = [top, front].iter().filter_map(|p| face_sel(&app.session, *p)).collect();
    app.start("sheet.convert");
    let mut d = app.dialog.clone().unwrap();
    assert!(matches!(&d.kind, Kind::Sheet(Sm::Convert { thicken: true, .. })));
    assert_eq!(d.inputs.iter().map(|i| (i.label, i.items.len())).collect::<Vec<_>>(), [("Faces", 2), ("Bend Edges", 0), ("Engrave Faces", 0)]);
    assert_eq!(d.active, 0, "the next click is another face");
    // Faces of two bodies are two sheets.
    let mut both = d.clone();
    both.inputs[0].items.extend(face_sel(&app.session, Vec3::new(250.0, 30.0, 30.0)));
    assert!(apply_commands(&app, &both).unwrap_err().starts_with("Pick faces of one body"));
    d.inputs[1].items = edge_sel(&app.session, Vec3::new(50.0, 0.0, 30.0)).into_iter().collect();
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    // Two panels, 60 and 30 to their sharp corner, less twice the 4 mm from it to where the bend
    // starts, and the bend's quarter round at 2 + 0.44 x 2 mm.
    let flat = app.session.execute("sheet.flat_pattern", &json!({"body": "Block"})).unwrap();
    assert_eq!(flat["bends"].as_array().map(Vec::len), Some(1), "{flat}");
    let across = 60.0 + 30.0 - 2.0 * 4.0 + std::f64::consts::FRAC_PI_2 * 2.88;
    let size: Vec<f64> = flat["blank_size_mm"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    assert!((size[0] - 100.0).abs() < 1e-6 && (size[1] - across).abs() < 1e-6, "{size:?}, not 100 x {across}");

    let mut app = SolveApp::new(two_blocks(), Services::default());
    app.session.selection = vec![Sel::Body { name: "Other".into() }];
    app.start("sheet.convert");
    let d = app.dialog.as_ref().unwrap();
    assert!(matches!(&d.kind, Kind::Sheet(Sm::Convert { thicken: false, .. })));
    assert_eq!(d.inputs.iter().map(|i| (i.label, i.items.len())).collect::<Vec<_>>()[..2], [("Body", 1), ("Bend Edges", 0)]);
}

/// The three buttons at the top show each mode's own boxes. The body and the bend edges go along
/// to a mode that has none yet, and going back finds the picks as they were left.
#[test]
fn convert_thicken_and_recognize_each_have_their_own_boxes() {
    let mut h = crate::scenario::Harness::new();
    h.app.session = two_blocks();
    h.app.home.open = false;
    h.app.start("sheet.convert");
    h.frames(3);
    let boxes = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| (i.label, i.items.len())).collect::<Vec<_>>();
    let show = |h: &mut crate::scenario::Harness, mode: &str| {
        h.step(&json!({"click": {"handle": format!("dialog:sheet_from:{mode}")}})).unwrap();
        h.frames(2);
    };
    let edge = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 30.0)).unwrap();
    let face = face_sel(&h.app.session, Vec3::new(50.0, 30.0, 30.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![edge];
    h.frames(2);
    show(&mut h, "thicken");
    assert_eq!(boxes(&h), [("Faces", 0), ("Bend Edges", 1), ("Engrave Faces", 0)]);
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the faces take the next pick");
    let title = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Sheet(k) => solidcraft_ui_text::tr_label(k.title()).to_string(),
        _ => String::new(),
    };
    assert_eq!(title(&h), "Thicken to Sheet Metal");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![face.clone()];
    show(&mut h, "recognize");
    assert_eq!(boxes(&h), [("Body", 1), ("Bend Edges", 1), ("Skip Faces", 0)]);
    show(&mut h, "convert");
    assert_eq!(boxes(&h), [("Body", 1), ("Bend Edges", 1), ("Skip Faces", 0), ("Engrave Faces", 0)]);
    show(&mut h, "thicken");
    assert_eq!(boxes(&h), [("Faces", 1), ("Bend Edges", 1), ("Engrave Faces", 0)]);

    // Applied as Thicken, it opens on Thicken again and can be made a Convert.
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    run_all(&mut h.app, c);
    let made = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(made);
    h.frames(3);
    assert_eq!(boxes(&h), [("Faces", 1), ("Bend Edges", 1), ("Engrave Faces", 0)]);
    show(&mut h, "convert");
    assert_eq!(boxes(&h), [("Body", 1), ("Bend Edges", 1), ("Skip Faces", 0), ("Engrave Faces", 0)]);
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((c[0].0.as_str(), &c[0].1["command"], c[0].1["params"].get("face")), ("timeline.redefine", &json!("sheet.convert"), None));
    run_all(&mut h.app, c);
    assert!(matches!(h.app.session.doc.feature(made).unwrap().kind, FeatureKind::SheetSurfaceConvert { .. }));
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
}

/// One button opens the three modes: Recognize has none of its own, and the command search still
/// finds it, opening the dialog on it.
#[test]
fn convert_and_recognize_share_one_button() {
    let specs = solidcraft_engine_app::command_specs();
    let (create, _) = crate::workspace::layout("SHEET METAL", "CREATE", &specs).unwrap();
    assert!(create.iter().any(|c| c.id == "sheet.convert") && !create.iter().any(|c| c.id == "sheet.recognize"));
    let mut app = SolveApp::new(two_blocks(), Services::default());
    app.start("sheet.recognize");
    let Kind::Sheet(k) = &app.dialog.as_ref().unwrap().kind else { panic!("the sheet's dialog") };
    assert_eq!(from_body_mode(k), Some(2));
}

/// Recognize (#6748) takes a body that is sheet metal already, here a tray shelled 2 thick: it
/// sends a new rule's name, the rule it makes is the body's 2 mm, and Edit Feature brings the
/// body back. Convert says such a body is sheet metal already, and never says so of a surface
/// body.
#[test]
fn recognize_makes_the_bodys_rule_and_convert_points_to_it() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"})).unwrap();
    s.execute("solid.shell", &json!({"faces": [[50, 30, 30]], "thickness": 2})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Open"})).unwrap();
    let made = s.execute("sketch.line", &json!({"points": [[200, 40], [200, 0], [260, 0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let curves = made["created"]["curves"].clone();
    s.execute("surface.extrude", &json!({"sketch": "Open", "curves": curves, "distance": 50, "body_name": "Open"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    assert!(own_thickness(&app, "Tray").is_some_and(|t| (t - 2.0).abs() < 1e-9));
    assert_eq!(own_thickness(&app, "Open"), None, "a surface body is surfaces only");
    app.start("sheet.recognize");
    let mut d = app.dialog.clone().unwrap();
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Body", "Skip Faces"]);
    assert!(apply_commands(&app, &d).is_err(), "nothing to recognize without a body");
    d.inputs[0].items = vec![Sel::Body { name: "Tray".into() }];
    if let Kind::Sheet(Sm::Recognize { new_rule, .. }) = &mut d.kind {
        *new_rule = true;
    }
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["new_rule"], json!("Rule2"), "with no name typed, the next free one");
    if let Kind::Sheet(Sm::Recognize { name, .. }) = &mut d.kind {
        *name = "Tray rule".into();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((c[0].0.as_str(), c[0].1["new_rule"].clone(), c[0].1.get("rule")), ("sheet.recognize", json!("Tray rule"), None));
    run_all(&mut app, c);
    let made = app.session.doc.sheet.rules.iter().find(|r| r.name == "Tray rule").map(|r| r.thickness.clone());
    assert_eq!(made.as_deref(), Some("2 mm"));
    let f = app.session.doc.features.last().unwrap().clone();
    let e = edit_dialog(&app, f.id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Recognize { .. })));
    assert_eq!(e.inputs[0].items, vec![Sel::Body { name: "Tray".into() }]);
}

/// What the Recognize dialog reads follows the face it is given, as the command does (#6748).
/// The 100 x 60 x 30 tray shelled 2 thick inward reads 2.000 mm from its largest face with
/// another behind it. Picked on its rim at (1, 30, 30), the top of the wall x 0 … 2, it reads no
/// sheet: the only face level with the rim and facing back at it is the bottom, 30 behind, more
/// than a sixth of the rim's 116.6 across (√(100² + 60²) = 116.62; 6 · 30 = 180).
#[test]
fn recognize_reads_the_body_from_the_face_given() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"})).unwrap();
    s.execute("solid.shell", &json!({"faces": [[50, 30, 30]], "thickness": 2, "direction": "inside"})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let unpicked = measure_body(&app, "Tray", None, &[]).map(|m| measured_text(&m));
    assert!(unpicked.as_ref().is_ok_and(|t| t.contains("2.000")), "{unpicked:?}");
    let rim = measure_body(&app, "Tray", Some(Vec3::new(1.0, 30.0, 30.0)), &[]);
    assert!(rim.as_ref().is_err_and(|e| e.contains("no face behind it")), "{rim:?}");
}

/// A finished cover, 1.5 mm thick with a rounded window, picked under Convert: the window says it
/// is sheet metal already and Convert stays Convert, refusing it. Recognize, one click away,
/// keeps the body picked and starts on the active rule; its own thickness is picked as a new rule.
#[test]
fn a_body_that_is_sheet_metal_already_is_one_click_from_recognize() {
    let mut h = crate::scenario::Harness::new();
    for (id, p) in [
        ("sheet.manage_rules", json!({"name": "Test", "thickness": 2.5, "bend_radius": 2.5, "k_factor": 0.44, "active": true})),
        ("solid.box", json!({"length": 60, "width": 40, "height": 1.5, "body_name": "Cover"})),
        ("solid.box", json!({"corner": [20, 15, -1], "length": 20, "width": 10, "height": 4, "operation": "cut"})),
        ("solid.fillet", json!({"edges": [[20, 15, 0.75], [40, 15, 0.75], [40, 25, 0.75], [20, 25, 0.75]], "radius": 3})),
        ("select.clear", json!({})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.start("sheet.convert");
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Cover".into() }];
    h.settle();
    let kind = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Sheet(k) => k.clone(),
        other => panic!("{other:?}"),
    };
    assert!(matches!(kind(&h), Sm::Convert { thin: Some((_, Some(t))), .. } if (t - 1.5).abs() < 1e-9), "{:?}", kind(&h));
    let previewed = |h: &crate::scenario::Harness| h.app.session.preview(&apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap());
    let refused = previewed(&h).map(|_| ()).unwrap_err().to_string();
    assert!(refused.contains("Recognize it instead"), "{refused}");

    h.step(&json!({"click": {"handle": "dialog:sheet_from:recognize"}})).unwrap();
    h.settle();
    assert_eq!(picked_body(&h.app.dialog.as_ref().unwrap().inputs).as_deref(), Some("Cover"));
    assert!(matches!(kind(&h), Sm::Recognize { rule: 0, new_rule: false, measured: Some((_, Ok(_))), .. }), "{:?}", kind(&h));
    let thickness = |h: &crate::scenario::Harness| {
        let b = previewed(h).unwrap().after.body("Cover").unwrap().mesh().bounds();
        b.max.z - b.min.z
    };
    assert!((thickness(&h) - 2.5).abs() < 1e-6, "the active rule's: {}", thickness(&h));
    if let Kind::Sheet(Sm::Recognize { new_rule, name, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        (*new_rule, *name) = (true, "Cover stock".into());
    }
    h.settle();
    assert!((thickness(&h) - 1.5).abs() < 1e-6, "its own: {}", thickness(&h));
}

/// Flip Side makes the sheet from the body's other side. A 100 x 60 x 30 tray shelled 3 thick and
/// recognized with a 2 mm rule keeps its outside, 100 x 60 x 30. Flipped, it keeps its inside,
/// 94 x 54 and 27 deep: 2 mm of sheet round that is 98 x 58 x 29, the bottom at z = 1. The same
/// button turns it back, and Edit Feature shows it as it was saved. The tray's edges are sharp, so
/// the form asks which bend; a tray whose edges are all rounds asks nothing.
#[test]
fn recognize_flips_the_side_and_asks_for_bends_only_where_edges_are_sharp() {
    use crate::scenario::Harness;
    let mut h = Harness::new();
    h.app.run("sheet.manage_rules", json!({"name": "Two", "thickness": 2, "bend_radius": 2, "k_factor": 0.44, "active": true})).unwrap();
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"})).unwrap();
    h.app.run("solid.shell", json!({"faces": [[50, 30, 30]], "thickness": 3, "direction": "inside"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("sheet.recognize");
    h.settle();
    let boxes = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>();
    let flipped = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Sheet(Sm::Recognize { measured: Some((_, Ok(m))), .. }) => m.flipped,
        other => panic!("not read: {other:?}"),
    };
    let flip = |h: &mut Harness| {
        let Kind::Sheet(Sm::Recognize { face, measured: Some((_, Ok(m))), .. }) = &mut h.app.dialog.as_mut().unwrap().kind else {
            panic!("not read")
        };
        *face = if m.flipped { None } else { m.other };
        h.settle();
    };
    assert_eq!(boxes(&h), ["Body", "Skip Faces"], "nothing to bend before a body is picked");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Tray".into() }];
    h.settle();
    assert_eq!(boxes(&h), ["Body", "Bend Edges", "Skip Faces"]);
    let edges: Vec<Sel> = [[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]]
        .iter()
        .filter_map(|p| edge_sel(&h.app.session, Vec3::new(p[0], p[1], p[2])))
        .collect();
    assert_eq!(edges.len(), 4);
    h.app.dialog.as_mut().unwrap().inputs[1].items = edges;
    h.settle();
    let made = |h: &Harness| {
        let p = h.app.session.preview(&apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()).unwrap();
        let b = p.after.body("Tray").unwrap().mesh().bounds();
        [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
    };
    let near = |a: [f64; 6], b: [f64; 6]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    let outside = [0.0, 0.0, 0.0, 100.0, 60.0, 30.0];
    assert!(!flipped(&h) && near(made(&h), outside), "{:?}", made(&h));
    flip(&mut h);
    let inside = [1.0, 1.0, 1.0, 99.0, 59.0, 30.0];
    assert!(flipped(&h) && near(made(&h), inside), "{:?}", made(&h));
    // Saved flipped, it opens flipped, and the same edges bend.
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.app.dialog = None;
    run_all(&mut h.app, c);
    let id = h.app.session.doc.features.last().unwrap().id;
    let bends = |d: &Dialog| d.inputs.iter().find(|i| i.label == "Bend Edges").map_or(0, |i| i.items.len());
    let e = edit_dialog(&h.app, id, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Recognize { face: Some(_), .. })) && bends(&e) == 4);

    // Every edge a round: nothing is left to bend, and the form does not ask.
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Round"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 30, 0], [100, 30, 0]], "radius": 5})).unwrap();
    h.app.run("solid.shell", json!({"faces": [[50, 30, 30], [50, 0, 15], [50, 60, 15]], "thickness": 2, "direction": "inside"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("sheet.recognize");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Round".into() }];
    h.settle();
    assert!(!flipped(&h));
    assert_eq!(boxes(&h), ["Body", "Skip Faces"], "a channel whose two bends are modelled rounds");
}

/// The Path Flange dialog takes the edge and the path's sketch lines: one feature, one body,
/// and Edit Feature brings the edge and the path back.
#[test]
fn path_flange_dialog_follows_the_path() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sheet.flange", json!({"edges": [[0, 30, 2.5]], "height": 30})).unwrap();
        // A path across the wall's end edge: 30 mm out at 45°, then 30 mm on along the wall.
        let a = 30.0 / 2f64.sqrt();
        app.run("sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"})).unwrap();
        app.run("sketch.line", json!({"points": [[0, 0], [a, -a], [a + 30.0, -a]], "ids": ["p1", "p2"]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        let path = crate::open_meshing::session_world(&app.session).sketches.last().map(|ss| ss.feature);
        // A newer sketch with the same line ids: the picks name the path's sketch (#3726).
        app.run("sketch.create", json!({"plane": {"origin": [0, 0, 60], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Other"})).unwrap();
        app.run("sketch.line", json!({"points": [[50, 50], [60, 50], [60, 60]], "ids": ["p1", "p2"]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        let pick = |id: &str| Sel::SketchCurve { id: id.into(), sketch: path };
        let features = app.session.doc.features.len();
        app.start("sheet.path_flange");
        let mut d = app.dialog.clone().unwrap();
        assert!(apply_commands(&app, &d).is_err(), "no edge picked yet");
        d.inputs[0].items = vec![edge_sel(&app.session, Vec3::new(1.25, 0.0, 15.0)).expect("the wall's end edge")];
        assert!(apply_commands(&app, &d).is_err(), "no path picked yet");
        // One line picked takes the whole path, and the dialog shows the flanges it makes.
        d.inputs[1].items = vec![pick("p2")];
        path_chain(&app, &mut d.inputs);
        assert_eq!(d.inputs[1].items, vec![pick("p1"), pick("p2")], "in order along the path");
        let lengths = path_lengths(&app, &d.inputs);
        assert!(lengths.len() == 2 && lengths.iter().all(|l| (l - 30.0).abs() < 1e-6), "{lengths:?}");
        d.inputs[1].items = vec![pick("p1"), pick("p2")];
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].0, "sheet.path_flange");
        assert_eq!(c[0].1["curves"], json!(["p1", "p2"]));
        assert_eq!(c[0].1["sketch"], json!(path));
        run_all(&mut app, c);
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
        assert_eq!(app.session.doc.features.len(), features + 1, "one feature");
        assert_eq!(app.session.model.state().bodies.len(), 1, "the flap is part of the sheet");
        let f = app.session.doc.features.last().cloned().unwrap();
        let e = edit_dialog(&app, f.id, None).unwrap();
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Path { .. })));
        assert_eq!((e.inputs[0].items.len(), e.inputs[1].items.len()), (1, 2));
        assert_eq!(e.inputs[1].items, vec![pick("p1"), pick("p2")], "the path's own sketch");
        assert!(apply_commands(&app, &e).is_ok());
    }
}

/// The Tab dialog takes the profile of a sketch on the sheet's face: the profile joins the same
/// body, and Edit Feature brings the profile back.
#[test]
fn tab_dialog_joins_the_profile_to_the_sheet() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        app.run("sketch.create", json!({"plane": {"face": [50, 30, 2.5]}, "name": "Ear"})).unwrap();
        // From (30, 50) to (70, 90) on the top face: over its y = 60 edge by 30 mm.
        use solidcraft_engine::geom::prelude::*;
        let plane = app.session.model.state().sketches.last().map(|ss| ss.plane).unwrap();
        let (p0, p1) = (plane.to_local(cad_values::Vec3::new(30.0, 50.0, 2.5)), plane.to_local(cad_values::Vec3::new(70.0, 90.0, 2.5)));
        app.run("sketch.rectangle.two_point", json!({"p0": [p0.x, p0.y], "p1": [p1.x, p1.y]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        let ear = app.session.model.state().sketches.last().map(|ss| ss.feature).unwrap();
        // The face's projected outline parts the profile: the region past the y = 60 edge.
        let past = plane.to_local(cad_values::Vec3::new(50.0, 80.0, 2.5));
        let ss = crate::open_meshing::session_world(&app.session).sketch(ear).unwrap().clone();
        let index = ss.profiles.iter().position(|p| p.region.contains(cad_values::Vec2::new(past.x, past.y))).unwrap();
        app.start("sheet.tab");
        let mut d = app.dialog.clone().unwrap();
        assert!(matches!(&d.kind, Kind::Sheet(Sm::Tab {})));
        assert!(apply_commands(&app, &d).is_err(), "no profile picked yet");
        d.inputs[0].items = vec![Sel::Profile { sketch: ear, index }];
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c, vec![("sheet.tab".to_string(), json!({"sketch": ear, "profiles": [index], "exact_regions": true}))]);
        let features = app.session.doc.features.len();
        run_all(&mut app, c);
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
        assert_eq!(app.session.doc.features.len(), features + 1);
        assert_eq!(app.session.model.state().bodies.len(), 1, "the tab is part of the sheet");
        let f = app.session.doc.features.last().cloned().unwrap();
        let e = edit_dialog(&app, f.id, None).unwrap();
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Tab {})));
        assert_eq!(e.inputs[0].items, vec![Sel::Profile { sketch: ear, index }]);
        assert!(apply_commands(&app, &e).is_ok());
    }
}

/// A tab of every profile of its sketch (no `profiles`) edited with OK and the picks unchanged
/// stays every profile, so a profile added to the sketch later joins it too.
#[test]
fn an_unchanged_tab_edit_keeps_every_profile() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("sketch.create", json!({"plane": {"face": [50, 30, 2.5]}, "name": "Ear"})).unwrap();
    use solidcraft_engine::geom::prelude::*;
    let plane = app.session.model.state().sketches.last().map(|ss| ss.plane).unwrap();
    let (p0, p1) = (plane.to_local(cad_values::Vec3::new(30.0, 50.0, 2.5)), plane.to_local(cad_values::Vec3::new(70.0, 90.0, 2.5)));
    app.run("sketch.rectangle.two_point", json!({"p0": [p0.x, p0.y], "p1": [p1.x, p1.y]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.tab", json!({"sketch": "Ear"})).unwrap();
    let f = app.session.doc.features.last().cloned().unwrap();
    assert!(matches!(&f.kind, FeatureKind::SheetTab { profiles: ProfileSel::All, .. }), "{:?}", f.kind);
    let e = edit_dialog(&app, f.id, None).unwrap();
    assert!(!e.inputs[0].items.is_empty(), "the edit shows the profiles it takes");
    let c = apply_commands(&app, &e).unwrap();
    let [(cmd, p)] = <[(String, serde_json::Value); 1]>::try_from(c).unwrap();
    assert_eq!(cmd, "timeline.redefine");
    assert_eq!(p["params"]["profiles"], json!("all"), "{p}");
}

// ---- flat pattern navigation ----

fn flat_app(preset: &str, mode: crate::ui_kit::LayoutMode) -> SolveApp {
    let mut app = plate(mode);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
    app.start("sheet.flat_pattern");
    let Some(Kind::Sheet(Sm::FlatPattern { data, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("flat dialog") };
    *data = Some(Ok(flat));
    app.preferences.navigation.nav = preset.into();
    app.preferences.navigation.zoom_to_cursor = true;
    app
}

/// Same view in the flat plane: the Design viewport may anchor a zoom on the model's surface
/// (a little out of the plane), the flat view anchors on its plane.
fn same_view(a: &solidcraft_viewport::Camera, b: &solidcraft_viewport::Camera) -> bool {
    (a.target.x - b.target.x).abs() < 1e-3
        && (a.target.y - b.target.y).abs() < 1e-3
        && (a.distance - b.distance).abs() < 1e-9
        && a.yaw == b.yaw
        && a.pitch == b.pitch
}

fn frame(app: &mut SolveApp, ctx: &egui::Context, time: &mut f64, mods: egui::Modifiers, events: Vec<egui::Event>) {
    *time += 1.0 / 60.0;
    let events = std::iter::once(egui::Event::ModifiersChanged(mods)).chain(events).collect();
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        time: Some(*time),
        focused: true,
        events,
        ..Default::default()
    };
    crate::test_support::frame(ctx, raw, |ui| crate::viewport::show(app, ui));
}

/// The same pan and zoom input moves the flat pattern's view exactly as it moves the Design
/// viewport's camera, under every navigation preset, with and without reverse zoom and zoom to the
/// cursor. The flat view never orbits.
#[test]
fn flat_pattern_pans_and_zooms_like_the_design_viewport() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        use egui::{Event, Modifiers, PointerButton};
        let none = Modifiers::NONE;
        let chords = [none, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT];
        for preset in crate::prefs::NAV_PRESETS.iter().map(|p| p.id) {
            for (reverse, to_cursor) in [(false, true), (true, true), (false, false)] {
                let (flat_ctx, design_ctx) = (crate::fonts::test_context(), crate::fonts::test_context());
                let mut flat = flat_app(preset, mode);
                let mut design = flat_app(preset, mode);
                design.dialog = None;
                for app in [&mut flat, &mut design] {
                    app.preferences.navigation.zoom_reverse = reverse;
                    app.preferences.navigation.zoom_to_cursor = to_cursor;
                }
                let (mut ft, mut dt) = (0.0, 0.0);
                frame(&mut flat, &flat_ctx, &mut ft, none, vec![]);
                frame(&mut flat, &flat_ctx, &mut ft, none, vec![]);
                assert!(flat.flat_view.fitted);
                // The Design viewport starts from the flat view's camera: top-down, orthographic.
                design.cam = flat.flat_view.cam;
                design.ui.perspective = false;
                let design_before = flat.cam;
                let (mut panned, mut zoomed) = (0, 0);
                let at = pos2(300.0, 250.0);
                for button in [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary] {
                    for mods in chords {
                        let mode = crate::prefs::nav_mode(&flat, button.into_nav(), mods);
                        if !matches!(mode, Some(crate::viewport::NavMode::Pan | crate::viewport::NavMode::Zoom)) {
                            continue;
                        }
                        let before = flat.flat_view.cam;
                        let mut both = |events: Vec<Event>, mods: Modifiers, flat: &mut SolveApp, design: &mut SolveApp| {
                            frame(flat, &flat_ctx, &mut ft, mods, events.clone());
                            frame(design, &design_ctx, &mut dt, mods, events);
                        };
                        both(vec![Event::PointerMoved(at)], mods, &mut flat, &mut design);
                        both(vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }], mods, &mut flat, &mut design);
                        let mut p = at;
                        for _ in 0..5 {
                            p += vec2(14.0, -9.0);
                            both(vec![Event::PointerMoved(p)], mods, &mut flat, &mut design);
                        }
                        both(vec![Event::PointerButton { pos: p, button, pressed: false, modifiers: mods }], mods, &mut flat, &mut design);
                        for _ in 0..10 {
                            both(vec![], none, &mut flat, &mut design);
                        }
                        assert!(same_view(&flat.flat_view.cam, &design.cam), "{preset}: {button:?} drag with {mods:?} ({mode:?})");
                        assert_ne!(flat.flat_view.cam, before, "{preset}: {button:?} drag with {mods:?} moves the flat view");
                        if mode == Some(crate::viewport::NavMode::Pan) {
                            panned += 1
                        } else {
                            zoomed += 1
                        }
                        flat.flat_view.cam = before;
                        design.cam = before;
                    }
                }
                assert!(panned + zoomed >= 1, "{preset}: the preset has a pan or zoom drag");
                // The wheel zooms (to the cursor when asked), identically.
                let before = flat.flat_view.cam;
                let wheel = Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, 3.0),
                    modifiers: none,
                    phase: egui::TouchPhase::Move,
                };
                for (app, ctx, t) in [(&mut flat, &flat_ctx, &mut ft), (&mut design, &design_ctx, &mut dt)] {
                    frame(app, ctx, t, none, vec![Event::PointerMoved(at)]);
                    frame(app, ctx, t, none, vec![wheel.clone()]);
                    for _ in 0..30 {
                        frame(app, ctx, t, none, vec![]);
                    }
                }
                assert_ne!(flat.flat_view.cam.distance, before.distance, "{preset}: the wheel zooms the flat view");
                assert!(same_view(&flat.flat_view.cam, &design.cam), "{preset} reverse {reverse} cursor {to_cursor}: wheel zoom");
                assert_eq!(flat.flat_view.cam.distance < before.distance, !reverse, "{preset}: reverse zoom flips the wheel");
                if to_cursor {
                    assert!(flat.flat_view.cam.target.dist(before.target) > 1e-6, "{preset}: zoom to the cursor moves the target");
                }
                assert_eq!(flat.flat_view.cam.pitch, before.pitch);
                assert_eq!(flat.flat_view.cam.yaw, before.yaw);
                assert_eq!(flat.cam, design_before, "{preset}: the Design camera is untouched");
            }
        }
    }
}

/// The flat pattern is drawn flat whatever the model view's perspective setting says, so a drag
/// pans it and the wheel zooms it the same with perspective on as off.
#[test]
fn flat_pattern_pans_and_zooms_the_same_with_perspective_on() {
    use egui::{Event, Modifiers, PointerButton};
    let none = Modifiers::NONE;
    let [off, on] = [false, true].map(|perspective| {
        let mut app = flat_app("solidcraft", crate::ui_kit::LayoutMode::Docked);
        app.ui.perspective = perspective;
        app.ui.auto_ortho_faces = false;
        let ctx = crate::fonts::test_context();
        let mut t = 0.0;
        frame(&mut app, &ctx, &mut t, none, vec![]);
        frame(&mut app, &ctx, &mut t, none, vec![]);
        let (at, to) = (pos2(300.0, 250.0), pos2(360.0, 250.0));
        let button = PointerButton::Middle;
        frame(&mut app, &ctx, &mut t, none, vec![Event::PointerMoved(at)]);
        frame(&mut app, &ctx, &mut t, none, vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: none }]);
        frame(&mut app, &ctx, &mut t, none, vec![Event::PointerMoved(to)]);
        frame(&mut app, &ctx, &mut t, none, vec![Event::PointerButton { pos: to, button, pressed: false, modifiers: none }]);
        frame(
            &mut app,
            &ctx,
            &mut t,
            none,
            vec![Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 3.0),
                modifiers: none,
                phase: egui::TouchPhase::Move,
            }],
        );
        for _ in 0..30 {
            frame(&mut app, &ctx, &mut t, none, vec![]);
        }
        app.flat_view.cam
    });
    assert!(same_view(&off, &on), "off {:?} {}, on {:?} {}", off.target, off.distance, on.target, on.distance);
}

trait IntoNav {
    fn into_nav(self) -> crate::prefs::NavButton;
}
impl IntoNav for egui::PointerButton {
    fn into_nav(self) -> crate::prefs::NavButton {
        crate::prefs::NavButton::of_pointer(self)
    }
}

/// Input over the flat pattern, including orbit bindings, wheel and pinch, leaves the Design
/// camera and selection alone.
#[test]
fn design_camera_is_unchanged_while_the_flat_pattern_has_focus() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        use egui::{Event, Modifiers, PointerButton};
        let none = Modifiers::NONE;
        for preset in crate::prefs::NAV_PRESETS.iter().map(|p| p.id) {
            let ctx = crate::fonts::test_context();
            let mut app = flat_app(preset, mode);
            let mut t = 0.0;
            frame(&mut app, &ctx, &mut t, none, vec![]);
            let cam = app.cam;
            let at = pos2(300.0, 250.0);
            for button in [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary] {
                for mods in [none, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
                    frame(&mut app, &ctx, &mut t, mods, vec![Event::PointerMoved(at)]);
                    frame(&mut app, &ctx, &mut t, mods, vec![Event::PointerButton { pos: at, button, pressed: true, modifiers: mods }]);
                    for i in 1..6 {
                        frame(&mut app, &ctx, &mut t, mods, vec![Event::PointerMoved(at + vec2(14.0, -9.0) * i as f32)]);
                    }
                    frame(&mut app, &ctx, &mut t, mods, vec![Event::PointerButton { pos: at, button, pressed: false, modifiers: mods }]);
                }
            }
            let wheel = Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 3.0),
                modifiers: none,
                phase: egui::TouchPhase::Move,
            };
            frame(&mut app, &ctx, &mut t, none, vec![wheel]);
            frame(&mut app, &ctx, &mut t, none, vec![Event::Zoom(1.3)]);
            for _ in 0..30 {
                frame(&mut app, &ctx, &mut t, none, vec![]);
            }
            assert_eq!(app.cam, cam, "{preset}: the Design camera stays put under the flat pattern");
            assert!(app.session.selection.is_empty(), "{preset}: nothing underneath is selected");
            assert_eq!(app.flat_view.cam.pitch, app.flat_view.cam.pitch.clamp(1.5, 2.0), "{preset}: still looking straight down");
        }
    }
}

/// A plain drag in the flat pattern that ends over a panel draws no selection box and selects
/// nothing of the design hidden under the flat pattern (#25872).
#[test]
fn a_flat_pattern_drag_into_a_panel_selects_nothing_underneath() {
    use egui::{Event, Modifiers, PointerButton};
    let ctx = crate::fonts::test_context();
    let mut app = flat_app("fusion", crate::ui_kit::LayoutMode::Floating);
    app.shell.workspace_panels.insert("test:panel", Rect::from_min_size(pos2(20.0, 60.0), vec2(160.0, 200.0)));
    let (mut t, none) = (0.0, Modifiers::NONE);
    let (a, b) = (pos2(760.0, 560.0), pos2(100.0, 160.0));
    frame(&mut app, &ctx, &mut t, none, vec![]);
    frame(&mut app, &ctx, &mut t, none, vec![Event::PointerMoved(a)]);
    frame(&mut app, &ctx, &mut t, none, vec![Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: none }]);
    for k in 1..=8 {
        frame(&mut app, &ctx, &mut t, none, vec![Event::PointerMoved(a + (b - a) * (k as f32 / 8.0))]);
    }
    assert!(app.viewport.boxsel.is_none(), "no selection box in the flat pattern");
    frame(&mut app, &ctx, &mut t, none, vec![Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: none }]);
    frame(&mut app, &ctx, &mut t, none, vec![]);
    assert!(app.session.selection.is_empty(), "nothing underneath is selected");
}

/// Fit and Home frame the flat pattern (not the model), and leave the Design camera alone.
#[test]
fn fit_and_home_frame_the_flat_pattern() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let ctx = crate::fonts::test_context();
        let mut app = flat_app("fusion", mode);
        let mut t = 0.0;
        let none = egui::Modifiers::NONE;
        frame(&mut app, &ctx, &mut t, none, vec![]);
        let fitted = app.flat_view.cam;
        // The 100 x 60 pattern sits inside the view with room for the command panel.
        let scale = 600.0 / (2.0 * fitted.half_height());
        assert!(100.0 * scale < 800.0 && 60.0 * scale < 600.0 && 100.0 * scale > 200.0, "fits: {scale}");
        let design = app.cam;
        for view in ["fit", "home"] {
            app.flat_view.cam.pan(120.0, -80.0, 600.0);
            app.flat_view.cam.zoom_at(0.3, None);
            assert_ne!(app.flat_view.cam, fitted);
            app.run(if view == "fit" { "view.fit" } else { "view.home" }, json!({})).unwrap();
            frame(&mut app, &ctx, &mut t, none, vec![]);
            assert!(
                app.flat_view.cam.target.dist(fitted.target) < 1e-9 && (app.flat_view.cam.distance - fitted.distance).abs() < 1e-9,
                "{view} refits"
            );
            assert_eq!(app.cam, design, "{view} leaves the Design camera alone");
        }
        app.flat_view.cam.pan(50.0, 50.0, 600.0);
        app.fit_view();
        frame(&mut app, &ctx, &mut t, none, vec![]);
        assert!(app.flat_view.cam.target.dist(fitted.target) < 1e-9, "fit_view refits");
        // Closing the dialog returns the viewport to the Design camera, and reopening refits.
        app.flat_view.cam.pan(50.0, 50.0, 600.0);
        app.dialog = None;
        frame(&mut app, &ctx, &mut t, none, vec![]);
        assert!(!app.flat_view.fitted);
    }
}

fn perforated_flat() -> (SolveApp, Dialog) {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("sheet.perforate", json!({"diameter": 3, "pitch": 6})).unwrap();
    let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
    assert_eq!(flat["perforations"][0]["count"], 155);
    app.start("sheet.flat_pattern");
    let mut dialog = app.dialog.clone().unwrap();
    let Kind::Sheet(Sm::FlatPattern { data, .. }) = &mut dialog.kind else { panic!("flat dialog") };
    *data = Some(Ok(flat));
    (app, dialog)
}

fn flat_circles(app: &mut SolveApp, dialog: &Dialog, rect: Rect) -> Vec<egui::epaint::CircleShape> {
    let ctx = crate::fonts::test_context();
    let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
    let output = crate::test_support::frame(&ctx, input, |ui| {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("perforation-test")));
        assert!(overlay(app, &painter, rect, dialog));
    });
    output.shapes.into_iter().filter_map(|s| if let egui::Shape::Circle(c) = s.shape { Some(c) } else { None }).collect()
}

#[test]
fn flat_perforations_match_export_centres_and_cutout_style() {
    let (mut app, dialog) = perforated_flat();
    // The centres the DXF exports (`surface_dxf`): the sheet's flat as it is read.
    let state = crate::open_meshing::session_world(&app.session);
    let sheet = state.surface_sheets.last().unwrap().shown();
    let holes = sheet.perforation_holes(&sheet.perforations[0]);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
    let circles = flat_circles(&mut app, &dialog, rect);
    assert_eq!(circles.len(), holes.len());
    let cam = app.flat_view.cam;
    let scale = f64::from(rect.height()) / (2.0 * cam.half_height());
    for (circle, hole) in circles.iter().zip(holes) {
        let centre = pos2(
            (f64::from(rect.center().x) + (hole.x - cam.target.x) * scale) as f32,
            (f64::from(rect.center().y) - (hole.y - cam.target.y) * scale) as f32,
        );
        assert!(circle.center.distance(centre) < 0.001);
        assert!((circle.radius - (1.5 * scale) as f32).abs() < 0.001);
        assert_eq!(circle.stroke, Stroke::new(1.4, Tokens::get().text));
        assert_eq!(circle.fill, Color32::TRANSPARENT);
    }
    let cached = app.flat_view.perforations.as_ptr();
    assert_eq!(flat_circles(&mut app, &dialog, rect).len(), 155);
    assert_eq!(app.flat_view.perforations.as_ptr(), cached, "navigation reuses the centres");
    app.run("sheet.perforate", json!({"diameter": 2, "pitch": 10})).unwrap();
    let state = crate::open_meshing::session_world(&app.session);
    let sheet = state.surface_sheets.last().unwrap().shown();
    let expected: usize = sheet.perforations.iter().map(|p| sheet.perforation_holes(p).len()).sum();
    assert!(expected > 155);
    assert_eq!(flat_circles(&mut app, &dialog, rect).len(), expected, "model changes refresh the centres");
}

#[test]
fn flat_perforations_cull_offscreen_and_subpixel_holes() {
    let (mut app, dialog) = perforated_flat();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
    assert_eq!(flat_circles(&mut app, &dialog, rect).len(), 155);
    let fitted_distance = app.flat_view.cam.distance;
    // Keep a hole crossing the left viewport edge, even when its centre is outside.
    let scale = f64::from(rect.height()) / (2.0 * app.flat_view.cam.half_height());
    app.flat_view.cam.target.x = 40.5 + (f64::from(rect.width()) / 2.0 + 0.75 * scale) / scale;
    let partial = flat_circles(&mut app, &dialog, rect);
    assert!(!partial.is_empty() && partial.len() < 155);
    assert!(partial.iter().any(|c| c.center.x < rect.left() && c.center.x + c.radius > rect.left()));
    app.flat_view.cam.target.x = 1e6;
    assert!(flat_circles(&mut app, &dialog, rect).is_empty());
    app.flat_view.cam.target.x = 50.0;
    app.flat_view.cam.distance = fitted_distance * 1000.0;
    assert!(flat_circles(&mut app, &dialog, rect).is_empty());
}

/// The Jog dialog builds `sheet.jog` from the picked sketch line and its rows; Edit Feature brings
/// the line, the offset, what it is measured between and the line's position back.
#[test]
fn jog_dialog_builds_the_command_and_edit_feature_restores_it() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        let sk = app.session.doc.features[0].id;
        app.session.selection = vec![Sel::Profile { sketch: sk, index: 0 }];
        app.start("sheet.flange");
        let c = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        run_all(&mut app, c);
        app.dialog = None;
        let t = app.session.model.state().surface_sheets[0].thickness;
        app.session.execute("sketch.create", &json!({"plane": "XY", "offset": t, "name": "JogLine"})).unwrap();
        app.session.execute("sketch.line", &json!({"points": [[40, 0], [40, 60]], "ids": ["jl"]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.session.selection = vec![Sel::SketchCurve { id: "jl".into(), sketch: None }];
        app.start("sheet.jog");
        let mut d = app.dialog.clone().unwrap();
        assert_eq!(d.primary().map(|p| p.0), Some("Offset"));
        if let Kind::Sheet(Sm::Jog { offset, measure, position, flip, .. }) = &mut d.kind {
            *offset = "15 mm".into();
            *measure = 1;
            *position = 2;
            *flip = true;
        } else {
            panic!("the Jog dialog");
        }
        let c = apply_commands(&app, &d).unwrap();
        assert_eq!(c[0].0, "sheet.jog");
        assert_eq!(c[0].1["offset"], "15 mm");
        assert_eq!(c[0].1["measure"], "inside");
        assert_eq!(c[0].1["position"], "end");
        assert_eq!(c[0].1["flip"], true);
        assert_eq!(c[0].1["curve"], "jl");
        run_all(&mut app, c);
        assert_eq!(app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].as_array().map(Vec::len), Some(2));
        let f = app.session.doc.features.last().unwrap().clone();
        let e = edit_dialog(&app, f.id, None).unwrap();
        assert!(matches!(&e.kind, Kind::Sheet(Sm::Jog { measure: 1, position: 2, flip: true, .. })));
        assert!(matches!(e.inputs[0].items.first(), Some(Sel::SketchCurve { id, .. }) if id == "jl"));
        let c = apply_commands(&app, &e).unwrap();
        assert_eq!(c[0].0, "timeline.redefine");
        assert_eq!(c[0].1["params"]["offset"], "15 mm");
        assert_eq!(c[0].1["params"]["measure"], "inside");
    }
}

/// An edited jog made from two points, given a sketch line instead, follows the line: the points
/// it kept are not sent with it (the engine reads `points` before `sketch` and `curve`).
#[test]
fn an_edited_jog_from_points_follows_a_sketch_line_picked_instead() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let t = app.session.model.state().surface_sheets[0].thickness;
    app.session.execute("sketch.create", &json!({"plane": "XY", "offset": t, "name": "JogLine"})).unwrap();
    app.session.execute("sketch.line", &json!({"points": [[40, 0], [40, 60]], "ids": ["jl"]})).unwrap();
    app.session.execute("sketch.finish", &json!({})).unwrap();
    app.run("sheet.jog", json!({"points": [[60, 0, t], [60, 60, t]], "offset": 15})).unwrap();
    let f = app.session.doc.features.last().unwrap().clone();
    let mut e = edit_dialog(&app, f.id, None).unwrap();
    let kept = apply_commands(&app, &e).unwrap();
    assert!(kept[0].1["params"].get("points").is_some(), "{}", kept[0].1);
    e.inputs[0].items = vec![Sel::SketchCurve { id: "jl".into(), sketch: None }];
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"]["curve"], "jl");
    assert!(c[0].1["params"].get("points").is_none(), "{}", c[0].1);
}

/// The hem's handle sits on the centre line of the hem layer, at the outer face of its fold, and
/// points along the hem toward its tip (#5828): dragging it changes the Length, which is measured
/// from the fold's outer face to the tip, so the handle's start plus Length lands on the tip.
#[test]
fn hem_handle_runs_along_the_hem_to_its_tip() {
    for flipped in [false, true] {
        let mut app = plate(crate::ui_kit::LayoutMode::Floating);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let body = app.session.model.state().surface_sheets[0].body.clone();
        app.session.selection = vec![edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).unwrap()];
        app.start("sheet.hem");
        let mut d = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::Hem { flip, .. }) = &mut d.kind else { panic!("hem dialog") };
        *flip = flipped;
        let (at, dir) = crate::canvas::anchor(&app, &d).unwrap();
        let dir = dir.unwrap();
        let commands = apply_commands(&app, &d).unwrap();
        run_all(&mut app, commands);
        // The 5 mm hem layer: its tip is the far end of the added layer, along the sheet.
        let m = crate::open_meshing::session_world(&app.session).body(&body).unwrap().mesh();
        // The straight part of the layer, past the fold.
        let layer_z = |z: f64| if flipped { z > 2.505 } else { z < -0.01 };
        let tip_y = m.positions.iter().filter(|v| layer_z(v.z)).map(|v| v.y).fold(f64::NEG_INFINITY, f64::max);
        let layer: Vec<f64> = m.positions.iter().filter(|v| layer_z(v.z) && v.y > 0.5).map(|v| v.z).collect();
        let centre_z = (layer.iter().copied().fold(f64::INFINITY, f64::min) + layer.iter().copied().fold(f64::NEG_INFINITY, f64::max)) / 2.0;
        assert!(dir.dist(Vec3::Y) < 1e-6, "flip={flipped}: the handle points along the hem to its tip, got {dir:?}");
        assert!((at.z - centre_z).abs() < 0.05, "flip={flipped}: the handle starts on the hem's centre line: {at:?} vs z={centre_z}");
        assert!((at.y + 5.0 - tip_y).abs() < 0.05, "flip={flipped}: start plus Length reaches the tip: {at:?} vs y={tip_y}");
    }
}

/// An edge flange's Height arrow lies along the flange at its angle and points at its far edge
/// (#26178): at 45° it leans out over the edge, not straight up out of the sheet. Checked against
/// the flange built: past the bend, the leg's faces are either along the arrow (its two sides and
/// its inner and outer faces) or square to it (its far edge, which lies ahead of the pick).
#[test]
fn flange_height_arrow_lies_along_the_flange_at_its_angle() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    for (deg, flipped, want) in [
        (45.0, false, Vec3::new(0.0, -h, h)),
        (45.0, true, Vec3::new(0.0, -h, -h)),
        (90.0, false, Vec3::Z),
        (90.0, true, -Vec3::Z),
        (135.0, false, Vec3::new(0.0, h, h)),
    ] {
        let case = format!("{deg}° flip={flipped}");
        let mut app = plate(crate::ui_kit::LayoutMode::Floating);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let body = app.session.model.state().surface_sheets[0].body.clone();
        let pick = Vec3::new(50.0, 0.0, 2.5);
        app.session.selection = vec![edge_sel(&app.session, pick).unwrap()];
        app.start("sheet.flange");
        let mut d = app.dialog.clone().unwrap();
        let Kind::Sheet(Sm::Flange { height, angle, flip, .. }) = &mut d.kind else { panic!("flange dialog") };
        *height = "40 mm".into();
        *angle = format!("{deg} deg");
        *flip = flipped;
        // As each frame does: the picks make it an edge flange, whose Height the arrow drives.
        assert_eq!(d.primary().map(|p| p.0), Some("Height"), "{case}");
        let dir = arrow(&app, &d).unwrap_or_else(|| panic!("{case}: an edge flange has an arrow"));
        assert!(dir.dist(want) < 1e-6, "{case}: the arrow lies along the flange, got {dir:?}");
        let (_, drawn) = crate::canvas::anchor(&app, &d).unwrap();
        assert!(drawn.is_some_and(|v| v.dist(dir) < 1e-9), "{case}: the viewport draws that arrow");
        let commands = apply_commands(&app, &d).unwrap();
        run_all(&mut app, commands);
        let m = crate::open_meshing::session_world(&app.session).body(&body).unwrap().mesh();
        // The leg past the bend: more than 15 mm along the arrow from the pick and clear of the
        // plate's thickness (at 135° the arrow leans back over the plate, whose far end is ahead).
        let in_leg = |v: &Vec3| (*v - pick).dot(dir) > 15.0 && (v.z - 1.25).abs() > 5.0;
        let leg: Vec<[Vec3; 3]> = m.triangles.iter().filter_map(|t| m.tri(t)).filter(|tri| tri.iter().all(in_leg)).collect();
        assert!(!leg.is_empty(), "{case}: the flange reaches 15 mm along the arrow");
        let mut ahead = 0;
        for [a, b, c] in &leg {
            let Some(n) = (*b - *a).cross(*c - *a).normalized() else { continue };
            let along = n.dot(dir).abs();
            assert!(along < 1e-6 || along > 1.0 - 1e-6, "{case}: a leg face slants across the arrow: normal {n:?}");
            if along > 1.0 - 1e-6 {
                ahead += 1;
                assert!((*a - pick).dot(dir) > 30.0, "{case}: the face square to the arrow is the far edge, ahead of the pick");
            }
        }
        assert!(ahead > 0, "{case}: the far edge stands square to the arrow");
    }
}

#[test]
fn inch_sheet_rule_edit_preserves_stored_lengths_and_dimensionless_k_factor() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sheet.manage_rules", json!({"name":"Test","thickness":"1.5","k_factor":"0.4","active":true})).unwrap();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.app.start("sheet.manage_rules");
    h.frames(3);
    let mut d = h.app.dialog.clone().unwrap();
    let unchanged = apply_commands(&h.app, &d).unwrap().remove(0).1;
    assert_eq!(unchanged["thickness"], json!("1.5 mm"));
    assert_eq!(unchanged["k_factor"], json!("0.4"));
    let Kind::Sheet(Sm::Rules { values, .. }) = &mut d.kind else { panic!("no rules") };
    values[0] = "0.125".into();
    let changed = apply_commands(&h.app, &d).unwrap().remove(0).1;
    assert_eq!(changed["thickness"], json!("0.125 in"));
    assert_eq!(changed["k_factor"], unchanged["k_factor"]);
}

#[test]
fn perforate_toolbar_opens_without_running_empty_parameters() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let features = app.session.doc.features.len();
        app.start("sheet.perforate");
        let dialog = app.dialog.as_ref().expect("Perforate opens a dialog");
        assert!(dialog.previews());
        assert_eq!(app.session.doc.features.len(), features);
        assert!(!app.status.as_ref().is_some_and(|(_, _, error)| *error));
        let commands = apply_commands(&app, dialog).unwrap();
        assert_eq!(commands[0].0, "sheet.perforate");
        assert_eq!(commands[0].1["diameter"], "3 mm");
        assert_eq!(commands[0].1["pitch"], "6 mm");
        assert_eq!(commands[0].1["pattern"], "staggered");
        assert!(commands[0].1.get("margin").is_none());
        let mut dialog = dialog.clone();
        let ctx = crate::fonts::test_context();
        let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
            if let Kind::Sheet(k) = &mut dialog.kind {
                rows(&mut app, ui, k, &mut dialog.inputs, &dialog.extra);
            }
        });
        let texts: Vec<_> = crate::test_support::text_shapes(&output).map(|text| text.galley.text()).collect();
        for label in ["Diameter", "Pitch", "Margin", "Pattern", "Staggered (60°)", "3 mm", "6 mm", "from the diameter"] {
            assert!(texts.contains(&label), "missing field or default: {label}");
        }
    }
}

#[test]
fn perforate_ok_targets_the_picked_sheet_and_updates_flat_data() {
    for face in [false, true] {
        let mut app = plate(crate::ui_kit::LayoutMode::Docked);
        app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        let body = app.session.model.state().surface_sheets[0].body.clone();
        app.session.selection =
            vec![if face { face_sel(&app.session, Vec3::new(50.0, 30.0, 2.5)).unwrap() } else { Sel::Body { name: body.clone() } }];
        app.start("sheet.perforate");
        let dialog = app.dialog.as_ref().expect("Perforate opens a dialog");
        let commands = apply_commands(&app, dialog).unwrap();
        assert_eq!(commands[0].1["body"], body);
        run_all(&mut app, commands);
        let flat = app.session.execute("sheet.flat_pattern", &json!({"body": body})).unwrap();
        let field = &flat["perforations"][0];
        assert_eq!(field["diameter"], 3.0);
        assert_eq!(field["pitch"], 6.0);
        assert_eq!(field["margin"], 3.0);
        assert!(field["count"].as_u64().unwrap() > 0);
    }
}

#[test]
fn perforate_edit_restores_dimensions_pattern_and_target() {
    let mut app = plate(crate::ui_kit::LayoutMode::Docked);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let body = app.session.model.state().surface_sheets[0].body.clone();
    app.run("sheet.perforate", json!({"body": body, "diameter": "4 mm", "pitch": "9 mm", "margin": "5 mm", "pattern": "square"})).unwrap();
    let feature = app.session.doc.features.last().unwrap();
    let dialog = edit_dialog(&app, feature.id, None).expect("Perforate can be edited");
    let commands = apply_commands(&app, &dialog).unwrap();
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    for (key, value) in [("body", body.as_str()), ("diameter", "4 mm"), ("pitch", "9 mm"), ("margin", "5 mm"), ("pattern", "square")] {
        assert_eq!(params[key], value, "{key} is restored");
    }
}

#[test]
fn flat_pattern_navigation_slots_hide_orbit_controls_and_keep_fit_home() {
    let mut h = crate::scenario::Harness::new();
    *h.app = flat_app("fusion", crate::ui_kit::LayoutMode::Floating);
    h.app.home.open = false;
    h.app.preferences.navigation_bar = serde_json::from_value(json!({
        "slots":["orbit","spin","look_at","projection","visual_style","pan","zoom","fit","home","display"]
    }))
    .unwrap();
    h.frames(3);
    assert_eq!(crate::navigation_bar_view::canvas_caps(&h.app), crate::navigation::NavCaps { orbit: false, pick: false });
    for slot in ["orbit", "spin", "look_at", "projection", "visual_style"] {
        assert!(crate::scenario::handle_at(&format!("nav:slot:{slot}")).is_none(), "{slot}");
    }
    for slot in ["pan", "zoom", "fit", "home", "display"] {
        assert!(crate::scenario::handle_at(&format!("nav:slot:{slot}")).is_some(), "{slot}");
    }
}

/// Drawing reuses the source flat-pattern inspector without giving its camera to Design.
#[test]
fn source_flat_pattern_remains_visible_and_refittable_in_drawing() {
    for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
        let ctx = crate::fonts::test_context();
        let mut app = plate(mode);
        app.run("sheet.flange", json!({"sketch":"Base"})).unwrap();
        let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
        let doc = app.session.doc.clone();
        let design = app.cam;
        crate::workspace::enter(&mut app, "drawing").unwrap();
        app.start("sheet.flat_pattern");
        let Some(Kind::Sheet(Sm::FlatPattern { data, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("source flat inspector") };
        *data = Some(Ok(flat));
        let render = |app: &mut SolveApp| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() };
            crate::test_support::frame(&ctx, raw, |ui| app.show_workspace(ui));
        };
        render(&mut app);
        assert!(app.flat_view.fitted, "the Drawing route paints the existing source inspector");
        let fitted = app.flat_view.cam;
        for view in ["fit", "home"] {
            app.flat_view.cam.pan(120.0, -80.0, 600.0);
            app.animate_view(view);
            assert!(!app.flat_view.fitted);
            render(&mut app);
            assert_eq!(app.flat_view.cam, fitted);
            assert_eq!(app.cam, design);
        }
        app.flat_view.cam.pan(50.0, 50.0, 600.0);
        app.fit_view();
        render(&mut app);
        assert_eq!(app.flat_view.cam, fitted);
        assert_eq!(app.session.doc, doc);
        assert_eq!(app.cam, design);
        assert!(crate::drawing_workspace::active(&app));
    }
}
/// A picked edge split into segments: the dialog sends equal stretches with the rows' angle,
/// height and turns, and the part builds with two bends.
#[test]
fn an_edge_flange_can_be_split_into_segments() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let edge = edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).unwrap();
    app.session.selection = vec![edge];
    app.start("sheet.flange");
    let mut d = app.dialog.clone().unwrap();
    let p = edge_point_list(&d.inputs)[0];
    if let Kind::Sheet(Sm::Flange { height, angle, segments, .. }) = &mut d.kind {
        *height = "20 mm".into();
        *angle = "90 deg".into();
        let slot = segments_slot(segments, p);
        let list = &mut segments[slot].1;
        add_segment(list);
        list[0].height = "20 mm".into();
        add_segment(list);
        list[1].height = "10 mm".into();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(
        c[0].1["edges"][0]["segments"],
        json!([{"from": 0.0, "to": 0.5, "height": "20 mm"}, {"from": 0.5, "to": 1.0, "height": "10 mm"}]),
        "{:?}",
        c[0].1
    );
    // Fractions typed with a decimal comma are the same stretches (#1347), and splitting or
    // removing one reads them too instead of falling back to equal stretches.
    let mut typed = d.clone();
    if let Kind::Sheet(Sm::Flange { segments, .. }) = &mut typed.kind {
        let list = &mut segments[0].1;
        (list[0].to, list[1].from) = ("0,25".into(), "0,25".into());
        list.iter_mut().for_each(|row| row.equal = false);
        let mut split = list.clone();
        split[1].to = "0,75".into();
        add_segment(&mut split);
        assert_eq!((split[1].to.as_str(), split[2].to.as_str()), ("0.5", "0.75"));
    }
    let comma = apply_commands(&app, &typed).unwrap();
    let ends = |i: usize| (&comma[0].1["edges"][0]["segments"][i]["from"], &comma[0].1["edges"][0]["segments"][i]["to"]);
    assert_eq!((ends(0), ends(1)), ((&json!(0.0), &json!(0.25)), (&json!(0.25), &json!(1.0))));
    run_all(&mut app, c);
    let bends = app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].clone();
    assert_eq!(bends.as_array().map(Vec::len), Some(2), "{bends}");
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
}

/// Edit Feature on a flange whose edges carry their own segments comes back as it was: the dialog
/// holds every edge's list with its own fractions, angle, height and side, and OK emits the same
/// `sheet.flange` parameters, byte for byte (an explicit `flip: false` under a flipped feature
/// stays explicit, and neither edge takes the other's list).
#[test]
fn editing_a_flange_keeps_every_edges_segments() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let params = json!({
        "type": "edge",
        "edges": [
            {"point": [50.0, 0.0, 2.5], "segments": [
                {"from": 0.0, "to": 0.3, "angle": "90 deg", "height": "20 mm"},
                {"from": 0.3, "to": 1.0, "angle": "45 deg", "height": "15 mm", "flip": false}
            ]},
            {"point": [50.0, 60.0, 2.5], "segments": [
                {"from": 0.0, "to": 0.6, "height": "25 mm", "flip": true},
                {"from": 0.6, "to": 1.0, "height": "10 mm"}
            ]}
        ],
        "height": "20 mm",
        "angle": "90 deg",
        "position": "inside",
        "flip": true
    });
    app.run("sheet.flange", params.clone()).unwrap();
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    let f = app.session.doc.features.last().unwrap().clone();
    let e = edit_dialog(&app, f.id, None).unwrap();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(
        serde_json::to_string(&c[0].1["params"]).unwrap(),
        serde_json::to_string(&params).unwrap(),
        "the edit sends the design back as it was: {}",
        c[0].1["params"]
    );
}

/// A two-stretch edge in the Flange dialog, restored from a design with a stretch boundary that is
/// not the middle.
fn two_stretch_flange(h: &mut crate::scenario::Harness) -> u64 {
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app
        .run(
            "sheet.flange",
            json!({
                "type": "edge",
                "edges": [{"point": [50.0, 0.0, 2.5], "segments": [
                    {"from": 0.0, "to": 0.3, "angle": "90 deg", "height": "20 mm"},
                    {"from": 0.3, "to": 1.0, "angle": "45 deg", "height": "15 mm"}
                ]}],
                "height": "20 mm", "angle": "90 deg", "position": "inside", "flip": false
            }),
        )
        .unwrap();
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    h.app.session.doc.features.last().unwrap().id
}

/// The dialog's restored stretches, `from`…`to` as typed, per picked edge.
fn restored_stretches(h: &crate::scenario::Harness) -> Vec<Vec<(String, String)>> {
    match &h.app.dialog.as_ref().expect("a dialog").kind {
        Kind::Sheet(Sm::Flange { segments, .. }) => {
            segments.iter().map(|(_, list)| list.iter().map(|r| (r.from.clone(), r.to.clone())).collect()).collect()
        }
        other => panic!("not a flange dialog: {other:?}"),
    }
}

/// Deleting a stretch in the Flange dialog keeps the edge a partition the command accepts: the
/// stretch after the removed one reaches back to the edge's start, and the ends stay at 0 and 1. The
/// emitted `sheet.flange` covers the whole edge with the surviving stretch's own values, and OK
/// applies it (#5927, #5928).
#[test]
fn deleting_a_segment_in_the_flange_dialog_keeps_the_partition_whole() {
    let mut h = crate::scenario::Harness::new();
    let id = two_stretch_flange(&mut h);
    let count = h.app.session.doc.features.len();
    h.app.edit_feature(id);
    h.frames(6);
    assert_eq!(
        restored_stretches(&h),
        vec![vec![("0".to_string(), "0.3".to_string()), ("0.3".to_string(), "1".to_string())]],
        "the design's own fractions come back"
    );
    // The first stretch's bin takes it out; the one after it reaches back to the edge's start.
    h.step(&json!({"click": {"handle": "dialog:button:Segment 1:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(restored_stretches(&h), vec![vec![("0".to_string(), "1".to_string())]], "the partition stays whole");
    // The command the dialog would run is a valid partition of the whole edge, with the surviving
    // stretch's angle and height.
    let d = h.app.dialog.clone().expect("the dialog is open");
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(
        c[0].1["params"]["edges"][0]["segments"],
        json!([{"from": 0.0, "to": 1.0, "angle": "45 deg", "height": "15 mm"}]),
        "{}",
        c[0].1["params"]
    );
    // OK submits it: the feature is redefined in place and builds one bend over the whole edge.
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the repaired list");
    assert_eq!(h.app.session.doc.features.len(), count, "redefined in place");
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::SheetFlange { edges, .. } = &f.kind else { panic!("not a flange feature") };
    assert_eq!(edges.len(), 1);
    let segs = &edges[0].segments;
    assert_eq!(segs.len(), 1, "the surviving stretch is the whole edge: {segs:?}");
    assert_eq!((segs[0].from, segs[0].to), (0.0, 1.0));
    assert_eq!(segs[0].angle.as_ref().map(|a| a.as_str()), Some("45 deg"));
    assert_eq!(segs[0].height.as_ref().map(|a| a.as_str()), Some("15 mm"));
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    let bends = h.app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].clone();
    assert_eq!(bends.as_array().map(Vec::len), Some(1), "one bend over the whole edge: {bends}");
}

/// Deleting the last stretch reaches the one before it to the edge's end, and deleting the only
/// stretch left leaves the whole edge (a plain edge point): deleting never leaves a list the
/// command refuses.
#[test]
fn deleting_the_last_or_only_segment_leaves_the_whole_edge() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":3200}));
    let id = two_stretch_flange(&mut h);
    let count = h.app.session.doc.features.len();
    // The last stretch: the one before it reaches to the edge's end with its own values.
    h.app.edit_feature(id);
    h.frames(6);
    h.step(&json!({"click": {"handle": "dialog:button:Segment 2:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(restored_stretches(&h), vec![vec![("0".to_string(), "1".to_string())]], "the partition stays whole");
    let d = h.app.dialog.clone().expect("the dialog is open");
    assert_eq!(
        apply_commands(&h.app, &d).unwrap()[0].1["params"]["edges"][0]["segments"],
        json!([{"from": 0.0, "to": 1.0, "angle": "90 deg", "height": "20 mm"}]),
        "the stretch before the removed one takes its place"
    );
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the repaired list");
    assert_eq!(h.app.session.doc.features.len(), count, "redefined in place");
    // The only stretch left: removing it leaves the whole edge, a plain point with no segments.
    h.app.edit_feature(id);
    h.frames(6);
    assert_eq!(restored_stretches(&h), vec![vec![("0".to_string(), "1".to_string())]], "one stretch comes back");
    h.step(&json!({"click": {"handle": "dialog:button:Segment 1:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(restored_stretches(&h), vec![Vec::new()], "no stretches: the whole edge");
    let d = h.app.dialog.clone().expect("the dialog is open");
    let params = apply_commands(&h.app, &d).unwrap()[0].1["params"].clone();
    assert_eq!(params["edges"][0], json!([50.0, 0.0, 2.5]), "the whole edge, as an edge flange was before: {params}");
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the whole edge");
    assert_eq!(h.app.session.doc.features.len(), count, "redefined in place");
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::SheetFlange { edges, .. } = &f.kind else { panic!("not a flange feature") };
    assert_eq!(edges.len(), 1);
    assert!(edges[0].segments.is_empty(), "no segments: the whole edge");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    let bends = h.app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].clone();
    assert_eq!(bends.as_array().map(Vec::len), Some(1), "one bend over the whole edge: {bends}");
}

/// A four-stretch edge in the Flange dialog, restored from a design whose boundaries are not equal
/// (0, 0.1, 0.4, 0.8, 1), each stretch with its own angle and height.
fn four_stretch_flange(h: &mut crate::scenario::Harness) -> u64 {
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app
        .run(
            "sheet.flange",
            json!({
                "type": "edge",
                "edges": [{"point": [50.0, 0.0, 2.5], "segments": [
                    {"from": 0.0, "to": 0.1, "angle": "90 deg", "height": "20 mm"},
                    {"from": 0.1, "to": 0.4, "angle": "45 deg", "height": "15 mm"},
                    {"from": 0.4, "to": 0.8, "angle": "90 deg", "height": "20 mm"},
                    {"from": 0.8, "to": 1.0, "angle": "45 deg", "height": "15 mm"}
                ]}],
                "height": "20 mm", "angle": "90 deg", "position": "inside", "flip": false
            }),
        )
        .unwrap();
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    h.app.session.doc.features.last().unwrap().id
}

/// The stretches the dialog holds for the one edge, as `from`…`to` typed, from a design with the
/// boundaries 0, 0.1, 0.4, 0.8, 1: deleting a stretch whose values are intact bridges the gap from
/// the neighbours, so only the removed stretch's boundaries change and OK submits a partition the
/// command accepts (#5927, #5928).
#[test]
fn deleting_a_segment_with_its_values_intact_keeps_every_other_boundary() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":3200}));
    let id = four_stretch_flange(&mut h);
    let count = h.app.session.doc.features.len();
    h.app.edit_feature(id);
    h.frames(6);
    assert_eq!(
        restored_stretches(&h),
        vec![vec![
            ("0".to_string(), "0.1".to_string()),
            ("0.1".to_string(), "0.4".to_string()),
            ("0.4".to_string(), "0.8".to_string()),
            ("0.8".to_string(), "1".to_string())
        ]],
        "the design's own fractions come back"
    );
    // The second stretch's bin takes it out: the first reaches to where the third starts.
    h.step(&json!({"click": {"handle": "dialog:button:Segment 2:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(
        restored_stretches(&h),
        vec![vec![("0".to_string(), "0.4".to_string()), ("0.4".to_string(), "0.8".to_string()), ("0.8".to_string(), "1".to_string())]],
        "the boundaries 0.4, 0.8 and 1 are where they were"
    );
    let d = h.app.dialog.clone().expect("the dialog is open");
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(
        c[0].1["params"]["edges"][0]["segments"],
        json!([
            {"from": 0.0, "to": 0.4, "angle": "90 deg", "height": "20 mm"},
            {"from": 0.4, "to": 0.8, "angle": "90 deg", "height": "20 mm"},
            {"from": 0.8, "to": 1.0, "angle": "45 deg", "height": "15 mm"}
        ]),
        "{}",
        c[0].1["params"]
    );
    // OK submits it: the feature is redefined in place and builds.
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the repaired list");
    assert_eq!(h.app.session.doc.features.len(), count, "redefined in place");
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::SheetFlange { edges, .. } = &f.kind else { panic!("not a flange feature") };
    let segs: Vec<(f64, f64)> = edges[0].segments.iter().map(|s| (s.from, s.to)).collect();
    assert_eq!(segs, vec![(0.0, 0.4), (0.4, 0.8), (0.8, 1.0)], "a partition of the edge");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    assert_eq!(
        h.app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["bends"].as_array().map(Vec::len),
        Some(2),
        "the two bends that are left"
    );
}

/// The same delete with the removed stretch's `to` cleared, as a user leaves it mid-edit: the repair
/// reads the neighbours, not the removed row, so the boundaries the user did not touch stay put
/// (the untouched 0.8 does not become 2/3) and OK submits a valid partition (#5927, #5928).
#[test]
fn deleting_a_mid_edit_segment_keeps_the_boundaries_it_did_not_touch() {
    let mut h = crate::scenario::Harness::new();
    let id = four_stretch_flange(&mut h);
    let count = h.app.session.doc.features.len();
    h.app.edit_feature(id);
    h.frames(6);
    // The user clears the second stretch's `to` in its field.
    h.step(&json!({"widget": "Segment 2 to"})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"key": "Delete"})).unwrap();
    h.frames(3);
    assert_eq!(
        restored_stretches(&h)[0][1],
        ("0.1".to_string(), String::new()),
        "the edited end should be empty; widget {:?}, editor {:?}, viewport {:?}, focus {:?}",
        h.widget("Segment 2 to"),
        crate::scenario::rect_of("dialog:widget:Segment 2 to"),
        crate::scenario::rect_of("dialog:body:viewport"),
        h.ctx.memory(|m| m.focused())
    );
    // Delete that stretch: the gap is bridged from the neighbours.
    h.step(&json!({"click": {"handle": "dialog:button:Segment 2:Delete"}})).unwrap();
    h.frames(3);
    assert_eq!(
        restored_stretches(&h),
        vec![vec![("0".to_string(), "0.4".to_string()), ("0.4".to_string(), "0.8".to_string()), ("0.8".to_string(), "1".to_string())]],
        "the untouched boundaries 0.8 and 1 did not move"
    );
    let d = h.app.dialog.clone().expect("the dialog is open");
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(
        c[0].1["params"]["edges"][0]["segments"],
        json!([
            {"from": 0.0, "to": 0.4, "angle": "90 deg", "height": "20 mm"},
            {"from": 0.4, "to": 0.8, "angle": "90 deg", "height": "20 mm"},
            {"from": 0.8, "to": 1.0, "angle": "45 deg", "height": "15 mm"}
        ]),
        "{}",
        c[0].1["params"]
    );
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the repaired list");
    assert_eq!(h.app.session.doc.features.len(), count, "redefined in place");
    let f = h.app.session.doc.features.last().unwrap().clone();
    let FeatureKind::SheetFlange { edges, .. } = &f.kind else { panic!("not a flange feature") };
    let segs: Vec<(f64, f64)> = edges[0].segments.iter().map(|s| (s.from, s.to)).collect();
    assert_eq!(segs, vec![(0.0, 0.4), (0.4, 0.8), (0.8, 1.0)], "a partition of the edge");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
}

/// `then` with a split edge is refused, not dropped: the message names the edge and says where the
/// chain goes instead, and the guide carries the same words (#5927, #5928).
#[test]
fn then_with_segments_is_refused_with_a_message() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let edge = edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).unwrap();
    app.session.selection = vec![edge];
    app.start("sheet.flange");
    let mut d = app.dialog.clone().unwrap();
    let p = edge_point_list(&d.inputs)[0];
    if let Kind::Sheet(Sm::Flange { height, angle, segments, then, .. }) = &mut d.kind {
        *height = "20 mm".into();
        *angle = "90 deg".into();
        let slot = segments_slot(segments, p);
        add_segment(&mut segments[slot].1);
        add_segment(&mut segments[slot].1);
        then.push(("45 deg".into(), "20 mm".into(), false));
    }
    let error = apply_commands(&app, &d).unwrap_err();
    assert_eq!(
        error, "edge 1 is split into segments: a split edge takes no `then`; bend each segment's far edge in its own feature",
        "the refusal names the edge"
    );
    // The guide says the same, so an agent meets the words here and there.
    assert!(
        solidcraft_engine::doc::develop::SHEETMETAL_REFERENCE
            .contains("a split edge takes no `then`; bend each segment's far edge in its own feature"),
        "the guide carries the refusal"
    );
    // Without segments the chain still goes.
    let mut d = d.clone();
    if let Kind::Sheet(Sm::Flange { segments, .. }) = &mut d.kind {
        segments.clear();
    }
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["then"], json!([{"height": "20 mm", "angle": "45 deg"}]));
}

/// A flange on the picked `edges`, each split into the same two stretches with heights and angles
/// of its own: the dialog's per-edge rows then carry the same labels on every edge.
fn multi_edge_flange(h: &mut crate::scenario::Harness, edges: &[[f64; 3]], heights: &[(&str, &str)], angles: &[(&str, &str)]) -> u64 {
    // A window tall enough for every edge's rows: each picked edge adds six rows, and a dialog
    // taller than the screen has rows below it.
    h.call("ui.resize", json!({"width": 1600, "height": 2600}));
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let list: Vec<serde_json::Value> = edges
        .iter()
        .enumerate()
        .map(|(i, p)| {
            json!({"point": p, "segments": [
                {"from": 0.0, "to": 0.5, "angle": angles[i].0, "height": heights[i].0},
                {"from": 0.5, "to": 1.0, "angle": angles[i].1, "height": heights[i].1}
            ]})
        })
        .collect();
    h.app
        .run("sheet.flange", json!({"type": "edge", "edges": list, "height": "20 mm", "angle": "90 deg", "position": "inside", "flip": false}))
        .unwrap();
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    h.app.session.doc.features.last().unwrap().id
}

/// The dialog's stretches, per picked edge, as `(from, to, angle, height)` typed.
fn segment_rows(h: &crate::scenario::Harness) -> Vec<Vec<(String, String, String, String)>> {
    match &h.app.dialog.as_ref().expect("a dialog").kind {
        Kind::Sheet(Sm::Flange { segments, .. }) => segments
            .iter()
            .map(|(_, list)| list.iter().map(|r| (r.from.clone(), r.to.clone(), r.angle.clone(), r.height.clone())).collect())
            .collect(),
        other => panic!("not a flange dialog: {other:?}"),
    }
}

/// The number a `height`/`angle` field holds, for comparing a drag's effect.
fn field_number(text: &str) -> f64 {
    let number: String = text.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    number.parse().unwrap_or_else(|e| panic!("`{text}` is not a number: {e}"))
}

/// Drag the label of the `k`th row named `text` sideways by `dx` points. Every picked edge's rows
/// carry the same labels, and the label rects are published in draw order, one per edge, so the
/// `k`th is the `k`th edge's row.
fn drag_label(h: &mut crate::scenario::Harness, text: &str, k: usize, dx: f32) {
    let rects: Vec<egui::Rect> = crate::scenario::rects(&format!("dialog:label:{text}")).into_iter().map(|(_, r)| r).collect();
    assert!(rects.len() > k, "`{text}`: {} label rects drawn, want one per edge: {rects:?}", rects.len());
    eprintln!("DEBUG `{text}`[{k}] rects={rects:?} window={:?} content={:?}", crate::scenario::rect_of("dialog:window"), h.ctx.content_rect());
    let c = rects[k].center();
    h.step(&json!({"drag": [[c.x, c.y], [c.x + dx, c.y]], "steps": 8})).unwrap();
    h.frames(3);
}

/// Two picked edges, each split into two stretches: dragging one edge's label changes that edge's
/// value alone. The labels repeat, so a row's scrub (label-drag) id must be scoped per edge; with
/// one shared form scope the rows share the id, the last edge's row takes the drag and every
/// edge's value moves with it (#5927, #5928).
#[test]
fn dragging_one_edges_segment_height_leaves_the_other_edge_alone() {
    let mut h = crate::scenario::Harness::new();
    let id = multi_edge_flange(
        &mut h,
        &[[50.0, 0.0, 2.5], [50.0, 60.0, 2.5]],
        &[("20 mm", "15 mm"), ("25 mm", "10 mm")],
        &[("90 deg", "45 deg"), ("60 deg", "30 deg")],
    );
    h.app.edit_feature(id);
    h.frames(6);
    let before = segment_rows(&h);
    assert_eq!(before.len(), 2, "the dialog holds both edges: {before:?}");
    assert_eq!(
        before[0],
        vec![("0".into(), "0.5".into(), "90 deg".into(), "20 mm".into()), ("0.5".into(), "1".into(), "45 deg".into(), "15 mm".into())],
        "{before:?}"
    );
    assert_eq!(
        before[1],
        vec![("0".into(), "0.5".into(), "60 deg".into(), "25 mm".into()), ("0.5".into(), "1".into(), "30 deg".into(), "10 mm".into())],
        "{before:?}"
    );
    // Drag edge 2's second stretch's angle label, the last edge in the form: with one shared
    // scope this drag moved edge 1's angle too, because both rows held the same id.
    drag_label(&mut h, "Segment 2 angle", 1, 40.0);
    let after_last = segment_rows(&h);
    assert_eq!(after_last[0], before[0], "edge 1 is untouched by edge 2's drag: {after_last:?}");
    assert_ne!(after_last[1][1].2, before[1][1].2, "edge 2's dragged angle moved: {after_last:?}");
    assert_eq!(after_last[1][0], before[1][0], "edge 2's other stretch stays");
    // Drag edge 1's first stretch's height label; 40 points moves a 20 mm value by 4 mm.
    drag_label(&mut h, "Segment 1 height", 0, 40.0);
    let after = segment_rows(&h);
    assert_ne!(field_number(&after[0][0].3), field_number(&before[0][0].3), "the dragged edge's height moved: {after:?}");
    assert_eq!(after[0][0].0, before[0][0].0);
    assert_eq!(after[0][0].1, before[0][0].1);
    assert_eq!(after[0][0].2, before[0][0].2, "the dragged row's angle stays");
    assert_eq!(after[0][1], before[0][1], "the dragged edge's other stretch stays");
    assert_eq!(after[1], after_last[1], "edge 2's height and angle are untouched by edge 1's drag: {after:?}");
    // The command the dialog would run carries each drag in its own edge only.
    let d = h.app.dialog.clone().expect("the dialog is open");
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    let params = &c[0].1["params"];
    assert_eq!(params["edges"][1]["point"], json!([50.0, 60.0, 2.5]), "{}", params);
    assert_eq!(params["edges"][1]["segments"][0], json!({"from": 0.0, "to": 0.5, "angle": "60 deg", "height": "25 mm"}), "{}", params);
    assert_eq!(params["edges"][1]["segments"][1], json!({"from": 0.5, "to": 1.0, "angle": after[1][1].2, "height": "10 mm"}), "{}", params);
    assert_eq!(params["edges"][0]["segments"][0]["height"], json!(after[0][0].3.clone()), "{}", params);
    assert_eq!(params["edges"][0]["segments"][0]["angle"], json!("90 deg"), "{}", params);
    assert_eq!(params["edges"][0]["segments"][1], json!({"from": 0.5, "to": 1.0, "angle": "45 deg", "height": "15 mm"}), "{}", params);
}

/// Three picked edges with the same two stretches each: dragging one field on each edge changes
/// that edge's value alone, so every edge's rows hold ids of their own (#5927, #5928).
#[test]
fn dragging_each_of_three_edges_fields_changes_only_that_edge() {
    let mut h = crate::scenario::Harness::new();
    let id = multi_edge_flange(
        &mut h,
        &[[50.0, 0.0, 2.5], [50.0, 60.0, 2.5], [0.0, 30.0, 2.5]],
        &[("20 mm", "15 mm"), ("25 mm", "10 mm"), ("30 mm", "12 mm")],
        &[("90 deg", "45 deg"), ("60 deg", "30 deg"), ("80 deg", "40 deg")],
    );
    h.app.edit_feature(id);
    h.frames(6);
    let mut before = segment_rows(&h);
    assert_eq!(before.len(), 3, "the dialog holds all three edges: {before:?}");
    for (edge, label) in [(0usize, "Segment 1 height"), (1, "Segment 2 angle"), (2, "Segment 1 angle")] {
        drag_label(&mut h, label, edge, 40.0);
        let after = segment_rows(&h);
        for other in 0..3 {
            if other == edge {
                continue;
            }
            assert_eq!(after[other], before[other], "edge {} after dragging edge {}'s `{label}`: {after:?}", other + 1, edge + 1);
        }
        let moved = match label {
            "Segment 1 height" => after[edge][0].3 != before[edge][0].3,
            "Segment 2 angle" => after[edge][1].2 != before[edge][1].2,
            _ => after[edge][0].2 != before[edge][0].2,
        };
        assert!(moved, "edge {}'s `{label}` moved: {after:?}", edge + 1);
        before = after;
    }
    let d = h.app.dialog.clone().expect("the dialog is open");
    let params = apply_commands(&h.app, &d).unwrap()[0].1["params"].clone();
    let seg = |edge: usize, m: usize| params["edges"][edge]["segments"][m].clone();
    assert_eq!(seg(0, 0)["height"], json!(before[0][0].3.clone()), "{params}");
    assert_eq!(seg(1, 1)["angle"], json!(before[1][1].2.clone()), "{params}");
    assert_eq!(seg(2, 0)["angle"], json!(before[2][0].2.clone()), "{params}");
    // Every stretch the drags did not touch is the design's.
    assert_eq!(seg(0, 1), json!({"from": 0.5, "to": 1.0, "angle": "45 deg", "height": "15 mm"}), "{params}");
    assert_eq!(seg(1, 0), json!({"from": 0.0, "to": 0.5, "angle": "60 deg", "height": "25 mm"}), "{params}");
    assert_eq!(seg(2, 1), json!({"from": 0.5, "to": 1.0, "angle": "40 deg", "height": "12 mm"}), "{params}");
    assert_eq!(seg(0, 0)["from"], json!(0.0), "{params}");
    assert_eq!(seg(0, 0)["to"], json!(0.5), "{params}");
    assert_eq!(seg(1, 1)["height"], json!("10 mm"), "{params}");
    assert_eq!(seg(2, 0)["height"], json!("30 mm"), "{params}");
}

/// The byte-identical per-edge round-trip after a label drag: the drag changes the dragged
/// stretch's height only, the other edge's list comes back byte for byte as the design wrote it,
/// and Edit Feature on the redefined feature sends the same bytes back (#5927, #5928).
#[test]
fn a_dragged_segment_round_trip_keeps_every_other_edge_byte_identical() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1600, "height": 2000}));
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let design = json!({
        "type": "edge",
        "edges": [
            {"point": [50.0, 0.0, 2.5], "segments": [
                {"from": 0.0, "to": 0.3, "angle": "90 deg", "height": "20 mm"},
                {"from": 0.3, "to": 1.0, "angle": "45 deg", "height": "15 mm", "flip": false}
            ]},
            {"point": [50.0, 60.0, 2.5], "segments": [
                {"from": 0.0, "to": 0.6, "height": "25 mm", "flip": true},
                {"from": 0.6, "to": 1.0, "height": "10 mm"}
            ]}
        ],
        "height": "20 mm",
        "angle": "90 deg",
        "position": "inside",
        "flip": true
    });
    h.app.run("sheet.flange", design.clone()).unwrap();
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", h.app.session.model.results);
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames(6);
    let before = segment_rows(&h);
    assert_eq!(before.len(), 2, "{before:?}");
    // Drag edge 1's first stretch's height: 20 mm moves by 4 mm at 40 points.
    drag_label(&mut h, "Segment 1 height", 0, 40.0);
    let after = segment_rows(&h);
    assert_eq!(after[1], before[1], "edge 2's list is untouched: {after:?}");
    assert_ne!(after[0][0].3, before[0][0].3, "edge 1's dragged height moved: {after:?}");
    assert_eq!(
        (after[0][0].0.as_str(), after[0][0].1.as_str(), after[0][0].2.as_str()),
        ("0", "0.3", "90 deg"),
        "the dragged stretch keeps its bounds and angle"
    );
    let d = h.app.dialog.clone().expect("the dialog is open");
    let c = apply_commands(&h.app, &d).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    let params = c[0].1["params"].clone();
    assert_eq!(
        serde_json::to_string(&params["edges"][1]).unwrap(),
        serde_json::to_string(&design["edges"][1]).unwrap(),
        "the edge the drag did not touch goes back as the design wrote it: {params}"
    );
    let mut expected = design.clone();
    expected["edges"][0]["segments"][0]["height"] = json!(after[0][0].3.clone());
    assert_eq!(serde_json::to_string(&params).unwrap(), serde_json::to_string(&expected).unwrap(), "only the dragged height differs: {params}");
    // OK applies it; Edit Feature sends the same parameters back, byte for byte.
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none(), "OK applies the dragged value");
    let f = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(f);
    h.frames(6);
    let d = h.app.dialog.clone().expect("the dialog is open again");
    let again = apply_commands(&h.app, &d).unwrap();
    assert_eq!(
        serde_json::to_string(&again[0].1["params"]).unwrap(),
        serde_json::to_string(&params).unwrap(),
        "the edit after the drag is byte-identical: {}",
        again[0].1["params"]
    );
    assert_eq!(segment_rows(&h)[1], before[1], "edge 2 still comes back as it was");
}

/// The plate with its base flange, and the Flange window open on the edge picked at each of
/// `edges` with Profile Sketch as given: the dialog as OK would send it.
fn profile_dialog(edges: &[[f64; 3]], profile_sketch: bool) -> (SolveApp, crate::dialogs::Dialog) {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.session.selection = edges.iter().filter_map(|p| edge_sel(&app.session, Vec3::new(p[0], p[1], p[2]))).collect();
    assert_eq!(app.session.selection.len(), edges.len());
    app.start("sheet.flange");
    let mut d = app.dialog.clone().unwrap();
    if let Kind::Sheet(Sm::Flange { height, profile_sketch: on, .. }) = &mut d.kind {
        *height = "20 mm".into();
        *on = profile_sketch;
    }
    (app, d)
}

/// The id of the feature named `name`.
fn feature_named(app: &SolveApp, name: &str) -> u64 {
    app.session.doc.find_feature(name).map(|f| f.id).unwrap_or_else(|| panic!("no feature `{name}`"))
}

/// An edge flange from a profile sketch offers Edit Profile Sketch in the History bar's, the
/// Browser's and the viewport's menus, and it opens the flange's sketch; a plain flange has none
/// (#3516).
#[test]
fn a_flange_from_a_profile_sketch_offers_edit_profile_sketch_in_its_menus() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 20, "name": "Plain"})).unwrap();
    app.run("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "name": "Lip"})).unwrap();
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    let (plain, lip, sketch) = (feature_named(&app, "Plain"), feature_named(&app, "Lip"), feature_named(&app, "Lip Profile"));
    let edit = |items: &[crate::ui_kit::Item]| items.iter().find(|i| i.label == "Edit Profile Sketch").cloned();
    // The History bar's menu.
    let item = edit(&crate::timeline::feature_items(&app, lip)).expect("the History bar offers Edit Profile Sketch");
    assert_eq!(item.params, Some(json!({"sketch": sketch})));
    assert!(edit(&crate::timeline::feature_items(&app, plain)).is_none(), "a plain flange has no profile sketch");
    // The Browser's feature row.
    let item = edit(&crate::context_menu::items(&app, &crate::context_menu::Target::Feature { id: lip })).expect("the Browser offers it");
    assert!(item.enabled);
    assert_eq!(item.params, Some(json!({"sketch": sketch})));
    let item = edit(&crate::context_menu::items(&app, &crate::context_menu::Target::Feature { id: plain }));
    assert!(item.is_none_or(|i| !i.enabled), "a plain flange has no profile sketch");
    // The viewport's menu on a face the flange made.
    let body = app.session.model.state().bodies[0].name.clone();
    let faces =
        crate::open_meshing::session_world(&app.session).body(&body).map(|b| solidcraft_engine::doc::naming::face_names(b).len()).unwrap_or(0);
    let state = app.session.model.state();
    let model_body = state.body(&body).expect("the sheet body");
    let face = (0..faces).find(|&i| crate::context_menu::face_feature(&app, model_body, i) == Some(lip)).expect("a face of the flange");
    drop(state);
    app.run("select.set", json!({"items": [{"type": "face", "body": body, "index": face, "point": [0, 0, 0]}]})).unwrap();
    let item = edit(&crate::context_menu::items(&app, &crate::context_menu::Target::Viewport)).expect("the viewport offers it");
    assert!(item.enabled);
    assert_eq!(item.params, Some(json!({"sketch": sketch})));
    crate::context_menu::run_item(&mut app, &item, egui::pos2(0.0, 0.0));
    assert_eq!(app.session.active_sketch, Some(sketch), "Edit Profile Sketch opens the flange's sketch");
}

/// Review of #18498: no Preferences row. A new Flange window's Profile Sketch starts as the last
/// one left it, unticked until chosen, and the choice is kept in egui's persisted memory, so it
/// lasts across sessions. Ticked, OK on one plain edge draws the sketch and makes the flange from
/// it (#3516).
#[test]
fn a_new_flange_window_starts_with_the_last_profile_sketch_choice_across_sessions() {
    let session = || {
        let mut h = crate::scenario::Harness::new();
        *h.app = plate(crate::ui_kit::LayoutMode::Floating);
        h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
        h
    };
    let open = |h: &mut crate::scenario::Harness| -> bool {
        h.app.dialog = None;
        h.app.session.selection = edge_sel(&h.app.session, Vec3::new(50.0, 0.0, 2.5)).into_iter().collect();
        h.app.start("sheet.flange");
        h.frames(2);
        match &h.app.dialog.as_ref().unwrap().kind {
            Kind::Sheet(Sm::Flange { ty, profile_sketch, .. }) => {
                assert_eq!(*ty, 1, "an edge flange");
                *profile_sketch
            }
            other => panic!("{other:?}"),
        }
    };
    let mut h = session();
    assert!(!open(&mut h), "unticked until chosen");
    let c = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(c[0].1.get("profile_sketch").is_none() && c[0].1.get("profile").is_none(), "{}", c[0].1);
    if let Some(Kind::Sheet(Sm::Flange { profile_sketch, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *profile_sketch = true;
    }
    h.frames(2);
    assert!(open(&mut h), "the next window starts as the last one left it");
    // A new session whose egui memory is the one the last session kept.
    let kept = h.ctx.memory(|m| m.clone());
    let mut next = session();
    next.ctx.memory_mut(|m| *m = kept);
    assert!(open(&mut next), "the choice lasts across sessions");
    let c = apply_commands(&next.app, next.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(c[0].1["profile_sketch"], json!(true), "{}", c[0].1);
    let sketches = |app: &SolveApp| app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).count();
    let before = sketches(&next.app);
    run_all(&mut next.app, c);
    assert_eq!(sketches(&next.app), before + 1, "the flange's profile sketch is drawn");
    let f = next.app.session.doc.features.last().unwrap();
    assert!(matches!(f.kind, FeatureKind::SheetFlange { profile: Some(_), .. }), "the flange is made from it");
    assert!(next.app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", next.app.session.model.results);
    // Unticked again, the next window starts unticked.
    if let Some(Kind::Sheet(Sm::Flange { profile_sketch, .. })) = next.app.dialog.as_mut().map(|d| &mut d.kind) {
        *profile_sketch = false;
    }
    next.frames(2);
    assert!(!open(&mut next));
}

/// Review of #3516: an angle given to an edge since removed still goes with the edge left (the
/// command gets it as an object, not a plain point), which the command refuses with a profile.
/// The dialog says so instead of sending it; one plain edge stays fine.
#[test]
fn profile_sketch_refuses_an_edge_with_an_angle_of_its_own() {
    let (app, mut d) = profile_dialog(&[[50.0, 0.0, 2.5], [50.0, 60.0, 2.5]], true);
    let first = edge_point_list(&d.inputs)[0];
    if let Kind::Sheet(Sm::Flange { own, .. }) = &mut d.kind {
        let slot = own_slot(own, first);
        own[slot].1 = "45 deg".into();
    }
    // The second edge is taken out of the picks.
    d.inputs[0].items.truncate(1);
    let edges = flange_edges_segmented(&d.inputs, own_of(&d), &[]).unwrap();
    assert!(matches!(edges.as_slice(), [e] if e.is_object()), "the edge left goes with its own angle: {edges:?}");
    assert_eq!(apply_commands(&app, &d).unwrap_err(), PROFILE_PLAIN_EDGE);
    // Without its own angle it is one plain edge again.
    if let Kind::Sheet(Sm::Flange { own, .. }) = &mut d.kind {
        own.clear();
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c[0].1["edges"], json!([[50.0, 0.0, 2.5]]));
    assert_eq!(c[0].1["profile_sketch"], json!(true));
}

/// The edge's own angle and height, as the dialog holds them.
fn own_of(d: &crate::dialogs::Dialog) -> &[(Vec3, String, String)] {
    match &d.kind {
        Kind::Sheet(Sm::Flange { own, .. }) => own,
        _ => &[],
    }
}

/// Review of #3516: a ticked Profile Sketch is never dropped for a plain flange. Height From
/// other than the outer sharp, several edges and further bends each get a message saying what to
/// change, and with Profile Sketch cleared each makes its plain flange as before.
#[test]
fn profile_sketch_is_refused_not_dropped_where_it_cannot_be_made() {
    let one = [[50.0, 0.0, 2.5]];
    let two = [[50.0, 0.0, 2.5], [50.0, 60.0, 2.5]];
    let cases: [(&[[f64; 3]], usize, bool, &str); 3] =
        [(&one, 1, false, PROFILE_HEIGHT_FROM), (&two, 0, false, PROFILE_ONE_EDGE), (&one, 0, true, PROFILE_NO_BENDS)];
    for (edges, from, bend, why) in cases {
        let (mut app, mut d) = profile_dialog(edges, true);
        if let Kind::Sheet(Sm::Flange { height_from, then, .. }) = &mut d.kind {
            *height_from = from;
            if bend {
                then.push(("45 deg".into(), "10 mm".into(), false));
            }
        }
        assert_eq!(apply_commands(&app, &d).unwrap_err(), why);
        // Cleared, the plain flange goes as before.
        if let Kind::Sheet(Sm::Flange { profile_sketch, .. }) = &mut d.kind {
            *profile_sketch = false;
        }
        let c = apply_commands(&app, &d).unwrap();
        assert!(c[0].1.get("profile_sketch").is_none(), "{}", c[0].1);
        run_all(&mut app, c);
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{why}: {:?}", app.session.model.results);
        assert!(matches!(app.session.doc.features.last().unwrap().kind, FeatureKind::SheetFlange { profile: None, .. }));
    }
}

/// Review of #3516: a flange from a profile sketch reopens with Profile Sketch ticked and keeps
/// its sketch, drawing no other; cleared, the edit sends `profile: null` and the flange becomes a
/// plain one. An edit of a plain flange offers no Profile Sketch (it can't draw one).
#[test]
fn an_edited_flange_keeps_or_clears_its_profile_sketch() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "name": "Lip"})).unwrap();
    let (lip, sketch) = (feature_named(&app, "Lip"), feature_named(&app, "Lip Profile"));
    let count = app.session.doc.features.len();
    let mut e = edit_dialog(&app, lip, None).unwrap();
    assert!(
        matches!(&e.kind, Kind::Sheet(Sm::Flange { profile_sketch: true, editing: true, profile: Some(p), .. }) if *p == sketch),
        "it reopens ticked, with its sketch"
    );
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(c[0].1["params"]["profile"], json!(sketch), "{}", c[0].1);
    assert!(c[0].1["params"].get("profile_sketch").is_none(), "no second sketch: {}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(app.session.doc.features.len(), count, "redefined in place, with no sketch drawn");
    let profile_of = |app: &SolveApp| match app.session.doc.feature(lip).map(|f| &f.kind) {
        Some(FeatureKind::SheetFlange { profile, .. }) => profile.map(|s| s.0),
        _ => panic!("not a flange"),
    };
    assert_eq!(profile_of(&app), Some(sketch));
    // Cleared: an explicit null, and the flange is a plain one.
    if let Kind::Sheet(Sm::Flange { profile_sketch, .. }) = &mut e.kind {
        *profile_sketch = false;
    }
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["profile"], Value::Null, "{}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(profile_of(&app), None, "the profile is cleared");
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    // A plain flange reopened: ticking Profile Sketch can't draw one in an edit, and says so.
    let mut e = edit_dialog(&app, lip, None).unwrap();
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Flange { profile_sketch: false, editing: true, profile: None, .. })));
    let c = apply_commands(&app, &e).unwrap();
    assert!(c[0].1["params"].get("profile").is_none() && c[0].1["params"].get("profile_sketch").is_none(), "{}", c[0].1);
    if let Kind::Sheet(Sm::Flange { profile_sketch, .. }) = &mut e.kind {
        *profile_sketch = true;
    }
    assert_eq!(apply_commands(&app, &e).unwrap_err(), PROFILE_ONLY_NEW);
}

/// The window shows Profile Sketch for a new edge flange and for an edited flange that has a
/// profile, and not for an edited plain flange.
#[test]
fn the_flange_window_shows_profile_sketch_where_it_applies() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[50, 60, 2.5]], "height": 20, "name": "Plain"})).unwrap();
    h.app.run("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "profile_sketch": true, "name": "Lip"})).unwrap();
    h.app.session.selection = edge_sel(&h.app.session, Vec3::new(0.0, 30.0, 2.5)).into_iter().collect();
    h.app.start("sheet.flange");
    h.frames(6);
    assert!(h.widget("Profile Sketch").is_some(), "a new edge flange offers it");
    h.step(&json!({"widget": "Profile Sketch"})).unwrap();
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Sheet(Sm::Flange { profile_sketch: true, .. })), "a click ticks it");
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none());
    for (name, shown) in [("Lip", true), ("Plain", false)] {
        let id = h.app.session.doc.find_feature(name).map(|f| f.id).unwrap();
        h.app.edit_feature(id);
        h.frames(6);
        assert_eq!(h.widget("Profile Sketch").is_some(), shown, "{name}");
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none(), "{name}");
    }
}

/// A 100 x 60 sheet with a base flange, and the Press-in Hardware dialog open with a place on its top face.
fn hardware_dialog_on(place: Option<[f64; 3]>) -> (SolveApp, Dialog) {
    let mut app = plate(crate::ui_kit::LayoutMode::Docked);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.session.selection = place.into_iter().filter_map(|p| face_sel(&app.session, Vec3::new(p[0], p[1], p[2]))).collect();
    app.start("sheet.hardware");
    let dialog = app.dialog.clone().expect("Press-in Hardware opens a dialog");
    (app, dialog)
}

fn the_hardware_of(app: &SolveApp, id: u64) -> solidcraft_engine::doc::Hardware {
    match app.session.doc.feature(id).map(|f| f.kind.clone()) {
        Some(FeatureKind::Hole { hardware: Some(h), .. }) => h,
        other => panic!("not a hardware hole: {other:?}"),
    }
}

/// #17752: the toolbar opens the dialog and runs nothing until OK; the place picked and the kind,
/// thread and length chosen make the commands; a nut takes no length.
#[test]
fn press_in_hardware_dialog_places_the_hardware_where_the_picks_are() {
    let (mut app, empty) = hardware_dialog_on(None);
    let features = app.session.doc.features.len();
    assert!(empty.previews());
    assert_eq!(app.session.doc.features.len(), features, "nothing is run by opening it");
    let refusal = apply_commands(&app, &empty).expect_err("no place picked");
    assert!(refusal.contains("select where the hardware goes"), "{refusal}");

    let (placed_app, mut d) = hardware_dialog_on(Some([50.0, 30.0, 2.5]));
    app = placed_app;
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((c.len(), c[0].0.as_str()), (1, "sheet.hardware"));
    assert_eq!((&c[0].1["kind"], &c[0].1["thread"]), (&json!("nut"), &json!("M3")));
    assert!(c[0].1.get("length").is_none(), "a nut has no length: {}", c[0].1);
    let at = |v: &Value| [0, 1, 2].map(|i| v["position"][i].as_f64().unwrap_or(f64::NAN));
    assert!((at(&c[0].1)[0] - 50.0).abs() < 1e-6 && (at(&c[0].1)[1] - 30.0).abs() < 1e-6, "{}", c[0].1);

    if let Kind::Sheet(Sm::Hardware { kind, thread, length }) = &mut d.kind {
        (*kind, *thread, *length) = (2, "M4".into(), "8 mm".into());
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!((&c[0].1["kind"], &c[0].1["thread"], &c[0].1["length"]), (&json!("stud"), &json!("M4"), &json!("8 mm")));
    run_all(&mut app, c);
    let hole = app.session.doc.features.last().unwrap().id;
    let h = the_hardware_of(&app, hole);
    assert_eq!((h.thread.as_str(), h.part.as_str(), h.length.as_ref().map(|e| e.to_string())), ("M4", "stud.m4", Some("8 mm".to_string())));
    let flat = app.session.execute("sheet.flat_pattern", &json!({})).unwrap();
    assert_eq!(flat["hardware"][0]["length"], 8.0, "{flat}");

    // A stud without its length is not run.
    if let Kind::Sheet(Sm::Hardware { length, .. }) = &mut d.kind {
        length.clear();
    }
    assert!(apply_commands(&app, &d).unwrap_err().contains("needs its length"));
}

/// #25340: editing a contour flange in the unified Flange dialog and switching its pick to the
/// sketch's closed profile redefines the feature cleanly instead of failing as the wrong kind.
#[test]
fn editing_contour_flange_to_base_profile_redefines_cleanly() {
    let mut app = plate(crate::ui_kit::LayoutMode::Docked);
    let sketch = app.session.doc.find_feature("Base").unwrap().id;
    let curves: Vec<String> =
        crate::open_meshing::session_world(&app.session).sketch(sketch).unwrap().sketch.curves.iter().take(2).map(|c| c.id.clone()).collect();
    let flange = app.run("sheet.flange", json!({"type": "contour", "sketch": sketch, "curves": curves, "distance": "20 mm"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let mut d = edit_dialog(&app, flange, None).expect("ContourFlange1 opens in the Flange dialog");
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "timeline.redefine");
    assert_eq!(cmds[0].1["command"], json!("sheet.flange"));
    assert_eq!(cmds[0].1["params"]["type"], json!("base"));
    run_all(&mut app, cmds);
    assert!(matches!(app.session.doc.feature(flange).unwrap().kind, FeatureKind::SheetBase { .. }));
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
}

/// Sketch points are placed with one command for their sketch, every point picked; Edit Feature
/// brings the hardware, its length and the points back, and rebuilds it in place with the same command.
#[test]
fn press_in_hardware_dialog_takes_sketch_points_and_edits_them() {
    let (mut app, _) = hardware_dialog_on(None);
    app.dialog = None;
    app.run("sketch.create", json!({"plane": {"origin": [0, 0, 2.5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pins"})).unwrap();
    app.run("sketch.point", json!({"point": [20, 30], "id": "a"})).unwrap();
    app.run("sketch.point", json!({"point": [80, 30], "id": "b"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.find_feature("Pins").unwrap().id;
    app.session.selection = ["a", "b"].iter().map(|id| Sel::SketchPoint { id: format!("{sketch}:{id}") }).collect();
    app.start("sheet.hardware");
    let mut d = app.dialog.clone().unwrap();
    if let Kind::Sheet(Sm::Hardware { kind, thread, length }) = &mut d.kind {
        (*kind, *thread, *length) = (3, "M3".into(), "6 mm".into());
    }
    let c = apply_commands(&app, &d).unwrap();
    assert_eq!(c.len(), 1, "one command for the sketch: {c:?}");
    assert_eq!((&c[0].1["sketch"], &c[0].1["points"], &c[0].1["kind"]), (&json!(sketch), &json!(["a", "b"]), &json!("standoff")));
    run_all(&mut app, c);
    assert_eq!(app.session.execute("sheet.flat_pattern", &json!({})).unwrap()["hardware"].as_array().map(Vec::len), Some(2));

    let hole = app.session.doc.features.last().unwrap().id;
    let e = edit_dialog(&app, hole, None).expect("a hardware hole is edited in the Hardware window");
    assert!(matches!(&e.kind, Kind::Sheet(Sm::Hardware { kind: 3, thread, length }) if thread == "M3" && length == "6 mm"), "{:?}", e.kind);
    assert_eq!(e.inputs[0].items.len(), 2);
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!((c[0].0.as_str(), c[0].1["command"].as_str()), ("timeline.redefine", Some("sheet.hardware")));
    assert_eq!((&c[0].1["params"]["points"], &c[0].1["params"]["length"]), (&json!(["a", "b"]), &json!("6 mm")));
    run_all(&mut app, c);
    let h = the_hardware_of(&app, hole);
    assert_eq!((h.kind.name(), h.thread.as_str()), ("standoff", "M3"), "the hardware is kept by the edit");
}

/// The form: a nut has no length row and a stud has one; its thread is one the table has for the
/// kind (a thread the new kind lacks falls back to its first); the table's numbers show.
#[test]
fn press_in_hardware_form_offers_the_sizes_the_table_has_for_the_kind() {
    let texts_of = |kind: usize, thread: &str| {
        let (mut app, mut dialog) = hardware_dialog_on(Some([50.0, 30.0, 2.5]));
        let ctx = crate::fonts::test_context();
        if let Kind::Sheet(Sm::Hardware { kind: k, thread: t, .. }) = &mut dialog.kind {
            (*k, *t) = (kind, thread.into());
        }
        let output = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
            if let Kind::Sheet(k) = &mut dialog.kind {
                rows(&mut app, ui, k, &mut dialog.inputs, &dialog.extra);
            }
        });
        let texts: Vec<String> = crate::test_support::text_shapes(&output).map(|text| text.galley.text().to_string()).collect();
        let Kind::Sheet(Sm::Hardware { thread, .. }) = dialog.kind else { panic!("not the hardware form") };
        (texts, thread)
    };
    let (nut, thread) = texts_of(0, "M3");
    assert_eq!(thread, "M3");
    for label in ["Type", "Nut", "Thread", "M3", "Mounting hole 4.25 mm. Sheet at least 0.8 mm thick. Center at least 4.8 mm from an edge or bend."] {
        assert!(nut.iter().any(|t| t == label), "missing {label}: {nut:?}");
    }
    assert!(!nut.iter().any(|t| t == "Length"), "a nut has no length: {nut:?}");
    let (stud, thread) = texts_of(2, "M8");
    assert_eq!(thread, "M8", "a stud comes in M8");
    assert!(stud.iter().any(|t| t == "Length"), "{stud:?}");
    // The standoffs stop at M5: an M8 left over from a stud is M3.
    let (standoff, thread) = texts_of(3, "M8");
    assert_eq!(thread, "M3");
    assert!(standoff.iter().any(|t| t == "Length"), "{standoff:?}");
}

/// A sheet too thin is the preview's error, a centre too near an edge its warning, and a good place
/// has neither: the dialog says why before OK (the form shows both, see the form test).
#[test]
fn press_in_hardware_preview_says_what_the_sheet_cannot_hold() {
    let colors = || crate::preview::Colors {
        body: [1; 4],
        added: [2; 4],
        new_body: [3; 4],
        removed: [4; 4],
        lost: [6; 4],
        selected: [7; 4],
        mirrored: [6; 4],
        style: 0,
        wire_edge: [0, 0, 0, 255],
        hidden_edge: [0, 0, 0, 255],
        edge: [5; 4],
        ghost: false,
        glass_new: false,
        tint_new: true,
        cut_tint: true,
        replaced_ghost: true,
    };
    let preview = |place: [f64; 3], kind: usize, thread: &str| {
        let (app, mut d) = hardware_dialog_on(Some(place));
        if let Kind::Sheet(Sm::Hardware { kind: k, thread: t, length }) = &mut d.kind {
            (*k, *t, *length) = (kind, thread.into(), "8 mm".into());
        }
        let commands = crate::dialogs::preview_commands(&app, &d).expect("the inputs make a command");
        crate::preview::compute(&app.session, &commands, colors())
    };
    let good = preview([50.0, 30.0, 2.5], 0, "M3").unwrap_or_else(|e| panic!("{e}"));
    assert!(good.warning.is_none() && good.error.is_none(), "{:?} {:?}", good.warning, good.error);
    let near = preview([3.0, 30.0, 2.5], 0, "M3").unwrap_or_else(|e| panic!("{e}"));
    assert!(near.warning.as_deref().is_some_and(|w| w.contains("3 mm from the nearest edge, cut-out or other hole")), "{:?}", near.warning);
    // The 2.5 mm sheet is thinner than a flush M6 nut's 3.2 mm.
    let Err(thin) = preview([50.0, 30.0, 2.5], 1, "M6") else { panic!("a sheet too thin is refused") };
    assert!(thin.contains("is 2.5 mm thick") && thin.contains("an M6 flush nut") && thin.contains("at least 3.2 mm"), "{thin}");
    // That refusal says what to change: no Create Issue under it. A kernel failure is no such refusal.
    assert!(crate::dialogs_sheet::hardware_refusal(&thin));
    assert!(!crate::dialogs_sheet::hardware_refusal("`Body1`: what Hole1 cut leaves walls that are not square to the sheet: not supported yet"));
}

/// The window shows a refusal that says what to change (no Create Issue) by reading the engine's
/// words, so each refusal `sheet.hardware` makes for a choice in the window is built here and must
/// be one it recognises: rewording one in the engine fails this test and not silently the display.
#[test]
fn every_choice_refusal_of_sheet_hardware_is_shown_as_guidance() {
    let (mut app, _) = hardware_dialog_on(None);
    app.dialog = None;
    app.run("solid.box", json!({"corner": [200, 0, 0], "length": 50, "width": 50, "height": 2.5, "body_name": "Block"})).unwrap();
    let place = |extra: Value| {
        let mut q = json!({"position": [50, 30, 2.5]});
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        q
    };
    for (what, params) in [
        ("a size the table lacks", place(json!({"kind": "nut", "thread": "M7"}))),
        ("a hole off the table's size", place(json!({"kind": "nut", "thread": "M3", "diameter": "4.5 mm"}))),
        ("a stud without its length", place(json!({"kind": "stud", "thread": "M4"}))),
        ("a nut with a length", place(json!({"kind": "nut", "thread": "M4", "length": "5 mm"}))),
        ("a length of nothing", place(json!({"kind": "stud", "thread": "M4", "length": "0 mm"}))),
        ("a sheet too thin", place(json!({"kind": "flush_nut", "thread": "M6"}))),
        ("a place that is no sheet", json!({"kind": "nut", "thread": "M3", "position": [225, 25, 2.5]})),
    ] {
        let error = app.session.execute("sheet.hardware", &params).expect_err(what).to_string();
        assert!(hardware_refusal(&error), "{what} is not shown as guidance: {error}");
    }
    // A failure of the design is no guidance: it keeps its Create Issue.
    assert!(!hardware_refusal("`Body1`: what Hole1 cut leaves walls that are not square to the sheet: not supported yet"));
}

/// Edit Feature carries a custom hole diameter (4.3 mm for an M3 nut) while the size is the one it
/// was made for; changed to another kind or thread it is the table's again, since the window has no
/// diameter field and the old one would be refused for the new size.
#[test]
fn editing_hardware_keeps_a_custom_hole_only_for_the_size_it_was_made_for() {
    let (mut app, _) = hardware_dialog_on(None);
    app.dialog = None;
    let hole = app.run("sheet.hardware", json!({"kind": "nut", "thread": "M3", "diameter": "4.3 mm", "position": [50, 30, 2.5]})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    let mut e = edit_dialog(&app, hole, None).expect("edit window");
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].1["params"]["diameter"], "4.3 mm", "kept for its own size: {}", c[0].1);
    if let Kind::Sheet(Sm::Hardware { thread, .. }) = &mut e.kind {
        *thread = "M4".into();
    }
    let c = apply_commands(&app, &e).unwrap();
    assert!(c[0].1["params"].get("diameter").is_none(), "an M4's hole is the table's, not the M3's 4.3 mm: {}", c[0].1);
    run_all(&mut app, c);
    assert_eq!(the_hardware_of(&app, hole).thread, "M4", "and the edit is accepted");
}

/// An edit rebuilds one feature: a place added on a face to a hole made at sketch points makes two
/// commands, which an edit refuses rather than quietly applying the first.
#[test]
fn editing_hardware_refuses_a_selection_that_makes_more_than_one_command() {
    let (mut app, _) = hardware_dialog_on(None);
    app.dialog = None;
    app.run("sketch.create", json!({"plane": {"origin": [0, 0, 2.5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pins"})).unwrap();
    app.run("sketch.point", json!({"point": [20, 30], "id": "a"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.find_feature("Pins").unwrap().id;
    app.run("sheet.hardware", json!({"kind": "nut", "thread": "M3", "sketch": sketch, "points": ["a"]})).unwrap();
    let hole = app.session.doc.features.last().unwrap().id;
    let mut e = edit_dialog(&app, hole, None).expect("edit window");
    assert!(apply_commands(&app, &e).is_ok(), "as it was");
    e.inputs[0].items.push(face_sel(&app.session, Vec3::new(70.0, 30.0, 2.5)).expect("a face place"));
    let error = apply_commands(&app, &e).expect_err("two commands in an edit");
    assert!(error.contains("edit changes one feature"), "{error}");
}

/// #25467: when multiple sheet bodies exist (such as a hidden parent component's sheet and an
/// active child component's sheet projected from it), picking an edge in the Flange dialog sends
/// the picked body explicitly and applies the flange to that sheet, never the hidden parent.
#[test]
fn flange_dialog_passes_picked_body_when_multiple_sheets_share_an_edge() {
    let mut app = SolveApp::new(Session::default(), Services::default());
    app.home.open = false;
    app.run("component.create", json!({"name": "Parent", "activate": true})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "ParentSk"})).unwrap();
    app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"type": "base", "sketch": "ParentSk", "body_name": "ParentSheet"})).unwrap();

    app.run("component.create", json!({"name": "Child", "parent": "root", "activate": true})).unwrap();
    app.run("sketch.create", json!({"plane": "XY", "name": "ChildSk"})).unwrap();
    app.run("sketch.project", json!({"refs": [{"body": "ParentSheet", "face": [50, 30, 0]}]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    app.run("sheet.flange", json!({"type": "base", "sketch": "ChildSk", "body_name": "ChildSheet"})).unwrap();
    app.session.visibility.hidden_bodies.push("ParentSheet".into());
    app.session.doc_mut().visibility.hidden_bodies.push("ParentSheet".into());

    app.start("sheet.flange");
    let edge = crate::dialogs::edge_sel_on(&app.session, Some("ChildSheet"), Vec3::new(100.0, 30.0, 0.0)).expect("ChildSheet edge");
    app.dialog.as_mut().unwrap().inputs[0].items.push(edge);
    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "sheet.flange");
    assert_eq!(cmds[0].1["body"], "ChildSheet", "dialog must pass picked body: {}", cmds[0].1);
    run_all(&mut app, cmds);

    let st = app.session.model.state();
    assert_eq!(st.surface_sheets.iter().find(|sh| sh.body == "ParentSheet").unwrap().sheet.panels.len(), 1);
    assert_eq!(st.surface_sheets.iter().find(|sh| sh.body == "ChildSheet").unwrap().sheet.panels.len(), 2);

    // A second translated occurrence of Child keeps its qualified world body name so frames.rs
    // converts its world edge pick through the second placement's transform, not the first's.
    app.run("occurrence.copy", json!({"component": "Child", "translate": [200, 0, 0]})).unwrap();
    let world = crate::open_meshing::session_world(&app.session);
    let second = world
        .bodies
        .iter()
        .find(|b| b.definition_name() == "ChildSheet" && b.name != "ChildSheet")
        .expect("second placement of ChildSheet")
        .name
        .clone();
    app.start("sheet.flange");
    let edge2 = crate::dialogs::edge_sel_on(&app.session, Some(&second), Vec3::new(200.0, 30.0, 0.0)).expect("second occurrence edge");
    app.dialog.as_mut().unwrap().inputs[0].items.push(edge2);
    let cmds2 = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds2[0].1["body"], second, "must preserve qualified occurrence name: {}", cmds2[0].1);
    run_all(&mut app, cmds2);
    assert_eq!(
        app.session.model.state().surface_sheets.iter().find(|sh| sh.body == "ChildSheet").unwrap().sheet.panels.len(),
        3,
        "flange picked on the translated second occurrence must transform into ChildSheet's definition frame"
    );
}

/// #24409: a line on two sheets that lie on each other bends the one whose face is picked as the
/// side that stays. With no face picked, OK is refused and says to pick it.
#[test]
fn fold_and_jog_dialogs_bend_the_sheet_whose_face_is_picked() {
    for (id, row) in [("sheet.fold", "Fixed Face"), ("sheet.jog", "Stationary Side")] {
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.home.open = false;
        app.run("sheet.manage_rules", json!({"name": "Two", "thickness": 2, "bend_radius": 2, "active": true})).unwrap();
        for (body, z) in [("Lower", 0), ("Upper", 2)] {
            app.run("sketch.create", json!({"plane": "XY", "offset": z, "name": format!("{body}Sk")})).unwrap();
            app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})).unwrap();
            app.run("sketch.finish", json!({})).unwrap();
            app.run("sheet.flange", json!({"type": "base", "sketch": format!("{body}Sk"), "body_name": body})).unwrap();
        }
        app.run("sketch.create", json!({"plane": "XY", "offset": 2, "name": "LineSk"})).unwrap();
        app.run("sketch.line", json!({"points": [[40, 0], [40, 60]], "ids": ["bend"]})).unwrap();
        app.run("sketch.finish", json!({})).unwrap();
        let sketch = app.session.doc.find_feature("LineSk").unwrap().id;
        app.start(id);
        app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::SketchCurve { id: "bend".into(), sketch: Some(sketch) });
        let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds[0].1.get("body"), None, "{id}: {}", cmds[0].1);
        let refused = app.session.execute(id, &cmds[0].1).unwrap_err().to_string();
        assert!(refused.contains("Lower and Upper") && refused.contains(&format!("pick the {row}")), "{id}: {refused}");

        app.dialog.as_mut().unwrap().inputs[1].items.push(Sel::Face { body: "Upper".into(), index: 0, point: Vec3::new(20.0, 30.0, 4.0) });
        let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds[0].1["body"], "Upper", "{id}: {}", cmds[0].1);
        run_all(&mut app, cmds);
        let st = app.session.model.state();
        let panels = |body: &str| st.surface_sheets.iter().find(|sh| sh.body == body).unwrap().sheet.panels.len();
        assert_eq!(panels("Lower"), 1, "{id}");
        assert!(panels("Upper") > 1, "{id}");
    }
}

/// A stretch's relief describes the junction at its own far end, so splitting the stretch in two
/// leaves the relief on the last part: the new junction in the middle takes none.
#[test]
fn a_split_stretch_keeps_its_relief_at_its_outer_end() {
    let mut list = vec![
        SegmentRow { from: "0".into(), to: "0.5".into(), equal: false, ..Default::default() },
        SegmentRow { from: "0.5".into(), to: "1".into(), equal: false, relief: Some((2, "3 mm".into(), "1 mm".into())), ..Default::default() },
    ];
    add_segment(&mut list);
    assert_eq!(list.len(), 3);
    assert_eq!(list[2].relief, Some((2, "3 mm".into(), "1 mm".into())), "the relief stays at the outer end");
    assert_eq!(list[1].relief, None, "the junction the split made takes none");
}

/// Deleting a stretch in the Flange dialog moves its relief to the row that takes its end, and the
/// first stretch's relief (no row ends where it did) goes with it.
#[test]
fn deleting_a_stretch_moves_its_relief_to_the_row_that_takes_its_end() {
    let rows = || {
        vec![
            SegmentRow { from: "0".into(), to: "0.3".into(), equal: false, ..Default::default() },
            SegmentRow { from: "0.3".into(), to: "0.8".into(), equal: false, relief: Some((3, String::new(), String::new())), ..Default::default() },
            SegmentRow { from: "0.8".into(), to: "1".into(), equal: false, ..Default::default() },
        ]
    };
    let mut list = rows();
    remove_segment(&mut list, 1);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].relief, Some((3, String::new(), String::new())), "the row that takes the removed end takes its relief");
    let mut first = rows();
    first[0].relief = Some((4, String::new(), String::new()));
    remove_segment(&mut first, 0);
    assert!(
        !first.iter().any(|r| r.relief.as_ref().is_some_and(|(shape, _, _)| *shape == 4)),
        "no row ends where the first stretch did: its relief goes"
    );
}

/// Edit Feature keeps a segment's whole relief (`shape`, `width`, `depth`) and sends it back byte
/// for byte: a field the dialog does not hold would be dropped on every edit.
#[test]
fn editing_a_flange_keeps_every_segments_relief() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    let params = json!({
        "type": "edge",
        "edges": [{"point": [50.0, 0.0, 2.5], "segments": [
            {"from": 0.0, "to": 0.4, "angle": "90 deg", "height": "20 mm",
             "relief": {"shape": "straight", "width": "3 mm", "depth": "1 mm"}},
            {"from": 0.4, "to": 0.7, "angle": "90 deg", "height": "15 mm",
             "relief": {"shape": "obround"}},
            {"from": 0.7, "to": 1.0, "angle": "45 deg", "height": "15 mm", "flip": false}
        ]}],
        "height": "20 mm",
        "angle": "90 deg",
        "position": "inside",
        "flip": false
    });
    app.run("sheet.flange", params.clone()).unwrap();
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    let f = app.session.doc.features.last().unwrap().clone();
    let e = edit_dialog(&app, f.id, None).unwrap();
    let c = apply_commands(&app, &e).unwrap();
    assert_eq!(c[0].0, "timeline.redefine");
    assert_eq!(
        serde_json::to_string(&c[0].1["params"]).unwrap(),
        serde_json::to_string(&params).unwrap(),
        "the edit sends the reliefs back as they were: {}",
        c[0].1["params"]
    );
}
/// Deleting a stretch that asks for no relief clears the relief of the row that takes its end, and
/// no relief is left on the last stretch, which ends at the edge's end where no junction is.
/// Carrying only a `Some` relief left the predecessor's stale one behind, at the edge's end as
/// likely as anywhere (FR-13).
#[test]
fn deleting_a_stretch_without_relief_clears_the_one_before_it() {
    let rows = || {
        vec![
            SegmentRow { from: "0".into(), to: "0.3".into(), equal: false, relief: Some((2, String::new(), String::new())), ..Default::default() },
            SegmentRow { from: "0.3".into(), to: "0.8".into(), equal: false, ..Default::default() },
            SegmentRow { from: "0.8".into(), to: "1".into(), equal: false, ..Default::default() },
        ]
    };
    // The removed stretch asks for no relief: the row that takes its end takes that, so the stale
    // relief it carried is cleared.
    let mut list = rows();
    remove_segment(&mut list, 1);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].relief, None, "the row that takes the removed end keeps a relief the removed row did not ask for");
    assert_eq!(list[1].relief, None, "the last stretch carries no relief");
    assert_eq!((list[0].from.as_str(), list[0].to.as_str()), ("0", "0.8"), "the gap is bridged as before");
    // Deleting the last stretch takes the relief of the stretch before it with it: that stretch now
    // ends at the edge's end, where there is no junction to relieve.
    let mut last = rows();
    last[1].relief = Some((3, "2 mm".into(), "1 mm".into()));
    remove_segment(&mut last, 2);
    assert_eq!(last.len(), 2);
    assert_eq!(last[1].relief, None, "a relief is left at the edge's end, where no junction is");
    assert_eq!(last[0].relief, Some((2, String::new(), String::new())), "the junction at 0.3 keeps its relief");
}

/// The window shows no box for an unfold's fixed point, so OK keeps the stored one: a hat's top
/// stays at z 56 to 58.5, where it was unfolded about.
#[test]
fn editing_an_unfold_keeps_its_fixed_point() {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
    let profile = json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"});
    app.run("sketch.create", profile).unwrap();
    app.run("sketch.line", json!({"points": [[-29, 0], [-21.55, 0], [-21.55, 56], [21.55, 56], [21.55, 0], [29, 0]]})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let hat = json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "l2", "l3", "l4", "l5"], "distance": "40 mm", "flip": true});
    app.run("sheet.flange", hat).unwrap();
    let id = app.run("sheet.unfold", json!({"fixed": [0, 0, 58.5]})).unwrap()["feature"].as_u64().unwrap();
    let before = app.session.doc.feature(id).unwrap().kind.clone();
    let flat = app.session.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"].clone();
    assert!((flat["max"][2].as_f64().unwrap_or(0.0) - 58.5).abs() < 1e-6, "{flat}");
    let d = edit_dialog(&app, id, None).unwrap();
    let c = apply_commands(&app, &d).unwrap();
    run_all(&mut app, c);
    assert_eq!(app.session.doc.feature(id).unwrap().kind, before);
    assert_eq!(app.session.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["bbox"], flat);
    // A script's `fixed: null` still takes it away.
    app.run("timeline.redefine", json!({"feature": id, "command": "sheet.unfold", "params": {"fixed": null}})).unwrap();
    assert_ne!(app.session.doc.feature(id).unwrap().kind, before);
}

#[test]
fn inch_segment_relief_dimensions_reach_the_command_in_inches() {
    let mut app = plate(crate::ui_kit::LayoutMode::Floating);
    app.run("sheet.flange", json!({"sketch": "Base"})).unwrap();
    app.run("document.units", json!({"units": "in"})).unwrap();
    app.session.selection = vec![edge_sel(&app.session, Vec3::new(50.0, 0.0, 2.5)).unwrap()];
    app.start("sheet.flange");
    let mut d = app.dialog.clone().unwrap();
    let point = edge_point_list(&d.inputs)[0];
    if let Kind::Sheet(Sm::Flange { segments, .. }) = &mut d.kind {
        let slot = segments_slot(segments, point);
        let rows = &mut segments[slot].1;
        add_segment(rows);
        add_segment(rows);
        rows[0].relief = Some((3, "0.1".into(), "0.2".into()));
    } else {
        panic!("expected flange dialog");
    }
    let commands = apply_commands(&app, &d).unwrap();
    let relief = &commands[0].1["edges"][0]["segments"][0]["relief"];
    assert_eq!(relief["width"], "0.1 in");
    assert_eq!(relief["depth"], "0.2 in");
    // An inch is exactly 25.4 mm: these entries request 2.54 and 5.08 mm.
    assert!((app.session.doc.eval(relief["width"].as_str().unwrap(), ValueKind::Length).unwrap() - 2.54).abs() < 1e-12);
    assert!((app.session.doc.eval(relief["depth"].as_str().unwrap(), ValueKind::Length).unwrap() - 5.08).abs() < 1e-12);
}

#[test]
fn segment_relief_choices_offer_only_cuts_and_none() {
    assert_eq!(SEGMENT_RELIEF_LABELS, ["None", "Straight", "Rectangular", "Obround", "Tear"]);
    for shape in 2..SEGMENT_RELIEFS.len() {
        let row = SegmentRow { relief: Some((shape, "2 mm".into(), "1 mm".into())), ..Default::default() };
        let fields = StretchFields::new(0, &row, false);
        assert_eq!(fields.relief.0 + 1, shape);
    }
    let row = SegmentRow { relief: Some((1, String::new(), String::new())), ..Default::default() };
    assert_eq!(StretchFields::new(0, &row, false).relief.0, 0);
}

#[test]
fn a_saved_notch_relief_survives_editing_the_flange() {
    let picks = [Sel::Edge { body: "Sheet".into(), index: 0, point: Vec3::ZERO }];
    let keys = ["edge".to_string()];
    let mut own = Vec::new();
    let mut segments = Vec::new();
    let mut rows = edge_rows(&picks, &keys, &mut own, &mut segments, false);
    let edge = &mut rows[0];
    add_segment(&mut edge.list);
    edge.list[0].relief = Some((1, "2 mm".into(), "1 mm".into()));
    edge.stretches = edge.list.iter().enumerate().map(|(i, row)| StretchFields::new(i, row, false)).collect();
    // The dialog shows the notch as None; finishing unchanged keeps the saved input as it was.
    assert_eq!(edge.stretches[0].relief.0, 0);
    edge.finish(false);
    assert_eq!(edge.list[0].relief, Some((1, "2 mm".into(), "1 mm".into())));
    // Choosing a cut replaces it at a junction. Add a following stretch so the cut is not
    // requested at the edge's end, where the dialog deliberately clears cuts.
    add_segment(&mut edge.list);
    assert_eq!(edge.list.len(), 2);
    assert_eq!(edge.list[0].to, edge.list[1].from);
    assert_eq!(edge.list[0].relief, Some((1, "2 mm".into(), "1 mm".into())));
    edge.stretches = edge.list.iter().enumerate().map(|(i, row)| StretchFields::new(i, row, false)).collect();
    // The dialogue omits notch: choice 2 is Rectangular, saved at shape index 3.
    assert_eq!(SEGMENT_RELIEF_LABELS[2], "Rectangular");
    assert_eq!(SEGMENT_RELIEFS[3], "rectangular");
    edge.stretches[0].relief.0 = 2;
    edge.finish(false);
    assert_eq!(edge.list[0].relief.as_ref().map(|r| r.0), Some(3));
    assert_eq!(edge.list[0].relief, Some((3, "2 mm".into(), "1 mm".into())));
}

#[test]
fn the_last_stretch_cannot_save_a_junction_relief() {
    let picks = [Sel::Edge { body: "Sheet".into(), index: 0, point: Vec3::ZERO }];
    let keys = ["edge".to_string()];
    let mut own = Vec::new();
    let mut segments = Vec::new();
    let mut rows = edge_rows(&picks, &keys, &mut own, &mut segments, false);
    let edge = &mut rows[0];
    add_segment(&mut edge.list);
    add_segment(&mut edge.list);
    for row in &mut edge.list {
        row.relief = Some((2, "2 mm".into(), "1 mm".into()));
    }
    edge.stretches = edge.list.iter().enumerate().map(|(i, row)| StretchFields::new(i, row, false)).collect();
    edge.finish(false);
    assert!(edge.list[0].relief.is_some());
    assert!(edge.list.last().unwrap().relief.is_none());
}
