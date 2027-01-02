//! User scenarios in the real UI, headless (see `solidcraft_ui_egui::scenario`). Each JSON file
//! under `tests/scenarios/` is one workflow done with clicks, keys and drags, and one test here:
//! `build.rs` makes a test per file, named after it. A scenario waiting for a fix starts with a
//! `{"pending": "why"}` step (its test is ignored with that reason). Adding a scenario is adding
//! its file.

use solidcraft_engine::geom::prelude::*;
use solidcraft_ui_egui::scenario::Harness;

fn run(name: &str) {
    // Every command family, before the first command lookup: this binary doesn't otherwise link
    // engine-app, so its load-time install (`test-support`) would not run.
    solidcraft_engine_app::install();
    let path = format!("{}/tests/scenarios/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let steps: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut h = Harness::new();
    if let Err(e) = h.run(&steps) {
        panic!("{name}: {e}");
    }
}

include!(concat!(env!("OUT_DIR"), "/scenario_tests.rs"));

/// A scenario file named by `SOLIDCRAFT_SCENARIO_FILE` (for trying one out):
/// `SOLIDCRAFT_SCENARIO_FILE=x.json cargo test --test scenarios adhoc -- --ignored --nocapture`.
#[test]
#[ignore]
fn adhoc() {
    solidcraft_engine_app::install();
    let Ok(path) = solidcraft_engine::geom::env::var("SCENARIO_FILE").ok_or(()) else { return };
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let steps: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut h = Harness::new();
    if let Err(e) = h.run(&steps) {
        panic!("{path}: {e}");
    }
}

#[test]
fn horizontal_history_selects_a_feature_at_its_lower_edge() {
    use serde_json::json;
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    h.step(&json!({"call":"ui.resize","params":{"width":1280,"height":720}})).unwrap();
    // Fill the strip so its scrollbar lies below the first few feature buttons.
    for i in 0..52 {
        h.app.run("sketch.create", json!({"plane":"XY","name":format!("Sketch{i}")})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(3);
    let [x, y] = h.at(&json!({"handle":"timeline:Sketch2"})).unwrap();
    // Two points above the bottom of the 28-point button, over the scrollbar thumb.
    h.step(&json!({"click":[x, y + 12.0]})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Feature { id: h.app.session.doc.features[2].id }]);
}

#[test]
fn horizontal_history_scrollbar_is_grabbable_in_the_lane_below_chips() {
    use serde_json::json;

    let mut h = Harness::new();
    h.step(&json!({"call":"ui.resize","params":{"width":1280,"height":720}})).unwrap();
    // Create a component so the "All components" toggle renders, then overflow the History strip.
    h.app.run("component.create", json!({"name":"Part"})).unwrap();
    for i in 0..52 {
        h.app.run("sketch.create", json!({"plane":"XY","name":format!("Sketch{i}")})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(3);
    let strip = solidcraft_ui_egui::scenario::rect_of("history:strip").expect("history strip rect");
    assert!((strip.height() - 44.0).abs() < 0.5, "expected 44-point History strip, got {}", strip.height());
    // "All components" stays vertically centred in the strip.
    let [_, toggle_y] = h.at(&json!({"handle":"timeline:components"})).unwrap();
    assert!((toggle_y - f64::from(strip.center().y)).abs() < 0.5, "toggle y {toggle_y} != strip center {}", strip.center().y);
    let [before_x, _] = h.at(&json!({"handle":"timeline:Sketch2"})).unwrap();
    // The host's two-point inset, then the chips' 6..34: one point under them is well above the
    // two-point idle bar.
    let t = solidcraft_theme::Tokens::get();
    let bar_y = strip.top() + t.space_2 + 6.0 + 28.0 + 1.0;
    h.step(&json!({"drag":[[before_x, bar_y], [before_x + 120.0, bar_y]]})).unwrap();
    h.frames(2);
    let [after_x, _] = h.at(&json!({"handle":"timeline:Sketch2"})).unwrap();
    assert!(after_x < before_x - 20.0, "dragging the scrollbar lane scrolled the strip ({before_x} -> {after_x})");
    assert!(h.app.session.selection.is_empty(), "dragging the scrollbar must not select a feature");
    // The bar also reaches past the host's content clip, to one point short of the card's edge.
    let low_y = strip.bottom() - t.space_2 * 0.75;
    h.step(&json!({"drag":[[before_x + 120.0, low_y], [before_x, low_y]]})).unwrap();
    h.frames(2);
    let [back_x, _] = h.at(&json!({"handle":"timeline:Sketch2"})).unwrap();
    assert!(back_x > after_x + 20.0, "dragging at the bar's lower edge scrolled the strip back ({after_x} -> {back_x})");
}

#[test]
fn two_distance_fillet_applies_both_fields_and_flips_the_faces() {
    use serde_json::json;
    use solidcraft_engine::doc::{Document, FeatureKind, FilletStyle};

    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":21, "width":13, "height":9, "body_name":"Block"})).unwrap();
    h.app.run("select.set", json!({"items":[{"type":"edge", "body":"Block", "point":[21,6.5,9]}]})).unwrap();
    h.run(&json!([
        {"call":"ui.resize","params":{"width":1280,"height":720}},
        {"start":"solid.fillet"},
        {"click":{"handle":"dialog:Type"}},
        {"click":{"handle":"dialog:Type:ui.fillet_two_distance"}},
        {"click":{"handle":"dialog:ui.distance_1"}},
        {"key":"A","cmd":true},
        {"text":"5 mm"},
        {"click":{"handle":"dialog:ui.distance_2"}},
        {"key":"A","cmd":true},
        {"text":"2 mm"},
        {"click":{"handle":"dialog:ui.fillet_flip_sides"}},
        {"call":"ui.resize","params":{"width":1000,"height":640}}
    ]))
    .unwrap();
    for row in ["ui.distance_1", "ui.distance_2", "ui.fillet_flip_sides"] {
        assert!(h.at(&json!({"handle":format!("dialog:{row}")})).is_ok(), "{row}");
    }
    h.run(&json!([
        {"click":{"handle":"dialog:OK"}},
        {"expect":{"dialog":null,"errors":0}}
    ]))
    .unwrap();

    let reopened = Document::from_json(&h.app.session.doc.to_json()).unwrap();
    let fillet = reopened
        .features
        .iter()
        .find_map(|feature| match &feature.kind {
            FeatureKind::Fillet { style: FilletStyle::TwoDistance { distance2, flip }, radius, .. } => Some((radius, distance2, flip)),
            _ => None,
        })
        .expect("a saved two-distance fillet");
    assert_eq!((fillet.0.to_string(), fillet.1.to_string(), *fillet.2), ("5 mm".into(), "2 mm".into(), true));
    let mut session = solidcraft_engine::Session::new(reopened);
    let result = session.execute("inspect.measure", &json!({})).unwrap();
    let volume = result["total"]["volume_mm3"].as_f64().unwrap();
    let expected = 21.0 * 13.0 * 9.0 - 13.0 * 10.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!((volume - expected).abs() < 1e-3, "{volume} vs {expected}");
}

#[test]
fn angle_dimension_both_interactive_workflows() {
    use serde_json::json;
    for preselect in [false, true] {
        let mut h = Harness::new();
        h.run(&json!([
            {"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}},
            {"call":"engine.execute","params":{"command":"sketch.line","params":{"points":[[0,0],[40,0]]}}},
            {"call":"engine.execute","params":{"command":"sketch.line","params":{"points":[[0,0],[30,30]]}}},
            {"call":"ui.view","params":{"view":"top"}}
        ]))
        .unwrap();
        // Pick the lines away from MID snaps so this remains an angular workflow.
        let picks = json!([
            {"click":{"sketch":[10,0]}},
            {"click":{"sketch":[10,10]},"shift":true}
        ]);
        if preselect {
            h.run(&picks).unwrap();
            h.run(&json!([{ "key":"D" }])).unwrap();
        } else {
            h.run(&json!([{ "key":"D" }])).unwrap();
            h.run(&picks).unwrap();
        }
        h.run(&json!([
            {"click":{"sketch":[20,8]}},
            {"text":"45"}, {"key":"Enter"},
            // Inspect reports an angle parameter in degrees: the 45 typed is π/4 rad.
            {"expect":{"errors":0,"param":{"d1":45.0}}}
        ]))
        .unwrap();
        let sk = &h.app.session.model.state().sketches[0].sketch;
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Angle { .. })));
    }
}

/// The conic tool still places a curve in three clicks (start, end, apex), the way it always
/// has, defaulting to a parabola (`rho` 0.5). A further drag on the curve itself (not on one of
/// its three points) reads `rho` off where the drag lands between the chord's midpoint and the
/// apex, so an ellipse or a hyperbola is a drag away rather than a fourth click away. The apex
/// stays an ordinary, separately draggable point: dragging it slides the curve's tangent point
/// and leaves `rho` alone. Both drags are tried after leaving the tool with Escape, the way a
/// person reshapes anything else they have just drawn (the tool is sticky, placing more conics
/// on further clicks, the way the ellipse and slot tools already are too).
#[test]
fn dragging_a_conic_after_the_tool_sets_rho_and_its_apex_stays_separately_draggable() {
    use serde_json::json;
    let mut h = Harness::new();
    h.run(&json!([
        {"call": "engine.execute", "params": {"command": "sketch.create", "params": {"plane": "XY"}}},
        {"call": "ui.view", "params": {"view": "top"}},
        {"start": "sketch.conic"},
        {"click": {"sketch": [0, 0]}},
        {"click": {"sketch": [40, 0]}},
        {"click": {"sketch": [20, 20]}},
        {"key": "Escape"},
        {"expect": {"errors": 0}}
    ]))
    .unwrap();

    let sk = h.app.session.model.state().sketches[0].sketch.clone();
    let (ci, apex_idx, rho) = sk
        .curves
        .iter()
        .enumerate()
        .find_map(|(i, c)| match c.kind {
            solidcraft_engine::sketch::CurveKind::Conic { apex, rho, .. } => Some((i, apex, rho)),
            _ => None,
        })
        .expect("the three clicks created a conic");
    assert!((rho - 0.5).abs() < 1e-6, "default rho {rho}");
    let apex_before = sk.point(apex_idx).expect("apex point resolves");
    assert!(apex_before.dist(cad_values::Vec2::new(20.0, 20.0)) < 1e-6);

    // Grabbed on the curve itself, at its default-rho midpoint (20, 10): the chord's midpoint
    // is (20, 0), the apex (20, 20), so (20, 14) is 0.7 of the way from one to the other.
    h.run(&json!([
        {"drag": [{"sketch": [20, 10]}, {"sketch": [20, 14]}], "steps": 4},
        {"expect": {"errors": 0}}
    ]))
    .unwrap();
    let sk_after_rho_drag = h.app.session.model.state().sketches[0].sketch.clone();
    let rho_after = match sk_after_rho_drag.curves[ci].kind {
        solidcraft_engine::sketch::CurveKind::Conic { rho, .. } => rho,
        ref k => panic!("not a conic: {k:?}"),
    };
    assert!((rho_after - 0.7).abs() < 0.02, "rho after drag {rho_after}");
    let apex_after_rho_drag = sk_after_rho_drag.point(apex_idx).expect("apex point resolves");
    assert!(apex_before.dist(apex_after_rho_drag) < 1e-6, "the apex moved on a curve-body drag");

    // Grabbed on the apex point itself: it slides, and rho is left as the previous drag set it.
    h.run(&json!([
        {"drag": [{"sketch": [20, 20]}, {"sketch": [10, 30]}], "steps": 4},
        {"expect": {"errors": 0}}
    ]))
    .unwrap();
    let sk_after_apex_drag = h.app.session.model.state().sketches[0].sketch.clone();
    let apex_after = sk_after_apex_drag.point(apex_idx).expect("apex point still resolves");
    assert!(apex_before.dist(apex_after) > 1.0, "apex did not move: still at {apex_after:?}");
    let rho_final = match sk_after_apex_drag.curves[ci].kind {
        solidcraft_engine::sketch::CurveKind::Conic { rho, .. } => rho,
        ref k => panic!("not a conic: {k:?}"),
    };
    assert!((rho_final - 0.7).abs() < 0.02, "rho changed on an apex drag: {rho_final}");
    // The same curve, reshaped in place (not replaced): the id survives both drags.
    assert_eq!(sk_after_apex_drag.curves.get(ci).map(|c| &c.id), sk.curves.get(ci).map(|c| &c.id));
}

#[test]
fn home_tab_and_file_recent_open_designs() {
    use serde_json::json;
    let mut h = Harness::new();
    let path = h.dir.join("recent.solidcraft").to_string_lossy().into_owned();
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"solid.box","params":{"length":10,"width":10,"height":10}}},
        {"call":"engine.execute","params":{"command":"file.save_as","params":{"path":path}}},
        {"click":{"handle":"tab:home"}},
        {"expect":{"home":true,"documents":1}},
        {"click":{"handle":"tab:design:0"}},
        {"expect":{"home":false,"bodies":1}},
        {"click":{"handle":"tab:home"}},
        {"click":{"handle":"home:recent:0"}},
        {"until":{"file_busy":false}},
        {"expect":{"home":false,"bodies":1,"documents":1}},
        {"click":{"handle":"appbar:folder"}},
        {"widget":"Open Recent"}
    ]))
    .unwrap();
    // The Open Recent row reads "recent.solidcraft — <folder>", with the folder shortened to `~/…`
    // inside the home folder (where Windows keeps its temp folder). Find the row by its file name:
    // no row shows the full path.
    h.run(&json!([
        {"widget":"recent.solidcraft"},
        {"until":{"file_busy":false}},
        {"expect":{"home":false,"bodies":1,"documents":1}}
    ]))
    .unwrap();
}

#[test]
fn sketch_toolbar_imports_use_file_picker() {
    use serde_json::json;
    let mut h = Harness::new();
    let path = h.dir.join("drawing.svg");
    std::fs::write(
        &path,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M 0 0 L 40 0 L 40 20 L 0 20 Z"/></svg>"#,
    )
    .unwrap();
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}},
        {"choose_file":path},
        {"start":"sketch.insert_svg"},
        // The picked drawing is placed first (#2605): OK adds it.
        {"expect":{"dialog":"InsertDrawing","sketch_curves":{"own":0}}},
        {"key":"Enter"},
        {"expect":{"errors":0,"sketch_curves":{"own":4}}}
    ]))
    .unwrap();
}

/// A drawing's built-in words with the catalogs as the app embeds them (#19884). This binary links
/// the crate without `cfg(test)`, as the app does: every catalog but English and the right-to-left
/// ones is a table with no JSON. Each word a language's catalog has for paper prints as that text in
/// a drawing in that language: from the table (French, German, Japanese), or from the JSON the
/// right-to-left catalogs keep (Arabic, Hebrew).
#[test]
fn a_drawings_words_print_in_its_language_from_the_catalogs_the_app_embeds() {
    use solidcraft_engine::geom::cell::PaperText;
    use solidcraft_engine::paper_words;
    solidcraft_ui_egui::i18n::install();
    let catalogs = [
        ("fr", include_str!("../../../assets/locales/fr.json")),
        ("de", include_str!("../../../assets/locales/de.json")),
        ("ja", include_str!("../../../assets/locales/ja.json")),
        ("ar", include_str!("../../../assets/locales/ar.json")),
        ("he", include_str!("../../../assets/locales/he.json")),
    ];
    for (language, catalog) in catalogs {
        let catalog: serde_json::Value = serde_json::from_str(catalog).unwrap();
        let on_paper = |id: &str| id.starts_with("drawing.paper.") || id == "revision.first_issue";
        let words: Vec<_> = catalog.as_object().unwrap().iter().filter(|(id, _)| on_paper(id)).collect();
        assert!(words.len() >= 65, "{language} has only {} of the 65 words for paper", words.len());
        for (id, text) in words {
            assert_eq!(paper_words::resolve(language, &PaperText::built_in(id)), text.as_str().unwrap(), "{language}: {id}");
        }
    }
}

#[test]
fn narrow_toolbar_reaches_collapsed_commands() {
    use serde_json::json;
    let mut h = Harness::new();
    h.run(&json!([
        // At 640 wide the ribbon still needs no » menu: Construct's three buttons (Plane, Axis
        // and Point) fold into the panel's own button.
        {"call":"ui.resize","params":{"width":640,"height":800}},
        {"expect":{"shown_handles":["collapsed:MODEL:CONSTRUCT"],"hidden_handles":["toolbar:overflow","button:construct.plane"]}},
        // Too narrow for every button: the panels go into the » menu.
        {"call":"ui.resize","params":{"width":440,"height":800}},
        {"expect":{"shown_handles":["toolbar:overflow"],"hidden_handles":["button:construct.plane","collapsed:MODEL:CONSTRUCT"]}},
        {"click":{"handle":"toolbar:overflow"}},
        {"widget":"CONSTRUCT"},
        {"expect":{"shown_handles":["toolbar:construct.plane"]}},
        {"click":{"handle":"toolbar:construct.plane"}},
        {"expect":{"dialog":"ConstructAuto"}}
    ]))
    .unwrap();
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn sketch_finish_plugin(h: &Harness, fail_after: bool) -> String {
    use serde_json::json;
    let command = "sketch.finish";
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let template =
        include_str!("../../engine/src/plugin/fixture.wat").replace("\r\n", "\n").replace("__PACKAGE__", package).replace("__VERSION__", version);
    let calls = "      call $box\n      call $box\n";
    assert!(template.contains(calls));
    let command_length = "      i32.const 9\n";
    let params_length = "      i32.const 33\n";
    let original_data = r#"(data (;1;) (i32.const 1024) "{\22length\22:2,\22width\22:3,\22height\22:4}")"#;
    assert!(template.contains(command_length) && template.contains(params_length) && template.contains(original_data));
    let body = if fail_after { "      call $box\n      unreachable\n" } else { "      call $box\n" };
    let wat = template
        .replacen(calls, body, 1)
        .replacen(command_length, &format!("      i32.const {}\n", command.len()), 1)
        .replacen(params_length, "      i32.const 2\n", 1)
        .replace(original_data, r#"(data (;1;) (i32.const 1024) "{}")"#)
        .replace(r#""solid.box""#, &format!("\"{command}\""));
    let dir = h.dir.join("sample");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"id":"sample","name":"Sketch exit","version":"1","capabilities":["commands@0.1"],"runtime":{
            "module":"plugin.wasm",
            "entries":[{"name":"make","effect":"edit","input_schema":{"type":"object"}}],
            "commands":[command]
        }})
        .to_string(),
    )
    .unwrap();
    dir.to_string_lossy().into_owned()
}

#[test]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn approved_plugin_sketch_finish_restores_saved_camera_only_after_success() {
    use serde_json::json;
    for fail_after in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.sketch_exit_view = solidcraft_ui_egui::prefs::SketchExitView::Previous;
        h.call("ui.view", json!({"view":"iso"}));
        h.settle();
        let before_sketch = h.app.cam;
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.step(&json!({"click":{"plane":"XY"}})).unwrap();
        h.settle();
        h.app.run("sketch.line", json!({"points":[[0,0],[30,10]]})).unwrap();
        h.app.start("sketch.line");
        assert!(h.app.tool.is_some());
        assert!(h.app.pre_sketch_cam.is_some());
        let open = h.app.session.active_sketch;
        let saved_view = h.app.pre_sketch_cam;
        let saved_component = h.app.pre_sketch_component.clone();
        let tool = h.app.tool.as_ref().unwrap().cmd;
        let camera = h.app.cam;
        let before = h.app.session.doc.to_json();
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        let path = sketch_finish_plugin(&h, fail_after);
        let inspected = h.app.run("plugin.inspect", json!({"path":path})).unwrap();
        // call_queued enters offload_control; call() executes the direct
        // handler and does not exercise the accepted plugin worker result.
        let (reply, _) =
            h.call_queued("engine.execute", json!({"command":"plugin.run","params":{"path":path,"approval":inspected["approval"],"entry":"make"}}));
        assert_eq!(reply["ok"], !fail_after, "trap {fail_after}: {reply}");
        if fail_after {
            assert_eq!(h.app.session.active_sketch, open);
            assert_eq!(h.app.pre_sketch_cam, saved_view);
            assert_eq!(h.app.pre_sketch_component, saved_component);
            assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some(tool));
            assert_eq!(h.app.cam, camera);
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        } else {
            assert_eq!(h.app.session.active_sketch, None);
            assert!(h.app.tool.is_none());
            assert!(h.app.pre_sketch_cam.is_none());
            assert!(h.app.pre_sketch_component.is_none());
            assert_eq!(h.app.cam, before_sketch, "restore the view saved on interactive entry");
        }
    }
}

/// A loft that builds but has no canvas handles says so in its dialog, and why. The reason is the
/// engine's own, asked for here, so its wording may change. Here one section is a body's edge.
#[test]
fn a_surface_loft_without_handles_shows_the_engine_s_reason() {
    use serde_json::json;

    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 40, "height": 10, "body_name": "Can"})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Wide"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 60})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.frames(30);
    h.step(&json!({"start": "surface.loft"})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"world": [60, 0, 30]}})).unwrap();
    h.step(&json!({"click": {"world": [0, -40, 10]}})).unwrap();
    h.frames(10);
    h.step(&json!({"expect": {"dialog": "Edge {"}})).unwrap();
    let sections = json!([{"sketch": "Wide", "profiles": [0]}, {"body": "Can", "edges": [[0, -40, 10]]}]);
    let why = h.app.session.loft_handles("surface.loft", &json!({"sections": sections})).expect_err("no handles on a body's edge");
    h.step(&json!({"expect": {"shown": format!("No connector dots or end arrows: {why}")}})).unwrap();
}

/// Every way to pick and move the T-spline Surface editor's cage, checked on the points of the
/// design: click, Shift, Ctrl, a line, a square, a box, an empty click, and one undo step a drag.
#[test]
fn the_tspline_cage_is_picked_and_moved_by_points_lines_squares_and_boxes() {
    use serde_json::{Value, json};
    use solidcraft_ui_egui::scenario::handles;

    const UP: f64 = 20.0;
    fn net(h: &mut Harness) -> Value {
        h.app.run("surface.tspline.net", json!({"feature": "Sheet"})).unwrap()
    }
    /// The shown points off the flat sheet. The hidden frame points go along with the rim's.
    fn lifted(h: &mut Harness) -> Vec<usize> {
        let net = net(h);
        let z = |p: &Value| p[2].as_f64().unwrap();
        let frame = |k: usize| net["frame"].as_array().unwrap().contains(&json!(k));
        net["points"].as_array().unwrap().iter().enumerate().filter(|(k, p)| z(p) > 1.0 && !frame(*k)).map(|(k, _)| k).collect()
    }
    /// Lift the picks with the triad's Z arrow, say which points went up, and undo it in one step.
    fn lift(h: &mut Harness) -> Vec<usize> {
        h.step(&json!({"frames": 5})).unwrap();
        let before = h.app.session.undo.len();
        h.step(&json!({"drag": [{"gizmo": "z"}, {"gizmo": "z", "by": [0, 0, UP]}], "steps": 10})).unwrap();
        h.step(&json!({"frames": 5})).unwrap();
        assert_eq!(h.app.session.undo.len(), before + 1, "a drag is one undo step");
        let up = lifted(h);
        h.app.run("edit.undo", json!({})).unwrap();
        h.step(&json!({"frames": 5})).unwrap();
        assert!(lifted(h).is_empty());
        up
    }
    fn click(h: &mut Harness, handle: &str, with: Value) {
        let mut step = json!({"click": {"handle": handle}});
        step.as_object_mut().unwrap().extend(with.as_object().unwrap().clone());
        h.step(&step).unwrap();
        h.step(&json!({"frames": 5})).unwrap();
    }

    let mut h = Harness::new();
    h.step(&json!({"call": "ui.resize", "params": {"width": 1280, "height": 900}})).unwrap();
    h.app.run("surface.tspline", json!({"size": [120, 120], "spans": [4, 4], "centred": false, "name": "Sheet"})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.step(&json!({"call": "ui.camera", "params": {"fit": true}})).unwrap();
    h.step(&json!({"frames": 10})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Sheet"}})).unwrap();
    h.step(&json!({"frames": 5})).unwrap();

    let cage = net(&mut h);
    let ends = |v: &Value| {
        let mut ids: Vec<usize> = v.as_array().unwrap().iter().map(|k| k.as_u64().unwrap() as usize).collect();
        ids.sort_unstable();
        ids
    };
    let shown: Vec<(usize, egui::Pos2)> =
        handles("tspline:point:").into_iter().filter_map(|(name, at)| Some((name.strip_prefix("tspline:point:")?.parse().ok()?, at))).collect();
    assert!(shown.len() > 9, "{shown:?}");

    // Two points far apart, so the triad on one, or between both, covers neither.
    let (left, _) = *shown.iter().min_by(|a, b| a.1.x.total_cmp(&b.1.x)).unwrap();
    let (right, _) = *shown.iter().max_by(|a, b| a.1.x.total_cmp(&b.1.x)).unwrap();
    let both = |a: usize, b: usize| [a.min(b), a.max(b)];
    let around = egui::Rect::from_points(&shown.iter().map(|(_, at)| *at).collect::<Vec<_>>()).expand(14.0);
    // An empty click clears the picks, and the triad with them.
    let clear = |h: &mut Harness| {
        h.step(&json!({"click": [around.left(), around.top()]})).unwrap();
        h.step(&json!({"frames": 5})).unwrap();
        h.step(&json!({"expect": {"dialog": "TsplineEdit", "hidden_handles": ["move_z"], "errors": 0}})).unwrap();
    };

    click(&mut h, &format!("tspline:point:{left}"), json!({}));
    assert_eq!(lift(&mut h), [left]);
    click(&mut h, &format!("tspline:point:{right}"), json!({"shift": true}));
    assert_eq!(lift(&mut h), both(left, right));
    click(&mut h, &format!("tspline:point:{left}"), json!({"ctrl": true}));
    assert_eq!(lift(&mut h), [right]);
    click(&mut h, &format!("tspline:point:{left}"), json!({}));
    assert_eq!(lift(&mut h), [left], "a plain click replaces the picks");
    clear(&mut h);
    click(&mut h, "tspline:line:0", json!({}));
    assert_eq!(lift(&mut h), ends(&cage["lines"][0]));
    clear(&mut h);
    click(&mut h, "tspline:square:0", json!({}));
    assert_eq!(lift(&mut h), ends(&cage["squares"][0]["outline"]));
    clear(&mut h);

    // A box round the whole cage takes every shown point.
    h.step(&json!({"drag": [[around.left(), around.top()], [around.right(), around.bottom()]], "steps": 10})).unwrap();
    let mut all: Vec<usize> = shown.iter().map(|(k, _)| *k).collect();
    all.sort_unstable();
    assert_eq!(lift(&mut h), all);
}
