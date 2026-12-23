//! A title block's text on a sheet (#4890 B3): the built-in block on a new drawing, its values
//! typed over its cells so each test knows its text. Places come from the cell text rule
//! (`geom::cell`), widths from `paper_lines`, which measures what the runs are set from.

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::paper::text::TextRun;
use solidcraft_geom::paper::{Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_geom::title_block::CellLayout;
use solidcraft_sketch::paper_lines;

use super::*;
use crate::Session;
use crate::drawing_scene::{build, extract, step};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap()
}

/// A block 100 x 50 x 20 mm and a new drawing of it, its one sheet with the built-in title block:
/// the session and the sheet's id.
fn drawing() -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "drawing.create", json!({}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet)
}

/// `cells` typed over the sheet's cells.
fn typed(s: &mut Session, cells: Value) {
    run(s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": cells}));
}

/// The runs of the sheet's title block group, in order, built at once.
fn runs(s: &Session, sheet: u64) -> Vec<TextRun> {
    let d = s.drawing("test").unwrap().clone();
    let scene = build(s, &d, sheet).unwrap().scene;
    let block = scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap();
    block.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run.clone()) } else { None }).collect()
}

/// Cell `name` of the sheet's block, placed on the sheet.
fn placed(s: &Session, name: &str) -> CellLayout {
    let d = s.drawing("test").unwrap();
    let sheet = &d.sheets[0];
    let layout = sheet.title_block_layout().unwrap().unwrap();
    sheet.title_block.as_ref().unwrap().cells.iter().zip(layout.cells).find(|(cell, _)| cell.name == name).unwrap().1
}

/// The run whose text is `text`.
fn find<'a>(runs: &'a [TextRun], text: &str) -> &'a TextRun {
    runs.iter().find(|r| r.text == text).unwrap_or_else(|| panic!("no run `{text}` in {:?}", runs.iter().map(|r| &r.text).collect::<Vec<_>>()))
}

fn width(text: &str, cap_mm: f64) -> f64 {
    paper_lines(text, None, "", cap_mm, None, &TextStyle::default()).unwrap().lines[0].1
}

/// What `drawing.inspect` lists of the sheet's cells.
fn cells(s: &mut Session) -> Vec<Value> {
    let inspected = run(s, "drawing.inspect", json!({}));
    inspected["sheets"][0]["title_block_cells"].as_array().unwrap().clone()
}

/// What `drawing.inspect` notes of cell `name`.
fn notes(s: &mut Session, name: &str) -> Value {
    cells(s).into_iter().find(|c| c["name"] == name).unwrap()["notes"].clone()
}

fn near(a: Vec2, b: Vec2) {
    assert!(a.dist(b) < 1e-9, "{a:?} != {b:?}");
}

/// Each label sits at its place, one line; a left-aligned value of one line starts at its box's
/// left side, centred top to bottom; a centred value is centred across its box. The block's lines
/// come first, as the layout draws them, and every run is in the drawing font, which the scene holds.
#[test]
fn labels_and_values_sit_by_the_cell_text_rule() {
    let (mut s, sheet) = drawing();
    typed(&mut s, json!({"title": "Bracket"}));
    let drawn = runs(&s, sheet);
    let title = placed(&s, "title");
    near(find(&drawn, "Title").origin, title.label_at.unwrap());
    let b = title.value_box;
    near(find(&drawn, "Bracket").origin, Vec2::new(b.min.x, b.center().y - 2.5));
    let sheet_cell = placed(&s, "sheet");
    let one_of_one = find(&drawn, "1/1");
    near(
        one_of_one.origin + Vec2::new(width("1/1", 3.5) / 2.0, 0.0),
        Vec2::new(sheet_cell.value_box.center().x, sheet_cell.value_box.center().y - 1.75),
    );
    assert!(drawn.iter().all(|r| r.font == drawn[0].font && r.angle == 0.0 && !r.rtl));
    // Each label, and each value's lines in its box, which read as its text: the general tolerances'
    // note breaks between words. The projection symbol's cell has a label and no text, and a field
    // with no value shows nothing.
    let mut values = 0;
    for cell in cells(&mut s).into_iter().filter(|c| c["text"] != "") {
        let value_box = placed(&s, cell["name"].as_str().unwrap()).value_box;
        let lines: Vec<&str> = drawn.iter().filter(|r| value_box.contains(r.origin)).map(|r| r.text.as_str()).collect();
        assert_eq!(lines.join(" "), cell["text"], "{}", cell["name"]);
        values += lines.len();
    }
    assert_eq!(drawn.len(), 19 + values, "{:?}", drawn.iter().map(|r| &r.text).collect::<Vec<_>>());
    let d = s.drawing("test").unwrap().clone();
    let scene = build(&s, &d, sheet).unwrap().scene;
    let group = scene.groups.last().unwrap();
    let record = &d.sheets[0];
    let lines = solidcraft_doc::drawing::projection_symbol::title_block_paper_in_line_group(
        &record.title_block_layout().unwrap().unwrap(),
        sheet,
        d.projection,
        Some(d.line_group),
    );
    assert_eq!(group.items[..lines.items.len()], lines.items[..]);
    assert!(group.items[lines.items.len()..].iter().all(|item| matches!(item, Item::Text(_))));
    // The drawing names no font: all of it in the built-in one, listed once.
    assert_eq!(scene.fonts.iter().map(|f| (f.id, f.postscript_name.as_str())).collect::<Vec<_>>(), [(drawn[0].font, "LiberationSans")]);
}

/// A field with no value shows nothing; text typed over a cell takes its place.
#[test]
fn text_typed_over_a_cell_replaces_its_value_and_a_field_with_none_shows_nothing() {
    let (mut s, sheet) = drawing();
    // A new drawing's sheet documents the design (#19009), so its number would show the design's
    // name: the sheet documents nothing here, so the field has no value.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": null}));
    let number = placed(&s, "identification_number").value_box;
    // The runs in the cell's value box: its value.
    let shown = |s: &Session| -> Vec<(String, Vec2)> {
        runs(s, sheet).into_iter().filter(|r| number.contains(r.origin)).map(|r| (r.text, r.origin)).collect()
    };
    let at = Vec2::new(number.min.x, number.center().y - 2.5);
    assert_eq!(shown(&s), []);
    typed(&mut s, json!({"identification_number": "DRW-7"}));
    assert_eq!(shown(&s), [("DRW-7".to_string(), at)]);
}

/// The built-in block's Material and Finish cells read the part's own properties with no text typed
/// over them: a part's, and a single-part design's own (a design has no component to hold them); text
/// typed over a cell still wins, and a part with only a free `finish` property shows that.
#[test]
fn the_material_and_finish_cells_read_the_part_and_a_single_part_designs_own() {
    let text = |s: &mut Session, name: &str| cells(s).into_iter().find(|c| c["name"] == name).unwrap()["text"].clone();
    let document = |s: &mut Session, component: u64| {
        let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
        run(s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": component}}));
    };
    // A single-part design.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    run(&mut s, "document.metadata.set", json!({"values": {"material": "5052-H32, 0.090 in", "finish": "Powder coat, RAL 9005, matt"}}));
    run(&mut s, "drawing.create", json!({}));
    document(&mut s, 0);
    assert_eq!(text(&mut s, "material"), json!("5052-H32, 0.090 in"));
    assert_eq!(text(&mut s, "finish"), json!("Powder coat, RAL 9005, matt"));
    typed(&mut s, json!({"finish": "See note 3"}));
    assert_eq!((text(&mut s, "finish"), text(&mut s, "material")), (json!("See note 3"), json!("5052-H32, 0.090 in")), "an override wins");
    // A part of an assembly: its finish property, and the free property when it has none.
    let mut s = Session::default();
    for (name, extra) in [
        ("Plate", json!({"finish": "Passiv\u{e9}, #4 brushed", "material": "304, 2 mm"})),
        ("Cover", json!({"properties": {"finish": "Zinc plate"}})),
    ] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mut p = json!({"component": name});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "component.metadata.set", p);
    }
    run(&mut s, "drawing.create", json!({}));
    let id = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).unwrap().id;
    let (plate, cover) = (id(&s, "Plate"), id(&s, "Cover"));
    document(&mut s, plate);
    assert_eq!((text(&mut s, "finish"), text(&mut s, "material")), (json!("Passiv\u{e9}, #4 brushed"), json!("304, 2 mm")));
    document(&mut s, cover);
    assert_eq!(text(&mut s, "finish"), json!("Zinc plate"), "the free property still shows");
}

/// A cell that shows a logo shows it in place of its value: its label stays, nothing typed over the
/// cell or read by its field is drawn over the picture, and `drawing.inspect` lists no text for it.
/// The typed text is kept, not drawn: with the logo taken off, it shows again.
#[test]
fn a_logo_cell_keeps_its_label_and_draws_no_value() {
    let (mut s, sheet) = drawing();
    typed(&mut s, json!({"legal_owner": "Acme Ltd"}));
    let texts = |s: &Session| runs(s, sheet).into_iter().map(|r| r.text).collect::<Vec<_>>();
    assert!(texts(&s).iter().any(|t| t == "Acme Ltd") && texts(&s).iter().any(|t| t == "Legal owner"));
    let dir = std::env::temp_dir().join(format!("solidcraft-title-block-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("logo.png");
    std::fs::write(&file, crate::drawing_pictures::tests::png(320, 80)).unwrap();
    run(&mut s, "drawing.title_block.logo", json!({"cell": "legal_owner", "file": file.to_string_lossy()}));
    std::fs::remove_dir_all(&dir).unwrap();
    let shown = texts(&s);
    assert!(!shown.iter().any(|t| t == "Acme Ltd") && shown.iter().any(|t| t == "Legal owner"), "{shown:?}");
    assert!(!cells(&mut s).iter().any(|cell| cell["name"] == "legal_owner"));
    // The picture is in the block's group, under its lines.
    let d = s.drawing("test").unwrap().clone();
    let block = build(&s, &d, sheet).unwrap().scene.groups.into_iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap();
    assert!(matches!(block.items.first(), Some(Item::Picture(_))), "{:?}", block.items.first());
    run(&mut s, "drawing.title_block.logo", json!({"cell": "legal_owner", "file": null}));
    assert!(texts(&s).iter().any(|t| t == "Acme Ltd"), "{:?}", texts(&s));
    assert!(cells(&mut s).iter().any(|cell| cell["name"] == "legal_owner" && cell["text"] == "Acme Ltd"));
}

/// A value that wraps breaks between words to its box's width, its lines running down a pitch apart
/// from the box's top: a part's tolerances note on a new drawing. A line break always breaks. What
/// doesn't fit is shown whole, and `drawing.inspect` notes it: too many characters, too many lines,
/// a word or line too wide.
#[test]
fn a_wrapped_value_breaks_to_its_box_and_what_doesnt_fit_is_noted() {
    let (mut s, sheet) = drawing();
    let tolerances = placed(&s, "general_tolerances").value_box;
    let note = cells(&mut s).into_iter().find(|c| c["name"] == "general_tolerances").unwrap()["text"].as_str().unwrap().to_string();
    let wrapped = paper_lines(&note, None, "", 2.5, Some(tolerances.size().x), &TextStyle::default()).unwrap();
    assert!(wrapped.lines.len() > 1, "{wrapped:?}");
    let drawn = runs(&s, sheet);
    for (row, (line, w)) in wrapped.lines.iter().enumerate() {
        near(find(&drawn, line).origin, Vec2::new(tolerances.min.x, tolerances.max.y - 2.5 - row as f64 * wrapped.pitch));
        assert!(*w <= tolerances.size().x);
    }
    assert_eq!(notes(&mut s, "general_tolerances"), Value::Null);
    typed(
        &mut s,
        json!({
            "legal_owner": "One\nTwo\nThree\nFour",
            "title": "i".repeat(26),
            "identification_number": "W".repeat(20),
            "general_tolerances": "Supercalifragilistic".repeat(4),
        }),
    );
    assert_eq!(notes(&mut s, "legal_owner"), json!([{"fit": "height"}]));
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "chars", "count": 26, "max": 25}]));
    // A word too wide even at the least size (2.5 mm) is clipped, never set smaller (#25953).
    assert_eq!(notes(&mut s, "identification_number"), json!([{"fit": "chars", "count": 20, "max": 16}, {"fit": "width"}, {"fit": "clipped"}]));
    assert_eq!(notes(&mut s, "general_tolerances"), json!([{"fit": "width"}, {"fit": "clipped"}]));
    // Shown whole all the same.
    let drawn = runs(&s, sheet);
    for text in ["One", "Four", &"i".repeat(26)] {
        find(&drawn, text);
    }
}

/// A value with a character no font has is left off the sheet, which is drawn all the same, and
/// `drawing.inspect` says why; a right-to-left one is set as such. The character is U+FFFF, a
/// noncharacter no font maps: an installed icon font may fill the private-use area, and Unifont draws
/// even the noncharacters U+FDD0 to U+FDEF (#26297).
#[test]
fn a_value_the_font_cant_set_is_left_off_and_noted() {
    let (mut s, sheet) = drawing();
    typed(&mut s, json!({"title": "A \u{FFFF}", "material": "פלדה 12"}));
    let drawn = runs(&s, sheet);
    find(&drawn, "Title");
    assert!(drawn.iter().all(|r| !r.text.contains('\u{FFFF}')));
    assert!(drawn.iter().any(|r| r.rtl && r.text.contains("פלדה")));
    let refused = notes(&mut s, "title");
    assert!(refused[0]["refused"].as_str().unwrap().contains("has no glyph for"), "{refused}");
    assert_eq!(notes(&mut s, "material"), Value::Null);
}

/// The sheet page follows a change of the design it documents at once (its name, in the title
/// cell), and draws no view again for it.
#[test]
fn the_sheet_page_follows_the_documented_designs_name() {
    let (mut s, sheet) = drawing();
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": 0}}));
    extract(&mut s, sheet).unwrap();
    while step(&mut s) {}
    let before = extract(&mut s, sheet).unwrap();
    // Model commands wait for the drawing to close, so the design is changed as they would: the
    // scene keys on the design itself, whatever changes it.
    s.doc_mut().name = "Plate".into();
    let after = extract(&mut s, sheet).unwrap();
    assert!(after.generation > before.generation && after.stale.is_empty());
    let block = after.scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap();
    assert!(block.items.iter().any(|item| matches!(item, Item::Text(run) if run.text == "Plate")));
}

/// A value in a script the drawing's font lacks: the window's sheet leaves it to the search's thread
/// and `step` keeps asking, until it is the sheet an export draws, whichever fonts this computer has.
/// A second one comes while the first's font is on the sheet: no new face, and it still comes. The
/// drawing's language chooses among the fonts for Han, as it does for an export, and
/// `drawing.inspect` names the font that set it.
#[test]
fn a_value_in_another_script_ends_as_an_export_draws_it() {
    let (mut s, sheet) = drawing();
    let settled = |s: &mut Session| {
        let started = std::time::Instant::now();
        let mut answer = extract(s, sheet).unwrap();
        while step(s) || answer.waiting_for_fonts {
            assert!(started.elapsed().as_secs() < 120, "the search for fonts never answered");
            std::thread::sleep(std::time::Duration::from_millis(10));
            answer = extract(s, sheet).unwrap();
        }
        let window = extract(s, sheet).unwrap();
        let d = s.drawing("test").unwrap().clone();
        assert_eq!(serde_json::to_string(&*window.scene).unwrap(), serde_json::to_string(&build(s, &d, sheet).unwrap().scene).unwrap());
    };
    // Characters asked for nowhere else, so the search hasn't answered yet.
    typed(&mut s, json!({"title": "\u{9f8d}"}));
    assert!(extract(&mut s, sheet).unwrap().waiting_for_fonts, "the window's sheet leaves it to the search");
    settled(&mut s);
    typed(&mut s, json!({"title": "\u{9f8d}", "material": "\u{9f9c}"}));
    assert!(extract(&mut s, sheet).unwrap().waiting_for_fonts, "the window's sheet leaves it to the search");
    settled(&mut s);
    let refused = notes(&mut s, "title");
    assert_eq!(notes(&mut s, "material").is_null(), refused.is_null(), "the same font has both, or none has");
    let fallbacks = run(&mut s, "drawing.inspect", json!({}));
    assert_eq!(fallbacks["font_fallbacks"].as_array().unwrap().is_empty(), !refused.is_null(), "{fallbacks}");
    for language in ["ja", "zh-CN"] {
        run(&mut s, "drawing.set", json!({"language": language}));
        settled(&mut s);
        let plain = TextStyle::default();
        if let Ok(Some((own, _))) = solidcraft_sketch::paper_text("\u{9f8d}", None, language, Vec2::ZERO, 3.5, 0.0, &plain) {
            assert_eq!(find(&runs(&s, sheet), "\u{9f8d}").font, own[0].font, "{language}");
        }
    }
}

/// The sheet page follows a change of the drawing's fields at once, and draws no view again for it.
#[test]
fn the_sheet_page_follows_the_drawings_fields() {
    let (mut s, sheet) = drawing();
    extract(&mut s, sheet).unwrap();
    while step(&mut s) {}
    let before = extract(&mut s, sheet).unwrap();
    run(&mut s, "drawing.properties.set", json!({"key": "organization", "value": "Tangency Labs"}));
    let after = extract(&mut s, sheet).unwrap();
    assert!(after.generation > before.generation && after.stale.is_empty());
    let d = s.drawing("test").unwrap().clone();
    assert_eq!(serde_json::to_string(&*after.scene).unwrap(), serde_json::to_string(&build(&s, &d, sheet).unwrap().scene).unwrap());
    find(&runs(&s, sheet), "Tangency Labs");
}

/// Synthetic box (`length` x `width` x `height` mm) with an optional material and an open drawing
/// whose Sheet 1 documents the design.
fn mass_drawing(length: f64, width: f64, height: f64, material: Option<&str>) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "body_name": "Part"}));
    if let Some(material) = material {
        run(&mut s, "material.assign", json!({"bodies": ["Part"], "material": material}));
    }
    run(&mut s, "drawing.create", json!({}));
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": 0}}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    (s, sheet)
}

/// Built-in title block JSON with an optional `mass_unit` option on its `mass` text cell.
fn block_with_mass_unit(mass_unit: Option<&str>) -> Value {
    let mut block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    if let Some(unit) = mass_unit {
        let cells = block["cells"].as_array_mut().unwrap();
        let mass = cells.iter_mut().find(|c| c["name"] == "mass").unwrap();
        mass["kind"]["text"]["mass_unit"] = json!(unit);
    }
    block
}

fn inspect_cell_on(s: &mut Session, sheet_idx: usize, name: &str) -> String {
    let inspected = run(s, "drawing.inspect", json!({}));
    let cells = inspected["sheets"][sheet_idx]["title_block_cells"].as_array().unwrap();
    cells.iter().find(|c| c["name"] == name).unwrap()["text"].as_str().unwrap().to_string()
}

fn paper_cell_runs_on(s: &Session, sheet_idx: usize, name: &str) -> String {
    let d = s.drawing("test").unwrap();
    let sheet = &d.sheets[sheet_idx];
    let layout = sheet.title_block_layout().unwrap().unwrap();
    let (cell, cell_layout) = sheet.title_block.as_ref().unwrap().cells.iter().zip(layout.cells).find(|(c, _)| c.name == name).unwrap();
    let value_box = cell_layout.value_box;
    let solidcraft_geom::title_block::CellKind::Text(text) = &cell.kind else {
        panic!("{name} is not a text cell");
    };
    let anchor = Vec2::new(value_box.center().x, value_box.center().y - text.cap_mm / 2.0);
    runs(s, sheet.id)
        .into_iter()
        .filter(|r| match text.align {
            // The run's own width: a value too wide for its box is set smaller, so its width isn't the cell's cap's.
            solidcraft_geom::cell::HAlign::Centre => {
                let own = r.glyphs.last().map_or(0.0, |g| g.x + g.advance);
                (r.origin + Vec2::new(own / 2.0, 0.0)).dist(anchor) < 1e-9
            }
            _ => value_box.contains(r.origin),
        })
        .map(|r| r.text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A 12.4 g PLA part (100 x 10 x 10 mm = 10 cm³ at 1.24 g/cm³) keeps "0.01 kg" with the old
/// default (omitted option) and with explicit "kg", reads "12.4 g" with "g" or "auto", and leaves
/// the material cell unchanged.
#[test]
fn mass_cell_formats_old_default_kg_g_and_auto_for_small_part() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 10.0, Some("PLA"));
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "0.01 kg");
    assert_eq!(paper_cell_runs_on(&s, 0, "mass"), "0.01 kg");
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "PLA");

    for (unit, expected) in [("kg", "0.01 kg"), ("g", "12.4 g"), ("auto", "12.4 g")] {
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some(unit))}));
        assert_eq!(inspect_cell_on(&mut s, 0, "mass"), expected, "unit={unit}");
        assert_eq!(paper_cell_runs_on(&s, 0, "mass"), expected, "unit={unit}");
        assert_eq!(inspect_cell_on(&mut s, 0, "material"), "PLA", "unit={unit}");
    }
}

/// "auto" picks g below 1 kg (24.3 g Aluminum: 90 x 10 x 10 mm at 2.70 g/cm³) and kg at or above
/// 1 kg (1000.0 g Stainless Steel: 125 x 100 x 10 mm at 8.0 g/cm³; 1250.0 g Stainless Steel:
/// 125 x 125 x 10 mm; 1570.0 g Steel: 200 x 100 x 10 mm at 7.85 g/cm³), leaving material text
/// unchanged.
#[test]
fn mass_cell_auto_switches_at_one_kilogram() {
    let cases = [
        (90.0, 10.0, 10.0, "Aluminum", "24.3 g"),
        (125.0, 100.0, 10.0, "Stainless Steel", "1.00 kg"),
        (125.0, 125.0, 10.0, "Stainless Steel", "1.25 kg"),
        (200.0, 100.0, 10.0, "Steel", "1.57 kg"),
    ];
    for (l, w, h, material, expected) in cases {
        let (mut s, _sheet) = mass_drawing(l, w, h, Some(material));
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("auto"))}));
        assert_eq!(inspect_cell_on(&mut s, 0, "mass"), expected, "{material}");
        assert_eq!(paper_cell_runs_on(&s, 0, "mass"), expected, "{material}");
        assert_eq!(inspect_cell_on(&mut s, 0, "material"), material);
    }
}

/// A mass cell asking for "both" on a 12.4 g PLA part reads "12.4 g (0.0124 kg)" in
/// `drawing.inspect`, while material remains "PLA". On paper the built-in 30 mm cell holds it only
/// below 2.5 mm, so it is clipped there (#25953).
#[test]
fn mass_cell_both_shows_grams_and_kilograms() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 10.0, Some("PLA"));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("both"))}));
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "12.4 g (0.0124 kg)");
    assert_eq!(paper_cell_runs_on(&s, 0, "mass"), "12.4 g (0.0124...");
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "PLA");
}

/// A 12.4 g body at the default density (100 x 10 x (12.4 / 1.29) mm at 1.29 g/cm³) formats
/// starting with "12.4 g" (preserving any PR #75 default-density marker), and assigning "Steel"
/// (75.5 g) updates material to "Steel" and clears any default-density warning.
#[test]
fn mass_cell_preserves_default_density_marker_until_material_assigned() {
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 12.4 / 1.29, None);
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "Default");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("g"))}));
    let unassigned_inspect = inspect_cell_on(&mut s, 0, "mass");
    let unassigned_paper = paper_cell_runs_on(&s, 0, "mass");
    assert!(unassigned_inspect.starts_with("12.4 g"), "{unassigned_inspect}");
    assert!(unassigned_paper.starts_with("12.4 g"), "{unassigned_paper}");
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "Default");

    let drawing_id = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "material.assign", json!({"bodies": ["Part"], "material": "Steel"}));
    run(&mut s, "drawing.open", json!({"drawing": drawing_id}));

    let steel_inspect = inspect_cell_on(&mut s, 0, "mass");
    let steel_paper = paper_cell_runs_on(&s, 0, "mass");
    assert_eq!(steel_inspect, "75.5 g");
    assert_eq!(steel_paper, "75.5 g");
    assert!(!steel_inspect.to_ascii_lowercase().contains("default"), "{steel_inspect}");
    assert_eq!(inspect_cell_on(&mut s, 0, "material"), "Steel");
}

/// Saving and reopening a design preserves each sheet's mass-unit option and rendered mass text.
#[test]
fn mass_cell_unit_choice_survives_save_and_reopen() {
    let folder = crate::tests::Folder::new("title-block-mass-unit");
    let (mut s, _sheet) = mass_drawing(100.0, 10.0, 10.0, Some("PLA"));
    let drawing_id = solidcraft_doc::ids::encode(s.drawing("test").unwrap().id);
    let source = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block_with_mass_unit(Some("g"))}));
    run(
        &mut s,
        "drawing.sheet.add",
        json!({"name": "Sheet 2", "documents": {"source": source, "component": 0}, "title_block": block_with_mass_unit(Some("both"))}),
    );
    assert_eq!(inspect_cell_on(&mut s, 0, "mass"), "12.4 g");
    assert_eq!(inspect_cell_on(&mut s, 1, "mass"), "12.4 g (0.0124 kg)");

    run(&mut s, "file.save", json!({"path": folder.path("part.solidcraft")}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": folder.path("part.solidcraft")}));
    run(&mut reopened, "drawing.open", json!({"drawing": drawing_id}));

    assert_eq!(inspect_cell_on(&mut reopened, 0, "mass"), "12.4 g");
    assert_eq!(paper_cell_runs_on(&reopened, 0, "mass"), "12.4 g");
    assert_eq!(inspect_cell_on(&mut reopened, 0, "material"), "PLA");
    assert_eq!(inspect_cell_on(&mut reopened, 1, "mass"), "12.4 g (0.0124 kg)");
    assert_eq!(paper_cell_runs_on(&reopened, 1, "mass"), "12.4 g (0.0124...");
    assert_eq!(inspect_cell_on(&mut reopened, 1, "material"), "PLA");
}

/// A 128-character material name never reaches past its cell: a value too wide
/// for its box is set smaller, and clipped with an ellipsis past the least size, with a note of each.
#[test]
fn a_128_character_material_designation_stays_inside_its_cell() {
    let (mut s, sheet) = mass_drawing(100.0, 10.0, 10.0, None);
    let long = "W".repeat(128);
    run(&mut s, "material.create", json!({"name": long, "density_g_cm3": 2}));
    run(&mut s, "material.assign", json!({"bodies": ["Part"], "material": long}));
    let cell = placed(&s, "material").value_box;
    let inside: Vec<TextRun> = runs(&s, sheet).into_iter().filter(|r| cell.contains(r.origin)).collect();
    assert!(!inside.is_empty(), "the material is drawn in its cell");
    for r in &inside {
        let end = r.glyphs.last().map_or(r.origin.x, |g| r.origin.x + g.x + g.advance);
        assert!(end <= cell.max.x + 1e-6, "`{}` ends at {end}, past its cell's {}", r.text, cell.max.x);
    }
    let said = notes(&mut s, "material");
    assert!(said.as_array().unwrap().contains(&json!({"fit": "clipped"})), "{said}");
}

/// A value box narrower than the ellipsis at the least size draws nothing for the value, and the
/// notes say it was too wide and clipped; the title block still builds (valid input is never refused).
#[test]
fn a_box_narrower_than_the_ellipsis_draws_nothing_and_notes_it() {
    let (s, _) = mass_drawing(100.0, 10.0, 10.0, None);
    let d = s.drawing("test").unwrap();
    let fonts = solidcraft_sketch::PaperFonts::new("", "en", true);
    let block = d.sheets[0].title_block.as_ref().unwrap();
    let solidcraft_geom::title_block::CellKind::Text(text) = &block.cells.iter().find(|c| c.name == "material").unwrap().kind else {
        panic!("material is a text cell");
    };
    let value_box = Aabb2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(10.2, 14.0) };
    let mut notes = Vec::new();
    let (lines, _) = value_lines(text, value_box, &fonts, Says::Plain("WWWWW"), LineBreaks::AtSpaces, &mut notes).unwrap();
    assert!(lines.widths().iter().all(|(t, _)| t.is_empty()), "{:?}", lines.widths());
    assert!(notes.contains(&Note::Fit(Warning::Width)) && notes.contains(&Note::Fit(Warning::Clipped)), "{notes:?}");
}

/// The cap heights of the runs set in cell `name`'s value box, by their scale against the
/// `Title` label's, which is set at 2.5 mm in the same font.
fn value_caps(s: &Session, sheet: u64, name: &str) -> Vec<(TextRun, f64)> {
    let drawn = runs(s, sheet);
    let label = find(&drawn, "Title").scale;
    let value_box = placed(s, name).value_box;
    drawn
        .into_iter()
        .filter(|r| value_box.inflated(1e-9).contains(r.origin))
        .map(|r| {
            let cap = r.scale / label * 2.5;
            (r, cap)
        })
        .collect()
}

/// A part name too long for the Title cell on one line at 2.5 mm (#25953) isn't set any smaller:
/// it breaks between words onto lines that fit the cell, each at least 2.5 mm high, the largest
/// size that fits. Nothing is clipped; `drawing.inspect` still notes the name's length.
#[test]
fn a_long_part_name_breaks_onto_lines_no_smaller_than_2_5_mm() {
    let (mut s, sheet) = drawing();
    let name = "Rotating servo mount bracket, left hand, anodised black, for 3 mm plate";
    assert!(width(name, 2.5) > placed(&s, "title").value_box.size().x, "the name is too wide on one line at 2.5 mm");
    typed(&mut s, json!({"title": name}));
    let value_box = placed(&s, "title").value_box;
    let set = value_caps(&s, sheet, "title");
    assert!(set.len() >= 2, "{:?}", set.iter().map(|(r, _)| &r.text).collect::<Vec<_>>());
    assert_eq!(set.iter().map(|(r, _)| r.text.as_str()).collect::<Vec<_>>().join(" "), name);
    for (r, cap) in &set {
        assert!(*cap >= 2.5 - 1e-9, "`{}` is set {cap} mm high", r.text);
        let end = r.glyphs.last().map_or(r.origin.x, |g| r.origin.x + g.x + g.advance);
        assert!(end <= value_box.max.x + 1e-6, "`{}` ends at {end}, past {}", r.text, value_box.max.x);
        assert!(r.origin.y >= value_box.min.y, "`{}` sits below its box", r.text);
    }
    let said = notes(&mut s, "title");
    let said = said.as_array().unwrap();
    assert_eq!(said[0], json!({"fit": "chars", "count": name.chars().count(), "max": 25}));
    assert!(!said.contains(&json!({"fit": "clipped"})) && !said.contains(&json!({"fit": "height"})), "{said:?}");
}

/// A name a little too wide still shrinks on one line as before, while it stays at 2.5 mm or more
/// (#25953): a 40-character name is set about 14% smaller in the Title cell.
#[test]
fn a_name_a_little_too_wide_shrinks_on_one_line() {
    let (mut s, sheet) = drawing();
    let name = "Servo mount bracket, left hand, black A1";
    typed(&mut s, json!({"title": name}));
    let set = value_caps(&s, sheet, "title");
    assert_eq!(set.len(), 1, "{:?}", set.iter().map(|(r, _)| &r.text).collect::<Vec<_>>());
    let (run, cap) = &set[0];
    assert_eq!(run.text, name);
    assert!(*cap < 5.0 - 1e-9 && *cap >= 2.5, "set {cap} mm high");
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "chars", "count": 40, "max": 25}, {"fit": "width"}]));
}

/// One word too wide for the Title cell even at 2.5 mm can't break between words, so it is
/// clipped with an ellipsis at 2.5 mm, never set smaller (#25953).
#[test]
fn a_word_too_wide_at_2_5_mm_is_clipped_not_shrunk_further() {
    let (mut s, sheet) = drawing();
    let word = "W".repeat(60);
    typed(&mut s, json!({"title": word}));
    let value_box = placed(&s, "title").value_box;
    let set = value_caps(&s, sheet, "title");
    assert_eq!(set.len(), 1);
    let (run, cap) = &set[0];
    assert!((cap - 2.5).abs() < 1e-6, "set {cap} mm high");
    assert!(run.text.ends_with(ELLIPSIS), "{}", run.text);
    let end = run.glyphs.last().map_or(run.origin.x, |g| run.origin.x + g.x + g.advance);
    assert!(end <= value_box.max.x + 1e-6);
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "chars", "count": 60, "max": 25}, {"fit": "width"}, {"fit": "clipped"}]));
}

/// The least size a value shrinks to: 2.5 mm, or the cell's own size when smaller, and never under
/// 40% of it (#25953).
#[test]
fn the_least_size_is_2_5_mm_or_the_cells_own() {
    for (cap, least) in [(5.0, 2.5), (3.5, 2.5), (2.5, 2.5), (1.8, 1.8), (10.0, 4.0)] {
        assert!((least_cap(cap) - least).abs() < 1e-12, "{cap}: {}", least_cap(cap));
    }
}

/// The built-in title block declares the drawing's primary linear dimension units (ASME Y14.5-2018
/// §1.6 / ISO 129-1) in its `units` cell, following both fixed drawing units and the model's units,
/// with its label and value fitting inside the cell without warnings.
#[test]
fn the_built_in_title_block_declares_the_drawings_primary_units() {
    let (mut s, sheet) = drawing();
    // Default model units (mm) with drawing.units = follow_model.
    let unit_cell = cells(&mut s).into_iter().find(|c| c["name"] == "units").expect("built-in block has a `units` cell");
    assert_eq!(unit_cell["text"], json!("mm"));
    assert_eq!(notes(&mut s, "units"), Value::Null);
    let drawn = runs(&s, sheet);
    let label = find(&drawn, "Dimensions in");
    let value = find(&drawn, "mm");
    let cell_layout = placed(&s, "units");
    let label_end = label.glyphs.last().map_or(label.origin.x, |g| label.origin.x + g.x + g.advance);
    assert!(label_end <= cell_layout.value_box.max.x + 1e-6, "label ends at {label_end}, past {}", cell_layout.value_box.max.x);
    let value_end = value.glyphs.last().map_or(value.origin.x, |g| value.origin.x + g.x + g.advance);
    assert!(value_end <= cell_layout.value_box.max.x + 1e-6, "value ends at {value_end}, past {}", cell_layout.value_box.max.x);

    // Changing drawing units to inches updates both inspect and the sheet scene.
    run(&mut s, "drawing.set", json!({"units": "in"}));
    assert_eq!(cells(&mut s).into_iter().find(|c| c["name"] == "units").unwrap()["text"], json!("in"));
    assert_eq!(notes(&mut s, "units"), Value::Null);
    find(&runs(&s, sheet), "in");

    // Following the model reflects the design's units when the design is in inches.
    run(&mut s, "drawing.set", json!({"units": "follow_model"}));
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "drawing.open", json!({"drawing": "Untitled"}));
    let sheet = s.drawing("test").unwrap().sheets[0].id;
    assert_eq!(cells(&mut s).into_iter().find(|c| c["name"] == "units").unwrap()["text"], json!("in"));
    find(&runs(&s, sheet), "in");
}

/// A new drawing from each built-in template (#24621): every label, and every word the template
/// types over a cell, fits its cell at its own size, so `drawing.inspect` notes no fit on any cell.
#[test]
fn every_built_in_word_fits_its_cell() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let mut over = Vec::new();
    for template in solidcraft_doc::drawing::template::BUILT_INS {
        run(&mut s, "drawing.create", json!({"template": template}));
        for cell in cells(&mut s) {
            let fit: Vec<&Value> = cell["notes"].as_array().into_iter().flatten().filter(|note| note.get("fit").is_some()).collect();
            if !fit.is_empty() {
                over.push(format!("{template} {}: {:?} {fit:?}", cell["name"], cell["text"]));
            }
        }
        run(&mut s, "drawing.close", json!({}));
    }
    assert!(over.is_empty(), "{over:#?}");
}

/// A label too wide for its cell (#24621) is set as a value's line is: smaller to fit the width a
/// value has below it, though never under 2.5 mm (#25953), then clipped with an ellipsis, never
/// past the cell; `drawing.inspect` notes each.
#[test]
fn a_label_too_wide_for_its_cell_stays_inside_it() {
    let (mut s, sheet) = drawing();
    let mut block = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    let block_cells = block["cells"].as_array_mut().unwrap();
    let mut relabel = |name: &str, text: &str, cap_mm: f64| {
        let cell = block_cells.iter_mut().find(|c| c["name"] == name).unwrap();
        cell["label"] = json!({"text": text, "cap_mm": cap_mm});
    };
    // A 3.5 mm label has room to shrink; the built-in 2.5 mm is the least there is, so it clips.
    relabel("department", "Department", 3.5);
    relabel("language", "Language code", 2.5);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block}));
    let drawn = runs(&s, sheet);
    for (name, whole, said) in
        [("department", Some("Department"), json!([{"fit": "width"}])), ("language", None, json!([{"fit": "width"}, {"fit": "clipped"}]))]
    {
        let cell = placed(&s, name);
        let label = drawn.iter().find(|r| r.origin.dist(cell.label_at.unwrap()) < 1e-9).unwrap_or_else(|| panic!("{name}'s label is drawn"));
        let end = label.glyphs.last().map_or(label.origin.x, |g| label.origin.x + g.x + g.advance);
        assert!(end <= cell.value_box.max.x + 1e-6, "{name}'s label `{}` ends at {end}, past {}", label.text, cell.value_box.max.x);
        match whole {
            Some(text) => assert_eq!(label.text, text),
            None => assert!(label.text.starts_with("Lang") && label.text.ends_with(ELLIPSIS), "{}", label.text),
        }
        assert_eq!(notes(&mut s, name), said, "{name}");
    }
}

/// The block's items: its runs, and what styles draw beside them.
fn block_items(s: &Session, sheet: u64) -> Vec<Item> {
    let d = s.drawing("test").unwrap().clone();
    let scene = build(s, &d, sheet).unwrap().scene;
    scene.groups.iter().find(|g| g.kind == ObjectKind::TitleBlock).unwrap().items.clone()
}

/// Cell `name` as `drawing.inspect` lists it.
fn cell(s: &mut Session, name: &str) -> Value {
    cells(s).into_iter().find(|c| c["name"] == name).unwrap()
}

/// A field linked into a cell with no style is set as the same words typed plain are, and follows the
/// design; typing over it changes that cell alone, is one undo step, and `null` gives the cell its own
/// value back (#19010).
#[test]
fn a_linked_cell_draws_as_its_words_do_and_follows_the_design() {
    let (mut s, sheet) = drawing();
    let linked = json!([{"text": "Made from "}, {"field": {"source": "component", "key": "name"}}]);
    let name = s.doc.name.clone();
    typed(&mut s, json!({"title": format!("Made from {name}")}));
    let same = block_items(&s, sheet);
    let (others, steps) = (cells(&mut s), s.undo.len());
    typed(&mut s, json!({"title": linked}));
    assert_eq!(s.undo.len(), steps + 1);
    assert_eq!(block_items(&s, sheet), same, "the same words, the same runs");
    let now = cell(&mut s, "title");
    assert_eq!((now["text"].as_str(), &now["content"]), (Some(format!("Made from {name}").as_str()), &linked));
    for (was, is) in others.iter().zip(cells(&mut s)).filter(|(was, _)| was["name"] != "title") {
        assert_eq!(*was, is, "no other cell changed");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(cell(&mut s, "title").get("content").is_none());
    run(&mut s, "edit.redo", json!({}));
    typed(&mut s, json!({"title": null}));
    let own = cell(&mut s, "title");
    assert!(own.get("content").is_none() && own.get("value").is_none(), "{own}");
}

/// A cell's styles are drawn: a colour, a size of its own and an underline, all inside its box; saved
/// and opened again it is the same block (#19010).
#[test]
fn a_styled_cell_draws_its_styles_inside_its_box() {
    let (mut s, sheet) = drawing();
    typed(
        &mut s,
        json!({"title": [{"runs": [
            {"content": {"text": "PUMP "}},
            {"content": {"text": "BODY"}, "style": {"colour": "#c01020", "size_mm": 3.0, "underline": true}}
        ]}]}),
    );
    let items = block_items(&s, sheet);
    let boxed = placed(&s, "title").value_box;
    let red = Some(solidcraft_sketch::Rgb([0xc0, 0x10, 0x20]));
    let runs = runs(&s, sheet);
    let (plain, styled) = (find(&runs, "PUMP "), find(&runs, "BODY"));
    assert_eq!((plain.ink, styled.ink), (None, red));
    assert!(styled.scale < plain.scale && styled.origin.x > plain.origin.x && (styled.origin.y - plain.origin.y).abs() < 1e-9);
    let rules: Vec<_> = items.iter().filter_map(|item| if let Item::Rule { a, b, ink, .. } = item { Some((*a, *b, *ink)) } else { None }).collect();
    assert!(matches!(rules.as_slice(), [(a, b, ink)] if *ink == red && a.x >= styled.origin.x - 1e-6 && b.x <= boxed.max.x + 1e-6), "{rules:?}");
    assert!(plain.origin.x >= boxed.min.x - 1e-6 && styled.origin.x + styled.reach() <= boxed.max.x + 1e-6);
    let d = s.drawing("test").unwrap().clone();
    let again = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(build(&s, &again, sheet).unwrap().scene.groups, build(&s, &d, sheet).unwrap().scene.groups);
}

/// A styled value too wide is set smaller as a whole, its own sizes with it, then clipped with dots in
/// the style of its last letter; what it does is noted as a plain value's is (#19010).
#[test]
fn a_styled_value_too_wide_shrinks_as_a_whole_then_clips() {
    let (mut s, sheet) = drawing();
    let long = |words: &str| json!([{"runs": [{"content": {"text": words}}, {"content": {"text": "TAIL"}, "style": {"colour": "#c01020", "size_mm": 3.0}}]}]);
    let boxed = placed(&s, "title").value_box;
    let own = width("W", 5.0) / 5.0;
    let fits = (boxed.size().x / (own * 5.0)).floor() as usize;
    typed(&mut s, json!({"title": long(&"W".repeat(fits))}));
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "width"}]));
    let runs_now = runs(&s, sheet);
    let end = |r: &TextRun| r.origin.x + r.reach();
    assert!(end(find(&runs_now, "TAIL")) <= boxed.max.x + 1e-6);
    typed(&mut s, json!({"title": long(&"W".repeat(400))}));
    assert_eq!(notes(&mut s, "title"), json!([{"fit": "width"}, {"fit": "clipped"}]));
    let clipped = runs(&s, sheet).into_iter().find(|r| r.text.ends_with("W...")).unwrap();
    assert!(end(&clipped) <= boxed.max.x + 1e-6 && clipped.ink.is_none());
}

/// Japanese typed over a cell now breaks between its characters to the cell's width. The same text in a
/// drawing saved before it could keeps the one line it had, through an edit of another cell, until its own
/// text is edited (#19010). Only on a computer with a font for Japanese.
#[test]
fn japanese_typed_over_a_cell_breaks_in_it_and_an_older_cells_line_stays() {
    let words = "すべての角を面取りすることバリなきこと".repeat(3);
    if paper_lines(&words, None, "en", 2.5, None, &TextStyle::default()).is_err() {
        return;
    }
    let (mut s, sheet) = drawing();
    let boxed = placed(&s, "general_tolerances").value_box;
    let set = |s: &Session| -> Vec<TextRun> { runs(s, sheet).into_iter().filter(|r| boxed.inflated(1e-6).contains(r.origin)).collect() };
    let rows = |s: &Session| {
        let mut downs: Vec<f64> = set(s).iter().map(|r| r.origin.y).collect();
        downs.sort_by(f64::total_cmp);
        downs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        downs.len()
    };
    typed(&mut s, json!({"general_tolerances": words}));
    assert!(rows(&s) > 1, "{:?}", set(&s));
    // As a drawing saved before has it.
    s.edit_drawing("drawing.sheet.set", |d| {
        std::sync::Arc::make_mut(&mut d.sheets[0]).title_block_breaks.clear();
        Ok(())
    })
    .unwrap();
    let before = set(&s);
    assert_eq!(rows(&s), 1, "one line, as it was: {before:?}");
    typed(&mut s, json!({"title": "PUMP"}));
    typed(&mut s, json!({"general_tolerances": words}));
    assert_eq!(set(&s), before, "an edit of another cell, and the same text again, change nothing");
    typed(&mut s, json!({"general_tolerances": format!("{words}。")}));
    assert!(rows(&s) > 1, "{:?}", set(&s));
}

/// A paragraph with an alignment of its own lines up in the cell, not at the cell's own side.
#[test]
fn a_cells_paragraph_lines_up_in_its_box() {
    let (mut s, sheet) = drawing();
    typed(&mut s, json!({"title": [{"runs": [{"content": {"text": "RIGHT"}}], "align": "right"}]}));
    let boxed = placed(&s, "title").value_box;
    let runs = runs(&s, sheet);
    let end = find(&runs, "RIGHT").origin.x + width("RIGHT", 1.0) * (find(&runs, "RIGHT").scale / find_scale("RIGHT"));
    assert!((end - boxed.max.x).abs() < 1e-6, "{end} at {}", boxed.max.x);
}

/// The scale of `text` set 1 mm high.
fn find_scale(text: &str) -> f64 {
    paper_lines(text, None, "", 1.0, None, &TextStyle::default()).unwrap().set(Vec2::ZERO, 0.0).unwrap().unwrap().0[0].scale
}

/// The picture's notes are of what a cell prints, not of what the picture says in its place: a link's long name
/// over a value that fits says nothing, and a value cut on paper says so under a name that fits.
#[test]
fn the_block_pictures_notes_are_of_the_printed_text() {
    let (s, sheet) = drawing();
    let d = s.drawing("test").unwrap().clone();
    let text = |name: &str, text: &str| CellText { name: name.into(), text: text.into(), styled: None, breaks: LineBreaks::AtSpaces, replaced: None };
    let notes = |shown: &str, printed: &str| {
        let (shown, printed) = ([text("title", shown)], [text("title", printed)]);
        crate::drawing_scene::title_block_picture(&s, &d, sheet, &shown, &printed).unwrap().unwrap().notes
    };
    assert_eq!(notes(&"(A long property name)".repeat(6), "PUMP"), []);
    let cut = notes("(Title)", &"W".repeat(60));
    assert!(cut.contains(&("title".into(), Note::Fit(Warning::Clipped))), "{cut:?}");
}

/// Content no cell can take is refused with why, and changes nothing.
#[test]
fn a_cells_content_is_held_to_its_rules() {
    let (mut s, _) = drawing();
    let steps = s.undo.len();
    for (content, why) in [
        (json!([{"field": {"source": "component", "key": "weight"}}]), "no field `weight`"),
        (json!([{"runs": [{"content": {"text": "x"}, "style": {"size_mm": -1}}]}]), "size"),
        (json!([{"runs": [{"content": {"text": "x"}, "style": {"colour": "red"}}]}]), "title_block_overrides"),
        (json!([{"runs": [{"content": {"text": "a\nb"}, "style": {"bold": true}}]}]), "line break"),
        (json!({"text": "x"}), "is text, content or null"),
    ] {
        let p = json!({"sheet": "Sheet 1", "title_block_overrides": {"title": content}});
        let refused = s.execute("drawing.sheet.set", &p).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
    let unknown = json!({"sheet": "Sheet 1", "title_block_overrides": {"projection": [{"text": "x"}]}});
    assert!(s.execute("drawing.sheet.set", &unknown).unwrap_err().to_string().contains("no text cell `projection`"));
    assert_eq!(s.undo.len(), steps);
}

/// The design's own drawing with `content` in the first text cell of its sheet's block, and that
/// cell's name.
fn with_cell(s: &mut Session, content: solidcraft_geom::cell::Content) -> String {
    let d = std::sync::Arc::make_mut(&mut s.doc_mut().drawings[0]);
    let block = std::sync::Arc::make_mut(&mut d.sheets[0]).title_block.as_mut().unwrap();
    let cell = block.cells.iter_mut().find(|cell| matches!(cell.kind, CellKind::Text(ref text) if text.image.is_none())).unwrap();
    let CellKind::Text(text) = &mut cell.kind else { panic!("the cell is a text cell") };
    text.content = content;
    cell.name.clone()
}

/// What cell `name` of the design's drawing shows now.
fn cell_text(s: &Session, name: &str) -> String {
    let state = s.model.state();
    let d = s.doc.drawings[0].clone();
    shown(s, &mut Tree::new(&s.doc, &state), &d, 0).into_iter().find(|cell| cell.name == name).unwrap().text
}

fn parameter(key: &str) -> solidcraft_geom::cell::Content {
    solidcraft_geom::cell::Content(vec![Part::Field { source: Source::Parameter, key: key.into(), format: Default::default() }])
}

/// A cell reading a parameter shows the design's value in its unit, and follows it: a new value,
/// a rename (the field is renamed with the design's formulas), and a deletion, after which it shows
/// missing, never the value it had.
#[test]
fn a_parameter_field_follows_the_designs_parameter_through_a_change_a_rename_and_a_deletion() {
    let (mut s, _) = drawing();
    run(&mut s, "parameters.add", json!({"name": "Width", "expression": "40 mm"}));
    let cell = with_cell(&mut s, parameter("Width"));
    assert_eq!(cell_text(&s, &cell), "40 mm");
    run(&mut s, "parameters.change", json!({"name": "Width", "expression": "45 mm"}));
    assert_eq!(cell_text(&s, &cell), "45 mm", "a new value, never the one kept");
    run(&mut s, "parameters.rename", json!({"name": "Width", "new_name": "Breadth"}));
    let block = s.doc.drawings[0].sheets[0].title_block.clone().unwrap();
    let content = block
        .cells
        .iter()
        .find(|c| c.name == cell)
        .map(|c| if let CellKind::Text(text) = &c.kind { text.content.clone() } else { panic!("the cell is a text cell") });
    assert_eq!(content, Some(parameter("Breadth")), "the field follows the rename");
    assert_eq!(cell_text(&s, &cell), "45 mm");
    run(&mut s, "parameters.delete", json!({"name": "Breadth"}));
    assert_eq!(cell_text(&s, &cell), solidcraft_geom::cell::MISSING, "a deleted parameter shows missing");
}

/// Design Info's rows for the sheet: the design's fields (its name, its mass weighed), the sheet's,
/// and its parameters by kind, each reading what the field on paper would; the parameters are read
/// once per design change.
#[test]
fn design_info_lists_the_sheets_fields_and_the_designs_parameters() {
    let (mut s, _) = drawing();
    run(&mut s, "parameters.add", json!({"name": "Width", "expression": "40 mm"}));
    let rows = |s: &Session| {
        let state = s.model.state();
        let d = s.doc.drawings[0].clone();
        design_info(s, &mut Tree::new(&s.doc, &state), &d, 0)
    };
    use solidcraft_doc::drawing::design_info::InfoGroup;
    use solidcraft_doc::drawing::fields::ParamGroup;
    let found = rows(&s);
    let row = |token: &str| found.iter().find(|r| r.token == token).unwrap_or_else(|| panic!("no {token} in {found:?}"));
    assert_eq!((row("{parameter.Width}").group, row("{parameter.Width}").value.as_str()), (InfoGroup::Parameter(ParamGroup::User), "40 mm"));
    assert_eq!(row("{sheet.number}").value, "1");
    assert_eq!(row("{component.name}").value, s.doc.name);
    assert!(!row("{component.mass}").value.is_empty(), "the design is weighed for its mass row");
    assert!(
        found.iter().any(|r| r.group == InfoGroup::Parameter(ParamGroup::Feature) && r.value == "100 mm"),
        "the box's length is a feature input: {found:?}"
    );
    // Read once per design change: the same list until the design changes.
    let first = design_parameters(&s);
    assert!(std::sync::Arc::ptr_eq(&first, &design_parameters(&s)), "kept while nothing changes");
    run(&mut s, "parameters.change", json!({"name": "Width", "expression": "45 mm"}));
    let now = design_parameters(&s);
    assert!(!std::sync::Arc::ptr_eq(&first, &now));
    assert_eq!(now.iter().find(|p| p.name == "Width").and_then(|p| p.shown.as_deref()), Some("45 mm"));
}
