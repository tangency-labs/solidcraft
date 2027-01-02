use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::MAX_PLACEMENT_DEPTH;
use solidcraft_geom::paper::NoPictures;
use solidcraft_geom::{Seg2Geom, Vec2Geom};
use solidcraft_io::paper::{PngColour, paper_png};
use solidcraft_kernel::api::Vec2;

use super::*;
use crate::drawing_scene::tests::{front_and_top, holed_pair, in_the_model, milestone_plate_script, nest, reopened};
use crate::schema::output_schema_for;
use crate::schema::tests::conforms;
use crate::tests::{Folder, png_size};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap()
}

/// Exports `p` to a file of its own (a PNG or PDF is always written to one): the reply and the
/// file's bytes.
fn export_file(s: &mut Session, mut p: Value) -> (Value, Vec<u8>) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let folder = Folder::new(&format!("drawing-export-file-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let path = folder.path(&format!("sheet.{}", p["format"].as_str().unwrap_or("svg")));
    p["path"] = json!(path);
    let reply = run(s, CMD, p);
    (reply, std::fs::read(&path).unwrap())
}

/// The bytes [`export_file`] writes.
fn exported(s: &mut Session, p: Value) -> Vec<u8> {
    export_file(s, p).1
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(CMD, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

#[test]
fn a_shaded_view_missing_a_chosen_part_refuses_export_before_writing() {
    let folder = Folder::new("drawing-export-tessellation");
    for mixed in [true, false] {
        let (mut s, sheet, view) = crate::drawing_scene::tests::shaded_with_failed_part(mixed);
        for format in ["svg", "dxf", "pdf", "png"] {
            let path = folder.path(&format!("sheet.{format}"));
            let why = refused(&mut s, json!({"sheet": ids::encode(sheet), "format": format, "path": path}));
            assert!(why.contains(&ids::encode(view)) && why.contains("Broken") && why.contains("missing boss boundary"), "{why}");
            assert!(!std::path::Path::new(&path).exists());
        }
    }
}

#[test]
fn a_failed_part_hidden_in_the_view_does_not_block_export() {
    let (mut s, sheet, view) = crate::drawing_scene::tests::shaded_with_failed_part(true);
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"hide_bodies": [{"body": "Broken"}]}}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(reply["views"][0]["status"], "drawn");
    assert!(reply["svg"].as_str().unwrap().contains("<image"));
}

/// The scene of sheet `sheet` of the drawing open, built at once.
fn sheet_scene(s: &Session, sheet: u64) -> solidcraft_geom::paper::Scene {
    let d = s.drawing("test").unwrap().clone();
    crate::drawing_scene::build(s, &d, sheet).unwrap().scene
}

/// The SVG of sheet `sheet` of the drawing open, written straight from its built scene.
fn scene_svg(s: &Session, sheet: u64) -> Vec<u8> {
    solidcraft_io::paper::paper_svg(&sheet_scene(s, sheet).prepare().unwrap(), &NoPictures, DEFAULT_DPI).unwrap().0
}

/// The PNG of sheet `sheet` of the drawing open, written straight from its built scene.
fn scene_png(s: &Session, sheet: u64, options: PngOptions) -> Vec<u8> {
    let mut png = Vec::new();
    paper_png(&sheet_scene(s, sheet).prepare().unwrap(), options, &NoPictures, &mut png).unwrap();
    png
}

fn sheet_sketch(s: &mut Session, sheet: u64, commands: &[(&str, Value)]) -> u64 {
    let made = run(s, "drawing.sketch.create", json!({"owner": ids::encode(sheet)}));
    for (command, params) in commands {
        run(s, command, params.clone());
    }
    run(s, "sketch.finish", json!({}));
    ids::decode(made["sketch"].as_str().unwrap()).unwrap()
}

/// A sheet exports as its scene's SVG, byte for byte, by id or by name: the reply holds it, with
/// its size and each view's status, as its schema says. Nothing changes and no model is evaluated.
#[test]
fn a_sheet_exports_as_its_scenes_svg() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let (doc, evaluations) = (s.doc.clone(), s.evaluations);
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<ExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let svg = scene_svg(&s, sheet);
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(svg.as_slice()));
    assert_eq!((&reply["format"], reply["bytes"].as_u64(), reply.get("path")), (&json!("svg"), Some(svg.len() as u64), None), "{reply}");
    // Each view on the sheet, in id order, as drawing.scene lists them.
    let views: Vec<_> = reply["views"].as_array().unwrap().iter().map(|v| (v["view"].clone(), v["status"].clone())).collect();
    let mut in_order = [front, top];
    in_order.sort_unstable();
    assert_eq!(views, in_order.map(|v| (json!(ids::encode(v)), json!("drawn"))));
    let name = s.drawing("test").unwrap().sheets[0].name.clone();
    assert_eq!(run(&mut s, CMD, json!({"sheet": name, "format": "svg"}))["svg"], reply["svg"]);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.evaluations == evaluations);
    // The sheet named, not the first: a second sheet, with no views, exports as its own scene.
    let added = run(&mut s, "drawing.sheet.add", json!({}));
    let second = ids::decode(added["sheet"].as_str().unwrap()).unwrap();
    let other = run(&mut s, CMD, json!({"sheet": ids::encode(second)}));
    assert_eq!((&other["sheet"], other["views"].as_array().map(Vec::len)), (&json!(ids::encode(second)), Some(0)), "{other}");
    assert_eq!(other["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, second).as_slice()));
    assert_ne!(other["svg"], reply["svg"]);
}

#[test]
fn iso_projection_symbol_centre_lines_use_the_sheets_narrow_width() {
    use solidcraft_geom::paper::{Item, ObjectKind, Scene};

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5}));
    run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "projection": "first"}));
    let iso = s.drawing("test").unwrap().sheets[0].id;

    let check = |s: &mut Session, sheet, width| {
        let check_scene = |scene: &Scene| {
            let group = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap();
            let strokes: Vec<_> = group
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Stroke { width_mm, pattern, .. } => Some((*width_mm, pattern.as_ref())),
                    _ => None,
                })
                .collect();
            // The symbol is the last five strokes of the title block.
            let [axis, cross, outlines @ ..] = strokes.last_chunk::<5>().expect("missing projection symbol");
            for (actual, pattern) in [axis, cross] {
                assert_eq!(*actual, width, "projection centre line must use the expected paper width");
                assert_eq!(pattern.unwrap().lengths_mm, [24.0 * width, 3.0 * width, width, 3.0 * width]);
            }
            assert_eq!(outlines, &[(0.35, None); 3]);
        };
        check_scene(&sheet_scene(s, sheet));
        check_scene(&crate::drawing_scene::extract(s, sheet).unwrap().scene);
    };

    check(&mut s, iso, 0.25);
    // With no views, a drawing-level change must still refresh the title block in the cached scene.
    run(&mut s, "drawing.set", json!({"line_group": "0.25"}));
    check(&mut s, iso, 0.13);
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(iso), "line_group": "0.35"}));
    check(&mut s, iso, 0.18);
    let asme = run(&mut s, "drawing.sheet.add", json!({"size": {"standard": "ansi_b"}, "title_block": "built-in", "line_group": "0.35"}));
    let asme = ids::decode(asme["sheet"].as_str().unwrap()).unwrap();
    check(&mut s, asme, 0.175);
}

/// A sheet with the built-in title block exports its labels and values as text: in SVG one path of
/// filled outlines for each run of the scene, and in PNG its pixels (#4890 B3).
#[test]
fn a_title_blocks_text_is_written_as_filled_outlines() {
    let (mut s, sheet, _) = front_and_top();
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    let scene = sheet_scene(&s, sheet);
    let runs = scene.groups.iter().flat_map(|g| &g.items).filter(|item| matches!(item, solidcraft_geom::paper::Item::Text(_))).count();
    let svg = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}))["svg"].as_str().unwrap().to_string();
    assert!(runs > 12, "each label and value: {runs}");
    assert_eq!(svg.matches("<path fill=\"#000\" stroke=\"none\" d=\"M").count(), runs);
    let png = exported(&mut s, json!({"sheet": ids::encode(sheet), "format": "png", "dpi": 50}));
    assert_eq!(png, scene_png(&s, sheet, PngOptions { dpi: 50.0, colour: PngColour::Grey }));
}

/// A drawing held until it is updated is read as the sheet page shows it, but an export never goes
/// without a text whose font the window is still searching for. The character is this test's alone.
#[test]
fn a_held_drawings_export_waits_for_a_texts_font() {
    let (mut s, sheet, _) = front_and_top();
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let hold = solidcraft_sketch::fallback::gate::hold('\u{31f0}');
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block_overrides": {"title": "Plate \u{31f0}"}}));
    // Its views are drawn: only the text is left to wait for.
    run(&mut s, "drawing.update", json!({}));
    let svg = exported(&mut s, json!({"sheet": ids::encode(sheet)}));
    drop(hold);
    assert_eq!(String::from_utf8(svg).unwrap(), String::from_utf8(scene_svg(&s, sheet)).unwrap());
}

/// The same for a dimension's text in such a drawing.
#[test]
fn a_held_drawings_export_waits_for_a_dimensions_font() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    let hold = solidcraft_sketch::fallback::gate::hold('\u{31f1}');
    let p = json!({"view": ids::encode(front), "kind": {"length": {"edge": [50, 0, 20]}}});
    let added = run(&mut s, "drawing.dimension.add", p)["dimension"].clone();
    run(&mut s, "drawing.dimension.edit", json!({"dimension": added, "set": {"override_text": "\u{31f1} 100"}}));
    // Its views are drawn: only the text is left to wait for.
    run(&mut s, "drawing.update", json!({}));
    let svg = exported(&mut s, json!({"sheet": ids::encode(sheet)}));
    drop(hold);
    assert_eq!(String::from_utf8(svg).unwrap(), String::from_utf8(scene_svg(&s, sheet)).unwrap());
}

/// With a path the file holds the same SVG and the reply names it instead.
#[test]
fn a_path_gets_the_svg_written_to_it() {
    let (mut s, sheet, _) = front_and_top();
    let folder = Folder::new("drawing-export");
    let path = folder.path("Sheet 1.SVG");
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "path": path}));
    let written = std::fs::read(&path).unwrap();
    assert_eq!(written, scene_svg(&s, sheet));
    assert_eq!(
        (reply["path"].as_str(), reply.get("svg"), reply["bytes"].as_u64()),
        (Some(path.as_str()), None, Some(written.len() as u64)),
        "{reply}"
    );
}

#[test]
fn a_new_sheet_file_does_not_replace_an_existing_destination() {
    let (mut s, sheet, _) = front_and_top();
    let folder = Folder::new("drawing-export-new-file");
    let path = folder.path("sheet.svg");
    let sheet = ids::encode(sheet);
    assert!(refused(&mut s, json!({"sheet": sheet, "new_file": true})).contains("needs a `path`"));

    std::fs::write(&path, b"keep this file").unwrap();
    refused(&mut s, json!({"sheet": sheet, "path": path, "new_file": true}));
    assert_eq!(std::fs::read(&path).unwrap(), b"keep this file");
    // Existing callers still replace the path they selected.
    run(&mut s, CMD, json!({"sheet": sheet, "path": path}));
    let expected = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    run(&mut s, CMD, json!({"sheet": sheet, "path": path, "new_file": true}));
    assert_eq!(std::fs::read(&path).unwrap(), expected);
}

/// A PNG export stopped part way (the window's background export, cancelled once its first band is
/// drawn) is refused and writes no file: the file is written only once the whole sheet is drawn.
#[test]
fn a_cancelled_png_export_writes_no_file() {
    /// Cancels as soon as the sheet PNG has reported a band, so nothing before it is stopped.
    #[derive(Default)]
    struct AfterABand(std::sync::atomic::AtomicBool);
    impl solidcraft_kernel::watch::Watch for AfterABand {
        fn cancelled(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn progress(&self, stage: &'static str, _: usize, _: usize) {
            if stage == "sheet_png" {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    let (mut s, sheet, _) = front_and_top();
    let folder = Folder::new("drawing-export-cancelled");
    let path = folder.path("sheet.png");
    // A3 at 300 dpi draws in 5 bands.
    let p = json!({"sheet": ids::encode(sheet), "format": "png", "path": path});
    let watch = std::sync::Arc::new(AfterABand::default());
    let why = solidcraft_kernel::watch::watching(watch.clone(), || s.execute(CMD, &p)).unwrap_err().to_string();
    assert!(why.contains("the sheet PNG: cancelled") && watch.0.load(std::sync::atomic::Ordering::Relaxed), "{why}");
    assert!(!std::path::Path::new(&path).exists());
    run(&mut s, CMD, p);
    assert!(std::path::Path::new(&path).exists(), "unwatched, it is written");
}

/// A view drawing hidden lines exports with the rest of its sheet, dashed: a style that used to
/// refuse the whole sheet. The top view is projected from the front one, so it follows its style:
/// 4 dashes for the pocket seen from the front, 3 from above (its fourth edge is on the outline).
#[test]
fn a_view_with_hidden_lines_exports_dashed() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [30, 40, 5], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    assert!(!String::from_utf8(scene_svg(&s, sheet)).unwrap().contains("stroke-dasharray"));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "visible_hidden"}}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let statuses: Vec<_> = reply["views"].as_array().unwrap().iter().map(|v| v["status"].clone()).collect();
    assert_eq!(statuses, [json!("drawn"), json!("drawn")], "{reply}");
    let svg = reply["svg"].as_str().unwrap();
    // A hidden line's 3 mm dash and 0.75 mm gap at 0.25 mm wide are stroked 2.75 and 1 under the
    // round caps (`Dashes::under_round_caps`).
    assert_eq!(svg.matches("stroke-dasharray=\"2.75 1\" stroke-dashoffset=\"3.625\"").count(), 7, "{svg}");
    assert_eq!(svg.as_bytes(), scene_svg(&s, sheet).as_slice());
    // A file's lines are black unless asked for by kind (#18991): `lines: kinds` draws each hidden
    // line in the hidden lines' colour (#18989), with the same dashes. A print is black too.
    let [r, g, b] = solidcraft_io::paper::SheetLines::LIGHT.hidden;
    let hidden = format!("stroke=\"#{r:02X}{g:02X}{b:02X}\" stroke-width");
    assert_eq!(svg.matches(&hidden).count(), 0, "black when not asked: {svg}");
    let kinds = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "lines": "kinds"}))["svg"].as_str().unwrap().to_string();
    let dashed = "stroke-dasharray=\"2.75 1\" stroke-dashoffset=\"3.625\"";
    assert_eq!((kinds.matches(&hidden).count(), kinds.matches(dashed).count()), (7, 7), "kinds keeps the same dashes: {kinds}");
    assert_eq!(run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "lines": "black"}))["svg"].as_str(), Some(svg));
    let print: crate::schema::drawing_export::PrintParams = serde_json::from_value(json!({"path": "Drawing.pdf"})).unwrap();
    assert_eq!(print.lines, crate::schema::drawing_export::ExportLines::Black, "a print's lines are black when not asked");
    assert!(refused(&mut s, json!({"sheet": ids::encode(sheet), "lines": "blue"})).contains("lines"));
    // Your own hidden line colour (Preferences › Design › Drawings) in place of ours, by kind of line;
    // none in black, chosen or by default.
    let colours = json!({"hidden": [0x12, 0x34, 0x56]});
    let mine = json!({"sheet": ids::encode(sheet), "lines": "kinds", "line_colours": colours.clone()});
    let chosen = run(&mut s, CMD, mine)["svg"].as_str().unwrap().to_string();
    assert_eq!((chosen.matches("stroke=\"#123456\" stroke-width").count(), chosen.matches(&hidden).count()), (7, 0), "{chosen}");
    for lines in [json!("black"), Value::Null] {
        let mut params = json!({"sheet": ids::encode(sheet), "line_colours": colours.clone()});
        if !lines.is_null() {
            params["lines"] = lines;
        }
        assert!(!run(&mut s, CMD, params)["svg"].as_str().unwrap().contains("#123456"));
    }
    assert!(refused(&mut s, json!({"sheet": ids::encode(sheet), "line_colours": {"ink": [0, 0, 0]}})).contains("ink"));
}

/// A hole through a slot whose floor leans 2.5 µm over its 6.2 mm width meets it in a long, nearly
/// straight piece of ellipse. Once the bar is turned and moved, its iso view used to take that piece
/// for an arc of a circle far off the sheet and refuse the whole sheet ("non-finite or excessive
/// coordinate", #33502); it is drawn with the rest.
#[test]
fn an_iso_view_of_a_hole_meeting_a_slightly_leaning_floor_exports() {
    let mut s = Session::default();
    let floor = json!([
        [-3.10294, 8.3],
        [3.102941171047, 8.299997522549],
        [3.102941171047, 13],
        [4, 13],
        [4, 15],
        [15, 15],
        [15, -15],
        [-15, -15],
        [-15, 15],
        [-4, 15],
        [-4, 13],
        [-3.10294, 13]
    ]);
    for (command, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "S1"})),
        ("sketch.line", json!({"points": floor, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S1", "profiles": [0], "distance": 580, "direction": "symmetric", "body_name": "B"})),
        ("sketch.create", json!({"plane": "YZ", "name": "S2"})),
        ("sketch.circle.center", json!({"center": [0.023, 240], "radius": 10.5})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S2", "profiles": [0], "distance": 40, "direction": "symmetric", "operation": "cut"})),
        ("solid.move", json!({"bodies": ["B"], "matrix": [0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0]})),
        ("solid.move", json!({"bodies": ["B"], "translate": [1350, 320, 760]})),
        ("drawing.create", json!({})),
        ("drawing.view.base", json!({"view": "iso", "scale": "1:5", "position_mm": [200, 150], "sheet": "Sheet 1"})),
    ] {
        run(&mut s, command, params);
    }
    let reply = run(&mut s, CMD, json!({"sheet": "Sheet 1"}));
    let statuses: Vec<_> = reply["views"].as_array().unwrap().iter().map(|v| v["status"].clone()).collect();
    assert_eq!(statuses, [json!("drawn")], "{reply}");
}

/// #34580: a full section view of a part with a modelled internal thread whose cutting line is
/// slightly off the thread axis (e.g. 0.1 mm or 0.5 mm over 90 mm, or 1 mm over 200 mm) must
/// still draw and export instead of failing with "paper scene: non-finite or excessive coordinate".
#[test]
fn a_section_view_slightly_off_axis_on_a_modeled_internal_thread_exports() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 30, "height": 25, "base": [0, 0, 0], "body_name": "Plug"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8.5, "height": 27, "base": [0, 0, -1], "operation": "cut", "targets": ["Plug"]}));
    run(&mut s, "solid.thread", json!({"face": [4.25, 0, 12], "designation": "M10", "modeled": true}));
    run(&mut s, "drawing.create", json!({}));
    for (label, pts) in [
        ("vertical", json!([[0.0, -100.0], [0.0, 100.0]])),
        ("0.01/90", json!([[0.0, -45.0], [0.01, 45.0]])),
        ("0.1/90", json!([[0.0, -45.0], [0.1, 45.0]])),
        ("0.5/90", json!([[0.0, -45.0], [0.5, 45.0]])),
        ("1/200", json!([[0.0, -100.0], [1.0, 100.0]])),
        ("2/90", json!([[0.0, -45.0], [2.0, 45.0]])),
        ("10/90", json!([[0.0, -45.0], [10.0, 45.0]])),
    ] {
        let sheet = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
        let base = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [110, 150]}));
        let line = json!({"kind": "full", "points": pts, "arrows": "right"});
        run(&mut s, "drawing.view.section", json!({"parent": base["view"], "line": line, "place": {"at": [110, 70]}}));
        let reply = run(&mut s, CMD, json!({"sheet": sheet}));
        let statuses: Vec<_> = reply["views"].as_array().unwrap().iter().map(|v| v["status"].clone()).collect();
        assert_eq!(statuses, [json!("drawn"), json!("drawn")], "tilt {label}: {reply}");
    }
}

/// An offset section cuts on both parallel legs. The front view's horizontal axis is model X,
/// and its vertical axis is model Z. The first leg at Z = 5 cuts Low (Z = 0..10), and the second
/// at Z = 25 cuts High (Z = 20..30). A cut on either plane alone would hatch only one block.
#[test]
fn a_sheet_with_an_offset_section_exports_both_cuts() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Low"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 0, 20], "body_name": "High", "operation": "new"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let front = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({
            "parent": front["view"],
            "line": {"kind": "offset", "points": [[-10, 5], [30, 5], [30, 25], [70, 25]], "arrows": "right"},
            "place": {"at": [150, 90]},
        }),
    );
    let params = json!({"sheet": ids::encode(sheet)});
    let exported = run(&mut s, CMD, params.clone());
    let view = exported["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{view}");
    let svg = exported["svg"].as_str().unwrap();
    assert!(svg.contains("<svg"));
    assert_eq!(svg.as_bytes(), scene_svg(&s, sheet).as_slice());

    let scene = run(&mut s, "drawing.scene", params);
    let view = scene["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    let hatches = view["hatches"].as_array().unwrap();
    assert_eq!(hatches.len(), 2, "{view}");
    for body in ["High", "Low"] {
        let hatch = hatches.iter().find(|h| h["body"] == body).unwrap();
        assert!(hatch["strokes"].as_u64().is_some_and(|n| n > 0), "{hatch}");
    }
}

/// A half section exports and is drawn (#13046): the line cuts along Z = 10 to X = 20 and turns up,
/// so the section looks down on the box's left half cut, hatched, and its right half whole.
#[test]
fn a_sheet_with_a_half_section_exports_its_one_cut() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let front = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({
            "parent": front["view"],
            "line": {"kind": "half", "points": [[-10, 10], [20, 10], [20, 30]], "arrows": "right"},
            "place": {"at": [150, 90]},
        }),
    );
    let params = json!({"sheet": ids::encode(sheet)});
    let exported = run(&mut s, CMD, params.clone());
    let view = exported["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{view}");
    assert_eq!(exported["svg"].as_str().unwrap().as_bytes(), scene_svg(&s, sheet).as_slice());

    let scene = run(&mut s, "drawing.scene", params);
    let view = scene["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    let hatches = view["hatches"].as_array().unwrap();
    assert_eq!(hatches.len(), 1, "{view}");
    assert!(hatches[0]["body"] == "Block" && hatches[0]["strokes"].as_u64().is_some_and(|n| n > 0), "{view}");
}

/// An outline edge of a section, in the model: whether it runs level on paper, its midpoint
/// measured from the outline's lower left corner, and its length.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    level: bool,
    at: (f64, f64),
    length: f64,
}

/// The edges of `want` that `drawn` does not hold, each drawn edge matching one wanted edge of
/// the same direction, to within a part in 1e9 of its length and `place` (a length, scaled to
/// the part) of its midpoint; `None` when the drawing holds an edge that is not wanted (an
/// extra, a wrong one, or one in the wrong place). A lost edge is a defect of the drawing;
/// whether it is excused is [`unexcused_losses`]'s decision.
fn lost_edges(want: &[Edge], drawn: &[Edge], place: f64) -> Option<Vec<Edge>> {
    let mut left = want.to_vec();
    for d in drawn {
        let at = left.iter().position(|w| {
            w.level == d.level
                && (w.length - d.length).abs() <= 1e-9 * w.length.max(d.length)
                && (w.at.0 - d.at.0).abs() <= place
                && (w.at.1 - d.at.1).abs() <= place
        })?;
        left.swap_remove(at);
    }
    Some(left)
}

/// How many of the body's tolerances a lost outline edge may be, and a part it is lost from may
/// be across, and still be excused. The one defect it excuses is observed, not derived: a plain
/// full section of the 1e-3 mm box (50 tolerances across) loses an edge in the hidden-line pass,
/// an upstream main bug on a part of that size; 100 is twice that part. Remove it when that is
/// fixed.
const LOST_EDGE_TOLERANCES: f64 = 100.0;

/// The lost edges ([`lost_edges`]) that are not excused, or every wanted edge when the drawing
/// holds one that is not wanted. A lost edge is excused only when it is at most
/// [`LOST_EDGE_TOLERANCES`] of the body's tolerance `tol` long AND the part it is lost from
/// (`size` across) is itself no more than that many tolerances: an edge as short on a larger
/// part is a drawing defect. Any number of such edges may be lost; none is counted. Positions
/// match to a millionth of the part.
fn unexcused_losses(want: &[Edge], drawn: &[Edge], tol: f64, size: f64) -> Vec<Edge> {
    let bound = LOST_EDGE_TOLERANCES * tol * (1.0 + 1e-9);
    let excused = |e: &Edge| e.length <= bound && size <= bound;
    match lost_edges(want, drawn, 1e-6 * size) {
        Some(lost) => lost.into_iter().filter(|e| !excused(e)).collect(),
        None => want.to_vec(),
    }
}

/// A lost edge is excused by its length and its part's size against the tolerance, never by a
/// count: on a part 1e-3 mm across (50 tolerances of 2e-5 mm), edges of 1e-3 mm may be lost, as
/// many as there are; a lost edge of 1.9e-3 mm on a 100 mm part, a 1 mm edge, one just past the
/// bound, or an edge of equal length drawn in the wrong place is reported.
#[test]
fn a_lost_edge_is_excused_by_its_length_against_the_tolerance() {
    let tol = 2e-5;
    let edge = |level: bool, x: f64, y: f64, length: f64| Edge { level, at: (x, y), length };
    // A 1e-3 mm part: its two level edges and its two upright ones (2e-4 mm).
    let size = 1e-3;
    let all = [edge(true, 5e-4, 0.0, 1e-3), edge(true, 5e-4, 2e-4, 1e-3), edge(false, 0.0, 1e-4, 2e-4), edge(false, 1e-3, 1e-4, 2e-4)];
    assert!(unexcused_losses(&all, &all[2..], tol, size).is_empty());
    assert!(unexcused_losses(&all, &[], tol, size).is_empty());
    // The same edges lost from a part past the bound are reported.
    assert_eq!(unexcused_losses(&all, &all[1..], tol, 2.5e-3), vec![all[0]]);
    // A 1.9e-3 mm edge on a 100 mm part, and a 1 mm edge on a 1 mm part, are reported.
    let small = edge(true, 0.0, 0.0, 1.9e-3);
    assert_eq!(unexcused_losses(&[small], &[], tol, 100.0), vec![small]);
    let long = edge(true, 0.5, 0.0, 1.0);
    assert_eq!(unexcused_losses(&[long], &[], tol, 1.0), vec![long]);
    // One just past the bound is reported even on a part within it.
    let past = edge(true, 0.0, 0.0, 2.1e-3);
    assert_eq!(unexcused_losses(&[past], &[], tol, 1e-3), vec![past]);
    // An edge of equal length drawn in the wrong place is not the wanted one: it is drawn
    // though not wanted, so every wanted edge is reported.
    let moved = Edge { at: (5e-4, 1e-4), ..all[0] };
    assert_eq!(unexcused_losses(&all, &[moved], tol, size), all.to_vec());
    // The bound itself is excused: 100 tolerances = 2e-3 mm, on a part 1e-3 mm across.
    assert!(unexcused_losses(&[edge(true, 0.0, 0.0, 2e-3)], &[], tol, size).is_empty());
    // An edge not wanted excuses nothing.
    assert_eq!(unexcused_losses(&all, &[edge(true, 0.0, 0.0, 0.3)], tol, size), all.to_vec());
}

#[cfg(feature = "solidcore")]
/// An offset section of a box is cut exactly, closed with the view saying so, or refused in
/// words, at every part size and jog, and never drawn as less than it is with nothing said.
///
/// The box is `k` x `0.5k` x `0.2k` (`k` from 1e-3 to 1e3 mm), seen from the top at a scale that
/// makes it about 100 mm on paper or as large as a view goes, and cut along `[[-0.1k, y],
/// [0.5k, y], [0.5k, y + jog], [1.1k, y + jog]]` with `y = 0.1k`. Both legs lie inside the box,
/// so the section's outline follows from the exact box alone:
/// - a jog the line closes is one straight cut: the cut face is the box's `k` x `0.2k` side, a
///   rectangle of 4 edges (`k`, `k`, `0.2k`, `0.2k` long), hatched;
/// - a jog that is cut makes two cut faces, `x = 0..0.5k` and `0.5k..k`, one each side of the
///   jog. The jog is seen end on and its shoulder is left out, so the outline is the same
///   rectangle with its top and bottom edges each split at the jog: 6 edges (`0.5k` x 4, `0.2k`
///   x 2), hatched.
///
/// Which applies comes from the body's record tolerance `tol`, an absolute length (2e-5 mm for
/// a box) and so the same rule at every size: a jog no longer than `tol` is closed, whatever the
/// part's size, and the view says so, naming the step and the tolerance; a jog longer than ten
/// times `tol` is cut; between `tol` and ten times it is cut too. A jog is classified by the
/// value DECLARED, never by the difference of the coordinates placed: a declared `tol` is placed
/// by [`place_jog`] no longer than `tol` (one ulp down at a time; `y + tol` rounds) and must be
/// closed, at every size. A declared jog under [`MIN_LENGTH`] (the relative 1e-6 of the smallest
/// boxes, 1e-9 mm) is not a line (a leg of the line is at least [`MIN_LENGTH`] long), so those are
/// left out by that bound alone. No valid line here is refused: the legs lie inside the box, and
/// the one refusal the kernel forces needs a part 1e4 mm across with a leg on its face y = 0,
/// beyond this sweep's sizes. A lost outline edge is excused only by its length against the
/// tolerance ([`unexcused_losses`]), and every section must draw some outline edge.
#[test]
fn an_offset_section_is_cut_closed_or_refused_at_every_part_size_and_jog() {
    use solidcraft_doc::drawing::cutting_line::MIN_LENGTH;
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    /// The section view's outline edges, in the model: level or upright on paper (the hatch
    /// lines run at 45 degrees), their midpoints from the outline's lower left corner. `ratio`
    /// is the view's scale as paper over model.
    fn outline_edges(s: &Session, sheet: u64, section: &Value, ratio: f64) -> Vec<Edge> {
        const EPS: f64 = 1e-9;
        let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
        let paper = sheet_scene(s, sheet);
        let group = paper.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        let lines: Vec<_> = group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => Some(path),
                _ => None,
            })
            .flatten()
            .filter_map(|seg| match seg {
                Seg2::Line { a, b } if (a.x - b.x).abs() < EPS || (a.y - b.y).abs() < EPS => Some((*a, *b)),
                _ => None,
            })
            .collect();
        let x0 = lines.iter().flat_map(|(a, b)| [a.x, b.x]).fold(f64::INFINITY, f64::min);
        let y0 = lines.iter().flat_map(|(a, b)| [a.y, b.y]).fold(f64::INFINITY, f64::min);
        lines
            .iter()
            .map(|(a, b)| Edge {
                level: (a.y - b.y).abs() < EPS,
                at: ((0.5 * (a.x + b.x) - x0) / ratio, (0.5 * (a.y + b.y) - y0) / ratio),
                length: (*b - *a).len() / ratio,
            })
            .collect()
    }

    /// The upper leg's `y` for a jog declared above the leg at `y`, placed so the step the
    /// coordinates hold is on the declared side of `tol` (no longer than `tol` when declared
    /// `<= tol`, and at least [`MIN_LENGTH`]; longer than `tol` otherwise).
    fn place_jog(y: f64, jog: f64, tol: f64) -> f64 {
        let (down, up) = (|v: f64| f64::from_bits(v.to_bits() - 1), |v: f64| f64::from_bits(v.to_bits() + 1));
        let mut y2 = y + jog;
        if jog <= tol {
            while y2 - y > tol {
                y2 = down(y2);
            }
            while y2 - y < MIN_LENGTH {
                y2 = up(y2);
            }
        } else {
            while y2 - y <= tol {
                y2 = up(y2);
            }
        }
        y2
    }

    #[derive(Debug)]
    enum Want {
        Closed,
        Cut,
    }
    let mut failures = Vec::new();
    for (k, scale) in [(1e-3, "1000:1"), (1e-2, "1000:1"), (0.1, "1000:1"), (1.0, "100:1"), (10.0, "10:1"), (100.0, "1:1"), (1e3, "1:10")] {
        let ratio: f64 = {
            let (paper, model) = scale.split_once(':').unwrap();
            paper.parse::<f64>().unwrap() / model.parse::<f64>().unwrap()
        };
        let relative = [1e-6, 1e-4, 1e-2, 0.25].map(|f| f * k);
        let y = 0.1 * k;
        let mut s0 = Session::default();
        run(&mut s0, "solid.box", json!({"length": k, "width": 0.5 * k, "height": 0.2 * k, "body_name": "Block"}));
        let tol = s0.model.state().body("Block").unwrap().body.record().tolerance;
        // The straight section of the same box, whose outline is its 4-edge side.
        // The outline's edges by midpoint and length, from its lower left corner: the box's side
        // is `k` across and `0.2k` up, and the jog at `0.5k` splits the level edges in two. Both
        // shapes are the same top to bottom and left to right, so a mirrored view is the same.
        let edge = |level: bool, x: f64, y: f64, length: f64| Edge { level, at: (x * k, y * k), length: length * k };
        let sides = [edge(false, 0.0, 0.1, 0.2), edge(false, 1.0, 0.1, 0.2)];
        let straight: Vec<Edge> = sides.into_iter().chain([edge(true, 0.5, 0.0, 1.0), edge(true, 0.5, 0.2, 1.0)]).collect();
        let jogged: Vec<Edge> = sides
            .into_iter()
            .chain([edge(true, 0.25, 0.0, 0.5), edge(true, 0.75, 0.0, 0.5), edge(true, 0.25, 0.2, 0.5), edge(true, 0.75, 0.2, 0.5)])
            .collect();
        {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": k, "width": 0.5 * k, "height": 0.2 * k, "body_name": "Block"}));
            run(&mut s, "drawing.create", json!({}));
            let sheet = s.drawing("test").unwrap().sheets[0].id;
            let top =
                run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": scale, "position_mm": [150, 170]}));
            let line = json!({"kind": "full", "points": [[-0.1 * k, y], [1.1 * k, y]], "arrows": "right"});
            let section = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [150, 80]}}));
            let drawn = outline_edges(&s, sheet, &section, ratio);
            let lost = unexcused_losses(&straight, &drawn, tol, k);
            // At 1e-3 mm every edge may be excused, so the drawing must at least hold an outline.
            if drawn.is_empty() {
                failures.push(format!("box {k} mm: its straight section draws no outline edge"));
            }
            if !lost.is_empty() {
                failures.push(format!("box {k} mm: its straight section's outline loses {lost:?} (drawn {drawn:?})"));
            }
        }
        // Each jog by its declared value (the exact tolerance among them); a declared jog under
        // MIN_LENGTH is no line (see the doc), one over 0.3k leaves the box's depth.
        let absolute = [MIN_LENGTH, 3e-6, 1e-5, 0.5 * tol, tol, 3e-5, 1e-4, 1e-3];
        for jog in absolute.into_iter().chain(relative).filter(|&jog| (MIN_LENGTH..=0.3 * k).contains(&jog)) {
            let upper = place_jog(y, jog, tol);
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": k, "width": 0.5 * k, "height": 0.2 * k, "body_name": "Block"}));
            // Declared jog <= tol closes; anything longer is cut, from tol to ten tol and beyond.
            let want = if jog <= tol { Want::Closed } else { Want::Cut };
            run(&mut s, "drawing.create", json!({}));
            let sheet = s.drawing("test").unwrap().sheets[0].id;
            let top =
                run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": scale, "position_mm": [150, 170]}));
            let points = json!([[-0.1 * k, y], [0.5 * k, y], [0.5 * k, upper], [1.1 * k, upper]]);
            let section = run(
                &mut s,
                "drawing.view.section",
                json!({"parent": top["view"], "line": {"kind": "offset", "points": points, "arrows": "right"}, "place": {"at": [150, 80]}}),
            );
            let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
            let view = scene["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap().clone();
            let drawn = outline_edges(&s, sheet, &section, ratio);
            if drawn.is_empty() {
                failures.push(format!("box {k} mm, jog {jog:e}: the section draws no outline edge, {view}"));
            }
            let hatched = view["hatches"].as_array().is_some_and(|h| h.len() == 1);
            let reason = view["reason"].as_str().unwrap_or_default().to_owned();
            let whole = |outline: &[Edge]| view["status"] == "drawn" && hatched && unexcused_losses(outline, &drawn, tol, k).is_empty();
            // A closed step is said: its length and the tolerance, and that it was closed.
            let says_closed = reason.contains("step") && reason.contains("tolerance") && reason.contains("closed") && !reason.contains("uncut");
            let ok = match want {
                Want::Closed => whole(&straight) && says_closed,
                Want::Cut => whole(&jogged) && reason.is_empty(),
            };
            if !ok {
                failures.push(format!("box {k} mm, jog {jog:e} (tol {tol:e}): want {want:?}, drew {drawn:?}, {view}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The jog through a rectangular block is a change of cutting plane. The resulting section
/// hatches on both sides and omits the shoulder line (Suh, *Engineering Graphics & CADD*, §9.4.3).
#[test]
fn a_sheet_with_an_offset_section_omits_the_jogs_shoulder() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    let (mut s, sheet, [front, _]) = front_and_top();
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({
            "parent": ids::encode(front),
            "line": {"kind": "offset", "points": [[-10, 5], [50, 5], [50, 15], [110, 15]], "arrows": "right"},
            "place": {"at": [150, 90]},
        }),
    );
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));

    let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
    let scene = sheet_scene(&s, sheet);
    let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
    let lines = group.items.iter().filter_map(|item| match item {
        Item::Stroke { path, .. } => Some(path),
        _ => None,
    });
    // In the 100 mm long fixture, the jog is at model X = 50 mm. It projects to the view's
    // paper centre at X = 150 mm. The only diagonal strokes of a rectangular section are hatch.
    const JOG_X: f64 = 150.0;
    const EPS: f64 = 1e-6;
    let mut hatched = [false; 2];
    for segment in lines.flatten() {
        let Seg2::Line { a, b } = segment else { panic!("the section of a box has only straight lines: {segment:?}") };
        let upright = (a.x - b.x).abs() < EPS;
        let level = (a.y - b.y).abs() < EPS;
        assert!(level || !upright || (a.x - JOG_X).abs() >= EPS, "a shoulder line at the jog: {segment:?}");
        if !upright && !level {
            hatched[0] |= a.x.min(b.x) < JOG_X - EPS;
            hatched[1] |= a.x.max(b.x) > JOG_X + EPS;
        }
    }
    assert_eq!(hatched, [true, true], "both sides of the jog are hatched");
}

/// A jog from solid material into a hole leaves a vertical edge between the cut face
/// and the visible wall of the hole. Exercise both a planar wall and a cylindrical one.
#[test]
fn a_sheet_with_an_offset_section_keeps_the_jog_at_a_hole_wall() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    let upright_edges = |pocket: bool| {
        let mut s = Session::default();
        let (length, width, jog) = if pocket { (100, 50, 60) } else { (80, 40, 59) };
        run(&mut s, "solid.box", json!({"length": length, "width": width, "height": 20, "body_name": "Block"}));
        if pocket {
            run(
                &mut s,
                "solid.box",
                json!({"length": 15, "width": 15, "height": 30, "corner": [55, 20, -5], "operation": "cut", "targets": ["Block"]}),
            );
        } else {
            for (x, y, diameter) in [(22, 12, 10), (59, 28, 14)] {
                run(&mut s, "solid.hole", json!({"type": "simple", "diameter": diameter, "position": [x, y, 20], "direction": [0, 0, -1]}));
            }
        }
        run(&mut s, "drawing.create", json!({}));
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 170]}));
        let section = run(
            &mut s,
            "drawing.view.section",
            json!({
                "parent": top["view"],
                "line": {"kind": "offset", "points": [[-10, 12], [jog, 12], [jog, 28], [length + 10, 28]], "arrows": "right"},
                "place": {"at": [150, 80]},
            }),
        );
        let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
        let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
        assert_eq!(view["status"], "drawn", "{view}");
        assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));

        let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
        let scene = sheet_scene(&s, sheet);
        let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        let mut upright: Vec<_> = group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => Some(path),
                _ => None,
            })
            .flatten()
            .filter_map(|seg| match seg {
                Seg2::Line { a, b } if (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() > 1e-6 => Some((a.x * 1000.0).round() as i64),
                _ => None,
            })
            .collect();
        upright.sort_unstable();
        upright.dedup();
        upright
    };

    let pocket = upright_edges(true);
    let bore = upright_edges(false);
    // The 1:1 sections put model X = 50 and X = 40 at paper X = 150, respectively.
    let pocket_outline = [100_000, 160_000, 170_000, 200_000]; // block sides, jog at 60, far pocket wall at 70
    assert!(
        pocket == pocket_outline && bore.contains(&169_000),
        "pocket edges {pocket:?}, expected {pocket_outline:?}; bore edges {bore:?}, expected the jog at 169000"
    );
}

/// The vertical strokes at the jog in the exported section scene, as sorted pairs of
/// paper Y coordinates in micrometres.
fn offset_jog_spans(s: &mut Session, length: i32, jog: i32, far_y: i32) -> Vec<(i64, i64)> {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    run(s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 170]}));
    let section = run(
        s,
        "drawing.view.section",
        json!({
            "parent": top["view"],
            "line": {"kind": "offset", "points": [[-10, 12], [jog, 12], [jog, far_y], [length + 10, far_y]], "arrows": "right"},
            "place": {"at": [150, 80]},
        }),
    );
    let reply = run(s, CMD, json!({"sheet": ids::encode(sheet)}));
    let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{view}");
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(s, sheet).as_slice()));

    let scene = sheet_scene(s, sheet);
    let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
    let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
    // At 1:1, the box's centre in model X sits at paper X = 150 mm.
    let jog_x = 150.0 + f64::from(jog) - f64::from(length) / 2.0;
    const EPS: f64 = 1e-6;
    let micrometres = |mm: f64| (mm * 1000.0).round() as i64;
    let mut spans: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => Some(path),
            _ => None,
        })
        .flatten()
        .filter_map(|seg| match seg {
            Seg2::Line { a, b } if (a.x - jog_x).abs() < EPS && (b.x - jog_x).abs() < EPS && (a.y - b.y).abs() > EPS => {
                Some((micrometres(a.y.min(b.y)), micrometres(a.y.max(b.y))))
            }
            _ => None,
        })
        .collect();
    spans.sort_unstable();
    spans.dedup();
    spans
}

fn block_with_offset_section_pocket(bottom: i32, depth: i32) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 15, "width": 15, "height": depth, "corner": [55, 20, bottom], "operation": "cut", "targets": ["Block"]}),
    );
    s
}

#[test]
fn a_sheet_with_an_offset_section_omits_the_jog_across_a_through_pocket() {
    let mut s = block_with_offset_section_pocket(-5, 30);
    // The jog crosses the pocket between Y = 20 and Y = 35. Both legs cut solid
    // material at X = 60, so the projected section has no jog stroke there.
    assert_eq!(offset_jog_spans(&mut s, 100, 60, 45), []);
}

#[test]
fn a_sheet_with_an_offset_section_omits_the_jog_across_a_through_bore() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"type": "simple", "diameter": 14, "position": [59, 28, 20], "direction": [0, 0, -1]}));
    // The bore on the jog spans Y = 21..35. The legs at Y = 12 and 38 both cut solid
    // material at X = 59, so there is no visible boundary at the jog.
    assert_eq!(offset_jog_spans(&mut s, 80, 59, 38), []);
}

#[test]
fn a_sheet_with_an_offset_section_exports_when_the_jog_crosses_a_shallow_blind_bore() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 6, "base": [40, 10, 15], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 170]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({
            "parent": top["view"],
            "line": {"kind": "offset", "points": [[-10, 2], [40, 2], [40, 38], [90, 38]], "arrows": "right"},
            "place": {"at": [150, 80]},
        }),
    );

    let params = json!({"sheet": ids::encode(sheet)});
    let reply = run(&mut s, CMD, params.clone());
    let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{view}");
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));

    // The bore spans Y = 7..13. Both legs at Y = 2 and Y = 38 cut the plate.
    let scene = run(&mut s, "drawing.scene", params);
    let view = scene["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    let hatches = view["hatches"].as_array().unwrap();
    assert!(hatches.iter().any(|hatch| hatch["body"] == "Plate" && hatch["strokes"].as_u64().is_some_and(|n| n > 0)), "{view}");
}

#[test]
fn a_sheet_with_an_offset_section_omits_jogs_tangent_to_a_bore() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_io::{DxfShape, read_dxf_file};
    use solidcraft_kernel::api::{Seg2, Vec2};

    // The Ø6 hole touches the jog at X = 37 or 43 and stays between Y = 7 and 13.
    // Either leg (Y = 2 or 38) cuts the full plate thickness at the jog.
    // The same is true with the jog 0.01 mm inside or outside each tangent.
    let mut failures = Vec::new();
    for (bottom, height) in [(-5, 30), (15, 6)] {
        for (jog, arrows) in
            [(36.99, "right"), (37.0, "right"), (37.01, "right"), (37.0, "left"), (42.99, "left"), (43.0, "left"), (43.01, "left"), (43.0, "right")]
        {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 20, "body_name": "Plate"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"diameter": 6, "height": height, "base": [40, 10, bottom], "operation": "cut", "targets": ["Plate"]}),
            );
            run(&mut s, "drawing.create", json!({}));
            let sheet = s.drawing("test").unwrap().sheets[0].id;
            let top =
                run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 170]}));
            let section = run(
                &mut s,
                "drawing.view.section",
                json!({
                    "parent": top["view"],
                    "line": {"kind": "offset", "points": [[-10, 2], [jog, 2], [jog, 38], [90, 38]], "arrows": arrows},
                    "place": {"at": [150, 80]},
                }),
            );

            // At 1:1 the plate centre at X = 40 maps to paper X = 150.
            // The 20 mm plate thickness maps to paper Y = 70..90.
            const EPS: f64 = 1e-6;
            let jog_x = 110.0 + jog;
            let is_jog = |a: Vec2, b: Vec2| {
                (a.x - jog_x).abs() < EPS
                    && (b.x - jog_x).abs() < EPS
                    && (a.y - b.y).abs() > EPS
                    && (70.0 - EPS..=90.0 + EPS).contains(&a.y)
                    && (70.0 - EPS..=90.0 + EPS).contains(&b.y)
            };
            let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
            let scene = sheet_scene(&s, sheet);
            let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
            let scene_jog = group.items.iter().any(|item| match item {
                Item::Stroke { path, .. } => path.iter().any(|seg| matches!(seg, Seg2::Line { a, b } if is_jog(*a, *b))),
                _ => false,
            });

            let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "dxf"}));
            let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
            assert_eq!(view["status"], "drawn", "{view}");
            let dxf = read_dxf_file(reply["dxf"].as_str().unwrap()).unwrap();
            let dxf_jog = dxf.entities().iter().filter(|e| dxf.layer(e.layer()).unwrap().name() == "VISIBLE").any(|e| match e.geometry() {
                DxfShape::Line(a, b) => is_jog(*a, *b),
                DxfShape::Polyline { points } => points.windows(2).any(|pair| is_jog(pair[0], pair[1])),
                _ => false,
            });

            if scene_jog || dxf_jog {
                failures.push((bottom, jog, arrows, scene_jog, dxf_jog));
            }
        }
    }
    assert!(failures.is_empty(), "unexpected jog strokes (bore bottom, jog X, arrows, scene, DXF): {failures:?}");
}

#[test]
fn a_sheet_with_an_offset_section_draws_only_the_jog_beside_a_blind_pocket() {
    let mut s = block_with_offset_section_pocket(10, 15);
    // Both legs cut material below Z = 10. Above that, the far leg is inside the pocket.
    // This section looks along -Y with paper up along -Z, so the upper half of the
    // block, Z = 10..20, projects to paper Y = 70..80 mm.
    assert_eq!(offset_jog_spans(&mut s, 100, 60, 28), [(70_000, 80_000)]);
}

/// The cubic side of a 100 × 40 × 1 mm plate's round lies a little off its circular rims.
#[test]
fn a_thin_section_across_a_spline_round_fills_and_exports() {
    let folder = Folder::new("drawing-thin-section-spline-round");
    let step = folder.path("plate.step");
    std::fs::write(&step, include_bytes!("../../../../tests/step-regressions/thin_plate_spline_round.step")).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    run(&mut s, "drawing.create", json!({"template": "iso-a3-part", "projection": "first", "units": "mm"}));
    let std = run(&mut s, "drawing.view.standard", json!({"sheet": "Sheet 1"}));
    assert_eq!(std["scale"]["text"], "1:1");
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({"parent": std["top"], "line": {"kind": "full", "points": [[-10, 37], [110, 37]], "arrows": "left"}}),
    );
    let (solid, pdf, dxf) = thin_section_exports(&mut s, &section, false);
    assert_eq!(solid, 0);
    run(&mut s, "drawing.view.edit", json!({"view": section["view"], "set": {"hatch_thin_faces": true}}));
    let (strokes, hatched_pdf, hatched_dxf) = thin_section_exports(&mut s, &section, true);
    assert_eq!((hatched_pdf, hatched_dxf), (pdf + strokes, dxf + strokes));
}

/// Compare the number of new strokes in both vector exports with the sheet's hatching.
fn thin_section_exports(s: &mut Session, section: &Value, lines: bool) -> (usize, usize, usize) {
    use solidcraft_geom::Region2Geom;
    use solidcraft_geom::paper::{Item, ObjectKind};

    let reply = run(s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{view}");
    assert_eq!(view["hatches"][0]["filled"], !lines, "{view}");

    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
    let scene = sheet_scene(s, sheet);
    let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
    let fills: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { region } => Some(region),
            _ => None,
        })
        .collect();
    // The cut is a 1 mm tall rectangle ending where y = 37 meets the r = 10 round centered at (90, 30).
    let expected_area = 90.0 + 51.0_f64.sqrt();
    let area = if lines {
        use crate::drawing_view::{drawn_view, hatches, measured, shown, view_frame};

        assert!(fills.is_empty());
        assert!(view["hatches"][0]["strokes"].as_u64().is_some_and(|n| n > 0), "{view}");
        // Strokes carry no area in the paper scene. Measure the projected section that supplied them.
        let section = drawn_view(s, s.drawing("test").unwrap(), id).unwrap();
        let source = shown(s);
        let (set, extents) = measured(&source, &section).unwrap();
        let frame = view_frame(&section, &extents, cad_values::Vec2::ZERO, "test").unwrap();
        let hatch = hatches(&set, section.cut.as_ref().unwrap(), &frame, section.line_group.value);
        assert_eq!(hatch.bodies.len(), 1);
        assert_eq!(hatch.bodies[0].regions.len(), 1);
        hatch.bodies[0].regions[0].area()
    } else {
        assert_eq!(fills.len(), 1);
        fills[0].area()
    };
    assert!((area - expected_area).abs() < 1e-4, "section area {area} mm², expected {expected_area} mm²");

    let pdf = exported(s, json!({"sheet": "Sheet 1", "format": "pdf"}));
    assert!(pdf.starts_with(b"%PDF-"));
    let dxf = exported(s, json!({"sheet": "Sheet 1", "format": "dxf"}));
    let dxf = solidcraft_io::read_dxf_file(std::str::from_utf8(&dxf).unwrap()).unwrap();
    let thin = dxf.entities().iter().filter(|entry| dxf.layer(entry.layer()).unwrap().name() == "THIN").count();
    let pdf_strokes = pdf_pages(&pdf)[0].1.lines().filter(|line| *line == "S").count();
    (view["hatches"][0]["strokes"].as_u64().unwrap() as usize, pdf_strokes, thin)
}

/// Intersect the rendered hatch strokes with two horizontal lines through a blind pocket.
fn check_section_on_pocket_wall(kind: &str, points: Value, reference_hides_model: Option<bool>) {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 15, "width": 16, "height": 15, "corner": [55, 12, 10], "operation": "cut", "targets": ["Block"]}));
    if reference_hides_model.is_some() {
        let occurrence = run(&mut s, "component.create", json!({"name": "Mask"}))["occurrence"].as_u64().unwrap();
        // Spans the viewing depth and covers only the middle 5 mm of the pocket floor.
        run(&mut s, "solid.box", json!({"length": 5, "width": 60, "height": 4, "corner": [60, -5, 8], "body_name": "Bar", "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": "reference"}));
    }
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 170]}));
    let section = run(
        &mut s,
        "drawing.view.section",
        json!({
            "parent": top["view"], "line": {"kind": kind, "points": points, "arrows": "right"}, "place": {"at": [150, 80]}
        }),
    );
    if let Some(hides) = reference_hides_model {
        run(&mut s, "drawing.view.edit", json!({"view": section["view"], "set": {"reference_hides_model": hides, "reference_shown_percent": 100}}));
    }
    let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
    let scene = sheet_scene(&s, sheet);
    let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
    let mut upper = Vec::new();
    let mut lower = Vec::new();
    let mut floor = Vec::new();
    let mut left = Vec::new();
    let mut right = Vec::new();
    const EPS: f64 = 1e-6;
    for item in &group.items {
        let Item::Stroke { path, pattern, .. } = item else { continue };
        for seg in path {
            let Seg2::Line { a, b } = seg else { panic!("unexpected curve in box section: {seg:?}") };
            // At 1:1 model (x,z) appears at paper (100+x,90-z). Both planes cut solid
            // below the pocket floor, so the jog at model X=60 cannot extend below Z=10.
            if kind == "offset" && (a.x - 160.0).abs() < EPS && (b.x - 160.0).abs() < EPS && (b.y - a.y).abs() > EPS {
                assert!(a.y.max(b.y) <= 80.0 + EPS, "jog through cut material: {seg:?}");
            }
            if pattern.is_none() {
                if (a.y - 80.0).abs() < EPS && (b.y - 80.0).abs() < EPS {
                    floor.push((a.x.min(b.x), a.x.max(b.x)));
                }
                for (x, spans) in [(155.0, &mut left), (170.0, &mut right)] {
                    if (a.x - x).abs() < EPS && (b.x - x).abs() < EPS {
                        spans.push((a.y.min(b.y), a.y.max(b.y)));
                    }
                }
            }
            // All model edges are horizontal or vertical. Only hatching is diagonal.
            if (b.x - a.x).abs() < EPS || (b.y - a.y).abs() < EPS {
                continue;
            }
            for (y, crossings) in [(75.0, &mut upper), (85.0, &mut lower)] {
                let t = (y - a.y) / (b.y - a.y);
                if (0.0..=1.0).contains(&t) {
                    crossings.push(a.x + t * (b.x - a.x) - 100.0);
                }
            }
        }
    }
    // The first offset leg ends at model X=60, so it contains the entire left side.
    let mut visible = vec![(left, &[(70.0, 80.0)][..])];
    if kind == "full" {
        let expected_floor = if reference_hides_model == Some(true) { &[(155.0, 160.0), (165.0, 170.0)][..] } else { &[(155.0, 170.0)][..] };
        visible.extend([(floor, expected_floor), (right, &[(70.0, 80.0)][..])]);
    }
    for (mut spans, expected) in visible {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut joined: Vec<(f64, f64)> = Vec::new();
        for (a, b) in spans {
            if let Some(last) = joined.last_mut().filter(|last| a <= last.1 + EPS) {
                last.1 = last.1.max(b);
            } else {
                joined.push((a, b));
            }
        }
        assert_eq!(joined.len(), expected.len(), "visible outline {joined:?}, expected {expected:?}");
        for ((a, b), (lo, hi)) in joined.iter().zip(expected) {
            assert!((a - lo).abs() < EPS && (b - hi).abs() < EPS, "visible outline {joined:?}, expected {expected:?}");
        }
    }
    // Above the floor only the two side columns are cut. Below it the floor itself
    // must also be hatched, even though a pocket wall lies on the cutting plane.
    for xs in [&upper, &lower] {
        assert!(xs.iter().any(|x| (0.0..55.0).contains(x)), "no hatch left of pocket: {xs:?}");
        assert!(xs.iter().any(|x| (70.0..100.0).contains(x)), "no hatch right of pocket: {xs:?}");
    }
    assert!(lower.iter().any(|x| (55.0..70.0).contains(x)), "no hatch beneath pocket: {lower:?}");
    assert!(!upper.iter().any(|&x| x > 55.0 + EPS && x < 70.0 - EPS), "hatch on uncut pocket wall: {upper:?}");
}

#[test]
fn a_full_section_on_a_pocket_wall_hatches_only_cut_material() {
    check_section_on_pocket_wall("full", json!([[-10, 12], [110, 12]]), None);
}

#[test]
fn an_offset_section_on_pocket_walls_hatches_only_cut_material() {
    check_section_on_pocket_wall("offset", json!([[-10, 12], [60, 12], [60, 28], [110, 28]]), None);
}

#[test]
fn a_full_section_near_a_pocket_wall_draws_the_boundary_of_the_hatch() {
    for delta in [1e-7, -1e-7, 1e-6, 1e-5, 1e-4] {
        let y = 12.0 + delta;
        check_section_on_pocket_wall("full", json!([[-10, y], [110, y]]), None);
    }
}

#[test]
fn an_offset_section_near_a_pocket_wall_draws_the_boundary_of_the_hatch() {
    for delta in [1e-7, -1e-7] {
        let y = 12.0 + delta;
        check_section_on_pocket_wall("offset", json!([[-10, y], [60, y], [60, 28], [110, 28]]), None);
    }
}

#[test]
fn a_full_section_on_a_pocket_wall_honours_reference_occlusion() {
    for hides in [true, false] {
        check_section_on_pocket_wall("full", json!([[-10, 12], [110, 12]]), Some(hides));
    }
}

/// The first leg at Y = 0 misses both blocks, whose front wall is at Y = 3. For the wider
/// block the second leg at Y = 10 exposes a cut face, so the jog at X = 0 marks the change
/// in depth. For the narrower block the second leg removes the entire right half.
#[test]
fn a_sheet_with_an_offset_section_keeps_a_jog_beside_an_uncut_front_wall() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Seg2;

    for (width, expected_x, hatched) in [(12, &[145.0, 150.0, 155.0][..], true), (5, &[147.5, 152.5][..], false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": width, "height": 5, "corner": [-5, 3, 0]}));
        run(&mut s, "drawing.create", json!({}));
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        let front = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": "1:1", "position_mm": [150, 150]}));
        let section = run(
            &mut s,
            "drawing.view.section",
            json!({
                "parent": front["view"],
                "line": {"kind": "offset", "points": [[-10, 0], [0, 0], [0, 10], [10, 10]], "arrows": "left"},
                "place": {"at": [150, 90]},
            }),
        );
        let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
        let view = reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
        assert_eq!(view["status"], "drawn", "{view}");

        let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
        let scene = sheet_scene(&s, sheet);
        let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        let lines = group.items.iter().filter_map(|item| match item {
            Item::Stroke { path, .. } => Some(path),
            _ => None,
        });
        const EPS: f64 = 1e-6;
        let mut upright = Vec::new();
        let mut has_hatch = false;
        for segment in lines.flatten() {
            let Seg2::Line { a, b } = segment else { panic!("the section of a box has only straight lines: {segment:?}") };
            if (a.y - b.y).abs() > EPS {
                if (a.x - b.x).abs() < EPS {
                    upright.push(a.x);
                } else {
                    has_hatch = true;
                }
            }
        }
        assert_eq!(has_hatch, hatched, "block y-width {width}");
        // The 1:1 view places the centre of the retained width at paper X = 150.
        upright.sort_by(f64::total_cmp);
        upright.dedup_by(|a, b| (*a - *b).abs() < EPS);
        assert_eq!(upright.len(), expected_x.len(), "block y-width {width}: {upright:?}");
        assert!(upright.iter().zip(expected_x).all(|(a, b)| (a - b).abs() < EPS), "block y-width {width}: {upright:?}");
    }
}

/// Sections that show their cut faces alone (#37702) reach every vector export as the sheet draws them:
/// on the 80 x 16 x 10 mm bar at 1:1, the four sides of the revolved 16 x 10 mm face about its line and
/// of the removed one at its place, both hatched, with none of the bar behind either. SVG is the scene
/// as written; the DXF holds each side where it lies on the sheet, the revolved ones on the thin layer;
/// the PDF gains a stroke for each side and hatch line.
#[test]
fn a_sheet_with_cut_only_sections_exports_their_faces() {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_io::DxfShape;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 16, "height": 10, "center": [0, 0, 0], "body_name": "Bar"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let named = ids::encode(sheet);
    let front = run(&mut s, "drawing.view.base", json!({"sheet": named, "view": "front", "scale": "1:1", "position_mm": [210, 148.5]}));
    let strokes = |s: &mut Session| {
        let pdf = exported(s, json!({"sheet": named, "format": "pdf"}));
        pdf_pages(&pdf)[0].1.lines().filter(|line| *line == "S").count()
    };
    let before = strokes(&mut s);
    let line = json!({"kind": "full", "points": [[210, 135], [210, 160]], "arrows": "right"});
    let revolved = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line_mm": line, "cut_only": "revolved"}));
    let drawn = |s: &Session, view: &Value| {
        let id = ids::decode(view["view"].as_str().unwrap()).unwrap();
        let scene = sheet_scene(s, sheet);
        let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        group.items.iter().filter(|item| matches!(item, Item::Stroke { .. })).count()
    };
    let one = drawn(&s, &revolved);
    assert!(one > 4, "four sides and hatching: {one}");
    // Revolved, it has no letter and no cutting line, so its own strokes are all that is new.
    assert_eq!(strokes(&mut s), before + one);

    let place = json!({"at": [320, 100]});
    let removed = run(&mut s, "drawing.view.section", json!({"parent": front["view"], "line_mm": line, "cut_only": "removed", "place": place}));
    assert_eq!(drawn(&s, &removed), one, "the same face, hatched the same way");
    let reply = run(&mut s, CMD, json!({"sheet": named}));
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));
    for view in reply["views"].as_array().unwrap() {
        assert_eq!(view["status"], "drawn", "{view}");
    }

    let dxf = exported(&mut s, json!({"sheet": named, "format": "dxf"}));
    let dxf = solidcraft_io::read_dxf_file(std::str::from_utf8(&dxf).unwrap()).unwrap();
    let sides = |low: [f64; 2], high: [f64; 2]| {
        let on = |v: f64, a: f64, b: f64| (v - a).abs() < 1e-6 || (v - b).abs() < 1e-6;
        let corner = |p: solidcraft_kernel::api::Vec2| on(p.x, low[0], high[0]) && on(p.y, low[1], high[1]);
        // Every stroke is written as a polyline, a side of the face as one of two vertices.
        let found = dxf.entities().iter().filter(|entry| match entry.geometry() {
            DxfShape::Polyline { points } => points.len() == 2 && points.iter().all(|p| corner(*p)),
            _ => false,
        });
        found.map(|entry| dxf.layer(entry.layer()).unwrap().name().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(sides([202.0, 143.5], [218.0, 153.5]), vec!["THIN"; 4]);
    let wide = sides([312.0, 95.0], [328.0, 105.0]);
    assert!(wide.len() == 4 && wide.iter().all(|layer| layer != "THIN"), "{wide:?}");
}

struct ShallowBlindSectionCase<'a> {
    name: &'a str,
    holes: &'a [(f64, f64)],
    pocket: Option<(f64, f64, f64)>,
    jog_x: f64,
    arrows: &'a str,
    full_section: bool,
    scale: &'a str,
}

fn check_shallow_blind_section(case: &ShallowBlindSectionCase<'_>) -> std::result::Result<(), String> {
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_io::{DxfShape, read_dxf_file};
    use solidcraft_kernel::api::{Seg2, Vec2};

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 20, "body_name": "Plate"}));
    for &(y, depth) in case.holes {
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 6, "height": depth + 1.0, "base": [40.0, y, 20.0 - depth], "operation": "cut", "targets": ["Plate"]}),
        );
    }
    if let Some((length, width, depth)) = case.pocket {
        run(
            &mut s,
            "solid.box",
            json!({
                "length": length,
                "width": width,
                "height": depth + 1.0,
                "corner": [40.0 - length / 2.0, 20.0 - width / 2.0, 20.0 - depth],
                "operation": "cut",
                "targets": ["Plate"],
            }),
        );
    }
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    let top = run(&mut s, "drawing.view.base", json!({"sheet": ids::encode(sheet), "view": "top", "scale": case.scale, "position_mm": [150, 170]}));
    let line = if case.full_section {
        json!({"kind": "full", "points": [[case.jog_x, -10], [case.jog_x, 50]], "arrows": case.arrows})
    } else {
        json!({"kind": "offset", "points": [[-10, 2], [case.jog_x, 2], [case.jog_x, 38], [90, 38]], "arrows": case.arrows})
    };
    let section = run(&mut s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [150, 80]}}));
    let svg_reply = s.execute(CMD, &json!({"sheet": ids::encode(sheet), "format": "svg"})).map_err(|e| format!("{}: {e}", case.name))?;
    let view = svg_reply["views"].as_array().unwrap().iter().find(|v| v["view"] == section["view"]).unwrap();
    assert_eq!(view["status"], "drawn", "{}: {view}", case.name);
    let hatches = view["hatches"].as_array().unwrap();
    let plate_hatch = hatches.iter().find(|h| h["body"] == "Plate").unwrap();
    assert!(plate_hatch["strokes"].as_u64().is_some_and(|n| n > 0), "{}: {plate_hatch}", case.name);
    assert_eq!(svg_reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()), "{}", case.name);

    let (num, den) = case.scale.split_once(':').unwrap();
    let factor = num.parse::<f64>().unwrap() / den.parse::<f64>().unwrap();
    let paper_jog_x = 150.0 + factor * (case.jog_x - 40.0);
    const EPS: f64 = 1e-6;
    let y_lo = 80.0 - 10.0 * factor - EPS;
    let y_hi = 80.0 + 10.0 * factor + EPS;
    let is_jog = |a: Vec2, b: Vec2| {
        (a.x - paper_jog_x).abs() < EPS
            && (b.x - paper_jog_x).abs() < EPS
            && (a.y - b.y).abs() > EPS
            && (y_lo..=y_hi).contains(&a.y)
            && (y_lo..=y_hi).contains(&b.y)
    };

    if !case.full_section {
        let scene = sheet_scene(&s, sheet);
        let id = ids::decode(section["view"].as_str().unwrap()).unwrap();
        let group = scene.groups.iter().find(|g| g.object == id && g.kind == ObjectKind::View).unwrap();
        let mut hatched = [false; 2];
        for segment in group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => Some(path),
                _ => None,
            })
            .flatten()
        {
            if let Seg2::Line { a, b } = segment {
                assert!(!is_jog(*a, *b), "{}: stray jog stroke at paper X = {paper_jog_x}: {segment:?}", case.name);
                let upright = (a.x - b.x).abs() < EPS;
                let level = (a.y - b.y).abs() < EPS;
                if !upright && !level {
                    hatched[0] |= a.x.min(b.x) < paper_jog_x - EPS;
                    hatched[1] |= a.x.max(b.x) > paper_jog_x + EPS;
                }
            }
        }
        assert_eq!(hatched, [true, true], "{}: both sides of the jog are hatched", case.name);
    }

    let dxf_reply = s.execute(CMD, &json!({"sheet": ids::encode(sheet), "format": "dxf"})).map_err(|e| format!("{} (dxf): {e}", case.name))?;
    let dxf_text = dxf_reply["dxf"].as_str().unwrap();
    assert!(dxf_text.contains("$INSUNITS") && dxf_text.ends_with("EOF\n"), "{}: invalid DXF", case.name);
    if !case.full_section {
        let dxf = read_dxf_file(dxf_text).unwrap();
        let dxf_jog = dxf.entities().iter().filter(|e| dxf.layer(e.layer()).unwrap().name() == "VISIBLE").any(|e| match e.geometry() {
            DxfShape::Line(a, b) => is_jog(*a, *b),
            DxfShape::Polyline { points } => points.windows(2).any(|pair| is_jog(pair[0], pair[1])),
            _ => false,
        });
        assert!(!dxf_jog, "{}: stray jog stroke in DXF VISIBLE layer at paper X = {paper_jog_x}", case.name);
    }
    Ok(())
}

/// Regression test: offset sections whose jog crosses blind holes wholly between the legs
/// must draw without collapsing, omit the jog stroke where both legs cut solid material, and export
/// cleanly to both SVG and DXF across all 8 repro/control variants.
#[test]
fn a_sheet_with_an_offset_section_exports_across_all_shallow_blind_bore_variants() {
    let cases = [
        ShallowBlindSectionCase {
            name: "1: depth 10 control",
            holes: &[(10.0, 10.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "2: depth 5",
            holes: &[(10.0, 5.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "3: two holes depths 5 and 10",
            holes: &[(10.0, 5.0), (25.0, 10.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "4: three holes depths 5, 10 and 15",
            holes: &[(10.0, 5.0), (20.0, 10.0), (30.0, 15.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "5: jog at x=41 off centre",
            holes: &[(10.0, 5.0), (20.0, 10.0), (30.0, 15.0)],
            pocket: None,
            jog_x: 41.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "6: arrows left",
            holes: &[(10.0, 5.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "left",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "7: jog at x=45 misses holes control",
            holes: &[(10.0, 5.0), (20.0, 10.0), (30.0, 15.0)],
            pocket: None,
            jog_x: 45.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "8: full section at x=40 control",
            holes: &[(10.0, 5.0), (20.0, 10.0), (30.0, 15.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: true,
            scale: "1:1",
        },
    ];

    let failures: Vec<String> = cases.iter().filter_map(|case| check_shallow_blind_section(case).err()).collect();
    assert!(failures.is_empty(), "failing variants:\n{}", failures.join("\n"));
}

/// Additional coverage: very shallow blind holes (1.0, 0.5, 0.1 mm), a shallow blind
/// pocket centred on the jog between legs, and multiple view scales (1:2, 2:1, 1:5).
#[test]
fn a_sheet_with_an_offset_section_exports_across_shallow_features_and_scales() {
    let cases = [
        ShallowBlindSectionCase {
            name: "very shallow blind hole depth 1.0",
            holes: &[(10.0, 1.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "very shallow blind hole depth 0.5",
            holes: &[(10.0, 0.5)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "very shallow blind hole depth 0.1",
            holes: &[(10.0, 0.1)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "shallow blind pocket depth 5 between legs",
            holes: &[],
            pocket: Some((10.0, 10.0, 5.0)),
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "jog at x=41 off centre with arrows left",
            holes: &[(10.0, 5.0), (20.0, 10.0), (30.0, 15.0)],
            pocket: None,
            jog_x: 41.0,
            arrows: "left",
            full_section: false,
            scale: "1:1",
        },
        ShallowBlindSectionCase {
            name: "depth 5 blind bore at scale 1:2",
            holes: &[(10.0, 5.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:2",
        },
        ShallowBlindSectionCase {
            name: "depth 5 blind bore at scale 2:1",
            holes: &[(10.0, 5.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "2:1",
        },
        ShallowBlindSectionCase {
            name: "depth 5 blind bore at scale 1:5",
            holes: &[(10.0, 5.0)],
            pocket: None,
            jog_x: 40.0,
            arrows: "right",
            full_section: false,
            scale: "1:5",
        },
    ];

    let failures: Vec<String> = cases.iter().filter_map(|case| check_shallow_blind_section(case).err()).collect();
    assert!(failures.is_empty(), "failing cases:\n{}", failures.join("\n"));
}

/// A view that failed stops the export, and the refusal names it with why; a placeholder draws
/// nothing and is exported all the same.
#[test]
fn a_failed_view_is_named_and_nothing_is_written() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let folder = Folder::new("drawing-export-failed");
    let path = folder.path("sheet.svg");
    crate::drawing_scene::tests::not_drawable_yet(&mut s, top);
    let why = refused(&mut s, json!({"sheet": ids::encode(sheet), "path": path}));
    let reason = crate::drawing_scene::tests::NOT_DRAWABLE_YET;
    assert!(why.contains(&format!("views on the sheet failed: {} ({reason}", ids::encode(top))), "{why}");
    assert!(!why.contains(&ids::encode(front)) && !std::path::Path::new(&path).exists(), "{why}");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"visual_style": "visible", "pose": null}}));
    for level in 0..=MAX_PLACEMENT_DEPTH as u64 + 1 {
        nest(&mut s, level);
    }
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let statuses: Vec<_> = reply["views"].as_array().unwrap().iter().map(|v| v["status"].clone()).collect();
    assert_eq!(statuses, [json!("placeholder"), json!("placeholder")], "{reply}");
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));
}

/// A view of a configuration row is exported as the row builds it (#13048): nothing has drawn it before
/// the export, so its copy is made for the export, on an automatic drawing and on a deferred one. A
/// view of a row the design no longer has, and the view that follows it, are placeholders that say
/// why, and the sheet is written all the same.
#[test]
fn a_view_of_a_configuration_row_exports_as_the_row_builds_it() {
    let (mut s, sheet, [front, _], _) = crate::drawing_scene::tests::configured_front_and_top();
    let wide = |shown: &crate::drawing_scene::SheetScene| shown.objects.iter().find(|o| o.object == front).map(|o| o.bounds_mm.size().x);
    let statuses = |reply: &Value| reply["views"].as_array().unwrap().iter().map(|v| (v["status"].clone(), v["reason"].clone())).collect::<Vec<_>>();
    let drawn = vec![(json!("drawn"), Value::Null); 2];
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"configuration": "Long"}}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(statuses(&reply), drawn, "{reply}");
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));
    let d = s.drawing("test").unwrap().clone();
    assert!(wide(&crate::drawing_scene::build(&s, &d, sheet).unwrap()).is_some_and(|w| (w - 60.0).abs() < 1e-6));
    // Deferred and updated: the export draws it from the model as its update left it.
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    run(&mut s, "drawing.update", json!({}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(statuses(&reply), drawn, "{reply}");
    let d = s.drawing("test").unwrap().clone();
    assert!(wide(&crate::drawing_scene::as_shown(&mut s, &d, sheet).unwrap()).is_some_and(|w| (w - 60.0).abs() < 1e-6));
    // Its row deleted.
    run(&mut s, "drawing.set", json!({"updates": "automatic"}));
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "config.row", json!({"name": "Long", "delete": true}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let why = json!("the configuration it draws is no longer in the design");
    assert_eq!(statuses(&reply), vec![(json!("placeholder"), why); 2], "{reply}");
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));
}

/// A sheet exports as its scene's PNG, byte for byte, written to a file (never into the reply), grey
/// at the sheet's own dpi when nothing says (300 for a new sheet, so A3 is 4961 x 3508 pixels: 420 and
/// 297 mm at 300 / 25.4 a millimetre, rounded; then 50 once the sheet says so), and at each colour
/// and a chosen dpi; with a path (its extension in any case) the file holds it
/// and the reply names it instead. The reply's shape is the SVG's, as its schema says.
#[test]
fn a_sheet_exports_as_its_scenes_png() {
    let (mut s, sheet, _) = front_and_top();
    let id = ids::encode(sheet);
    let schema = output_schema_for::<ExportResult>();
    // Without a path it is refused, naming the way that works: its bytes are never text.
    assert!(refused(&mut s, json!({"sheet": id, "format": "png"})).contains("a PNG is written to a file: give `path`"));
    let (reply, written) = export_file(&mut s, json!({"sheet": id, "format": "png"}));
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let png = scene_png(&s, sheet, PngOptions::default());
    assert_eq!(written, png);
    assert_eq!((reply["bytes"].as_u64(), &reply["report"]["pixels"]), (Some(png.len() as u64), &json!([4961, 3508])), "{reply}");
    assert_eq!((reply.get("svg"), reply.get("data"), &reply["format"]), (None, None, &json!("png")));
    run(&mut s, "drawing.sheet.set", json!({"sheet": id, "dpi": 50}));
    let png = scene_png(&s, sheet, PngOptions { dpi: 50.0, colour: PngColour::Grey });
    assert_eq!(exported(&mut s, json!({"sheet": id, "format": "png"})), png, "the sheet's own dpi");
    for (colour, as_written) in
        [("grey", PngColour::Grey), ("black_white", PngColour::BlackWhite), ("rgb", PngColour::Rgb), ("transparent", PngColour::Transparent)]
    {
        let (reply, written) = export_file(&mut s, json!({"sheet": id, "format": "png", "dpi": 25, "colour": colour}));
        let png = scene_png(&s, sheet, PngOptions { dpi: 25.0, colour: as_written });
        assert_eq!(written, png, "{colour}");
        assert_eq!(reply["report"]["pixels"], json!([414, 293]), "{colour}");
    }
    let folder = Folder::new("drawing-export-png");
    let path = folder.path("Sheet 1.PNG");
    let reply = run(&mut s, CMD, json!({"sheet": id, "format": "png", "path": path, "dpi": 2400.0 / 32.0}));
    let written = std::fs::read(&path).unwrap();
    assert_eq!(written, scene_png(&s, sheet, PngOptions { dpi: 75.0, colour: PngColour::Grey }));
    assert_eq!((reply["path"].as_str(), reply.get("data"), reply["bytes"].as_u64()), (Some(path.as_str()), None, Some(written.len() as u64)));
}

/// `paper` reaches both writers, and white is what no `paper` is, byte for byte. A blue paper's PNG
/// is rgb, asked or not; any other colour is refused by name, in place of being ignored.
#[test]
fn a_sheet_exports_on_its_paper() {
    let (mut s, sheet, _) = front_and_top();
    let id = ids::encode(sheet);
    let plain = scene_svg(&s, sheet);
    let reply = run(&mut s, CMD, json!({"sheet": id, "paper": "white"}));
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(plain.as_slice()));
    for colour in [json!({}), json!({"colour": "rgb"}), json!({"colour": "grey"}), json!({"colour": "black_white"}), json!({"colour": "transparent"})]
    {
        let mut asked = json!({"sheet": id, "format": "png", "dpi": 25});
        asked.as_object_mut().unwrap().extend(colour.as_object().unwrap().clone());
        let mut white = asked.clone();
        white["paper"] = json!("white");
        assert_eq!(exported(&mut s, white), exported(&mut s, asked), "{colour}");
    }
    for (name, paper, hex) in [("blueprint", PaperColour::Blueprint, "#123A76"), ("prussian_blue", PaperColour::PrussianBlue, "#003153")] {
        let reply = run(&mut s, CMD, json!({"sheet": id, "paper": name}));
        let text = reply["svg"].as_str().unwrap();
        assert!(text.contains(&format!("fill=\"{hex}\"")) && text.contains("stroke=\"#E2EEFC\"") && !text.contains("#000"), "{name}");
        let png = scene_png(&s, sheet, PngOptions { dpi: 25.0, colour: PngColour::On(paper) });
        assert_eq!(exported(&mut s, json!({"sheet": id, "format": "png", "dpi": 25, "paper": name})), png, "{name}");
        assert_eq!(exported(&mut s, json!({"sheet": id, "format": "png", "dpi": 25, "paper": name, "colour": "rgb"})), png, "{name}");
        for colour in ["grey", "black_white", "transparent"] {
            let why = refused(&mut s, json!({"sheet": id, "format": "png", "paper": name, "colour": colour}));
            assert!(why.contains("a blue `paper` is rgb") && why.contains(colour), "{name}, {colour}: {why}");
        }
        assert!(refused(&mut s, json!({"sheet": id, "format": "dxf", "paper": name})).contains("a dxf has no paper"), "{name}");
    }
    assert!(refused(&mut s, json!({"sheet": id, "paper": "cyan"})).contains("paper"));
    assert!(refused(&mut s, json!({"sheet": id, "paper": null})).contains("paper"));
}

/// Each format agrees with the sheet's own size (#4894, W23-3): A3 is 420 x 297 mm in the SVG, and
/// 2481 x 1754 pixels at 150 dpi in each colour's PNG header (420 and 297 mm are 2480.3 and 1753.9
/// pixels, and a sheet's grid rounds each side outward). Saved with the design and opened
/// again, the sheet exports the same bytes in every format and colour. PDF and DXF join as their
/// writers land.
#[test]
fn each_format_agrees_with_the_sheet_and_exports_the_same_once_reopened() {
    let (mut s, sheet, _) = front_and_top();
    let id = ids::encode(sheet);
    let exports = |s: &mut Session| {
        let mut all = vec![run(s, CMD, json!({"sheet": id}))["svg"].as_str().unwrap().as_bytes().to_vec()];
        for colour in ["grey", "black_white", "rgb", "transparent"] {
            all.push(exported(s, json!({"sheet": id, "format": "png", "dpi": 150, "colour": colour})));
        }
        all
    };
    let before = exports(&mut s);
    let svg = String::from_utf8_lossy(&before[0]).into_owned();
    assert!(svg.contains(r#"width="420mm" height="297mm" viewBox="0 0 420 297""#), "{}", &svg[..svg.len().min(300)]);
    for png in &before[1..] {
        assert_eq!((&png[12..16], png_size(png)), (&b"IHDR"[..], (2481, 1754)));
    }
    let drawing = ids::encode(s.drawing("test").unwrap().id);
    let folder = Folder::new("drawing-export-agree");
    run(&mut s, "file.save", json!({"path": folder.path("sheet.solidcraft")}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": folder.path("sheet.solidcraft")}));
    run(&mut opened, "drawing.open", json!({"drawing": drawing}));
    assert!(exports(&mut opened) == before, "a format exports differently once reopened");
}

/// A document held for the reply takes up to its limit and is refused past it, naming the way out.
#[test]
fn a_reply_holds_a_document_up_to_its_limit() {
    let (s, sheet, _) = front_and_top();
    let options = PngOptions { dpi: 25.0, colour: PngColour::Grey };
    let png = scene_png(&s, sheet, options);
    let mut exact = Held { bytes: Vec::new(), limit: png.len() };
    paper_png(&sheet_scene(&s, sheet).prepare().unwrap(), options, &NoPictures, &mut exact).unwrap();
    assert_eq!(exact.bytes, png);
    let mut short = Held { bytes: Vec::new(), limit: png.len() - 1 };
    let why = paper_png(&sheet_scene(&s, sheet).prepare().unwrap(), options, &NoPictures, &mut short).unwrap_err().to_string();
    assert!(why.contains("for the reply: give a path"), "{why}");
}

/// DXF isn't supported yet; a path without the format's extension, a dpi outside 25 to 2400, a dpi
/// or colour on an SVG, an unknown colour, an unknown sheet, an unknown key and no drawing open are
/// refused, and nothing is written.
#[test]
fn what_it_cant_write_is_refused() {
    let (mut s, sheet, _) = front_and_top();
    let folder = Folder::new("drawing-export-refused");
    let id = ids::encode(sheet);
    let long = format!("{}.svg", "a".repeat(MAX_PATH_BYTES));
    for (p, why) in [
        (json!({"sheet": id, "format": "dxf", "path": folder.path("sheet.svg")}), "path must be a .dxf file"),
        (json!({"sheet": id, "format": "dxf", "dpi": 300}), "`dpi` and `colour` are for png only"),
        (json!({"format": "dxf", "sheets": [id]}), "`sheets` is for pdf only"),
        (json!({"sheet": id, "format": "pdf", "paper": "blueprint"}), "a pdf is on white paper"),
        (json!({"sheet": id, "format": "pdf", "dpi": 300}), "`dpi` and `colour` are for png only"),
        (json!({"sheet": id, "format": "pdf", "path": folder.path("sheet.svg")}), "path must be a .pdf file"),
        (json!({"sheet": id, "format": "pdf", "sheets": [id]}), "give `sheet` or `sheets`, not both"),
        (json!({"format": "pdf", "sheets": []}), "`sheets` names at least one sheet"),
        (json!({"format": "pdf", "sheets": [id, id]}), "twice"),
        (json!({"format": "pdf", "sheets": ["Sheet 9"]}), "no sheet `Sheet 9`"),
        (json!({"format": "pdf", "sheets": id}), "sheets"),
        (json!({"format": "pdf", "sheets": [5]}), "sheets"),
        (json!({"sheets": [id]}), "`sheets` is for pdf only"),
        (json!({"format": "png", "sheets": [id]}), "`sheets` is for pdf only"),
        (json!({"format": "cdr"}), "format"),
        (json!({"sheet": id, "path": folder.path("sheet.png")}), "path must be a .svg file"),
        (json!({"sheet": id, "format": "png", "path": folder.path("sheet.svg")}), "path must be a .png file"),
        (json!({"sheet": id, "format": "png", "path": folder.path("sheet")}), "path must be a .png file"),
        (json!({"sheet": id, "format": "png", "dpi": 24.999}), "`dpi` is 25 to 2400"),
        (json!({"sheet": id, "format": "png", "dpi": 2400.001}), "`dpi` is 25 to 2400"),
        (json!({"sheet": id, "format": "png", "dpi": 0}), "`dpi` is 25 to 2400"),
        (json!({"sheet": id, "format": "png", "dpi": -300}), "`dpi` is 25 to 2400"),
        (json!({"sheet": id, "format": "png", "dpi": 1e308}), "`dpi` is 25 to 2400"),
        (json!({"sheet": id, "format": "png", "dpi": null}), "dpi"),
        (json!({"sheet": id, "format": "png", "dpi": "300"}), "dpi"),
        (json!({"sheet": id, "format": "png", "colour": "cmyk"}), "colour"),
        (json!({"sheet": id, "format": "png", "colour": null}), "colour"),
        (json!({"sheet": id, "colour": "grey"}), "`dpi` and `colour` are for png only"),
        (json!({"sheet": id, "path": folder.path("sheet")}), "path must be a .svg file"),
        (json!({"sheet": id, "path": " "}), "path must be a .svg file"),
        (json!({"sheet": id, "path": long}), "path must be a .svg file"),
        (json!({"sheet": id, "path": null}), "path"),
        (json!({"sheet": "Sheet 9"}), "no sheet `Sheet 9`"),
        (json!({"sheet": 5}), "sheet"),
        (json!({}), "sheet"),
        (json!({"sheet": id, "dpi": 300}), "`dpi` and `colour` are for png only"),
        (json!({"sheet": id, "format": "png", "scale": 2}), "scale"),
    ] {
        let message = refused(&mut s, p.clone());
        assert!(message.contains(why), "{p}: {message}");
    }
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
    run(&mut s, "drawing.close", json!({}));
    assert!(refused(&mut s, json!({"sheet": id})).contains("open a drawing first"));
}

/// A sheet with shaded views exports their pictures as `<image>`s, the same bytes twice, and draws
/// them in a PNG. A picture past the grid's limit is refused and nothing is written.
#[test]
fn a_shaded_view_exports_its_picture() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let png = |s: &mut Session| exported(s, json!({"sheet": ids::encode(sheet), "format": "png", "dpi": 25}));
    let lines_only = png(&mut s);
    let plain = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}))["svg"].as_str().unwrap().to_owned();
    assert!(!plain.contains("<image"), "lines only: {}", plain.len());
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded"}}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let svg = reply["svg"].as_str().unwrap();
    assert_eq!(svg.matches("<image").count(), 2, "the front view's, and the top view's, which follows it: {reply}");
    assert_eq!(run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}))["svg"], reply["svg"], "the same bytes twice");
    assert_ne!(png(&mut s), lines_only, "the PNG draws the pictures too");
    let folder = Folder::new("drawing-export-picture");
    let path = folder.path("sheet.svg");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": "100:1"}}));
    let why = refused(&mut s, json!({"sheet": ids::encode(sheet), "path": path}));
    assert!(why.contains("over the limit"), "{why}");
    assert!(!std::path::Path::new(&path).exists(), "{why}");
}

/// A picture has no key of its own to go stale: each export draws it again, so a change of the part's
/// colour alone changes the file, and going back gives the first one again.
#[test]
fn a_shaded_views_picture_follows_the_parts_colour() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded"}}));
    let coloured = |s: &mut Session, color: &str| {
        in_the_model(s, "appearance.assign", json!({"bodies": ["Block"], "color": color}));
        run(s, CMD, json!({"sheet": ids::encode(sheet)}))["svg"].as_str().unwrap().to_owned()
    };
    let red = coloured(&mut s, "#ff0000");
    assert_ne!(red, coloured(&mut s, "#0000ff"), "the colour shows in the picture");
    assert_eq!(red, coloured(&mut s, "#ff0000"));
}

/// A front view and its projected top view use the same assigned colour without lighting. The
/// SVG keeps each view's visible edges over its picture, and a saved drawing keeps the style.
#[test]
fn unlit_views_export_assigned_colours_with_visible_edges() {
    let (mut s, sheet, [front, top]) = front_and_top();
    in_the_model(
        &mut s,
        "appearance.assign",
        json!({"bodies": ["Block"], "color": "#d9813c", "pbr": {"metallic": 0.0, "roughness": 0.85, "dielectric_ior": 1.5}}),
    );
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "unlit_visible"}}));

    let assigned = [0xd9, 0x81, 0x3c, 0xff];
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let svg = reply["svg"].as_str().unwrap();
    for view in [front, top] {
        let marker = format!("<g data-object=\"{view}\" data-kind=\"view\">");
        let group = svg.split_once(&marker).unwrap().1.split_once("</g>").unwrap().0;
        let (image, edges) = group.split_once("data:image/png;base64,").unwrap().1.split_once('"').unwrap();
        assert!(edges.contains("<path "), "view {view} has visible edges over the image");
        let bytes = solidcraft_doc::canvas::base64_decode(image).unwrap();
        let picture = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(picture.get_pixel(picture.width() / 2, picture.height() / 2).0, assigned, "view {view}");
    }

    let drawing = s.drawing("test").unwrap().id;
    let mut opened = reopened(&mut s, drawing, "unlit-views.sc");
    let bytes = exported(&mut opened, json!({"sheet": ids::encode(sheet), "format": "png", "colour": "rgb", "dpi": 50.8}));
    let png = image::load_from_memory(&bytes).unwrap().into_rgba8();
    // Two pixels per millimetre on A3 landscape, measured down from the sheet's top.
    for y in [150, 220] {
        assert_eq!(png.get_pixel(300, 2 * (297 - y)).0, assigned, "view centred at (150, {y})");
    }
}

#[test]
fn sheet_sketch_statuses_and_supported_strokes_reach_the_export() {
    let (mut s, sheet, _) = front_and_top();
    let sketch = sheet_sketch(
        &mut s,
        sheet,
        &[
            ("sketch.line", json!({"points": [[15,10],[55,10]], "infer": false})),
            ("sketch.circle.center", json!({"center": [80,30], "radius": 5})),
            ("sketch.spline.fit_point", json!({"points": [[100,10],[102,12],[104,10]], "connect": false})),
            ("sketch.conic", json!({"start": [120,10], "end": [140,10], "apex": [130,30], "rho": 0.5, "connect": false})),
            ("sketch.line", json!({"points": [[160,40],[160,10],[190,10]], "ids": ["side", "base"], "infer": false})),
            ("sketch.fillet", json!({"a": "side", "b": "base", "radius": 5, "type": "curvature", "lead_in": 0.5})),
        ],
    );
    let (doc, model, evaluations, undo, redo) = (s.doc.clone(), s.model.state(), s.evaluations, s.undo.len(), s.redo.len());
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let expected = json!([{"sketch": ids::encode(sketch), "status": "drawn"}]);
    assert_eq!(scene["sketches"], expected);
    let scene_schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(scene_schema.as_value(), scene_schema.as_value(), &scene), "{scene}");
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    let export_schema = output_schema_for::<ExportResult>();
    assert!(conforms(export_schema.as_value(), export_schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["sketches"], expected);
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(scene_svg(&s, sheet).as_slice()));
    assert!(reply["svg"].as_str().unwrap().contains("data-kind=\"sketch\""));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && std::sync::Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.evaluations, s.undo.len(), s.redo.len()), (evaluations, undo, redo));
}

#[test]
fn failed_sheet_sketches_are_named_before_any_file_is_written() {
    let (mut s, sheet, [_, top]) = front_and_top();
    s.doc_mut().add_user_param("Inset", "20 mm", Some("mm"), None).unwrap();
    let good = sheet_sketch(&mut s, sheet, &[("sketch.line", json!({"points": [[15,10],[55,10]], "infer": false}))]);
    let made = run(&mut s, "drawing.sketch.create", json!({"owner": ids::encode(sheet)}));
    let bad = made["sketch"].as_str().unwrap().to_string();
    run(&mut s, "sketch.line", json!({"points": [["Inset", "30"], ["Inset + 40", "30"]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    // The stored sketch is admissible, but its source can later become unresolved. Exercise
    // the exporter guard with that source failure.
    s.doc_mut().params.iter_mut().find(|param| param.name == "Inset").unwrap().expr = "Missing + 1 mm".into();
    s.drawing("test").unwrap().validate().unwrap();
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    assert!(scene["views"].as_array().unwrap().iter().all(|view| view["status"] == "drawn"), "{scene}");
    let statuses = scene["sketches"].as_array().unwrap();
    assert_eq!(statuses.len(), 2);
    assert!(statuses.iter().any(|s| s["sketch"] == ids::encode(good) && s["status"] == "drawn"));
    let failed = statuses.iter().find(|s| s["sketch"] == bad).unwrap();
    assert_eq!(failed["status"], "failed");
    assert!(failed["reason"].as_str().unwrap().contains("Inset"));
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &scene), "{scene}");
    let mut extra = scene.clone();
    extra["sketches"][0]["unexpected"] = json!(true);
    assert!(!conforms(schema.as_value(), schema.as_value(), &extra), "{extra}");
    let mut wrong_status = scene.clone();
    wrong_status["sketches"][0]["status"] = json!("placeholder");
    assert!(!conforms(schema.as_value(), schema.as_value(), &wrong_status), "{wrong_status}");
    let folder = Folder::new("drawing-export-sketch-failed");
    let missing = folder.path("new.svg");
    let existing = folder.path("existing.svg");
    std::fs::write(&existing, b"existing drawing bytes").unwrap();
    let (doc, evaluations, undo, redo) = (s.doc.clone(), s.evaluations, s.undo.len(), s.redo.len());
    for path in [&missing, &existing] {
        let why = refused(&mut s, json!({"sheet": ids::encode(sheet), "path": path}));
        assert!(why.contains(&format!("sketches on the sheet failed: {bad} (")) && why.contains("Inset"), "{why}");
        assert!(!why.contains(&ids::encode(good)), "{why}");
    }
    assert!(!std::path::Path::new(&missing).exists());
    assert_eq!(std::fs::read(&existing).unwrap(), b"existing drawing bytes");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
    assert_eq!((s.evaluations, s.undo.len(), s.redo.len()), (evaluations, undo, redo));
    crate::drawing_scene::tests::not_drawable_yet(&mut s, top);
    let why = refused(&mut s, json!({"sheet": ids::encode(sheet), "path": missing}));
    assert!(why.contains(&format!("views on the sheet failed: {} (", ids::encode(top))), "{why}");
    assert!(why.contains(&format!("sketches on the sheet failed: {bad} (")), "{why}");
    assert!(!std::path::Path::new(&missing).exists());
}

#[test]
fn exact_sheet_freeforms_match_the_scene_schema_and_export_via_shared_grid() {
    let (mut s, sheet, _) = front_and_top();
    let sketch = sheet_sketch(
        &mut s,
        sheet,
        &[
            ("sketch.line", json!({"points": [[15,10],[55,10]], "infer": false})),
            ("sketch.circle.center", json!({"center": [80,30], "radius": 5})),
            ("sketch.ellipse", json!({"center": [110,30], "major": [120,30], "minor_radius": 5})),
            ("sketch.spline.fit_point", json!({"points": [[140,10],[142,12],[144,10]], "connect": false})),
            ("sketch.conic", json!({"start": [160,10], "end": [180,10], "apex": [170,30], "rho": 0.4, "connect": false})),
            ("sketch.spline.control_point_5", json!({"points": [[200,10],[210,30],[220,35],[230,35],[240,30],[250,10]], "connect": false})),
        ],
    );
    let scene = run(&mut s, "drawing.scene", json!({"sheet": ids::encode(sheet)}));
    let schema = output_schema_for::<crate::schema::drawing_scene::SheetSceneResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &scene), "{scene}");
    assert_eq!(scene["sketches"], json!([{"sketch": ids::encode(sketch), "status": "drawn"}]));
    let group = scene["scene"]["groups"].as_array().unwrap().iter().find(|g| g["object"] == sketch).unwrap();
    assert_eq!(group["items"].as_array().unwrap().len(), 6, "every authored printable curve stays in the scene");
    let types: std::collections::BTreeSet<&str> = group["items"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|item| item["path"].as_array().unwrap())
        .map(|segment| segment["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["arc", "bezier", "conic", "cubic", "line"].into_iter().collect::<std::collections::BTreeSet<_>>());
    // A3b now admits these exact primitives through the one shared export grid.
    // The scene still owns every original curve; the command must write that scene.
    let folder = Folder::new("drawing-export-exact-supported");
    let missing = folder.path("new.svg");
    let existing = folder.path("existing.svg");
    std::fs::write(&existing, b"existing exact drawing").unwrap();
    let (doc, model, evaluations, undo, redo) = (s.doc.clone(), s.model.state(), s.evaluations, s.undo.len(), s.redo.len());
    let expected = scene_svg(&s, sheet);
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(reply["svg"].as_str().map(str::as_bytes), Some(expected.as_slice()));
    assert_eq!(reply["sketches"], scene["sketches"]);
    let svg_text = std::str::from_utf8(&expected).unwrap();
    let sketch_svg = svg_text.split(&format!("<g data-object=\"{sketch}\" data-kind=\"sketch\">")).nth(1).unwrap().split("</g>").next().unwrap();
    assert_eq!(sketch_svg.matches("<path ").count(), 6, "all six original curves reach the file");
    assert!(sketch_svg.contains('C'), "freeforms are written as shared-grid cubic paths");
    for path in [&missing, &existing] {
        let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "path": path}));
        assert_eq!(reply["bytes"].as_u64(), Some(expected.len() as u64));
        assert_eq!(reply["sketches"], scene["sketches"]);
        assert_eq!(std::fs::read(path).unwrap(), expected, "new and existing destinations receive the complete same scene");
    }
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && std::sync::Arc::ptr_eq(&model, &s.model.state()));
    assert_eq!((s.evaluations, s.undo.len(), s.redo.len()), (evaluations, undo, redo));
}

/// The drawing milestone's plate (acceptance case 84, #4894) by commands alone: modelled from its
/// parameters, a top view at 1:2 and the views projected below and right of it, its length, width
/// and first bore dimensioned. With the ids of the top, below and right views, and each dimension's
/// id, value and text.
fn milestone_plate() -> (Session, [u64; 3], Vec<(Value, Value, Value)>) {
    let (mut s, top) = milestone_plate_script();
    let top = &top;
    let below = run(&mut s, "drawing.view.projected", json!({"parent": top["view"], "side": "below"}));
    let right = run(&mut s, "drawing.view.projected", json!({"parent": top["view"], "side": "right"}));
    for (view, expected) in [top, &below, &right].into_iter().zip(PLATE_VIEWS) {
        assert!(same_size(box_size(&view["boundary_mm"]), expected), "{view}");
    }
    let views = [top, &below, &right].map(|view| ids::decode(view["view"].as_str().unwrap()).unwrap());
    // The first bore's rim, by a point on it.
    let mut dimensions = Vec::new();
    for (kind, value) in [
        (json!({"length": {"edge": [50, 0, 20]}}), 100.0),
        (json!({"length": {"edge": [0, 40, 20]}}), 80.0),
        (json!({"radial": {"edge": [25, 20, 20]}}), 10.0),
    ] {
        let added = run(&mut s, "drawing.dimension.add", json!({"view": top["view"], "kind": kind}));
        assert!((added["value"].as_f64().unwrap() - value).abs() < 1e-9, "{added}");
        dimensions.push((added["dimension"].clone(), added["value"].clone(), added["text"].clone()));
    }
    (s, views, dimensions)
}

/// Saved with the design and opened again, the plate's sheet exports the same SVG, byte for byte,
/// and each dimension reads the same.
#[test]
fn the_milestone_plate_exports_the_same_after_it_is_saved_and_opened() {
    let (mut s, _, dimensions) = milestone_plate();
    let drawing = s.drawing("test").unwrap().id;
    let mut opened = reopened(&mut s, drawing, "plate.solidcraft");
    // Saved, the design takes its file's name, which its title block shows (#19009): the sheet
    // is exported once it has its name.
    let svg = run(&mut s, CMD, json!({"sheet": "Sheet 1"}))["svg"].clone();
    assert_eq!(run(&mut opened, CMD, json!({"sheet": "Sheet 1"}))["svg"], svg);
    for (dimension, value, text) in dimensions {
        let read = run(&mut opened, "drawing.dimension.inspect", json!({"dimension": dimension}));
        assert_eq!((&read["value"], &read["text"], &read["status"]), (&value, &text, &json!("ok")), "{read}");
    }
}

/// The plate's top, below and right views at 1:2, in sheet mm: length by width, length by thickness,
/// thickness by width.
const PLATE_VIEWS: [[f64; 2]; 3] = [[50.0, 40.0], [50.0, 10.0], [10.0, 40.0]];
/// The same with the width at 100 (acceptance case 85).
const WIDE_VIEWS: [[f64; 2]; 3] = [[50.0, 50.0], [50.0, 10.0], [10.0, 50.0]];

/// The size of a reply's box, `{min, max}` in sheet mm.
fn box_size(b: &Value) -> [f64; 2] {
    [0, 1].map(|i| b["max"][i].as_f64().unwrap() - b["min"][i].as_f64().unwrap())
}

/// Whether two sizes are the same within 1e-6 mm.
fn same_size(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

/// What each of `views` draws on Sheet 1 of the drawing open: the box round its lines, in sheet mm,
/// as `drawing.scene` reads it. That is what the export draws, so a deferred drawing's is what its
/// last update allows.
fn view_sizes(s: &mut Session, views: [u64; 3]) -> [[f64; 2]; 3] {
    let reply = run(s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let objects = reply["objects"].as_array().unwrap();
    views.map(|view| box_size(&objects.iter().find(|o| o["object"] == json!(ids::encode(view))).unwrap()["bounds_mm"]))
}

/// What each of `views` draws on Sheet 1 as the window's page shows it once settled: the provider's
/// lines ([`crate::drawing_scene::extract`]), which it keeps between reads and across a close and
/// draws again only for a view out of date. For a drawing that updates at once, `drawing.scene` and
/// the export draw anew instead, so only this reads what the page keeps.
fn page_sizes(s: &mut Session, views: [u64; 3]) -> [[f64; 2]; 3] {
    let d = s.drawing("test").unwrap().clone();
    crate::drawing_scene::extract(s, d.sheets[0].id).unwrap();
    crate::drawing_scene::settle(s, &d);
    let page = crate::drawing_scene::extract(s, d.sheets[0].id).unwrap();
    let size = |view: u64| page.objects.iter().find(|o| o.object == view).unwrap().bounds_mm.size();
    views.map(|view| [size(view).x, size(view).y])
}

/// Whether three views' sizes are the ones `expected` gives.
fn sized_as(sizes: [[f64; 2]; 3], expected: [[f64; 2]; 3]) -> bool {
    sizes.into_iter().zip(expected).all(|(size, expected)| same_size(size, expected))
}

/// The plate's model edited with its drawing closed (acceptance cases 85 to 87, #4894): each view's
/// lines follow with the hand sizes, in the export and on the window's page, and each edit saved and
/// opened again exports the same SVG. Undo brings back the sheet before it byte for byte, and redo
/// the one after it. The edited model's own geometry is oracle cases 85 to 87's (tests/oracle), and
/// what the dimensions read across these edits is in drawing_dimension_tests.rs (#8288).
#[test]
fn the_milestone_plate_follows_its_model_and_undo_brings_its_sheet_back() {
    let (mut s, views, _) = milestone_plate();
    let drawing = s.drawing("test").unwrap().id;
    let sheet = |s: &mut Session| run(s, CMD, json!({"sheet": "Sheet 1"}))["svg"].clone();
    // Saved first, the design takes its file's name, which its title block shows (#19009); each
    // case saves to the same file, which never renames it.
    reopened(&mut s, drawing, "plate.solidcraft");
    let before = sheet(&mut s);
    let (wide, plate) = (WIDE_VIEWS, PLATE_VIEWS);
    // The page drawn first, so each close keeps its lines to come back, as in the window.
    assert!(sized_as(page_sizes(&mut s, views), plate));
    for (case, id, edit, sizes) in [
        (85, "parameters.change", json!({"name": "width", "expression": "100 mm"}), wide),
        (86, "parameters.change", json!({"name": "bore1_d", "expression": "12 mm"}), plate),
        (87, "timeline.delete", json!({"feature": "Bore1"}), plate),
    ] {
        in_the_model(&mut s, id, edit);
        let drawn = view_sizes(&mut s, views);
        assert!(sized_as(drawn, sizes), "case {case}: {drawn:?}");
        let paged = page_sizes(&mut s, views);
        assert!(sized_as(paged, sizes), "case {case}: the page shows {paged:?}");
        // The sheet the edit gives, and the same from the file.
        let after = sheet(&mut s);
        assert_ne!(after, before, "case {case}");
        let mut opened = reopened(&mut s, drawing, "plate.solidcraft");
        assert_eq!(sheet(&mut opened), after, "case {case}: opened again");
        in_the_model(&mut s, "edit.undo", json!({}));
        assert_eq!(sheet(&mut s), before, "case {case}: undone");
        in_the_model(&mut s, "edit.redo", json!({}));
        assert_eq!(sheet(&mut s), after, "case {case}: redone");
        in_the_model(&mut s, "edit.undo", json!({}));
    }
}

/// Sheet 1 of the drawing open, exported as SVG and as a PNG at 150 dpi (A3 is 2481 x 1754 pixels:
/// 420 and 297 mm are 2480.3 and 1753.9, each side rounded outward), and how many views, dimensions
/// and notes the export lists out of date: the SVG's text and the PNG file's bytes.
fn sheet_1_exported(s: &mut Session) -> ((Value, Vec<u8>), usize) {
    let svg = run(s, CMD, json!({"sheet": "Sheet 1"}));
    let (png, bytes) = export_file(s, json!({"sheet": "Sheet 1", "format": "png", "dpi": 150}));
    assert_eq!(png["report"]["pixels"], json!([2481, 1754]), "{}", png["report"]);
    assert_eq!(svg["out_of_date"], png["out_of_date"]);
    ((svg["svg"].clone(), bytes), svg["out_of_date"].as_array().map_or(0, Vec::len))
}

/// [`sheet_1_exported`] once the deferred drawing open is updated.
fn updated(s: &mut Session) -> ((Value, Vec<u8>), usize) {
    run(s, "drawing.update", json!({}));
    sheet_1_exported(s)
}

/// Each of `dimensions` as the engine reads it now (`drawing.dimension.inspect`'s text, none when it
/// reads none) and as Sheet 1 shows it (the text `drawing.scene` sets in its group, the scene every
/// export writes; none when it isn't drawn).
fn read_and_shown(s: &mut Session, dimensions: &[Value]) -> (Vec<Option<String>>, Vec<Option<String>>) {
    let reply = run(s, "drawing.scene", json!({"sheet": "Sheet 1"}));
    let groups = reply["scene"]["groups"].as_array().unwrap();
    let shown = dimensions
        .iter()
        .map(|dimension| {
            let id = ids::decode(dimension.as_str().unwrap()).unwrap();
            let items = groups.iter().find(|g| g["object"] == json!(id))?["items"].as_array().unwrap();
            Some(items.iter().filter(|item| item["kind"] == "text").map(|item| item["text"].as_str().unwrap()).collect())
        })
        .collect();
    let read = dimensions
        .iter()
        .map(|dimension| run(s, "drawing.dimension.inspect", json!({"dimension": dimension}))["text"].as_str().map(str::to_string))
        .collect();
    (read, shown)
}

/// The M2 checkpoint (#4894 W23): the milestone plate's drawing run in order by commands alone.
/// Its steps and checks: `docs/drawing-delivery.md#m2-checkpoint-w23`.
#[test]
fn the_milestone_plate_runs_the_m2_checkpoint_by_commands_alone() {
    let (mut s, views, made) = milestone_plate();
    let drawing = s.drawing("test").unwrap().id;
    // The checkpoint is about views and dimensions. Its title block documents nothing: a held
    // drawing's views wait for an update, while the design's mass in a title block follows the model.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": null}));
    // It names its file, so the design has the name it is saved under below from the start.
    let folder = Folder::new("m2-checkpoint");
    run(&mut s, "file.save_as", json!({"path": folder.path("plate.solidcraft")}));
    let dimensions: Vec<Value> = made.into_iter().map(|(id, ..)| id).collect();
    let texts = |given: [Option<&str>; 3]| given.map(|t| t.map(str::to_string)).to_vec();
    let plate = texts([Some("100.00"), Some("80.00"), Some("⌀10.00")]);
    let wide = texts([Some("100.00"), Some("100.00"), Some("⌀10.00")]);

    // Made, then deferred and updated: the same files.
    assert_eq!(read_and_shown(&mut s, &dimensions), (plate.clone(), plate.clone()));
    let (first, waiting) = sheet_1_exported(&mut s);
    assert!(first.0.as_str().unwrap().contains(r#"width="420mm" height="297mm""#) && waiting == 0);
    run(&mut s, "drawing.set", json!({"updates": "deferred"}));
    assert!(updated(&mut s) == (first.clone(), 0), "deferred and updated, the files changed");

    // A driving size: held, the sheet shows the plate as it was; updated, as the model is.
    in_the_model(&mut s, "parameters.change", json!({"name": "width", "expression": "100 mm"}));
    let status = run(&mut s, "drawing.status", json!({}));
    assert_eq!((&status["held"], &status["waiting"]), (&json!(true), &json!(3)), "{status}");
    assert!(sheet_1_exported(&mut s) == (first.clone(), 6), "held: the last lines, its views and dimensions out of date");
    assert_eq!(read_and_shown(&mut s, &dimensions), (wide.clone(), plate.clone()));
    let (wider, waiting) = updated(&mut s);
    assert!(waiting == 0 && wider != first, "updated, the sheet follows the model");
    let drawn = view_sizes(&mut s, views);
    assert!(sized_as(drawn, WIDE_VIEWS), "{drawn:?}");
    assert_eq!(read_and_shown(&mut s, &dimensions), (wide.clone(), wide.clone()));

    // A referenced hole deleted: lost, with its last value, drawn nowhere, and the sheet still exports.
    in_the_model(&mut s, "timeline.delete", json!({"feature": "Bore1"}));
    let (without, waiting) = updated(&mut s);
    assert!(waiting == 0 && without != wider, "the sheet without Bore1");
    let lost = run(&mut s, "drawing.dimension.inspect", json!({"dimension": dimensions[2]}));
    assert!(lost["status"] == "lost" && lost["last_good"].as_f64().is_some_and(|v| (v - 10.0).abs() < 1e-9), "{lost}");
    let gone = texts([Some("100.00"), Some("100.00"), None]);
    assert_eq!(read_and_shown(&mut s, &dimensions), (gone.clone(), gone.clone()));
    let listed = run(&mut s, CMD, json!({"sheet": "Sheet 1"}))["dimensions"].clone();
    let bore1 = listed.as_array().unwrap().iter().find(|d| d["dimension"] == dimensions[2]).unwrap();
    assert_eq!((&bore1["status"], &bore1["drawn"]), (&json!("lost"), &json!(false)), "{listed}");

    // A new bore where Bore1 was doesn't take its dimension; a repair to it on purpose does.
    let bore3 = json!({"name": "Bore3", "position": [20, 20, 20], "direction": [0, 0, -1], "diameter": 10, "type": "simple"});
    in_the_model(&mut s, "solid.hole", bore3);
    let (unrepaired, _) = updated(&mut s);
    assert_eq!(read_and_shown(&mut s, &dimensions), (gone.clone(), gone));
    let steps = s.undo.len();
    let pick = json!({"dimension": dimensions[2], "slot": "edge", "pick": {"edge": [25, 20, 20]}});
    let repaired = run(&mut s, "drawing.dimension.repair", pick);
    assert_eq!((&repaired["status"], &repaired["text"], s.undo.len()), (&json!("ok"), &json!("⌀10.00"), steps + 1), "{repaired}");
    let (fixed, waiting) = sheet_1_exported(&mut s);
    assert!(waiting == 0 && fixed != unrepaired, "the repaired dimension is drawn");
    assert_eq!(read_and_shown(&mut s, &dimensions), (wide.clone(), wide.clone()));
    run(&mut s, "edit.undo", json!({}));
    assert!(updated(&mut s) == (unrepaired, 0), "the repair undone");
    run(&mut s, "edit.redo", json!({}));
    assert!(updated(&mut s) == (fixed.clone(), 0), "the repair redone");

    // Saved, and opened in a new session: it waits for an update, then exports and reads the same.
    let mut opened = reopened(&mut s, drawing, "plate.solidcraft");
    let status = run(&mut opened, "drawing.status", json!({}));
    assert_eq!((&status["held"], &status["waiting"]), (&json!(true), &json!(3)), "opened again: {status}");
    assert!(updated(&mut opened) == (fixed, 0), "opened again and updated");
    assert_eq!(read_and_shown(&mut opened, &dimensions), (wide.clone(), wide));

    // Every step undone: the repair, then the new bore, the delete and the width on the model.
    run(&mut s, "edit.undo", json!({}));
    for _ in 0..3 {
        in_the_model(&mut s, "edit.undo", json!({}));
    }
    assert!(updated(&mut s) == (first, 0), "all undone, the first files");
    assert_eq!(read_and_shown(&mut s, &dimensions), (plate.clone(), plate));
}

/// The text a reader takes from a PDF, one string for each text object, in page order: each `Tj`
/// read through its font's `ToUnicode` map, and a span's `ActualText` in place of the glyphs it covers.
fn pdf_text(bytes: &[u8]) -> Vec<String> {
    use std::collections::BTreeMap;
    let text: String = bytes.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect();
    let object = |n: &str| {
        let at = text.find(&format!("\n{n} 0 obj")).unwrap_or_else(|| panic!("object {n}"));
        &text[at..at + text[at..].find("endobj").unwrap()]
    };
    let after = |dict: &str, key: &str| dict[dict.find(key).unwrap() + key.len()..].split_whitespace().next().unwrap().to_string();
    let hex = |hex: &str| {
        let digits = hex.trim_matches(|c| c == '<' || c == '>').trim_start_matches("FEFF");
        let units: Vec<u16> = (0..digits.len()).step_by(4).map(|i| u16::from_str_radix(&digits[i..i + 4], 16).unwrap()).collect();
        String::from_utf16(&units).unwrap()
    };
    // Each font a page names, `/TF0 12 0 R`, to its codes' text.
    let mut maps: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, word) in words.iter().enumerate() {
        if !word.starts_with("/TF") || words.get(i + 2) != Some(&"0") || words.get(i + 3) != Some(&"R") || maps.contains_key(*word) {
            continue;
        }
        let cmap = object(&after(object(words[i + 1]), "/ToUnicode "));
        let cmap = &cmap[cmap.find("stream\n").unwrap() + 7..cmap.find("endstream").unwrap()];
        let mut map = BTreeMap::new();
        for line in cmap.lines().filter(|line| line.starts_with('<') && line.matches('<').count() == 2) {
            let (code, to) = line.split_once(' ').unwrap();
            if to.len() % 4 == 2 {
                map.insert(code.to_string(), hex(to)); // not the code space range
            }
        }
        maps.insert(word.trim_start_matches('/').to_string(), map);
    }
    let mut runs = Vec::new();
    for (_, content) in pdf_pages(bytes) {
        let (mut run, mut font, mut spans) = (String::new(), String::new(), 0usize);
        let tokens: Vec<&str> = content.split_whitespace().collect();
        for (i, token) in tokens.iter().enumerate() {
            match *token {
                "Tf" => font = tokens[i - 2].trim_start_matches('/').to_string(),
                "BDC" if tokens[i - 3] == "/ActualText" => {
                    run.push_str(&hex(tokens[i - 2]));
                    spans += 1;
                }
                "EMC" => spans = spans.saturating_sub(1),
                "Tj" if spans == 0 => run.push_str(&maps[&font][tokens[i - 1]]),
                "ET" => runs.push(std::mem::take(&mut run)),
                _ => {}
            }
        }
    }
    runs
}

/// Two copies of the same drilled block. Let the timing probe observe each completed command
/// without maintaining a second script. Return the sheet and the dimension on the first copy.
fn assembly_sheet(s: &mut Session, first: u64, mut step: impl FnMut(&mut Session, &str, Value) -> Value) -> (Value, Value) {
    let sheet = step(s, "drawing.create", json!({"template": "iso-a2-assembly"}))["sheets"][0]["id"].clone();
    let front = step(s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1", "position_mm": [200, 200]}))["view"].clone();
    let line = json!({"kind": "full", "points": [[65, 200], [335, 200]], "arrows": "right"});
    step(s, "drawing.view.section", json!({"parent": front, "line_mm": line, "place": {"at": [200, 100]}}));
    let point = |x| json!({"point": [x, 0, 20], "path": [first]});
    let kind = json!({"linear": {"a": point(0), "b": point(100)}});
    let dimension = step(s, "drawing.dimension.add", json!({"view": front, "kind": kind, "offset_mm": 12, "decimals": 0}));
    step(s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}));
    let balloon = step(s, "drawing.balloon.add", json!({"view": front, "edge": point(50), "at": [-140, 40]}));
    assert_eq!(balloon["item"], "1");
    (sheet, dimension["dimension"].clone())
}

/// Measurements from the files, in sheet millimetres. A hole centre is recorded only for
/// a complete 12 mm contour. Text points are glyph origins in PDF and outline vertices in DXF.
#[derive(Default)]
struct PrintedPair {
    edges: Vec<[Vec2; 2]>,
    holes: Vec<Vec2>,
    text: Vec<Vec2>,
}

impl PrintedPair {
    fn check(mut self, format: &str, lettering: &[Vec2]) {
        // Two 100 x 50 x 20 blocks, 150 apart, at 1:1 about (200, 200). The cut through
        // the hole centres shows both walls of each bore across the full 50 mm depth.
        let p = Vec2::new;
        let missing = |sheet: &Self| {
            let edge = |a, b| sheet.edges.contains(&[a, b]) || sheet.edges.contains(&[b, a]);
            if ![125.0, 275.0].iter().all(|&x| sheet.holes.contains(&p(x, 200.0))) {
                return Some("hole");
            }
            if !edge(p(75.0, 210.0), p(175.0, 210.0)) {
                return Some("100 mm edge");
            }
            if ![119.0, 131.0, 269.0, 281.0].iter().all(|&x| edge(p(x, 75.0), p(x, 125.0))) {
                return Some("section");
            }
            if !lettering.iter().all(|at| sheet.text.iter().any(|v| v.dist(*at) < 0.001)) {
                return Some("lettering");
            }
            None
        };
        assert_eq!(missing(&self), None, "{format}");
        // Damage the actual readback one feature at a time. Keeping the other copy must
        // not hide a missing hole. The same line length at the wrong place must fail too.
        let holes = self.holes.clone();
        self.holes.retain(|v| v.x != 125.0);
        assert_eq!(missing(&self), Some("hole"), "{format}");
        self.holes = holes;
        let edges = self.edges.clone();
        for edge in &mut self.edges {
            if edge.iter().all(|v| v.y == 210.0 && v.x < 200.0) {
                edge.iter_mut().for_each(|v| v.x += 0.5);
            }
        }
        assert_eq!(missing(&self), Some("100 mm edge"), "{format}");
        self.edges = edges.clone();
        self.edges.retain(|edge| !edge.iter().all(|v| v.x == 119.0));
        assert_eq!(missing(&self), Some("section"), "{format}");
        self.edges = edges;
        for at in &mut self.text {
            at.y += 0.5;
        }
        assert_eq!(missing(&self), Some("lettering"), "{format}");
    }
}

fn pair_pdf(bytes: &[u8]) -> PrintedPair {
    let pages = pdf_pages(bytes);
    let [([0.0, 0.0, width, height], content)] = pages.as_slice() else { panic!("expected one A2 sheet") };
    let unit = 72.0 / 25.4;
    assert!((width / unit - 594.0).abs() < 0.001 && (height / unit - 420.0).abs() < 0.001);
    assert!(content.starts_with(&format!("q {unit:.9} 0 0 {unit:.9} 0 0 cm")));
    let mut print = PrintedPair::default();
    let mut words = pdf_text(bytes).into_iter();
    let (mut path, mut glyphs) = (Vec::new(), Vec::new());
    let mut curved = false;
    for line in content.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let point = |x: &str, y: &str| Vec2::new(x.parse().unwrap(), y.parse().unwrap());
        match fields.as_slice() {
            [x, y, "m"] => {
                path.clear();
                path.push(point(x, y));
                curved = true;
            }
            [x, y, "l"] => {
                path.push(point(x, y));
                curved = false;
            }
            ["S"] if !curved && path.len() == 2 => print.edges.push([path[0], path[1]]),
            [_, _, _, _, x, y, "c"] => path.push(point(x, y)),
            ["s"] if curved && path.len() >= 5 && path.first() == path.last() => {
                // The circle may start at any angle. Require a full turn of cubic endpoints
                // on the circle, within the PDF writer's rounding.
                for centre in [Vec2::new(125.0, 200.0), Vec2::new(275.0, 200.0)] {
                    let on_circle = path.iter().all(|v| (v.dist(centre) - 6.0).abs() < 0.001);
                    let turn: f64 = path
                        .windows(2)
                        .map(|w| {
                            let (a, b) = (w[0] - centre, w[1] - centre);
                            cad_geom::det::atan2(a.cross(b), a.dot(b))
                        })
                        .sum();
                    if on_circle && (turn.abs() - std::f64::consts::TAU).abs() < 0.001 {
                        print.holes.push(centre);
                    }
                }
            }
            [_, _, _, _, x, y, "Tm", _, "Tj"] => glyphs.push(point(x, y)),
            ["ET"] => {
                if matches!((words.next().as_deref(), glyphs.len()), (Some("100"), 3) | (Some("1"), 1)) {
                    print.text.append(&mut glyphs);
                }
                glyphs.clear();
            }
            _ => {}
        }
    }
    print
}

fn check_dxf_paper(text: &str, paper_mm: [f64; 2]) {
    let header = |key: &str| text.split_once(key).unwrap().1.split_whitespace();
    assert_eq!(header("$INSUNITS").take(2).collect::<Vec<_>>(), ["70", "4"]);
    for (key, size) in [("$EXTMIN", [0.0, 0.0]), ("$EXTMAX", paper_mm)] {
        let mut values = header(key);
        for (code, mm) in ["10", "20"].into_iter().zip(size) {
            assert_eq!(values.next(), Some(code));
            assert_eq!(values.next().unwrap().parse::<f64>().unwrap(), mm);
        }
    }
}

/// A saved drawing with two paper sizes. The second export must not inherit the first sheet's size.
#[test]
fn the_ansi_b_and_a3_sheets_saved_by_0_69_0_keep_their_printed_sizes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/asme-tables-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "drawing.open", json!({"drawing": "Saved ASME"}));
    let pages = pdf_pages(&exported(&mut s, json!({"format": "pdf"})));
    assert_eq!(pages.len(), 2);
    for (index, [width, height]) in [[431.8, 279.4], [420.0, 297.0]].into_iter().enumerate() {
        let [x, y, w, h] = pages[index].0;
        assert_eq!([x, y], [0.0, 0.0]);
        assert!((w * 25.4 / 72.0 - width).abs() < 0.001 && (h * 25.4 / 72.0 - height).abs() < 0.001);
        let sheet = ids::encode(s.drawing("test").unwrap().sheets[index].id);
        let bytes = exported(&mut s, json!({"format": "dxf", "sheet": sheet}));
        check_dxf_paper(std::str::from_utf8(&bytes).unwrap(), [width, height]);
    }
}

fn pair_dxf(bytes: &[u8]) -> PrintedPair {
    use solidcraft_io::DxfShape;
    let text = std::str::from_utf8(bytes).unwrap();
    check_dxf_paper(text, [594.0, 420.0]);
    let file = solidcraft_io::read_dxf_file(text).unwrap();
    let mut print = PrintedPair::default();
    for entity in file.entities() {
        match (file.layer(entity.layer()).unwrap().name(), entity.geometry()) {
            ("VISIBLE", DxfShape::Polyline { points }) if points.len() == 2 => print.edges.push([points[0], points[1]]),
            ("VISIBLE", DxfShape::Circle { c, r }) if *r == 6.0 => print.holes.push(*c),
            ("TEXT", DxfShape::BulgedPolyline { vertices, .. }) => print.text.extend(vertices.iter().map(|v| v.at)),
            ("TEXT", DxfShape::Spline { ctrl, .. } | DxfShape::Polyline { points: ctrl }) => print.text.extend_from_slice(ctrl),
            _ => {}
        }
    }
    print
}

#[test]
fn the_reopened_assembly_prints_its_bores_section_and_dimension_in_place() {
    use solidcraft_geom::paper::{Item, ObjectKind};

    let (mut s, _, first, _) = holed_pair();
    let (sheet, _) = assembly_sheet(&mut s, first, run);
    let drawing = s.open_drawing.unwrap();
    let mut opened = reopened(&mut s, drawing, "pair.sc");
    let scene = sheet_scene(&opened, ids::decode(sheet.as_str().unwrap()).unwrap());
    let prepared = scene.prepare().unwrap();
    let (mut pdf, mut dxf) = (Vec::new(), Vec::new());
    // 12 mm offset and 1 mm gap above the edge. The balloon at (60, 240) centres
    // 3.5 mm capitals. Use the sheet's font for the glyph outlines, not a reference export.
    for (kind, label, x, baseline) in [(ObjectKind::Dimension, "100", 125.0, 223.0), (ObjectKind::Balloon, "1", 60.0, 238.25)] {
        let group = prepared.groups().iter().find(|g| g.kind == kind).unwrap();
        let run = group
            .items
            .iter()
            .find_map(|item| match item {
                Item::Text(run) if run.text == label => Some(run),
                _ => None,
            })
            .unwrap();
        assert!((run.origin.x + run.reach() / 2.0 - x).abs() < 0.001 && (run.origin.y - baseline).abs() < 0.001, "{label}");
        pdf.extend(run.glyphs.iter().map(|g| run.placement(g)(Vec2::ZERO)));
        for outline in run.outlines(prepared.font(run).unwrap()) {
            dxf.extend(outline.segs.iter().map(|seg| seg.start()));
        }
    }
    pair_pdf(&exported(&mut opened, json!({"sheet": sheet, "format": "pdf"}))).check("PDF", &pdf);
    pair_dxf(&exported(&mut opened, json!({"sheet": sheet, "format": "dxf"}))).check("DXF", &dxf);
}

/// A PDF read back: each page's MediaBox in points and its content stream, inflated, in page order.
fn pdf_pages(bytes: &[u8]) -> Vec<([f64; 4], String)> {
    use std::io::Read;
    // ASCII only, byte for byte, so its offsets are the file's.
    let text: String = bytes.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect();
    // Each object's number and where its text starts and ends.
    let mut objects = std::collections::BTreeMap::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(" 0 obj").map(|at| from + at) {
        let number: usize = text[..at].rsplit(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
        let end = at + text[at..].find("endobj").unwrap();
        objects.insert(number, (at, end));
        from = end;
    }
    let object = |n: usize| &text[objects[&n].0..objects[&n].1];
    let stream = |n: usize| {
        let (at, end) = objects[&n];
        let start = at + text[at..end].find("stream\n").unwrap() + 7;
        let stop = start + text[start..end].find("endstream").unwrap();
        let mut out = String::new();
        flate2::read::ZlibDecoder::new(&bytes[start..stop]).read_to_string(&mut out).unwrap();
        out
    };
    let reference = |dict: &str, key: &str| -> usize {
        let at = dict.find(key).unwrap() + key.len();
        dict[at..].split_whitespace().next().unwrap().parse().unwrap()
    };
    let tree = objects.keys().copied().find(|n| object(*n).contains("/Type /Pages")).unwrap();
    let kids = object(tree);
    let kids = &kids[kids.find("/Kids [").unwrap() + 7..];
    let kids: Vec<usize> = kids[..kids.find(']').unwrap()].split(" 0 R").filter_map(|k| k.trim().parse().ok()).collect();
    assert!(object(tree).contains(&format!("/Count {}", kids.len())), "{}", object(tree));
    kids.into_iter()
        .map(|page| {
            let dict = object(page);
            assert!(dict.contains("/Type /Page"), "{dict}");
            let media = &dict[dict.find("/MediaBox [").unwrap() + 11..];
            let media: Vec<f64> = media[..media.find(']').unwrap()].split_whitespace().map(|n| n.parse().unwrap()).collect();
            ([media[0], media[1], media[2], media[3]], stream(reference(dict, "/Contents ")))
        })
        .collect()
}

/// A sheet's PDF, read back: one page, its MediaBox the sheet's paper in points, its lines vector
/// paths (moves, lines and strokes, no picture), its title block's text filled outlines. The same
/// bytes twice, by id or by name, and written to a path.
#[test]
fn a_sheet_exports_as_a_vector_pdf_at_its_paper_size() {
    let (mut s, sheet, _) = front_and_top();
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    assert!(refused(&mut s, json!({"sheet": ids::encode(sheet), "format": "pdf"})).contains("a PDF is written to a file: give `path`"));
    let (reply, bytes) = export_file(&mut s, json!({"sheet": ids::encode(sheet), "format": "pdf"}));
    let schema = output_schema_for::<ExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!((&reply["format"], &reply["pages"]), (&json!("pdf"), &json!([ids::encode(sheet)])), "{reply}");
    assert!(bytes.starts_with(b"%PDF-"), "a PDF");
    assert_eq!(reply["bytes"].as_u64(), Some(bytes.len() as u64));
    let pages = pdf_pages(&bytes);
    assert_eq!(pages.len(), 1);
    let size = s.drawing("test").unwrap().sheets[0].sheet.size_mm().unwrap();
    let size = [size.x, size.y];
    let points = |mm: f64| mm * 72.0 / 25.4;
    let ([x0, y0, x1, y1], content) = &pages[0];
    assert_eq!([*x0, *y0], [0.0, 0.0]);
    assert!((x1 - points(size[0])).abs() < 1e-3 && (y1 - points(size[1])).abs() < 1e-3, "{:?} for {size:?} mm", pages[0].0);
    // Millimetres scaled to points once, so the page's numbers are the sheet's.
    assert!(content.starts_with(&format!("q {:.9} 0 0 {:.9} 0 0 cm", 72.0 / 25.4, 72.0 / 25.4)), "{content}");
    let ops: Vec<&str> = content.split_whitespace().filter(|t| t.chars().all(|c| c.is_ascii_alphabetic() || c == '*')).collect();
    for op in ["m", "l", "S", "Tj"] {
        assert!(ops.contains(&op), "{op} in {content}");
    }
    assert!(ops.iter().filter(|op| **op == "Tj").count() > 12, "each title block label and value set as text");
    assert!(!ops.contains(&"f"), "no glyph outline is filled: the text is real text");
    let file = String::from_utf8_lossy(&bytes);
    assert!(file.contains("/Subtype /Type3") && file.contains("/ToUnicode"), "an embedded font that maps back to Unicode");
    // The same sheet asked for outlines: the old file, whose text is filled outlines and no font.
    let (_, old) = export_file(&mut s, json!({"sheet": ids::encode(sheet), "format": "pdf", "text": "outlines"}));
    let old_content = &pdf_pages(&old)[0].1;
    assert!(old_content.split_whitespace().filter(|t| *t == "f").count() > 12, "each title block label and value filled");
    assert!(!old_content.contains("Tj") && !String::from_utf8_lossy(&old).contains("/Type3"), "outlines carry no text");
    assert!(refused(&mut s, json!({"sheet": ids::encode(sheet), "format": "svg", "text": "outlines"})).contains("`text` is for pdf only"));
    assert!(!content.contains(" Do"), "lines only: no picture");
    let name = s.drawing("test").unwrap().sheets[0].name.clone();
    assert_eq!(exported(&mut s, json!({"sheet": name, "format": "pdf"})), bytes, "the same bytes by name");
    let folder = Folder::new("drawing-export-pdf");
    let path = folder.path("Sheet 1.PDF");
    let written = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "pdf", "path": path}));
    assert_eq!((written["path"].as_str(), written.get("data")), (Some(path.as_str()), None), "{written}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

/// A whole drawing's PDF: one page per sheet in the drawing's order, or in the order `sheets`
/// gives, each page its own sheet's size; a page with views draws their lines and an empty one
/// draws its border only.
#[test]
fn a_drawing_exports_as_one_pdf_page_per_sheet() {
    let (mut s, first, _) = front_and_top();
    let added = run(&mut s, "drawing.sheet.add", json!({"size": {"standard": "a4"}, "orientation": "portrait"}));
    let second = ids::decode(added["sheet"].as_str().unwrap()).unwrap();
    let (all, bytes) = export_file(&mut s, json!({"format": "pdf"}));
    assert_eq!(all["pages"], json!([ids::encode(first), ids::encode(second)]), "{all}");
    let pages = pdf_pages(&bytes);
    assert_eq!(pages.len(), 2);
    let d = s.drawing("test").unwrap().clone();
    for ((media, _), sheet) in pages.iter().zip(&d.sheets) {
        let size = sheet.sheet.size_mm().unwrap();
        let [w, h] = [size.x, size.y];
        assert!((media[2] - w * 72.0 / 25.4).abs() < 1e-3 && (media[3] - h * 72.0 / 25.4).abs() < 1e-3, "{media:?} for {w} x {h} mm");
    }
    assert_eq!(pages[1].0.map(|n| (n * 25.4 / 72.0).round()), [0.0, 0.0, 210.0, 297.0], "the second sheet's own size");
    assert_ne!(pages[0].0, pages[1].0, "a page the second sheet's size after the first sheet's");
    let strokes = |content: &str| content.split_whitespace().filter(|t| *t == "S" || *t == "s").count();
    assert!(strokes(&pages[0].1) > strokes(&pages[1].1), "the views' lines on the first page only");
    // Chosen sheets, in the order given.
    let (chosen, bytes) = export_file(&mut s, json!({"format": "pdf", "sheets": [ids::encode(second), d.sheets[0].name]}));
    assert_eq!(chosen["pages"], json!([ids::encode(second), ids::encode(first)]), "{chosen}");
    let reversed = pdf_pages(&bytes);
    assert_eq!((reversed[0].0, reversed[1].0), (pages[1].0, pages[0].0));
    // Each sheet's views are reported, the first page's first.
    assert_eq!(chosen["views"].as_array().map(Vec::len), all["views"].as_array().map(Vec::len));
}

/// A shaded view's picture is in its sheet's PDF as an image XObject drawn on the page, the same
/// bytes twice.
#[test]
fn a_shaded_view_is_embedded_in_the_pdf() {
    let (mut s, sheet, [front, _]) = front_and_top();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "shaded"}}));
    let bytes = exported(&mut s, json!({"sheet": ids::encode(sheet), "format": "pdf"}));
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Subtype /Image"), "an image XObject");
    let pages = pdf_pages(&bytes);
    assert_eq!(pages[0].1.matches(" Do").count(), 2, "the front view's picture, and the top view's, which follows it");
    assert_eq!(exported(&mut s, json!({"sheet": ids::encode(sheet), "format": "pdf"})), bytes, "the same bytes twice");
}

/// The width and height of each image XObject in a PDF (a picture, or its soft mask), in file order.
fn pdf_image_sizes(bytes: &[u8]) -> Vec<[u32; 2]> {
    // ASCII only: the dictionaries are, and a stream's bytes are never read.
    let text: String = bytes.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect();
    let number = |dict: &str, key: &str| -> u32 {
        let at = dict.find(key).unwrap_or_else(|| panic!("{key} in {dict}")) + key.len();
        dict[at..].split_whitespace().next().unwrap().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap()
    };
    text.split(" 0 obj")
        .skip(1)
        .filter_map(|object| {
            let dict = &object[..object.find("stream").unwrap_or(object.len())];
            dict.contains("/Subtype /Image").then(|| [number(dict, "/Width "), number(dict, "/Height ")])
        })
        .collect()
}

/// A sheet's shaded views are embedded in its PDF at the sheet's own dpi (#34586), not always at
/// 300. The issue's view: a 50.8 by 25.4 mm front face at 1:1 is a picture exactly 2 by 1 inches,
/// so its grid ([`solidcraft_geom::paper::Picture::grid`]) is 2 × dpi by dpi pixels. Main passed
/// `DEFAULT_DPI` (300) for every page, so each export below held a 600 × 300 image. A sheet finer
/// than a picture is ever drawn (2400 dpi, which the sheet takes) is embedded at that finest,
/// 1200, as `drawing.view.snapshot` reports it, never refused. Each page of a PDF of several
/// sheets has its own sheet's.
#[test]
fn a_pdfs_shaded_views_are_embedded_at_their_sheets_dpi() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50.8, "width": 30, "height": 25.4}));
    run(&mut s, "drawing.create", json!({"name": "Sampling", "template": "iso-a4-part"}));
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let base = |s: &mut Session, sheet: &str, at: [f64; 2]| {
        let view = json!({"sheet": sheet, "view": "front", "position_mm": at, "scale": "1:1", "visual_style": "shaded"});
        run(s, "drawing.view.base", view);
    };
    base(&mut s, &first, [120.0, 130.0]);
    for (dpi, pixels) in [(150.0, [300, 150]), (300.0, [600, 300]), (600.0, [1200, 600]), (2400.0, [2400, 1200])] {
        run(&mut s, "drawing.sheet.set", json!({"sheet": first, "dpi": dpi}));
        let bytes = exported(&mut s, json!({"sheet": first, "format": "pdf", "stamp": false}));
        let sizes = pdf_image_sizes(&bytes);
        assert!(!sizes.is_empty() && sizes.iter().all(|size| *size == pixels), "{dpi} dpi: {sizes:?}, not {pixels:?}");
    }
    // Two sheets, each at its own: the 600 dpi sheet's page first, then the 150 dpi sheet's.
    run(&mut s, "drawing.sheet.set", json!({"sheet": first, "dpi": 600}));
    let added = run(&mut s, "drawing.sheet.add", json!({"size": {"standard": "a4"}, "orientation": "portrait"}));
    let second = added["sheet"].as_str().unwrap().to_owned();
    base(&mut s, &second, [105.0, 150.0]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": second, "dpi": 150}));
    let bytes = exported(&mut s, json!({"sheets": [first, second], "format": "pdf", "stamp": false}));
    let sizes = pdf_image_sizes(&bytes);
    assert!(sizes.contains(&[1200, 600]) && sizes.contains(&[300, 150]), "{sizes:?}");
    assert!(sizes.iter().all(|size| [[1200, 600], [300, 150]].contains(size)), "{sizes:?}");
}

/// A DXF read back: each entity's type, its layer (group 8) and its own weight (group 370), in
/// file order, and each layer's name, linetype and weight from the LAYER table.
fn dxf_entities(text: &str) -> (Vec<(String, String, Option<i32>)>, Vec<(String, String, i32)>) {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((c[0], *c.get(1)?))).collect();
    let (mut entities, mut layers) = (Vec::new(), Vec::new());
    let mut section = "";
    let mut i = 0;
    while i < pairs.len() {
        let (code, value) = pairs[i];
        if code == "2" && i > 0 && pairs[i - 1] == ("0", "SECTION") {
            section = value;
        }
        if pairs[i] == ("0", "ENDSEC") {
            section = "";
        }
        if code == "0" && (section == "ENTITIES" && value != "ENDSEC" || section == "TABLES" && value == "LAYER") {
            let kind = value.to_string();
            let mut j = i + 1;
            let (mut name, mut layer, mut linetype, mut weight) = (String::new(), String::new(), String::new(), None);
            while j < pairs.len() && pairs[j].0 != "0" {
                match pairs[j] {
                    ("2", v) => name = v.to_string(),
                    ("8", v) => layer = v.to_string(),
                    ("6", v) => linetype = v.to_string(),
                    ("370", v) => weight = v.parse().ok(),
                    _ => {}
                }
                j += 1;
            }
            if section == "ENTITIES" {
                entities.push((kind, layer, weight));
            } else if !name.is_empty() {
                layers.push((name, linetype, weight.unwrap_or(-3)));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    (entities, layers)
}

/// A drawing saved while a hidden letter hid its section's cutting line too (#32740) exports as it
/// did, SVG, DXF and PDF page alike: neither line nor label, as with the whole label hidden. Showing
/// the line adds it, as in a drawing made now; an undo takes it back; saved and opened again it is
/// still hidden. Only a section view has a cutting line to show.
#[test]
fn an_older_section_with_its_letter_hidden_exports_as_it_did_until_its_line_is_shown() {
    let (mut s, sheet, [front, _]) = front_and_top();
    let open = s.open_drawing.unwrap();
    let line = json!({"kind": "full", "points": [[50.0, -10.0], [50.0, 70.0]], "arrows": "right"});
    let section =
        run(&mut s, "drawing.view.section", json!({"parent": ids::encode(front), "line": line, "place": {"at": [300.0, 60.0]}}))["view"].clone();
    let label = |s: &mut Session, set: Value| run(s, "drawing.view.edit", json!({"view": section, "set": {"label": set}}));
    let drawn = |s: &mut Session| {
        let mut text = |format: &str| run(s, CMD, json!({"sheet": ids::encode(sheet), "format": format}))[format].as_str().unwrap().to_owned();
        let texts = (text("svg"), text("dxf"));
        (texts, pdf_pages(&exported(s, json!({"sheet": ids::encode(sheet), "format": "pdf", "stamp": false}))))
    };
    label(&mut s, json!({"shown": false}));
    let before = drawn(&mut s);
    label(&mut s, json!({"shown": true, "show_letter": false}));
    let with_line = drawn(&mut s);
    assert_ne!(with_line, before, "in a drawing made now the line stays without its letter");

    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    // Drawing format 39 with its other changes in the list: the cutting line's change runs, whatever
    // number this build writes.
    saved["drawings"][0]["format"] = json!("solidcraft-drawing/39");
    saved["drawings"][0]["format_pending"] = json!(["dimension-text-direction", "linear-diameter", "table-cell-padding", "view-thread-symbols"]);
    let mut older = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    run(&mut older, "drawing.open", json!({"drawing": ids::encode(open)}));
    assert_eq!(drawn(&mut older), before, "it opens and exports as it did");
    assert_eq!(drawn(&mut reopened(&mut older, open, "older.sc")), before, "and again once saved");
    assert_eq!(label(&mut older, json!({"show_cutting_line": true}))["changed"], json!(["label"]));
    assert_eq!(drawn(&mut older), with_line, "shown, it is the line a drawing made now has");
    run(&mut older, "edit.undo", json!({}));
    assert_eq!(drawn(&mut older), before, "one undo takes it back");

    let on_front = json!({"view": ids::encode(front), "set": {"label": {"show_cutting_line": false}}});
    let why = s.execute("drawing.view.edit", &on_front).err().map(|e| e.to_string()).expect("refused on a view that isn't a section");
    assert!(why.contains("a section view's"), "{why}");
}

/// A sheet's DXF: its views' visible edges on VISIBLE at the wide line's weight (0.5 mm, 50), its
/// hidden edges on HIDDEN with the HIDDEN linetype at the narrow line's (0.25 mm, 25), the title
/// block's lines and text on their layers, the borders too. In the reply as text, or written to a
/// path, the same bytes; a shaded view's picture is left out and counted.
#[test]
fn a_sheet_exports_as_dxf_with_a_layer_for_each_kind_of_line() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let drawing = ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [30, 40, 5], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "drawing.open", json!({"drawing": drawing}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"visual_style": "visible_hidden"}}));
    let block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(sheet), "title_block": block}));
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "dxf"}));
    let schema = output_schema_for::<ExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!((&reply["format"], reply.get("svg"), reply.get("data")), (&json!("dxf"), None, None), "{reply}");
    assert_eq!(reply["report"]["pictures_left_out"], json!(0));
    let text = reply["dxf"].as_str().unwrap();
    assert!(text.contains("$INSUNITS") && text.ends_with("EOF\n"), "a whole DXF in millimetres");
    let (entities, layers) = dxf_entities(text);
    let on = |layer: &str| entities.iter().filter(|(_, l, _)| l == layer).count();
    let layer = |name: &str| layers.iter().find(|(n, ..)| n == name).cloned();
    assert_eq!(layer("VISIBLE"), Some(("VISIBLE".into(), "Continuous".into(), 50)), "{layers:?}");
    assert_eq!(layer("HIDDEN"), Some(("HIDDEN".into(), "HIDDEN".into(), 25)), "{layers:?}");
    assert!(layer("TEXT").is_some() && layer("THIN").is_some(), "{layers:?}");
    assert!(on("VISIBLE") > 8 && on("HIDDEN") > 0 && on("TEXT") > 12 && on("THIN") > 0, "{:?}", layers);
    assert!(entities.iter().filter(|(_, l, _)| l == "HIDDEN").all(|(_, _, w)| *w == Some(25)), "hidden edges at the narrow line");
    assert!(entities.iter().all(|(_, l, _)| !l.is_empty() && l != "0"), "everything on a named layer");
    let folder = Folder::new("drawing-export-dxf");
    let path = folder.path("Sheet 1.DXF");
    let written = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "dxf", "path": path}));
    assert_eq!((written["path"].as_str(), written.get("dxf")), (Some(path.as_str()), None), "{written}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    // A shaded view's lines become its picture, which a DXF can't hold.
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(top), "set": {"visual_style": "shaded"}}));
    let shaded = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "dxf"}));
    assert_eq!(shaded["report"]["pictures_left_out"], json!(1), "{}", shaded["report"]);
}

/// `drawing.print` is the whole drawing's PDF, as `drawing.export` makes it with no sheet named:
/// every sheet a page, asking to print at actual size (an export doesn't), written to its path.
/// The app's own print takes the same bytes in-process (`print_pdf`); the command never puts them
/// in its reply.
#[test]
fn print_is_the_whole_drawings_pdf() {
    let (mut s, first, _) = front_and_top();
    let added = run(&mut s, "drawing.sheet.add", json!({}));
    let second = added["sheet"].clone();
    let folder = Folder::new("drawing-print");
    let path = folder.path("Drawing.pdf");
    let printed = run(&mut s, "drawing.print", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let export = exported(&mut s, json!({"format": "pdf"}));
    assert!(!String::from_utf8_lossy(&export).contains("PrintScaling"), "an export leaves printing to the viewer");
    assert_eq!(printed["pages"], json!([ids::encode(first), second]), "{printed}");
    assert!(String::from_utf8_lossy(&bytes).contains("/PrintScaling /None"));
    assert_eq!(super::print_pdf(&mut s).unwrap().bytes, bytes, "the app's print: the same bytes");
    assert!(s.execute("drawing.print", &json!({})).unwrap_err().to_string().contains("give `path`"));
    for (p, why) in [(json!({"path": folder.path("Drawing.svg")}), "path must be a .pdf file"), (json!({"sheet": "Sheet 1"}), "sheet")] {
        let message = s.execute("drawing.print", &p).unwrap_err().to_string();
        assert!(message.contains(why), "{p}: {message}");
    }
}

/// #31807: a sheet left out of printing (`excluded.print`) is not in Print's PDF, from the command
/// and from the app's own print; an export still writes every sheet. With every sheet left out,
/// Print refuses.
#[test]
fn print_leaves_out_the_sheets_not_printed() {
    let (mut s, first, _) = front_and_top();
    let second = run(&mut s, "drawing.sheet.add", json!({"excluded": {"print": true}}))["sheet"].clone();
    let folder = Folder::new("drawing-print-excluded");
    let path = folder.path("Drawing.pdf");
    let printed = run(&mut s, "drawing.print", json!({"path": path}));
    assert_eq!(printed["pages"], json!([ids::encode(first)]), "only the printed sheet: {printed}");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(super::print_pdf(&mut s).unwrap().bytes, bytes, "the app's print: the same bytes");
    let (exported, _) = export_file(&mut s, json!({"format": "pdf"}));
    assert_eq!(exported["pages"], json!([ids::encode(first), second]), "an export writes every sheet: {exported}");
    run(&mut s, "drawing.sheet.set", json!({"sheet": ids::encode(first), "excluded": {"print": true}}));
    let message = s.execute("drawing.print", &json!({"path": path})).unwrap_err().to_string();
    assert!(message.contains("every sheet is left out of printing"), "{message}");
    assert!(super::print_pdf(&mut s).unwrap_err().to_string().contains("every sheet is left out of printing"));
}

/// What `drawing.check` lists as outside the sheet: for one sheet, or for every sheet.
fn check_outside(s: &mut Session, sheet: Option<u64>) -> Value {
    let reply = run(s, "drawing.check", sheet.map_or_else(|| json!({}), |sheet| json!({"sheet": ids::encode(sheet)})));
    reply["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "outside_sheet").cloned().collect()
}

/// The (kind, id) of each object a reply's `outside_sheet` names, in its order.
fn outside(reply: &Value) -> Vec<(String, String)> {
    let named = |f: &Value| (f["object"]["kind"].as_str().unwrap().to_string(), f["object"]["id"].as_str().unwrap().to_string());
    reply.get("outside_sheet").and_then(Value::as_array).map(|found| found.iter().map(named).collect()).unwrap_or_default()
}

/// A sheet with everything on it exports with no `outside_sheet`. A view moved off the sheet and a
/// dimension whose line is off the paper are both named, in every format, exactly as `drawing.check`
/// lists them for that sheet, and the file is still written.
#[test]
fn a_view_and_a_dimension_off_the_sheet_are_named_and_the_file_is_written() {
    let (mut s, sheet, [front, top]) = front_and_top();
    let dimension =
        run(&mut s, "drawing.dimension.add", json!({"view": ids::encode(top), "kind": {"length": {"edge": [50, 0, 20]}}}))["dimension"].clone();
    let formats = ["svg", "png", "pdf", "dxf"];
    for format in formats {
        let (reply, _) = export_file(&mut s, json!({"sheet": ids::encode(sheet), "format": format}));
        assert!(reply.get("outside_sheet").is_none(), "{format}: nothing is off a clean sheet: {reply}");
    }
    run(&mut s, "drawing.dimension.edit", json!({"dimension": dimension, "set": {"offset_mm": 1000}}));
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [-500, 150]}}}));
    let checked = check_outside(&mut s, Some(sheet));
    let schema = output_schema_for::<ExportResult>();
    for format in formats {
        let (reply, bytes) = export_file(&mut s, json!({"sheet": ids::encode(sheet), "format": format}));
        assert!(!bytes.is_empty(), "{format}: the file is still written");
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{format}: {reply}");
        let named = outside(&reply);
        assert!(named.contains(&("view".into(), ids::encode(front))), "{format}: the view: {reply}");
        assert!(named.contains(&("dimension".into(), dimension.as_str().unwrap().into())), "{format}: the dimension: {reply}");
        assert_eq!(reply["outside_sheet"], checked, "{format}: as drawing.check lists them");
    }
    // An SVG in the reply names them too.
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}));
    assert_eq!(reply["outside_sheet"], checked, "{reply}");
}

/// A PDF of every sheet names each finding's sheet, as `drawing.check` of the whole drawing does;
/// `sheets` narrows it to the pages written, in page order; `drawing.print` and the app's own print
/// report the same.
#[test]
fn a_pdf_of_every_sheet_and_a_print_name_what_is_off_each_sheet() {
    let (mut s, first, [front, _]) = front_and_top();
    let second = run(&mut s, "drawing.sheet.add", json!({"name": "Other"}))["sheet"].clone();
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"place": {"at": [-500, 150]}}}));
    let table =
        run(&mut s, "drawing.table.add", json!({"sheet": second, "kind": "revision", "set": {"place": {"at": [-500, 100]}}}))["table"].clone();
    let checked = check_outside(&mut s, None);
    let sheets_named: Vec<&Value> = checked.as_array().unwrap().iter().map(|f| &f["sheet"]).collect();
    assert!(sheets_named.contains(&&json!(ids::encode(first))) && sheets_named.contains(&&second), "{checked}");
    let (all, _) = export_file(&mut s, json!({"format": "pdf"}));
    assert_eq!(all["outside_sheet"], checked, "{all}");
    assert!(outside(&all).contains(&("table".into(), table.as_str().unwrap().into())), "{all}");
    // Chosen pages only, the first page's findings first.
    let (one, _) = export_file(&mut s, json!({"format": "pdf", "sheets": [second]}));
    assert_eq!(one["outside_sheet"], check_outside(&mut s, ids::decode(second.as_str().unwrap())), "{one}");
    let (reversed, _) = export_file(&mut s, json!({"format": "pdf", "sheets": [second, ids::encode(first)]}));
    let pages: Vec<&Value> = reversed["outside_sheet"].as_array().unwrap().iter().map(|f| &f["sheet"]).collect();
    assert_eq!(pages.first(), Some(&&second), "{reversed}");
    assert_eq!(pages.len(), checked.as_array().unwrap().len(), "{reversed}");
    // Print: the command's reply and the app's own.
    let folder = Folder::new("drawing-print-outside");
    let printed = run(&mut s, "drawing.print", json!({"path": folder.path("Drawing.pdf")}));
    assert_eq!(printed["outside_sheet"], checked, "{printed}");
    let own = super::print_pdf(&mut s).unwrap();
    assert_eq!(serde_json::to_value(&own.outside_sheet).unwrap(), checked, "the app's print: the same findings");
}

/// A plate 10 mm thick with an `nx` x `nz` grid of Ø4 through holes on 6 mm centres, 7 mm in from its
/// edges (4 x 3 holes: 32 x 26 mm, #212), drawn from the front at 1:1 on A3 with no title block: the
/// session and its sheet.
fn plate_with_a_grid_of_holes(nx: usize, nz: usize) -> (Session, u64) {
    let mut s = Session::default();
    let (pitch, start) = (6.0, 7.0);
    let length = start * 2.0 + pitch * (nx as f64 - 1.0);
    let height = start * 2.0 + pitch * (nz as f64 - 1.0);
    run(&mut s, "solid.box", json!({"length": length, "width": 10, "height": height, "body_name": "Block"}));
    for i in 0..nx {
        for j in 0..nz {
            let (x, z) = (start + pitch * i as f64, start + pitch * j as f64);
            let cut = json!({"radius": 2.0, "height": 12, "base": [x, -1, z], "axis": "Y", "operation": "cut", "targets": ["Block"]});
            run(&mut s, "solid.cylinder", cut);
        }
    }
    run(&mut s, "drawing.create", json!({"omit_first_sheet_title_block": true}));
    run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:1"}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet)
}

/// A grid of round holes exports to DXF (#212): each hole's outline is one turn, however the rounding
/// of its pieces' sweeps adds up, so it is written as a CIRCLE, and the DXF reads back, by both
/// readers, with every arc in it less than a turn.
#[test]
fn a_plate_with_a_grid_of_holes_exports_as_dxf() {
    for (nx, nz) in [(4, 3), (1, 1), (2, 2), (3, 3)] {
        let (mut s, sheet) = plate_with_a_grid_of_holes(nx, nz);
        let reply = s.execute(CMD, &json!({"sheet": ids::encode(sheet), "format": "dxf"}));
        let reply = reply.unwrap_or_else(|e| panic!("{nx} x {nz} holes: {e}"));
        let text = reply["dxf"].as_str().unwrap();
        let file = solidcraft_io::read_dxf_file(text).unwrap_or_else(|e| panic!("{nx} x {nz} holes: {e}"));
        // Every arc as written: an ARC's ends apart, a bulge at most a half turn (|bulge| <= 1); each
        // hole, a whole turn, a CIRCLE.
        let (mut round, mut circles) = (0, 0);
        for e in file.entities() {
            match e.geometry() {
                solidcraft_io::DxfShape::Circle { r, .. } => {
                    assert!((r - 2.0).abs() < 1e-9, "{nx} x {nz} holes: circle of {r}");
                    circles += 1;
                }
                solidcraft_io::DxfShape::Arc { a0, a1, .. } => {
                    let sweep = (a1 - a0).rem_euclid(360.0);
                    assert!(sweep.is_finite() && sweep > 0.0 && sweep < 360.0, "{nx} x {nz} holes: arc {a0}..{a1}");
                    round += 1;
                }
                solidcraft_io::DxfShape::BulgedPolyline { vertices, .. } => {
                    for v in vertices {
                        assert!(v.bulge.is_finite() && v.bulge.abs() <= 1.0, "{nx} x {nz} holes: bulge {}", v.bulge);
                        round += usize::from(v.bulge != 0.0);
                    }
                }
                _ => {}
            }
        }
        assert_eq!((circles, round), (nx * nz, 0), "{nx} x {nz} holes: circles and other round pieces");
        // The sketch reader's view of the same file: every arc's ends on its circle and apart.
        let read = solidcraft_io::read_dxf(text).unwrap_or_else(|e| panic!("{nx} x {nz} holes: {e}"));
        let mut holes = 0;
        for g in &read {
            match g {
                solidcraft_io::Geom2::Circle(_, r) => holes += usize::from((r - 2.0).abs() < 1e-6),
                solidcraft_io::Geom2::Arc { c, a, b } => {
                    assert!(a.dist(*b) > 1e-9 && (a.dist(*c) - b.dist(*c)).abs() < 1e-6, "{nx} x {nz} holes: {g:?}");
                }
                _ => {}
            }
        }
        assert_eq!(holes, nx * nz, "{nx} x {nz} holes: {read:?}");
    }
}

/// G2, the paper pseudo-language (#19884, plan §1.9): every word SolidCraft gives a drawing prints
/// through the drawing's language. In the test catalogs' pseudo-language
/// ([`crate::paper_words::PSEUDO`]) each built-in message and default name is its English between
/// `‹` and `›`, so a word on paper that isn't wrapped was printed some other way.
///
/// - It lays out every built-in template (part and assembly, A4 to A0), a sheet of every paper size
///   with each built-in title block, and on the assembly template's sheet, documenting the design, a
///   parts list, a revision table and its row, a view placed apart with its label, and a detail.
/// - It walks every text run of each sheet's scene and of the scene its exports read
///   ([`Scene::prepare`](solidcraft_geom::paper::Scene::prepare)). SVG, PDF, DXF and PNG each draw a
///   run as its glyphs' outlines, so the words in a file are those runs: each export of the
///   assembly's sheet is that walked scene's, byte for byte, with no text of its own (no SVG `<text>`,
///   no PDF text object, no DXF TEXT or MTEXT).
/// - The words of each object's runs must be wrapped, a number or symbol, or on one of the lists
///   below, each entry with its reason. Each list entry must be found, so a word that comes to print
///   in the drawing's language drops its entry, as a fix drops its line from
///   `tests/KNOWN_FAILING_TESTS`. Every built-in message that prints, and the design's default name,
///   must be found wrapped, so a word left off the sheet can't pass unseen.
///
/// What it misses: an object the fixture doesn't lay out (a dimension, a note, a balloon, a revision
/// tag, a sheet sketch or fill, a section's hatch, a hole callout, a press-in hardware callout or parts
/// list row, a flat pattern's bend note) needs its line here, as `i18n_painted_tests.rs` says for the
/// screen. The words of the last three are held to their language in tests of their own
/// (`a_callout_names_its_hardware_in_the_drawings_language`,
/// `hardware_rows_are_named_in_the_drawings_language`, `a_bend_note_is_in_the_drawings_language`).
#[test]
fn every_word_a_drawing_prints_comes_from_its_language() {
    use std::collections::{BTreeMap, BTreeSet};

    use solidcraft_doc::drawing::template;
    use solidcraft_geom::drawing_sheet::{PaperSize, SheetSize};
    use solidcraft_geom::paper::{Group, Item};
    use solidcraft_geom::table::BALLOONED;
    use solidcraft_io::paper::paper_pdf_pages_with;

    use crate::paper_words::{MESSAGES, PSEUDO, PSEUDO_CLOSE, PSEUDO_OPEN, UNTITLED};

    /// Allowed: what the fixture typed or its design names, printed as given.
    const TYPED: [&str; 5] = ["Plate", "Bolt", "First issue", "JS", "AB"];
    /// Allowed: the drawing's language as its Language cell writes it, an identifier.
    const LANGUAGE_CELL: &str = "QPS-PLOC";
    /// Allowed: unit symbols.
    const SYMBOLS: [&str; 3] = ["x", "mm", "kg"];

    /// The words between the pseudo-language's marks in `text`, and the rest of it, a space where
    /// each was. A mark with no partner stays in the rest. A word the fit rule clipped (its opening
    /// mark, then the start of exactly one message's English, then the ellipsis) is that message: the
    /// pseudo-language's marks make a word longer than any language's, so it can outgrow a narrow
    /// cell that the word itself fits.
    fn unwrapped(text: &str) -> (Vec<String>, String) {
        let ellipsis = crate::title_block_text::ELLIPSIS;
        let english = || MESSAGES.iter().map(|(_, english)| *english).chain([UNTITLED.0]);
        let (mut words, mut rest, mut from) = (Vec::new(), String::new(), text);
        while let Some((before, after)) = from.split_once(PSEUDO_OPEN) {
            let clipped = after.split_once(ellipsis).filter(|(kept, _)| !kept.contains(PSEUDO_CLOSE)).and_then(|(kept, next)| {
                let kept = one_line(kept);
                let mut starts = english().filter(|whole| !kept.is_empty() && whole.starts_with(kept.as_str()));
                match (starts.next(), starts.next()) {
                    (Some(whole), None) => Some((whole.to_string(), next)),
                    _ => None,
                }
            });
            let (word, next) = match clipped {
                Some(found) => found,
                None => match after.split_once(PSEUDO_CLOSE) {
                    Some((word, next)) => (one_line(word), next),
                    None => break,
                },
            };
            rest.push_str(before);
            rest.push(' ');
            words.push(word);
            from = next;
        }
        rest.push_str(from);
        (words, rest)
    }

    /// `text`'s words one space apart: the lines a value wraps to, joined.
    fn one_line(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// `text` (its words one space apart) without each whole-word `phrase` in it, and whether it had one.
    fn without(text: &str, phrase: &str) -> (String, bool) {
        let (mut padded, needle) = (format!(" {text} "), format!(" {phrase} "));
        let had = padded.contains(&needle);
        while padded.contains(&needle) {
            padded = padded.replace(&needle, " ");
        }
        (padded.trim().to_string(), had)
    }

    /// A word no language writes: a number, a date, a scale, a unit, or one capital letter (a zone's,
    /// a view's or a revision's).
    fn symbol(word: &str) -> bool {
        let letter = word.len() == 1 && word.bytes().all(|b| b.is_ascii_uppercase());
        !word.contains([PSEUDO_OPEN, PSEUDO_CLOSE]) && (!word.chars().any(char::is_alphabetic) || SYMBOLS.contains(&word) || letter)
    }

    // A clipped word counts only as the one message whose English it starts.
    let ellipsis = crate::title_block_text::ELLIPSIS;
    assert_eq!(unwrapped(&format!("{PSEUDO_OPEN}Departm{ellipsis}")).0, ["Department"]);
    for stray in [format!("{PSEUDO_OPEN}Qzx{ellipsis}"), format!("{PSEUDO_OPEN}{ellipsis}")] {
        assert!(unwrapped(&stray).0.is_empty(), "{stray} is no message's start");
    }

    crate::paper_words::install_test_catalogs();
    // Allowed: each paper size's name as its standard gives it, in the frame's lower left. A0 to A5 are
    // symbols; Letter, Legal, ANSI and Arch are proper names, left as they are unless a language names
    // them otherwise (plan §4, slice 6).
    let sizes: Vec<&str> = PaperSize::ALL.iter().map(|size| size.label()).collect();
    // Allowed: the pattern of the drawing's date format, beside the date's label: the same letters in every
    // language, as the format's list shows it.
    let pattern = solidcraft_geom::date::DateFormat::default().pattern().unwrap();
    // Still to translate: words SolidCraft gives a drawing that print in English whatever its language,
    // each a named follow-up of #19884 (review.md, "Slice 3 build (G2)"). None is left: a new one goes
    // here with its reason.
    let to_translate: [(&str, &str); 0] = [];
    let listed: Vec<&str> =
        to_translate.iter().map(|(phrase, _)| *phrase).chain(TYPED).chain(sizes.iter().copied()).chain([pattern, LANGUAGE_CELL]).collect();
    let (mut wrapped, mut found, mut stray) = (BTreeSet::new(), BTreeSet::new(), BTreeMap::new());
    let mut walk = |at: &str, groups: &[Group]| {
        for group in groups {
            let runs: Vec<&str> =
                group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.text.as_str()) } else { None }).collect();
            let (words, rest) = unwrapped(&runs.join(" "));
            wrapped.extend(words);
            let mut rest = one_line(&rest);
            for phrase in &listed {
                let (left, had) = without(&rest, phrase);
                if had {
                    found.insert(*phrase);
                }
                rest = left;
            }
            // The Language cell's code, clipped by the fit rule where its cell is too narrow for it (the
            // pseudo-language's long one, on every built-in block since its cells were narrowed).
            let clipped = |word: &str| {
                word.strip_suffix(crate::title_block_text::ELLIPSIS).is_some_and(|kept| !kept.is_empty() && LANGUAGE_CELL.starts_with(kept))
            };
            for word in rest.split_whitespace().filter(|word| !symbol(word)) {
                // Clipped, the code is still the Language cell's entry printing.
                if clipped(word) {
                    found.insert(LANGUAGE_CELL);
                    continue;
                }
                stray.entry(format!("{}: {word}", group.kind.layer())).or_insert_with(|| at.to_string());
            }
        }
    };

    // An assembly: a plate, and a bolt placed twice on it.
    let mut s = Session::default();
    for (name, size, corner) in [("Plate", [100, 50, 20], [0, 0, 0]), ("Bolt", [10, 10, 10], [45, 20, 20])] {
        run(&mut s, "component.create", json!({"name": name}));
        let [length, width, height] = size;
        run(
            &mut s,
            "solid.box",
            json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name, "operation": "new"}),
        );
        run(&mut s, "component.activate", json!({"component": "root"}));
        // One of the library's, in the Material cell and the parts list's MATERIAL.
        run(&mut s, "material.assign", json!({"bodies": [name], "material": "Steel"}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Bolt", "translate": [0, 20, 0]}));
    for name in template::BUILT_INS {
        run(&mut s, "drawing.close", json!({}));
        run(&mut s, "drawing.create", json!({"template": name, "name": name, "language": PSEUDO}));
    }
    let host = s.doc.drawings.iter().find(|d| d.name == template::default_for(true)).map(|d| d.id).unwrap();
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "drawing.open", json!({"drawing": ids::encode(host)}));
    let d = s.drawing("test").unwrap().clone();
    let (sheet, source) = (ids::encode(d.sheets[0].id), ids::encode(d.sources[0].id));
    run(&mut s, "drawing.sheet.set", json!({"sheet": sheet, "documents": {"source": source, "component": 0}}));
    run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}));
    run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "revision"}));
    run(&mut s, "drawing.revision.add", json!({"set": {"description": "First issue", "designer": "JS", "checker": "AB", "date": "2026-11-25"}}));
    let front = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "scale": "1:2", "position_mm": [150.0, 150.0]}))["view"].clone();
    run(&mut s, "drawing.view.projected", json!({"parent": front, "side": "above", "place": {"at": [150.0, 230.0]}}));
    let region = json!({"circle": {"centre": [0.0, 0.0], "radius": 5.0}});
    run(&mut s, "drawing.view.detail", json!({"parent": front, "boundary": region, "place": {"at": [300.0, 100.0]}}));
    for size in PaperSize::ALL {
        for block in ["built-in", "iso-7200", "compact"] {
            let paper = serde_json::to_value(SheetSize::Standard(size)).unwrap();
            run(&mut s, "drawing.sheet.add", json!({"size": paper, "orientation": "landscape", "title_block": block}));
        }
    }

    // The assembly's sheet as each export writes it: the scene walked, byte for byte, and no text of
    // the file's own.
    let d = s.drawing("test").unwrap().clone();
    let record = d.sheets[0].clone();
    let scene = crate::drawing_scene::build(&s, &d, record.id).unwrap().scene;
    let prepared = scene.prepare().unwrap();
    walk(&format!("{} / {} (exported)", d.name, record.name), prepared.groups());
    let svg = run(&mut s, CMD, json!({"sheet": sheet}))["svg"].as_str().unwrap().to_string();
    assert!(
        svg.as_bytes() == solidcraft_io::paper::paper_svg(&prepared, &NoPictures, DEFAULT_DPI).unwrap().0.as_slice(),
        "the SVG is the scene walked"
    );
    assert!(!svg.contains("<text"), "an SVG's words are its runs' outlines");
    let dxf = run(&mut s, CMD, json!({"sheet": sheet, "format": "dxf"}))["dxf"].as_str().unwrap().to_string();
    let group = record.line_group.unwrap_or(d.line_group);
    let wide = |object: u64| LineKind::Visible.width_mm(d.resolve_view(object).map_or(group, |view| view.line_group.value));
    assert!(dxf == solidcraft_io::paper::paper_dxf(&prepared, &wide).unwrap().0, "the DXF is the scene walked");
    let (entities, _) = dxf_entities(&dxf);
    let kinds: BTreeSet<&str> = entities.iter().map(|(kind, ..)| kind.as_str()).collect();
    assert!(["TEXT", "MTEXT", "HATCH"].iter().all(|kind| !kinds.contains(kind)), "a DXF's words are its runs' outlines: {kinds:?}");
    // Unstamped: a PDF is stamped with the design's metadata unless asked not to, which the scene doesn't hold.
    let pdf = exported(&mut s, json!({"sheet": sheet, "format": "pdf", "stamp": false}));
    let none: [&dyn Pictures; 1] = [&NoPictures];
    let options = PdfOptions { title: Some(d.name.clone()), ..PdfOptions::default() };
    let pictures = PdfPictures { pages: &none, dpi: &[DEFAULT_DPI] };
    assert!(
        pdf == paper_pdf_pages_with(std::slice::from_ref(&prepared), &options, solidcraft_io::paper::Lines::Black, Some(pictures)).unwrap().0,
        "the PDF is the scene walked"
    );
    // The PDF sets each run's words as real text (#20124): what a reader takes from it is the runs'
    // own words, walked above, and none of the file's own.
    let one = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let runs: BTreeSet<String> = prepared
        .groups()
        .iter()
        .flat_map(|group| &group.items)
        .filter_map(|item| if let Item::Text(run) = item { Some(one(&run.text)) } else { None })
        .collect();
    let read = pdf_text(&pdf);
    assert!(!read.is_empty(), "the PDF sets its runs as text");
    let own: Vec<&String> = read.iter().filter(|text| !runs.contains(&one(text))).collect();
    assert!(own.is_empty(), "a PDF's words are its runs' words: {own:?}");
    let png = exported(&mut s, json!({"sheet": sheet, "format": "png", "dpi": 25}));
    let mut drawn = Vec::new();
    paper_png(&prepared, PngOptions { dpi: 25.0, colour: PngColour::Grey }, &NoPictures, &mut drawn).unwrap();
    assert!(png == drawn, "the PNG is the scene walked");

    // Every sheet of every drawing, as its page draws it and as its exports read it.
    for d in s.doc.drawings.clone() {
        for record in &d.sheets {
            let at = format!("{} / {}", d.name, record.name);
            let scene = crate::drawing_scene::build(&s, &d, record.id).unwrap_or_else(|e| panic!("{at}: {e}")).scene;
            walk(&at, scene.groups.as_slice());
            walk(&format!("{at} (exported)"), scene.prepare().unwrap().groups());
        }
    }

    println!("G2: words still to translate, each a follow-up of #19884:");
    for (phrase, why) in &to_translate {
        println!("  {phrase:?}: {why}");
    }
    let lines: Vec<String> = stray.iter().map(|(word, at)| format!("  {word} (first on {at})")).collect();
    assert!(lines.is_empty(), "printed outside the drawing's language and on no list:\n{}", lines.join("\n"));
    let ballooned = format!("drawing.paper.heading.{BALLOONED}");
    // The design is never named, so its Title and Identification number cells print its default name.
    // Callouts, press-in hardware, bend notes and the ribbon's First Issue are on none of its sheets.
    let elsewhere = ["drawing.paper.bend.", "drawing.paper.callout.", "drawing.paper.hardware.", "revision."];
    let here = |id: &str| id != ballooned && !elsewhere.iter().any(|start| id.starts_with(start));
    let messages = MESSAGES.iter().filter(|(id, _)| here(id)).map(|(_, english)| *english);
    let printed: BTreeSet<String> = messages.chain([UNTITLED.0, "Steel"]).map(str::to_string).collect();
    assert_eq!(wrapped, printed, "every built-in word and default name a sheet prints, in the drawing's language");
    let unseen: Vec<&&str> = listed.iter().filter(|phrase| !found.contains(*phrase)).collect();
    assert!(unseen.is_empty(), "on a list but never printed, so its entry goes: {unseen:?}");
}

/// `file.verify_export` on `path`, against the design's own file.
fn verify_export(s: &mut Session, path: &str) -> Value {
    let reply = run(s, "file.verify_export", json!({"path": path}));
    let schema = output_schema_for::<crate::schema::export_stamp::VerifyExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    reply
}

/// A sheet drawn up to the paper scene's record limit (a big part's, with every dimension and note
/// that fits) still exports as a PDF. The provenance line, one more run of text, no longer fits
/// beside it, so the file is written without the line and says so; it was refused as a scene of
/// more than 100,000 records.
#[test]
fn a_pdf_of_a_sheet_drawn_to_the_record_limit_is_written_unstamped_not_refused() {
    use solidcraft_geom::paper::{Group, MAX_RECORDS, Scene};
    let (mut s, sheet, [front, _]) = front_and_top();
    let folder = Folder::new("drawing-export-full-sheet");
    run(&mut s, "file.save_as", json!({"path": folder.path("Plate.sc")}));
    let records = |s: &Session| {
        let scene = sheet_scene(s, sheet);
        let held: usize = scene.groups.iter().map(Group::records).sum();
        held + Scene::new(scene.size_mm, Vec::new()).font_records_beyond(&scene.fonts)
    };
    // Notes of the words "abcd", each as long as the room left allows, until little is left.
    for _ in 0..200 {
        let room = MAX_RECORDS - records(&s);
        if room <= 30 {
            break;
        }
        let words = (room / 12).clamp(1, 600);
        let content = "abcd ".repeat(words);
        run(&mut s, "drawing.note.add", json!({"anchor": {"view": ids::encode(front)}, "at": [0, -20], "content": content}));
        assert!(records(&s) <= MAX_RECORDS);
    }
    let left = MAX_RECORDS - records(&s);
    assert!(left <= 30, "the sheet is filled to {left} records short of the limit");

    let pdf = folder.path("Full.pdf");
    let reply = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "pdf", "path": pdf}));
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"), "{reply}");
    assert!(reply.get("stamp").is_none(), "{reply}");
    let note = reply["stamp_note"].as_str().unwrap_or_else(|| panic!("{reply}"));
    assert!(note.starts_with("not stamped: ") && note.contains("100000"), "{note}");
    // The same sheet as an SVG, which is stamped only when asked, is written whole.
    assert!(run(&mut s, CMD, json!({"sheet": ids::encode(sheet)}))["svg"].is_string());
}

/// The provenance line keeps clear of a sheet's tables as it does of its title block (#40404): a
/// revision table in its default place, the drawing border's bottom left corner, is where the line
/// starts, so the line moves above the table instead of printing through its last row.
#[test]
fn the_provenance_line_stands_above_a_revision_table_in_its_corner() {
    use solidcraft_geom::Aabb2;
    use solidcraft_geom::paper::{Item, ObjectKind};
    use solidcraft_kernel::api::Vec2;
    let (mut s, sheet, _) = front_and_top();
    run(&mut s, "drawing.revision.add", json!({"set": {"description": "First issue"}}));
    run(&mut s, "drawing.revision_table", json!({"sheet": ids::encode(sheet)}));
    let d = s.drawing("test").unwrap().clone();
    let mut drawn = vec![drawn_sheet(&mut s, &d, sheet).unwrap()];
    let table = drawn[0].objects.iter().find(|o| o.kind == ObjectKind::RevisionTable).map(|o| o.bounds_mm).expect("the revision table is drawn");
    let space = d.resolved_sheet(d.sheets.iter().find(|one| one.id == sheet).unwrap()).unwrap().drawing_space().unwrap();
    // The table stands in the corner the line starts from: without a check the two meet.
    assert!(table.min.x - space.min.x < 1e-6 && table.min.y - space.min.y < 1e-6, "{table:?} in {space:?}");

    let (_, line) = stamp_sheets(&s, &d, &[sheet], &mut drawn).unwrap();
    assert!(line.contains("Rev 1"), "{line}");
    let group = drawn[0].scene.groups.iter().find(|g| g.kind == ObjectKind::Provenance).expect("the line is drawn");
    let runs: Vec<_> = group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run) } else { None }).collect();
    assert!(!runs.is_empty(), "{group:?}");
    // The line's box: along each run's baseline, from a descender's depth to above its capitals.
    let along = runs
        .iter()
        .fold(Aabb2::EMPTY, |b, run| b.union(&Aabb2 { min: run.origin - Vec2::new(0.0, 0.6), max: run.origin + Vec2::new(run.reach(), 2.4) }));
    assert!(!along.overlaps(&table), "the line {along:?} runs into the revision table {table:?}");
    if let Some(block) = d.resolved_sheet(d.sheets.iter().find(|one| one.id == sheet).unwrap()).unwrap().title_block_outline().unwrap() {
        assert!(!along.overlaps(&block), "the line {along:?} runs into the title block {block:?}");
    }
    assert!(along.max.y <= space.max.y, "the line {along:?} stays inside the drawing space {space:?}");

    // A table as tall as the sheet leaves no room above it: the line stays in its corner, on the
    // paper, and the export says it is stamped (the review on #40461).
    let table_id = s.drawing("test").unwrap().tables[0].id;
    run(&mut s, "drawing.table.edit", json!({"table": ids::encode(table_id), "set": {"row_height_mm": 1000.0}}));
    let d = s.drawing("test").unwrap().clone();
    let mut drawn = vec![drawn_sheet(&mut s, &d, sheet).unwrap()];
    let table = drawn[0].objects.iter().find(|o| o.kind == ObjectKind::RevisionTable).map(|o| o.bounds_mm).expect("the revision table is drawn");
    assert!(table.max.y > space.max.y, "the table {table:?} runs past the drawing space {space:?}");
    stamp_sheets(&s, &d, &[sheet], &mut drawn).unwrap();
    let group = drawn[0].scene.groups.iter().find(|g| g.kind == ObjectKind::Provenance).expect("the line is drawn");
    let origins: Vec<Vec2> = group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.origin) } else { None }).collect();
    assert!(!origins.is_empty(), "{group:?}");
    for origin in origins {
        assert!(space.contains(origin) && origin.y < space.min.y + 3.0, "the line at {origin:?} stays in the corner of {space:?}");
    }
}

/// The provenance stamp (owner request 2026-12-04): a drawing PDF is stamped unless asked not to,
/// an SVG or PNG when asked, never a DXF. The stamp names the saved design's content, the drawing's
/// revision and no signer (the design is unsigned); the PDF carries it as XMP and Info entries on a
/// layer of its own, the SVG in its metadata, and `file.verify_export` finds it matching the design
/// file until the design changes and is saved, when it says changed and which revision is newest.
#[test]
fn a_stamped_export_verifies_against_its_design_until_the_design_changes() {
    let (mut s, sheet, _) = front_and_top();
    let id = ids::encode(sheet);
    run(&mut s, "drawing.revision.add", json!({"set": {"description": "First issue"}}));
    let folder = Folder::new("drawing-export-stamp");
    let design = folder.path("Plate.sc");
    run(&mut s, "file.save_as", json!({"path": design}));
    let saved = solidcraft_io::design_content_sha256(&std::fs::read(&design).unwrap()).unwrap();

    let pdf = folder.path("Plate.pdf");
    let reply = run(&mut s, CMD, json!({"sheet": id, "format": "pdf", "path": pdf}));
    let schema = output_schema_for::<ExportResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let stamp = &reply["stamp"];
    assert_eq!(stamp["design_hash"], json!(saved), "the saved file's content: {reply}");
    assert_eq!((stamp["revision"].as_str(), stamp.get("signer"), stamp.get("provenance_head")), (Some("1"), None, None), "{stamp}");
    let name = s.doc.name.clone();
    assert_eq!(stamp["line"], json!(format!("{name} | Rev 1 | ID {} | Unsigned", &saved[..12])));
    let bytes = std::fs::read(&pdf).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains(&format!("<sc:design-hash>{saved}</sc:design-hash>")) && text.contains("/SolidCraftDesignHash"), "XMP and Info");
    assert!(text.contains("(PROVENANCE)") && text.contains("/Metadata "), "the line on a layer of its own, the packet in the catalog");
    let checked = verify_export(&mut s, &pdf);
    assert_eq!((checked["kind"].as_str(), checked["status"].as_str()), (Some("pdf"), Some("match")), "{checked}");
    assert_eq!((checked["signature"]["status"].as_str(), &checked["signature"]["covers_export"]), (Some("unsigned"), &json!(false)));
    assert_eq!((&checked["revision_in_design"], &checked["newest_revision"]), (&json!(true), &json!("1")), "{checked}");

    // Turned off: the PDF carries nothing to check.
    let plain = folder.path("Plain.pdf");
    let reply = run(&mut s, CMD, json!({"sheet": id, "format": "pdf", "path": plain, "stamp": false}));
    assert!(reply.get("stamp").is_none(), "{reply}");
    assert!(!String::from_utf8_lossy(&std::fs::read(&plain).unwrap()).contains("PROVENANCE"));
    assert_eq!(verify_export(&mut s, &plain)["status"], "not_stamped");

    // An SVG is stamped only when asked; its metadata reads back.
    let unstamped = run(&mut s, CMD, json!({"sheet": id}));
    assert!(unstamped.get("stamp").is_none() && !unstamped["svg"].as_str().unwrap().contains("<metadata>"));
    let svg = folder.path("Plate.svg");
    run(&mut s, CMD, json!({"sheet": id, "path": svg, "stamp": true}));
    assert!(std::fs::read_to_string(&svg).unwrap().contains("data-kind=\"provenance\""), "the line drawn");
    assert_eq!(verify_export(&mut s, &svg)["status"], "match");
    // A PNG shows the line only; a DXF holds lines and refuses it.
    let (png, bare) = (folder.path("Plate.png"), folder.path("Bare.png"));
    assert!(run(&mut s, CMD, json!({"sheet": id, "format": "png", "path": png, "stamp": true})).get("stamp").is_some());
    run(&mut s, CMD, json!({"sheet": id, "format": "png", "path": bare}));
    assert_ne!(std::fs::read(&png).unwrap(), std::fs::read(&bare).unwrap(), "the line is drawn");
    assert!(refused(&mut s, json!({"sheet": id, "format": "dxf", "stamp": true})).contains("`stamp` is for pdf, svg and png"));

    // The design changes and is saved: the export no longer matches, and says which revision it
    // showed and which is newest.
    run(&mut s, "drawing.revision.add", json!({"set": {"description": "Second issue"}}));
    run(&mut s, "file.save", json!({}));
    let checked = verify_export(&mut s, &pdf);
    assert_eq!(checked["status"], "changed", "{checked}");
    assert_ne!(checked["design_hash"], json!(saved));
    assert_eq!(
        (&checked["stamp"]["revision"], &checked["revision_in_design"], &checked["newest_revision"]),
        (&json!("1"), &json!(true), &json!("2"))
    );
    // Unsaved changes: the stamp names what saving would write, so it matches once saved.
    run(&mut s, "drawing.revision.add", json!({"set": {"description": "Third issue"}}));
    let pending = folder.path("Pending.pdf");
    run(&mut s, CMD, json!({"sheet": id, "format": "pdf", "path": pending}));
    assert_eq!(verify_export(&mut s, &pending)["status"], "changed", "not saved yet");
    run(&mut s, "file.save", json!({}));
    assert_eq!(verify_export(&mut s, &pending)["status"], "match", "saved: the same content");
}

/// A signed design's export names its signer, and the check finds the signed save that covers it
/// even after the design is changed and saved again without a key. A STEP file is stamped only when
/// asked: its default bytes are as before.
#[test]
fn a_signed_designs_export_names_the_signed_save_it_came_from() {
    let (mut s, sheet, _) = front_and_top();
    let folder = Folder::new("drawing-export-signed");
    let design = folder.path("Signed.sc");
    run(&mut s, "file.save_as", json!({"path": design}));
    let signed = solidcraft_io::export_stamp::signed_container_for_tests(&s.design_saved(Some(design.as_str())), 9, &Default::default()).unwrap();
    std::fs::write(&design, &signed).unwrap();
    s.disk = solidcraft_io::design_lock::stamp(&design);
    s.provenance_chain = solidcraft_io::read_design_provenance_chain(&signed);
    assert!(!s.is_dirty());

    let pdf = folder.path("Signed.pdf");
    let stamp = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "pdf", "path": pdf}))["stamp"].clone();
    let signer = stamp["signer"].as_str().unwrap_or_else(|| panic!("signed: {stamp}")).to_owned();
    // The line names the key by the last 8 hex digits of its fingerprint; the full id and
    // fingerprint are in the metadata only.
    let fingerprint = stamp["signer_fingerprint"].as_str().unwrap().to_owned();
    let key = fingerprint[fingerprint.len() - 8..].to_ascii_uppercase();
    assert!(stamp["line"].as_str().unwrap().ends_with(&format!("| Signed: key {key}")), "{stamp}");
    assert!(!stamp["line"].as_str().unwrap().contains(&fingerprint), "{stamp}");
    assert_eq!(stamp["provenance_head"].as_str().map(str::len), Some(64));
    assert!(stamp["signer_fingerprint"].is_string() && String::from_utf8_lossy(&std::fs::read(&pdf).unwrap()).contains("<sc:signer-fingerprint>"));
    let checked = verify_export(&mut s, &pdf);
    assert_eq!((checked["status"].as_str(), checked["signature"]["status"].as_str()), (Some("match"), Some("valid")), "{checked}");
    assert_eq!(
        (&checked["signature"]["covers_export"], &checked["signature"]["record"], &checked["provenance_head_matches"]),
        (&json!(true), &json!(0), &json!(true))
    );

    // STEP: unstamped by default, byte for byte as with `stamp: false`; stamped when asked.
    let (step, stamped) = (folder.path("Signed.step"), folder.path("Stamped.step"));
    run(&mut s, "file.export", json!({"path": step}));
    let default = std::fs::read(&step).unwrap();
    run(&mut s, "file.export", json!({"path": step, "stamp": false}));
    assert_eq!(std::fs::read(&step).unwrap(), default, "the header names the file, so the same path");
    assert!(!std::fs::read_to_string(&step).unwrap().contains("solidcraft:"));
    let reply = run(&mut s, "file.export", json!({"path": stamped, "stamp": true}));
    assert_eq!(reply["stamp"]["design_hash"], stamp["design_hash"], "{reply}");
    assert!(std::fs::read_to_string(&stamped).unwrap().contains(&format!("'solidcraft:design-hash={}'", stamp["design_hash"].as_str().unwrap())));
    let step_checked = verify_export(&mut s, &stamped);
    assert_eq!((step_checked["kind"].as_str(), step_checked["status"].as_str()), (Some("step"), Some("match")), "{step_checked}");
    assert_eq!(verify_export(&mut s, &step)["status"], "not_stamped");
    assert!(s.execute("file.export", &json!({"path": folder.path("x.stl"), "stamp": true})).unwrap_err().to_string().contains("`stamp` is for STEP"));
    let via_step = folder.path("Via.step");
    assert!(run(&mut s, "file.export_step", json!({"path": via_step, "stamp": true})).get("stamp").is_some());

    // Changed and saved without a key: no longer the file's content, but the signed save it came
    // from still covers it.
    run(&mut s, "drawing.revision.add", json!({"set": {}}));
    run(&mut s, "file.save", json!({}));
    let checked = verify_export(&mut s, &pdf);
    assert_eq!((checked["status"].as_str(), checked["signature"]["status"].as_str()), (Some("changed"), Some("not_covered")), "{checked}");
    assert_eq!((&checked["signature"]["covers_export"], &checked["signature"]["signer"]), (&json!(true), &json!(signer)));
    // An export now names the chain but no signer: this content was saved without a key.
    let later = folder.path("Later.pdf");
    let stamp = run(&mut s, CMD, json!({"sheet": ids::encode(sheet), "format": "pdf", "path": later}))["stamp"].clone();
    assert!(stamp.get("signer").is_none() && stamp["line"].as_str().unwrap().ends_with("| Not signed"), "{stamp}");
}

/// The sheet's SVG for a box with the views `place` makes, without the object ids each group names
/// (a PDF doesn't hold them).
fn svg_without_ids(place: impl FnOnce(&mut Session, &str)) -> String {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 50, "width": 30, "height": 16, "corner": [-25, -15, 0]}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    place(&mut s, &sheet);
    let svg = run(&mut s, CMD, json!({"sheet": sheet}))["svg"].as_str().unwrap().to_string();
    assert_eq!(svg.matches("data-kind=\"view\"").count(), 2, "both views draw");
    let mut parts = svg.split("data-object=\"");
    let start = parts.next().unwrap_or_default().to_string();
    parts.fold(start, |all, part| all + part.split_once('"').map_or(part, |(_, rest)| rest))
}

/// #30857: view ids are random, so the order they sort in must not show in the file.
#[test]
fn the_same_drawing_made_again_exports_the_same_bytes() {
    let export = || {
        svg_without_ids(|s, sheet| {
            let top = run(s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 180]}));
            let line = json!({"kind": "full", "points": [[-30, 0], [30, 0]], "arrows": "right"});
            run(s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [150, 80]}}));
        })
    };
    let first = export();
    // Each build sorts its two views either way round: twelve all agreeing by chance is 1 in 2048.
    for _ in 0..11 {
        assert_eq!(export(), first);
    }
}

/// The same holds for all that is drawn on the views and the sheet: marks, dimensions, labels, notes
/// and tables have random ids too.
#[test]
fn a_dimensioned_drawing_made_again_exports_the_same_bytes() {
    let export = || {
        svg_without_ids(|s, sheet| {
            for x in [-15, 0, 15] {
                run(s, "solid.cylinder", json!({"diameter": 5, "height": 24, "base": [x, 4, -4], "operation": "cut"}));
            }
            let top = run(s, "drawing.view.base", json!({"sheet": sheet, "view": "top", "scale": "1:1", "position_mm": [150, 180]}));
            let line = json!({"kind": "full", "points": [[-30, 4], [30, 4]], "arrows": "right"});
            run(s, "drawing.view.section", json!({"parent": top["view"], "line": line, "place": {"at": [150, 80]}}));
            run(s, "drawing.auto_center_mark.set", json!({"view": top["view"], "enabled": true}));
            run(s, "drawing.dimension.from_model", json!({"view": top["view"]}));
            // The last two fill one box: only what they say tells them apart.
            for (at, content) in [([60, 60], "ONE"), ([90, 60], "TWO"), ([60, 50], "88"), ([60, 50], "00")] {
                run(s, "drawing.note.add", json!({"anchor": {"sheet": sheet}, "at": at, "content": content}));
            }
            for kind in ["parts_list", "revision"] {
                run(s, "drawing.table.add", json!({"sheet": sheet, "kind": kind}));
            }
        })
    };
    let first = export();
    for kind in ["dimension", "centre_mark", "note", "parts_list", "revision_table"] {
        assert!(first.contains(&format!("data-kind=\"{kind}\"")), "the sheet has a {kind}");
    }
    for _ in 0..3 {
        assert_eq!(export(), first);
    }
}

/// Two views with one centre have no position to tell them apart by: what they drew does.
#[test]
fn views_sharing_a_centre_export_the_same_bytes_too() {
    let export = || {
        svg_without_ids(|s, sheet| {
            for view in ["top", "front"] {
                run(s, "drawing.view.base", json!({"sheet": sheet, "view": view, "scale": "1:1", "position_mm": [150, 100]}));
            }
        })
    };
    let first = export();
    for _ in 0..11 {
        assert_eq!(export(), first);
    }
}

/// Measure through the last provider update, including text. These are engine timings in new
/// sessions in one process. They exclude window presentation and have no machine-specific limit.
#[test]
#[ignore = "prints drawing timings on the assembly used for the paper checks"]
fn assembly_sheet_timings() {
    use crate::drawing_scene::{Status, tests::settled};
    use std::time::Instant;

    for trial in 1..=5 {
        let (mut s, _, first, _) = holed_pair();
        let report = |name: &str, start: Instant| {
            println!("assembly {trial} {name} {:.3} ms", start.elapsed().as_secs_f64() * 1000.0);
        };
        let complete = |s: &mut Session| {
            let drawing = s.drawing("test").unwrap();
            let (sheet, count) = (drawing.sheets[0].id, drawing.views.len());
            let shown = settled(s, sheet);
            assert!(shown.stale.is_empty() && shown.stale_dimensions.is_empty());
            assert_eq!(shown.views.len(), count);
            assert!(shown.views.iter().all(|v| v.status == Status::Drawn));
            assert!(shown.dimensions.iter().all(|d| d.drawn));
        };
        let (sheet, dimension) = assembly_sheet(&mut s, first, |s, name, params| {
            let start = Instant::now();
            let reply = run(s, name, params);
            complete(s);
            report(name, start);
            reply
        });
        let drawing = ids::encode(s.drawing("test").unwrap().id);
        let folder = Folder::new(&format!("drawing-timings-{trial}"));
        let path = folder.path("assembly.sc");
        run(&mut s, "file.save", json!({"path": path}));
        let mut opened = Session::default();
        let start = Instant::now();
        run(&mut opened, "doc.open", json!({"path": path}));
        run(&mut opened, "drawing.open", json!({"drawing": drawing}));
        complete(&mut opened);
        report("reopen", start);
        let inspect = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": dimension}));
        let before = inspect(&mut opened);
        let start = Instant::now();
        in_the_model(&mut opened, "occurrence.move", json!({"occurrence": first, "translate": [5, 0, 0], "capture": true, "move_grounded": true}));
        complete(&mut opened);
        let after = inspect(&mut opened);
        report("move and track dimension", start);
        assert_eq!(after["exact"], true);
        assert!((after["value"].as_f64().unwrap() - 100.0).abs() < 1e-6);
        assert_ne!(before["layout"]["extension_lines"], after["layout"]["extension_lines"]);
        for format in ["pdf", "dxf"] {
            let mut params = json!({"sheet": sheet, "format": format});
            let path = folder.path(&format!("assembly.{format}"));
            params["path"] = json!(path);
            let start = Instant::now();
            run(&mut opened, CMD, params);
            report(format, start);
            assert!(std::fs::metadata(path).unwrap().len() > 0);
        }
    }
}
